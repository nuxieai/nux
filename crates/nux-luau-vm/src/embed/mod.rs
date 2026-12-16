//! The embedding API (phase 2 lane 6): what `nux-scripting` holds and
//! calls. Every seam row the seam doc (`docs/luau-safe-vm-seam.md`) marks
//! lift or reimplement maps to an item here; the evidence doc
//! (`docs/evidence/luau-safe-vm-phase2-lane6-2026-11-11.md`) has the table.
//!
//! Notes below cite "the old binding crate": the vendored VM's binding
//! layer, whose shape this API keeps for `nux-scripting`'s facade (deleted
//! in Phase 3, `docs/evidence/luau-safe-vm-phase3-deletion-2026-11-13.md`).
//!
//! **Handles** (`handle.rs`) are the host's references: rooted while held,
//! VM-scoped (valid on every thread), dropped without touching the VM.
//!
//! **Where the API runs.** At the host's top level (no host callback on
//! the Rust stack) and inside callbacks (through [`HostCtx`], which derefs
//! to the [`Vm`]). Every operation that can run Lua is protected: an error
//! unwinds what the operation pushed and comes back as [`Error`], as C++
//! `lua_pcall` from the host does. At top level, every operation ends at a
//! safepoint, after its results were turned into handles. The one place
//! the API refuses to run is on top of a main thread parked in a yield
//! ([`Vm::start`]); it returns [`Error::Host`] there, as C++ forbids a call
//! on a yielded thread.
//!
//! **Calls** from the host run on the running thread, counted as one C
//! call and not yieldable (C++ `lua_pcall`), each one Rust-stack level
//! bounded by `Limits::max_reentry`. A host callback that yields, calls a
//! function that yields, or re-enters too deep gets an error, never an
//! abort.

mod compat;
mod convert;
mod handle;
mod run;
#[cfg(test)]
mod tests;

pub use compat::{HostContFn, HostFn, InterruptFn, Vm};
pub use convert::{FromLua, FromLuaMulti, IntoLua, IntoLuaMulti};
pub use handle::{
    AnyUserData, Buffer, Function, LightUserData, LuaString, MultiValue, Table, Thread, Value,
};
pub use run::{HostValue, RunState};

/// A host function's view of its call under the lane-6 API: the core's
/// [`HostedCtx`] with this layer's host.
pub type HostCtx<'a, L = NoLoan> = HostedCtx<'a, compat::Compat<L>>;

impl HostError {
    /// An error whose value is `value` (any Lua value, as `error(v, 0)`).
    /// An object's handle goes with the error, keeping it rooted until
    /// the error is raised.
    pub fn from_value(value: Value) -> HostError {
        let plain = match &value {
            Value::Nil => RawValue::Nil,
            Value::Boolean(b) => RawValue::Boolean(*b),
            Value::Number(n) => RawValue::Number(*n),
            Value::Integer(i) => RawValue::Integer(*i),
            Value::Vector(v) => RawValue::Vector(*v),
            Value::LightUserData(l) => RawValue::LightUserdata(l.ptr, l.tag),
            object => match object.handle() {
                Some(h) => {
                    let root = h.root();
                    return HostError(HostErrorKind::Rooted {
                        root,
                        _guard: Some(Box::new(value)),
                    });
                }
                None => RawValue::Nil,
            },
        };
        HostError(HostErrorKind::Value(plain))
    }
}

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::rc::Rc;

use crate::call::{CallMode, Catch, Cont, HostCont, LibCont, Outcome, Request, Resume};
use crate::error::{Error, ErrorKind, Throw, VmResult};
use crate::heap::Function as HeapFunction;
use crate::host::{CallStatus, HostError, HostErrorKind, HostedCtx};
use crate::hosted::{Lent, LoanFamily, NoLoan};
use crate::native::Args;
use crate::thread::{CoStatus, ThreadStatus};
use crate::userdata::UTAG_LIMIT;
use crate::value::{TableId, UdId, Value as RawValue};
use crate::vm::{Core, MIN_STACK, MULTRET};
use compat::Compat;
use compat::Payload;
use convert::conversion;
use handle::Handle;

/// A thread's status as the running thread sees it (C++ `lua_costatus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadState {
    /// Not started, or yielded: `resume` continues it.
    Resumable,
    /// The running thread.
    Running,
    /// Resumed another thread and waits for it.
    Normal,
    /// Returned.
    Finished,
    /// Died with an error.
    Error,
}

/// One frame of the call stack, as `inspect_stack` reports it (C++
/// `lua_Debug` after `lua_getinfo(level, "sl")`).
#[derive(Clone, Debug, PartialEq)]
pub struct StackInfo {
    /// The chunk name, verbatim (`ar.source`); `"=[C]"` for a native.
    pub source: Vec<u8>,
    /// The current line, or -1 for a native.
    pub current_line: i32,
    /// Whether the frame runs a host or builtin function.
    pub is_native: bool,
}

/// Direct-field getters for one userdata tag: key bytes to getter.
pub(crate) struct DirectFields {
    getters: HashMap<Vec<u8>, DirectGetter>,
}

impl DirectFields {
    /// Field `field` of `payload`, if this tag has a getter for it and the
    /// payload is the getter's type.
    pub(crate) fn get(&self, field: &[u8], payload: &dyn Any) -> Option<f64> {
        self.getters.get(field)?(payload)
    }
}

type DirectGetter = Rc<dyn Fn(&dyn Any) -> Option<f64>>;

/// One direct field: its key and its getter on the payload.
pub type DirectField<'a, T> = (&'a str, fn(&T) -> f64);

// ---- raw <-> handle -------------------------------------------------------

impl<L: LoanFamily> Vm<L> {
    /// The raw value of a handle value; an error for another VM's handle.
    pub(crate) fn lower(&self, v: &Value) -> Result<RawValue, Error> {
        Ok(match v {
            Value::Nil => RawValue::Nil,
            Value::Boolean(b) => RawValue::Boolean(*b),
            Value::Number(n) => RawValue::Number(*n),
            Value::Integer(i) => RawValue::Integer(*i),
            Value::Vector(v) => RawValue::Vector(*v),
            Value::LightUserData(l) => RawValue::LightUserdata(l.ptr, l.tag),
            Value::String(h) => self.roots.get(h.0.root())?,
            Value::Table(h) => self.roots.get(h.0.root())?,
            Value::Function(h) => self.roots.get(h.0.root())?,
            Value::Thread(h) => self.roots.get(h.0.root())?,
            Value::UserData(h) => self.roots.get(h.0.root())?,
            Value::Buffer(h) => self.roots.get(h.0.root())?,
        })
    }
}

impl<L: LoanFamily> Vm<L> {
    /// The handle form of a raw value (objects get a rooted handle).
    pub(crate) fn wrap(&mut self, v: RawValue) -> Result<Value, Error> {
        let object = |vm: &mut Vm<L>, v| vm.new_handle(v);
        Ok(match v {
            RawValue::Nil | RawValue::UpRef(_) => Value::Nil,
            RawValue::Boolean(b) => Value::Boolean(b),
            RawValue::Number(n) => Value::Number(n),
            RawValue::Integer(i) => Value::Integer(i),
            RawValue::Vector(v) => Value::Vector(v),
            RawValue::LightUserdata(ptr, tag) => Value::LightUserData(LightUserData { ptr, tag }),
            RawValue::String(_) => Value::String(LuaString(object(self, v)?)),
            RawValue::Table(_) => Value::Table(Table(object(self, v)?)),
            RawValue::Function(_) => Value::Function(Function(object(self, v)?)),
            RawValue::Thread(_) => Value::Thread(Thread(object(self, v)?)),
            RawValue::Buffer(_) => Value::Buffer(Buffer(object(self, v)?)),
            RawValue::Userdata(_) => Value::UserData(AnyUserData(object(self, v)?)),
        })
    }

    /// Converts and lowers `v`. The returned `Value` holds the handle that
    /// roots the raw value: keep it alive until the raw value is stored or
    /// on the stack, since any later conversion or allocation can collect.
    fn lower_into(&mut self, v: impl IntoLua) -> Result<(RawValue, Value), Error> {
        let v = v.into_lua(self)?;
        Ok((self.lower(&v)?, v))
    }

    fn table_id(&self, h: &Handle) -> Result<TableId, Error> {
        match self.handle_value(h)? {
            RawValue::Table(id) => Ok(id),
            other => Err(Error::Host(format!(
                "expected a table, got {}",
                other.type_name()
            ))),
        }
    }

    fn ud_id(&self, h: &Handle) -> Result<UdId, Error> {
        match self.handle_value(h)? {
            RawValue::Userdata(id) => Ok(id),
            other => Err(Error::Host(format!(
                "expected a userdata, got {}",
                other.type_name()
            ))),
        }
    }

    /// The type name of a value, as `typeof` sees it (`__type` honored for
    /// userdata), for conversion errors.
    pub(crate) fn value_type_name(&self, v: &Value) -> String {
        match self.lower(v) {
            Ok(raw) => self.obj_type_name(raw),
            Err(_) => v.type_name().to_owned(),
        }
    }

    // ---- protection ----------------------------------------------------

    /// Runs `op` as a protected call from the host: an error unwinds the
    /// frames and stack it left and is rendered.
    pub(crate) fn protect<R>(
        &mut self,
        op: impl FnOnce(&mut Vm<L>) -> VmResult<R>,
    ) -> Result<R, Error> {
        self.check_entry()?;
        self.drain_freed();
        let (depth, top, saved) = (
            self.frames_observed().len(),
            self.exec.top,
            self.saved_calls(),
        );
        let result = match op(self) {
            Ok(r) => Ok(r),
            Err(throw) => {
                self.unwind(depth, top, saved);
                self.exec.top = top;
                if depth == 0 {
                    self.request.clear();
                }
                Err(self.render_error(throw))
            }
        };
        self.drain_freed();
        result
    }

    /// The safepoint at the end of a top-level operation (nothing on the
    /// stack is live there; handles are roots).
    pub(crate) fn settle(&mut self) {
        if self.host_depth == 0 && !self.has_frames() && self.current == self.main_thread {
            self.exec.top = 0;
            self.host_safepoint();
        }
    }

    /// `protect`, then the result as a handle value, then `settle`.
    fn protect_value(
        &mut self,
        op: impl FnOnce(&mut Vm<L>) -> VmResult<RawValue>,
    ) -> Result<Value, Error> {
        let raw = self.protect(op);
        let out = raw.and_then(|raw| self.wrap(raw));
        self.settle();
        out
    }

    /// Calls `f` with `args` and returns every result (C++ `lua_pcall`
    /// with `LUA_MULTRET`).
    pub(crate) fn call_raw(
        &mut self,
        f: RawValue,
        args: &[RawValue],
        loan: Lent<'_, Compat<L>>,
    ) -> Result<MultiValue, Error> {
        let top = self.exec.top;
        let at = self.scratch();
        let called = self.protect(|vm| {
            vm.ensure_stack(
                at.saturating_add(1)
                    .saturating_add(args.len())
                    .saturating_add(MIN_STACK),
            )?;
            vm.set(at, f);
            for (i, &v) in args.iter().enumerate() {
                vm.set(at.saturating_add(1).saturating_add(i), v);
            }
            vm.exec.top = at.saturating_add(1).saturating_add(args.len());
            vm.call_value(at, args.len(), MULTRET, loan)
        });
        let out = called.and_then(|()| {
            let end = self.exec.top;
            let mut values = Vec::with_capacity(end.saturating_sub(at));
            for slot in at..end {
                let v = self.get(slot);
                values.push(self.wrap(v)?);
            }
            Ok(MultiValue(values))
        });
        self.exec.top = top;
        self.settle();
        out
    }

    // ---- creating values -----------------------------------------------

    /// The running thread's global table (C++ `LUA_GLOBALSINDEX`).
    pub fn globals(&mut self) -> Result<Table, Error> {
        let globals = self.exec.globals;
        self.new_handle(RawValue::Table(globals)).map(Table)
    }

    /// A new empty table.
    pub fn create_table(&mut self) -> Result<Table, Error> {
        self.create_table_with_capacity(0, 0)
    }

    /// A new table with room for `narray` sequence and `nhash` other
    /// entries (C++ `lua_createtable`).
    pub fn create_table_with_capacity(
        &mut self,
        narray: usize,
        nhash: usize,
    ) -> Result<Table, Error> {
        let raw = self.protect(|vm| vm.new_table(narray, nhash).map(RawValue::Table))?;
        let out = self.new_handle(raw).map(Table);
        self.settle();
        out
    }

    /// A sequence table of `values`.
    pub fn create_sequence_from<T: IntoLua>(
        &mut self,
        values: impl IntoIterator<Item = T>,
    ) -> Result<Table, Error> {
        let table = self.create_table()?;
        for (i, v) in values.into_iter().enumerate() {
            table.raw_set(self, i.saturating_add(1) as f64, v)?;
        }
        Ok(table)
    }

    /// An interned string (C++ `lua_pushlstring`).
    pub fn create_string(&mut self, bytes: impl AsRef<[u8]>) -> Result<LuaString, Error> {
        let bytes = bytes.as_ref();
        let raw = self.protect(|vm| {
            if bytes.len() > vm.heap.string_limit {
                return Err(vm.heap.memory_error());
            }
            vm.heap.intern(bytes).map(RawValue::String)
        })?;
        let out = self.new_handle(raw).map(LuaString);
        self.settle();
        out
    }

    /// A zero-filled buffer of `len` bytes (C++ `lua_newbuffer`).
    pub fn create_buffer(&mut self, len: usize) -> Result<Buffer, Error> {
        let raw = self.protect(|vm| vm.new_buffer(len).map(RawValue::Buffer))?;
        let out = self.new_handle(raw).map(Buffer);
        self.settle();
        out
    }

    /// A buffer holding a copy of `bytes`.
    pub fn create_buffer_from(&mut self, bytes: &[u8]) -> Result<Buffer, Error> {
        let buffer = self.create_buffer(bytes.len())?;
        buffer.write_bytes(self, 0, bytes)?;
        Ok(buffer)
    }

