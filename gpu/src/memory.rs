/* BLOCK_HEADER_BEGIN =======================================================================
File    : memory.rs
Updated : 2026-12-31

# Description
Buffers and textures that are counted against a limit, and bringing bytes to and from them.

# Notes and constraints
wgpu does not tell how much memory a card has, so the limit is one that is set and counted here.
Only what is made through these functions counts.
========================================================================= BLOCK_HEADER_END */

use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::sync_channel;

use wgpu::{BufferUsages, MapMode};

use crate::error::Error;
use crate::gpu::Gpu;

// ------------------------------------------------------------
/// The memory limit until another is set.
// ------------------------------------------------------------
pub const DEFAULT_MEMORY_LIMIT: u64 = 4 << 30;

// ============================================================
/// How much of the memory limit is in use.
// ============================================================
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    // --------------------------------------------------------------------------------
    /// Bytes held by buffers and textures that are alive and were made or
    /// reused through this handle. The handle that `open` gives counts
    /// what all handles of the device made.
    // --------------------------------------------------------------------------------
    pub used: u64,

    // ------------------------------------------------------------
    /// Bytes that may be held at once.
    // ------------------------------------------------------------
    pub limit: u64,
}

// ======================================================================
/// What is held through one handle of a device, and how much may be.
// ======================================================================
pub(crate) struct Account {
    used: AtomicU64,
    limit: AtomicU64,
    // The account of the device, which counts what every handle makes; none on that account itself.
    device: Option<Arc<Account>>,
}

impl Default for Account {
    fn default() -> Self {
        Account {
            used: AtomicU64::new(0),
            limit: AtomicU64::new(DEFAULT_MEMORY_LIMIT),
            device: None,
        }
    }
}

impl Account {
    // --------------------------------------------------------------------------------
    /// An account for one command on this device, 0 for the default limit.
    // --------------------------------------------------------------------------------
    pub(crate) fn of_command(device: &Arc<Account>, limit: u64) -> Account {
        let limit = match limit {
            0 => DEFAULT_MEMORY_LIMIT,
            bytes => bytes,
        };

        Account {
            used: AtomicU64::new(0),
            limit: AtomicU64::new(limit),
            // A handle taken from a command's handle counts for the device, not for that command.
            device: Some(device.device.clone().unwrap_or_else(|| device.clone())),
        }
    }
}

// ============================================================
/// A part of an account, given back when it is dropped.
// ============================================================
struct Share {
    account: Arc<Account>,
    bytes: u64,
    // Whether the device counts it too: not for what is on the card already.
    made: bool,
}

impl Share {
    fn take(account: &Arc<Account>, wanted: u64, made: bool) -> Result<Share, Error> {
        let limit = account.limit.load(Ordering::Relaxed);
        let fits = |used: u64| used.checked_add(wanted).filter(|&total| total <= limit);
        match account
            .used
            .try_update(Ordering::Relaxed, Ordering::Relaxed, fits)
        {
            Ok(_) => {
                if made && let Some(device) = &account.device {
                    device.used.fetch_add(wanted, Ordering::Relaxed);
                }

                Ok(Share {
                    account: account.clone(),
                    bytes: wanted,
                    made,
                })
            }
            Err(used) => Err(Error::Memory {
                wanted,
                used,
                limit,
            }),
        }
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.account.used.fetch_sub(self.bytes, Ordering::Relaxed);
        if self.made
            && let Some(device) = &self.account.device
        {
            device.used.fetch_sub(self.bytes, Ordering::Relaxed);
        }
    }
}

// ======================================================================
/// A buffer that counts against the memory limit while it lives.
// ======================================================================
pub struct Buffer {
    raw: wgpu::Buffer,
    _share: Share,
}

impl Deref for Buffer {
    type Target = wgpu::Buffer;

    fn deref(&self) -> &wgpu::Buffer {
        &self.raw
    }
}

// ======================================================================
/// A texture that counts against the memory limit while it lives.
// ======================================================================
pub struct Texture {
    raw: wgpu::Texture,
    share: Share,
    // The texture this is another use of, which the device goes on counting while this lasts.
    _of: Option<Arc<Texture>>,
}

impl Deref for Texture {
    type Target = wgpu::Texture;

    fn deref(&self) -> &wgpu::Texture {
        &self.raw
    }
}

