/* BLOCK_HEADER_BEGIN =======================================================================
File    : plan.rs
Updated : 2026-12-31

# Description
The plan: the points, lines, regions and bands that the user wrote down. It says where faces
shall go and how they are joined, but not where its points are; these are picked in pictures.
```text faces  3000 point  a b            middle            in the plane between the two halves
point  s1 s2          on ring           somewhere on that line line   edge           a c* b
count 8   through these points; it may turn sharply at c line   hole           p q r s  closed
line   ring           cut               around, where a plane cuts the source line   old
#335 #369         a line that the mesh has, by the numbers of points region front          a* c
b* q* s*     four sides; with more than four points a * marks the corners region small
a c q s  finer 2 band   between        ring edge  rows 2 band   strip          edge  width 0.02
toward x ```  The other side of the band `strip` is the line `strip.end`, and what is across
from the point a there is `a.strip`.

# Notes and constraints
Text in, text out: nothing here knows of a mesh beside the numbers that the plan names.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeSet, HashMap, HashSet};

use modelique_mesh::mesh::steps;

use crate::NAME;

// ============================================================
/// What a point of the plan is told beside its place.
// ============================================================
#[derive(Clone, Default)]
struct Point {
    middle: bool,
    on: Option<String>,
}

// ============================================================
/// How a line goes.
// ============================================================
pub enum Course {
    // ------------------------------------------------------------
    /// Through points, those of `sharp` with a corner.
    // ------------------------------------------------------------
    Through {
        points: Vec<String>,
        sharp: Vec<String>,
        closed: bool,
    },

    // ------------------------------------------------------------
    /// Around, where a plane cuts the source.
    // ------------------------------------------------------------
    Cut,

    // ------------------------------------------------------------
    /// Along edges that the mesh has.
    // ------------------------------------------------------------
    Mesh { points: Vec<String>, closed: bool },
}

// ============================================================
/// A line of the plan.
// ============================================================
pub struct Line {
    // ------------------------------------------------------------
    /// Its name.
    // ------------------------------------------------------------
    pub name: String,

    // ------------------------------------------------------------
    /// How it goes.
    // ------------------------------------------------------------
    pub course: Course,

    // ------------------------------------------------------------
    /// How many cells it has; one that is cut, all around.
    // ------------------------------------------------------------
    pub count: Option<usize>,
}

// ============================================================
/// What a part is.
// ============================================================
pub enum Shape {
    // ----------------------------------------------------------------------
    /// The points around it, and which of them are its corners.
    // ----------------------------------------------------------------------
    Region {
        points: Vec<String>,
        corners: [usize; 4],
        finer: f64,
    },

    // ------------------------------------------------------------
    /// Between two lines, or from one so far to a side.
    // ------------------------------------------------------------
    Band {
        line: String,
        other: Option<String>,
        rows: Option<usize>,
        width: Option<f64>,
        toward: Option<String>,
    },
}

// ============================================================
/// Something to fill with faces.
// ============================================================
pub struct Part {
    // ------------------------------------------------------------
    /// Its name.
    // ------------------------------------------------------------
    pub name: String,

    // ------------------------------------------------------------
    /// What it is.
    // ------------------------------------------------------------
    pub shape: Shape,
}

// ============================================================
/// A plan as it was read.
// ============================================================
pub struct Plan {
    // ------------------------------------------------------------
    /// How many faces all of it shall have.
    // ------------------------------------------------------------
    pub faces: Option<usize>,

    // --------------------------------------------------------------------------------
    /// In the order they are first named; those of the mesh and of bands are left
    /// out.
    // --------------------------------------------------------------------------------
    names: Vec<String>,
    points: HashMap<String, Point>,

    // ------------------------------------------------------------
    /// Its lines.
    // ------------------------------------------------------------
    pub lines: Vec<Line>,

    // ------------------------------------------------------------
    /// Its regions and bands.
    // ------------------------------------------------------------
    pub parts: Vec<Part>,
}

// ------------------------------------------------------------
/// The number of a point of the mesh, written as #12.
// ------------------------------------------------------------
pub fn number(name: &str) -> Option<usize> {
    name.strip_prefix('#')?.parse().ok()
}

// ------------------------------------------------------------
/// The line on the other side of a band.
// ------------------------------------------------------------
pub fn end_of(band: &str) -> String {
    format!("{band}.end")
}

// ------------------------------------------------------------
/// The point of that line across from one.
// ------------------------------------------------------------
pub fn across(point: &str, band: &str) -> String {
    format!("{point}.{band}")
}

// --------------------------------------------------------------------------------
/// The words of a row up to a comment. `#` before a number is a point of the
/// mesh.
// --------------------------------------------------------------------------------
fn words(row: &str) -> Vec<&str> {
    let comment =
        |word: &&str| word.starts_with('#') && number(word.trim_end_matches('*')).is_none();
    let words: Vec<&str> = row
        .split_whitespace()
        .take_while(|word| !comment(word))
        .collect();
    if words.first().is_some_and(|word| word.starts_with('#')) {
        Vec::new()
    } else {
        words
    }
}

// ================================================================================
/// A row without its first word: names, options with a value and options
/// without.
// ================================================================================
struct Row<'a> {
    names: Vec<&'a str>,
    given: HashMap<&'a str, &'a str>,
}

impl<'a> Row<'a> {
    fn read(words: &[&'a str], valued: &[&str], plain: &[&str]) -> Result<Row<'a>, String> {
        let mut row = Row {
            names: Vec::new(),
            given: HashMap::new(),
        };
        let mut words = words.iter();
        while let Some(&word) = words.next() {
            if valued.contains(&word) {
                row.given.insert(
                    word,
                    words
                        .next()
                        .ok_or_else(|| format!("{word} needs a value"))?,
                );
            } else if plain.contains(&word) {
                row.given.insert(word, "");
            } else {
                row.names.push(word);
            }
        }
        Ok(row)
    }

    fn has(&self, option: &str) -> bool {
        self.given.contains_key(option)
    }

    fn whole(&self, option: &str) -> Result<Option<usize>, String> {
        let read = |text: &&str| text.parse().ok().filter(|&n: &usize| n > 0);
        let one = |text: &&str| {
            read(text).ok_or_else(|| format!("{option} needs a whole number, not '{text}'"))
        };
        self.given.get(option).map(one).transpose()
    }

    fn real(&self, option: &str, least: f64) -> Result<Option<f64>, String> {
        let read = |text: &&str| {
            text.parse()
                .ok()
                .filter(|x: &f64| x.is_finite() && *x > 0.0 && *x >= least)
        };
        let one = |text: &&str| {
            let from = if least > 0.0 {
                format!(" from {least} up")
            } else {
                " above 0".into()
            };
            read(text).ok_or_else(|| format!("{option} needs a number{from}, not '{text}'"))
        };
        self.given.get(option).map(one).transpose()
    }
}

// ----------------------------------------------------------------------
/// Refuses a name that cannot be told from the signs of a plan.
// ----------------------------------------------------------------------
fn new_name(name: &str) -> Result<String, String> {
    let fine = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    if fine {
        Ok(name.into())
    } else {
        Err(format!(
            "'{name}' cannot be a name; use letters, digits and _"
        ))
    }
}

// ------------------------------------------------------------
/// Names without their stars, and those that had one.
// ------------------------------------------------------------
fn starred(names: &[&str]) -> (Vec<String>, Vec<String>) {
    let bare = |name: &&str| name.trim_end_matches('*').to_string();
    (
        names.iter().map(bare).collect(),
        names
            .iter()
            .filter(|name| name.ends_with('*'))
            .map(bare)
            .collect(),
    )
}

fn once(names: &[String]) -> Result<(), String> {
    let mut seen = HashSet::new();
    match names.iter().find(|name| !seen.insert(*name)) {
        Some(name) => Err(format!("{name} is named twice")),
        None => Ok(()),
    }
}

impl Plan {
    // ------------------------------------------------------------
    /// Read the text of a plan.
    // ------------------------------------------------------------
    pub fn read(text: &str) -> Result<Plan, String> {
        let (lines, parts) = (Vec::new(), Vec::new());
        let mut plan = Plan {
            faces: None,
            names: Vec::new(),
            points: HashMap::new(),
            lines,
            parts,
        };
        for (k, row) in text.lines().enumerate() {
            plan.take(&words(row))
                .map_err(|e| format!("row {} of the plan, '{}': {e}", k + 1, row.trim()))?;
        }
        plan.whole().map_err(|e| format!("the plan: {e}"))?;
        Ok(plan)
    }

    fn take(&mut self, words: &[&str]) -> Result<(), String> {
        let Some((&kind, rest)) = words.split_first() else {
            return Ok(());
        };
        let named = |row: &Row| match row.names.split_first() {
            Some((name, _)) => new_name(name),
            None => Err("it needs a name".into()),
        };
        match kind {
            "faces" => {
                let one = <[&str; 1]>::try_from(rest)
                    .ok()
                    .and_then(|[n]| n.parse().ok())
                    .filter(|&n| n > 0);
                let count: usize = one.ok_or("faces takes one number")?;
                if self.faces.replace(count).is_some() {
                    return Err("faces is said twice".into());
                }
            }
            "point" => {
                let row = Row::read(rest, &["on"], &["middle"])?;
                for name in &row.names {
                    let name = new_name(name)?;
                    self.name(&name);
                    let point = self.points.entry(name).or_default();
                    point.middle |= row.has("middle");
                    point.on = row
                        .given
                        .get("on")
                        .map(|line| line.to_string())
                        .or(point.on.take());
                }
            }
            "line" => {
                let row = Row::read(rest, &["count"], &["closed", "cut"])?;
                let (name, closed) = (named(&row)?, row.has("closed"));
                let (points, sharp) = starred(&row.names[1..]);
                once(&points)?;
                let of_mesh = points.iter().filter(|name| number(name).is_some()).count();
                let course = if row.has("cut") {
                    if !points.is_empty() || closed {
                        return Err(
                            "a line that is cut has no points of its own; put them on it with point ... on".into()
                        );
                    }
                    Course::Cut
                } else if points.len() < if closed && of_mesh == 0 { 3 } else { 2 } {
                    return Err("it needs more points".into());
                } else if of_mesh == points.len() {
                    Course::Mesh { points, closed }
                } else {
                    points.iter().for_each(|name| self.name(name));
                    Course::Through {
                        points,
                        sharp,
                        closed,
                    }
                };
                self.lines.push(Line {
                    name,
                    course,
                    count: row.whole("count")?,
                });
            }
            "region" => {
                let row = Row::read(rest, &["finer"], &[])?;
                let name = named(&row)?;
                let (points, corners) = starred(&row.names[1..]);
                once(&points)?;
                let corners = if points.len() == 4 {
                    points.clone()
                } else {
                    corners
                };
                let at = |name: &String| points.iter().position(|other| other == name);
                let corners: Option<[usize; 4]> = corners
                    .iter()
                    .map(at)
                    .collect::<Option<Vec<_>>>()
                    .and_then(|found| found.try_into().ok());
                let corners = corners.ok_or(
                    "a region has four corners; mark them with * where it has more points",
                )?;
                points.iter().for_each(|name| self.name(name));
                let finer = row.real("finer", 1.0)?.unwrap_or(1.0);
                self.parts.push(Part {
                    name,
                    shape: Shape::Region {
                        points,
                        corners,
                        finer,
                    },
                });
            }
            "band" => {
                let row = Row::read(rest, &["rows", "width", "toward"], &[])?;
                let name = named(&row)?;
                let (line, other) = match row.names[1..] {
                    [line] => (line.to_string(), None),
                    [line, other] if line != other => (line.to_string(), Some(other.to_string())),
                    _ => return Err("a band has one line, or two that it goes between".into()),
                };
                if other.is_some() && (row.has("width") || row.has("toward")) {
                    return Err("width and toward are for a band with one line".into());
                }
                let toward = row.given.get("toward").map(|name| name.to_string());
                toward.iter().for_each(|name| self.name(name));
                let (rows, width) = (row.whole("rows")?, row.real("width", 0.0)?);
                self.parts.push(Part {
                    name,
                    shape: Shape::Band {
                        line,
                        other,
                        rows,
                        width,
                        toward,
                    },
                });
            }
            _ => return Err("a row begins with faces, point, line, region or band".into()),
        }
        Ok(())
    }

    // ----------------------------------------------------------------------
    /// Know a point, unless it is one of the mesh or of a band.
    // ----------------------------------------------------------------------
    fn name(&mut self, name: &str) {
        if number(name).is_none() && !name.contains('.') && !self.points.contains_key(name) {
            self.points.insert(name.into(), Point::default());
            self.names.push(name.into());
        }
    }

    // --------------------------------------------------------------------------------
    /// Refuses what no row shows by itself: names that are not there or stand for
    /// two things.
    // --------------------------------------------------------------------------------
    fn whole(&self) -> Result<(), String> {
        let of_lines = self.lines.iter().map(|line| &line.name);
        let names: Vec<String> = of_lines
            .chain(self.parts.iter().map(|part| &part.name))
            .cloned()
            .collect();
        once(&names)?;
        if let Some(name) = names
            .iter()
            .find(|name| *name == NAME || self.points.contains_key(*name))
        {
            let other = if name == NAME {
                "the name of all that is made"
            } else {
                "also a point"
            };
            return Err(format!("{name} is {other}; call it otherwise"));
        }
        let line = |name: &String| match self.line(name).is_some() || self.band_of(name).is_some() {
            true => Ok(()),
            false => Err(format!("there is no line {name}")),
        };
        let point = |name: &String| match name.rsplit_once('.') {
            Some((_, band)) if self.band_of(&end_of(band)).is_none() => {
                Err(format!("{name}: there is no band {band} with one line"))
            }
            None if number(name).is_none() => new_name(name).map(drop),
            _ => Ok(()),
        };
        self.points
            .keys()
            .try_for_each(|name| new_name(name).map(drop))?;
        self.points
            .values()
            .filter_map(|point| point.on.as_ref())
            .try_for_each(line)?;
        for own in &self.lines {
            if let Course::Through { points, .. } = &own.course {
                points.iter().try_for_each(point)?;
            }
        }
        self.parts.iter().try_for_each(|part| match &part.shape {
            Shape::Region { points, .. } => points.iter().try_for_each(point),
            Shape::Band {
                line: own,
                other,
                toward,
                ..
            } => {
                [Some(own), other.as_ref()]
                    .into_iter()
                    .flatten()
                    .try_for_each(line)?;
                toward.iter().try_for_each(point)
            }
        })
    }

    // ------------------------------------------------------------
    /// A line by name.
    // ------------------------------------------------------------
    pub fn line(&self, name: &str) -> Option<&Line> {
        self.lines.iter().find(|line| line.name == name)
    }

    // ------------------------------------------------------------
    /// A region or band by name.
    // ------------------------------------------------------------
    pub fn part(&self, name: &str) -> Option<&Part> {
        self.parts.iter().find(|part| part.name == name)
    }

    // ----------------------------------------------------------------------
    /// The band with one line that this line is the other side of.
    // ----------------------------------------------------------------------
    pub fn band_of(&self, line: &str) -> Option<&Part> {
        let part = self.part(line.strip_suffix(".end")?)?;
        matches!(part.shape, Shape::Band { other: None, .. }).then_some(part)
    }

    // --------------------------------------------------------------------------------
    /// Whether a point is in the middle; one across from it on the other side of a
    /// band is so too.
    // --------------------------------------------------------------------------------
    pub fn middle(&self, point: &str) -> bool {
        self.points
            .get(point.split('.').next().unwrap_or(point))
            .is_some_and(|point| point.middle)
    }

    // ------------------------------------------------------------
    /// The line that a point is put on.
    // ------------------------------------------------------------
    pub fn on(&self, point: &str) -> Option<&str> {
        self.points.get(point)?.on.as_deref()
    }

    // ------------------------------------------------------------
    /// The points that are put on a line.
    // ------------------------------------------------------------
    pub fn points_on(&self, line: &str) -> Vec<&str> {
        self.names
            .iter()
            .map(String::as_str)
            .filter(|name| self.on(name) == Some(line))
            .collect()
    }

    // --------------------------------------------------------------------------------
    /// How many places have to be picked for a name: two for a line that is cut,
    /// one for a point.
    // --------------------------------------------------------------------------------
    pub fn picks(&self, name: &str) -> Option<usize> {
        match self.line(name) {
            Some(Line {
                course: Course::Cut,
                ..
            }) => Some(2),
            _ => self.points.contains_key(name).then_some(1),
        }
    }

    // ------------------------------------------------------------
    /// All that places have to be picked for.
    // ------------------------------------------------------------
    pub fn picked(&self) -> impl Iterator<Item = &str> {
        let cut = self
            .lines
            .iter()
            .filter(|line| matches!(line.course, Course::Cut))
            .map(|line| line.name.as_str());
        self.names.iter().map(String::as_str).chain(cut)
    }

    // --------------------------------------------------------------------------------
    /// What has to be picked before a part can be made, in the order of `picked`.
    // --------------------------------------------------------------------------------
    pub fn needs(&self, part: &Part) -> Vec<&str> {
        let mut seen = HashSet::new();
        self.part_needs(part, &mut seen);
        self.picked().filter(|name| seen.contains(*name)).collect()
    }

    fn part_needs(&self, part: &Part, seen: &mut HashSet<String>) {
        if !seen.insert(format!("part {}", part.name)) {
            return;
        }
        match &part.shape {
            Shape::Region { points, .. } => {
                points.iter().for_each(|name| self.point_needs(name, seen));
                self.lines_around(points)
                    .iter()
                    .for_each(|line| self.line_needs(line, seen));
            }
            Shape::Band {
                line,
                other,
                toward,
                ..
            } => {
                [Some(line), other.as_ref()]
                    .into_iter()
                    .flatten()
                    .for_each(|line| self.line_needs(line, seen));
                toward.iter().for_each(|name| self.point_needs(name, seen));
            }
        }
    }

    // ------------------------------------------------------------
    /// The lines that go from one of these points to the next.
    // ------------------------------------------------------------
    fn lines_around(&self, points: &[String]) -> Vec<&str> {
        let beside = |line: &&Line| {
            steps(&points.iter().collect::<Vec<_>>(), true)
                .iter()
                .any(|(a, b)| self.has(line, a) && self.has(line, b))
        };
        self.lines
            .iter()
            .filter(beside)
            .map(|line| line.name.as_str())
            .collect()
    }

    // --------------------------------------------------------------------------------
    /// Whether a part names a point or a line itself, or goes along the line.
    // --------------------------------------------------------------------------------
    pub fn uses(&self, part: &Part, name: &str) -> bool {
        let is = |own: &String| {
            own == name
                || own
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.starts_with('.'))
        };
        match &part.shape {
            Shape::Region { points, .. } => {
                points.iter().any(is) || self.lines_around(points).contains(&name)
            }
            Shape::Band {
                line,
                other,
                toward,
                ..
            } => {
                end_of(&part.name) == name
                    || [Some(line), other.as_ref(), toward.as_ref()]
                        .into_iter()
                        .flatten()
                        .any(is)
            }
        }
    }

    // ------------------------------------------------------------
    /// What has to be picked before a line can be laid.
    // ------------------------------------------------------------
    pub fn line_needs_of(&self, line: &str) -> Vec<&str> {
        let mut seen = HashSet::new();
        self.line_needs(line, &mut seen);
        self.picked().filter(|name| seen.contains(*name)).collect()
    }

    // ------------------------------------------------------------
    /// The numbers of all points of the mesh that it names.
    // ------------------------------------------------------------
    pub fn of_mesh(&self) -> Vec<usize> {
        let in_lines = self.lines.iter().filter_map(|line| match &line.course {
            Course::Through { points, .. } | Course::Mesh { points, .. } => Some(points),
            Course::Cut => None,
        });
        let in_parts = self.parts.iter().filter_map(|part| match &part.shape {
            Shape::Region { points, .. } => Some(points),
            Shape::Band { .. } => None,
        });
        let all: BTreeSet<usize> = in_lines
            .chain(in_parts)
            .flatten()
            .filter_map(|name| number(name))
            .collect();
        all.into_iter().collect()
    }

    // ----------------------------------------------------------------------
    /// The names of all lines, and of the other sides of bands.
    // ----------------------------------------------------------------------
    pub fn all_lines(&self) -> Vec<String> {
        let ends = self
            .parts
            .iter()
            .map(|part| end_of(&part.name))
            .filter(|name| self.band_of(name).is_some());
        self.lines
            .iter()
            .map(|line| line.name.clone())
            .chain(ends)
            .collect()
    }

    // ------------------------------------------------------------
    /// The points where a line turns sharply.
    // ------------------------------------------------------------
    pub fn sharp(&self, line: &str) -> &[String] {
        match self.line(line).map(|line| &line.course) {
            Some(Course::Through { sharp, .. }) => sharp,
            _ => &[],
        }
    }

    fn has(&self, line: &Line, point: &str) -> bool {
        let through = match &line.course {
            Course::Through { points, .. } | Course::Mesh { points, .. } => {
                points.iter().any(|other| other == point)
            }
            Course::Cut => false,
        };
        through || self.on(point) == Some(&line.name)
    }

    fn line_needs(&self, name: &str, seen: &mut HashSet<String>) {
        if let Some(band) = self.band_of(name) {
            return self.part_needs(band, seen);
        }
        if seen.insert(name.into())
            && let Some(Line {
                course: Course::Through { points, .. },
                ..
            }) = self.line(name)
        {
            points.iter().for_each(|name| self.point_needs(name, seen));
        }
    }

    fn point_needs(&self, name: &str, seen: &mut HashSet<String>) {
        match name.rsplit_once('.') {
            Some((point, band)) => {
                self.point_needs(point, seen);
                self.line_needs(&end_of(band), seen);
            }
            None if seen.insert(name.into()) => self
                .on(name)
                .into_iter()
                .for_each(|line| self.line_needs(line, seen)),
            None => {}
        }
    }
}

// --------------------------------------------------------------------------------
/// A plan with the numbers that points of the mesh have now, and how many of
/// them are gone.
// --------------------------------------------------------------------------------
pub fn renumbered(text: &str, now: &[Option<usize>]) -> (String, usize) {
    let mut gone = 0;
    let rows = text.split('\n').map(|row| {
        // Comments stay as they are.
        let mut left = words(row).len();
        let word = |word: &str| {
            let blank = word.trim().is_empty();
            let own = left > 0 && !blank;
            left -= usize::from(own);
            let bare = word.trim_end().trim_end_matches('*');
            let Some(v) = number(bare).filter(|_| own) else {
                return word.to_string();
            };
            match now.get(v).copied().flatten() {
                Some(w) => format!("#{w}{}", &word[bare.len()..]),
                None => {
                    gone += 1;
                    word.to_string()
                }
            }
        };
        row.split_inclusive(char::is_whitespace)
            .map(word)
            .collect::<String>()
    });
    (rows.collect::<Vec<_>>().join("\n"), gone)
}

// --------------------------------------------------------------------------------
/// A plan with another value after an option in the row of a line or band.
// --------------------------------------------------------------------------------
pub fn revalued(text: &str, name: &str, option: &str, value: usize) -> String {
    let rows = text.split('\n').map(|row| {
        let own = words(row);
        let found = own
            .iter()
            .position(|word| *word == option)
            .filter(|_| own.get(1) == Some(&name));
        let Some(k) = found else {
            return row.to_string();
        };
        // Words have no blanks, so the pieces between blanks that are not empty are the words.
        let mut left = k + 1;
        let word = |word: &str| {
            let bare = word.trim_end();
            if bare.is_empty() {
                return word.to_string();
            }
            let own = left == 0;
            left = left.wrapping_sub(1);
            if own {
                format!("{value}{}", &word[bare.len()..])
            } else {
                word.to_string()
            }
        };
        row.split_inclusive(char::is_whitespace)
            .map(word)
            .collect::<String>()
    });
    rows.collect::<Vec<_>>().join("\n")
}