    fn new_native(
        &mut self,
        name: &str,
        f: Rc<HostFn<L>>,
        k: Option<Rc<HostContFn<L>>>,
    ) -> Result<Function, Error> {
        let raw = self.protect(|vm| vm.new_host_native(name, f, k).map(RawValue::Function))?;
        let out = self.new_handle(raw).map(Function);
        self.settle();
        out
    }

    /// A host function working on its stack (C++ `lua_pushcclosurek`
    /// without a continuation). `name` is its debug name, which argument
    /// errors print (`invalid argument #1 to 'name' ...`).
    pub fn create_host_function(
        &mut self,
        name: &str,
        f: impl Fn(&mut HostCtx<'_, L>) -> Result<usize, HostError> + 'static,
    ) -> Result<Function, Error> {
        let host: Rc<HostFn<L>> = Rc::new(f);
        self.new_native(name, host, None)
    }

    /// A host function with a continuation (C++ `lua_pushcclosurek`): `k`
    /// runs when a call it requested with [`HostCtx::call_yieldable`] or
    /// [`HostCtx::pcall_yieldable`] finishes, or when a yield it made with
    /// [`HostCtx::yield_values`] is resumed.
    pub fn create_host_function_k(
        &mut self,
        name: &str,
        f: impl Fn(&mut HostCtx<'_, L>) -> Result<usize, HostError> + 'static,
        k: impl Fn(&mut HostCtx<'_, L>, CallStatus) -> Result<usize, HostError> + 'static,
    ) -> Result<Function, Error> {
        let host: Rc<HostFn<L>> = Rc::new(f);
        let cont: Rc<HostContFn<L>> = Rc::new(k);
        self.new_native(name, host, Some(cont))
    }

    /// A typed host function: the arguments convert to `A` (a conversion
    /// failure is `luaL_typeerror` for that argument), the result `R`
    /// converts back. `name` is the debug name errors print.
    pub fn create_function<A, R, F>(&mut self, name: &str, f: F) -> Result<Function, Error>
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
        F: Fn(&mut HostCtx<'_, L>, A) -> Result<R, HostError> + 'static,
    {
        self.create_host_function(name, move |ctx| {
            let args = ctx.args_from::<A>(1)?;
            let results = f(ctx, args)?;
            ctx.push_results(results)
        })
    }

    /// Loads a chunk under its name verbatim (C++ `luau_load` with env 0;
    /// seam item 1, `load_bytecode_as`): the function runs with the
    /// running thread's globals as its environment. Nothing runs.
    pub fn load(&mut self, chunk_name: &[u8], bytecode: &[u8]) -> Result<Function, Error> {
        let env = self.exec.globals;
        self.load_in(chunk_name, bytecode, env)
    }

    /// `load` with `env` as the chunk's environment.
    pub fn load_with_env(
        &mut self,
        chunk_name: &[u8],
        bytecode: &[u8],
        env: &Table,
    ) -> Result<Function, Error> {
        let env = self.table_id(&env.0)?;
        self.load_in(chunk_name, bytecode, env)
    }

    fn load_in(
        &mut self,
        chunk_name: &[u8],
        bytecode: &[u8],
        env: TableId,
    ) -> Result<Function, Error> {
        self.check_entry()?;
        let loaded = crate::bytecode::load::load(self, chunk_name, bytecode, env);
        let out = loaded.and_then(|f| self.new_handle(RawValue::Function(f)).map(Function));
        self.settle();
        out
    }

    /// A new coroutine running `f` (C++ `lua_newthread` + `lua_xpush`),
    /// with the running thread's globals.
    pub fn create_thread(&mut self, f: &Function) -> Result<Thread, Error> {
        let f = self.handle_value(&f.0)?;
        let raw = self.protect(|vm| vm.new_coroutine(f).map(RawValue::Thread))?;
        let out = self.new_handle(raw).map(Thread);
        self.settle();
        out
    }

    /// A module thread (the old binding crate's `create_module_thread`): a
    /// coroutine running `f` whose globals are `env`, so chunks loaded on it
    /// (`HostCtx::load`) see `env`.
    pub fn create_thread_with_env(&mut self, f: &Function, env: &Table) -> Result<Thread, Error> {
        let env = self.table_id(&env.0)?;
        let thread = self.create_thread(f)?;
        if let RawValue::Thread(id) = self.handle_value(&thread.0)? {
            self.heap.thread_mut(id).exec.globals = env;
        }
        Ok(thread)
    }

    // ---- userdata ------------------------------------------------------

    /// A userdata holding `value`, with the metatable registered for `T`
    /// ([`Vm::register_userdata_type`] or [`Vm::set_userdata_metatable`]).
    /// It costs its `size_of` against the memory budget; `T`'s `Drop` runs
    /// once, when the collector frees it or the VM drops.
    pub fn create_userdata<T: 'static>(&mut self, value: T) -> Result<AnyUserData, Error> {
        self.create_userdata_with_size(value, std::mem::size_of::<T>())
    }

    /// `create_userdata` charging `size` bytes (for a value owning heap
    /// memory the budget should see).
    pub fn create_userdata_with_size<T: 'static>(
        &mut self,
        value: T,
        size: usize,
    ) -> Result<AnyUserData, Error> {
        let meta = self
            .host
            .type_metas
            .get(&TypeId::of::<T>())
            .map(|&(meta, _)| meta);
        self.new_userdata_handle(Payload::new(value), size, 0, meta)
    }

    /// A userdata with tag `tag` (C++ `lua_newuserdatatagged`): its
    /// metatable is the tag's ([`Vm::set_tag_metatable`]), else `T`'s.
    pub fn create_userdata_tagged<T: 'static>(
        &mut self,
        value: T,
        tag: u8,
    ) -> Result<AnyUserData, Error> {
        if tag >= UTAG_LIMIT {
            return Err(Error::Host(format!(
                "userdata tag {tag} is not below {UTAG_LIMIT}"
            )));
        }
        let meta = self
            .tag_metas
            .get(usize::from(tag))
            .copied()
            .flatten()
            .or_else(|| {
                self.host
                    .type_metas
                    .get(&TypeId::of::<T>())
                    .map(|&(meta, _)| meta)
            });
        self.new_userdata_handle(Payload::new(value), std::mem::size_of::<T>(), tag, meta)
    }

    fn mark_tag_used(&mut self, tag: u8) {
        if tag != 0
            && let Some(bit) = 1u128.checked_shl(u32::from(tag))
        {
            self.host.used_userdata_tags |= bit;
        }
    }

    fn new_userdata_handle(
        &mut self,
        payload: Payload,
        size: usize,
        tag: u8,
        meta: Option<TableId>,
    ) -> Result<AnyUserData, Error> {
        let raw = self.protect(|vm| {
            vm.new_userdata(payload, size, tag, meta)
                .map(RawValue::Userdata)
        })?;
        self.mark_tag_used(tag);
        let out = self.new_handle(raw).map(AnyUserData);
        self.settle();
        out
    }

    /// The metatable every later `create_userdata::<T>` gets (`None`
    /// removes it). Existing userdata keep theirs.
    pub fn set_userdata_metatable<T: 'static>(&mut self, mt: Option<&Table>) -> Result<(), Error> {
        let meta = match mt {
            Some(t) => Some(self.table_id(&t.0)?),
            None => None,
        };
        self.set_type_meta(TypeId::of::<T>(), meta)
    }

    /// C++ `lua_setuserdatametatable(tag)`: the metatable every later
    /// userdata with `tag` gets.
    pub fn set_tag_metatable(&mut self, tag: u8, mt: Option<&Table>) -> Result<(), Error> {
        if tag >= UTAG_LIMIT {
            return Err(Error::Host(format!(
                "userdata tag {tag} is not below {UTAG_LIMIT}"
            )));
        }
        let id = match mt {
            Some(t) => Some(self.table_id(&t.0)?),
            None => None,
        };
        let index = usize::from(tag);
        if self.tag_metas.len() <= index {
            self.tag_metas.resize(index.saturating_add(1), None);
        }
        if let Some(slot) = self.tag_metas.get_mut(index) {
            *slot = id;
        }
        if id.is_some() {
            self.mark_tag_used(tag);
        }
        Ok(())
    }

    /// Whether `tag` has already been claimed on this VM by a tag metatable,
    /// direct-field registration, or tagged userdata creation.
    pub fn is_tag_in_use(&self, tag: u8) -> bool {
        let index = usize::from(tag);
        let marked = 1u128
            .checked_shl(u32::from(tag))
            .is_some_and(|bit| (self.host.used_userdata_tags & bit) != 0);
        marked
            || self.tag_metas.get(index).is_some_and(Option::is_some)
            || self
                .host
                .direct_fields
                .get(index)
                .is_some_and(Option::is_some)
    }

