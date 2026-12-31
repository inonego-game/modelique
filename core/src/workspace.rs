/* BLOCK_HEADER_BEGIN =======================================================================
File    : workspace.rs
Updated : 2026-12-30

# Description
A temporary folder for one piece of work, and removing what stopped runs left behind.

# Notes and constraints
The folder is in the temporary folder of the caller. Its file `held` stays locked while the work
goes on: a folder of another process whose lock is free belongs to a run that was stopped, and a
later one removes it with the files that it noted as made elsewhere. No name of a folder or of such
a file is used twice, so that removing by name cannot meet another work; the folders of this process
are never removed this way.
========================================================================= BLOCK_HEADER_END */

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::run::Context;

const PREFIX: &str = "modelique-";

// ------------------------------------------------------------
// Locked while the work goes on.
// ------------------------------------------------------------
const HELD: &str = "held";

// ------------------------------------------------------------
// The files made elsewhere, one path on each line.
// ------------------------------------------------------------
const BESIDE: &str = "beside";

// --------------------------------------------------------------------------------
/// For this long a noted file that is not there is still waited for: a
/// program that a stopped run started may go on and make it.
// --------------------------------------------------------------------------------
const AWAITED: Duration = Duration::from_secs(24 * 60 * 60);

// --------------------------------------------------------------------------------
/// A part of a name that no other work has, of this process or another:
/// the number of the process, the time and a count.
// --------------------------------------------------------------------------------
pub(crate) fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}-{time}-{number}", std::process::id())
}

// ================================================================================
/// A folder that is there while something is done, and goes with all in it
/// when that ends.
// ================================================================================
pub(crate) struct Workspace {
    folder: PathBuf,
    held: Option<File>,
}

impl Workspace {
    // --------------------------------------------------------------------------------
    /// A folder that was not there before, so that nothing of another run
    /// is in it. What stopped runs left is removed on the way.
    // --------------------------------------------------------------------------------
    pub fn new(context: &Context) -> Result<Workspace, String> {
        let temporary = temporary_folder(context);
        sweep(&temporary);

        let folder = temporary.join(format!("{PREFIX}{}", unique()));
        fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let mut workspace = Workspace { folder, held: None };

        // Locked under another name first, so that no run sees it unlocked.
        let unready = workspace.folder.join("unready");
        let failed = |e: std::io::Error| format!("{}: {e}", unready.display());
        let held = File::create(&unready).map_err(failed)?;
        held.lock().map_err(failed)?;
        fs::rename(&unready, workspace.folder.join(HELD)).map_err(failed)?;
        workspace.held = Some(held);
        Ok(workspace)
    }

    // ------------------------------------------------------------
    /// Where the folder is.
    // ------------------------------------------------------------
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    // --------------------------------------------------------------------------------
    /// Note a file that is made outside the folder under a temporary name,
    /// so that a later run removes it if this one is stopped.
    // --------------------------------------------------------------------------------
    pub fn beside(&self, file: &Path) -> Result<(), String> {
        let list = self.folder.join(BESIDE);
        File::options()
            .create(true)
            .append(true)
            .open(&list)
            .and_then(|mut list| writeln!(list, "{}", file.display()))
            .map_err(|e| format!("{}: {e}", list.display()))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        // A file that is held open cannot be removed everywhere.
        drop(self.held.take());
        let _ = fs::remove_dir_all(&self.folder);
    }
}

// --------------------------------------------------------------------------------
/// The temporary folder as the caller has it; that of this process where the
/// caller names none that is there.
// --------------------------------------------------------------------------------
fn temporary_folder(context: &Context) -> PathBuf {
    let names: &[&str] = if cfg!(windows) {
        &["TMP", "TEMP"]
    } else {
        &["TMPDIR"]
    };
    names
        .iter()
        .filter_map(|wanted| {
            context.env().iter().find(|(name, _)| match cfg!(windows) {
                true => name.eq_ignore_ascii_case(wanted),
                false => name == wanted,
            })
        })
        .filter(|(_, value)| !value.is_empty())
        .map(|(_, value)| context.cwd().join(value))
        .find(|folder| folder.is_dir())
        .unwrap_or_else(std::env::temp_dir)
}

// ------------------------------------------------------------
/// Remove the folders of runs that were stopped.
// ------------------------------------------------------------
fn sweep(temporary: &Path) {
    let Ok(entries) = fs::read_dir(temporary) else {
        return;
    };
    // A work of this process may be going on; what it left is for another to remove.
    let own = std::process::id().to_string();
    let ours = |name: &str| {
        name.strip_prefix(PREFIX)
            .is_some_and(|name| numbered(name) && name.split('-').next() != Some(&own))
    };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(ours) {
            clear(&entry.path());
        }
    }
}

// --------------------------------------------------------------------------------
/// Remove one folder and what it noted, unless its run is still going. What
/// cannot be removed yet is left for another time.
// --------------------------------------------------------------------------------
fn clear(folder: &Path) {
    let held = folder.join(HELD);
    let Ok(lock) = File::options().read(true).write(true).open(&held) else {
        return;
    };
    if lock.try_lock().is_err() {
        return;
    }

    let list = folder.join(BESIDE);
    let listed = fs::read_to_string(&list).unwrap_or_default();
    let recent = fs::metadata(&list)
        .and_then(|list| list.modified())
        .is_ok_and(|then| then.elapsed().map_or(true, |age| age < AWAITED));
    let mut gone = true;
    for file in listed.lines().map(Path::new).filter(|file| temporary(file)) {
        // Blender writes under the name with an @ first.
        let mut unfinished = file.as_os_str().to_owned();
        unfinished.push("@");
        let [file, unfinished] = [file, Path::new(&unfinished)].map(fs::remove_file);
        // One that is not there yet may still be made by what goes on without its run.
        gone &= match file {
            Ok(()) => true,
            Err(e) => e.kind() == ErrorKind::NotFound && !recent,
        };
        gone &= unfinished.map_or_else(|e| e.kind() == ErrorKind::NotFound, |()| true);
    }

    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_name() == HELD {
            continue;
        }

        let path = entry.path();
        let removed = match path.is_dir() {
            true => fs::remove_dir_all(&path),
            false if gone => fs::remove_file(&path),
            false => continue,
        };
        gone &= removed.is_ok();
    }

    // The lock goes last: without it no one would look at the folder again.
    if gone {
        drop(lock);
        let _ = fs::remove_file(held);
        let _ = fs::remove_dir(folder);
    }
}

// --------------------------------------------------------------------------------
/// Whether a file has a name that only a temporary one of a write has:
/// `<stem>.<numbers>.new.<ending>`.
// --------------------------------------------------------------------------------
fn temporary(file: &Path) -> bool {
    let name = file.file_name().and_then(|name| name.to_str());
    let mut parts = name.unwrap_or_default().rsplit('.').skip(1);
    parts.next() == Some("new") && parts.next().is_some_and(numbered)
}

// ----------------------------------------------------------------------
/// Whether a text is three numbers with dashes between them.
// ----------------------------------------------------------------------
fn numbered(text: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    text.split('-').count() == 3 && text.split('-').all(digits)
}
