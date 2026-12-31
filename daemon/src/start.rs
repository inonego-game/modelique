/* BLOCK_HEADER_BEGIN =======================================================================
File    : start.rs
Updated : 2026-12-30

# Description
Starts a daemon in the background, so that it holds nothing of its caller: not its outputs, not its
folder, not its console.

# Notes and constraints
A caller starts a launcher, which starts the daemon and ends. On Windows the launcher inherits no
handles at all, so that the daemon cannot keep a pipe of the caller open, which would leave who
reads it waiting until the daemon ends.
The daemon runs from the program file itself. A copy of it elsewhere would leave the file free to be
replaced on Windows, but antivirus software takes a program that copies itself for malware.
========================================================================= BLOCK_HEADER_END */

use std::path::Path;
use std::process::{Command, Stdio};

use crate::Daemon;
use crate::door::Place;

// ----------------------------------------------------------------------
/// The first word of the launcher and of the daemon; no command begins
/// with `--`.
// ----------------------------------------------------------------------
pub(crate) const START: &str = "--daemon-start";
pub(crate) const SERVE: &str = "--daemon-serve";

// ----------------------------------------------------------------------
/// Start the launcher of a daemon and wait for it to have done so.
// ----------------------------------------------------------------------
pub(crate) fn start(daemon: &Daemon, place: &Place) -> Result<(), String> {
    place.make_folder()?;
    let program = &daemon.program;
    let mut launcher = command(program, START, daemon, place);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::inherit_handles(&mut launcher, false);
    let told = |e: std::io::Error| format!("{}: {e}", program.display());
    launcher.spawn().map_err(told)?.wait().map_err(told)?;
    Ok(())
}

// ------------------------------------------------------------
/// What the launcher does: start the daemon and leave it.
// ------------------------------------------------------------
pub(crate) fn launch(daemon: &Daemon, place: &Place) -> Result<(), String> {
    let started = command(&daemon.program, SERVE, daemon, place).spawn();
    started
        .map(drop)
        .map_err(|e| format!("{}: {e}", daemon.program.display()))
}

fn command(program: &Path, word: &str, daemon: &Daemon, place: &Place) -> Command {
    let mut command = Command::new(program);
    command
        .arg(word)
        .arg(place.folder())
        // The build the caller saw. The times differ from the usual ones in tests only.
        .arg(&daemon.build)
        .arg(daemon.idle_exit.as_millis().to_string())
        .arg(
            daemon
                .idle_free
                .map_or(String::new(), |time| time.as_millis().to_string()),
        )
        // Its own folder, so that it does not keep the folder of the caller from being removed.
        .current_dir(place.folder())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // A console that is not shown, which programs that it starts (Blender) share instead of opening one.
        std::os::windows::process::CommandExt::creation_flags(
            &mut command,
            CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW,
        );
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);

    command
}
