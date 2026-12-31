/* BLOCK_HEADER_BEGIN =======================================================================
File    : traced.rs
Updated : 2026-12-31

# Description
Draws the surfaces of a shape by following rays: the materials, the sun and the sky of the
rasteriser, with soft shadows, light from surface to surface and reflections. The shader is
traced.wgsl.

# Notes and constraints
Needs a device with ray queries and arrays of pictures; `missing` tells when it has none. The
picture is the mean of `SAMPLES` rays a pixel, so it has a little grain, the same each time on one
card. The work goes to the card in pieces.
========================================================================= BLOCK_HEADER_END */

use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;
use std::thread;

use glam::{DVec3, Vec3};
use wgpu::{BufferUsages, Features, ShaderStages};

use modelique_core::srgb::{byte_to_linear, linear_to_byte};
use modelique_gpu::{Api, Buffer, Error, Gpu, Texture};

use crate::camera::Camera;
use crate::kept;
use crate::material::Blend;
use crate::raster::{self, Drawn, EMPTY, Light, Surface};
use crate::shape::Shape;

// ------------------------------------------------------------
/// Rays of each pixel.
// ------------------------------------------------------------
pub const SAMPLES: u32 = 256;

// ------------------------------------------------------------
/// The most times light goes from surface to surface.
// ------------------------------------------------------------
const BOUNCES: u32 = 3;

// ----------------------------------------------------------------------
/// The cosine of the half width of the sun, which is half a degree.
// ----------------------------------------------------------------------
const SUN: f32 = 0.999_961_9;

// ----------------------------------------------------------------------
/// Pixels across and down of the part of a picture traced at once.
// ----------------------------------------------------------------------
const TILE: u32 = 256;

// ----------------------------------------------------------------------
/// What one sample of a pixel costs, in the steps of the gpu layer.
// ----------------------------------------------------------------------
const COST: u64 = 256;

// ------------------------------------------------------------
/// Bytes between the places of the tiles in their buffer.
// ------------------------------------------------------------
const APART: u32 = 256;

// ----------------------------------------------------------------------
/// What a corner takes in the buffer: place, uv, normal, tangent.
// ----------------------------------------------------------------------
const CORNER: u64 = 48;

// ------------------------------------------------------------
/// What picking pictures by number asks of a device.
// ------------------------------------------------------------
const ARRAYS: Features = Features::TEXTURE_BINDING_ARRAY
    .union(Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING);

// --------------------------------------------------------------------------------
/// Why this device cannot trace rays with so many pictures, or None when it
/// can.
// --------------------------------------------------------------------------------
pub fn missing(gpu: &Gpu, pictures: usize) -> Option<&'static str> {
    if !gpu.info().ray_tracing {
        return Some(match gpu.info().api {
            Api::Dx12 => {
                "DirectX 12 gives no ray queries here: the card lacks them, or no dxcompiler.dll of DirectX is where the program finds it"
            }
            _ => "the card or its driver gives no ray queries",
        });
    }

    let limit = gpu
        .device()
        .limits()
        .max_binding_array_elements_per_shader_stage;

    if !gpu.device().features().contains(ARRAYS) || limit < slots(pictures) {
        return Some("the card cannot hold as many pictures at once as ray tracing needs");
    }

    None
}

// ----------------------------------------------------------------------
/// Places for pictures in the shader: these and the single pixels.
// ----------------------------------------------------------------------
fn slots(pictures: usize) -> u32 {
    (pictures as u32 + 3).next_multiple_of(32)
}

// ======================================================================
/// What tracing needs of a device for some number of pictures.
// ======================================================================
pub(crate) struct Tools {
    pipeline: wgpu::ComputePipeline,
    scene_layout: wgpu::BindGroupLayout,
    tile_layout: wgpu::BindGroupLayout,
}

