//! [`Lua`]: the VM owner, the lend slot, host callbacks and the VM-wide
//! services (registry, app data, interrupt, memory limit, loading).

use std::any::TypeId;
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::rc::{Rc, Weak};

use super::conversion::{FromLua, FromLuaMulti, IntoLua, IntoLuaMulti};
use super::error::{Error, Result};
use super::handles::{Buffer, Function, LuaString, Table, Thread};
use super::loan::Loan;
use super::multi::MultiValue;
use super::userdata::AnyUserData;
use super::value::{self, Value};
use super::vm;

/// First userdata tag allocated dynamically by [`Lua::reserve_userdata_tag`].
///
/// Userdata tags in `1..vm::UTAG_LIMIT` are partitioned into three disjoint ranges:
/// - `1..FIRST_RESERVED_HOST_USERDATA_TAG` (`1..=31`): manual host-extension tags.
/// - `FIRST_RESERVED_HOST_USERDATA_TAG..FIRST_BUILTIN_USERDATA_TAG` (`32..=63`):
///   dynamically reserved host-extension tags ([`Lua::reserve_userdata_tag`]),
///   which also skips any tag in that range already claimed on the VM.
/// - `FIRST_BUILTIN_USERDATA_TAG..vm::UTAG_LIMIT` (`64..128`): built-in
///   `nux-scripting` bindings.
pub const FIRST_RESERVED_HOST_USERDATA_TAG: u8 = 32;

/// First userdata tag claimed by `nux-scripting`'s built-in bindings.
///
/// Tags `1..FIRST_BUILTIN_USERDATA_TAG` (`1..=63`) are reserved for external
/// Rust host extensions and will never be overwritten by built-in bindings
/// (`FIRST_BUILTIN_USERDATA_TAG..vm::UTAG_LIMIT`). Hosts that pick manual tag
/// numbers should use `1..FIRST_RESERVED_HOST_USERDATA_TAG` (`1..=31`); hosts
/// that allocate tags dynamically should call [`Lua::reserve_userdata_tag`].
pub const FIRST_BUILTIN_USERDATA_TAG: u8 = 64;

const _: () = {
    assert!(FIRST_RESERVED_HOST_USERDATA_TAG > 1);
    assert!(FIRST_RESERVED_HOST_USERDATA_TAG < FIRST_BUILTIN_USERDATA_TAG);
    assert!(FIRST_BUILTIN_USERDATA_TAG < vm::UTAG_LIMIT);
};

/// The VM and what the facade keeps beside it.
pub(crate) struct Shared {
    /// The VM, when no handle operation has it out. During a host callback
    /// it is here (lent from the callback's frame), see [`lend`].
    /// `vm::Vm` is a thin handle over boxed `Core` and host state, so it moves
    /// between this slot, callback frames, and `spare_one` without an outer
    /// `Box` or `RefCell` borrow.
    slot: Cell<Option<vm::Vm>>,
    /// Fast single-slot cache for the depth-1 spare VM swapped into callback
    /// frames by [`lend`]; deeper nesting overflows into `spares`.
    spare_one: Cell<Option<vm::Vm>>,
    /// Overflow spare VMs for nested callback lending (depth >= 2).
    spares: RefCell<Vec<vm::Vm>>,
    /// The message `Thread::resume_module` puts on a module thread's top before
    /// its error hook runs, keyed by the thread's identity (the old binding
    /// crate pushes it onto the thread; the safe VM's thread stack is not the
    /// host's to push on).
    pub(crate) module_error_tops: RefCell<Vec<(usize, Value)>>,
    /// The facade's single shared per-VM app-data store. Reached directly by
    /// `Lua::*app_data*` (including from interrupt callbacks while the VM is
    /// out of `slot`) and by direct `HostCtx` callbacks via `facade_app_data`.
    app_data: RefCell<Vec<(TypeId, Box<dyn std::any::Any>)>>,
    /// Next host-extension userdata tag considered by [`Lua::reserve_userdata_tag`],
    /// scanning upward across `FIRST_RESERVED_HOST_USERDATA_TAG..FIRST_BUILTIN_USERDATA_TAG`.
    next_host_userdata_tag: Cell<u8>,
    /// Set when the last owning [`Lua`] is dropped and the VM with it.
    closed: Cell<bool>,
}

impl Shared {
    #[inline(never)]
    fn take_vm(&self) -> Result<Taken<'_>> {
        let Some(vm) = self.slot.take() else {
            return Err(Error::RuntimeError(if self.closed.get() {
                "the Lua VM was dropped".to_owned()
            } else {
                "the Lua VM is in use by another operation".to_owned()
            }));
        };
        Ok(Taken {
            shared: self,
            vm: Some(vm),
        })
    }

    /// Runs `f` on the VM. The VM is out of the slot while `f` runs, so a
    /// host callback `f` reaches can lend it back (see [`lend`]).
    #[inline]
    pub(crate) fn with_vm<R>(&self, f: impl FnOnce(&mut vm::Vm) -> Result<R>) -> Result<R> {
        let mut taken = self.take_vm()?;
        match f(taken.vm_mut()?) {
            Ok(value) => Ok(value),
            Err(error) => Err(taken.recover_error(error)),
        }
    }

    #[inline(never)]
    fn try_set_app_data_any(
        &self,
        type_id: TypeId,
        data: Box<dyn std::any::Any>,
    ) -> Result<Option<Box<dyn std::any::Any>>> {
        if self.closed.get() {
            return Err(Error::RuntimeError("the Lua VM was dropped".to_owned()));
        }
        let old = {
            let mut entries = self
                .app_data
                .try_borrow_mut()
                .map_err(|_| Error::runtime("cannot mutably borrow app data container"))?;
            if let Some((_, existing)) = entries.iter_mut().find(|(id, _)| *id == type_id) {
                Some(std::mem::replace(existing, data))
            } else {
                entries.push((type_id, data));
                None
            }
        };
        Ok(old)
    }

    #[inline(never)]
    fn try_app_data_ref_any(&self, type_id: TypeId) -> Result<Option<Ref<'_, dyn std::any::Any>>> {
        if self.closed.get() {
            return Err(Error::RuntimeError("the Lua VM was dropped".to_owned()));
        }
        let entries = self
            .app_data
            .try_borrow()
            .map_err(|_| Error::runtime("app data is currently mutably borrowed"))?;
        Ok(Ref::filter_map(entries, |m| {
            m.iter()
                .find(|(id, _)| *id == type_id)
                .map(|(_, v)| Box::as_ref(v))
        })
        .ok())
    }

    #[inline(never)]
    fn try_app_data_mut_any(
        &self,
        type_id: TypeId,
    ) -> Result<Option<RefMut<'_, dyn std::any::Any>>> {
        if self.closed.get() {
            return Err(Error::RuntimeError("the Lua VM was dropped".to_owned()));
        }
        let entries = self
            .app_data
            .try_borrow_mut()
            .map_err(|_| Error::runtime("cannot mutably borrow app data container"))?;
        Ok(RefMut::filter_map(entries, |m| {
            m.iter_mut()
                .find(|(id, _)| *id == type_id)
                .map(|(_, v)| Box::as_mut(v))
        })
        .ok())
    }

    #[inline(never)]
    fn remove_app_data_any(&self, type_id: TypeId) -> Option<Box<dyn std::any::Any>> {
        if self.closed.get() {
            return None;
        }
        let mut entries = self.app_data.try_borrow_mut().ok()?;
        let idx = entries.iter().position(|(id, _)| *id == type_id)?;
        Some(entries.swap_remove(idx).1)
    }

    /// Drops the VM and what the facade keeps for it (the last owning
    /// [`Lua`] is gone). Handles that outlive it report the VM dropped.
    fn close(&self) {
        self.closed.set(true);
        let vm = self.slot.take();
        let spare_one = self.spare_one.take();
        let spares = self
            .spares
            .try_borrow_mut()
            .map(|mut s| std::mem::take(&mut *s));
        let tops = self
            .module_error_tops
            .try_borrow_mut()
            .map(|mut t| std::mem::take(&mut *t));
        let app_data = self
            .app_data
            .try_borrow_mut()
            .map(|mut a| std::mem::take(&mut *a));
        // Drop everything outside the borrows in case a payload's `Drop`
        // reaches the facade again, keeping `vm` dropped before `app_data` to
        // match the original teardown ordering.
        drop((vm, spare_one, spares, tops, app_data));
    }

    fn spare(&self) -> Result<vm::Vm> {
        if let Some(spare) = self.spare_one.take() {
            return Ok(spare);
        }
        let reused = self.spares.try_borrow_mut().ok().and_then(|mut s| s.pop());
        match reused {
            Some(spare) => Ok(spare),
            None => vm::Vm::lending(vm::Limits::default()).map_err(Error::from_vm),
        }
    }

    fn return_spare(&self, spare: vm::Vm) {
        if self.closed.get() {
            return;
        }
        if let Some(existing) = self.spare_one.replace(Some(spare)) {
            let _ = self.spares.try_borrow_mut().map(|mut s| s.push(existing));
        }
    }
}

