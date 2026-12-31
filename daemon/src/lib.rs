/* BLOCK_HEADER_BEGIN =======================================================================
File    : lib.rs
Updated : 2026-12-30

# Description
The resident process that runs commands in place of the command line, and the way the command line
hands them to it: it is started by the first command that needs it, one per user and build.

# Notes and constraints
Holds no modelling logic; both sides call modelique_core::run. A command gives the same result with
and without it. Only the standard library carries the connection: TCP on 127.0.0.1, one JSON object
per line.
========================================================================= BLOCK_HEADER_END */

//! Runs commands while keeping the device and loaded data open.

use std::path::PathBuf;
use std::time::Duration;

use modelique_core::command::Section;

mod client;
mod commands;
mod door;
mod rights;
mod server;
mod start;
mod wire;

pub use client::call;
pub use commands::{STATUS, STOP};
pub use door::build_of;

// ------------------------------------------------------------
/// After so long without a command the daemon ends.
// ------------------------------------------------------------
const IDLE_EXIT: Duration = Duration::from_secs(60 * 60);

// ============================================================
/// What the daemon keeps on the graphics card, as the program tells it.
// ============================================================
#[derive(Clone, Copy)]
pub struct Card {
    // ------------------------------------------------------------
    /// Bytes on the card now.
    // ------------------------------------------------------------
    pub held: fn() -> u64,

    // ----------------------------------------------------------------------
    /// Drops what was kept on the card. Commands may be running by then.
    // ----------------------------------------------------------------------
    pub release: fn(),
}

impl Default for Card {
    fn default() -> Card {
        Card {
            held: || 0,
            release: || (),
        }
    }
}

// ============================================================
/// The program as its daemon and its callers know it.
// ============================================================
pub struct Daemon {
    // ------------------------------------------------------------
    /// The tables of every command.
    // ------------------------------------------------------------
    pub sections: Vec<Section>,

    // ----------------------------------------------------------------------
    /// The program file that the daemon is started from. Its `main` must
    /// hand its words to [`call`].
    // ----------------------------------------------------------------------
    pub program: PathBuf,

    // ----------------------------------------------------------------------
    /// Which build this is, as [`build_of`] tells it. Callers only use a
    /// daemon of their own build, which a daemon gets from who starts it.
    // ----------------------------------------------------------------------
    pub build: String,

    // ------------------------------------------------------------
    /// After so long without a command it ends.
    // ------------------------------------------------------------
    pub idle_exit: Duration,

    // ----------------------------------------------------------------------
    /// After so long without a command the card is freed; None takes
    /// `idle_minutes` of the config.toml of the caller.
    // ----------------------------------------------------------------------
    pub idle_free: Option<Duration>,

    // ------------------------------------------------------------
    /// What is kept on the graphics card.
    // ------------------------------------------------------------
    pub card: Card,
}

impl Daemon {
    // ----------------------------------------------------------------------
    /// The program in the file `program`, with the usual times.
    ///
    /// Where that file cannot be read, the build is empty and every
    /// command runs without a daemon.
    // ----------------------------------------------------------------------
    pub fn new(program: PathBuf, sections: Vec<Section>) -> Daemon {
        let build = build_of(&program).unwrap_or_default();
        Daemon {
            sections,
            program,
            build,
            idle_exit: IDLE_EXIT,
            idle_free: None,
            card: Card::default(),
        }
    }
}