impl Tools {
    pub(crate) fn new(gpu: &Gpu, slots: u32) -> Result<Tools, Error> {
        let device = gpu.device();
        let module = gpu.shader("rays", include_str!("traced.wgsl"))?;
        let entry = |binding, ty, count| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::COMPUTE,
            ty,
            count,
        };
        let buffer = |ty, has_dynamic_offset| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset,
            min_binding_size: None,
        };
        let read = buffer(wgpu::BufferBindingType::Storage { read_only: true }, false);
        let write = buffer(wgpu::BufferBindingType::Storage { read_only: false }, false);
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rays"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::AccelerationStructure {
                        vertex_return: false,
                    },
                    None,
                ),
                entry(1, read, None),
                entry(2, read, None),
                entry(3, read, None),
                entry(4, read, None),
                entry(5, read, None),
                entry(
                    6,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    NonZeroU32::new(slots),
                ),
                entry(
                    7,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    None,
                ),
                entry(8, write, None),
                entry(9, write, None),
            ],
        });
        let tile_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tile"),
            entries: &[entry(
                0,
                buffer(wgpu::BufferBindingType::Uniform, true),
                None,
            )],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&scene_layout), Some(&tile_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("rays"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("trace"),
            compilation_options: Default::default(),
            cache: None,
        });

        Ok(Tools {
            pipeline,
            scene_layout,
            tile_layout,
        })
    }
}

// ============================================================
/// The shape as the card searches it.
// ============================================================
struct Scene {
    tlas: wgpu::Tlas,
    // The top structure points into it.
    _blas: wgpu::Blas,
    corners: Buffer,
    indices: Buffer,
    triangles: Buffer,
    // Triangles that are whole, before those with holes or seen through.
    opaque: u32,
}

// ============================================================
/// What is traced into, for one size.
// ============================================================
struct Targets {
    res: u32,
    sums: Buffer,
    nearness: Buffer,
    scene: wgpu::BindGroup,
    tile: wgpu::BindGroup,
    // Its groups point into it.
    _tiles: Buffer,
}

// ============================================================
/// A shape on the card, ready to be traced from any side.
// ============================================================
pub struct Traced {
    gpu: Arc<Gpu>,
    tools: Arc<Tools>,
    // None where there is no triangle.
    scene: Option<Scene>,
    materials: Buffer,
    frame: Buffer,
    // The pictures of the surfaces and then the single pixels, up to all places.
    views: Vec<wgpu::TextureView>,
    sampler: wgpu::Sampler,
    targets: Option<Targets>,
    origin: DVec3,
    radius: f64,
    light: Light,
    background: [u8; 3],
}

impl Traced {
    // region: Creation

    // ----------------------------------------------------------------------
    /// Puts a shape and its surfaces on the card, with their pictures as
    /// [`raster::upload`] left them there.
    ///
    /// Call only where [`missing`] finds nothing.
    ///
    /// # Errors
    ///
    /// What the card refused.
    // ----------------------------------------------------------------------
    pub fn new(
        gpu: Arc<Gpu>,
        shape: &Shape,
        surfaces: &[Surface],
        pictures: &[Arc<Texture>],
        light: Light,
        background: [u8; 3],
    ) -> Result<Traced, Error> {
        let slots = slots(pictures.len());
        let tools = kept::rays(&gpu, slots)?;
        let plain = kept::tools(&gpu)?;
        let holder = gpu.clone();

        holder.run("prepare the rays", || {
            let mut views: Vec<wgpu::TextureView> = pictures
                .iter()
                .map(|t| t.create_view(&Default::default()))
                .chain(
                    plain
                        .plain
                        .iter()
                        .map(|t| t.create_view(&Default::default())),
                )
                .collect();
            views.resize_with(slots as usize, || {
                plain.plain[0].create_view(&Default::default())
            });

            let (origin, radius) = raster::bounds(shape);
            let materials = gpu.upload(
                "materials",
                &material_bytes(surfaces, pictures.len()),
                BufferUsages::STORAGE,
            )?;
            let frame = gpu.buffer("frame", 176, BufferUsages::STORAGE | BufferUsages::COPY_DST)?;

            Ok(Traced {
                scene: scene(&gpu, shape, surfaces, origin)?,
                gpu,
                tools,
                materials,
                frame,
                views,
                sampler: plain.sampler.clone(),
                targets: None,
                origin,
                radius,
                light,
                background,
            })
        })
    }

    // endregion: Creation

    // region: Drawing

