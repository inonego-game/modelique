/* BLOCK_HEADER_BEGIN =======================================================================
File    : device.rs
Updated : 2026-12-30

# Description
The device on this computer: opening it, each API forced, a lost device, errors by piece of work,
the memory limit, shader errors, textures and long work.

# Notes and constraints
Needs a graphics card with every API of the system and fails without; see `skip`. They share the device of the process
and so take turns.
========================================================================= BLOCK_HEADER_END */

mod skip;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use modelique_gpu::wgpu::{
    BufferUsages, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages,
};
use modelique_gpu::{Api, DEFAULT_MEMORY_LIMIT, Error, Gpu, Purpose, Wanted, held, open};

static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn card(wanted: Wanted) -> Option<Arc<Gpu>> {
    match open(Purpose::Computing, wanted) {
        Ok(gpu) => Some(gpu),
        Err(error @ (Error::NoGraphicsCard | Error::NoApi(_))) => {
            skip::missing(&error);
            None
        }
        Err(error) => panic!("{error}"),
    }
}

const DOUBLE: &str = "
struct Span { first: u32, count: u32 }
@group(0) @binding(0) var<storage, read> span: Span;
@group(0) @binding(1) var<storage, read_write> held: array<u32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) at: vec3<u32>) {
    if at.x < span.count {
        held[span.first + at.x] = (span.first + at.x) * 2u + 1u;
    }
}";

// --------------------------------------------------------------------------------
/// Writes `2 i + 1` into `count` numbers in pieces, and reads them back.
///
/// Also says how many pieces there were.
// --------------------------------------------------------------------------------
fn compute(gpu: &Gpu, count: u32) -> Result<(Vec<u32>, u32), Error> {
    let pipeline = gpu.compute("double", DOUBLE, "main")?;
    gpu.run("double", || {
        let span = gpu.buffer("span", 8, BufferUsages::STORAGE | BufferUsages::COPY_DST)?;
        let held = gpu.buffer(
            "held",
            u64::from(count) * 4,
            BufferUsages::STORAGE | BufferUsages::COPY_SRC,
        )?;
        let group = gpu.bind_group(&pipeline, &[&span, &held])?;
        let mut pieces = 0;
        // Each number is called dear, so that the work comes in several pieces.
        gpu.in_pieces(count, 256, |range, encoder| {
            pieces += 1;
            gpu.queue().write_buffer(
                &span,
                0,
                bytemuck::cast_slice(&[range.start, range.len() as u32]),
            );
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((range.len() as u32).div_ceil(64), 1, 1);
        })?;
        let numbers = bytemuck::pod_collect_to_vec(&gpu.read(&held)?);
        Ok((numbers, pieces))
    })
}

fn expected(count: u32) -> Vec<u32> {
    (0..count).map(|i| i * 2 + 1).collect()
}

#[test]
fn opens_without_asking_for_ray_tracing() {
    let _turn = turn();
    let Some(gpu) = card(Wanted {
        ray_tracing: false,
        ..Default::default()
    }) else {
        return;
    };
    assert!(!gpu.info().ray_tracing);
    assert_eq!(compute(&gpu, 1000).expect("work").0, expected(1000));

    let Some(traced) = card(Wanted::default()) else {
        return;
    };
    eprintln!(
        "{} ({}), ray tracing: {}",
        traced.info().name,
        traced.info().api,
        traced.info().ray_tracing
    );
}

#[test]
fn the_same_device_is_given_again() {
    let _turn = turn();
    let Some(first) = card(Wanted::default()) else {
        return;
    };
    let second = card(Wanted::default()).expect("still there");
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn the_held_device_is_told_until_it_is_lost() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };
    assert!(Arc::ptr_eq(&held().expect("open"), &gpu));
    gpu.lose();
    assert!(held().is_none());
}

