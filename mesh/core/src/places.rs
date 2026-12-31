/* BLOCK_HEADER_BEGIN =======================================================================
File    : places.rs
Updated : 2026-12-31

# Description
The places that the parts of the mesh section name on the mesh and on the source, and how those on
the mesh go along when it changes.

# Notes and constraints
work/shaping.json    {"<section>": {"places": {"mesh": {"<name>": {"part": 0, "points": [n, n, n],
                     "parts": [..], "way": [..] or null}}, "source": {"<name>": {"corners": [..],
                     "parts": [..], "way": [..] or null}}}}}
A place on the mesh names its points by their numbers in the part with that number; one on the
source names the points of the source, whose order never changes.
========================================================================= BLOCK_HEADER_END */

use serde_json::{Map, Value, json};

use crate::edit::Editing;
use crate::matrix::times;
use crate::pose::Pose;
use crate::surface::{Spot, Surface};
use crate::vec3::*;
use crate::working::{Body, Working};

// ------------------------------------------------------------
/// The key under which a section keeps its places.
// ------------------------------------------------------------
const PLACES: &str = "places";

// ======================================================================
/// A named place: a spot on the mesh or the source, and which way one
/// looked at it.
// ======================================================================
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    // ------------------------------------------------------------
    /// Where on the surface, by places of points.
    // ------------------------------------------------------------
    pub spot: Spot,

    // ------------------------------------------------------------
    /// The way of sight that picked it.
    // ------------------------------------------------------------
    pub way: Option<V3>,
}

// A place on the mesh while the mesh changes: where it is, and where the mesh looks there.
pub(crate) struct Station {
    section: String,
    name: String,
    at: V3,
    normal: V3,
    way: Option<V3>,
}

fn three(found: &Value) -> Option<V3> {
    Some([found[0].as_f64()?, found[1].as_f64()?, found[2].as_f64()?])
}

impl Working {
    fn read_place(&self, body: Body, found: &Value) -> Option<Place> {
        let way = match found["way"].is_null() {
            true => None,
            false => Some(three(&found["way"])?),
        };
        let numbers = |found: &Value| -> Option<Vec<u64>> {
            found.as_array()?.iter().map(Value::as_u64).collect()
        };
        let corners: Vec<usize> = match body {
            Body::Mesh => {
                let part = u32::try_from(found["part"].as_u64()?).ok()?;
                numbers(&found["points"])?
                    .into_iter()
                    .map(|number| self.point(part, u32::try_from(number).ok()?))
                    .collect::<Option<_>>()?
            }
            Body::Source => {
                let count = self.source.as_ref()?.co.len();
                let corners = numbers(&found["corners"])?.into_iter();
                let corners: Vec<usize> = corners.map(|v| v as usize).collect();
                corners.iter().all(|&v| v < count).then_some(corners)?
            }
        };
        let spot = Spot {
            corners: corners.try_into().ok()?,
            parts: three(&found["parts"])?,
        };
        Some(Place { spot, way })
    }

    // ----------------------------------------------------------------------
    /// The places that a section named on the mesh or on the source, in the
    /// order they were made. Those on parts that are not chosen are left out.
    // ----------------------------------------------------------------------
    pub fn places(&self, section: &str, body: Body) -> Vec<(String, Place)> {
        let own = self.data.shaping.values.get(section);
        let places = own
            .and_then(|own| own[PLACES][body.name()].as_object())
            .into_iter()
            .flatten();
        places
            .filter_map(|(name, found)| Some((name.clone(), self.read_place(body, found)?)))
            .collect()
    }

    // The names of the sections that have places.
    fn sections_with_places(&self) -> Vec<String> {
        let values = self.data.shaping.values.iter();
        values
            .filter(|(_, own)| own.get(PLACES).is_some())
            .map(|(name, _)| name.clone())
            .collect()
    }
}

