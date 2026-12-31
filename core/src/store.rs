/* BLOCK_HEADER_BEGIN =======================================================================
File    : store.rs
Updated : 2026-12-30

# Description
The store of a work folder: contents under the blake3 hash of their bytes, each only once. The undo
history and, later, the versions share it.

# Notes and constraints
Who writes into the store or removes from it holds the lock of the folder for changing.
========================================================================= BLOCK_HEADER_END */

use std::fs;
use std::path::PathBuf;

use crate::disk;

// ============================================================
/// Contents under their hashes in the `store` folder.
// ============================================================
#[derive(Clone, Debug)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    // ------------------------------------------------------------
    /// The store in the given folder.
    // ------------------------------------------------------------
    pub fn new(folder: PathBuf) -> Store {
        Store { folder }
    }

    // ------------------------------------------------------------
    /// Keep the bytes and return the hash that names them.
    // ------------------------------------------------------------
    pub fn put(&self, bytes: &[u8]) -> Result<String, String> {
        let hash = blake3::hash(bytes).to_hex().to_string();
        let path = self.path(&hash)?;
        // Contents never change, so what has the right name and size is already there.
        if path
            .metadata()
            .is_ok_and(|found| found.len() == bytes.len() as u64)
        {
            return Ok(hash);
        }

        disk::replace(&path, bytes)?;
        Ok(hash)
    }

    // ------------------------------------------------------------
    /// The bytes that a hash names.
    // ------------------------------------------------------------
    pub fn get(&self, hash: &str) -> Result<Vec<u8>, String> {
        let path = self.path(hash)?;
        let bytes = disk::read(&path)?
            .ok_or_else(|| format!("{} is missing from the store", path.display()))?;
        match blake3::hash(&bytes).to_hex().as_str() == hash {
            true => Ok(bytes),
            false => Err(format!("{} is damaged", path.display())),
        }
    }

    // ------------------------------------------------------------
    /// Remove contents that nothing names any more.
    // ------------------------------------------------------------
    pub fn remove(&self, hash: &str) -> Result<(), String> {
        disk::remove(&self.path(hash)?)
    }

    fn path(&self, hash: &str) -> Result<PathBuf, String> {
        if !is_hash(hash) {
            return Err(format!("'{hash}' is not a hash of the store"));
        }

        let linked = fs::symlink_metadata(&self.folder).is_ok_and(|found| found.is_symlink());
        if linked {
            return Err(format!("{} is a link", self.folder.display()));
        }
        disk::below(&self.folder, &format!("{}/{hash}", &hash[..2]))
    }
}

// ------------------------------------------------------------
/// Whether a text is written like the hashes of the store.
// ------------------------------------------------------------
pub(crate) fn is_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
