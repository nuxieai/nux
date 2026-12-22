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

pub use compat::{ErasedUserData, HostContFn, HostFn, InterruptFn, NativeHostFn, Vm};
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
    #[cold]
    #[inline(never)]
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
                    return HostError::boxed(HostErrorKind::Rooted {
                        root,
                        _guard: Some(Box::new(value)),
                    });
                }
                None => RawValue::Nil,
            },
        };
        HostError::boxed(HostErrorKind::Value(plain))
    }
}

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;

use crate::call::{CallMode, Catch, Cont, HostCont, LibCont, Outcome, Request, Resume};
use crate::error::{Error, ErrorKind, VmErr, VmResult};
use crate::heap::Function as HeapFunction;
use crate::host::{CallStatus, HostError, HostErrorKind, HostedCtx};
use crate::hosted::{
    Lent, LoanFamily, NoLoan, call_value_dyn, meta_now_dyn, tostring_value_dyn,
};
use crate::native::Args;
use crate::thread::ThreadStatus;
use crate::value::{TableId, Value as RawValue};
use crate::vm::{Core, MIN_STACK, MULTRET};
use compat::{
    Compat, CompatCore, CompatDriver, HostCallable, Payload, compat_new_userdata, compat_protect,
    compat_protect_enter, compat_protect_err, compat_protect_value, compat_settle,
};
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
    getters: Vec<(Vec<u8>, DirectGetter)>,
}

impl DirectFields {
    /// Field `field` of `payload`, if this tag has a getter for it and the
    /// payload is the getter's type.
    pub(crate) fn get(&self, field: &[u8], payload: &dyn Any) -> Option<f64> {
        let (_, getter) = self.getters.iter().find(|(k, _)| k.as_slice() == field)?;
        getter(payload)
    }
}

pub(crate) type DirectGetter = Rc<dyn Fn(&dyn Any) -> Option<f64>>;

/// One direct field: its key and its getter on the payload.
pub type DirectField<'a, T> = (&'a str, fn(&T) -> f64);

// ---- raw <-> handle -------------------------------------------------------

impl<L: LoanFamily> Vm<L> {
    /// The raw value of a handle value; an error for another VM's handle.
    #[inline]
    pub(crate) fn lower(&self, v: &Value) -> Result<RawValue, Error> {
        CompatCore::lower(&self.core, v)
    }

    /// The handle form of a raw value (objects get a rooted handle).
    #[inline]
    pub(crate) fn wrap(&mut self, v: RawValue) -> Result<Value, Error> {
        self.host.state.wrap(&mut self.core, v)
    }

    #[inline]
    fn table_id(&self, h: &Handle) -> Result<TableId, Error> {
        CompatCore::table_id(&self.core, h)
    }

    // ---- protection ----------------------------------------------------

    #[inline]
    fn protect_enter(&mut self) -> Result<(usize, usize, crate::call::Saved), Error> {
        compat_protect_enter(&mut self.driver(None))
    }

    #[inline]
    fn protect_err(
        &mut self,
        saved: (usize, usize, crate::call::Saved),
        err: VmErr,
    ) -> Error {
        compat_protect_err(&mut self.driver(None), saved, err)
    }

    /// Runs `op` as a protected call from the host: an error unwinds the
    /// frames and stack it left and is rendered.
    #[inline]
    pub(crate) fn protect<R>(
        &mut self,
        op: impl FnOnce(&mut Vm<L>) -> VmResult<R>,
    ) -> Result<R, Error> {
        let saved = self.protect_enter()?;
        match op(self) {
            Ok(r) => {
                self.drain_freed();
                Ok(r)
            }
            Err(throw) => Err(self.protect_err(saved, throw)),
        }
    }

