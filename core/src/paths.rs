/* BLOCK_HEADER_BEGIN =======================================================================
File    : paths.rs
Updated : 2026-12-31

# Description
Which paths in a work folder a command may write, by the rules of every system a folder may be
taken to.

# Notes and constraints
Windows reads names loosely: it has device names such as NUL, ignores a dot or space at the end
and does not tell capitals from small letters. A path that it would read as another one is refused
everywhere, so that a folder made on one system works on the others.
========================================================================= BLOCK_HEADER_END */

// ------------------------------------------------------------
/// The settings of a work folder.
// ------------------------------------------------------------
pub(crate) const SETTINGS: &str = "project.toml";

// ------------------------------------------------------------
/// The model and its parts.
// ------------------------------------------------------------
pub(crate) const SCENE: &str = "work/scene.json";

// ----------------------------------------------------------------------
/// Pictures that were drawn of the folder. They belong to no state.
// ----------------------------------------------------------------------
pub(crate) const VIEWS: &str = "work/views/";

// ----------------------------------------------------------------------
/// Marks of found places. They belong to no state.
// ----------------------------------------------------------------------
pub(crate) const MARKS: &str = "work/marks/";

// ------------------------------------------------------------
/// The named selections and their locks.
// ------------------------------------------------------------
pub(crate) const SELECT: &str = "work/select.json";

// ------------------------------------------------------------
/// The folder of the parts as they came in.
// ------------------------------------------------------------
pub(crate) const OPENED: &str = "work/opened";

// ------------------------------------------------------------
/// The model as it was brought in, for comparing with.
// ------------------------------------------------------------
pub(crate) const SOURCE: &str = "work/source/geometry.npz";

// ------------------------------------------------------------
/// The reference model that was set apart from the parts.
// ------------------------------------------------------------
pub(crate) const TARGET: &str = "work/target/geometry.npz";

// ------------------------------------------------------------
/// Where that reference model stands.
// ------------------------------------------------------------
pub(crate) const TARGET_POSE: &str = "work/target/pose.json";

// ------------------------------------------------------------
/// Which parts are left and right symmetric.
// ------------------------------------------------------------
pub(crate) const SYMMETRY: &str = "work/symmetry.json";

// ------------------------------------------------------------
/// The folder of the left and right pairs of points.
// ------------------------------------------------------------
pub(crate) const TWINS: &str = "work/symmetry";

// ------------------------------------------------------------
/// What the mesh section remembers.
// ------------------------------------------------------------
pub(crate) const SHAPING: &str = "work/shaping.json";

// ------------------------------------------------------------
/// The folder of the reference shapes of parts.
// ------------------------------------------------------------
pub(crate) const BASE_SHAPES: &str = "work/shaping";

// ------------------------------------------------------------
/// Held by who changes the folder.
// ------------------------------------------------------------
pub(crate) const EDIT_LOCK: &str = "work/edit.lock";

// ------------------------------------------------------------
/// Held while files are read, or written.
// ------------------------------------------------------------
pub(crate) const SWAP_LOCK: &str = "work/swap.lock";

// ------------------------------------------------------------
/// Passed one by one on the way to the lock of the files.
// ------------------------------------------------------------
pub(crate) const GATE_LOCK: &str = "work/gate.lock";

// ------------------------------------------------------------
/// There while a new folder is being filled.
// ------------------------------------------------------------
pub(crate) const CREATING: &str = "work/creating";

// --------------------------------------------------------------------------------
/// Whether a path stays inside the folder, is written the one way and names
/// the same file on every system.
// --------------------------------------------------------------------------------
pub(crate) fn is_plain(path: &str) -> bool {
    path.split('/').all(is_name)
}

// ------------------------------------------------------------
/// Refuses paths that a step cannot hold.
// ------------------------------------------------------------
pub(crate) fn holdable(path: &str) -> Result<(), String> {
    let inside = path == SETTINGS || path.starts_with("work/") || path.starts_with("import/");
    let lower = path.to_lowercase();
    let own = [
        "work/state.json",
        "work/undo",
        EDIT_LOCK,
        SWAP_LOCK,
        GATE_LOCK,
        CREATING,
    ]
    .contains(&lower.as_str())
        || lower.starts_with("work/undo/")
        || lower.ends_with(".new")
        // What the folder cannot do without is written one way only.
        || lower == SCENE && path != SCENE
        || lower == VIEWS.trim_end_matches('/')
        || lower.starts_with(VIEWS);
    match inside && !own && is_plain(path) {
        true => Ok(()),
        false => Err(format!("{path} is not a file that a step can change")),
    }
}

fn is_name(name: &str) -> bool {
    let forbidden = |c: char| c.is_control() || "<>:\"|?*\\".contains(c);
    // A device is one whatever follows its first dot.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let numbered = ["COM", "LPT"].iter().any(|device| {
        stem.strip_prefix(device).is_some_and(|rest| {
            let mut rest = rest.chars();
            matches!(
                (rest.next(), rest.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        })
    });
    let device =
        numbered || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str());
    !name.is_empty() && !name.ends_with(['.', ' ']) && !name.contains(forbidden) && !device
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_a_system_reads_otherwise_are_refused() {
        for path in [
            "work/texture/skin.png",
            "work/texture/thé 01.png",
            "work/console.txt",
            "work/com10",
            "work/scene.json",
            "work/viewsx",
            "import/.hidden",
            "project.toml",
        ] {
            assert!(holdable(path).is_ok(), "{path}");
        }
        for path in [
            "work/texture/NUL",
            "work/texture/con.png",
            "work/Lpt1 .txt",
            "work/a<b",
            "work/a?",
            "work/a\tb",
            "work/a.",
            "work/a ",
            "work/../x",
            "work//x",
            "/work/x",
            "C:/work/x",
            "work\\x",
            "Project.toml",
            "work/STATE.json",
            "work/state.json.",
            "work/state.json ",
            "work/Undo/pending.json",
            "work/undo./9.json",
            "work/undo",
            "work/a.NEW",
            "work/x.new.",
            "work/Edit.Lock",
            "work/gate.lock",
            "work/creating",
            "work/Scene.json",
            "work/views/a.png",
            "work/Views",
            "store/ab",
            "versions/0001.json",
        ] {
            assert!(holdable(path).is_err(), "{path}");
        }
    }
}