#[test]
fn each_forced_api_computes_the_same() {
    let _turn = turn();
    for &api in skip::APIS {
        let Some(gpu) = card(Wanted {
            api: Some(api),
            ..Default::default()
        }) else {
            continue;
        };
        assert_eq!(gpu.info().api, api);
        let (numbers, pieces) = compute(&gpu, 1 << 20).expect("work");
        assert_eq!(numbers, expected(1 << 20));
        assert!(pieces > 1, "the work was not split");
        let traced = gpu.info().ray_tracing;
        eprintln!(
            "{api}: {} computed 1048576 numbers in {pieces} pieces, ray tracing: {traced}",
            gpu.info().name
        );
    }
}

#[test]
fn a_lost_device_is_opened_again() {
    let _turn = turn();
    for &api in skip::APIS {
        let wanted = Wanted {
            api: Some(api),
            ..Default::default()
        };
        let Some(gpu) = card(wanted) else {
            continue;
        };
        gpu.lose();
        assert!(gpu.is_lost());
        assert!(matches!(compute(&gpu, 100), Err(Error::Lost(_))));

        let next = card(wanted).expect("opens again");
        assert!(!Arc::ptr_eq(&gpu, &next));
        assert_eq!(compute(&next, 100).expect("work").0, expected(100));
        eprintln!("{api}: lost and opened again");
    }
}

#[test]
fn a_device_lost_during_work_fails_that_work() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };
    let during: Result<(), Error> = gpu.run("lost midway", || {
        gpu.lose();
        let held = gpu.buffer("held", 64, BufferUsages::STORAGE | BufferUsages::COPY_SRC)?;
        gpu.read(&held)?;
        Ok(())
    });
    assert!(matches!(during, Err(Error::Lost(_))), "{during:?}");

    let next = card(Wanted::default()).expect("opens again");
    assert_eq!(compute(&next, 100).expect("work").0, expected(100));
}

#[test]
fn refused_work_fails_alone() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };
    let refused: Result<(), Error> = gpu.run("copy too far", || {
        let small = gpu.buffer("small", 16, BufferUsages::COPY_SRC | BufferUsages::COPY_DST)?;
        let mut encoder = gpu.device().create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&small, 0, &small, 0, 64);
        gpu.submit(encoder.finish())
    });
    match refused {
        Err(Error::Work { name, .. }) => {
            assert!(name == "copy too far" || name == "submit", "{name}")
        }
        other => panic!("expected the work to be refused, got {other:?}"),
    }

    assert_eq!(compute(&gpu, 100).expect("work after").0, expected(100));
}

#[test]
fn work_of_another_thread_is_not_touched() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };

    std::thread::scope(|threads| {
        threads.spawn(|| {
            for _ in 0..50 {
                let refused: Result<(), Error> = gpu.run("no usage", || {
                    gpu.buffer("no usage", 16, BufferUsages::empty())?;
                    Ok(())
                });
                assert!(matches!(refused, Err(Error::Work { .. })), "{refused:?}");
            }
        });
        threads.spawn(|| {
            for _ in 0..50 {
                assert_eq!(
                    compute(&gpu, 100).expect("work beside failing work").0,
                    expected(100)
                );
            }
        });
    });
}

