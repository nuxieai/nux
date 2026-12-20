//! The C interface's contract with its header and its guards: every
//! exported `extern "C"` function of the crate opens with the panic guard,
//! every callback the engine calls opens with the callback guard and is not
//! exported, every exported `nux_machine_*` function is declared in
//! `include/nux_machine.h` and the header declares no other, and every
//! `NUX_MACHINE_*` constant has the header's value, and the module map the
//! xcframework carries declares `NuxMachineC` over that header alone.
//!
//! The session itself is `nux-machine-session`, which forbids `unsafe`
//! code, so it exports nothing: every export is this crate's.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;

const HEADER: &str = include_str!("../include/nux_machine.h");

/// `scripts/build-xcframework.sh` copies this beside the header into each
/// slice of `NuxMachine.xcframework`.
const MODULE_MAP: &str = include_str!("../include/module.modulemap");

/// Every source file of the crate, by its module name.
const SOURCES: [(&str, &str); 3] = [
    ("lib", include_str!("../src/lib.rs")),
    ("ffi", include_str!("../src/ffi.rs")),
    ("driver", include_str!("../src/driver.rs")),
];

/// The identifier at the start of `text`.
fn ident(text: &str) -> &str {
    let end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(text.len());
    &text[..end]
}

/// The modules `lib.rs` declares, which must be the files above.
#[test]
fn the_sources_listed_are_every_module() {
    let lib = SOURCES[0].1;
    let mut declared: BTreeSet<&str> = lib
        .lines()
        .filter_map(|line| line.trim().strip_prefix("pub mod ").or_else(|| line.trim().strip_prefix("mod ")))
        .map(ident)
        .collect();
    declared.insert("lib");
    let listed: BTreeSet<&str> = SOURCES.iter().map(|(name, _)| *name).collect();
    assert_eq!(declared, listed);
}

/// Each `extern "C"` function of the library, by name, with the start of
/// its body. A module's tests (from its `#[cfg(test)]` on) are not part of
/// the library, and their stand-in writer calls are not read.
fn externs() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut found = Vec::new();
    for (module, source) in SOURCES {
        let source = source.split("#[cfg(test)]").next().unwrap_or(source);
        for (at, _) in source.match_indices("extern \"C\" fn ") {
            let rest = &source[at + "extern \"C\" fn ".len()..];
            let name = ident(rest);
            let body = rest[rest.find('{').expect("a body") + 1..].trim_start();
            found.push((module, name, body));
        }
    }
    found
}

/// The callbacks the engine calls through a driver's table: not exported,
/// each in the driver module.
const CALLBACKS: [&str; 2] = ["drive", "release"];

/// The exported functions: every `extern "C"` function but the callbacks.
fn exports() -> Vec<(&'static str, &'static str, &'static str)> {
    externs().into_iter().filter(|(_, name, _)| !CALLBACKS.contains(name)).collect()
}

#[test]
fn every_extern_c_function_opens_with_a_guard() {
    let found = externs();
    assert!(found.len() >= 28, "found only {} functions", found.len());
    for (module, name, body) in found {
        if CALLBACKS.contains(&name) {
            assert_eq!(module, "driver", "the callback `{name}` is outside the driver module");
            assert!(body.starts_with("callback_guard("), "`{name}` does not open with the callback guard");
        } else {
            assert_eq!(module, "ffi", "`{name}` is outside the ffi module");
            assert!(body.starts_with("ffi_guard("), "`{name}` does not open with the panic guard");
        }
    }
    // Every callback is there, and none is exported.
    let driver = SOURCES[2].1;
    for name in CALLBACKS {
        assert!(driver.contains(&format!("unsafe extern \"C\" fn {name}(")), "no callback `{name}`");
    }
    assert!(!driver.contains("no_mangle"), "the driver module exports a function");
}

/// The exports that deliver something to the machine, which the header
/// says replace the session's rows.
const DELIVERING: [&str; 25] = [
    "nux_machine_start",
    "nux_machine_resume",
    "nux_machine_closed",
    "nux_machine_web_surface_resume",
    "nux_machine_web_surface_cancel",
    "nux_machine_reply",
    "nux_machine_reply_json",
    "nux_machine_wake",
    "nux_machine_presence",
    "nux_machine_clear",
    "nux_machine_online",
    "nux_machine_set_resource",
    "nux_machine_set_resource_json",
    "nux_machine_clock",
    "nux_machine_environment",
    "nux_machine_place",
    "nux_machine_host_fault",
    "nux_machine_taken",
    "nux_machine_taken_number",
    "nux_machine_answer",
    "nux_machine_asked",
    "nux_machine_copy",
    "nux_machine_scene_swipe",
    "nux_machine_scene_press",
    "nux_machine_scene_video_event",
];

#[test]
fn every_delivering_export_clears_the_rows_before_it_reads_an_argument() {
    let found = exports();
    for name in DELIVERING {
        let (_, _, body) = found.iter().find(|(_, found, _)| *found == name).unwrap_or_else(|| panic!("`{name}` is not exported"));
        let inner = body.strip_prefix("ffi_guard(||").expect("the panic guard").trim_start();
        let inner = inner.strip_prefix('{').unwrap_or(inner).trim_start();
        assert!(inner.starts_with("delivering(session,"), "`{name}` does not open with `delivering`");
    }
    // Nothing else in the interface begins a delivery.
    assert_eq!(SOURCES[1].1.matches(".delivery()").count(), 1, "a delivery begun outside `delivering`");
}

