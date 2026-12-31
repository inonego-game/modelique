/* BLOCK_HEADER_BEGIN =======================================================================
File    : disk.rs
Updated : 2026-12-30

# Description
Reading and writing single files so that a stopped program leaves each whole, old or new.
========================================================================= BLOCK_HEADER_END */

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

// ------------------------------------------------------------
/// The extension of a file that is still being written.
// ------------------------------------------------------------
const UNFINISHED: &str = "new";

// --------------------------------------------------------------------------------
/// Whether a name is one that `replace` gives a file it has not finished:
/// `<name>.<process>-<count>.new`.
// --------------------------------------------------------------------------------
pub(crate) fn is_unfinished(name: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    name.strip_suffix(UNFINISHED)
        .and_then(|name| name.strip_suffix('.'))
        .and_then(|name| name.rsplit_once('.'))
        .and_then(|(_, tail)| tail.split_once('-'))
        .is_some_and(|(process, count)| digits(process) && digits(count))
}

// A path that leads through a file, not a folder, names nothing either.
fn is_absent(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn told(path: &Path) -> impl Fn(std::io::Error) -> String {
    move |e| format!("{}: {e}", path.display())
}

// --------------------------------------------------------------------------------
/// Write a file whole or not at all: beside its place first, on the disk, and
/// then into its place.
// --------------------------------------------------------------------------------
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // Several writers of one file, in this process or others, must not share the unfinished one.
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let fresh = path.with_file_name(format!(
        "{name}.{}-{count}.{UNFINISHED}",
        std::process::id()
    ));
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(told(folder))?;
    }

    let write = || {
        let mut file = File::create(&fresh)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&fresh, path)
    };
    write().map_err(|e| {
        drop(fs::remove_file(&fresh));
        told(path)(e)
    })
}

// ------------------------------------------------------------
/// The bytes of a file; None when there is none.
// ------------------------------------------------------------
pub(crate) fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if is_absent(&e) => Ok(None),
        Err(e) => Err(told(path)(e)),
    }
}

// ----------------------------------------------------------------------
/// Remove a file; one that is not there is removed already.
// ----------------------------------------------------------------------
pub(crate) fn remove(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(e) if !is_absent(&e) => Err(told(path)(e)),
        _ => Ok(()),
    }
}

// ----------------------------------------------------------------------
/// Write bytes into a file, or remove it when there are none.
// ----------------------------------------------------------------------
pub(crate) fn put(path: &Path, bytes: Option<&[u8]>) -> Result<(), String> {
    match bytes {
        Some(bytes) => replace(path, bytes),
        None => remove(path),
    }
}

// --------------------------------------------------------------------------------
/// Where a path inside a folder is. It is refused when it leads through a
/// link, wherever that points: a folder is read and written only where it
/// really is.
// --------------------------------------------------------------------------------
pub(crate) fn below(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let odd = |name: &str| matches!(name, "" | "." | "..") || name.contains(['\\', ':']);
    if relative.split('/').any(odd) {
        return Err(format!("{relative} does not stay inside the folder"));
    }

    let mut path = root.to_path_buf();
    for name in relative.split('/') {
        path.push(name);
        match fs::symlink_metadata(&path) {
            Ok(found) if found.file_type().is_symlink() => {
                return Err(format!(
                    "{} is a link; a work folder is read and written only where it really is",
                    path.display()
                ));
            }
            Ok(_) => {}
            // What is not there leads nowhere else.
            Err(e) if is_absent(&e) => break,
            Err(e) => return Err(told(&path)(e)),
        }
    }
    Ok(root.join(relative))
}

// ============================================================
/// What is on the disk under the name of a path.
// ============================================================
#[derive(PartialEq, Eq, Debug)]
pub(crate) enum Spelled {
    // ------------------------------------------------------------
    /// The file or folder is there, written just so.
    // ------------------------------------------------------------
    There,

    // ------------------------------------------------------------
    /// Nothing is there.
    // ------------------------------------------------------------
    Free,

    // --------------------------------------------------------------------------------
    /// The path, or a folder on its way, is there in other capitals; this
    /// is it, as far as it goes.
    // --------------------------------------------------------------------------------
    Otherwise(String),

    // --------------------------------------------------------------------------------
    /// The system takes the name for a file that is named quite otherwise,
    /// such as a short name of Windows.
    // --------------------------------------------------------------------------------
    Alias,
}

// ------------------------------------------------------------
/// How a path inside a folder is written on the disk.
// ------------------------------------------------------------
pub(crate) fn spelled(root: &Path, relative: &str) -> Result<Spelled, String> {
    let mut folder = root.to_path_buf();
    let mut passed = Vec::new();
    for name in relative.split('/') {
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) if is_absent(&e) => return Ok(Spelled::Free),
            Err(e) => return Err(told(&folder)(e)),
        };
        let lower = name.to_lowercase();
        let (mut exact, mut twin) = (false, None);
        for entry in entries {
            let found = entry.map_err(told(&folder))?.file_name();
            let found = found.to_string_lossy();
            if found == name {
                exact = true;
                break;
            }
            if found.to_lowercase() == lower {
                twin = Some(found.into_owned());
            }
        }

        folder.push(name);
        if !exact {
            return Ok(match twin {
                Some(twin) => {
                    passed.push(twin);
                    Spelled::Otherwise(passed.join("/"))
                }
                None if fs::symlink_metadata(&folder).is_ok() => Spelled::Alias,
                None => Spelled::Free,
            });
        }
        passed.push(name.to_string());
    }
    Ok(Spelled::There)
}

// --------------------------------------------------------------------------------
/// Open a file that is there only to be locked, making it where needed.
// --------------------------------------------------------------------------------
pub(crate) fn lock_file(path: &Path) -> Result<File, String> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(told(path))
}
