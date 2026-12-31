/* BLOCK_HEADER_BEGIN =======================================================================
File    : door.rs
Updated : 2026-12-31

# Description
Where a daemon of one build says how to reach it, how it makes sure to be the only one, and which
build a program file is.

# Notes and constraints
Everything is under `.modelique` in the home folder of the caller, so only that user reads it.
daemon-<build>.json is there while a daemon takes commands, daemon-<build>.lock is held by it (a
lock of the system, freed however it ends), daemon-<build>.start by the one caller that starts it,
daemon-<build>.end by every daemon that takes no more commands, shared, until its process is gone,
daemon-<build>.error says why one could not start, daemon-<build>.write-<name> is made by a caller to
show that it may write here and taken away by the daemon at once.
========================================================================= BLOCK_HEADER_END */

use std::fs::{self, File, OpenOptions, TryLockError};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use modelique_core::run::Context;
use serde_json::{Value, json};

// --------------------------------------------------------------------------------
/// How long Windows may take from freeing the locks of an ending process
/// to giving up its program file: about 10 ms where it had a graphics
/// device, so a wide margin.
// --------------------------------------------------------------------------------
const TEARDOWN: Duration = Duration::from_millis(200);

// ============================================================
/// The files of the daemons of one user and one build.
// ============================================================
#[derive(Clone)]
pub(crate) struct Place {
    folder: PathBuf,
    build: String,
}

// ============================================================
/// How to reach a daemon, and what both have to know.
// ============================================================
pub(crate) struct Door {
    pub(crate) port: u16,
    // ------------------------------------------------------------
    /// What a caller shows.
    // ------------------------------------------------------------
    pub(crate) token: String,
    // ----------------------------------------------------------------------
    /// What the daemon answers, so that a caller knows that it is not some
    /// other program that listens where the daemon did.
    // ----------------------------------------------------------------------
    pub(crate) proof: String,
    pub(crate) pid: u32,
}

// ----------------------------------------------------------------------
/// The folder of the daemons under the home folder of a caller.
// ----------------------------------------------------------------------
pub(crate) fn folder_of(context: &Context) -> Result<PathBuf, String> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    context
        .var(name)
        .map(Path::new)
        .filter(|home| home.is_absolute())
        .map(|home| home.join(".modelique"))
        .ok_or_else(|| format!("there is no home folder: {name} names none"))
}

// --------------------------------------------------------------------------------
/// Which build a program file is: its size, the time it was written and
/// the version. A copy of the file is the same build, a new build is not.
// --------------------------------------------------------------------------------
pub fn build_of(program: &Path) -> Result<String, String> {
    let told = |e: io::Error| format!("{}: {e}", program.display());
    let about = fs::metadata(program).map_err(told)?;
    let written = about.modified().map_err(told)?;
    let written = written.duration_since(UNIX_EPOCH).unwrap_or_default();

    let mut hasher = blake3::Hasher::new();
    hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
    hasher.update(&about.len().to_le_bytes());
    hasher.update(&written.as_nanos().to_le_bytes());
    Ok(hasher.finalize().to_hex()[..16].to_string())
}

// ------------------------------------------------------------
/// A value that others cannot guess.
// ------------------------------------------------------------
pub(crate) fn secret() -> String {
    // Each RandomState has keys of its own that come from the randomness of the system.
    let number = || RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", number(), number())
}

impl Place {
    pub(crate) fn new(folder: PathBuf, build: &str) -> Place {
        Place {
            folder,
            build: build.to_string(),
        }
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    pub(crate) fn build(&self) -> &str {
        &self.build
    }

    // ----------------------------------------------------------------------
    /// The file that a caller makes under a name that the daemon gave.
    // ----------------------------------------------------------------------
    pub(crate) fn written(&self, name: &str) -> PathBuf {
        self.file(&format!("write-{name}"))
    }

    // ------------------------------------------------------------
    /// Make the folder, for the user alone.
    // ------------------------------------------------------------
    pub(crate) fn make_folder(&self) -> Result<(), String> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
            .create(&self.folder)
            .map_err(|e| format!("{}: {e}", self.folder.display()))
    }

    fn file(&self, ending: &str) -> PathBuf {
        self.folder.join(format!("daemon-{}.{ending}", self.build))
    }

