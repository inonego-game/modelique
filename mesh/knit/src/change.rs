/* BLOCK_HEADER_BEGIN =======================================================================
File    : change.rs
Updated : 2026-12-31

# Description
The commands that change rows of faces that are there: `set` gives lines of the plan another
number of cells, and `add` puts rows in along them. How the mesh changes is worked out in `rows`
and `widen`; here the plan and all that was made from it go along.

# Notes and constraints
The plan and all that was made from it go along with the faces.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeSet, HashSet};

use modelique_mesh::edit::Editing;
use modelique_mesh::mesh::key;
use modelique_mesh::working::{Body, Region, Working};

use crate::plan::{self, Course, Part, Plan, Shape};
use crate::rows::{self, Asked, Done, Strand};
use crate::widen::{Widened, widen};
use crate::{NAME, count, kept_plan, line, made, numbers_of, renamed};

// ------------------------------------------------------------
/// The lines that get another number of cells.
// ------------------------------------------------------------
pub const CELLS: &str = "<line>=<n>...";

// ------------------------------------------------------------
/// The lines that get a row along them.
// ------------------------------------------------------------
pub const ALONG: &str = "<line>...";

// ======================================================================
/// The lines of a plan, each as it is there or why it is not.
// ======================================================================
type Strands = Vec<(String, Result<Strand, String>)>;

// ------------------------------------------------------------ the commands

// ----------------------------------------------------------------------
/// Give lines of the plan other numbers of cells: `<line>=<n>`.
// ----------------------------------------------------------------------
pub fn set(editing: &mut Editing, words: &[&str]) -> Result<Vec<String>, String> {
    let plan = kept_plan(editing)?;
    let mut strands = strands(editing, &plan);
    let mut asked: Vec<Asked> = Vec::new();
    for &word in words {
        let read = word
            .split_once('=')
            .and_then(|(name, cells)| Some((name, cells.parse().ok().filter(|&n| n > 0)?)));
        let (name, cells) =
            read.ok_or_else(|| format!("'{word}' is not <line>=<number of cells>"))?;
        let strand = find(&strands, name)?;
        if asked.iter().any(|asked| asked.strand == strand) {
            return Err(format!("{name} is asked for twice"));
        }
        if strands[strand].1.as_ref().is_ok_and(|strand| strand.half) {
            count::alike(name, cells)?;
        }
        asked.push(Asked { strand, cells });
    }
    if asked.is_empty() {
        return Err("knit set needs a line of the plan with a number of cells: <line>=<n>".into());
    }
    let wanted: Vec<String> = asked
        .iter()
        .map(|asked| strands[asked.strand].0.clone())
        .collect();
    if let Some((_, Err(why))) = strands
        .iter()
        .find(|(name, strand)| wanted.contains(name) && strand.is_err())
    {
        return Err(why.clone());
    }
    let before = Before::new(editing, &plan, &strands);
    // Lines that go nowhere are left out; the others only have to keep their numbers right.
    let mut kept = Vec::new();
    for (k, (_, strand)) in strands.drain(..).enumerate() {
        let Ok(strand) = strand else { continue };
        asked
            .iter_mut()
            .filter(|asked| asked.strand == k)
            .for_each(|asked| asked.strand = kept.len());
        kept.push(strand);
    }
    let named = named(editing, &plan, &kept);
    let done = rows::change(editing, kept, asked, named)?;

    let own = |strand: &Strand| {
        let (name, now) = (&strand.name, strand.cells());
        match before.cells(name) {
            Some(was) if was != now => format!("{name}: {was} to {now} cells"),
            _ => format!("{name} has {now} cells already"),
        }
    };
    let mut said: Vec<String> = done
        .strands
        .iter()
        .filter(|strand| wanted.contains(&strand.name))
        .map(own)
        .collect();
    said.extend(before.settle(editing, &plan, done, &wanted)?);
    Ok(said)
}

// ----------------------------------------------------------------------
/// Put a row of faces in along each of these lines of the plan.
// ----------------------------------------------------------------------
pub fn add(editing: &mut Editing, names: &[&str]) -> Result<Vec<String>, String> {
    let plan = kept_plan(editing)?;
    let mut now = strands(editing, &plan);
    let before = Before::new(editing, &plan, &now);
    let (mut said, mut remarks, mut faces) = (Vec::new(), Vec::new(), BTreeSet::new());
    if names.is_empty() {
        return Err("knit add needs a line of the plan to put a row along".into());
    }
    for &name in names {
        let k = find(&now, name)?;
        let count = editing.faces.len();
        let Widened {
            faces: own,
            turns,
            said: more,
        } = widen(editing, now[k].1.as_ref().map_err(String::clone)?)?;
        faces.extend(own);
        remarks.extend(more);
        let mut told = format!("{name}: {} new faces along it", editing.faces.len() - count);
        // Of two points that are each other's image one is enough.
        let turns: Vec<_> = turns
            .iter()
            .filter(|(v, _)| editing.twins[*v].is_none_or(|w| *v <= w))
            .collect();
        if !turns.is_empty() {
            let shown: Vec<String> = turns
                .iter()
                .map(|(v, edges)| format!("#{} ({edges} edges)", editing.number(*v)))
                .collect();
            let half = if editing.mirror.is_some() {
                " on one half"
            } else {
                ""
            };
            told += &format!(". Poles where it turns{half}: {}", shown.join(", "));
        }
        said.push(told);
        // The next line goes through the points that came since. The points of the plan keep their numbers.
        now = strands(editing, &plan);
    }
    remarks.extend(now.iter().filter_map(|(name, strand)| {
        let why = strand.as_ref().err()?;
        before
            .cells(name)
            .map(|_| format!("the line {name} can no longer be followed: {why}"))
    }));
    let done = Done {
        strands: now
            .into_iter()
            .filter_map(|(_, strand)| strand.ok())
            .collect(),
        numbers: (0..before.points).map(Some).collect(),
        faces: faces.into_iter().collect(),
        said: remarks,
    };
    said.extend(before.settle(editing, &plan, done, &[])?);
    Ok(said)
}

// ------------------------------------------------------------ what goes along

// ============================================================
/// What there was before the rows changed.
// ============================================================
struct Before {
    // ------------------------------------------------------------
    /// How many cells the lines that are there have.
    // ------------------------------------------------------------
    cells: Vec<(String, usize)>,
    bands: Vec<(String, Option<usize>)>,
    faces: usize,
    points: usize,
    numbers: Vec<u32>,
}

impl Before {
    fn new(working: &Working, plan: &Plan, strands: &Strands) -> Before {
        let there: Vec<&Strand> = strands
            .iter()
            .filter_map(|(_, strand)| strand.as_ref().ok())
            .collect();
        Before {
            cells: there
                .iter()
                .map(|strand| (strand.name.clone(), strand.cells()))
                .collect(),
            bands: bands(working, plan, there),
            faces: working.faces.len(),
            points: working.co.len(),
            numbers: numbers_of(working),
        }
    }

    fn cells(&self, line: &str) -> Option<usize> {
        self.cells
            .iter()
            .find(|(name, _)| name == line)
            .map(|(_, cells)| *cells)
    }

    // --------------------------------------------------------------------------------
    /// Write into the plan which numbers its points and how many cells its lines
    /// and bands have now, take the faces that are not as they were in among those
    /// that knit made, and tell about it. The cells of the lines `asked` were told
    /// already.
    // --------------------------------------------------------------------------------
    fn settle(
        &self,
        editing: &mut Editing,
        plan: &Plan,
        done: Done,
        asked: &[String],
    ) -> Result<Vec<String>, String> {
        let Done {
            strands,
            numbers: moved,
            faces,
            said: remarks,
        } = done;
        let old = editing.note(NAME, "plan").as_str().unwrap_or_default();
        let mut text = renamed(old, &self.numbers, &moved, editing).0;
        let (mut said, mut others) = (Vec::new(), Vec::new());
        for strand in &strands {
            let (name, now) = (&strand.name, strand.cells());
            let Some(was) = self.cells(name).filter(|&was| was != now) else {
                continue;
            };
            if !asked.contains(name) {
                others.push(format!("{name}: {was} to {now} cells"));
            }
            // The plan goes on saying what is there.
            if plan.line(name).is_some_and(|line| line.count == Some(was)) {
                text = plan::revalued(&text, name, "count", now);
            }
        }
        for ((name, was), (_, now)) in self.bands.iter().zip(bands(editing, plan, &strands)) {
            if let (Some(was), Some(now)) = (was, now)
                && *was != now
            {
                others.push(format!("{name}: {was} to {now} rows"));
                text = plan::revalued(&text, name, "rows", now);
            }
        }
        if !others.is_empty() {
            said.push(format!(
                "the same rows cross other lines of the plan: {}",
                others.join("; ")
            ));
        }
        if faces.is_empty() {
            return Ok(said);
        }
        editing.set_note(NAME, "plan", text.into())?;
        let every = made::all(editing);
        let mut all = editing.region(&every).unwrap_or_default();
        all.faces.extend(faces);
        all.faces.sort_unstable();
        all.faces.dedup();
        made::grow(editing, &every, all)?;

        let source = editing
            .kept_on()
            .map(|_| editing.triangles_of(Body::Source).len());
        let source = source.map_or(String::new(), |count| {
            format!("; the source has {count} triangles")
        });
        said.push(format!(
            "{} faces before, {} now{source}",
            self.faces,
            editing.faces.len()
        ));
        said.extend(remarks);
        let gone = self
            .numbers
            .iter()
            .zip(&moved)
            .any(|(&number, to)| to.is_none_or(|w| editing.number(w) != number));
        if gone {
            said.push("some points are gone; those in the plan were changed with them".into());
        }
        Ok(said)
    }
}

// ------------------------------------------------------------ what the plan has there

fn find(strands: &Strands, name: &str) -> Result<usize, String> {
    strands
        .iter()
        .position(|strand| strand.0 == name)
        .ok_or_else(|| {
            let names: Vec<&str> = strands.iter().map(|strand| strand.0.as_str()).collect();
            format!("the plan has no line {name}; it has: {}", names.join(", "))
        })
}

fn strands(working: &Working, plan: &Plan) -> Strands {
    let one = |name: &String| {
        if let Some(Course::Mesh { points, closed }) = plan.line(name).map(|line| &line.course) {
            let points =
                line::on_mesh(working, points, *closed).map_err(|e| format!("line {name}: {e}"))?;
            return Ok(Strand {
                name: name.clone(),
                points,
                closed: *closed,
                half: false,
            });
        }
        let region = if made::has_line(working, name)? {
            working.region(name)?
        } else {
            Region::default()
        };
        if region.rim.is_empty() {
            return Err(format!(
                "{name} is not made yet, or not all of it; say in the plan how many cells it gets"
            ));
        }
        // Of a line that is cut around both halves one half is made, from the middle to the middle.
        let ends = [region.rim[0], region.rim[region.rim.len() - 1]];
        let middle = ends.iter().all(|&v| working.twins[v] == Some(v));
        let half = !region.closed
            && middle
            && matches!(plan.line(name).map(|line| &line.course), Some(Course::Cut));
        Ok(Strand {
            name: name.clone(),
            points: region.rim,
            closed: region.closed,
            half,
        })
    };
    plan.all_lines()
        .into_iter()
        .map(|name| (name.clone(), one(&name)))
        .collect()
}

// --------------------------------------------------------------------------------
/// Bands whose rows the plan counts, with how many there are where that is the
/// same all along the band.
// --------------------------------------------------------------------------------
fn bands<'a>(
    working: &Working,
    plan: &Plan,
    strands: impl IntoIterator<Item = &'a Strand>,
) -> Vec<(String, Option<usize>)> {
    let strands: Vec<&Strand> = strands.into_iter().collect();
    let one = |part: &Part| {
        let Shape::Band {
            line,
            rows: Some(_),
            ..
        } = &part.shape
        else {
            return None;
        };
        let line = strands.iter().find(|strand| strand.name == *line);
        let rows =
            line.and_then(|line| rows(working, line, &working.region(&part.name).ok()?.faces));
        Some((part.name.clone(), rows))
    };
    plan.parts.iter().filter_map(one).collect()
}

// --------------------------------------------------------------------------------
/// How many of these faces lie in a row from each cell of a line, if they are
/// as many everywhere.
// --------------------------------------------------------------------------------
fn rows(working: &Working, line: &Strand, faces: &[usize]) -> Option<usize> {
    let these: HashSet<usize> = faces.iter().copied().collect();
    let mesh = &working.mesh;
    let from = |(a, b): (usize, usize)| {
        let (mut edge, mut before) = ((a, b), None);
        let mut seen = HashSet::new();
        while let Some(&f) = mesh
            .faces_at(edge.0, edge.1)
            .iter()
            .find(|&&f| these.contains(&f) && Some(f) != before && seen.insert(f))
        {
            let face = &mesh.faces[f];
            let i = (0..face.len())
                .find(|&i| key(face[i], face[(i + 1) % face.len()]) == key(edge.0, edge.1))?;
            (edge, before) = (
                (face[(i + 2) % face.len()], face[(i + 3) % face.len()]),
                Some(f),
            );
        }
        Some(seen.len()).filter(|&count| count > 0)
    };
    // The other half of a line that goes over both has no faces of the band on it.
    let mut counts = line.edges().into_iter().filter_map(from);
    let first = counts.next()?;
    counts.all(|count| count == first).then_some(first)
}

// ----------------------------------------------------------------------
/// The points that the plan and what is made from it go by.
// ----------------------------------------------------------------------
fn named(working: &Working, plan: &Plan, strands: &[Strand]) -> Vec<usize> {
    let mut named: HashSet<usize> = plan
        .of_mesh()
        .into_iter()
        .filter(|&v| v < working.co.len())
        .collect();
    for strand in strands.iter().filter(|strand| !strand.closed) {
        named.extend(
            [strand.points.first(), strand.points.last()]
                .into_iter()
                .flatten(),
        );
    }
    let parts = plan
        .parts
        .iter()
        .filter(|part| working.region(&part.name).is_ok());
    named.extend(parts.flat_map(|part| made::seats(working, &part.name)));
    let mut named: Vec<usize> = named.into_iter().collect();
    named.sort_unstable();
    named
}
