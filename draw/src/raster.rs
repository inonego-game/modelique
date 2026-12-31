/* BLOCK_HEADER_BEGIN =======================================================================
File    : raster.rs
Updated : 2026-12-31

# Description
Draws the surfaces of a shape on the graphics card: the shadows of one sun, the faces that hide
what is behind them, then the see-through ones from the back to the front.

# Notes and constraints
What goes to the card is made once and used for every view; pipelines and pictures also stay for
later commands (kept.rs). Places are sent relative to the middle of the shape, so that single
precision holds far from the origin.
========================================================================= BLOCK_HEADER_END */

use std::ops::Range;
use std::sync::Arc;

use glam::{DVec3, Vec3};
use wgpu::{BufferUsages, ShaderStages, TextureFormat, TextureUsages};

use modelique_core::srgb::byte_to_linear;
use modelique_gpu::{Buffer, Error, Gpu, Texture};

use crate::camera::Camera;
use crate::kept;
use crate::material::{Blend, Material, Shader};
use crate::shape::Shape;
use crate::textures::Texels;

// ------------------------------------------------------------
/// The format of the picture.
// ------------------------------------------------------------
const COLOUR: TextureFormat = TextureFormat::Rgba8UnormSrgb;

// ------------------------------------------------------------
/// The format of depth.
// ------------------------------------------------------------
const DEPTH: TextureFormat = TextureFormat::Depth32Float;

// ------------------------------------------------------------
/// The format of the map of how near each pixel is.
// ------------------------------------------------------------
const NEAR: TextureFormat = TextureFormat::R32Float;

// ------------------------------------------------------------
/// Samples of a pixel, for smooth borders.
// ------------------------------------------------------------
const SAMPLES: u32 = 4;

// ----------------------------------------------------------------------
/// Numbers of one vertex: place, normal, uv, tangent, tint, way of its face.
// ----------------------------------------------------------------------
const VERTEX: usize = 19;

// ------------------------------------------------------------
/// What the map of nearness holds where there is nothing.
// ------------------------------------------------------------
pub const EMPTY: f32 = -1e30;

// ============================================================
/// How surfaces are shown.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shading {
    /// Lines only.
    Wire,
    /// One grey for all, by the way a face looks.
    Solid,
    /// The base colour under a light from the viewer.
    Textured,
    /// Materials under the sun and the sky, with shadows.
    Rendered,
}

// ============================================================
/// The light of the picture.
// ============================================================
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Light {
    // ------------------------------------------------------------
    /// Towards the sun.
    // ------------------------------------------------------------
    pub sun: DVec3,

    // ------------------------------------------------------------
    /// How bright the sun is.
    // ------------------------------------------------------------
    pub strength: f32,

    // ------------------------------------------------------------
    /// How bright the sky and the ground are.
    // ------------------------------------------------------------
    pub ambient: f32,

    // ------------------------------------------------------------
    /// Whether the sun throws shadows.
    // ------------------------------------------------------------
    pub shadows: bool,
}

// ================================================================================
/// A material with the places of its pictures in the list of pictures.
// ================================================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Surface {
    // ------------------------------------------------------------
    /// The material.
    // ------------------------------------------------------------
    pub material: Material,

    // --------------------------------------------------------------------------------
    /// The pictures of base colour, occlusion-roughness-metal and normals.
    // --------------------------------------------------------------------------------
    pub textures: [Option<usize>; 3],
}

// ============================================================
/// What came off the card for one view.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Drawn {
    // ------------------------------------------------------------
    /// RGBA in sRGB, rows from the top.
    // ------------------------------------------------------------
    pub rgba: Vec<u8>,

    // ----------------------------------------------------------------------
    /// How near the surface in each pixel is, if it was asked for.
    // ----------------------------------------------------------------------
    pub near: Vec<f32>,
}

// ============================================================
/// One material as the card holds it.
// ============================================================
struct Bound {
    group: wgpu::BindGroup,
    cull: bool,
    blend: bool,
}

