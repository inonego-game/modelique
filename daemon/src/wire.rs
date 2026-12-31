/* BLOCK_HEADER_BEGIN =======================================================================
File    : wire.rs
Updated : 2026-12-30

# Description
What goes over the connection: one JSON object per line.

# Notes and constraints
A caller sends {"token","build"} and the daemon answers {"hello": proof, "write": name}. The caller
makes an empty file of that name in the folder of the daemons and then sends one request:
{"cwd","env","args"}, {"ask":"status"} or {"ask":"stop"}. A command is answered with any number of
{"out": line} and {"err": line} and one {"done": code}; {"gone": true} says that the daemon is
ending and did not run it.
========================================================================= BLOCK_HEADER_END */

use std::io::{self, BufRead, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use serde_json::Value;

// --------------------------------------------------------------------------------
/// The most that a line may be long before the one who sends it has shown
/// the token.
// --------------------------------------------------------------------------------
pub(crate) const GREETING: u64 = 4096;

// ------------------------------------------------------------
/// How long either side waits for the other to greet.
// ------------------------------------------------------------
pub(crate) const GREET: Duration = Duration::from_secs(5);

// ----------------------------------------------------------------------
/// Reads a connection up to a point in time, however slowly the other
/// side sends; a time for each read alone would never run out.
// ----------------------------------------------------------------------
pub(crate) struct Timed<'a> {
    pub(crate) stream: &'a TcpStream,
    // ------------------------------------------------------------
    /// None once there is no such point any more.
    // ------------------------------------------------------------
    pub(crate) until: Option<Instant>,
}

impl Read for Timed<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if let Some(until) = self.until {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.stream.set_read_timeout(Some(left))?;
        }
        (&mut &*self.stream).read(buffer)
    }
}

// ------------------------------------------------------------
/// How long to wait for the other at most; None for as long as it takes.
// ------------------------------------------------------------
pub(crate) fn wait(
    stream: &TcpStream,
    read: Option<Duration>,
    write: Option<Duration>,
) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(read)?;
    stream.set_write_timeout(write)
}

pub(crate) fn send(to: &mut impl Write, value: &Value) -> io::Result<()> {
    // In one piece, so that small lines do not wait for each other.
    to.write_all(format!("{value}\n").as_bytes())
}

// ----------------------------------------------------------------------
/// The next line of at most `limit` bytes; None where the other side is
/// gone or sent no whole JSON line.
// ----------------------------------------------------------------------
pub(crate) fn receive(from: &mut impl BufRead, limit: u64) -> Option<Value> {
    let mut line = Vec::new();
    from.take(limit).read_until(b'\n', &mut line).ok()?;
    let line = line.strip_suffix(b"\n")?;
    serde_json::from_slice(line).ok()
}
