/* BLOCK_HEADER_BEGIN =======================================================================
File    : commands.rs
Updated : 2026-12-31

# Description
`daemon status` and `daemon stop`.

# Notes and constraints
They are answered by the caller itself, which asks the daemon of its own build; neither starts one.
`daemon stop` answers only when the processes of the daemons that are ending are gone, so that the
program file is free by then.
========================================================================= BLOCK_HEADER_END */

use modelique_core::command::{Args, Command, Touches};
use modelique_core::run::{Context, Failure, Reply};
use serde_json::{Value, json};

use crate::client::{Link, find};
use crate::door::{Place, build_of, folder_of};

// ------------------------------------------------------------
/// `modelique daemon status`, for the shared commands.
// ------------------------------------------------------------
pub const STATUS: Command = Command {
    name: "daemon status",
    about: "whether the daemon is on and what it keeps on the graphics card",
    words: &[],
    options: &[],
    touches: Touches::Nothing,
    run: status,
};

// ------------------------------------------------------------
/// `modelique daemon stop`, for the shared commands.
// ------------------------------------------------------------
pub const STOP: Command = Command {
    name: "daemon stop",
    about: "end the daemon once it has finished its commands",
    words: &[],
    options: &[],
    touches: Touches::Nothing,
    run: stop,
};

fn status(_: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let mut reply = Reply::new();
    let Some((mut link, _)) = find(&place(context)?) else {
        reply.line("the daemon is not on");
        reply.set("on", false);
        return Ok(reply);
    };

    let answer = asked(&mut link, "status")?;
    let status = &answer["status"];
    let running = status["running"].as_u64().unwrap_or_default();
    let commands = match running {
        1 => "1 command running".into(),
        _ => format!("{running} commands running"),
    };
    let mut line = format!("the daemon is on (pid {}), {commands}", status["pid"]);
    if let Some(bytes) = status["card_bytes"].as_u64() {
        line += &format!(", {} MB on the graphics card", bytes.div_ceil(1 << 20));
    }

    reply.line(line);
    reply.set("on", true);
    for name in ["pid", "running", "card_bytes"] {
        reply.set(name, status[name].clone());
    }
    Ok(reply)
}

fn stop(_: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let mut reply = Reply::new();
    let place = place(context)?;
    let Some((mut link, _)) = find(&place) else {
        // One that was told to stop before may still be finishing its commands.
        place.wait_ended();
        reply.line("the daemon is not on");
        reply.set("ended", false);
        return Ok(reply);
    };

    asked(&mut link, "stop")?;
    // It answers from its process, which holds the program file until it is gone.
    place.wait_ended();
    reply.line("the daemon ended");
    reply.set("ended", true);
    Ok(reply)
}

// --------------------------------------------------------------------------------
/// The files of the daemons of this build and of the user of the caller.
// --------------------------------------------------------------------------------
fn place(context: &Context) -> Result<Place, Failure> {
    let program = std::env::current_exe().map_err(|e| Failure::Tool(e.to_string()))?;
    let build = build_of(&program).map_err(Failure::Tool)?;
    Ok(Place::new(folder_of(context)?, &build))
}

fn asked(link: &mut Link, what: &str) -> Result<Value, Failure> {
    link.ask(&json!({"ask": what}))
        .and_then(|()| link.next())
        .ok_or_else(|| Failure::Tool("the daemon stopped answering".into()))
}
