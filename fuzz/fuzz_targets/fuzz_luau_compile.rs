#![no_main]

//! Luau source compiler -> bytecode validator -> safe VM fuzz target.

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    nuxie_fuzz::run_luau_compile(data);
});
