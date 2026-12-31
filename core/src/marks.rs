/* BLOCK_HEADER_BEGIN =======================================================================
File    : marks.rs
Updated : 2026-12-31

# Description
The marks of found places that a command leaves for a picture to show, and the name of a state of
points that they hold for.

# Notes and constraints
work/marks/<name>.json          {"legend": "...", "states": [{"part": "<name>", "of": "<digest>",
                                "edges": [[point, point, colour]], "dots": [[point, colour]],
                                "places": [[[x,y,z], "text", colour]],
                                "lines": [[[[x,y,z], ...], colour]], "specks": [[[x,y,z], colour]]}]}
Points are named by their numbers, places are in the coordinates of their part, colours are [r,g,b]
from 0 to 255. Marks hold only for the points they were made for, which `digest` names. They belong
to no state of the folder: a command that only looks may write them, and `undo` leaves them.
========================================================================= BLOCK_HEADER_END */

use glam::DVec3;
use serde_json::{Value, json};

use crate::folder::Folder;
use crate::paths::MARKS;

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
#[derive(Clone, PartialEq, Debug, Default)]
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
    // region: reading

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

    // endregion: reading

    // region: writing

    // ------------------------------------------------------------
    /// The text of the file.
    // ------------------------------------------------------------
    pub fn text(&self) -> String {
        let states: Vec<Value> = self
            .states
            .iter()
            .map(|(part, of, marks)| {
                let edges: Vec<_> = marks.edges.iter().map(|e| json!([e.0, e.1, e.2])).collect();
                let dots: Vec<_> = marks.dots.iter().map(|d| json!([d.0, d.1])).collect();
                let places: Vec<_> = marks
                    .places
                    .iter()
                    .map(|p| json!([p.0.to_array(), p.1, p.2]))
                    .collect();
                let lines: Vec<_> = marks
                    .lines
                    .iter()
                    .map(|(run, colour)| {
                        let run: Vec<_> = run.iter().map(|p| p.to_array()).collect();
                        json!([run, colour])
                    })
                    .collect();
                let specks: Vec<_> = marks
                    .specks
                    .iter()
                    .map(|s| json!([s.0.to_array(), s.1]))
                    .collect();

                json!({"part": part, "of": of, "edges": edges, "dots": dots, "places": places,
                    "lines": lines, "specks": specks})
            })
            .collect();

        json!({"legend": self.legend, "states": states}).to_string()
    }

    // endregion: writing
}

impl Folder {
    // ----------------------------------------------------------------------
    /// Write work/marks/<name>.json, which `render --marks <name>` draws.
    /// The folder need not be held and no number changes.
    // ----------------------------------------------------------------------
    pub fn put_marks(&self, name: &str, marks: &MarkFile) -> Result<(), String> {
        self.put_aside(&format!("{MARKS}{name}.json"), marks.text().as_bytes())
    }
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
