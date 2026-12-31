/* BLOCK_HEADER_BEGIN =======================================================================
File    : card.rs
Updated : 2026-12-31

# Description
The graphics card: the whole way to the aim, round by round. The aim, the limits and what counts
are the same as in `aim.rs`, which also looks at where the points came to before that counts.

# Notes and constraints
Used through Vulkan only, and only where one stage takes 26 storage buffers. Whatever keeps the card
from going on is a reason in words; the processor then finishes. The device and the kernels are held
by `modelique-gpu`; nothing is held here. `card.wgsl` shares the numbers that `program` puts in
front of it.
========================================================================= BLOCK_HEADER_END */

use std::sync::Arc;

use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
use modelique_gpu::wgpu::{self, BufferUsages};
use modelique_gpu::{Api, Batch, Buffer, Error, Gpu, Kernels, Purpose, Slot, Wanted, open};
use modelique_mesh::vec3::V3;

use self::Times::{Of, Pairs};
use crate::aim::PARTS;
use crate::limits::{FOLDED, GAP, PUSH, WIDE};

// No point, no line.
pub(crate) const NONE: u32 = u32::MAX;
// How many steps a round takes, and how many more each time what met joins the limits.
const STEPS: usize = 60;
const AGAIN: [usize; 2] = [30, 30];
// After so many steps what the limits push with is looked at anew.
const FORCES: usize = 10;
// How often what is still wrong goes back at most: half of its way at first, then all of it.
const BACK: usize = 14;
// How many steps the card gets at once. In between it can draw the screen.
const AT_ONCE: usize = 15;
// Which part of the way to where it belongs a point goes in a step.
const PART: f32 = 0.3;
// How much more than the hold on a point a limit counts that is missed: one of a face, and one
// between two parts.
const STIFF: f32 = 5.0;
const STIFF_NEAR: f32 = 20.0;
// How far apart two parts may be to join the limits, as part of how far their points may go.
const FAR: f32 = 0.6;
// How many pairs of parts near each other there is room for at first.
const ROOM: usize = 400_000;
// Bytes: how far the numbers of a step are from those of the next one.
const GIVEN: usize = 256;
// What is known by name, how many lie in one box, and how many are summed at once.
const KNOWN: usize = 262_144;
const BOXED: usize = 32;
const SUMMED: usize = 256;
// How many storage buffers the kernels bind at once.
const BUFFERS: u32 = 26;

// What the work is called in errors.
const WORK: &str = "mesh solve";

// ============================================================
/// Whether a graphics card finds the way, and which.
// ============================================================
pub enum Card {
    /// It was not asked for.
    Left,
    /// It was asked for, and there is none that can be used, for this reason.
    Missing(String),
    /// This one does.
    Ready(Box<Gpu>),
}

impl Card {
    // --------------------------------------------------------------------------------
    /// The graphics card of the computer, where there is one that the solver can
    /// use. `memory_mb` is the most it may hold for this command, 0 for the
    /// default.
    // --------------------------------------------------------------------------------
    pub fn open(memory_mb: u64) -> Card {
        let gpu = match open(Purpose::Computing, Wanted::default()) {
            Ok(gpu) => gpu,
            Err(why) => return Card::Missing(why.to_string()),
        };
        let info = gpu.info();
        if info.api != Api::Vulkan {
            return Card::Missing(format!(
                "it is used through Vulkan only, and {} is driven through {}",
                info.name, info.api
            ));
        }
        let buffers = gpu.device().limits().max_storage_buffers_per_shader_stage;
        if buffers < BUFFERS {
            return Card::Missing(format!(
                "{} binds {buffers} storage buffers at once, and {BUFFERS} are needed",
                info.name
            ));
        }
        Card::Ready(Box::new(gpu.for_command(memory_mb.saturating_mul(1 << 20))))
    }
}