    /// C++ `lua_registeruserdatadirectfieldget` for every field: `GETTABLEKS`
    /// on a userdata with `tag` holding a `T` reads `key` through the
    /// getter without calling `__index` (seam rows R29, 3.4). Replaces the
    /// tag's previous set.
    pub fn register_direct_fields<T: 'static>(
        &mut self,
        tag: u8,
        fields: &[DirectField<T>],
    ) -> Result<(), Error> {
        if tag >= UTAG_LIMIT {
            return Err(Error::Host(format!(
                "userdata tag {tag} is not below {UTAG_LIMIT}"
            )));
        }
        let mut getters: HashMap<Vec<u8>, DirectGetter> = HashMap::new();
        for &(key, getter) in fields {
            let read: DirectGetter = Rc::new(move |payload: &dyn Any| {
                let cell = payload.downcast_ref::<RefCell<T>>()?;
                let value = cell.try_borrow().ok()?;
                Some(getter(&value))
            });
            getters.insert(key.as_bytes().to_vec(), read);
        }
        let index = usize::from(tag);
        let direct_fields = &mut self.host.direct_fields;
        if direct_fields.len() <= index {
            direct_fields.resize(index.saturating_add(1), None);
        }
        if let Some(slot) = direct_fields.get_mut(index) {
            *slot = Some(Rc::new(DirectFields { getters }));
        }
        self.mark_direct_field_tag(tag);
        self.mark_tag_used(tag);
        Ok(())
    }

    /// Builds `spec`'s metatable, makes it `T`'s (every later
    /// `create_userdata::<T>` gets it) and returns it, writable until the
    /// host makes it read-only (seam item 3).
    pub fn register_userdata_type<T: 'static>(
        &mut self,
        spec: UserDataType<T, L>,
    ) -> Result<Table, Error> {
        let mt = self.create_table()?;
        let methods = self.create_table()?;
        for (name, f) in spec.methods {
            let f = self.new_native(&name, f, None)?;
            methods.raw_set(self, name.as_str(), f)?;
        }
        for (name, f) in spec.meta {
            let f = self.new_native(&name, f, None)?;
            mt.raw_set(self, name.as_str(), f)?;
        }
        if let Some(name) = &spec.type_name {
            mt.raw_set(self, "__type", name.as_str())?;
        }
        if spec.getters.is_empty() && spec.setters.is_empty() {
            mt.raw_set(self, "__index", &methods)?;
        } else {
            let getters = self.create_table()?;
            for (name, f) in spec.getters {
                let f = self.new_native(&name, f, None)?;
                getters.raw_set(self, name.as_str(), f)?;
            }
            let setters = self.create_table()?;
            for (name, f) in spec.setters {
                let f = self.new_native(&name, f, None)?;
                setters.raw_set(self, name.as_str(), f)?;
            }
            // The handles stay alive (and rooted) across the allocations.
            let ups = [
                RawValue::Table(self.table_id(&getters.0)?),
                RawValue::Table(self.table_id(&methods.0)?),
            ];
            let index = self.protect(|vm| {
                vm.new_builtin("__index", crate::native::resumable(dispatch_index), &ups)
            })?;
            let index = self.wrap(index)?;
            mt.raw_set(self, "__index", index)?;
            let ups = [RawValue::Table(self.table_id(&setters.0)?)];
            let newindex = self.protect(|vm| {
                vm.new_builtin(
                    "__newindex",
                    crate::native::resumable(dispatch_newindex),
                    &ups,
                )
            })?;
            let newindex = self.wrap(newindex)?;
            mt.raw_set(self, "__newindex", newindex)?;
        }
        self.set_userdata_metatable::<T>(Some(&mt))?;
        self.settle();
        Ok(mt)
    }

    /// The `__index` and `__newindex` that [`Vm::register_userdata_type`]
    /// installs for a type with fields, over tables the host fills itself
    /// (keys of any type): `__index(ud, k)` calls `getters[k](ud)` when it
    /// is a function, else returns `methods[k]`; `__newindex(ud, k, v)`
    /// calls `setters[k](ud, v)`, else raises `attempt to set unknown field
    /// 'k' on userdata`. For a host that builds a type's metatable from its
    /// own callbacks (`nux-scripting`'s facade).
    pub fn userdata_dispatchers(
        &mut self,
        getters: &Table,
        setters: &Table,
        methods: &Table,
    ) -> Result<(Function, Function), Error> {
        // The handles stay alive (and rooted) across the allocations.
        let ups = [
            RawValue::Table(self.table_id(&getters.0)?),
            RawValue::Table(self.table_id(&methods.0)?),
        ];
        let index = self.protect(|vm| {
            vm.new_builtin("__index", crate::native::resumable(dispatch_index), &ups)
        })?;
        let index = self.new_handle(index).map(Function)?;
        let ups = [RawValue::Table(self.table_id(&setters.0)?)];
        let newindex = self.protect(|vm| {
            vm.new_builtin(
                "__newindex",
                crate::native::resumable(dispatch_newindex),
                &ups,
            )
        })?;
        let newindex = self.new_handle(newindex).map(Function)?;
        self.settle();
        Ok((index, newindex))
    }

    // ---- registry and app data -------------------------------------------

    /// C++ `lua_setfield(LUA_REGISTRYINDEX, name)`.
    pub fn set_named_registry_value(
        &mut self,
        name: &str,
        value: impl IntoLua,
    ) -> Result<(), Error> {
        let (v, _root) = self.lower_into(value)?;
        let registry = self.registry;
        let out = self.protect(|vm| vm.raw_set_str(registry, name, v));
        self.settle();
        out
    }

    /// C++ `lua_getfield(LUA_REGISTRYINDEX, name)`.
    pub fn named_registry_value<T: FromLua>(&mut self, name: &str) -> Result<T, Error> {
        let registry = self.registry;
        let v = self.protect_value(|vm| {
            let key = vm.heap.intern(name.as_bytes())?;
            Ok(vm.heap.table(registry).get_str(key))
        })?;
        T::from_lua(v, self)
    }

    pub fn unset_named_registry_value(&mut self, name: &str) -> Result<(), Error> {
        self.set_named_registry_value(name, Value::Nil)
    }

    /// A reference to `value` that keeps it alive while held (C++
    /// `lua_ref`; seam item 2). Valid from any thread; dropping it never
    /// allocates or enters the VM.
    pub fn create_registry_value(&mut self, value: impl IntoLua) -> Result<RegistryKey, Error> {
        let (v, _root) = self.lower_into(value)?;
        self.new_handle(v).map(RegistryKey)
    }

    /// The value a registry key refers to.
    pub fn registry_value<T: FromLua>(&mut self, key: &RegistryKey) -> Result<T, Error> {
        let raw = self.handle_value(&key.0)?;
        let v = self.wrap(raw)?;
        T::from_lua(v, self)
    }

    /// C++ `lua_unref`: the same as dropping the key.
    pub fn remove_registry_value(&mut self, key: RegistryKey) -> Result<(), Error> {
        self.handle_value(&key.0).map(drop)
    }

    /// Stores per-VM host state of type `T` (the old binding crate's app data),
    /// replacing and returning any earlier one. Values are shared (`Rc`):
    /// reading one does not hold the VM borrowed, so a callback can keep it
    /// across calls into the VM. Use a `RefCell` or `Cell` inside for mutation.
    pub fn set_app_data<T: 'static>(&mut self, value: T) -> Option<Rc<T>> {
        let old = self.host.app_data.insert(TypeId::of::<T>(), Rc::new(value));
        old.and_then(|old| old.downcast::<T>().ok())
    }

    /// The app data of type `T`.
    pub fn app_data<T: 'static>(&self) -> Option<Rc<T>> {
        let v = self.host.app_data.get(&TypeId::of::<T>())?;
        Rc::clone(v).downcast::<T>().ok()
    }

    pub fn remove_app_data<T: 'static>(&mut self) -> Option<Rc<T>> {
        let old = self.host.app_data.remove(&TypeId::of::<T>())?;
        old.downcast::<T>().ok()
    }

    // ---- callbacks ---------------------------------------------------------

    /// Installs the interrupt (C++ `lua_callbacks()->interrupt`, GC steps
    /// excluded) and returns the previous one, so a caller can scope one (the
    /// old binding crate's `scoped_interrupt`) by restoring it afterwards. It
    /// fires at `CALL`, `CALLFB`, `RETURN`, `JUMPBACK`, `JUMPX`, `FORNLOOP`,
    /// `FORGLOOP` and every string pattern step, as C++ Luau does (seam 3.1); an
    /// error it returns is raised on the running thread.
    pub fn set_interrupt(
        &mut self,
        f: impl FnMut() -> Result<(), HostError> + 'static,
    ) -> Option<Box<InterruptFn>> {
        let boxed: Box<InterruptFn> = Box::new(f);
        self.replace_interrupt(Some(boxed))
    }

    /// Removes the interrupt and returns it.
    pub fn remove_interrupt(&mut self) -> Option<Box<InterruptFn>> {
        self.replace_interrupt(None)
    }

    /// Installs `f` (or none) and returns the previous interrupt.
    pub fn replace_interrupt(&mut self, f: Option<Box<InterruptFn>>) -> Option<Box<InterruptFn>> {
        let old = std::mem::replace(&mut self.host.interrupt, f);
        self.core.interrupt_on = self.host.interrupt.is_some();
        old
    }

    /// Configures the clock mode used by `os.clock`, `os.time()` and `os.date()`.
    pub fn set_clock_mode(&mut self, mode: crate::limits::ClockMode) {
        self.core.set_clock_mode(mode);
    }

    /// Sets the memory limit in bytes (`None`: unlimited) and returns the
    /// previous one ([`Core::set_memory_limit`], here for `Vm` callers:
    /// a method reached through `DerefMut` cannot take a second borrow in
    /// its arguments).
    pub fn set_memory_limit(&mut self, limit: Option<usize>) -> Option<usize> {
        self.core.set_memory_limit(limit)
    }

    pub fn memory_limit(&self) -> Option<usize> {
        self.core.memory_limit()
    }

    /// Bytes charged to the budget (objects and stacks).
    pub fn used_memory(&self) -> usize {
        self.core.used_memory()
    }

    /// Whether an allocation was refused since the last
    /// [`Vm::clear_memory_exhausted`] (seam item 10).
    pub fn memory_exhausted(&self) -> bool {
        self.core.memory_exhausted()
    }

    pub fn clear_memory_exhausted(&self) {
        self.core.clear_memory_exhausted();
    }

    /// `lua_gc(LUA_GCSTEP, kb)` from the host; true when a cycle finished.
    pub fn gc_step_kb(&mut self, kb: i32) -> bool {
        self.drain_freed();
        let finished = self.gc_step(kb);
        self.drain_freed();
        finished
    }

    // ---- threads -----------------------------------------------------------

    /// The running thread.
    pub fn current_thread(&mut self) -> Result<Thread, Error> {
        let current = self.current;
        self.new_handle(RawValue::Thread(current)).map(Thread)
    }

    /// The main thread.
    pub fn main_thread(&mut self) -> Result<Thread, Error> {
        let main = self.main_thread;
        self.new_handle(RawValue::Thread(main)).map(Thread)
    }

    /// An opaque id of the running thread, unique across VMs in this
    /// process (the old binding crate's patch 7c9291ae).
    pub fn state_identity(&self) -> u64 {
        (u64::from(self.roots.vm_id()) << 32) | u64::from(self.current.0)
    }

    fn resume_function(&mut self) -> VmResult<RawValue> {
        if let Some(f) = self.resume_fn {
            return Ok(RawValue::Function(f));
        }
        let f = self.new_builtin(
            "resume",
            crate::native::resumable(crate::libs::coroutine::resume_builtin),
            &[],
        )?;
        if let RawValue::Function(id) = f {
            self.resume_fn = Some(id);
            self.pinned.push(f);
        }
        Ok(f)
    }

    // ---- values -------------------------------------------------------------

    /// `lua_tolstring`: a string, or a number rendered with `%.14g`
    /// (seam row R31); `None` for anything else.
    pub fn coerce_string(&mut self, value: &Value) -> Result<Option<LuaString>, Error> {
        if let Value::String(s) = value {
            return Ok(Some(s.clone()));
        }
        let raw = self.lower(value)?;
        let out = self.protect_value(|vm| {
            Ok(vm
                .coerce_to_str(raw)?
                .map_or(RawValue::Nil, RawValue::String))
        })?;
        Ok(match out {
            Value::String(s) => Some(s),
            _ => None,
        })
    }

    /// `lua_tonumberx`: a number, or a string that reads as one.
    pub fn coerce_number(&mut self, value: &Value) -> Result<Option<f64>, Error> {
        Ok(match value {
            Value::Number(n) => Some(*n),
            Value::Integer(i) => Some(*i as f64),
            Value::String(_) => {
                let raw = self.lower(value)?;
                self.to_number(raw)
            }
            _ => None,
        })
    }

    /// `lua_objlen`: string and buffer byte length, a table's border,
    /// a userdata's declared size, 0 otherwise (seam row R32).
    pub fn objlen(&self, value: &Value) -> Result<usize, Error> {
        Ok(match self.lower(value)? {
            RawValue::String(id) => self.heap.str_bytes(id).len(),
            RawValue::Buffer(id) => self.heap.buffer(id).len(),
            RawValue::Table(id) => self.heap.table(id).len(),
            RawValue::Userdata(id) => self.heap.userdata(id).size,
            _ => 0,
        })
    }

    /// `lua_rawequal`.
    pub fn raw_equal(&self, a: &Value, b: &Value) -> Result<bool, Error> {
        Ok(self.lower(a)?.raw_eq(self.lower(b)?))
    }

    /// `lua_topointer`: an identity for objects (stable while the object
    /// lives, unique per object kind), 0 for other values.
    pub fn to_pointer(&self, value: &Value) -> Result<u64, Error> {
        let raw = self.lower(value)?;
        Ok(self.pointer_of(raw))
    }

    /// `tostring(value)` (`__tostring` honored).
    pub fn tostring(&mut self, value: &Value) -> Result<LuaString, Error> {
        let raw = self.lower(value)?;
        let v = self.protect_value(|vm| vm.tostring_value(raw, None).map(RawValue::String))?;
        match v {
            Value::String(s) => Ok(s),
            other => Err(conversion(&other, self, "string")),
        }
    }

    /// The method name of the last `NAMECALL` dispatched through a
    /// `__namecall` metamethod (C++ `lua_namecallatom`'s string; seam item
    /// 4), whatever the metamethod's debug name. As in C++ it is only
    /// meaningful inside that metamethod; outside a host function it is
    /// `None`.
    pub fn namecall_method(&mut self) -> Option<Vec<u8>> {
        self.with_namecall_method(|bytes| bytes.map(<[u8]>::to_vec))
    }

    /// Borrows the current `__namecall` method bytes in place without
    /// allocating a `Vec<u8>`.
    #[inline]
    pub fn with_namecall_method<R>(&mut self, f: impl FnOnce(Option<&[u8]>) -> R) -> R {
        let frames = self.frames_observed();
        let bytes = frames.last().and_then(|frame| {
            let HeapFunction::Native(_) = frames.heap.function(frame.closure) else {
                return None;
            };
            frames.namecall.map(|id| frames.heap.str_bytes(id))
        });
        f(bytes)
    }

    /// Whether the running thread currently has at least one active call frame
    /// (equivalent to `self.inspect_stack(0).is_some()`, without allocating).
    #[inline]
    pub fn has_active_frames(&self) -> bool {
        self.has_frames()
    }

    /// C++ `lua_getinfo(level, "sl")`: level 0 is the running function
    /// (inside a callback, the callback), 1 its caller.
    pub fn inspect_stack(&mut self, level: usize) -> Option<StackInfo> {
        let frames = self.frames_observed();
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

    /// The error object of the last error that reached the host as
    /// `(error object is a <type> value)` (a table, userdata or other
    /// non-string value raised with `error` or by a host function), once.
    /// C++ leaves that object on the stack for the caller; the host API
    /// renders the error as text, so the object is kept here until taken or
    /// until the next error reaches the host (a string or number error
    /// clears it), so it always belongs to the latest failure.
    pub fn take_error_object(&mut self) -> Option<Value> {
        self.host.error_object.take()
    }

    /// The metatable shared by all vectors (the old binding crate's
    /// `set_type_metatable::<Vector>`).
    pub fn set_vector_metatable(&mut self, mt: Option<&Table>) -> Result<(), Error> {
        self.vector_meta = match mt {
            Some(t) => Some(self.table_id(&t.0)?),
            None => None,
        };
        Ok(())
    }

    /// Live handles (tests).
    #[doc(hidden)]
    pub fn live_handles(&self) -> usize {
        self.live_handle_count()
    }
}

/// A reference to a value the registry keeps (the old binding crate's
/// `RegistryKey`, C++ `lua_ref`). A handle under another name.
#[derive(Clone, Debug)]
pub struct RegistryKey(pub(crate) Handle);

// ---- the userdata dispatchers ---------------------------------------------

/// The `__index` of a userdata type with fields (the old binding crate's
/// dispatcher): a getter for the key, else the method table's entry.
fn dispatch_index(vm: &mut Resume<'_>, args: Args) -> VmResult<usize> {
    let ud = vm.arg_or_nil(args, 1);
    let key = vm.arg_or_nil(args, 2);
    let (RawValue::Table(getters), RawValue::Table(methods)) =
        (vm.builtin_upval(0), vm.builtin_upval(1))
    else {
        return Err(vm.runtime_error("internal error: a userdata dispatcher without tables"));
    };
    let getter = vm.heap.table(getters).get(key);
    if let RawValue::Function(_) = getter {
        let func = vm.exec.top;
        vm.push(getter)?;
        vm.push(ud)?;
        return vm.request_call(
            func,
            1,
            1,
            CallMode::Counted,
            LibCont::Results { from: func },
        );
    }
    let method = vm.heap.table(methods).get(key);
    vm.ret(&[method])
}

/// The `__newindex` of a userdata type with fields: a setter for the key,
/// else `attempt to set unknown field 'k' on userdata`.
fn dispatch_newindex(vm: &mut Resume<'_>, args: Args) -> VmResult<usize> {
    let ud = vm.arg_or_nil(args, 1);
    let key = vm.arg_or_nil(args, 2);
    let value = vm.arg_or_nil(args, 3);
    let RawValue::Table(setters) = vm.builtin_upval(0) else {
        return Err(vm.runtime_error("internal error: a userdata dispatcher without tables"));
    };
    let setter = vm.heap.table(setters).get(key);
    if let RawValue::Function(_) = setter {
        let func = vm.exec.top;
        vm.push(setter)?;
        vm.push(ud)?;
        vm.push(value)?;
        return vm.request_call(
            func,
            2,
            0,
            CallMode::Counted,
            LibCont::Results { from: func },
        );
    }
    // The old binding crate's dispatcher formats `tostring(key)`
    // (`USERDATA_DISPATCH`), so any key renders, `__tostring` included.
    match vm.tostring_step(key)? {
        crate::meta::Meta::Done(s) => Err(unknown_field(vm, s)),
        crate::meta::Meta::Call(call) => {
            let at = vm.exec.top;
            vm.push(call.f)?;
            vm.push(key)?;
            let cont = LibCont::Slot {
                f: unknown_field_after,
                at,
            };
            vm.request_call(at, 1, 1, CallMode::Counted, cont)
        }
    }
}

