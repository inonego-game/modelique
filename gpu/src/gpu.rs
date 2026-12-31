/* BLOCK_HEADER_BEGIN =======================================================================
File    : gpu.rs
Updated : 2026-12-31

# Description
The open device: errors caught by piece of work, submitting with a wait limit, long work in pieces
and what happens when the device is lost.

# Notes and constraints
Error scopes of wgpu belong to a thread, so a piece of work stays on the thread that runs it.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashMap;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use wgpu::{ErrorFilter, Features, PollError, PollType};

use crate::error::Error;
use crate::kernels::{Kernels, Key};
use crate::memory::Account;
use crate::open::{Api, Info, Wanted};
use crate::stopwatch::Stopwatch;

// --------------------------------------------------------------------------------
/// How long the card may finish no work at all, while work is waited for,
/// before it counts as gone.
// --------------------------------------------------------------------------------
pub const WAIT: Duration = Duration::from_secs(10);

// --------------------------------------------------------------------------------
/// How much work goes into the first piece, in simple steps such as
/// reading one texel. Later pieces follow from the time the ones before took.
// --------------------------------------------------------------------------------
pub const PIECE_COST: u64 = 1 << 24;

// ----------------------------------------------------------------------
/// The most simple steps in one piece, however fast the card is.
///
/// A later part of the same work can be dearer than what was measured, so this bounds a piece.
// ----------------------------------------------------------------------
pub const MOST_PIECE_COST: u64 = 1 << 28;

// ----------------------------------------------------------------------
/// The time a piece aims at, far below the two seconds after which
/// Windows resets a card.
// ----------------------------------------------------------------------
pub const PIECE_TIME: Duration = Duration::from_millis(50);

// ----------------------------------------------------------------------
/// The most things in one piece, so that no dispatch passes the
/// workgroup limit.
// ----------------------------------------------------------------------
const PIECE_ITEMS: u32 = 1 << 18;

// ----------------------------------------------------------------------
/// Pieces hold a multiple of GROUP things, as rows of a grid go to
/// workgroups 8 high.
// ----------------------------------------------------------------------
const GROUP: u32 = 8;

// ============================================================
/// A handle on the open device of the process.
// ============================================================
pub struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    info: Info,
    wanted: Wanted,
    // ------------------------------------------------------------
    /// Why the device is gone, once it is.
    // ------------------------------------------------------------
    lost: Arc<OnceLock<String>>,
    // ----------------------------------------------------------------------
    /// What the device refused outside [`Gpu::run`], per asking thread.
    // ----------------------------------------------------------------------
    stray: Arc<Mutex<HashMap<ThreadId, String>>>,
    // ----------------------------------------------------------------------
    /// How many waits on this device have seen their work done.
    // ----------------------------------------------------------------------
    answered: Arc<AtomicU64>,
    pub(crate) account: Arc<Account>,
    pub(crate) pipelines: Arc<Mutex<HashMap<(String, String), wgpu::ComputePipeline>>>,
    pub(crate) kernels: Arc<Mutex<HashMap<Key, Arc<Kernels>>>>,
}

impl Gpu {
    // region: Creation

    pub(crate) fn new(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        wanted: Wanted,
    ) -> Result<Gpu, Error> {
        let card = adapter.get_info();
        let api = match card.backend {
            wgpu::Backend::Vulkan => Api::Vulkan,
            wgpu::Backend::Dx12 => Api::Dx12,
            wgpu::Backend::Metal => Api::Metal,
            other => return Err(Error::Open(format!("unexpected API {other:?}"))),
        };
        let traced = wanted.ray_tracing
            && adapter
                .features()
                .contains(Features::EXPERIMENTAL_RAY_QUERY);
        // The card's own clock tells what a piece of long work costs, however busy the device is.
        let clock = adapter.features() & Features::TIMESTAMP_QUERY;
        let request = |traced: bool| {
            let mut descriptor = wgpu::DeviceDescriptor {
                required_features: clock,
                required_limits: adapter.limits(),
                ..Default::default()
            };
            if traced {
                descriptor.required_features |= Features::EXPERIMENTAL_RAY_QUERY;
                // A traced surface picks its pictures by number.
                descriptor.required_features |= adapter.features()
                    & (Features::TEXTURE_BINDING_ARRAY
                        | Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING);
                // SAFETY: ray queries are an experimental part of wgpu whose misuse can be undefined behaviour in the
                // driver. They are turned on for the renderer, which builds its own structures and shaders.
                descriptor.experimental_features = unsafe { wgpu::ExperimentalFeatures::enabled() };
            }
            pollster::block_on(adapter.request_device(&descriptor))
        };

        // A card that names ray tracing but does not give it still opens without it.
        let (opened, ray_tracing) = match request(traced) {
            Err(_) if traced => (request(false), false),
            opened => (opened, traced),
        };
        let (device, queue) = opened.map_err(|error| Error::Open(error.to_string()))?;

        let lost = Arc::new(OnceLock::new());
        let told = lost.clone();
        device.set_device_lost_callback(move |reason, message| {
            let _ = told.set(format!("{reason:?}: {message}"));
        });

        // Without this wgpu panics on a call refused outside an error scope. The handler runs on the calling thread.
        let stray: Arc<Mutex<HashMap<ThreadId, String>>> = Default::default();
        let kept = stray.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
            kept.entry(thread::current().id())
                .or_insert_with(|| error.to_string());
        }));

        let software = card.device_type == wgpu::DeviceType::Cpu;
        Ok(Gpu {
            info: Info {
                name: card.name,
                api,
                software,
                ray_tracing,
            },
            instance,
            adapter,
            device,
            queue,
            wanted,
            lost,
            stray,
            answered: Default::default(),
            account: Default::default(),
            pipelines: Default::default(),
            kernels: Default::default(),
        })
    }

    // --------------------------------------------------------------------------------
    /// A handle on the same device that counts what is made through it on its
    /// own, against its own limit in bytes, 0 for the default. Commands that
    /// run together each take one, and have the whole limit each, as they
    /// would in a process of their own.
    // --------------------------------------------------------------------------------
    pub fn for_command(&self, limit: u64) -> Gpu {
        Gpu {
            instance: self.instance.clone(),
            adapter: self.adapter.clone(),
            device: self.device.clone(),
            queue: self.queue.clone(),
            info: self.info.clone(),
            wanted: self.wanted,
            lost: self.lost.clone(),
            stray: self.stray.clone(),
            answered: self.answered.clone(),
            account: Arc::new(Account::of_command(&self.account, limit)),
            pipelines: self.pipelines.clone(),
            kernels: self.kernels.clone(),
        }
    }

    // endregion: Creation

    // region: State

    // ------------------------------------------------------------
    /// What was opened.
    // ------------------------------------------------------------
    pub fn info(&self) -> &Info {
        &self.info
    }

    // ----------------------------------------------------------------------
    /// The instance the device came from, for making window surfaces.
    // ----------------------------------------------------------------------
    pub fn instance(&self) -> &wgpu::Instance {
        &self.instance
    }

    // ------------------------------------------------------------
    /// Whether two handles are of one device.
    // ------------------------------------------------------------
    pub fn same_device(&self, other: &Gpu) -> bool {
        Arc::ptr_eq(&self.lost, &other.lost)
    }

    // ------------------------------------------------------------
    /// The adapter the device came from.
    // ------------------------------------------------------------
    pub fn adapter(&self) -> &wgpu::Adapter {
        &self.adapter
    }

    // ----------------------------------------------------------------------
    /// The device. Use it inside [`Gpu::run`], so that errors stay with
    /// their piece of work.
    // ----------------------------------------------------------------------
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    // ----------------------------------------------------------------------
    /// The queue. Submit through [`Gpu::submit`] to get the wait limit.
    // ----------------------------------------------------------------------
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    // --------------------------------------------------------------------------------
    /// Whether the device is gone. The next call of `open` then opens a new one.
    // --------------------------------------------------------------------------------
    pub fn is_lost(&self) -> bool {
        self.pump();
        self.lost.get().is_some()
    }

    // --------------------------------------------------------------------------------
    /// Gives the device up on purpose, to see that the next use gets a new one.
    // --------------------------------------------------------------------------------
    pub fn lose(&self) {
        self.give_up("given up on purpose");
    }

    pub(crate) fn wanted(&self) -> Wanted {
        self.wanted
    }

    pub(crate) fn alive(&self) -> Result<(), Error> {
        match self.lost.get() {
            Some(why) => Err(Error::Lost(why.clone())),
            None => Ok(()),
        }
    }

    // --------------------------------------------------------------------------------
    /// Drops what this thread was refused outside [`Gpu::run`] and did not
    /// ask about.
    ///
    /// Whoever did that is done, so it must not fail the work that comes
    /// next. [`open`](crate::open) does this for the thread that calls it;
    /// call it on a thread that was handed the device by another.
    // --------------------------------------------------------------------------------
    pub fn forget_refused(&self) {
        let mut stray = self.stray.lock().unwrap_or_else(PoisonError::into_inner);
        stray.remove(&thread::current().id());
    }

    // --------------------------------------------------------------------------------
    /// Fails with what this thread had refused outside [`Gpu::run`], once.
    // --------------------------------------------------------------------------------
    fn strayed(&self) -> Result<(), Error> {
        let mut stray = self.stray.lock().unwrap_or_else(PoisonError::into_inner);
        match stray.remove(&thread::current().id()) {
            Some(message) => Err(Error::Work {
                name: "a call outside run".to_string(),
                message,
            }),
            None => Ok(()),
        }
    }

    fn give_up(&self, why: &str) {
        let _ = self.lost.set(why.to_string());
        self.device.destroy();
        self.pump();
    }

    // ----------------------------------------------------------------------
    /// Lets wgpu call back what is due. A device that just broke makes
    /// wgpu panic here.
    // ----------------------------------------------------------------------
    fn pump(&self) {
        if catch_unwind(AssertUnwindSafe(|| self.device.poll(PollType::Poll))).is_err() {
            let _ = self.lost.set("it stopped answering".to_string());
        }
    }

    // endregion: State

    // region: Work

    // --------------------------------------------------------------------------------
    /// Runs one piece of work and gives it the errors the device raises meanwhile.
    ///
    /// # Errors
    ///
    /// The error of the work itself, [`Error::Lost`] when the device went away during it, or
    /// [`Error::Work`] with what the device refused. Work of other threads is not touched.
    // --------------------------------------------------------------------------------
    pub fn run<T, E: From<Error>>(
        &self,
        name: &str,
        work: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        self.alive()?;
        self.strayed()?;

        // Dropped in reverse order if the work panics, as wgpu demands.
        let validation = self.device.push_error_scope(ErrorFilter::Validation);
        let memory = self.device.push_error_scope(ErrorFilter::OutOfMemory);
        let internal = self.device.push_error_scope(ErrorFilter::Internal);
        let done = work();
        let internal = pollster::block_on(internal.pop());
        let memory = pollster::block_on(memory.pop());
        let validation = pollster::block_on(validation.pop());

        // A lost device explains every other error, so it is looked at first.
        self.pump();
        self.alive()?;

        if let Some(error) = refusal(name, memory, validation, internal) {
            return Err(error.into());
        }

        done
    }

    // --------------------------------------------------------------------------------
    /// Submits commands and waits until the card has done them. The device
    /// is given up when it finishes nothing at all for [`WAIT`].
    // --------------------------------------------------------------------------------
    pub fn submit(&self, commands: wgpu::CommandBuffer) -> Result<(), Error> {
        let index = self.send([commands])?;
        self.finished(index)
    }

    // ----------------------------------------------------------------------
    /// Submits without waiting. A refused submission has no index.
    // ----------------------------------------------------------------------
    pub(crate) fn send<I: IntoIterator<Item = wgpu::CommandBuffer>>(
        &self,
        commands: I,
    ) -> Result<wgpu::SubmissionIndex, Error> {
        match self.queue.submit(commands) {
            Some(index) => Ok(index),
            None => {
                self.alive()?;
                self.strayed()?;
                Err(Error::Work {
                    name: "submit".to_string(),
                    message: "the submission was refused".to_string(),
                })
            }
        }
    }

    // ------------------------------------------------------------
    /// Waits for submissions, in the order they were sent.
    // ------------------------------------------------------------
    pub(crate) fn wait_all(
        &self,
        sent: impl IntoIterator<Item = wgpu::SubmissionIndex>,
    ) -> Result<(), Error> {
        sent.into_iter().try_for_each(|index| self.finished(index))
    }

    // ----------------------------------------------------------------------
    /// Waits for a submission and says why it was refused, if it was.
    // ----------------------------------------------------------------------
    fn finished(&self, index: wgpu::SubmissionIndex) -> Result<(), Error> {
        let done = self.wait(index, WAIT);
        self.alive()?;
        // Waiting for a refused submission fails too, but says nothing about why.
        self.strayed()?;
        done
    }

    // --------------------------------------------------------------------------------
    /// Sends what is written but not yet sent and waits until the card has
    /// done it, so that what has been dropped is freed: wgpu holds what was
    /// written to until the next submission, however long that takes to come.
    // --------------------------------------------------------------------------------
    pub fn settle(&self) -> Result<(), Error> {
        self.alive()?;
        let index = self.send([])?;
        self.wait(index, WAIT)?;
        // What that submission held is let go here.
        self.pump();
        Ok(())
    }

    // --------------------------------------------------------------------------------
    /// Does `items` things, each as dear as `cost` simple steps, in pieces
    /// the card gets one by one.
    ///
    /// The size of a piece follows from the time the one before took on the card, up to
    /// [`MOST_PIECE_COST`]. Where the card does not tell that time, the whole wait is measured, and
    /// pieces then stay at [`PIECE_COST`] or more, as other work ahead of them is in it.
    /// `record` writes the commands of the things in the given range. Each piece is submitted and
    /// waited for before the next is recorded, so numbers it writes to a buffer hold for it alone.
    // --------------------------------------------------------------------------------
    pub fn in_pieces(
        &self,
        items: u32,
        cost: u64,
        mut record: impl FnMut(Range<u32>, &mut wgpu::CommandEncoder),
    ) -> Result<(), Error> {
        let cost = cost.max(1);
        let mut budget = PIECE_COST;
        let mut first = 0;
        let clock = Stopwatch::new(&self.device);
        let tick = self.queue.get_timestamp_period();

        while first < items {
            let end = items.min(first.saturating_add(piece_items(budget, cost)));
            let mut encoder = self.device.create_command_encoder(&Default::default());
            if let Some(clock) = &clock {
                clock.start(&mut encoder);
            }
            record(first..end, &mut encoder);
            if let Some(clock) = &clock {
                clock.stop(&mut encoder);
            }

            let began = Instant::now();
            let index = self.send([encoder.finish()])?;
            // Asked for before the wait, so that one wait brings both.
            let asked = clock.as_ref().map(|clock| (clock, clock.ask()));
            self.finished(index)?;
            let waited = began.elapsed();
            let own = asked.and_then(|(clock, answer)| clock.read(&answer, tick));

            let done = u64::from(end - first).saturating_mul(cost);
            budget = match own {
                Some(own) => next_budget(done, own, PIECE_COST >> 4),
                None => next_budget(done, waited, PIECE_COST),
            };
            first = end;
        }

        Ok(())
    }

    pub(crate) fn wait(&self, index: wgpu::SubmissionIndex, limit: Duration) -> Result<(), Error> {
        // Work of others that is ahead in the one queue fills the limit too. The queue goes in order, so as long as
        // anything gets done this work gets nearer, and only a card that finishes nothing is stuck.
        let done = loop {
            let before = self.answered.load(Ordering::Relaxed);
            let wait = PollType::Wait {
                submission_index: Some(index.clone()),
                timeout: Some(limit),
            };
            let done = catch_unwind(AssertUnwindSafe(|| self.device.poll(wait)));
            let late = matches!(done, Ok(Err(PollError::Timeout)));

            if !late || self.answered.load(Ordering::Relaxed) == before {
                break done;
            }
        };

        match done {
            Ok(Ok(_)) => {
                self.answered.fetch_add(1, Ordering::Relaxed);
                self.alive()
            }
            Ok(Err(PollError::Timeout)) => {
                // The card is still on something, so nothing that comes after could be trusted to get done.
                self.give_up(&format!("the card finished no work in {limit:?}"));
                self.alive()
            }
            // The submission itself was refused; the error scope around it says why.
            Ok(Err(error)) => {
                self.alive()?;
                Err(Error::Work {
                    name: "submit".to_string(),
                    message: error.to_string(),
                })
            }
            Err(_) => {
                let _ = self.lost.set("it stopped answering".to_string());
                self.alive()
            }
        }
    }

    // endregion: Work
}

// ------------------------------------------------------------
/// How many things go into a piece of `budget` steps.
// ------------------------------------------------------------
fn piece_items(budget: u64, cost: u64) -> u32 {
    let items = (budget / cost).clamp(1, u64::from(PIECE_ITEMS)) as u32;

    if items >= GROUP {
        return items - items % GROUP;
    }

    match cost.saturating_mul(u64::from(GROUP)) <= MOST_PIECE_COST {
        true => GROUP,
        false => items,
    }
}

// --------------------------------------------------------------------------------
/// The steps of the next piece, after one of `done` steps took so long:
/// towards [`PIECE_TIME`], at most four times as many or as few at once,
/// and never fewer than `least`.
// --------------------------------------------------------------------------------
fn next_budget(done: u64, took: Duration, least: u64) -> u64 {
    let factor = (PIECE_TIME.as_secs_f64() / took.as_secs_f64().max(1e-6)).clamp(0.25, 4.0);
    ((done as f64 * factor) as u64).clamp(least, MOST_PIECE_COST)
}

// --------------------------------------------------------------------------------
/// The error to tell of what the scopes caught. A buffer the card had no
/// memory for is invalid from then on, so running out of memory explains
/// the validation errors after it and is told first.
// --------------------------------------------------------------------------------
fn refusal(
    name: &str,
    memory: Option<wgpu::Error>,
    validation: Option<wgpu::Error>,
    internal: Option<wgpu::Error>,
) -> Option<Error> {
    let name = name.to_string();

    if memory.is_some() {
        return Some(Error::OutOfMemory { name });
    }

    let message = validation.or(internal)?.to_string();
    Some(Error::Work { name, message })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open::{Purpose, open};
    use crate::skip;

    #[test]
    fn pieces_hold_whole_groups_of_rows() {
        // A row of a 4096 wide RGBA blur of sigma 64, and of a padding of 1024.
        for cost in [4096 * 385 * 4, 4096 * 2049] {
            assert_eq!(piece_items(PIECE_COST, cost), GROUP);
            assert_eq!(piece_items(MOST_PIECE_COST, cost) % GROUP, 0);
        }

        assert_eq!(piece_items(PIECE_COST, 1), PIECE_ITEMS);
        // Too dear for a whole group: no piece passes the most there may be.
        assert_eq!(piece_items(PIECE_COST, 1 << 29), 1);
        assert_eq!(piece_items(MOST_PIECE_COST, 1 << 26), 4);
    }

    #[test]
    fn pieces_follow_the_measured_time_within_their_bounds() {
        let least = PIECE_COST >> 4;
        assert_eq!(next_budget(1 << 24, Duration::ZERO, least), 1 << 26);
        assert_eq!(next_budget(1 << 27, Duration::ZERO, least), MOST_PIECE_COST);
        assert_eq!(next_budget(1 << 24, PIECE_TIME, least), 1 << 24);
        assert_eq!(next_budget(1 << 24, PIECE_TIME * 2, least), 1 << 23);
        assert_eq!(next_budget(1 << 24, Duration::from_secs(5), least), 1 << 22);
        // A time with the queue in it does not take pieces below the first one.
        let slow = Duration::from_secs(5);
        assert_eq!(next_budget(1 << 28, slow, PIECE_COST), 1 << 26);
        assert_eq!(next_budget(1 << 24, slow, PIECE_COST), PIECE_COST);
    }

    #[test]
    fn running_out_of_memory_is_told_before_what_follows_from_it() {
        let source = || Box::new(std::io::Error::other("refused"));
        let memory = wgpu::Error::OutOfMemory { source: source() };
        let invalid = wgpu::Error::Validation {
            source: source(),
            description: "buffer is invalid".to_string(),
        };
        let told = refusal("upload", Some(memory), Some(invalid), None);
        assert!(matches!(told, Some(Error::OutOfMemory { .. })), "{told:?}");
        assert_eq!(refusal("upload", None, None, None), None);
    }

    // --------------------------------------------------------------------------------
    /// A piece that the card is still busy with when the wait ends fails,
    /// and the next use opens anew.
    // --------------------------------------------------------------------------------
    #[test]
    fn only_a_card_that_finishes_nothing_is_given_up() {
        // The other tests of this binary do not use the device of the process.
        let wanted = Wanted {
            ray_tracing: false,
            ..Default::default()
        };
        let gpu = match open(Purpose::Computing, wanted) {
            Ok(gpu) => gpu,
            Err(error @ Error::NoGraphicsCard) => return skip::missing(&error),
            Err(error) => panic!("{error}"),
        };

        let slow = "@group(0) @binding(0) var<storage, read_write> held: array<u32>;
            @compute @workgroup_size(64) fn main(@builtin(global_invocation_id) at: vec3<u32>) {
                var value = at.x;
                for (var step = 0u; step < 200000u; step++) { value = value * 1664525u + 1013904223u; }
                held[at.x] = value;
            }";
        let pipeline = gpu
            .compute("slow", slow, "main")
            .expect("the shader is right");
        let timed = gpu.run("slow", || {
            let held = gpu.buffer("slow", 1 << 20, wgpu::BufferUsages::STORAGE)?;
            let group = gpu.bind_group(&pipeline, &[&held])?;
            let submit = || {
                let mut encoder = gpu.device().create_command_encoder(&Default::default());
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.dispatch_workgroups(4096, 1, 1);
                drop(pass);
                gpu.send([encoder.finish()]).expect("submitted")
            };

            let several = |count: usize| (0..count).map(|_| submit()).collect::<Vec<_>>();
            let last_of = |count: usize| several(count).pop().expect("at least one");

            // The first ones are slow while the card wakes, so the time of one is taken from several after them.
            gpu.wait(last_of(10), WAIT)?;
            let began = Instant::now();
            gpu.wait(last_of(10), WAIT)?;
            let one = began.elapsed() / 10;
            println!("one piece takes {one:?}");

            // Pieces of others ahead, each seen done, and one behind them that waits with room for five.
            let ahead = several(40);
            let last = submit();
            let began = Instant::now();
            thread::scope(|threads| {
                let others = threads.spawn(|| {
                    ahead
                        .into_iter()
                        .try_for_each(|index| gpu.wait(index, WAIT))
                });
                // Not handed on: giving the device up is what the end of this test expects too.
                gpu.wait(last, one * 5)
                    .expect("work of others is not counted");
                others.join().expect("no panic")
            })?;
            assert!(
                began.elapsed() > one * 5,
                "the others took longer than the limit"
            );

            // Nothing else is under way, so nothing is finished within no time.
            gpu.wait(submit(), Duration::ZERO)
        });

        assert!(
            matches!(&timed, Err(Error::Lost(why)) if why.contains("finished no work")),
            "{timed:?}"
        );
        assert!(gpu.is_lost());
        let next = open(Purpose::Computing, wanted).expect("a new device");
        assert!(!next.is_lost());
    }
}
