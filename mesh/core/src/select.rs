/* BLOCK_HEADER_BEGIN =======================================================================
File    : select.rs
Updated : 2026-12-31

# Description
`mesh select`, `list`, `lock` and `unlock`: naming parts of a mesh along a rim, around points, by
material, whole or point by point, and keeping them as they are.

# Notes and constraints
A name belongs to one part. A material or whole selection over several chosen parts gets the name
`<name>.<part>` in each. A selection holds only the side that was picked; its lock counts for the
twins too.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeSet, HashSet};

use serde_json::{Value, json};

use modelique_core::command::{Args, Command, Opt, Touches};
use modelique_core::model::Model;
use modelique_core::run::{Context, Failure, Reply, work_folder};
use modelique_core::select::{POINTS, Selection, Selections};
use modelique_core::symmetry::Symmetry;

use crate::edit::Editing;
use crate::mesh::{Edge, Mesh, key, steps};
use crate::vec3::distance;
use crate::working::{Choice, PART, Region, Working};

// Lines of a rim that end this many edges apart still meet.
const REACH: usize = 3;

// The options that say what to select; one of them is given.
const WAYS: [&str; 5] = ["--loop", "--around", "--material", "--whole", "--points"];

const fn option(
    name: &'static str,
    value: &'static str,
    default: &'static str,
    about: &'static str,
) -> Opt {
    Opt {
        name,
        value,
        default,
        about,
    }
}

// ----------------------------------------------------------------------
/// `mesh select`.
// ----------------------------------------------------------------------
pub(crate) const SELECT: Command = Command {
    name: "select",
    about: "name a selection\n\
            With one of --loop, --around, --material, --whole and --points. --loop takes an edge of a rim, where \
            the surface turns inside; if the rim stops at corners, one edge of each part of it: 'a,b;c,d'. \
            Selecting a name again, or --remove, drops its lock and what was kept about it.",
    words: &["<name>"],
    options: &[
        option("--loop", "<a,b>", "", "along the rim through this edge"),
        option("--around", "<points>", "", "the faces around these points"),
        option("--material", "<name>", "", "the faces with this material"),
        option("--whole", "", "", "all faces of the parts"),
        option("--points", "<points>", "", "just these points"),
        option(
            "--rings",
            "<n>",
            "4",
            "rows of faces beside the rim or around the points",
        ),
        option("--remove", "", "", "drop the name instead"),
        PART,
    ],
    touches: Touches::Changes,
    run: select,
};

// ----------------------------------------------------------------------
/// `mesh list`.
// ----------------------------------------------------------------------
pub(crate) const LIST: Command = Command {
    name: "list",
    about: "the selections, which are locked, and the settings kept for them",
    words: &[],
    options: &[],
    touches: Touches::Reads,
    run: list,
};

// ----------------------------------------------------------------------
/// `mesh lock`.
// ----------------------------------------------------------------------
pub(crate) const LOCK: Command = Command {
    name: "lock",
    about: "let no command change these selections: a,b",
    words: &["<names>"],
    options: &[],
    touches: Touches::Changes,
    run: lock,
};

// ----------------------------------------------------------------------
/// `mesh unlock`.
// ----------------------------------------------------------------------
pub(crate) const UNLOCK: Command = Command {
    name: "unlock",
    about: "open these selections again: a,b",
    words: &["<names>"],
    options: &[],
    touches: Touches::Changes,
    run: unlock,
};

// region: naming

fn select(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let name = args.need("<name>")?;
    let given: Vec<&str> = WAYS.into_iter().filter(|way| args.has(way)).collect();
    let remove = args.has("--remove");
    if remove && !given.is_empty() {
        return Err("--remove goes with none of the ways to select".into());
    }
    let way = match (remove, given.as_slice()) {
        (true, _) => "--remove",
        (false, &[way]) => way,
        _ => {
            return Err(format!("say what to select with one of {}", WAYS.join(", ")).into());
        }
    };
    if args.has("--rings") && !["--loop", "--around"].contains(&way) {
        return Err(format!("--rings goes with --loop and --around, not with {way}").into());
    }
    let rows: usize = args.number("--rings")?;

    let mut choice = Choice::of(args);
    // Naming changes one side only; its lock counts for the twins without their parts being read.
    choice.one_side = true;
    // A name that is dropped says itself which part it is of.
    choice.region = remove.then(|| name.to_string());
    let folder = work_folder(args, context)?;
    let mut edit = Editing::open(&folder, args.state()?, &choice, &mut |line| {
        context.notice(line)
    })?;

    let mut reply = Reply::new();
    let mut lost = Vec::new();
    let mut made: Vec<(String, Region)> = Vec::new();
    if remove {
        lost = edit.set_region(name, None)?;
        reply.line(format!("removed {name}"));
    } else {
        let mut region = Region::default();
        match way {
            "--loop" => {
                let (rim, closed, joints) = rim(&edit, args.need(way)?)?;
                let [first, second] =
                    sides(&edit.mesh, &rim, closed).map(|side| edit.mesh.grow(&rim, &side, rows));
                region.faces = chosen(first.iter().zip(&second).map(|(a, b)| a | b));
                region.other_side = chosen(first.iter().zip(&second).map(|(a, b)| !a & b));
                (region.rim, region.closed, region.joints) = (rim, closed, joints);
                reply.line(format!(
                    "rim points in order: {}",
                    edit.names(&region.rim).join(", ")
                ));
            }
            "--around" => {
                region.points = edit.points(args.need(way)?)?;
                let all = vec![true; edit.mesh.faces.len()];
                region.faces = chosen(edit.mesh.grow(&region.points, &all, rows).into_iter());
            }
            "--points" => {
                region.points = edit.points(args.need(way)?)?;
                let inside: HashSet<usize> = region.points.iter().copied().collect();
                let faces = edit.mesh.faces.iter();
                region.faces = chosen(faces.map(|face| face.iter().all(|v| inside.contains(v))));
            }
            _ => {
                made = of_parts(&edit, name, args)?;
            }
        }
        if made.is_empty() {
            if region.faces.is_empty() && region.points.is_empty() {
                let why = match region.rim.is_empty() {
                    true => "the selection is empty",
                    false => "--rings 0 takes no faces beside the rim; give 1 or more",
                };
                return Err(why.into());
            }
            made.push((name.to_string(), region));
        }
    }

    let mut selections = Vec::new();
    for (name, region) in &made {
        lost.extend(edit.set_region(name, Some(region))?);
        reply.line(describe(&edit, name, region));
        selections.push(json!({
            "name": name, "faces": region.faces.len(), "points": edit.names(&region.points),
            "rim": edit.names(&region.rim), "closed": region.closed,
        }));
    }
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;

    for line in &lost {
        reply.line(line.clone());
    }
    reply.set("selections", selections);
    reply.set("lost", lost);
    reply.state(done.state);
    Ok(reply)
}

// The places of the faces that are chosen.
fn chosen(faces: impl Iterator<Item = bool>) -> Vec<usize> {
    let numbered = faces.enumerate();
    numbered.filter(|(_, is)| *is).map(|(f, _)| f).collect()
}

// The selections by material or of the whole parts: one for each part that has such faces.
fn of_parts(working: &Working, name: &str, args: &Args) -> Result<Vec<(String, Region)>, String> {
    let material = args.get("--material");
    let faces = 0..working.mesh.faces.len();
    let found: Vec<usize> = faces
        .filter(|&f| material.is_none_or(|material| working.material(f) == material))
        .collect();
    if found.is_empty() {
        let Some(material) = material else {
            return Err("the parts have no faces to select".into());
        };
        let parts = working.parts().iter();
        let known: BTreeSet<&str> = parts
            .filter_map(|chosen| working.data().model.part(chosen.id))
            .flat_map(|part| part.materials.iter().map(String::as_str))
            .collect();
        let known = known.into_iter().collect::<Vec<_>>().join(", ");
        return Err(format!(
            "no face has the material '{material}'; materials: {known}"
        ));
    }

    let mut out = Vec::new();
    for (p, chosen) in working.parts().iter().enumerate() {
        let faces: Vec<usize> = found
            .iter()
            .copied()
            .filter(|&f| working.face_seat(f).part == p)
            .collect();
        if !faces.is_empty() {
            let region = Region {
                faces,
                ..Region::default()
            };
            out.push((chosen.name.clone(), region));
        }
    }
    match out.len() {
        1 => out[0].0 = name.to_string(),
        _ => out
            .iter_mut()
            .for_each(|found| found.0 = format!("{name}.{}", found.0)),
    }
    Ok(out)
}

fn describe(working: &Working, name: &str, region: &Region) -> String {
    let mut text = format!("{name}: {} faces", region.faces.len());
    if !region.rim.is_empty() {
        let shape = if region.closed { "closed" } else { "open" };
        text += &format!(", rim of {} points ({shape})", region.rim.len());
        if !region.joints.is_empty() {
            let joints = working.names(&region.joints).join(", ");
            text += &format!(", parts meet at {joints}");
        }
    } else if region.faces.is_empty() {
        text += &format!(", {} points", region.points.len());
    }
    text
}

// endregion: naming

// region: list and locks

fn list(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let folder = work_folder(args, context)?;
    let (state, model, selections) =
        folder.read(|view| Ok((view.state(), view.load_model()?, view.selections()?)))?;
    let several = model()?.parts.len() > 1;

    let mut reply = Reply::new();
    let mut listed = Vec::new();
    for (name, selection) in &selections {
        let mut line = format!("{name}: {} faces", selection.faces.len());
        if !selection.rim.is_empty() {
            let shape = if selection.closed { "closed" } else { "open" };
            line += &format!(", rim of {} points ({shape})", selection.rim.len());
            if !selection.joints.is_empty() {
                line += &format!(", parts meet at {:?}", selection.joints);
            }
        } else if selection.faces.is_empty() {
            line += &format!(", {} points", selection.points.len());
        }
        if several {
            line += &format!(", of part {}", selection.part);
        }
        if selection.locked {
            line += " - locked";
        }
        reply.line(line);
        for (section, kept) in settings(selection) {
            reply.line(format!("  {section}: {}", kept.join(", ")));
        }
        listed.push(json!({
            "name": name, "part": selection.part, "faces": selection.faces.len(),
            "rim": selection.rim, "closed": selection.closed, "points": selection.points,
            "locked": selection.locked, "kept": selection.kept,
        }));
    }
    if selections.is_empty() {
        reply.line("nothing selected yet");
    }
    reply.set("selections", listed);
    reply.state(state);
    Ok(reply)
}

// What is kept about a selection, part of the section by part, as name=value.
fn settings(selection: &Selection) -> Vec<(&str, Vec<String>)> {
    let mut out: Vec<(&str, Vec<String>)> = Vec::new();
    for (key, value) in &selection.kept {
        let (section, name) = key.split_once('.').unwrap_or(("", key));
        let value: &Value = value.get(POINTS).unwrap_or(value);
        let text = format!("{name}={value}");
        match out.iter_mut().find(|found| found.0 == section) {
            Some(found) => found.1.push(text),
            None => out.push((section, vec![text])),
        }
    }
    out
}

fn lock(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    set_locks(args, context, true)
}

fn unlock(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    set_locks(args, context, false)
}

// The points that a selection holds, by part number and point number.
fn held(model: &Model, selection: &Selection) -> BTreeSet<(u32, u32)> {
    let Some(part) = model.part_named(&selection.part) else {
        return BTreeSet::new();
    };
    let covered = selection.covered(&part.mesh);
    let numbers = part.mesh.point_id.iter().zip(covered);
    numbers
        .filter(|(_, covered)| *covered)
        .map(|(&number, _)| (part.id(), number))
        .collect()
}

// The same points with their twins, which a lock holds too.
fn with_twins(symmetry: &Symmetry, points: BTreeSet<(u32, u32)>) -> BTreeSet<(u32, u32)> {
    let twins: Vec<_> = points
        .iter()
        .filter_map(|&(part, number)| symmetry.twin(part, number))
        .collect();
    points.into_iter().chain(twins).collect()
}

fn known(selections: &Selections) -> String {
    let names: Vec<&str> = selections.keys().map(String::as_str).collect();
    match names.is_empty() {
        true => "none".into(),
        false => names.join(", "),
    }
}

fn set_locks(args: &Args, context: &mut Context, locked: bool) -> Result<Reply, Failure> {
    let names: Vec<&str> = args
        .need("<names>")?
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    if names.is_empty() {
        return Err("say which selections, as in a,b".into());
    }

    // Nothing of a mesh is computed, so the parts need not be read as one, and may stand any way.
    let folder = work_folder(args, context)?;
    let mut edit = folder.edit(args.state()?, &mut |line| context.notice(line))?;
    let (model, symmetry) = (edit.model()?, edit.symmetry()?);
    let mut selections = edit.selections()?;
    let mut already = Vec::new();
    for &name in &names {
        let shown = known(&selections);
        let selection = selections
            .get_mut(name)
            .ok_or_else(|| format!("no region '{name}'; selected: {shown}"))?;
        already.push(selection.locked == locked);
        selection.locked = locked;
    }
    edit.put_selections(&selections)?;
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;

    let locks = || selections.iter().filter(|(_, selection)| selection.locked);
    let all: BTreeSet<(u32, u32)> = locks()
        .flat_map(|(_, selection)| with_twins(&symmetry, held(&model, selection)))
        .collect();
    let word = if locked { "locked" } else { "unlocked" };
    let mut reply = Reply::new();
    let mut told = Vec::new();
    for (&name, already) in names.iter().zip(already) {
        let points = held(&model, &selections[name]);
        let already = if already { "already " } else { "" };
        reply.line(format!("{already}{word} {name}: {} points", points.len()));
        told.push(json!({"name": name, "points": points.len()}));

        let still: Vec<_> = points.iter().filter(|point| all.contains(point)).collect();
        if !locked && !still.is_empty() {
            let others: Vec<&str> = locks()
                .filter(|(_, selection)| {
                    let other = with_twins(&symmetry, held(&model, selection));
                    !other.is_disjoint(&points)
                })
                .map(|(name, _)| name.as_str())
                .collect();
            reply.line(format!(
                "  {} of them stay locked by {}",
                still.len(),
                others.join(", ")
            ));
        }
    }
    let twins = match symmetry.parts().next() {
        Some(_) => ", twins included",
        None => "",
    };
    reply.line(format!("{} points are locked in all{twins}", all.len()));
    reply.set("selections", told);
    reply.set("locked_points", all.len());
    reply.state(done.state);
    Ok(reply)
}

// endregion: list and locks

// region: rims

// The loop around an edge that a line crossing itself forms, from the point where it crosses.
fn own_loop(line: &[usize], closed: bool, edge: Edge) -> Option<Vec<usize>> {
    // Twice around, so that no loop is cut where a closed line starts.
    let around = if closed {
        line.repeat(2)
    } else {
        line.to_vec()
    };
    let mut loops = Vec::new();
    for (start, v) in around.iter().enumerate() {
        if let Some(count) = around[start + 1..].iter().position(|w| w == v) {
            loops.push(&around[start..=start + 1 + count]);
        }
    }
    let on = |own: &&[usize]| own.windows(2).any(|pair| key(pair[0], pair[1]) == edge);
    let simple = |own: &&[usize]| own[1..].iter().collect::<HashSet<_>>().len() == own.len() - 1;
    let own = loops
        .into_iter()
        .filter(on)
        .filter(simple)
        .min_by_key(|own| own.len())?;
    Some(own[..own.len() - 1].to_vec())
}

// The rim through edges written as 'a,b;c,d': its points, whether it closes and where separate lines
// meet. Each edge gives a whole line; lines that end close to each other are joined.
fn rim(working: &Working, text: &str) -> Result<(Vec<usize>, bool, Vec<usize>), String> {
    let parts: Vec<&str> = text.split(';').collect();
    let mut lines = Vec::new();
    for part in &parts {
        let &[a, b] = working.points(part)?.as_slice() else {
            return Err("--loop takes edges written as two points: 'a,b' or 'a,b;c,d'".into());
        };
        let (line, closed) = working.mesh.line(a, b).ok_or_else(|| {
            format!(
                "{} and {} do not share an edge",
                working.name(a),
                working.name(b)
            )
        })?;
        let whole = line.iter().collect::<HashSet<_>>().len() == line.len();
        let own = match whole {
            true => closed.then(|| line.clone()),
            false => own_loop(&line, closed, key(a, b)),
        };
        match own {
            Some(_) if parts.len() > 1 => {
                return Err(format!(
                    "edge {part} is already a closed loop; give it alone"
                ));
            }
            Some(own) => {
                let joints = if whole { Vec::new() } else { vec![own[0]] };
                return Ok((own, true, joints));
            }
            None if !whole => {
                return Err(format!(
                    "the line through edge {part} crosses itself further on, so it is no rim; use --around for an \
                     area"
                ));
            }
            None => {}
        }
        let same = |line: &Vec<usize>| {
            steps(line, false)
                .iter()
                .any(|&(c, d)| key(a, b) == key(c, d))
        };
        if lines.iter().any(same) {
            return Err(format!(
                "edge {part} is on the same part of the rim as one before it; give one of each part"
            ));
        }
        lines.push(line);
    }

    let (mut rim, mut joints) = (lines.remove(0), Vec::new());
    while !lines.is_empty() {
        let end = rim[rim.len() - 1];
        let mut choices = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            for other in [line.clone(), line.iter().rev().copied().collect()] {
                let used: Vec<usize> = rim.iter().chain(&other).copied().collect();
                if let Some(bridge) = bridge(working, end, other[0], &used) {
                    choices.push((i, other, bridge));
                }
            }
        }
        let nearest = choices.into_iter().min_by_key(|choice| choice.2.len());
        let (i, other, bridge) = nearest.ok_or_else(|| {
            let left: Vec<_> = lines.iter().map(|line| working.names(line)).collect();
            format!(
                "the lines do not meet; rim so far: {:?}, left over: {left:?}",
                working.names(&rim)
            )
        })?;
        joints.push(middle(end, &bridge, other[0]));
        rim.extend(bridge);
        rim.extend(&other[usize::from(end == other[0])..]);
        lines.remove(i);
    }

    let (start, end) = (rim[0], rim[rim.len() - 1]);
    if start == end {
        rim.pop();
        joints.push(start);
        return Ok((rim, true, joints));
    }
    match bridge(working, end, start, &rim).filter(|_| rim.len() > 2) {
        None => Ok((rim, false, joints)),
        Some(back) => {
            joints.push(middle(end, &back, start));
            rim.extend(back);
            Ok((rim, true, joints))
        }
    }
}

// The middle point of the way from a over the bridge to b.
fn middle(a: usize, bridge: &[usize], b: usize) -> usize {
    let mut path = vec![a];
    path.extend(bridge);
    if a != b {
        path.push(b);
    }
    path[path.len() / 2]
}

// The points strictly between a and b on the way with the fewest edges, the shortest of those, or None.
fn bridge(working: &Working, a: usize, b: usize, used: &[usize]) -> Option<Vec<usize>> {
    if a == b {
        return Some(Vec::new());
    }
    let mut paths = vec![(0.0, vec![a])];
    for _ in 0..REACH {
        let (mut longer, mut found) = (Vec::new(), Vec::new());
        for (length, path) in &paths {
            let at = path[path.len() - 1];
            for &w in &working.mesh.neighbors[at] {
                let total = length + distance(working.co[w], working.co[at]);
                if w == b {
                    found.push((total, path[1..].to_vec()));
                } else if !used.contains(&w) && !path.contains(&w) {
                    longer.push((total, [path.as_slice(), &[w]].concat()));
                }
            }
        }
        if !found.is_empty() {
            let shortest = found.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
            return shortest.map(|found| found.1);
        }
        paths = longer;
    }
    None
}

// The faces on the two sides of a rim. Found from connectivity alone, so it does not matter how the
// wall behind the rim is folded, from where it is seen or in which order the rim is listed.
fn sides(mesh: &Mesh, rim: &[usize], closed: bool) -> [Vec<bool>; 2] {
    let along = steps(rim, closed);
    let wall: HashSet<Edge> = along.iter().map(|&(a, b)| key(a, b)).collect();
    let mut seeds = [Vec::new(), Vec::new()];
    let mut previous = None;
    for (a, b) in along {
        let mut faces = mesh.faces_at(a, b).to_vec();
        faces.sort_unstable();
        if let Some(previous) = previous {
            let same_side = around(mesh, a, previous, &wall);
            faces.sort_by_key(|f| !same_side.contains(f));
        }
        seeds
            .iter_mut()
            .zip(&faces)
            .for_each(|(seeds, &face)| seeds.push(face));
        previous = faces.first().copied();
    }
    [
        flood(mesh, &seeds[0], &seeds[1], &wall),
        flood(mesh, &seeds[1], &seeds[0], &wall),
    ]
}

// The faces around a point that are reached from the first one without crossing the wall.
fn around(mesh: &Mesh, v: usize, first: usize, wall: &HashSet<Edge>) -> Vec<usize> {
    let mut found = vec![first];
    let mut next = 0;
    while next < found.len() {
        let spokes = steps(&mesh.faces[found[next]], true);
        let spokes = spokes.into_iter().filter(|&(a, b)| a == v || b == v);
        for (a, b) in spokes.filter(|&(a, b)| !wall.contains(&key(a, b))) {
            for &g in mesh.faces_at(a, b) {
                if !found.contains(&g) {
                    found.push(g);
                }
            }
        }
        next += 1;
    }
    found
}

// All faces reached from the seeds without crossing the wall or entering the seeds of the other side.
fn flood(mesh: &Mesh, seeds: &[usize], other: &[usize], wall: &HashSet<Edge>) -> Vec<bool> {
    let mut seen = vec![false; mesh.faces.len()];
    seeds.iter().for_each(|&f| seen[f] = true);
    let mut todo = seeds.to_vec();
    while let Some(f) = todo.pop() {
        let edges = steps(&mesh.faces[f], true).into_iter();
        for (a, b) in edges.filter(|&(a, b)| !wall.contains(&key(a, b))) {
            for &g in mesh.faces_at(a, b) {
                if !seen[g] && !other.contains(&g) {
                    seen[g] = true;
                    todo.push(g);
                }
            }
        }
    }
    seen
}

// endregion: rims
