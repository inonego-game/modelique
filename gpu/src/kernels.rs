/* BLOCK_HEADER_BEGIN =======================================================================
File    : kernels.rs
Updated : 2026-12-31

# Description
Compute kernels of one shader module that share a bind group layout their user sets, and their
bind groups.

# Notes and constraints
Kept by source text, layout and entry names, shared by all handles of a device, and dying with it.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashMap;
use std::sync::{Arc, PoisonError};

use wgpu::{BindingType, BufferBindingType, BufferSize, ShaderStages};

use crate::error::Error;
use crate::gpu::Gpu;

// ============================================================
/// What stands at one binding of a set of kernels.
// ============================================================
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    /// A uniform block of `size` bytes. Where in its buffer it begins is said each time the group is set.
    Uniform { size: u64 },
    /// A storage buffer that the kernels only read.
    Read,
    /// A storage buffer that the kernels read and write.
    Write,
}

// ============================================================
/// Source text, layout and entry names.
// ============================================================
pub(crate) type Key = (String, Vec<Slot>, Vec<String>);

// ======================================================================
/// Compute pipelines of one module with one bind group layout.
// ======================================================================
pub struct Kernels {
    slots: Vec<Slot>,
    layout: wgpu::BindGroupLayout,
    pipelines: HashMap<String, wgpu::ComputePipeline>,
}

impl Kernels {
    // ------------------------------------------------------------
    /// The pipeline of an entry point.
    ///
    /// # Panics
    ///
    /// When the entry point was not among those the kernels were made with.
    // ------------------------------------------------------------
    pub fn pipeline(&self, entry: &str) -> &wgpu::ComputePipeline {
        self.pipelines
            .get(entry)
            .unwrap_or_else(|| panic!("no kernel named {entry}"))
    }
}

impl Gpu {
    // --------------------------------------------------------------------------------
    /// The kernels of these entry points, made once for each device. `slots`
    /// are bindings 0, 1 and so on of group 0, the same for all of them.
    ///
    /// # Errors
    ///
    /// [`Error::Shader`] when the source does not pass the check, and [`Error::Work`] when the
    /// device does not take the layout or an entry point does not fit it.
    // --------------------------------------------------------------------------------
    pub fn kernels(
        &self,
        name: &str,
        source: &str,
        slots: &[Slot],
        entries: &[&str],
    ) -> Result<Arc<Kernels>, Error> {
        let names = entries.iter().map(|entry| entry.to_string()).collect();
        let key: Key = (source.to_string(), slots.to_vec(), names);
        let kept = self
            .kernels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned();

        if let Some(kernels) = kept {
            return Ok(kernels);
        }

        let module = self.shader(name, source)?;
        let made = self.run(name, || {
            let bindings: Vec<wgpu::BindGroupLayoutEntry> = (0..)
                .zip(slots)
                .map(|(binding, &slot)| layout_entry(binding, slot))
                .collect();
            let layout = self
                .device()
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some(name),
                    entries: &bindings,
                });
            let whole = self
                .device()
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(name),
                    bind_group_layouts: &[Some(&layout)],
                    immediate_size: 0,
                });
            let pipeline = |entry: &str| {
                self.device()
                    .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                        label: Some(entry),
                        layout: Some(&whole),
                        module: &module,
                        entry_point: Some(entry),
                        compilation_options: Default::default(),
                        cache: None,
                    })
            };
            let pipelines = entries
                .iter()
                .map(|&entry| (entry.to_string(), pipeline(entry)))
                .collect();
            Ok::<_, Error>(Arc::new(Kernels {
                slots: slots.to_vec(),
                layout,
                pipelines,
            }))
        })?;

        // Where another thread made them meanwhile, all get the same.
        let mut all = self.kernels.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(all.entry(key).or_insert(made).clone())
    }

    // --------------------------------------------------------------------------------
    /// Bind group 0 of kernels, with these buffers in the order of the slots:
    /// storage buffers whole, a uniform one as far as its slot says, from
    /// the offset given when the group is set.
    // --------------------------------------------------------------------------------
    pub fn kernel_group(
        &self,
        kernels: &Kernels,
        buffers: &[&wgpu::Buffer],
    ) -> Result<wgpu::BindGroup, Error> {
        let entries: Vec<wgpu::BindGroupEntry<'_>> = (0..)
            .zip(buffers)
            .map(|(binding, buffer)| {
                let size = match kernels.slots.get(binding as usize) {
                    Some(&Slot::Uniform { size }) => BufferSize::new(size),
                    _ => None,
                };
                let resource = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset: 0,
                    size,
                });
                wgpu::BindGroupEntry { binding, resource }
            })
            .collect();
        self.run("bind group", || {
            Ok(self.device().create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &kernels.layout,
                entries: &entries,
            }))
        })
    }
}

fn layout_entry(binding: u32, slot: Slot) -> wgpu::BindGroupLayoutEntry {
    let (ty, has_dynamic_offset, min_binding_size) = match slot {
        Slot::Uniform { size } => (BufferBindingType::Uniform, true, BufferSize::new(size)),
        Slot::Read => (BufferBindingType::Storage { read_only: true }, false, None),
        Slot::Write => (BufferBindingType::Storage { read_only: false }, false, None),
    };
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        ty: BindingType::Buffer {
            ty,
            has_dynamic_offset,
            min_binding_size,
        },
        count: None,
    }
}
