//! The audio processor on the safe VM (`nux-luau-vm`): a
//! `HostedVm<AudioHost>`, plain data that moves to the audio thread as one
//! value. The host functions are table entries; a channel's methods are
//! natives whose data is the channel's index. Everything the host keeps is a
//! `Root`; the memory budget and its sticky exhaustion flag are the core's.
use super::*;
use std::collections::BTreeSet;
use std::num::NonZeroU64;

use super::super::luau_audio_shared::{
    MAX_SHARED_DEPTH, SHARED_BOOLEAN_BYTES, SHARED_CONTAINER_BYTES, SHARED_HANDLE_BYTES,
    SHARED_NIL_BYTES, SHARED_NUMBER_BYTES, SharedValueBudget, shared_bytes_size,
};
use nux_luau_vm::{
    CallStatus, Error, HostEntry, HostError, HostFnId, HostPlainPtr, HostedCtx, HostedVm, Limits,
    PlainCtx, Root, Stack, Type,
};

const STOPPED_TEXT: &str = "audio processor stopped";
const BUDGET_TEXT: &str = "audio processor execution budget exceeded";

/// Interrupts between two reads of the clock. The VM interrupts on every loop
/// iteration and call, which for per-sample DSP is hundreds of thousands of
/// times per second of sound, while the deadline is milliseconds away.
const INTERRUPTS_PER_CLOCK_READ: u32 = 64;

/// What a late block adds to a voice's lateness. A block in time takes one off,
/// so a voice that is late now and then plays on.
const LATE_BLOCK: u32 = 8;
/// The lateness that stops a voice for good: eight late blocks in a row. The
/// deadline is elapsed time, so one late block says only that the thread
/// stalled; a script that never finishes is late every time.
const STOPPING_LATENESS: u32 = 64;

/// The host functions, by their entries in the VM's table.
#[derive(Clone, Copy)]
struct Entries {
    print: HostFnId,
    require: HostFnId,
    sample_rate: HostFnId,
    channels: HostFnId,
    shared_field: HostFnId,
    blob_read: HostFnId,
    blob_to_buffer: HostFnId,
    region_load: HostFnId,
    region_store: HostFnId,
    region_add: HostFnId,
    region_cas: HostFnId,
    region_exclusive: HostFnId,
    ring_send: HostFnId,
    ring_receive: HostFnId,
    ring_receive_into: HostFnId,
    snapshot_publish: HostFnId,
    snapshot_latest: HostFnId,
}

/// The processor's host state.
struct AudioHost {
    shared: Arc<Shared>,
    deadline: Option<AudioInstant>,
    /// Interrupts left before the next clock read.
    clock_countdown: u32,
    #[cfg(test)]
    clock_reads: u64,
    /// A stall that is not the script's doing: the thread sleeps this long at
    /// the next interrupt, as if it had lost the processor.
    #[cfg(test)]
    stall: Option<Duration>,
    max_interrupts: Option<u64>,
    interrupts: u64,
    expired: bool,
    initializing: bool,
    failure: Option<String>,
    /// The two interrupt errors, rooted strings: raising one allocates
    /// nothing when the budget is spent.
    stop_error: Option<Root>,
    budget_error: Option<Root>,
    modules: BTreeMap<String, Arc<[u8]>>,
    loaded: BTreeMap<String, Root>,
    loading: BTreeSet<String>,
    channels: Vec<SharedValue>,
    /// Channel objects by their table's identity; the tables are rooted
    /// (`channel_roots`), so an identity never names another table.
    channel_objects: BTreeMap<u64, usize>,
    channel_roots: Vec<Root>,
    format: ProcessorFormat,
    entries: Option<Entries>,
}

impl nux_luau_vm::Host for AudioHost {
    type Loans = nux_luau_vm::NoLoan;

    fn interrupt(&mut self) -> Result<(), HostError> {
        if self.initializing && self.shared.cancelled.load(Ordering::Acquire) {
            return Err(rooted_error(self.stop_error, STOPPED_TEXT));
        }
        #[cfg(test)]
        if let Some(stall) = self.stall.take() {
            std::thread::sleep(stall);
        }
        if let Some(limit) = self.max_interrupts {
            self.interrupts = self.interrupts.saturating_add(1);
            if self.interrupts > limit {
                self.expired = true;
            }
        }
        if self.deadline.is_some() {
            self.clock_countdown = self.clock_countdown.saturating_sub(1);
            if self.clock_countdown == 0 {
                self.read_clock();
            }
        }
        if self.expired {
            return Err(rooted_error(self.budget_error, BUDGET_TEXT));
        }
        Ok(())
    }
}

fn rooted_error(root: Option<Root>, text: &str) -> HostError {
    root.map_or_else(|| HostError::raw(text), HostError::from_root)
}

/// C `lua_error` with a string: the value is exactly `message`.
fn error(message: impl Into<String>) -> HostError {
    HostError::raw(message)
}

/// An error the script must not survive: recorded, then raised.
fn host_error(host: &mut AudioHost, message: &str) -> HostError {
    host.failure = Some(message.into());
    error(message)
}

impl AudioHost {
    fn entries(&self) -> Result<Entries, HostError> {
        self.entries
            .ok_or_else(|| error("audio processor host functions are not installed"))
    }

    fn channel(&self, data: u32) -> Result<SharedValue, HostError> {
        self.channels
            .get(data as usize)
            .cloned()
            .ok_or_else(|| error("audio processor channel is missing"))
    }

