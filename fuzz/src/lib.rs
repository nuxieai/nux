//! Shared drivers for the negative-input fuzz targets.
//!
//! Every target deliberately swallows recoverable `Result`/`Option` errors.
//! The *only* invariant a fuzz target enforces is panic-freedom and bounded
//! resource/step consumption: the runtime ships inside customer apps under
//! `panic = "abort"`, so a reachable panic or hang is a host-app kill.

use nux_render_api::{NullFactory, PersistentFactory};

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
