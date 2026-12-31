/* BLOCK_HEADER_BEGIN =======================================================================
File    : kept.rs
Updated : 2026-12-30

# Description
What stays on the card from one picture to the next in a process that draws several: the
pipelines, and the material pictures of the last command.

# Notes and constraints
A picture is found by the bytes of its file, so a changed file is read again. Everything belongs
to one device; with another one it is all made anew. Only what the last command drew stays.
========================================================================= BLOCK_HEADER_END */

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use modelique_gpu::{Error, Gpu, Texture};

use crate::raster::{self, Tools};
use crate::textures::{self, Texels};
use crate::traced;

// ================================================================================
/// The bytes of a picture file, whether its colours are in sRGB, and its
/// name for errors.
// ================================================================================
pub(crate) type PictureFile = (Vec<u8>, bool, String);

// ======================================================================
/// A picture by what is in its file and how its colours are read.
// ======================================================================
type Key = (blake3::Hash, bool);

// ============================================================
/// What one device holds for the next picture.
// ============================================================
struct Kept {
    gpu: Arc<Gpu>,
    tools: Option<Arc<Tools>>,
    // By the number of places for pictures.
    rays: HashMap<u32, Arc<traced::Tools>>,
    pictures: HashMap<Key, Arc<Texture>>,
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

// ================================================================================
/// Picture files on their way to the card: those it has not are decoded.
// ================================================================================
pub(crate) struct Decoded {
    files: Vec<PictureFile>,
    keys: Vec<Key>,
    texels: Vec<Option<Texels>>,
}

// --------------------------------------------------------------------------------
/// Frees what is kept for later pictures, on the card and off it. The
/// device stays open.
// --------------------------------------------------------------------------------
pub fn release() {
    let Some(kept) = lock().take() else {
        return;
    };
    let gpu = kept.gpu.clone();
    drop(kept);
    // Dropping frees nothing until the card is asked again, which a process at rest does not do. A card that is gone
    // holds nothing.
    let _ = gpu.settle();
}

fn lock() -> MutexGuard<'static, Option<Kept>> {
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

// ----------------------------------------------------------------------
/// What is kept for this device; anything kept for another goes.
// ----------------------------------------------------------------------
fn of<'a>(kept: &'a mut Option<Kept>, gpu: &Arc<Gpu>) -> &'a mut Kept {
    if kept.as_ref().is_some_and(|kept| !kept.gpu.same_device(gpu)) {
        *kept = None;
    }

    kept.get_or_insert_with(|| Kept {
        gpu: gpu.clone(),
        tools: None,
        rays: HashMap::new(),
        pictures: HashMap::new(),
    })
}

// ------------------------------------------------------------
/// The pipelines of this device, made on the first use.
// ------------------------------------------------------------
pub(crate) fn tools(gpu: &Arc<Gpu>) -> Result<Arc<Tools>, Error> {
    let mut kept = lock();
    let kept = of(&mut kept, gpu);

    if let Some(tools) = &kept.tools {
        return Ok(tools.clone());
    }

    // Kept only when the card took all of it.
    let tools = Arc::new(gpu.run("prepare to draw", || Tools::new(gpu))?);
    kept.tools = Some(tools.clone());
    Ok(tools)
}

// --------------------------------------------------------------------------------
/// What tracing needs of this device for so many places for pictures.
// --------------------------------------------------------------------------------
pub(crate) fn rays(gpu: &Arc<Gpu>, slots: u32) -> Result<Arc<traced::Tools>, Error> {
    let mut kept = lock();
    let kept = of(&mut kept, gpu);

    if let Some(tools) = kept.rays.get(&slots) {
        return Ok(tools.clone());
    }

    let tools = Arc::new(gpu.run("prepare to trace rays", || traced::Tools::new(gpu, slots))?);
    kept.rays.insert(slots, tools.clone());
    Ok(tools)
}