// ============================================================
/// What is drawn into, for one size.
// ============================================================
struct Targets {
    res: u32,
    colour: Texture,
    depth: Texture,
    picture: Texture,
    near: Texture,
    near_depth: Texture,
}

// ============================================================
/// What drawing needs of a device whatever is drawn.
// ============================================================
pub(crate) struct Tools {
    pipelines: Pipelines,
    frame_layout: wgpu::BindGroupLayout,
    alone_layout: wgpu::BindGroupLayout,
    material_layout: wgpu::BindGroupLayout,
    // Of material pictures, and of the shadow map.
    pub(crate) sampler: wgpu::Sampler,
    compare: wgpu::Sampler,
    // A single pixel of each kind of picture, for where there is none.
    pub(crate) plain: [Texture; 3],
}

impl Tools {
    pub(crate) fn new(gpu: &Gpu) -> Result<Tools, Error> {
        let device = gpu.device();
        let module = gpu.shader("surfaces", include_str!("raster.wgsl"))?;
        let [frame_layout, alone_layout, material_layout] = layouts(device);
        let pipelines = pipelines(
            device,
            &module,
            &frame_layout,
            &alone_layout,
            &material_layout,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let compare = device.create_sampler(&wgpu::SamplerDescriptor {
            compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let plain = [
            upload(gpu, &Texels::plain([255; 4], true))?,
            upload(gpu, &Texels::plain([255; 4], false))?,
            upload(gpu, &Texels::plain([128, 128, 255, 255], false))?,
        ];

        Ok(Tools {
            pipelines,
            frame_layout,
            alone_layout,
            material_layout,
            sampler,
            compare,
            plain,
        })
    }
}

struct Pipelines {
    // By blended, then by culled.
    colour: [[wgpu::RenderPipeline; 2]; 2],
    near: [wgpu::RenderPipeline; 2],
    sun: wgpu::RenderPipeline,
}

// ============================================================
/// A shape on the card, ready to be drawn from any side.
// ============================================================
pub struct Stage {
    gpu: Arc<Gpu>,
    tools: Arc<Tools>,
    frame: Buffer,
    frame_group: wgpu::BindGroup,
    frame_alone: wgpu::BindGroup,
    materials: Vec<Bound>,
    vertices: Option<(Buffer, Buffer)>,
    // Ranges of indices of one material, without the see-through ones.
    solid: Vec<(usize, Range<u32>)>,
    see_through: Vec<[u32; 3]>,
    see_through_material: Vec<usize>,
    see_through_middle: Vec<Vec3>,
    shadow: Texture,
    shadow_drawn: bool,
    targets: Option<Targets>,
    origin: DVec3,
    radius: f64,
    light: Light,
    background: wgpu::Color,
    // The textures stay as long as the groups that show them.
    _textures: Vec<Arc<Texture>>,
    _material_values: Vec<Buffer>,
}

impl Stage {
    // region: Creation

    // --------------------------------------------------------------------------------
    /// Puts a shape and its surfaces on the card, with their pictures as
    /// [`upload`] left them there. `tints` is the colour of each face for
    /// solid shading, in sRGB from 0 to 1.
    ///
    /// # Errors
    ///
    /// What the card refused.
    // --------------------------------------------------------------------------------
    pub fn new(
        gpu: Arc<Gpu>,
        shape: &Shape,
        surfaces: &[Surface],
        pictures: &[Arc<Texture>],
        tints: &[[f32; 3]],
        light: Light,
        background: [u8; 3],
    ) -> Result<Stage, Error> {
        let holder = gpu.clone();
        holder.run("prepare the picture", || {
            Stage::build(gpu, shape, surfaces, pictures, tints, light, background)
        })
    }

    fn build(
        gpu: Arc<Gpu>,
        shape: &Shape,
        surfaces: &[Surface],
        pictures: &[Arc<Texture>],
        tints: &[[f32; 3]],
        light: Light,
        background: [u8; 3],
    ) -> Result<Stage, Error> {
        let device = gpu.device();
        let (origin, radius) = bounds(shape);

        let tools = kept::tools(&gpu)?;

        let size = if gpu.info().software { 1024 } else { 4096 };
        let shadow = gpu.texture(&target(size, DEPTH, 1, TextureUsages::TEXTURE_BINDING))?;
        let frame = gpu.buffer("frame", 240, BufferUsages::UNIFORM | BufferUsages::COPY_DST)?;
        let shadow_view = shadow.create_view(&Default::default());
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &tools.frame_layout,
            entries: &[
                entry(0, frame.as_entire_binding()),
                entry(1, wgpu::BindingResource::TextureView(&shadow_view)),
                entry(2, wgpu::BindingResource::Sampler(&tools.compare)),
            ],
        });
        let frame_alone = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame alone"),
            layout: &tools.alone_layout,
            entries: &[entry(0, frame.as_entire_binding())],
        });

