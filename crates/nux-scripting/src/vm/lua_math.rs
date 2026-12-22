//! Rive's Luau math registration, mirroring `math/lua_math.cpp`.

use crate::luau::vm::{self, HostCtx, HostError};
#[cfg(test)]
use crate::luau::{Error, Lua, Result};

#[cfg(test)]
use super::lua_vec2d::install_vector_global;
use super::lua_mat4::install_mat4_vm;

#[cfg(test)]
pub(super) fn install_math_globals(lua: &Lua) -> Result<()> {
    install_vector_global(lua)?;
    lua.with_vm(|vm| install_mat4_and_fround_vm(vm).map_err(Error::from))
}

pub(super) fn install_mat4_and_fround_vm(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    install_mat4_vm(vm)?;
    let math: vm::Table = vm.globals()?.get(vm, "math")?;
    let fround = vm.create_fn("luaur-rt-callback", math_fround)?;
    math.set(vm, "fround", fround)
}

fn math_fround(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let value: f64 = super::userdata_tags::get_arg(ctx, 1)?;
    ctx.push(f64::from(value as f32))?;
    Ok(1)
}