/// `attempt to set unknown field 'k' on userdata` with `key` already
/// rendered: the bytes as they are, up to a NUL (`%s`).
fn unknown_field(vm: &mut Core, key: RawValue) -> Throw {
    let RawValue::String(id) = key else {
        return vm.lib_error("'__tostring' must return a string");
    };
    let bytes = vm.heap.str_bytes(id);
    let name = bytes.split(|&b| b == 0).next().unwrap_or_default();
    let mut text = b"attempt to set unknown field '".to_vec();
    text.extend_from_slice(name);
    text.extend_from_slice(b"' on userdata");
    vm.throw_string(&text, ErrorKind::Runtime)
}

/// `__newindex`'s error after the key's `__tostring` returned to `at`.
fn unknown_field_after(vm: &mut Resume<'_>, at: usize, _: Outcome) -> VmResult<usize> {
    let v = vm.get(at);
    vm.exec.top = at;
    let s = vm.apply_post(crate::meta::Post::ToString, v)?;
    Err(unknown_field(vm, s))
}

// ---- HostCtx: the stack and calls -----------------------------------------

impl<L: LoanFamily> HostCtx<'_, L> {
    pub(crate) fn throw(&mut self, throw: Throw) -> HostError {
        self.vm.host_errors.push(throw.value);
        HostError(HostErrorKind::Throw(throw))
    }

    /// The absolute slot of stack index `i` (1-based from the first
    /// argument; negative from the top), if it is in the frame.
    fn slot(&self, i: isize) -> Option<usize> {
        let base = self.args.base;
        let top = self.vm.exec.top;
        let slot = if i > 0 {
            base.checked_add(i.unsigned_abs())?.checked_sub(1)?
        } else if i < 0 {
            top.checked_sub(i.unsigned_abs())?
        } else {
            return None;
        };
        (slot >= base && slot < top).then_some(slot)
    }

    fn slot_or_error(&self, i: isize) -> Result<usize, HostError> {
        self.slot(i)
            .ok_or_else(|| HostError::raw(format!("stack index {i} is not in the frame")))
    }

    /// C++ `lua_gettop`: the values in the frame.
    pub fn top(&self) -> usize {
        self.vm.exec.top.saturating_sub(self.args.base)
    }

    /// C++ `lua_settop`: grows with nils or drops values.
    pub fn set_top(&mut self, n: usize) -> Result<(), HostError> {
        let new = self.args.base.saturating_add(n);
        if new > self.vm.exec.top {
            if let Err(t) = self.vm.ensure_stack(new.saturating_add(MIN_STACK)) {
                return Err(self.throw(t));
            }
            let top = self.vm.exec.top;
            self.vm.fill_nil(top, new);
        }
        self.vm.exec.top = new;
        Ok(())
    }

    /// Drops `n` values (C++ `lua_pop`).
    pub fn pop(&mut self, n: usize) -> Result<(), HostError> {
        let top = self.top();
        self.set_top(top.saturating_sub(n))
    }

    /// The value at index `i` (nil when out of range, as C++'s
    /// `LUA_TNONE` reads as nil).
    pub fn value(&mut self, i: isize) -> Result<Value, HostError> {
        let v = self.slot(i).map_or(RawValue::Nil, |s| self.vm.get(s));
        self.vm.wrap(v).map_err(HostError::from)
    }

    fn raw_at(&self, i: isize) -> RawValue {
        self.slot(i).map_or(RawValue::Nil, |s| self.vm.get(s))
    }

    /// Reads argument `i` as an exact `i64` integer directly from the stack
    /// without rounding through `f64`.
    #[inline]
    pub fn arg_i64(&self, i: isize) -> Option<i64> {
        match self.raw_at(i) {
            RawValue::Integer(n) => Some(n),
            _ => None,
        }
    }

    /// Reads argument `i` as an `f64` directly from the stack without wrapping.
    #[inline]
    pub fn arg_f64(&self, i: isize) -> Option<f64> {
        match self.raw_at(i) {
            RawValue::Number(n) => Some(n),
            RawValue::Integer(n) => Some(n as f64),
            _ => None,
        }
    }

    /// Reads argument `i` as a 3-component vector directly from the stack.
    #[inline]
    pub fn arg_vector(&self, i: isize) -> Option<[f32; 3]> {
        match self.raw_at(i) {
            RawValue::Vector(v) => Some(v),
            _ => None,
        }
    }

    /// Reads argument `i` as a boolean directly from the stack.
    #[inline]
    pub fn arg_bool(&self, i: isize) -> Option<bool> {
        match self.raw_at(i) {
            RawValue::Boolean(b) => Some(b),
            _ => None,
        }
    }

    /// Whether argument `i` is nil (or absent).
    #[inline]
    pub fn arg_is_nil(&self, i: isize) -> bool {
        matches!(self.raw_at(i), RawValue::Nil)
    }

    /// Whether argument `i` is a table.
    #[inline]
    pub fn arg_is_table(&self, i: isize) -> bool {
        matches!(self.raw_at(i), RawValue::Table(_))
    }

    /// Whether argument `i` is a table that has a metatable installed.
    #[inline]
    pub fn arg_table_has_metatable(&self, i: isize) -> bool {
        match self.raw_at(i) {
            RawValue::Table(tid) => self.vm.heap.table(tid).meta.is_some(),
            _ => false,
        }
    }

    /// Borrows string argument `i`'s bytes in place without creating a handle
    /// or copying.
    #[inline]
    pub fn with_string_arg<R>(&self, i: isize, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        match self.raw_at(i) {
            RawValue::String(id) => Some(f(self.vm.heap.str_bytes(id))),
            _ => None,
        }
    }

    /// Borrows buffer argument `i`'s bytes in place without creating a handle
    /// or copying.
    #[inline]
    pub fn with_buffer_arg<R>(&self, i: isize, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        match self.raw_at(i) {
            RawValue::Buffer(id) => Some(f(self.vm.heap.buffer(id))),
            _ => None,
        }
    }

    /// Checks whether table argument `i`'s raw field `key` equals the interned
    /// string `expected`, with zero handle allocation or string comparison.
    #[inline]
    pub fn table_raw_field_equals(&self, i: isize, key: &LuaString, expected: &LuaString) -> bool {
        let RawValue::Table(tid) = self.raw_at(i) else {
            return false;
        };
        let Ok(k @ RawValue::String(_)) = self.vm.handle_value(&key.0) else {
            return false;
        };
        let Ok(RawValue::String(exp_id)) = self.vm.handle_value(&expected.0) else {
            return false;
        };
        matches!(self.vm.heap.table(tid).get(k), RawValue::String(got_id) if got_id == exp_id)
    }

    /// Reads a raw numeric field `key` from table argument `i`: `Some(Some(n))`
    /// for a number, `Some(None)` when absent (`nil`), and `None` when present
    /// with a non-numeric value or when argument `i` is not a table.
    #[inline]
    pub fn table_raw_field_number_or_nil(&self, i: isize, key: &LuaString) -> Option<Option<f64>> {
        let RawValue::Table(tid) = self.raw_at(i) else {
            return None;
        };
        let Ok(k @ RawValue::String(_)) = self.vm.handle_value(&key.0) else {
            return None;
        };
        match self.vm.heap.table(tid).get(k) {
            RawValue::Nil => Some(None),
            RawValue::Number(n) => Some(Some(n)),
            RawValue::Integer(n) => Some(Some(n as f64)),
            _ => None,
        }
    }

    /// Reads a raw numeric array element `index` (1-based) from table argument
    /// `i`: `Some(Some(n))` for a number, `Some(None)` when absent (`nil`), and
    /// `None` when present with a non-numeric value or not a table.
    #[inline]
    pub fn table_raw_index_number_or_nil(&self, i: isize, index: i64) -> Option<Option<f64>> {
        let RawValue::Table(tid) = self.raw_at(i) else {
            return None;
        };
        match self.vm.heap.table(tid).get_int(index) {
            RawValue::Nil => Some(None),
            RawValue::Number(n) => Some(Some(n)),
            RawValue::Integer(n) => Some(Some(n as f64)),
            _ => None,
        }
    }

    /// Reads a raw numeric field `key` from table argument `i` without wrapping.
    #[inline]
    pub fn table_raw_field_number(&self, i: isize, key: &LuaString) -> Option<f64> {
        self.table_raw_field_number_or_nil(i, key).flatten()
    }

    /// Reads a raw numeric array element `index` (1-based) from table argument
    /// `i` without wrapping.
    #[inline]
    pub fn table_raw_index_number(&self, i: isize, index: i64) -> Option<f64> {
        self.table_raw_index_number_or_nil(i, index).flatten()
    }

    /// Allocates a pre-sized table populated with `(key, value)` hash fields
    /// and optional `metatable`, and pushes it directly onto the stack without
    /// creating a temporary rooted [`Table`] handle.
    pub fn push_table_fields(
        &mut self,
        fields: &[(&LuaString, Value)],
        metatable: Option<&Table>,
    ) -> Result<(), HostError> {
        let mt = match metatable {
            Some(m) => Some(m.id(self.vm).map_err(HostError::from)?),
            None => None,
        };
        for &(key, ref val) in fields {
            let _ = self.vm.handle_value(&key.0).map_err(HostError::from)?;
            let _ = self.vm.lower(val).map_err(HostError::from)?;
        }
        let tid = self
            .vm
            .protect(|vm| {
                let tid = vm.new_table(0, fields.len())?;
                for &(key, ref val) in fields {
                    let k = vm
                        .handle_value(&key.0)
                        .map_err(|e| vm.runtime_error(e.to_string()))?;
                    let v = vm.lower(val).map_err(|e| vm.runtime_error(e.to_string()))?;
                    vm.raw_set(tid, k, v)?;
                }
                if let Some(mt) = mt {
                    vm.heap.table_mut(tid).meta = Some(mt);
                }
                Ok(tid)
            })
            .map_err(HostError::from)?;
        self.vm
            .push(RawValue::Table(tid))
            .map_err(|t| self.throw(t))
    }

    /// Allocates a pre-sized 1-based array table of `f64` values with optional
    /// `metatable`, and pushes it directly onto the stack without creating a
    /// temporary rooted [`Table`] handle.
    pub fn push_table_array_f64(
        &mut self,
        values: &[f64],
        metatable: Option<&Table>,
    ) -> Result<(), HostError> {
        let mt = match metatable {
            Some(m) => Some(m.id(self.vm).map_err(HostError::from)?),
            None => None,
        };
        let tid = self
            .vm
            .protect(|vm| {
                let tid = vm.new_table(values.len(), 0)?;
                for (idx, &val) in values.iter().enumerate() {
                    vm.raw_set(
                        tid,
                        RawValue::Number(idx.saturating_add(1) as f64),
                        RawValue::Number(val),
                    )?;
                }
                if let Some(mt) = mt {
                    vm.heap.table_mut(tid).meta = Some(mt);
                }
                Ok(tid)
            })
            .map_err(HostError::from)?;
        self.vm
            .push(RawValue::Table(tid))
            .map_err(|t| self.throw(t))
    }

    /// The value at index `i` converted to `T`; a failed conversion is
    /// `luaL_typeerror` for argument `i`.
    pub fn get<T: FromLua>(&mut self, i: isize) -> Result<T, HostError> {
        let v = self.value(i)?;
        match T::from_lua(v, self.vm) {
            Ok(t) => Ok(t),
            Err(Error::Conversion { to, .. }) => {
                let n = self.slot(i).map_or(i.unsigned_abs(), |s| {
                    s.saturating_sub(self.args.base).saturating_add(1)
                });
                let args = self.frame_args();
                let t = self.vm.arg_type_error(args, n, to);
                Err(self.throw(t))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The arguments from position `first` on, converted to `A`.
    pub fn args_from<A: FromLuaMulti>(&mut self, first: usize) -> Result<A, HostError> {
        let mut values = Vec::new();
        for n in first..=self.args.nargs {
            let v = self.vm.arg_or_nil(self.args, n);
            values.push(self.vm.wrap(v).map_err(HostError::from)?);
        }
        match A::from_lua_multi(MultiValue(values), self.vm) {
            Ok(a) => Ok(a),
            Err(Error::Conversion { to, position, .. }) => {
                let n = position
                    .unwrap_or(1)
                    .saturating_add(first)
                    .saturating_sub(1);
                let t = self.vm.arg_type_error(self.args, n, to);
                Err(self.throw(t))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Every argument, converted to `A`.
    pub fn args<A: FromLuaMulti>(&mut self) -> Result<A, HostError> {
        self.args_from(1)
    }

    /// The frame's current values as `Args` (for `luaL` errors after
    /// `set_top`).
    fn frame_args(&self) -> Args {
        Args {
            base: self.args.base,
            nargs: self.top(),
        }
    }

    /// Pushes a value.
    pub fn push(&mut self, value: impl IntoLua) -> Result<(), HostError> {
        let v = value.into_lua(self.vm).map_err(HostError::from)?;
        let raw = self.vm.lower(&v).map_err(HostError::from)?;
        self.vm.push(raw).map_err(|t| self.throw(t))
    }

    /// Allocates a tagged userdata and pushes it directly onto the VM stack
    /// without creating a temporary rooted [`AnyUserData`] handle.
    pub fn push_userdata_tagged<T: 'static>(&mut self, value: T, tag: u8) -> Result<(), HostError> {
        if tag >= UTAG_LIMIT {
            return Err(HostError::from(Error::Host(format!(
                "userdata tag {tag} is not below {UTAG_LIMIT}"
            ))));
        }
        let meta = self
            .vm
            .tag_metas
            .get(usize::from(tag))
            .copied()
            .flatten()
            .or_else(|| {
                self.vm
                    .host
                    .type_metas
                    .get(&TypeId::of::<T>())
                    .map(|&(meta, _)| meta)
            });
        let raw = self
            .vm
            .protect(|vm| {
                vm.new_userdata(Payload::new(value), std::mem::size_of::<T>(), tag, meta)
                    .map(RawValue::Userdata)
            })
            .map_err(HostError::from)?;
        self.vm.mark_tag_used(tag);
        self.vm.push(raw).map_err(|t| self.throw(t))
    }

    /// Pushes several values and returns how many (a host function's
    /// result count).
    pub fn push_results(&mut self, values: impl IntoLuaMulti) -> Result<usize, HostError> {
        let values = values.into_lua_multi(self.vm).map_err(HostError::from)?;
        let n = values.len();
        if n > MIN_STACK
            && let Err(t) = {
                let want = self.vm.exec.top.saturating_add(n);
                self.vm.ensure_stack(want)
            }
        {
            return Err(self.throw(t));
        }
        for v in values.0 {
            self.push(v)?;
        }
        Ok(n)
    }

    /// Pushes a copy of the value at index `i` (C++ `lua_pushvalue`).
    pub fn push_copy(&mut self, i: isize) -> Result<(), HostError> {
        let v = self.slot(i).map_or(RawValue::Nil, |s| self.vm.get(s));
        self.vm.push(v).map_err(|t| self.throw(t))
    }

    /// Pops the top value into index `i` (C++ `lua_replace`).
    pub fn replace(&mut self, i: isize) -> Result<(), HostError> {
        let slot = self.slot_or_error(i)?;
        let top = self.slot_or_error(-1)?;
        let v = self.vm.get(top);
        self.vm.set(slot, v);
        self.vm.exec.top = top;
        Ok(())
    }

    /// Moves the top value to index `i`, shifting the values above up
    /// (C++ `lua_insert`).
    pub fn insert(&mut self, i: isize) -> Result<(), HostError> {
        let slot = self.slot_or_error(i)?;
        let top = self.slot_or_error(-1)?;
        let v = self.vm.get(top);
        self.vm
            .copy_slots(slot, slot.saturating_add(1), top.saturating_sub(slot));
        self.vm.set(slot, v);
        Ok(())
    }

    /// Removes the value at index `i`, shifting the values above down
    /// (C++ `lua_remove`).
    pub fn remove(&mut self, i: isize) -> Result<(), HostError> {
        let slot = self.slot_or_error(i)?;
        let top = self.vm.exec.top;
        self.vm.copy_slots(
            slot.saturating_add(1),
            slot,
            top.saturating_sub(slot).saturating_sub(1),
        );
        self.vm.exec.top = top.saturating_sub(1);
        Ok(())
    }

    /// The function at `top - nargs - 1`, checked to be in the frame.
    fn call_slot(&self, nargs: usize) -> Result<usize, HostError> {
        let func = self
            .vm
            .exec
            .top
            .checked_sub(nargs.saturating_add(1))
            .filter(|&f| f >= self.args.base);
        func.ok_or_else(|| HostError::raw("not enough values on the stack for the call"))
    }

    /// C++ `lua_callyieldable`: calls the function below the top `nargs`
    /// values. Return its result from the host function at once
    /// (`return ctx.call_yieldable(..)`): the call runs after the host
    /// function returns, and the function's continuation then runs with
    /// the `nresults` results on top (all of them for a negative count).
    /// The callee may yield when the thread can. Without a continuation the
    /// call's results are the host function's results.
    pub fn call_yieldable(&mut self, nargs: usize, nresults: i32) -> Result<usize, HostError> {
        let func = self.call_slot(nargs)?;
        let mode = if self.cont.is_some() {
            CallMode::CountedYieldable
        } else {
            CallMode::Counted
        };
        let cont = Cont::Host(HostCont {
            k: self.cont,
            data: self.data,
            catch: None,
            results_from: u32::try_from(func).unwrap_or(u32::MAX),
        });
        self.vm.request.set_by_host(Request::Call {
            func,
            nargs,
            nresults: nresults.max(MULTRET),
            mode,
            cont,
        });
        Ok(0)
    }

    /// C++ `lua_pcallyieldable` without a handler: `call_yieldable`, but an
    /// error stops at this call; the continuation runs with
    /// `CallStatus::Error` and the error value on top in place of the
    /// function and its arguments.
    pub fn pcall_yieldable(&mut self, nargs: usize, nresults: i32) -> Result<usize, HostError> {
        let func = self.call_slot(nargs)?;
        let saved = self.vm.saved_calls();
        let mode = if self.vm.yieldable() {
            CallMode::Checked
        } else {
            CallMode::CountedYieldable
        };
        let func_u32 = u32::try_from(func).unwrap_or(u32::MAX);
        let cont = Cont::Host(HostCont {
            k: self.cont,
            data: self.data,
            catch: Some(Catch {
                callee: func_u32,
                handler: None,
                saved,
            }),
            results_from: func_u32,
        });
        self.vm.request.set_by_host(Request::Call {
            func,
            nargs,
            nresults: nresults.max(MULTRET),
            mode,
            cont,
        });
        Ok(0)
    }

    /// C++ `lua_yield`: yields the top `n` values. Return its result from
    /// the host function at once. On resume, the continuation runs with
    /// the resume values on top of the frame (the yielded ones are gone);
    /// without one, the resume values are the function's results. Raises
    /// `attempt to yield across metamethod/C-call boundary` where the
    /// thread cannot yield (inside a call from the host, for one).
    pub fn yield_values(&mut self, n: usize) -> Result<usize, HostError> {
        if !self.vm.yieldable() {
            let t = self
                .vm
                .runtime_error("attempt to yield across metamethod/C-call boundary");
            return Err(self.throw(t));
        }
        if n > self.top() {
            return Err(HostError::raw("not enough values on the stack to yield"));
        }
        let data = self.data;
        let cont = self.cont.map(|k| {
            Cont::Host(HostCont {
                k: Some(k),
                data,
                catch: None,
                results_from: 0,
            })
        });
        self.vm.request.set_by_host(Request::Yield { n, cont });
        Ok(0)
    }

    /// C++ `lua_isyieldable`.
    pub fn is_yieldable(&self) -> bool {
        self.vm.yieldable()
    }

    // ---- luaL checks ---------------------------------------------------

    /// `luaL_checknumber`.
    pub fn check_number(&mut self, n: usize) -> Result<f64, HostError> {
        let args = self.frame_args();
        self.vm.check_number(args, n).map_err(|t| self.throw(t))
    }

    /// `luaL_checkinteger` (a number truncated to `int`).
    pub fn check_integer(&mut self, n: usize) -> Result<i32, HostError> {
        let args = self.frame_args();
        self.vm.check_integer(args, n).map_err(|t| self.throw(t))
    }

    /// `luaL_checkunsigned` (a number converted to `unsigned`, wrapping as
    /// C++'s `luai_num2unsigned` does).
    pub fn check_unsigned(&mut self, n: usize) -> Result<u32, HostError> {
        let x = self.check_number(n)?;
        // C++ `luai_num2unsigned`: through a 64-bit integer, then wrapped.
        Ok((x as i64) as u32)
    }

    /// `luaL_checkboolean`.
    pub fn check_boolean(&mut self, n: usize) -> Result<bool, HostError> {
        let args = self.frame_args();
        match self.vm.arg(args, n) {
            Some(RawValue::Boolean(b)) => Ok(b),
            _ => {
                let t = self.vm.arg_type_error(args, n, "boolean");
                Err(self.throw(t))
            }
        }
    }

    /// `luaL_checkvector`.
    pub fn check_vector(&mut self, n: usize) -> Result<[f32; 3], HostError> {
        let args = self.frame_args();
        self.vm.check_vector(args, n).map_err(|t| self.throw(t))
    }

    /// `luaL_checkany`.
    pub fn check_any(&mut self, n: usize) -> Result<Value, HostError> {
        let args = self.frame_args();
        let v = self.vm.check_any(args, n).map_err(|t| self.throw(t))?;
        self.vm.wrap(v).map_err(HostError::from)
    }

    /// `luaL_checkbuffer`.
    pub fn check_buffer(&mut self, n: usize) -> Result<Buffer, HostError> {
        let args = self.frame_args();
        let id = self
            .vm
            .check_buffer_arg(args, n)
            .map_err(|t| self.throw(t))?;
        match self.vm.wrap(RawValue::Buffer(id)) {
            Ok(Value::Buffer(b)) => Ok(b),
            Ok(_) => Err(HostError::raw("internal error: a buffer handle")),
            Err(e) => Err(e.into()),
        }
    }

    /// Argument `n` as a `T` userdata, else `luaL_typeerror(n, type_name)`.
    /// The cell is the host's: borrowing it does not hold the VM, and a
    /// conflicting borrow is a `try_borrow` error, not a panic.
    pub fn check_userdata<T: 'static>(
        &mut self,
        n: usize,
        type_name: &str,
    ) -> Result<Rc<RefCell<T>>, HostError> {
        let args = self.frame_args();
        if let Some(RawValue::Userdata(id)) = self.vm.arg(args, n)
            && let Some(cell) = self.vm.ud_payload(id).and_then(Payload::cell::<T>)
        {
            return Ok(cell);
        }
        let t = self.vm.arg_type_error(args, n, type_name);
        Err(self.throw(t))
    }

    /// Argument `n` as a userdata with tag `tag` holding a `T` (C++
    /// `lua_touserdatatagged`), or `None`.
    pub fn to_userdata_tagged<T: 'static>(&self, n: usize, tag: u8) -> Option<Rc<RefCell<T>>> {
        match self.vm.arg(self.frame_args(), n)? {
            RawValue::Userdata(id) if self.vm.heap.userdata(id).tag == tag => {
                self.vm.ud_payload(id).and_then(Payload::cell::<T>)
            }
            _ => None,
        }
    }

    /// A `luaL_error`: the message prefixed with the calling Lua position.
    pub fn error(&self, message: impl Into<String>) -> HostError {
        HostError::new(message)
    }

    /// `luaL_argerror`.
    pub fn arg_error(&mut self, n: usize, message: &str) -> HostError {
        let t = self.vm.arg_error(n, message);
        self.throw(t)
    }

    /// `luaL_typeerror`.
    pub fn type_error(&mut self, n: usize, expected: &str) -> HostError {
        let args = self.frame_args();
        let t = self.vm.arg_type_error(args, n, expected);
        self.throw(t)
    }
}

// ---- handle operations ------------------------------------------------------

impl Table {
    fn id<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<TableId, Error> {
        vm.table_id(&self.0)
    }

    /// `t[key]` with metamethods (C++ `lua_gettable`).
    pub fn get<L: LoanFamily, V: FromLua>(
        &self,
        vm: &mut Vm<L>,
        key: impl IntoLua,
    ) -> Result<V, Error> {
        self.get_with(vm, None, key)
    }

    /// [`Table::get`] with `loan` lent to an `__index` it runs.
    pub fn get_lent<V: FromLua, L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: &mut <L as LoanFamily>::Loan<'_>,
        key: impl IntoLua,
    ) -> Result<V, Error> {
        self.get_with(vm, Some(L::shorten(loan)), key)
    }

    fn get_with<L: LoanFamily, V: FromLua>(
        &self,
        vm: &mut Vm<L>,
        loan: Lent<'_, Compat<L>>,
        key: impl IntoLua,
    ) -> Result<V, Error> {
        let t = self.id(vm)?;
        let (k, _key_root) = vm.lower_into(key)?;
        let v = vm.protect_value(|vm| {
            let step = vm.get_table_step(RawValue::Table(t), k)?;
            vm.meta_now(step, loan)
        })?;
        V::from_lua(v, vm)
    }

    /// `t.name` (the old binding crate's patch `get_field`), avoiding a
    /// temporary rooted string handle for the field name.
    pub fn get_field<V: FromLua>(
        &self,
        vm: &mut Vm<impl LoanFamily>,
        name: &str,
    ) -> Result<V, Error> {
        self.get_field_with(vm, None, name)
    }

    /// [`Table::get_field`] with `loan` lent to an `__index` it runs.
    pub fn get_field_lent<V: FromLua, L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: &mut <L as LoanFamily>::Loan<'_>,
        name: &str,
    ) -> Result<V, Error> {
        self.get_field_with(vm, Some(L::shorten(loan)), name)
    }

    fn get_field_with<L: LoanFamily, V: FromLua>(
        &self,
        vm: &mut Vm<L>,
        loan: Lent<'_, Compat<L>>,
        name: &str,
    ) -> Result<V, Error> {
        let t = self.id(vm)?;
        let v = vm.protect_value(|vm| {
            let k = RawValue::String(vm.heap.intern(name.as_bytes())?);
            let step = vm.get_table_step(RawValue::Table(t), k)?;
            vm.meta_now(step, loan)
        })?;
        V::from_lua(v, vm)
    }

    /// `t.name = value` with metamethods, avoiding a temporary rooted string
    /// handle for the field name.
    pub fn set_field<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        name: &str,
        value: impl IntoLua,
    ) -> Result<(), Error> {
        let t = self.id(vm)?;
        let (v, _value_root) = vm.lower_into(value)?;
        let out = vm.protect(|vm| {
            let k = RawValue::String(vm.heap.intern(name.as_bytes())?);
            let step = vm.set_table_step(RawValue::Table(t), k, v)?;
            vm.meta_now(step, None).map(drop)
        });
        vm.settle();
        out
    }

    /// Looks up `self[name]` (honoring `__index`); if it is a function, calls
    /// `f(self, ...extra_args)` for its first return value (`Nil` when none),
    /// returning `Ok(None)` if `self[name]` is not a function.
    ///
    /// Executes lookup, call, and first-result extraction in one protected VM
    /// entry without temporary `Vec` allocations or a rooted function handle.
    pub fn call_method_one<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        name: &str,
        extra_args: &[Value],
    ) -> Result<Option<Value>, Error> {
        self.call_method_one_inner(vm, None, name, extra_args)
    }

    /// [`Table::call_method_one`] with `loan` lent to the function call.
    pub fn call_method_one_lent<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: &mut <L as LoanFamily>::Loan<'_>,
        name: &str,
        extra_args: &[Value],
    ) -> Result<Option<Value>, Error> {
        self.call_method_one_inner(vm, Some(L::shorten(loan)), name, extra_args)
    }

    fn call_method_one_inner<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        mut loan: Lent<'_, Compat<L>>,
        name: &str,
        extra_args: &[Value],
    ) -> Result<Option<Value>, Error> {
        let t = self.id(vm)?;
        for arg in extra_args {
            let _ = vm.lower(arg)?;
        }
        let top = vm.exec.top;
        let outcome = vm.protect(|vm| {
            let k = RawValue::String(vm.heap.intern(name.as_bytes())?);
            let step = vm.get_table_step(RawValue::Table(t), k)?;
            let f = vm.meta_now(step, crate::hosted::reborrow::<Compat<L>>(&mut loan))?;
            if !matches!(f, RawValue::Function(_)) {
                return Ok(None);
            }
            let at = vm.scratch();
            let nargs = 1usize.saturating_add(extra_args.len());
            vm.ensure_stack(
                at.saturating_add(1)
                    .saturating_add(nargs)
                    .saturating_add(MIN_STACK),
            )?;
            vm.set(at, f);
            vm.set(at.saturating_add(1), RawValue::Table(t));
            for (i, arg) in extra_args.iter().enumerate() {
                let raw = vm.lower(arg).map_err(|e| vm.runtime_error(e.to_string()))?;
                vm.set(at.saturating_add(2).saturating_add(i), raw);
            }
            vm.exec.top = at.saturating_add(1).saturating_add(nargs);
            vm.call_value(at, nargs, 1, loan)?;
            Ok(Some(vm.get(at)))
        });
        let out = outcome.and_then(|res| match res {
            Some(raw) => vm.wrap(raw).map(Some),
            None => Ok(None),
        });
        vm.exec.top = top;
        vm.settle();
        out
    }

    /// `t[key] = value` with metamethods (C++ `lua_settable`).
    pub fn set<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        key: impl IntoLua,
        value: impl IntoLua,
    ) -> Result<(), Error> {
        let t = self.id(vm)?;
        let (k, _key_root) = vm.lower_into(key)?;
        let (v, _value_root) = vm.lower_into(value)?;
        let out = vm.protect(|vm| {
            let step = vm.set_table_step(RawValue::Table(t), k, v)?;
            vm.meta_now(step, None).map(drop)
        });
        vm.settle();
        out
    }

    /// `rawget(t, key)`.
    pub fn raw_get<L: LoanFamily, V: FromLua>(
        &self,
        vm: &mut Vm<L>,
        key: impl IntoLua,
    ) -> Result<V, Error> {
        let t = self.id(vm)?;
        let (k, _key_root) = vm.lower_into(key)?;
        let raw = vm.heap.table(t).get(k);
        let v = vm.wrap(raw)?;
        V::from_lua(v, vm)
    }

    /// `rawset(t, key, value)`; a read-only table refuses.
    pub fn raw_set<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        key: impl IntoLua,
        value: impl IntoLua,
    ) -> Result<(), Error> {
        let t = self.id(vm)?;
        let (k, _key_root) = vm.lower_into(key)?;
        let (v, _value_root) = vm.lower_into(value)?;
        let out = vm.protect(|vm| {
            if vm.heap.table(t).readonly {
                return Err(vm.runtime_error("attempt to modify a readonly table"));
            }
            vm.raw_set(t, k, v)
        });
        vm.settle();
        out
    }

    /// The border (`#t` without `__len`, C++ `lua_objlen`).
    pub fn raw_len<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<usize, Error> {
        Ok(vm.heap.table(self.id(vm)?).len())
    }

    /// `#t` with `__len`.
    pub fn len<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<f64, Error> {
        let t = self.id(vm)?;
        let v = vm.protect_value(|vm| {
            let step = vm.length_step(RawValue::Table(t))?;
            vm.meta_now(step, None)
        })?;
        f64::from_lua(v, vm)
    }

    /// `t[#t + 1] = value`, raw (C++ `lua_rawseti(n + 1)`).
    pub fn raw_push<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        value: impl IntoLua,
    ) -> Result<(), Error> {
        let n = self.raw_len(vm)?;
        self.raw_set(vm, n.saturating_add(1) as f64, value)
    }

    /// Whether `t[key]` (with metamethods) is not nil.
    pub fn contains_key<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        key: impl IntoLua,
    ) -> Result<bool, Error> {
        let v: Value = self.get(vm, key)?;
        Ok(!v.is_nil())
    }

    /// Every entry, in `next` order (raw).
    pub fn pairs<K: FromLua, V: FromLua>(
        &self,
        vm: &mut Vm<impl LoanFamily>,
    ) -> Result<Vec<(K, V)>, Error> {
        let t = self.id(vm)?;
        let mut raw = Vec::new();
        let mut cursor = 0usize;
        while let Some((next, k, v)) = vm.heap.table(t).next_from(cursor) {
            raw.push((k, v));
            cursor = next;
        }
        // Root the whole snapshot before any conversion: a conversion can
        // allocate and collect, and a weak table's other entries are held
        // by nothing else.
        let mut rooted = Vec::with_capacity(raw.len());
        for (k, v) in raw {
            rooted.push((vm.wrap(k)?, vm.wrap(v)?));
        }
        let mut out = Vec::with_capacity(rooted.len());
        for (k, v) in rooted {
            out.push((K::from_lua(k, vm)?, V::from_lua(v, vm)?));
        }
        Ok(out)
    }

    /// `t[1]`, `t[2]`, ... up to the first nil (raw).
    pub fn sequence_values<V: FromLua>(
        &self,
        vm: &mut Vm<impl LoanFamily>,
    ) -> Result<Vec<V>, Error> {
        let t = self.id(vm)?;
        let mut out = Vec::new();
        for i in 1i64.. {
            let raw = vm.heap.table(t).get_int(i);
            if raw.is_nil() {
                break;
            }
            let v = vm.wrap(raw)?;
            out.push(V::from_lua(v, vm)?);
        }
        Ok(out)
    }

    /// Removes every entry (raw).
    pub fn clear<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<(), Error> {
        let keys: Vec<(Value, Value)> = self.pairs(vm)?;
        for (k, _) in keys {
            self.raw_set(vm, k, Value::Nil)?;
        }
        Ok(())
    }

    pub fn metatable<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<Option<Table>, Error> {
        let t = self.id(vm)?;
        match vm.heap.table(t).meta {
            Some(mt) => vm.new_handle(RawValue::Table(mt)).map(|h| Some(Table(h))),
            None => Ok(None),
        }
    }

    /// C++ `lua_setmetatable` (no `__metatable` check, as the C API).
    pub fn set_metatable<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        mt: Option<&Table>,
    ) -> Result<(), Error> {
        let t = self.id(vm)?;
        let mt = match mt {
            Some(m) => Some(m.id(vm)?),
            None => None,
        };
        if vm.heap.table(t).readonly {
            return Err(Error::runtime("attempt to modify a readonly table"));
        }
        vm.heap.table_mut(t).meta = mt;
        Ok(())
    }

    /// C++ `lua_setreadonly`.
    pub fn set_readonly<L: LoanFamily>(&self, vm: &mut Vm<L>, readonly: bool) -> Result<(), Error> {
        let t = self.id(vm)?;
        vm.heap.table_mut(t).readonly = readonly;
        Ok(())
    }

    pub fn is_readonly<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<bool, Error> {
        Ok(vm.heap.table(self.id(vm)?).readonly)
    }

    /// C++ `lua_setsafeenv`.
    pub fn set_safeenv<L: LoanFamily>(&self, vm: &mut Vm<L>, safe: bool) -> Result<(), Error> {
        let t = self.id(vm)?;
        vm.heap.table_mut(t).safeenv = safe;
        Ok(())
    }

    pub fn to_pointer<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<u64, Error> {
        vm.to_pointer(&Value::Table(self.clone()))
    }
}

