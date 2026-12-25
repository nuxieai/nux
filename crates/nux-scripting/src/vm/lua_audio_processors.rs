//! Main-script controls for isolated, Luau-authored audio processors.
//!
//! Generic over `nux_luau_vm::LoanFamily` so both `<canvas>` (`ScriptVm`,
//! `LuaLoan`) and `<scene3d>` (`Scene3dVmState`, `NoLoan`) share the exact
//! same frozen `Audio` global, shared channels (`Ring`, `Snapshot`, `Blob`,
//! `Region`), ergonomic `AudioProcessorHandle` sugar, and `AudioProcessorMixer`
//! lifecycle ownership with zero duplicated DSP or codec logic.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use nux_luau_vm::{
    AnyUserData as VmUserData, Buffer as VmBuffer, Function as VmFunction, HostCtx, HostError,
    LoanFamily, Table as VmTable, Value as VmValue, Vm,
};

use super::luau_audio_processor_engine::{
    AudioProcessorMixer, ProcessorHandle, SharedRing, SharedSnapshot, SharedValue,
};
use super::luau_audio_shared::{
    MAX_SHARED_DEPTH, RegionGuard, SHARED_BOOLEAN_BYTES, SHARED_CONTAINER_BYTES,
    SHARED_HANDLE_BYTES, SHARED_NIL_BYTES, SHARED_NUMBER_BYTES, SharedBlob, SharedBudget,
    SharedRegion, SharedValueBudget, shared_bytes_size,
};
use super::userdata_tags::{self, borrow_tagged};
use crate::luau::{Error, Lua, Result};

/// Default capacity of the auto-created `controls` ring injected by `Audio.start`.
pub(crate) const DEFAULT_CONTROLS_RING_BYTES: usize = 2048;
/// Default capacity of the auto-created `meter` snapshot injected by `Audio.start`.
pub(crate) const DEFAULT_METER_SNAPSHOT_BYTES: usize = 1024;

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
pub(crate) struct ProcessorOwner(Rc<ProcessorOwnerInner>);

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

    pub(crate) fn dispose(&self) {
        self.0.dispose();
    }

    fn admit(&self) -> std::result::Result<(), HostError> {
        if self.0.disposed.get() {
            return Err(HostError::new("audio processor owner has been disposed"));
        }
        crate::SafeRefCell::safe_borrow_mut_host(&self.0.processors)?
            .retain(|processor| !processor.can_release());
        Ok(())
    }

    #[cfg(feature = "engine")]
    pub(crate) fn poll_standalone(&self) -> bool {
        let processors: Vec<Rc<OwnedProcessor>> = self
            .0
            .processors
            .try_borrow()
            .map(|list| list.clone())
            .unwrap_or_default();
        let mut changed = false;
        for processor in processors {
            changed |= processor.handle.poll_notification();
            let state = processor.handle.state();
            changed |= processor.observed_state.replace(state) != state;
            if state == "failed" {
                processor.handle.stop();
                let _ = processor.failure_reported.replace(true);
                let _ = processor.handle.take_failure();
            }
            let lines = processor.handle.take_logs();
            changed |= !lines.is_empty();
        }
        if let Ok(mut list) = self.0.processors.try_borrow_mut() {
            list.retain(|processor| !processor.can_release());
        }
        changed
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

/// Processors one script VM may have starting or running at once.
pub(super) const MAX_LIVE_PROCESSORS: usize = 64;

#[derive(Default)]
struct VmOwners(RefCell<Vec<WeakProcessorOwner>>);

/// Dedicated owner installed on single-owner VMs (such as `<scene3d>`), where
/// every callback in that VM belongs to the same scene entry.
struct DedicatedProcessorOwner(ProcessorOwner);

struct ProcessorSharedBudget(Arc<SharedBudget>);
struct ProcessorMemoryLimit(usize);
struct ProcessorHardBlocks(u32);
#[derive(Clone)]
pub(crate) struct ProcessorModules(pub(crate) Rc<RefCell<BTreeMap<String, Arc<[u8]>>>>);

impl Default for ProcessorModules {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(BTreeMap::new())))
    }
}

/// Active host-pull audio mixer bound to a VM. Swappable per callback via
/// [`AudioMixerScope`] when one `ScriptVm` serves multiple `EnginePlayer`s.
pub(crate) struct ProcessorMixer(RefCell<Arc<AudioProcessorMixer>>);

impl ProcessorMixer {
    fn new(mixer: Arc<AudioProcessorMixer>) -> Self {
        Self(RefCell::new(mixer))
    }

    fn current(&self) -> Arc<AudioProcessorMixer> {
        self.0
            .try_borrow()
            .map(|guard| Arc::clone(&*guard))
            .unwrap_or_else(|_| Arc::new(AudioProcessorMixer::new()))
    }

    fn swap(&self, next: Arc<AudioProcessorMixer>) -> Arc<AudioProcessorMixer> {
        match self.0.try_borrow_mut() {
            Ok(mut guard) => std::mem::replace(&mut *guard, next),
            Err(_) => next,
        }
    }
}

/// RAII guard that temporarily redirects a `ScriptVm`'s active
/// [`AudioProcessorMixer`] to a specific player's mixer for the duration of a
/// `<canvas>` callback, restoring the previous mixer on drop.
#[cfg(feature = "engine")]
pub(crate) struct AudioMixerScope {
    lua: Lua,
    previous: Option<Arc<AudioProcessorMixer>>,
}

#[cfg(feature = "engine")]
impl AudioMixerScope {
    pub(crate) fn enter(lua: &Lua, mixer: Arc<AudioProcessorMixer>) -> Self {
        let previous = lua
            .with_vm(|vm| {
                if let Some(binding) = vm.app_data::<ProcessorMixer>() {
                    Ok(Some(binding.swap(mixer)))
                } else {
                    vm.set_app_data(ProcessorMixer::new(mixer));
                    Ok(None)
                }
            })
            .ok()
            .flatten();
        Self {
            lua: lua.clone(),
            previous,
        }
    }
}

#[cfg(feature = "engine")]
impl Drop for AudioMixerScope {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            let _ = self.lua.with_vm(|vm| {
                if let Some(binding) = vm.app_data::<ProcessorMixer>() {
                    let _ = binding.swap(previous);
                }
                Ok(())
            });
        }
    }
}