// The numbers of one step.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct Given {
    on: f32,
    part: f32,
    hold: f32,
    stiff: f32,
    stiff_near: f32,
    gap: f32,
    far: f32,
    // How many times edges may run through faces of their own piece.
    most: u32,
    points: u32,
    rows: u32,
    faces: u32,
    among: u32,
    met_faces: u32,
    edges: u32,
    met_edges: u32,
    room: u32,
    turned: u32,
}

// How the place of a point follows from its row.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Seat {
    pub(crate) row: i32,
    pub(crate) reach: f32,
    pub(crate) turn: [f32; 3],
    pub(crate) own: u32,
    pub(crate) others: u32,
    pub(crate) piece: u32,
}

// The corners of a face, and what its limits go by.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Face {
    pub(crate) points: [u32; 4],
    pub(crate) arc: [f32; 4],
    pub(crate) cell: [f32; 4],
    pub(crate) fold: [f32; 4],
}

// A face with those beside it.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Among {
    pub(crate) face: u32,
    pub(crate) count: u32,
    pub(crate) cell: f32,
    pub(crate) allowed: f32,
    pub(crate) beside: [u32; 4],
    pub(crate) held: u32,
    pub(crate) free: [u32; 3],
}

// One row of the system.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Row {
    pub(crate) point: u32,
    pub(crate) twin: u32,
    pub(crate) blocks: [u32; 2],
    pub(crate) uses: [u32; 2],
    pub(crate) line: [u32; 2],
    pub(crate) right: [f32; 4],
    pub(crate) shut: [f32; 4],
}

// The aim and its limits, written out for the card. The rows start from no way at all.
#[derive(Default)]
pub(crate) struct Problem {
    pub(crate) hold: f32,
    // Each point, with its cell.
    pub(crate) from: Vec<[f32; 4]>,
    pub(crate) seat: Vec<Seat>,
    pub(crate) face: Vec<Face>,
    pub(crate) among: Vec<Among>,
    pub(crate) row: Vec<Row>,
    pub(crate) blocks: Vec<[f32; 4]>,
    pub(crate) uses: Vec<u32>,
    // Where in `uses` it begins what turns each face.
    pub(crate) turned: usize,
    pub(crate) line: Vec<[f32; 4]>,
    // All that can meet: faces, then the two points of each edge, the diagonals of quads last.
    pub(crate) can_meet: Vec<u32>,
    pub(crate) met_faces: usize,
    pub(crate) edges: usize,
}

const NAMES: [&str; 37] = [
    "begin",
    "place",
    "remember",
    "areas",
    "quads",
    "quads_dual",
    "turns",
    "turns_dual",
    "turn_faces",
    "pairs",
    "pairs_dual",
    "step",
    "finish",
    "clear",
    "boxes",
    "near_faces",
    "near_edges",
    "pair_groups",
    "sum_some",
    "sum_all",
    "firsts",
    "fill",
    "ordered",
    "forget",
    "know",
    "right",
    "calm",
    "through",
    "judge",
    "look",
    "over",
    "halve",
    "stay",
    "stay_all",
    "allow",
    "settle",
    "firmer",
];

// The program for the card, with the numbers that it shares with this one.
fn program() -> String {
    let (wide, folded) = (WIDE.to_radians(), FOLDED.to_radians());
    format!(
        "const NONE = {NONE}u; const KNOWN = {KNOWN}u; const BOXED = {BOXED}u; const SUMMED = {SUMMED}u;\n\
         const WIDE = {wide:?}; const FOLDED = {folded:?}; const PUSH = {PUSH:?};\n{}",
        include_str!("card.wgsl")
    )
}

// Binding 0 takes the numbers of a step, 1 to 9 are only read, the rest are written too.
fn slots() -> Vec<Slot> {
    let slot = |binding: u32| match binding {
        0 => Slot::Uniform { size: GIVEN as u64 },
        1..10 => Slot::Read,
        _ => Slot::Write,
    };
    (0..=BUFFERS).map(slot).collect()
}

// Why the card did not go on, in words that do not ask for the command to be run again.
fn why(error: Error) -> String {
    match error {
        Error::Lost(why) => format!("the graphics device is gone: {why}"),
        other => other.to_string(),
    }
}