impl Gpu {
    // region: Limit

    // ------------------------------------------------------------
    /// How much memory is in use and how much may be.
    // ------------------------------------------------------------
    pub fn memory(&self) -> Memory {
        Memory {
            used: self.account.used.load(Ordering::Relaxed),
            limit: self.account.limit.load(Ordering::Relaxed),
        }
    }

    // --------------------------------------------------------------------------------
    /// Sets the memory limit of this handle in bytes. What is held already
    /// stays.
    // --------------------------------------------------------------------------------
    pub fn set_memory_limit(&self, bytes: u64) {
        self.account.limit.store(bytes, Ordering::Relaxed);
    }

    // endregion: Limit

    // region: Buffers

    // ------------------------------------------------------------
    /// A new buffer of at least `size` bytes, all zero.
    // ------------------------------------------------------------
    pub fn buffer(&self, label: &str, size: u64, usage: BufferUsages) -> Result<Buffer, Error> {
        // Past the last multiple of four there is none; such a size is too large anyway.
        let size = size.max(4).checked_next_multiple_of(4).unwrap_or(u64::MAX);
        let limits = self.device().limits();
        let mut most = limits.max_buffer_size;

        if usage.contains(BufferUsages::STORAGE) {
            most = most.min(limits.max_storage_buffer_binding_size);
        }

        if size > most {
            return Err(Error::TooLarge { wanted: size, most });
        }

        let descriptor = wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        };
        self.run(label, || {
            let share = Share::take(&self.account, size, true)?;
            Ok(Buffer {
                raw: self.device().create_buffer(&descriptor),
                _share: share,
            })
        })
    }

    // ----------------------------------------------------------------------
    /// A new buffer holding these bytes. A rest short of four bytes is
    /// filled with zeroes.
    // ----------------------------------------------------------------------
    pub fn upload(&self, label: &str, bytes: &[u8], usage: BufferUsages) -> Result<Buffer, Error> {
        self.run(label, || {
            let buffer = self.buffer(label, bytes.len() as u64, usage | BufferUsages::COPY_DST)?;
            let whole = bytes.len() - bytes.len() % 4;
            self.queue().write_buffer(&buffer, 0, &bytes[..whole]);

            if whole < bytes.len() {
                let mut rest = [0; 4];
                rest[..bytes.len() - whole].copy_from_slice(&bytes[whole..]);
                self.queue().write_buffer(&buffer, whole as u64, &rest);
            }

            Ok(buffer)
        })
    }

    // ------------------------------------------------------------
    /// The bytes of a buffer that was made with `COPY_SRC`.
    // ------------------------------------------------------------
    pub fn read(&self, buffer: &wgpu::Buffer) -> Result<Vec<u8>, Error> {
        self.run("read back", || {
            let usage = BufferUsages::MAP_READ | BufferUsages::COPY_DST;
            let back = self.buffer("read back", buffer.size(), usage)?;
            let mut encoder = self.device().create_command_encoder(&Default::default());
            encoder.copy_buffer_to_buffer(buffer, 0, &back, 0, buffer.size());
            self.submit(encoder.finish())?;
            self.mapped(&back, Vec::new())
        })
    }

    // ----------------------------------------------------------------------
    /// The bytes of a `MAP_READ` buffer, once the card has done what was
    /// sent and not waited for.
    // ----------------------------------------------------------------------
    pub(crate) fn mapped(
        &self,
        buffer: &wgpu::Buffer,
        mut sent: Vec<wgpu::SubmissionIndex>,
    ) -> Result<Vec<u8>, Error> {
        let (tell, told) = sync_channel(1);
        buffer.map_async(MapMode::Read, .., move |done| {
            let _ = tell.send(done.is_ok());
        });
        // An empty submission gives an index to wait on, so that the mapping is waited for with the limit too.
        let done = self.send([]).and_then(|index| {
            sent.push(index);
            self.wait_all(sent)
        });
        let bytes = done.and_then(|()| {
            // Another thread's wait may be the one that calls back, a moment after ours returned.
            let _ = told.recv_timeout(crate::gpu::WAIT);
            let view = buffer.get_mapped_range(..).map_err(|error| {
                self.alive().err().unwrap_or(Error::Work {
                    name: "read back".to_string(),
                    message: error.to_string(),
                })
            })?;
            Ok(view.to_vec())
        });

        // Also where it failed, so that a buffer that is kept can be asked for again.
        if self.alive().is_ok() {
            buffer.unmap();
        }

        bytes
    }

    // endregion: Buffers

    // region: Textures

    // ------------------------------------------------------------
    /// A new texture.
    // ------------------------------------------------------------
    pub fn texture(&self, descriptor: &wgpu::TextureDescriptor<'_>) -> Result<Texture, Error> {
        let format = descriptor.format;
        let (wide, high) = format.block_dimensions();
        let texel = u64::from(format.block_copy_size(None).unwrap_or(4));
        let mut bytes = 0;

        for level in 0..descriptor.mip_level_count {
            let size = descriptor.size.mip_level_size(level, descriptor.dimension);
            let blocks =
                u64::from(size.width.div_ceil(wide)) * u64::from(size.height.div_ceil(high));
            bytes += blocks * u64::from(size.depth_or_array_layers) * texel;
        }

        self.run(descriptor.label.unwrap_or("texture"), || {
            let share = Share::take(
                &self.account,
                bytes * u64::from(descriptor.sample_count),
                true,
            )?;
            Ok(Texture {
                raw: self.device().create_texture(descriptor),
                share,
                _of: None,
            })
        })
    }

    // --------------------------------------------------------------------------------
    /// Another use of a texture that was made through another handle of this
    /// device: it counts against the limit of this handle, as if it had been
    /// made through it.
    // --------------------------------------------------------------------------------
    pub fn reuse(&self, texture: &Arc<Texture>) -> Result<Texture, Error> {
        // The device's own account counts what is made, and this makes nothing.
        let bytes = match self.account.device {
            Some(_) => texture.share.bytes,
            None => 0,
        };

        Ok(Texture {
            raw: texture.raw.clone(),
            share: Share::take(&self.account, bytes, false)?,
            _of: Some(texture.clone()),
        })
    }

    // ----------------------------------------------------------------------
    /// Fills the first level of a plain 2D texture made with `COPY_DST`,
    /// rows one after another.
    // ----------------------------------------------------------------------
    pub fn write_texture(&self, texture: &wgpu::Texture, bytes: &[u8]) -> Result<(), Error> {
        let (row, rows) = rows_of(texture);
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row),
            rows_per_image: Some(rows),
        };
        let size = wgpu::Extent3d {
            width: texture.width(),
            height: texture.height(),
            depth_or_array_layers: 1,
        };
        self.run("write texture", || {
            self.queue()
                .write_texture(texture.as_image_copy(), bytes, layout, size);
            Ok(())
        })
    }

    // --------------------------------------------------------------------------------
    /// The first level of a plain 2D texture made with `COPY_SRC`, rows one
    /// after another.
    // --------------------------------------------------------------------------------
    pub fn read_texture(&self, texture: &wgpu::Texture) -> Result<Vec<u8>, Error> {
        self.run("read back", || {
            let (row, rows) = rows_of(texture);
            let apart = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let usage = BufferUsages::MAP_READ | BufferUsages::COPY_DST;
            let back = self.buffer("read back", u64::from(apart) * u64::from(rows), usage)?;
            let layout = wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(apart),
                rows_per_image: Some(rows),
            };
            let size = wgpu::Extent3d {
                width: texture.width(),
                height: texture.height(),
                depth_or_array_layers: 1,
            };
            let mut encoder = self.device().create_command_encoder(&Default::default());
            let to = wgpu::TexelCopyBufferInfo {
                buffer: &back,
                layout,
            };
            encoder.copy_texture_to_buffer(texture.as_image_copy(), to, size);
            self.submit(encoder.finish())?;

            let padded = self.mapped(&back, Vec::new())?;
            Ok(padded
                .chunks(apart as usize)
                .flat_map(|line| &line[..row as usize])
                .copied()
                .collect())
        })
    }

    // endregion: Textures
}

// ----------------------------------------------------------------------
/// Bytes in a row of the first level, and how many rows there are.
// ----------------------------------------------------------------------
fn rows_of(texture: &wgpu::Texture) -> (u32, u32) {
    let format = texture.format();
    let (wide, high) = format.block_dimensions();
    let texel = format.block_copy_size(None).unwrap_or(4);
    (
        texture.width().div_ceil(wide) * texel,
        texture.height().div_ceil(high),
    )
}
