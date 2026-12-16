#![allow(dead_code)]

use nux_scripting::luau::{Error, FromLuaMulti, Function, Result, Value};
use nux_scripting::vm::ScriptVm;

pub(crate) fn compile_source(source: &str) -> Result<Vec<u8>> {
    nux_luau_common::set_all_flags(true);
    nux_luau_compiler::compile_source(source, &nux_luau_compiler::SafeCompileOptions::default())
        .map_err(Error::runtime)
}

/// Source helpers used only by baseline conformance tests.
///
/// Production callers intentionally cannot import this module. Editor source
/// compilation and execution live in nuxie-dev; these helpers keep existing
/// binding tests concise without restoring source APIs to `ScriptVm`.
pub trait ScriptVmSourceTestExt {
    fn eval<R: FromLuaMulti>(&self, source: &str) -> Result<R>;
    fn load(&self, name: &str, source: &str) -> Result<Function>;
    fn run_source_bytecode<R: FromLuaMulti>(&self, name: &str, source: &str) -> Result<R>;
    fn register_source_module(&self, name: &str, source: &str) -> Result<Value>;
}

impl ScriptVmSourceTestExt for ScriptVm {
    fn eval<R: FromLuaMulti>(&self, source: &str) -> Result<R> {
        self.eval_bytecode("test", &compile_source(source)?)
    }

    fn load(&self, name: &str, source: &str) -> Result<Function> {
        self.load_bytecode(name, &compile_source(source)?)
    }

    fn run_source_bytecode<R: FromLuaMulti>(&self, name: &str, source: &str) -> Result<R> {
        self.eval_bytecode(name, &compile_source(source)?)
    }

    fn register_source_module(&self, name: &str, source: &str) -> Result<Value> {
        let bytecode = compile_source(source)?;
        let mut payload = Vec::with_capacity(bytecode.len() + 1);
        payload.push(0);
        payload.extend_from_slice(&bytecode);
        self.register_module(name, &payload)
    }
}
