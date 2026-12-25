//! Scripting spike for the Rive Rust runtime.
//!
//! The Luau scripting host. Two layers:
//!
//! - [`envelope`]: dependency-free parsing of Rive's signed-content envelope
//!   that wraps every `ScriptAsset` payload in a `.riv` file
//!   (`[flags:1] [signature:64 if signed] [luau_bytecode:N]`, mirroring
//!   C++ `nux::SignedContentHeader`).
//! - [`vm`] (feature `luau`, default on; the safe VM in `nux-luau-vm`):
//!   boot a Luau VM, load the precompiled
//!   Luau bytecode that `.riv` files actually carry, and call functions / read
//!   results. Source compilation belongs to editor tooling.

// `unsafe` is allowed only where an item says so: the verified-shader
// constructors and canvas texture wraps lane D4 left (`shader_asset`,
// `gpu_canvas_ore`), and test helpers that call the compiler's C entry point
// (stage 2).
#![deny(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unreachable,
        clippy::arithmetic_side_effects,
        clippy::unwrap_in_result
    )
)]

pub mod async_work;
pub mod contract;
pub mod envelope;
pub mod host_assets;
pub mod logging_scripting_context;

pub use async_work::work_pool::*;
pub use async_work::work_task::*;
pub use contract::*;
pub use host_assets::*;
pub use logging_scripting_context::{ScriptingLogLevel, ScriptingLogSink};

#[cfg(feature = "luau-host")]
pub mod gpu_canvas;

#[cfg(feature = "luau-host")]
pub mod host_commands;

#[cfg(feature = "luau-host")]
mod shader_asset;

#[cfg(feature = "luau-host")]
pub use shader_asset::{decode_browser_shader_asset, decode_trusted_shader_asset};

#[cfg(feature = "luau-host")]
pub mod luau;

#[cfg(feature = "luau-host")]
pub mod vm;

#[cfg(feature = "engine")]
pub mod engine_host;

#[cfg(feature = "engine")]
pub use engine_host::{EngineScriptBackend, EngineScriptHost};

#[cfg(feature = "luau-host")]
pub use vm::{
    AudioProcessorFormat, AudioProcessorHandle, AudioProcessorMixer, BytecodeValidationError,
    DecodedImageRgba, ScriptImageDecodeHandle, ScriptImageDecoder,
    validate_executable_luau_bytecode,
};

/// The Luau handle types a host extension names when it reads script
/// arguments or builds return values (`vm::ScriptVm::lua` returns this `Lua`).
#[cfg(feature = "luau-host")]
pub use crate::luau::{Lua, Value};

#[cfg(feature = "luau-host")]
#[cold]
#[inline(never)]
fn reentrant_borrow_err() -> crate::luau::Error {
    crate::luau::Error::runtime("re-entrant borrow of host scripting state")
}

#[cfg(feature = "luau-host")]
#[cold]
#[inline(never)]
fn reentrant_borrow_mut_err() -> crate::luau::Error {
    crate::luau::Error::runtime("re-entrant mutable borrow of host scripting state")
}

#[cfg(feature = "luau-host")]
#[cold]
#[inline(never)]
fn reentrant_borrow_host_err() -> crate::luau::vm::HostError {
    crate::luau::vm::HostError::raw("runtime error: re-entrant borrow of host scripting state")
}

#[cfg(feature = "luau-host")]
#[cold]
#[inline(never)]
fn reentrant_borrow_mut_host_err() -> crate::luau::vm::HostError {
    crate::luau::vm::HostError::raw("runtime error: re-entrant mutable borrow of host scripting state")
}

/// Non-panicking `RefCell` borrow helpers for host bindings so re-entrant
/// callbacks raise an ordinary Lua error instead of aborting.
#[cfg(feature = "luau-host")]
pub(crate) trait SafeRefCell<T: ?Sized> {
    fn safe_borrow(&self) -> crate::luau::Result<std::cell::Ref<'_, T>>;
    fn safe_borrow_mut(&self) -> crate::luau::Result<std::cell::RefMut<'_, T>>;
    fn safe_borrow_host(&self) -> std::result::Result<std::cell::Ref<'_, T>, crate::luau::vm::HostError>;
    fn safe_borrow_mut_host(&self) -> std::result::Result<std::cell::RefMut<'_, T>, crate::luau::vm::HostError>;
}

#[cfg(feature = "luau-host")]
impl<T: ?Sized> SafeRefCell<T> for std::cell::RefCell<T> {
    #[inline]
    fn safe_borrow(&self) -> crate::luau::Result<std::cell::Ref<'_, T>> {
        self.try_borrow().map_err(|_| reentrant_borrow_err())
    }

    #[inline]
    fn safe_borrow_mut(&self) -> crate::luau::Result<std::cell::RefMut<'_, T>> {
        self.try_borrow_mut().map_err(|_| reentrant_borrow_mut_err())
    }

    #[inline]
    fn safe_borrow_host(&self) -> std::result::Result<std::cell::Ref<'_, T>, crate::luau::vm::HostError> {
        self.try_borrow().map_err(|_| reentrant_borrow_host_err())
    }

    #[inline]
    fn safe_borrow_mut_host(&self) -> std::result::Result<std::cell::RefMut<'_, T>, crate::luau::vm::HostError> {
        self.try_borrow_mut().map_err(|_| reentrant_borrow_mut_host_err())
    }
}

#[cfg(feature = "luau-host")]
impl<T: ?Sized> SafeRefCell<T> for std::rc::Rc<std::cell::RefCell<T>> {
    #[inline]
    fn safe_borrow(&self) -> crate::luau::Result<std::cell::Ref<'_, T>> {
        (**self).safe_borrow()
    }

    #[inline]
    fn safe_borrow_mut(&self) -> crate::luau::Result<std::cell::RefMut<'_, T>> {
        (**self).safe_borrow_mut()
    }

    #[inline]
    fn safe_borrow_host(&self) -> std::result::Result<std::cell::Ref<'_, T>, crate::luau::vm::HostError> {
        (**self).safe_borrow_host()
    }

    #[inline]
    fn safe_borrow_mut_host(&self) -> std::result::Result<std::cell::RefMut<'_, T>, crate::luau::vm::HostError> {
        (**self).safe_borrow_mut_host()
    }
}