impl Editing {
    // The table of the places of a section on one of the surfaces, to change.
    fn places_of<'a>(
        values: &'a mut Map<String, Value>,
        section: &str,
        body: Body,
    ) -> Result<&'a mut Map<String, Value>, String> {
        let odd = || format!("what is kept as {section} is not a table");
        let own = values.entry(section).or_insert_with(|| json!({}));
        let own = own.as_object_mut().ok_or_else(odd)?;
        let places = own.entry(PLACES).or_insert_with(|| json!({}));
        let places = places.as_object_mut().ok_or_else(odd)?;
        let found = places.entry(body.name()).or_insert_with(|| json!({}));
        found.as_object_mut().ok_or_else(odd)
    }

    fn written(&self, body: Body, place: &Place) -> Result<Value, String> {
        let Spot { corners, parts } = place.spot;
        match body {
            Body::Mesh => {
                if corners.iter().any(|&v| v >= self.co.len()) {
                    return Err("a place names a point that is not there".into());
                }
                let part = self.seat(corners[0]).part;
                if corners.iter().any(|&v| self.seat(v).part != part) {
                    return Err("a place lies on one part".into());
                }
                let points = corners.map(|v| self.number(v));
                Ok(
                    json!({"part": self.parts()[part].id, "points": points, "parts": parts,
                    "way": place.way}),
                )
            }
            Body::Source => {
                let count = self.points_of(body)?.len();
                if corners.iter().any(|&v| v >= count) {
                    return Err("a place names a point that is not there".into());
                }
                Ok(json!({"corners": corners, "parts": parts, "way": place.way}))
            }
        }
    }

    // --------------------------------------------------------------------------------
    /// Name a place on the mesh or on the source, or drop the name. Each
    /// section has names of its own.
    // --------------------------------------------------------------------------------
    pub fn set_place(
        &mut self,
        section: &str,
        body: Body,
        name: &str,
        place: Option<Place>,
    ) -> Result<(), String> {
        crate::edit::usable(name)?;
        let written = place.map(|place| self.written(body, &place)).transpose()?;
        let mut shaping = self.working.data.shaping.clone();
        let places = Self::places_of(&mut shaping.values, section, body)?;
        match written {
            Some(written) => drop(places.insert(name.into(), written)),
            None => drop(places.shift_remove(name)),
        }
        self.edit.put_shaping(&shaping)?;
        self.working.data.shaping = shaping;
        Ok(())
    }

    // Where the named places of the mesh are.
    pub(crate) fn stations(&self) -> Vec<Station> {
        let mut out = Vec::new();
        for section in self.sections_with_places() {
            for (name, Place { spot, way }) in self.places(&section, Body::Mesh) {
                out.push(Station {
                    section: section.clone(),
                    name,
                    at: spot.of(&self.co),
                    normal: spot.normal(&self.co),
                    way,
                });
            }
        }
        out
    }

    // Put named places back on the mesh as it is now, each no further from where it was than `reach` cells. Those that
    // find no face there go.
    pub(crate) fn settle(
        &mut self,
        stations: Vec<Station>,
        reach: f64,
    ) -> Result<Vec<String>, String> {
        if stations.is_empty() {
            return Ok(Vec::new());
        }
        let surface = (!self.faces.is_empty()).then(|| {
            let cell = median(&self.mesh.cell_size(&self.co));
            let triangles = self.triangles_of(Body::Mesh);
            let surface = Surface::new(&self.co, triangles.into_iter(), 2.0 * cell);
            (surface, reach * cell)
        });
        let mut shaping = self.working.data.shaping.clone();
        let mut lost = Vec::new();
        for station in stations {
            let Station {
                section,
                name,
                at,
                normal,
                way,
            } = station;
            let hit = surface.as_ref().and_then(|(surface, reach)| {
                let hit = surface.hit(at, normal);
                (hit.distance <= *reach).then_some(hit)
            });
            let written = match hit {
                Some(hit) => Some(self.written(
                    Body::Mesh,
                    &Place {
                        spot: hit.spot,
                        way,
                    },
                )?),
                None => None,
            };
            let places = Self::places_of(&mut shaping.values, &section, Body::Mesh)?;
            match written {
                Some(written) => drop(places.insert(name, written)),
                None => {
                    places.shift_remove(&name);
                    lost.push(format!(
                        "lost: the place {name} of {section}: there is no face near it any more"
                    ));
                }
            }
        }
        if shaping != self.working.data.shaping {
            self.edit.put_shaping(&shaping)?;
            self.working.data.shaping = shaping;
        }
        Ok(lost)
    }

    // The ways of sight of the places on the source turn with it.
    pub(crate) fn turn_places(&mut self, pose: &Pose) -> Result<(), String> {
        let mut shaping = self.working.data.shaping.clone();
        for section in self.sections_with_places() {
            let places = Self::places_of(&mut shaping.values, &section, Body::Source)?;
            for place in places.values_mut() {
                if let Some(way) = three(&place["way"]) {
                    place["way"] = json!(times(&pose.turn, way));
                }
            }
        }
        if shaping != self.working.data.shaping {
            self.edit.put_shaping(&shaping)?;
            self.working.data.shaping = shaping;
        }
        Ok(())
    }
}