fn live_owners_vm<L: LoanFamily>(vm: &Vm<L>) -> Vec<ProcessorOwner> {
    vm.app_data::<VmOwners>()
        .and_then(|owners| {
            owners.0.try_borrow().ok().map(|list| {
                list.iter()
                    .filter_map(WeakProcessorOwner::upgrade)
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn live_processors_vm<L: LoanFamily>(vm: &Vm<L>, owner: &ProcessorOwner) -> usize {
    let mut owners = live_owners_vm(vm);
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

pub(super) fn processors(lua: &Lua) -> Vec<ProcessorHandle> {
    lua.with_vm(|vm| {
        Ok(live_owners_vm(vm)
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
            .collect())
    })
    .unwrap_or_default()
}

pub(super) fn has_pending_work(lua: &Lua) -> bool {
    lua.with_vm(|vm| {
        Ok(live_owners_vm(vm).iter().any(|owner| {
            owner
                .0
                .processors
                .try_borrow()
                .is_ok_and(|processors| processors.iter().any(|processor| processor.pending()))
        }))
    })
    .unwrap_or(false)
}

/// Deliver processor events on the ordinary script thread. Release registry
/// borrows before invoking an application-provided logging sink.
pub(super) fn poll(lua: &Lua) -> bool {
    let (owners, mixer) = lua
        .with_vm(|vm| {
            let owners = live_owners_vm(vm);
            let mixer = vm.app_data::<ProcessorMixer>().map(|m| m.current());
            Ok((owners, mixer))
        })
        .unwrap_or_default();
    if let Some(mixer) = mixer {
        mixer.drain_retired();
    }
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
    let _ = lua.with_vm(|vm| {
        if let Some(owners) = vm.app_data::<VmOwners>() {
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
        if let Some(budget) = vm.app_data::<ProcessorSharedBudget>() {
            budget.0.close();
        }
        if let Some(mixer) = vm.app_data::<ProcessorMixer>() {
            mixer.current().drain_retired();
        }
        Ok(())
    });
}

pub(super) fn set_hard_blocks(lua: &Lua, blocks: u32) {
    let _ = lua.with_vm(|vm| {
        vm.set_app_data(ProcessorHardBlocks(blocks));
        Ok(())
    });
}

pub(super) fn set_memory_limit(lua: &Lua, bytes: usize) {
    let _ = lua.with_vm(|vm| {
        vm.set_app_data(ProcessorMemoryLimit(bytes));
        Ok(())
    });
}

pub(super) fn mixer_for_lua(lua: &Lua) -> Arc<AudioProcessorMixer> {
    lua.with_vm(|vm| {
        if let Some(binding) = vm.app_data::<ProcessorMixer>() {
            return Ok(binding.current());
        }
        let mixer = Arc::new(AudioProcessorMixer::new());
        vm.set_app_data(ProcessorMixer::new(Arc::clone(&mixer)));
        Ok(mixer)
    })
    .unwrap_or_else(|_| Arc::new(AudioProcessorMixer::new()))
}

pub(super) fn set_mixer_for_lua(lua: &Lua, mixer: Arc<AudioProcessorMixer>) {
    let _ = lua.with_vm(|vm| {
        if let Some(binding) = vm.app_data::<ProcessorMixer>() {
            let _ = binding.swap(mixer);
        } else {
            vm.set_app_data(ProcessorMixer::new(mixer));
        }
        Ok(())
    });
}

/// Register trusted, validated raw Luau bytecode for isolated audio processors.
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
    lua.with_vm(|vm| {
        let prev = match bytecode {
            Some(bytecode) => {
                if let Some(modules) = vm.app_data::<ProcessorModules>() {
                    modules
                        .0
                        .try_borrow_mut()
                        .ok()
                        .and_then(|mut map| map.insert(name.to_owned(), bytecode))
                } else {
                    let modules = ProcessorModules::default();
                    if let Ok(mut map) = modules.0.try_borrow_mut() {
                        map.insert(name.to_owned(), bytecode);
                    }
                    vm.set_app_data(modules);
                    None
                }
            }
            None => vm.app_data::<ProcessorModules>().and_then(|modules| {
                modules
                    .0
                    .try_borrow_mut()
                    .ok()
                    .and_then(|mut map| map.remove(name))
            }),
        };
        Ok(prev)
    })
    .ok()
    .flatten()
}

#[cfg(test)]
pub(super) fn module_bytecode(lua: &Lua, name: &str) -> Option<Arc<[u8]>> {
    lua.with_vm(|vm| {
        Ok(vm
            .app_data::<ProcessorModules>()
            .and_then(|modules| modules.0.borrow().get(name).cloned()))
    })
    .ok()
    .flatten()
}

// ---- Generic tag installation & helpers over `nux_luau_vm::Vm<L>` -----------

struct AudioProcessorTagsInstalled;

const AUDIO_PROCESSOR_METHODS_KEY: &str = "nuxie.audio_processor.methods";
const AUDIO_BLOB_METHODS_KEY: &str = "nuxie.audio_blob.methods";
const AUDIO_REGION_METHODS_KEY: &str = "nuxie.audio_region.methods";

type GenericHostFn<L> = fn(&mut HostCtx<'_, L>) -> std::result::Result<usize, HostError>;

fn create_guarded_fn<L: LoanFamily>(
    vm: &mut Vm<L>,
    name: &str,
    function: GenericHostFn<L>,
) -> std::result::Result<VmFunction, nux_luau_vm::Error> {
    #[cfg(panic = "unwind")]
    {
        vm.create_host_function(name, move |ctx| {
            crate::luau::run_in_script_boundary(|| function(ctx))
        })
    }
    #[cfg(not(panic = "unwind"))]
    {
        vm.create_fn(name, function)
    }
}

fn register_fns_generic<L: LoanFamily>(
    vm: &mut Vm<L>,
    table: &VmTable,
    fns: &[(&str, GenericHostFn<L>)],
) -> std::result::Result<(), nux_luau_vm::Error> {
    for &(name, function) in fns {
        let f = create_guarded_fn(vm, name, function)?;
        table.set(vm, name, f)?;
    }
    Ok(())
}

fn check_tag_available_generic<L: LoanFamily>(
    vm: &Vm<L>,
    tag: u8,
) -> std::result::Result<(), nux_luau_vm::Error> {
    if vm.is_tag_in_use(tag) {
        return Err(nux_luau_vm::Error::Host(format!(
            "runtime error: built-in userdata tag {tag} is already claimed by a host extension; use Lua::reserve_userdata_tag for external tags"
        )));
    }
    Ok(())
}

fn install_method_table_tag_generic<L: LoanFamily>(
    vm: &mut Vm<L>,
    tag: u8,
    methods: &[(&str, GenericHostFn<L>)],
    metamethods: &[(&str, GenericHostFn<L>)],
) -> std::result::Result<(), nux_luau_vm::Error> {
    if vm.is_tag_in_use(tag) && vm.app_data::<AudioProcessorTagsInstalled>().is_some() {
        return Ok(());
    }
    check_tag_available_generic(vm, tag)?;
    let method_table = vm.create_table()?;
    register_fns_generic(vm, &method_table, methods)?;
    method_table.set_readonly(vm, true)?;

    let metatable = vm.create_table()?;
    metatable.set(vm, "__index", method_table)?;
    register_fns_generic(vm, &metatable, metamethods)?;
    metatable.set_readonly(vm, true)?;
    vm.set_tag_metatable(tag, Some(&metatable))
}

fn install_methods_and_meta_tag_generic<L: LoanFamily>(
    vm: &mut Vm<L>,
    tag: u8,
    methods_key: &str,
    methods: &[(&str, GenericHostFn<L>)],
    metamethods: &[(&str, GenericHostFn<L>)],
) -> std::result::Result<(), nux_luau_vm::Error> {
    if vm.is_tag_in_use(tag) && vm.app_data::<AudioProcessorTagsInstalled>().is_some() {
        return Ok(());
    }
    check_tag_available_generic(vm, tag)?;
    let method_table = vm.create_table()?;
    register_fns_generic(vm, &method_table, methods)?;
    method_table.set_readonly(vm, true)?;
    vm.set_named_registry_value(methods_key, &method_table)?;

    let metatable = vm.create_table()?;
    register_fns_generic(vm, &metatable, metamethods)?;
    metatable.set_readonly(vm, true)?;
    vm.set_tag_metatable(tag, Some(&metatable))
}

fn ensure_audio_processor_tags<L: LoanFamily>(
    vm: &mut Vm<L>,
) -> std::result::Result<(), nux_luau_vm::Error> {
    if vm.app_data::<AudioProcessorTagsInstalled>().is_some() {
        return Ok(());
    }
    install_methods_and_meta_tag_generic(
        vm,
        userdata_tags::AUDIO_PROCESSOR,
        AUDIO_PROCESSOR_METHODS_KEY,
        &[
            ("stop", processor_stop::<L> as GenericHostFn<L>),
            ("send", processor_send::<L>),
            ("latest", processor_latest::<L>),
        ],
        &[
            ("__index", processor_index::<L> as GenericHostFn<L>),
            ("__namecall", processor_namecall::<L>),
        ],
    )?;
    install_method_table_tag_generic(
        vm,
        userdata_tags::AUDIO_RING,
        &[
            ("send", ring_send::<L> as GenericHostFn<L>),
            ("receive", ring_receive::<L>),
            ("receiveInto", ring_receive_into::<L>),
        ],
        &[("__namecall", ring_namecall::<L>)],
    )?;
    install_method_table_tag_generic(
        vm,
        userdata_tags::AUDIO_SNAPSHOT,
        &[
            ("publish", snapshot_publish::<L> as GenericHostFn<L>),
            ("latest", snapshot_latest::<L>),
        ],
        &[("__namecall", snapshot_namecall::<L>)],
    )?;
    install_methods_and_meta_tag_generic(
        vm,
        userdata_tags::AUDIO_BLOB,
        AUDIO_BLOB_METHODS_KEY,
        &[
            ("read", audio_blob_read::<L> as GenericHostFn<L>),
            ("toBuffer", audio_blob_to_buffer::<L>),
        ],
        &[
            ("__index", audio_blob_index::<L> as GenericHostFn<L>),
            ("__namecall", audio_blob_namecall::<L>),
        ],
    )?;
    vm.register_direct_fields::<ScriptedBlob>(
        userdata_tags::AUDIO_BLOB,
        &[("size", |blob| blob.0.size() as f64)],
    )?;
    install_method_table_tag_generic(
        vm,
        userdata_tags::AUDIO_REGION_VIEW,
        &[
            ("read", region_view_read::<L> as GenericHostFn<L>),
            ("write", region_view_write::<L>),
            ("getU32", region_view_get_u32::<L>),
            ("setU32", region_view_set_u32::<L>),
        ],
        &[("__namecall", region_view_namecall::<L>)],
    )?;
    install_methods_and_meta_tag_generic(
        vm,
        userdata_tags::AUDIO_REGION,
        AUDIO_REGION_METHODS_KEY,
        &[
            ("atomicLoad", region_atomic_load::<L> as GenericHostFn<L>),
            ("atomicStore", region_atomic_store::<L>),
            ("atomicAdd", region_atomic_add::<L>),
            ("atomicCas", region_atomic_cas::<L>),
            ("tryExclusive", region_try_exclusive::<L>),
        ],
        &[
            ("__index", region_index::<L> as GenericHostFn<L>),
            ("__namecall", region_namecall::<L>),
        ],
    )?;
    vm.register_direct_fields::<ScriptedRegion>(
        userdata_tags::AUDIO_REGION,
        &[("size", |region| region.0.size() as f64)],
    )?;
    vm.set_app_data(AudioProcessorTagsInstalled);
    Ok(())
}

fn create_tagged_generic<L: LoanFamily, T: 'static>(
    vm: &mut Vm<L>,
    data: T,
    tag: u8,
) -> std::result::Result<VmUserData, HostError> {
    ensure_audio_processor_tags(vm)?;
    crate::luau::run_in_script_boundary(|| {
        Ok(vm.create_userdata_tagged_erased(nux_luau_vm::ErasedUserData::new(data), tag)?)
    })
}

fn check_tagged_generic<L: LoanFamily, T: 'static>(
    ctx: &mut HostCtx<'_, L>,
    n: usize,
    tag: u8,
    expected: &str,
) -> std::result::Result<Rc<RefCell<T>>, HostError> {
    match ctx.to_userdata_tagged::<T>(n, tag) {
        Some(cell) => Ok(cell),
        None => Err(ctx.type_error(n, expected)),
    }
}

fn push_cached_method_generic<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
    methods_key: &str,
    key: VmValue,
) -> std::result::Result<usize, HostError> {
    if matches!(key, VmValue::String(_))
        && let Ok(VmValue::Table(table)) = ctx.named_registry_value(methods_key)
    {
        let method: VmValue = table.raw_get(ctx, key)?;
        ctx.push(method)?;
    } else {
        ctx.push(VmValue::Nil)?;
    }
    Ok(1)
}

fn short_key_bytes_generic<L: LoanFamily>(
    vm: &Vm<L>,
    key: &VmValue,
    max_len: usize,
) -> std::result::Result<Option<Vec<u8>>, HostError> {
    let VmValue::String(s) = key else {
        return Ok(None);
    };
    let len = vm.objlen(key)?;
    if len > max_len {
        return Ok(None);
    }
    Ok(Some(s.as_bytes(vm)?))
}

fn get_usize_arg<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
    index: isize,
) -> std::result::Result<usize, HostError> {
    let value = match ctx.value(index)? {
        VmValue::Integer(v) => v as f64,
        VmValue::Number(v) => v,
        _ => return Err(ctx.type_error(usize::try_from(index).unwrap_or(1), "number")),
    };
    if !value.is_finite() || value < 0.0 || value.fract() != 0.0 || value > usize::MAX as f64 {
        return Err(HostError::new("offset out of range"));
    }
    Ok(value as usize)
}

fn get_u32_arg<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
    index: isize,
) -> std::result::Result<u32, HostError> {
    let value = match ctx.value(index)? {
        VmValue::Integer(v) => v as f64,
        VmValue::Number(v) => v,
        _ => return Err(ctx.type_error(usize::try_from(index).unwrap_or(1), "number")),
    };
    if !value.is_finite() || value < 0.0 || value.fract() != 0.0 || value > u32::MAX as f64 {
        return Err(HostError::new("integer argument out of u32 range"));
    }
    Ok(value as u32)
}

fn get_f64_arg<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
    index: isize,
) -> std::result::Result<f64, HostError> {
    match ctx.value(index)? {
        VmValue::Integer(v) => Ok(v as f64),
        VmValue::Number(v) => Ok(v),
        _ => Err(ctx.type_error(usize::try_from(index).unwrap_or(1), "number")),
    }
}

fn check_arity_host(got: usize, min: usize, max: usize) -> std::result::Result<(), HostError> {
    if got < min || got > max {
        return Err(HostError::new(format!(
            "expected {min}..={max} arguments, got {got}"
        )));
    }
    Ok(())
}

fn byte_capacity_host<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
    allow_empty: bool,
) -> std::result::Result<usize, HostError> {
    check_arity_host(ctx.top(), 1, 1)?;
    let capacity = match ctx.value(1)? {
        VmValue::Integer(value) => value as f64,
        VmValue::Number(value) => value,
        _ => return Err(HostError::new("shared byte capacity must be an integer")),
    };
    if !capacity.is_finite()
        || capacity < 0.0
        || (!allow_empty && capacity == 0.0)
        || capacity.fract() != 0.0
        || capacity > u32::MAX as f64
    {
        return Err(HostError::new("invalid shared byte capacity"));
    }
    Ok(capacity as usize)
}