impl Function {
    /// Calls the function (C++ `lua_pcall`): an error comes back as
    /// [`Error`], with the VM as it was before the call.
    pub fn call<A: IntoLuaMulti, R: FromLuaMulti>(
        &self,
        vm: &mut Vm<impl LoanFamily>,
        args: A,
    ) -> Result<R, Error> {
        self.call_with(vm, None, args)
    }

    /// [`Function::call`] with `loan` lent to the call: every host function
    /// it reaches, through any depth of Lua, sees it ([`HostCtx::loan`]).
    pub fn call_lent<A: IntoLuaMulti, R: FromLuaMulti, L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: &mut <L as LoanFamily>::Loan<'_>,
        args: A,
    ) -> Result<R, Error> {
        self.call_with(vm, Some(L::shorten(loan)), args)
    }

    fn call_with<A: IntoLuaMulti, R: FromLuaMulti, L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: Lent<'_, Compat<L>>,
        args: A,
    ) -> Result<R, Error> {
        let f = vm.handle_value(&self.0)?;
        let args = args.into_lua_multi(vm)?;
        let mut raw = Vec::with_capacity(args.len());
        for a in &args.0 {
            raw.push(vm.lower(a)?);
        }
        let results = vm.call_raw(f, &raw, loan)?;
        R::from_lua_multi(results, vm)
    }

    /// Calls the function with `args` and returns only its first return value
    /// (`Nil` when none), without allocating temporary `Vec`s.
    pub fn call_one<L: LoanFamily>(&self, vm: &mut Vm<L>, args: &[Value]) -> Result<Value, Error> {
        self.call_one_inner(vm, None, args)
    }

    /// [`Function::call_one`] with `loan` lent to the call.
    pub fn call_one_lent<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: &mut <L as LoanFamily>::Loan<'_>,
        args: &[Value],
    ) -> Result<Value, Error> {
        self.call_one_inner(vm, Some(L::shorten(loan)), args)
    }

    fn call_one_inner<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: Lent<'_, Compat<L>>,
        args: &[Value],
    ) -> Result<Value, Error> {
        let f = vm.handle_value(&self.0)?;
        for arg in args {
            let _ = vm.lower(arg)?;
        }
        let top = vm.exec.top;
        let at = vm.scratch();
        let raw = vm.protect(|vm| {
            vm.ensure_stack(
                at.saturating_add(1)
                    .saturating_add(args.len())
                    .saturating_add(MIN_STACK),
            )?;
            vm.set(at, f);
            for (i, arg) in args.iter().enumerate() {
                let raw = vm.lower(arg).map_err(|e| vm.runtime_error(e.to_string()))?;
                vm.set(at.saturating_add(1).saturating_add(i), raw);
            }
            vm.exec.top = at.saturating_add(1).saturating_add(args.len());
            vm.call_value(at, args.len(), 1, loan)?;
            Ok(vm.get(at))
        });
        let out = raw.and_then(|raw| vm.wrap(raw));
        vm.exec.top = top;
        vm.settle();
        out
    }

    /// A Lua function's environment (`getfenv`); `None` for a native.
    pub fn environment<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<Option<Table>, Error> {
        let RawValue::Function(id) = vm.handle_value(&self.0)? else {
            return Ok(None);
        };
        match vm.heap.function(id) {
            HeapFunction::Lua(closure) => {
                let env = closure.env;
                vm.new_handle(RawValue::Table(env)).map(|h| Some(Table(h)))
            }
            HeapFunction::Native(_) => Ok(None),
        }
    }

    /// Sets a Lua function's environment (`setfenv`); false for a native.
    pub fn set_environment<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        env: &Table,
    ) -> Result<bool, Error> {
        let env = env.id(vm)?;
        let RawValue::Function(id) = vm.handle_value(&self.0)? else {
            return Ok(false);
        };
        match vm.heap.function_mut(id) {
            HeapFunction::Lua(closure) => {
                closure.env = env;
                vm.env_changed = true;
                Ok(true)
            }
            HeapFunction::Native(_) => Ok(false),
        }
    }

    pub fn to_pointer<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<u64, Error> {
        vm.to_pointer(&Value::Function(self.clone()))
    }
}