    /// The safepoint at the end of a top-level operation (nothing on the
    /// stack is live there; handles are roots).
    #[inline]
    pub(crate) fn settle(&mut self) {
        compat_settle(&mut self.driver(None));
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
    #[inline]
    pub fn create_table_with_capacity(
        &mut self,
        narray: usize,
        nhash: usize,
    ) -> Result<Table, Error> {
        create_table_with_capacity_dyn(&mut self.driver(None), narray, nhash)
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
    #[inline]
    pub fn create_string(&mut self, bytes: impl AsRef<[u8]>) -> Result<LuaString, Error> {
        create_string_bytes_dyn(&mut self.driver(None), bytes.as_ref())
    }

    /// A zero-filled buffer of `len` bytes (C++ `lua_newbuffer`).
    #[inline]
    pub fn create_buffer(&mut self, len: usize) -> Result<Buffer, Error> {
        create_buffer_dyn(&mut self.driver(None), len)
    }

    /// A buffer holding a copy of `bytes`.
    pub fn create_buffer_from(&mut self, bytes: &[u8]) -> Result<Buffer, Error> {
        let buffer = self.create_buffer(bytes.len())?;
        buffer.write_bytes(self, 0, bytes)?;
        Ok(buffer)
    }

    #[inline(never)]
    fn new_native(
        &mut self,
        name: &str,
        f: HostCallable<L>,
        k: Option<Rc<HostContFn<L>>>,
    ) -> Result<Function, Error> {
        let raw = self.protect(|vm| vm.new_host_native(name, f, k).map(RawValue::Function))?;
        let out = self.new_handle(raw).map(Function);
        self.settle();
        out
    }

    /// A stateless host function pointer registered with zero closure
    /// allocation or per-function generic monomorphization.
    #[inline(never)]
    pub fn create_fn(&mut self, name: &str, f: NativeHostFn<L>) -> Result<Function, Error> {
        self.new_native(name, HostCallable::Fn(f), None)
    }

    /// Registers a table of `(field_name, fn_ptr)` entries on `table`, using
    /// each field name as both the table key and the function's debug name.
    #[inline(never)]
    pub fn register_fns(
        &mut self,
        table: &Table,
        entries: &[(&str, NativeHostFn<L>)],
    ) -> Result<(), Error> {
        for &(name, f) in entries {
            let func = self.create_fn(name, f)?;
            table.set_field_value(self, name, Value::Function(func))?;
        }
        Ok(())
    }

    /// Registers a table of `(field_name, debug_name, fn_ptr)` entries on
    /// `table`.
    #[inline(never)]
    pub fn register_named_fns(
        &mut self,
        table: &Table,
        entries: &[(&str, &str, NativeHostFn<L>)],
    ) -> Result<(), Error> {
        for &(field, debug_name, f) in entries {
            let func = self.create_fn(debug_name, f)?;
            table.set_field_value(self, field, Value::Function(func))?;
        }
        Ok(())
    }

    /// A host function working on its stack (C++ `lua_pushcclosurek`
    /// without a continuation). `name` is its debug name, which argument
    /// errors print (`invalid argument #1 to 'name' ...`).
    #[inline]
    pub fn create_host_function(
        &mut self,
        name: &str,
        f: impl Fn(&mut HostCtx<'_, L>) -> Result<usize, HostError> + 'static,
    ) -> Result<Function, Error> {
        let host: Rc<HostFn<L>> = Rc::new(f);
        self.new_native(name, HostCallable::Closure(host), None)
    }

    /// A host function with a continuation (C++ `lua_pushcclosurek`): `k`
    /// runs when a call it requested with [`HostCtx::call_yieldable`] or
    /// [`HostCtx::pcall_yieldable`] finishes, or when a yield it made with
    /// [`HostCtx::yield_values`] is resumed.
    #[inline]
    pub fn create_host_function_k(
        &mut self,
        name: &str,
        f: impl Fn(&mut HostCtx<'_, L>) -> Result<usize, HostError> + 'static,
        k: impl Fn(&mut HostCtx<'_, L>, CallStatus) -> Result<usize, HostError> + 'static,
    ) -> Result<Function, Error> {
        let host: Rc<HostFn<L>> = Rc::new(f);
        let cont: Rc<HostContFn<L>> = Rc::new(k);
        self.new_native(name, HostCallable::Closure(host), Some(cont))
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

    #[inline]
    fn load_in(
        &mut self,
        chunk_name: &[u8],
        bytecode: &[u8],
        env: TableId,
    ) -> Result<Function, Error> {
        load_in_dyn(&mut self.driver(None), chunk_name, bytecode, env)
    }

    /// A new coroutine running `f` (C++ `lua_newthread` + `lua_xpush`),
    /// with the running thread's globals.
    #[inline]
    pub fn create_thread(&mut self, f: &Function) -> Result<Thread, Error> {
        create_thread_dyn(&mut self.driver(None), f)
    }

    /// A module thread (the old binding crate's `create_module_thread`): a
    /// coroutine running `f` whose globals are `env`, so chunks loaded on it
    /// (`HostCtx::load`) see `env`.
    #[inline]
    pub fn create_thread_with_env(&mut self, f: &Function, env: &Table) -> Result<Thread, Error> {
        create_thread_with_env_dyn(&mut self.driver(None), f, env)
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
    #[inline]
    pub fn create_userdata_with_size<T: 'static>(
        &mut self,
        value: T,
        size: usize,
    ) -> Result<AnyUserData, Error> {
        create_userdata_payload_dyn(&mut self.driver(None), Payload::new(value), size)
    }

    /// A userdata with tag `tag` (C++ `lua_newuserdatatagged`): its
    /// metatable is the tag's ([`Vm::set_tag_metatable`]), else `T`'s.
    #[inline]
    pub fn create_userdata_tagged<T: 'static>(
        &mut self,
        value: T,
        tag: u8,
    ) -> Result<AnyUserData, Error> {
        self.create_userdata_tagged_erased(ErasedUserData::new(value), tag)
    }

    /// Type-erased counterpart of [`Vm::create_userdata_tagged`], allowing
    /// wrapper layers to route tagged userdata allocation through a single
    /// non-generic function.
    #[inline]
    pub fn create_userdata_tagged_erased(
        &mut self,
        value: ErasedUserData,
        tag: u8,
    ) -> Result<AnyUserData, Error> {
        create_userdata_tagged_erased_dyn(&mut self.driver(None), value, tag)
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
    #[inline]
    pub fn set_tag_metatable(&mut self, tag: u8, mt: Option<&Table>) -> Result<(), Error> {
        self.host.state.set_tag_metatable(&mut self.core, tag, mt)
    }

    /// Whether `tag` has already been claimed on this VM by a tag metatable,
    /// direct-field registration, or tagged userdata creation.
    #[inline]
    pub fn is_tag_in_use(&self, tag: u8) -> bool {
        self.host.state.is_tag_in_use(&self.core, tag)
    }

    #[inline(never)]
    fn register_direct_fields_dyn<'a>(
        &mut self,
        tag: u8,
        len: usize,
        make: &mut dyn FnMut() -> Option<(&'a str, DirectGetter)>,
    ) -> Result<(), Error> {
        let mut getters: Vec<(Vec<u8>, DirectGetter)> = Vec::with_capacity(len);
        while let Some((key, read)) = make() {
            CompatCore::insert_direct_getter(&mut getters, key, read);
        }
        self.host
            .state
            .install_direct_fields(&mut self.core, tag, getters)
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
        let mut iter = fields.iter().copied();
        self.register_direct_fields_dyn(tag, fields.len(), &mut || {
            let (key, getter) = iter.next()?;
            let read: DirectGetter = Rc::new(move |payload: &dyn Any| {
                let cell = payload.downcast_ref::<RefCell<T>>()?;
                let value = cell.try_borrow().ok()?;
                Some(getter(&value))
            });
            Some((key, read))
        })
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
            let f = self.new_native(&name, HostCallable::Closure(f), None)?;
            methods.raw_set(self, name.as_str(), f)?;
        }
        for (name, f) in spec.meta {
            let f = self.new_native(&name, HostCallable::Closure(f), None)?;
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
                let f = self.new_native(&name, HostCallable::Closure(f), None)?;
                getters.raw_set(self, name.as_str(), f)?;
            }
            let setters = self.create_table()?;
            for (name, f) in spec.setters {
                let f = self.new_native(&name, HostCallable::Closure(f), None)?;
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
    #[inline]
    pub fn userdata_dispatchers(
        &mut self,
        getters: &Table,
        setters: &Table,
        methods: &Table,
    ) -> Result<(Function, Function), Error> {
        userdata_dispatchers_dyn(&mut self.driver(None), getters, setters, methods)
    }

    // ---- registry and app data -------------------------------------------

    /// C++ `lua_setfield(LUA_REGISTRYINDEX, name)`.
    #[inline]
    pub fn set_named_registry_value(
        &mut self,
        name: &str,
        value: impl IntoLua,
    ) -> Result<(), Error> {
        let value = value.into_lua(self)?;
        set_named_registry_raw_dyn(&mut self.driver(None), name, value)
    }

    /// C++ `lua_getfield(LUA_REGISTRYINDEX, name)`.
    #[inline]
    pub fn named_registry_value<T: FromLua>(&mut self, name: &str) -> Result<T, Error> {
        let v = named_registry_raw_dyn(&mut self.driver(None), name)?;
        T::from_lua(v, self)
    }

    pub fn unset_named_registry_value(&mut self, name: &str) -> Result<(), Error> {
        set_named_registry_raw_dyn(&mut self.driver(None), name, Value::Nil)
    }

    /// A reference to `value` that keeps it alive while held (C++
    /// `lua_ref`; seam item 2). Valid from any thread; dropping it never
    /// allocates or enters the VM.
    #[inline]
    pub fn create_registry_value(&mut self, value: impl IntoLua) -> Result<RegistryKey, Error> {
        let value = value.into_lua(self)?;
        let v = self.lower(&value)?;
        self.new_handle(v).map(RegistryKey)
    }

    /// The value a registry key refers to.
    #[inline]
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
    #[inline]
    pub fn set_app_data<T: 'static>(&mut self, value: T) -> Option<Rc<T>> {
        self.host
            .state
            .set_app_data_any(TypeId::of::<T>(), Rc::new(value))
            .and_then(|old| old.downcast::<T>().ok())
    }

    /// The app data of type `T`.
    #[inline]
    pub fn app_data<T: 'static>(&self) -> Option<Rc<T>> {
        self.host
            .state
            .app_data_any(TypeId::of::<T>())
            .and_then(|v| v.downcast::<T>().ok())
    }

    #[inline]
    pub fn remove_app_data<T: 'static>(&mut self) -> Option<Rc<T>> {
        self.host
            .state
            .remove_app_data_any(TypeId::of::<T>())
            .and_then(|old| old.downcast::<T>().ok())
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
        let old = std::mem::replace(&mut self.host.state.interrupt, f);
        self.core.interrupt_on = self.host.state.interrupt.is_some();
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

    // ---- values -------------------------------------------------------------

    /// `lua_tolstring`: a string, or a number rendered with `%.14g`
    /// (seam row R31); `None` for anything else.
    #[inline]
    pub fn coerce_string(&mut self, value: &Value) -> Result<Option<LuaString>, Error> {
        coerce_string_dyn(&mut self.driver(None), value)
    }

    /// `lua_tonumberx`: a number, or a string that reads as one.
    #[inline]
    pub fn coerce_number(&mut self, value: &Value) -> Result<Option<f64>, Error> {
        CompatCore::coerce_number(&self.core, value)
    }

    /// `lua_objlen`: string and buffer byte length, a table's border,
    /// a userdata's declared size, 0 otherwise (seam row R32).
    #[inline]
    pub fn objlen(&self, value: &Value) -> Result<usize, Error> {
        CompatCore::objlen(&self.core, value)
    }

    /// `lua_rawequal`.
    #[inline]
    pub fn raw_equal(&self, a: &Value, b: &Value) -> Result<bool, Error> {
        CompatCore::raw_equal(&self.core, a, b)
    }

    /// `lua_topointer`: an identity for objects (stable while the object
    /// lives, unique per object kind), 0 for other values.
    #[inline]
    pub fn to_pointer(&self, value: &Value) -> Result<u64, Error> {
        CompatCore::to_pointer(&self.core, value)
    }

    /// `tostring(value)` (`__tostring` honored).
    #[inline]
    pub fn tostring(&mut self, value: &Value) -> Result<LuaString, Error> {
        tostring_dyn(&mut self.driver(None), value)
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
    #[inline]
    pub fn inspect_stack(&mut self, level: usize) -> Option<StackInfo> {
        CompatCore::inspect_stack(&mut self.core, level)
    }

    /// The error object of the last error that reached the host as
    /// `(error object is a <type> value)` (a table, userdata or other
    /// non-string value raised with `error` or by a host function), once.
    /// C++ leaves that object on the stack for the caller; the host API
    /// renders the error as text, so the object is kept here until taken or
    /// until the next error reaches the host (a string or number error
    /// clears it), so it always belongs to the latest failure.
    pub fn take_error_object(&mut self) -> Option<Value> {
        self.host.state.error_object.take()
    }

    /// The metatable shared by all vectors (the old binding crate's
    /// `set_type_metatable::<Vector>`).
    #[inline]
    pub fn set_vector_metatable(&mut self, mt: Option<&Table>) -> Result<(), Error> {
        CompatCore::set_vector_metatable(&mut self.core, mt)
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
#[cold]
#[inline(never)]
fn unknown_field(vm: &mut Core, key: RawValue) -> VmErr {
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
    pub(crate) fn throw(&mut self, err: VmErr) -> HostError {
        self.vm.host_err(err)
    }

    /// The absolute slot of stack index `i` (1-based from the first
    /// argument; negative from the top), if it is in the frame.
    #[inline]
    fn slot(&self, i: isize) -> Option<usize> {
        frame_slot(self.args.base, self.vm.exec.top, i)
    }

    /// C++ `lua_gettop`: the values in the frame.
    pub fn top(&self) -> usize {
        self.vm.exec.top.saturating_sub(self.args.base)
    }

    /// C++ `lua_settop`: grows with nils or drops values.
    #[inline]
    pub fn set_top(&mut self, n: usize) -> Result<(), HostError> {
        ctx_set_top(&mut self.vm.core, self.args.base, n)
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
    #[inline]
    pub fn push_table_fields(
        &mut self,
        fields: &[(&LuaString, Value)],
        metatable: Option<&Table>,
    ) -> Result<(), HostError> {
        ctx_push_table_fields_dyn(&mut self.vm.driver(None), fields, metatable)
    }

    /// Allocates a pre-sized 1-based array table of `f64` values with optional
    /// `metatable`, and pushes it directly onto the stack without creating a
    /// temporary rooted [`Table`] handle.
    #[inline]
    pub fn push_table_array_f64(
        &mut self,
        values: &[f64],
        metatable: Option<&Table>,
    ) -> Result<(), HostError> {
        ctx_push_table_array_f64_dyn(&mut self.vm.driver(None), values, metatable)
    }

    /// The value at index `i` converted to `T`; a failed conversion is
    /// `luaL_typeerror` for argument `i`.
    #[inline]
    pub fn get<T: FromLua>(&mut self, i: isize) -> Result<T, HostError> {
        let v = self.value(i)?;
        T::from_lua(v, self.vm)
            .map_err(|err| ctx_map_slot_conversion_error(&mut self.vm.core, self.args.base, i, err))
    }

    /// The arguments from position `first` on, converted to `A`.
    #[inline]
    pub fn args_from<A: FromLuaMulti>(&mut self, first: usize) -> Result<A, HostError> {
        let values = ctx_collect_args_from(&mut self.vm.core, &mut self.vm.host.state, self.args, first)?;
        A::from_lua_multi(values, self.vm)
            .map_err(|err| ctx_map_arg_conversion_error(&mut self.vm.core, self.args, first, err))
    }

    /// Every argument, converted to `A`.
    #[inline]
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
    #[inline]
    pub fn push(&mut self, value: impl IntoLua) -> Result<(), HostError> {
        let v = value.into_lua(self.vm).map_err(HostError::from)?;
        ctx_push_value(&mut self.vm.core, v)
    }

    /// Allocates a tagged userdata and pushes it directly onto the VM stack
    /// without creating a temporary rooted [`AnyUserData`] handle.
    #[inline]
    pub fn push_userdata_tagged<T: 'static>(&mut self, value: T, tag: u8) -> Result<(), HostError> {
        self.push_userdata_tagged_erased(ErasedUserData::new(value), tag)
    }

    /// Type-erased counterpart of [`HostCtx::push_userdata_tagged`].
    #[inline]
    pub fn push_userdata_tagged_erased(
        &mut self,
        value: ErasedUserData,
        tag: u8,
    ) -> Result<(), HostError> {
        ctx_push_userdata_tagged_erased_dyn(&mut self.vm.driver(None), value, tag)
    }

    /// Pushes several values and returns how many (a host function's
    /// result count).
    #[inline]
    pub fn push_results(&mut self, values: impl IntoLuaMulti) -> Result<usize, HostError> {
        let values = values.into_lua_multi(self.vm).map_err(HostError::from)?;
        ctx_push_multi(&mut self.vm.core, values)
    }

    /// Pushes a copy of the value at index `i` (C++ `lua_pushvalue`).
    #[inline]
    pub fn push_copy(&mut self, i: isize) -> Result<(), HostError> {
        let v = self.slot(i).map_or(RawValue::Nil, |s| self.vm.get(s));
        self.vm.push(v).map_err(|t| self.throw(t))
    }

    /// Pops the top value into index `i` (C++ `lua_replace`).
    #[inline]
    pub fn replace(&mut self, i: isize) -> Result<(), HostError> {
        ctx_replace(&mut self.vm.core, self.args.base, i)
    }

    /// Moves the top value to index `i`, shifting the values above up
    /// (C++ `lua_insert`).
    #[inline]
    pub fn insert(&mut self, i: isize) -> Result<(), HostError> {
        ctx_insert(&mut self.vm.core, self.args.base, i)
    }

    /// Removes the value at index `i`, shifting the values above down
    /// (C++ `lua_remove`).
    #[inline]
    pub fn remove(&mut self, i: isize) -> Result<(), HostError> {
        ctx_remove(&mut self.vm.core, self.args.base, i)
    }

    /// C++ `lua_callyieldable`: calls the function below the top `nargs`
    /// values. Return its result from the host function at once
    /// (`return ctx.call_yieldable(..)`): the call runs after the host
    /// function returns, and the function's continuation then runs with
    /// the `nresults` results on top (all of them for a negative count).
    /// The callee may yield when the thread can. Without a continuation the
    /// call's results are the host function's results.
    #[inline]
    pub fn call_yieldable(&mut self, nargs: usize, nresults: i32) -> Result<usize, HostError> {
        ctx_call_yieldable(&mut self.vm.core, self.args.base, self.cont, self.data, nargs, nresults)
    }

    /// C++ `lua_pcallyieldable` without a handler: `call_yieldable`, but an
    /// error stops at this call; the continuation runs with
    /// `CallStatus::Error` and the error value on top in place of the
    /// function and its arguments.
    #[inline]
    pub fn pcall_yieldable(&mut self, nargs: usize, nresults: i32) -> Result<usize, HostError> {
        ctx_pcall_yieldable(&mut self.vm.core, self.args.base, self.cont, self.data, nargs, nresults)
    }

    /// C++ `lua_yield`: yields the top `n` values. Return its result from
    /// the host function at once. On resume, the continuation runs with
    /// the resume values on top of the frame (the yielded ones are gone);
    /// without one, the resume values are the function's results. Raises
    /// `attempt to yield across metamethod/C-call boundary` where the
    /// thread cannot yield (inside a call from the host, for one).
    #[inline]
    pub fn yield_values(&mut self, n: usize) -> Result<usize, HostError> {
        ctx_yield_values(&mut self.vm.core, self.args.base, self.cont, self.data, n)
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

    #[inline(never)]
    fn userdata_arg_any(&self, n: usize) -> Option<Rc<dyn Any>> {
        match self.vm.arg(self.frame_args(), n)? {
            RawValue::Userdata(id) => self.vm.ud_payload(id).map(|p| Rc::clone(&p.value)),
            _ => None,
        }
    }

    #[inline(never)]
    fn to_userdata_tagged_any(&self, n: usize, tag: u8) -> Option<Rc<dyn Any>> {
        match self.vm.arg(self.frame_args(), n)? {
            RawValue::Userdata(id) if self.vm.heap.userdata(id).tag == tag => {
                self.vm.ud_payload(id).map(|p| Rc::clone(&p.value))
            }
            _ => None,
        }
    }

    /// Argument `n` as a `T` userdata, else `luaL_typeerror(n, type_name)`.
    /// The cell is the host's: borrowing it does not hold the VM, and a
    /// conflicting borrow is a `try_borrow` error, not a panic.
    #[inline]
    pub fn check_userdata<T: 'static>(
        &mut self,
        n: usize,
        type_name: &str,
    ) -> Result<Rc<RefCell<T>>, HostError> {
        if let Some(cell) = self
            .userdata_arg_any(n)
            .and_then(|value| value.downcast::<RefCell<T>>().ok())
        {
            return Ok(cell);
        }
        Err(self.type_error(n, type_name))
    }

    /// Argument `n` as a userdata with tag `tag` holding a `T` (C++
    /// `lua_touserdatatagged`), or `None`.
    #[inline]
    pub fn to_userdata_tagged<T: 'static>(&self, n: usize, tag: u8) -> Option<Rc<RefCell<T>>> {
        self.to_userdata_tagged_any(n, tag)?
            .downcast::<RefCell<T>>()
            .ok()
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

    #[inline]
    fn get_value_with<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: Lent<'_, Compat<L>>,
        key: Value,
    ) -> Result<Value, Error> {
        table_get_value_dyn(&mut vm.driver(loan), &self.0, key)
    }

    #[inline]
    fn get_with<L: LoanFamily, V: FromLua>(
        &self,
        vm: &mut Vm<L>,
        loan: Lent<'_, Compat<L>>,
        key: impl IntoLua,
    ) -> Result<V, Error> {
        let key = key.into_lua(vm)?;
        let v = self.get_value_with(vm, loan, key)?;
        V::from_lua(v, vm)
    }

    /// `t.name` (the old binding crate's patch `get_field`), avoiding a
    /// temporary rooted string handle for the field name.
    #[inline]
    pub fn get_field<V: FromLua>(
        &self,
        vm: &mut Vm<impl LoanFamily>,
        name: &str,
    ) -> Result<V, Error> {
        self.get_field_with(vm, None, name)
    }

    /// [`Table::get_field`] with `loan` lent to an `__index` it runs.
    #[inline]
    pub fn get_field_lent<V: FromLua, L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: &mut <L as LoanFamily>::Loan<'_>,
        name: &str,
    ) -> Result<V, Error> {
        self.get_field_with(vm, Some(L::shorten(loan)), name)
    }

    #[inline]
    fn get_field_value_with<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: Lent<'_, Compat<L>>,
        name: &str,
    ) -> Result<Value, Error> {
        table_get_field_value_dyn(&mut vm.driver(loan), &self.0, name)
    }

    #[inline]
    fn get_field_with<L: LoanFamily, V: FromLua>(
        &self,
        vm: &mut Vm<L>,
        loan: Lent<'_, Compat<L>>,
        name: &str,
    ) -> Result<V, Error> {
        let v = self.get_field_value_with(vm, loan, name)?;
        V::from_lua(v, vm)
    }

    #[inline]
    pub(crate) fn set_field_value<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        name: &str,
        value: Value,
    ) -> Result<(), Error> {
        table_set_field_value_dyn(&mut vm.driver(None), &self.0, name, value)
    }

    /// `t.name = value` with metamethods, avoiding a temporary rooted string
    /// handle for the field name.
    #[inline]
    pub fn set_field<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        name: &str,
        value: impl IntoLua,
    ) -> Result<(), Error> {
        let value = value.into_lua(vm)?;
        self.set_field_value(vm, name, value)
    }

    /// Looks up `self[name]` (honoring `__index`); if it is a function, calls
    /// `f(self, ...extra_args)` for its first return value (`Nil` when none),
    /// returning `Ok(None)` if `self[name]` is not a function.
    ///
    /// Executes lookup, call, and first-result extraction in one protected VM
    /// entry without temporary `Vec` allocations or a rooted function handle.
    #[inline]
    pub fn call_method_one<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        name: &str,
        extra_args: &[Value],
    ) -> Result<Option<Value>, Error> {
        table_call_method_one_dyn(&mut vm.driver(None), &self.0, name, extra_args)
    }

    /// [`Table::call_method_one`] with `loan` lent to the function call.
    #[inline]
    pub fn call_method_one_lent<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: &mut <L as LoanFamily>::Loan<'_>,
        name: &str,
        extra_args: &[Value],
    ) -> Result<Option<Value>, Error> {
        table_call_method_one_dyn(&mut vm.driver(Some(L::shorten(loan))), &self.0, name, extra_args)
    }

    #[inline]
    fn set_value<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        key: Value,
        value: Value,
    ) -> Result<(), Error> {
        table_set_value_dyn(&mut vm.driver(None), &self.0, key, value)
    }