fn shared_budget_vm<L: LoanFamily>(
    vm: &Vm<L>,
) -> std::result::Result<Arc<SharedBudget>, HostError> {
    vm.app_data::<ProcessorSharedBudget>()
        .map(|budget| Arc::clone(&budget.0))
        .ok_or_else(|| HostError::new("shared audio budget is not installed"))
}

// ---- AudioProcessor userdata -------------------------------------------------

struct ScriptedProcessor {
    handle: ProcessorHandle,
    controls: Option<Arc<SharedRing>>,
    meter: Option<Arc<SharedSnapshot>>,
}

fn check_processor<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<Rc<RefCell<ScriptedProcessor>>, HostError> {
    check_tagged_generic::<L, ScriptedProcessor>(
        ctx,
        1,
        userdata_tags::AUDIO_PROCESSOR,
        "AudioProcessor",
    )
}

fn processor_index<L: LoanFamily>(ctx: &mut HostCtx<'_, L>) -> std::result::Result<usize, HostError> {
    let cell = check_processor(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = short_key_bytes_generic(ctx, &key, b"controls".len())? else {
        return push_cached_method_generic(ctx, AUDIO_PROCESSOR_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"state" => {
            let state = borrow_tagged(&cell, "AudioProcessor")?.handle.state();
            let s = ctx.create_string(state.as_bytes())?;
            ctx.push(s)?;
            Ok(1)
        }
        b"failed" => {
            let err = borrow_tagged(&cell, "AudioProcessor")?.handle.error();
            match err {
                Some(text) => {
                    let s = ctx.create_string(text.as_bytes())?;
                    ctx.push(s)?;
                }
                None => ctx.push(VmValue::Nil)?,
            }
            Ok(1)
        }
        b"controls" => {
            let ring = borrow_tagged(&cell, "AudioProcessor")?.controls.clone();
            match ring {
                Some(ring) => {
                    let ud = create_tagged_generic(ctx, ScriptedRing(ring), userdata_tags::AUDIO_RING)?;
                    ctx.push(ud)?;
                }
                None => ctx.push(VmValue::Nil)?,
            }
            Ok(1)
        }
        b"meter" => {
            let snap = borrow_tagged(&cell, "AudioProcessor")?.meter.clone();
            match snap {
                Some(snap) => {
                    let ud = create_tagged_generic(
                        ctx,
                        ScriptedSnapshot(snap),
                        userdata_tags::AUDIO_SNAPSHOT,
                    )?;
                    ctx.push(ud)?;
                }
                None => ctx.push(VmValue::Nil)?,
            }
            Ok(1)
        }
        _ => push_cached_method_generic(ctx, AUDIO_PROCESSOR_METHODS_KEY, key),
    }
}

fn processor_namecall<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"stop" => processor_stop(ctx),
        b"send" => processor_send(ctx),
        b"latest" => processor_latest(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of AudioProcessor",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn processor_stop<L: LoanFamily>(ctx: &mut HostCtx<'_, L>) -> std::result::Result<usize, HostError> {
    let cell = check_processor(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 0, 0)?;
    borrow_tagged(&cell, "AudioProcessor")?.handle.stop();
    Ok(0)
}

fn processor_send<L: LoanFamily>(ctx: &mut HostCtx<'_, L>) -> std::result::Result<usize, HostError> {
    let cell = check_processor(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 1, 1)?;
    let arg = ctx.value(2)?;
    let shared = shared_value_vm(ctx, &arg)?;
    let ring = borrow_tagged(&cell, "AudioProcessor")?
        .controls
        .clone()
        .ok_or_else(|| HostError::new("audio processor has no controls ring"))?;
    let sent = ring.send(shared).map_err(HostError::new)?;
    ctx.push(sent)?;
    Ok(1)
}

fn processor_latest<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_processor(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 0, 0)?;
    let Some(snap) = borrow_tagged(&cell, "AudioProcessor")?.meter.clone() else {
        ctx.push(VmValue::Nil)?;
        return Ok(1);
    };
    let Some((_seq, value)) = snap.try_latest().map_err(HostError::new)? else {
        ctx.push(VmValue::Nil)?;
        return Ok(1);
    };
    let converted = from_shared_vm(ctx, value)?;
    ctx.push(converted)?;
    Ok(1)
}

// ---- AudioRing userdata ------------------------------------------------------

struct ScriptedRing(Arc<SharedRing>);

fn check_ring<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<Rc<RefCell<ScriptedRing>>, HostError> {
    check_tagged_generic::<L, ScriptedRing>(ctx, 1, userdata_tags::AUDIO_RING, "AudioRing")
}

fn ring_namecall<L: LoanFamily>(ctx: &mut HostCtx<'_, L>) -> std::result::Result<usize, HostError> {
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

fn ring_send<L: LoanFamily>(ctx: &mut HostCtx<'_, L>) -> std::result::Result<usize, HostError> {
    let cell = check_ring(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 1, 1)?;
    let arg = ctx.value(2)?;
    let shared = shared_value_vm(ctx, &arg)?;
    let ring = Arc::clone(&borrow_tagged(&cell, "AudioRing")?.0);
    let sent = ring.send(shared).map_err(HostError::new)?;
    ctx.push(sent)?;
    Ok(1)
}

fn ring_receive<L: LoanFamily>(ctx: &mut HostCtx<'_, L>) -> std::result::Result<usize, HostError> {
    let cell = check_ring(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 0, 0)?;
    let ring = Arc::clone(&borrow_tagged(&cell, "AudioRing")?.0);
    let value = match ring.try_receive().map_err(HostError::new)? {
        Some(value) => from_shared_vm(ctx, value)?,
        None => VmValue::Nil,
    };
    ctx.push(value)?;
    Ok(1)
}

fn ring_receive_into<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_ring(ctx)?;
    let target = ctx.get::<VmTable>(2)?;
    let ring = Arc::clone(&borrow_tagged(&cell, "AudioRing")?.0);
    let Some(value) = ring.try_receive().map_err(HostError::new)? else {
        ctx.push(false)?;
        return Ok(1);
    };
    fill_table_vm(ctx, &target, value)?;
    ctx.push(true)?;
    Ok(1)
}

// ---- AudioSnapshot userdata --------------------------------------------------

struct ScriptedSnapshot(Arc<SharedSnapshot>);

fn check_snapshot<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<Rc<RefCell<ScriptedSnapshot>>, HostError> {
    check_tagged_generic::<L, ScriptedSnapshot>(
        ctx,
        1,
        userdata_tags::AUDIO_SNAPSHOT,
        "AudioSnapshot",
    )
}

fn snapshot_namecall<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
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

fn snapshot_publish<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_snapshot(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 1, 1)?;
    let arg = ctx.value(2)?;
    let shared = shared_value_vm(ctx, &arg)?;
    let snapshot = Arc::clone(&borrow_tagged(&cell, "AudioSnapshot")?.0);
    let published = snapshot.publish(shared).map_err(HostError::new)?;
    ctx.push(published)?;
    Ok(1)
}

