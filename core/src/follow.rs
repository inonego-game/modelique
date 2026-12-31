/* BLOCK_HEADER_BEGIN =======================================================================
File    : follow.rs
Updated : 2026-12-31

# Description
What refers to the numbers of points and faces goes along when a model is put into the folder:
the selections, the left and right pairs and the reference shapes.

# Notes and constraints
It goes by what `Model::reshape` noted, so it works only on the model that was reshaped. Named
places and other values of the mesh section are not known here.
========================================================================= BLOCK_HEADER_END */

use crate::folder::Edit;
use crate::model::Model;
use crate::select;

// --------------------------------------------------------------------------------
/// Bring along what refers to the numbers of the model in the folder, which
/// `model` is about to replace. Returns what was lost.
// --------------------------------------------------------------------------------
pub(crate) fn along(edit: &mut Edit, model: &Model) -> Result<Vec<String>, String> {
    let reshaped = model.parts.iter().any(|part| !part.trail.0.is_empty());
    let mut selections = edit.selections()?;
    let mut symmetry = edit.symmetry()?;
    if selections.is_empty() && symmetry.parts().next().is_none() && !reshaped {
        return Ok(Vec::new());
    }

    // A part that goes takes what refers to it along; one that is renamed keeps it.
    let before = edit.model()?;
    let mut renamed = false;
    for selection in selections.values_mut() {
        if let Some(old) = before.part_named(&selection.part)
            && let Some(now) = model.part(old.id())
            && now.name != old.name
        {
            selection.part = now.name.clone();
            renamed = true;
        }
    }
    let gone = before
        .parts
        .iter()
        .any(|part| model.part(part.id()).is_none());

    let mut lost = Vec::new();
    if !selections.is_empty() && (reshaped || gone || renamed) {
        let old = selections.clone();
        lost = select::follow(&mut selections, model);
        if renamed || selections != old {
            edit.put_selections(&selections)?;
        }
    }

    if symmetry.parts().next().is_some() && (reshaped || gone) {
        let old = symmetry.clone();
        symmetry.follow(model);
        if symmetry != old {
            edit.put_symmetry(&symmetry)?;
        }
    }

    for part in model.parts.iter().filter(|part| !part.trail.0.is_empty()) {
        if let Some(shape) = edit.base_shape(part.id())? {
            let now = shape.follow(part);
            if now != shape {
                edit.put_base_shape(part.id(), Some(&now))?;
            }
        }
    }
    Ok(lost)
}
