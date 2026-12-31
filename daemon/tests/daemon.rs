/* BLOCK_HEADER_BEGIN =======================================================================
File    : daemon.rs
Updated : 2026-12-30

# Description
The daemon with real processes: this file is both the tests and the program that they start, with
commands of its own that show where and how they ran.

# Notes and constraints
It has its own main. Every test has a home folder of its own and so a daemon of its own, which it
ends; one that is left anyway ends after half a minute without a command.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command as Process, ExitCode, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use modelique_core::command::{Args, Command, Section, Touches};
use modelique_core::commands::SHARED;
use modelique_core::run::{Context, Failure, Reply, run};
use modelique_daemon::{Card, Daemon, STATUS, STOP, build_of, call};

const IDLE_EXIT: Duration = Duration::from_secs(30);
const HOME: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

// ----------------------------------------------------------------------
/// Set for a program that is started by a test to be a caller.
// ----------------------------------------------------------------------
const CALLER: &str = "modelique-test-caller";

// ------------------------------------------------------------
/// The folder of the daemon that this process is.
// ------------------------------------------------------------
static SERVED: OnceLock<PathBuf> = OnceLock::new();

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let first = words.first().map(String::as_str).unwrap_or_default();
    match first {
        "--daemon-start" | "--daemon-serve" => as_program(&words),
        CALLER => as_program(&words[1..]),
        filter => tests(filter),
    }
}

// region: the program

fn as_program(words: &[String]) -> ExitCode {
    if let [word, folder, ..] = words
        && word == "--daemon-serve"
    {
        SERVED.get_or_init(|| folder.into());
    }

    let mut daemon = this_program();
    if let Some(millis) = std::env::var("TEST_IDLE_EXIT")
        .ok()
        .and_then(|text| text.parse().ok())
    {
        daemon.idle_exit = Duration::from_millis(millis);
    }

    let cwd = std::env::current_dir().unwrap();
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    ExitCode::from(call(daemon, words, &cwd, &env, &mut out, &mut err))
}

fn this_program() -> Daemon {
    let shared = [SHARED.commands, &[STATUS, STOP]].concat().leak();
    let sections = vec![
        Section {
            commands: shared,
            ..SHARED
        },
        Section {
            name: "t",
            about: "commands of the tests",
            commands: TESTING,
        },
    ];
    let mut daemon = Daemon::new(std::env::current_exe().unwrap(), sections);
    daemon.idle_exit = IDLE_EXIT;
    daemon.card = Card {
        held: || 3 << 20,
        release: || {
            if let Some(folder) = SERVED.get() {
                append(&folder.join("freed"), "freed");
            }
        },
    };
    daemon
}

const fn testing(
    name: &'static str,
    words: &'static [&'static str],
    run: fn(&Args, &mut Context) -> Result<Reply, Failure>,
) -> Command {
    Command {
        name,
        about: "for a test",
        words,
        options: &[],
        touches: Touches::Nothing,
        run,
    }
}

const TESTING: &[Command] = &[
    testing("pid", &[], |_, _| {
        let mut reply = Reply::new();
        reply.line(std::process::id().to_string());
        Ok(reply)
    }),
    testing("show", &["[word...]"], |args, context| {
        let mut reply = Reply::new();
        context.notice("about to show");
        reply.line(format!("folder {}", context.cwd().display()));
        reply.line(format!("probe {}", context.var("PROBE").unwrap_or("-")));
        reply.line(format!("words {}", args.all("[word...]").join("|")));
        context.notice("shown");
        Ok(reply)
    }),
    testing("panic", &[], |_, _| panic!("broken on purpose")),
    // Makes one file and waits for another, which only a command that runs at the same time makes.
    testing("meet", &["mine", "other"], |args, context| {
        append(&context.path(args.need("mine")?)?, "here");
        wait_for(&context.path(args.need("other")?)?)?;
        Ok(said("met"))
    }),
    testing("hold", &["started", "release", "done"], |args, context| {
        context.notice("holding");
        append(&context.path(args.need("started")?)?, "started");
        wait_for(&context.path(args.need("release")?)?)?;
        append(&context.path(args.need("done")?)?, "done");
        Ok(said("held"))
    }),
    // The daemon is gone in the middle, as when a C++ library crashes.
    testing("die", &["mark"], |args, context| {
        append(&context.path(args.need("mark")?)?, "ran");
        std::process::exit(3);
    }),
];

fn said(text: &str) -> Reply {
    let mut reply = Reply::new();
    reply.line(text);
    reply
}

fn append(path: &Path, line: &str) {
    let mut file = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    writeln!(file, "{line}").unwrap();
}

fn wait_for(path: &Path) -> Result<(), Failure> {
    let begun = Instant::now();
    while !path.exists() {
        if begun.elapsed() > Duration::from_secs(20) {
            return Err(format!("{} did not come", path.display()).into());
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

// endregion: the program

// region: what the tests share

// ============================================================
/// A home folder and a current folder of one test.
// ============================================================
struct Scratch {
    home: PathBuf,
    work: PathBuf,
}

// ============================================================
/// What one command said.
// ============================================================
#[derive(Debug, PartialEq)]
struct Said {
    code: u8,
    out: String,
    err: String,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        // A folder of this run: a daemon of the last one, started late by a test with many callers,
        // may still be in its folder for half a minute.
        // Taken apart and put together so that it has one kind of separator, as the commands say it.
        let all: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .components()
            .collect();
        let all = all.join("daemon");
        for old in fs::read_dir(&all).into_iter().flatten().flatten() {
            if old.file_name() != *std::process::id().to_string() {
                drop(fs::remove_dir_all(old.path()));
            }
        }
        let root = all.join(std::process::id().to_string()).join(name);
        let (home, work) = (root.join("home"), root.join("work"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&work).unwrap();
        Scratch { home, work }
    }

    fn env(&self) -> BTreeMap<String, String> {
        let mut env: BTreeMap<String, String> = std::env::vars().collect();
        // Windows does not tell capital and small letters apart, and there is one name for each.
        env.retain(|name, _| {
            !name.eq_ignore_ascii_case(HOME) && !name.eq_ignore_ascii_case("PROBE")
        });
        env.insert(HOME.into(), self.home.display().to_string());
        env
    }

    fn run(&self, words: &[&str]) -> Said {
        said_by(this_program(), words, &self.work, &self.env())
    }

    fn pid(&self) -> u32 {
        let said = self.run(&["t", "pid"]);
        assert_eq!((said.code, said.err.as_str()), (0, ""), "{said:?}");
        said.out.trim().parse().unwrap()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.work.join(name)
    }

    fn modelique(&self) -> PathBuf {
        self.home.join(".modelique")
    }

    // ------------------------------------------------------------
    /// The daemons that say they take commands.
    // ------------------------------------------------------------
    fn doors(&self) -> usize {
        let entries = fs::read_dir(self.modelique())
            .into_iter()
            .flatten()
            .flatten();
        entries
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|ending| ending == "json")
            })
            .count()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Some tests leave no daemon, and then this only says so.
        self.run(&["daemon", "stop"]);
    }
}

fn said_by(daemon: Daemon, words: &[&str], cwd: &Path, env: &BTreeMap<String, String>) -> Said {
    let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = call(daemon, &words, cwd, env, &mut out, &mut err);
    Said {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

fn caller(program: &Path, scratch: &Scratch, words: &[&str]) -> Process {
    let mut process = Process::new(program);
    process
        .arg(CALLER)
        .args(words)
        .current_dir(&scratch.work)
        .env_clear()
        .envs(scratch.env())
        .stdin(Stdio::null());
    process
}

fn until(what: &str, done: impl Fn() -> bool) {
    let begun = Instant::now();
    while !done() {
        assert!(
            begun.elapsed() < Duration::from_secs(20),
            "{what} did not happen"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn lines(path: &Path) -> usize {
    fs::read_to_string(path)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

// endregion: what the tests share

// region: tests

fn the_first_command_starts_it_and_it_stays() {
    let scratch = Scratch::new("starts");
    let asked = scratch.run(&["daemon", "status"]);
    assert_eq!(
        asked.out, "the daemon is not on\n",
        "asking must not start it"
    );

    let pid = scratch.pid();
    assert_ne!(pid, std::process::id(), "the command ran here");
    assert_eq!(scratch.pid(), pid);

    let status = scratch.run(&["daemon", "status"]);
    let wanted =
        format!("the daemon is on (pid {pid}), 0 commands running, 3 MB on the graphics card\n");
    assert_eq!(status.out, wanted);
    let status = scratch.run(&["daemon", "status", "--json"]);
    let status: serde_json::Value = serde_json::from_str(&status.out).unwrap();
    assert_eq!((&status["on"], &status["pid"]), (&true.into(), &pid.into()));

    assert_eq!(scratch.run(&["daemon", "stop"]).out, "the daemon ended\n");
    assert_eq!(scratch.doors(), 0);
    assert_eq!(
        scratch.run(&["daemon", "stop"]).out,
        "the daemon is not on\n"
    );
    assert_ne!(scratch.pid(), pid);
}

fn commands_say_the_same_with_and_without_it() {
    let scratch = Scratch::new("same");
    let triangle = "o flat\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    let lines: &[&[&str]] = &[
        &["open", "flat.obj", "--into", "folder"],
        &["status", "--work", "folder"],
        &["status", "--work", "folder", "--json"],
        &["undo", "--work", "folder", "--state", "1"],
        &["undo", "--work", "folder", "--state", "9", "--json"],
        &["undo", "--work", "folder"],
        &["status", "--work", "nowhere"],
        &["status", "--wrok", "folder"],
        &["stauts"],
        &["mesh", "--help"],
        &["--version"],
    ];

    let (here, there) = (scratch.work.join("here"), scratch.work.join("there"));
    let mut codes = Vec::new();
    for folder in [&here, &there] {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join("flat.obj"), triangle).unwrap();
    }
    for words in lines {
        let daemon = this_program();
        let words_owned: Vec<String> = words.iter().map(|word| word.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut context = Context::new(here.clone(), scratch.env(), &mut out, &mut err);
        let direct = run(&daemon.sections, &words_owned, &mut context);

        let sent = said_by(daemon, words, &there, &scratch.env());
        // The folders differ in their names only; JSON writes a backslash twice.
        let alike = |text: &[u8], folder: &Path| {
            let folder = folder.display().to_string();
            let text = String::from_utf8(text.to_vec()).unwrap();
            text.replace(&folder.replace('\\', "\\\\"), "FOLDER")
                .replace(&folder, "FOLDER")
        };
        let direct = (direct, alike(&out, &here), alike(&err, &here));
        let sent = (
            sent.code,
            alike(sent.out.as_bytes(), &there),
            alike(sent.err.as_bytes(), &there),
        );
        assert_eq!(sent, direct, "{words:?}");
        codes.push(sent.0);
    }
    assert!(codes.contains(&0) && codes.contains(&1), "{codes:?}");
    assert_eq!(scratch.doors(), 1, "the commands did not go to a daemon");
}

fn each_caller_has_its_own_folder_and_environment() {
    let scratch = Scratch::new("own");
    scratch.pid();
    thread::scope(|scope| {
        for name in ["one", "two", "three", "four"] {
            let scratch = &scratch;
            scope.spawn(move || {
                let folder = scratch.work.join(name);
                fs::create_dir_all(&folder).unwrap();
                let mut env = scratch.env();
                env.insert("PROBE".into(), name.into());
                for _ in 0..10 {
                    let said = said_by(this_program(), &["t", "show", "a b", name], &folder, &env);
                    let wanted = format!(
                        "folder {}\nprobe {name}\nwords a b|{name}\n",
                        folder.display()
                    );
                    assert_eq!(said.out, wanted);
                    assert_eq!(said.err, "about to show\nshown\n");
                }
            });
        }
    });
}

fn commands_run_at_the_same_time() {
    let scratch = Scratch::new("meet");
    scratch.pid();
    thread::scope(|scope| {
        let one = scope.spawn(|| scratch.run(&["t", "meet", "a", "b"]));
        let two = scope.spawn(|| scratch.run(&["t", "meet", "b", "a"]));
        for said in [one.join().unwrap(), two.join().unwrap()] {
            assert_eq!((said.code, said.out.as_str()), (0, "met\n"), "{said:?}");
        }
    });
}

fn a_panic_costs_only_its_command() {
    let scratch = Scratch::new("panic");
    let pid = scratch.pid();
    thread::scope(|scope| {
        let other = scope.spawn(|| scratch.run(&["t", "hold", "started", "release", "done"]));
        until("the other command", || scratch.file("started").exists());

        let broken = scratch.run(&["t", "panic"]);
        assert_eq!(
            (broken.code, broken.err.as_str()),
            (2, "error: internal error: broken on purpose\n")
        );
        let broken = scratch.run(&["t", "panic", "--json"]);
        assert_eq!(broken.code, 2);
        assert!(broken.out.contains("broken on purpose"), "{broken:?}");

        append(&scratch.file("release"), "go");
        let other = other.join().unwrap();
        assert_eq!((other.code, other.out.as_str()), (0, "held\n"), "{other:?}");
    });
    assert_eq!(scratch.pid(), pid);
}

fn many_that_start_it_at_once_get_one() {
    let scratch = Scratch::new("at-once");
    let mut pids = thread::scope(|scope| {
        let asked: Vec<_> = (0..8).map(|_| scope.spawn(|| scratch.pid())).collect();
        asked
            .into_iter()
            .map(|one| one.join().unwrap())
            .collect::<Vec<_>>()
    });
    pids.dedup();
    assert_eq!(pids.len(), 1, "{pids:?}");
    assert_eq!(scratch.doors(), 1);
}

// The build is only a name here: a test that copied its own program and ran the copy was taken for
// malware by antivirus software, which then refused to run the test at all.
fn another_build_gets_its_own_and_neither_ends_the_other() {
    let scratch = Scratch::new("builds");
    let another = || {
        let mut daemon = this_program();
        daemon.build = "another".into();
        // No command of this program ends it.
        daemon.idle_exit = Duration::from_secs(5);
        daemon
    };
    let pid = |daemon: Daemon| {
        let said = said_by(daemon, &["t", "pid"], &scratch.work, &scratch.env());
        assert_eq!((said.code, said.err.as_str()), (0, ""), "{said:?}");
        said.out.trim().parse::<u32>().unwrap()
    };

    let first = pid(this_program());
    let second = pid(another());
    assert_ne!(second, first);
    assert_eq!(
        pid(this_program()),
        first,
        "the first one was ended by the other"
    );
    assert_eq!(scratch.doors(), 2);

    scratch.run(&["daemon", "stop"]);
    assert_eq!(
        pid(another()),
        second,
        "stopping one build stopped the other"
    );
    until("the end of the other", || scratch.doors() == 0);
}

fn a_build_is_told_by_the_program_file() {
    let scratch = Scratch::new("told");
    let (one, two) = (scratch.home.join("one"), scratch.home.join("two"));
    fs::write(&one, "a program").unwrap();
    fs::write(&two, "a program").unwrap();
    let written = fs::metadata(&one).unwrap().modified().unwrap();
    let of = |path: &Path| build_of(path).unwrap();
    let touch = |path: &Path, time| {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    };

    touch(&two, written);
    assert_eq!(
        of(&two),
        of(&one),
        "the same file in another place is another build"
    );
    touch(&two, written + Duration::from_secs(1));
    assert_ne!(of(&two), of(&one), "a file written later is the same build");
    fs::write(&two, "a longer program").unwrap();
    touch(&two, written);
    assert_ne!(of(&two), of(&one), "a longer file is the same build");
}

fn it_ends_when_there_is_nothing_to_do() {
    let scratch = Scratch::new("idle");
    let mut short = this_program();
    short.idle_exit = Duration::from_millis(300);
    let first = said_by(short, &["t", "pid"], &scratch.work, &scratch.env());
    until("its end", || scratch.doors() == 0);
    assert_ne!(scratch.pid().to_string(), first.out.trim());
}

fn it_does_not_end_while_a_command_runs() {
    let scratch = Scratch::new("busy");
    thread::scope(|scope| {
        let command = scope.spawn(|| {
            let mut short = this_program();
            short.idle_exit = Duration::from_millis(200);
            let words = ["t", "hold", "started", "release", "done"];
            said_by(short, &words, &scratch.work, &scratch.env())
        });
        until("the command", || scratch.file("started").exists());
        thread::sleep(Duration::from_millis(600));
        assert_eq!(scratch.doors(), 1);
        append(&scratch.file("release"), "go");
        assert_eq!(command.join().unwrap().code, 0);
    });
    until("its end", || scratch.doors() == 0);
}

fn a_command_may_take_long() {
    let scratch = Scratch::new("long");
    thread::scope(|scope| {
        let command = scope.spawn(|| scratch.run(&["t", "hold", "started", "release", "done"]));
        until("the command", || scratch.file("started").exists());
        // Longer than either side waits for the other to greet, with nothing said meanwhile.
        thread::sleep(Duration::from_secs(7));
        append(&scratch.file("release"), "go");
        let command = command.join().unwrap();
        assert_eq!(
            (command.code, command.out.as_str()),
            (0, "held\n"),
            "{command:?}"
        );
    });
}

fn told_to_stop_it_finishes_what_it_has() {
    let scratch = Scratch::new("stop");
    let pid = scratch.pid();
    thread::scope(|scope| {
        let command = scope.spawn(|| scratch.run(&["t", "hold", "started", "release", "done"]));
        until("the command", || scratch.file("started").exists());
        let stop = scope.spawn(|| scratch.run(&["daemon", "stop"]));
        until("it takes no more", || scratch.doors() == 0);

        // The next command does not wait for the old one.
        let next = scratch.pid();
        assert_ne!(next, pid);
        if stop.is_finished() {
            panic!(
                "stop answered while a command still ran: {:?}",
                stop.join().unwrap()
            );
        }

        append(&scratch.file("release"), "go");
        let command = command.join().unwrap();
        assert_eq!(
            (command.code, command.out.as_str()),
            (0, "held\n"),
            "{command:?}"
        );
        assert_eq!(stop.join().unwrap().out, "the daemon ended\n");
    });
}

fn a_command_goes_on_when_its_caller_is_gone() {
    let scratch = Scratch::new("gone");
    scratch.pid();
    let program = std::env::current_exe().unwrap();
    let words = ["t", "hold", "started", "release", "done"];
    let mut asking = caller(&program, &scratch, &words)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    until("the command", || scratch.file("started").exists());
    asking.kill().unwrap();
    asking.wait().unwrap();

    append(&scratch.file("release"), "go");
    until("the end of the command", || scratch.file("done").exists());
}

fn a_lost_daemon_fails_the_command_and_it_is_not_run_again() {
    let scratch = Scratch::new("lost");
    let pid = scratch.pid();
    let said = scratch.run(&["t", "die", "mark"]);
    assert_eq!(said.code, 2);
    assert!(
        said.err.starts_with("error: the daemon stopped before"),
        "{said:?}"
    );
    assert_eq!(lines(&scratch.file("mark")), 1);
    assert_ne!(scratch.pid(), pid);

    let said = scratch.run(&["t", "die", "mark", "--json"]);
    assert_eq!((said.code, said.err.as_str()), (2, ""));
    let said: serde_json::Value = serde_json::from_str(&said.out).unwrap();
    assert_eq!(said["exit"], 2);
}

// A connection to the daemon of a scratch home, and what its door file says.
fn knock(scratch: &Scratch) -> (TcpStream, serde_json::Value) {
    let door = fs::read_dir(scratch.modelique())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ending| ending == "json"))
        .expect("no daemon");
    let door: serde_json::Value = serde_json::from_slice(&fs::read(door).unwrap()).unwrap();
    let port = u16::try_from(door["port"].as_u64().unwrap()).unwrap();
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    (stream, door)
}

// How long until the daemon closes a connection that says one byte now and then, and no token.
fn closed_after(mut stream: TcpStream) -> Duration {
    let begun = Instant::now();
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    while begun.elapsed() < Duration::from_secs(15) {
        if stream.write_all(b" ").is_err() {
            break;
        }
        match stream.read(&mut [0]) {
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            _ => break,
        }
    }
    begun.elapsed()
}

fn a_caller_without_the_token_holds_nothing() {
    let scratch = Scratch::new("strangers");
    scratch.pid();

    // However slowly it says it, the time for all of it is one.
    let (slow, _) = knock(&scratch);
    let after = closed_after(slow);
    assert!(after < Duration::from_secs(8), "closed after {after:?}");

    // Nor is its end waited for.
    let (slow, _) = knock(&scratch);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(scratch.run(&["daemon", "stop"]).out, "the daemon ended\n");
    let after = closed_after(slow);
    assert!(after < Duration::from_secs(2), "it lived on for {after:?}");
}

fn who_cannot_write_where_it_writes_gets_nothing() {
    let scratch = Scratch::new("rights");
    let pid = scratch.pid();
    let ask = |makes_the_file: bool| {
        let (stream, door) = knock(&scratch);
        let mut from = BufReader::new(&stream);
        let mut to = &stream;
        let greeting = serde_json::json!({"token": door["token"], "build": door["build"]});
        writeln!(to, "{greeting}").unwrap();
        let mut answer = String::new();
        from.read_line(&mut answer).unwrap();
        let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();

        let build = door["build"].as_str().unwrap();
        let name = answer["write"].as_str().unwrap();
        let file = scratch
            .modelique()
            .join(format!("daemon-{build}.write-{name}"));
        if makes_the_file {
            fs::write(&file, "").unwrap();
        }
        writeln!(to, "{}", serde_json::json!({"ask": "stop"})).unwrap();
        let mut said = String::new();
        drop(from.read_to_string(&mut said));
        assert!(!file.exists(), "the file was left");
        said
    };

    assert_eq!(ask(false), "", "it was answered");
    assert_eq!(scratch.pid(), pid, "it was obeyed");
    assert_eq!(ask(true), "{\"ended\":true}\n");
}

fn without_a_daemon_the_command_runs_here() {
    let scratch = Scratch::new("without");
    let own = format!("{}\n", std::process::id());

    let not_a_program = scratch.home.join("text.bin");
    fs::write(&not_a_program, "no program").unwrap();
    let mut daemon = Daemon::new(not_a_program, this_program().sections);
    daemon.idle_exit = IDLE_EXIT;
    let said = said_by(daemon, &["t", "pid"], &scratch.work, &scratch.env());
    assert_eq!((said.code, &said.out), (0, &own), "{said:?}");
    assert!(
        said.err.starts_with("the daemon could not be used ("),
        "{said:?}"
    );
    assert_eq!(said.err.lines().count(), 1, "{said:?}");

    let mut env = scratch.env();
    env.remove(HOME);
    let said = said_by(this_program(), &["t", "pid"], &scratch.work, &env);
    assert_eq!((said.code, &said.out), (0, &own), "{said:?}");
    assert!(said.err.contains("there is no home folder"), "{said:?}");
}

fn it_keeps_nothing_of_the_caller_open() {
    let scratch = Scratch::new("pipes");
    let program = std::env::current_exe().unwrap();
    let begun = Instant::now();
    // Reads both outputs to their ends, which come only when nobody holds them any more.
    let done = caller(&program, &scratch, &["t", "pid"]).output().unwrap();
    assert!(done.status.success(), "{done:?}");
    assert!(
        begun.elapsed() < IDLE_EXIT / 2,
        "the daemon held the outputs of the caller"
    );
    assert_eq!(scratch.doors(), 1);
}

fn it_frees_the_card_after_a_while() {
    let scratch = Scratch::new("frees");
    let freed = scratch.modelique().join("freed");
    let short = || {
        let mut daemon = this_program();
        daemon.idle_free = Some(Duration::from_millis(200));
        daemon
    };
    let ask = || said_by(short(), &["t", "pid"], &scratch.work, &scratch.env()).out;

    let pid = ask();
    until("freeing", || lines(&freed) == 1);
    thread::sleep(Duration::from_millis(500));
    assert_eq!(lines(&freed), 1, "freed again with nothing done since");
    assert_eq!(ask(), pid, "freeing ended it");
    until("freeing after the next command", || lines(&freed) == 2);
}

fn the_time_until_it_frees_is_that_of_config_toml() {
    let scratch = Scratch::new("config");
    let mut env = scratch.env();
    env.retain(|name, _| !name.eq_ignore_ascii_case("APPDATA") && name != "XDG_CONFIG_HOME");
    let base = scratch.home.join("config");
    env.insert("APPDATA".into(), base.display().to_string());
    env.insert("XDG_CONFIG_HOME".into(), base.display().to_string());
    let folder = match cfg!(target_os = "macos") {
        true => scratch.home.join("Library/Application Support/modelique"),
        false => base.join("modelique"),
    };
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("config.toml"), "[worker]\nidle_minutes = 0\n").unwrap();

    said_by(this_program(), &["t", "pid"], &scratch.work, &env);
    let freed = scratch.modelique().join("freed");
    until("freeing", || lines(&freed) == 1);
}

// endregion: tests

fn tests(filter: &str) -> ExitCode {
    macro_rules! all {
        ($($test:ident),* $(,)?) => {
            [$((stringify!($test), $test as fn())),*]
        };
    }
    let all = all![
        the_first_command_starts_it_and_it_stays,
        commands_say_the_same_with_and_without_it,
        each_caller_has_its_own_folder_and_environment,
        commands_run_at_the_same_time,
        a_panic_costs_only_its_command,
        many_that_start_it_at_once_get_one,
        another_build_gets_its_own_and_neither_ends_the_other,
        a_build_is_told_by_the_program_file,
        it_ends_when_there_is_nothing_to_do,
        it_does_not_end_while_a_command_runs,
        a_command_may_take_long,
        told_to_stop_it_finishes_what_it_has,
        a_command_goes_on_when_its_caller_is_gone,
        a_lost_daemon_fails_the_command_and_it_is_not_run_again,
        without_a_daemon_the_command_runs_here,
        it_keeps_nothing_of_the_caller_open,
        it_frees_the_card_after_a_while,
        the_time_until_it_frees_is_that_of_config_toml,
        a_caller_without_the_token_holds_nothing,
        who_cannot_write_where_it_writes_gets_nothing,
    ];

    let wanted = |name: &str| filter.is_empty() || filter.starts_with('-') || name.contains(filter);
    let failed: Vec<&str> = thread::scope(|scope| {
        let begun: Vec<_> = all
            .iter()
            .filter(|test| wanted(test.0))
            .map(|&(name, test)| {
                let timed = move || {
                    let begun = Instant::now();
                    test();
                    println!("    {name}: {:.1} s", begun.elapsed().as_secs_f64());
                };
                (name, scope.spawn(timed))
            })
            .collect();
        let done = begun.into_iter().filter_map(|(name, test)| {
            let ok = test.join().is_ok();
            println!("test {name} ... {}", if ok { "ok" } else { "FAILED" });
            (!ok).then_some(name)
        });
        done.collect()
    });

    if failed.is_empty() {
        println!("\ntest result: ok");
        return ExitCode::SUCCESS;
    }
    println!("\ntest result: FAILED: {failed:?}");
    ExitCode::from(101)
}