        let views: Vec<_> = pictures
            .iter()
            .map(|t| t.create_view(&Default::default()))
            .collect();
        let plain = tools
            .plain
            .each_ref()
            .map(|t| t.create_view(&Default::default()));
        let mut values = Vec::new();
        let mut materials = Vec::new();
        for surface in surfaces {
            let m = &surface.material;
            let data = material_values(surface);
            let buffer = gpu.upload(
                "material",
                bytemuck::cast_slice(&data),
                BufferUsages::UNIFORM,
            )?;
            let view = |slot: usize| {
                let picture = surface.textures[slot].map_or(&plain[slot], |at| &views[at]);
                wgpu::BindingResource::TextureView(picture)
            };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("material"),
                layout: &tools.material_layout,
                entries: &[
                    entry(0, buffer.as_entire_binding()),
                    entry(1, view(0)),
                    entry(2, view(1)),
                    entry(3, view(2)),
                    entry(4, wgpu::BindingResource::Sampler(&tools.sampler)),
                ],
            });
            values.push(buffer);
            materials.push(Bound {
                group,
                cull: !m.double_sided,
                blend: m.blend == Blend::Blend,
            });
        }

        // One vertex for each corner.
        let mut data = Vec::with_capacity(shape.corners.len() * VERTEX);
        for face in 0..shape.ends.len() {
            let tint = tints.get(face).copied().unwrap_or([0.667, 0.627, 0.596]);
            for corner in shape.face(face) {
                let place = (shape.points[shape.corners[corner] as usize] - origin).as_vec3();
                data.extend_from_slice(&place.to_array());
                data.extend_from_slice(&shape.normals[corner].to_array());
                data.extend_from_slice(&shape.uvs[corner]);
                data.extend_from_slice(&shape.tangents[corner]);
                data.extend_from_slice(&[tint[0], tint[1], tint[2], 1.0]);
                data.extend_from_slice(&shape.face_ways[face].to_array());
            }
        }

        let mut by_material: Vec<Vec<u32>> = vec![Vec::new(); materials.len()];
        let mut see_through = Vec::new();
        let mut see_through_material = Vec::new();
        let mut see_through_middle = Vec::new();
        for (triangle, &face) in shape.triangles.iter().zip(&shape.triangle_faces) {
            let material = shape.materials[face as usize];
            if materials[material].blend {
                let sum: DVec3 = triangle
                    .iter()
                    .map(|&c| shape.points[shape.corners[c as usize] as usize] - origin)
                    .sum();
                see_through.push(*triangle);
                see_through_material.push(material);
                see_through_middle.push((sum / 3.0).as_vec3());
            } else {
                by_material[material].extend_from_slice(triangle);
            }
        }

        let mut indices = Vec::new();
        let mut solid = Vec::new();
        for (material, list) in by_material.into_iter().enumerate() {
            if !list.is_empty() {
                let start = indices.len() as u32;
                indices.extend(list);
                solid.push((material, start..indices.len() as u32));
            }
        }

        let vertices = match shape.triangles.is_empty() {
            true => None,
            false => {
                if indices.is_empty() {
                    indices.extend([0; 3]);
                }

                Some((
                    gpu.upload(
                        "vertices",
                        bytemuck::cast_slice(&data),
                        BufferUsages::VERTEX,
                    )?,
                    gpu.upload(
                        "indices",
                        bytemuck::cast_slice(&indices),
                        BufferUsages::INDEX,
                    )?,
                ))
            }
        };

        let [r, g, b] = background.map(|c| f64::from(byte_to_linear(c)));
        Ok(Stage {
            gpu: gpu.clone(),
            tools,
            frame,
            frame_group,
            frame_alone,
            materials,
            vertices,
            solid,
            see_through,
            see_through_material,
            see_through_middle,
            shadow,
            shadow_drawn: false,
            targets: None,
            origin,
            radius,
            light,
            background: wgpu::Color { r, g, b, a: 1.0 },
            _textures: pictures.to_vec(),
            _material_values: values,
        })
    }

    // endregion: Creation

    // region: Drawing

    // --------------------------------------------------------------------------------
    /// One view. With `near`, also how near the surface in each pixel is,
    /// see-through ones left out, for what is drawn on top.
    ///
    /// # Errors
    ///
    /// What the card refused.
    // --------------------------------------------------------------------------------
    pub fn draw(&mut self, camera: &Camera, shading: Shading, near: bool) -> Result<Drawn, Error> {
        let gpu = self.gpu.clone();
        gpu.run("draw", || self.draw_one(camera, shading, near))
    }

    fn draw_one(&mut self, camera: &Camera, shading: Shading, near: bool) -> Result<Drawn, Error> {
        let gpu = self.gpu.clone();
        self.fit(camera.res)?;
        let shadows = shading == Shading::Rendered && self.light.shadows;
        gpu.queue().write_buffer(
            &self.frame,
            0,
            bytemuck::cast_slice(&self.frame_data(camera, shading)),
        );

        let sorted = self.sorted(camera.to.as_vec3())?;
        // Without their materials shown, see-through surfaces hide what is behind
        // them like any other.
        let covers = matches!(shading, Shading::Wire | Shading::Solid);
        let mut encoder = gpu.device().create_command_encoder(&Default::default());

        if shadows && !self.shadow_drawn {
            self.sun_pass(&mut encoder);
            self.shadow_drawn = true;
        }

        let targets = self.targets.as_ref().expect("made by fit");
        let colour = targets.colour.create_view(&Default::default());
        let depth = targets.depth.create_view(&Default::default());
        let picture = targets.picture.create_view(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("picture"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &colour,
                    depth_slice: None,
                    resolve_target: Some(&picture),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(self.background),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(clear_depth(&depth, wgpu::StoreOp::Discard)),
                ..Default::default()
            });

            if let Some((vertices, indices)) = &self.vertices
                && shading != Shading::Wire
            {
                // Solid and textured shading show every face from both sides.
                let culled = |material: usize| {
                    usize::from(shading == Shading::Rendered && self.materials[material].cull)
                };
                pass.set_bind_group(0, &self.frame_group, &[]);
                pass.set_vertex_buffer(0, vertices.slice(..));
                pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                for (material, range) in &self.solid {
                    pass.set_pipeline(&self.tools.pipelines.colour[0][culled(*material)]);
                    pass.set_bind_group(1, &self.materials[*material].group, &[]);
                    pass.draw_indexed(range.clone(), 0, 0..1);
                }

                if let Some((order, runs)) = &sorted {
                    let blended = usize::from(!covers);
                    pass.set_index_buffer(order.slice(..), wgpu::IndexFormat::Uint32);
                    for (material, range) in runs {
                        pass.set_pipeline(&self.tools.pipelines.colour[blended][culled(*material)]);
                        pass.set_bind_group(1, &self.materials[*material].group, &[]);
                        pass.draw_indexed(range.clone(), 0, 0..1);
                    }
                }
            }
        }

        let near_view = targets.near.create_view(&Default::default());
        let near_depth = targets.near_depth.create_view(&Default::default());
        if near {
            let clear = wgpu::Color {
                r: f64::from(EMPTY),
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nearness"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &near_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(clear_depth(&near_depth, wgpu::StoreOp::Discard)),
                ..Default::default()
            });

            if let Some((vertices, indices)) = &self.vertices {
                pass.set_bind_group(0, &self.frame_alone, &[]);
                pass.set_vertex_buffer(0, vertices.slice(..));
                pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                let mut hide = |material: usize, range: Range<u32>| {
                    let cull = shading == Shading::Rendered && self.materials[material].cull;
                    pass.set_pipeline(&self.tools.pipelines.near[usize::from(cull)]);
                    pass.set_bind_group(1, &self.materials[material].group, &[]);
                    pass.draw_indexed(range, 0, 0..1);
                };
                for (material, range) in &self.solid {
                    hide(*material, range.clone());
                }

                if let Some((order, runs)) = &sorted
                    && covers
                {
                    pass.set_index_buffer(order.slice(..), wgpu::IndexFormat::Uint32);
                    for (material, range) in runs {
                        pass.set_pipeline(&self.tools.pipelines.near[0]);
                        pass.set_bind_group(1, &self.materials[*material].group, &[]);
                        pass.draw_indexed(range.clone(), 0, 0..1);
                    }
                }
            }
        }

        gpu.submit(encoder.finish())?;
        let rgba = gpu.read_texture(&targets.picture)?;
        let near = match near {
            true => gpu
                .read_texture(&targets.near)?
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&bytes| f32::from_le_bytes(bytes))
                .collect(),
            false => Vec::new(),
        };

        Ok(Drawn { rgba, near })
    }

    fn fit(&mut self, res: u32) -> Result<(), Error> {
        if self.targets.as_ref().is_some_and(|t| t.res == res) {
            return Ok(());
        }

        let gpu = &self.gpu;
        let copied = TextureUsages::COPY_SRC;
        let none = TextureUsages::empty();
        self.targets = None;
        self.targets = Some(Targets {
            res,
            colour: gpu.texture(&target(res, COLOUR, SAMPLES, none))?,
            depth: gpu.texture(&target(res, DEPTH, SAMPLES, none))?,
            picture: gpu.texture(&target(res, COLOUR, 1, copied))?,
            near: gpu.texture(&target(res, NEAR, 1, copied))?,
            near_depth: gpu.texture(&target(res, DEPTH, 1, none))?,
        });
        Ok(())
    }

    fn frame_data(&self, camera: &Camera, shading: Shading) -> [f32; 60] {
        let sun = self.light.sun.normalize_or(DVec3::Z);
        // Seen from the sun, everything within the radius of the middle.
        let right = DVec3::Z.cross(sun).normalize_or(DVec3::X);
        let from_sun = Camera {
            right,
            up: sun.cross(right),
            to: sun,
            center: self.origin,
            size: self.radius,
            res: 1,
        };
        let view = camera.matrix(
            self.origin,
            (camera.center - self.origin).length() + self.radius,
        );
        let sun_view = from_sun.matrix(self.origin, self.radius * 1.01);
        let headlight = (camera.to + camera.up * 0.5 - camera.right * 0.4).normalize();
        let mode = match shading {
            Shading::Wire | Shading::Solid => 0.0,
            Shading::Textured => 1.0,
            Shading::Rendered => 2.0,
        };
        let lift = 3.0 * self.radius / f64::from(self.shadow.width());
        let middle = camera.center - self.origin;
        let shadows = if self.light.shadows { 1.0 } else { 0.0 };

        let mut data = [0.0; 60];
        data[..16].copy_from_slice(&view.as_mat4().to_cols_array());
        data[16..32].copy_from_slice(&sun_view.as_mat4().to_cols_array());
        let fours = [
            (camera.to.as_vec3(), mode),
            (headlight.as_vec3(), 0.0),
            (sun.as_vec3(), shadows),
            (Vec3::splat(2.0 * self.light.strength), lift as f32),
            (Vec3::new(1.3, 1.4, 1.55) * self.light.ambient, 0.0),
            (Vec3::new(0.65, 0.6, 0.55) * self.light.ambient, 0.0),
            (middle.as_vec3(), 0.0),
        ];
        for (at, (xyz, w)) in fours.into_iter().enumerate() {
            data[32 + at * 4..36 + at * 4].copy_from_slice(&[xyz.x, xyz.y, xyz.z, w]);
        }

        data
    }

    // --------------------------------------------------------------------------------
    /// The see-through triangles from the back to the front, and the runs of
    /// one material in them.
    // --------------------------------------------------------------------------------
    #[allow(clippy::type_complexity)]
    fn sorted(&self, to: Vec3) -> Result<Option<(Buffer, Vec<(usize, Range<u32>)>)>, Error> {
        if self.see_through.is_empty() {
            return Ok(None);
        }

        let mut order: Vec<(f32, usize)> = self
            .see_through_middle
            .iter()
            .enumerate()
            .map(|(at, middle)| (middle.dot(to), at))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));

        let mut indices = Vec::with_capacity(order.len() * 3);
        let mut runs: Vec<(usize, Range<u32>)> = Vec::new();
        for (_, at) in order {
            let material = self.see_through_material[at];
            let start = indices.len() as u32;
            indices.extend_from_slice(&self.see_through[at]);
            match runs.last_mut() {
                Some((last, range)) if *last == material => range.end += 3,
                _ => runs.push((material, start..start + 3)),
            }
        }

        let buffer =
            self.gpu
                .upload("order", bytemuck::cast_slice(&indices), BufferUsages::INDEX)?;
        Ok(Some((buffer, runs)))
    }

    fn sun_pass(&self, encoder: &mut wgpu::CommandEncoder) {
        let view = self.shadow.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sun"),
            depth_stencil_attachment: Some(clear_depth(&view, wgpu::StoreOp::Store)),
            ..Default::default()
        });

        if let Some((vertices, indices)) = &self.vertices {
            pass.set_pipeline(&self.tools.pipelines.sun);
            pass.set_bind_group(0, &self.frame_alone, &[]);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
            for (material, range) in &self.solid {
                pass.set_bind_group(1, &self.materials[*material].group, &[]);
                pass.draw_indexed(range.clone(), 0, 0..1);
            }
        }
    }

    // endregion: Drawing
}

