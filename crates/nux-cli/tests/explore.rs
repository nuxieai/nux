//! CLI tests for `nux test --explore` flags, exit codes, and JSON output.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use nux_cli::{CLEAN, REFUSED, WRONG, run};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nux-cli-explore-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_args(args: &[&str]) -> (i32, String) {
    let os_args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let mut out = Vec::new();
    let code = run(&os_args, &mut out);
    (code, String::from_utf8(out).unwrap())
}

#[test]
fn explore_cli_advisory_strict_truncated_and_invalid_flags() {
    let dir = temp_dir("modes");
    let main_pr = r#"
shape BigOutcome
  a: enum<"a1", "a2", "a3">
  b: enum<"b1", "b2", "b3">

send probe(): BigOutcome  needs client

routes nav
  home "/"

event client opened()

component App
  mutation res: BigOutcome then on_done
  state msg = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action run_probe
    if not pending(res)
      send res = probe()

  action on_done(val: BigOutcome)
    msg = val.a

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(busy=pending(res), msg=msg, go=run_probe)

component Home
  props
    busy: boolean
    msg: string
    go: action

  view
    column
      text msg id="msg"
      button id="go" disabled=busy press=go
        text "Go"
"#;
    let test_pr = r#"
test "probe completes"
  event opened
  tap "go"
  probe answers a="a1" b="b1"
  expect state msg == "a1"
"#;
    fs::write(dir.join("main.pr"), main_pr).unwrap();
    fs::write(dir.join("main.test.pr"), test_pr).unwrap();
    let dir_str = dir.to_str().unwrap();

    // 1. Advisory default: exits 0 even with silent transport failure findings.
    let (code, json_text) = run_args(&["test", dir_str, "--explore", "--json"]);
    assert_eq!(code, CLEAN, "advisory --explore must exit 0:\n{json_text}");
    let parsed: serde_json::Value = serde_json::from_str(&json_text).unwrap();
    let explore = parsed["explore"].as_object().expect("explore JSON object");
    assert!(explore["explored_branches"].as_u64().unwrap() > 0);
    assert!(
        !explore["findings"].as_array().unwrap().is_empty(),
        "expected silent transport failure finding:\n{json_text}"
    );
    assert_eq!(
        explore["findings"][0]["kind"].as_str(),
        Some("silent_transport_failure")
    );
    assert_eq!(explore["findings"][0]["repro_verified"].as_bool(), Some(true));

    // 2. `--strict-explore` exits 1 when findings exist.
    let (code, strict_out) = run_args(&["test", dir_str, "--explore", "--strict-explore"]);
    assert_eq!(code, REFUSED, "--strict-explore must exit 1 on findings:\n{strict_out}");
    assert!(strict_out.contains("silent_transport_failure"));

    // 3. `--fail-on-truncated` exits 1 when enum outcome cap truncates (3x3=9 > 4).
    let (code, trunc_out) = run_args(&[
        "test",
        dir_str,
        "--explore",
        "--fail-on-truncated",
        "--max-enum-outcomes",
        "4",
        "--json",
    ]);
    assert_eq!(code, REFUSED, "--fail-on-truncated must exit 1 when truncated:\n{trunc_out}");
    let parsed_trunc: serde_json::Value = serde_json::from_str(&trunc_out).unwrap();
    assert_eq!(parsed_trunc["explore"]["truncated"].as_bool(), Some(true));
    assert_eq!(
        parsed_trunc["explore"]["stories"][0]["truncation_reason"].as_str(),
        Some("max_enum_outcomes")
    );

    // 4. Invalid flag combinations exit 2 (WRONG).
    let (code, _) = run_args(&["test", dir_str, "--strict-explore"]);
    assert_eq!(code, WRONG, "--strict-explore without --explore must exit 2");
    let (code, _) = run_args(&["test", dir_str, "--explore", "--max-depth", "0"]);
    assert_eq!(code, WRONG, "--max-depth 0 must exit 2");
    let (code, _) = run_args(&["check", dir_str, "--explore"]);
    assert_eq!(code, WRONG, "nux check --explore must exit 2");

    // 5. Passing stories are still explored when another test fails, while exit code stays 1.
    let two_tests = format!(
        "{test_pr}\ntest \"unrelated failure\"\n  event opened\n  expect state msg == \"nope\"\n"
    );
    fs::write(dir.join("main.test.pr"), two_tests).unwrap();
    let (code, mixed_json) = run_args(&["test", dir_str, "--explore", "--json"]);
    assert_eq!(code, REFUSED, "baseline failure must still exit 1:\n{mixed_json}");
    let parsed_mixed: serde_json::Value = serde_json::from_str(&mixed_json).unwrap();
    assert!(
        parsed_mixed["explore"]["findings"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty()),
        "passing story must still be explored when another test fails:\n{mixed_json}"
    );

    // 6. Nested `--root nested/main` places synthetic repro beside nested root.
    let nested_dir = temp_dir("nested");
    fs::create_dir_all(nested_dir.join("nested")).unwrap();
    fs::write(nested_dir.join("nested/main.pr"), main_pr).unwrap();
    fs::write(nested_dir.join("nested/main.test.pr"), test_pr).unwrap();
    let nested_str = nested_dir.to_str().unwrap();
    let (code, nested_json) = run_args(&[
        "test",
        nested_str,
        "--root",
        "nested/main",
        "--explore",
        "--strict-explore",
        "--json",
    ]);
    assert_eq!(
        code, REFUSED,
        "nested --root --strict-explore must find and verify silent failures:\n{nested_json}"
    );
    let parsed_nested: serde_json::Value = serde_json::from_str(&nested_json).unwrap();
    assert!(
        parsed_nested["explore"]["findings"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty()),
        "nested root must emit verified findings:\n{nested_json}"
    );

    let _ = fs::remove_dir_all(&nested_dir);
    let _ = fs::remove_dir_all(&dir);
}