    /// Compares the clock with the deadline.
    fn read_clock(&mut self) {
        self.clock_countdown = INTERRUPTS_PER_CLOCK_READ;
        #[cfg(test)]
        {
            self.clock_reads = self.clock_reads.saturating_add(1);
        }
        if self
            .deadline
            .is_some_and(|end| AudioInstant::now() >= end)
        {
            self.expired = true;
        }
    }

    /// An interrupt that always reads the clock.
    fn interrupt_now(&mut self) -> Result<(), HostError> {
        self.read_clock();
        nux_luau_vm::Host::interrupt(self)
    }
}

/// What both kinds of host function context offer the shared helpers.
trait Lane {
    fn split(&mut self) -> (Stack<'_>, &mut AudioHost);
    fn push_host_function(&mut self, name: &str, id: HostFnId, data: u32) -> Result<(), HostError>;
}

impl Lane for PlainCtx<'_, AudioHost> {
    fn split(&mut self) -> (Stack<'_>, &mut AudioHost) {
        PlainCtx::split(self)
    }
    fn push_host_function(&mut self, name: &str, id: HostFnId, data: u32) -> Result<(), HostError> {
        PlainCtx::push_host_function(self, name, id, data)
    }
}

impl Lane for HostedCtx<'_, AudioHost> {
    fn split(&mut self) -> (Stack<'_>, &mut AudioHost) {
        HostedCtx::split(self)
    }
    fn push_host_function(&mut self, name: &str, id: HostFnId, data: u32) -> Result<(), HostError> {
        HostedCtx::push_host_function(self, name, id, data)
    }
}

fn diagnostic(stack: &Stack<'_>, fallback: &str) -> String {
    match stack.type_of(-1) {
        Some(Type::String) => stack.string(-1).map_or_else(
            || fallback.into(),
            |s| String::from_utf8_lossy(s).into_owned(),
        ),
        _ => fallback.into(),
    }
}

fn call(ctx: &mut HostedCtx<'_, AudioHost>, args: usize, results: i32) -> Result<(), HostError> {
    match ctx.pcall_top(args, results)? {
        CallStatus::Ok => Ok(()),
        CallStatus::Error(_) => Err(error(diagnostic(
            &ctx.stack(),
            "audio processor Lua call failed",
        ))),
    }
}

/// The channel a channel method's data names.
fn channel(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<SharedValue, HostError> {
    let data = ctx.data();
    ctx.host().channel(data)
}

fn data_of(index: usize) -> Result<u32, HostError> {
    u32::try_from(index).map_err(|_| error("too many audio processor channels"))
}

fn deadline_in(duration: Duration) -> Option<AudioInstant> {
    AudioInstant::now().checked_add(duration)
}

fn copy_samples(out: &mut [f32], bytes: &[u8]) {
    for (sample, &chunk) in out.iter_mut().zip(bytes.as_chunks::<4>().0) {
        let value = f32::from_le_bytes(chunk);
        *sample = if !value.is_finite() || value.abs() < f32::MIN_POSITIVE {
            0.0
        } else {
            value
        };
    }
}

pub(super) struct SafeProcessor {
    vm: HostedVm<AudioHost>,
    object: Root,
    process: Root,
    output: Root,
    sample_rate: u32,
    pub(super) channels: u32,
    pub(super) max_frames: u32,
    pub(super) hard_blocks: u32,
    pub(super) warm: bool,
    /// How late the recent blocks were ([`LATE_BLOCK`]).
    lateness: u32,
}

// The whole processor moves to the audio thread (no `unsafe impl Send`; the
// compiler checks it).
const _: fn() = || {
    fn send<T: Send>() {}
    send::<SafeProcessor>();
};

/// Result of probing a candidate module in a bounded isolated processor VM.
#[cfg(feature = "engine")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModuleProbeOutcome {
    /// Returned a table with a `process` function (and optional `init` function).
    AudioProcessor,
    /// Returned a plain utility table without `draw` (usable via `require`).
    UtilityTable,
    /// Not a valid processor or utility module (threw an error, exceeded the
    /// interrupt/memory budget, returned a non-table, or returned a `<canvas>`
    /// table defining `draw`).
    Rejected,
}

