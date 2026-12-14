//! Shared drivers for the Luau negative-input fuzz targets.
//!
//! Every target deliberately swallows recoverable `Result`/`Option` errors.
//! The *only* invariant a fuzz target enforces is panic-freedom and bounded
//! resource/step consumption: the runtime ships inside customer apps under
//! `panic = "abort"`, so a reachable panic or hang is a host-app kill.

use nuxie_render_api::{NullFactory, PersistentFactory};

/// Bytecode validator + safe VM execution target: raw bytes -> validate -> load -> run
/// with strict memory and instruction budgets. Must never panic or hang.
pub fn run_luau_bytecode(data: &[u8]) {
    if nuxie_luau_vm::validate_bytecode(data).is_err() {
        return;
    }
    let limits = nuxie_luau_vm::Limits {
        max_memory_bytes: Some(4 << 20),
        max_calls: 256,
        max_c_calls: 64,
        max_stack_slots: 16_384,
        ..nuxie_luau_vm::Limits::default()
    };
    let Ok(mut vm) = nuxie_luau_vm::Vm::with_limits(limits) else {
        return;
    };
    let mut steps = 0u32;
    vm.set_interrupt(move || {
        steps = steps.saturating_add(1);
        if steps > 10_000 {
            Err(nuxie_luau_vm::HostError::new("fuzz instruction cap"))
        } else {
            Ok(())
        }
    });
    let _ = vm.sandbox();
    if let Ok(func) = vm.load(b"fuzz", data) {
        let _ = func.call::<(), nuxie_luau_vm::MultiValue>(&mut vm, ());
    }
    vm.collect();
}

/// Envelope parser + signature verification target. Must never panic.
pub fn run_luau_envelope_and_verify(data: &[u8]) {
    if let Ok(env) = nuxie_scripting::envelope::SignedContent::parse(data) {
        if let Some(sig) = env.signature {
            let pk = [0x42u8; nuxie_script_signature::PUBLIC_KEY_BYTES];
            let ctx = *b"RiveCode";
            let _ = nuxie_script_signature::verify(sig, env.content, &ctx, &pk);
        }
        let _ = nuxie_luau_vm::validate_bytecode(env.content);
    }
}

/// Hostile `ScriptVm` target: full host bindings + sandbox + strict budgets.
pub fn run_luau_scriptvm_hostile(data: &[u8]) {
    let limits = nuxie_scripting::vm::ScriptExecutionLimits::new()
        .with_max_memory_bytes(8 << 20)
        .with_max_host_memory_bytes(8 << 20)
        .with_max_interrupts_per_callback(20_000);
    let Ok(vm) = nuxie_scripting::vm::ScriptVm::new_with_execution_limits(limits) else {
        return;
    };
    let mut factory = PersistentFactory::new(NullFactory::new());
    if vm.install_render_factory(&mut factory).is_err() || vm.install_rive_globals().is_err() {
        return;
    }
    if let Ok(thread) = vm.load_script_asset_payload("fuzz", data) {
        let _ = vm.execute_module::<nuxie_scripting::Value>("fuzz", thread);
    }
    let _ = vm.lua().gc_collect();
}

/// Luau source compiler -> validator -> safe VM target.
pub fn run_luau_compile(data: &[u8]) {
    if data.len() > 16 * 1024 {
        return;
    }
    if let Ok(bytecode) = nuxie_scripting::luau::compile(data) {
        run_luau_bytecode(&bytecode);
    }
}
