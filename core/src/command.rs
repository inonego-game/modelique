/* BLOCK_HEADER_BEGIN =======================================================================
File    : command.rs
Updated : 2026-12-31

# Description
The tables that describe commands, and the words given to one, checked against what it takes.

# Notes and constraints
There is one reader of command lines. Sections only hand in tables.
========================================================================= BLOCK_HEADER_END */

use crate::nearest::nearest;
use crate::run::{Context, Failure, Reply};

// ----------------------------------------------------------------------
/// The option of every command that works in a work folder.
// ----------------------------------------------------------------------
const WORK: Opt = Opt {
    name: "--work",
    value: "<folder>",
    default: "",
    about: "the work folder",
};

// ------------------------------------------------------------
/// The option of every command that changes a work folder.
// ------------------------------------------------------------
const STATE: Opt = Opt {
    name: "--state",
    value: "<number>",
    default: "",
    about: "the state number of the answer this command was made from",
};

// ------------------------------------------------------------
/// The option of every command.
// ------------------------------------------------------------
const JSON: Opt = Opt {
    name: "--json",
    value: "",
    default: "",
    about: "answer with one JSON object",
};

// ------------------------------------------------------------
/// The option of every command.
// ------------------------------------------------------------
const HELP: Opt = Opt {
    name: "--help",
    value: "",
    default: "",
    about: "say what there is here",
};

// ======================================================================
/// An option of a command: a switch or a name with a value.
// ======================================================================
#[derive(Clone, Copy)]
pub struct Opt {
    // ------------------------------------------------------------
    /// How it is written, with the leading `--`.
    // ------------------------------------------------------------
    pub name: &'static str,

    // ------------------------------------------------------------
    /// What its value is, for the help; empty for a switch.
    // ------------------------------------------------------------
    pub value: &'static str,

    // ------------------------------------------------------------
    /// The value it has when it is not given; empty for none.
    // ------------------------------------------------------------
    pub default: &'static str,

    // ------------------------------------------------------------
    /// What it does, in a line.
    // ------------------------------------------------------------
    pub about: &'static str,
}

// ============================================================
/// What a command does with a work folder.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Touches {
    /// It works without one. It takes neither `--work` nor `--state`.
    Nothing,
    /// It only looks. It takes `--work`.
    Reads,
    /// It changes the folder. It takes `--work` and needs `--state`.
    Changes,
}

// ============================================================
/// One command of a section.
// ============================================================
#[derive(Clone, Copy)]
pub struct Command {
    // ------------------------------------------------------------
    /// Its words after the section, such as `cloth make`.
    // ------------------------------------------------------------
    pub name: &'static str,

    // ----------------------------------------------------------------------
    /// What it does, in a line. Further lines say more and are only shown
    /// by the help of the command itself.
    // ----------------------------------------------------------------------
    pub about: &'static str,

    // ----------------------------------------------------------------------
    /// The words it takes in order. One in `[]` may be left out, and a
    /// last one with `...` stands for all that are left.
    // ----------------------------------------------------------------------
    pub words: &'static [&'static str],

    // ----------------------------------------------------------------------
    /// Its own options; the ones every command has are not listed.
    // ----------------------------------------------------------------------
    pub options: &'static [Opt],

    // ------------------------------------------------------------
    /// What it does with a work folder.
    // ------------------------------------------------------------
    pub touches: Touches,

    // ----------------------------------------------------------------------
    /// Does it. Takes everything about the caller from the context.
    // ----------------------------------------------------------------------
    pub run: fn(&Args, &mut Context) -> Result<Reply, Failure>,
}

impl Command {
    // ------------------------------------------------------------
    /// Every option the command takes, its own first.
    // ------------------------------------------------------------
    pub(crate) fn all_options(&self) -> impl Iterator<Item = Opt> {
        let work = (self.touches != Touches::Nothing).then_some(WORK);
        let state = (self.touches == Touches::Changes).then_some(STATE);
        self.options
            .iter()
            .copied()
            .chain(work)
            .chain(state)
            .chain([JSON, HELP])
    }
}

// ============================================================
/// Commands that belong together behind one first word.
// ============================================================
#[derive(Clone, Copy)]
pub struct Section {
    // ----------------------------------------------------------------------
    /// The word in front of its commands; empty for the commands every
    /// section has.
    // ----------------------------------------------------------------------
    pub name: &'static str,

    // ------------------------------------------------------------
    /// What it is for, in a line.
    // ------------------------------------------------------------
    pub about: &'static str,

    // ------------------------------------------------------------
    /// Its commands.
    // ------------------------------------------------------------
    pub commands: &'static [Command],
}

// ============================================================
/// The words that were given to one command.
// ============================================================
pub struct Args {
    given: Vec<(&'static str, String)>,
    called: String,
    command: Command,
}

impl Args {
    // region: construction

