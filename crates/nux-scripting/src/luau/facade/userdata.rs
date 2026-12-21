//! Facade handle for safe-VM userdata ([`AnyUserData`]).
//!
//! All script-visible userdata types register their metatables, direct fields,
//! and `HostCtx` callbacks directly on `nux_luau_vm` via tagged userdata
//! (`vm::userdata_tags`). This module keeps only the thin [`AnyUserData`]
//! handle used by host code and tests to inspect or pass userdata values.

use std::any::Any;
use std::cell::{Ref, RefCell, RefMut};
use std::ffi::c_void;
use std::fmt;
use std::rc::Rc;

use super::conversion::{FromLua, IntoLua};
use super::error::{Error, Result};
use super::handles::Table;
use super::state::Lua;
use super::value::Value;
use super::vm;

/// A userdata handle (the old binding crate's `AnyUserData`).
#[derive(Clone)]
pub struct AnyUserData {
    lua: Lua,
    raw: vm::AnyUserData,
    /// The VM's `Rc<RefCell<T>>`, erased; `None` for a userdata the VM
    /// could not report a payload for.
    payload: Option<Rc<dyn Any>>,
}

impl AnyUserData {
    #[inline(never)]
    pub(crate) fn wrap(lua: &Lua, vm: &vm::Vm, raw: vm::AnyUserData) -> AnyUserData {
        let payload = raw.payload(vm).ok();
        AnyUserData {
            lua: lua.clone(),
            raw,
            payload,
        }
    }

    pub(crate) fn raw(&self) -> &vm::AnyUserData {
        &self.raw
    }

    pub fn lua(&self) -> Lua {
        self.lua.clone()
    }

    fn cell<T: 'static>(&self) -> Result<&RefCell<T>> {
        self.payload
            .as_deref()
            .and_then(|p| p.downcast_ref::<RefCell<T>>())
            .ok_or(Error::UserDataTypeMismatch)
    }

    /// The value's cell, shared (for a guard that must outlive the handle).
    pub(crate) fn shared_cell<T: 'static>(&self) -> Result<Rc<RefCell<T>>> {
        let payload = self.payload.clone().ok_or(Error::UserDataTypeMismatch)?;
        payload
            .downcast::<RefCell<T>>()
            .map_err(|_| Error::UserDataTypeMismatch)
    }

    pub fn is<T: 'static>(&self) -> bool {
        self.cell::<T>().is_ok()
    }

    pub fn borrow<T: 'static>(&self) -> Result<Ref<'_, T>> {
        self.cell::<T>()?
            .try_borrow()
            .map_err(|_| Error::UserDataBorrowError)
    }

    pub fn borrow_mut<T: 'static>(&self) -> Result<RefMut<'_, T>> {
        self.cell::<T>()?
            .try_borrow_mut()
            .map_err(|_| Error::UserDataBorrowMutError)
    }

    /// The metatable (seam rows R10 to R20: what the bindings read through
    /// `getmetatable` in a raw hatch on the deleted vendored VM).
    pub fn metatable(&self) -> Result<Option<Table>> {
        let lua = self.lua.clone();
        self.lua.0.with_vm(|vm| {
            Ok(self
                .raw
                .metatable(vm)
                .map_err(Error::from_vm)?
                .map(|t| Table::wrap(&lua, t)))
        })
    }

    pub fn to_pointer(&self) -> *const c_void {
        let address = self
            .lua
            .0
            .with_vm(|vm| self.raw.to_pointer(vm).map_err(Error::from_vm))
            .unwrap_or(0);
        std::ptr::without_provenance(usize::try_from(address).unwrap_or(usize::MAX))
    }
}

impl fmt::Debug for AnyUserData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "UserData")
    }
}

impl PartialEq for AnyUserData {
    /// Identity: the same object of the same VM.
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.lua.0, &other.lua.0) && self.to_pointer() == other.to_pointer()
    }
}

impl IntoLua for AnyUserData {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::UserData(self))
    }
}

impl IntoLua for &AnyUserData {
    fn into_lua(self, _lua: &Lua) -> Result<Value> {
        Ok(Value::UserData(self.clone()))
    }
}

impl FromLua for AnyUserData {
    fn from_lua(value: Value, _lua: &Lua) -> Result<Self> {
        match value {
            Value::UserData(ud) => Ok(ud),
            other => Err(Error::FromLuaConversionError {
                from: other.type_name(),
                to: "AnyUserData".to_string(),
                message: None,
            }),
        }
    }
}