    // --------------------------------------------------------------------------------
    /// One view, with how near the surface in each pixel is, see-through ones
    /// left out, for what is drawn on top.
    ///
    /// # Errors
    ///
    /// What the card refused.
    // --------------------------------------------------------------------------------
    pub fn draw(&mut self, camera: &Camera) -> Result<Drawn, Error> {
        let gpu = self.gpu.clone();

        if self.scene.is_none() {
            let pixels = camera.res as usize * camera.res as usize;
            let [r, g, b] = self.background;
            return Ok(Drawn {
                rgba: [r, g, b, 255].repeat(pixels),
                near: vec![EMPTY; pixels],
            });
        }

        gpu.run("trace rays", || self.draw_one(camera))
    }

    fn draw_one(&mut self, camera: &Camera) -> Result<Drawn, Error> {
        let gpu = self.gpu.clone();
        self.fit(camera.res)?;
        let targets = self.targets.as_ref().expect("made by fit");
        gpu.queue()
            .write_buffer(&self.frame, 0, &self.frame_bytes(camera));

        let mut encoder = gpu.device().create_command_encoder(&Default::default());
        encoder.clear_buffer(&targets.sums, 0, None);
        gpu.submit(encoder.finish())?;

        let across = camera.res.div_ceil(TILE);
        let tiles = across * across;
        let cost = u64::from(TILE * TILE) * COST;
        gpu.in_pieces(tiles * SAMPLES, cost, |items, encoder| {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.tools.pipeline);
            pass.set_bind_group(0, &targets.scene, &[]);

            // One dispatch for each, so that the card finishes a sample before the next one of the same tile.
            for item in items {
                pass.set_bind_group(1, &targets.tile, &[item % tiles * APART]);
                pass.dispatch_workgroups(TILE / 8, TILE / 8, 1);
            }
        })?;

        let rgba = picture_of(&gpu.read(&targets.sums)?);
        let near = gpu
            .read(&targets.nearness)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&bytes| f32::from_le_bytes(bytes))
            .collect();

        Ok(Drawn { rgba, near })
    }

    fn fit(&mut self, res: u32) -> Result<(), Error> {
        if self.targets.as_ref().is_some_and(|t| t.res == res) {
            return Ok(());
        }

        let gpu = &self.gpu;
        let scene = self.scene.as_ref().expect("there are triangles");
        self.targets = None;
        let pixels = u64::from(res) * u64::from(res);
        let kept = BufferUsages::STORAGE | BufferUsages::COPY_SRC;
        let sums = gpu.buffer("light", pixels * 16, kept | BufferUsages::COPY_DST)?;
        let nearness = gpu.buffer("nearness", pixels * 4, kept)?;

        let across = res.div_ceil(TILE);
        let mut places = vec![0u8; (across * across * APART) as usize];
        for (at, place) in places
            .as_chunks_mut::<{ APART as usize }>()
            .0
            .iter_mut()
            .enumerate()
        {
            let tile = [at as u32 % across * TILE, at as u32 / across * TILE];
            place[..8].copy_from_slice(bytemuck::cast_slice(&tile));
        }

        let tiles = gpu.upload("tiles", &places, BufferUsages::UNIFORM)?;
        let views: Vec<&wgpu::TextureView> = self.views.iter().collect();
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let device = gpu.device();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rays"),
            layout: &self.tools.scene_layout,
            entries: &[
                entry(0, scene.tlas.as_binding()),
                entry(1, self.frame.as_entire_binding()),
                entry(2, scene.corners.as_entire_binding()),
                entry(3, scene.indices.as_entire_binding()),
                entry(4, scene.triangles.as_entire_binding()),
                entry(5, self.materials.as_entire_binding()),
                entry(6, wgpu::BindingResource::TextureViewArray(&views)),
                entry(7, wgpu::BindingResource::Sampler(&self.sampler)),
                entry(8, sums.as_entire_binding()),
                entry(9, nearness.as_entire_binding()),
            ],
        });
        let tile = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tile"),
            layout: &self.tools.tile_layout,
            entries: &[entry(
                0,
                wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &tiles,
                    offset: 0,
                    size: wgpu::BufferSize::new(16),
                }),
            )],
        });

        self.targets = Some(Targets {
            res,
            sums,
            nearness,
            scene: group,
            tile,
            _tiles: tiles,
        });
        Ok(())
    }

    fn frame_bytes(&self, camera: &Camera) -> Vec<u8> {
        let sun = self.light.sun.normalize_or(DVec3::Z);
        let middle = camera.center - self.origin;
        let reach = (middle.length() + self.radius) as f32;
        let pixel = (2.0 * camera.size / f64::from(camera.res)) as f32;
        let corner = middle + (camera.up - camera.right) * camera.size;
        let lift = (self.radius * 2e-5).max(1e-6) as f32;
        let shadows = if self.light.shadows { 1.0 } else { 0.0 };
        let ambient = self.light.ambient;
        let [r, g, b] = self.background.map(byte_to_linear);
        let fours: [(Vec3, f32); 10] = [
            (corner.as_vec3(), pixel),
            (camera.right.as_vec3(), reach),
            (camera.up.as_vec3(), lift),
            (camera.to.as_vec3(), SUN),
            (sun.as_vec3(), shadows),
            (Vec3::splat(2.0 * self.light.strength), 0.0),
            (Vec3::new(1.3, 1.4, 1.55) * ambient, 0.0),
            (Vec3::new(0.65, 0.6, 0.55) * ambient, 0.0),
            (Vec3::new(r, g, b), 0.0),
            (middle.as_vec3(), 0.0),
        ];
        let opaque = self.scene.as_ref().map_or(0, |scene| scene.opaque);
        let counts = [camera.res, opaque, SAMPLES, BOUNCES];

        let mut bytes = Vec::with_capacity(176);
        for (xyz, w) in fours {
            bytes.extend_from_slice(bytemuck::cast_slice(&[xyz.x, xyz.y, xyz.z, w]));
        }

        bytes.extend_from_slice(bytemuck::cast_slice(&counts));
        bytes
    }

    // endregion: Drawing
}