/// The VM a [`Shared::with_vm`] took out of the slot. Dropping it puts the
/// VM back, on unwinding too, or drops it if the owner went meanwhile.
struct Taken<'a> {
    shared: &'a Shared,
    vm: Option<vm::Vm>,
}

impl Taken<'_> {
    #[inline(never)]
    fn vm_mut(&mut self) -> Result<&mut vm::Vm> {
        self.vm
            .as_mut()
            .ok_or_else(|| Error::RuntimeError("the Lua VM was not taken".to_owned()))
    }

    #[inline(never)]
    fn recover_error(&mut self, error: Error) -> Error {
        match self.vm.as_mut() {
            Some(vm) => error.recover_error_object(vm),
            None => error,
        }
    }
}

impl Drop for Taken<'_> {
    #[inline(never)]
    fn drop(&mut self) {
        let Some(vm) = self.vm.take() else {
            return;
        };
        if self.shared.closed.get() {
            return;
        }
        self.shared.slot.set(Some(vm));
    }
}

/// Restores the lent VM to the callback frame and returns the spare to the
/// pool on both normal completion and stack unwinding.
struct LendGuard<'a> {
    shared: &'a Shared,
    vm: &'a mut vm::Vm,
    restored: bool,
}

impl LendGuard<'_> {
    #[inline(never)]
    fn finish(mut self) -> Result<()> {
        self.restored = true;
        match self.shared.slot.take() {
            Some(mut real) => {
                std::mem::swap(self.vm, &mut real);
                self.shared.return_spare(real);
                Ok(())
            }
            None => Err(Error::RuntimeError(
                "the Lua VM was not returned by a host callback".to_owned(),
            )),
        }
    }
}

impl Drop for LendGuard<'_> {
    #[inline(never)]
    fn drop(&mut self) {
        if self.restored {
            return;
        }
        if let Some(mut real) = self.shared.slot.take() {
            std::mem::swap(self.vm, &mut real);
            self.shared.return_spare(real);
        }
    }
}

#[inline(never)]
fn lend_enter<'a>(shared: &'a Shared, vm: &'a mut vm::Vm) -> Result<LendGuard<'a>> {
    if let Some(existing) = shared.slot.take() {
        shared.slot.set(Some(existing));
        return Err(Error::RuntimeError(
            "the Lua VM is in use by another operation".to_owned(),
        ));
    }
    let mut parked = shared.spare()?;
    std::mem::swap(vm, &mut parked);
    shared.slot.set(Some(parked));
    Ok(LendGuard {
        shared,
        vm,
        restored: false,
    })
}

#[cfg(panic = "unwind")]
#[cold]
#[inline(never)]
fn host_callback_did_not_run() -> vm::HostError {
    vm::HostError::raw("host callback did not run")
}

/// Runs `f` with the VM that `vm` (a host callback's `&mut HostCtx`) points
/// at parked in the slot, so every handle operation `f` makes reaches it.
/// The callback frame keeps a spare VM in its place until `f` returns or
/// unwinds.
#[inline]
pub(crate) fn lend<R>(shared: &Shared, vm: &mut vm::Vm, f: impl FnOnce() -> R) -> Result<R> {
    let guard = lend_enter(shared, vm)?;
    let out = f();
    guard.finish()?;
    Ok(out)
}

/// A host callback in the old binding crate's shape, plus the loan its call
/// carries ([`Loan`]; most callbacks ignore it).
pub(crate) type BoxedCallback = Box<dyn Fn(&Lua, Loan<'_>, MultiValue) -> Result<MultiValue>>;

/// The state handle. Cloning shares the VM.
///
/// A `Lua` from [`Lua::new`] (and its clones) owns the VM: the VM is dropped
/// with the last of them. The `Lua` a host callback or interrupt receives is
/// borrowed (the old binding crate's trampoline builds a non-owning `LuaInner`
/// the same way): it and the handles made through it reach the VM but do not
/// keep it alive, so a userdata whose payload holds such a handle does not keep
/// its own VM alive.
#[derive(Clone)]
pub struct Lua(pub(crate) Rc<Shared>, Option<Rc<Owner>>);

/// Weak back-reference stored in `vm.app_data()` so direct `HostCtx` callbacks
/// can lend the VM back to the facade when invoking host sinks that inspect
/// `Lua` state.
struct FacadeHandle(Weak<Shared>);

#[cfg(panic = "unwind")]
fn catch_panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "host callback panicked".to_owned()
    }
}

#[cfg(panic = "unwind")]
#[inline(never)]
fn run_in_script_boundary_dyn(
    f: &mut dyn FnMut() -> std::result::Result<(), vm::HostError>,
) -> std::result::Result<(), vm::HostError> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(payload) => Err(vm::HostError::raw(format!(
            "rust panic: {}",
            catch_panic_message(payload)
        ))),
    }
}

/// Runs `f` inside the same panic-to-`HostError` boundary used by the facade
/// callback trampoline so a host panic never unwinds past the interpreter's
/// frame restoration in unwind builds.
#[cfg(panic = "unwind")]
#[inline]
pub(crate) fn run_in_script_boundary<R>(
    f: impl FnOnce() -> std::result::Result<R, vm::HostError>,
) -> std::result::Result<R, vm::HostError> {
    let mut f = Some(f);
    let mut out = None;
    run_in_script_boundary_dyn(&mut || {
        if let Some(f) = f.take() {
            out = Some(f()?);
        }
        Ok(())
    })?;
    out.ok_or_else(host_callback_did_not_run)
}

#[cfg(not(panic = "unwind"))]
#[inline(always)]
pub(crate) fn run_in_script_boundary<R>(
    f: impl FnOnce() -> std::result::Result<R, vm::HostError>,
) -> std::result::Result<R, vm::HostError> {
    f()
}

#[cfg(panic = "unwind")]
fn run_in_lua_boundary<R>(f: impl FnOnce() -> Result<R>) -> Result<R> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(payload) => Err(Error::RuntimeError(format!(
            "rust panic: {}",
            catch_panic_message(payload)
        ))),
    }
}

#[cfg(not(panic = "unwind"))]
fn run_in_lua_boundary<R>(f: impl FnOnce() -> Result<R>) -> Result<R> {
    f()
}

enum FacadeAppDataLookup {
    Closed,
    Shared(Rc<Shared>),
    Detached,
}

#[inline(never)]
fn lookup_facade_shared(vm: &vm::Vm) -> FacadeAppDataLookup {
    match vm.app_data::<FacadeHandle>().and_then(|h| h.0.upgrade()) {
        Some(shared) if shared.closed.get() => FacadeAppDataLookup::Closed,
        Some(shared) => FacadeAppDataLookup::Shared(shared),
        None => FacadeAppDataLookup::Detached,
    }
}

