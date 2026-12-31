/* BLOCK_HEADER_BEGIN =======================================================================
File    : run.rs
Updated : 2026-12-31

# Description
Runs one command line: finds the command, runs it with what is known about the caller, and writes the answer.

# Notes and constraints
Nothing here reads or changes the state of the process. The caller hands in the current folder, the
environment and both outputs, so that one process can run commands of several callers at once.
Exit codes: 0 done, 1 something is wrong with the request or a file, 2 the tool itself failed.
========================================================================= BLOCK_HEADER_END */

use std::any::Any;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::command::{Args, Command, Section, Touches};
use crate::folder::Folder;
use crate::nearest::nearest;

// ============================================================
/// What is known about the one who calls a command.
// ============================================================
pub struct Context<'a> {
    cwd: PathBuf,
    env: BTreeMap<String, String>,
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
}

impl<'a> Context<'a> {
    // ------------------------------------------------------------
    /// A caller in the folder `cwd`, which is absolute.
    // ------------------------------------------------------------
    pub fn new(
        cwd: PathBuf,
        env: BTreeMap<String, String>,
        out: &'a mut dyn Write,
        err: &'a mut dyn Write,
    ) -> Context<'a> {
        Context { cwd, env, out, err }
    }

    // ------------------------------------------------------------
    /// The folder the caller is in.
    // ------------------------------------------------------------
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    // ----------------------------------------------------------------------
    /// A path that the caller wrote, seen from the caller's folder.
    // ----------------------------------------------------------------------
    pub fn path(&self, given: &str) -> Result<PathBuf, String> {
        // Such as `C:models`: it is below the folder that drive is at, which only the process knows, not the caller.
        let parts = Path::new(given);
        if !parts.has_root() && matches!(parts.components().next(), Some(Component::Prefix(_))) {
            return Err(format!(
                "'{given}' starts at a folder of a drive that is not known here; write the whole path, or one from \
                 the folder you are in"
            ));
        }

        // Windows drops spaces and dots at the end of a name, so these would mean the folder of the caller, which
        // is another one than was meant to be named.
        if given.trim_matches([' ', '.']).is_empty() && given != "." && given != ".." {
            return Err(format!("'{given}' names no file or folder"));
        }

        let path = self.cwd.join(given);
        Ok(std::path::absolute(&path).unwrap_or(path))
    }

    // ----------------------------------------------------------------------
    /// What stands in a text file that the caller names, without the byte
    /// order mark that some programs put in front.
    // ----------------------------------------------------------------------
    pub fn text(&self, given: &str) -> Result<String, String> {
        let text = fs::read_to_string(self.path(given)?).map_err(|e| format!("{given}: {e}"))?;
        Ok(text
            .strip_prefix('\u{feff}')
            .map(str::to_string)
            .unwrap_or(text))
    }

    // --------------------------------------------------------------------------------
    /// All variables of whoever asked, for a program that a command starts.
    // --------------------------------------------------------------------------------
    pub fn env(&self) -> &BTreeMap<String, String> {
        &self.env
    }

    // ----------------------------------------------------------------------
    /// A value of the caller's environment; empty ones count as absent.
    // ----------------------------------------------------------------------
    pub fn var(&self, name: &str) -> Option<&str> {
        // Windows does not tell capital and small letters apart in these names.
        let same = |key: &str| {
            if cfg!(windows) {
                key.eq_ignore_ascii_case(name)
            } else {
                key == name
            }
        };
        let found = self.env.iter().find(|entry| same(entry.0));
        found
            .map(|entry| entry.1.as_str())
            .filter(|value| !value.is_empty())
    }

    // ----------------------------------------------------------------------
    /// Tell the caller something that is not part of the answer, such as
    /// progress or a loss.
    // ----------------------------------------------------------------------
    pub fn notice(&mut self, line: &str) {
        // A caller that stops listening does not stop the work.
        drop(writeln!(self.err, "{line}"));
        drop(self.err.flush());
    }
}

// ============================================================
/// What a command has to say when it is done.
// ============================================================
#[derive(Default, Debug)]
pub struct Reply {
    lines: Vec<String>,
    data: Map<String, Value>,
    state: Option<u64>,
}

impl Reply {
    // ------------------------------------------------------------
    /// An answer with nothing in it yet.
    // ------------------------------------------------------------
    pub fn new() -> Reply {
        Reply::default()
    }

    // ------------------------------------------------------------
    /// Add a line of the answer as text.
    // ------------------------------------------------------------
    pub fn line(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    // ------------------------------------------------------------
    /// Add an entry of the answer as JSON.
    // ------------------------------------------------------------
    pub fn set(&mut self, name: &str, value: impl Into<Value>) {
        self.data.insert(name.into(), value.into());
    }

    // ----------------------------------------------------------------------
    /// Add to a list of the answer as JSON; the list begins where there is
    /// none of that name.
    // ----------------------------------------------------------------------
    pub fn append(&mut self, name: &str, values: Vec<String>) {
        let found = self.data.entry(name).or_insert_with(|| json!([]));
        if let Some(list) = found.as_array_mut() {
            list.extend(values.into_iter().map(Value::from));
        }
    }

    // ----------------------------------------------------------------------
    /// Tell the state number of the work folder the answer is about.
    // ----------------------------------------------------------------------
    pub fn state(&mut self, state: u64) {
        self.state = Some(state);
    }
}

// ============================================================
/// Why a command was not done.
// ============================================================
#[derive(Debug)]
pub enum Failure {
    // ----------------------------------------------------------------------
    /// Something is wrong with the request or a file; exit code 1.
    // ----------------------------------------------------------------------
    Request(String),

