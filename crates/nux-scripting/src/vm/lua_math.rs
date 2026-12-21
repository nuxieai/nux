//! Rive's Luau math registration, mirroring `math/lua_math.cpp`.

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{Error, Lua, Result};

use super::lua_mat4::install_mat4_global;
use super::lua_vec2d::install_vector_global;

pub(super) fn install_math_globals(lua: &Lua) -> Result<()> {
    install_vector_global(lua)?;
    install_mat4_global(lua)?;
    install_math_fround(lua)
}

fn math_fround(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let value: f64 = super::userdata_tags::get_arg(ctx, 1)?;
    ctx.push(f64::from(value as f32))?;
    Ok(1)
}

fn install_math_fround(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| {
        let mut install = || -> std::result::Result<(), vm::Error> {
            let math: vm::Table = vm.globals()?.get(vm, "math")?;
            let fround = vm.create_fn("luaur-rt-callback", math_fround)?;
            math.set(vm, "fround", fround)
        };
        install().map_err(Error::from)
    })
}
