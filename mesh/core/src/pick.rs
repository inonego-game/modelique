/* BLOCK_HEADER_BEGIN =======================================================================
File    : pick.rs
Updated : 2026-12-31

# Description
Where someone says that things are: pixels of a picture that `render` drew, or points of the mesh by
their numbers.

# Notes and constraints
A picture of points that are no longer where they were drawn is refused.
========================================================================= BLOCK_HEADER_END */

use crate::vec3::*;
use crate::working::{Body, Working};

// ------------------------------------------------------------
/// Where one thing is said to be.
// ------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    /// A pixel of a picture.
    Pixel([f64; 2]),
    /// A point of the mesh, by its place.
    Point(usize),
}

// ----------------------------------------------------------------------
/// From where one looks at a picked place, and which way.
// ----------------------------------------------------------------------
pub type Sight = (V3, V3);

// ======================================================================
/// Read "name=x,y name=#12 name=x,y/x,y/x,y": names with one or more
/// places each. Which names there are is up to who asked for them.
// ======================================================================
pub fn read(working: &Working, text: &str) -> Result<Vec<(String, Vec<At>)>, String> {
    let one = |word: &str| {
        let (name, at) = word
            .split_once('=')
            .ok_or_else(|| format!("--at: '{word}' is not <name>=<x>,<y>"))?;
        let neither = || {
            format!(
                "--at: '{word}' is neither a pixel, <name>=<x>,<y>, nor a point of the mesh, <name>=#<number>"
            )
        };
        let place = |at: &str| match at.strip_prefix('#') {
            Some(point) => working.point_named(point).map(At::Point),
            None => {
                let number = |part: &str| part.trim().parse().ok().filter(|x: &f64| x.is_finite());
                let numbers: Option<Vec<f64>> = at.split(',').map(number).collect();
                numbers
                    .and_then(|numbers| numbers.try_into().ok())
                    .map(At::Pixel)
                    .ok_or_else(neither)
            }
        };
        let places = at.split('/').map(place).collect::<Result<Vec<_>, _>>()?;
        Ok((name.to_string(), places))
    };
    text.split_whitespace().map(one).collect()
}

// ----------------------------------------------------------------------
/// Which surface was picked on, and for each pixel the line of sight.
/// `view` is the picture that the pixels are of.
// ----------------------------------------------------------------------
pub fn sights(
    working: &Working,
    view: Option<&str>,
    places: &[At],
) -> Result<(Body, Vec<Option<Sight>>), String> {
    let pixels = places.iter().any(|at| matches!(at, At::Pixel(_)));
    let record = match (view, pixels) {
        (_, false) => None,
        (Some(view), true) => Some(working.folder().read(|found| found.view_record(view))?),
        (None, true) => return Err("--view has to name the picture that the pixels are of".into()),
    };
    let data = working.data();
    let one = |at: &At| match (*at, &record) {
        (At::Pixel(pixel), Some(record)) => {
            let (ray, pane) = record.pick(pixel, &data.model, data.reference.as_ref())?;
            let body = match pane.reference {
                Some(_) => Body::Source,
                None => Body::Mesh,
            };
            let sight = (ray.origin.to_array(), ray.direction.to_array());
            Ok((body, Some(sight)))
        }
        (At::Point(v), _) if v >= working.co.len() => {
            Err(format!("there is no point at place {v}"))
        }
        _ => Ok((Body::Mesh, None)),
    };
    let found = places.iter().map(one).collect::<Result<Vec<_>, String>>()?;
    let (bodies, sights): (Vec<Body>, _) = found.into_iter().unzip();
    match bodies.first() {
        None => Err("--at needs at least one place: name=x,y".into()),
        Some(&body) if bodies.iter().all(|other| *other == body) => Ok((body, sights)),
        _ => Err(
            "some of the places are on the mesh and some on the source; mark one after the other"
                .into(),
        ),
    }
}