    // ----------------------------------------------------------------------
    /// Check the words after the name of a command against its table.
    // ----------------------------------------------------------------------
    pub(crate) fn read(called: String, command: Command, words: &[String]) -> Result<Args, String> {
        let mut out = Args {
            given: Vec::new(),
            called,
            command,
        };
        let mut words = words.iter().peekable();
        let mut places = command.words.iter();

        while let Some(word) = words.next() {
            if !word.starts_with("--") {
                let last = || command.words.last().filter(|place| place.contains("..."));
                let place = places.next().or_else(last);
                let place = place.ok_or_else(|| format!("{}: unexpected '{word}'", out.called))?;
                out.given.push((place, word.clone()));
                continue;
            }

            let (name, joined) = match word.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (word.as_str(), None),
            };
            let Some(option) = command.all_options().find(|option| option.name == name) else {
                return Err(out.unknown(name));
            };

            let value = if option.value.is_empty() {
                if joined.is_some() {
                    return Err(format!("{}: {name} takes no value", out.called));
                }
                String::new()
            } else {
                // The name of the next option is no value, unless it is written as --name=value.
                let value =
                    joined.or_else(|| words.next_if(|word| !word.starts_with("--")).cloned());
                value.ok_or_else(|| format!("{}: {name} needs {}", out.called, option.value))?
            };
            // Empty would mean the folder of the caller, which is another one than was meant to be named.
            if option.name == WORK.name && value.is_empty() {
                return Err(format!("{}: {name} needs a folder", out.called));
            }
            out.given.push((option.name, value));
        }

        let needed = places.find(|place| !place.starts_with('['));
        match needed {
            Some(place) => Err(format!("{} needs {place}", out.called)),
            None => Ok(out),
        }
    }

    fn unknown(&self, name: &str) -> String {
        let names: Vec<&str> = self
            .command
            .all_options()
            .map(|option| option.name)
            .collect();
        let hint = match nearest(name, names.iter().copied()) {
            Some(right) => format!("did you mean {right}?"),
            None => format!("it takes {}", names.join(", ")),
        };
        format!("{}: unknown option {name}; {hint}", self.called)
    }

    // endregion: construction

    // region: reading values

    // ------------------------------------------------------------
    /// Whether an option or a word was given.
    // ------------------------------------------------------------
    pub fn has(&self, name: &str) -> bool {
        self.given.iter().any(|given| given.0 == name)
    }

    // ------------------------------------------------------------
    /// The last value given for a name, or its default.
    // ------------------------------------------------------------
    pub fn get(&self, name: &str) -> Option<&str> {
        let given = self
            .given
            .iter()
            .rfind(|given| given.0 == name)
            .map(|given| given.1.as_str());
        let default = || {
            self.command
                .options
                .iter()
                .find(|option| option.name == name)
        };
        given.or_else(|| {
            default()
                .map(|option| option.default)
                .filter(|text| !text.is_empty())
        })
    }

    // ----------------------------------------------------------------------
    /// Every value given for a name, such as the words of a `...` place.
    // ----------------------------------------------------------------------
    pub fn all(&self, name: &str) -> Vec<&str> {
        self.given
            .iter()
            .filter(|given| given.0 == name)
            .map(|given| given.1.as_str())
            .collect()
    }

    // ------------------------------------------------------------
    /// The value of a name that has to be there.
    // ------------------------------------------------------------
    pub fn need(&self, name: &str) -> Result<&str, String> {
        self.get(name)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| format!("{} needs {name}", self.called))
    }

    // ------------------------------------------------------------
    /// The value of a name as a number of the wanted kind.
    // ------------------------------------------------------------
    pub fn number<T: std::str::FromStr>(&self, name: &str) -> Result<T, String> {
        let text = self.need(name)?;
        text.parse()
            .map_err(|_| format!("{name} needs a number, not '{text}'"))
    }

    // ----------------------------------------------------------------------
    /// Finite numbers, with commas between them where there is more
    /// than one.
    // ----------------------------------------------------------------------
    pub fn reals<const N: usize>(&self, name: &str) -> Result<[f64; N], String> {
        let text = self.need(name)?;
        let one = |part: &str| part.trim().parse().ok().filter(|x: &f64| x.is_finite());
        let found: Option<Vec<f64>> = text.split(',').map(one).collect();
        found
            .and_then(|found| found.try_into().ok())
            .ok_or_else(|| match N {
                1 => format!("{name} needs a number, not '{text}'"),
                _ => format!("{name} needs {N} numbers with commas between them, not '{text}'"),
            })
    }

    // ------------------------------------------------------------
    /// The value of a name that has to be one of some words.
    // ------------------------------------------------------------
    pub fn one_of(&self, name: &str, allowed: &[&str]) -> Result<&str, String> {
        let text = self.need(name)?;
        if allowed.contains(&text) {
            return Ok(text);
        }

        let hint =
            nearest(text, allowed.iter().copied()).map(|right| format!("; did you mean {right}?"));
        Err(format!(
            "{name} is one of {}, not '{text}'{}",
            allowed.join(", "),
            hint.unwrap_or_default()
        ))
    }

    // ------------------------------------------------------------
    /// The state number that a changing command was made from.
    // ------------------------------------------------------------
    pub fn state(&self) -> Result<u64, String> {
        self.number(STATE.name)
    }

    // ----------------------------------------------------------------------
    /// What was done, in the words of the command line without the
    /// options that only say where and when.
    // ----------------------------------------------------------------------
    pub fn line(&self) -> String {
        let mut line = self.called.clone();
        for (name, value) in &self.given {
            if [WORK.name, STATE.name, JSON.name].contains(name) {
                continue;
            }

            for part in [
                name.starts_with("--").then_some(*name),
                Some(value.as_str()),
            ]
            .into_iter()
            .flatten()
            {
                if !part.is_empty() {
                    line.push(' ');
                    line.push_str(part);
                }
            }
        }
        line
    }

    // endregion: reading values
}