#[test]
fn the_header_declares_every_export_and_nothing_else() {
    let found = exports();
    let exported: BTreeSet<&str> = found.iter().map(|(_, name, _)| *name).collect();
    assert_eq!(exported.len(), found.len(), "a name exported twice");
    assert!(exported.iter().all(|name| name.starts_with("nux_machine_")), "{exported:?}");
    let ffi = SOURCES[1].1;
    assert_eq!(ffi.matches("#[unsafe(no_mangle)]").count(), found.len(), "an export with a mangled name");
    assert_eq!(ffi.matches("pub unsafe extern \"C\" fn ").count(), found.len(), "an extern that is not public");
    let declared: BTreeSet<&str> = HEADER
        .match_indices("uint32_t nux_machine_")
        .map(|(at, _)| ident(&HEADER[at + "uint32_t ".len()..]))
        .collect();
    assert_eq!(declared, exported);
    assert_eq!(HEADER.matches("uint32_t nux_machine_").count(), declared.len(), "a declaration twice");
}

/// `pub const NUX_MACHINE_X: u32 = N;` lines.
fn rust_constants(text: &str) -> BTreeMap<&str, u32> {
    let mut found = BTreeMap::new();
    for line in text.lines().map(str::trim) {
        let Some(line) = line.strip_prefix("pub const ").filter(|line| line.starts_with("NUX_MACHINE_")) else {
            continue;
        };
        let (name, rest) = line.split_once(':').expect("a type");
        let value = rest.split_once('=').expect("a value").1.trim().trim_end_matches(';');
        assert!(found.insert(name.trim(), value.parse().expect("a number")).is_none(), "{name} twice");
    }
    found
}

/// `NUX_MACHINE_X = N,` lines of the header's enums.
fn header_constants(text: &str) -> BTreeMap<&str, u32> {
    let mut found = BTreeMap::new();
    for line in text.lines().map(str::trim).filter(|line| line.starts_with("NUX_MACHINE_")) {
        let (name, value) = line.split_once('=').expect("a value");
        let value = value.trim().trim_end_matches(',');
        assert!(found.insert(name.trim(), value.parse().expect("a number")).is_none(), "{name} twice");
    }
    found
}

#[test]
fn the_module_map_declares_nux_machine_c_over_the_header_alone() {
    let lines: Vec<&str> = MODULE_MAP.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("//")).collect();
    assert_eq!(lines.first().copied(), Some("module NuxMachineC {"), "{MODULE_MAP}");
    assert_eq!(lines.last().copied(), Some("}"), "{MODULE_MAP}");
    // One module, no submodules, no umbrella directory pulling in more.
    assert_eq!(lines.iter().filter(|line| line.contains("module ")).count(), 1, "{MODULE_MAP}");
    assert!(!MODULE_MAP.contains("umbrella"), "{MODULE_MAP}");
    let headers: Vec<&str> = lines.iter().filter_map(|line| line.strip_prefix("header ")).collect();
    // The one header is the file this test reads as HEADER.
    assert_eq!(headers, ["\"nux_machine.h\""], "{MODULE_MAP}");
}

#[test]
fn every_constant_has_the_headers_value() {
    let rust = rust_constants(SOURCES[1].1);
    assert!(rust.len() >= 47, "found {} constants", rust.len());
    assert_eq!(rust, header_constants(HEADER));
}

/// The writer calls the struct `NuxMachineSceneWriterCalls` holds, by name,
/// in the order the Rust struct in `driver.rs` declares them.
fn rust_writer_calls() -> Vec<&'static str> {
    let driver = SOURCES[2].1;
    let start = driver.find("pub struct NuxMachineSceneWriterCalls {").expect("the table") + "pub struct NuxMachineSceneWriterCalls {".len();
    let body = &driver[start..start + driver[start..].find("\n}").expect("its end")];
    body.lines().filter_map(|line| line.trim().strip_prefix("pub ")).map(ident).collect()
}

/// The same, in the order the header's `typedef struct
/// NuxMachineSceneWriterCalls` declares them.
fn header_writer_calls() -> Vec<&'static str> {
    let start = HEADER.find("typedef struct NuxMachineSceneWriterCalls {").expect("the table");
    let end = start + HEADER[start..].find("} NuxMachineSceneWriterCalls;").expect("its end");
    let table = &HEADER[start..end];
    table.match_indices("(*").map(|(at, _)| ident(&table[at + 2..])).collect()
}

/// The header's writer table is the crate's, call by call, in one order:
/// the twelve engine writer functions, `apply_commands` last, after
/// `set_row_input_number`, and the header's comment counts twelve.
#[test]
fn the_header_declares_the_twelve_writer_calls_in_the_crates_order() {
    let ours = rust_writer_calls();
    assert_eq!(ours.len(), 12, "{ours:?}");
    assert_eq!(ours[8..], ["move_row", "mount_row_from", "set_row_input_number", "apply_commands"]);
    assert_eq!(header_writer_calls(), ours);
    assert!(HEADER.contains("The engine's twelve scene writer functions"));
    assert!(HEADER.contains("`apply_commands` after `set_row_input_number`"));
}