    /// `t[key] = value` with metamethods (C++ `lua_settable`).
    #[inline]
    pub fn set<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        key: impl IntoLua,
        value: impl IntoLua,
    ) -> Result<(), Error> {
        let key = key.into_lua(vm)?;
        let value = value.into_lua(vm)?;
        self.set_value(vm, key, value)
    }

    #[inline]
    fn raw_get_value<L: LoanFamily>(&self, vm: &mut Vm<L>, key: Value) -> Result<Value, Error> {
        vm.host
            .state
            .table_raw_get_value(&mut vm.core, &self.0, key)
    }

    /// `rawget(t, key)`.
    #[inline]
    pub fn raw_get<L: LoanFamily, V: FromLua>(
        &self,
        vm: &mut Vm<L>,
        key: impl IntoLua,
    ) -> Result<V, Error> {
        let key = key.into_lua(vm)?;
        let v = self.raw_get_value(vm, key)?;
        V::from_lua(v, vm)
    }

    #[inline]
    fn raw_set_value<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        key: Value,
        value: Value,
    ) -> Result<(), Error> {
        table_raw_set_value_dyn(&mut vm.driver(None), &self.0, key, value)
    }

    /// `rawset(t, key, value)`; a read-only table refuses.
    #[inline]
    pub fn raw_set<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        key: impl IntoLua,
        value: impl IntoLua,
    ) -> Result<(), Error> {
        let key = key.into_lua(vm)?;
        let value = value.into_lua(vm)?;
        self.raw_set_value(vm, key, value)
    }

    /// The border (`#t` without `__len`, C++ `lua_objlen`).
    #[inline]
    pub fn raw_len<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<usize, Error> {
        CompatCore::table_raw_len(&vm.core, &self.0)
    }

    /// `#t` with `__len`.
    #[inline]
    pub fn len<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<f64, Error> {
        table_len_dyn(&mut vm.driver(None), &self.0)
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

    #[inline]
    fn pairs_values<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<Vec<(Value, Value)>, Error> {
        vm.host.state.table_pairs_values(&mut vm.core, &self.0)
    }

    /// Every entry, in `next` order (raw).
    pub fn pairs<K: FromLua, V: FromLua>(
        &self,
        vm: &mut Vm<impl LoanFamily>,
    ) -> Result<Vec<(K, V)>, Error> {
        let rooted = self.pairs_values(vm)?;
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
            let Some(v) = vm
                .host
                .state
                .table_raw_get_int_non_nil(&mut vm.core, t, i)?
            else {
                break;
            };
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

    #[inline]
    pub fn metatable<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<Option<Table>, Error> {
        vm.host.state.table_metatable(&mut vm.core, &self.0)
    }

    /// C++ `lua_setmetatable` (no `__metatable` check, as the C API).
    #[inline]
    pub fn set_metatable<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        mt: Option<&Table>,
    ) -> Result<(), Error> {
        CompatCore::table_set_metatable(&mut vm.core, &self.0, mt)
    }

    /// C++ `lua_setreadonly`.
    #[inline]
    pub fn set_readonly<L: LoanFamily>(&self, vm: &mut Vm<L>, readonly: bool) -> Result<(), Error> {
        CompatCore::table_set_readonly(&mut vm.core, &self.0, readonly)
    }

    #[inline]
    pub fn is_readonly<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<bool, Error> {
        CompatCore::table_is_readonly(&vm.core, &self.0)
    }

    /// C++ `lua_setsafeenv`.
    #[inline]
    pub fn set_safeenv<L: LoanFamily>(&self, vm: &mut Vm<L>, safe: bool) -> Result<(), Error> {
        CompatCore::table_set_safeenv(&mut vm.core, &self.0, safe)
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

    #[inline]
    fn call_multi_with<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: Lent<'_, Compat<L>>,
        args: MultiValue,
    ) -> Result<MultiValue, Error> {
        fn_call_multi_dyn(&mut vm.driver(loan), &self.0, args)
    }

    #[inline]
    fn call_with<A: IntoLuaMulti, R: FromLuaMulti, L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: Lent<'_, Compat<L>>,
        args: A,
    ) -> Result<R, Error> {
        let args = args.into_lua_multi(vm)?;
        let results = self.call_multi_with(vm, loan, args)?;
        R::from_lua_multi(results, vm)
    }

    /// Calls the function with `args` and returns only its first return value
    /// (`Nil` when none), without allocating temporary `Vec`s.
    #[inline]
    pub fn call_one<L: LoanFamily>(&self, vm: &mut Vm<L>, args: &[Value]) -> Result<Value, Error> {
        fn_call_one_dyn(&mut vm.driver(None), &self.0, args)
    }

    /// [`Function::call_one`] with `loan` lent to the call.
    #[inline]
    pub fn call_one_lent<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        loan: &mut <L as LoanFamily>::Loan<'_>,
        args: &[Value],
    ) -> Result<Value, Error> {
        fn_call_one_dyn(&mut vm.driver(Some(L::shorten(loan))), &self.0, args)
    }

    /// A Lua function's environment (`getfenv`); `None` for a native.
    #[inline]
    pub fn environment<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<Option<Table>, Error> {
        vm.host.state.fn_environment(&mut vm.core, &self.0)
    }

    /// Sets a Lua function's environment (`setfenv`); false for a native.
    #[inline]
    pub fn set_environment<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        env: &Table,
    ) -> Result<bool, Error> {
        CompatCore::fn_set_environment(&mut vm.core, &self.0, env)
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
        Ok(f(CompatCore::str_bytes(&vm.core, &self.0)?))
    }

    #[inline]
    pub fn as_bytes<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<Vec<u8>, Error> {
        CompatCore::str_to_vec(&vm.core, &self.0)
    }

    /// The bytes as UTF-8, or a conversion error.
    #[inline]
    pub fn to_str<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<String, Error> {
        CompatCore::str_to_utf8(&vm.core, &self.0)
    }

    #[inline]
    pub fn to_string_lossy<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<String, Error> {
        CompatCore::str_to_lossy(&vm.core, &self.0)
    }

    pub fn to_pointer<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<u64, Error> {
        vm.to_pointer(&Value::String(self.clone()))
    }
}

