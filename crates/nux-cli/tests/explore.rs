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
    assert_eq!(explore["findings"][0]["severity"].as_str(), Some("error"));
    assert_eq!(
        explore["findings"][0]["category"].as_str(),
        Some("silent_mutation_failure")
    );
    assert_eq!(
        explore["findings"][0]["trigger"].as_str(),
        Some("user_action")
    );
    assert_eq!(
        explore["findings"][0]["codes"],
        serde_json::json!(["offline", "timeout"])
    );
    assert_eq!(explore["counts"]["error"].as_u64(), Some(1));
    assert_eq!(explore["counts"]["warning"].as_u64(), Some(0));
    assert_eq!(explore["counts"]["info"].as_u64(), Some(0));
    assert_eq!(explore["stories"][0]["counts"]["error"].as_u64(), Some(1));
    assert_eq!(explore["findings"][0]["repro_verified"].as_bool(), Some(true));

    // 2. `--strict-explore` exits 1 when findings exist.
    let (code, strict_out) = run_args(&["test", dir_str, "--explore", "--strict-explore"]);
    assert_eq!(code, REFUSED, "--strict-explore must exit 1 on findings:\n{strict_out}");
    assert!(strict_out.contains("error:silent_mutation_failure"));
    assert!(strict_out.contains("1 error, 0 warnings, 0 advisories"));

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

#[test]
fn explore_cli_min_severity_and_only_mutations_flags() {
    // 1. Quiet background read (info advisory only):
    //    - default `--strict-explore` (--min-severity warning) exits 0
    //    - `--strict-explore --min-severity info` exits 1 with full repro
    //    - `--only-mutations` reports zero findings
    let info_dir = temp_dir("info-only");
    let info_main = r#"
use product from "nux/store"

routes nav
  offer "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  state chosen = false
  derive price = yearly.price == "" ? "$49.99" : yearly.price

  on opened
    open

  action open
    nav = push(nav, path("offer"))

  action pick
    chosen = true

  view
    for e in stack(nav) key=e.id
      if e.name == "offer"
        Offer(price=price, pick=pick)

component Offer
  props
    price: string
    pick: action

  view
    column
      text price id="price"
      button id="pick" press=pick
        text "Continue"
"#;
    let info_test = r#"
test "offer loads"
  event opened
  product answers id="app.yearly" title="Yearly" price="$59.99" period="year" per_month="$4.99" owned=false offer=none offer_period=none offer_units=none offer_periods=none offer_price=none offer_eligible=none
  expect text "price" == "$59.99"
"#;
    fs::write(info_dir.join("main.pr"), info_main).unwrap();
    fs::write(info_dir.join("main.test.pr"), info_test).unwrap();
    let info_str = info_dir.to_str().unwrap();

    let (code, default_strict) = run_args(&["test", info_str, "--explore", "--strict-explore"]);
    assert_eq!(
        code, CLEAN,
        "info-only advisory must NOT fail default --strict-explore:\n{default_strict}"
    );
    assert!(default_strict.contains("0 errors, 0 warnings, 1 advisory"));
    assert!(default_strict.contains("below --min-severity warning"));
    assert!(!default_strict.contains("test \"explore:"));

    let (code, info_strict) = run_args(&[
        "test",
        info_str,
        "--explore",
        "--strict-explore",
        "--min-severity",
        "info",
    ]);
    assert_eq!(
        code, REFUSED,
        "--min-severity info --strict-explore must exit 1 on info advisory:\n{info_strict}"
    );
    assert!(info_strict.contains("[info:quiet_background_read]"));
    assert!(info_strict.contains("test \"explore:"));

    let (code, only_mut_json) =
        run_args(&["test", info_str, "--explore", "--only-mutations", "--json"]);
    assert_eq!(code, CLEAN, "--only-mutations must exit 0:\n{only_mut_json}");
    let parsed_mut: serde_json::Value = serde_json::from_str(&only_mut_json).unwrap();
    assert_eq!(parsed_mut["explore"]["counts"]["info"].as_u64(), Some(0));
    assert!(parsed_mut["explore"]["findings"].as_array().unwrap().is_empty());

    // 2. Blocking initial read (warning, no error):
    //    - default `--strict-explore` (--min-severity warning) exits 1
    //    - `--strict-explore --min-severity error` exits 0
    //    - `--strict-explore --only-mutations` exits 0
    let warn_dir = temp_dir("warn-only");
    let warn_main = r#"
shape Profile
  name: string

source load_profile(): Profile  needs client

routes nav
  home "/"

event client opened()

component App
  resource profile = load_profile()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(name=profile.name)

component Home
  props
    name: string

  view
    column
      text name id="name"
"#;
    let warn_test = r#"
test "home route opens"
  event opened
  expect route home
"#;
    fs::write(warn_dir.join("main.pr"), warn_main).unwrap();
    fs::write(warn_dir.join("main.test.pr"), warn_test).unwrap();
    let warn_str = warn_dir.to_str().unwrap();

    let (code, warn_strict) = run_args(&["test", warn_str, "--explore", "--strict-explore"]);
    assert_eq!(
        code, REFUSED,
        "blocking read warning must fail default --strict-explore:\n{warn_strict}"
    );
    assert!(warn_strict.contains("[warning:blocking_read_failure]"));

    let (code, err_strict) = run_args(&[
        "test",
        warn_str,
        "--explore",
        "--strict-explore",
        "--min-severity",
        "error",
    ]);
    assert_eq!(
        code, CLEAN,
        "--min-severity error --strict-explore must exit 0 when only warning exists:\n{err_strict}"
    );
    assert!(err_strict.contains("below --min-severity error"));

    let (code, only_mut_strict) = run_args(&[
        "test",
        warn_str,
        "--explore",
        "--strict-explore",
        "--only-mutations",
    ]);
    assert_eq!(
        code, CLEAN,
        "--only-mutations --strict-explore must skip blocking reads:\n{only_mut_strict}"
    );

    // 3. Invalid flag combinations exit 2 (WRONG).
    let (code, _) = run_args(&["test", warn_str, "--min-severity", "warning"]);
    assert_eq!(code, WRONG, "--min-severity without --explore must exit 2");
    let (code, _) = run_args(&["test", warn_str, "--only-mutations"]);
    assert_eq!(code, WRONG, "--only-mutations without --explore must exit 2");
    let (code, _) = run_args(&["test", warn_str, "--explore", "--min-severity", "critical"]);
    assert_eq!(code, WRONG, "invalid --min-severity value must exit 2");

    let _ = fs::remove_dir_all(&warn_dir);
    let _ = fs::remove_dir_all(&info_dir);
}