// Where the points came to in a round.
pub(crate) struct Round {
    // The way of each row.
    pub(crate) ways: Vec<V3>,
    // Which points stay where they are, as something would break otherwise.
    pub(crate) stuck: Vec<bool>,
}

// The way of the points to the aim on the card.
pub(crate) struct Way<'a> {
    gpu: &'a Gpu,
    kernels: Arc<Kernels>,
    problem: Problem,
    // None only while it is replaced, and after that failed.
    memory: Option<Memory>,
    // The ways of the rows so far.
    ways: Vec<[f32; 4]>,
}

// What the card holds of a problem, with room for so many pairs.
struct Memory {
    room: usize,
    // In the order in which the programs have them.
    buffers: Vec<Buffer>,
    group: wgpu::BindGroup,
    // How many groups go through all pairs.
    groups: Buffer,
    // What is read after a round: the ways, which points stay, and how many pairs there are.
    back: Buffer,
}

// Where in `Memory::buffers` some of them are.
const GIVEN_AT: usize = 0;
const WAYS_AT: usize = 10;
const COUNT_AT: usize = 18;
const WRONG_AT: usize = 23;

// How many times a program runs: for so many things, so many at once, or for all pairs that were
// found.
enum Times {
    Of(usize, usize),
    Pairs,
}
// What is written down for the card to do next: programs, with the step whose numbers they take.
struct Todo<'a> {
    kernels: &'a Kernels,
    memory: &'a Memory,
    batch: Batch<'a>,
    programs: Vec<(usize, &'static str, Times)>,
}