/// Reads `T` from the owning `Lua` facade's shared `app_data` store without
/// borrowing the VM slot, falling back to `vm.app_data::<T>()` when absent
/// from the facade store, when the facade store is currently mutably borrowed
/// by a host caller, or on a bare `vm::Vm` with no attached facade.
pub(crate) fn facade_app_data<T: 'static + Clone>(vm: &vm::Vm) -> Option<T> {
    match lookup_facade_shared(vm) {
        FacadeAppDataLookup::Closed => return None,
        FacadeAppDataLookup::Shared(shared) => {
            if let Ok(Some(entry)) = shared.try_app_data_ref_any(TypeId::of::<T>())
                && let Some(typed) = entry.downcast_ref::<T>()
            {
                return Some(typed.clone());
            }
        }
        FacadeAppDataLookup::Detached => {}
    }
    vm.app_data::<T>().map(|rc| (*rc).clone())
}

#[cfg(panic = "unwind")]
#[inline(never)]
fn with_lent_vm_result_dyn(
    vm: &mut vm::Vm,
    f: &mut dyn FnMut() -> std::result::Result<(), vm::HostError>,
) -> std::result::Result<(), vm::HostError> {
    let shared = vm.app_data::<FacadeHandle>().and_then(|h| h.0.upgrade());
    run_in_script_boundary_dyn(&mut || {
        let mut ran = false;
        let mut result = Ok(());
        if let Some(shared) = shared.as_ref() {
            match lend(shared, vm, || {
                ran = true;
                result = f();
            }) {
                Ok(()) => return result,
                Err(err) => {
                    if ran {
                        return Err(err.into_host());
                    }
                }
            }
        }
        if ran {
            Err(host_callback_did_not_run())
        } else {
            f()
        }
    })
}

#[cfg(not(panic = "unwind"))]
struct LendVmGuard<'a> {
    parked: Option<(Rc<Shared>, &'a mut vm::Vm)>,
}

#[cfg(not(panic = "unwind"))]
impl LendVmGuard<'_> {
    #[inline(never)]
    fn finish(mut self) -> std::result::Result<(), vm::HostError> {
        let Some((shared, vm)) = self.parked.take() else {
            return Ok(());
        };
        match shared.slot.take() {
            Some(mut real) => {
                std::mem::swap(vm, &mut real);
                shared.return_spare(real);
                Ok(())
            }
            None => Err(Error::RuntimeError(
                "the Lua VM was not returned by a host callback".to_owned(),
            )
            .into_host()),
        }
    }
}

#[cfg(not(panic = "unwind"))]
impl Drop for LendVmGuard<'_> {
    #[inline(never)]
    fn drop(&mut self) {
        if let Some((shared, vm)) = self.parked.take()
            && let Some(mut real) = shared.slot.take()
        {
            std::mem::swap(vm, &mut real);
            shared.return_spare(real);
        }
    }
}

#[cfg(not(panic = "unwind"))]
#[inline(never)]
fn lend_vm_enter(vm: &mut vm::Vm) -> LendVmGuard<'_> {
    let Some(shared) = vm.app_data::<FacadeHandle>().and_then(|h| h.0.upgrade()) else {
        return LendVmGuard { parked: None };
    };
    if let Some(existing) = shared.slot.take() {
        shared.slot.set(Some(existing));
        return LendVmGuard { parked: None };
    }
    let Ok(mut parked) = shared.spare() else {
        return LendVmGuard { parked: None };
    };
    std::mem::swap(vm, &mut parked);
    shared.slot.set(Some(parked));
    LendVmGuard {
        parked: Some((shared, vm)),
    }
}

/// Temporarily parks `vm` in its owning `Lua` facade slot while `f` runs, so
/// host callbacks invoked from direct `HostCtx` bindings (such as warning
/// sinks or render factories) can inspect the `Lua` state without hitting
/// "the Lua VM is in use", while keeping Rust panics inside the script error
/// boundary in unwind builds.
#[cfg(panic = "unwind")]
#[inline]
pub(crate) fn with_lent_vm_result<R>(
    vm: &mut vm::Vm,
    f: impl FnOnce() -> std::result::Result<R, vm::HostError>,
) -> std::result::Result<R, vm::HostError> {
    let mut f = Some(f);
    let mut out = None;
    with_lent_vm_result_dyn(vm, &mut || {
        if let Some(f) = f.take() {
            out = Some(f()?);
        }
        Ok(())
    })?;
    out.ok_or_else(host_callback_did_not_run)
}

#[cfg(not(panic = "unwind"))]
#[inline]
pub(crate) fn with_lent_vm_result<R>(
    vm: &mut vm::Vm,
    f: impl FnOnce() -> std::result::Result<R, vm::HostError>,
) -> std::result::Result<R, vm::HostError> {
    let guard = lend_vm_enter(vm);
    let result = f();
    guard.finish()?;
    result
}

#[inline]
pub(crate) fn with_lent_vm(
    vm: &mut vm::Vm,
    f: impl FnOnce(),
) -> std::result::Result<(), vm::HostError> {
    with_lent_vm_result(vm, || {
        f();
        Ok(())
    })
}

#[cfg(panic = "unwind")]
#[inline(never)]
fn with_lent_lua_result_dyn(
    vm: &mut vm::Vm,
    f: &mut dyn FnMut(&Lua) -> Result<()>,
) -> std::result::Result<(), vm::HostError> {
    let Some(shared) = vm.app_data::<FacadeHandle>().and_then(|h| h.0.upgrade()) else {
        return Err(vm::HostError::raw("Lua facade is unavailable"));
    };
    let lua = Lua::borrowed(Rc::clone(&shared));
    run_in_script_boundary_dyn(&mut || {
        let mut result = Ok(());
        match lend(&shared, vm, || {
            result = f(&lua);
        }) {
            Ok(()) => result.map_err(|err| err.raise(vm)),
            Err(err) => Err(err.into_host()),
        }
    })
}

#[cfg(not(panic = "unwind"))]
struct LendLuaGuard<'a> {
    lua: Lua,
    vm: &'a mut vm::Vm,
    restored: bool,
}

#[cfg(not(panic = "unwind"))]
impl LendLuaGuard<'_> {
    #[inline(never)]
    fn restore_vm(&mut self) -> Result<()> {
        self.restored = true;
        match self.lua.0.slot.take() {
            Some(mut real) => {
                std::mem::swap(self.vm, &mut real);
                self.lua.0.return_spare(real);
                Ok(())
            }
            None => Err(Error::RuntimeError(
                "the Lua VM was not returned by a host callback".to_owned(),
            )),
        }
    }

    #[inline(never)]
    fn finish_ok(mut self) -> std::result::Result<(), vm::HostError> {
        self.restore_vm().map_err(Error::into_host)
    }

    #[inline(never)]
    fn finish_err(mut self, err: Error) -> vm::HostError {
        match self.restore_vm() {
            Ok(()) => err.raise(self.vm),
            Err(restore_err) => restore_err.into_host(),
        }
    }
}

#[cfg(not(panic = "unwind"))]
impl Drop for LendLuaGuard<'_> {
    #[inline(never)]
    fn drop(&mut self) {
        if self.restored {
            return;
        }
        if let Some(mut real) = self.lua.0.slot.take() {
            std::mem::swap(self.vm, &mut real);
            self.lua.0.return_spare(real);
        }
    }
}