/// Execute `bytecode` once at module scope in a bounded isolated VM to check
/// whether it is an audio processor module (`{ process = fn, ... }`) or a
/// pure utility table (`require`-able helper without `draw`). Never boots or
/// touches the main `<canvas>` `ScriptVm`.
#[cfg(feature = "engine")]
pub(crate) fn probe_module_bytecode(
    name: &str,
    bytecode: &[u8],
    existing_modules: &BTreeMap<String, Arc<[u8]>>,
    max_interrupts: u64,
    max_memory_bytes: usize,
) -> ModuleProbeOutcome {
    let mut modules = existing_modules.clone();
    modules.insert(name.to_owned(), Arc::from(bytecode));
    let host = AudioHost {
        shared: Arc::new(Shared::new(STOPPED)),
        deadline: None,
        clock_countdown: INTERRUPTS_PER_CLOCK_READ,
        #[cfg(test)]
        clock_reads: 0,
        #[cfg(test)]
        stall: None,
        max_interrupts: Some(max_interrupts.clamp(1, 250_000)),
        interrupts: 0,
        expired: false,
        initializing: true,
        failure: None,
        stop_error: None,
        budget_error: None,
        modules,
        loaded: BTreeMap::new(),
        loading: BTreeSet::new(),
        channels: Vec::new(),
        channel_objects: BTreeMap::new(),
        channel_roots: Vec::new(),
        format: ProcessorFormat::default(),
        entries: None,
    };
    let limits = Limits {
        max_calls: 10_000,
        max_reentry: 16,
        max_memory_bytes: Some(max_memory_bytes.min(8 * 1024 * 1024)),
        hash_seed: nux_kernels::host_entropy_seed(),
        ..Limits::default()
    };
    let Ok(mut vm) = HostedVm::with_host(limits, host) else {
        return ModuleProbeOutcome::Rejected;
    };
    let Ok(entries) = install(&mut vm) else {
        return ModuleProbeOutcome::Rejected;
    };
    vm.host_mut().entries = Some(entries);
    vm.set_interrupt_enabled(true);
    let outcome = vm.enter(|ctx| globals(ctx, entries)).and_then(|()| {
        vm.sandbox_globals();
        vm.enter(|ctx| {
            load_module(ctx, name)?;
            if ctx.stack().type_of(-1) != Some(Type::Table) {
                return Ok(ModuleProbeOutcome::Rejected);
            }
            ctx.push_field(-1, b"draw")?;
            let has_draw = ctx.stack().type_of(-1) == Some(Type::Function);
            ctx.stack().pop(1)?;
            if has_draw {
                return Ok(ModuleProbeOutcome::Rejected);
            }
            ctx.push_field(-1, b"process")?;
            let has_process = ctx.stack().type_of(-1) == Some(Type::Function);
            ctx.stack().pop(1)?;
            if has_process {
                ctx.push_field(-1, b"init")?;
                let init_ty = ctx.stack().type_of(-1);
                ctx.stack().pop(1)?;
                if matches!(init_ty, None | Some(Type::Nil | Type::Function)) {
                    return Ok(ModuleProbeOutcome::AudioProcessor);
                }
                return Ok(ModuleProbeOutcome::Rejected);
            }
            Ok(ModuleProbeOutcome::UtilityTable)
        })
    });
    match outcome {
        Ok(kind) if !vm.memory_exhausted() && vm.host().failure.is_none() => kind,
        _ => ModuleProbeOutcome::Rejected,
    }
}