// --------------------------------------------------------------------------------
/// The middle of the box around a shape, and how far its points reach
/// from there.
// --------------------------------------------------------------------------------
pub(crate) fn bounds(shape: &Shape) -> (DVec3, f64) {
    let (mut low, mut high) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    for &point in &shape.points {
        low = low.min(point);
        high = high.max(point);
    }

    let origin = if low.is_finite() {
        (low + high) / 2.0
    } else {
        DVec3::ZERO
    };
    let radius = shape
        .points
        .iter()
        .map(|p| p.distance(origin))
        .fold(0.0, f64::max)
        .max(1e-6);
    (origin, radius)
}

// ------------------------------------------------------------
/// The numbers of a material as the shaders read them.
// ------------------------------------------------------------
pub(crate) fn material_values(surface: &Surface) -> [f32; 16] {
    let m = &surface.material;
    let cutoff = match m.blend {
        Blend::Mask => m.alpha_cutoff,
        _ => -1.0,
    };
    let flag = |on: bool| if on { 1.0 } else { 0.0 };
    let data: [f32; 16] = [
        m.base_color[0],
        m.base_color[1],
        m.base_color[2],
        m.base_color[3],
        m.emissive[0],
        m.emissive[1],
        m.emissive[2],
        cutoff,
        m.metalness,
        m.roughness,
        flag(surface.textures[2].is_some()),
        flag(m.shader == Shader::Unlit),
        flag(m.blend == Blend::Blend),
        0.0,
        0.0,
        0.0,
    ];
    data
}

