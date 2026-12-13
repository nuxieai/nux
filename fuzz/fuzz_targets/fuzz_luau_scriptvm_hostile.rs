#![no_main]

//! Full `ScriptVm` host-binding fuzz target under tight memory/instruction caps.

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    nuxie_fuzz::run_luau_scriptvm_hostile(data);
});