#[test]
fn the_memory_limit_is_counted() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };
    let before = gpu.memory();
    gpu.set_memory_limit(before.used + 1024);

    let held = gpu
        .buffer("held", 1000, BufferUsages::STORAGE)
        .expect("fits");
    assert_eq!(gpu.memory().used, before.used + 1000);
    assert!(matches!(
        gpu.buffer("more", 100, BufferUsages::STORAGE),
        Err(Error::Memory { .. })
    ));
    drop(held);
    assert_eq!(gpu.memory().used, before.used);

    gpu.set_memory_limit(before.limit);
    assert!(matches!(
        gpu.buffer("huge", u64::MAX, BufferUsages::STORAGE),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn each_command_has_its_own_limit() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };
    let before = gpu.memory();
    let (first, second) = (gpu.for_command(1024), gpu.for_command(1024));
    assert_eq!(first.memory().limit, 1024);
    assert_eq!(gpu.for_command(0).memory().limit, DEFAULT_MEMORY_LIMIT);
    assert!(first.same_device(&gpu));

    // What one holds leaves the other all of its own, and the device counts both.
    let held = first
        .buffer("held", 1000, BufferUsages::STORAGE)
        .expect("fits");
    let other = second
        .buffer("other", 1000, BufferUsages::STORAGE)
        .expect("fits");
    assert_eq!((first.memory().used, second.memory().used), (1000, 1000));
    assert_eq!(gpu.memory().used, before.used + 2000);
    assert_eq!(gpu.memory().limit, before.limit);
    assert!(matches!(
        first.buffer("more", 100, BufferUsages::STORAGE),
        Err(Error::Memory { .. })
    ));

    drop((held, other));
    assert_eq!((first.memory().used, gpu.memory().used), (0, before.used));
}

#[test]
fn a_reused_texture_counts_for_who_reuses_it() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };
    let before = gpu.memory().used;
    let (maker, user) = (gpu.for_command(0), gpu.for_command(0));
    let texture = Arc::new(
        maker
            .texture(&TextureDescriptor {
                label: Some("shared"),
                size: modelique_gpu::wgpu::Extent3d {
                    width: 16,
                    height: 16,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsages::COPY_DST,
                view_formats: &[],
            })
            .expect("made"),
    );

    let again = user.reuse(&texture).expect("fits");
    assert_eq!(user.memory().used, 1024);
    assert_eq!(gpu.memory().used, before + 1024);

    // The card holds it as long as either use lasts.
    drop(texture);
    assert_eq!(gpu.memory().used, before + 1024);
    drop(again);
    assert_eq!((user.memory().used, gpu.memory().used), (0, before));

    let texture = Arc::new(
        maker
            .texture(&TextureDescriptor {
                label: Some("too much"),
                size: modelique_gpu::wgpu::Extent3d {
                    width: 16,
                    height: 16,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsages::COPY_DST,
                view_formats: &[],
            })
            .expect("made"),
    );
    assert!(matches!(
        gpu.for_command(100).reuse(&texture),
        Err(Error::Memory { .. })
    ));
}

#[test]
fn a_wrong_shader_is_told_with_its_line() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };
    let source = "@compute @workgroup_size(1)\nfn main() {\n    let a: u32 = 1.5;\n}\n";
    match gpu.shader("wrong", source) {
        Err(error @ Error::Shader { line, .. }) => {
            assert_eq!(line, 3, "{error}");
            eprintln!("{error}");
        }
        other => panic!("expected a shader error, got {:?}", other.map(|_| ())),
    }

    // One that reads well and is refused by the check afterwards: uniform arrays need 16 bytes a step.
    let source = "@group(0) @binding(0) var<uniform> steps: array<f32, 4>;\n\n@compute @workgroup_size(1)\n\
                  fn main() {\n    let a = steps[0];\n}\n";
    match gpu.shader("unchecked", source) {
        Err(error @ Error::Shader { line, .. }) => {
            assert_eq!(line, 1, "{error}");
            eprintln!("{error}");
        }
        other => panic!("expected a shader error, got {:?}", other.map(|_| ())),
    }
}

#[test]
fn a_texture_comes_back_as_it_went() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };
    // 70 texels of four bytes are not a multiple of the 256 that a copy wants.
    let (width, height) = (70, 9);
    let bytes: Vec<u8> = (0..width * height * 4).map(|i| (i % 251) as u8).collect();
    let back = gpu.run("texture", || {
        let texture = gpu.texture(&TextureDescriptor {
            label: Some("round trip"),
            size: modelique_gpu::wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
            view_formats: &[],
        })?;
        gpu.write_texture(&texture, &bytes)?;
        gpu.read_texture(&texture)
    });
    assert_eq!(back.expect("texture work"), bytes);
}