#[cfg(not(panic = "unwind"))]
#[inline(never)]
fn lend_lua_enter(vm: &mut vm::Vm) -> std::result::Result<LendLuaGuard<'_>, vm::HostError> {
    let Some(shared) = vm.app_data::<FacadeHandle>().and_then(|h| h.0.upgrade()) else {
        return Err(vm::HostError::raw("Lua facade is unavailable"));
    };
    if let Some(existing) = shared.slot.take() {
        shared.slot.set(Some(existing));
        return Err(Error::RuntimeError("the Lua VM is in use by another operation".to_owned()).into_host());
    }
    let mut parked = shared.spare().map_err(Error::into_host)?;
    std::mem::swap(vm, &mut parked);
    shared.slot.set(Some(parked));
    Ok(LendLuaGuard {
        lua: Lua::borrowed(shared),
        vm,
        restored: false,
    })
}

/// Temporarily parks `vm` in its owning `Lua` facade slot and passes a
/// non-owning `&Lua` to `f` inside the script panic boundary, so direct
/// `HostCtx` callbacks can delegate to existing `&Lua`-based helpers cleanly.
#[cfg(panic = "unwind")]
#[inline]
pub(crate) fn with_lent_lua_result<R>(
    vm: &mut vm::Vm,
    f: impl FnOnce(&Lua) -> Result<R>,
) -> std::result::Result<R, vm::HostError> {
    let mut f = Some(f);
    let mut out = None;
    with_lent_lua_result_dyn(vm, &mut |lua| {
        if let Some(f) = f.take() {
            out = Some(f(lua)?);
        }
        Ok(())
    })?;
    out.ok_or_else(host_callback_did_not_run)
}

#[cfg(not(panic = "unwind"))]
#[inline]
pub(crate) fn with_lent_lua_result<R>(
    vm: &mut vm::Vm,
    f: impl FnOnce(&Lua) -> Result<R>,
) -> std::result::Result<R, vm::HostError> {
    let guard = lend_lua_enter(vm)?;
    match f(&guard.lua) {
        Ok(val) => {
            guard.finish_ok()?;
            Ok(val)
        }
        Err(err) => Err(guard.finish_err(err)),
    }
}

/// Ownership of the VM: dropping the last one closes the [`Shared`].
pub(crate) struct Owner(Weak<Shared>);

impl Drop for Owner {
    fn drop(&mut self) {
        if let Some(shared) = self.0.upgrade() {
            shared.close();
        }
    }
}

/// A weak handle to a [`Lua`].
#[derive(Clone)]
pub struct WeakLua(Weak<Shared>, Option<Weak<Owner>>);

impl WeakLua {
    pub fn try_upgrade(&self) -> Option<Lua> {
        let shared = self.0.upgrade().filter(|shared| !shared.closed.get())?;
        let owner = match &self.1 {
            Some(owner) => Some(owner.upgrade()?),
            None => None,
        };
        Some(Lua(shared, owner))
    }

    /// The VM, which must still exist; a dropped VM yields a fresh,
    /// unrelated one (the old binding crate panics here).
    pub fn upgrade(&self) -> Lua {
        self.try_upgrade().unwrap_or_default()
    }
}

impl Default for Lua {
    fn default() -> Self {
        Lua::new()
    }
}

impl std::fmt::Debug for Lua {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Lua({:p})", Rc::as_ptr(&self.0))
    }
}

/// What an interrupt asks for (the old binding crate's `VmState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmState {
    Continue,
    /// Accepted for source compatibility and treated as `Continue`: the
    /// product never yields from an interrupt (seam doc section 3.1).
    Yield,
}

/// Restores the interrupt that [`Lua::scoped_interrupt`] replaced.
pub struct InterruptGuard {
    lua: Lua,
    previous: Option<Box<vm::InterruptFn>>,
}

impl Drop for InterruptGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        let _ = self.lua.0.with_vm(|vm| {
            vm.replace_interrupt(previous);
            Ok(())
        });
    }
}

/// A registry reference (the old binding crate's `RegistryKey`).
#[derive(Debug)]
pub struct RegistryKey(pub(crate) vm::RegistryKey);

/// Shared borrow of VM app data.
pub type AppDataRef<'a, T> = Ref<'a, T>;
/// Exclusive borrow of VM app data.
pub type AppDataRefMut<'a, T> = RefMut<'a, T>;

/// What `inspect_stack` reports for a frame (the old binding crate's `Debug`).
#[derive(Clone, Debug)]
pub struct Debug {
    what: DebugWhat,
    source: Option<String>,
    short_src: Option<String>,
    current_line: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugWhat {
    Lua,
    Main,
    C,
    Unknown,
}

impl Debug {
    pub fn name(&self) -> Option<&str> {
        None
    }

    pub fn what(&self) -> DebugWhat {
        self.what
    }

    pub fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    pub fn short_src(&self) -> Option<&str> {
        self.short_src.as_deref()
    }

    pub fn current_line(&self) -> Option<i64> {
        self.current_line
    }

    pub fn line_defined(&self) -> Option<i64> {
        None
    }
}

/// The old binding crate's `LuauDirectFieldGet` switch. The safe VM always takes
/// the direct-field path (seam doc section 3.8), so this only records the
/// request; [`luau_direct_field_get`] reports `true`.
pub fn set_luau_direct_field_get(_value: bool) {}

/// Whether the direct-field path is on: always, on the safe VM.
pub fn luau_direct_field_get() -> bool {
    true
}

impl Lua {
    /// A VM with the standard libraries open. It sets no Luau flag: neither
    /// the VM nor the bytecode validator reads one; only compiling does
    /// ([`compile`], under its own flag profile).
    pub fn new() -> Lua {
        let limits = vm::Limits {
            hash_seed: nux_runtime::host_entropy_seed(),
            ..vm::Limits::default()
        };
        let vm = vm::Vm::lending(limits).ok();
        let shared = Rc::new(Shared {
            slot: Cell::new(vm),
            spare_one: Cell::new(None),
            spares: RefCell::new(Vec::new()),
            module_error_tops: RefCell::new(Vec::new()),
            app_data: RefCell::new(Vec::new()),
            next_host_userdata_tag: Cell::new(FIRST_RESERVED_HOST_USERDATA_TAG),
            closed: Cell::new(false),
        });
        let _ = shared.with_vm(|vm| {
            vm.set_app_data(FacadeHandle(Rc::downgrade(&shared)));
            Ok(())
        });
        let owner = Rc::new(Owner(Rc::downgrade(&shared)));
        Lua(shared, Some(owner))
    }

    /// The non-owning `Lua` a callback receives (see [`Lua`]).
    fn borrowed(shared: Rc<Shared>) -> Lua {
        Lua(shared, None)
    }

    /// Runs `f` on the VM (for the code that uses the safe VM's own API,
    /// such as tagged userdata).
    pub fn with_vm<R>(&self, f: impl FnOnce(&mut vm::Vm) -> Result<R>) -> Result<R> {
        self.0.with_vm(f)
    }

    /// Reserves a host-extension userdata tag in
    /// `FIRST_RESERVED_HOST_USERDATA_TAG..FIRST_BUILTIN_USERDATA_TAG` (`32..=63`),
    /// disjoint from both manually chosen low host tags (`1..=31`) and built-in
    /// `nux-scripting` userdata tags (`64..vm::UTAG_LIMIT`).
    ///
    /// Also inspects the VM and skips any tag in `32..=63` that already has a
    /// tag metatable or direct-field getters installed via `Lua::with_vm`.
    pub fn reserve_userdata_tag(&self) -> Result<u8> {
        if self.0.closed.get() {
            return Err(Error::RuntimeError("the Lua VM was dropped".to_owned()));
        }
        self.0.with_vm(|vm| {
            let mut next = self.0.next_host_userdata_tag.get();
            while next < FIRST_BUILTIN_USERDATA_TAG {
                let candidate = next;
                next = next.saturating_add(1);
                if !vm.is_tag_in_use(candidate) {
                    self.0.next_host_userdata_tag.set(next);
                    return Ok(candidate);
                }
            }
            self.0
                .next_host_userdata_tag
                .set(FIRST_BUILTIN_USERDATA_TAG);
            Err(Error::runtime(
                "no free host userdata tags remaining below FIRST_BUILTIN_USERDATA_TAG",
            ))
        })
    }

