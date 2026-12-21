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

pub mod envelope;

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

#[cfg(feature = "luau-host")]
pub use vm::{
    BytecodeValidationError, DecodedImageRgba, ScriptImageDecodeHandle, ScriptImageDecoder,
    validate_executable_luau_bytecode,
};

/// The Luau handle types a host extension names when it reads script
/// arguments or builds return values (`vm::ScriptVm::lua` returns this `Lua`).
#[cfg(feature = "luau-host")]
pub use crate::luau::{Lua, Value};

/// Non-panicking `RefCell` borrow helpers for host bindings so re-entrant
/// callbacks raise an ordinary Lua error instead of aborting.
#[cfg(feature = "luau-host")]
pub(crate) trait SafeRefCell<T: ?Sized> {
    fn safe_borrow(&self) -> crate::luau::Result<std::cell::Ref<'_, T>>;
    fn safe_borrow_mut(&self) -> crate::luau::Result<std::cell::RefMut<'_, T>>;
}

#[cfg(feature = "luau-host")]
impl<T: ?Sized> SafeRefCell<T> for std::cell::RefCell<T> {
    #[inline]
    fn safe_borrow(&self) -> crate::luau::Result<std::cell::Ref<'_, T>> {
        self.try_borrow()
            .map_err(|_| crate::luau::Error::runtime("re-entrant borrow of host scripting state"))
    }

    #[inline]
    fn safe_borrow_mut(&self) -> crate::luau::Result<std::cell::RefMut<'_, T>> {
        self.try_borrow_mut().map_err(|_| {
            crate::luau::Error::runtime("re-entrant mutable borrow of host scripting state")
        })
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
}
