/* BLOCK_HEADER_BEGIN =======================================================================
File    : found.rs
Updated : 2026-12-30

# Description
What other commands left in the work folder for a picture to show: marks of found places, named
selections and the reference model.

# Notes and constraints
work/marks/<name>.json          {"legend": "...", "states": [{"part": "<name>", "of": "<digest>",
                                "edges": [[point, point, colour]], "dots": [[point, colour]],
                                "places": [[[x,y,z], "text", colour]],
                                "lines": [[[[x,y,z], ...], colour]], "specks": [[[x,y,z], colour]]}]}
work/select.json                {"regions": {"<name>": {"part": "<name>", "faces": [], "points": [],
                                "rim": [], "closed": true, "locked": false}}}
work/source/geometry.npz        the reference model: co, corners, ends, in folder coordinates
Points and faces are named by their numbers, places are in the coordinates of their part, colours
are [r,g,b] from 0 to 255. Marks hold only for the points they were made for, which `digest` names.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;

use glam::DVec3;
use serde_json::Value;

use modelique_core::npz::{self, Data};

// ============================================================
/// A colour of a picture.
// ============================================================
pub type Colour = [u8; 3];

// ============================================================
/// What was found in one part, at one state of its points.
// ============================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Marks {
    // ------------------------------------------------------------
    /// Edges to paint, by the numbers of their points.
    // ------------------------------------------------------------
    pub edges: Vec<(u32, u32, Colour)>,

    // ------------------------------------------------------------
    /// Points to paint.
    // ------------------------------------------------------------
    pub dots: Vec<(u32, Colour)>,

    // ------------------------------------------------------------
    /// Words to write at places.
    // ------------------------------------------------------------
    pub places: Vec<(DVec3, String, Colour)>,

    // ------------------------------------------------------------
    /// Runs of places to join.
    // ------------------------------------------------------------
    pub lines: Vec<(Vec<DVec3>, Colour)>,

    // ------------------------------------------------------------
    /// Places to dot.
    // ------------------------------------------------------------
    pub specks: Vec<(DVec3, Colour)>,
}

// ============================================================
/// A file of marks: what its colours mean, and the states.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct MarkFile {
    // ------------------------------------------------------------
    /// What the colours mean.
    // ------------------------------------------------------------
    pub legend: String,

    // ------------------------------------------------------------
    /// The marks of each part and state: part, digest, marks.
    // ------------------------------------------------------------
    pub states: Vec<(String, String, Marks)>,
}

// ============================================================
/// A named selection.
// ============================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Region {
    // ------------------------------------------------------------
    /// The name of its part.
    // ------------------------------------------------------------
    pub part: String,

    // ------------------------------------------------------------
    /// The numbers of its faces.
    // ------------------------------------------------------------
    pub faces: Vec<u32>,

    // ----------------------------------------------------------------------
    /// The numbers of points it holds beside those of its faces.
    // ----------------------------------------------------------------------
    pub points: Vec<u32>,

    // ------------------------------------------------------------
    /// The numbers of the points along its rim, in order.
    // ------------------------------------------------------------
    pub rim: Vec<u32>,

    // ------------------------------------------------------------
    /// Whether the rim goes round.
    // ------------------------------------------------------------
    pub closed: bool,

    // ------------------------------------------------------------
    /// Whether no command may change it.
    // ------------------------------------------------------------
    pub locked: bool,
}

// --------------------------------------------------------------------------------
/// Names one state of the points of a part, so that marks are only drawn on
/// the shape they were made for.
// --------------------------------------------------------------------------------
pub fn digest(co: &[[f64; 3]]) -> String {
    let mut hasher = blake3::Hasher::new();

    for value in co.iter().flatten() {
        hasher.update(&value.to_le_bytes());
    }

    hasher.finalize().to_hex()[..16].to_string()
}

impl MarkFile {
    // region: Reading

    // ------------------------------------------------------------
    /// Reads the text of a file of marks.
    // ------------------------------------------------------------
    pub fn parse(text: &[u8], name: &str) -> Result<MarkFile, String> {
        let broken = || format!("the marks '{name}' cannot be read");
        let data: Value = serde_json::from_slice(text).map_err(|e| format!("{}: {e}", broken()))?;
        let legend = data["legend"].as_str().unwrap_or_default().to_string();
        let mut states = Vec::new();

        for state in data["states"].as_array().ok_or_else(broken)? {
            let part = state["part"].as_str().ok_or_else(broken)?.to_string();
            let of = state["of"].as_str().ok_or_else(broken)?.to_string();
            let marks = read_marks(state).ok_or_else(broken)?;
            states.push((part, of, marks));
        }

        Ok(MarkFile { legend, states })
    }

    // endregion: Reading

    // region: Writing

    // ----------------------------------------------------------------------
    /// The text of the file, for the commands that find places.
    // ----------------------------------------------------------------------
    pub fn text(&self) -> String {
        let states: Vec<Value> = self
            .states
            .iter()
            .map(|(part, of, marks)| {
                let edges: Vec<_> = marks.edges.iter().map(|e| serde_json::json!([e.0, e.1, e.2])).collect();
                let dots: Vec<_> = marks.dots.iter().map(|d| serde_json::json!([d.0, d.1])).collect();
                let places: Vec<_> = marks
                    .places
                    .iter()
                    .map(|p| serde_json::json!([p.0.to_array(), p.1, p.2]))
                    .collect();
                let lines: Vec<_> = marks
                    .lines
                    .iter()
                    .map(|(run, colour)| {
                        let run: Vec<_> = run.iter().map(|p| p.to_array()).collect();
                        serde_json::json!([run, colour])
                    })
                    .collect();
                let specks: Vec<_> = marks.specks.iter().map(|s| serde_json::json!([s.0.to_array(), s.1])).collect();

                serde_json::json!({"part": part, "of": of, "edges": edges, "dots": dots, "places": places,
                    "lines": lines, "specks": specks})
            })
            .collect();

        serde_json::json!({"legend": self.legend, "states": states}).to_string()
    }

    // endregion: Writing
}

fn read_marks(state: &Value) -> Option<Marks> {
    let all = |name: &str| match &state[name] {
        Value::Null => Some(&[][..]),
        found => found.as_array().map(Vec::as_slice),
    };
    let edge = |e: &Value| Some((number(&e[0])?, number(&e[1])?, colour(&e[2])?));
    let dot = |d: &Value| Some((number(&d[0])?, colour(&d[1])?));
    let place = |p: &Value| Some((point(&p[0])?, p[1].as_str()?.to_string(), colour(&p[2])?));
    let line = |l: &Value| {
        let run = l[0].as_array()?.iter().map(point).collect::<Option<_>>()?;
        Some((run, colour(&l[1])?))
    };
    let speck = |s: &Value| Some((point(&s[0])?, colour(&s[1])?));

    Some(Marks {
        edges: all("edges")?.iter().map(edge).collect::<Option<_>>()?,
        dots: all("dots")?.iter().map(dot).collect::<Option<_>>()?,
        places: all("places")?.iter().map(place).collect::<Option<_>>()?,
        lines: all("lines")?.iter().map(line).collect::<Option<_>>()?,
        specks: all("specks")?.iter().map(speck).collect::<Option<_>>()?,
    })
}

fn number(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|x| u32::try_from(x).ok())
}

fn colour(value: &Value) -> Option<Colour> {
    let byte = |v: &Value| v.as_u64().and_then(|x| u8::try_from(x).ok());
    Some([byte(&value[0])?, byte(&value[1])?, byte(&value[2])?])
}

fn point(value: &Value) -> Option<DVec3> {
    Some(DVec3::new(
        value[0].as_f64()?,
        value[1].as_f64()?,
        value[2].as_f64()?,
    ))
}

// ------------------------------------------------------------
/// The selections in the text of a select.json, by name.
// ------------------------------------------------------------
pub fn regions(text: &[u8]) -> Result<BTreeMap<String, Region>, String> {
    let broken = || "work/select.json cannot be read".to_string();
    let data: Value = serde_json::from_slice(text).map_err(|e| format!("{}: {e}", broken()))?;
    let numbers = |value: &Value| match value {
        Value::Null => Some(Vec::new()),
        found => found
            .as_array()?
            .iter()
            .map(number)
            .collect::<Option<Vec<u32>>>(),
    };
    let one = |found: &Value| {
        Some(Region {
            part: found["part"].as_str()?.to_string(),
            faces: numbers(&found["faces"])?,
            points: numbers(&found["points"])?,
            rim: numbers(&found["rim"])?,
            closed: found["closed"].as_bool().unwrap_or(false),
            locked: found["locked"].as_bool().unwrap_or(false),
        })
    };

    data["regions"]
        .as_object()
        .ok_or_else(broken)?
        .iter()
        .map(|(name, found)| Some((name.clone(), one(found)?)))
        .collect::<Option<_>>()
        .ok_or_else(broken)
}

// ============================================================
/// The reference model: points and faces only.
// ============================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Source {
    // ------------------------------------------------------------
    /// Where each point is, in folder coordinates.
    // ------------------------------------------------------------
    pub co: Vec<[f64; 3]>,

    // ------------------------------------------------------------
    /// The points of all faces, one face after the other.
    // ------------------------------------------------------------
    pub corners: Vec<u32>,

    // ------------------------------------------------------------
    /// Where each face ends in `corners`.
    // ------------------------------------------------------------
    pub ends: Vec<u32>,
}

impl Source {
    // ------------------------------------------------------------
    /// Reads the bytes of work/source/geometry.npz.
    // ------------------------------------------------------------
    pub fn parse(bytes: &[u8]) -> Result<Source, String> {
        let arrays: BTreeMap<String, npz::Array> = npz::read(bytes)
            .map_err(|e| format!("work/source/geometry.npz: {e}"))?
            .into_iter()
            .collect();
        let broken = |what: &str| format!("work/source/geometry.npz has no usable {what}");
        let co = match arrays.get("co") {
            Some(npz::Array {
                data: Data::F64(values),
                shape,
            }) if shape.get(1) == Some(&3) => values.as_chunks::<3>().0.to_vec(),
            _ => return Err(broken("co")),
        };
        let whole = |name: &str| match arrays.get(name) {
            Some(npz::Array {
                data: Data::U32(values),
                ..
            }) => Ok(values.clone()),
            _ => Err(broken(name)),
        };
        let (corners, ends) = (whole("corners")?, whole("ends")?);

        let mut before = 0;
        for &end in &ends {
            if end < before + 3 || end as usize > corners.len() {
                return Err(broken("ends"));
            }

            before = end;
        }

        if before as usize != corners.len() || corners.iter().any(|&c| c as usize >= co.len()) {
            return Err(broken("corners"));
        }

        Ok(Source { co, corners, ends })
    }
}