fn entry(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource }
}

fn clear_depth(
    view: &wgpu::TextureView,
    store: wgpu::StoreOp,
) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(1.0),
            store,
        }),
        stencil_ops: None,
    }
}

fn target(
    res: u32,
    format: TextureFormat,
    samples: u32,
    usage: TextureUsages,
) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: Some("target"),
        size: wgpu::Extent3d {
            width: res,
            height: res,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage | TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    }
}

// ------------------------------------------------------------
/// A picture with all its levels as a texture of the card.
///
/// # Errors
///
/// What the card refused.
// ------------------------------------------------------------
pub fn upload(gpu: &Gpu, picture: &Texels) -> Result<Texture, Error> {
    let texture = gpu.texture(&wgpu::TextureDescriptor {
        label: Some("material picture"),
        size: wgpu::Extent3d {
            width: picture.width,
            height: picture.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: picture.levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: match picture.srgb {
            true => COLOUR,
            false => TextureFormat::Rgba8Unorm,
        },
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })?;

    for (level, pixels) in picture.levels.iter().enumerate() {
        let width = (picture.width >> level).max(1);
        let height = (picture.height >> level).max(1);
        gpu.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    Ok(texture)
}

// --------------------------------------------------------------------------------
/// The groups: the frame with the shadow map, the frame alone, a material.
// --------------------------------------------------------------------------------
fn layouts(device: &wgpu::Device) -> [wgpu::BindGroupLayout; 3] {
    let both = ShaderStages::VERTEX_FRAGMENT;
    let seen = ShaderStages::FRAGMENT;
    let slot = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    };
    let uniform = wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let picture = |sample_type| wgpu::BindingType::Texture {
        sample_type,
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    };
    let colour = picture(wgpu::TextureSampleType::Float { filterable: true });
    let group = |entries: &[wgpu::BindGroupLayoutEntry]| {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries,
        })
    };

    [
        group(&[
            slot(0, both, uniform),
            slot(1, seen, picture(wgpu::TextureSampleType::Depth)),
            slot(
                2,
                seen,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            ),
        ]),
        group(&[slot(0, both, uniform)]),
        group(&[
            slot(0, seen, uniform),
            slot(1, seen, colour),
            slot(2, seen, colour),
            slot(3, seen, colour),
            slot(
                4,
                seen,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            ),
        ]),
    ]
}