impl SafeProcessor {
    /// The lane's state, shared with its handle.
    pub(super) fn shared(&self) -> &Arc<Shared> {
        &self.vm.host().shared
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        shared: Arc<Shared>,
        name: String,
        modules: BTreeMap<String, Arc<[u8]>>,
        input: SharedValue,
        sample_rate: u32,
        channels: u32,
        max_frames: u32,
        hard_blocks: u32,
        memory_limit: usize,
    ) -> Result<Self, String> {
        Self::new_with_hash_seed(
            shared,
            name,
            modules,
            input,
            sample_rate,
            channels,
            max_frames,
            hard_blocks,
            memory_limit,
            nux_kernels::host_entropy_seed(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn new_with_hash_seed(
        shared: Arc<Shared>,
        name: String,
        modules: BTreeMap<String, Arc<[u8]>>,
        input: SharedValue,
        sample_rate: u32,
        channels: u32,
        max_frames: u32,
        hard_blocks: u32,
        memory_limit: usize,
        hash_seed: Option<(u64, u64)>,
    ) -> Result<Self, String> {
        let host = AudioHost {
            shared,
            deadline: deadline_in(Duration::from_millis(1000)),
            clock_countdown: INTERRUPTS_PER_CLOCK_READ,
            #[cfg(test)]
            clock_reads: 0,
            #[cfg(test)]
            stall: None,
            max_interrupts: None,
            interrupts: 0,
            expired: false,
            initializing: true,
            failure: None,
            stop_error: None,
            budget_error: None,
            modules,
            loaded: BTreeMap::new(),
            loading: BTreeSet::new(),
            channels: Vec::new(),
            channel_objects: BTreeMap::new(),
            channel_roots: Vec::new(),
            format: ProcessorFormat {
                sample_rate,
                channels,
                max_frames,
            },
            entries: None,
        };
        let limits = Limits {
            max_memory_bytes: Some(memory_limit),
            hash_seed,
            ..Limits::default()
        };
        let mut vm = HostedVm::with_host(limits, host)
            .map_err(|_| String::from("cannot allocate audio processor VM"))?;
        let entries = install(&mut vm).map_err(|e| e.message())?;
        vm.host_mut().entries = Some(entries);
        vm.set_interrupt_enabled(true);
        let result = vm.enter(|ctx| globals(ctx, entries)).and_then(|()| {
            vm.sandbox_globals();
            vm.enter(|ctx| start(ctx, &name, &input, sample_rate, channels, max_frames))
        });
        let (object, process, output) =
            result.map_err(|e| lua_message(&e, "audio processor initialization failed"))?;
        if let Some(error) = vm.host().failure.as_ref() {
            return Err(error.clone());
        }
        if vm.memory_exhausted() {
            return Err("audio processor memory limit exceeded".into());
        }
        let host = vm.host_mut();
        host.deadline = None;
        host.initializing = false;
        Ok(Self {
            vm,
            object,
            process,
            output,
            sample_rate,
            channels,
            max_frames,
            hard_blocks,
            warm: false,
            lateness: 0,
        })
    }

    /// Renders one block into `out`, which is silent on entry. A block that
    /// runs past its deadline is cut off and stays silent, and the script
    /// carries on with its state in the next one. An error is the voice's end.
    fn process_block(&mut self, out: &mut [f32], frames: u32, start: u64) -> Result<(), String> {
        if frames > self.max_frames
            || Some(out.len()) != (frames as usize).checked_mul(self.channels as usize)
        {
            return Err("audio format exceeds initialized processor format".into());
        }
        let ms = if self.hard_blocks == 0 {
            0
        } else {
            let rate = NonZeroU64::new(u64::from(self.sample_rate))
                .ok_or("invalid processor sample rate")?;
            let span = u64::from(frames)
                .saturating_mul(1000)
                .saturating_mul(u64::from(self.hard_blocks))
                .div_ceil(rate.get());
            span.max(if self.warm { 1 } else { 100 })
        };
        let host = self.vm.host_mut();
        host.expired = false;
        host.deadline = (ms != 0)
            .then(|| deadline_in(Duration::from_millis(ms)))
            .flatten();
        self.warm = true;
        let (process, object, output) = (self.process, self.object, self.output);
        let result = self.vm.enter(|ctx| {
            let mut stack = ctx.stack();
            stack.push_root(output)?;
            if let Some(bytes) = stack.buffer_mut(-1) {
                bytes.fill(0);
            }
            stack.set_top(0)?;
            stack.push_root(process)?;
            stack.push_root(object)?;
            stack.push_root(output)?;
            stack.push_number(frames as f64)?;
            stack.push_number(start as f64)?;
            call(ctx, 4, 0)?;
            // A script that caught the interruption did not finish its block.
            if ctx.host().expired {
                return Ok(());
            }
            // The buffer is rooted and the collector does not move it. Copy
            // only the active frames; an author may retain the buffer safely.
            let mut stack = ctx.stack();
            stack.push_root(output)?;
            if let Some(bytes) = stack.buffer(-1) {
                copy_samples(out, bytes);
            }
            ctx.collect_step(0);
            Ok(())
        });
        let host = self.vm.host_mut();
        let interrupted = host.expired;
        // A finished block is heard even if it ended late, but counts as late.
        host.read_clock();
        let late = host.expired;
        host.deadline = None;
        if let Some(error) = host.failure.as_ref() {
            return Err(error.clone());
        }
        if self.vm.memory_exhausted() {
            return Err("audio processor memory limit exceeded".into());
        }
        if !interrupted {
            result.map_err(|e| lua_message(&e, "audio processor processing failed"))?;
        }
        if !late {
            self.lateness = self.lateness.saturating_sub(1);
            return Ok(());
        }
        self.lateness = self.lateness.saturating_add(LATE_BLOCK);
        if self.lateness >= STOPPING_LATENESS {
            return Err(BUDGET_TEXT.into());
        }
        Ok(())
    }

    #[cfg(panic = "unwind")]
    fn run_process_block(
        &mut self,
        block: &mut [f32],
        count: u32,
        frame: u64,
    ) -> Result<(), String> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.process_block(block, count, frame)
        })) {
            Ok(result) => result,
            Err(_) => Err("audio processor panicked".into()),
        }
    }

    #[cfg(not(panic = "unwind"))]
    fn run_process_block(
        &mut self,
        block: &mut [f32],
        count: u32,
        frame: u64,
    ) -> Result<(), String> {
        self.process_block(block, count, frame)
    }

    pub(super) fn render(&mut self, out: &mut [f32], frames: u32, start: u64) {
        out.fill(0.0);
        if self.shared().state.load(Ordering::Acquire) != RUNNING {
            return;
        }
        const FORMAT_TEXT: &str = "audio format exceeds initialized processor format";
        let channels = self.channels as usize;
        // `out` was zeroed above; a failed block zeroes itself and the blocks
        // after it are never written.
        let Some(mut rest) = (frames as usize)
            .checked_mul(channels)
            .and_then(|samples| out.get_mut(..samples))
        else {
            self.shared().fail(FORMAT_TEXT.into());
            return;
        };
        let mut remaining = frames;
        let mut frame = start;
        while remaining != 0 && self.shared().state.load(Ordering::Acquire) == RUNNING {
            let count = remaining.min(self.max_frames);
            let Some((block, tail)) = (count != 0)
                .then(|| rest.split_at_mut_checked((count as usize).saturating_mul(channels)))
                .flatten()
            else {
                self.shared().fail(FORMAT_TEXT.into());
                break;
            };
            match self.run_process_block(block, count, frame) {
                Ok(()) => {}
                Err(error) => {
                    block.fill(0.0);
                    self.shared().fail(error);
                    break;
                }
            }
            rest = tail;
            remaining = remaining.saturating_sub(count);
            frame = frame.wrapping_add(u64::from(count));
        }
    }

    #[cfg(test)]
    pub(super) fn clock_reads(&self) -> u64 {
        self.vm.host().clock_reads
    }

    #[cfg(test)]
    pub(super) fn stall_next_block(&mut self, stall: Duration) {
        self.vm.host_mut().stall = Some(stall);
    }

    #[cfg(test)]
    pub(super) fn finished(&self) -> bool {
        self.shared().state.load(Ordering::Acquire) >= STOPPED
    }
}

fn lua_message(e: &Error, fallback: &str) -> String {
    match e {
        Error::Lua { message, .. } => String::from_utf8_lossy(message).into_owned(),
        Error::Load(_) | Error::Host(_) => e.message(),
        Error::Conversion { .. } => fallback.into(),
    }
}

// ---- setup -------------------------------------------------------------------

