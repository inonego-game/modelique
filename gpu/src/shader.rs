/* BLOCK_HEADER_BEGIN =======================================================================
File    : shader.rs
Updated : 2026-12-30

# Description
Shaders that are checked before use, compute pipelines that are kept, and their bind groups.

# Notes and constraints
Pipelines are kept by their source text and die with their device.
========================================================================= BLOCK_HEADER_END */

use std::sync::PoisonError;

use wgpu::{CompilationMessageType, ErrorFilter};

use crate::error::Error;
use crate::gpu::Gpu;

impl Gpu {
    // ------------------------------------------------------------
    /// A shader module from WGSL text.
    ///
    /// # Errors
    ///
    /// [`Error::Shader`] with the line and column in `source` when it does not pass the check.
    // ------------------------------------------------------------
    pub fn shader(&self, name: &str, source: &str) -> Result<wgpu::ShaderModule, Error> {
        let scope = self.device().push_error_scope(ErrorFilter::Validation);
        let text = wgpu::ShaderSource::Wgsl(source.into());
        let module = self
            .device()
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(name),
                source: text,
            });
        let messages = pollster::block_on(module.get_compilation_info()).messages;
        let refused = pollster::block_on(scope.pop());
        self.alive()?;

        let Some(refused) = refused else {
            return Ok(module);
        };
        let first = messages
            .into_iter()
            .find(|message| message.message_type == CompilationMessageType::Error);
        let (message, location) = match first {
            Some(first) => (first.message, first.location),
            None => (refused.to_string(), None),
        };
        let message = message.trim().to_string();
        let (line, column) = location.map_or((0, 0), |at| (at.line_number, at.line_position));
        Err(Error::Shader {
            name: name.to_string(),
            line,
            column,
            message,
        })
    }

    // --------------------------------------------------------------------------------
    /// The compute pipeline of an entry point, made once for each device.
    ///
    /// Its bind group layouts follow from the shader.
    // --------------------------------------------------------------------------------
    pub fn compute(
        &self,
        name: &str,
        source: &str,
        entry: &str,
    ) -> Result<wgpu::ComputePipeline, Error> {
        let key = (source.to_string(), entry.to_string());
        let kept = self
            .pipelines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned();

        if let Some(pipeline) = kept {
            return Ok(pipeline);
        }

        let module = self.shader(name, source)?;
        let pipeline = self.run(name, || {
            Ok::<_, Error>(self.device().create_compute_pipeline(
                &wgpu::ComputePipelineDescriptor {
                    label: Some(name),
                    layout: None,
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                },
            ))
        })?;
        self.pipelines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, pipeline.clone());
        Ok(pipeline)
    }

    // --------------------------------------------------------------------------------
    /// Bind group 0 of a pipeline, with these whole buffers at bindings 0,
    /// 1 and so on.
    // --------------------------------------------------------------------------------
    pub fn bind_group(
        &self,
        pipeline: &wgpu::ComputePipeline,
        buffers: &[&wgpu::Buffer],
    ) -> Result<wgpu::BindGroup, Error> {
        let entries: Vec<wgpu::BindGroupEntry<'_>> = (0..)
            .zip(buffers)
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        self.run("bind group", || {
            Ok(self.device().create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            }))
        })
    }
}
