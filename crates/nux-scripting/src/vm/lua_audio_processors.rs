//! Main-script controls for isolated, Luau-authored audio processors.
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use super::luau_audio_processor_engine::{
    ProcessorHandle, SharedRing, SharedSnapshot, SharedValue,
};
use super::luau_audio_shared::{
    MAX_SHARED_DEPTH, RegionGuard, SHARED_BOOLEAN_BYTES, SHARED_CONTAINER_BYTES,
    SHARED_HANDLE_BYTES, SHARED_NIL_BYTES, SHARED_NUMBER_BYTES, SharedBlob, SharedBudget,
    SharedRegion, SharedValueBudget, shared_bytes_size,
};
use super::userdata_tags::{
    self, HostFn, borrow_tagged, borrow_tagged_mut, check_tagged_userdata,
    create_tagged_userdata_vm, get_arg, install_method_table_tag, install_methods_and_meta_tag,
    push_cached_method,
};
use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{AnyUserData, Error, Lua, MultiValue, Result, Table, Value};
#[cfg(not(target_arch = "wasm32"))]
use nux_runtime::AudioEngine;

#[derive(Default)]
struct ProcessorOwnerInner {
    disposed: Cell<bool>,
    processors: RefCell<Vec<Rc<OwnedProcessor>>>,
}
impl ProcessorOwnerInner {
    fn dispose(&self) {
        self.disposed.set(true);
        let drained: Vec<_> = self
            .processors
            .try_borrow_mut()
            .map(|mut processors| processors.drain(..).collect())
            .unwrap_or_default();
        for processor in drained {
            processor.handle.stop();
            processor.handle.abandon_notifications();
        }
    }
}
impl Drop for ProcessorOwnerInner {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[derive(Clone, Default)]
pub(super) struct ProcessorOwner(Rc<ProcessorOwnerInner>);
#[derive(Clone, Default)]
pub(super) struct WeakProcessorOwner(Weak<ProcessorOwnerInner>);
impl WeakProcessorOwner {
    pub(super) fn upgrade(&self) -> Option<ProcessorOwner> {
        self.0.upgrade().map(ProcessorOwner)
    }
}
impl ProcessorOwner {
    pub(super) fn downgrade(&self) -> WeakProcessorOwner {
        WeakProcessorOwner(Rc::downgrade(&self.0))
    }
    pub(super) fn dispose(&self) {
        self.0.dispose();
    }
    fn admit(&self) -> Result<()> {
        if self.0.disposed.get() {
            return Err(Error::runtime("audio processor owner has been disposed"));
        }
        crate::SafeRefCell::safe_borrow_mut(&self.0.processors)?
            .retain(|processor| !processor.can_release());
        Ok(())
    }
}

struct OwnedProcessor {
    handle: ProcessorHandle,
    observed_state: Cell<&'static str>,
    failure_reported: Cell<bool>,
}
impl OwnedProcessor {
    fn pending(&self) -> bool {
        let state = self.handle.state();
        state == "starting"
            || state != self.observed_state.get()
            || self.handle.has_pending_work()
            || self.handle.has_logs()
            || (state == "failed" && !self.failure_reported.get())
    }
    fn can_release(&self) -> bool {
        self.handle.is_unreferenced_terminal() && !self.pending()
    }
}
/// Processors one script VM may have starting or running at once. Tests and
/// tools start at most three per VM; each is a VM of up to 16 MiB and a
/// renderer the audio thread runs every block.
pub(super) const MAX_LIVE_PROCESSORS: usize = 64;

#[derive(Default)]
struct VmOwners(RefCell<Vec<WeakProcessorOwner>>);
/// Processors of the VM's owners, and `owner`'s if it is not tracked yet,
/// that are starting or running.
fn live_processors(lua: &Lua, owner: &ProcessorOwner) -> usize {
    let mut owners = live_owners(lua);
    if !owners
        .iter()
        .any(|tracked| Rc::ptr_eq(&tracked.0, &owner.0))
    {
        owners.push(owner.clone());
    }
    owners.iter().fold(0usize, |count, owner| {
        let live = owner.0.processors.try_borrow().map_or(0, |processors| {
            processors
                .iter()
                .filter(|processor| matches!(processor.handle.state(), "starting" | "running"))
                .count()
        });
        count.saturating_add(live)
    })
}
fn live_owners(lua: &Lua) -> Vec<ProcessorOwner> {
    lua.app_data_ref::<VmOwners>()
        .and_then(|owners| {
            owners.0.try_borrow().ok().map(|list| {
                list.iter()
                    .filter_map(WeakProcessorOwner::upgrade)
                    .collect()
            })
        })
        .unwrap_or_default()
}
/// Pending processor initialization and undelivered events participate in the
/// runtime's ordinary async polling, including when no script callback runs.
pub(super) fn processors(lua: &Lua) -> Vec<ProcessorHandle> {
    live_owners(lua)
        .iter()
        .flat_map(|owner| {
            owner
                .0
                .processors
                .try_borrow()
                .map(|processors| {
                    processors
                        .iter()
                        .map(|p| p.handle.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .collect()
}
pub(super) fn has_pending_work(lua: &Lua) -> bool {
    live_owners(lua).iter().any(|owner| {
        owner
            .0
            .processors
            .try_borrow()
            .is_ok_and(|processors| processors.iter().any(|processor| processor.pending()))
    })
}
/// Deliver processor events on the ordinary script thread. Release registry
/// borrows before invoking an application-provided logging sink.
pub(super) fn poll(lua: &Lua) -> bool {
    let owners = live_owners(lua);
    let processors: Vec<Rc<OwnedProcessor>> = owners
        .iter()
        .flat_map(|owner| {
            owner
                .0
                .processors
                .try_borrow()
                .map(|processors| processors.clone())
                .unwrap_or_default()
        })
        .collect();
    let logging = super::logging_scripting_context::LoggingScriptingContext::for_lua(lua);
    let mut changed = false;
    for processor in processors {
        changed |= processor.handle.poll_notification();
        let state = processor.handle.state();
        changed |= processor.observed_state.replace(state) != state;
        if state == "failed" {
            processor.handle.stop();
        }
        let failure = if state == "failed" && !processor.failure_reported.replace(true) {
            changed = true;
            processor.handle.take_failure()
        } else {
            None
        };
        let lines = processor.handle.take_logs();
        changed |= !lines.is_empty();
        // Mark/drain before delivering so a reentrant sink cannot duplicate an
        // event. An external handle keeps terminal processors tracked.
        if let Some(logging) = &logging {
            for line in lines {
                logging.begin_line();
                logging.append(line.as_bytes());
                logging.end_line();
            }
            if let Some(error) = failure {
                logging.print_error(Some(error.as_bytes()));
            }
        }
    }
    for owner in owners {
        if let Ok(mut processors) = owner.0.processors.try_borrow_mut() {
            processors.retain(|processor| !processor.can_release());
        }
    }
    changed
}

pub(super) fn shutdown(lua: &Lua) {
    if let Some(owners) = lua.app_data_ref::<VmOwners>() {
        let drained: Vec<_> = owners
            .0
            .try_borrow_mut()
            .map(|mut owners| {
                owners
                    .drain(..)
                    .filter_map(|owner| owner.upgrade())
                    .collect()
            })
            .unwrap_or_default();
        for owner in drained {
            owner.dispose();
        }
    }
    if let Some(budget) = lua.app_data_ref::<ProcessorSharedBudget>() {
        budget.0.close();
    }
}

struct ProcessorSharedBudget(Arc<SharedBudget>);
struct ProcessorMemoryLimit(usize);
struct ProcessorHardBlocks(u32);

pub(super) fn set_hard_blocks(lua: &Lua, blocks: u32) {
    lua.set_app_data(ProcessorHardBlocks(blocks));
}

pub(super) fn set_memory_limit(lua: &Lua, bytes: usize) {
    lua.set_app_data(ProcessorMemoryLimit(bytes));
}

#[derive(Default)]
struct ProcessorModules(RefCell<BTreeMap<String, Arc<[u8]>>>);

/// Register trusted, validated bytecode; validation is performed by ScriptVm.
/// The bytes, never main-VM Lua handles, are copied into each isolated processor.
pub(super) fn register_module(lua: &Lua, name: &str, bytecode: Arc<[u8]>) -> Result<()> {
    let _ = replace_module(lua, name, Some(bytecode));
    Ok(())
}

/// Replace or remove a processor module's bytecode snapshot, returning any
/// previous bytes stored under `name` so failed module updates can roll back.
pub(super) fn replace_module(
    lua: &Lua,
    name: &str,
    bytecode: Option<Arc<[u8]>>,
) -> Option<Arc<[u8]>> {
    match bytecode {
        Some(bytecode) => {
            if let Some(modules) = lua.app_data_ref::<ProcessorModules>() {
                return modules
                    .0
                    .try_borrow_mut()
                    .ok()
                    .and_then(|mut map| map.insert(name.to_owned(), bytecode));
            }
            let modules = ProcessorModules::default();
            if let Ok(mut map) = modules.0.try_borrow_mut() {
                map.insert(name.to_owned(), bytecode);
            }
            lua.set_app_data(modules);
            None
        }
        None => lua.app_data_ref::<ProcessorModules>().and_then(|modules| {
            modules
                .0
                .try_borrow_mut()
                .ok()
                .and_then(|mut map| map.remove(name))
        }),
    }
}

#[cfg(test)]
pub(super) fn module_bytecode(lua: &Lua, name: &str) -> Option<Arc<[u8]>> {
    lua.app_data_ref::<ProcessorModules>()
        .and_then(|modules| modules.0.borrow().get(name).cloned())
}

struct AudioProcessorTagsInstalled;

const AUDIO_PROCESSOR_METHODS_KEY: &str = "nuxie.audio_processor.methods";
const AUDIO_PCM_READER_METHODS_KEY: &str = "nuxie.audio_pcm_reader.methods";
const AUDIO_BLOB_METHODS_KEY: &str = "nuxie.audio_blob.methods";
const AUDIO_REGION_METHODS_KEY: &str = "nuxie.audio_region.methods";

fn ensure_audio_processor_tags(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<AudioProcessorTagsInstalled>().is_some() {
        return Ok(());
    }
    install_methods_and_meta_tag(
        vm,
        userdata_tags::AUDIO_PROCESSOR,
        AUDIO_PROCESSOR_METHODS_KEY,
        &[("stop", processor_stop as HostFn)],
        &[
            ("__index", processor_index as HostFn),
            ("__namecall", processor_namecall),
        ],
    )?;
    install_method_table_tag(
        vm,
        userdata_tags::AUDIO_RING,
        &[
            ("send", ring_send as HostFn),
            ("receive", ring_receive),
            ("receiveInto", ring_receive_into),
        ],
        &[("__namecall", ring_namecall)],
    )?;
    install_method_table_tag(
        vm,
        userdata_tags::AUDIO_SNAPSHOT,
        &[
            ("publish", snapshot_publish as HostFn),
            ("latest", snapshot_latest),
        ],
        &[("__namecall", snapshot_namecall)],
    )?;
    install_methods_and_meta_tag(
        vm,
        userdata_tags::AUDIO_PCM_READER,
        AUDIO_PCM_READER_METHODS_KEY,
        &[("readInto", pcm_reader_read_into as HostFn)],
        &[
            ("__index", pcm_reader_index as HostFn),
            ("__namecall", pcm_reader_namecall),
        ],
    )?;
    vm.register_direct_fields::<ScriptedPcmReader>(
        userdata_tags::AUDIO_PCM_READER,
        &[
            ("frame", |reader| reader.reader.frame()),
            ("channels", |reader| {
                f64::from(reader.reader.descriptor().channels)
            }),
            ("sampleRate", |reader| {
                f64::from(reader.reader.descriptor().sample_rate)
            }),
        ],
    )?;
    install_methods_and_meta_tag(
        vm,
        userdata_tags::AUDIO_BLOB,
        AUDIO_BLOB_METHODS_KEY,
        &[
            ("read", audio_blob_read as HostFn),
            ("toBuffer", audio_blob_to_buffer),
        ],
        &[
            ("__index", audio_blob_index as HostFn),
            ("__namecall", audio_blob_namecall),
        ],
    )?;
    vm.register_direct_fields::<ScriptedBlob>(
        userdata_tags::AUDIO_BLOB,
        &[("size", |blob| blob.0.size() as f64)],
    )?;
    install_method_table_tag(
        vm,
        userdata_tags::AUDIO_REGION_VIEW,
        &[
            ("read", region_view_read as HostFn),
            ("write", region_view_write),
            ("getU32", region_view_get_u32),
            ("setU32", region_view_set_u32),
        ],
        &[("__namecall", region_view_namecall)],
    )?;
    install_methods_and_meta_tag(
        vm,
        userdata_tags::AUDIO_REGION,
        AUDIO_REGION_METHODS_KEY,
        &[
            ("atomicLoad", region_atomic_load as HostFn),
            ("atomicStore", region_atomic_store),
            ("atomicAdd", region_atomic_add),
            ("atomicCas", region_atomic_cas),
            ("tryExclusive", region_try_exclusive),
        ],
        &[
            ("__index", region_index as HostFn),
            ("__namecall", region_namecall),
        ],
    )?;
    vm.register_direct_fields::<ScriptedRegion>(
        userdata_tags::AUDIO_REGION,
        &[("size", |region| region.0.size() as f64)],
    )?;
    vm.set_app_data(AudioProcessorTagsInstalled);
    Ok(())
}

fn create_audio_tagged<T: 'static>(lua: &Lua, data: T, tag: u8) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_audio_processor_tags(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(data, tag)
}

fn check_arity_host(got: usize, min: usize, max: usize) -> std::result::Result<(), HostError> {
    if got < min || got > max {
        return Err(HostError::new(format!(
            "expected {min}..={max} arguments, got {got}"
        )));
    }
    Ok(())
}

struct ScriptedProcessor(ProcessorHandle);

fn check_processor(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedProcessor>>, HostError> {
    check_tagged_userdata::<ScriptedProcessor>(
        ctx,
        1,
        userdata_tags::AUDIO_PROCESSOR,
        "AudioProcessor",
    )
}

fn processor_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_processor(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"failed".len())? else {
        return push_cached_method(ctx, AUDIO_PROCESSOR_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"state" => {
            let state = borrow_tagged(&cell, "AudioProcessor")?.0.state();
            let s = ctx.create_string(state.as_bytes())?;
            ctx.push(s)?;
            Ok(1)
        }
        b"failed" => {
            let err = borrow_tagged(&cell, "AudioProcessor")?.0.error();
            match err {
                Some(text) => {
                    let s = ctx.create_string(text.as_bytes())?;
                    ctx.push(s)?;
                }
                None => ctx.push(vm::Value::Nil)?,
            }
            Ok(1)
        }
        _ => push_cached_method(ctx, AUDIO_PROCESSOR_METHODS_KEY, key),
    }
}

fn processor_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"stop" => processor_stop(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of AudioProcessor",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn processor_stop(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_processor(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 0, 0)?;
    borrow_tagged(&cell, "AudioProcessor")?.0.stop();
    Ok(0)
}

struct ScriptedRing(Arc<SharedRing>);

fn check_ring(ctx: &mut HostCtx<'_>) -> std::result::Result<Rc<RefCell<ScriptedRing>>, HostError> {
    check_tagged_userdata::<ScriptedRing>(ctx, 1, userdata_tags::AUDIO_RING, "AudioRing")
}

fn ring_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"send" => ring_send(ctx),
        b"receive" => ring_receive(ctx),
        b"receiveInto" => ring_receive_into(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of AudioRing",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn ring_send(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_ring(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 1, 1)?;
    let arg = ctx.value(2)?;
    let shared = shared_value_vm(ctx, &arg)?;
    let ring = Arc::clone(&borrow_tagged(&cell, "AudioRing")?.0);
    let sent = ring.send(shared).map_err(HostError::new)?;
    ctx.push(sent)?;
    Ok(1)
}

fn ring_receive(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_ring(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 0, 0)?;
    let ring = Arc::clone(&borrow_tagged(&cell, "AudioRing")?.0);
    let value = match ring.try_receive().map_err(HostError::new)? {
        Some(value) => from_shared_vm(ctx, value)?,
        None => vm::Value::Nil,
    };
    ctx.push(value)?;
    Ok(1)
}

fn ring_receive_into(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_ring(ctx)?;
    let target = ctx.get::<vm::Table>(2)?;
    let ring = Arc::clone(&borrow_tagged(&cell, "AudioRing")?.0);
    let Some(value) = ring.try_receive().map_err(HostError::new)? else {
        ctx.push(false)?;
        return Ok(1);
    };
    fill_table_vm(ctx, &target, value)?;
    ctx.push(true)?;
    Ok(1)
}

struct ScriptedSnapshot(Arc<SharedSnapshot>);

fn check_snapshot(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedSnapshot>>, HostError> {
    check_tagged_userdata::<ScriptedSnapshot>(
        ctx,
        1,
        userdata_tags::AUDIO_SNAPSHOT,
        "AudioSnapshot",
    )
}

fn snapshot_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"publish" => snapshot_publish(ctx),
        b"latest" => snapshot_latest(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of AudioSnapshot",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn snapshot_publish(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_snapshot(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 1, 1)?;
    let arg = ctx.value(2)?;
    let shared = shared_value_vm(ctx, &arg)?;
    let snapshot = Arc::clone(&borrow_tagged(&cell, "AudioSnapshot")?.0);
    let published = snapshot.publish(shared).map_err(HostError::new)?;
    ctx.push(published)?;
    Ok(1)
}

fn snapshot_latest(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_snapshot(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 0, 0)?;
    let snapshot = Arc::clone(&borrow_tagged(&cell, "AudioSnapshot")?.0);
    let Some((sequence, value)) = snapshot.try_latest().map_err(HostError::new)? else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    let table = ctx.create_table()?;
    table.raw_set(ctx, "sequence", sequence as f64)?;
    let converted = from_shared_vm(ctx, value)?;
    table.raw_set(ctx, "value", converted)?;
    ctx.push(table)?;
    Ok(1)
}

fn fill_table_vm(
    vm: &mut vm::Vm,
    target: &vm::Table,
    value: SharedValue,
) -> std::result::Result<(), HostError> {
    let vm::Value::Table(source) = from_shared_vm(vm, value)? else {
        return Err(HostError::new(
            "receiveInto requires a record or array message",
        ));
    };
    let existing = target.pairs::<vm::Value, vm::Value>(vm)?;
    for (key, _) in existing {
        target.raw_set(vm, key, vm::Value::Nil)?;
    }
    let entries = source.pairs::<vm::Value, vm::Value>(vm)?;
    for (key, value) in entries {
        target.raw_set(vm, key, value)?;
    }
    Ok(())
}
fn byte_capacity(args: &MultiValue, allow_empty: bool) -> Result<usize> {
    arity(args, 1, 1)?;
    let capacity = match args.front() {
        Some(Value::Integer(value)) => *value as f64,
        Some(Value::Number(value)) => *value,
        _ => return Err(Error::runtime("shared byte capacity must be an integer")),
    };
    if !capacity.is_finite()
        || capacity < 0.0
        || (!allow_empty && capacity == 0.0)
        || capacity.fract() != 0.0
        || capacity > u32::MAX as f64
    {
        return Err(Error::runtime("invalid shared byte capacity"));
    }
    Ok(capacity as usize)
}

pub(super) fn shared_budget(lua: &Lua) -> Result<Arc<SharedBudget>> {
    lua.app_data_ref::<ProcessorSharedBudget>()
        .map(|budget| budget.0.clone())
        .ok_or_else(|| Error::runtime("shared audio budget is not installed"))
}
pub(super) fn blob_value(lua: &Lua, blob: Arc<SharedBlob>) -> Result<Value> {
    Ok(Value::UserData(create_audio_tagged(
        lua,
        ScriptedBlob(blob),
        userdata_tags::AUDIO_BLOB,
    )?))
}
pub(super) fn descriptor_value(
    lua: &Lua,
    descriptor: &super::luau_audio_samples::PcmStreamDescriptor,
) -> Result<Value> {
    from_shared(lua, descriptor.shared_value())
}
use super::luau_audio_samples::{prefix, prefix_mut};
pub(super) fn stream_reader_value(
    lua: &Lua,
    descriptor: super::luau_audio_samples::PcmStreamDescriptor,
) -> Result<Value> {
    // A reader holds a record and a scratch chunk, each up to
    // MAX_SHARED_BYTES; both are charged to the VM's shared budget first, so
    // creating readers in a loop cannot allocate past it.
    let size = descriptor.chunk_sample_bytes().map_err(Error::runtime)?;
    let record = descriptor.record_capacity().map_err(Error::runtime)?;
    let reservation = shared_budget(lua)?
        .reserve_decode(size.saturating_add(record))
        .map_err(Error::runtime)?;
    let reader =
        super::luau_audio_samples::PcmStreamReader::new(descriptor).map_err(Error::runtime)?;
    let mut scratch = Vec::new();
    scratch
        .try_reserve_exact(size)
        .map_err(|_| Error::runtime("cannot allocate PCM reader buffer"))?;
    scratch.resize(size, 0);
    Ok(Value::UserData(create_audio_tagged(
        lua,
        ScriptedPcmReader {
            reader,
            scratch,
            _reservation: reservation,
        },
        userdata_tags::AUDIO_PCM_READER,
    )?))
}
struct ScriptedPcmReader {
    reader: super::luau_audio_samples::PcmStreamReader,
    scratch: Vec<u8>,
    _reservation: super::luau_audio_shared::DecodeReservation,
}
impl ScriptedPcmReader {
    /// A public read may span several scratch chunks. Its generation boundary
    /// covers every copy, not just each individual raw-reader call.
    fn read_into(&mut self, capacity: usize, mut copy: impl FnMut(usize, &[u8])) -> Result<usize> {
        let generation = self
            .reader
            .descriptor()
            .generation()
            .map_err(Error::runtime)?;
        let frame_bytes = self
            .reader
            .descriptor()
            .frame_bytes()
            .map_err(Error::runtime)?;
        let limit = (capacity / frame_bytes).saturating_mul(frame_bytes.get());
        let mut written = 0;
        let mut changed = false;
        while written < limit {
            if self
                .reader
                .descriptor()
                .generation()
                .map_err(Error::runtime)?
                != generation
            {
                changed = true;
                break;
            }
            let count = limit.saturating_sub(written).min(self.scratch.len());
            let frames = self
                .reader
                .read_into_bytes(prefix_mut(&mut self.scratch, count))
                .map_err(Error::runtime)?;
            if self
                .reader
                .descriptor()
                .generation()
                .map_err(Error::runtime)?
                != generation
            {
                changed = true;
                break;
            }
            let bytes = frames.saturating_mul(frame_bytes.get());
            copy(written, prefix(&self.scratch, bytes));
            written = written.saturating_add(bytes);
            if self
                .reader
                .descriptor()
                .generation()
                .map_err(Error::runtime)?
                != generation
            {
                changed = true;
                break;
            }
            if bytes < count {
                break;
            }
        }
        if changed
            || self
                .reader
                .descriptor()
                .generation()
                .map_err(Error::runtime)?
                != generation
        {
            self.scratch.fill(0);
            let mut offset = 0;
            while offset < written {
                let count = written.saturating_sub(offset).min(self.scratch.len());
                copy(offset, prefix(&self.scratch, count));
                offset = offset.saturating_add(count);
            }
            return Ok(0);
        }
        Ok(written / frame_bytes)
    }
}
fn check_pcm_reader(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedPcmReader>>, HostError> {
    check_tagged_userdata::<ScriptedPcmReader>(ctx, 1, userdata_tags::AUDIO_PCM_READER, "PcmReader")
}

fn pcm_reader_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pcm_reader(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"sampleRate".len())? else {
        return push_cached_method(ctx, AUDIO_PCM_READER_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"frame" => {
            let frame = borrow_tagged(&cell, "PcmReader")?.reader.frame();
            ctx.push(frame)?;
            Ok(1)
        }
        b"ended" => {
            let ended = borrow_tagged(&cell, "PcmReader")?.reader.ended();
            ctx.push(ended)?;
            Ok(1)
        }
        b"channels" => {
            let channels = borrow_tagged(&cell, "PcmReader")?
                .reader
                .descriptor()
                .channels;
            ctx.push(f64::from(channels))?;
            Ok(1)
        }
        b"sampleRate" => {
            let rate = borrow_tagged(&cell, "PcmReader")?
                .reader
                .descriptor()
                .sample_rate;
            ctx.push(f64::from(rate))?;
            Ok(1)
        }
        _ => push_cached_method(ctx, AUDIO_PCM_READER_METHODS_KEY, key),
    }
}

fn pcm_reader_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"readInto" => pcm_reader_read_into(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of PcmReader",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn pcm_reader_read_into(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pcm_reader(ctx)?;
    let buffer = ctx.get::<vm::Buffer>(2)?;
    let len = buffer.len(ctx)?;
    let mut this = borrow_tagged_mut(&cell, "PcmReader")?;
    let frames = this
        .read_into(len, |offset, bytes| {
            let _ = buffer.write_bytes(ctx, offset, bytes);
        })
        .map_err(Error::into_host)?;
    drop(this);
    ctx.push(frames as f64)?;
    Ok(1)
}

pub(super) fn install(lua: &Lua, audio: &Table) -> Result<()> {
    if lua.app_data_ref::<ProcessorSharedBudget>().is_none() {
        let host_budget = super::host_memory_budget::HostMemoryBudget::for_lua(lua)?;
        lua.set_app_data(ProcessorSharedBudget(Arc::new(SharedBudget::with_parent(
            super::luau_audio_shared::DEFAULT_SHARED_BUDGET,
            host_budget,
        ))));
    }
    if lua.app_data_ref::<VmOwners>().is_none() {
        lua.set_app_data(VmOwners::default());
    }
    if lua.app_data_ref::<ProcessorModules>().is_none() {
        lua.set_app_data(ProcessorModules::default());
    }
    for (name, sample_rate) in [("processorSampleRate", true), ("processorChannels", false)] {
        audio.raw_set(
            name,
            lua.create_function(move |_, ()| {
                #[cfg(target_arch = "wasm32")]
                let engine = None;
                #[cfg(not(target_arch = "wasm32"))]
                let engine = if super::luau_audio_processor_engine::render_offline() {
                    None
                } else {
                    Some(AudioEngine::runtime_engine())
                };
                let format = super::luau_audio_processor_engine::processor_format(engine.as_ref());
                Ok(if sample_rate {
                    format.sample_rate
                } else {
                    format.channels
                })
            })?,
        )?;
    }
    audio.raw_set(
        "streamReader",
        lua.create_function(|lua, value: Value| {
            let shared = shared_value(&value)?;
            let descriptor = super::luau_audio_samples::PcmStreamDescriptor::from_shared(&shared)
                .map_err(Error::runtime)?;
            stream_reader_value(lua, descriptor)
        })?,
    )?;
    let blob = lua.create_table();
    blob.raw_set(
        "from",
        lua.create_function(|lua, value: Value| {
            let bytes = match value {
                Value::Buffer(value) => value.to_vec(),
                Value::String(value) => value.as_bytes().to_vec(),
                _ => return Err(Error::runtime("Blob.from expects a buffer or string")),
            };
            let value =
                SharedBlob::with_budget(&bytes, shared_budget(lua)?).map_err(Error::runtime)?;
            create_audio_tagged(
                lua,
                ScriptedBlob(Arc::new(value)),
                userdata_tags::AUDIO_BLOB,
            )
        })?,
    )?;
    audio.raw_set("Blob", blob)?;
    let region = lua.create_table();
    region.raw_set(
        "create",
        lua.create_function(|lua, args: MultiValue| {
            let value =
                SharedRegion::with_budget(byte_capacity(&args, false)?, shared_budget(lua)?)
                    .map_err(Error::runtime)?;
            create_audio_tagged(
                lua,
                ScriptedRegion(Arc::new(value)),
                userdata_tags::AUDIO_REGION,
            )
        })?,
    )?;
    audio.raw_set("Region", region)?;
    let ring = lua.create_table();
    ring.raw_set(
        "create",
        lua.create_function(|lua, args: MultiValue| {
            let ring = SharedRing::with_budget(byte_capacity(&args, false)?, shared_budget(lua)?)
                .map_err(Error::runtime)?;
            create_audio_tagged(lua, ScriptedRing(Arc::new(ring)), userdata_tags::AUDIO_RING)
        })?,
    )?;
    audio.raw_set("Ring", ring)?;
    let snapshot = lua.create_table();
    snapshot.raw_set(
        "create",
        lua.create_function(|lua, args: MultiValue| {
            let snapshot =
                SharedSnapshot::with_budget(byte_capacity(&args, true)?, shared_budget(lua)?)
                    .map_err(Error::runtime)?;
            create_audio_tagged(
                lua,
                ScriptedSnapshot(Arc::new(snapshot)),
                userdata_tags::AUDIO_SNAPSHOT,
            )
        })?,
    )?;
    audio.raw_set("Snapshot", snapshot)?;
    audio.set(
        "start",
        lua.create_function(|lua, args: MultiValue| {
            arity(&args, 1, 2)?;
            let name = match args.front() {
                Some(Value::String(value)) => String::from_utf8(value.as_bytes())
                    .map_err(|_| Error::runtime("audio processor module name must be UTF-8"))?
                    .to_owned(),
                _ => {
                    return Err(Error::runtime(
                        "Audio.start expects a registered processor module name",
                    ));
                }
            };
            let input = shared_value(args.get(1).unwrap_or(&Value::Nil))?;
            let hard_blocks = lua
                .app_data_ref::<ProcessorHardBlocks>()
                .map_or(2, |policy| policy.0);
            let owner = super::view_model::ScriptViewModelFrameContext::for_lua(lua)
                .audio_processor_owner()
                .ok_or_else(|| {
                    Error::runtime(
                        "start audio processors in a script instance init or owned callback",
                    )
                })?;
            owner.admit()?;
            if live_processors(lua, &owner) >= MAX_LIVE_PROCESSORS {
                return Err(Error::runtime(format!(
                    "Audio.start: at most {MAX_LIVE_PROCESSORS} processors may run at once"
                )));
            }
            let modules = lua
                .app_data_ref::<ProcessorModules>()
                .map(|modules| crate::SafeRefCell::safe_borrow(&modules.0).map(|map| map.clone()))
                .transpose()?
                .unwrap_or_default();
            if !modules.contains_key(&name) {
                return Err(Error::runtime(format!(
                    "audio processor module '{name}' is not registered"
                )));
            }
            #[cfg(target_arch = "wasm32")]
            let engine = None;
            #[cfg(not(target_arch = "wasm32"))]
            let engine = if super::luau_audio_processor_engine::render_offline() {
                None
            } else {
                Some(AudioEngine::runtime_engine())
            };
            let processor = ProcessorHandle::start(
                engine,
                name,
                modules,
                input,
                hard_blocks,
                lua.app_data_ref::<ProcessorMemoryLimit>()
                    .map_or(16 * 1024 * 1024, |limit| limit.0),
            )
            .map_err(Error::runtime)?;
            // Retain ownership before allocating the public handle: any subsequent
            // Lua allocation failure is covered by script-instance cleanup.
            crate::SafeRefCell::safe_borrow_mut(&owner.0.processors)?.push(Rc::new(
                OwnedProcessor {
                    handle: processor.clone(),
                    observed_state: Cell::new("starting"),
                    failure_reported: Cell::new(false),
                },
            ));
            if let Some(owners) = lua.app_data_ref::<VmOwners>() {
                let mut tracked = crate::SafeRefCell::safe_borrow_mut(&owners.0)?;
                tracked.retain(|owner| owner.0.strong_count() != 0);
                if !tracked
                    .iter()
                    .any(|tracked| tracked.0.ptr_eq(&owner.downgrade().0))
                {
                    tracked.push(owner.downgrade());
                }
            } else {
                lua.set_app_data(VmOwners(RefCell::new(vec![owner.downgrade()])));
            }
            create_audio_tagged(
                lua,
                ScriptedProcessor(processor),
                userdata_tags::AUDIO_PROCESSOR,
            )
        })?,
    )
}

fn arity_error(args: &MultiValue, min: usize, max: usize) -> Error {
    Error::runtime(format!(
        "expected {min}..={max} arguments, got {}",
        args.len()
    ))
}
fn arity(args: &MultiValue, min: usize, max: usize) -> Result<()> {
    if args.len() < min || args.len() > max {
        return Err(arity_error(args, min, max));
    }
    Ok(())
}
/// A script value as a shared value, within the shared-value limit set.
fn shared_value(value: &Value) -> Result<SharedValue> {
    to_shared(value, &mut Vec::new(), &mut SharedValueBudget::default())
}

fn shared_value_vm(
    vm: &mut vm::Vm,
    value: &vm::Value,
) -> std::result::Result<SharedValue, HostError> {
    to_shared_vm(
        vm,
        value,
        &mut Vec::new(),
        &mut SharedValueBudget::default(),
    )
}

fn to_shared_vm(
    vm: &mut vm::Vm,
    value: &vm::Value,
    ancestors: &mut Vec<u64>,
    budget: &mut SharedValueBudget,
) -> std::result::Result<SharedValue, HostError> {
    if let vm::Value::String(value) = value {
        let len = vm.objlen(&vm::Value::String(value.clone()))?;
        budget
            .value(shared_bytes_size(len))
            .map_err(HostError::new)?;
        let bytes = value.as_bytes(vm)?;
        return Ok(SharedValue::Bytes(bytes));
    }
    budget
        .value(match value {
            vm::Value::Nil => SHARED_NIL_BYTES,
            vm::Value::Boolean(_) => SHARED_BOOLEAN_BYTES,
            vm::Value::Integer(_) | vm::Value::Number(_) => SHARED_NUMBER_BYTES,
            vm::Value::Table(_) => SHARED_CONTAINER_BYTES,
            _ => SHARED_HANDLE_BYTES,
        })
        .map_err(HostError::new)?;
    Ok(match value {
        vm::Value::Nil => SharedValue::Nil,
        vm::Value::Boolean(value) => SharedValue::Boolean(*value),
        vm::Value::Integer(value) => SharedValue::Number(*value as f64),
        vm::Value::Number(value) => SharedValue::Number(if *value == 0.0 { 0.0 } else { *value }),
        vm::Value::UserData(ud) if ud.is::<ScriptedBlob>(vm)? => {
            let cell = ud.cell::<ScriptedBlob>(vm)?;
            SharedValue::Blob(borrow_tagged(&cell, "AudioBlob")?.0.clone())
        }
        vm::Value::UserData(ud) if ud.is::<ScriptedRegion>(vm)? => {
            let cell = ud.cell::<ScriptedRegion>(vm)?;
            SharedValue::Region(borrow_tagged(&cell, "AudioRegion")?.0.clone())
        }
        vm::Value::UserData(ud) if ud.is::<ScriptedRing>(vm)? => {
            let cell = ud.cell::<ScriptedRing>(vm)?;
            SharedValue::Ring(borrow_tagged(&cell, "AudioRing")?.0.clone())
        }
        vm::Value::UserData(ud) if ud.is::<ScriptedSnapshot>(vm)? => {
            let cell = ud.cell::<ScriptedSnapshot>(vm)?;
            SharedValue::Snapshot(borrow_tagged(&cell, "AudioSnapshot")?.0.clone())
        }
        vm::Value::Table(table) => {
            let pointer = table.to_pointer(vm)?;
            if ancestors.contains(&pointer) {
                return Err(HostError::new(
                    "audio messages cannot contain cyclic tables",
                ));
            }
            if ancestors.len() >= MAX_SHARED_DEPTH {
                return Err(HostError::new(format!(
                    "audio message nesting exceeds {MAX_SHARED_DEPTH} tables"
                )));
            }
            ancestors.push(pointer);
            let mut object = BTreeMap::new();
            let mut array = BTreeMap::new();
            let pairs = table.pairs::<vm::Value, vm::Value>(vm)?;
            for (key, value) in pairs {
                let value = to_shared_vm(vm, &value, ancestors, budget)?;
                match key {
                    vm::Value::String(key) => {
                        let len = vm.objlen(&vm::Value::String(key.clone()))?;
                        budget.key(len).map_err(HostError::new)?;
                        let key = key.as_bytes(vm)?;
                        let key = String::from_utf8(key)
                            .map_err(|_| HostError::new("audio record keys must be UTF-8"))?;
                        object.insert(key, value);
                    }
                    vm::Value::Integer(key) if key > 0 => {
                        let Ok(index) = usize::try_from(key) else {
                            ancestors.pop();
                            return Err(HostError::new(
                                "audio tables must be string-keyed records or dense arrays",
                            ));
                        };
                        array.insert(index, value);
                    }
                    vm::Value::Number(key)
                        if key > 0.0 && key.fract() == 0.0 && key <= usize::MAX as f64 =>
                    {
                        array.insert(key as usize, value);
                    }
                    _ => {
                        ancestors.pop();
                        return Err(HostError::new(
                            "audio tables must be string-keyed records or dense arrays",
                        ));
                    }
                }
            }
            ancestors.pop();
            if array.is_empty() {
                SharedValue::Object(object)
            } else {
                if !object.is_empty() || array.keys().copied().ne(1..=array.len()) {
                    return Err(HostError::new(
                        "audio tables must be string-keyed records or dense arrays",
                    ));
                }
                SharedValue::Array(array.into_values().collect())
            }
        }
        _ => {
            return Err(HostError::new(
                "audio data supports nil, booleans, numbers, strings, records and arrays",
            ));
        }
    })
}

fn from_shared_vm(
    vm: &mut vm::Vm,
    value: SharedValue,
) -> std::result::Result<vm::Value, HostError> {
    ensure_audio_processor_tags(vm)?;
    Ok(match value {
        SharedValue::Blob(value) => vm::Value::UserData(create_tagged_userdata_vm(
            vm,
            ScriptedBlob(value),
            userdata_tags::AUDIO_BLOB,
        )?),
        SharedValue::Region(value) => vm::Value::UserData(create_tagged_userdata_vm(
            vm,
            ScriptedRegion(value),
            userdata_tags::AUDIO_REGION,
        )?),
        SharedValue::Ring(value) => vm::Value::UserData(create_tagged_userdata_vm(
            vm,
            ScriptedRing(value),
            userdata_tags::AUDIO_RING,
        )?),
        SharedValue::Snapshot(value) => vm::Value::UserData(create_tagged_userdata_vm(
            vm,
            ScriptedSnapshot(value),
            userdata_tags::AUDIO_SNAPSHOT,
        )?),
        SharedValue::Nil => vm::Value::Nil,
        SharedValue::Boolean(value) => vm::Value::Boolean(value),
        SharedValue::Number(value) => vm::Value::Number(value),
        SharedValue::Bytes(value) => vm::Value::String(vm.create_string(&value)?),
        SharedValue::Array(values) => {
            let table = vm.create_table()?;
            for (index, value) in (1usize..).zip(values) {
                let converted = from_shared_vm(vm, value)?;
                table.raw_set(vm, index as f64, converted)?;
            }
            vm::Value::Table(table)
        }
        SharedValue::Object(values) => {
            let table = vm.create_table()?;
            for (key, value) in values {
                let converted = from_shared_vm(vm, value)?;
                table.raw_set(vm, key.as_str(), converted)?;
            }
            vm::Value::Table(table)
        }
    })
}
fn to_shared(
    value: &Value,
    ancestors: &mut Vec<*const std::ffi::c_void>,
    budget: &mut SharedValueBudget,
) -> Result<SharedValue> {
    // Each value is charged before it is copied, so a value over the limits
    // never reaches host memory in full (a string is held once, as the copy
    // the facade returns, before it is charged and kept).
    if let Value::String(value) = value {
        let bytes = value.as_bytes();
        budget
            .value(shared_bytes_size(bytes.len()))
            .map_err(Error::runtime)?;
        return Ok(SharedValue::Bytes(bytes));
    }
    budget
        .value(match value {
            Value::Nil => SHARED_NIL_BYTES,
            Value::Boolean(_) => SHARED_BOOLEAN_BYTES,
            Value::Integer(_) | Value::Number(_) => SHARED_NUMBER_BYTES,
            Value::Table(_) => SHARED_CONTAINER_BYTES,
            _ => SHARED_HANDLE_BYTES,
        })
        .map_err(Error::runtime)?;
    Ok(match value {
        Value::Nil => SharedValue::Nil,
        Value::Boolean(value) => SharedValue::Boolean(*value),
        Value::Integer(value) => SharedValue::Number(*value as f64),
        Value::Number(value) => SharedValue::Number(*value),
        Value::UserData(value) if value.is::<ScriptedBlob>() => {
            SharedValue::Blob(value.borrow::<ScriptedBlob>()?.0.clone())
        }
        Value::UserData(value) if value.is::<ScriptedRegion>() => {
            SharedValue::Region(value.borrow::<ScriptedRegion>()?.0.clone())
        }
        Value::UserData(userdata) if userdata.is::<ScriptedRing>() => {
            SharedValue::Ring(userdata.borrow::<ScriptedRing>()?.0.clone())
        }
        Value::UserData(userdata) if userdata.is::<ScriptedSnapshot>() => {
            SharedValue::Snapshot(userdata.borrow::<ScriptedSnapshot>()?.0.clone())
        }
        Value::Table(table) => {
            let pointer = table.to_pointer();
            if ancestors.contains(&pointer) {
                return Err(Error::runtime(
                    "audio messages cannot contain cyclic tables",
                ));
            }
            // Protect the host stack while traversing dynamic Luau data. Unlike
            // the upstream generated schema, a Lua table has unbounded nesting.
            if ancestors.len() >= MAX_SHARED_DEPTH {
                return Err(Error::runtime(format!(
                    "audio message nesting exceeds {MAX_SHARED_DEPTH} tables"
                )));
            }
            ancestors.push(pointer);
            let mut object = BTreeMap::new();
            let mut array = BTreeMap::new();
            for pair in table.pairs::<Value, Value>() {
                let (key, value) = pair?;
                let value = to_shared(&value, ancestors, budget)?;
                match key {
                    Value::String(key) => {
                        let key = key.as_bytes();
                        budget.key(key.len()).map_err(Error::runtime)?;
                        let key = String::from_utf8(key)
                            .map_err(|_| Error::runtime("audio record keys must be UTF-8"))?;
                        object.insert(key, value);
                    }
                    Value::Integer(key) if key > 0 => {
                        array.insert(key as usize, value);
                    }
                    Value::Number(key)
                        if key > 0.0 && key.fract() == 0.0 && key <= usize::MAX as f64 =>
                    {
                        array.insert(key as usize, value);
                    }
                    _ => {
                        return Err(Error::runtime(
                            "audio tables must be string-keyed records or dense arrays",
                        ));
                    }
                }
            }
            ancestors.pop();
            if array.is_empty() {
                SharedValue::Object(object)
            } else {
                if !object.is_empty() || array.keys().copied().ne(1..=array.len()) {
                    return Err(Error::runtime(
                        "audio tables must be string-keyed records or dense arrays",
                    ));
                }
                SharedValue::Array(array.into_values().collect())
            }
        }
        _ => {
            return Err(Error::runtime(
                "audio data supports nil, booleans, numbers, strings, records and arrays",
            ));
        }
    })
}
fn from_shared(lua: &Lua, value: SharedValue) -> Result<Value> {
    Ok(match value {
        SharedValue::Blob(value) => Value::UserData(create_audio_tagged(
            lua,
            ScriptedBlob(value),
            userdata_tags::AUDIO_BLOB,
        )?),
        SharedValue::Region(value) => Value::UserData(create_audio_tagged(
            lua,
            ScriptedRegion(value),
            userdata_tags::AUDIO_REGION,
        )?),
        SharedValue::Ring(value) => Value::UserData(create_audio_tagged(
            lua,
            ScriptedRing(value),
            userdata_tags::AUDIO_RING,
        )?),
        SharedValue::Snapshot(value) => Value::UserData(create_audio_tagged(
            lua,
            ScriptedSnapshot(value),
            userdata_tags::AUDIO_SNAPSHOT,
        )?),
        SharedValue::Nil => Value::Nil,
        SharedValue::Boolean(value) => Value::Boolean(value),
        SharedValue::Number(value) => Value::Number(value),
        SharedValue::Bytes(value) => Value::String(lua.create_string(value)),
        SharedValue::Array(values) => {
            let table = lua.create_table();
            for (index, value) in (1usize..).zip(values) {
                table.raw_set(index, from_shared(lua, value)?)?;
            }
            Value::Table(table)
        }
        SharedValue::Object(values) => {
            let table = lua.create_table();
            for (key, value) in values {
                table.raw_set(key, from_shared(lua, value)?)?;
            }
            Value::Table(table)
        }
    })
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::super::lua_audio::AUDIO_TEST_LOCK;
    use super::super::luau_audio_shared::{MAX_SHARED_BYTES, MAX_SHARED_NODES};
    use super::*;
    use crate::vm::{LuaScriptInstance, ScriptVm};
    use std::time::{Duration, Instant};

    #[test]
    fn shared_blob_region_main_api_and_scoped_view() {
        let lua = Lua::new();
        let audio = lua.create_table();
        install(&lua, &audio).unwrap();
        lua.globals().set("Audio", audio).unwrap();
        lua.load(
            r#"
            local source = buffer.fromstring("abc")
            local blob = Audio.Blob.from(source)
            buffer.writeu8(source,0,90)
            assert(buffer.tostring(blob:toBuffer()) == "abc")
            local out=buffer.fromstring("zzzz")
            assert(blob:read(1,out)==2 and buffer.tostring(out)=="bczz")
            local region=Audio.Region.create(9)
            assert(region:atomicStore(0,4294967295)==0)
            assert(region:atomicAdd(0,2)==4294967295)
            assert(region:atomicCas(0,1,9)==1 and region:atomicLoad(0)==9)
            local saved
            assert(region:tryExclusive(function(view)
                saved=view
                view:setU32(4,123)
                assert(view:getU32(4)==123)
                assert(not pcall(function() region:tryExclusive(function()end,0) end))
            end,0))
            assert(not pcall(function() saved:getU32(4) end))
            assert(not pcall(function() region:tryExclusive(function()error("trap")end,0) end))
            assert(region.poisoned and region:tryExclusive(function()end,0))
            local ring=Audio.Ring.create(256)
            assert(ring:send({blob=blob,region=region}))
            local value=ring:receive()
            assert(value.region:atomicLoad(0)==9)
            assert(buffer.tostring(value.blob:toBuffer())=="abc")
        "#,
        )
        .exec()
        .unwrap();
    }

    #[test]
    fn audio_message_past_the_value_limit_is_a_script_error() {
        let lua = Lua::new();
        let audio = lua.create_table();
        install(&lua, &audio).unwrap();
        lua.globals().set("Audio", audio).unwrap();
        // A 2048-slot table reached 2049 times is 4,198,402 values once
        // copied, from about 64 KiB of script memory.
        lua.load(
            r#"
            local leaf = {}
            for i = 1, 2048 do leaf[i] = true end
            local root = {}
            for i = 1, 2049 do root[i] = leaf end
            local ring = Audio.Ring.create(16)
            local ok, err = pcall(function() return ring:send(root) end)
            assert(not ok and string.find(tostring(err), "4194304 values"), tostring(err))
            assert(ring:send({leaf}) == false)
        "#,
        )
        .exec()
        .unwrap();
    }

    #[test]
    fn pcm_readers_are_charged_to_the_shared_budget() {
        let lua = Lua::new();
        lua.set_app_data(ProcessorSharedBudget(Arc::new(SharedBudget::new(1 << 20))));
        let audio = lua.create_table();
        install(&lua, &audio).unwrap();
        lua.globals().set("Audio", audio).unwrap();
        // Each reader holds 4,096 scratch and 4,112 record bytes; before they
        // were charged, readers could be created without bound.
        lua.load(
            r#"
            local descriptor = {
                pcmStream = true,
                ring = Audio.Ring.create(4116),
                seeks = Audio.Region.create(8),
                sampleRate = 48000,
                channels = 1,
                chunkFrames = 1024,
            }
            local readers = {}
            local ok, err
            for i = 1, 200 do
                ok, err = pcall(Audio.streamReader, descriptor)
                if not ok then break end
                readers[i] = err
            end
            assert(not ok and string.find(tostring(err), "shared memory budget exceeded"), tostring(err))
            assert(#readers > 100, #readers)
        "#,
        )
        .exec()
        .unwrap();
    }

    #[test]
    fn shared_value_limits_are_charged_before_copying() {
        let lua = Lua::new();
        let deep: Value = lua
            .load("local t = {} for i = 1, 64 do t = {t} end return t")
            .eval()
            .unwrap();
        let error = shared_value(&deep).unwrap_err().to_string();
        assert!(error.contains("nesting exceeds 64 tables"), "{error}");
        let string = Value::String(lua.create_string(vec![b'x'; 100]));
        let error = to_shared(
            &string,
            &mut Vec::new(),
            &mut SharedValueBudget::with_limits(MAX_SHARED_NODES, 104),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("shared value too large"), "{error}");
        let table: Value = lua.load("return {a = 1, b = 2}").eval().unwrap();
        let error = to_shared(
            &table,
            &mut Vec::new(),
            &mut SharedValueBudget::with_limits(2, MAX_SHARED_BYTES),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("exceeds 2 values"), "{error}");
    }

    #[test]
    fn pcm_read_into_discards_the_entire_call_when_seek_occurs_between_chunks() {
        use super::super::luau_audio_samples::{PcmStreamDescriptor, PcmStreamReader};
        let descriptor =
            PcmStreamDescriptor::new(256, 48_000, 1, 1, Arc::new(SharedBudget::default())).unwrap();
        let record = |generation: u32, sample: f32| {
            let mut bytes = Vec::new();
            bytes.extend(generation.to_le_bytes());
            bytes.extend(0u32.to_le_bytes());
            bytes.extend(0f64.to_le_bytes());
            bytes.extend(sample.to_le_bytes());
            bytes
        };
        descriptor.ring.write_record(&record(0, 1.0)).unwrap();
        descriptor.ring.write_record(&record(0, 2.0)).unwrap();
        let mut reader = ScriptedPcmReader {
            reader: PcmStreamReader::new(descriptor.clone()).unwrap(),
            scratch: vec![0; 4],
            _reservation: Arc::new(SharedBudget::default()).reserve_decode(4).unwrap(),
        };
        let mut output = [0u8; 8];
        let mut seek = true;
        let count = reader
            .read_into(output.len(), |offset, bytes| {
                output[offset..offset + bytes.len()].copy_from_slice(bytes);
                if seek {
                    seek = false;
                    descriptor.bump_generation().unwrap();
                    descriptor.ring.write_record(&record(1, 3.0)).unwrap();
                }
            })
            .unwrap();
        assert_eq!(count, 0);
        assert_eq!(output, [0; 8]);
        assert_eq!(
            reader
                .read_into(output.len(), |offset, bytes| output
                    [offset..offset + bytes.len()]
                    .copy_from_slice(bytes))
                .unwrap(),
            1
        );
        assert_eq!(f32::from_le_bytes(output[..4].try_into().unwrap()), 3.0);
    }
    fn compile(source: &str) -> Vec<u8> {
        crate::luau::compile_raw(source.as_bytes())
    }
    fn register(vm: &ScriptVm, name: &str, source: &str) {
        vm.register_audio_processor_module(name, &compile(source))
            .unwrap();
    }
    fn instance(vm: &ScriptVm, source: &str) -> LuaScriptInstance {
        vm.install_rive_globals().unwrap();
        let table: Table = vm.lua().load(source).eval().unwrap();
        let mut owned = vm.script_instance_from_table(table);
        assert!(owned.call_init_with_optional_factory(None).unwrap());
        owned
    }
    fn wait_running(vm: &ScriptVm) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let state: String = vm.lua().load("return retained.state").eval().unwrap();
            if state == "running" {
                return;
            }
            assert_eq!(
                state,
                "starting",
                "processor failed: {:?}",
                vm.lua()
                    .load("return retained.failed")
                    .eval::<Option<String>>()
                    .unwrap()
            );
            assert!(
                Instant::now() < deadline,
                "processor initialization did not finish"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    const PROCESSOR: &str = r#"
        return {
            init = function(self, rate, frames, channels, input)
                assert(mainOnly == nil, 'main VM leaked into audio VM')
                self.channels = channels
                self.gain = input.gain
                self.messages = input.messages
                self.meter = input.meter
                self.next = {}
            end,
            process = function(self, out, frames, startFrame)
                while self.messages:receiveInto(self.next) do
                    self.gain = self.next.gain
                end
                for i = 0, frames * self.channels - 1 do
                    buffer.writef32(out, i * 4, self.gain)
                end
                self.meter:publish({gain=self.gain, frame=startFrame})
            end,
        }
    "#;

    #[test]
    fn authored_audio_uses_isolated_module_and_shared_channels() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let engine = AudioEngine::make_and_store(2, 48000).unwrap();
        let vm = ScriptVm::new();
        register(&vm, "tone", PROCESSOR);
        let owned = instance(
            &vm,
            r#"
            return {init=function(self)
                mainOnly = 123
                messages = Audio.Ring.create(1024)
                meter = Audio.Snapshot.create(1024)
                assert(meter:latest() == nil)
                retained = Audio.start('tone', {gain=0.25, messages=messages, meter=meter})
                return true
            end}
        "#,
        );
        wait_running(&vm);
        let mut frames = vec![0.0; engine.buffer_frames() as usize * 2];
        engine.read_audio_frames(&mut frames);
        assert!(frames.iter().all(|v| *v == 0.25));
        vm.lua()
            .load("assert(meter:latest().value.gain == 0.25); assert(messages:send({gain=0.5}))")
            .exec()
            .unwrap();
        engine.read_audio_frames(&mut frames);
        assert!(frames.iter().all(|v| *v == 0.5));
        vm.lua()
            .load("assert(meter:latest().value.gain == 0.5)")
            .exec()
            .unwrap();
        drop(owned);
        vm.lua()
            .load("assert(retained.state == 'stopped'); retained:stop()")
            .exec()
            .unwrap();
        engine.read_audio_frames(&mut frames);
        assert!(frames.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn authored_audio_uses_existing_script_asset_registration() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let engine = AudioEngine::make_and_store(2, 48000).unwrap();
        let vm = ScriptVm::new();
        let mut payload = vec![0]; // Existing unsigned ScriptAsset envelope.
        payload.extend(compile(PROCESSOR));
        vm.register_module("asset-tone", &payload).unwrap();
        let _owned = instance(
            &vm,
            "return {init=function(self) retained=Audio.start('asset-tone',{gain=0.125,messages=Audio.Ring.create(1024),meter=Audio.Snapshot.create(1024)}); return true end}",
        );
        wait_running(&vm);
        let mut frames = vec![0.0; engine.buffer_frames() as usize * 2];
        engine.read_audio_frames(&mut frames);
        assert!(frames.iter().all(|value| *value == 0.125));
    }

    #[test]
    fn authored_audio_retention_does_not_restrict_ordinary_module_keys() {
        let vm = ScriptVm::new();
        let bytes = compile("return {}");
        let mut payload = vec![0];
        payload.extend_from_slice(&bytes);
        vm.register_module("", &payload).unwrap();
        // The retention helper accepts exact ordinary registry identities; a
        // processor load separately handles what its bytecode loader accepts.
        register_module(vm.lua(), "embedded\0key", Arc::from(bytes)).unwrap();
        let modules = vm.lua().app_data_ref::<ProcessorModules>().unwrap();
        assert!(modules.0.borrow().contains_key(""));
        assert!(modules.0.borrow().contains_key("embedded\0key"));
    }

    #[test]
    fn utility_module_replace_and_rollback_keep_processor_modules_in_sync() {
        let vm = ScriptVm::new();
        let v1 = compile("return { v = 1 }");
        let v2 = compile("return { v = 2 }");

        let r1 = nux_runtime::ScriptingVm::register_script_assets(
            &vm,
            &[nux_runtime::ScriptAssetRegistration {
                name: "proc_mod",
                bytecode: &v1,
                is_protocol: false,
                missing_dependencies: Vec::new(),
            }],
        );
        assert!(r1[0].completed, "v1 registers cleanly: {:?}", r1[0].error);
        assert_eq!(
            module_bytecode(vm.lua(), "proc_mod").as_deref(),
            Some(v1.as_slice()),
            "initial utility module registration populates ProcessorModules"
        );

        let prev_v1 = nux_runtime::ScriptingVm::clear_cached_module(&vm, "proc_mod")
            .expect("v1 rollback token");
        assert!(module_bytecode(vm.lua(), "proc_mod").is_none());
        let r2 = nux_runtime::ScriptingVm::register_script_assets(
            &vm,
            &[nux_runtime::ScriptAssetRegistration {
                name: "proc_mod",
                bytecode: &v2,
                is_protocol: false,
                missing_dependencies: Vec::new(),
            }],
        );
        assert!(r2[0].completed, "v2 registers cleanly: {:?}", r2[0].error);
        assert_eq!(
            module_bytecode(vm.lua(), "proc_mod").as_deref(),
            Some(v2.as_slice()),
            "replacing a utility module refreshes ProcessorModules"
        );
        drop(prev_v1);

        let prev_v2 = nux_runtime::ScriptingVm::clear_cached_module(&vm, "proc_mod")
            .expect("v2 rollback token");
        assert!(module_bytecode(vm.lua(), "proc_mod").is_none());
        nux_runtime::ScriptingVm::restore_cached_module(&vm, "proc_mod", prev_v2);
        assert_eq!(
            module_bytecode(vm.lua(), "proc_mod").as_deref(),
            Some(v2.as_slice()),
            "rollback must restore ProcessorModules to v2"
        );
        match vm
            .registered_module("proc_mod")
            .expect("_MODULES['proc_mod']")
        {
            Value::Table(t) => assert_eq!(t.raw_get::<i64>("v").expect("v"), 2),
            other => panic!("expected restored table, got {other:?}"),
        }
    }

    #[test]
    fn authored_audio_require_resolves_registered_bytes_in_processor_vm() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let engine = AudioEngine::make_and_store(2, 48000).unwrap();
        let vm = ScriptVm::new();
        register(&vm, "gain", "return {value=0.375}");
        register(
            &vm,
            "dependent",
            r#"
            local gain = require('gain')
            return {
                init=function(self,rate,frames,channels,input) self.channels=channels end,
                process=function(self,out,frames,startFrame)
                    for i=0,frames*self.channels-1 do buffer.writef32(out,i*4,gain.value) end
                end,
            }
        "#,
        );
        let _owned = instance(
            &vm,
            "return {init=function(self) retained=Audio.start('dependent'); return true end}",
        );
        wait_running(&vm);
        let mut frames = vec![0.0; engine.buffer_frames() as usize * 2];
        engine.read_audio_frames(&mut frames);
        assert!(frames.iter().all(|value| *value == 0.375));
    }

    #[test]
    fn authored_audio_logs_are_delivered_once_on_the_main_thread() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let engine = AudioEngine::make_and_store(2, 48000).unwrap();
        let vm = ScriptVm::new();
        let main_thread = std::thread::current().id();
        let lines = Rc::new(RefCell::new(Vec::new()));
        let captured = lines.clone();
        vm.set_log_sink(move |_, bytes| {
            assert_eq!(std::thread::current().id(), main_thread);
            captured
                .borrow_mut()
                .push(String::from_utf8_lossy(bytes).into_owned());
        });
        register(
            &vm,
            "logger",
            r#"return {
            init=function(self,rate,frames,channels,input) print('processor init'); end,
            process=function(self,out,frames,startFrame)
                if not self.printed then print('processor block'); self.printed=true end
            end,
        }"#,
        );
        let _owned = instance(
            &vm,
            "return {init=function(self) retained=Audio.start('logger'); return true end}",
        );
        wait_running(&vm);
        let mut frames = vec![0.0; engine.buffer_frames() as usize * 2];
        engine.read_audio_frames(&mut frames);
        assert!(
            lines.borrow().is_empty(),
            "audio thread must not invoke the application log sink"
        );
        poll(vm.lua());
        let observed = lines.borrow().clone();
        assert!(observed.iter().any(|line| line.contains("processor init")));
        assert!(observed.iter().any(|line| line.contains("processor block")));
        poll(vm.lua());
        assert_eq!(
            *lines.borrow(),
            observed,
            "processor log polling must drain each line once"
        );
    }

    #[test]
    fn authored_audio_idle_initialization_failure_is_polled_once() {
        use nux_runtime::ScriptingVm;
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let _engine = AudioEngine::make_and_store(2, 48000).unwrap();
        let vm = ScriptVm::new();
        let lines = Rc::new(RefCell::new(Vec::new()));
        let captured = lines.clone();
        vm.set_log_sink(move |_, bytes| {
            captured
                .borrow_mut()
                .push(String::from_utf8_lossy(bytes).into_owned())
        });
        register(
            &vm,
            "failed-init",
            "return {init=function() error('audio init rejected') end, process=function() end}",
        );
        let _owned = instance(
            &vm,
            "return {init=function(self) retained=Audio.start('failed-init'); return true end}",
        );
        assert!(ScriptingVm::has_pending_async_work(&vm));
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut delivered = false;
        while !lines
            .borrow()
            .iter()
            .any(|line| line.contains("audio init rejected"))
        {
            delivered |= ScriptingVm::poll_async_work(&vm).unwrap();
            assert!(
                Instant::now() < deadline,
                "idle runtime did not report initialization failure"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(delivered);
        for _ in 0..3 {
            ScriptingVm::poll_async_work(&vm).unwrap();
        }
        assert_eq!(
            lines
                .borrow()
                .iter()
                .filter(|line| line.contains("audio init rejected"))
                .count(),
            1
        );
        // Seeing failure text need not mean the initialization worker has
        // published its final wake yet. Drain until this VM is actually idle.
        while ScriptingVm::has_pending_async_work(&vm) {
            ScriptingVm::poll_async_work(&vm).unwrap();
            assert!(
                Instant::now() < deadline,
                "failed processor kept idle VM pending"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!ScriptingVm::has_pending_async_work(&vm));
        assert_eq!(
            lines
                .borrow()
                .iter()
                .filter(|line| line.contains("audio init rejected"))
                .count(),
            1
        );
    }

    #[test]
    fn authored_audio_new_start_preserves_retained_failed_processor_events() {
        use nux_runtime::ScriptingVm;
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let engine = AudioEngine::make_and_store(2, 48000).unwrap();
        let vm = ScriptVm::new();
        let lines = Rc::new(RefCell::new(Vec::new()));
        let captured = lines.clone();
        vm.set_log_sink(move |_, bytes| {
            captured
                .borrow_mut()
                .push(String::from_utf8_lossy(bytes).into_owned())
        });
        register(
            &vm,
            "failed-process",
            "return {init=function() end, process=function() print('last processor line'); error('audio block rejected') end}",
        );
        register(
            &vm,
            "silent",
            "return {init=function() end, process=function() end}",
        );
        let mut owned = instance(
            &vm,
            "return {init=function(self) retained=Audio.start('failed-process'); return true end, advance=function(self) self.second=Audio.start('silent'); return true end}",
        );
        wait_running(&vm);
        let mut frames = vec![0.0; engine.buffer_frames() as usize * 2];
        engine.read_audio_frames(&mut frames);
        // Exercise admission before ordinary callback polling, while the old
        // failed handle is still externally retained and its events undelivered.
        owned
            .call_method_value_with_current_budget(super::super::ScriptMethod::Advance, &[])
            .unwrap();
        ScriptingVm::poll_async_work(&vm).unwrap();
        assert_eq!(
            lines
                .borrow()
                .iter()
                .filter(|line| line.contains("last processor line"))
                .count(),
            1
        );
        assert_eq!(
            lines
                .borrow()
                .iter()
                .filter(|line| line.contains("audio block rejected"))
                .count(),
            1
        );
        ScriptingVm::poll_async_work(&vm).unwrap();
        assert_eq!(
            lines
                .borrow()
                .iter()
                .filter(|line| line.contains("audio block rejected"))
                .count(),
            1
        );
    }

    #[test]
    fn authored_audio_invalid_input_and_shared_backpressure_are_visible() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let vm = ScriptVm::new();
        register(&vm, "tone", PROCESSOR);
        let _owned = instance(
            &vm,
            r#"
            return {init=function(self)
                local function rejects(f) assert(not pcall(f)) end
                rejects(function() Audio.start('missing') end)
                rejects(function() Audio.start('tone', {}, {hardBlocks=-1}) end)
                rejects(function() Audio.start('tone', {}, {hardBlocks=0.5}) end)
                local cyclic = {}; cyclic.self = cyclic
                rejects(function() Audio.start('tone', cyclic) end)
                rejects(function() Audio.start('tone', {callback=function() end}) end)
                local q = Audio.Ring.create(128)
                local full = false
                for i=1,1000 do
                    if not q:send({value=i}) then full=true; break end
                end
                assert(full)
                local value = {}; assert(q:receiveInto(value)); assert(value.value == 1)
                local s = Audio.Snapshot.create(1024)
                s:publish({value=7})
                assert(s:latest().value.value == 7)
                assert(s:latest().sequence == s:latest().sequence)
                return true
            end}
        "#,
        );
        assert!(vm.lua().load("Audio.start('tone')").exec().is_err());
    }

    #[test]
    fn authored_audio_caps_live_processors_per_vm() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let _engine = AudioEngine::make_and_store(2, 48000).unwrap();
        let vm = ScriptVm::new();
        register(&vm, "tone", PROCESSOR);
        let _owned = instance(
            &vm,
            r#"
            return {init=function(self)
                local input = {gain=0, messages=Audio.Ring.create(64), meter=Audio.Snapshot.create(64)}
                started = {}
                for i = 1, 100 do
                    local ok, processor = pcall(Audio.start, 'tone', input)
                    if not ok then refusal = tostring(processor); break end
                    started[i] = processor
                end
                count = #started
                -- A stopped processor no longer counts.
                started[1]:stop()
                retained = Audio.start('tone', input)
                return true
            end}
        "#,
        );
        let globals = vm.lua().globals();
        assert_eq!(globals.get::<usize>("count").unwrap(), MAX_LIVE_PROCESSORS);
        let refusal: String = globals.get("refusal").unwrap();
        assert!(
            refusal.contains("Audio.start: at most 64 processors may run at once"),
            "{refusal}"
        );
        wait_running(&vm);
        vm.lua()
            .load("for _, processor in ipairs(started) do processor:stop() end retained:stop()")
            .exec()
            .unwrap();
    }

    #[test]
    fn authored_audio_vm_teardown_stops_retained_instance_and_handle() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let engine = AudioEngine::make_and_store(2, 48000).unwrap();
        let vm = ScriptVm::new();
        register(&vm, "tone", PROCESSOR);
        let owned = instance(
            &vm,
            "return {init=function(self) retained=Audio.start('tone',{gain=0.1,messages=Audio.Ring.create(1024),meter=Audio.Snapshot.create(1024)}); return true end}",
        );
        wait_running(&vm);
        let retained: crate::luau::AnyUserData = vm.lua().globals().get("retained").unwrap();
        drop(vm);
        assert_eq!(
            retained.borrow::<ScriptedProcessor>().unwrap().0.state(),
            "stopped"
        );
        let handle = retained.borrow::<ScriptedProcessor>().unwrap().0.clone();
        assert!(
            !handle.has_pending_work(),
            "a retained userdata must not keep the dropped VM globally awake"
        );
        assert!(
            !handle.poll_notification(),
            "owner teardown must consume the queued wake notification"
        );
        let mut frames = vec![0.0; 256];
        engine.read_audio_frames(&mut frames);
        assert!(frames.iter().all(|v| *v == 0.0));
        drop(owned);
    }

    #[test]
    fn authored_audio_failed_main_init_stops_its_started_processor() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let vm = ScriptVm::new();
        register(&vm, "tone", PROCESSOR);
        vm.install_rive_globals().unwrap();
        let table: Table = vm.lua().load("return {init=function(self) retained=Audio.start('tone',{gain=0.1,messages=Audio.Ring.create(1024),meter=Audio.Snapshot.create(1024)}); return false end}").eval().unwrap();
        let mut owned = vm.script_instance_from_table(table);
        assert!(!owned.call_init_with_optional_factory(None).unwrap());
        vm.lua()
            .load("assert(retained.state == 'stopped')")
            .exec()
            .unwrap();
    }

    #[test]
    fn ring_send_and_snapshot_publish_accept_native_luau_integers() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        vm.lua()
            .load(
                r#"
                local ring = Audio.Ring.create(1024)
                local snap = Audio.Snapshot.create(1024)
                local b = buffer.create(8)
                buffer.writei32(b, 0, 1)
                local k1 = buffer.readinteger(b, 0)
                buffer.writei32(b, 0, 2)
                local k2 = buffer.readinteger(b, 0)
                buffer.writei32(b, 0, 42)
                local v42 = buffer.readinteger(b, 0)
                assert(typeof(v42) == 'integer', 'expected native integer, got ' .. typeof(v42))

                assert(ring:send(v42))
                assert(ring:receive() == 42)

                local arr = {}
                arr[k1] = v42
                arr[k2] = k2
                assert(ring:send(arr))
                local got = ring:receive()
                assert(got[1] == 42 and got[2] == 2)

                snap:publish({ value = v42, list = arr })
                local latest = snap:latest()
                assert(latest.value.value == 42)
                assert(latest.value.list[1] == 42 and latest.value.list[2] == 2)
                "#,
            )
            .exec()
            .unwrap();
    }

    #[test]
    fn region_try_exclusive_preserves_structured_callback_destructed_error() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        vm.lua()
            .scope(|scope| {
                let revoked = scope.create_function(|_, ()| Ok(()))?;
                vm.lua().globals().set("revoked_cb", revoked)
            })
            .unwrap();
        let err = vm
            .lua()
            .load(
                r#"
                local region = Audio.Region.create(64)
                region:tryExclusive(revoked_cb, 1)
                "#,
            )
            .exec()
            .unwrap_err();
        let crate::luau::Error::CallbackError { cause, .. } = &err else {
            panic!("expected structured CallbackDestructed error, got: {err:?}");
        };
        assert_eq!(*cause, crate::luau::CallbackCause::CallbackDestructed);
    }

    #[test]
    fn expired_region_view_rejects_read_and_write() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        vm.lua()
            .load(
                r#"
                local region = Audio.Region.create(64)
                local saved
                assert(region:tryExclusive(function(view)
                    saved = view
                    local src = buffer.create(4)
                    buffer.writeu32(src, 0, 0x12345678)
                    view:write(0, src)
                    local dst = buffer.create(4)
                    view:read(0, dst)
                    assert(buffer.readu32(dst, 0) == 0x12345678)
                end, 1))
                local buf = buffer.create(4)
                local ok_r, err_r = pcall(function() saved:read(0, buf) end)
                assert(not ok_r and string.find(tostring(err_r), 'expired', 1, true), tostring(err_r))
                local ok_w, err_w = pcall(function() saved:write(0, buf) end)
                assert(not ok_w and string.find(tostring(err_w), 'expired', 1, true), tostring(err_w))
                "#,
            )
            .exec()
            .unwrap();
    }

    #[test]
    fn audio_messages_normalize_negative_zero_to_positive_zero() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let (ring_scalar, ring_arr, ring_rec, snap_scalar, snap_rec): (f64, f64, f64, f64, f64) =
            vm.lua()
                .load(
                    r#"
                    local ring = Audio.Ring.create(1024)
                    assert(ring:send(-0.0))
                    assert(ring:send({ -0.0 }))
                    assert(ring:send({ v = -0.0 }))
                    local s = ring:receive()
                    local a = ring:receive()
                    local r = ring:receive()

                    local snap = Audio.Snapshot.create(1024)
                    snap:publish(-0.0)
                    local ss = snap:latest().value
                    snap:publish({ v = -0.0 })
                    local sr = snap:latest().value
                    return 1 / s, 1 / a[1], 1 / r.v, 1 / ss, 1 / sr.v
                    "#,
                )
                .eval()
                .unwrap();
        for (name, inv) in [
            ("ring scalar", ring_scalar),
            ("ring array", ring_arr),
            ("ring record", ring_rec),
            ("snapshot scalar", snap_scalar),
            ("snapshot record", snap_rec),
        ] {
            assert!(
                inv.is_infinite() && inv.is_sign_positive(),
                "{name} must normalize -0.0 to +0.0 (1 / x == +inf), got {inv}"
            );
        }
    }
}

struct ScriptedBlob(Arc<SharedBlob>);

fn check_audio_blob(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedBlob>>, HostError> {
    check_tagged_userdata::<ScriptedBlob>(ctx, 1, userdata_tags::AUDIO_BLOB, "AudioBlob")
}

fn audio_blob_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_blob(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"size".len())? else {
        return push_cached_method(ctx, AUDIO_BLOB_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"size" => {
            let size = borrow_tagged(&cell, "AudioBlob")?.0.size();
            ctx.push(size as f64)?;
            Ok(1)
        }
        _ => push_cached_method(ctx, AUDIO_BLOB_METHODS_KEY, key),
    }
}

fn audio_blob_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"read" => audio_blob_read(ctx),
        b"toBuffer" => audio_blob_to_buffer(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of AudioBlob",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn audio_blob_read(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_blob(ctx)?;
    let offset = get_arg::<usize>(ctx, 2)?;
    let buffer = ctx.get::<vm::Buffer>(3)?;
    let blob = Arc::clone(&borrow_tagged(&cell, "AudioBlob")?.0);
    let count = buffer.with_bytes_mut(ctx, |bytes| blob.read(offset, bytes))?;
    ctx.push(count as f64)?;
    Ok(1)
}

fn audio_blob_to_buffer(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_blob(ctx)?;
    let blob = Arc::clone(&borrow_tagged(&cell, "AudioBlob")?.0);
    let buffer = ctx.create_buffer(blob.size())?;
    buffer.with_bytes_mut(ctx, |bytes| {
        blob.read(0, bytes);
    })?;
    ctx.push(buffer)?;
    Ok(1)
}

struct ScriptedRegion(Arc<SharedRegion>);
#[derive(Default)]
struct RegionHeld(Cell<bool>);

struct RegionHeldGuard(Rc<RegionHeld>);
impl Drop for RegionHeldGuard {
    fn drop(&mut self) {
        self.0.0.set(false);
    }
}

struct ScopedRegionGuard {
    scoped: Rc<RefCell<Option<RegionGuard>>>,
    poison_on_drop: bool,
}
impl Drop for ScopedRegionGuard {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.scoped.try_borrow_mut() {
            if self.poison_on_drop
                && let Some(guard) = slot.as_ref()
            {
                guard.poison();
            }
            slot.take();
        }
    }
}

struct ScriptedRegionView(Rc<RefCell<Option<RegionGuard>>>);

fn check_region_view(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedRegionView>>, HostError> {
    check_tagged_userdata::<ScriptedRegionView>(
        ctx,
        1,
        userdata_tags::AUDIO_REGION_VIEW,
        "AudioRegionView",
    )
}

fn region_view_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"read" => region_view_read(ctx),
        b"write" => region_view_write(ctx),
        b"getU32" => region_view_get_u32(ctx),
        b"setU32" => region_view_set_u32(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of AudioRegionView",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn region_view_read(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_region_view(ctx)?;
    let offset = get_arg::<usize>(ctx, 2)?;
    let buffer = ctx.get::<vm::Buffer>(3)?;
    let scoped = Rc::clone(&borrow_tagged(&cell, "AudioRegionView")?.0);
    let guard = crate::SafeRefCell::safe_borrow(&*scoped).map_err(Error::into_host)?;
    let guard = guard
        .as_ref()
        .ok_or_else(|| HostError::new("region view has expired"))?;
    buffer
        .with_bytes_mut(ctx, |bytes| guard.read(offset, bytes))?
        .map_err(HostError::new)?;
    Ok(0)
}

fn region_view_write(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_region_view(ctx)?;
    let offset = get_arg::<usize>(ctx, 2)?;
    let buffer = ctx.get::<vm::Buffer>(3)?;
    let scoped = Rc::clone(&borrow_tagged(&cell, "AudioRegionView")?.0);
    let guard = crate::SafeRefCell::safe_borrow(&*scoped).map_err(Error::into_host)?;
    let guard = guard
        .as_ref()
        .ok_or_else(|| HostError::new("region view has expired"))?;
    buffer
        .with_bytes(ctx, |bytes| guard.write(offset, bytes))?
        .map_err(HostError::new)?;
    Ok(0)
}

fn region_view_get_u32(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_region_view(ctx)?;
    let offset = get_arg::<usize>(ctx, 2)?;
    let scoped = Rc::clone(&borrow_tagged(&cell, "AudioRegionView")?.0);
    let mut bytes = [0; 4];
    {
        let guard = crate::SafeRefCell::safe_borrow(&*scoped).map_err(Error::into_host)?;
        guard
            .as_ref()
            .ok_or_else(|| HostError::new("region view has expired"))?
            .read(offset, &mut bytes)
            .map_err(HostError::new)?;
    }
    ctx.push(f64::from(u32::from_le_bytes(bytes)))?;
    Ok(1)
}

fn region_view_set_u32(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_region_view(ctx)?;
    let offset = get_arg::<usize>(ctx, 2)?;
    let value = get_arg::<u32>(ctx, 3)?;
    let scoped = Rc::clone(&borrow_tagged(&cell, "AudioRegionView")?.0);
    let guard = crate::SafeRefCell::safe_borrow(&*scoped).map_err(Error::into_host)?;
    guard
        .as_ref()
        .ok_or_else(|| HostError::new("region view has expired"))?
        .write(offset, &value.to_le_bytes())
        .map_err(HostError::new)?;
    Ok(0)
}

fn check_region(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedRegion>>, HostError> {
    check_tagged_userdata::<ScriptedRegion>(ctx, 1, userdata_tags::AUDIO_REGION, "AudioRegion")
}

fn region_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"poisoned".len())? else {
        return push_cached_method(ctx, AUDIO_REGION_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"size" => {
            let size = borrow_tagged(&cell, "AudioRegion")?.0.size();
            ctx.push(size as f64)?;
            Ok(1)
        }
        b"poisoned" => {
            let poisoned = borrow_tagged(&cell, "AudioRegion")?.0.poisoned();
            ctx.push(poisoned)?;
            Ok(1)
        }
        _ => push_cached_method(ctx, AUDIO_REGION_METHODS_KEY, key),
    }
}

fn region_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"atomicLoad" => region_atomic_load(ctx),
        b"atomicStore" => region_atomic_store(ctx),
        b"atomicAdd" => region_atomic_add(ctx),
        b"atomicCas" => region_atomic_cas(ctx),
        b"tryExclusive" => region_try_exclusive(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of AudioRegion",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn region_atomic_load(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let offset = get_arg::<usize>(ctx, 2)?;
    let value = borrow_tagged(&cell, "AudioRegion")?
        .0
        .atomic_load(offset)
        .map_err(HostError::new)?;
    ctx.push(f64::from(value))?;
    Ok(1)
}

fn region_atomic_store(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let offset = get_arg::<usize>(ctx, 2)?;
    let value = get_arg::<u32>(ctx, 3)?;
    let prev = borrow_tagged(&cell, "AudioRegion")?
        .0
        .atomic_store(offset, value)
        .map_err(HostError::new)?;
    ctx.push(f64::from(prev))?;
    Ok(1)
}

fn region_atomic_add(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let offset = get_arg::<usize>(ctx, 2)?;
    let value = get_arg::<u32>(ctx, 3)?;
    let prev = borrow_tagged(&cell, "AudioRegion")?
        .0
        .atomic_add(offset, value)
        .map_err(HostError::new)?;
    ctx.push(f64::from(prev))?;
    Ok(1)
}

fn region_atomic_cas(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let offset = get_arg::<usize>(ctx, 2)?;
    let expected = get_arg::<u32>(ctx, 3)?;
    let desired = get_arg::<u32>(ctx, 4)?;
    let prev = borrow_tagged(&cell, "AudioRegion")?
        .0
        .atomic_cas(offset, expected, desired)
        .map_err(HostError::new)?;
    ctx.push(f64::from(prev))?;
    Ok(1)
}

// Public upstream host primitive takes seconds. Do not guess private
// AssemblyScript helper defaults: this Luau adapter requires a timeout.
fn region_try_exclusive(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let callback = ctx.get::<vm::Function>(2)?;
    let timeout = get_arg::<f64>(ctx, 3)?;
    if !timeout.is_finite() || timeout < 0.0 {
        return Err(HostError::new("invalid region timeout"));
    }
    let duration = std::time::Duration::try_from_secs_f64(timeout)
        .map_err(|error| HostError::new(error.to_string()))?;
    let region = Arc::clone(&borrow_tagged(&cell, "AudioRegion")?.0);
    let (vm, loan) = ctx.vm_and_loan();
    let held = match vm.app_data::<RegionHeld>() {
        Some(held) => held,
        None => {
            vm.set_app_data(RegionHeld(Cell::new(false)));
            vm.app_data::<RegionHeld>()
                .ok_or_else(|| HostError::new("failed to initialize region lock state"))?
        }
    };
    if held.0.replace(true) {
        return Err(HostError::new("nested region locking is forbidden"));
    }
    let _held_guard = RegionHeldGuard(held);
    let Some(guard) = region.try_lock(duration).map_err(HostError::new)? else {
        ctx.push(false)?;
        return Ok(1);
    };
    let scoped = Rc::new(RefCell::new(Some(guard)));
    let mut scoped_guard = ScopedRegionGuard {
        scoped: Rc::clone(&scoped),
        poison_on_drop: false,
    };
    ensure_audio_processor_tags(vm)?;
    let view = create_tagged_userdata_vm(
        vm,
        ScriptedRegionView(scoped),
        userdata_tags::AUDIO_REGION_VIEW,
    )?;
    scoped_guard.poison_on_drop = true;
    let called: std::result::Result<(), HostError> = crate::luau::run_in_script_boundary(|| {
        let res: std::result::Result<(), vm::Error> = match loan {
            Some(loan) => callback.call_lent(vm, loan, view),
            None => callback.call(vm, view),
        };
        res.map_err(|err| userdata_tags::raise_vm_error(vm, err))
    });
    if called.is_ok() {
        scoped_guard.poison_on_drop = false;
    }
    drop(scoped_guard);
    called?;
    ctx.push(true)?;
    Ok(1)
}