    // ------------------------------------------------------------
    /// The tool itself failed; exit code 2.
    // ------------------------------------------------------------
    Tool(String),
}

impl From<String> for Failure {
    fn from(message: String) -> Failure {
        Failure::Request(message)
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Failure {
        Failure::Request(message.into())
    }
}

// ----------------------------------------------------------------------
/// Run the command that the words name. Returns the exit code.
///
/// `sections` are all that the program has; the one with an empty name
/// holds the commands that stand first.
// ----------------------------------------------------------------------
pub fn run(sections: &[Section], words: &[String], context: &mut Context) -> u8 {
    let answer = catch_unwind(AssertUnwindSafe(|| answer(sections, words, context)));
    let answer =
        answer.unwrap_or_else(|failure| Err(Failure::Tool(panic_message(failure.as_ref()))));
    let as_json = words.iter().any(|word| word == "--json");

    let (code, text) = match answer {
        Ok(mut reply) => {
            if let Some(state) = reply.state {
                reply.line(format!("state {state}"));
                reply.set("state", state);
            }

            let text = if as_json {
                Value::Object(reply.data).to_string()
            } else {
                reply.lines.join("\n")
            };
            (0, text)
        }
        Err(failure) => {
            let (code, message) = match failure {
                Failure::Request(message) => (1, message),
                Failure::Tool(message) => (2, message),
            };
            if !as_json {
                context.notice(&format!("error: {message}"));
                return code;
            }
            (code, json!({"error": message, "exit": code}).to_string())
        }
    };

    // The work is done by now, so a caller that stops listening does not matter.
    drop(writeln!(context.out, "{text}"));
    drop(context.out.flush());
    code
}

fn panic_message(failure: &(dyn Any + Send)) -> String {
    let text = failure.downcast_ref::<&str>().map(|text| text.to_string());
    let text = text
        .or_else(|| failure.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    format!("internal error: {text}")
}

// ------------------------------------------------------------
/// A text answer that is also one JSON object.
// ------------------------------------------------------------
fn said(text: String) -> Reply {
    let mut reply = Reply::new();
    reply.set("help", text.as_str());
    reply.line(text);
    reply
}

fn answer(sections: &[Section], words: &[String], context: &mut Context) -> Result<Reply, Failure> {
    let mut words = words.to_vec();
    if words.first().is_some_and(|word| word == "help") {
        words.remove(0);
        words.push("--help".into());
    }
    let asks = words.iter().any(|word| word == "--help" || word == "-h");
    words.retain(|word| word != "-h");

    if words
        .iter()
        .filter(|word| *word != "--json")
        .eq(["--version"])
    {
        return Ok(said(format!("modelique {}", env!("CARGO_PKG_VERSION"))));
    }

    let first = words.first().map(String::as_str).unwrap_or_default();
    let named = sections
        .iter()
        .find(|section| !section.name.is_empty() && section.name == first);
    let rest = if named.is_some() {
        &words[1..]
    } else {
        &words[..]
    };
    let shared = sections.iter().find(|section| section.name.is_empty());
    let section = *named
        .or(shared)
        .ok_or(Failure::Tool("there are no commands".into()))?;

    // The words in front of the first option name the command; the longest name that fits wins.
    let leading: Vec<&str> = rest
        .iter()
        .map(String::as_str)
        .take_while(|word| !word.starts_with("--"))
        .collect();
    let fits = |command: &&Command| {
        let name: Vec<&str> = command.name.split(' ').collect();
        leading.starts_with(&name)
    };
    let command = section
        .commands
        .iter()
        .filter(fits)
        .max_by_key(|command| command.name.split(' ').count());

    let Some(command) = command else {
        let (matched, under) = section_commands(&section, &leading);
        if asks || (named.is_none() && rest.iter().all(|word| word == "--json")) {
            let text = match named {
                None => program_help(sections),
                Some(_) => section_help(&section, &under),
            };
            return Ok(said(text));
        }
        return Err(no_command(sections, &section, &leading, matched, &under).into());
    };

    if asks {
        return Ok(said(command_help(&section, command)));
    }

    let used = command.name.split(' ').count();
    let called = format!("{} {}", section.name, command.name)
        .trim_start()
        .to_string();
    let args = Args::read(called.clone(), *command, &rest[used..])?;
    if command.touches == Touches::Changes && !args.has("--state") {
        return Err(format!(
            "{called} changes the work folder: add --state <number>, the number that the last answer about it \
             showed (modelique status shows it)"
        )
        .into());
    }
    (command.run)(&args, context)
}

// --------------------------------------------------------------------------------
/// The commands of a section whose names begin with the given words, and
/// with how many of them; all commands where not even the first one fits.
// --------------------------------------------------------------------------------
fn section_commands<'a>(section: &'a Section, leading: &[&str]) -> (usize, Vec<&'a Command>) {
    let with = |count: usize| {
        let fits = |command: &&Command| {
            command
                .name
                .split(' ')
                .take(count)
                .eq(leading[..count].iter().copied())
        };
        (
            count,
            section.commands.iter().filter(fits).collect::<Vec<_>>(),
        )
    };
    let found = (1..=leading.len())
        .rev()
        .map(with)
        .find(|found| !found.1.is_empty());
    found.unwrap_or_else(|| (0, section.commands.iter().collect()))
}

fn no_command(
    sections: &[Section],
    section: &Section,
    leading: &[&str],
    matched: usize,
    under: &[&Command],
) -> String {
    let called = section.name;
    if section.commands.is_empty() {
        return format!("{called} has no commands yet");
    }

    let Some(&word) = leading.first() else {
        let help = match called {
            "" => program_help(sections),
            _ => section_help(section, under),
        };
        let name = if called.is_empty() {
            "modelique"
        } else {
            called
        };
        return format!("{name} needs a command, in front of its options\n\n{help}");
    };

    // Some commands take two words or more, and only the first of them were right.
    if matched > 0 {
        let group = format!("{called} {}", leading[..matched].join(" "))
            .trim_start()
            .to_string();
        let next = under
            .iter()
            .filter_map(|command| command.name.split(' ').nth(matched));
        if let Some(&wrong) = leading.get(matched)
            && let Some(right) = nearest(wrong, next)
        {
            return format!(
                "there is no command '{group} {wrong}'; did you mean '{group} {right}'?"
            );
        }
        return format!(
            "{group} needs one more word\n\n{}",
            section_help(section, under)
        );
    }

    let names = section
        .commands
        .iter()
        .map(|command| command.name.split(' ').next().unwrap_or_default());
    let others = sections
        .iter()
        .filter(|other| section.name.is_empty() && !other.name.is_empty());
    let right = names.chain(others.map(|other| other.name));
    let hint = match nearest(word, right) {
        Some(right) => format!("did you mean '{right}'?"),
        None => format!("modelique {called} --help lists them").replace("  ", " "),
    };
    format!(
        "there is no command '{}'; {hint}",
        format!("{called} {word}").trim_start()
    )
}

fn listed(commands: &[&Command]) -> String {
    let lines = commands.iter().map(|command| {
        let about = command.about.lines().next().unwrap_or_default();
        format!("  {:<14} {about}", command.name)
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn program_help(sections: &[Section]) -> String {
    let mut text = String::from("modelique <command>\nmodelique <section> <command>");
    for section in sections {
        if section.name.is_empty() {
            let commands: Vec<&Command> = section.commands.iter().collect();
            text += &format!("\n\n{}:\n{}", section.about, listed(&commands));
        }
    }

    text += "\n\nsections:";
    for section in sections.iter().filter(|section| !section.name.is_empty()) {
        let missing = if section.commands.is_empty() {
            " (no commands yet)"
        } else {
            ""
        };
        text += &format!("\n  {:<14} {}{missing}", section.name, section.about);
    }
    text + "\n\nEvery command takes --json and --help."
}

fn section_help(section: &Section, commands: &[&Command]) -> String {
    let head = format!("modelique {} <command>\n{}", section.name, section.about);
    match commands {
        [] => format!("{head}\n\nIt has no commands yet."),
        _ => format!("{head}\n\n{}", listed(commands)),
    }
}

fn command_help(section: &Section, command: &Command) -> String {
    let mut usage = format!("modelique {} {}", section.name, command.name).replace("  ", " ");
    for word in command.words {
        usage += &format!(" {word}");
    }

    let mut options = String::new();
    for option in command.all_options() {
        let written = format!("{} {}", option.name, option.value);
        let default = match option.default {
            "" => String::new(),
            default => format!(" (default {default})"),
        };
        options += &format!("\n  {:<18} {}{default}", written.trim_end(), option.about);
    }
    format!("{usage}\n{}\n{options}", command.about)
}

// --------------------------------------------------------------------------------
/// The work folder a command is about: the one named with `--work`, or
/// the one the caller is in.
// --------------------------------------------------------------------------------
pub fn work_folder(args: &Args, context: &Context) -> Result<Folder, Failure> {
    let folder = match args.get("--work") {
        Some(given) => Folder::open(&context.path(given)?)?,
        None => {
            let found = Folder::find(context.cwd()).ok_or_else(|| {
                "no work folder here: there is no project.toml with a work folder beside it in this folder or \
                 above it; name one with --work <folder>"
                    .to_string()
            })?;
            Folder::open(&found)?
        }
    };
    Ok(folder)
}