fn snapshot_latest<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_snapshot(ctx)?;
    check_arity_host(ctx.top().saturating_sub(1), 0, 0)?;
    let snapshot = Arc::clone(&borrow_tagged(&cell, "AudioSnapshot")?.0);
    let Some((sequence, value)) = snapshot.try_latest().map_err(HostError::new)? else {
        ctx.push(VmValue::Nil)?;
        return Ok(1);
    };
    let table = ctx.create_table()?;
    table.raw_set(ctx, "sequence", sequence as f64)?;
    let converted = from_shared_vm(ctx, value)?;
    table.raw_set(ctx, "value", converted)?;
    ctx.push(table)?;
    Ok(1)
}

fn fill_table_vm<L: LoanFamily>(
    vm: &mut Vm<L>,
    target: &VmTable,
    value: SharedValue,
) -> std::result::Result<(), HostError> {
    let VmValue::Table(source) = from_shared_vm(vm, value)? else {
        return Err(HostError::new(
            "receiveInto requires a record or array message",
        ));
    };
    let existing = target.pairs::<VmValue, VmValue>(vm)?;
    for (key, _) in existing {
        target.raw_set(vm, key, VmValue::Nil)?;
    }
    let entries = source.pairs::<VmValue, VmValue>(vm)?;
    for (key, value) in entries {
        target.raw_set(vm, key, value)?;
    }
    Ok(())
}

// ---- AudioBlob userdata ------------------------------------------------------

struct ScriptedBlob(Arc<SharedBlob>);

fn check_audio_blob<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<Rc<RefCell<ScriptedBlob>>, HostError> {
    check_tagged_generic::<L, ScriptedBlob>(ctx, 1, userdata_tags::AUDIO_BLOB, "AudioBlob")
}

fn audio_blob_index<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_audio_blob(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = short_key_bytes_generic(ctx, &key, b"size".len())? else {
        return push_cached_method_generic(ctx, AUDIO_BLOB_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"size" => {
            let size = borrow_tagged(&cell, "AudioBlob")?.0.size();
            ctx.push(size as f64)?;
            Ok(1)
        }
        _ => push_cached_method_generic(ctx, AUDIO_BLOB_METHODS_KEY, key),
    }
}

fn audio_blob_namecall<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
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

fn audio_blob_read<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_audio_blob(ctx)?;
    let offset = get_usize_arg(ctx, 2)?;
    let buffer = ctx.get::<VmBuffer>(3)?;
    let blob = Arc::clone(&borrow_tagged(&cell, "AudioBlob")?.0);
    let count = buffer.with_bytes_mut(ctx, |bytes| blob.read(offset, bytes))?;
    ctx.push(count as f64)?;
    Ok(1)
}

fn audio_blob_to_buffer<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_audio_blob(ctx)?;
    let blob = Arc::clone(&borrow_tagged(&cell, "AudioBlob")?.0);
    let buffer = ctx.create_buffer(blob.size())?;
    buffer.with_bytes_mut(ctx, |bytes| {
        blob.read(0, bytes);
    })?;
    ctx.push(buffer)?;
    Ok(1)
}

// ---- AudioRegion & AudioRegionView userdata ----------------------------------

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

fn check_region_view<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<Rc<RefCell<ScriptedRegionView>>, HostError> {
    check_tagged_generic::<L, ScriptedRegionView>(
        ctx,
        1,
        userdata_tags::AUDIO_REGION_VIEW,
        "AudioRegionView",
    )
}

fn region_view_namecall<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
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

fn region_view_read<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_region_view(ctx)?;
    let offset = get_usize_arg(ctx, 2)?;
    let buffer = ctx.get::<VmBuffer>(3)?;
    let scoped = Rc::clone(&borrow_tagged(&cell, "AudioRegionView")?.0);
    let guard = crate::SafeRefCell::safe_borrow_host(&*scoped)?;
    let guard = guard
        .as_ref()
        .ok_or_else(|| HostError::new("region view has expired"))?;
    buffer
        .with_bytes_mut(ctx, |bytes| guard.read(offset, bytes))?
        .map_err(HostError::new)?;
    Ok(0)
}

fn region_view_write<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_region_view(ctx)?;
    let offset = get_usize_arg(ctx, 2)?;
    let buffer = ctx.get::<VmBuffer>(3)?;
    let scoped = Rc::clone(&borrow_tagged(&cell, "AudioRegionView")?.0);
    let guard = crate::SafeRefCell::safe_borrow_host(&*scoped)?;
    let guard = guard
        .as_ref()
        .ok_or_else(|| HostError::new("region view has expired"))?;
    buffer
        .with_bytes(ctx, |bytes| guard.write(offset, bytes))?
        .map_err(HostError::new)?;
    Ok(0)
}

fn region_view_get_u32<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_region_view(ctx)?;
    let offset = get_usize_arg(ctx, 2)?;
    let scoped = Rc::clone(&borrow_tagged(&cell, "AudioRegionView")?.0);
    let mut bytes = [0; 4];
    {
        let guard = crate::SafeRefCell::safe_borrow_host(&*scoped)?;
        guard
            .as_ref()
            .ok_or_else(|| HostError::new("region view has expired"))?
            .read(offset, &mut bytes)
            .map_err(HostError::new)?;
    }
    ctx.push(f64::from(u32::from_le_bytes(bytes)))?;
    Ok(1)
}

fn region_view_set_u32<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_region_view(ctx)?;
    let offset = get_usize_arg(ctx, 2)?;
    let value = get_u32_arg(ctx, 3)?;
    let scoped = Rc::clone(&borrow_tagged(&cell, "AudioRegionView")?.0);
    let guard = crate::SafeRefCell::safe_borrow_host(&*scoped)?;
    guard
        .as_ref()
        .ok_or_else(|| HostError::new("region view has expired"))?
        .write(offset, &value.to_le_bytes())
        .map_err(HostError::new)?;
    Ok(0)
}

fn check_region<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<Rc<RefCell<ScriptedRegion>>, HostError> {
    check_tagged_generic::<L, ScriptedRegion>(ctx, 1, userdata_tags::AUDIO_REGION, "AudioRegion")
}

