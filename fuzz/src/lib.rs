//! Shared drivers for the negative-input fuzz targets.
//!
//! Every target deliberately swallows recoverable `Result`/`Option` errors.
//! The *only* invariant a fuzz target enforces is panic-freedom and bounded
//! resource/step consumption: the runtime ships inside customer apps under
//! `panic = "abort"`, so a reachable panic or hang is a host-app kill.

use nux_binary::read_runtime_file;
use nux_engine::{EnginePointerEvent, EngineStepInput};
use nux_render_api::{NullFactory, PersistentFactory};
use nux_riv_convert::{ConvertOptions, convert_riv_to_engine_file};

/// Parser-hardening target: raw bytes -> `nux_binary::read_runtime_file`.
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
        EnginePointerEvent::Modifiers(flags) => {
            scene.set_pointer_modifiers(flags);
        }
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
        EnginePointerEvent::Leave { pointer_id } => {
            let _ = scene.pointer_leave_with_id(pointer_id);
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

fn run_validated_luau_bytecode(data: &[u8]) {
    let limits = nux_luau_vm::Limits {
        max_memory_bytes: Some(4 << 20),
        max_calls: 256,
        max_c_calls: 64,
        max_stack_slots: 16_384,
        ..nux_luau_vm::Limits::default()
    };
    let Ok(mut vm) = nux_luau_vm::Vm::with_limits(limits) else {
        return;
    };
    let mut steps = 0u32;
    vm.set_interrupt(move || {
        steps = steps.saturating_add(1);
        if steps > 10_000 {
            Err(nux_luau_vm::HostError::new("fuzz instruction cap"))
        } else {
            Ok(())
        }
    });
    let _ = vm.sandbox();
    if let Ok(func) = vm.load(b"fuzz", data) {
        let _ = func.call::<(), nux_luau_vm::MultiValue>(&mut vm, ());
    }
    vm.collect();
}

/// Bytecode validator + safe VM execution target: raw bytes -> validate -> load -> run
/// with strict memory and instruction budgets. Must never panic or hang.
pub fn run_luau_bytecode(data: &[u8]) {
    if nux_luau_vm::validate_bytecode(data).is_err() {
        return;
    }
    run_validated_luau_bytecode(data);
}

/// Envelope parser + signature verification target. Must never panic.
pub fn run_luau_envelope_and_verify(data: &[u8]) {
    if let Ok(env) = nux_scripting::envelope::SignedContent::parse(data) {
        if let Some(sig) = env.signature {
            let pk = [0x42u8; nux_script_signature::PUBLIC_KEY_BYTES];
            let ctx = *b"RiveCode";
            let _ = nux_script_signature::verify(sig, env.content, &ctx, &pk);
        }
        let _ = nux_luau_vm::validate_bytecode(env.content);
    }
}

/// Hostile `ScriptVm` target: full host bindings + sandbox + strict budgets.
pub fn run_luau_scriptvm_hostile(data: &[u8]) {
    let limits = nux_scripting::vm::ScriptExecutionLimits::new()
        .with_max_memory_bytes(8 << 20)
        .with_max_host_memory_bytes(8 << 20)
        .with_max_interrupts_per_callback(20_000);
    let Ok(vm) = nux_scripting::vm::ScriptVm::new_with_execution_limits(limits) else {
        return;
    };
    let mut factory = PersistentFactory::new(NullFactory::new());
    if vm.install_render_factory(&mut factory).is_err() || vm.install_rive_globals().is_err() {
        return;
    }
    if let Ok(thread) = vm.load_script_asset_payload("fuzz", data) {
        let _ = vm.execute_module::<nux_scripting::Value>("fuzz", thread);
    }
    let _ = vm.lua().gc_collect();
}

/// Luau source compiler -> validator -> safe VM target.
pub fn run_luau_compile(data: &[u8]) {
    if data.len() > 16 * 1024 {
        return;
    }
    match nux_scripting::luau::compile(data) {
        Ok(bytecode) => {
            nux_luau_vm::validate_bytecode(&bytecode).unwrap_or_else(|err| {
                panic!("Luau compiler produced bytecode rejected by validate_bytecode: {err:?}")
            });
            run_validated_luau_bytecode(&bytecode);
        }
        Err(nux_scripting::luau::Error::SyntaxError { .. }) => {}
        Err(err) => panic!("unexpected internal Luau compiler failure: {err}"),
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

    struct XorShift64(u64);

    impl XorShift64 {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn next_usize(&mut self, bound: usize) -> usize {
            if bound == 0 {
                0
            } else {
                (self.next_u64() as usize) % bound
            }
        }

        fn mutate(&mut self, seed: &[u8], max_len: usize) -> Vec<u8> {
            let mut buf = seed.to_vec();
            let ops = 1 + self.next_usize(4);
            for _ in 0..ops {
                match self.next_usize(6) {
                    0 if !buf.is_empty() => {
                        let idx = self.next_usize(buf.len());
                        let bit = 1u8 << (self.next_u64() & 7);
                        buf[idx] ^= bit;
                    }
                    1 if !buf.is_empty() => {
                        let idx = self.next_usize(buf.len());
                        buf[idx] = self.next_u64() as u8;
                    }
                    2 if buf.len() < max_len => {
                        let idx = self.next_usize(buf.len() + 1);
                        buf.insert(idx, self.next_u64() as u8);
                    }
                    3 if !buf.is_empty() => {
                        let idx = self.next_usize(buf.len());
                        buf.remove(idx);
                    }
                    4 if !buf.is_empty() => {
                        let new_len = self.next_usize(buf.len() + 1);
                        buf.truncate(new_len);
                    }
                    _ if !buf.is_empty() && buf.len() < max_len => {
                        let start = self.next_usize(buf.len());
                        let len = 1 + self.next_usize((buf.len() - start).min(16));
                        let end = (start + len).min(buf.len());
                        let splice = buf[start..end].to_vec();
                        let dst = self.next_usize(buf.len() + 1);
                        let avail = max_len.saturating_sub(buf.len());
                        let take = splice.len().min(avail);
                        buf.splice(dst..dst, splice[..take].iter().copied());
                    }
                    _ => {
                        if buf.len() < max_len {
                            buf.push(self.next_u64() as u8);
                        }
                    }
                }
            }
            buf
        }
    }

    fn read_seed_dir(dir: &Path) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let entries = std::fs::read_dir(dir)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", dir.display()));
        for entry in entries {
            let path = entry.expect("dir entry").path();
            if path.is_file() {
                out.push(
                    std::fs::read(&path)
                        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display())),
                );
            }
        }
        out.sort();
        out
    }

    #[test]
    fn luau_fuzz_targets_survive_deterministic_mutation_smoke() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("seeds");
        let iters: usize = std::env::var("NUXIE_LUAU_FUZZ_SMOKE_ITERS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(128);
        let mut rng = XorShift64(0x9e37_79b9_7f4a_7c15);

        // 1. Luau compiler -> bytecode validator -> VM
        let mut compile_seeds = read_seed_dir(&root.join("fuzz_luau_compile"));
        let valid_compile_seeds: &[&[u8]] = &[
            b"",
            b"\0",
            b"return 1/0, 0/0, -0, 2^1024, -math.huge",
            b"local a = `hi {1 + 2} {true} {nil} {\"x\"}`\nreturn a, #a",
            b"local v = vector.create(1, 2, 3)\nreturn v + v * 2 - vector.create(0/0, 1/0, -1/0)",
            b"local s = 0; for i = 1, 8 do s += bit32.bxor(i, 0xff) end; return s",
            b"local t: { [string]: number } = { a = 1, b = 2 }; return if t.a == 1 then t.b else 0",
            b"local function f(x) return function(y) return x + y end end; return f(3)(4)",
            b"repeat local x = 1 until x == 1; while false do break end",
            b"local a = ((((((((((((((((((((1)))))))))))))))))))) return a",
            b"return \"\xff\\0\\u{10ffff}\\x41\\z  abc\"",
        ];
        let malformed_compile_seeds: &[&[u8]] = &[
            b"\xff\xfe\xfd",
            b"return \"\xff\x00\"",
            b"local = ; end if then else elseif function(",
        ];

        let mut bytecode_seeds = read_seed_dir(&root.join("fuzz_luau_bytecode_run"));
        for &snippet in valid_compile_seeds {
            let bc = nux_scripting::luau::compile(snippet).unwrap_or_else(|err| {
                panic!(
                    "known-good smoke seed failed to compile: {err} (source={:?})",
                    String::from_utf8_lossy(snippet)
                )
            });
            nux_luau_vm::validate_bytecode(&bc).unwrap_or_else(|err| {
                panic!(
                    "known-good smoke seed failed bytecode validation: {err:?} (source={:?})",
                    String::from_utf8_lossy(snippet)
                )
            });
            run_luau_bytecode(&bc);
            bytecode_seeds.push(bc);
            compile_seeds.push(snippet.to_vec());
        }
        for &snippet in malformed_compile_seeds {
            assert!(
                matches!(
                    nux_scripting::luau::compile(snippet),
                    Err(nux_scripting::luau::Error::SyntaxError { .. })
                ),
                "malformed smoke seed must produce SyntaxError, not succeed or panic"
            );
            compile_seeds.push(snippet.to_vec());
        }
        for seed in &compile_seeds {
            run_luau_compile(seed);
        }
        for _ in 0..iters {
            let base = &compile_seeds[rng.next_usize(compile_seeds.len())];
            let mutated = rng.mutate(base, 1024);
            run_luau_compile(&mutated);
        }

        // 2. Luau bytecode validator + VM
        run_luau_bytecode(&[]);
        for b in 0u8..=16 {
            run_luau_bytecode(&[b]);
        }
        for _ in 0..iters {
            let base = &bytecode_seeds[rng.next_usize(bytecode_seeds.len())];
            let mutated = rng.mutate(base, 2048);
            run_luau_bytecode(&mutated);
        }

        // 3. Signed envelope parser + signature verification
        let env_seeds = read_seed_dir(&root.join("fuzz_luau_envelope_and_verify"));
        run_luau_envelope_and_verify(&[]);
        for len in 1..=96 {
            let buf = vec![len as u8; len];
            run_luau_envelope_and_verify(&buf);
        }
        for _ in 0..iters {
            let base = &env_seeds[rng.next_usize(env_seeds.len())];
            let mutated = rng.mutate(base, 2048);
            run_luau_envelope_and_verify(&mutated);
        }

        // 4. Hostile ScriptVm target
        let mut hostile_seeds = read_seed_dir(&root.join("fuzz_luau_scriptvm_hostile"));
        for src in [
            b"while true do end" as &[u8],
            b"local function f() return f() end return f()",
            b"local t = {}; for i = 1, 100000 do t[i] = string.rep('x', 1024) end",
            b"return { init = function() return true end }",
        ] {
            let bc = nux_scripting::luau::compile(src).unwrap_or_else(|err| {
                panic!(
                    "known-good hostile smoke seed failed to compile: {err} (source={:?})",
                    String::from_utf8_lossy(src)
                )
            });
            nux_luau_vm::validate_bytecode(&bc).unwrap_or_else(|err| {
                panic!(
                    "known-good hostile smoke seed failed bytecode validation: {err:?} (source={:?})",
                    String::from_utf8_lossy(src)
                )
            });
            let mut unsigned = vec![0u8];
            unsigned.extend_from_slice(&bc);
            hostile_seeds.push(unsigned);
            hostile_seeds.push(bc);
        }
        run_luau_scriptvm_hostile(&[]);
        for seed in &hostile_seeds {
            run_luau_scriptvm_hostile(seed);
        }
        let hostile_iters = (iters / 2).max(32);
        for _ in 0..hostile_iters {
            let base = &hostile_seeds[rng.next_usize(hostile_seeds.len())];
            let mutated = rng.mutate(base, 2048);
            run_luau_scriptvm_hostile(&mutated);
        }
    }
}