impl LuaString {
    /// Borrows the string bytes in place without copying: `f` cannot reach the VM.
    #[inline]
    pub fn with_bytes<L: LoanFamily, R>(
        &self,
        vm: &Vm<L>,
        f: impl FnOnce(&[u8]) -> R,
    ) -> Result<R, Error> {
        match vm.handle_value(&self.0)? {
            RawValue::String(id) => Ok(f(vm.heap.str_bytes(id))),
            other => Err(Error::Host(format!(
                "expected a string, got {}",
                other.type_name()
            ))),
        }
    }

    pub fn as_bytes<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<Vec<u8>, Error> {
        self.with_bytes(vm, <[u8]>::to_vec)
    }

    /// The bytes as UTF-8, or a conversion error.
    pub fn to_str<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<String, Error> {
        String::from_utf8(self.as_bytes(vm)?).map_err(|_| Error::Conversion {
            from: "string".to_owned(),
            to: "UTF-8 string",
            position: None,
        })
    }

    pub fn to_string_lossy<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<String, Error> {
        Ok(String::from_utf8_lossy(&self.as_bytes(vm)?).into_owned())
    }

    pub fn to_pointer<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<u64, Error> {
        vm.to_pointer(&Value::String(self.clone()))
    }
}

impl Buffer {
    fn id<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<crate::value::BufId, Error> {
        match vm.handle_value(&self.0)? {
            RawValue::Buffer(id) => Ok(id),
            other => Err(Error::Host(format!(
                "expected a buffer, got {}",
                other.type_name()
            ))),
        }
    }

    pub fn len<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<usize, Error> {
        Ok(vm.heap.buffer(self.id(vm)?).len())
    }

    pub fn is_empty<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<bool, Error> {
        Ok(self.len(vm)? == 0)
    }

    pub fn to_vec<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<Vec<u8>, Error> {
        Ok(vm.heap.buffer(self.id(vm)?).to_vec())
    }

    /// `len` bytes from `offset`; out of range is an error.
    pub fn read_bytes<L: LoanFamily>(
        &self,
        vm: &Vm<L>,
        offset: usize,
        len: usize,
    ) -> Result<Vec<u8>, Error> {
        let bytes = vm.heap.buffer(self.id(vm)?);
        offset
            .checked_add(len)
            .and_then(|end| bytes.get(offset..end))
            .map(<[u8]>::to_vec)
            .ok_or_else(|| Error::Host("buffer access out of bounds".to_owned()))
    }

