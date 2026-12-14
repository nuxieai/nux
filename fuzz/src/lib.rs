//! Shared drivers for the negative-input fuzz targets.
//!
//! Every target deliberately swallows recoverable `Result`/`Option` errors.
//! The *only* invariant a fuzz target enforces is panic-freedom and bounded
//! resource/step consumption: the runtime ships inside customer apps under
//! `panic = "abort"`, so a reachable panic or hang is a host-app kill.

use nux_engine::{EnginePointerEvent, EngineStepInput};
use nux_riv_convert::{convert_riv_to_engine_file, ConvertOptions};
use nuxie_binary::read_runtime_file;
use nuxie_render_api::{NullFactory, PersistentFactory};

/// Parser-hardening target: raw bytes -> `nuxie_binary::read_runtime_file`.
#[inline]
pub fn run_import(data: &[u8]) {
    let _ = read_runtime_file(data);
}

/// Runtime target: if `.riv` import/conversion accepts, instantiate the
/// default artboard in `nux-engine`, step twice (`dt = 0.0` and `0.016`), and
/// draw through the null renderer.
#[inline]
pub fn run_runtime(data: &[u8]) {
    let _ = drive_riv(data, &[]);
}

/// Pointer target: same as [`run_runtime`], plus derived pointer events
/// replayed against the engine player between the two draws.
#[inline]
pub fn run_pointer(data: &[u8]) {
    let events = derive_pointer_events(data);
    let _ = drive_riv(data, &events);
}

fn drive_riv(data: &[u8], pointer_events: &[EnginePointerEvent]) -> Option<()> {
    let (engine_file, _converted) =
        convert_riv_to_engine_file(data, &ConvertOptions::default()).ok()?;
    let mut player = engine_file.instantiate(0).ok()?;
    // Activate the authored default state machine (falling back to the first
    // state machine or first linear animation) so stepping and pointer events
    // exercise state transitions and pointer-driven property mutations.
    let started_sm = player
        .default_state_machine_index()
        .and_then(|idx| player.start_state_machine(idx))
        .or_else(|| player.start_state_machine(0));
    if started_sm.is_none() {
        let _ = player.start_animation(0);
    }
    let mut factory = NullFactory::new();
    let mut renderer = factory.make_renderer();

    for (step, &dt) in [0.0f32, 0.016f32].iter().enumerate() {
        let _ = player.step(&EngineStepInput {
            dt,
            ..Default::default()
        });
        if step == 0 {
            // Replay pointer events directly against the scene *after* advance
            // and *before* draw (without an intervening settle/step) so
            // stale-draw regressions after pointer-driven mutations remain
            // exercised.
            for &event in pointer_events {
                apply_pointer_event(&mut player.scene, event);
            }
        }
        let _ = player.draw(&mut renderer, &mut factory);
    }

    Some(())
}

fn apply_pointer_event(scene: &mut nux_engine::Scene, event: EnginePointerEvent) {
    match event {
        EnginePointerEvent::Down { x, y, pointer_id } => {
            let _ = scene.pointer_down_with_id(x, y, pointer_id);
        }
        EnginePointerEvent::Move {
            x,
            y,
            dt,
            pointer_id,
        } => {
            let _ = scene.pointer_move_with_id(x, y, dt, pointer_id);
        }
        EnginePointerEvent::Up { x, y, pointer_id } => {
            let _ = scene.pointer_up_with_id(x, y, pointer_id);
        }
        EnginePointerEvent::Cancel { pointer_id } => {
            let _ = scene.pointer_cancel_with_id(pointer_id);
        }
        EnginePointerEvent::UpWithIdle {
            x,
            y,
            idle_dt,
            pointer_id,
        } => {
            let _ = scene.pointer_up_with_id_and_idle(x, y, pointer_id, idle_dt);
        }
        EnginePointerEvent::Wheel { .. } => {}
    }
}

/// Derive up to four pointer events from the tail of the input so that
/// libFuzzer's mutations steer both the `.riv` body and the pointer stream.
fn derive_pointer_events(data: &[u8]) -> Vec<EnginePointerEvent> {
    let tail = if data.len() > 16 {
        &data[data.len() - 16..]
    } else {
        data
    };
    let mut events = Vec::new();
    for chunk in tail.chunks(4) {
        if chunk.len() < 4 {
            break;
        }
        let x = f32::from(chunk[1]) * 4.0 - 128.0;
        let y = f32::from(chunk[2]) * 4.0 - 128.0;
        let pointer_id = i32::from(chunk[3] & 0b11);
        let event = match chunk[0] & 0b11 {
            0 => EnginePointerEvent::Down { x, y, pointer_id },
            1 => EnginePointerEvent::Move {
                x,
                y,
                dt: 0.016,
                pointer_id,
            },
            2 => EnginePointerEvent::Up { x, y, pointer_id },
            _ => EnginePointerEvent::Cancel { pointer_id },
        };
        events.push(event);
    }
    events
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn replay_dir(dir: &Path, runner: fn(&[u8])) -> usize {
        let mut count = 0usize;
        let entries = std::fs::read_dir(dir)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", dir.display()));
        for entry in entries {
            let path = entry.expect("dir entry").path();
            if path.is_file() {
                let bytes = std::fs::read(&path)
                    .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
                runner(&bytes);
                count += 1;
            }
        }
        count
    }

    #[test]
    fn committed_runtime_and_pointer_regressions_replay_cleanly() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("regressions");
        let runtime_count = replay_dir(&root.join("fuzz_runtime"), run_runtime);
        let pointer_count = replay_dir(&root.join("fuzz_pointer"), run_pointer);
        assert!(
            runtime_count > 0 && pointer_count > 0,
            "expected committed fuzz regressions (runtime={runtime_count}, pointer={pointer_count})"
        );
    }

    #[test]
    fn committed_luau_seeds_replay_cleanly() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("seeds");
        assert!(replay_dir(&root.join("fuzz_luau_bytecode_run"), run_luau_bytecode) > 0);
        assert!(
            replay_dir(
                &root.join("fuzz_luau_envelope_and_verify"),
                run_luau_envelope_and_verify
            ) > 0
        );
        assert!(
            replay_dir(
                &root.join("fuzz_luau_scriptvm_hostile"),
                run_luau_scriptvm_hostile
            ) > 0
        );
        assert!(replay_dir(&root.join("fuzz_luau_compile"), run_luau_compile) > 0);
    }
}