impl Buffer {
    #[inline]
    pub fn len<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<usize, Error> {
        CompatCore::buf_len(&vm.core, &self.0)
    }

    #[inline]
    pub fn is_empty<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<bool, Error> {
        Ok(self.len(vm)? == 0)
    }

    #[inline]
    pub fn to_vec<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<Vec<u8>, Error> {
        CompatCore::buf_to_vec(&vm.core, &self.0)
    }

    /// `len` bytes from `offset`; out of range is an error.
    #[inline]
    pub fn read_bytes<L: LoanFamily>(
        &self,
        vm: &Vm<L>,
        offset: usize,
        len: usize,
    ) -> Result<Vec<u8>, Error> {
        CompatCore::buf_read_bytes(&vm.core, &self.0, offset, len)
    }

    /// Copies `data` in at `offset`; out of range is an error.
    #[inline]
    pub fn write_bytes<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        offset: usize,
        data: &[u8],
    ) -> Result<(), Error> {
        CompatCore::buf_write_bytes(&mut vm.core, &self.0, offset, data)
    }

    /// Copies `dst.len()` bytes starting at `offset` into `dst` without allocating.
    #[inline]
    pub fn copy_range<L: LoanFamily>(
        &self,
        vm: &Vm<L>,
        offset: usize,
        dst: &mut [u8],
    ) -> Result<(), Error> {
        CompatCore::buf_copy_range(&vm.core, &self.0, offset, dst)
    }

    /// Borrows the bytes in place without copying: `f` cannot reach the VM.
    #[inline]
    pub fn with_bytes<L: LoanFamily, R>(
        &self,
        vm: &Vm<L>,
        f: impl FnOnce(&[u8]) -> R,
    ) -> Result<R, Error> {
        let id = CompatCore::buf_id(&vm.core, &self.0)?;
        Ok(f(vm.heap.buffer(id)))
    }

    /// The bytes in place (seam item 10): `f` cannot reach the VM.
    #[inline]
    pub fn with_bytes_mut<L: LoanFamily, R>(
        &self,
        vm: &mut Vm<L>,
        f: impl FnOnce(&mut [u8]) -> R,
    ) -> Result<R, Error> {
        let id = CompatCore::buf_id(&vm.core, &self.0)?;
        Ok(f(vm.heap.buffer_mut(id)))
    }

    pub fn to_pointer<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<u64, Error> {
        vm.to_pointer(&Value::Buffer(self.clone()))
    }
}

