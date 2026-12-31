/* BLOCK_HEADER_BEGIN =======================================================================
File    : folder.rs
Updated : 2026-12-31

# Description
The work folder: who may read or change it when, and the only way to write into it. A command that
changes it leaves it either as before or as after, however it ends.

# Notes and constraints
work/edit.lock is held by a changing command from reading the state until the new one is written.
work/swap.lock is held only while files are written, against those who read them. So who only looks
never waits for a computation, and others who want to change something wait for it to end.
A writer that readers keep out for long takes work/gate.lock, which readers pass on their way to
work/swap.lock, so that it goes before those that come after it.
All are locks of the system, which are freed however a program ends.
work/creating is there while a new folder is filled: what a stopped one left may be done over.
Where a step is written, the locks of the selections are held; `undo` is not held by them.
Nothing is read or written through a link, and no step holds a file that is there in other capitals.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, TryLockError};
use std::iter;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use crate::disk::{self, Spelled, lock_file};
use crate::journal::{self, Journal, Kept, Marks, Record, Step};
use crate::layout::{self, MESHES};
use crate::model::Model;
use crate::paths::{
    CREATING, EDIT_LOCK, GATE_LOCK, MARKS, SCENE, SELECT, SETTINGS, SOURCE, SWAP_LOCK, VIEWS,
    holdable, is_plain,
};
use crate::settings::{PROJECT_TEMPLATE, Project};
use crate::store::Store;
use crate::{follow, opened, select};

// ------------------------------------------------------------
/// How long a writer lets readers that come go before it.
// ------------------------------------------------------------
const PATIENCE: Duration = Duration::from_millis(500);

// --------------------------------------------------------------------------------
/// Every how many states the store is looked through for what a stopped
/// program left.
// --------------------------------------------------------------------------------
const SWEPT_EVERY: u64 = 64;

// ============================================================
/// Said to the caller while a command waits.
// ============================================================
type Notice<'a> = &'a mut dyn FnMut(&str);

// ============================================================
/// A work folder that is there.
// ============================================================
#[derive(Clone, Debug)]
pub struct Folder {
    root: PathBuf,
}

// ============================================================
/// The folder as it is at one state, for looking at it.
// ============================================================
pub struct View<'a> {
    folder: &'a Folder,
    journal: Journal,
}

// ================================================================================
/// The folder held for one change. What is written into it takes effect
/// all at once on `commit`; until then, and after any failure, the folder
/// is as it was.
// ================================================================================
pub struct Edit {
    folder: Folder,
    _lock: File,
    journal: Journal,
    settings: Project,

    // ------------------------------------------------------------
    /// New contents by path; None for a file to remove.
    // ------------------------------------------------------------
    changes: BTreeMap<String, Option<Vec<u8>>>,
}

// ============================================================
/// What came of a change.
// ============================================================
#[derive(Debug)]
pub struct Done {
    // ------------------------------------------------------------
    /// The state the folder is at now.
    // ------------------------------------------------------------
    pub state: u64,

    // ----------------------------------------------------------------------
    /// Whether anything was different; when not, there is no step.
    // ----------------------------------------------------------------------
    pub changed: bool,
}

// ============================================================
/// What came of taking steps back.
// ============================================================
#[derive(Debug)]
pub struct Undone {
    // ------------------------------------------------------------
    /// The state the folder is at now; a new number.
    // ------------------------------------------------------------
    pub state: u64,

    // ------------------------------------------------------------
    /// What was taken back, the last step first.
    // ------------------------------------------------------------
    pub taken_back: Vec<String>,

    // ------------------------------------------------------------
    /// How many steps can still be taken back.
    // ------------------------------------------------------------
    pub left: usize,
}

impl Folder {
    // region: finding and creating

    // ------------------------------------------------------------
    /// The work folder that `from` is in, if it is in one.
    // ------------------------------------------------------------
    pub fn find(from: &Path) -> Option<PathBuf> {
        let is_work =
            |folder: &&Path| folder.join(SETTINGS).is_file() && folder.join("work").is_dir();
        from.ancestors().find(is_work).map(Path::to_path_buf)
    }

    // ------------------------------------------------------------
    /// The work folder at an absolute path.
    // ------------------------------------------------------------
    pub fn open(root: &Path) -> Result<Folder, String> {
        let folder = Folder {
            root: root.to_path_buf(),
        };
        if !root.join(SETTINGS).is_file() || !root.join("work/state.json").is_file() {
            return Err(format!("{} is not a work folder", root.display()));
        }

        folder.settings()?;
        Ok(folder)
    }

    // ----------------------------------------------------------------------
    /// Make a work folder that holds a model, at state 1. `imported` are
    /// further files by their paths: those of its `import` folder, the
    /// reference and the selections. Each part is also kept as it came in.
    /// This is not a step: there is nothing to take back to.
    // ----------------------------------------------------------------------
    pub fn create(
        root: &Path,
        model: &Model,
        imported: &[(&str, &[u8])],
        notice: Notice,
    ) -> Result<Folder, String> {
        model.check()?;
        let mut files = layout::files(model)?;
        for part in &model.parts {
            files.insert(opened::path(part.id()), opened::record(part)?);
        }
        for &(path, bytes) in imported {
            let inside = path.starts_with("import/") || path == SOURCE || path == SELECT;
            if !inside || holdable(path).is_err() {
                return Err(format!(
                    "{path} is not a path under import/, {SOURCE} or {SELECT}"
                ));
            }
            if files
                .keys()
                .any(|other| other.to_lowercase() == path.to_lowercase())
            {
                return Err(format!(
                    "{path} is there twice, told apart by capitals at most"
                ));
            }
            files.insert(path.into(), bytes.to_vec());
        }

        // Asked before anything is made, so that a folder of something else stays as it is.
        vacant(root)?;
        unclaimed(root, &files)?;
        fs::create_dir_all(root.join("work")).map_err(|e| format!("{}: {e}", root.display()))?;
        let folder = Folder {
            root: root.to_path_buf(),
        };
        let _lock = folder.lock(notice)?;
        // Another command may have made one here in the meantime.
        vacant(root)?;
        unclaimed(root, &files)?;
        disk::replace(&disk::below(root, CREATING)?, b"")?;
        // What a stopped create left would be read along with the new files.
        let meshes = disk::below(root, MESHES)?;
        if let Err(e) = fs::remove_dir_all(&meshes)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!("{}: {e}", meshes.display()));
        }

        for (path, bytes) in &files {
            disk::replace(&disk::below(root, path)?, bytes)?;
        }
        let mut marks = Marks::default();
        layout::raised(&files[SCENE], &mut marks)?;
        Journal {
            state: 1,
            steps: Vec::new(),
            marks,
            forgotten: false,
        }
        .write(root)?;
        // Written last: it is what makes the folder one.
        disk::replace(&disk::below(root, SETTINGS)?, PROJECT_TEMPLATE.as_bytes())?;
        disk::remove(&disk::below(root, CREATING)?)?;
        Ok(folder)
    }

    // ------------------------------------------------------------
    /// Where the folder is.
    // ------------------------------------------------------------
    pub fn root(&self) -> &Path {
        &self.root
    }

    // ------------------------------------------------------------
    /// What its project.toml says.
    // ------------------------------------------------------------
    pub fn settings(&self) -> Result<Project, String> {
        let path = disk::below(&self.root, SETTINGS)?;
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Project::parse(&text, &path.display().to_string())
    }

    // ------------------------------------------------------------
    /// Where contents are kept by their hashes.
    // ------------------------------------------------------------
    pub fn store(&self) -> Store {
        Store::new(self.root.join("store"))
    }

    // --------------------------------------------------------------------------------
    /// Write a file that belongs to no state: a picture under `work/views`
    /// or marks under `work/marks`.
    /// The folder need not be held, no number changes, and `undo` leaves it.
    // --------------------------------------------------------------------------------
    pub fn put_aside(&self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let lower = path.to_lowercase();
        let aside = path.starts_with(VIEWS) || path.starts_with(MARKS);
        if !(aside && is_plain(path) && !lower.ends_with(".new")) {
            return Err(format!("{path} is not a file under {VIEWS} or {MARKS}"));
        }
        if disk::spelled(&self.root, path)? == Spelled::Alias {
            return Err(format!("{path} is another name for a file that is there"));
        }
        disk::replace(&disk::below(&self.root, path)?, bytes)
    }

    // endregion: finding and creating

    // region: reading and changing

    // --------------------------------------------------------------------------------
    /// Look at the folder as it is at one state. Nothing is written while
    /// `load` runs, so it should only take out what it needs and compute
    /// afterwards. It must not look into the folder a second time, nor change
    /// it: a writer that waits would then wait for it for ever.
    // --------------------------------------------------------------------------------
    pub fn read<T>(&self, load: impl FnOnce(&View) -> Result<T, String>) -> Result<T, String> {
        let _swap = self.settled()?;
        let journal = Journal::read(&self.root)?;
        load(&View {
            folder: self,
            journal,
        })
    }

    // --------------------------------------------------------------------------------
    /// Hold the folder for a change made from the state `seen`, after
    /// whoever holds it now. A change made from another state is refused.
    // --------------------------------------------------------------------------------
    pub fn edit(&self, seen: u64, notice: Notice) -> Result<Edit, String> {
        let lock = self.lock(notice)?;
        self.recover()?;
        let journal = Journal::read(&self.root)?;
        if journal.state != seen {
            return Err(format!(
                "the work folder is at state {}, not {seen}: it was changed after the answer this command was \
                 made from. Look again (modelique status) and repeat with --state {}",
                journal.state, journal.state
            ));
        }

        let settings = self.settings()?;
        Ok(Edit {
            folder: self.clone(),
            _lock: lock,
            journal,
            settings,
            changes: BTreeMap::new(),
        })
    }

    // ----------------------------------------------------------------------
    /// The right to change the folder, after whoever has it now.
    // ----------------------------------------------------------------------
    fn lock(&self, notice: Notice) -> Result<File, String> {
        let file = lock_file(&disk::below(&self.root, EDIT_LOCK)?)?;
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::Error(e)) => return Err(format!("{}: {e}", self.root.display())),
            Err(TryLockError::WouldBlock) => {}
        }

        notice(&format!(
            "another command is changing {}; waiting for it",
            self.root.display()
        ));
        file.lock()
            .map_err(|e| format!("{}: {e}", self.root.display()))?;
        Ok(file)
    }

    // --------------------------------------------------------------------------------
    /// The lock that keeps writers out, taken when no files are left half written.
    // --------------------------------------------------------------------------------
    fn settled(&self) -> Result<File, String> {
        loop {
            let swap = lock_file(&disk::below(&self.root, SWAP_LOCK)?)?;
            let gate = self.gate()?;
            swap.lock_shared()
                .map_err(|e| format!("{}: {e}", self.root.display()))?;
            drop(gate);
            if !journal::is_pending(&self.root) {
                return Ok(swap);
            }

            // A writer was stopped. Whoever can have the folder puts it back; one who has it now does so himself.
            drop(swap);
            let edit = lock_file(&disk::below(&self.root, EDIT_LOCK)?)?;
            match edit.try_lock() {
                Ok(()) => self.recover()?,
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(10)),
                Err(TryLockError::Error(e)) => return Err(format!("{}: {e}", self.root.display())),
            }
        }
    }

    // --------------------------------------------------------------------------------
    /// Put back what a stopped program left half written. The edit lock is held.
    // --------------------------------------------------------------------------------
    fn recover(&self) -> Result<(), String> {
        let Some((to, record)) = journal::pending(&self.root)? else {
            return Ok(());
        };
        let _swap = self.swap()?;
        // At or past that state the change counted, and only the note of it was left.
        if Journal::read(&self.root)?.state < to {
            let store = self.store();
            let mut failure = None;
            let mut old = Vec::new();
            for (path, kept) in &record {
                match kept.as_ref().map(|kept| store.get(&kept.hash)).transpose() {
                    Ok(bytes) => old.push((path.as_str(), bytes)),
                    Err(e) => drop(failure.get_or_insert(e)),
                }
            }
            let put = old.iter().map(|(path, bytes)| (*path, bytes.as_deref()));
            put_back(&self.root, put)?;
            if let Some(failure) = failure {
                return Err(failure);
            }
        }
        journal::end(&self.root)
    }

    // ------------------------------------------------------------
    /// The lock against readers, for writing files.
    // ------------------------------------------------------------
    fn swap(&self) -> Result<File, String> {
        let swap = lock_file(&disk::below(&self.root, SWAP_LOCK)?)?;
        let since = Instant::now();
        while since.elapsed() < PATIENCE {
            match swap.try_lock() {
                Ok(()) => return Ok(swap),
                Err(TryLockError::Error(e)) => return Err(format!("{}: {e}", self.root.display())),
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(5)),
            }
        }

        // Readers that overlap would keep a writer out for ever. It closes the way to those who come, until
        // the files are free.
        let _gate = self.gate()?;
        swap.lock()
            .map_err(|e| format!("{}: {e}", self.root.display()))?;
        Ok(swap)
    }

    // --------------------------------------------------------------------------------
    /// One at a time on the way to the lock of the files. The system does not
    /// let a waiting writer go before readers that come later, so a writer that
    /// has waited long holds this.
    // --------------------------------------------------------------------------------
    fn gate(&self) -> Result<File, String> {
        let gate = lock_file(&disk::below(&self.root, GATE_LOCK)?)?;
        gate.lock()
            .map_err(|e| format!("{}: {e}", self.root.display()))?;
        Ok(gate)
    }

    // --------------------------------------------------------------------------------
    /// The files under a folder of the work folder, by their paths from its root.
    // --------------------------------------------------------------------------------
    fn list(&self, folder: &str) -> Result<Vec<String>, String> {
        let path = disk::below(&self.root, folder)?;
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| format!("{}: {e}", path.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let child = format!("{folder}/{name}");
            let kind = entry
                .file_type()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            // A link is named like a file; reading it says why it is not read.
            if kind.is_dir() {
                out.extend(self.list(&child)?);
            } else if !disk::is_unfinished(&name) {
                out.push(child);
            }
        }
        out.sort();
        Ok(out)
    }

    // endregion: reading and changing
}

impl View<'_> {
    // ------------------------------------------------------------
    /// The state number.
    // ------------------------------------------------------------
    pub fn state(&self) -> u64 {
        self.journal.state
    }

    // ------------------------------------------------------------
    /// What can be taken back, the oldest step first.
    // ------------------------------------------------------------
    pub fn steps(&self) -> Vec<String> {
        self.journal
            .steps
            .iter()
            .map(|step| step.did.clone())
            .collect()
    }

    // ------------------------------------------------------------
    /// The bytes of a file by its path in the folder, such as
    /// `work/texture/skin.png`; None when there is none.
    // ------------------------------------------------------------
    pub fn bytes(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        disk::read(&disk::below(&self.folder.root, path)?)
    }

    // ----------------------------------------------------------------------
    /// The paths of all files under a folder such as `work/texture`.
    // ----------------------------------------------------------------------
    pub fn list(&self, folder: &str) -> Result<Vec<String>, String> {
        self.folder.list(folder)
    }

    // ------------------------------------------------------------
    /// The model.
    // ------------------------------------------------------------
    pub fn model(&self) -> Result<Model, String> {
        layout::read(|path| self.bytes(path))
    }

    // --------------------------------------------------------------------------------
    /// The files of the model as they are now, to make the model of them after
    /// `read`, while others may change the folder again.
    // --------------------------------------------------------------------------------
    pub fn load_model(&self) -> Result<impl FnOnce() -> Result<Model, String> + use<>, String> {
        Ok(parsed(self.model_files()?))
    }

    // --------------------------------------------------------------------------------
    /// Like `load_model`, for the model as it was before the last `steps`
    /// steps; None when the history does not go back that far.
    // --------------------------------------------------------------------------------
    pub fn load_model_back(
        &self,
        steps: usize,
    ) -> Result<Option<impl FnOnce() -> Result<Model, String> + use<>>, String> {
        let all = &self.journal.steps;
        let Some(first) = all.len().checked_sub(steps) else {
            return Ok(None);
        };

        let mut files = self.model_files()?;
        let meshes = format!("{MESHES}/");
        let store = self.folder.store();
        for (path, kept) in before(&self.folder.root, &all[first..])? {
            if path != SCENE && !path.starts_with(&meshes) {
                continue;
            }
            match kept {
                Some(kept) => drop(files.insert(path, store.get(&kept.hash)?)),
                None => drop(files.remove(&path)),
            }
        }
        Ok(Some(parsed(files)))
    }

    // ----------------------------------------------------------------------
    /// How many steps back the folder is as it was made; None when the
    /// oldest steps were dropped for the limit of the history.
    // ----------------------------------------------------------------------
    pub fn steps_to_opened(&self) -> Option<usize> {
        (!self.journal.forgotten).then_some(self.journal.steps.len())
    }

    fn model_files(&self) -> Result<BTreeMap<String, Vec<u8>>, String> {
        let mut files = BTreeMap::new();
        for path in iter::once(SCENE.to_string()).chain(self.list(MESHES)?) {
            if let Some(bytes) = self.bytes(&path)? {
                files.insert(path, bytes);
            }
        }
        Ok(files)
    }
}

impl Edit {
    // region: reading

    // ------------------------------------------------------------
    /// The state number the change is made from.
    // ------------------------------------------------------------
    pub fn state(&self) -> u64 {
        self.journal.state
    }

    // ------------------------------------------------------------
    /// The bytes of a file as it will be after the change.
    // ------------------------------------------------------------
    pub fn bytes(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        match self.changes.get(path) {
            Some(changed) => Ok(changed.clone()),
            None => disk::read(&disk::below(&self.folder.root, path)?),
        }
    }

    // ------------------------------------------------------------
    /// The paths of all files under a folder, as they will be.
    // ------------------------------------------------------------
    pub fn list(&self, folder: &str) -> Result<Vec<String>, String> {
        let mut out = self.folder.list(folder)?;
        let under = format!("{folder}/");
        for (path, bytes) in self
            .changes
            .iter()
            .filter(|change| change.0.starts_with(&under))
        {
            out.retain(|found| found != path);
            if bytes.is_some() {
                out.push(path.clone());
            }
        }
        out.sort();
        Ok(out)
    }

    // ------------------------------------------------------------
    /// The model as it will be.
    // ------------------------------------------------------------
    pub fn model(&self) -> Result<Model, String> {
        layout::read(|path| self.bytes(path))
    }

    // endregion: reading

    // region: writing

    // --------------------------------------------------------------------------------
    /// Put a model in the place of the one in the folder. Selections, twins
    /// and reference shapes go along with the parts whose faces changed;
    /// returns what was lost of them.
    // --------------------------------------------------------------------------------
    pub fn put_model(&mut self, model: &Model) -> Result<Vec<String>, String> {
        model.check()?;
        let files = layout::files(model)?;
        // Before the files change, as it looks at the model that is there.
        let lost = follow::along(self, model)?;
        // What the model no longer has goes with it.
        for path in self.list(MESHES)? {
            let ours = ["/geometry.npz", "/shapes.npz", "/origin.npz"]
                .iter()
                .any(|name| path.ends_with(name));
            if ours && !files.contains_key(&path) {
                self.changes.insert(path, None);
            }
        }
        for (path, bytes) in files {
            self.changes.insert(path, Some(bytes));
        }
        Ok(lost)
    }

    // ----------------------------------------------------------------------
    /// Write a file of the state: project.toml, or one under `work` or
    /// `import`.
    // ----------------------------------------------------------------------
    pub fn write(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), String> {
        holdable(path)?;
        disk::below(&self.folder.root, path)?;
        self.one_spelling(path)?;
        self.changes.insert(path.into(), Some(bytes));
        Ok(())
    }

    // ------------------------------------------------------------
    /// Remove a file of the state.
    // ------------------------------------------------------------
    pub fn remove(&mut self, path: &str) -> Result<(), String> {
        holdable(path)?;
        disk::below(&self.folder.root, path)?;
        if path == SETTINGS || path == SCENE {
            return Err(format!(
                "{path} cannot be removed; without it the folder is no work folder"
            ));
        }
        self.changes.insert(path.into(), None);
        Ok(())
    }

    // Windows would make one file, or one folder, of two such paths that are written and lose one of the
    // contents. Removing the one and writing the other is renaming, which is fine.
    fn one_spelling(&self, path: &str) -> Result<(), String> {
        let twins = |other: &str| {
            let mut pairs = path.split('/').zip(other.split('/'));
            let apart = pairs.find(|(a, b)| a != b);
            apart.is_some_and(|(a, b)| a.to_lowercase() == b.to_lowercase())
        };
        let written = self.changes.iter().filter(|change| change.1.is_some());
        match written.map(|change| change.0).find(|other| twins(other)) {
            Some(other) => Err(format!(
                "{path} and {other} differ only in capitals; one step cannot hold both"
            )),
            None => Ok(()),
        }
    }

    // ----------------------------------------------------------------------
    /// Make everything written count as one step, which `did` names and
    /// one `undo` takes back.
    // ----------------------------------------------------------------------
    pub fn commit(mut self, did: &str, notice: Notice) -> Result<Done, String> {
        // A folder with settings that cannot be read refuses every change, the one that would take them back too.
        if let Some(Some(settings)) = self.changes.get(SETTINGS) {
            Project::parse(&String::from_utf8_lossy(settings), SETTINGS)?;
        }
        if let Some(Some(scene)) = self.changes.get(SCENE) {
            let scene = layout::raised(scene, &mut self.journal.marks)?;
            self.changes.insert(SCENE.into(), Some(scene));
        }
        self.keeps_locks()?;
        let changes = self.changed()?;
        if changes.is_empty() {
            return Ok(Done {
                state: self.journal.state,
                changed: false,
            });
        }

        let mut next = self.journal.clone();
        next.state += 1;
        next.steps.push(Step {
            id: next.state,
            did: did.into(),
        });
        let state = next.state;
        self.apply(changes, next, true, notice)?;
        Ok(Done {
            state,
            changed: true,
        })
    }

    // --------------------------------------------------------------------------------
    /// Refuses a step that changes what a lock of the folder holds. The locks
    /// are those that were there before the step.
    // --------------------------------------------------------------------------------
    fn keeps_locks(&self) -> Result<(), String> {
        let meshes = format!("{MESHES}/");
        let of_model = |path: &String| path == SCENE || path.starts_with(&meshes);
        if !self.changes.keys().any(of_model) {
            return Ok(());
        }

        let there = |path: &str| disk::read(&disk::below(&self.folder.root, path)?);
        let Some(text) = there(SELECT)? else {
            return Ok(());
        };
        let selections = select::parse(&text)?;
        if !selections.values().any(|selection| selection.locked) {
            return Ok(());
        }

        select::keeps_locks(&layout::read(there)?, &self.model()?, &selections)
    }

    // --------------------------------------------------------------------------------
    /// Take the last `count` steps back, all at once. Each file is then as
    /// it was before them, but numbers they gave out are not given again.
    // --------------------------------------------------------------------------------
    pub fn undo(mut self, count: usize, notice: Notice) -> Result<Undone, String> {
        let steps = self.journal.steps.len();
        if count == 0 {
            return Err("--steps needs to be at least 1".into());
        }
        if count > steps {
            return Err(match steps {
                0 => "nothing to undo".into(),
                _ => format!("only {steps} steps can be undone, not {count}"),
            });
        }

        let mut next = self.journal.clone();
        let taken: Vec<Step> = next.steps.split_off(steps - count);
        let store = self.folder.store();
        for (path, kept) in before(&self.folder.root, &taken)? {
            let bytes = kept.map(|kept| store.get(&kept.hash)).transpose()?;
            self.changes.insert(path, bytes);
        }
        if let Some(Some(scene)) = self.changes.get(SCENE) {
            let scene = layout::raised(scene, &mut next.marks)?;
            self.changes.insert(SCENE.into(), Some(scene));
        }

        next.state += 1;
        let (state, left) = (next.state, next.steps.len());
        let changes = self.changed()?;
        self.apply(changes, next, false, notice)?;
        let taken_back = taken.into_iter().rev().map(|step| step.did).collect();
        Ok(Undone {
            state,
            taken_back,
            left,
        })
    }

    // --------------------------------------------------------------------------------
    /// The changes that differ from what is there, each with the old contents.
    /// What is there is what is written just so.
    // --------------------------------------------------------------------------------
    fn changed(&mut self) -> Result<Vec<Changed>, String> {
        let changes = std::mem::take(&mut self.changes);
        let removed: HashSet<&str> = changes
            .iter()
            .filter(|change| change.1.is_none())
            .map(|change| change.0.as_str())
            .collect();
        let root = &self.folder.root;
        let mut old = Vec::with_capacity(changes.len());
        for (path, new) in &changes {
            old.push(match disk::spelled(root, path)? {
                Spelled::There => disk::read(&disk::below(root, path)?)?,
                Spelled::Free => None,
                Spelled::Alias => {
                    return Err(format!("{path} is another name for a file that is there"));
                }
                // Writing it would write into what is there in other capitals, which therefore has to go in
                // the same step.
                Spelled::Otherwise(other) => {
                    let goes = match disk::below(root, &other)?.is_dir() {
                        true => {
                            let under = self.folder.list(&other)?;
                            under.iter().all(|file| removed.contains(file.as_str()))
                        }
                        false => removed.contains(other.as_str()),
                    };
                    // A removal that was spelled wrong would otherwise be nothing, without a word.
                    let under = format!("{other}/");
                    let meant = changes.keys().any(|changed| {
                        changed != path && (*changed == other || changed.starts_with(&under))
                    });
                    let refused = match new {
                        Some(_) => !goes,
                        None => !meant,
                    };
                    if refused {
                        return Err(format!(
                            "{path}: {other} is there already, told apart by capitals only"
                        ));
                    }
                    None
                }
            });
        }

        let mut out: Vec<Changed> = changes
            .into_iter()
            .zip(old)
            .filter(|((_, new), old)| new != old)
            .map(|((path, new), old)| Changed { path, old, new })
            .collect();
        // What goes, goes first.
        out.sort_by_key(|change| change.new.is_some());
        Ok(out)
    }

    // --------------------------------------------------------------------------------
    /// Write the files and then `next`, which makes them count. With `new_step`
    /// the old contents are recorded under the number of `next`.
    // --------------------------------------------------------------------------------
    fn apply(
        &mut self,
        changes: Vec<Changed>,
        mut next: Journal,
        new_step: bool,
        notice: Notice,
    ) -> Result<(), String> {
        let root = self.folder.root.clone();
        let store = self.folder.store();
        let mut record = Record::new();
        for change in &changes {
            let kept = match &change.old {
                Some(old) => Some(Kept {
                    hash: store.put(old)?,
                    size: old.len() as u64,
                }),
                None => None,
            };
            record.insert(change.path.clone(), kept);
        }

        let swap = self.folder.swap()?;
        let next_state = next.state;
        journal::begin(&root, next.state, &record)?;
        let write = || -> Result<(), String> {
            let new = changes
                .iter()
                .map(|change| (change.path.as_str(), change.new.as_deref()));
            put_all(&root, new)?;
            if new_step {
                journal::write_record(&root, next.state, &record)?;
            }
            next.write(&root)
        };
        if let Err(failure) = write() {
            let old = changes
                .iter()
                .map(|change| (change.path.as_str(), change.old.as_deref()));
            let back = put_back(&root, old).and_then(|()| journal::end(&root));
            return Err(match back {
                Ok(()) => format!("nothing was changed: {failure}"),
                Err(e) => format!("{failure}; the folder is put back when it is next opened ({e})"),
            });
        }

        // The change counts from here on, so what goes wrong now is only told.
        let mut tidy = || -> Result<(HashSet<String>, bool), String> {
            journal::end(&root)?;
            journal::trim(&root, &mut next, self.settings.undo_limit())
        };
        let tidied = tidy();
        drop(swap);
        match tidied {
            // Looking through the store takes a while, so it is done when a record went, which is when contents
            // become spare, and now and then for what a stopped program left. Readers need not wait for this.
            Ok((used, went)) => {
                if went || next_state.is_multiple_of(SWEPT_EVERY) {
                    journal::sweep(&root, &used);
                }
            }
            Err(e) => notice(&format!(
                "the change is done, but the history could not be tidied: {e}"
            )),
        }
        Ok(())
    }

    // endregion: writing
}

// ============================================================
/// A file that a change makes different.
// ============================================================
struct Changed {
    path: String,
    old: Option<Vec<u8>>,
    new: Option<Vec<u8>>,
}

// --------------------------------------------------------------------------------
/// Make files hold again what they held. One that holds it already is left
/// alone, and one that cannot be written does not keep the others from it: a
/// file that another program holds open is then in the way only if it was
/// changed.
// --------------------------------------------------------------------------------
fn put_back<'a>(
    root: &Path,
    old: impl Iterator<Item = (&'a str, Option<&'a [u8]>)>,
) -> Result<(), String> {
    let mut old: Vec<_> = old.collect();
    old.sort_by_key(|file| file.1.is_some());
    let mut failure = None;
    for (path, bytes) in old {
        let put = || {
            let file = disk::below(root, path)?;
            // A removal of what is not written just so would take away another file.
            let there = disk::spelled(root, path)? == Spelled::There;
            if bytes.is_none() && !there
                || there && disk::read(&file).is_ok_and(|now| now.as_deref() == bytes)
            {
                return Ok(());
            }
            put_one(root, path, bytes)
        };
        if let Err(e) = put() {
            failure.get_or_insert(e);
        }
    }
    failure.map_or(Ok(()), Err)
}

// ------------------------------------------------------------
/// Write and remove files, those that go first.
// ------------------------------------------------------------
fn put_all<'a>(
    root: &Path,
    files: impl Iterator<Item = (&'a str, Option<&'a [u8]>)>,
) -> Result<(), String> {
    for (path, bytes) in files {
        put_one(root, path, bytes)?;
    }
    Ok(())
}

// --------------------------------------------------------------------------------
/// Write or remove a file. The folders that a removal leaves empty go with it,
/// so that a folder can come back in other capitals.
// --------------------------------------------------------------------------------
fn put_one(root: &Path, path: &str, bytes: Option<&[u8]>) -> Result<(), String> {
    disk::put(&disk::below(root, path)?, bytes)?;
    if bytes.is_none() {
        let mut folder = path;
        while let Some((above, _)) = folder.rsplit_once('/') {
            // `work` and `import` stay. Removing a folder that still holds something fails, as it should.
            if !above.contains('/') || fs::remove_dir(root.join(above)).is_err() {
                break;
            }
            folder = above;
        }
    }
    Ok(())
}

// --------------------------------------------------------------------------------
/// The old contents of everything that some steps changed, as they were
/// before the first of them.
// --------------------------------------------------------------------------------
fn before(root: &Path, steps: &[Step]) -> Result<BTreeMap<String, Option<Kept>>, String> {
    // The older a step, the later it is applied, so its contents are what stays.
    let mut old = BTreeMap::new();
    for step in steps.iter().rev() {
        old.extend(journal::record(root, step.id)?);
    }
    Ok(old)
}

// ------------------------------------------------------------
/// Makes a model of the files of one, later.
// ------------------------------------------------------------
fn parsed(files: BTreeMap<String, Vec<u8>>) -> impl FnOnce() -> Result<Model, String> + use<> {
    move || layout::read(|path| Ok(files.get(path).cloned()))
}

// --------------------------------------------------------------------------------
/// The files that come into a new folder take the place of no other: one that
/// is there with other content is somebody's.
// --------------------------------------------------------------------------------
fn unclaimed(root: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    // What a stopped create left is done over.
    if root.join(CREATING).exists() {
        return Ok(());
    }

    let brought = files
        .iter()
        .filter(|(path, _)| path.starts_with("import/") || path.as_str() == SOURCE);
    for (path, bytes) in brought {
        let there = root.join(path);
        if there.exists() && fs::read(&there).ok().as_ref() != Some(bytes) {
            return Err(format!(
                "{} is there already and is not written over; use another folder",
                there.display()
            ));
        }
    }
    Ok(())
}

// --------------------------------------------------------------------------------
/// Whether a new work folder may be made at `root`: there is no project.toml,
/// and `work` holds nothing but what a stopped `create` left.
// --------------------------------------------------------------------------------
fn vacant(root: &Path) -> Result<(), String> {
    let taken = |what: &str| {
        Err(format!(
            "{} already holds {what}; use another folder",
            root.display()
        ))
    };
    if root.join(SETTINGS).exists() {
        return taken("a work folder or another project.toml");
    }

    // A folder that was ever changed has a history, whatever else was left in it.
    if root.join(CREATING).exists() && !root.join("work/undo").exists() {
        return Ok(());
    }

    let entries = match fs::read_dir(root.join("work")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", root.display())),
    };
    let ours = [EDIT_LOCK, SWAP_LOCK, GATE_LOCK];
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", root.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !ours.contains(&format!("work/{name}").as_str()) && !disk::is_unfinished(&name) {
            return taken("files under work/, which may be a model and its history");
        }
    }
    Ok(())
}