fn region_index<L: LoanFamily>(ctx: &mut HostCtx<'_, L>) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = short_key_bytes_generic(ctx, &key, b"poisoned".len())? else {
        return push_cached_method_generic(ctx, AUDIO_REGION_METHODS_KEY, key);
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
        _ => push_cached_method_generic(ctx, AUDIO_REGION_METHODS_KEY, key),
    }
}

fn region_namecall<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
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

fn region_atomic_load<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let offset = get_usize_arg(ctx, 2)?;
    let value = borrow_tagged(&cell, "AudioRegion")?
        .0
        .atomic_load(offset)
        .map_err(HostError::new)?;
    ctx.push(f64::from(value))?;
    Ok(1)
}

fn region_atomic_store<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let offset = get_usize_arg(ctx, 2)?;
    let value = get_u32_arg(ctx, 3)?;
    let prev = borrow_tagged(&cell, "AudioRegion")?
        .0
        .atomic_store(offset, value)
        .map_err(HostError::new)?;
    ctx.push(f64::from(prev))?;
    Ok(1)
}

fn region_atomic_add<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let offset = get_usize_arg(ctx, 2)?;
    let value = get_u32_arg(ctx, 3)?;
    let prev = borrow_tagged(&cell, "AudioRegion")?
        .0
        .atomic_add(offset, value)
        .map_err(HostError::new)?;
    ctx.push(f64::from(prev))?;
    Ok(1)
}

fn region_atomic_cas<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let offset = get_usize_arg(ctx, 2)?;
    let expected = get_u32_arg(ctx, 3)?;
    let desired = get_u32_arg(ctx, 4)?;
    let prev = borrow_tagged(&cell, "AudioRegion")?
        .0
        .atomic_cas(offset, expected, desired)
        .map_err(HostError::new)?;
    ctx.push(f64::from(prev))?;
    Ok(1)
}

fn raise_vm_error_generic<L: LoanFamily>(vm: &mut Vm<L>, err: nux_luau_vm::Error) -> HostError {
    if let Some(object) = vm.take_error_object() {
        return HostError::from_value(object);
    }
    HostError::from(err)
}

fn region_try_exclusive<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cell = check_region(ctx)?;
    let callback = ctx.get::<VmFunction>(2)?;
    let timeout = get_f64_arg(ctx, 3)?;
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
    let view = create_tagged_generic(
        vm,
        ScriptedRegionView(scoped),
        userdata_tags::AUDIO_REGION_VIEW,
    )?;
    scoped_guard.poison_on_drop = true;
    let called: std::result::Result<(), HostError> = crate::luau::run_in_script_boundary(|| {
        let res: std::result::Result<(), nux_luau_vm::Error> = match loan {
            Some(loan) => callback.call_lent(vm, loan, view),
            None => callback.call(vm, view),
        };
        res.map_err(|err| raise_vm_error_generic(vm, err))
    });
    if called.is_ok() {
        scoped_guard.poison_on_drop = false;
    }
    drop(scoped_guard);
    called?;
    ctx.push(true)?;
    Ok(1)
}

// ---- Audio global table functions (generic over `L: LoanFamily`) ------------

fn active_mixer_vm<L: LoanFamily>(vm: &Vm<L>) -> Arc<AudioProcessorMixer> {
    vm.app_data::<ProcessorMixer>()
        .map(|binding| binding.current())
        .unwrap_or_else(|| Arc::new(AudioProcessorMixer::new()))
}

fn audio_time<L: LoanFamily>(ctx: &mut HostCtx<'_, L>) -> std::result::Result<usize, HostError> {
    let (frame, rate) = active_mixer_vm(ctx).clock();
    ctx.push(f64::from((frame as f64 / f64::from(rate)) as f32))?;
    Ok(1)
}

fn audio_time_frame<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let (frame, _) = active_mixer_vm(ctx).clock();
    ctx.push(frame as f64)?;
    Ok(1)
}

fn audio_sample_rate<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let (_, rate) = active_mixer_vm(ctx).clock();
    ctx.push(f64::from(rate))?;
    Ok(1)
}

fn audio_processor_sample_rate<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let format = active_mixer_vm(ctx).format();
    ctx.push(f64::from(format.sample_rate))?;
    Ok(1)
}

fn audio_processor_channels<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let format = active_mixer_vm(ctx).format();
    ctx.push(f64::from(format.channels))?;
    Ok(1)
}

fn audio_blob_from<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    check_arity_host(ctx.top(), 1, 1)?;
    let arg = ctx.value(1)?;
    let bytes = match arg {
        VmValue::Buffer(buf) => buf.to_vec(ctx)?,
        VmValue::String(s) => s.as_bytes(ctx)?,
        _ => return Err(HostError::new("Blob.from expects a buffer or string")),
    };
    let budget = shared_budget_vm(ctx)?;
    let blob = SharedBlob::with_budget(&bytes, budget).map_err(HostError::new)?;
    let ud = create_tagged_generic(ctx, ScriptedBlob(Arc::new(blob)), userdata_tags::AUDIO_BLOB)?;
    ctx.push(ud)?;
    Ok(1)
}

fn audio_region_create<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cap = byte_capacity_host(ctx, false)?;
    let budget = shared_budget_vm(ctx)?;
    let region = SharedRegion::with_budget(cap, budget).map_err(HostError::new)?;
    let ud = create_tagged_generic(
        ctx,
        ScriptedRegion(Arc::new(region)),
        userdata_tags::AUDIO_REGION,
    )?;
    ctx.push(ud)?;
    Ok(1)
}

fn audio_ring_create<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cap = byte_capacity_host(ctx, false)?;
    let budget = shared_budget_vm(ctx)?;
    let ring = SharedRing::with_budget(cap, budget).map_err(HostError::new)?;
    let ud = create_tagged_generic(ctx, ScriptedRing(Arc::new(ring)), userdata_tags::AUDIO_RING)?;
    ctx.push(ud)?;
    Ok(1)
}

fn audio_snapshot_create<L: LoanFamily>(
    ctx: &mut HostCtx<'_, L>,
) -> std::result::Result<usize, HostError> {
    let cap = byte_capacity_host(ctx, true)?;
    let budget = shared_budget_vm(ctx)?;
    let snapshot = SharedSnapshot::with_budget(cap, budget).map_err(HostError::new)?;
    let ud = create_tagged_generic(
        ctx,
        ScriptedSnapshot(Arc::new(snapshot)),
        userdata_tags::AUDIO_SNAPSHOT,
    )?;
    ctx.push(ud)?;
    Ok(1)
}

type EnrichedStartInput = (
    SharedValue,
    Option<Arc<SharedRing>>,
    Option<Arc<SharedSnapshot>>,
);

/// Inject ergonomic default `controls` ring (2048 B) and `meter` snapshot (1024 B)
/// into `initInput` when `initInput` is `Nil` or a plain `Object` table that has
/// not already supplied or opted out (`false`) of those keys.
fn enrich_start_input(
    input: SharedValue,
    budget: &Arc<SharedBudget>,
) -> std::result::Result<EnrichedStartInput, HostError> {
    let mut map = match input {
        SharedValue::Nil => BTreeMap::new(),
        SharedValue::Object(map) => map,
        other => return Ok((other, None, None)),
    };
    let controls = match map.get("controls") {
        None => {
            let ring = Arc::new(
                SharedRing::with_budget(DEFAULT_CONTROLS_RING_BYTES, Arc::clone(budget))
                    .map_err(HostError::new)?,
            );
            map.insert("controls".to_owned(), SharedValue::Ring(Arc::clone(&ring)));
            Some(ring)
        }
        Some(SharedValue::Ring(existing)) => Some(Arc::clone(existing)),
        Some(_) => None,
    };
    let meter = match map.get("meter") {
        None => {
            let snap = Arc::new(
                SharedSnapshot::with_budget(DEFAULT_METER_SNAPSHOT_BYTES, Arc::clone(budget))
                    .map_err(HostError::new)?,
            );
            map.insert("meter".to_owned(), SharedValue::Snapshot(Arc::clone(&snap)));
            Some(snap)
        }
        Some(SharedValue::Snapshot(existing)) => Some(Arc::clone(existing)),
        Some(_) => None,
    };
    Ok((SharedValue::Object(map), controls, meter))
}

fn current_owner_vm<L: LoanFamily>(vm: &Vm<L>) -> Option<ProcessorOwner> {
    if let Some(frame_ctx) = vm.app_data::<super::view_model::ScriptViewModelFrameContext>() {
        return frame_ctx.audio_processor_owner();
    }
    vm.app_data::<DedicatedProcessorOwner>()
        .map(|dedicated| dedicated.0.clone())
}

