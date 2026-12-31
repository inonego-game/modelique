/* BLOCK_HEADER_BEGIN =======================================================================
File    : server.rs
Updated : 2026-12-31

# Description
The daemon itself: takes one command per connection, runs each on a thread of its own, frees the
card after a while and ends after a long while without one.

# Notes and constraints
Nothing here reads or changes the current folder or environment of the process; each command gets
those of its caller. A command that was begun runs to its end, however its caller goes.
Commands of one work folder wait for each other by the locks of that folder, not by anything here.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use modelique_core::run::{Context, run};
use modelique_core::settings::User;
use serde_json::{Value, json};

use crate::Daemon;
use crate::door::{Door, Place, secret};
use crate::wire::{self, GREET, GREETING, Timed};

// --------------------------------------------------------------------------------
/// How long one line of an answer may wait for a caller that does not
/// take it, before the rest is dropped.
// --------------------------------------------------------------------------------
const DELIVER: Duration = Duration::from_secs(60);

// ------------------------------------------------------------
/// The most that a request may be long.
// ------------------------------------------------------------
const REQUEST: u64 = 16 << 20;

// ----------------------------------------------------------------------
/// The most connections that may be waiting to show the token at once;
/// more are closed as they come.
// ----------------------------------------------------------------------
const STRANGERS: usize = 128;

// ----------------------------------------------------------------------
/// The stack of the thread of a command, that of a main thread on Linux.
// ----------------------------------------------------------------------
const STACK: usize = 8 << 20;

// ----------------------------------------------------------------------
/// The time until the card is freed where config.toml says nothing else.
// ----------------------------------------------------------------------
const IDLE_FREE: Duration = Duration::from_secs(5 * 60);

// ============================================================
/// What the threads of the daemon share.
// ============================================================
struct Shared {
    daemon: Arc<Daemon>,
    place: Place,
    token: String,
    proof: String,
    port: u16,
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    // ------------------------------------------------------------
    /// Connections that have not shown the token yet.
    // ------------------------------------------------------------
    strangers: usize,
    // ------------------------------------------------------------
    /// Connections of callers that are not through yet; it ends after the last.
    // ------------------------------------------------------------
    open: usize,
    // ------------------------------------------------------------
    /// Commands that are being run.
    // ------------------------------------------------------------
    running: usize,
    // ------------------------------------------------------------
    /// When the last command ended, or the daemon began.
    // ------------------------------------------------------------
    last: Instant,
    idle_free: Duration,
    freed: bool,
    // ------------------------------------------------------------
    /// The lock of the daemon; None once it takes no more commands.
    // ------------------------------------------------------------
    lock: Option<File>,
}

// ============================================================
/// One command that a caller asks for.
// ============================================================
struct Request {
    cwd: PathBuf,
    env: BTreeMap<String, String>,
    args: Vec<String>,
}

// ============================================================
/// Output of a command, sent off line by line as it comes.
// ============================================================
struct Lines {
    name: &'static str,
    part: Vec<u8>,
    to: Sender<Value>,
}

// --------------------------------------------------------------------------------
/// Be the daemon until there is nothing to do for long or it is told to
/// end. Returns at once where another one is there already.
// --------------------------------------------------------------------------------
pub(crate) fn serve(daemon: Arc<Daemon>, place: Place) -> Result<(), String> {
    place.make_folder()?;
    let Some(lock) = place.hold()? else {
        return Ok(());
    };

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let door = Door {
        port,
        token: secret(),
        proof: secret(),
        pid: std::process::id(),
    };
    place.write(&door)?;

    let shared = Arc::new(Shared {
        daemon,
        place,
        token: door.token,
        proof: door.proof,
        port,
        state: Mutex::new(State {
            strangers: 0,
            open: 0,
            running: 0,
            last: Instant::now(),
            idle_free: IDLE_FREE,
            freed: true,
            lock: Some(lock),
        }),
        changed: Condvar::new(),
    });
    let heard = shared.clone();
    thread::spawn(move || heard.listen(listener));
    shared.watch();
    Ok(())
}

impl Shared {
    // region: state

    fn state(&self) -> MutexGuard<'_, State> {
        // A thread that panicked left the numbers right: what it took is given back as it unwinds.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // ------------------------------------------------------------
    /// Take no more commands; those that run go on to their end.
    // ------------------------------------------------------------
    fn close(&self, state: &mut State) {
        if state.lock.is_none() {
            return;
        }

        // Before the door goes, so that who finds none can still wait for this process.
        self.place.mark_ending();
        self.place.remove(&self.token);
        // Another daemon may begin at once, while this one finishes what it has.
        state.lock = None;
        // Wakes the thread that listens, so that it stops.
        let here = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        drop(TcpStream::connect_timeout(&here, GREET));
        self.changed.notify_all();
    }

    // ----------------------------------------------------------------------
    /// Free the card and end when their times are up. Returns once no more
    /// commands are taken and all connections of callers are through.
    // ----------------------------------------------------------------------
    fn watch(&self) {
        let mut state = self.state();
        loop {
            let closing = state.lock.is_none();
            if closing && state.open == 0 {
                return;
            }

            // Nothing is due while a command runs; its end is told.
            let mut until = None;
            if !closing && state.running == 0 {
                let idle = state.last.elapsed();
                if idle >= self.daemon.idle_exit {
                    self.close(&mut state);
                    continue;
                }

                let free = self.daemon.idle_free.unwrap_or(state.idle_free);
                if !state.freed && idle >= free {
                    state.freed = true;
                    drop(state);
                    (self.daemon.card.release)();
                    state = self.state();
                    continue;
                }

                let due = match state.freed {
                    true => self.daemon.idle_exit,
                    false => free.min(self.daemon.idle_exit),
                };
                until = Some(due.saturating_sub(idle));
            }

            state = match until {
                Some(until) => {
                    let waited = self.changed.wait_timeout(state, until);
                    waited.unwrap_or_else(PoisonError::into_inner).0
                }
                None => {
                    let waited = self.changed.wait(state);
                    waited.unwrap_or_else(PoisonError::into_inner)
                }
            };
        }
    }

    // endregion: state

    // region: connections

    fn listen(self: Arc<Self>, listener: TcpListener) {
        for stream in listener.incoming() {
            let mut state = self.state();
            if state.lock.is_none() {
                return;
            }

            let Ok(stream) = stream else {
                drop(state);
                // Such as too many open files: give the others a moment to close theirs.
                thread::sleep(Duration::from_millis(100));
                continue;
            };
            if state.strangers >= STRANGERS {
                continue;
            }
            state.strangers += 1;
            drop(state);

            let shared = self.clone();
            thread::spawn(move || shared.answer(&stream));
        }
    }

    // ----------------------------------------------------------------------
    /// Serve one connection. Whoever does not show the token gets nothing,
    /// and holds nothing up: the daemon ends without waiting for it.
    // ----------------------------------------------------------------------
    fn answer(&self, stream: &TcpStream) {
        let mut from = BufReader::new(Timed {
            stream,
            until: Some(Instant::now() + GREET),
        });
        let shown = wire::wait(stream, Some(GREET), Some(DELIVER)).is_ok()
            && wire::receive(&mut from, GREETING).is_some_and(|greeting| {
                greeting["token"] == *self.token && greeting["build"] == *self.place.build()
            });

        let mut state = self.state();
        state.strangers -= 1;
        // One that is ending takes nobody new; the caller finds that out and asks the next one.
        if !shown || state.lock.is_none() {
            return;
        }
        state.open += 1;
        drop(state);

        self.take(stream, from);
        self.state().open -= 1;
        self.changed.notify_all();
    }

    // ----------------------------------------------------------------------
    /// Take the request of a caller that has shown the token. It also has
    /// to write where the daemon writes: a process with fewer rights than
    /// the daemon may be able to read the token, but cannot do that.
    // ----------------------------------------------------------------------
    fn take(&self, stream: &TcpStream, mut from: BufReader<Timed>) {
        let name = secret();
        let written = self.place.written(&name);
        let mut to = stream;
        if wire::send(&mut to, &json!({"hello": self.proof, "write": name})).is_err() {
            return;
        }

        from.get_mut().until = None;
        if stream.set_read_timeout(Some(GREET)).is_err() {
            return;
        }
        let request = wire::receive(&mut from, REQUEST);
        let may = written.try_exists().is_ok_and(|there| there);
        drop(fs::remove_file(written));
        let Some(request) = request.filter(|_| may) else {
            return;
        };

        match request["ask"].as_str() {
            Some("status") => self.tell(stream),
            Some("stop") => self.stop(stream),
            Some(_) => {}
            None => {
                if let Some(request) = Request::read(&request) {
                    self.run(request, stream);
                }
            }
        }
    }

    fn tell(&self, mut to: &TcpStream) {
        let running = self.state().running;
        let status = json!({
            "pid": std::process::id(),
            "running": running,
            "card_bytes": (self.daemon.card.held)(),
        });
        drop(wire::send(&mut to, &json!({"status": status})));
    }

    fn stop(&self, mut to: &TcpStream) {
        let mut state = self.state();
        self.close(&mut state);
        // Answered once the commands that were begun are done.
        while state.running > 0 {
            let waited = self.changed.wait(state);
            state = waited.unwrap_or_else(PoisonError::into_inner);
        }
        drop(state);
        drop(wire::send(&mut to, &json!({"ended": true})));
    }

    // ----------------------------------------------------------------------
    /// Run a command and hand its output on. The command never waits for
    /// the caller, and goes on when the caller is gone.
    // ----------------------------------------------------------------------
    fn run(&self, request: Request, mut to: &TcpStream) {
        {
            let mut state = self.state();
            if state.lock.is_none() {
                drop(wire::send(&mut to, &json!({"gone": true})));
                return;
            }
            state.running += 1;
        }

        let idle_free = idle_free(&request);
        let daemon = self.daemon.clone();
        let (lines, told) = channel();
        let command = thread::Builder::new().stack_size(STACK).spawn(move || {
            let mut out = Lines::new("out", lines.clone());
            let mut err = Lines::new("err", lines);
            let mut context = Context::new(request.cwd, request.env, &mut out, &mut err);
            run(&daemon.sections, &request.args, &mut context)
        });

        let mut heard = true;
        let code = match command {
            Ok(command) => {
                // Ends when the command is done and has dropped its outputs.
                for line in told {
                    heard = heard && wire::send(&mut to, &line).is_ok();
                }
                command.join().unwrap_or(2)
            }
            Err(e) => {
                let line = format!("error: a thread for the command could not be started: {e}");
                drop(wire::send(&mut to, &json!({"err": line})));
                2
            }
        };

        // Counted as ended before the caller hears of it, so that what it asks next finds it so.
        let mut state = self.state();
        state.running -= 1;
        state.last = Instant::now();
        state.freed = false;
        state.idle_free = idle_free.unwrap_or(state.idle_free);
        drop(state);
        self.changed.notify_all();

        if heard {
            drop(wire::send(&mut to, &json!({"done": code})));
        }
    }

    // endregion: connections
}

// ----------------------------------------------------------------------
/// What config.toml of the caller says about freeing the card; None
/// where it cannot be read.
// ----------------------------------------------------------------------
fn idle_free(request: &Request) -> Option<Duration> {
    let (mut out, mut err) = (io::sink(), io::sink());
    let context = Context::new(request.cwd.clone(), request.env.clone(), &mut out, &mut err);
    let user = User::load(&context).ok()?;
    Some(Duration::from_secs(user.idle_minutes.saturating_mul(60)))
}

impl Request {
    fn read(value: &Value) -> Option<Request> {
        let text = |value: &Value| value.as_str().map(String::from);
        let env = value["env"].as_object()?.iter();
        let env = env.map(|(name, value)| Some((name.clone(), text(value)?)));
        Some(Request {
            cwd: text(&value["cwd"])?.into(),
            env: env.collect::<Option<_>>()?,
            args: value["args"]
                .as_array()?
                .iter()
                .map(text)
                .collect::<Option<_>>()?,
        })
    }
}

impl Lines {
    fn new(name: &'static str, to: Sender<Value>) -> Lines {
        Lines {
            name,
            part: Vec::new(),
            to,
        }
    }

    fn pass(&self, line: &[u8]) {
        let line = String::from_utf8_lossy(line);
        // The other end is kept until this one is dropped.
        drop(self.to.send(json!({ self.name: line })));
    }
}

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.part.extend_from_slice(bytes);
        while let Some(end) = self.part.iter().position(|&byte| byte == b'\n') {
            self.pass(&self.part[..end]);
            self.part.drain(..=end);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Lines {
    fn drop(&mut self) {
        if !self.part.is_empty() {
            self.pass(&self.part);
        }
    }
}
