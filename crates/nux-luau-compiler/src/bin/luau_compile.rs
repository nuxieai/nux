//! Differential-oracle compiler driver: read a `.lua` source file, compile it
//! to Luau bytecode with the *Rust* compiler (default options →
//! optimizationLevel=1/debugLevel=1, same as the C++ `luau-compile --binary`),
//! and write the raw bytecode bytes to stdout. Lets us run the FULL Rust stack
//! (Rust compile → Rust VM) and diff against the C++ compile→run oracle, which
//! exercises the parser/compiler — including Luau type-annotation syntax.

use std::io::{Read, Write};

fn compile_input(src: &[u8]) -> Vec<u8> {
    use nux_luau_compiler::{compile_source_bytes, SafeCompileOptions};

    match compile_source_bytes(src, &SafeCompileOptions::default()) {
        Ok(bytecode) => bytecode,
        Err(message) => {
            let mut blob = Vec::with_capacity(message.len().saturating_add(1));
            blob.push(0);
            blob.extend_from_slice(message.as_bytes());
            blob
        }
    }
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: luau_compile <lua-file>");
    let mut src = Vec::new();
    std::fs::File::open(&path)
        .expect("cannot open source file")
        .read_to_end(&mut src)
        .expect("cannot read source file");

    // mirror the CLI's flag state so compilation decisions match the oracle
    nux_luau_common::set_all_flags(true);

    let bytes = compile_input(&src);
    std::io::stdout()
        .write_all(&bytes)
        .expect("cannot write bytecode");
}