impl AnyUserData {
    /// Whether it holds a `T`.
    #[inline]
    pub fn is<T: 'static>(&self, vm: &Vm<impl LoanFamily>) -> Result<bool, Error> {
        Ok(vm.host.state.ud_payload_type_id(&vm.core, &self.0)? == Some(TypeId::of::<T>()))
    }

    /// The host value's cell. Borrowing it does not hold the VM.
    #[inline]
    pub fn cell<T: 'static>(&self, vm: &Vm<impl LoanFamily>) -> Result<Rc<RefCell<T>>, Error> {
        match vm.host.state.ud_payload_with_type(&vm.core, &self.0)? {
            Some((value, from)) => value.downcast::<RefCell<T>>().map_err(|_| {
                CompatCore::userdata_conversion_error(Some(from), std::any::type_name::<T>())
            }),
            None => Err(CompatCore::userdata_conversion_error(
                None,
                std::any::type_name::<T>(),
            )),
        }
    }

    /// The host value's cell with its type erased: an `Rc<RefCell<T>>`
    /// as `Rc<dyn Any>`, for a host that keeps the cell beside its own
    /// handle and downcasts it later. Borrowing it does not hold the VM.
    #[inline]
    pub fn payload<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<Rc<dyn Any>, Error> {
        vm.host.state.ud_payload_any(&vm.core, &self.0)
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

    #[inline]
    pub fn tag<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<u8, Error> {
        CompatCore::ud_tag(&vm.core, &self.0)
    }

    /// Its metatable, the shared per-type or per-tag one (seam item 3).
    #[inline]
    pub fn metatable<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<Option<Table>, Error> {
        vm.host.state.ud_metatable(&mut vm.core, &self.0)
    }

    #[inline]
    pub fn set_metatable<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        mt: Option<&Table>,
    ) -> Result<(), Error> {
        CompatCore::ud_set_metatable(&mut vm.core, &self.0, mt)
    }

    pub fn to_pointer<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<u64, Error> {
        vm.to_pointer(&Value::UserData(self.clone()))
    }
}

impl Thread {
    #[inline]
    fn resume_multi<L: LoanFamily>(
        &self,
        vm: &mut Vm<L>,
        args: MultiValue,
    ) -> Result<MultiValue, Error> {
        thread_resume_multi_dyn(&mut vm.driver(None), &self.0, args)
    }

    /// Resumes the thread with `args` (C++ `lua_resume` from the running
    /// thread, as `coroutine.resume` does) and returns what it yielded or
    /// returned. A thread that fails, or cannot be resumed, is an error
    /// with the thread's error status.
    #[inline]
    pub fn resume<A: IntoLuaMulti, R: FromLuaMulti>(
        &self,
        vm: &mut Vm<impl LoanFamily>,
        args: A,
    ) -> Result<R, Error> {
        let args = args.into_lua_multi(vm)?;
        let results = self.resume_multi(vm, args)?;
        R::from_lua_multi(results, vm)
    }