fn pipelines(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    frame: &wgpu::BindGroupLayout,
    alone: &wgpu::BindGroupLayout,
    material: &wgpu::BindGroupLayout,
) -> Pipelines {
    let attributes = wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4, 4 => Float32x4,
        5 => Float32x3
    ];
    let vertices = wgpu::VertexBufferLayout {
        array_stride: (VERTEX * 4) as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &attributes,
    };
    let layout = |first| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(first), Some(material)],
            immediate_size: 0,
        })
    };
    let (with_shadows, without) = (layout(frame), layout(alone));

    let make = |layout: &wgpu::PipelineLayout,
                entries: (&str, &str),
                target: Option<wgpu::ColorTargetState>,
                samples: u32,
                cull: bool,
                writes_depth: bool| {
        let targets = [target];
        let used = if targets[0].is_some() {
            &targets[..]
        } else {
            &[]
        };
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(entries.0),
                compilation_options: Default::default(),
                buffers: &[Some(vertices.clone())],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: cull.then_some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(writes_depth),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(entries.1),
                compilation_options: Default::default(),
                targets: used,
            }),
            multiview_mask: None,
            cache: None,
        })
    };

    let colour = |blend: bool, cull: bool| {
        let target = wgpu::ColorTargetState {
            format: COLOUR,
            blend: blend.then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        };
        make(
            &with_shadows,
            ("vs", "fs"),
            Some(target),
            SAMPLES,
            cull,
            !blend,
        )
    };
    let near = |cull: bool| {
        let target = wgpu::ColorTargetState {
            format: NEAR,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        };
        make(&without, ("vs", "fs_near"), Some(target), 1, cull, true)
    };

    Pipelines {
        colour: [false, true].map(|blend| [false, true].map(|cull| colour(blend, cull))),
        near: [near(false), near(true)],
        sun: make(&without, ("vs_sun", "fs_sun"), None, 1, false, true),
    }
}
