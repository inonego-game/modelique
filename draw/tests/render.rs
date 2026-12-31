/* BLOCK_HEADER_BEGIN =======================================================================
File    : render.rs
Updated : 2026-12-31

# Description
Runs `render` with each of its options on a folder built here, and draws on each way to the card
this computer has, the processor included.

# Notes and constraints
The folders and their pictures stay under the target folder for looking at them.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::{DVec3, Vec3};
use serde_json::Value;

use modelique_core::command::{Command, Section};
use modelique_core::folder::Folder;
use modelique_core::image::Picture;
use modelique_core::mesh::{Mesh, Uv};
use modelique_core::model::Model;
use modelique_core::reference::Reference;
use modelique_core::run::{Context, run};
use modelique_core::views::reference_digest;
use modelique_draw::RENDER;
use modelique_draw::camera::{Camera, Front};
use modelique_draw::raster::{Light, Shading, Stage, upload};
use modelique_draw::shape::Shape;
use modelique_draw::traced::missing;
use modelique_gpu::{Api, Purpose, Wanted, open};

#[path = "../../gpu/tests/skip/mod.rs"]
mod skip;

mod scene;

const COMMANDS: &[Command] = &[RENDER];

// ------------------------------------------------------------
/// A test folder, made new.
// ------------------------------------------------------------
fn folder(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("render-{name}"));
    // Left over from the run before; it is this test's own.
    drop(fs::remove_dir_all(&root));
    scene::build(&root);
    root
}

// --------------------------------------------------------------------------------
/// Whether there is anything to draw with; says so when there is not.
// --------------------------------------------------------------------------------
fn can_draw() -> bool {
    match open(Purpose::Drawing, Wanted::default()) {
        Ok(_) => true,
        Err(error) => {
            skip::missing(&error);
            false
        }
    }
}

struct Ran {
    code: u8,
    out: String,
    err: String,
}

fn render(root: &Path, words: &str) -> Ran {
    let sections = [Section {
        name: "",
        about: "",
        commands: COMMANDS,
    }];
    let words: Vec<String> = std::iter::once("render")
        .chain(words.split_whitespace())
        .map(str::to_string)
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(root.to_path_buf(), BTreeMap::new(), &mut out, &mut err);
    let code = run(&sections, &words, &mut context);

    Ran {
        code,
        out: String::from_utf8(out).expect("text"),
        err: String::from_utf8(err).expect("text"),
    }
}

// ------------------------------------------------------------
/// Runs and gives the picture and the camera record.
// ------------------------------------------------------------
fn picture(root: &Path, name: &str, words: &str) -> (Picture, Value, Ran) {
    let ran = render(root, &format!("{words} --name {name}"));
    assert_eq!(ran.code, 0, "{words}\n{}{}", ran.out, ran.err);
    let views = root.join("work/views");
    let bytes = fs::read(views.join(format!("{name}.png"))).expect("a picture");
    let record = fs::read(views.join(format!("{name}.json"))).expect("a record");
    (
        Picture::read(&bytes).expect("a PNG"),
        serde_json::from_slice(&record).expect("JSON"),
        ran,
    )
}

fn count(picture: &Picture, colour: [u8; 3]) -> usize {
    picture
        .pixels
        .chunks_exact(usize::from(picture.channels))
        .filter(|p| p[..3] == colour)
        .count()
}

fn panes(record: &Value) -> Vec<&str> {
    record["panes"]
        .as_array()
        .expect("panes")
        .iter()
        .map(|pane| pane["on"].as_str().expect("on"))
        .collect()
}

// --------------------------------------------------------------------------------
/// Rays draw where the card can follow them, with everything that goes
/// on a picture, and elsewhere rendered stands in with a notice.
// --------------------------------------------------------------------------------
#[test]
fn raytraced_draws_or_says_why_not() {
    let Ok(gpu) = open(Purpose::Drawing, Wanted::default()) else {
        can_draw();
        return;
    };

    let traces = missing(&gpu, 16).is_none();
    let root = folder("rays");
    let view = "--yaw 30 --pitch 20 --size 256";
    let (rays, record, ran) = picture(&root, "rays", &format!("--shading raytraced {view}"));
    let (rendered, rendered_record, _) =
        picture(&root, "rendered", &format!("--shading rendered {view}"));
    assert_eq!(record["panes"], rendered_record["panes"]);
    assert_eq!(
        ran.err.contains("without ray tracing"),
        !traces,
        "{}",
        ran.err
    );
    assert_eq!(rays.pixels == rendered.pixels, !traces);
    // The background is the colour of the project by either way.
    assert_eq!(rays.pixels[..3], rendered.pixels[..3]);

    // The same folder and card give the same picture.
    let (again, _, _) = picture(&root, "again", &format!("--shading raytraced {view}"));
    assert_eq!(rays.pixels, again.pixels);

    for words in [
        "--compare",
        "--on both",
        "--on source",
        "--outline source",
        "--outline opened",
        "--marks check",
        "--region top --zoom 2",
        "--region top --ids rim",
        "body --ids 0,5,200",
        "body --center 219 --zoom 5",
        "--views front,side,back",
        "--at 128,128 --zoom 3",
        "--plain",
    ] {
        let ran = render(
            &root,
            &format!("{words} --shading raytraced --size 256 --name options"),
        );
        assert_eq!(ran.code, 0, "{words}\n{}{}", ran.out, ran.err);
    }
}

// ----------------------------------------------------------------------
/// A card opened without ray tracing is found to have none.
// ----------------------------------------------------------------------
#[test]
fn a_card_without_ray_tracing_is_told_apart() {
    let wanted = Wanted {
        ray_tracing: false,
        ..Default::default()
    };
    match open(Purpose::Drawing, wanted) {
        Ok(gpu) => assert!(missing(&gpu, 0).is_some()),
        Err(error) => skip::missing(&error),
    }
}

#[test]
fn every_way_of_shading_and_every_view() {
    if !can_draw() {
        return;
    }

    let root = folder("shading");

    let (sheet, record, _) = picture(&root, "default", "");
    assert_eq!((sheet.width, sheet.height), (3 * 1024 + 16, 1024));
    assert_eq!(record["panes"].as_array().expect("panes").len(), 3);

    for shading in ["wire", "solid", "textured", "rendered"] {
        let (sheet, _, ran) = picture(
            &root,
            shading,
            &format!("--shading {shading} --size 512 --views front,side,back,35"),
        );
        assert_eq!(
            (sheet.width, sheet.height),
            (4 * 512 + 24, 512),
            "{}",
            ran.err
        );
    }

    // Eight views stand in two rows.
    let (sheet, _, _) = picture(
        &root,
        "eight",
        "--size 256 --views front,side,back,left,top,bottom,45,135",
    );
    assert_eq!((sheet.width, sheet.height), (4 * 256 + 24, 2 * 256 + 8));

    let (lines, _, _) = picture(
        &root,
        "lines",
        "--yaw 20 --pitch 25 --shading solid --size 700",
    );
    let (plain, _, _) = picture(&root, "plain", "--yaw 20 --pitch 25 --plain --size 700");
    assert!(count(&lines, [25, 25, 25]) > 2000);
    assert_eq!(count(&plain, [25, 25, 25]), 0);
}

#[test]
fn numbers_marks_and_selections() {
    if !can_draw() {
        return;
    }

    let root = folder("numbers");

    let (all, _, _) = picture(&root, "ids-all", "body --ids all --yaw 0 --size 900");
    assert!(count(&all, [235, 235, 235]) > 3000, "labels are written");

    let (named, _, ran) = picture(&root, "ids-named", "body --ids 0,5,200 --yaw 0 --size 700");
    assert!(count(&named, [255, 110, 0]) > 0);
    assert!(ran.out.contains("behind something"), "{}", ran.out);

    picture(
        &root,
        "ids-region",
        "--region top --ids region --size 700 --yaw 20 --pitch 35",
    );
    picture(
        &root,
        "ids-rim",
        "--region top --ids rim --size 700 --yaw 20 --pitch 35",
    );

    // A selection that is asked for shows, without --shading.
    let words = "--region top --views front --size 600";
    let (asked, _, _) = picture(&root, "region-asked", words);
    let (solid, _, _) = picture(&root, "region-solid", &format!("{words} --shading solid"));
    assert!(asked.pixels == solid.pixels, "the selection is not shown");

    // The second side of a rim is darker.
    let select = root.join("work/select.json");
    let mut found: Value = serde_json::from_slice(&fs::read(&select).expect("read")).expect("JSON");
    found["regions"]["top"]["other_side"] = found["regions"]["top"]["faces"].clone();
    fs::write(&select, found.to_string()).expect("written");
    let (second, _, _) = picture(&root, "region-second", words);
    assert!(
        asked.pixels != second.pixels,
        "the second side looks like the first"
    );

    let (marked, _, ran) = picture(&root, "marks", "--marks check --size 700 --yaw 15");
    assert!(ran.out.contains("red: open border"), "{}", ran.out);
    assert!(count(&marked, [230, 30, 30]) > 20, "marked edges");
    assert!(count(&marked, [30, 200, 60]) > 20, "marked dots and lines");
    assert!(!ran.out.contains("none of these marks"), "{}", ran.out);
}

#[test]
fn the_camera_goes_where_it_is_told() {
    if !can_draw() {
        return;
    }

    let root = folder("aim");
    let pane = |record: &Value| {
        let pane = &record["panes"][0];
        let center: [f64; 3] = serde_json::from_value(pane["center"].clone()).expect("center");
        (center, pane["size"].as_f64().expect("size"))
    };

    let (_, whole, _) = picture(&root, "whole", "body --yaw 30 --pitch 10 --size 600");
    let (center, size) = pane(&whole);
    let (_, closer, _) = picture(
        &root,
        "closer",
        "body --yaw 30 --pitch 10 --size 600 --zoom 4",
    );
    assert!((pane(&closer).1 - size / 4.0).abs() < 1e-12);

    // Point 219 of the body, which faces this view, and where the whole view shows it.
    let point = scene::body_point(219);
    let (_, centered, _) = picture(
        &root,
        "center",
        "body --yaw 30 --pitch 10 --size 600 --center 219 --zoom 5",
    );
    assert!(
        close(pane(&centered).0, point),
        "{:?} {point:?}",
        pane(&centered).0
    );

    let mut camera = Camera::new(30.0, 10.0, 600);
    camera.center = center.into();
    camera.size = size;
    let at = camera.project(point.into());
    let words = format!(
        "body --yaw 30 --pitch 10 --size 600 --zoom 5 --ids all --at {:.0},{:.0}",
        at.x, at.y
    );
    let (_, picked, _) = picture(&root, "at", &words);
    // The place of the surface under that whole pixel, which is by the point and not always on it.
    let found = pane(&picked).0;
    let shown = camera.project(found.into());
    assert!((shown.x - at.x.round()).abs() < 1e-6, "{shown} {at}");
    assert!((shown.y - at.y.round()).abs() < 1e-6, "{shown} {at}");
    // Within two pixels of the whole view.
    assert!(
        DVec3::from_array(found).distance(point.into()) < 2.0 * size / 600.0,
        "{found:?} {point:?}"
    );

    // A selection says what is framed, not what a pixel can name: the foot of the ball is not of the top.
    let (_, top, _) = picture(&root, "top-front", "--region top --views front --size 600");
    let (middle, extent) = pane(&top);
    let mut camera = Camera::new(0.0, 0.0, 600);
    camera.center = middle.into();
    camera.size = extent;
    let low = camera.project(DVec3::new(middle[0], middle[1], middle[2] - 0.8 * extent));
    let (_, under, _) = picture(
        &root,
        "under",
        &format!(
            "--region top --views front --size 600 --at {:.0},{:.0}",
            low.x, low.y
        ),
    );
    assert!(pane(&under).0[2] < middle[2] - 0.7 * extent, "{under}");

    let (_, region, _) = picture(&root, "region", "--region top --size 600");
    assert_eq!(region["panes"].as_array().expect("panes").len(), 3);
    assert!(pane(&region).1 < size);
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
}

#[test]
fn the_reference_model_beside_and_around() {
    if !can_draw() {
        return;
    }

    let root = folder("reference");

    let (sheet, record, _) = picture(&root, "both", "--on both --yaw 0 --size 500");
    assert_eq!((sheet.width, sheet.height), (1008, 500));
    assert_eq!(panes(&record), ["source", "mesh"]);

    let (_, record, _) = picture(&root, "source", "--on source --yaw 0 --size 500");
    assert_eq!(panes(&record), ["source"]);

    let (outlined, _, _) = picture(&root, "outline", "--outline source --yaw 0 --size 500");
    assert!(count(&outlined, [255, 60, 60]) > 300, "the outline");
}

#[test]
fn the_front_and_the_set_reference_of_the_folder_are_drawn() {
    if !can_draw() {
        return;
    }

    let root = folder("front");
    let work = Folder::open(&root).expect("a folder");
    let mut edit = work.edit(1, &mut |_| {}).expect("held");
    let mut shaping = edit.shaping().expect("shaping");
    shaping.set_front(Front::PositiveX);
    edit.put_shaping(&shaping).expect("written");
    let reference = Reference {
        co: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        corners: vec![0, 1, 2],
        ends: vec![3],
        ..Reference::default()
    };
    edit.put_reference(&reference).expect("written");
    edit.commit("set", &mut |_| {}).expect("a step");

    let (_, record, _) = picture(&root, "front", "--views front --size 300");
    assert_eq!(record["panes"][0]["yaw"], 90.0, "{record}");
    assert!(record["panes"][0]["of"]["body"].is_string(), "{record}");

    let (_, record, _) = picture(&root, "set", "--on source --size 300");
    let shown = record["panes"][0]["reference"].as_str();
    assert_eq!(
        shown,
        Some(reference_digest(&reference).as_str()),
        "{record}"
    );
}

#[test]
fn what_cannot_be_done_is_said() {
    let root = folder("errors");
    let refused = |words: &str, said: &str| {
        let ran = render(&root, words);
        assert_eq!(ran.code, 1, "{words}: {}{}", ran.out, ran.err);
        assert!(ran.err.contains(said), "{words}: {}", ran.err);
    };

    refused("nose", "there is no part 'nose'");
    refused("--region nose", "there is no selection 'nose'");
    refused("--marks nose", "there are no marks 'nose'; there are check");
    refused("--ids all", "name one part");
    refused("body --ids 999999", "has no point 999999");
    refused("body --ids rim", "need --region");
    refused("body --center 999999", "has no point 999999");
    refused("--at 5,5 --views front,back", "--at needs one view");
    refused("--at 5000,5", "outside of the picture");
    refused("--views nowhere", "is not a view");
    refused("--compare --size 8192", "more than can be held at once");
    refused("--views front --yaw 3", "not both");
    refused("--size 10", "from 64 to 8192");
    refused("--zoom 0", "0.001 to 1000000");
    refused("--shading flat", "--shading");
    refused("--name ../out", "use --out for a path");
    refused(
        "--on source --compare",
        "--compare and --last are for the mesh",
    );
    refused("--last", "there is no earlier step");
    refused("--outline last", "there is no earlier step");
}

// ------------------------------------------------------------
/// One view of a sheet, cut out of it.
// ------------------------------------------------------------
fn pane_of(sheet: &Picture, record: &Value, at: usize) -> Picture {
    let pane = &record["panes"][at];
    let (res, channels) = (
        record["res"].as_u64().expect("res") as usize,
        usize::from(sheet.channels),
    );
    let left = pane["left"].as_u64().expect("left") as usize;
    let top = pane["top"].as_u64().expect("top") as usize;
    let pixels = (top..top + res)
        .flat_map(|row| {
            let start = (row * sheet.width as usize + left) * channels;
            sheet.pixels[start..start + res * channels].iter().copied()
        })
        .collect();

    Picture {
        width: res as u32,
        height: res as u32,
        channels: sheet.channels,
        pixels,
    }
}

// --------------------------------------------------------------------------------
/// Makes one step of the folder's history out of a change of its model.
// --------------------------------------------------------------------------------
fn step(root: &Path, did: &str, change: impl FnOnce(&mut Model)) {
    let folder = Folder::open(root).expect("a folder");
    let (state, mut model) = folder
        .read(|view| Ok((view.state(), view.model()?)))
        .expect("read");
    change(&mut model);
    let mut edit = folder.edit(state, &mut |_| {}).expect("held");
    edit.put_model(&model).expect("a model");
    edit.commit(did, &mut |_| {}).expect("a step");
}

// --------------------------------------------------------------------------------
/// Stretches the ball along x, but for the band that the scene locks.
// --------------------------------------------------------------------------------
fn stretch_body(model: &mut Model, by: f64) {
    let id = model.part_named("body").expect("body").id();
    let part = model.part_mut(id).expect("body");
    // The rings 3 to 5 of the ball, as `scene::build` selects and locks them.
    for (at, point) in part.mesh.co.iter_mut().enumerate() {
        if !(65..=160).contains(&at) {
            point[0] *= by;
        }
    }
}

#[test]
fn before_and_after_from_the_history_of_the_folder() {
    if !can_draw() {
        return;
    }

    let root = folder("states");
    let views = "--views front --size 400";
    let green = [30, 200, 60];

    let (sheet, record, ran) = picture(&root, "unchanged", &format!("--compare {views}"));
    assert_eq!(panes(&record), ["opened", "mesh"]);
    assert!(ran.out.contains("nothing has changed"), "{}", ran.out);
    assert_eq!(
        pane_of(&sheet, &record, 0).pixels,
        pane_of(&sheet, &record, 1).pixels
    );

    let ran = render(&root, &format!("--compare {views} --name again --json"));
    let answer: Value = serde_json::from_str(&ran.out).expect("one JSON");
    assert!(
        answer.to_string().contains("nothing has changed"),
        "{answer}"
    );

    step(&root, "widen the body", |model| stretch_body(model, 1.3));
    // A part that was not there, then the same part with a point more.
    let flag = |model: &mut Model, co: &[[f64; 3]]| {
        model.parts.retain(|part| part.name != "flag");
        let face = (0..co.len() as u32).collect();
        model.add_part("flag", Mesh::new(co.to_vec(), &[face]));
    };
    let corners = [
        [0.5, 0.0, 1.5],
        [0.9, 0.0, 1.5],
        [0.9, 0.0, 1.9],
        [0.5, 0.0, 1.9],
    ];
    step(&root, "add a flag", |model| flag(model, &corners[..3]));
    step(&root, "square the flag", |model| flag(model, &corners));

    let (sheet, record, _) = picture(&root, "both-states", &format!("--compare --last {views}"));
    assert_eq!(panes(&record), ["opened", "last", "mesh"]);
    let [made, widened, now] = [0, 1, 2].map(|at| pane_of(&sheet, &record, at).pixels);
    assert!(made != widened, "the first step shows");
    assert!(widened != now, "the second step shows");

    let (_, record, _) = picture(&root, "last", &format!("--last {views}"));
    assert_eq!(panes(&record), ["last", "mesh"]);

    // Marks made for the points as they were are written where those points are.
    let (sheet, record, _) = picture(
        &root,
        "old-marks",
        &format!("--marks check --compare {views}"),
    );
    assert!(count(&pane_of(&sheet, &record, 0), green) > 50, "on before");
    assert_eq!(count(&pane_of(&sheet, &record, 1), green), 0, "not on now");

    // What an earlier state does not have gets no number there, and nothing fails.
    picture(
        &root,
        "new-part",
        &format!("flag --ids all --compare {views}"),
    );
    picture(&root, "new-point", &format!("flag --ids 3 --last {views}"));

    for which in ["opened", "last"] {
        let (sheet, record, _) = picture(&root, which, &format!("--outline {which} {views}"));
        assert_eq!(panes(&record), ["mesh"]);
        assert!(count(&sheet, [255, 60, 60]) > 100, "the outline of {which}");
    }

    let (_, _, ran) = picture(
        &root,
        "dressed",
        &format!("--last --shading textured {views}"),
    );
    assert!(
        ran.out.contains("materials and pictures of now"),
        "{}",
        ran.out
    );
}

#[test]
fn a_picture_can_be_written_elsewhere() {
    if !can_draw() {
        return;
    }

    let root = folder("out");
    let ran = render(&root, "--out pictures/a.png --size 128 --json");
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(root.join("pictures/a.png").is_file());
    assert!(!root.join("work/views/view.png").exists());
    let reply: Value = serde_json::from_str(&ran.out).expect("JSON");
    assert!(reply.to_string().contains("a.png"), "{reply}");
}

// --------------------------------------------------------------------------------
/// What stays on the card from one picture to the next never wins over the
/// files of the folder.
// --------------------------------------------------------------------------------
#[test]
fn a_changed_picture_file_is_drawn_at_once() {
    if !can_draw() {
        return;
    }

    let root = folder("kept");
    let file = root.join("work/texture/coat_c.png");
    let drawn = |name: &str| picture(&root, name, "--shading textured --views front").0;
    let painted = fs::read(&file).expect("the picture of the coat");
    let first = drawn("first");

    let blue = Picture {
        width: 1,
        height: 1,
        channels: 3,
        pixels: vec![0, 0, 255],
    };
    fs::write(&file, blue.png().expect("a PNG")).expect("write");
    assert_ne!(drawn("blue").pixels, first.pixels);

    fs::write(&file, painted).expect("write");
    assert_eq!(drawn("painted").pixels, first.pixels);

    modelique_draw::release();
    assert_eq!(drawn("released").pixels, first.pixels);
}

// --------------------------------------------------------------------------------
/// The folder's v runs down, yet the bitangent has to reach the top of the
/// picture, also on a part placed mirrored.
// --------------------------------------------------------------------------------
#[test]
fn tangents_follow_the_pictures_of_the_folder() {
    // A square facing the front with its picture upright: (0, 0) at the top left.
    let co = vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
    ];
    let mut mesh = Mesh::new(co, &[vec![0, 1, 2, 3]]);
    mesh.uvs = vec![Uv {
        name: "uv".to_string(),
        at: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
    }];

    for mirror in [1.0, -1.0] {
        let mut model = Model::default();
        let id = model.add_part("square", mesh.clone());
        model.part_mut(id).expect("added").place.scale[0] = mirror;
        let shape = Shape::of(&model, |_| true, |_| (0, true));

        assert!(shape.without_tangents.is_empty());
        let mirror = mirror as f32;
        for (normal, tangent) in shape.normals.iter().zip(&shape.tangents) {
            let along = Vec3::new(tangent[0], tangent[1], tangent[2]);
            assert!(along.abs_diff_eq(Vec3::X * mirror, 1e-5), "{along}");
            let up = normal.cross(along) * tangent[3];
            assert!(up.abs_diff_eq(Vec3::Z, 1e-5), "{mirror}: {up}");
        }
    }
}

#[test]
fn a_small_face_far_from_the_origin_looks_its_own_way() {
    // A square of a centimetre facing up, where the coordinates of a map would put it, with its
    // picture turned so that u runs along +Y.
    let at = |x: f64, y: f64| [3e6 + x, 4e6 + y, -5e6];
    let co = [at(0.0, 0.0), at(0.01, 0.0), at(0.01, 0.01), at(0.0, 0.01)];
    let mut mesh = Mesh::new(co.to_vec(), &[vec![0, 1, 2, 3]]);
    mesh.uvs = vec![Uv {
        name: "uv".to_string(),
        at: vec![[0.0, 1.0], [0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
    }];

    let mut model = Model::default();
    model.add_part("square", mesh);
    let shape = Shape::of(&model, |_| true, |_| (0, true));

    assert_eq!(shape.normals, [Vec3::Z; 4]);
    for tangent in &shape.tangents {
        let along = Vec3::new(tangent[0], tangent[1], tangent[2]);
        assert!(along.abs_diff_eq(Vec3::Y, 1e-5), "{along}");
    }
}

// ----------------------------------------------------------------------
/// A bent quad is one face in solid shading, not its two triangles.
// ----------------------------------------------------------------------
#[test]
fn a_bent_face_is_one_colour_in_solid_shading() {
    let co = [
        [0.0, 0.0, 0.0],
        [2.0, 1.0, 0.0],
        [2.0, 0.0, 2.0],
        [0.0, 1.0, 2.0],
    ];
    let mut model = Model::default();
    model.add_part("bent", Mesh::new(co.to_vec(), &[vec![0, 1, 2, 3]]));
    let shape = Shape::of(&model, |_| true, |_| (0, false));
    let (_, texels, surfaces) = scene::in_memory();
    let light = Light {
        sun: [-0.35, -0.72, 0.6].into(),
        strength: 1.0,
        ambient: 0.4,
        shadows: false,
    };
    let mut camera = Camera::new(25.0, 20.0, 256);
    camera.frame(shape.points.iter().copied(), 0.1);

    let gpu = match open(Purpose::Drawing, Wanted::default()) {
        Ok(gpu) => gpu,
        Err(error) => {
            skip::missing(&error);
            return;
        }
    };
    let on_card: Vec<_> = texels
        .iter()
        .map(|picture| Arc::new(upload(&gpu, picture).expect("a picture on the card")))
        .collect();
    let mut stage =
        Stage::new(gpu, &shape, &surfaces, &on_card, &[], light, [28, 30, 38]).expect("prepare");
    let drawn = stage.draw(&camera, Shading::Solid, true).expect("draw");

    // The pixels well inside the face: those whose neighbours are all covered.
    let covered = |x: usize, y: usize| drawn.near[y * 256 + x] > -1e29;
    let mut colours = BTreeMap::new();
    for y in 2..254 {
        for x in 2..254 {
            if (y - 2..=y + 2).all(|y| (x - 2..=x + 2).all(|x| covered(x, y))) {
                let at = (y * 256 + x) * 4;
                *colours.entry(drawn.rgba[at..at + 3].to_vec()).or_insert(0) += 1;
            }
        }
    }
    assert_eq!(colours.len(), 1, "{colours:?}");
}

// --------------------------------------------------------------------------------
/// The same scene drawn by each way to the card comes out the same, but
/// for the last bit of a few borders.
// --------------------------------------------------------------------------------
#[test]
fn every_way_to_the_card_draws_alike() {
    let (model, texels, surfaces) = scene::in_memory();
    let shape = Shape::of(
        &model,
        |_| true,
        |name| {
            let at = name.map_or(0, |name| {
                scene::MATERIALS
                    .iter()
                    .position(|m| *m == name)
                    .expect("known")
                    + 1
            });
            (at, surfaces[at].textures[2].is_some())
        },
    );
    let light = Light {
        sun: [-0.35, -0.72, 0.6].into(),
        strength: 1.0,
        ambient: 0.4,
        shadows: true,
    };
    let mut camera = Camera::new(30.0, 20.0, 256);
    camera.frame(shape.points.iter().copied(), 0.1);

    let ways = [
        (None, false),
        (Some(Api::Dx12), false),
        (Some(Api::Vulkan), false),
        (None, true),
    ];
    let mut pictures: Vec<(String, Vec<u8>)> = Vec::new();
    for (api, software) in ways {
        if api == Some(Api::Dx12) && !cfg!(windows) {
            continue;
        }

        let wanted = Wanted {
            api,
            software,
            ..Default::default()
        };
        let gpu = match open(Purpose::Drawing, wanted) {
            Ok(gpu) => gpu,
            Err(error) => {
                skip::missing(&error);
                continue;
            }
        };
        assert!(!software || gpu.info().software);
        let name = format!("{} on {}", gpu.info().name, gpu.info().api);
        let on_card: Vec<_> = texels
            .iter()
            .map(|picture| Arc::new(upload(&gpu, picture).expect("a picture on the card")))
            .collect();
        let mut stage = Stage::new(gpu, &shape, &surfaces, &on_card, &[], light, [28, 30, 38])
            .expect("prepare");
        let drawn = stage.draw(&camera, Shading::Rendered, true).expect("draw");
        assert!(
            drawn.near.iter().any(|&near| near > -1e29),
            "{name}: nothing was drawn"
        );
        eprintln!("drawn by {name}");
        pictures.push((name, drawn.rgba));
    }

    for (name, other) in pictures.iter().skip(1) {
        let first = &pictures[0].1;
        let apart = first
            .iter()
            .zip(other)
            .filter(|(a, b)| a.abs_diff(**b) > 12)
            .count();
        assert!(
            apart < first.len() / 100,
            "{name}: {apart} bytes apart from {}",
            pictures[0].0
        );
    }
}

// --------------------------------------------------------------------------------
/// Builds the folder that the speed of `render` is measured on, with the
/// program built for release.
///
/// ```text
/// modelique render --work <folder>
///     --views front,back,side,left,45,135,225,315
/// ```
// --------------------------------------------------------------------------------
#[test]
#[ignore = "only for measuring speed"]
fn a_large_folder_for_timing() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("render-timing");
    // Left over from the run before; it is this test's own.
    drop(fs::remove_dir_all(&root));
    scene::build_big(&root);
    eprintln!("{}", root.display());
}

#[test]
fn an_earlier_pixel_names_the_same_place_later() {
    if !can_draw() {
        return;
    }

    let root = folder("frame");
    let frame = |record: &Value| {
        let pane = record["panes"]
            .as_array()
            .expect("panes")
            .last()
            .expect("a pane")
            .clone();
        (pane["center"].clone(), pane["size"].clone())
    };
    let views = "--yaw 35 --pitch 20 --size 400";
    let (_, made, _) = picture(&root, "made", views);

    step(&root, "narrow the body", |model| stretch_body(model, 0.6));

    // Framed with how the folder was made, whether or not that is drawn.
    let (_, after, _) = picture(&root, "after", views);
    assert_eq!(frame(&after), frame(&made));
    let (_, both, _) = picture(&root, "both", &format!("--compare {views}"));
    assert_eq!(frame(&both), frame(&made));
}

#[test]
fn a_picture_path_may_start_at_a_dot() {
    if !can_draw() {
        return;
    }

    let root = folder("dotted");
    let words = "body --views front --size 300 --shading textured";
    let (plain, _, _) = picture(&root, "plain", words);

    let materials = root.join("work/material");
    for entry in fs::read_dir(&materials).expect("materials") {
        let path = entry.expect("a material").path().join("material.toml");
        let text = fs::read_to_string(&path).expect("read");
        fs::write(&path, text.replace("\"texture/", "\"./texture/./")).expect("write");
    }

    let (dotted, _, ran) = picture(&root, "dotted", words);
    assert_eq!(plain.pixels, dotted.pixels, "{}{}", ran.out, ran.err);
}

// --------------------------------------------------------------------------------
/// Where the parts shown have no faces yet, the reference is still drawn
/// beside them, and alone they are drawn empty.
// --------------------------------------------------------------------------------
#[test]
fn an_empty_part_stands_beside_the_source() {
    if !can_draw() {
        return;
    }

    let root = folder("empty");
    step(&root, "add a part with nothing in it", |model| {
        model.add_part("bare", Mesh::new(Vec::new(), &[]));
    });

    for shading in ["solid", "textured", "raytraced"] {
        let words = format!("bare --on both --views front,right --size 300 --shading {shading}");
        let (_, record, _) = picture(&root, shading, &words);
        assert_eq!(panes(&record), ["source", "mesh", "source", "mesh"]);
    }

    let (_, record, _) = picture(&root, "alone", "bare --views front --size 200");
    assert_eq!(panes(&record), ["mesh"]);
}