// ------------------------------------------------------------
/// Decodes those of the files that are not on the card.
// ------------------------------------------------------------
pub(crate) fn decode(files: Vec<PictureFile>) -> Result<Decoded, String> {
    let keys: Vec<Key> = files
        .iter()
        .map(|(bytes, srgb, _)| (blake3::hash(bytes), *srgb))
        .collect();
    let there: HashSet<Key> = lock()
        .as_ref()
        .filter(|kept| !kept.gpu.is_lost())
        .map(|kept| kept.pictures.keys().copied().collect())
        .unwrap_or_default();

    let new: Vec<usize> = (0..files.len())
        .filter(|&at| !there.contains(&keys[at]))
        .collect();
    let opened = textures::open(&new.iter().map(|&at| &files[at]).collect::<Vec<_>>())?;
    let mut texels: Vec<Option<Texels>> = files.iter().map(|_| None).collect();

    for (at, picture) in new.into_iter().zip(opened) {
        texels[at] = Some(picture);
    }

    Ok(Decoded {
        files,
        keys,
        texels,
    })
}

// --------------------------------------------------------------------------------
/// The pictures on the card, in the order of the files, each counted for
/// the handle that asks. What no file here names leaves the card first.
// --------------------------------------------------------------------------------
pub(crate) fn upload(gpu: &Arc<Gpu>, decoded: Decoded) -> Result<Vec<Arc<Texture>>, String> {
    let Decoded {
        files,
        keys,
        texels,
    } = decoded;
    let mut kept = lock();
    let kept = of(&mut kept, gpu);
    let named: HashSet<Key> = keys.iter().copied().collect();
    kept.pictures.retain(|key, _| named.contains(key));

    // One use of each picture, however many files have it.
    let mut used: HashMap<Key, Arc<Texture>> = HashMap::new();
    let mut out = Vec::with_capacity(keys.len());
    for ((key, file), texels) in keys.into_iter().zip(&files).zip(texels) {
        if let Some(texture) = used.get(&key) {
            out.push(texture.clone());
            continue;
        }

        // What another command put there counts for this one too, as it would if this one had to put it there.
        if let Some(texture) = kept.pictures.get(&key) {
            let texture = Arc::new(gpu.reuse(texture).map_err(|e| e.to_string())?);
            used.insert(key, texture.clone());
            out.push(texture);
            continue;
        }

        // Where the device is another one than was thought, the file is still to decode.
        let texels = match texels {
            Some(texels) => texels,
            None => textures::open(&[file])?
                .pop()
                .expect("one picture for one file"),
        };
        let texture = gpu
            .run("put a picture on the card", || raster::upload(gpu, &texels))
            .map_err(|e| e.to_string())?;
        let texture = Arc::new(texture);
        kept.pictures.insert(key, texture.clone());
        used.insert(key, texture.clone());
        out.push(texture);
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use modelique_core::image::Picture;
    use modelique_gpu::{Purpose, Wanted, open};

    use super::*;
    use crate::skip;

    #[test]
    fn a_picture_is_decoded_once_until_its_file_changes() {
        let gpu = match open(Purpose::Drawing, Wanted::default()) {
            Ok(gpu) => gpu,
            Err(error) => return skip::missing(&error),
        };
        let file = |grey: u8| -> Vec<PictureFile> {
            let picture = Picture {
                width: 2,
                height: 2,
                channels: 1,
                pixels: vec![grey; 4],
            };
            vec![(picture.png().expect("a PNG"), true, "a".to_string())]
        };
        let decoded = |grey| decode(file(grey)).expect("decode");
        let opened = |decoded: &Decoded| decoded.texels.iter().flatten().count();

        let first = decoded(10);
        assert_eq!(opened(&first), 1);
        let on_card = upload(&gpu, first).expect("upload");

        // Another command gets the same texture, counted for it too and only once for the card.
        let again = decoded(10);
        assert_eq!(opened(&again), 0);
        let command = Arc::new(gpu.for_command(0));
        let held = gpu.memory().used;
        let reused = upload(&command, again).expect("upload");
        assert!(**reused[0] == **on_card[0]);
        // Two by two pixels of four bytes, and the one of the level below.
        assert_eq!(command.memory().used, 20);
        assert_eq!(gpu.memory().used, held);

        let changed = decoded(20);
        assert_eq!(opened(&changed), 1);
        upload(&gpu, changed).expect("upload");
        // What the last command did not draw is gone.
        assert_eq!(opened(&decoded(10)), 1);

        release();
        assert_eq!(opened(&decoded(20)), 1);
    }
}