    pub fn weak(&self) -> WeakLua {
        WeakLua(Rc::downgrade(&self.0), self.1.as_ref().map(Rc::downgrade))
    }

    /// An opaque id of the running thread (the old binding crate's
    /// `state_identity`).
    pub fn state_identity(&self) -> usize {
        self.0
            .with_vm(|vm| Ok(usize::try_from(vm.state_identity()).unwrap_or(usize::MAX)))
            .unwrap_or(0)
    }

    // ---- creation --------------------------------------------------------

    /// The running thread's globals. A VM error yields a detached handle
    /// whose operations fail (the old binding crate's signature is infallible).
    pub fn globals(&self) -> Table {
        match self.0.with_vm(|vm| vm.globals().map_err(Error::from_vm)) {
            Ok(t) => Table::wrap(self, t),
            Err(e) => Table::failed(self, e),
        }
    }

    pub fn create_table(&self) -> Table {
        match self.create_table_result() {
            Ok(t) => t,
            Err(e) => Table::failed(self, e),
        }
    }

    pub fn create_table_result(&self) -> Result<Table> {
        self.0
            .with_vm(|vm| vm.create_table().map_err(Error::from_vm))
            .map(|t| Table::wrap(self, t))
    }

    #[inline(never)]
    fn create_string_bytes(&self, bytes: &[u8]) -> LuaString {
        match self
            .0
            .with_vm(|vm| vm.create_string(bytes).map_err(Error::from_vm))
        {
            Ok(h) => LuaString::wrap(self, h),
            Err(e) => LuaString::failed(self, e),
        }
    }

    pub fn create_string(&self, s: impl AsRef<[u8]>) -> LuaString {
        self.create_string_bytes(s.as_ref())
    }

    pub fn create_table_from<K, V, I>(&self, iter: I) -> Result<Table>
    where
        K: IntoLua,
        V: IntoLua,
        I: IntoIterator<Item = (K, V)>,
    {
        let table = self.create_table_result()?;
        for (k, v) in iter {
            table.raw_set(k, v)?;
        }
        Ok(table)
    }

    pub fn create_sequence_from<V, I>(&self, iter: I) -> Result<Table>
    where
        V: IntoLua,
        I: IntoIterator<Item = V>,
    {
        let table = self.create_table_result()?;
        let mut index: i64 = 1;
        for v in iter {
            table.raw_set(index, v)?;
            index = index.saturating_add(1);
        }
        Ok(table)
    }

    #[inline(never)]
    fn create_buffer_bytes(&self, data: &[u8]) -> Result<Buffer> {
        self.0
            .with_vm(|vm| vm.create_buffer_from(data).map_err(Error::from_vm))
            .map(|b| Buffer::wrap(self, b))
    }

    pub fn create_buffer(&self, data: impl AsRef<[u8]>) -> Result<Buffer> {
        self.create_buffer_bytes(data.as_ref())
    }

    pub fn create_buffer_with_capacity(&self, size: usize) -> Result<Buffer> {
        self.0
            .with_vm(|vm| vm.create_buffer(size).map_err(Error::from_vm))
            .map(|b| Buffer::wrap(self, b))
    }

    pub fn create_vector(&self, x: f32, y: f32, z: f32) -> value::Vector {
        value::Vector::new(x, y, z)
    }

    pub fn create_function<F, A, R>(&self, func: F) -> Result<Function>
    where
        F: Fn(&Lua, A) -> Result<R> + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let boxed: BoxedCallback = Box::new(move |lua, _loan, args| {
            let a = A::from_lua_multi(args, lua)?;
            let r = func(lua, a)?;
            r.into_lua_multi(lua)
        });
        self.create_callback_function("luaur-rt-callback", boxed)
    }