fn install(vm: &mut HostedVm<AudioHost>) -> Result<Entries, Error> {
    let mut plain = |f: HostPlainPtr<AudioHost>| vm.add_host_fn(HostEntry::Plain(f), false);
    let sample_rate = plain(processor_sample_rate)?;
    let channels = plain(processor_channels)?;
    let shared_field = plain(shared_field)?;
    let blob_read = plain(blob_read)?;
    let blob_to_buffer = plain(blob_to_buffer)?;
    let region_load = plain(region_atomic_load)?;
    let region_store = plain(region_atomic_store)?;
    let region_add = plain(region_atomic_add)?;
    let region_cas = plain(region_atomic_cas)?;
    let region_exclusive = plain(region_exclusive)?;
    let ring_send = plain(ring_send)?;
    let ring_receive = plain(ring_receive)?;
    let ring_receive_into = plain(ring_receive_into)?;
    let snapshot_publish = plain(snapshot_publish)?;
    let snapshot_latest = plain(snapshot_latest)?;
    let print = vm.add_host_fn(HostEntry::Full { f: print, k: None }, false)?;
    let require = vm.add_host_fn(
        HostEntry::Full {
            f: require,
            k: None,
        },
        false,
    )?;
    Ok(Entries {
        print,
        require,
        sample_rate,
        channels,
        shared_field,
        blob_read,
        blob_to_buffer,
        region_load,
        region_store,
        region_add,
        region_cas,
        region_exclusive,
        ring_send,
        ring_receive,
        ring_receive_into,
        snapshot_publish,
        snapshot_latest,
    })
}

/// The interrupt errors, `print`, `require` and `Audio`, before the
/// sandbox freezes the globals.
fn globals(ctx: &mut HostedCtx<'_, AudioHost>, entries: Entries) -> Result<(), HostError> {
    let mut stack = ctx.stack();
    stack.push_string(STOPPED_TEXT.as_bytes())?;
    let stop = stack.root(-1)?;
    stack.push_string(BUDGET_TEXT.as_bytes())?;
    let budget = stack.root(-1)?;
    stack.set_top(0)?;
    let host = ctx.host();
    host.stop_error = Some(stop);
    host.budget_error = Some(budget);
    ctx.stack().push_globals()?;
    ctx.push_host_function("print", entries.print, 0)?;
    ctx.stack().raw_set_field(1, b"print")?;
    ctx.push_host_function("require", entries.require, 0)?;
    ctx.stack().raw_set_field(1, b"require")?;
    ctx.stack().push_table(0, 2)?;
    for (name, id) in [
        ("processorSampleRate", entries.sample_rate),
        ("processorChannels", entries.channels),
    ] {
        ctx.push_host_function(name, id, 0)?;
        ctx.stack().raw_set_field(-2, name.as_bytes())?;
    }
    ctx.stack().raw_set_field(1, b"Audio")?;
    ctx.stack().set_top(0)
}

