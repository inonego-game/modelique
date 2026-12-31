/* BLOCK_HEADER_BEGIN =======================================================================
File    : keep.rs
Updated : 2026-12-31

# Description
What the comb is told about a mesh, from the options and from what is kept: the parts to work on,
the breaks of a selection and the loose selections. And the command `mesh comb keep`.

# Notes and constraints
Breaks are kept with their selection. Loose selections are kept for the whole mesh: giving `--loose`
sets it on those that are named and takes it from all others, in every part that has one.
========================================================================= BLOCK_HEADER_END */

use modelique_core::command::{Args, Command, Touches};
use modelique_core::folder::Folder;
use modelique_core::run::{Context, Failure, Reply, work_folder};
use modelique_mesh::edit::Editing;
use modelique_mesh::working::{Choice, PART, Region, Working};

use crate::area::Area;
use crate::{BREAKS, LOOSE, NAME};

// ------------------------------------------------------------
/// `mesh comb keep`.
// ------------------------------------------------------------
pub(crate) const KEEP: Command = Command {
    name: "comb keep",
    about: "remember breaks and loose selections\n\
            --breaks are remembered for the selection that is named, --loose for the whole mesh. comb check and \
            comb tidy take what is remembered where the options are not given; without any breaks they take the \
            points where the lines of a rim meet.",
    words: &["[<name>]"],
    options: &[PART, BREAKS, LOOSE],
    touches: Touches::Changes,
    run,
};

// The names in a list with commas between them.
fn listed(text: &str) -> impl Iterator<Item = &str> {
    text.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

// The parts that the options choose. Selections named as loose have to be there. With `keeping`, their parts and
// those of the selections kept as loose so far are chosen too, so that what is kept can be changed there.
pub(crate) fn choice(
    folder: &Folder,
    args: &Args,
    region: Option<&str>,
    keeping: bool,
) -> Result<Choice, String> {
    let mut choice = Choice::of(args);
    choice.region = region.map(String::from);
    let Some(text) = args.get(LOOSE.name) else {
        return Ok(choice);
    };
    let selections = folder.read(|view| view.selections())?;
    let mut parts = Vec::new();
    for name in listed(text) {
        let found = selections.get(name).ok_or_else(|| {
            let known: Vec<&str> = selections.keys().map(String::as_str).collect();
            let known = match known.is_empty() {
                true => "none".into(),
                false => known.join(", "),
            };
            format!("no region '{name}'; selected: {known}")
        })?;
        parts.push(found.part.clone());
    }

    if keeping {
        let key = format!("{NAME}.loose");
        let kept = selections
            .values()
            .filter(|selection| selection.kept.get(&key).is_some_and(|loose| loose == true));
        parts.extend(kept.map(|selection| selection.part.clone()));
        choice.parts.extend(parts);
    }
    Ok(choice)
}

// Keep the loose selections that are given, and the breaks for the region, for the next time.
pub(crate) fn remember(
    edit: &mut Editing,
    args: &Args,
    region: Option<&str>,
) -> Result<(), String> {
    if let Some(text) = args.get(LOOSE.name) {
        let names: Vec<&str> = listed(text).collect();
        for name in &names {
            edit.region(name)?;
        }
        for (name, _) in edit.regions() {
            let named = names.contains(&name.as_str());
            if named != (edit.setting(NAME, &name, "loose") == true) {
                edit.set_setting(NAME, &name, "loose", named.into())?;
            }
        }
    }

    if let (Some(text), Some(name)) = (args.get(BREAKS.name), region) {
        edit.region(name)?;
        let points = edit.points(text)?;
        edit.set_point_setting(NAME, name, "breaks", &points)?;
    }
    Ok(())
}

// The area that the options name, with what is kept about it where they do not say.
pub(crate) fn area<'a>(working: &'a Working, args: &Args) -> Result<Area<'a>, String> {
    let margin = args.number("--margin")?;
    let given: Option<Vec<&str>> = args.get(LOOSE.name).map(|text| listed(text).collect());
    let loose = |name: &str| match &given {
        Some(names) => names.contains(&name),
        None => working.setting(NAME, name, "loose") == true,
    };
    let loose: Vec<Region> = working
        .regions()
        .into_iter()
        .filter(|(name, _)| loose(name))
        .map(|(_, region)| region)
        .collect();
    let breaks = args
        .get(BREAKS.name)
        .map(|text| working.points(text))
        .transpose()?;

    let Some(name) = args.get("--region") else {
        return Area::new(working, None, &breaks.unwrap_or_default(), &loose, margin);
    };
    let region = working.region(name)?;
    // The breaks given now, or those given before, or else the points where the lines of the rim meet.
    let breaks = breaks
        .or_else(|| working.point_setting(NAME, name, "breaks"))
        .unwrap_or_else(|| region.joints.clone());
    Area::new(working, Some(&region), &breaks, &loose, margin)
}

fn run(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let name = args.get("[<name>]");
    let (breaks, loose) = (args.get(BREAKS.name), args.get(LOOSE.name));
    if breaks.is_none() && loose.is_none() {
        return Err("say what to keep with --breaks or --loose".into());
    }
    if breaks.is_some() && name.is_none() {
        return Err("--breaks are kept for a selection; name it, as in comb keep opening".into());
    }

    let folder = work_folder(args, context)?;
    let mut choice = choice(&folder, args, name, true)?;
    // Nothing moves, so the other side of a symmetric part need not be read.
    choice.one_side = true;
    let mut edit = Editing::open(&folder, args.state()?, &choice, &mut |line| {
        context.notice(line)
    })?;
    remember(&mut edit, args, name)?;

    let mut reply = Reply::new();
    if let (Some(_), Some(name)) = (breaks, name) {
        let points = edit.point_setting(NAME, name, "breaks").unwrap_or_default();
        let points = edit.names(&points);
        let said = match points.is_empty() {
            true => "none".into(),
            false => points.join(", "),
        };
        reply.line(format!("breaks of {name}: {said}"));
        reply.set("breaks", points);
    }
    if loose.is_some() {
        let names: Vec<String> = edit
            .regions()
            .into_iter()
            .map(|(name, _)| name)
            .filter(|name| edit.setting(NAME, name, "loose") == true)
            .collect();
        let said = match names.is_empty() {
            true => "none".into(),
            false => names.join(", "),
        };
        reply.line(format!("loose: {said}"));
        reply.set("loose", names);
    }
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;
    reply.state(done.state);
    Ok(reply)
}