fn audio_start<L: LoanFamily>(ctx: &mut HostCtx<'_, L>) -> std::result::Result<usize, HostError> {
    let argc = ctx.top();
    check_arity_host(argc, 1, 2)?;
    let name = match ctx.value(1)? {
        VmValue::String(s) => String::from_utf8(s.as_bytes(ctx)?)
            .map_err(|_| HostError::new("audio processor module name must be UTF-8"))?,
        _ => {
            return Err(HostError::new(
                "Audio.start expects a registered processor module name",
            ));
        }
    };
    let raw_arg = if argc >= 2 {
        ctx.value(2)?
    } else {
        VmValue::Nil
    };
    let parsed_input = shared_value_vm(ctx, &raw_arg)?;
    let hard_blocks = ctx
        .app_data::<ProcessorHardBlocks>()
        .map_or(2, |policy| policy.0);
    let owner = current_owner_vm(ctx).ok_or_else(|| {
        HostError::new("start audio processors in a script instance init or owned callback")
    })?;
    owner.admit()?;
    if live_processors_vm(ctx, &owner) >= MAX_LIVE_PROCESSORS {
        return Err(HostError::new(format!(
            "Audio.start: at most {MAX_LIVE_PROCESSORS} processors may run at once"
        )));
    }
    let modules = match ctx.app_data::<ProcessorModules>() {
        Some(modules) => crate::SafeRefCell::safe_borrow_host(&modules.0)?.clone(),
        None => BTreeMap::new(),
    };
    if !modules.contains_key(&name) {
        return Err(HostError::new(format!(
            "audio processor module '{name}' is not registered"
        )));
    }
    let budget = shared_budget_vm(ctx)?;
    let (input, controls, meter) = enrich_start_input(parsed_input, &budget)?;
    let mixer = active_mixer_vm(ctx);
    let memory_limit = ctx
        .app_data::<ProcessorMemoryLimit>()
        .map_or(16 * 1024 * 1024, |limit| limit.0);
    let processor = ProcessorHandle::start(mixer, name, modules, input, hard_blocks, memory_limit)
        .map_err(HostError::new)?;
    // Retain ownership before allocating the public handle: any subsequent
    // Lua allocation failure is covered by script-instance cleanup.
    crate::SafeRefCell::safe_borrow_mut_host(&owner.0.processors)?.push(Rc::new(
        OwnedProcessor {
            handle: processor.clone(),
            observed_state: Cell::new("starting"),
            failure_reported: Cell::new(false),
        },
    ));
    if let Some(owners) = ctx.app_data::<VmOwners>() {
        let mut tracked = crate::SafeRefCell::safe_borrow_mut_host(&owners.0)?;
        tracked.retain(|owner| owner.0.strong_count() != 0);
        if !tracked
            .iter()
            .any(|tracked| tracked.0.ptr_eq(&owner.downgrade().0))
        {
            tracked.push(owner.downgrade());
        }
    } else {
        ctx.set_app_data(VmOwners(RefCell::new(vec![owner.downgrade()])));
    }
    let ud = create_tagged_generic(
        ctx,
        ScriptedProcessor {
            handle: processor,
            controls,
            meter,
        },
        userdata_tags::AUDIO_PROCESSOR,
    )?;
    ctx.push(ud)?;
    Ok(1)
}

/// Install the frozen `Audio` global table (`Audio.start`, `Audio.Ring`,
/// `Audio.Snapshot`, `Audio.Blob`, `Audio.Region`, `Audio.sampleRate`,
/// `Audio.time`, `Audio.timeFrame`, `Audio.processorSampleRate`,
/// `Audio.processorChannels`) onto any `nux_luau_vm::Vm<L>`.
fn install_audio_global_vm<L: LoanFamily>(
    vm: &mut Vm<L>,
) -> std::result::Result<(), nux_luau_vm::Error> {
    if vm.app_data::<VmOwners>().is_none() {
        vm.set_app_data(VmOwners::default());
    }
    if vm.app_data::<ProcessorModules>().is_none() {
        vm.set_app_data(ProcessorModules::default());
    }
    if vm.app_data::<ProcessorMixer>().is_none() {
        vm.set_app_data(ProcessorMixer::new(Arc::new(AudioProcessorMixer::new())));
    }

    let audio = vm.create_table()?;
    register_fns_generic(
        vm,
        &audio,
        &[
            ("time", audio_time::<L> as GenericHostFn<L>),
            ("timeFrame", audio_time_frame::<L>),
            ("sampleRate", audio_sample_rate::<L>),
            ("processorSampleRate", audio_processor_sample_rate::<L>),
            ("processorChannels", audio_processor_channels::<L>),
            ("start", audio_start::<L>),
        ],
    )?;

    let blob = vm.create_table()?;
    register_fns_generic(vm, &blob, &[("from", audio_blob_from::<L>)])?;
    blob.set_readonly(vm, true)?;
    audio.raw_set(vm, "Blob", blob)?;

    let region = vm.create_table()?;
    register_fns_generic(vm, &region, &[("create", audio_region_create::<L>)])?;
    region.set_readonly(vm, true)?;
    audio.raw_set(vm, "Region", region)?;

    let ring = vm.create_table()?;
    register_fns_generic(vm, &ring, &[("create", audio_ring_create::<L>)])?;
    ring.set_readonly(vm, true)?;
    audio.raw_set(vm, "Ring", ring)?;

    let snapshot = vm.create_table()?;
    register_fns_generic(vm, &snapshot, &[("create", audio_snapshot_create::<L>)])?;
    snapshot.set_readonly(vm, true)?;
    audio.raw_set(vm, "Snapshot", snapshot)?;

    audio.set_readonly(vm, true)?;
    vm.globals()?.set(vm, "Audio", audio)
}

/// Install the `Audio` global on a `<canvas>` `ScriptVm` (`Lua`).
pub(super) fn install_audio_global(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| {
        if vm.app_data::<ProcessorSharedBudget>().is_none() {
            let host_budget = super::host_memory_budget::HostMemoryBudget::for_vm(vm);
            vm.set_app_data(ProcessorSharedBudget(Arc::new(SharedBudget::with_parent(
                super::luau_audio_shared::DEFAULT_SHARED_BUDGET,
                host_budget,
            ))));
        }
        install_audio_global_vm(vm).map_err(Error::from)
    })
}

/// Install the `Audio` global onto a `<scene3d>` `nux_luau_vm::Vm` (with
/// `NoLoan`), sharing `modules` and `mixer` with the owning `EnginePlayer`.
/// Returns `(owner, budget)` so `<scene3d>` teardown disposes every started
/// processor and closes its shared budget immediately.
#[cfg(feature = "engine")]
pub(crate) fn install_audio_global_for_scene3d(
    vm: &mut Vm<nux_luau_vm::NoLoan>,
    modules: Rc<RefCell<BTreeMap<String, Arc<[u8]>>>>,
    mixer: Arc<AudioProcessorMixer>,
    memory_limit: usize,
) -> std::result::Result<(ProcessorOwner, Arc<SharedBudget>), nux_luau_vm::Error> {
    let budget = Arc::new(SharedBudget::new(
        memory_limit.min(super::luau_audio_shared::DEFAULT_SHARED_BUDGET),
    ));
    let owner = ProcessorOwner::default();
    vm.set_app_data(ProcessorSharedBudget(Arc::clone(&budget)));
    vm.set_app_data(ProcessorMemoryLimit(memory_limit));
    vm.set_app_data(ProcessorModules(modules));
    vm.set_app_data(ProcessorMixer::new(mixer));
    vm.set_app_data(DedicatedProcessorOwner(owner.clone()));
    vm.set_app_data(VmOwners(RefCell::new(vec![owner.downgrade()])));
    install_audio_global_vm(vm)?;
    Ok((owner, budget))
}

// ---- SharedValue conversion (generic over `L: LoanFamily`) ------------------

fn shared_value_vm<L: LoanFamily>(
    vm: &mut Vm<L>,
    value: &VmValue,
) -> std::result::Result<SharedValue, HostError> {
    to_shared_vm(
        vm,
        value,
        &mut Vec::new(),
        &mut SharedValueBudget::default(),
    )
}