/// Loads the processor module and runs its `init`: the module table, its
/// `process` and the output buffer, rooted.
fn start(
    ctx: &mut HostedCtx<'_, AudioHost>,
    name: &str,
    input: &SharedValue,
    sample_rate: u32,
    channels: u32,
    max_frames: u32,
) -> Result<(Root, Root, Root), HostError> {
    load_module(ctx, name)?;
    if ctx.stack().type_of(-1) != Some(Type::Table) {
        return Err(error("audio processor module must return a table"));
    }
    let object = ctx.stack().root(-1)?;
    ctx.push_field(-1, b"process")?;
    if ctx.stack().type_of(-1) != Some(Type::Function) {
        return Err(error(
            "audio processor needs process(self,out,frames,startFrame)",
        ));
    }
    let process = ctx.stack().root(-1)?;
    ctx.stack().set_top(0)?;
    let bytes = (max_frames as usize)
        .checked_mul(channels as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(HostError::memory)?;
    ctx.stack().push_buffer(bytes)?;
    let output = ctx.stack().root(-1)?;
    ctx.stack().set_top(0)?;
    ctx.stack().push_root(object)?;
    ctx.push_field(-1, b"init")?;
    match ctx.stack().type_of(-1) {
        Some(Type::Function) => {
            let mut stack = ctx.stack();
            stack.push_root(object)?;
            stack.push_number(sample_rate as f64)?;
            stack.push_number(max_frames as f64)?;
            stack.push_number(channels as f64)?;
            push(ctx, input)?;
            ctx.host().interrupt_now()?;
            // Upstream gives each native initialization step its own
            // 1000 ms budget; the module entry and init are distinct.
            ctx.host().deadline = deadline_in(Duration::from_millis(1000));
            call(ctx, 5, 0)?;
        }
        Some(Type::Nil) => {}
        _ => return Err(error("audio processor init must be a function")),
    }
    ctx.stack().set_top(0)?;
    ctx.host().interrupt_now()?;
    Ok((object, process, output))
}

// ---- full host functions -------------------------------------------------------

fn print(ctx: &mut HostedCtx<'_, AudioHost>) -> Result<usize, HostError> {
    let count = ctx.stack().top();
    let mut line = String::with_capacity(1024);
    for index in 1..=count {
        if index != 1 && line.len() < 1024 {
            line.push('\t');
        }
        let index = isize::try_from(index).map_err(|_| error("too many values to print"))?;
        ctx.push_tostring(index)?;
        let stack = ctx.stack();
        let Some(text) = stack.string(-1) else {
            return Err(error("tostring must return text for print"));
        };
        let remaining = 1024usize.saturating_sub(line.len());
        let text = text.get(..text.len().min(remaining)).unwrap_or_default();
        line.push_str(&String::from_utf8_lossy(text));
        truncate(&mut line, 1024);
        ctx.stack().pop(1)?;
    }
    let shared = &ctx.host().shared;
    shared.logs.push(&line);
    shared.notify();
    Ok(0)
}

fn require(ctx: &mut HostedCtx<'_, AudioHost>) -> Result<usize, HostError> {
    let stack = ctx.stack();
    let Some(name) = stack.string(1) else {
        return Err(error("require expects module name"));
    };
    let name = String::from_utf8_lossy(name).into_owned();
    load_module(ctx, &name)?;
    Ok(1)
}

/// Pushes module `name`'s value, loading and running it the first time.
fn load_module(ctx: &mut HostedCtx<'_, AudioHost>, name: &str) -> Result<(), HostError> {
    if let Some(root) = ctx.host().loaded.get(name).copied() {
        return ctx.stack().push_root(root);
    }
    let Some(bytes) = ctx.host().modules.get(name).cloned() else {
        return Err(error(format!("unknown processor dependency {name}")));
    };
    if !ctx.host().loading.insert(name.into()) {
        return Err(error("cyclic audio processor module dependency"));
    }
    let loaded = ctx
        .push_loaded(name.as_bytes(), &bytes)
        .map_err(HostError::from)
        .and_then(|()| call(ctx, 0, 1))
        .and_then(|()| ctx.stack().root(-1));
    // A load cut off by the deadline is not a cycle when it is tried again.
    let host = ctx.host();
    host.loading.remove(name);
    host.loaded.insert(name.into(), loaded?);
    Ok(())
}

// ---- shared values in and out ------------------------------------------------

/// Pushes `value`; a channel becomes a table of methods over its index.
fn push(lane: &mut impl Lane, value: &SharedValue) -> Result<(), HostError> {
    match value {
        SharedValue::Nil => lane.split().0.push_nil(),
        SharedValue::Boolean(v) => lane.split().0.push_boolean(*v),
        SharedValue::Number(v) => lane.split().0.push_number(*v),
        SharedValue::Bytes(v) => lane.split().0.push_string(v),
        SharedValue::Array(values) => {
            lane.split().0.push_table(values.len(), 0)?;
            for (i, v) in (1usize..).zip(values.iter()) {
                push(lane, v)?;
                lane.split().0.raw_set_index(-2, i)?;
            }
            Ok(())
        }
        SharedValue::Object(values) => {
            lane.split().0.push_table(0, values.len())?;
            for (k, v) in values {
                lane.split().0.push_string(k.as_bytes())?;
                push(lane, v)?;
                lane.split().0.raw_set(-3)?;
            }
            Ok(())
        }
        SharedValue::Ring(_)
        | SharedValue::Snapshot(_)
        | SharedValue::Blob(_)
        | SharedValue::Region(_) => {
            let (mut stack, host) = lane.split();
            let entries = host.entries()?;
            let index = host.channels.len();
            let data = data_of(index)?;
            host.channels.push(value.clone());
            stack.push_table(0, 6)?;
            let root = stack.root(-1)?;
            host.channel_roots.push(root);
            host.channel_objects.insert(stack.to_pointer(-1), index);
            let methods: &[(&str, HostFnId)] = match value {
                SharedValue::Ring(_) => &[
                    ("send", entries.ring_send),
                    ("receive", entries.ring_receive),
                    ("receiveInto", entries.ring_receive_into),
                ],
                SharedValue::Snapshot(_) => &[
                    ("publish", entries.snapshot_publish),
                    ("latest", entries.snapshot_latest),
                ],
                SharedValue::Blob(_) => &[
                    ("read", entries.blob_read),
                    ("toBuffer", entries.blob_to_buffer),
                ],
                _ => &[
                    ("atomicLoad", entries.region_load),
                    ("atomicStore", entries.region_store),
                    ("atomicAdd", entries.region_add),
                    ("atomicCas", entries.region_cas),
                    ("exclusive", entries.region_exclusive),
                    ("tryExclusive", entries.region_exclusive),
                ],
            };
            for &(name, id) in methods {
                lane.push_host_function(name, id, data)?;
                lane.split().0.raw_set_field(-2, name.as_bytes())?;
            }
            if matches!(value, SharedValue::Blob(_) | SharedValue::Region(_)) {
                lane.split().0.push_table(0, 1)?;
                lane.push_host_function("shared field", entries.shared_field, data)?;
                let (mut stack, _) = lane.split();
                stack.raw_set_field(-2, b"__index")?;
                stack.set_metatable(-2)?;
            }
            Ok(())
        }
    }
}

/// Reads the value at `index` as shared data; `seen` holds the tables on
/// the path (cycles are refused).
fn read(
    stack: &mut Stack<'_>,
    host: &AudioHost,
    index: isize,
    seen: &mut BTreeSet<u64>,
    budget: &mut SharedValueBudget,
) -> Result<SharedValue, HostError> {
    if seen.len() >= MAX_SHARED_DEPTH {
        return Err(error(format!(
            "audio message nesting exceeds {MAX_SHARED_DEPTH} tables"
        )));
    }
    let index = if index < 0 {
        isize::try_from(stack.top())
            .unwrap_or(isize::MAX)
            .saturating_add(index)
            .saturating_add(1)
    } else {
        index
    };
    // Each value is charged before it is copied.
    let charge = |budget: &mut SharedValueBudget, encoded| budget.value(encoded).map_err(error);
    match stack.type_of(index) {
        None | Some(Type::Nil) => {
            charge(budget, SHARED_NIL_BYTES)?;
            Ok(SharedValue::Nil)
        }
        Some(Type::Boolean) => {
            charge(budget, SHARED_BOOLEAN_BYTES)?;
            Ok(SharedValue::Boolean(stack.to_boolean(index)))
        }
        Some(Type::Number) => {
            charge(budget, SHARED_NUMBER_BYTES)?;
            let n = stack.to_number(index).unwrap_or(0.0);
            Ok(SharedValue::Number(if n == 0.0 { 0.0 } else { n }))
        }
        Some(Type::String) => {
            let bytes = stack.string(index).unwrap_or_default();
            charge(budget, shared_bytes_size(bytes.len()))?;
            Ok(SharedValue::Bytes(bytes.to_vec()))
        }
        Some(Type::Table) => {
            charge(
                budget,
                if host.channel_objects.contains_key(&stack.to_pointer(index)) {
                    SHARED_HANDLE_BYTES
                } else {
                    SHARED_CONTAINER_BYTES
                },
            )?;
            let identity = stack.to_pointer(index);
            if let Some(channel) = host.channel_objects.get(&identity).copied() {
                return host.channel(data_of(channel)?);
            }
            if !seen.insert(identity) {
                return Err(error("cyclic shared data is not supported"));
            }
            let mut numbers = BTreeMap::new();
            let mut strings = BTreeMap::new();
            stack.push_nil()?;
            while stack.next(index)? {
                let v = read(stack, host, -1, seen, budget)?;
                match stack.type_of(-2) {
                    Some(Type::String) => {
                        let key = stack.string(-2).unwrap_or_default();
                        budget.key(key.len()).map_err(error)?;
                        let key = std::str::from_utf8(key)
                            .map_err(|_| error("shared data keys must be UTF-8 strings"))?;
                        strings.insert(key.to_owned(), v);
                    }
                    Some(Type::Number) => {
                        let key = stack.to_number(-2).unwrap_or(0.0);
                        if key < 1.0 || key.fract() != 0.0 || key > i32::MAX as f64 {
                            return Err(error(
                                "shared arrays need consecutive positive integer keys",
                            ));
                        }
                        numbers.insert(key as usize, v);
                    }
                    _ => return Err(error("shared data keys must be strings or array indices")),
                }
                stack.pop(1)?;
            }
            seen.remove(&identity);
            if !numbers.is_empty() {
                if !strings.is_empty() || numbers.keys().copied().ne(1..=numbers.len()) {
                    return Err(error("shared table must be an object or dense array"));
                }
                Ok(SharedValue::Array(numbers.into_values().collect()))
            } else {
                Ok(SharedValue::Object(strings))
            }
        }
        _ => Err(error(
            "shared payload must be plain data; handles are allowed only in processor input",
        )),
    }
}

/// Argument `index` as an index: a nonnegative integer up to `maximum`.
fn index_argument(stack: &Stack<'_>, index: isize, maximum: f64) -> Result<usize, HostError> {
    let value = stack.to_number(index).unwrap_or(f64::NAN);
    if stack.type_of(index) != Some(Type::Number)
        || !value.is_finite()
        || value < 0.0
        || value.fract() != 0.0
        || value > maximum
    {
        return Err(error(
            "shared offset/value must be a nonnegative integer in range",
        ));
    }
    Ok(value as usize)
}

// ---- plain host functions ------------------------------------------------------

fn processor_sample_rate(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    let rate = ctx.host().format.sample_rate;
    ctx.stack().push_number(rate as f64)?;
    Ok(1)
}

fn processor_channels(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    let channels = ctx.host().format.channels;
    ctx.stack().push_number(channels as f64)?;
    Ok(1)
}

fn shared_field(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    let channel = channel(ctx)?;
    let mut stack = ctx.stack();
    let (size, poisoned) = match (&channel, stack.string(2)) {
        (SharedValue::Blob(blob), Some(b"size")) => (Some(blob.size()), None),
        (SharedValue::Region(region), Some(b"size")) => (Some(region.size()), None),
        (SharedValue::Region(region), Some(b"poisoned")) => (None, Some(region.poisoned())),
        _ => (None, None),
    };
    match (size, poisoned) {
        (Some(size), _) => stack.push_number(size as f64)?,
        (_, Some(poisoned)) => stack.push_boolean(poisoned)?,
        _ => stack.push_nil()?,
    }
    Ok(1)
}

fn blob_read(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    let SharedValue::Blob(blob) = channel(ctx)? else {
        return Err(error("audio processor channel is not a blob"));
    };
    let mut stack = ctx.stack();
    let offset = index_argument(&stack, 2, usize::MAX as f64)?;
    let Some(output) = stack.buffer_mut(3) else {
        return Err(error("Blob.read expects an output buffer"));
    };
    let count = blob.read(offset, output);
    stack.push_number(count as f64)?;
    Ok(1)
}

fn blob_to_buffer(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    let SharedValue::Blob(blob) = channel(ctx)? else {
        return Err(error("audio processor channel is not a blob"));
    };
    let mut stack = ctx.stack();
    let output = stack.push_buffer(blob.size())?;
    blob.read(0, output);
    Ok(1)
}

fn region_atomic(ctx: &mut PlainCtx<'_, AudioHost>, operation: u8) -> Result<usize, HostError> {
    let SharedValue::Region(region) = channel(ctx)? else {
        return Err(error("audio processor channel is not a region"));
    };
    let (mut stack, host) = ctx.split();
    let offset = index_argument(&stack, 2, usize::MAX as f64)?;
    let value = if operation != 0 {
        index_argument(&stack, 3, u32::MAX as f64)? as u32
    } else {
        0
    };
    let result = match operation {
        0 => region.atomic_load(offset),
        1 => region.atomic_store(offset, value),
        2 => region.atomic_add(offset, value),
        _ => region.atomic_cas(
            offset,
            value,
            index_argument(&stack, 4, u32::MAX as f64)? as u32,
        ),
    };
    match result {
        Ok(value) => stack.push_number(value as f64)?,
        Err(message) => return Err(host_error(host, &message)),
    }
    Ok(1)
}

fn region_atomic_load(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    region_atomic(ctx, 0)
}
fn region_atomic_store(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    region_atomic(ctx, 1)
}
fn region_atomic_add(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    region_atomic(ctx, 2)
}
fn region_atomic_cas(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    region_atomic(ctx, 3)
}

fn region_exclusive(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    Err(host_error(
        ctx.host(),
        "a processor cannot lock a shared region; use atomic word operations",
    ))
}

fn ring_send(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    let SharedValue::Ring(ring) = channel(ctx)? else {
        return Err(error("audio processor channel is not a ring"));
    };
    let (mut stack, host) = ctx.split();
    let value = read(
        &mut stack,
        host,
        2,
        &mut BTreeSet::new(),
        &mut SharedValueBudget::default(),
    )?;
    match ring.send_from_processor(value) {
        Ok(ok) => stack.push_boolean(ok)?,
        Err(e) => return Err(host_error(host, &e)),
    }
    Ok(1)
}

fn ring_receive(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    let SharedValue::Ring(ring) = channel(ctx)? else {
        return Err(error("audio processor channel is not a ring"));
    };
    // A message taken past the deadline would be lost with the block.
    ctx.host().interrupt_now()?;
    match ring
        .receive_for_processor()
        .map_err(|e| host_error(ctx.host(), &e))?
    {
        Some(value) => push(ctx, &value)?,
        None => ctx.stack().push_nil()?,
    }
    Ok(1)
}

fn ring_receive_into(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    if ctx.stack().type_of(2) != Some(Type::Table) {
        return Err(error("receiveInto expects a destination table"));
    }
    let SharedValue::Ring(ring) = channel(ctx)? else {
        return Err(error("audio processor channel is not a ring"));
    };
    // A message taken past the deadline would be lost with the block.
    ctx.host().interrupt_now()?;
    let Some(value) = ring
        .receive_for_processor()
        .map_err(|e| host_error(ctx.host(), &e))?
    else {
        ctx.stack().push_boolean(false)?;
        return Ok(1);
    };
    if !matches!(value, SharedValue::Object(_) | SharedValue::Array(_)) {
        return Err(error("receiveInto requires an object or array message"));
    }
    // Every key first, then each cleared. Release every rooted key even if a
    // VM error aborts iteration or raw_set (e.g. frozen table or OOM).
    let mut keys = Vec::new();
    let collect_result: Result<(), HostError> = (|| {
        let mut stack = ctx.stack();
        stack.push_nil()?;
        while stack.next(2)? {
            stack.pop(1)?;
            keys.push(stack.root(-1)?);
        }
        Ok(())
    })();
    let mut clear_error = collect_result.err();
    for key in keys {
        if clear_error.is_none() {
            let mut stack = ctx.stack();
            if let Err(err) = stack
                .push_root(key)
                .and_then(|()| stack.push_nil())
                .and_then(|()| stack.raw_set(2))
            {
                clear_error = Some(err);
            }
        }
        ctx.release_root(key);
    }
    if let Some(err) = clear_error {
        return Err(err);
    }
    match value {
        SharedValue::Object(fields) => {
            for (k, v) in fields {
                ctx.stack().push_string(k.as_bytes())?;
                push(ctx, &v)?;
                ctx.stack().raw_set(2)?;
            }
        }
        SharedValue::Array(values) => {
            for (i, v) in (1usize..).zip(values.iter()) {
                push(ctx, v)?;
                ctx.stack().raw_set_index(2, i)?;
            }
        }
        _ => return Err(error("receiveInto requires an object or array message")),
    }
    ctx.stack().push_boolean(true)?;
    Ok(1)
}

fn snapshot_publish(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    let SharedValue::Snapshot(snapshot) = channel(ctx)? else {
        return Err(error("audio processor channel is not a snapshot"));
    };
    let (mut stack, host) = ctx.split();
    let value = read(
        &mut stack,
        host,
        2,
        &mut BTreeSet::new(),
        &mut SharedValueBudget::default(),
    )?;
    match snapshot.publish_from_processor(value) {
        Ok(ok) => stack.push_boolean(ok)?,
        Err(e) => return Err(host_error(host, &e)),
    }
    Ok(1)
}

fn snapshot_latest(ctx: &mut PlainCtx<'_, AudioHost>) -> Result<usize, HostError> {
    let SharedValue::Snapshot(snapshot) = channel(ctx)? else {
        return Err(error("audio processor channel is not a snapshot"));
    };
    let latest = snapshot
        .latest_for_processor()
        .map_err(|e| host_error(ctx.host(), &e))?;
    let Some((sequence, value)) = latest else {
        ctx.stack().push_nil()?;
        return Ok(1);
    };
    let mut stack = ctx.stack();
    stack.push_table(0, 2)?;
    stack.push_number(sequence as f64)?;
    stack.raw_set_field(-2, b"sequence")?;
    push(ctx, &value)?;
    ctx.stack().raw_set_field(-2, b"value")?;
    Ok(1)
}
