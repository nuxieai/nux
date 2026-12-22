//! The lane-6 API's host (docs/luau-safe-vm-embedding-core.md, section
//! 5.8): everything of lane 6 the core cannot hold as plain data.
//! [`Vm`] is the core hosted by [`Compat`]: the API `nux-scripting` holds.
//!
//! - **Host closures** live in a slot store; a closure's native is
//!   `NativeFn::HostFull(CALL or CALL_K, slot)`, and three fixed table entries
//!   (trampolines) find the closure by its slot and call it.
//! - **Userdata payloads** (`Rc<RefCell<T>>`, erased, with the type's id
//!   and name) live in a store keyed by the userdata's `key`: a slot and a
//!   generation, so a key outliving its payload finds nothing.
//! - **Per-type metatables, app data and direct-field getters**, keyed by
//!   `TypeId` or tag. Each metatable is held by a core root while here.
//! - **Handles** (`handle.rs`): each owns a core root; a dropped handle
//!   queues its root on the release queue, which `drain_freed` empties.
//!   The error object kept for `take_error_object` is a handle value.
//!
//! When the collector frees a native or a userdata, the sweep lists its
//! slot or key, and `Compat` drains the lists before it allocates a slot,
//! at the start and end of every trampoline call and at the end of every
//! protected host operation: captured state and payloads drop there,
//! outside the collector, and before any host code can look (decision 3).

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::rc::Rc;

use super::HostCtx;
use super::handle::{
    AnyUserData, Buffer, Function as HandleFunction, Handle, LightUserData, LuaString,
    ReleaseQueue, Table, Thread, Value as HandleValue,
};
use super::{DirectFields, DirectGetter, StackInfo, ThreadState};
use crate::call::{Exit, HostCall, Saved};
use crate::error::{Error, VmErr, VmResult};
use crate::heap::{Function, NativeClosure};
use crate::host::{CallStatus, HostError};
use crate::hosted::{Host, HostEntry, HostedVm, Lent, LoanFamily, NoLoan, VmDriver, reborrow};
use crate::native::{HostFnId, NativeFn};
use crate::roots::Root;
use crate::thread::{CoStatus, ThreadStatus};
use crate::userdata::UTAG_LIMIT;
use crate::value::{BufId, FnId, TableId, ThreadId, UdId, Value};
use crate::vm::Core;