#[test]
fn a_refused_call_outside_run_fails_without_a_panic() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };

    // The calls of the layer say so themselves.
    let refused = gpu
        .buffer("no usage", 16, BufferUsages::empty())
        .map(|_| ());
    assert!(matches!(refused, Err(Error::Work { .. })), "{refused:?}");
    let refused = gpu.upload(
        "no upload",
        &[0; 8],
        BufferUsages::MAP_READ | BufferUsages::STORAGE,
    );
    assert!(matches!(refused, Err(Error::Work { .. })));

    let texture = gpu
        .texture(&TextureDescriptor {
            label: Some("small"),
            size: modelique_gpu::wgpu::Extent3d {
                width: 8,
                height: 8,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::COPY_DST,
            view_formats: &[],
        })
        .expect("a texture");
    let refused = gpu.write_texture(&texture, &[0; 8]);
    assert!(matches!(refused, Err(Error::Work { .. })), "{refused:?}");

    let pipeline = gpu
        .compute("double", DOUBLE, "main")
        .expect("the shader is right");
    let refused = gpu.bind_group(&pipeline, &[]).map(|_| ());
    assert!(matches!(refused, Err(Error::Work { .. })), "{refused:?}");

    // A call on the device itself, past the layer, fails the next piece of work instead.
    let _refused = gpu
        .device()
        .create_buffer(&modelique_gpu::wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: BufferUsages::empty(),
            mapped_at_creation: false,
        });
    let next: Result<(), Error> = gpu.run("next", || Ok(()));
    assert!(
        matches!(&next, Err(Error::Work { name, .. }) if name == "a call outside run"),
        "{next:?}"
    );
    assert_eq!(compute(&gpu, 100).expect("work after").0, expected(100));
}

// --------------------------------------------------------------------------------
/// A compute pass without its bind group, which the device refuses to take.
// --------------------------------------------------------------------------------
fn refused_commands(gpu: &Gpu) -> modelique_gpu::wgpu::CommandBuffer {
    let pipeline = gpu
        .compute("double", DOUBLE, "main")
        .expect("the shader is right");
    let mut encoder = gpu.device().create_command_encoder(&Default::default());
    let mut pass = encoder.begin_compute_pass(&Default::default());
    pass.set_pipeline(&pipeline);
    pass.dispatch_workgroups(1, 1, 1);
    drop(pass);
    encoder.finish()
}

#[test]
fn a_refused_submission_is_told_by_itself_and_only_once() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };

    let refused = gpu.submit(refused_commands(&gpu));
    assert!(
        matches!(&refused, Err(Error::Work { message, .. }) if message.contains("BindGroup")),
        "{refused:?}"
    );
    let next: Result<(), Error> = gpu.run("next", || Ok(()));
    assert_eq!(next, Ok(()));
}

#[test]
fn what_nobody_collected_does_not_fail_a_later_use() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };

    // Refused past the layer, and the one who asked returns without running anything.
    let _refused = gpu
        .device()
        .create_buffer(&modelique_gpu::wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: BufferUsages::empty(),
            mapped_at_creation: false,
        });

    let later = card(Wanted::default()).expect("the same device");
    let next: Result<(), Error> = later.run("next", || Ok(()));
    assert_eq!(next, Ok(()));
}

#[test]
fn dear_rows_still_come_in_whole_groups() {
    let _turn = turn();
    let Some(gpu) = card(Wanted::default()) else {
        return;
    };
    // The rows of a 4096 wide RGBA blur of sigma 64, which the first budget would cut in twos.
    let mut pieces = Vec::new();
    gpu.run("dear rows", || {
        gpu.in_pieces(4096, 4096 * 385 * 4, |rows, _| pieces.push(rows.len()))
    })
    .expect("work");

    assert!(pieces.len() <= 4096 / 8, "{} pieces", pieces.len());
    assert!(pieces[..pieces.len() - 1].iter().all(|rows| rows % 8 == 0));
    assert_eq!(pieces.iter().sum::<usize>(), 4096);
}