impl Todo<'_> {
    // Do these one after another, with the numbers of a step.
    fn go<const N: usize>(&mut self, step: usize, programs: [(&'static str, Times); N]) {
        self.programs
            .extend(programs.map(|(name, times)| (step, name, times)));
    }

    // Give the card what is written down so far, and then these to copy: from where in which
    // buffer, where to in another, and how many bytes. It can do something else before what comes
    // next.
    fn submit(
        &mut self,
        copies: &[(&wgpu::Buffer, usize, &wgpu::Buffer, usize, usize)],
    ) -> Result<(), String> {
        let Todo {
            kernels,
            memory,
            batch,
            programs,
        } = self;
        let sent = batch.send(|list| {
            let mut pass = list.begin_compute_pass(&Default::default());
            for (step, name, times) in programs.drain(..) {
                pass.set_bind_group(0, &memory.group, &[(step * GIVEN) as u32]);
                pass.set_pipeline(kernels.pipeline(name));
                match times {
                    Of(count, at_once) => {
                        pass.dispatch_workgroups(count.div_ceil(at_once) as u32, 1, 1)
                    }
                    Pairs => pass.dispatch_workgroups_indirect(&memory.groups, 0),
                }
            }
            drop(pass);
            for &(from, at, to, there, size) in copies {
                list.copy_buffer_to_buffer(from, at as u64, to, there as u64, Some(size as u64));
            }
        });
        sent.map_err(why)
    }
}

impl<'a> Way<'a> {
    // From where the aim starts, or why the card cannot: it has no room for all of it, or did not
    // take the program.
    pub(crate) fn new(gpu: &'a Gpu, problem: Problem) -> Result<Way<'a>, String> {
        let kernels = gpu
            .kernels(WORK, &program(), &slots(), &NAMES)
            .map_err(why)?;
        let ways = vec![[0.0; 4]; problem.row.len()];
        let memory = Memory::new(gpu, &kernels, &problem, &ways, ROOM)?;
        Ok(Way {
            gpu,
            kernels,
            memory: Some(memory),
            problem,
            ways,
        })
    }

    // What the card is called.
    pub(crate) fn name(&self) -> String {
        self.gpu.info().name.clone()
    }

    // One round, or why the card did not go on. `own` is how many times edges run through faces of
    // their own piece now.
    pub(crate) fn round(&mut self, own: usize) -> Result<Round, String> {
        loop {
            let memory = self.memory.as_ref().ok_or("it holds nothing any more")?;
            let given = self.problem.given(memory.room, own);
            self.write(&memory.buffers[GIVEN_AT], &given)?;
            match self.rounded()? {
                Ok(round) => return Ok(round),
                // As much room as is needed now, and some more, as it can get more on the way.
                Err(pairs) => {
                    // What is held goes first, so that both do not count against the limit.
                    self.memory = None;
                    let room = pairs + pairs / 4;
                    self.memory = Some(Memory::new(
                        self.gpu,
                        &self.kernels,
                        &self.problem,
                        &self.ways,
                        room,
                    )?);
                }
            }
        }
    }

    // Go on from these ways of the rows, where that is not where the last round came to.
    pub(crate) fn go_from(&mut self, ways: &[V3]) -> Result<(), String> {
        let ways: Vec<[f32; 4]> = ways
            .iter()
            .map(|&[x, y, z]| [x as f32, y as f32, z as f32, 0.0])
            .collect();
        if ways != self.ways {
            let memory = self.memory.as_ref().ok_or("it holds nothing any more")?;
            self.write(&memory.buffers[WAYS_AT], cast_slice(&ways))?;
            self.ways = ways;
        }
        Ok(())
    }

    fn write(&self, buffer: &wgpu::Buffer, bytes: &[u8]) -> Result<(), String> {
        let written = self.gpu.run(WORK, || {
            self.gpu.queue().write_buffer(buffer, 0, bytes);
            Ok::<_, Error>(())
        });
        written.map_err(why)
    }

    // One round, or how many pairs there are where that is more than there is room for.
    fn rounded(&mut self) -> Result<Result<Round, usize>, String> {
        let Way {
            gpu,
            kernels,
            problem,
            memory,
            ..
        } = &*self;
        let memory = memory.as_ref().ok_or("it holds nothing any more")?;
        let (points, rows, faces) = (problem.from.len(), problem.row.len(), problem.face.len());
        let (amongs, edges, boxes) = (problem.among.len(), problem.edges, problem.boxes());
        let mut todo = Todo {
            kernels,
            memory,
            batch: gpu.batch(WORK),
            programs: Vec::new(),
        };
        let steps = |todo: &mut Todo, count: usize| -> Result<(), String> {
            for step in 0..count {
                let nth = step % FORCES;
                todo.go(nth, [("place", Of(points, 64)), ("areas", Of(faces, 64))]);
                if nth == 0 && step > 0 {
                    todo.go(
                        nth,
                        [
                            ("quads_dual", Of(faces, 64)),
                            ("turns_dual", Of(amongs, 64)),
                        ],
                    );
                    todo.go(nth, [("pairs_dual", Pairs)]);
                }
                todo.go(
                    nth,
                    [
                        ("quads", Of(faces, 64)),
                        ("turns", Of(amongs, 64)),
                        ("turn_faces", Of(faces, 64)),
                    ],
                );
                todo.go(
                    nth,
                    [
                        ("pairs", Pairs),
                        ("step", Of(rows, 64)),
                        ("finish", Of(rows, 64)),
                    ],
                );
                if (step + 1) % AT_ONCE == 0 {
                    todo.submit(&[])?;
                }
            }
            Ok(())
        };
        // What is near what.
        todo.go(
            0,
            [
                ("begin", Of(rows, 64)),
                ("place", Of(points, 64)),
                ("remember", Of(points, 64)),
            ],
        );
        todo.go(
            0,
            [
                ("look", Of(amongs, 64)),
                ("boxes", Of(boxes, 64)),
                ("clear", Of(points + 1, 64)),
            ],
        );
        todo.go(
            0,
            [
                ("near_faces", Of(points, 16)),
                ("near_edges", Of(edges, 16)),
                ("pair_groups", Of(1, 1)),
            ],
        );
        let count = &memory.buffers[COUNT_AT];
        todo.submit(&[(count, points * 4 + 4, &memory.groups, 0, 12)])?;
        let sums = points.div_ceil(SUMMED);
        todo.go(
            0,
            [
                ("sum_some", Of(sums, 16)),
                ("sum_all", Of(1, 1)),
                ("firsts", Of(sums, 16)),
            ],
        );
        todo.go(
            0,
            [
                ("right", Of(points + 2, 64)),
                ("fill", Pairs),
                ("ordered", Of(points, 16)),
            ],
        );
        steps(&mut todo, STEPS)?;
        todo.go(0, [("right", Of(points + 2, 64))]);
        // What met joins the limits, and all goes on from there.
        for more in AGAIN {
            todo.go(
                0,
                [
                    ("calm", Of(1, 1)),
                    ("settle", Of(rows, 64)),
                    ("place", Of(points, 64)),
                ],
            );
            todo.go(
                0,
                [
                    ("boxes", Of(boxes, 64)),
                    ("through", Of(edges, 16)),
                    ("firmer", Pairs),
                ],
            );
            steps(&mut todo, more)?;
            todo.go(0, [("right", Of(points + 2, 64))]);
        }
        todo.go(0, [("forget", Of(KNOWN, 64)), ("know", Pairs)]);
        // What is still wrong goes back, until nothing is.
        for back in 0..BACK {
            todo.go(
                0,
                [
                    ("calm", Of(1, 1)),
                    ("settle", Of(rows, 64)),
                    ("place", Of(points, 64)),
                ],
            );
            todo.go(
                0,
                [
                    ("boxes", Of(boxes, 64)),
                    ("through", Of(edges, 16)),
                    ("over", Of(amongs, 64)),
                ],
            );
            todo.go(0, [("judge", Of(1, 1))]);
            if back + 1 < BACK {
                let how = if back + 1 < PARTS { "halve" } else { "stay" };
                todo.go(0, [(how, Of(rows, 64))]);
            }
        }
        todo.go(0, [("stay_all", Of(rows, 64)), ("allow", Of(1, 1))]);
        let (rows, points) = (rows * 16, points * 4);
        todo.submit(&[
            (&memory.buffers[WAYS_AT], 0, &memory.back, 0, rows),
            (&memory.buffers[WRONG_AT], 0, &memory.back, rows, points),
            (count, points, &memory.back, rows + points, 4),
        ])?;

        let held = todo.batch.read(&memory.back).map_err(why)?;
        let numbers: &[[u8; 4]] = held[..rows + points + 4].as_chunks().0;
        let (ways, marks) = numbers.split_at(rows / 4);
        let pairs = u32::from_ne_bytes(marks[points / 4]) as usize;
        if pairs > memory.room {
            return Ok(Err(pairs));
        }
        self.ways = ways
            .as_chunks()
            .0
            .iter()
            .map(|way| way.map(f32::from_ne_bytes))
            .collect();
        let ways = self
            .ways
            .iter()
            .map(|way| [0, 1, 2].map(|k| way[k] as f64))
            .collect();
        let stuck = marks[..points / 4]
            .iter()
            .map(|&mark| u32::from_ne_bytes(mark) == 3)
            .collect();
        Ok(Ok(Round { ways, stuck }))
    }
}

impl Problem {
    // The numbers of each step until the limits are looked at anew.
    fn given(&self, room: usize, own: usize) -> Vec<u8> {
        let mut given = vec![0; GIVEN * FORCES];
        for (step, given) in given.chunks_mut(GIVEN).enumerate() {
            let numbers = Given {
                on: step as f32 / (step as f32 + 3.0),
                part: PART,
                hold: self.hold,
                stiff: STIFF,
                stiff_near: STIFF_NEAR,
                gap: GAP as f32,
                far: FAR,
                most: own as u32,
                points: self.from.len() as u32,
                rows: self.row.len() as u32,
                faces: self.face.len() as u32,
                among: self.among.len() as u32,
                met_faces: self.met_faces as u32,
                edges: self.edges as u32,
                met_edges: self.met_edges() as u32,
                room: room as u32,
                turned: self.turned as u32,
            };
            given[..size_of::<Given>()].copy_from_slice(bytes_of(&numbers));
        }
        given
    }

    fn met_edges(&self) -> usize {
        (self.can_meet.len() - self.met_faces) / 2
    }

    fn boxes(&self) -> usize {
        self.met_faces.div_ceil(BOXED) + self.met_edges().div_ceil(BOXED)
    }
}

impl Memory {
    // Why, where the card has no room for that much.
    fn new(
        gpu: &Gpu,
        kernels: &Kernels,
        problem: &Problem,
        ways: &[[f32; 4]],
        room: usize,
    ) -> Result<Memory, String> {
        let Problem {
            from,
            seat,
            face,
            among,
            row,
            blocks,
            uses,
            line,
            can_meet,
            edges,
            ..
        } = problem;
        let (points, rows, faces, amongs) = (from.len(), row.len(), face.len(), among.len());
        let limits = gpu.device().limits();
        let largest = (blocks.len() * 16)
            .max(faces * 192 + rows * 16)
            .max(room * 64);
        let widest = points
            .div_ceil(16)
            .max(edges.div_ceil(16))
            .max(room.div_ceil(64));
        if largest as u64 > limits.max_storage_buffer_binding_size
            || widest as u64 > u64::from(limits.max_compute_workgroups_per_dimension)
        {
            return Err(format!(
                "{points} points with {room} places near each other are more than it takes at once"
            ));
        }

        let buffer = |size: usize, usage: BufferUsages| {
            gpu.buffer(WORK, size.max(GIVEN) as u64, usage).map_err(why)
        };
        let filled = |bytes: &[u8], usage: BufferUsages| -> Result<Buffer, String> {
            let buffer = buffer(bytes.len(), usage | BufferUsages::COPY_DST)?;
            let written = gpu.run(WORK, || {
                gpu.queue().write_buffer(&buffer, 0, bytes);
                Ok::<_, Error>(())
            });
            written.map_err(why)?;
            Ok(buffer)
        };
        let stored = BufferUsages::STORAGE;
        // Numbers of four bytes each.
        let empty = |count: usize| buffer(count * 4, stored | BufferUsages::COPY_SRC);
        // In the order in which the programs have them.
        let buffers = vec![
            buffer(
                GIVEN * FORCES,
                BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            )?,
            filled(cast_slice(from), stored)?,
            filled(cast_slice(seat), stored)?,
            filled(cast_slice(face), stored)?,
            filled(cast_slice(among), stored)?,
            filled(cast_slice(row), stored)?,
            filled(cast_slice(blocks), stored)?,
            filled(cast_slice(uses), stored)?,
            filled(cast_slice(line), stored)?,
            filled(cast_slice(can_meet), stored)?,
            filled(cast_slice(ways), stored | BufferUsages::COPY_SRC)?,
            empty(rows * 4)?,
            empty(rows * 4)?,
            empty(points * 4)?,
            empty(faces * 4)?,
            empty((faces * 12 + rows) * 4)?,
            empty((faces * 3 + amongs) * 4)?,
            empty((amongs * 2 + faces) * 4)?,
            empty(points + 4)?,
            empty(room * 16)?,
            empty(room * 4)?,
            empty(room * 4)?,
            empty(KNOWN * 2)?,
            empty(points + 3)?,
            empty(points * 4)?,
            empty(problem.boxes() * 8)?,
            empty(points + 1 + points.div_ceil(SUMMED))?,
        ];
        let bound: Vec<&wgpu::Buffer> = buffers.iter().map(|buffer| &**buffer).collect();
        let group = gpu.kernel_group(kernels, &bound).map_err(why)?;
        Ok(Memory {
            room,
            group,
            groups: buffer(12, BufferUsages::INDIRECT | BufferUsages::COPY_DST)?,
            back: buffer(
                (rows * 4 + points + 1) * 4,
                BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            )?,
            buffers,
        })
    }
}
