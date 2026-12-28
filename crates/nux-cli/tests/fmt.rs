#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use nux_cli::{CLEAN, REFUSED, WRONG, run};

fn temp_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "nux-cli-fmt-{name}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn run_args(args: &[&str]) -> (i32, String) {
    let os_args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let mut out = Vec::new();
    let code = run(&os_args, &mut out);
    (code, String::from_utf8(out).expect("utf8 output"))
}

#[test]
fn fmt_check_write_and_json_roundtrip() {
    let dir = temp_dir("roundtrip");
    let file = dir.join("main.pr");
    fs::write(
        &file,
        "component App\n\tstate  count  =  0  \n\n\n\tview\n\t\tbox\n",
    )
    .expect("write fixture");

    let dir_str = dir.to_string_lossy().to_string();

    // 1. `--check --json` flags unformatted file with exit code 1 and does not write.
    let (code, output) = run_args(&["fmt", &dir_str, "--check", "--json"]);
    assert_eq!(code, REFUSED, "expected exit 1 on --check:\n{output}");
    let parsed: serde_json::Value = serde_json::from_str(output.trim()).expect("valid json");
    assert_eq!(parsed["ok"], false);
    assert_eq!(parsed["check"], true);
    assert_eq!(parsed["wrote"], false);
    assert_eq!(parsed["files_changed"], 1);
    assert!(
        fs::read_to_string(&file).expect("read").contains('\t'),
        "--check must not modify file"
    );

    // 2. `nux fmt <dir>` formats in place and exits 0.
    let (code, output) = run_args(&["fmt", &dir_str]);
    assert_eq!(code, CLEAN, "expected exit 0:\n{output}");
    let formatted = fs::read_to_string(&file).expect("read formatted");
    assert_eq!(
        formatted,
        "component App\n  state count = 0\n\n  view\n    box\n"
    );

    // 3. Re-running `--check --json` now exits 0 with zero changes.
    let (code, output) = run_args(&["fmt", &dir_str, "--check", "--json"]);
    assert_eq!(code, CLEAN, "expected exit 0 after format:\n{output}");
    let parsed: serde_json::Value = serde_json::from_str(output.trim()).expect("valid json");
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["files_changed"], 0);

    // 4. Missing path argument exits WRONG (2).
    let (code, _) = run_args(&["fmt"]);
    assert_eq!(code, WRONG);

    let _ = fs::remove_dir_all(&dir);
}