#[test]
fn check_full_json_unified_report_blocking_formatting_explore_takes_and_against() {
    // 1. Invalid source: compile fails -> stories/takes/explore/diff are "blocked",
    //    while format STILL runs in memory without modifying disk.
    let bad_dir = temp_dir("full-bad");
    let bad_src = "component App\n  state x   =   unknown_var\n";
    fs::write(bad_dir.join("main.pr"), bad_src).unwrap();
    let bad_str = bad_dir.to_str().unwrap();

    let (code, bad_out) = run_args(&["check", bad_str, "--full", "--json"]);
    assert_eq!(code, REFUSED, "invalid source under --full must exit 1:\n{bad_out}");
    let bad_json: serde_json::Value = serde_json::from_str(&bad_out).expect("valid JSON");
    assert_eq!(bad_json["report_version"].as_u64(), Some(1));
    assert_eq!(bad_json["plan_format_version"].as_u64(), Some(u64::from(primer_plan::PLAN_FORMAT_VERSION)));
    assert_eq!(bad_json["input_digest"].as_str().map(str::len), Some(64));
    assert_eq!(bad_json["ok"].as_bool(), Some(false));
    assert_eq!(bad_json["exit_code"].as_i64(), Some(1));
    assert_eq!(bad_json["stages"]["compile"]["status"].as_str(), Some("failed"));
    assert_eq!(bad_json["stages"]["format"]["status"].as_str(), Some("failed"));
    assert_eq!(bad_json["stages"]["format"]["files_scanned"].as_u64(), Some(1));
    assert_eq!(bad_json["stages"]["stories"]["status"].as_str(), Some("blocked"));
    assert_eq!(bad_json["stages"]["takes"]["status"].as_str(), Some("blocked"));
    assert_eq!(bad_json["stages"]["explore"]["status"].as_str(), Some("blocked"));
    assert_eq!(bad_json["stages"]["diff"]["status"].as_str(), Some("blocked"));
    assert!(bad_json["advisories"]["independent_server_reads"].is_array());
    assert_eq!(
        fs::read_to_string(bad_dir.join("main.pr")).unwrap(),
        bad_src,
        "--full must never write to disk"
    );

    // 2. Green program with 1 story + 1 take + explore finding (silent mutation failure).
    let base_main = "\
shape Reply
  ok: boolean

send ping(): Reply  needs client

routes nav
  home \"/\"

event client opened()

component App
  mutation res: Reply then on_done
  state done = false

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action go
    if not pending(res)
      send res = ping()

  action on_done(r: Reply)
    done = r.ok

  view
    for e in stack(nav) key=e.id
      Home(busy=pending(res), done=done, go=go)

component Home
  props
    busy: boolean
    done: boolean
    go: action

  view
    column
      text `${done ? \"yes\" : \"no\"}` id=\"done\"
      button id=\"go\" disabled=busy press=go
        text \"Go\"

take opening
  event opened
  expect route home
";
    let base_test = "\
test \"ping succeeds\"
  event opened
  tap \"go\"
  ping answers ok=true
  expect state done == true
";
    // Format canonically first so format stage is clean.
    let fmt_main = primer_fmt::format_source(base_main);
    let fmt_test = primer_fmt::format_source(base_test);

    let app_dir = temp_dir("full-green");
    fs::write(app_dir.join("main.pr"), &fmt_main).unwrap();
    fs::write(app_dir.join("main.test.pr"), &fmt_test).unwrap();
    let app_str = app_dir.to_str().unwrap();

    // 2a. Default strictness: explore finds silent_transport_failure, but exit is 0!
    //     Stories and takes are strictly partitioned (1 story + 1 take, never double-counted).
    let (code, green_out) = run_args(&["check", app_str, "--full", "--json"]);
    assert_eq!(code, CLEAN, "default --full must exit 0 on explore-only findings:\n{green_out}");
    let green_json: serde_json::Value = serde_json::from_str(&green_out).expect("valid JSON");
    assert_eq!(green_json["ok"].as_bool(), Some(true));
    assert_eq!(green_json["exit_code"].as_i64(), Some(0));
    assert_eq!(green_json["strictness"].as_str(), Some("default"));
    assert_eq!(green_json["stages"]["compile"]["status"].as_str(), Some("clean"));
    assert_eq!(green_json["stages"]["format"]["status"].as_str(), Some("clean"));
    assert_eq!(green_json["stages"]["stories"]["status"].as_str(), Some("clean"));
    assert_eq!(green_json["stages"]["stories"]["total"].as_u64(), Some(1));
    assert_eq!(green_json["stages"]["stories"]["passed"].as_u64(), Some(1));
    assert_eq!(green_json["stages"]["takes"]["status"].as_str(), Some("clean"));
    assert_eq!(green_json["stages"]["takes"]["total"].as_u64(), Some(1));
    assert_eq!(green_json["stages"]["takes"]["passed"].as_u64(), Some(1));
    assert_eq!(green_json["stages"]["diff"]["status"].as_str(), Some("omitted"));
    assert!(
        !green_json["stages"]["explore"]["findings"].as_array().unwrap().is_empty(),
        "expected explore finding:\n{green_out}"
    );
    assert!(
        !green_json["stages"]["explore"]["grouped_findings"].as_array().unwrap().is_empty(),
        "expected grouped_findings:\n{green_out}"
    );

    // 2b. `--fail-on-explore` turns explore findings into exit 1.
    let (code, strict_out) = run_args(&["check", app_str, "--full", "--fail-on-explore", "--json"]);
    assert_eq!(code, REFUSED, "--fail-on-explore must exit 1:\n{strict_out}");
    let strict_json: serde_json::Value = serde_json::from_str(&strict_out).expect("valid JSON");
    assert_eq!(strict_json["strictness"].as_str(), Some("fail-on-explore"));
    assert_eq!(strict_json["ok"].as_bool(), Some(false));
    assert_eq!(strict_json["stages"]["explore"]["status"].as_str(), Some("failed"));

    // 2c. `--max-branches 1` triggers truncated explore status.
    let (code, trunc_out) = run_args(&["check", app_str, "--full", "--max-branches", "1", "--json"]);
    assert_eq!(code, CLEAN, "default strictness with truncated explore exits 0:\n{trunc_out}");
    let trunc_json: serde_json::Value = serde_json::from_str(&trunc_out).expect("valid JSON");
    assert_eq!(trunc_json["stages"]["explore"]["status"].as_str(), Some("truncated"));
    assert_eq!(trunc_json["stages"]["explore"]["truncated"].as_bool(), Some(true));

    // 3. Unformatted source fails `format` stage with exit 1 while leaving disk untouched.
    let unfmt_dir = temp_dir("full-unfmt");
    let unfmt_src = fmt_main.replace("  state done = false", "  state done   =   false");
    fs::write(unfmt_dir.join("main.pr"), &unfmt_src).unwrap();
    fs::write(unfmt_dir.join("main.test.pr"), &fmt_test).unwrap();
    let unfmt_str = unfmt_dir.to_str().unwrap();

    let (code, unfmt_out) = run_args(&["check", unfmt_str, "--full", "--json"]);
    assert_eq!(code, REFUSED, "unformatted source under --full must exit 1:\n{unfmt_out}");
    let unfmt_json: serde_json::Value = serde_json::from_str(&unfmt_out).expect("valid JSON");
    assert_eq!(unfmt_json["stages"]["compile"]["status"].as_str(), Some("clean"));
    assert_eq!(unfmt_json["stages"]["format"]["status"].as_str(), Some("failed"));
    assert_eq!(unfmt_json["stages"]["format"]["files_changed"].as_u64(), Some(1));
    assert_eq!(
        fs::read_to_string(unfmt_dir.join("main.pr")).unwrap(),
        unfmt_src,
        "--full format check must be strictly read-only"
    );

    // 4. `--against <baseline>` cases:
    // 4a. Missing baseline -> diff.status == "failed", exit 2.
    let missing_path = app_dir.join("does-not-exist-baseline");
    let (code, miss_out) = run_args(&[
        "check",
        app_str,
        "--full",
        "--against",
        missing_path.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(code, WRONG, "missing --against baseline must exit 2:\n{miss_out}");
    let miss_json: serde_json::Value = serde_json::from_str(&miss_out).expect("valid JSON");
    assert_eq!(miss_json["stages"]["diff"]["status"].as_str(), Some("failed"));
    assert_eq!(miss_json["stages"]["diff"]["error"]["kind"].as_str(), Some("command"));
    assert_eq!(miss_json["exit_code"].as_i64(), Some(2));

    // 4b. Uncompilable baseline -> diff.status == "failed", exit 1.
    let (code, bad_base_out) = run_args(&[
        "check",
        app_str,
        "--full",
        "--against",
        bad_str,
        "--json",
    ]);
    assert_eq!(code, REFUSED, "uncompilable --against baseline must exit 1:\n{bad_base_out}");
    let bad_base_json: serde_json::Value = serde_json::from_str(&bad_base_out).expect("valid JSON");
    assert_eq!(bad_base_json["stages"]["diff"]["status"].as_str(), Some("failed"));
    assert_eq!(bad_base_json["stages"]["diff"]["error"]["kind"].as_str(), Some("compile_refused"));

    // 4c. Identical baseline -> diff.status == "clean".
    let (code, same_out) = run_args(&[
        "check",
        app_str,
        "--full",
        "--against",
        app_str,
        "--json",
    ]);
    assert_eq!(code, CLEAN, "identical baseline must exit 0:\n{same_out}");
    let same_json: serde_json::Value = serde_json::from_str(&same_out).expect("valid JSON");
    assert_eq!(same_json["stages"]["diff"]["status"].as_str(), Some("clean"));

    // 4d. Changed capability baseline -> diff.status == "changed" with semantic_diff entries!
    let base_v1_dir = temp_dir("full-base-v1");
    let v1_main = primer_fmt::format_source(
        "\
routes nav
  home \"/\"

event client opened()

component App
  state done = false

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action go
    done = true

  view
    for e in stack(nav) key=e.id
      Home(busy=false, done=done, go=go)

component Home
  props
    busy: boolean
    done: boolean
    go: action

  view
    column
      text `${done ? \"yes\" : \"no\"}` id=\"done\"
      button id=\"go\" disabled=busy press=go
        text \"Go\"
",
    );
    fs::write(base_v1_dir.join("main.pr"), &v1_main).unwrap();
    let (code, chg_out) = run_args(&[
        "check",
        app_str,
        "--full",
        "--against",
        base_v1_dir.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(code, CLEAN, "changed capability diff exits 0:\n{chg_out}");
    let chg_json: serde_json::Value = serde_json::from_str(&chg_out).expect("valid JSON");
    assert_eq!(chg_json["stages"]["diff"]["status"].as_str(), Some("changed"));
    assert!(
        !chg_json["stages"]["diff"]["semantic_diff"]["entries"]
            .as_array()
            .unwrap()
            .is_empty(),
        "expected changed semantic_diff entries:\n{chg_out}"
    );

    // 4e. Baseline that type-checks cleanly but fails plan emission (`limit.per_run`: >64 sends in one action)
    //     must fail the `diff` stage with `compile_refused` and exit 1!
    let emit_fail_base_dir = temp_dir("full-base-emit-fail");
    let many_sends = "    ping()\n".repeat(65);
    let emit_fail_src = format!(
        "\
send ping()  needs client

routes nav
  home \"/\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))
{many_sends}
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
"
    );
    fs::write(emit_fail_base_dir.join("main.pr"), &emit_fail_src).unwrap();
    let (code, emit_base_out) = run_args(&[
        "check",
        app_str,
        "--full",
        "--against",
        emit_fail_base_dir.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        code, REFUSED,
        "emission-failing --against baseline must exit 1:\n{emit_base_out}"
    );
    let emit_base_json: serde_json::Value =
        serde_json::from_str(&emit_base_out).expect("valid JSON");
    assert_eq!(
        emit_base_json["stages"]["diff"]["status"].as_str(),
        Some("failed")
    );
    assert_eq!(
        emit_base_json["stages"]["diff"]["error"]["kind"].as_str(),
        Some("compile_refused")
    );
    assert_eq!(
        emit_base_json["stages"]["diff"]["error"]["refused"]["refusals"][0]["id"].as_str(),
        Some("limit.per_run"),
        "expected limit.per_run refusal on emission-failing baseline:\n{emit_base_out}"
    );

    // 5. Orphan flags without `--full` exit 2, and default `nux check --json` stays unchanged.
    let (code, _) = run_args(&["check", app_str, "--against", app_str]);
    assert_eq!(code, WRONG, "--against without --full must exit 2");
    let (code, _) = run_args(&["check", app_str, "--fail-on-explore"]);
    assert_eq!(code, WRONG, "--fail-on-explore without --full must exit 2");

    let (code, plain_out) = run_args(&["check", app_str, "--json"]);
    assert_eq!(code, CLEAN, "plain nux check --json must remain unchanged:\n{plain_out}");
    let plain_json: serde_json::Value = serde_json::from_str(&plain_out).expect("valid JSON");
    assert!(plain_json.get("report_version").is_none(), "plain check JSON must stay legacy schema");
    assert_eq!(plain_json["stage"].as_str(), Some("written"));

    let _ = fs::remove_dir_all(&bad_dir);
    let _ = fs::remove_dir_all(&app_dir);
    let _ = fs::remove_dir_all(&unfmt_dir);
    let _ = fs::remove_dir_all(&base_v1_dir);
    let _ = fs::remove_dir_all(&emit_fail_base_dir);
}

#[test]
fn nux_check_full_json_wires_wave_d_server_reads_and_wave_c1a_coverage_gaps_and_groups() {
    let dir = temp_dir("full-phase1-seams");
    let main_src = primer_fmt::format_source(
        "\
shape Profile
  name: string

shape Billing
  plan: string

shape SyncResult
  summary: string

source fetch_profile(): Profile  needs server
source fetch_billing(): Billing  needs server

send sync_all(): SyncResult  needs server
  let p = fetch_profile()
  let b = fetch_billing()
  SyncResult(summary=`${p.name}:${b.plan}`)

routes nav
  home \"/\"

event client opened()

component App
  state armed = false  persist
  state reminded = false  persist
  mutation synced: SyncResult

  on opened
    open

  task remind  when armed and not reminded
    after(10m, mark_reminded)

  action open
    armed = true
    nav = push(nav, path(\"home\"))

  action trigger_sync
    send synced = sync_all()

  action mark_reminded
    reminded = true

  view
    for e in stack(nav) key=e.id
      Home(busy=pending(synced), go=trigger_sync)

component Home
  props
    busy: boolean
    go: action

  view
    button id=\"sync\" disabled=busy press=go
      text \"Sync\"
",
    );
    let test_src = primer_fmt::format_source(
        "\
test \"syncs without waiting for reminder task\"
  event opened
  expect route home
  tap \"sync\"
  sync_all answers summary=\"ada:pro\"
",
    );
    fs::write(dir.join("main.pr"), &main_src).unwrap();
    fs::write(dir.join("main.test.pr"), &test_src).unwrap();
    let dir_str = dir.to_str().unwrap();

    // 1. `nux check --full --json` surfaces BOTH Wave D `advisories.independent_server_reads`
    //    AND Wave C1a `advisories.coverage_gaps`, `stages.explore.coverage_gaps`, and `stages.explore.groups`!
    let (code, full_out) = run_args(&["check", dir_str, "--full", "--json"]);
    assert_eq!(code, CLEAN, "expected exit 0 under default strictness:\n{full_out}");
    let full_json: serde_json::Value = serde_json::from_str(&full_out).expect("valid JSON");

    // Wave D seam: `advisories.independent_server_reads` populated from `Built::server_read_advisories`.
    let server_reads = full_json["advisories"]["independent_server_reads"]
        .as_array()
        .expect("advisories.independent_server_reads array");
    assert_eq!(server_reads.len(), 1, "expected 1 independent server read group:\n{full_out}");
    assert_eq!(server_reads[0]["container_name"].as_str(), Some("sync_all"));
    assert_eq!(server_reads[0]["file"].as_str(), Some("main.pr"));
    assert_eq!(
        server_reads[0]["eligible_for_future_parallelism"].as_bool(),
        Some(true)
    );

    // Wave C1a seam (default budget): `stages.explore.groups` populated with causal finding groups,
    // and armed task `remind` fires during virtual-clock exploration (so no coverage gap here).
    let groups = full_json["stages"]["explore"]["groups"]
        .as_array()
        .expect("stages.explore.groups array");
    assert!(!groups.is_empty(), "expected causal explore groups:\n{full_out}");
    assert!(groups[0]["entry_point"].is_string(), "{groups:?}");
    assert!(groups[0]["repros"].as_array().is_some_and(|r| !r.is_empty()), "{groups:?}");

    // Wave C1a seam (tight budget `--max-branches 2`): armed task `remind` does not fire before
    // budget exhaustion, so BOTH `advisories.coverage_gaps` AND `stages.explore.coverage_gaps`
    // report structured `unfired_armed_task` for `remind` (with `due_ms: 600000`).
    let (tight_code, tight_out) =
        run_args(&["check", dir_str, "--full", "--json", "--max-branches", "2"]);
    assert_eq!(tight_code, CLEAN, "expected exit 0 under default strictness:\n{tight_out}");
    let tight_json: serde_json::Value = serde_json::from_str(&tight_out).expect("valid JSON");
    assert_eq!(tight_json["stages"]["explore"]["truncated"].as_bool(), Some(true));
    let adv_gaps = tight_json["advisories"]["coverage_gaps"]
        .as_array()
        .expect("advisories.coverage_gaps array");
    let exp_gaps = tight_json["stages"]["explore"]["coverage_gaps"]
        .as_array()
        .expect("stages.explore.coverage_gaps array");
    assert!(!adv_gaps.is_empty(), "expected coverage_gaps for unfired armed task `remind`:\n{tight_out}");
    assert_eq!(adv_gaps, exp_gaps, "advisories.coverage_gaps must match stages.explore.coverage_gaps");
    assert!(
        adv_gaps.iter().any(|g| {
            g["task"].as_str() == Some("remind")
                && g["kind"].as_str() == Some("unfired_armed_task")
                && g["due_ms"].as_u64() == Some(600_000)
        }),
        "expected task `remind` (unfired_armed_task, due_ms=600000) in coverage_gaps: {adv_gaps:?}"
    );

    // 2. Non-`--full` `nux check --advisories --json` still works cleanly outside `--full`.
    let (adv_code, adv_out) = run_args(&["check", dir_str, "--advisories", "--json"]);
    assert_eq!(adv_code, CLEAN, "nux check --advisories --json failed:\n{adv_out}");
    let adv_json: serde_json::Value = serde_json::from_str(&adv_out).expect("valid JSON");
    assert!(adv_json.get("report_version").is_none());
    assert_eq!(
        adv_json["advisories"]["independent_server_reads"]
            .as_array()
            .map(Vec::len),
        Some(1),
        "expected independent_server_reads on plain --advisories:\n{adv_out}"
    );

    let _ = fs::remove_dir_all(&dir);
}
