//! CLI tests for `nux diff <before> <after> [--json]`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use nux_cli::{CLEAN, REFUSED, WRONG, run};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nux-cli-diff-{name}-{}-{:?}",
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
fn nux_diff_cli_reports_semantic_deltas_in_text_and_json() {
    let before_dir = temp_dir("before");
    let after_dir = temp_dir("after");

    let before_pr = r#"
use product from "nux/store"

routes nav
  paywall "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly.v1")
  state tapped = false

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action tap_cta
    tapped = true

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(go=tap_cta)

component Paywall
  props
    go: action

  view
    button id="buy" press=go
      text "Continue"
"#;
    let after_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly.v2")
  mutation order: Purchase then on_done
  state tapped = false

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action tap_cta
    tapped = true
    send order = purchase(yearly)

  action on_done(result: Purchase)
    tapped = false

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(go=tap_cta)

component Paywall
  props
    go: action

  view
    button id="buy" press=go
      text "Continue"
"#;

    fs::write(before_dir.join("main.pr"), before_pr).unwrap();
    fs::write(after_dir.join("main.pr"), after_pr).unwrap();
    let before_s = before_dir.to_str().unwrap();
    let after_s = after_dir.to_str().unwrap();

    // 1. JSON output
    let (code, json_out) = run_args(&["diff", before_s, after_s, "--json"]);
    assert_eq!(code, CLEAN, "nux diff --json failed:\n{json_out}");
    let parsed: serde_json::Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(parsed["empty"].as_bool(), Some(false));
    let entries = parsed["entries"].as_array().unwrap();
    assert!(
        entries
            .iter()
            .any(|e| e["key"].as_str() == Some("view:paywall::#buy::press")),
        "expected #buy::press entry:\n{json_out}"
    );
    assert!(
        entries
            .iter()
            .any(|e| e["key"].as_str() == Some("resource:yearly")),
        "expected resource:yearly entry:\n{json_out}"
    );

    // 2. Text output
    let (code, text_out) = run_args(&["diff", before_s, after_s]);
    assert_eq!(code, CLEAN, "nux diff text failed:\n{text_out}");
    assert!(text_out.contains("nux/store.purchase"), "{text_out}");
    assert!(text_out.contains("resource yearly"), "{text_out}");

    // 3. Identical folders produce empty diff
    let (code, same_json) = run_args(&["diff", before_s, before_s, "--json"]);
    assert_eq!(code, CLEAN);
    let parsed_same: serde_json::Value = serde_json::from_str(&same_json).unwrap();
    assert_eq!(parsed_same["empty"].as_bool(), Some(true));

    // 4. Missing folder argument exits 2 (WRONG)
    let (code, _) = run_args(&["diff", before_s]);
    assert_eq!(code, WRONG);

    // 5. Invalid syntax in after folder exits 1 (REFUSED)
    fs::write(after_dir.join("main.pr"), "component Broken\n  not valid syntax ???\n").unwrap();
    let (code, _) = run_args(&["diff", before_s, after_s]);
    assert_eq!(code, REFUSED);

    let _ = fs::remove_dir_all(&before_dir);
    let _ = fs::remove_dir_all(&after_dir);
}