    /// Its status as the running thread sees it.
    #[inline]
    pub fn status<L: LoanFamily>(&self, vm: &Vm<L>) -> Result<ThreadState, Error> {
        CompatCore::thread_status(&vm.core, &self.0)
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
    #[inline]
    pub fn stack_value<L: LoanFamily>(&self, vm: &mut Vm<L>, index: i32) -> Result<Value, Error> {
        thread_stack_value_dyn(&mut vm.driver(None), &self.0, index)
    }

    /// C++ `lua_resetthread` on a thread that is not running.
    #[inline]
    pub fn reset<L: LoanFamily>(&self, vm: &mut Vm<L>) -> Result<(), Error> {
        CompatCore::thread_reset(&mut vm.core, &self.0)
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

// ---- non-generic CompatDriver / Core implementations -----------------------

impl Core {
    #[inline(never)]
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
}

fn frame_slot(base: usize, top: usize, i: isize) -> Option<usize> {
    let slot = if i > 0 {
        base.checked_add(i.unsigned_abs())?.checked_sub(1)?
    } else if i < 0 {
        top.checked_sub(i.unsigned_abs())?
    } else {
        return None;
    };
    (slot >= base && slot < top).then_some(slot)
}

fn frame_slot_or_error(base: usize, top: usize, i: isize) -> Result<usize, HostError> {
    frame_slot(base, top, i)
        .ok_or_else(|| HostError::raw(format!("stack index {i} is not in the frame")))
}

fn call_slot_core(core: &Core, base: usize, nargs: usize) -> Result<usize, HostError> {
    core.exec
        .top
        .checked_sub(nargs.saturating_add(1))
        .filter(|&f| f >= base)
        .ok_or_else(|| HostError::raw("not enough values on the stack for the call"))
}

#[inline(never)]
fn call_raw_dyn(
    drv: &mut dyn CompatDriver,
    f: RawValue,
    args: &[RawValue],
) -> Result<MultiValue, Error> {
    let top = drv.core().exec.top;
    let at = drv.core().scratch();
    let called = compat_protect(drv, |drv| {
        let core = drv.core_mut();
        core.ensure_stack(
            at.saturating_add(1)
                .saturating_add(args.len())
                .saturating_add(MIN_STACK),
        )?;
        core.set(at, f);
        for (i, &v) in args.iter().enumerate() {
            core.set(at.saturating_add(1).saturating_add(i), v);
        }
        core.exec.top = at.saturating_add(1).saturating_add(args.len());
        call_value_dyn(drv, at, args.len(), MULTRET)
    });
    let out = called.and_then(|()| {
        let (core, compat) = drv.split_core_compat();
        let end = core.exec.top;
        let mut values = Vec::with_capacity(end.saturating_sub(at));
        for slot in at..end {
            let v = core.get(slot);
            values.push(compat.wrap(core, v)?);
        }
        Ok(MultiValue(values))
    });
    drv.core_mut().exec.top = top;
    compat_settle(drv);
    out
}

#[inline(never)]
fn create_table_with_capacity_dyn(
    drv: &mut dyn CompatDriver,
    narray: usize,
    nhash: usize,
) -> Result<Table, Error> {
    let raw = compat_protect(drv, |drv| {
        drv.core_mut().new_table(narray, nhash).map(RawValue::Table)
    })?;
    let (core, compat) = drv.split_core_compat();
    let out = compat.new_handle(core, raw).map(Table);
    compat_settle(drv);
    out
}

#[inline(never)]
fn create_string_bytes_dyn(drv: &mut dyn CompatDriver, bytes: &[u8]) -> Result<LuaString, Error> {
    let raw = compat_protect(drv, |drv| {
        let core = drv.core_mut();
        if bytes.len() > core.heap.string_limit {
            return Err(core.heap.memory_error());
        }
        core.heap.intern(bytes).map(RawValue::String)
    })?;
    let (core, compat) = drv.split_core_compat();
    let out = compat.new_handle(core, raw).map(LuaString);
    compat_settle(drv);
    out
}

#[inline(never)]
fn create_buffer_dyn(drv: &mut dyn CompatDriver, len: usize) -> Result<Buffer, Error> {
    let raw = compat_protect(drv, |drv| {
        drv.core_mut().new_buffer(len).map(RawValue::Buffer)
    })?;
    let (core, compat) = drv.split_core_compat();
    let out = compat.new_handle(core, raw).map(Buffer);
    compat_settle(drv);
    out
}

#[inline(never)]
fn load_in_dyn(
    drv: &mut dyn CompatDriver,
    chunk_name: &[u8],
    bytecode: &[u8],
    env: TableId,
) -> Result<Function, Error> {
    drv.core().check_entry()?;
    let (core, compat) = drv.split_core_compat();
    let loaded = crate::bytecode::load::load(core, chunk_name, bytecode, env);
    let out = loaded.and_then(|f| compat.new_handle(core, RawValue::Function(f)).map(Function));
    compat_settle(drv);
    out
}

#[inline(never)]
fn create_thread_dyn(drv: &mut dyn CompatDriver, f: &Function) -> Result<Thread, Error> {
    let f = CompatCore::handle_value(drv.core(), &f.0)?;
    let raw = compat_protect(drv, |drv| {
        drv.core_mut().new_coroutine(f).map(RawValue::Thread)
    })?;
    let (core, compat) = drv.split_core_compat();
    let out = compat.new_handle(core, raw).map(Thread);
    compat_settle(drv);
    out
}

#[inline(never)]
fn create_thread_with_env_dyn(
    drv: &mut dyn CompatDriver,
    f: &Function,
    env: &Table,
) -> Result<Thread, Error> {
    let env = CompatCore::table_id(drv.core(), &env.0)?;
    let thread = create_thread_dyn(drv, f)?;
    if let RawValue::Thread(id) = CompatCore::handle_value(drv.core(), &thread.0)? {
        drv.core_mut().heap.thread_mut(id).exec.globals = env;
    }
    Ok(thread)
}

#[inline(never)]
fn new_userdata_handle_dyn(
    drv: &mut dyn CompatDriver,
    payload: Payload,
    size: usize,
    tag: u8,
    meta: Option<TableId>,
) -> Result<AnyUserData, Error> {
    let raw = compat_protect(drv, |drv| {
        compat_new_userdata(drv, payload, size, tag, meta).map(RawValue::Userdata)
    })?;
    let (core, compat) = drv.split_core_compat();
    compat.mark_tag_used(tag);
    let out = compat.new_handle(core, raw).map(AnyUserData);
    compat_settle(drv);
    out
}

#[inline(never)]
fn create_userdata_payload_dyn(
    drv: &mut dyn CompatDriver,
    payload: Payload,
    size: usize,
) -> Result<AnyUserData, Error> {
    let meta = drv.compat_core().type_meta(payload.type_id);
    new_userdata_handle_dyn(drv, payload, size, 0, meta)
}

#[inline(never)]
fn create_userdata_tagged_erased_dyn(
    drv: &mut dyn CompatDriver,
    value: ErasedUserData,
    tag: u8,
) -> Result<AnyUserData, Error> {
    let meta = drv
        .compat_core()
        .resolve_tagged_meta(drv.core(), tag, value.payload.type_id)?;
    new_userdata_handle_dyn(drv, value.payload, value.size, tag, meta)
}

#[inline(never)]
fn userdata_dispatchers_dyn(
    drv: &mut dyn CompatDriver,
    getters: &Table,
    setters: &Table,
    methods: &Table,
) -> Result<(Function, Function), Error> {
    let ups = [
        RawValue::Table(CompatCore::table_id(drv.core(), &getters.0)?),
        RawValue::Table(CompatCore::table_id(drv.core(), &methods.0)?),
    ];
    let index = compat_protect(drv, |drv| {
        drv.core_mut()
            .new_builtin("__index", crate::native::resumable(dispatch_index), &ups)
    })?;
    let index = {
        let (core, compat) = drv.split_core_compat();
        compat.new_handle(core, index).map(Function)?
    };
    let ups = [RawValue::Table(CompatCore::table_id(drv.core(), &setters.0)?)];
    let newindex = compat_protect(drv, |drv| {
        drv.core_mut().new_builtin(
            "__newindex",
            crate::native::resumable(dispatch_newindex),
            &ups,
        )
    })?;
    let newindex = {
        let (core, compat) = drv.split_core_compat();
        compat.new_handle(core, newindex).map(Function)?
    };
    compat_settle(drv);
    Ok((index, newindex))
}

#[inline(never)]
fn set_named_registry_raw_dyn(
    drv: &mut dyn CompatDriver,
    name: &str,
    value: Value,
) -> Result<(), Error> {
    let v = CompatCore::lower(drv.core(), &value)?;
    let registry = drv.core().registry;
    let out = compat_protect(drv, |drv| drv.core_mut().raw_set_str(registry, name, v));
    compat_settle(drv);
    out
}

#[inline(never)]
fn named_registry_raw_dyn(drv: &mut dyn CompatDriver, name: &str) -> Result<Value, Error> {
    let registry = drv.core().registry;
    compat_protect_value(drv, |drv| {
        let core = drv.core_mut();
        let key = core.heap.intern(name.as_bytes())?;
        Ok(core.heap.table(registry).get_str(key))
    })
}

#[inline(never)]
fn coerce_string_dyn(
    drv: &mut dyn CompatDriver,
    value: &Value,
) -> Result<Option<LuaString>, Error> {
    if let Value::String(s) = value {
        return Ok(Some(s.clone()));
    }
    let raw = CompatCore::lower(drv.core(), value)?;
    let out = compat_protect_value(drv, |drv| {
        Ok(drv
            .core_mut()
            .coerce_to_str(raw)?
            .map_or(RawValue::Nil, RawValue::String))
    })?;
    Ok(match out {
        Value::String(s) => Some(s),
        _ => None,
    })
}

#[inline(never)]
fn tostring_dyn(drv: &mut dyn CompatDriver, value: &Value) -> Result<LuaString, Error> {
    let raw = CompatCore::lower(drv.core(), value)?;
    let v = compat_protect_value(drv, |drv| {
        tostring_value_dyn(drv, raw).map(RawValue::String)
    })?;
    match v {
        Value::String(s) => Ok(s),
        other => Err(CompatCore::conversion_error(drv.core(), &other, "string")),
    }
}

#[inline(never)]
fn ctx_set_top(core: &mut Core, base: usize, n: usize) -> Result<(), HostError> {
    let new = base.saturating_add(n);
    if new > core.exec.top {
        if let Err(t) = core.ensure_stack(new.saturating_add(MIN_STACK)) {
            return Err(core.host_err(t));
        }
        let top = core.exec.top;
        core.fill_nil(top, new);
    }
    core.exec.top = new;
    Ok(())
}

#[inline(never)]
fn ctx_push_table_fields_dyn(
    drv: &mut dyn CompatDriver,
    fields: &[(&LuaString, Value)],
    metatable: Option<&Table>,
) -> Result<(), HostError> {
    let mt = match metatable {
        Some(m) => Some(CompatCore::table_id(drv.core(), &m.0).map_err(HostError::from)?),
        None => None,
    };
    {
        let core = drv.core();
        for &(key, ref val) in fields {
            let _ = CompatCore::handle_value(core, &key.0).map_err(HostError::from)?;
            let _ = CompatCore::lower(core, val).map_err(HostError::from)?;
        }
    }
    let tid = compat_protect(drv, |drv| {
        let core = drv.core_mut();
        let tid = core.new_table(0, fields.len())?;
        for &(key, ref val) in fields {
            let k = CompatCore::handle_value(core, &key.0)
                .map_err(|e| core.runtime_error(e.to_string()))?;
            let v = CompatCore::lower(core, val).map_err(|e| core.runtime_error(e.to_string()))?;
            core.raw_set(tid, k, v)?;
        }
        if let Some(mt) = mt {
            core.heap.table_mut(tid).meta = Some(mt);
        }
        Ok(tid)
    })
    .map_err(HostError::from)?;
    let core = drv.core_mut();
    core.push(RawValue::Table(tid))
        .map_err(|t| core.host_err(t))
}

#[inline(never)]
fn ctx_push_table_array_f64_dyn(
    drv: &mut dyn CompatDriver,
    values: &[f64],
    metatable: Option<&Table>,
) -> Result<(), HostError> {
    let mt = match metatable {
        Some(m) => Some(CompatCore::table_id(drv.core(), &m.0).map_err(HostError::from)?),
        None => None,
    };
    let tid = compat_protect(drv, |drv| {
        let core = drv.core_mut();
        let tid = core.new_table(values.len(), 0)?;
        for (idx, &val) in values.iter().enumerate() {
            core.raw_set(
                tid,
                RawValue::Number(idx.saturating_add(1) as f64),
                RawValue::Number(val),
            )?;
        }
        if let Some(mt) = mt {
            core.heap.table_mut(tid).meta = Some(mt);
        }
        Ok(tid)
    })
    .map_err(HostError::from)?;
    let core = drv.core_mut();
    core.push(RawValue::Table(tid))
        .map_err(|t| core.host_err(t))
}

#[inline(never)]
fn ctx_map_slot_conversion_error(
    core: &mut Core,
    base: usize,
    i: isize,
    err: Error,
) -> HostError {
    match err {
        Error::Conversion { to, .. } => {
            let top = core.exec.top;
            let n = frame_slot(base, top, i).map_or(i.unsigned_abs(), |s| {
                s.saturating_sub(base).saturating_add(1)
            });
            let args = Args {
                base,
                nargs: top.saturating_sub(base),
            };
            let t = core.arg_type_error(args, n, to);
            core.host_err(t)
        }
        other => other.into(),
    }
}

#[inline(never)]
fn ctx_collect_args_from(
    core: &mut Core,
    compat: &mut CompatCore,
    args: Args,
    first: usize,
) -> Result<MultiValue, HostError> {
    let mut values = Vec::new();
    for n in first..=args.nargs {
        let v = core.arg_or_nil(args, n);
        values.push(compat.wrap(core, v).map_err(HostError::from)?);
    }
    Ok(MultiValue(values))
}

#[inline(never)]
fn ctx_map_arg_conversion_error(
    core: &mut Core,
    args: Args,
    first: usize,
    err: Error,
) -> HostError {
    match err {
        Error::Conversion { to, position, .. } => {
            let n = position
                .unwrap_or(1)
                .saturating_add(first)
                .saturating_sub(1);
            let t = core.arg_type_error(args, n, to);
            core.host_err(t)
        }
        other => other.into(),
    }
}

#[inline(never)]
fn ctx_push_value(core: &mut Core, value: Value) -> Result<(), HostError> {
    let raw = CompatCore::lower(core, &value).map_err(HostError::from)?;
    core.push(raw).map_err(|t| core.host_err(t))
}

#[inline(never)]
fn ctx_push_userdata_tagged_erased_dyn(
    drv: &mut dyn CompatDriver,
    value: ErasedUserData,
    tag: u8,
) -> Result<(), HostError> {
    let meta = drv
        .compat_core()
        .resolve_tagged_meta(drv.core(), tag, value.payload.type_id)
        .map_err(HostError::from)?;
    let raw = compat_protect(drv, |drv| {
        compat_new_userdata(drv, value.payload, value.size, tag, meta).map(RawValue::Userdata)
    })
    .map_err(HostError::from)?;
    drv.compat_core_mut().mark_tag_used(tag);
    let core = drv.core_mut();
    core.push(raw).map_err(|t| core.host_err(t))
}

#[inline(never)]
fn ctx_push_multi(core: &mut Core, values: MultiValue) -> Result<usize, HostError> {
    let n = values.len();
    if n > MIN_STACK
        && let Err(t) = {
            let want = core.exec.top.saturating_add(n);
            core.ensure_stack(want)
        }
    {
        return Err(core.host_err(t));
    }
    for v in values.0 {
        ctx_push_value(core, v)?;
    }
    Ok(n)
}

#[inline(never)]
fn ctx_replace(core: &mut Core, base: usize, i: isize) -> Result<(), HostError> {
    let top_cur = core.exec.top;
    let slot = frame_slot_or_error(base, top_cur, i)?;
    let top = frame_slot_or_error(base, top_cur, -1)?;
    let v = core.get(top);
    core.set(slot, v);
    core.exec.top = top;
    Ok(())
}

#[inline(never)]
fn ctx_insert(core: &mut Core, base: usize, i: isize) -> Result<(), HostError> {
    let top_cur = core.exec.top;
    let slot = frame_slot_or_error(base, top_cur, i)?;
    let top = frame_slot_or_error(base, top_cur, -1)?;
    let v = core.get(top);
    core.copy_slots(slot, slot.saturating_add(1), top.saturating_sub(slot));
    core.set(slot, v);
    Ok(())
}

#[inline(never)]
fn ctx_remove(core: &mut Core, base: usize, i: isize) -> Result<(), HostError> {
    let top = core.exec.top;
    let slot = frame_slot_or_error(base, top, i)?;
    core.copy_slots(
        slot.saturating_add(1),
        slot,
        top.saturating_sub(slot).saturating_sub(1),
    );
    core.exec.top = top.saturating_sub(1);
    Ok(())
}

#[inline(never)]
fn ctx_call_yieldable(
    core: &mut Core,
    base: usize,
    cont_fn: Option<crate::native::HostFnId>,
    data: u32,
    nargs: usize,
    nresults: i32,
) -> Result<usize, HostError> {
    let func = call_slot_core(core, base, nargs)?;
    let mode = if cont_fn.is_some() {
        CallMode::CountedYieldable
    } else {
        CallMode::Counted
    };
    let cont = Cont::Host(HostCont {
        k: cont_fn,
        data,
        catch: None,
        results_from: u32::try_from(func).unwrap_or(u32::MAX),
    });
    core.request.set_by_host(Request::Call {
        func,
        nargs,
        nresults: nresults.max(MULTRET),
        mode,
        cont,
    });
    Ok(0)
}

#[inline(never)]
fn ctx_pcall_yieldable(
    core: &mut Core,
    base: usize,
    cont_fn: Option<crate::native::HostFnId>,
    data: u32,
    nargs: usize,
    nresults: i32,
) -> Result<usize, HostError> {
    let func = call_slot_core(core, base, nargs)?;
    let saved = core.saved_calls();
    let mode = if core.yieldable() {
        CallMode::Checked
    } else {
        CallMode::CountedYieldable
    };
    let func_u32 = u32::try_from(func).unwrap_or(u32::MAX);
    let cont = Cont::Host(HostCont {
        k: cont_fn,
        data,
        catch: Some(Catch {
            callee: func_u32,
            handler: None,
            saved,
        }),
        results_from: func_u32,
    });
    core.request.set_by_host(Request::Call {
        func,
        nargs,
        nresults: nresults.max(MULTRET),
        mode,
        cont,
    });
    Ok(0)
}

#[inline(never)]
fn ctx_yield_values(
    core: &mut Core,
    base: usize,
    cont_fn: Option<crate::native::HostFnId>,
    data: u32,
    n: usize,
) -> Result<usize, HostError> {
    if !core.yieldable() {
        let t = core.runtime_error("attempt to yield across metamethod/C-call boundary");
        return Err(core.host_err(t));
    }
    if n > core.exec.top.saturating_sub(base) {
        return Err(HostError::raw("not enough values on the stack to yield"));
    }
    let cont = cont_fn.map(|k| {
        Cont::Host(HostCont {
            k: Some(k),
            data,
            catch: None,
            results_from: 0,
        })
    });
    core.request.set_by_host(Request::Yield { n, cont });
    Ok(0)
}

#[inline(never)]
fn table_get_value_dyn(
    drv: &mut dyn CompatDriver,
    h: &Handle,
    key: Value,
) -> Result<Value, Error> {
    let t = CompatCore::table_id(drv.core(), h)?;
    let k = CompatCore::lower(drv.core(), &key)?;
    compat_protect_value(drv, |drv| {
        let step = drv.core_mut().get_table_step(RawValue::Table(t), k)?;
        meta_now_dyn(drv, step)
    })
}

#[inline(never)]
fn table_get_field_value_dyn(
    drv: &mut dyn CompatDriver,
    h: &Handle,
    name: &str,
) -> Result<Value, Error> {
    let t = CompatCore::table_id(drv.core(), h)?;
    compat_protect_value(drv, |drv| {
        let step = {
            let core = drv.core_mut();
            let k = RawValue::String(core.heap.intern(name.as_bytes())?);
            core.get_table_step(RawValue::Table(t), k)?
        };
        meta_now_dyn(drv, step)
    })
}

#[inline(never)]
fn table_set_field_value_dyn(
    drv: &mut dyn CompatDriver,
    h: &Handle,
    name: &str,
    value: Value,
) -> Result<(), Error> {
    let t = CompatCore::table_id(drv.core(), h)?;
    let v = CompatCore::lower(drv.core(), &value)?;
    let out = compat_protect(drv, |drv| {
        let step = {
            let core = drv.core_mut();
            let k = RawValue::String(core.heap.intern(name.as_bytes())?);
            core.set_table_step(RawValue::Table(t), k, v)?
        };
        meta_now_dyn(drv, step).map(drop)
    });
    compat_settle(drv);
    out
}

#[inline(never)]
fn table_call_method_one_dyn(
    drv: &mut dyn CompatDriver,
    h: &Handle,
    name: &str,
    extra_args: &[Value],
) -> Result<Option<Value>, Error> {
    let t = CompatCore::table_id(drv.core(), h)?;
    for arg in extra_args {
        let _ = CompatCore::lower(drv.core(), arg)?;
    }
    let top = drv.core().exec.top;
    let outcome = compat_protect(drv, |drv| {
        let step = {
            let core = drv.core_mut();
            let k = RawValue::String(core.heap.intern(name.as_bytes())?);
            core.get_table_step(RawValue::Table(t), k)?
        };
        let f = meta_now_dyn(drv, step)?;
        if !matches!(f, RawValue::Function(_)) {
            return Ok(None);
        }
        let (at, nargs) = {
            let core = drv.core_mut();
            let at = core.scratch();
            let nargs = 1usize.saturating_add(extra_args.len());
            core.ensure_stack(
                at.saturating_add(1)
                    .saturating_add(nargs)
                    .saturating_add(MIN_STACK),
            )?;
            core.set(at, f);
            core.set(at.saturating_add(1), RawValue::Table(t));
            for (i, arg) in extra_args.iter().enumerate() {
                let raw = CompatCore::lower(core, arg)
                    .map_err(|e| core.runtime_error(e.to_string()))?;
                core.set(at.saturating_add(2).saturating_add(i), raw);
            }
            core.exec.top = at.saturating_add(1).saturating_add(nargs);
            (at, nargs)
        };
        call_value_dyn(drv, at, nargs, 1)?;
        Ok(Some(drv.core().get(at)))
    });
    let out = outcome.and_then(|res| match res {
        Some(raw) => {
            let (core, compat) = drv.split_core_compat();
            compat.wrap(core, raw).map(Some)
        }
        None => Ok(None),
    });
    drv.core_mut().exec.top = top;
    compat_settle(drv);
    out
}

#[inline(never)]
fn table_set_value_dyn(
    drv: &mut dyn CompatDriver,
    h: &Handle,
    key: Value,
    value: Value,
) -> Result<(), Error> {
    let t = CompatCore::table_id(drv.core(), h)?;
    let k = CompatCore::lower(drv.core(), &key)?;
    let v = CompatCore::lower(drv.core(), &value)?;
    let out = compat_protect(drv, |drv| {
        let step = drv.core_mut().set_table_step(RawValue::Table(t), k, v)?;
        meta_now_dyn(drv, step).map(drop)
    });
    compat_settle(drv);
    out
}

#[inline(never)]
fn table_raw_set_value_dyn(
    drv: &mut dyn CompatDriver,
    h: &Handle,
    key: Value,
    value: Value,
) -> Result<(), Error> {
    let t = CompatCore::table_id(drv.core(), h)?;
    let k = CompatCore::lower(drv.core(), &key)?;
    let v = CompatCore::lower(drv.core(), &value)?;
    let out = compat_protect(drv, |drv| {
        let core = drv.core_mut();
        if core.heap.table(t).readonly {
            return Err(core.runtime_error("attempt to modify a readonly table"));
        }
        core.raw_set(t, k, v)
    });
    compat_settle(drv);
    out
}

#[inline(never)]
fn table_len_dyn(drv: &mut dyn CompatDriver, h: &Handle) -> Result<f64, Error> {
    let t = CompatCore::table_id(drv.core(), h)?;
    let v = compat_protect_value(drv, |drv| {
        let step = drv.core_mut().length_step(RawValue::Table(t))?;
        meta_now_dyn(drv, step)
    })?;
    match v {
        Value::Number(n) => Ok(n),
        Value::Integer(i) => Ok(i as f64),
        other => Err(CompatCore::conversion_error(drv.core(), &other, "number")),
    }
}

#[inline(never)]
fn fn_call_multi_dyn(
    drv: &mut dyn CompatDriver,
    h: &Handle,
    args: MultiValue,
) -> Result<MultiValue, Error> {
    let f = CompatCore::handle_value(drv.core(), h)?;
    let mut raw = Vec::with_capacity(args.len());
    for a in &args.0 {
        raw.push(CompatCore::lower(drv.core(), a)?);
    }
    call_raw_dyn(drv, f, &raw)
}

#[inline(never)]
fn fn_call_one_dyn(
    drv: &mut dyn CompatDriver,
    h: &Handle,
    args: &[Value],
) -> Result<Value, Error> {
    let f = CompatCore::handle_value(drv.core(), h)?;
    for arg in args {
        let _ = CompatCore::lower(drv.core(), arg)?;
    }
    let top = drv.core().exec.top;
    let at = drv.core().scratch();
    let raw = compat_protect(drv, |drv| {
        {
            let core = drv.core_mut();
            core.ensure_stack(
                at.saturating_add(1)
                    .saturating_add(args.len())
                    .saturating_add(MIN_STACK),
            )?;
            core.set(at, f);
            for (i, arg) in args.iter().enumerate() {
                let raw = CompatCore::lower(core, arg)
                    .map_err(|e| core.runtime_error(e.to_string()))?;
                core.set(at.saturating_add(1).saturating_add(i), raw);
            }
            core.exec.top = at.saturating_add(1).saturating_add(args.len());
        }
        call_value_dyn(drv, at, args.len(), 1)?;
        Ok(drv.core().get(at))
    });
    let out = raw.and_then(|raw| {
        let (core, compat) = drv.split_core_compat();
        compat.wrap(core, raw)
    });
    drv.core_mut().exec.top = top;
    compat_settle(drv);
    out
}

#[inline(never)]
fn thread_resume_multi_dyn(
    drv: &mut dyn CompatDriver,
    h: &Handle,
    args: MultiValue,
) -> Result<MultiValue, Error> {
    let co = CompatCore::thread_id(drv.core(), h)?;
    let mut raw = Vec::with_capacity(args.len().saturating_add(1));
    raw.push(RawValue::Thread(co));
    for a in &args.0 {
        raw.push(CompatCore::lower(drv.core(), a)?);
    }
    let resume = compat_protect(drv, |drv| drv.core_mut().resume_function())?;
    let mut results = call_raw_dyn(drv, resume, &raw)?.0.into_iter();
    let ok = matches!(results.next(), Some(Value::Boolean(true)));
    if ok {
        return Ok(MultiValue(results.collect()));
    }
    let error = results.next().unwrap_or_default();
    let (core, compat) = drv.split_core_compat();
    let kind = match core.heap.thread(co).status {
        ThreadStatus::Failed(kind) => kind,
        _ => ErrorKind::Runtime,
    };
    let message = match &error {
        Value::String(s) => {
            compat.error_object = None;
            CompatCore::str_to_vec(core, &s.0)?
        }
        Value::Number(n) => {
            compat.error_object = None;
            crate::num::num2str(*n).into_bytes()
        }
        other => {
            let message = format!("(error object is a {} value)", other.type_name()).into_bytes();
            compat.error_object = Some(error);
            message
        }
    };
    Err(Error::Lua { kind, message })
}

#[inline(never)]
fn thread_stack_value_dyn(
    drv: &mut dyn CompatDriver,
    h: &Handle,
    index: i32,
) -> Result<Value, Error> {
    let co = CompatCore::thread_id(drv.core(), h)?;
    let raw = {
        let core = drv.core();
        if co == core.current {
            return Err(Error::Host(
                "stack_value: the running thread's stack is not readable".to_owned(),
            ));
        }
        let thread = core.heap.thread(co);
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
        slot.and_then(|i| values.get(i).copied())
            .unwrap_or(RawValue::Nil)
    };
    let out = {
        let (core, compat) = drv.split_core_compat();
        compat.wrap(core, raw)
    };
    compat_settle(drv);
    out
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

    #[test]
    fn native_host_fn_registration_and_erased_userdata() -> TestResult {
        fn add_one(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
            let x = ctx.check_number(1)?;
            ctx.push(x + 1.0)?;
            Ok(1)
        }
        fn push_erased(ctx: &mut HostCtx<'_>) -> Result<usize, HostError> {
            let tag = ctx.check_unsigned(1)? as u8;
            ctx.push_userdata_tagged_erased(ErasedUserData::new(99u64), tag)?;
            Ok(1)
        }

        let mut vm = Vm::new()?;
        let tbl = vm.create_table()?;
        vm.register_fns(&tbl, &[("add_one", add_one)])?;
        vm.register_named_fns(&tbl, &[("make_ud", "Test.make_ud", push_erased)])?;

        let add_fn: Function = tbl.raw_get(&mut vm, "add_one")?;
        let out: f64 = add_fn.call(&mut vm, 41.0)?;
        check(out == 42.0, "register_fns invokes NativeHostFn")?;

        let err = add_fn.call::<_, f64>(&mut vm, "not_a_number");
        check(
            matches!(err, Err(Error::Lua { ref message, .. }) if String::from_utf8_lossy(message).contains("'add_one'")),
            "register_fns preserves debug name in type error",
        )?;

        let make_fn: Function = tbl.raw_get(&mut vm, "make_ud")?;
        let err_named = make_fn.call::<_, AnyUserData>(&mut vm, "bad");
        check(
            matches!(err_named, Err(Error::Lua { ref message, .. }) if String::from_utf8_lossy(message).contains("'Test.make_ud'")),
            "register_named_fns preserves custom debug name in type error",
        )?;

        let tag: u8 = 79;
        let tag_mt = vm.create_table()?;
        vm.set_tag_metatable(tag, Some(&tag_mt))?;
        let ud_from_fn: AnyUserData = make_fn.call(&mut vm, f64::from(tag))?;
        check(
            ud_from_fn.tag(&vm)? == tag && ud_from_fn.get_copy::<u64>(&vm)? == 99u64,
            "push_userdata_tagged_erased preserves tag and payload",
        )?;
        let ud_direct = vm.create_userdata_tagged_erased(ErasedUserData::new(123u64), tag)?;
        check(
            ud_direct.tag(&vm)? == tag && ud_direct.get_copy::<u64>(&vm)? == 123u64,
            "create_userdata_tagged_erased preserves tag and payload",
        )?;

        // Verify `Table::sequence_values` converts incrementally (stops on
        // first conversion failure without rooting trailing elements).
        let seq = vm.create_table()?;
        let s1 = vm.create_string(b"bad")?;
        let s2 = vm.create_string(b"trailing")?;
        seq.raw_set(&mut vm, 1i64, s1)?;
        seq.raw_set(&mut vm, 2i64, s2)?;
        check(
            seq.sequence_values::<f64>(&mut vm).is_err(),
            "sequence_values fails on non-number element",
        )?;

        drop((seq, ud_from_fn, ud_direct, add_fn, make_fn, tbl, tag_mt));
        vm.collect();
        check(
            vm.accounting_drift() == 0,
            "zero accounting drift after native fn + erased userdata",
        )
    }
}