    /// Copies `data` in at `offset`; out of range is an error.
    pub fn write_bytes<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        offset: usize,
        data: &[u8],
    ) -> Result<(), Error> {
        let id = self.id(vm)?;
        let bytes = vm.heap.buffer_mut(id);
        let target = offset
            .checked_add(data.len())
            .and_then(|end| bytes.get_mut(offset..end))
            .ok_or_else(|| Error::Host("buffer access out of bounds".to_owned()))?;
        target.copy_from_slice(data);
        Ok(())
    }

    /// Copies `dst.len()` bytes starting at `offset` into `dst` without allocating.
    pub fn copy_range<L: LoanFamily>(
        &self,
        vm: &Vm<L>,
        offset: usize,
        dst: &mut [u8],
    ) -> Result<(), Error> {
        let bytes = vm.heap.buffer(self.id(vm)?);
        let source = offset
            .checked_add(dst.len())
            .and_then(|end| bytes.get(offset..end))
            .ok_or_else(|| Error::Host("buffer access out of bounds".to_owned()))?;
        dst.copy_from_slice(source);
        Ok(())
    }

    /// Borrows the bytes in place without copying: `f` cannot reach the VM.
    pub fn with_bytes<L: LoanFamily, R>(
        &self,
        vm: &Vm<L>,
        f: impl FnOnce(&[u8]) -> R,
    ) -> Result<R, Error> {
        let id = self.id(vm)?;
        Ok(f(vm.heap.buffer(id)))
    }

    /// The bytes in place (seam item 10): `f` cannot reach the VM.
    pub fn with_bytes_mut<L: LoanFamily, R>(
        &self,
        vm: &mut Vm<L>,
        f: impl FnOnce(&mut [u8]) -> R,
    ) -> Result<R, Error> {
        let id = self.id(vm)?;
        Ok(f(vm.heap.buffer_mut(id)))
    }

    pub fn to_pointer<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<u64, Error> {
        vm.to_pointer(&Value::Buffer(self.clone()))
    }
}

impl AnyUserData {
    /// Whether it holds a `T`.
    pub fn is<T: 'static>(&self, vm: &Vm<impl LoanFamily>) -> Result<bool, Error> {
        Ok(vm
            .ud_payload(vm.ud_id(&self.0)?)
            .is_some_and(Payload::is::<T>))
    }

    /// The host value's cell. Borrowing it does not hold the VM.
    pub fn cell<T: 'static>(&self, vm: &Vm<impl LoanFamily>) -> Result<Rc<RefCell<T>>, Error> {
        let data = vm.ud_payload(vm.ud_id(&self.0)?);
        data.and_then(Payload::cell::<T>)
            .ok_or_else(|| Error::Conversion {
                from: data.map_or("userdata", |p| p.type_name).to_owned(),
                to: std::any::type_name::<T>(),
                position: None,
            })
    }

    /// The host value's cell with its type erased: an `Rc<RefCell<T>>`
    /// as `Rc<dyn Any>`, for a host that keeps the cell beside its own
    /// handle and downcasts it later. Borrowing it does not hold the VM.
    pub fn payload<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<Rc<dyn Any>, Error> {
        vm.ud_payload(vm.ud_id(&self.0)?)
            .map(|p| Rc::clone(&p.value))
            .ok_or_else(|| Error::Host("a freed userdata has no payload".to_owned()))
    }

    /// Runs `f` on a shared borrow; a conflicting borrow is an error.
    pub fn borrow<L: LoanFamily, T: 'static, R>(
        &self,
        vm: &Vm<L>,
        f: impl FnOnce(&T) -> R,
    ) -> Result<R, Error> {
        let cell = self.cell::<T>(vm)?;
        let value = cell
            .try_borrow()
            .map_err(|_| Error::runtime("userdata already mutably borrowed"))?;
        Ok(f(&value))
    }

    /// Runs `f` on an exclusive borrow; a conflicting borrow is an error.
    pub fn borrow_mut<L: LoanFamily, T: 'static, R>(
        &self,
        vm: &Vm<L>,
        f: impl FnOnce(&mut T) -> R,
    ) -> Result<R, Error> {
        let cell = self.cell::<T>(vm)?;
        let mut value = cell
            .try_borrow_mut()
            .map_err(|_| Error::runtime("userdata already borrowed"))?;
        Ok(f(&mut value))
    }

    /// A copy of a plain-data payload (seam item 7, `tagged`).
    pub fn get_copy<T: Copy + 'static>(&self, vm: &Vm<impl LoanFamily>) -> Result<T, Error> {
        self.borrow(vm, |t: &T| *t)
    }

    /// Replaces a plain-data payload (seam item 7, `set_tagged`).
    pub fn set_copy<T: Copy + 'static>(
        &self,
        vm: &Vm<impl LoanFamily>,
        value: T,
    ) -> Result<(), Error> {
        self.borrow_mut(vm, |t: &mut T| *t = value)
    }

    pub fn tag<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<u8, Error> {
        Ok(vm.heap.userdata(vm.ud_id(&self.0)?).tag)
    }

    /// Its metatable, the shared per-type or per-tag one (seam item 3).
    pub fn metatable<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<Option<Table>, Error> {
        let id = vm.ud_id(&self.0)?;
        match vm.heap.userdata(id).meta {
            Some(mt) => vm.new_handle(RawValue::Table(mt)).map(|h| Some(Table(h))),
            None => Ok(None),
        }
    }

    pub fn set_metatable<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        mt: Option<&Table>,
    ) -> Result<(), Error> {
        let id = vm.ud_id(&self.0)?;
        let mt = match mt {
            Some(m) => Some(m.id(vm)?),
            None => None,
        };
        vm.heap.set_userdata_meta(id, mt);
        Ok(())
    }

    pub fn to_pointer<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<u64, Error> {
        vm.to_pointer(&Value::UserData(self.clone()))
    }
}

impl Thread {
    fn id<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<crate::value::ThreadId, Error> {
        match vm.handle_value(&self.0)? {
            RawValue::Thread(id) => Ok(id),
            other => Err(Error::Host(format!(
                "expected a thread, got {}",
                other.type_name()
            ))),
        }
    }

    /// Resumes the thread with `args` (C++ `lua_resume` from the running
    /// thread, as `coroutine.resume` does) and returns what it yielded or
    /// returned. A thread that fails, or cannot be resumed, is an error
    /// with the thread's error status.
    pub fn resume<A: IntoLuaMulti, R: FromLuaMulti>(
        &self,
        vm: &mut Vm<impl LoanFamily>,
        args: A,
    ) -> Result<R, Error> {
        let co = self.id(vm)?;
        let args = args.into_lua_multi(vm)?;
        let mut raw = Vec::with_capacity(args.len().saturating_add(1));
        raw.push(RawValue::Thread(co));
        for a in &args.0 {
            raw.push(vm.lower(a)?);
        }
        let resume = vm.protect(|vm| vm.resume_function())?;
        let mut results = vm.call_raw(resume, &raw, None)?.0.into_iter();
        let ok = matches!(results.next(), Some(Value::Boolean(true)));
        if ok {
            return R::from_lua_multi(MultiValue(results.collect()), vm);
        }
        let error = results.next().unwrap_or_default();
        let kind = match vm.heap.thread(co).status {
            ThreadStatus::Failed(kind) => kind,
            _ => ErrorKind::Runtime,
        };
        let message = match &error {
            Value::String(s) => {
                vm.host.error_object = None;
                s.as_bytes(vm)?
            }
            Value::Number(n) => {
                vm.host.error_object = None;
                crate::num::num2str(*n).into_bytes()
            }
            other => {
                let message =
                    format!("(error object is a {} value)", other.type_name()).into_bytes();
                vm.host.error_object = Some(error);
                message
            }
        };
        Err(Error::Lua { kind, message })
    }

    /// Its status as the running thread sees it.
    pub fn status<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<ThreadState, Error> {
        let co = self.id(vm)?;
        Ok(match vm.co_status(co) {
            CoStatus::Running => ThreadState::Running,
            CoStatus::Normal => ThreadState::Normal,
            CoStatus::Suspended => ThreadState::Resumable,
            CoStatus::Dead => match vm.heap.thread(co).status {
                ThreadStatus::Failed(_) => ThreadState::Error,
                _ => ThreadState::Finished,
            },
        })
    }

    /// A value on a parked thread's API stack as C++ leaves it there (C++
    /// `lua_pushvalue(co, index)` then `lua_xmove`): index 1 is the bottom, a
    /// negative index counts from the top, and anything outside the stack is
    /// nil. A fresh thread holds its function; a thread that died with an error
    /// holds that error, where C++ `lua_resume` puts it; a thread that yielded
    /// or returned holds nothing, because [`Thread::resume`] took those values
    /// (as the old binding crate's resume moves them off). The execution stack
    /// below is never exposed. The running thread's stack belongs to its frames
    /// and is not readable here (an error).
    pub fn stack_value<L: LoanFamily>(&self, vm: &mut Vm<L>, index: i32) -> Result<Value, Error> {
        let co = self.id(vm)?;
        if co == vm.current {
            return Err(Error::Host(
                "stack_value: the running thread's stack is not readable".to_owned(),
            ));
        }
        let thread = vm.heap.thread(co);
        let values: Vec<RawValue> = match thread.status {
            ThreadStatus::Fresh => thread
                .exec
                .stack
                .iter()
                .take(thread.exec.top.min(1))
                .copied()
                .collect(),
            ThreadStatus::Failed(_) => vec![thread.error],
            _ => Vec::new(),
        };
        let slot = match index {
            i if i > 0 => usize::try_from(i).ok().and_then(|i| i.checked_sub(1)),
            i if i < 0 => usize::try_from(i.unsigned_abs())
                .ok()
                .and_then(|back| values.len().checked_sub(back)),
            _ => None,
        };
        let raw = slot
            .and_then(|i| values.get(i).copied())
            .unwrap_or(RawValue::Nil);
        let out = vm.wrap(raw);
        vm.settle();
        out
    }

    /// C++ `lua_resetthread` on a thread that is not running.
    pub fn reset<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<(), Error> {
        let co = self.id(vm)?;
        if matches!(vm.co_status(co), CoStatus::Running | CoStatus::Normal) {
            return Err(Error::Host("cannot reset a running thread".to_owned()));
        }
        vm.reset_thread(co);
        Ok(())
    }

    pub fn to_pointer<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<u64, Error> {
        vm.to_pointer(&Value::Thread(self.clone()))
    }
}

// ---- userdata type registration ---------------------------------------------

/// A host userdata type's fields, methods and metamethods (the old binding
/// crate's `UserData` impl), registered with [`Vm::register_userdata_type`].
///
/// The metatable it builds dispatches as the old binding crate's does (seam rows
/// 129–130): with no fields, `__index` is the method table; with fields,
/// `__index` tries a getter, then the method table, and `__newindex` tries a
/// setter, else raises `attempt to set unknown field 'k' on userdata`. No
/// `__namecall` is installed unless the type adds one.
///
/// Methods receive the payload through a `try_borrow`: a method that
/// re-enters Lua which calls a `_mut` method on the same object gets an
/// error, not a panic.
pub struct UserDataType<T: 'static, L: LoanFamily = NoLoan> {
    type_name: Option<String>,
    getters: Vec<(String, Rc<HostFn<L>>)>,
    setters: Vec<(String, Rc<HostFn<L>>)>,
    methods: Vec<(String, Rc<HostFn<L>>)>,
    meta: Vec<(String, Rc<HostFn<L>>)>,
    _type: PhantomData<fn() -> T>,
}

impl<T: 'static, L: LoanFamily> Default for UserDataType<T, L> {
    fn default() -> Self {
        UserDataType::new()
    }
}

/// The receiver, `self` of a method: argument 1 as a `T`.
fn receiver<L: LoanFamily, T: 'static>(
    ctx: &mut HostCtx<'_, L>,
) -> Result<Rc<RefCell<T>>, HostError> {
    let args = ctx.args;
    if let Some(RawValue::Userdata(id)) = ctx.vm.arg(args, 1)
        && let Some(cell) = ctx.vm.ud_payload(id).and_then(Payload::cell::<T>)
    {
        return Ok(cell);
    }
    let name = std::any::type_name::<T>();
    let name = name.rsplit("::").next().unwrap_or(name);
    let t = ctx.vm.arg_type_error(args, 1, name);
    Err(ctx.throw(t))
}

fn borrow_error() -> HostError {
    HostError::new("userdata already mutably borrowed")
}

fn borrow_mut_error() -> HostError {
    HostError::new("userdata already borrowed")
}