    /// [`Lua::create_function`] for a function that uses, or passes on,
    /// the loan its call carries ([`Loan`]).
    pub fn create_function_lent<F, A, R>(&self, func: F) -> Result<Function>
    where
        F: Fn(&Lua, Loan<'_>, A) -> Result<R> + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let boxed: BoxedCallback = Box::new(move |lua, loan, args| {
            let a = A::from_lua_multi(args, lua)?;
            let r = func(lua, loan, a)?;
            r.into_lua_multi(lua)
        });
        self.create_callback_function("luaur-rt-callback", boxed)
    }

    pub fn create_function_mut<F, A, R>(&self, func: F) -> Result<Function>
    where
        F: FnMut(&Lua, A) -> Result<R> + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let func = RefCell::new(func);
        self.create_function(move |lua, args| {
            let mut borrow = func
                .try_borrow_mut()
                .map_err(|_| Error::RecursiveMutCallback)?;
            (borrow)(lua, args)
        })
    }

    /// A host function named `name` (in argument errors) from a callback.
    #[inline(never)]
    pub(crate) fn create_callback_function(
        &self,
        name: &str,
        callback: BoxedCallback,
    ) -> Result<Function> {
        let weak = Rc::downgrade(&self.0);
        let callback = Rc::new(callback);
        self.0
            .with_vm(|vm| {
                vm.create_host_function(name, move |ctx| trampoline(&weak, &callback, ctx))
                    .map_err(Error::from_vm)
            })
            .map(|f| Function::wrap(self, f))
    }

    #[inline(never)]
    fn create_tagged_userdata_erased(
        &self,
        data: vm::ErasedUserData,
        tag: u8,
    ) -> Result<AnyUserData> {
        self.0.with_vm(|vm| {
            let raw = run_in_lua_boundary(|| {
                vm.create_userdata_tagged_erased(data, tag)
                    .map_err(Error::from_vm)
            })?;
            Ok(AnyUserData::wrap(self, vm, raw))
        })
    }

    #[inline]
    pub fn create_tagged_userdata<T: 'static>(&self, data: T, tag: u8) -> Result<AnyUserData> {
        self.create_tagged_userdata_erased(vm::ErasedUserData::new(data), tag)
    }

    pub fn create_thread(&self, func: Function) -> Result<Thread> {
        let raw = func.raw()?;
        self.0
            .with_vm(|vm| vm.create_thread(raw).map_err(Error::from_vm))
            .map(|t| Thread::wrap(self, t))
    }

    /// A thread whose globals are `func`'s environment, marked safe (the
    /// UNIV c5faa1fa patch's `create_module_thread`; thread data is vacuous,
    /// seam doc section 3.3).
    pub fn create_module_thread(&self, func: Function) -> Result<Thread> {
        let raw = func.raw()?;
        self.0
            .with_vm(|vm| {
                let env = raw.environment(vm).map_err(Error::from_vm)?;
                match env {
                    Some(env) => {
                        env.set_safeenv(vm, true).map_err(Error::from_vm)?;
                        vm.create_thread_with_env(raw, &env).map_err(Error::from_vm)
                    }
                    None => vm.create_thread(raw).map_err(Error::from_vm),
                }
            })
            .map(|t| Thread::wrap(self, t))
    }

    pub fn current_thread(&self) -> Thread {
        match self
            .0
            .with_vm(|vm| vm.current_thread().map_err(Error::from_vm))
        {
            Ok(t) => Thread::wrap(self, t),
            Err(e) => Thread::failed(self, e),
        }
    }

    // ---- loading ---------------------------------------------------------

    /// Loads bytecode with the old binding crate's chunk name, `"=" + name`.
    pub fn load_bytecode(&self, name: &str, bytecode: &[u8]) -> Result<Function> {
        let chunk_name = format!("={name}");
        self.load_bytecode_as(chunk_name.as_bytes(), bytecode)
    }

    /// Loads bytecode under a verbatim chunk name (seam item 1, rows R1 and
    /// R34). The safe VM validates the chunk (D7).
    pub fn load_bytecode_as(&self, chunk_name: &[u8], bytecode: &[u8]) -> Result<Function> {
        self.0
            .with_vm(|vm| vm.load(chunk_name, bytecode).map_err(Error::from_vm))
            .map(|f| Function::wrap(self, f))
    }

    /// Source compilation (the old binding crate's `compiler` feature): the
    /// vendored compiler with the product flag profile, then
    /// [`Self::load_bytecode`].
    #[cfg(feature = "compiler")]
    pub fn load(&self, source: impl AsRef<str>) -> Chunk {
        Chunk {
            lua: self.clone(),
            source: source.as_ref().as_bytes().to_vec(),
            name: "chunk".to_owned(),
            environment: None,
        }
    }

    #[cfg(feature = "compiler")]
    pub fn load_bytes(&self, source: impl AsRef<[u8]>) -> Chunk {
        Chunk {
            lua: self.clone(),
            source: source.as_ref().to_vec(),
            name: "chunk".to_owned(),
            environment: None,
        }
    }

    // ---- conversions -----------------------------------------------------

    pub fn pack(&self, value: impl IntoLua) -> Result<Value> {
        value.into_lua(self)
    }

    pub fn pack_multi(&self, values: impl IntoLuaMulti) -> Result<MultiValue> {
        values.into_lua_multi(self)
    }

    pub fn unpack_multi<T: FromLuaMulti>(&self, values: MultiValue) -> Result<T> {
        T::from_lua_multi(values, self)
    }

    pub fn unpack<T: FromLua>(&self, value: Value) -> Result<T> {
        T::from_lua(value, self)
    }

    pub fn coerce_number(&self, value: Value) -> Result<Option<f64>> {
        self.0.with_vm(|vm| {
            let raw = value::to_vm(vm, &value)?;
            vm.coerce_number(&raw).map_err(Error::from_vm)
        })
    }

    pub fn coerce_integer(&self, value: Value) -> Result<Option<i64>> {
        Ok(self.coerce_number(value)?.and_then(|n| {
            (n.fract() == 0.0 && n.is_finite() && n >= i64::MIN as f64 && n <= i64::MAX as f64)
                .then_some(n as i64)
        }))
    }

    /// `lua_tolstring` (seam row R31): strings as they are, numbers in
    /// `%.14g`, anything else `None`.
    pub fn coerce_string(&self, value: Value) -> Result<Option<LuaString>> {
        let lua = self.clone();
        self.0.with_vm(|vm| {
            let raw = value::to_vm(vm, &value)?;
            Ok(vm
                .coerce_string(&raw)
                .map_err(Error::from_vm)?
                .map(|s| LuaString::wrap(&lua, s)))
        })
    }

    /// `lua_objlen` of any value (seam row R32).
    pub fn objlen(&self, value: &Value) -> Result<usize> {
        self.0.with_vm(|vm| {
            let raw = value::to_vm(vm, value)?;
            vm.objlen(&raw).map_err(Error::from_vm)
        })
    }

    #[inline(never)]
    fn getmetatable_value(&self, value: Value) -> Result<Table> {
        let metatable = match &value {
            Value::UserData(ud) => ud.metatable()?,
            Value::Table(t) => t.try_metatable()?,
            _ => None,
        };
        metatable.ok_or_else(|| Error::FromLuaConversionError {
            from: "nil",
            to: "Table".to_string(),
            message: None,
        })
    }

    /// The metatable of `value`, as the deleted vendored bindings read it with
    /// `lua_getmetatable` in a raw hatch (seam rows R10 to R20): a value
    /// without one is the conversion error that hatch returns for the
    /// missing result.
    pub fn getmetatable(&self, value: impl IntoLua) -> Result<Table> {
        let value = value.into_lua(self)?;
        self.getmetatable_value(value)
    }

    /// A safe-VM function of this VM as a facade [`Function`].
    pub fn wrap_vm_function(&self, f: vm::Function) -> Function {
        Function::wrap(self, f)
    }

    /// A facade value as a rooted safe-VM value: a handle that keeps its
    /// object alive and holds no reference to the [`Lua`].
    pub fn to_vm_value(&self, value: &Value) -> Result<vm::Value> {
        self.0.with_vm(|vm| value::to_vm(vm, value))
    }

    /// A safe-VM value of this VM as a facade value.
    pub fn from_vm_value(&self, value: vm::Value) -> Result<Value> {
        let lua = self.clone();
        self.0.with_vm(|vm| value::from_vm(&lua, vm, value))
    }

    /// `tostring(value)`, `__tostring` honored.
    pub(crate) fn value_to_string(&self, value: &Value) -> Result<String> {
        self.0.with_vm(|vm| {
            let raw = value::to_vm(vm, value)?;
            let s = vm.tostring(&raw).map_err(Error::from_vm)?;
            s.to_string_lossy(vm).map_err(Error::from_vm)
        })
    }

    /// The method name of the running `__namecall` (seam item 4).
    pub fn namecall_method(&self) -> Option<Vec<u8>> {
        self.0.with_vm(|vm| Ok(vm.namecall_method())).ok().flatten()
    }

    pub fn inspect_stack(&self, level: usize) -> Option<Debug> {
        let info = self.0.with_vm(|vm| Ok(vm.inspect_stack(level))).ok()??;
        let source = String::from_utf8_lossy(&info.source).into_owned();
        let what = if info.is_native {
            DebugWhat::C
        } else {
            DebugWhat::Lua
        };
        Some(Debug {
            what,
            short_src: Some(short_src(&source)),
            source: Some(source),
            current_line: (info.current_line >= 0).then_some(i64::from(info.current_line)),
        })
    }

    // ---- sandbox, GC, memory -------------------------------------------

    /// `luaL_sandbox` plus `luaL_sandboxthread` (the old binding crate's
    /// `sandbox(true)`). Leaving the sandbox is not supported here; the product
    /// never does.
    pub fn sandbox(&self, enabled: bool) -> Result<()> {
        if !enabled {
            return Err(Error::runtime(
                "leaving the sandbox is not supported on the safe VM",
            ));
        }
        self.0.with_vm(|vm| vm.sandbox().map_err(Error::from_vm))
    }

    pub fn gc_collect(&self) -> Result<()> {
        self.0.with_vm(|vm| {
            vm.collect();
            Ok(())
        })
    }

    pub fn gc_step_kbytes(&self, kbytes: i32) -> Result<bool> {
        self.0.with_vm(|vm| Ok(vm.gc_step_kb(kbytes)))
    }

    pub fn used_memory(&self) -> usize {
        self.0.with_vm(|vm| Ok(vm.used_memory())).unwrap_or(0)
    }

    /// Configures the clock mode used by `os.clock`, `os.time()` and `os.date()`.
    pub fn set_clock_mode(&self, mode: vm::ClockMode) -> Result<()> {
        self.0.with_vm(|vm| {
            vm.set_clock_mode(mode);
            Ok(())
        })
    }

    /// Caps the VM's memory; returns the previous cap. `0` means no cap,
    /// both ways (the old binding crate and mlua).
    pub fn set_memory_limit(&self, limit: usize) -> Result<usize> {
        let limit = (limit != 0).then_some(limit);
        self.0
            .with_vm(|vm| Ok(vm.set_memory_limit(limit).unwrap_or(0)))
    }

    /// The metatable shared by every vector (the old binding crate's
    /// `set_type_metatable::<Vector>`).
    pub fn set_vector_metatable(&self, metatable: Option<Table>) -> Result<()> {
        let raw = match &metatable {
            Some(t) => Some(t.raw()?.clone()),
            None => None,
        };
        self.0.with_vm(|vm| {
            vm.set_vector_metatable(raw.as_ref())
                .map_err(Error::from_vm)
        })
    }

    /// The old binding crate's `set_type_metatable`: the safe VM has one per-type
    /// metatable a host sets, the vector's.
    pub fn set_type_metatable<T: 'static>(&self, metatable: Option<Table>) -> Result<()> {
        if TypeId::of::<T>() != TypeId::of::<value::Vector>() {
            return Err(Error::runtime(
                "set_type_metatable: only the vector type has a metatable on the safe VM",
            ));
        }
        self.set_vector_metatable(metatable)
    }

    /// The old binding crate's `scope`: functions made through the [`Scope`]
    /// stop working when `f` returns or unwinds (a later call is
    /// `CallbackDestructed`). The callbacks here are `'static`; the bindings'
    /// scoped callbacks borrow nothing.
    pub fn scope<R>(&self, f: impl FnOnce(&Scope) -> Result<R>) -> Result<R> {
        let scope = Scope {
            lua: self.clone(),
            callbacks: RefCell::new(Vec::new()),
        };
        // `Scope`'s `Drop` revokes the callbacks, on unwinding too.
        f(&scope)
    }

    // ---- interrupt -------------------------------------------------------

    pub fn set_interrupt<F>(&self, callback: F)
    where
        F: Fn(&Lua) -> Result<VmState> + 'static,
    {
        let interrupt = self.interrupt_fn(callback);
        let _ = self.0.with_vm(|vm| {
            vm.set_interrupt(interrupt);
            Ok(())
        });
    }

    #[inline(never)]
    fn scoped_interrupt_boxed(&self, interrupt: Box<vm::InterruptFn>) -> InterruptGuard {
        let previous = self
            .0
            .with_vm(|vm| Ok(vm.replace_interrupt(Some(interrupt))))
            .ok()
            .flatten();
        InterruptGuard {
            lua: self.clone(),
            previous,
        }
    }

    pub fn scoped_interrupt<F>(&self, callback: F) -> InterruptGuard
    where
        F: Fn(&Lua) -> Result<VmState> + 'static,
    {
        self.scoped_interrupt_boxed(self.interrupt_fn(callback))
    }

    pub fn remove_interrupt(&self) {
        let _ = self.0.with_vm(|vm| {
            vm.remove_interrupt();
            Ok(())
        });
    }

    /// The interrupt as the VM calls it. It runs inside the interpreter, so
    /// the VM is not reachable from `callback` (a handle operation there is
    /// an error); the product's interrupts only count and check clocks.
    fn interrupt_fn<F>(&self, callback: F) -> Box<vm::InterruptFn>
    where
        F: Fn(&Lua) -> Result<VmState> + 'static,
    {
        let weak = Rc::downgrade(&self.0);
        Box::new(move || {
            let Some(shared) = weak.upgrade() else {
                return Ok(());
            };
            match callback(&Lua::borrowed(shared)) {
                Ok(_) => Ok(()),
                Err(e) => Err(e.into_interrupt_error()),
            }
        })
    }

    // ---- registry --------------------------------------------------------

    #[inline(never)]
    fn create_registry_value_inner(&self, value: Value) -> Result<RegistryKey> {
        self.0.with_vm(|vm| {
            let raw = value::to_vm(vm, &value)?;
            vm.create_registry_value(raw)
                .map(RegistryKey)
                .map_err(Error::from_vm)
        })
    }

    pub fn create_registry_value(&self, value: impl IntoLua) -> Result<RegistryKey> {
        let value = value.into_lua(self)?;
        self.create_registry_value_inner(value)
    }

    #[inline(never)]
    fn registry_value_inner(&self, key: &RegistryKey) -> Result<Value> {
        let lua = self.clone();
        self.0.with_vm(|vm| {
            let raw: vm::Value = vm.registry_value(&key.0).map_err(Error::from_vm)?;
            value::from_vm(&lua, vm, raw)
        })
    }

    pub fn registry_value<T: FromLua>(&self, key: &RegistryKey) -> Result<T> {
        let value = self.registry_value_inner(key)?;
        T::from_lua(value, self)
    }

    pub fn remove_registry_value(&self, key: RegistryKey) -> Result<()> {
        self.0
            .with_vm(|vm| vm.remove_registry_value(key.0).map_err(Error::from_vm))
    }

    #[inline(never)]
    fn set_named_registry_value_inner(&self, name: &str, value: Value) -> Result<()> {
        self.0.with_vm(|vm| {
            let raw = value::to_vm(vm, &value)?;
            vm.set_named_registry_value(name, raw)
                .map_err(Error::from_vm)
        })
    }

    pub fn set_named_registry_value(&self, name: &str, value: impl IntoLua) -> Result<()> {
        let value = value.into_lua(self)?;
        self.set_named_registry_value_inner(name, value)
    }

    #[inline(never)]
    fn named_registry_value_inner(&self, name: &str) -> Result<Value> {
        let lua = self.clone();
        self.0.with_vm(|vm| {
            let raw: vm::Value = vm.named_registry_value(name).map_err(Error::from_vm)?;
            value::from_vm(&lua, vm, raw)
        })
    }

    pub fn named_registry_value<T: FromLua>(&self, name: &str) -> Result<T> {
        let value = self.named_registry_value_inner(name)?;
        T::from_lua(value, self)
    }

    pub fn unset_named_registry_value(&self, name: &str) -> Result<()> {
        self.0
            .with_vm(|vm| vm.unset_named_registry_value(name).map_err(Error::from_vm))
    }

    // ---- app data --------------------------------------------------------

    /// Stores `data` in the shared per-VM app-data store so facade handles,
    /// interrupt callbacks, and direct `HostCtx` callbacks (via
    /// `facade_app_data`) all read one authoritative store.
    pub fn set_app_data<T: 'static>(&self, data: T) {
        let _ = self.try_set_app_data(data);
    }

    pub fn try_set_app_data<T: 'static>(&self, data: T) -> Result<Option<T>> {
        // Unwrap/drop the previous entry outside the `RefCell` borrow in case
        // `T::drop` touches the facade.
        let old = self
            .0
            .try_set_app_data_any(TypeId::of::<T>(), Box::new(data))?;
        Ok(old.and_then(|b| b.downcast::<T>().ok()).map(|b| *b))
    }

    pub fn app_data_ref<T: 'static>(&self) -> Option<AppDataRef<'_, T>> {
        self.try_app_data_ref().ok().flatten()
    }

    /// `Ok(None)` when absent and an error when the VM was dropped or the
    /// container is mutably borrowed.
    pub fn try_app_data_ref<T: 'static>(&self) -> Result<Option<AppDataRef<'_, T>>> {
        let Some(entry) = self.0.try_app_data_ref_any(TypeId::of::<T>())? else {
            return Ok(None);
        };
        Ok(Ref::filter_map(entry, |b| b.downcast_ref::<T>()).ok())
    }

    pub fn app_data_mut<T: 'static>(&self) -> Option<AppDataRefMut<'_, T>> {
        self.try_app_data_mut().ok().flatten()
    }

    /// `Ok(None)` when absent and an error when the VM was dropped or the
    /// container is already borrowed.
    pub fn try_app_data_mut<T: 'static>(&self) -> Result<Option<AppDataRefMut<'_, T>>> {
        let Some(entry) = self.0.try_app_data_mut_any(TypeId::of::<T>())? else {
            return Ok(None);
        };
        Ok(RefMut::filter_map(entry, |b| b.downcast_mut::<T>()).ok())
    }

    pub fn remove_app_data<T: 'static>(&self) -> Option<T> {
        self.0
            .remove_app_data_any(TypeId::of::<T>())?
            .downcast::<T>()
            .ok()
            .map(|b| *b)
    }
}

