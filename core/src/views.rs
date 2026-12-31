/* BLOCK_HEADER_BEGIN =======================================================================
File    : views.rs
Updated : 2026-12-31

# Description
The record beside a picture of what each of its panes shows and from where, and the way from a
pixel of the picture back to a ray in the world.

# Notes and constraints
work/views/<name>.json
    {"state": n, "res": pixels, "panes": [{"left", "top", "on": "mesh"|"source"|"opened"|"last",
     "yaw", "pitch", "center": [x,y,z], "size", "of": {"<part>": "<digest>"},
     "reference": "<digest>"}]}
A digest names the points of a part where they are in the world. A pixel is only traced back while
the points are still those that the picture shows. Nothing here needs the graphics card.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;

use glam::DVec3;
use serde_json::{Map, Value, json};

use crate::camera::Camera;
use crate::folder::View;
use crate::formats::in_world;
use crate::marks::digest;
use crate::model::{Model, Part};
use crate::paths::{VIEWS, is_plain};
use crate::reference::Reference;

// ============================================================
/// What a pane of a picture shows.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum On {
    /// The parts as they came in.
    Opened,
    /// The parts before the last step.
    Last,
    /// The reference model.
    Source,
    /// The parts as they are.
    Mesh,
}

// ============================================================
/// One view within a picture.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Pane {
    // ------------------------------------------------------------
    /// Pixels from the left side of the picture.
    // ------------------------------------------------------------
    pub left: u32,

    // ------------------------------------------------------------
    /// Pixels from the top of the picture.
    // ------------------------------------------------------------
    pub top: u32,

    // ------------------------------------------------------------
    /// What it shows.
    // ------------------------------------------------------------
    pub on: On,

    // ----------------------------------------------------------------------
    /// The yaw of its camera, counted from -y, and its pitch.
    // ----------------------------------------------------------------------
    pub yaw: f64,

    // ------------------------------------------------------------
    /// How far it looks down.
    // ------------------------------------------------------------
    pub pitch: f64,

    // ------------------------------------------------------------
    /// What is in its middle.
    // ------------------------------------------------------------
    pub center: [f64; 3],

    // ------------------------------------------------------------
    /// From its middle to its border, in metres.
    // ------------------------------------------------------------
    pub size: f64,

    // ----------------------------------------------------------------------
    /// The digest of each part drawn in it, by name.
    // ----------------------------------------------------------------------
    pub parts: BTreeMap<String, String>,

    // ----------------------------------------------------------------------
    /// The digest of the reference model, where it is what is drawn.
    // ----------------------------------------------------------------------
    pub reference: Option<String>,
}

// ============================================================
/// The record of one picture.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct ViewRecord {
    // ------------------------------------------------------------
    /// The state of the folder that was drawn.
    // ------------------------------------------------------------
    pub state: u64,

    // ------------------------------------------------------------
    /// Pixels of a pane across, and down.
    // ------------------------------------------------------------
    pub res: u32,

    // ------------------------------------------------------------
    /// Its panes.
    // ------------------------------------------------------------
    pub panes: Vec<Pane>,
}

// ============================================================
/// A line into the picture.
// ============================================================
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ray {
    // ------------------------------------------------------------
    /// Where it starts, in front of all that is drawn.
    // ------------------------------------------------------------
    pub origin: DVec3,

    // ------------------------------------------------------------
    /// Which way it goes, of length 1.
    // ------------------------------------------------------------
    pub direction: DVec3,
}

impl On {
    // ------------------------------------------------------------
    /// Its word in the record.
    // ------------------------------------------------------------
    pub fn name(self) -> &'static str {
        match self {
            On::Opened => "opened",
            On::Last => "last",
            On::Source => "source",
            On::Mesh => "mesh",
        }
    }
}

// --------------------------------------------------------------------------------
/// The digest of a part where it is in the world.
// --------------------------------------------------------------------------------
pub fn part_digest(model: &Model, part: &Part) -> String {
    let world: Vec<[f64; 3]> = part
        .mesh
        .co
        .iter()
        .map(|&p| in_world(model, part, p))
        .collect();
    digest(&world)
}

// ------------------------------------------------------------
/// The digest of a reference model where it stands.
// ------------------------------------------------------------
pub fn reference_digest(reference: &Reference) -> String {
    digest(&reference.posed())
}

impl ViewRecord {
    // region: the file

    // ------------------------------------------------------------
    /// The record as it is written.
    // ------------------------------------------------------------
    pub fn value(&self) -> Value {
        let panes: Vec<Value> = self
            .panes
            .iter()
            .map(|pane| {
                let parts: Map<String, Value> = pane
                    .parts
                    .iter()
                    .map(|(name, of)| (name.clone(), json!(of)))
                    .collect();
                let mut out = json!({
                    "left": pane.left, "top": pane.top, "on": pane.on.name(), "yaw": pane.yaw,
                    "pitch": pane.pitch, "center": pane.center, "size": pane.size, "of": parts,
                });
                if let Some(reference) = &pane.reference {
                    out["reference"] = json!(reference);
                }
                out
            })
            .collect();
        json!({"state": self.state, "res": self.res, "panes": panes})
    }

    // ------------------------------------------------------------
    /// Reads the text of a record.
    // ------------------------------------------------------------
    pub fn parse(text: &[u8]) -> Result<ViewRecord, String> {
        let data: Value = serde_json::from_slice(text).map_err(|e| e.to_string())?;
        let broken = || "it is not the record of a picture".to_string();
        let small = |value: &Value| value.as_u64().and_then(|x| u32::try_from(x).ok());
        let pane = |found: &Value| {
            let center = found["center"].as_array()?;
            let [x, y, z] = &center[..] else { return None };
            let on = found["on"].as_str()?;
            Some(Pane {
                left: small(&found["left"])?,
                top: small(&found["top"])?,
                on: [On::Opened, On::Last, On::Source, On::Mesh]
                    .into_iter()
                    .find(|known| known.name() == on)?,
                yaw: found["yaw"].as_f64()?,
                pitch: found["pitch"].as_f64()?,
                center: [x.as_f64()?, y.as_f64()?, z.as_f64()?],
                size: found["size"].as_f64()?,
                parts: found["of"]
                    .as_object()?
                    .iter()
                    .map(|(name, of)| Some((name.clone(), of.as_str()?.to_string())))
                    .collect::<Option<_>>()?,
                reference: found["reference"].as_str().map(str::to_string),
            })
        };

        Ok(ViewRecord {
            state: data["state"].as_u64().ok_or_else(broken)?,
            res: small(&data["res"]).ok_or_else(broken)?,
            panes: data["panes"]
                .as_array()
                .ok_or_else(broken)?
                .iter()
                .map(pane)
                .collect::<Option<_>>()
                .ok_or_else(broken)?,
        })
    }

    // endregion: the file

    // region: picking

    // ------------------------------------------------------------
    /// The camera of a pane.
    // ------------------------------------------------------------
    pub fn camera(&self, pane: &Pane) -> Camera {
        let mut camera = Camera::new(pane.yaw, pane.pitch, self.res);
        camera.center = DVec3::from_array(pane.center);
        camera.size = pane.size;
        camera
    }

    // ----------------------------------------------------------------------
    /// The pane that a pixel of the picture is in, and the place of the
    /// pixel within it.
    // ----------------------------------------------------------------------
    pub fn pane_at(&self, [x, y]: [f64; 2]) -> Option<(&Pane, [f64; 2])> {
        let res = f64::from(self.res);
        self.panes.iter().find_map(|pane| {
            let at = [x - f64::from(pane.left), y - f64::from(pane.top)];
            at.iter()
                .all(|v| (0.0..res).contains(v))
                .then_some((pane, at))
        })
    }

    // --------------------------------------------------------------------------------
    /// The ray that a pixel of the picture looks along, and its pane. `model`
    /// is the model as it is now and `reference` its reference model; a
    /// picture that shows other points than those is refused.
    // --------------------------------------------------------------------------------
    pub fn pick(
        &self,
        pixel: [f64; 2],
        model: &Model,
        reference: Option<&Reference>,
    ) -> Result<(Ray, &Pane), String> {
        let (pane, [x, y]) = self
            .pane_at(pixel)
            .ok_or_else(|| format!("there is no view at {},{}", pixel[0], pixel[1]))?;
        let stale = || "the picture does not show the mesh as it is now; draw it again".to_string();
        let mut shown: Vec<[f64; 3]> = Vec::new();
        match &pane.reference {
            Some(of) => {
                let reference = reference
                    .filter(|reference| reference_digest(reference) == *of)
                    .ok_or_else(stale)?;
                shown = reference.posed();
            }
            None => {
                for (name, of) in &pane.parts {
                    let part = model
                        .part_named(name)
                        .filter(|part| part_digest(model, part) == *of)
                        .ok_or_else(stale)?;
                    let world = part.mesh.co.iter().map(|&p| in_world(model, part, p));
                    shown.extend(world);
                }
            }
        }

        let camera = self.camera(pane);
        let place = camera.place(x, y);
        let front = shown
            .iter()
            .map(|&p| DVec3::from_array(p).dot(camera.to))
            .fold(place.dot(camera.to), f64::max);
        let ray = Ray {
            origin: place + camera.to * (front - place.dot(camera.to) + camera.size),
            direction: -camera.to,
        };
        Ok((ray, pane))
    }

    // endregion: picking
}

impl View<'_> {
    // ------------------------------------------------------------
    /// The record of the picture of a name under work/views.
    // ------------------------------------------------------------
    pub fn view_record(&self, name: &str) -> Result<ViewRecord, String> {
        let path = format!("{VIEWS}{name}.json");
        if !is_plain(&path) {
            return Err(format!("'{name}' is not the name of a picture"));
        }

        let text = self
            .bytes(&path)?
            .ok_or_else(|| format!("there is no picture '{name}'; render draws one"))?;
        ViewRecord::parse(&text).map_err(|e| format!("{path}: {e}"))
    }
}
