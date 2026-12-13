#![no_main]

//! Safe Luau VM bytecode validation + execution fuzz target.

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    nuxie_fuzz::run_luau_bytecode(data);
});