    // region: the only daemon

    // ----------------------------------------------------------------------
    /// Hold the lock of the daemon, or nothing where another one holds it.
    /// It is held as long as the file that is returned.
    // ----------------------------------------------------------------------
    pub(crate) fn hold(&self) -> Result<Option<File>, String> {
        self.lock("lock")
    }

    // ----------------------------------------------------------------------
    /// Hold the right to start a daemon, or nothing where another caller is
    /// starting one.
    // ----------------------------------------------------------------------
    pub(crate) fn hold_start(&self) -> Result<Option<File>, String> {
        self.lock("start")
    }

    fn lock(&self, ending: &str) -> Result<Option<File>, String> {
        let path = self.file(ending);
        let told = |e: io::Error| format!("{}: {e}", path.display());
        let file = self.open(ending).map_err(told)?;

        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(told(e)),
        }
    }

    // A file that is only there to be locked.
    fn open(&self, ending: &str) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.file(ending))
    }

    // endregion: the only daemon

    // region: the end of a daemon

    // --------------------------------------------------------------------------------
    /// Mark this process as a daemon that is ending, for as long as it lives.
    // --------------------------------------------------------------------------------
    pub(crate) fn mark_ending(&self) {
        if let Ok(file) = self.open("end")
            && file.lock_shared().is_ok()
        {
            // Never closed here: the system frees the lock when the process is gone.
            std::mem::forget(file);
        }
    }

    // ----------------------------------------------------------------------
    /// Wait until the processes of the daemons that are ending are gone.
    // ----------------------------------------------------------------------
    pub(crate) fn wait_ended(&self) {
        if let Ok(file) = self.open("end") {
            // Freed again at once, so that others who wait are not held by the pause below.
            let _ = file.lock().and_then(|()| file.unlock());

            // The system frees the lock of a process before the rest of it is gone, and std can only wait for the
            // process of a child.
            if cfg!(windows) {
                thread::sleep(TEARDOWN);
            }
        }
    }

    // endregion: the end of a daemon

    // region: the door

    // ------------------------------------------------------------
    /// Write down how to reach the daemon, whole or not at all.
    // ------------------------------------------------------------
    pub(crate) fn write(&self, door: &Door) -> Result<(), String> {
        let text = json!({
            "pid": door.pid,
            "port": door.port,
            "token": door.token,
            "proof": door.proof,
            "build": self.build,
        });
        let fresh = self.file("fresh");
        let written = || {
            drop(fs::remove_file(&fresh));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options
                .open(&fresh)?
                .write_all(text.to_string().as_bytes())?;
            fs::rename(&fresh, self.file("json"))
        };
        written().map_err(|e| format!("{}: {e}", self.file("json").display()))
    }

    // ------------------------------------------------------------
    /// How to reach the daemon that is there, if one says so.
    // ------------------------------------------------------------
    pub(crate) fn read(&self) -> Option<Door> {
        let text = fs::read_to_string(self.file("json")).ok()?;
        let value: Value = serde_json::from_str(&text).ok()?;
        Some(Door {
            port: u16::try_from(value["port"].as_u64()?).ok()?,
            token: value["token"].as_str()?.to_string(),
            proof: value["proof"].as_str()?.to_string(),
            pid: u32::try_from(value["pid"].as_u64()?).ok()?,
        })
    }

    // ------------------------------------------------------------
    /// Take away what is written down, unless it is of another one.
    // ------------------------------------------------------------
    pub(crate) fn remove(&self, token: &str) {
        if self.read().is_some_and(|door| door.token == token) {
            drop(fs::remove_file(self.file("json")));
        }
    }

    // endregion: the door

    // region: failures to start

    // ------------------------------------------------------------
    /// Say why a daemon could not start; nobody else hears it.
    // ------------------------------------------------------------
    pub(crate) fn fail(&self, why: &str) {
        drop(fs::write(self.file("error"), why));
    }

    pub(crate) fn failure(&self) -> Option<String> {
        fs::read_to_string(self.file("error"))
            .ok()
            .filter(|why| !why.is_empty())
    }

    pub(crate) fn forget_failure(&self) {
        drop(fs::remove_file(self.file("error")));
    }

    // endregion: failures to start
}