/// `luaL`'s `short_src` for a chunk name: `=name` and `@name` lose their
/// marker; source text becomes `[string "..."]`.
fn short_src(source: &str) -> String {
    if let Some(rest) = source
        .strip_prefix('=')
        .or_else(|| source.strip_prefix('@'))
    {
        rest.to_owned()
    } else {
        let first_line = source.lines().next().unwrap_or_default();
        format!("[string \"{first_line}\"]")
    }
}

/// The host-function body every facade callback runs in (the old binding crate's
/// `trampoline`): read the arguments, lend the VM, run the callback, push the
/// results or raise the error.
fn trampoline(
    weak: &Weak<Shared>,
    callback: &Rc<BoxedCallback>,
    ctx: &mut vm::HostCtx<'_>,
) -> std::result::Result<usize, vm::HostError> {
    let Some(shared) = weak.upgrade() else {
        return Err(vm::HostError::raw("nuxie-luau: missing callback upvalue"));
    };
    let lua = Lua::borrowed(shared);
    let raw: vm::MultiValue = ctx.args()?;
    let args = value::many_from_vm(&lua, ctx, raw).map_err(Error::into_host)?;
    let (vm, loan) = ctx.vm_and_loan();
    #[cfg(panic = "unwind")]
    let outcome = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        lend(&lua.0, vm, || callback(&lua, loan, args))
    })) {
        Ok(result) => result.map_err(Error::into_host)?,
        Err(payload) => {
            return Err(vm::HostError::raw(format!(
                "rust panic: {}",
                catch_panic_message(payload)
            )));
        }
    };
    #[cfg(not(panic = "unwind"))]
    let outcome = lend(&lua.0, vm, || callback(&lua, loan, args)).map_err(Error::into_host)?;
    match outcome {
        Ok(results) => {
            let raw = value::many_to_vm(ctx, results.iter()).map_err(Error::into_host)?;
            ctx.push_results(raw)
        }
        Err(error) => Err(error.raise(ctx)),
    }
}