// --------------------------------------------------------------------------------
/// The picture from the sums of light, on all cores, as a large one has
/// millions of pixels.
// --------------------------------------------------------------------------------
fn picture_of(sums: &[u8]) -> Vec<u8> {
    let sums = sums.as_chunks::<16>().0;
    let mut rgba = vec![255; sums.len() * 4];
    let cores = thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let share = sums.len().div_ceil(cores).max(1);

    thread::scope(|scope| {
        for (sums, pixels) in sums.chunks(share).zip(rgba.chunks_mut(share * 4)) {
            scope.spawn(move || {
                for (&sum, pixel) in sums.iter().zip(pixels.as_chunks_mut::<4>().0) {
                    let [r, g, b, samples] = bytemuck::cast::<[u8; 16], [f32; 4]>(sum);
                    let byte = |v: f32| linear_to_byte(v / samples.max(1.0));
                    *pixel = [byte(r), byte(g), byte(b), 255];
                }
            });
        }
    });
    rgba
}

// ------------------------------------------------------------
/// The materials as the shader reads them.
// ------------------------------------------------------------
fn material_bytes(surfaces: &[Surface], pictures: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(surfaces.len() * 80);

    for surface in surfaces {
        let mut values = raster::material_values(surface);
        values[13] = if surface.material.double_sided {
            1.0
        } else {
            0.0
        };
        let maps: [u32; 4] = std::array::from_fn(|slot| {
            surface
                .textures
                .get(slot)
                .map_or(0, |at| at.unwrap_or(pictures + slot) as u32)
        });
        bytes.extend_from_slice(bytemuck::cast_slice(&values));
        bytes.extend_from_slice(bytemuck::cast_slice(&maps));
    }

    bytes
}