/// A stateless host function pointer registered with zero closure allocation
/// or generic monomorphization.
pub type NativeHostFn<L = NoLoan> = fn(&mut HostCtx<'_, L>) -> Result<usize, HostError>;

/// A host closure registered through the public API.
pub type HostFn<L = NoLoan> = dyn Fn(&mut HostCtx<'_, L>) -> Result<usize, HostError>;

/// A host function's continuation (C++ `lua_Continuation`): runs when a
/// call it requested returns (or, for a protected call, fails), or when a
/// yield it made is resumed.
pub type HostContFn<L = NoLoan> =
    dyn Fn(&mut HostCtx<'_, L>, CallStatus) -> Result<usize, HostError>;

/// The host's interrupt callback (C++ `lua_callbacks()->interrupt`, GC
/// steps excluded): asked at every VM safepoint and pattern step; an error
/// stops the script with that error (`Host::interrupt`).
pub type InterruptFn = dyn FnMut() -> Result<(), HostError>;

/// The VM the lane-6 API offers: the core hosted by [`Compat`], lending
/// what `L` names to the calls made with a loan ([`NoLoan`] by default).
pub type Vm<L = NoLoan> = HostedVm<Compat<L>>;

/// The entry of a closure without a continuation.
const CALL: u32 = 0;
/// The entry of a closure with a continuation (`CONT`).
const CALL_K: u32 = 1;
/// The entry of the continuation of a `CALL_K` closure.
const CONT: u32 = 2;

pub(crate) enum HostCallable<L: LoanFamily> {
    Fn(NativeHostFn<L>),
    Closure(Rc<HostFn<L>>),
}

struct Closure<L: LoanFamily> {
    f: HostCallable<L>,
    k: Option<Rc<HostContFn<L>>>,
}

/// An erased userdata payload paired with its Rust type name for diagnostics.
pub(crate) type TypedPayload = (Rc<dyn Any>, &'static str);

/// A userdata's host value.
pub(crate) struct Payload {
    /// `Rc<RefCell<T>>`, erased.
    pub(crate) value: Rc<dyn Any>,
    pub(crate) type_id: TypeId,
    /// `std::any::type_name::<T>()`, for errors.
    pub(crate) type_name: &'static str,
}

impl Payload {
    pub(crate) fn new<T: 'static>(value: T) -> Payload {
        Payload {
            value: Rc::new(RefCell::new(value)),
            type_id: TypeId::of::<T>(),
            type_name: std::any::type_name::<T>(),
        }
    }

    /// The value as `Rc<RefCell<T>>`, if it holds a `T`.
    pub(crate) fn cell<T: 'static>(&self) -> Option<Rc<RefCell<T>>> {
        Rc::clone(&self.value).downcast::<RefCell<T>>().ok()
    }
}

/// Type-erased userdata payload (`Rc<RefCell<T>>`) plus its type metadata and
/// declared byte size, allowing wrapper layers to funnel generic userdata
/// allocation through a single non-generic entry point.
pub struct ErasedUserData {
    pub(crate) payload: Payload,
    pub(crate) size: usize,
}

impl ErasedUserData {
    /// Wraps `value` as a type-erased userdata payload charging
    /// `size_of::<T>()` bytes.
    #[inline]
    pub fn new<T: 'static>(value: T) -> Self {
        Self {
            payload: Payload::new(value),
            size: std::mem::size_of::<T>(),
        }
    }
}

#[derive(Default)]
struct PayloadSlot {
    generation: u32,
    payload: Option<Payload>,
}

/// All `LoanFamily`-independent state of [`Compat`], so operations that do not
/// touch host closures compile once across every `Vm<L>` instantiation.
#[derive(Default)]
pub(crate) struct CompatCore {
    payloads: Vec<PayloadSlot>,
    free_payloads: Vec<u32>,
    /// The metatable each host userdata type gets at creation, and the
    /// root keeping it alive while it is here.
    pub(crate) type_metas: Vec<(TypeId, TableId, Root)>,
    /// Per-VM host state (the old binding crate's app data), by type.
    pub(crate) app_data: Vec<(TypeId, Rc<dyn Any>)>,
    /// Direct-field getters per userdata tag.
    pub(crate) direct_fields: Vec<Option<Rc<DirectFields>>>,
    /// Bitmask of userdata tags (`1..UTAG_LIMIT`) claimed on this VM by tag
    /// metatables, direct fields, or tagged userdata allocations.
    pub(crate) used_userdata_tags: u128,
    /// The interrupt; the core's `interrupt_on` says whether there is one.
    pub(crate) interrupt: Option<Box<InterruptFn>>,
    /// Roots of dropped handles, released at the next drain.
    release_queue: Rc<ReleaseQueue>,
    /// Roots owned by handles, queued ones included.
    handle_roots: usize,
    /// The last error object that reached the host as `(error object is a
    /// <type> value)`, until taken
    /// ([`Vm::take_error_object`](crate::Vm::take_error_object)).
    pub(crate) error_object: Option<HandleValue>,
}

impl CompatCore {
    /// Stores `payload` under a new key (never 0): slot plus one in the low
    /// half, the slot's generation in the high half.
    #[inline(never)]
    pub(crate) fn insert_payload(&mut self, payload: Payload) -> Option<u64> {
        let slot = match self.free_payloads.pop() {
            Some(slot) => slot,
            None => {
                let slot = u32::try_from(self.payloads.len())
                    .ok()
                    .filter(|&s| s < u32::MAX)?;
                self.payloads.push(PayloadSlot::default());
                slot
            }
        };
        let entry = self.payloads.get_mut(slot as usize)?;
        entry.payload = Some(payload);
        let low = u64::from(slot).checked_add(1)?;
        Some(u64::from(entry.generation).checked_shl(32)? | low)
    }

    fn payload_slot(&self, key: u64) -> Option<(usize, &PayloadSlot)> {
        let low = u32::try_from(key & u64::from(u32::MAX)).ok()?;
        let index = low.checked_sub(1)? as usize;
        let generation = u32::try_from(key.checked_shr(32)?).ok()?;
        let entry = self.payloads.get(index)?;
        (entry.generation == generation).then_some((index, entry))
    }

    /// The payload under `key`, if it is still there.
    pub(crate) fn payload(&self, key: u64) -> Option<&Payload> {
        self.payload_slot(key)?.1.payload.as_ref()
    }

    /// Drops the payload under `key` (the collector freed its userdata).
    #[inline(never)]
    pub(crate) fn release_payload(&mut self, key: u64) {
        let Some((index, _)) = self.payload_slot(key) else {
            return;
        };
        if let Some(entry) = self.payloads.get_mut(index)
            && entry.payload.take().is_some()
        {
            entry.generation = entry.generation.wrapping_add(1);
            if let Ok(slot) = u32::try_from(index) {
                self.free_payloads.push(slot);
            }
        }
    }

    /// Releases the payloads of freed userdata and roots of dropped handles.
    #[inline(never)]
    pub(crate) fn drain_freed_core(&mut self, core: &mut Core) {
        if core.heap.has_freed_userdata() {
            for key in core.heap.take_freed_userdata() {
                self.release_payload(key);
            }
        }
        self.release_dropped_handles(core);
    }

    /// Releases the roots of dropped handles (allocation-free).
    #[inline(never)]
    pub(crate) fn release_dropped_handles(&mut self, core: &mut Core) {
        if self.release_queue.is_empty() {
            return;
        }
        let released = self.release_queue.take();
        for &root in &released {
            core.roots.release(root);
        }
        self.handle_roots = self.handle_roots.saturating_sub(released.len());
        self.release_queue.restore(released);
    }

    /// A new handle keeping `value` alive while some clone of it is held.
    #[inline(never)]
    pub(crate) fn new_handle(&mut self, core: &mut Core, value: Value) -> Result<Handle, Error> {
        self.release_dropped_handles(core);
        let root = core.roots.insert(value)?;
        self.handle_roots = self.handle_roots.saturating_add(1);
        self.release_queue.reserve(self.handle_roots);
        Ok(Handle::new(root, &self.release_queue))
    }

    #[inline(never)]
    pub(crate) fn handle_value(core: &Core, handle: &Handle) -> Result<Value, Error> {
        core.roots.get(handle.root())
    }

    pub(crate) fn live_handle_count(&self) -> usize {
        self.handle_roots.saturating_sub(self.release_queue.len())
    }

    #[inline(never)]
    pub(crate) fn lower(core: &Core, v: &HandleValue) -> Result<Value, Error> {
        Ok(match v {
            HandleValue::Nil => Value::Nil,
            HandleValue::Boolean(b) => Value::Boolean(*b),
            HandleValue::Number(n) => Value::Number(*n),
            HandleValue::Integer(i) => Value::Integer(*i),
            HandleValue::Vector(v) => Value::Vector(*v),
            HandleValue::LightUserData(l) => Value::LightUserdata(l.ptr, l.tag),
            HandleValue::String(h) => core.roots.get(h.0.root())?,
            HandleValue::Table(h) => core.roots.get(h.0.root())?,
            HandleValue::Function(h) => core.roots.get(h.0.root())?,
            HandleValue::Thread(h) => core.roots.get(h.0.root())?,
            HandleValue::UserData(h) => core.roots.get(h.0.root())?,
            HandleValue::Buffer(h) => core.roots.get(h.0.root())?,
        })
    }

    #[inline(never)]
    pub(crate) fn wrap(&mut self, core: &mut Core, v: Value) -> Result<HandleValue, Error> {
        Ok(match v {
            Value::Nil | Value::UpRef(_) => HandleValue::Nil,
            Value::Boolean(b) => HandleValue::Boolean(b),
            Value::Number(n) => HandleValue::Number(n),
            Value::Integer(i) => HandleValue::Integer(i),
            Value::Vector(v) => HandleValue::Vector(v),
            Value::LightUserdata(ptr, tag) => {
                HandleValue::LightUserData(LightUserData { ptr, tag })
            }
            Value::String(_) => HandleValue::String(LuaString(self.new_handle(core, v)?)),
            Value::Table(_) => HandleValue::Table(Table(self.new_handle(core, v)?)),
            Value::Function(_) => HandleValue::Function(HandleFunction(self.new_handle(core, v)?)),
            Value::Thread(_) => HandleValue::Thread(Thread(self.new_handle(core, v)?)),
            Value::Buffer(_) => HandleValue::Buffer(Buffer(self.new_handle(core, v)?)),
            Value::Userdata(_) => HandleValue::UserData(AnyUserData(self.new_handle(core, v)?)),
        })
    }

    #[inline(never)]
    pub(crate) fn table_id(core: &Core, h: &Handle) -> Result<TableId, Error> {
        match Self::handle_value(core, h)? {
            Value::Table(id) => Ok(id),
            other => Err(Error::Host(format!(
                "expected a table, got {}",
                other.type_name()
            ))),
        }
    }

    #[inline(never)]
    pub(crate) fn ud_id(core: &Core, h: &Handle) -> Result<UdId, Error> {
        match Self::handle_value(core, h)? {
            Value::Userdata(id) => Ok(id),
            other => Err(Error::Host(format!(
                "expected a userdata, got {}",
                other.type_name()
            ))),
        }
    }

    #[inline(never)]
    pub(crate) fn value_type_name(core: &Core, v: &HandleValue) -> String {
        match Self::lower(core, v) {
            Ok(raw) => core.obj_type_name(raw),
            Err(_) => v.type_name().to_owned(),
        }
    }

    #[inline(never)]
    pub(crate) fn conversion_error(core: &Core, v: &HandleValue, to: &'static str) -> Error {
        Error::Conversion {
            from: Self::value_type_name(core, v),
            to,
            position: None,
        }
    }

    #[inline(never)]
    pub(crate) fn ud_payload(&self, core: &Core, id: UdId) -> Option<&Payload> {
        self.payload(core.heap.userdata(id).key)
    }

    #[inline(never)]
    pub(crate) fn ud_payload_any(&self, core: &Core, h: &Handle) -> Result<Rc<dyn Any>, Error> {
        self.ud_payload(core, Self::ud_id(core, h)?)
            .map(|p| Rc::clone(&p.value))
            .ok_or_else(|| Error::Host("a freed userdata has no payload".to_owned()))
    }

    #[inline(never)]
    pub(crate) fn ud_payload_with_type(
        &self,
        core: &Core,
        h: &Handle,
    ) -> Result<Option<TypedPayload>, Error> {
        Ok(self
            .ud_payload(core, Self::ud_id(core, h)?)
            .map(|p| (Rc::clone(&p.value), p.type_name)))
    }

    #[inline(never)]
    pub(crate) fn ud_payload_type_id(
        &self,
        core: &Core,
        h: &Handle,
    ) -> Result<Option<TypeId>, Error> {
        Ok(self
            .ud_payload(core, Self::ud_id(core, h)?)
            .map(|p| p.type_id))
    }

    #[inline(never)]
    pub(crate) fn userdata_conversion_error(from: Option<&'static str>, to: &'static str) -> Error {
        Error::Conversion {
            from: from.unwrap_or("userdata").to_owned(),
            to,
            position: None,
        }
    }

    #[inline(never)]
    pub(crate) fn type_meta(&self, type_id: TypeId) -> Option<TableId> {
        self.type_metas
            .iter()
            .find(|&&(id, _, _)| id == type_id)
            .map(|&(_, meta, _)| meta)
    }

    #[inline(never)]
    pub(crate) fn set_type_meta(
        &mut self,
        core: &mut Core,
        type_id: TypeId,
        meta: Option<TableId>,
    ) -> Result<(), Error> {
        let old = match meta {
            Some(id) => {
                let root = core.roots.insert(Value::Table(id))?;
                if let Some(slot) = self.type_metas.iter_mut().find(|(t, _, _)| *t == type_id) {
                    let prev = (slot.1, slot.2);
                    slot.1 = id;
                    slot.2 = root;
                    Some(prev)
                } else {
                    self.type_metas.push((type_id, id, root));
                    None
                }
            }
            None => self
                .type_metas
                .iter()
                .position(|&(t, _, _)| t == type_id)
                .map(|idx| {
                    let (_, id, root) = self.type_metas.swap_remove(idx);
                    (id, root)
                }),
        };
        if let Some((_, root)) = old {
            core.roots.release(root);
        }
        Ok(())
    }

    pub(crate) fn mark_tag_used(&mut self, tag: u8) {
        if tag != 0
            && let Some(bit) = 1u128.checked_shl(u32::from(tag))
        {
            self.used_userdata_tags |= bit;
        }
    }

    #[inline(never)]
    pub(crate) fn tag_out_of_range_error(tag: u8) -> Error {
        Error::Host(format!("userdata tag {tag} is not below {UTAG_LIMIT}"))
    }

    #[inline(never)]
    pub(crate) fn resolve_tagged_meta(
        &self,
        core: &Core,
        tag: u8,
        type_id: TypeId,
    ) -> Result<Option<TableId>, Error> {
        if tag >= UTAG_LIMIT {
            return Err(Self::tag_out_of_range_error(tag));
        }
        Ok(core
            .tag_metas
            .get(usize::from(tag))
            .copied()
            .flatten()
            .or_else(|| self.type_meta(type_id)))
    }

    #[inline(never)]
    pub(crate) fn set_tag_metatable(
        &mut self,
        core: &mut Core,
        tag: u8,
        mt: Option<&Table>,
    ) -> Result<(), Error> {
        if tag >= UTAG_LIMIT {
            return Err(Self::tag_out_of_range_error(tag));
        }
        let id = match mt {
            Some(t) => Some(Self::table_id(core, &t.0)?),
            None => None,
        };
        let index = usize::from(tag);
        if core.tag_metas.len() <= index {
            core.tag_metas.resize(index.saturating_add(1), None);
        }
        if let Some(slot) = core.tag_metas.get_mut(index) {
            *slot = id;
        }
        if id.is_some() {
            self.mark_tag_used(tag);
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn is_tag_in_use(&self, core: &Core, tag: u8) -> bool {
        let index = usize::from(tag);
        let marked = 1u128
            .checked_shl(u32::from(tag))
            .is_some_and(|bit| (self.used_userdata_tags & bit) != 0);
        marked
            || core.tag_metas.get(index).is_some_and(Option::is_some)
            || self.direct_fields.get(index).is_some_and(Option::is_some)
    }

    #[inline(never)]
    pub(crate) fn insert_direct_getter(
        getters: &mut Vec<(Vec<u8>, DirectGetter)>,
        key: &str,
        getter: DirectGetter,
    ) {
        let key_bytes = key.as_bytes();
        if let Some((_, slot)) = getters.iter_mut().find(|(k, _)| k.as_slice() == key_bytes) {
            *slot = getter;
        } else {
            getters.push((key_bytes.to_vec(), getter));
        }
    }

    #[inline(never)]
    pub(crate) fn install_direct_fields(
        &mut self,
        core: &mut Core,
        tag: u8,
        getters: Vec<(Vec<u8>, DirectGetter)>,
    ) -> Result<(), Error> {
        if tag >= UTAG_LIMIT {
            return Err(Self::tag_out_of_range_error(tag));
        }
        let index = usize::from(tag);
        if self.direct_fields.len() <= index {
            self.direct_fields.resize(index.saturating_add(1), None);
        }
        if let Some(slot) = self.direct_fields.get_mut(index) {
            *slot = Some(Rc::new(DirectFields { getters }));
        }
        core.mark_direct_field_tag(tag);
        self.mark_tag_used(tag);
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn set_app_data_any(
        &mut self,
        type_id: TypeId,
        value: Rc<dyn Any>,
    ) -> Option<Rc<dyn Any>> {
        if let Some((_, slot)) = self.app_data.iter_mut().find(|(t, _)| *t == type_id) {
            Some(std::mem::replace(slot, value))
        } else {
            self.app_data.push((type_id, value));
            None
        }
    }

    #[inline(never)]
    pub(crate) fn app_data_any(&self, type_id: TypeId) -> Option<Rc<dyn Any>> {
        self.app_data
            .iter()
            .find(|&&(t, _)| t == type_id)
            .map(|(_, v)| Rc::clone(v))
    }

    #[inline(never)]
    pub(crate) fn remove_app_data_any(&mut self, type_id: TypeId) -> Option<Rc<dyn Any>> {
        self.app_data
            .iter()
            .position(|&(t, _)| t == type_id)
            .map(|idx| self.app_data.swap_remove(idx).1)
    }

    #[cold]
    #[inline(never)]
    fn render_throw(&mut self, core: &mut Core, throw: crate::error::Throw) -> Error {
        let message = match throw.value {
            Value::String(id) => {
                self.error_object = None;
                core.heap.str_bytes(id).to_vec()
            }
            Value::Number(n) => {
                self.error_object = None;
                crate::num::num2str(n).into_bytes()
            }
            other => {
                self.error_object = self.wrap(core, other).ok();
                format!("(error object is a {} value)", other.type_name()).into_bytes()
            }
        };
        Error::Lua {
            kind: throw.kind,
            message,
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn render_error(&mut self, core: &mut Core, err: VmErr) -> Error {
        let throw = core.take_throw(err);
        self.render_throw(core, throw)
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn protect_err_core(
        &mut self,
        core: &mut Core,
        depth: usize,
        top: usize,
        saved: Saved,
        err: VmErr,
    ) -> Error {
        let throw = core.take_throw(err);
        core.unwind(depth, top, saved);
        core.exec.top = top;
        if depth == 0 {
            core.request.clear();
        }
        self.render_throw(core, throw)
    }

    #[inline(never)]
    pub(crate) fn coerce_number(core: &Core, value: &HandleValue) -> Result<Option<f64>, Error> {
        Ok(match value {
            HandleValue::Number(n) => Some(*n),
            HandleValue::Integer(i) => Some(*i as f64),
            HandleValue::String(_) => {
                let raw = Self::lower(core, value)?;
                core.to_number(raw)
            }
            _ => None,
        })
    }

    #[inline(never)]
    pub(crate) fn objlen(core: &Core, value: &HandleValue) -> Result<usize, Error> {
        Ok(match Self::lower(core, value)? {
            Value::String(id) => core.heap.str_bytes(id).len(),
            Value::Buffer(id) => core.heap.buffer(id).len(),
            Value::Table(id) => core.heap.table(id).len(),
            Value::Userdata(id) => core.heap.userdata(id).size,
            _ => 0,
        })
    }

    #[inline(never)]
    pub(crate) fn raw_equal(core: &Core, a: &HandleValue, b: &HandleValue) -> Result<bool, Error> {
        Ok(Self::lower(core, a)?.raw_eq(Self::lower(core, b)?))
    }

    #[inline(never)]
    pub(crate) fn to_pointer(core: &Core, value: &HandleValue) -> Result<u64, Error> {
        let raw = Self::lower(core, value)?;
        Ok(core.pointer_of(raw))
    }

    #[inline(never)]
    pub(crate) fn inspect_stack(core: &mut Core, level: usize) -> Option<StackInfo> {
        let frames = core.frames_observed();
        let (index, frame) = frames.at_level(level)?;
        match frame.proto().map(|id| frames.heap.proto(id)) {
            Some(proto) => {
                let savedpc = frames.pc_of(index);
                Some(StackInfo {
                    source: proto
                        .source()
                        .map(|s| frames.heap.str_bytes(s).to_vec())
                        .unwrap_or_default(),
                    current_line: proto.line(savedpc.saturating_sub(1)),
                    is_native: false,
                })
            }
            None => Some(StackInfo {
                source: b"=[C]".to_vec(),
                current_line: -1,
                is_native: true,
            }),
        }
    }

    #[inline(never)]
    pub(crate) fn set_vector_metatable(core: &mut Core, mt: Option<&Table>) -> Result<(), Error> {
        core.vector_meta = match mt {
            Some(t) => Some(Self::table_id(core, &t.0)?),
            None => None,
        };
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn str_bytes<'a>(core: &'a Core, h: &Handle) -> Result<&'a [u8], Error> {
        match Self::handle_value(core, h)? {
            Value::String(id) => Ok(core.heap.str_bytes(id)),
            other => Err(Error::Host(format!(
                "expected a string, got {}",
                other.type_name()
            ))),
        }
    }

    #[inline(never)]
    pub(crate) fn str_to_vec(core: &Core, h: &Handle) -> Result<Vec<u8>, Error> {
        Ok(Self::str_bytes(core, h)?.to_vec())
    }

    #[inline(never)]
    pub(crate) fn str_to_utf8(core: &Core, h: &Handle) -> Result<String, Error> {
        String::from_utf8(Self::str_to_vec(core, h)?).map_err(|_| Error::Conversion {
            from: "string".to_owned(),
            to: "UTF-8 string",
            position: None,
        })
    }

    #[inline(never)]
    pub(crate) fn str_to_lossy(core: &Core, h: &Handle) -> Result<String, Error> {
        Ok(String::from_utf8_lossy(Self::str_bytes(core, h)?).into_owned())
    }

    #[inline(never)]
    pub(crate) fn buf_id(core: &Core, h: &Handle) -> Result<BufId, Error> {
        match Self::handle_value(core, h)? {
            Value::Buffer(id) => Ok(id),
            other => Err(Error::Host(format!(
                "expected a buffer, got {}",
                other.type_name()
            ))),
        }
    }

    #[inline(never)]
    pub(crate) fn buf_len(core: &Core, h: &Handle) -> Result<usize, Error> {
        Ok(core.heap.buffer(Self::buf_id(core, h)?).len())
    }

    #[inline(never)]
    pub(crate) fn buf_to_vec(core: &Core, h: &Handle) -> Result<Vec<u8>, Error> {
        Ok(core.heap.buffer(Self::buf_id(core, h)?).to_vec())
    }

    #[inline(never)]
    pub(crate) fn buf_read_bytes(
        core: &Core,
        h: &Handle,
        offset: usize,
        len: usize,
    ) -> Result<Vec<u8>, Error> {
        let bytes = core.heap.buffer(Self::buf_id(core, h)?);
        offset
            .checked_add(len)
            .and_then(|end| bytes.get(offset..end))
            .map(<[u8]>::to_vec)
            .ok_or_else(|| Error::Host("buffer access out of bounds".to_owned()))
    }

    #[inline(never)]
    pub(crate) fn buf_write_bytes(
        core: &mut Core,
        h: &Handle,
        offset: usize,
        data: &[u8],
    ) -> Result<(), Error> {
        let id = Self::buf_id(core, h)?;
        let bytes = core.heap.buffer_mut(id);
        let target = offset
            .checked_add(data.len())
            .and_then(|end| bytes.get_mut(offset..end))
            .ok_or_else(|| Error::Host("buffer access out of bounds".to_owned()))?;
        target.copy_from_slice(data);
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn buf_copy_range(
        core: &Core,
        h: &Handle,
        offset: usize,
        dst: &mut [u8],
    ) -> Result<(), Error> {
        let bytes = core.heap.buffer(Self::buf_id(core, h)?);
        let source = offset
            .checked_add(dst.len())
            .and_then(|end| bytes.get(offset..end))
            .ok_or_else(|| Error::Host("buffer access out of bounds".to_owned()))?;
        dst.copy_from_slice(source);
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn table_raw_get_value(
        &mut self,
        core: &mut Core,
        h: &Handle,
        key: HandleValue,
    ) -> Result<HandleValue, Error> {
        let t = Self::table_id(core, h)?;
        let k = Self::lower(core, &key)?;
        let raw = core.heap.table(t).get(k);
        self.wrap(core, raw)
    }

    #[inline(never)]
    pub(crate) fn table_raw_len(core: &Core, h: &Handle) -> Result<usize, Error> {
        Ok(core.heap.table(Self::table_id(core, h)?).len())
    }

    #[inline(never)]
    pub(crate) fn table_pairs_values(
        &mut self,
        core: &mut Core,
        h: &Handle,
    ) -> Result<Vec<(HandleValue, HandleValue)>, Error> {
        let t = Self::table_id(core, h)?;
        let mut raw = Vec::new();
        let mut cursor = 0usize;
        while let Some((next, k, v)) = core.heap.table(t).next_from(cursor) {
            raw.push((k, v));
            cursor = next;
        }
        // Root the whole snapshot before any conversion: a conversion can
        // allocate and collect, and a weak table's other entries are held
        // by nothing else.
        let mut rooted = Vec::with_capacity(raw.len());
        for (k, v) in raw {
            rooted.push((self.wrap(core, k)?, self.wrap(core, v)?));
        }
        Ok(rooted)
    }

    #[inline(never)]
    pub(crate) fn table_raw_get_int_non_nil(
        &mut self,
        core: &mut Core,
        t: TableId,
        index: i64,
    ) -> Result<Option<HandleValue>, Error> {
        let raw = core.heap.table(t).get_int(index);
        if raw.is_nil() {
            return Ok(None);
        }
        self.wrap(core, raw).map(Some)
    }

    #[inline(never)]
    pub(crate) fn table_metatable(
        &mut self,
        core: &mut Core,
        h: &Handle,
    ) -> Result<Option<Table>, Error> {
        let t = Self::table_id(core, h)?;
        match core.heap.table(t).meta {
            Some(mt) => self
                .new_handle(core, Value::Table(mt))
                .map(|h| Some(Table(h))),
            None => Ok(None),
        }
    }

    #[inline(never)]
    pub(crate) fn table_set_metatable(
        core: &mut Core,
        h: &Handle,
        mt: Option<&Table>,
    ) -> Result<(), Error> {
        let t = Self::table_id(core, h)?;
        let mt = match mt {
            Some(m) => Some(Self::table_id(core, &m.0)?),
            None => None,
        };
        if core.heap.table(t).readonly {
            return Err(Error::runtime("attempt to modify a readonly table"));
        }
        core.heap.table_mut(t).meta = mt;
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn table_set_readonly(
        core: &mut Core,
        h: &Handle,
        readonly: bool,
    ) -> Result<(), Error> {
        let t = Self::table_id(core, h)?;
        core.heap.table_mut(t).readonly = readonly;
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn table_is_readonly(core: &Core, h: &Handle) -> Result<bool, Error> {
        Ok(core.heap.table(Self::table_id(core, h)?).readonly)
    }

    #[inline(never)]
    pub(crate) fn table_set_safeenv(core: &mut Core, h: &Handle, safe: bool) -> Result<(), Error> {
        let t = Self::table_id(core, h)?;
        core.heap.table_mut(t).safeenv = safe;
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn fn_environment(
        &mut self,
        core: &mut Core,
        h: &Handle,
    ) -> Result<Option<Table>, Error> {
        let Value::Function(id) = Self::handle_value(core, h)? else {
            return Ok(None);
        };
        match core.heap.function(id) {
            Function::Lua(closure) => {
                let env = closure.env;
                self.new_handle(core, Value::Table(env))
                    .map(|h| Some(Table(h)))
            }
            Function::Native(_) => Ok(None),
        }
    }

    #[inline(never)]
    pub(crate) fn fn_set_environment(
        core: &mut Core,
        h: &Handle,
        env: &Table,
    ) -> Result<bool, Error> {
        let env = Self::table_id(core, &env.0)?;
        let Value::Function(id) = Self::handle_value(core, h)? else {
            return Ok(false);
        };
        match core.heap.function_mut(id) {
            Function::Lua(closure) => {
                closure.env = env;
                core.env_changed = true;
                Ok(true)
            }
            Function::Native(_) => Ok(false),
        }
    }

    #[inline(never)]
    pub(crate) fn ud_tag(core: &Core, h: &Handle) -> Result<u8, Error> {
        Ok(core.heap.userdata(Self::ud_id(core, h)?).tag)
    }

    #[inline(never)]
    pub(crate) fn ud_metatable(
        &mut self,
        core: &mut Core,
        h: &Handle,
    ) -> Result<Option<Table>, Error> {
        let id = Self::ud_id(core, h)?;
        match core.heap.userdata(id).meta {
            Some(mt) => self
                .new_handle(core, Value::Table(mt))
                .map(|h| Some(Table(h))),
            None => Ok(None),
        }
    }

    #[inline(never)]
    pub(crate) fn ud_set_metatable(
        core: &mut Core,
        h: &Handle,
        mt: Option<&Table>,
    ) -> Result<(), Error> {
        let id = Self::ud_id(core, h)?;
        let mt = match mt {
            Some(m) => Some(Self::table_id(core, &m.0)?),
            None => None,
        };
        core.heap.set_userdata_meta(id, mt);
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn thread_id(core: &Core, h: &Handle) -> Result<ThreadId, Error> {
        match Self::handle_value(core, h)? {
            Value::Thread(id) => Ok(id),
            other => Err(Error::Host(format!(
                "expected a thread, got {}",
                other.type_name()
            ))),
        }
    }

    #[inline(never)]
    pub(crate) fn thread_status(core: &Core, h: &Handle) -> Result<ThreadState, Error> {
        let co = Self::thread_id(core, h)?;
        Ok(match core.co_status(co) {
            CoStatus::Running => ThreadState::Running,
            CoStatus::Normal => ThreadState::Normal,
            CoStatus::Suspended => ThreadState::Resumable,
            CoStatus::Dead => match core.heap.thread(co).status {
                ThreadStatus::Failed(_) => ThreadState::Error,
                _ => ThreadState::Finished,
            },
        })
    }

    #[inline(never)]
    pub(crate) fn thread_reset(core: &mut Core, h: &Handle) -> Result<(), Error> {
        let co = Self::thread_id(core, h)?;
        if matches!(core.co_status(co), CoStatus::Running | CoStatus::Normal) {
            return Err(Error::Host("cannot reset a running thread".to_owned()));
        }
        core.reset_thread(co);
        Ok(())
    }
}

impl Drop for CompatCore {
    #[inline(never)]
    fn drop(&mut self) {
        let _ = std::mem::take(&mut self.payloads);
        let _ = std::mem::take(&mut self.free_payloads);
        let _ = std::mem::take(&mut self.type_metas);
        let _ = std::mem::take(&mut self.app_data);
        let _ = std::mem::take(&mut self.direct_fields);
        self.interrupt = None;
        self.error_object = None;
    }
}

/// Object-safe driver for lane-6 `Compat` VMs so handle, table, function,
/// thread, and run operations compile once across every `LoanFamily`.
pub(crate) trait CompatDriver: VmDriver {
    fn compat_core(&self) -> &CompatCore;
    fn compat_core_mut(&mut self) -> &mut CompatCore;
    fn split_core_compat(&mut self) -> (&mut Core, &mut CompatCore);
    fn drain_freed(&mut self);
}

pub(crate) struct CompatDrv<'v, 'l, L: LoanFamily> {
    pub(crate) vm: &'v mut Vm<L>,
    pub(crate) loan: Lent<'l, Compat<L>>,
}

impl<L: LoanFamily> VmDriver for CompatDrv<'_, '_, L> {
    #[inline]
    fn core(&self) -> &Core {
        &self.vm.core
    }

    #[inline]
    fn core_mut(&mut self) -> &mut Core {
        &mut self.vm.core
    }

    fn run_frames(&mut self) -> VmResult<Exit> {
        let loan = reborrow::<Compat<L>>(&mut self.loan);
        self.vm.run_frames_with(loan)
    }

    fn invoke_host(&mut self, call: HostCall) -> Result<usize, HostError> {
        let loan = reborrow::<Compat<L>>(&mut self.loan);
        self.vm.invoke_host(call, loan)
    }
}

impl<L: LoanFamily> CompatDriver for CompatDrv<'_, '_, L> {
    #[inline]
    fn compat_core(&self) -> &CompatCore {
        &self.vm.host.state
    }

    #[inline]
    fn compat_core_mut(&mut self) -> &mut CompatCore {
        &mut self.vm.host.state
    }

    #[inline]
    fn split_core_compat(&mut self) -> (&mut Core, &mut CompatCore) {
        (&mut self.vm.core, &mut self.vm.host.state)
    }

    fn drain_freed(&mut self) {
        self.vm.drain_freed();
    }
}

#[inline(never)]
pub(crate) fn compat_protect_enter(
    drv: &mut dyn CompatDriver,
) -> Result<(usize, usize, Saved), Error> {
    drv.core().check_entry()?;
    drv.drain_freed();
    let core = drv.core_mut();
    Ok((
        core.frames_observed().len(),
        core.exec.top,
        core.saved_calls(),
    ))
}

#[cold]
#[inline(never)]
pub(crate) fn compat_protect_err(
    drv: &mut dyn CompatDriver,
    (depth, top, saved): (usize, usize, Saved),
    err: VmErr,
) -> Error {
    let (core, compat) = drv.split_core_compat();
    let err = compat.protect_err_core(core, depth, top, saved, err);
    drv.drain_freed();
    err
}

#[inline(never)]
pub(crate) fn compat_host_safepoint(drv: &mut dyn CompatDriver) {
    drv.drain_freed();
    drv.core_mut().safepoint();
    drv.drain_freed();
}

#[inline(never)]
pub(crate) fn compat_settle(drv: &mut dyn CompatDriver) {
    let core = drv.core_mut();
    if core.host_depth == 0 && !core.has_frames() && core.current == core.main_thread {
        core.exec.top = 0;
        compat_host_safepoint(drv);
    }
}

#[inline]
pub(crate) fn compat_protect<R>(
    drv: &mut dyn CompatDriver,
    op: impl FnOnce(&mut dyn CompatDriver) -> VmResult<R>,
) -> Result<R, Error> {
    let saved = compat_protect_enter(drv)?;
    match op(drv) {
        Ok(r) => {
            drv.drain_freed();
            Ok(r)
        }
        Err(throw) => Err(compat_protect_err(drv, saved, throw)),
    }
}

#[inline]
pub(crate) fn compat_protect_value(
    drv: &mut dyn CompatDriver,
    op: impl FnOnce(&mut dyn CompatDriver) -> VmResult<Value>,
) -> Result<HandleValue, Error> {
    let raw = compat_protect(drv, op);
    let out = raw.and_then(|raw| {
        let (core, compat) = drv.split_core_compat();
        compat.wrap(core, raw)
    });
    compat_settle(drv);
    out
}

#[inline(never)]
pub(crate) fn compat_new_userdata(
    drv: &mut dyn CompatDriver,
    payload: Payload,
    size: usize,
    tag: u8,
    meta: Option<TableId>,
) -> VmResult<UdId> {
    drv.drain_freed();
    let (core, compat) = drv.split_core_compat();
    let Some(key) = compat.insert_payload(payload) else {
        return Err(core.heap.memory_error());
    };
    let ud = crate::userdata::Userdata {
        key,
        meta,
        tag,
        size,
    };
    match core.heap.new_userdata(ud) {
        Ok(id) => Ok(id),
        Err(throw) => {
            compat.release_payload(key);
            Err(throw)
        }
    }
}

/// The lane-6 API's host state.
pub struct Compat<L: LoanFamily = NoLoan> {
    closures: Vec<Option<Closure<L>>>,
    free: Vec<u32>,
    pub(crate) state: CompatCore,
}

impl<L: LoanFamily> Default for Compat<L> {
    fn default() -> Self {
        Compat {
            closures: Vec::new(),
            free: Vec::new(),
            state: CompatCore::default(),
        }
    }
}

impl<L: LoanFamily> Host for Compat<L> {
    type Loans = L;

    fn interrupt(&mut self) -> Result<(), HostError> {
        match &mut self.state.interrupt {
            Some(f) => f(),
            None => Ok(()),
        }
    }

    fn direct_field(&mut self, tag: u8, key: u64, field: &[u8]) -> Option<f64> {
        let fields = self.state.direct_fields.get(usize::from(tag))?.as_ref()?;
        let payload = self.state.payload(key)?;
        fields.get(field, payload.value.as_ref())
    }
}

impl<L: LoanFamily> Compat<L> {
    fn closure(&self, slot: u32) -> Result<&Closure<L>, HostError> {
        self.closures
            .get(slot as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| HostError::raw("internal error: a released host closure ran"))
    }

    fn insert(&mut self, closure: Closure<L>) -> Option<u32> {
        if let Some(slot) = self.free.pop() {
            if let Some(entry) = self.closures.get_mut(slot as usize) {
                *entry = Some(closure);
                return Some(slot);
            }
            return None;
        }
        let slot = u32::try_from(self.closures.len()).ok()?;
        self.closures.push(Some(closure));
        Some(slot)
    }

    fn release(&mut self, slot: u32) {
        if let Some(entry) = self.closures.get_mut(slot as usize)
            && entry.take().is_some()
        {
            self.free.push(slot);
        }
    }
}

fn call<L: LoanFamily>(ctx: &mut HostCtx<'_, L>) -> Result<usize, HostError> {
    ctx.vm.drain_freed();
    let result = match &ctx.vm.host.closure(ctx.data)?.f {
        HostCallable::Fn(f) => {
            let f = *f;
            f(ctx)
        }
        HostCallable::Closure(f) => {
            let f = Rc::clone(f);
            f(ctx)
        }
    };
    ctx.vm.drain_freed();
    result
}

fn cont<L: LoanFamily>(ctx: &mut HostCtx<'_, L>, status: CallStatus) -> Result<usize, HostError> {
    ctx.vm.drain_freed();
    let k = ctx
        .vm
        .host
        .closure(ctx.data)?
        .k
        .clone()
        .ok_or_else(|| HostError::raw("internal error: a host closure has no continuation"))?;
    let result = k(ctx, status);
    ctx.vm.drain_freed();
    result
}

impl<L: LoanFamily> Vm<L> {
    #[inline]
    pub(crate) fn driver<'v, 'l>(&'v mut self, loan: Lent<'l, Compat<L>>) -> CompatDrv<'v, 'l, L> {
        CompatDrv { vm: self, loan }
    }

    /// `core` hosted by an empty closure store.
    pub(crate) fn with_compat(core: Core) -> Result<Vm<L>, Error> {
        let mut vm = HostedVm::from_core(core, Compat::default());
        let cont_id = vm.compat_entry(CONT);
        let ids = (
            vm.add_host_fn(HostEntry::Full { f: call, k: None }, true)?,
            vm.add_host_fn(
                HostEntry::Full {
                    f: call,
                    k: Some(cont_id),
                },
                true,
            )?,
            vm.add_host_fn(HostEntry::Cont(cont), false)?,
        );
        let fixed = (
            vm.compat_entry(CALL),
            vm.compat_entry(CALL_K),
            vm.compat_entry(CONT),
        );
        if ids != fixed {
            return Err(Error::Host(
                "internal error: host entries out of place".to_owned(),
            ));
        }
        Ok(vm)
    }

    /// Releases the closures and payloads of the natives and userdata the
    /// collector freed, then the roots of dropped handles (a payload's
    /// destructor may drop handles, so those go in the same drain).
    pub(crate) fn drain_freed(&mut self) {
        if self.core.heap.has_freed_natives() {
            let (call, call_k) = (self.compat_entry(CALL), self.compat_entry(CALL_K));
            for (id, slot) in self.core.heap.take_freed_natives() {
                if id == call || id == call_k {
                    self.host.release(slot);
                }
            }
        }
        self.host.state.drain_freed_core(&mut self.core);
    }

    /// The layer's safepoint at a host boundary: dropped handles' roots go
    /// first, so the collection sees what the host let go, and what it frees is
    /// released after, so destructors have run when the host operation returns
    /// (the old binding crate's timing). Every safepoint of the layer is this
    /// one; a bare `Core::safepoint` here would keep a dropped handle's object
    /// alive through the cycle.
    pub(crate) fn host_safepoint(&mut self) {
        self.drain_freed();
        self.core.safepoint();
        self.drain_freed();
    }

    /// The id of `Compat`'s fixed entry `index` in this VM's table.
    fn compat_entry(&self, index: u32) -> HostFnId {
        HostFnId::new(self.core.roots.vm_id(), index)
    }

    /// A new handle keeping `value` alive while some clone of it is held.
    #[inline]
    pub(crate) fn new_handle(&mut self, value: Value) -> Result<Handle, Error> {
        self.host.state.new_handle(&mut self.core, value)
    }

    /// The value `handle` keeps; an error for another VM's handle.
    #[inline]
    pub(crate) fn handle_value(&self, handle: &Handle) -> Result<Value, Error> {
        CompatCore::handle_value(&self.core, handle)
    }

    /// Handles held by the host (dropped ones waiting for release excluded).
    pub(crate) fn live_handle_count(&self) -> usize {
        self.host.state.live_handle_count()
    }

    /// The payload of userdata `id`.
    #[inline]
    pub(crate) fn ud_payload(&self, id: UdId) -> Option<&Payload> {
        self.host.state.ud_payload(&self.core, id)
    }

    /// Makes `meta` the metatable every later userdata of type `type_id`
    /// gets (`None` removes it), keeping it rooted while it is here.
    #[inline]
    pub(crate) fn set_type_meta(
        &mut self,
        type_id: TypeId,
        meta: Option<TableId>,
    ) -> Result<(), Error> {
        self.host.state.set_type_meta(&mut self.core, type_id, meta)
    }

    /// A native function for the callable `f`, with continuation `k`.
    pub(crate) fn new_host_native(
        &mut self,
        name: &str,
        f: HostCallable<L>,
        k: Option<Rc<HostContFn<L>>>,
    ) -> VmResult<FnId> {
        self.drain_freed();
        let id = self.compat_entry(if k.is_some() { CALL_K } else { CALL });
        let Some(slot) = self.host.insert(Closure { f, k }) else {
            return Err(self.core.heap.memory_error());
        };
        let native = Function::Native(NativeClosure {
            func: NativeFn::HostFull(id, slot),
            name: Box::from(name),
            upvals: Box::default(),
        });
        match self.core.heap.new_function(native) {
            Ok(fid) => Ok(fid),
            Err(throw) => {
                self.host.release(slot);
                Err(throw)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Compat, Payload};
    use crate::hosted::NoLoan;

    #[test]
    fn a_released_payload_key_finds_nothing_once_its_slot_is_reused() -> Result<(), &'static str> {
        let mut compat = Compat::<NoLoan>::default();
        let old = compat
            .state
            .insert_payload(Payload::new(1u32))
            .ok_or("insert")?;
        compat.state.release_payload(old);
        // A second release of the same key is a no-op: the slot is not
        // freed twice.
        compat.state.release_payload(old);
        let new = compat
            .state
            .insert_payload(Payload::new(2u32))
            .ok_or("insert")?;
        let other = compat
            .state
            .insert_payload(Payload::new(3u32))
            .ok_or("insert")?;
        if new == old || other == old || new == other {
            return Err("a key was handed out twice");
        }
        if compat.state.payload(old).is_some() {
            return Err("a stale key found a payload");
        }
        if compat.state.payload(0).is_some() {
            return Err("key 0 found a payload");
        }
        let value = compat
            .state
            .payload(new)
            .and_then(Payload::cell::<u32>)
            .and_then(|cell| cell.try_borrow().ok().map(|v| *v));
        if value != Some(2) {
            return Err("the reused slot holds the wrong payload");
        }
        Ok(())
    }
}
