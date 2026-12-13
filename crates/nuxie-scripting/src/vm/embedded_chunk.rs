//! Precompiled Luau helper chunks committed under `src/vm/embedded/`.
//!
//! The safe VM validates the bytecode it loads. Only the variants below can be
//! loaded through here, and the unit test
//! `embedded_bytecode_matches_compiled_sources` asserts byte-for-byte parity
//! with compiling each embedded Luau source constant via the pinned compiler.

use crate::luau::{FromLuaMulti, Function, IntoLuaMulti, Lua, Result, VmState};

#[derive(Clone, Copy, Debug)]
pub(super) enum EmbeddedChunk {
    PromiseLibrary,
    DataValueMetatable,
    HostDispatch,
    VectorConstructors,
}

impl EmbeddedChunk {
    fn name(self) -> &'static str {
        match self {
            Self::PromiseLibrary => "rive_promise",
            Self::DataValueMetatable => "rive_data_value_metatable",
            Self::HostDispatch => "nuxie_host_dispatch",
            Self::VectorConstructors => "nuxie_vector_constructors",
        }
    }

    pub(super) fn bytecode(self) -> &'static [u8] {
        match self {
            Self::PromiseLibrary => include_bytes!("embedded/promise-library.luau-bytecode"),
            Self::DataValueMetatable => {
                include_bytes!("embedded/data-value-metatable.luau-bytecode")
            }
            Self::HostDispatch => include_bytes!("embedded/host-dispatch.luau-bytecode"),
            Self::VectorConstructors => {
                include_bytes!("embedded/vector-constructors.luau-bytecode")
            }
        }
    }

    /// Load the chunk into an unexecuted function.
    pub(super) fn load(self, lua: &Lua) -> Result<Function> {
        lua.load_bytecode(self.name(), self.bytecode())
    }

    /// Load and run the chunk as the runtime's own Luau (see [`call`]).
    pub(super) fn run<R: FromLuaMulti>(self, lua: &Lua) -> Result<R> {
        call(lua, &self.load(lua)?, ())
    }
}

/// Call `function`, an embedded chunk or a function one returned, from the
/// host to set up globals or metatables. Upstream does this setup in C++,
/// where it runs no Luau and reaches no interrupt safepoint; here it is
/// Luau, so the script interrupt and the budget it counts against are set
/// aside while it runs. A file's scripts never run inside this call: what it
/// installs is counted as usual when a script calls it later.
pub(super) fn call<R: FromLuaMulti>(
    lua: &Lua,
    function: &Function,
    args: impl IntoLuaMulti,
) -> Result<R> {
    let _set_aside = lua.scoped_interrupt(|_| Ok(VmState::Continue));
    function.call(args)
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::EmbeddedChunk;

    #[test]
    fn embedded_bytecode_matches_compiled_sources() {
        for (name, source, expected) in [
            (
                "promise-library.luau-bytecode",
                crate::vm::lua_promise::PROMISE_LIBRARY,
                EmbeddedChunk::PromiseLibrary.bytecode(),
            ),
            (
                "data-value-metatable.luau-bytecode",
                crate::vm::lua_data_value::DATA_VALUE_METATABLE_PATCHER_SOURCE,
                EmbeddedChunk::DataValueMetatable.bytecode(),
            ),
            (
                "host-dispatch.luau-bytecode",
                crate::vm::host_dispatch::HOST_DISPATCH_SOURCE,
                EmbeddedChunk::HostDispatch.bytecode(),
            ),
            (
                "vector-constructors.luau-bytecode",
                crate::vm::lua_vec2d::VECTOR_CONSTRUCTORS_SOURCE,
                EmbeddedChunk::VectorConstructors.bytecode(),
            ),
        ] {
            let compiled = crate::luau::compile(source.as_bytes()).expect("compile embedded chunk");
            assert_eq!(
                compiled.as_slice(),
                expected,
                "committed embedded chunk {name} drifted from its Luau source"
            );
        }
    }
}