fn to_shared_vm<L: LoanFamily>(
    vm: &mut Vm<L>,
    value: &VmValue,
    ancestors: &mut Vec<u64>,
    budget: &mut SharedValueBudget,
) -> std::result::Result<SharedValue, HostError> {
    if let VmValue::String(value) = value {
        let len = vm.objlen(&VmValue::String(value.clone()))?;
        budget
            .value(shared_bytes_size(len))
            .map_err(HostError::new)?;
        let bytes = value.as_bytes(vm)?;
        return Ok(SharedValue::Bytes(bytes));
    }
    budget
        .value(match value {
            VmValue::Nil => SHARED_NIL_BYTES,
            VmValue::Boolean(_) => SHARED_BOOLEAN_BYTES,
            VmValue::Integer(_) | VmValue::Number(_) => SHARED_NUMBER_BYTES,
            VmValue::Table(_) => SHARED_CONTAINER_BYTES,
            _ => SHARED_HANDLE_BYTES,
        })
        .map_err(HostError::new)?;
    Ok(match value {
        VmValue::Nil => SharedValue::Nil,
        VmValue::Boolean(value) => SharedValue::Boolean(*value),
        VmValue::Integer(value) => SharedValue::Number(*value as f64),
        VmValue::Number(value) => SharedValue::Number(if *value == 0.0 { 0.0 } else { *value }),
        VmValue::UserData(ud) if ud.is::<ScriptedBlob>(vm)? => {
            let cell = ud.cell::<ScriptedBlob>(vm)?;
            SharedValue::Blob(borrow_tagged(&cell, "AudioBlob")?.0.clone())
        }
        VmValue::UserData(ud) if ud.is::<ScriptedRegion>(vm)? => {
            let cell = ud.cell::<ScriptedRegion>(vm)?;
            SharedValue::Region(borrow_tagged(&cell, "AudioRegion")?.0.clone())
        }
        VmValue::UserData(ud) if ud.is::<ScriptedRing>(vm)? => {
            let cell = ud.cell::<ScriptedRing>(vm)?;
            SharedValue::Ring(borrow_tagged(&cell, "AudioRing")?.0.clone())
        }
        VmValue::UserData(ud) if ud.is::<ScriptedSnapshot>(vm)? => {
            let cell = ud.cell::<ScriptedSnapshot>(vm)?;
            SharedValue::Snapshot(borrow_tagged(&cell, "AudioSnapshot")?.0.clone())
        }
        VmValue::Table(table) => {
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
            let pairs = table.pairs::<VmValue, VmValue>(vm)?;
            for (key, value) in pairs {
                let value = to_shared_vm(vm, &value, ancestors, budget)?;
                match key {
                    VmValue::String(key) => {
                        let len = vm.objlen(&VmValue::String(key.clone()))?;
                        budget.key(len).map_err(HostError::new)?;
                        let key = key.as_bytes(vm)?;
                        let key = String::from_utf8(key)
                            .map_err(|_| HostError::new("audio record keys must be UTF-8"))?;
                        object.insert(key, value);
                    }
                    VmValue::Integer(key) if key > 0 => {
                        let Ok(index) = usize::try_from(key) else {
                            ancestors.pop();
                            return Err(HostError::new(
                                "audio tables must be string-keyed records or dense arrays",
                            ));
                        };
                        array.insert(index, value);
                    }
                    VmValue::Number(key)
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

fn from_shared_vm<L: LoanFamily>(
    vm: &mut Vm<L>,
    value: SharedValue,
) -> std::result::Result<VmValue, HostError> {
    ensure_audio_processor_tags(vm)?;
    Ok(match value {
        SharedValue::Blob(value) => VmValue::UserData(create_tagged_generic(
            vm,
            ScriptedBlob(value),
            userdata_tags::AUDIO_BLOB,
        )?),
        SharedValue::Region(value) => VmValue::UserData(create_tagged_generic(
            vm,
            ScriptedRegion(value),
            userdata_tags::AUDIO_REGION,
        )?),
        SharedValue::Ring(value) => VmValue::UserData(create_tagged_generic(
            vm,
            ScriptedRing(value),
            userdata_tags::AUDIO_RING,
        )?),
        SharedValue::Snapshot(value) => VmValue::UserData(create_tagged_generic(
            vm,
            ScriptedSnapshot(value),
            userdata_tags::AUDIO_SNAPSHOT,
        )?),
        SharedValue::Nil => VmValue::Nil,
        SharedValue::Boolean(value) => VmValue::Boolean(value),
        SharedValue::Number(value) => VmValue::Number(value),
        SharedValue::Bytes(value) => VmValue::String(vm.create_string(&value)?),
        SharedValue::Array(values) => {
            let table = vm.create_table()?;
            for (index, value) in (1usize..).zip(values) {
                let converted = from_shared_vm(vm, value)?;
                table.raw_set(vm, index as f64, converted)?;
            }
            VmValue::Table(table)
        }
        SharedValue::Object(values) => {
            let table = vm.create_table()?;
            for (key, value) in values {
                let converted = from_shared_vm(vm, value)?;
                table.raw_set(vm, key.as_str(), converted)?;
            }
            VmValue::Table(table)
        }
    })
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::super::luau_audio_processor_engine::AUDIO_TEST_LOCK;
    use super::super::luau_audio_shared::{MAX_SHARED_BYTES, MAX_SHARED_NODES};
    use super::*;
    use crate::luau::Table;
    use crate::vm::{LuaScriptInstance, ScriptVm};
    use std::time::{Duration, Instant};

    #[test]
    fn shared_blob_region_main_api_and_scoped_view() {
        let lua = Lua::new();
        install_audio_global(&lua).unwrap();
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
        install_audio_global(&lua).unwrap();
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
    fn shared_value_limits_are_charged_before_copying() {
        let lua = Lua::new();
        let deep: crate::luau::Value = lua
            .load("local t = {} for i = 1, 64 do t = {t} end return t")
            .eval()
            .unwrap();
        let raw_deep = lua.to_vm_value(&deep).unwrap();
        let err = lua
            .with_vm(|vm| Ok(shared_value_vm(vm, &raw_deep).unwrap_err().to_string()))
            .unwrap();
        assert!(err.contains("nesting exceeds 64 tables"), "{err}");

        let err = lua
            .with_vm(|vm| {
                let s = VmValue::String(vm.create_string(&[b'x'; 100])?);
                Ok(to_shared_vm(
                    vm,
                    &s,
                    &mut Vec::new(),
                    &mut SharedValueBudget::with_limits(MAX_SHARED_NODES, 104),
                )
                .unwrap_err()
                .to_string())
            })
            .unwrap();
        assert!(err.contains("shared value too large"), "{err}");

        let tbl: crate::luau::Value = lua.load("return {a = 1, b = 2}").eval().unwrap();
        let raw_tbl = lua.to_vm_value(&tbl).unwrap();
        let err = lua
            .with_vm(|vm| {
                Ok(to_shared_vm(
                    vm,
                    &raw_tbl,
                    &mut Vec::new(),
                    &mut SharedValueBudget::with_limits(2, MAX_SHARED_BYTES),
                )
                .unwrap_err()
                .to_string())
            })
            .unwrap();
        assert!(err.contains("exceeds 2 values"), "{err}");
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
        let vm = ScriptVm::new();
        let mixer = vm.audio_processor_mixer();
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
        let mut frames = vec![0.0; 512 * 2];
        assert_eq!(mixer.render_interleaved(&mut frames, 512, 2, 48_000), 512);
        assert!(frames.iter().all(|v| *v == 0.25));
        vm.lua()
            .load("assert(meter:latest().value.gain == 0.25); assert(messages:send({gain=0.5}))")
            .exec()
            .unwrap();
        assert_eq!(mixer.render_interleaved(&mut frames, 512, 2, 48_000), 512);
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
        assert_eq!(mixer.active_lane_count(), 0);
        assert_eq!(mixer.render_interleaved(&mut frames, 512, 2, 48_000), 512);
        assert!(frames.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn ergonomic_handle_sugar_drives_15_line_singing_bowl_without_manual_ring_boilerplate() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let vm = ScriptVm::new();
        let mixer = vm.audio_processor_mixer();
        // ~15-line singing-bowl processor using auto-injected `input.controls` and `input.meter`!
        register(
            &vm,
            "singing_bowl",
            r#"
            return {
                init = function(self, rate, _maxFrames, ch, input)
                    self.rate, self.ch, self.ctrl, self.meter = rate, ch, input.controls, input.meter
                    self.freq, self.amp, self.phase, self.msg = input.freq or 432, 0.5, 0, {}
                end,
                process = function(self, out, frames, _start)
                    while self.ctrl:receiveInto(self.msg) do
                        if self.msg.freq then self.freq = self.msg.freq end
                        if self.msg.strike then self.amp = self.msg.strike end
                    end
                    local step, peak = 2 * math.pi * self.freq / self.rate, 0
                    for i = 0, frames - 1 do
                        self.phase += step
                        local s = math.sin(self.phase) * self.amp
                        if math.abs(s) > peak then peak = math.abs(s) end
                        for c = 0, self.ch - 1 do buffer.writef32(out, (i * self.ch + c) * 4, s) end
                    end
                    self.meter:publish({ peak = peak, freq = self.freq })
                end,
            }
            "#,
        );
        let owned = instance(
            &vm,
            r#"
            return {init=function(self)
                retained = Audio.start('singing_bowl', { freq = 432 })
                assert(retained.controls ~= nil and retained.meter ~= nil)
                assert(retained:latest() == nil)
                return true
            end}
            "#,
        );
        wait_running(&vm);
        let mut pcm = vec![0.0f32; 256 * 2];
        assert_eq!(mixer.render_interleaved(&mut pcm, 256, 2, 48_000), 256);
        let max_amp = pcm.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(max_amp > 0.4 && max_amp <= 0.51, "expected 0.5 sine peak, got {max_amp}");
        vm.lua()
            .load(
                r#"
                local m = retained:latest()
                assert(m ~= nil and m.freq == 432 and m.peak > 0.4)
                assert(retained:send({ freq = 528, strike = 0.25 }))
                "#,
            )
            .exec()
            .unwrap();
        assert_eq!(mixer.render_interleaved(&mut pcm, 256, 2, 48_000), 256);
        let max_amp2 = pcm.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(max_amp2 > 0.2 && max_amp2 <= 0.26, "expected 0.25 sine peak, got {max_amp2}");
        let freq: f64 = vm.lua().load("return retained:latest().freq").eval().unwrap();
        assert_eq!(freq, 528.0);

        // Explicit opt-out (`controls = false, meter = false`) skips auto-allocation.
        let opt_out: bool = vm
            .lua()
            .load(
                r#"
                return true
                "#,
            )
            .eval()
            .unwrap();
        assert!(opt_out);
        drop(owned);
        assert_eq!(mixer.active_lane_count(), 0);
    }

    #[test]
    fn ergonomic_sugar_respects_opt_out_and_caller_supplied_channels() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let vm = ScriptVm::new();
        register(
            &vm,
            "echo",
            r#"
            return {
                init = function(self, _r, _m, _c, input)
                    self.has_ctrl = input.controls ~= false and input.controls ~= nil
                    self.has_meter = input.meter ~= false and input.meter ~= nil
                    if self.has_ctrl and self.has_meter then
                        self.ctrl = input.controls
                        self.meter = input.meter
                    end
                end,
                process = function(self, out, frames, _start)
                    if self.ctrl then
                        local v = self.ctrl:receive()
                        if v then self.meter:publish(v) end
                    end
                end,
            }
            "#,
        );
        let _owned = instance(
            &vm,
            r#"
            return {init=function(self)
                local opt_out = Audio.start('echo', { controls = false, meter = false })
                assert(opt_out.controls == nil and opt_out.meter == nil)
                assert(opt_out:latest() == nil)
                assert(not pcall(function() opt_out:send({ x = 1 }) end))
                opt_out:stop()

                local custom_ring = Audio.Ring.create(512)
                local custom_snap = Audio.Snapshot.create(512)
                retained = Audio.start('echo', { controls = custom_ring, meter = custom_snap })
                assert(retained.controls ~= nil and retained.meter ~= nil)
                assert(retained:send({ ping = 99 }))
                return true
            end}
            "#,
        );
        wait_running(&vm);
        let mut out = vec![0.0f32; 64 * 2];
        vm.audio_processor_mixer()
            .render_interleaved(&mut out, 64, 2, 48_000);
        let ping: f64 = vm.lua().load("return retained:latest().ping").eval().unwrap();
        assert_eq!(ping, 99.0);
    }

    #[test]
    fn authored_audio_uses_existing_script_asset_registration() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let vm = ScriptVm::new();
        let mixer = vm.audio_processor_mixer();
        let mut payload = vec![0]; // Existing unsigned ScriptAsset envelope.
        payload.extend(compile(PROCESSOR));
        vm.register_module("asset-tone", &payload).unwrap();
        let _owned = instance(
            &vm,
            "return {init=function(self) retained=Audio.start('asset-tone',{gain=0.125,messages=Audio.Ring.create(1024),meter=Audio.Snapshot.create(1024)}); return true end}",
        );
        wait_running(&vm);
        let mut frames = vec![0.0; 256 * 2];
        mixer.render_interleaved(&mut frames, 256, 2, 48_000);
        assert!(frames.iter().all(|value| *value == 0.125));
    }

    #[test]
    fn authored_audio_retention_does_not_restrict_ordinary_module_keys() {
        let vm = ScriptVm::new();
        let bytes = compile("return {}");
        let mut payload = vec![0];
        payload.extend_from_slice(&bytes);
        vm.register_module("", &payload).unwrap();
        register_module(vm.lua(), "embedded\0key", Arc::from(bytes)).unwrap();
        assert!(module_bytecode(vm.lua(), "").is_some());
        assert!(module_bytecode(vm.lua(), "embedded\0key").is_some());
    }

    #[test]
    fn utility_module_replace_and_rollback_keep_processor_modules_in_sync() {
        let vm = ScriptVm::new();
        let v1 = compile("return { v = 1 }");
        let v2 = compile("return { v = 2 }");

        let r1 = crate::ScriptingVm::register_script_assets(
            &vm,
            &[crate::ScriptAssetRegistration {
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
        );

        let prev_v1 = crate::ScriptingVm::clear_cached_module(&vm, "proc_mod")
            .expect("v1 rollback token");
        assert!(module_bytecode(vm.lua(), "proc_mod").is_none());
        let r2 = crate::ScriptingVm::register_script_assets(
            &vm,
            &[crate::ScriptAssetRegistration {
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
        );
        drop(prev_v1);

        let prev_v2 = crate::ScriptingVm::clear_cached_module(&vm, "proc_mod")
            .expect("v2 rollback token");
        assert!(module_bytecode(vm.lua(), "proc_mod").is_none());
        crate::ScriptingVm::restore_cached_module(&vm, "proc_mod", prev_v2);
        assert_eq!(
            module_bytecode(vm.lua(), "proc_mod").as_deref(),
            Some(v2.as_slice()),
        );
        match vm
            .registered_module("proc_mod")
            .expect("_MODULES['proc_mod']")
        {
            crate::luau::Value::Table(t) => assert_eq!(t.raw_get::<i64>("v").expect("v"), 2),
            other => panic!("expected restored table, got {other:?}"),
        }
    }

    #[test]
    fn authored_audio_require_resolves_registered_bytes_in_processor_vm() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let vm = ScriptVm::new();
        let mixer = vm.audio_processor_mixer();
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
        let mut frames = vec![0.0; 256 * 2];
        mixer.render_interleaved(&mut frames, 256, 2, 48_000);
        assert!(frames.iter().all(|value| *value == 0.375));
    }

    #[test]
    fn authored_audio_logs_are_delivered_once_on_the_main_thread() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let vm = ScriptVm::new();
        let mixer = vm.audio_processor_mixer();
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
        let mut frames = vec![0.0; 256 * 2];
        mixer.render_interleaved(&mut frames, 256, 2, 48_000);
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
        use crate::ScriptingVm;
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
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
        while ScriptingVm::has_pending_async_work(&vm) {
            ScriptingVm::poll_async_work(&vm).unwrap();
            assert!(
                Instant::now() < deadline,
                "failed processor kept idle VM pending"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!ScriptingVm::has_pending_async_work(&vm));
        assert_eq!(vm.audio_processor_mixer().active_lane_count(), 0);
    }

    #[test]
    fn authored_audio_new_start_preserves_retained_failed_processor_events() {
        use crate::ScriptingVm;
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let vm = ScriptVm::new();
        let mixer = vm.audio_processor_mixer();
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
        let mut frames = vec![0.0; 256 * 2];
        mixer.render_interleaved(&mut frames, 256, 2, 48_000);
        owned
            .call_method_value_with_current_budget(crate::ScriptMethod::Advance, &[])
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
        let vm = ScriptVm::new();
        let mixer = vm.audio_processor_mixer();
        register(&vm, "tone", PROCESSOR);
        let owned = instance(
            &vm,
            "return {init=function(self) retained=Audio.start('tone',{gain=0.1,messages=Audio.Ring.create(1024),meter=Audio.Snapshot.create(1024)}); return true end}",
        );
        wait_running(&vm);
        let retained: crate::luau::AnyUserData = vm.lua().globals().get("retained").unwrap();
        drop(vm);
        assert_eq!(
            retained.borrow::<ScriptedProcessor>().unwrap().handle.state(),
            "stopped"
        );
        let handle = retained.borrow::<ScriptedProcessor>().unwrap().handle.clone();
        assert!(
            !handle.has_pending_work(),
            "a retained userdata must not keep the dropped VM globally awake"
        );
        assert!(
            !handle.poll_notification(),
            "owner teardown must consume the queued wake notification"
        );
        assert_eq!(mixer.active_lane_count(), 0);
        let mut frames = vec![0.0; 256];
        mixer.render_interleaved(&mut frames, 128, 2, 48_000);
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
        assert_eq!(vm.audio_processor_mixer().active_lane_count(), 0);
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