// ----------------------------------------------------------------------
/// Builds what the rays search, or None where there is no triangle.
// ----------------------------------------------------------------------
fn scene(
    gpu: &Gpu,
    shape: &Shape,
    surfaces: &[Surface],
    origin: DVec3,
) -> Result<Option<Scene>, Error> {
    if shape.triangles.is_empty() {
        return Ok(None);
    }

    let mut corners = Vec::with_capacity(shape.corners.len() * CORNER as usize / 4);
    for (at, &point) in shape.corners.iter().enumerate() {
        let place = (shape.points[point as usize] - origin).as_vec3();
        let [u, v] = shape.uvs[at];
        corners.extend_from_slice(&[place.x, place.y, place.z, u]);
        corners.extend_from_slice(&shape.normals[at].to_array());
        corners.push(v);
        corners.extend_from_slice(&shape.tangents[at]);
    }

    let material = |face: u32| &surfaces[shape.materials[face as usize]].material;
    let whole = |face: u32| material(face).blend == Blend::Opaque;
    let mut ordered: Vec<([u32; 3], u32)> = shape
        .triangles
        .iter()
        .copied()
        .zip(shape.triangle_faces.iter().copied())
        .collect();
    ordered.sort_by_key(|&(_, face)| !whole(face));
    let opaque = ordered.partition_point(|&(_, face)| whole(face)) as u32;

    let mut indices = Vec::with_capacity(ordered.len() * 3);
    let mut triangles = Vec::with_capacity(ordered.len() * 2);
    for &(corner, face) in &ordered {
        indices.extend_from_slice(&corner);
        let places = corner.map(|c| shape.points[shape.corners[c as usize] as usize]);
        let [a, b, c] = corner.map(|c| Vec3::from((shape.uvs[c as usize].into(), 0.0)));
        let area = (places[1] - places[0])
            .cross(places[2] - places[0])
            .length();
        let pictured = f64::from((b - a).cross(c - a).length());
        let per_metre = if area > 0.0 {
            (pictured / area).sqrt() as f32
        } else {
            0.0
        };
        triangles.push(shape.materials[face as usize] as u32);
        triangles.push(per_metre.to_bits());
    }

    let searched = BufferUsages::STORAGE | BufferUsages::BLAS_INPUT;
    let corner_buffer = gpu.upload("corners", bytemuck::cast_slice(&corners), searched)?;
    let index_buffer = gpu.upload("indices", bytemuck::cast_slice(&indices), searched)?;
    let triangle_buffer = gpu.upload(
        "triangles",
        bytemuck::cast_slice(&triangles),
        BufferUsages::STORAGE,
    )?;

    // The whole ones, then the others, which the shader is asked about one by one.
    let total = ordered.len() as u32;
    let geometries: Vec<(u32, wgpu::BlasTriangleGeometrySizeDescriptor)> = [
        (0, opaque, wgpu::AccelerationStructureGeometryFlags::OPAQUE),
        (
            opaque,
            total - opaque,
            wgpu::AccelerationStructureGeometryFlags::NO_DUPLICATE_ANY_HIT_INVOCATION,
        ),
    ]
    .into_iter()
    .filter(|&(_, count, _)| count > 0)
    .map(|(first, count, flags)| {
        let size = wgpu::BlasTriangleGeometrySizeDescriptor {
            vertex_format: wgpu::VertexFormat::Float32x3,
            vertex_count: shape.corners.len() as u32,
            index_format: Some(wgpu::IndexFormat::Uint32),
            index_count: Some(count * 3),
            flags,
        };
        (first * 3, size)
    })
    .collect();

    let device = gpu.device();
    let blas = device.create_blas(
        &wgpu::CreateBlasDescriptor {
            label: Some("shape"),
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        },
        wgpu::BlasGeometrySizeDescriptors::Triangles {
            descriptors: geometries.iter().map(|(_, size)| size.clone()).collect(),
        },
    );
    let mut tlas = device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("scene"),
        max_instances: 1,
        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    });
    // Where it is: the places are in the structure already.
    let still = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    tlas[0] = Some(wgpu::TlasInstance::new(
        &blas,
        still,
        0,
        0xff,
        0,
        wgpu::AccelerationStructureInstanceFlags::empty(),
    ));

    let entry = wgpu::BlasBuildEntry {
        blas: &blas,
        geometry: wgpu::BlasGeometries::TriangleGeometries(
            geometries
                .iter()
                .map(|(first, size)| wgpu::BlasTriangleGeometry {
                    size,
                    vertex_buffer: &corner_buffer,
                    first_vertex: 0,
                    vertex_stride: CORNER,
                    index_buffer: Some(&index_buffer),
                    first_index: Some(*first),
                    transform_buffer: None,
                    transform_buffer_offset: None,
                })
                .collect(),
        ),
    };
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.build_acceleration_structures([&entry], [&tlas]);
    gpu.submit(encoder.finish())?;

    Ok(Some(Scene {
        tlas,
        _blas: blas,
        corners: corner_buffer,
        indices: index_buffer,
        triangles: triangle_buffer,
        opaque,
    }))
}