type ScopedSlot = Rc<RefCell<Option<BoxedCallback>>>;

/// What [`Lua::scope`] hands its closure.
pub struct Scope {
    lua: Lua,
    callbacks: RefCell<Vec<ScopedSlot>>,
}

impl Drop for Scope {
    fn drop(&mut self) {
        for slot in self.callbacks.get_mut().drain(..) {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                *slot = None;
            }
        }
    }
}

impl Scope {
    pub fn create_function<F, A, R>(&self, func: F) -> Result<Function>
    where
        F: Fn(&Lua, A) -> Result<R> + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.create_function_lent(move |lua, _loan, args| func(lua, args))
    }

    #[inline(never)]
    fn create_scoped_callback(&self, callback: BoxedCallback) -> Result<Function> {
        let slot: ScopedSlot = Rc::new(RefCell::new(Some(callback)));
        if let Ok(mut callbacks) = self.callbacks.try_borrow_mut() {
            callbacks.push(Rc::clone(&slot));
        }
        self.lua.create_callback_function(
            "luaur-rt-callback",
            Box::new(move |lua, loan, args| {
                match &*slot.try_borrow().map_err(|_| Error::RecursiveMutCallback)? {
                    Some(callback) => callback(lua, loan, args),
                    None => Err(Error::CallbackDestructed),
                }
            }),
        )
    }

    /// [`Scope::create_function`] for a function that uses, or passes on,
    /// the loan its call carries ([`Loan`]).
    pub fn create_function_lent<F, A, R>(&self, func: F) -> Result<Function>
    where
        F: Fn(&Lua, Loan<'_>, A) -> Result<R> + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let callback: BoxedCallback = Box::new(move |lua, loan, args| {
            let a = A::from_lua_multi(args, lua)?;
            func(lua, loan, a)?.into_lua_multi(lua)
        });
        self.create_scoped_callback(callback)
    }
}

/// A source chunk to compile and run (the old binding crate's `Chunk`,
/// `compiler` feature).
#[cfg(feature = "compiler")]
pub struct Chunk {
    lua: Lua,
    source: Vec<u8>,
    name: String,
    environment: Option<Table>,
}

#[cfg(feature = "compiler")]
impl Chunk {
    pub fn set_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    pub fn set_environment(mut self, env: Table) -> Self {
        self.environment = Some(env);
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn call<R: FromLuaMulti>(self, args: impl IntoLuaMulti) -> Result<R> {
        self.into_function()?.call::<R>(args)
    }

    pub fn into_function(self) -> Result<Function> {
        let bytecode = compile(&self.source)?;
        let func = self.lua.load_bytecode(&self.name, &bytecode)?;
        if let Some(env) = &self.environment {
            func.set_environment(env.clone())?;
        }
        Ok(func)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn exec(self) -> Result<()> {
        self.into_function()?.call::<()>(())
    }

    /// Evaluates as an expression first (`return <source>`), then as a chunk, as
    /// the old binding crate does. Only the crate's own tests use it; callers
    /// outside the crate use `into_function` and `call`
    /// (tools/pure-runtime-boundary/check.py flags a public `eval` in a runtime
    /// crate).
    #[cfg(test)]
    pub(crate) fn eval<R: FromLuaMulti>(self) -> Result<R> {
        let mut expression = b"return ".to_vec();
        expression.extend_from_slice(&self.source);
        if let Ok(bytecode) = compile(&expression)
            && let Ok(f) = self.lua.load_bytecode(&self.name, &bytecode)
        {
            if let Some(env) = &self.environment {
                f.set_environment(env.clone())?;
            }
            return f.call::<R>(());
        }
        self.into_function()?.call::<R>(())
    }
}

/// Compiles Luau source into raw bytecode bytes (including leading `0`
/// diagnostic blobs on syntax errors) without calling the C `luau_compile`
/// entry point.
#[cfg(feature = "compiler")]
pub fn compile_raw(source: &[u8]) -> Vec<u8> {
    nux_luau_common::set_all_flags(true);
    match nux_luau_compiler::compile_source_bytes(
        source,
        &nux_luau_compiler::SafeCompileOptions::default(),
    ) {
        Ok(bytes) => bytes,
        Err(message) => {
            let mut out = Vec::with_capacity(message.len().saturating_add(1));
            out.push(0);
            out.extend_from_slice(message.as_bytes());
            out
        }
    }
}

/// Compiles Luau source with the vendored compiler under the product flag
/// profile and the old binding crate's default options (optimization 1, debug
/// 1).
#[cfg(feature = "compiler")]
pub fn compile(source: &[u8]) -> Result<Vec<u8>> {
    nux_luau_common::set_all_flags(true);
    nux_luau_compiler::compile_source_bytes_checked(
        source,
        &nux_luau_compiler::SafeCompileOptions::default(),
    )
    .map_err(|err| match err {
        nux_luau_compiler::CompileSourceError::Diagnostic(message) => {
            let incomplete_input = message.contains("<eof>");
            Error::SyntaxError {
                message,
                incomplete_input,
            }
        }
        nux_luau_compiler::CompileSourceError::InternalPanic => {
            Error::runtime(":0: compilation failed")
        }
    })
}

#[cfg(test)]
mod lend_tests {
    use super::*;

    #[test]
    fn nested_lend_reuses_spare_one_and_overflow_spares_cleanly() {
        let lua = Lua::new();
        let inner = lua
            .create_function(|lua, x: i64| {
                // Depth 2: exercises `spares` overflow beyond `spare_one`.
                let t = lua.create_table();
                t.set("v", x.saturating_add(1))?;
                t.get::<i64>("v")
            })
            .unwrap();
        let inner_ref = inner.clone();
        let outer = lua
            .create_function(move |_lua, x: i64| {
                // Depth 1: exercises `spare_one`, then calls depth 2.
                inner_ref.call::<i64>(x.saturating_mul(2))
            })
            .unwrap();

        for i in 0..8 {
            let out: i64 = outer.call(i).unwrap();
            assert_eq!(out, i * 2 + 1);
        }
        // `spare_one` should be populated and reusable; `spares` should hold the depth-2 spare.
        assert!(lua.0.spare_one.take().is_some());
        drop((outer, inner, lua));
    }
}
