/* BLOCK_HEADER_BEGIN =======================================================================
File    : journal.rs
Updated : 2026-12-30

# Description
What a work folder remembers about its steps: the state number, the steps that can be taken back
with the old contents of the files they changed, and the limit on how much of that is kept.

# Notes and constraints
work/state.json         the state number, the steps and the highest numbers given. Writing it is what
                        makes a change count.
work/undo/<number>.json the old contents of one step, by their hashes in the store
work/undo/pending.json  the old contents of the files that are being written right now
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::disk;
use crate::paths::{VIEWS, holdable};
use crate::store::is_hash;

const STATE: &str = "work/state.json";
const HISTORY: &str = "work/undo";
const PENDING: &str = "work/undo/pending.json";

// ============================================================
/// One thing that was done and can be taken back.
// ============================================================
#[derive(Clone)]
pub(crate) struct Step {
    // ------------------------------------------------------------
    /// The state it led to, which also names its record.
    // ------------------------------------------------------------
    pub id: u64,
    // ------------------------------------------------------------
    /// What it was, in words.
    // ------------------------------------------------------------
    pub did: String,
}

// ======================================================================
/// The highest numbers that were ever given out. They never go back.
// ======================================================================
#[derive(Clone, Default)]
pub(crate) struct Marks {
    // ------------------------------------------------------------
    /// The number the next new part will get.
    // ------------------------------------------------------------
    pub next_part: u32,
    // ------------------------------------------------------------
    /// For each part the next number of a point and of a face.
    // ------------------------------------------------------------
    pub parts: BTreeMap<u32, [u32; 2]>,
}

// ============================================================
/// What work/state.json holds.
// ============================================================
#[derive(Clone)]
pub(crate) struct Journal {
    // ------------------------------------------------------------
    /// The state number the folder is at now.
    // ------------------------------------------------------------
    pub state: u64,
    // ------------------------------------------------------------
    /// The oldest first.
    // ------------------------------------------------------------
    pub steps: Vec<Step>,
    // ----------------------------------------------------------------------
    /// The highest numbers given out so far; they never go back.
    // ----------------------------------------------------------------------
    pub marks: Marks,
    // ----------------------------------------------------------------------
    /// Whether steps were ever dropped for the limit, so that the folder
    /// can no longer be seen as it was made.
    // ----------------------------------------------------------------------
    pub forgotten: bool,
}

// ======================================================================
/// The old contents of one file: its hash in the store and its size.
// ======================================================================
#[derive(Clone)]
pub(crate) struct Kept {
    // ------------------------------------------------------------
    /// The hash of the old contents in the store.
    // ------------------------------------------------------------
    pub hash: String,
    // ------------------------------------------------------------
    /// The size of the old contents in bytes.
    // ------------------------------------------------------------
    pub size: u64,
}

// ================================================================================
/// The old contents of the files that a step changed; None for one that was
/// not there.
// ================================================================================
pub(crate) type Record = BTreeMap<String, Option<Kept>>;

impl Journal {
    // ------------------------------------------------------------
    /// Reads the journal from `work/state.json` under `root`.
    // ------------------------------------------------------------
    pub fn read(root: &Path) -> Result<Journal, String> {
        let path = disk::below(root, STATE)?;
        let bytes = disk::read(&path)?.ok_or_else(|| format!("{} is missing", path.display()))?;
        Journal::parse(&bytes).ok_or_else(|| format!("{} cannot be read", path.display()))
    }

    fn parse(bytes: &[u8]) -> Option<Journal> {
        let value: Value = serde_json::from_slice(bytes).ok()?;
        let step = |step: &Value| {
            Some(Step {
                id: step["id"].as_u64()?,
                did: step["did"].as_str()?.into(),
            })
        };
        let small = |value: &Value| value.as_u64().and_then(|x| u32::try_from(x).ok());
        let part = |(id, next): (&String, &Value)| {
            Some((id.parse().ok()?, [small(&next[0])?, small(&next[1])?]))
        };
        Some(Journal {
            state: value["state"].as_u64()?,
            forgotten: value["forgotten"].as_bool().unwrap_or(false),
            steps: value["steps"]
                .as_array()?
                .iter()
                .map(step)
                .collect::<Option<_>>()?,
            marks: Marks {
                next_part: small(&value["next_part"])?,
                parts: value["next"]
                    .as_object()?
                    .iter()
                    .map(part)
                    .collect::<Option<_>>()?,
            },
        })
    }

    // ------------------------------------------------------------
    /// Writes the journal to `work/state.json` under `root`.
    // ------------------------------------------------------------
    pub fn write(&self, root: &Path) -> Result<(), String> {
        let steps: Vec<Value> = self
            .steps
            .iter()
            .map(|step| json!({"id": step.id, "did": step.did}))
            .collect();
        let next: Map<String, Value> = self
            .marks
            .parts
            .iter()
            .map(|(id, next)| (id.to_string(), json!(next)))
            .collect();
        let mut value = json!({"state": self.state, "next_part": self.marks.next_part, "next": next, "steps": steps});
        if self.forgotten {
            value["forgotten"] = json!(true);
        }
        disk::replace(
            &disk::below(root, STATE)?,
            format!("{value:#}\n").as_bytes(),
        )
    }
}

fn record_path(root: &Path, id: u64) -> Result<PathBuf, String> {
    disk::below(root, &format!("{HISTORY}/{id}.json"))
}

fn written(record: &Record) -> Value {
    let one = |kept: &Option<Kept>| {
        kept.as_ref()
            .map(|kept| json!({"hash": kept.hash, "size": kept.size}))
    };
    Value::Object(
        record
            .iter()
            .map(|(path, kept)| (path.clone(), json!(one(kept))))
            .collect(),
    )
}

fn parse_record(value: &Value) -> Option<Record> {
    let one = |(path, kept): (&String, &Value)| {
        let kept = match kept {
            Value::Null => None,
            kept => {
                let hash = kept["hash"]
                    .as_str()
                    .filter(|hash| is_hash(hash))?
                    .to_string();
                Some(Kept {
                    hash,
                    size: kept["size"].as_u64()?,
                })
            }
        };
        // A folder may come from somewhere else: its records must not reach outside what a step can change.
        holdable(path).ok()?;
        Some((path.clone(), kept))
    };
    value.as_object()?.iter().map(one).collect()
}

fn read_value(path: &Path) -> Result<Option<Value>, String> {
    let Some(bytes) = disk::read(path)? else {
        return Ok(None);
    };
    let value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Some(value))
}

// ------------------------------------------------------------
/// The record of a step.
// ------------------------------------------------------------
pub(crate) fn record(root: &Path, id: u64) -> Result<Record, String> {
    let path = record_path(root, id)?;
    let value = read_value(&path)?.ok_or_else(|| format!("{} is missing", path.display()))?;
    parse_record(&value).ok_or_else(|| unusable(&path))
}

pub(crate) fn write_record(root: &Path, id: u64, record: &Record) -> Result<(), String> {
    disk::replace(
        &record_path(root, id)?,
        written(record).to_string().as_bytes(),
    )
}

// --------------------------------------------------------------------------------
/// Note the old contents of the files that are about to be written for the
/// state `to`.
// --------------------------------------------------------------------------------
pub(crate) fn begin(root: &Path, to: u64, record: &Record) -> Result<(), String> {
    let value = json!({"to": to, "files": written(record)});
    disk::replace(&disk::below(root, PENDING)?, value.to_string().as_bytes())
}

pub(crate) fn end(root: &Path) -> Result<(), String> {
    disk::remove(&disk::below(root, PENDING)?)
}

pub(crate) fn is_pending(root: &Path) -> bool {
    root.join(PENDING).exists()
}

// --------------------------------------------------------------------------------
/// What was being written when a program stopped: the state it was for, and
/// the old contents.
// --------------------------------------------------------------------------------
pub(crate) fn pending(root: &Path) -> Result<Option<(u64, Record)>, String> {
    let path = disk::below(root, PENDING)?;
    let Some(value) = read_value(&path)? else {
        return Ok(None);
    };
    let found = value["to"].as_u64().zip(parse_record(&value["files"]));
    found.map(Some).ok_or_else(|| unusable(&path))
}

fn unusable(path: &Path) -> String {
    format!(
        "{} cannot be read, or names a file that no step can change",
        path.display()
    )
}

// --------------------------------------------------------------------------------
/// Drop the oldest steps until the old contents take no more than `limit`
/// bytes, and records that belong to no step. The newest step always stays.
/// Returns the hashes that the remaining records name, and whether a record
/// went.
// --------------------------------------------------------------------------------
pub(crate) fn trim(
    root: &Path,
    journal: &mut Journal,
    limit: u64,
) -> Result<(HashSet<String>, bool), String> {
    let mut used = HashSet::new();
    let (mut size, mut first) = (0, 0);
    for (at, step) in journal.steps.iter().enumerate().rev() {
        let record = record(root, step.id)?;
        let new = record
            .values()
            .flatten()
            .filter(|kept| !used.contains(&kept.hash));
        let added: BTreeMap<&str, u64> = new.map(|kept| (kept.hash.as_str(), kept.size)).collect();
        size += added.values().sum::<u64>();
        if size > limit && at + 1 < journal.steps.len() {
            first = at + 1;
            break;
        }
        used.extend(record.into_values().flatten().map(|kept| kept.hash));
    }

    if first > 0 {
        journal.steps.drain(..first);
        journal.forgotten = true;
        journal.write(root)?;
    }

    // Records that no step names: those just dropped, and leftovers of stopped programs.
    let named: HashSet<PathBuf> = journal
        .steps
        .iter()
        .map(|step| record_path(root, step.id))
        .collect::<Result<_, _>>()?;
    let folder = disk::below(root, HISTORY)?;
    let entries = fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut went = false;
    for path in entries.filter_map(|entry| entry.ok().map(|entry| entry.path())) {
        if !named.contains(&path) && path != root.join(PENDING) {
            disk::remove(&path)?;
            went = true;
        }
    }
    Ok((used, went))
}

// --------------------------------------------------------------------------------
/// Remove what nothing needs: contents in the store that neither a record
/// in `used` nor a version names, and files that stopped programs never
/// finished. The lock for changing the folder is held. What cannot be removed
/// now is left for the next time.
// --------------------------------------------------------------------------------
pub(crate) fn sweep(root: &Path, used: &HashSet<String>) {
    // Without knowing what the versions use, nothing in the store may be removed.
    let versions = used_by_versions(root);
    let is_spare = |name: &str| {
        versions.as_ref().is_some_and(|versions| {
            is_hash(name) && !used.contains(name) && !versions.contains(name)
        })
    };

    let mut folders: Vec<PathBuf> = ["work", "import", "versions", "comments", "store"]
        .iter()
        .filter_map(|name| disk::below(root, name).ok())
        .collect();
    folders.push(root.to_path_buf());
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            // Of the folder itself only its own files; a link is not followed to wherever it leads. Pictures are
            // written without the folder being held, so what is unfinished among them may be in the making.
            if kind.is_dir() && folder != root && entry.path() != root.join(VIEWS) {
                folders.push(entry.path());
            } else if kind.is_file() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let stored = folder.starts_with(root.join("store"));
                if disk::is_unfinished(&name) || stored && is_spare(&name) {
                    drop(disk::remove(&entry.path()));
                }
            }
        }
    }
}

// --------------------------------------------------------------------------------
/// Every hash that a list in `versions` names, wherever in it; None when a
/// list cannot be read.
// --------------------------------------------------------------------------------
fn used_by_versions(root: &Path) -> Option<HashSet<String>> {
    fn collect(value: &Value, out: &mut HashSet<String>) {
        match value {
            Value::String(text) if is_hash(text) => drop(out.insert(text.clone())),
            Value::Array(values) => values.iter().for_each(|value| collect(value, out)),
            Value::Object(values) => values.iter().for_each(|(key, value)| {
                if is_hash(key) {
                    out.insert(key.clone());
                }
                collect(value, out);
            }),
            _ => {}
        }
    }

    let folder = disk::below(root, "versions").ok()?;
    let mut out = HashSet::new();
    if !folder.exists() {
        return Some(out);
    }

    for entry in fs::read_dir(folder).ok()? {
        let path = entry.ok()?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            collect(
                &serde_json::from_slice(&fs::read(path).ok()?).ok()?,
                &mut out,
            );
        }
    }
    Some(out)
}