impl<T: 'static, L: LoanFamily> UserDataType<T, L> {
    pub fn new() -> UserDataType<T, L> {
        UserDataType {
            type_name: None,
            getters: Vec::new(),
            setters: Vec::new(),
            methods: Vec::new(),
            meta: Vec::new(),
            _type: PhantomData,
        }
    }

    /// Sets `__type` (what `typeof` and argument errors print).
    pub fn type_name(mut self, name: &str) -> Self {
        self.type_name = Some(name.to_owned());
        self
    }

    /// A field read through a getter on the payload.
    pub fn add_field_method_get<R, F>(&mut self, name: &str, f: F)
    where
        R: IntoLua,
        F: Fn(&mut HostCtx<'_, L>, &T) -> Result<R, HostError> + 'static,
    {
        let host: Rc<HostFn<L>> = Rc::new(move |ctx: &mut HostCtx<'_, L>| {
            let cell = receiver::<L, T>(ctx)?;
            let value = cell.try_borrow().map_err(|_| borrow_error())?;
            let r = f(ctx, &value)?;
            drop(value);
            ctx.push(r)?;
            Ok(1)
        });
        self.getters.push((name.to_owned(), host));
    }

    /// A field read through a function of the userdata handle.
    pub fn add_field_function_get<R, F>(&mut self, name: &str, f: F)
    where
        R: IntoLua,
        F: Fn(&mut HostCtx<'_, L>, AnyUserData) -> Result<R, HostError> + 'static,
    {
        let host: Rc<HostFn<L>> = Rc::new(move |ctx: &mut HostCtx<'_, L>| {
            let ud: AnyUserData = ctx.get(1)?;
            let r = f(ctx, ud)?;
            ctx.push(r)?;
            Ok(1)
        });
        self.getters.push((name.to_owned(), host));
    }

    /// A field written through a setter on the payload.
    pub fn add_field_method_set<V, F>(&mut self, name: &str, f: F)
    where
        V: FromLua,
        F: Fn(&mut HostCtx<'_, L>, &mut T, V) -> Result<(), HostError> + 'static,
    {
        let host: Rc<HostFn<L>> = Rc::new(move |ctx: &mut HostCtx<'_, L>| {
            let cell = receiver::<L, T>(ctx)?;
            let v: V = ctx.args_from(2)?;
            let mut value = cell.try_borrow_mut().map_err(|_| borrow_mut_error())?;
            f(ctx, &mut value, v)?;
            Ok(0)
        });
        self.setters.push((name.to_owned(), host));
    }

    /// A method reading the payload (`obj:name(...)`).
    pub fn add_method<A, R, F>(&mut self, name: &str, f: F)
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
        F: Fn(&mut HostCtx<'_, L>, &T, A) -> Result<R, HostError> + 'static,
    {
        let host: Rc<HostFn<L>> = Rc::new(move |ctx: &mut HostCtx<'_, L>| {
            let cell = receiver::<L, T>(ctx)?;
            let a: A = ctx.args_from(2)?;
            let value = cell.try_borrow().map_err(|_| borrow_error())?;
            let r = f(ctx, &value, a)?;
            drop(value);
            ctx.push_results(r)
        });
        self.methods.push((name.to_owned(), host));
    }

    /// A method changing the payload.
    pub fn add_method_mut<A, R, F>(&mut self, name: &str, f: F)
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
        F: Fn(&mut HostCtx<'_, L>, &mut T, A) -> Result<R, HostError> + 'static,
    {
        let host: Rc<HostFn<L>> = Rc::new(move |ctx: &mut HostCtx<'_, L>| {
            let cell = receiver::<L, T>(ctx)?;
            let a: A = ctx.args_from(2)?;
            let mut value = cell.try_borrow_mut().map_err(|_| borrow_mut_error())?;
            let r = f(ctx, &mut value, a)?;
            drop(value);
            ctx.push_results(r)
        });
        self.methods.push((name.to_owned(), host));
    }

    /// A function in the method table (no receiver check).
    pub fn add_function<A, R, F>(&mut self, name: &str, f: F)
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
        F: Fn(&mut HostCtx<'_, L>, A) -> Result<R, HostError> + 'static,
    {
        let host: Rc<HostFn<L>> = Rc::new(move |ctx: &mut HostCtx<'_, L>| {
            let a: A = ctx.args()?;
            let r = f(ctx, a)?;
            ctx.push_results(r)
        });
        self.methods.push((name.to_owned(), host));
    }

    /// A metamethod reading the payload (`__eq`, `__len`, `__tostring`,
    /// arithmetic, `__namecall`, ...). For binary metamethods the receiver
    /// is argument 1, which Lua makes the userdata only when it is the left
    /// operand; use [`UserDataType::add_meta_function`] when either side
    /// may be it.
    pub fn add_meta_method<A, R, F>(&mut self, name: &str, f: F)
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
        F: Fn(&mut HostCtx<'_, L>, &T, A) -> Result<R, HostError> + 'static,
    {
        let host: Rc<HostFn<L>> = Rc::new(move |ctx: &mut HostCtx<'_, L>| {
            let cell = receiver::<L, T>(ctx)?;
            let a: A = ctx.args_from(2)?;
            let value = cell.try_borrow().map_err(|_| borrow_error())?;
            let r = f(ctx, &value, a)?;
            drop(value);
            ctx.push_results(r)
        });
        self.meta.push((name.to_owned(), host));
    }

    /// A metamethod with no receiver conversion.
    pub fn add_meta_function<A, R, F>(&mut self, name: &str, f: F)
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
        F: Fn(&mut HostCtx<'_, L>, A) -> Result<R, HostError> + 'static,
    {
        let host: Rc<HostFn<L>> = Rc::new(move |ctx: &mut HostCtx<'_, L>| {
            let a: A = ctx.args()?;
            let r = f(ctx, a)?;
            ctx.push_results(r)
        });
        self.meta.push((name.to_owned(), host));
    }

    /// A metamethod working on the stack (`__namecall` dispatchers that
    /// read [`Vm::namecall_method`]).
    pub fn add_meta_host_function(
        &mut self,
        name: &str,
        f: impl Fn(&mut HostCtx<'_, L>) -> Result<usize, HostError> + 'static,
    ) {
        self.meta.push((name.to_owned(), Rc::new(f)));
    }
}

#[cfg(test)]
mod frame_perf_tests {
    use super::*;
    use crate::Limits;

    type TestResult = Result<(), Error>;

    fn fail(message: &str) -> Error {
        Error::Host(message.to_owned())
    }

    fn check(condition: bool, message: &str) -> TestResult {
        if condition {
            Ok(())
        } else {
            Err(fail(message))
        }
    }

    struct CounterLoan;
    impl LoanFamily for CounterLoan {
        type Loan<'l> = u32;
        fn shorten<'a, 'l: 'a>(loan: &'a mut u32) -> &'a mut u32 {
            loan
        }
    }

    #[test]
    fn table_field_and_method_one_helpers_honor_metamethods_and_loans() -> TestResult {
        let mut vm = Vm::<CounterLoan>::lending(Limits::default())?;
        let obj = vm.create_table()?;
        let mt = vm.create_table()?;
        let backing = vm.create_table()?;
        let backing_get = backing.clone();
        let backing_set = backing.clone();

        let method = vm.create_host_function("m", |ctx| {
            let delta = ctx.arg_f64(2).unwrap_or(0.0);
            if let Some(loan) = ctx.loan() {
                *loan = loan.saturating_add(10);
            }
            ctx.push(delta + 1.0)?;
            ctx.push(999.0)?;
            Ok(2)
        })?;
        let method_for_idx = method.clone();

        let index_fn = vm.create_host_function("__index", move |ctx| {
            if let Some(loan) = ctx.loan() {
                *loan = loan.saturating_add(1);
            }
            if ctx
                .with_string_arg(2, |b| b == b"dyn_method")
                .unwrap_or(false)
            {
                ctx.push(method_for_idx.clone())?;
                return Ok(1);
            }
            let key = ctx.value(2)?;
            let val: Value = backing_get.raw_get(ctx, key).map_err(HostError::from)?;
            ctx.push(val)?;
            Ok(1)
        })?;
        let newindex_fn = vm.create_host_function("__newindex", move |ctx| {
            let key = ctx.value(2)?;
            let val = ctx.value(3)?;
            backing_set
                .raw_set(ctx, key, val)
                .map_err(HostError::from)?;
            Ok(0)
        })?;
        mt.raw_set(&mut vm, "__index", index_fn)?;
        mt.raw_set(&mut vm, "__newindex", newindex_fn)?;
        obj.set_metatable(&mut vm, Some(&mt))?;

        // set_field / get_field honor __newindex and __index.
        obj.set_field(&mut vm, "alpha", Value::Number(7.5))?;
        let got: Value = obj.get_field(&mut vm, "alpha")?;
        check(
            matches!(got, Value::Number(n) if n == 7.5),
            "get_field via __index",
        )?;

        // get_field_lent forwards loan to __index.
        let mut loan = 0u32;
        let got_lent: Value = obj.get_field_lent(&mut vm, &mut loan, "alpha")?;
        check(
            matches!(got_lent, Value::Number(n) if n == 7.5),
            "get_field_lent value",
        )?;
        check(loan == 1, "get_field_lent forwarded loan to __index")?;

        // call_method_one_lent forwards loan to BOTH __index and the resolved method,
        // and returns only the first return value.
        let mut loan2 = 0u32;
        let res =
            obj.call_method_one_lent(&mut vm, &mut loan2, "dyn_method", &[Value::Number(4.0)])?;
        check(
            matches!(res, Some(Value::Number(n)) if n == 5.0),
            "call_method_one_lent first result",
        )?;
        check(
            loan2 == 11,
            "call_method_one_lent forwarded loan to __index and method",
        )?;

        // Non-function field returns Ok(None).
        let missing = obj.call_method_one(&mut vm, "alpha", &[])?;
        check(missing.is_none(), "non-function field returns Ok(None)")?;

        // Function::call_one and call_one_lent (including 0-return -> Nil and error unwind).
        let void_fn = vm.create_host_function("void_fn", |ctx| {
            if let Some(loan) = ctx.loan() {
                *loan = loan.saturating_add(3);
            }
            Ok(0)
        })?;
        let mut loan3 = 0u32;
        let nil_res = void_fn.call_one_lent(&mut vm, &mut loan3, &[])?;
        check(nil_res.is_nil(), "0-return call_one yields Nil")?;
        check(loan3 == 3, "call_one_lent forwarded loan")?;

        let fail_fn = vm.create_host_function("fail_fn", |_| Err(HostError::raw("boom")))?;
        check(
            fail_fn.call_one(&mut vm, &[]).is_err(),
            "call_one propagates error",
        )?;
        check(!vm.has_active_frames(), "no active frames after calls")?;
        check(vm.accounting_drift() == 0, "zero accounting drift")
    }

    #[test]
    fn host_ctx_zero_handle_stack_and_table_helpers() -> TestResult {
        let mut vm = Vm::new()?;
        check(!vm.has_active_frames(), "top level has no active frames")?;

        let s = vm.create_string(b"hello")?;
        let matched = s.with_bytes(&vm, |b| b == b"hello")?;
        check(matched, "LuaString::with_bytes matches")?;

        let tag: u8 = 77;
        let tag_mt = vm.create_table()?;
        tag_mt.raw_set(&mut vm, "marker", 123.0)?;
        vm.set_tag_metatable(tag, Some(&tag_mt))?;

        let k_kind = vm.create_string(b"_kind")?;
        let k_entity = vm.create_string(b"entity")?;
        let k_x = vm.create_string(b"x")?;
        let k_y = vm.create_string(b"y")?;
        let k_bad = vm.create_string(b"bad")?;
        let k_missing = vm.create_string(b"missing")?;
        let out_mt = vm.create_table()?;

        let k_kind_c = k_kind.clone();
        let k_entity_c = k_entity.clone();
        let k_x_c = k_x.clone();
        let k_y_c = k_y.clone();
        let k_bad_c = k_bad.clone();
        let k_missing_c = k_missing.clone();
        let out_mt_c = out_mt.clone();

        let inspector = vm.create_host_function("inspect", move |ctx| {
            if !ctx.has_active_frames() {
                return Err(HostError::raw("expected active frames inside host fn"));
            }
            if ctx.arg_f64(1) != Some(3.5)
                || ctx.arg_i64(1).is_some()
                || ctx.arg_vector(2) != Some([1.0, 2.0, 3.0])
                || ctx.arg_bool(3) != Some(true)
                || !ctx.arg_is_nil(4)
                || ctx.with_string_arg(5, |b| b == b"abc") != Some(true)
                || ctx.with_buffer_arg(6, |b| b == b"\x01\x02\x03") != Some(true)
                || ctx.arg_i64(8) != Some(9_007_199_254_740_993i64)
            {
                return Err(HostError::raw("scalar/string/buffer stack readers failed"));
            }
            if !ctx.arg_is_table(7)
                || ctx.arg_table_has_metatable(7)
                || !ctx.table_raw_field_equals(7, &k_kind_c, &k_entity_c)
                || ctx.table_raw_field_number_or_nil(7, &k_x_c) != Some(Some(10.0))
                || ctx.table_raw_field_number_or_nil(7, &k_missing_c) != Some(None)
                || ctx.table_raw_field_number_or_nil(7, &k_bad_c).is_some()
                || ctx.table_raw_index_number_or_nil(7, 1) != Some(Some(20.0))
                || ctx.table_raw_index_number_or_nil(7, 2).is_some()
                || ctx.table_raw_index_number_or_nil(7, 3) != Some(None)
            {
                return Err(HostError::raw("raw table lookup helpers failed"));
            }
            ctx.push_table_fields(
                &[(&k_x_c, Value::Number(1.0)), (&k_y_c, Value::Number(2.0))],
                Some(&out_mt_c),
            )?;
            ctx.push_table_array_f64(&[4.0, 5.0, 6.0], Some(&out_mt_c))?;
            ctx.push_userdata_tagged(42u64, tag)?;
            Ok(3)
        })?;

        let tbl = vm.create_table()?;
        tbl.raw_set(&mut vm, "_kind", "entity")?;
        tbl.raw_set(&mut vm, "x", 10.0)?;
        tbl.raw_set(&mut vm, "bad", "not_a_number")?;
        tbl.raw_set(&mut vm, 1i64, 20.0)?;
        tbl.raw_set(&mut vm, 2i64, "nope")?;
        let buf = vm.create_buffer_from(&[1, 2, 3])?;
        let str_arg = vm.create_string(b"abc")?;

        let (fields_tbl, arr_tbl, ud): (Table, Table, AnyUserData) = inspector.call(
            &mut vm,
            (
                3.5f64,
                Value::Vector([1.0, 2.0, 3.0]),
                true,
                Value::Nil,
                str_arg,
                buf,
                tbl,
                Value::Integer(9_007_199_254_740_993i64),
            ),
        )?;
        let fx: f64 = fields_tbl.raw_get(&mut vm, "x")?;
        let fy: f64 = fields_tbl.raw_get(&mut vm, "y")?;
        check(fx == 1.0 && fy == 2.0, "push_table_fields values")?;
        check(
            fields_tbl.metatable(&mut vm)?.is_some(),
            "push_table_fields metatable",
        )?;
        let a1: f64 = arr_tbl.raw_get(&mut vm, 1i64)?;
        let a3: f64 = arr_tbl.raw_get(&mut vm, 3i64)?;
        check(a1 == 4.0 && a3 == 6.0, "push_table_array_f64 values")?;
        check(
            arr_tbl.metatable(&mut vm)?.is_some(),
            "push_table_array_f64 metatable",
        )?;
        check(
            ud.get_copy::<u64>(&vm)? == 42u64,
            "push_userdata_tagged payload",
        )?;
        drop((fields_tbl, arr_tbl, ud, inspector, tag_mt, out_mt, s));
        vm.collect();
        check(
            vm.accounting_drift() == 0,
            "zero accounting drift after drop",
        )
    }
}
