#![no_main]

//! Signed-content envelope + signature verification fuzz target.

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    nuxie_fuzz::run_luau_envelope_and_verify(data);
});
