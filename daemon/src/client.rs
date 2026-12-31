/* BLOCK_HEADER_BEGIN =======================================================================
File    : client.rs
Updated : 2026-12-30

# Description
The side of the command line: hands a command to the daemon, starting it if need be, and writes out
what comes back. Runs the few commands that never go there, and those that cannot, itself.

# Notes and constraints
A command is only run here or sent again when it is certain that the daemon did not begin it. When
the daemon is gone in the middle of one, the command fails, since it may have changed the folder.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use modelique_core::run::{Context, run};
use serde_json::{Value, json};

use crate::door::{Door, Place, folder_of};
use crate::start::{SERVE, START};
use crate::wire::{self, GREET};
use crate::{Daemon, rights, server, start};

// ------------------------------------------------------------
/// How long a connection to a daemon may take.
// ------------------------------------------------------------
const CONNECT: Duration = Duration::from_millis(500);

// ----------------------------------------------------------------------
/// How long a daemon may take to be there; a first start is slow where
/// programs are scanned before they run.
// ----------------------------------------------------------------------
const START_WAIT: Duration = Duration::from_secs(10);

// ----------------------------------------------------------------------
/// How long until another one is started when none has come to be there.
// ----------------------------------------------------------------------
const START_AGAIN: Duration = Duration::from_secs(3);

// ============================================================
/// A connection to a daemon that has greeted.
// ============================================================
pub(crate) struct Link {
    // ----------------------------------------------------------------------
    /// Read and written through this one socket: a clone of it keeps times
    /// of its own on Windows.
    // ----------------------------------------------------------------------
    from: BufReader<TcpStream>,
}

// ============================================================
/// What became of a command that was sent.
// ============================================================
enum Sent {
    Ran(u8),
    // ------------------------------------------------------------
    /// The daemon is ending and did not begin it.
    // ------------------------------------------------------------
    NotBegun,
    Lost,
}

// --------------------------------------------------------------------------------
/// Run the command that the words name, with the current folder and
/// environment of the caller. Returns the exit code.
///
/// The words that start a daemon are taken here too, so a program hands
/// all of its words to this.
// --------------------------------------------------------------------------------
pub fn call(
    daemon: Daemon,
    words: &[String],
    cwd: &Path,
    env: &BTreeMap<String, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    if let Some(first @ (START | SERVE)) = words.first().map(String::as_str) {
        return background(daemon, first, &words[1..]);
    }

    // What cannot be written down cannot be sent.
    let Some(folder) = cwd.to_str().filter(|_| !stays_here(words)) else {
        return run_here(&daemon, words, cwd, env, out, err);
    };
    let request = json!({"cwd": folder, "env": env, "args": words});

    // More than once only when a daemon ended just as it was asked.
    for _ in 0..3 {
        let link = match place(&daemon, cwd, env).and_then(|place| reach(&daemon, &place)) {
            Ok(link) => link,
            Err(why) => {
                drop(writeln!(
                    err,
                    "the daemon could not be used ({why}); the command runs here"
                ));
                return run_here(&daemon, words, cwd, env, out, err);
            }
        };

        match send(link, &request, out, err) {
            Sent::Ran(code) => return code,
            Sent::NotBegun => continue,
            Sent::Lost => return lost(words, out, err),
        }
    }

    drop(writeln!(
        err,
        "the daemon ended each time it was asked; the command runs here"
    ));
    run_here(&daemon, words, cwd, env, out, err)
}

// ----------------------------------------------------------------------
/// Run a command in this process, as the daemon would.
// ----------------------------------------------------------------------
fn run_here(
    daemon: &Daemon,
    words: &[String],
    cwd: &Path,
    env: &BTreeMap<String, String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let mut context = Context::new(cwd.to_path_buf(), env.clone(), out, err);
    run(&daemon.sections, words, &mut context)
}

// ----------------------------------------------------------------------
/// Whether a command never goes to the daemon: help and the version have
/// nothing to read, the commands of the daemon have to be answered
/// without one, and waiting for comments and the viewer would hold it.
// ----------------------------------------------------------------------
fn stays_here(words: &[String]) -> bool {
    let first = words.first().map(String::as_str).unwrap_or("help");
    let waits = first == "comment" && words.get(1).is_some_and(|word| word == "wait");
    ["help", "daemon", "viewer"].contains(&first)
        || waits
        || words.iter().any(|word| word == "--help" || word == "-h")
        || words
            .iter()
            .filter(|word| *word != "--json")
            .eq(["--version"])
}

// ------------------------------------------------------------
/// Be the launcher or the daemon; its words were written by start.rs.
// ------------------------------------------------------------
fn background(mut daemon: Daemon, word: &str, rest: &[String]) -> u8 {
    let [folder, build, idle_exit, idle_free] = rest else {
        return 1;
    };
    daemon.build.clone_from(build);
    let millis = |text: &String| text.parse().ok().map(Duration::from_millis);
    daemon.idle_exit = millis(idle_exit).unwrap_or(daemon.idle_exit);
    daemon.idle_free = millis(idle_free);

    let place = Place::new(folder.into(), &daemon.build);
    let done = match word {
        START => start::launch(&daemon, &place),
        _ => server::serve(Arc::new(daemon), place.clone()),
    };
    match done {
        Ok(()) => 0,
        // Nobody hears it otherwise; the caller that waits reads it.
        Err(why) => {
            place.fail(&why);
            1
        }
    }
}

// region: reaching the daemon

fn place(daemon: &Daemon, cwd: &Path, env: &BTreeMap<String, String>) -> Result<Place, String> {
    if daemon.build.is_empty() {
        return Err("the program file cannot be read".into());
    }
    if rights::raised() {
        return Err("this process runs as administrator, and a daemon would share that".into());
    }

    let (mut out, mut err) = (io::sink(), io::sink());
    let context = Context::new(cwd.to_path_buf(), env.clone(), &mut out, &mut err);
    Ok(Place::new(folder_of(&context)?, &daemon.build))
}

// ------------------------------------------------------------
/// A daemon that is there, without starting one.
// ------------------------------------------------------------
pub(crate) fn find(place: &Place) -> Option<(Link, Door)> {
    let door = place.read()?;
    let link = greet(&door, place)?;
    Some((link, door))
}

// ----------------------------------------------------------------------
/// The daemon of this build, started if there is none. Of several callers
/// without one, one starts it and the others wait for it.
// ----------------------------------------------------------------------
fn reach(daemon: &Daemon, place: &Place) -> Result<Link, String> {
    let begun = Instant::now();
    let mut starting = None;
    let mut started: Option<Instant> = None;
    loop {
        if let Some((link, _)) = find(place) {
            return Ok(link);
        }

        if starting.is_none() {
            place.make_folder()?;
            starting = place.hold_start()?;
            if starting.is_some() {
                place.forget_failure();
                // One may have come to be between looking and holding.
                continue;
            }
        } else if started.is_none_or(|at| at.elapsed() >= START_AGAIN) {
            // Again only when the last one did not come to be, as one that found the old one ending.
            start::start(daemon, place)?;
            started = Some(Instant::now());
        }

        thread::sleep(Duration::from_millis(5));
        if let Some(why) = place.failure() {
            return Err(why);
        }
        if begun.elapsed() >= START_WAIT {
            return Err(format!(
                "it did not answer within {} seconds",
                START_WAIT.as_secs()
            ));
        }
    }
}

fn greet(door: &Door, place: &Place) -> Option<Link> {
    let here = SocketAddr::from((Ipv4Addr::LOCALHOST, door.port));
    let stream = TcpStream::connect_timeout(&here, CONNECT).ok()?;
    wire::wait(&stream, Some(GREET), Some(GREET)).ok()?;
    wire::send(
        &mut &stream,
        &json!({"token": door.token, "build": place.build()}),
    )
    .ok()?;
    let mut from = BufReader::new(stream);
    let answer = wire::receive(&mut from, wire::GREETING)?;
    if answer["hello"] != *door.proof {
        return None;
    }

    // A name of another shape could lead anywhere, so only one as a daemon makes them is written.
    let name = answer["write"].as_str()?;
    if name.len() != 32 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    File::create_new(place.written(name)).ok()?;
    Some(Link { from })
}

impl Link {
    // ----------------------------------------------------------------------
    /// Send one request. What comes back may take as long as it takes.
    // ----------------------------------------------------------------------
    pub(crate) fn ask(&mut self, request: &Value) -> Option<()> {
        let stream = self.from.get_ref();
        wire::send(&mut &*stream, request).ok()?;
        wire::wait(stream, None, Some(GREET)).ok()
    }

    pub(crate) fn next(&mut self) -> Option<Value> {
        wire::receive(&mut self.from, u64::MAX)
    }
}

// endregion: reaching the daemon

// region: a command

fn send(mut link: Link, request: &Value, out: &mut dyn Write, err: &mut dyn Write) -> Sent {
    if link.ask(request).is_none() {
        return Sent::Lost;
    }

    while let Some(said) = link.next() {
        if let Some(line) = said["out"].as_str() {
            drop(writeln!(out, "{line}"));
            drop(out.flush());
        } else if let Some(line) = said["err"].as_str() {
            drop(writeln!(err, "{line}"));
            drop(err.flush());
        } else if said["gone"] == true {
            return Sent::NotBegun;
        } else if let Some(code) = said["done"].as_u64() {
            return Sent::Ran(u8::try_from(code).unwrap_or(2));
        }
    }

    Sent::Lost
}

// ----------------------------------------------------------------------
/// Say that the daemon was lost in the middle of a command.
// ----------------------------------------------------------------------
fn lost(words: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let why = "the daemon stopped before the command was done; it may or may not have changed the \
               work folder, so look with modelique status before asking again";
    if words.iter().any(|word| word == "--json") {
        drop(writeln!(out, "{}", json!({"error": why, "exit": 2})));
    } else {
        drop(writeln!(err, "error: {why}"));
    }
    2
}

// endregion: a command
