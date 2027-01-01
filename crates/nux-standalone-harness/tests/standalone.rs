//! Integration tests for [`nux_standalone_harness::StandaloneTestRunner`]:
//! pure-client tests, takes, timers, form controls, live properties, screen-needed
//! steps, failure reporting, and clean refusal of server-only cloud test steps.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::fs;
use std::path::PathBuf;

use nux_standalone_harness::{test_folder, test_folder_with_properties};
use primer_compile::{Asset, AssetKind, ExternalPackages, Header};
use primer_folder::{CatalogSpec, CompileOptions, Compiled, Folder, ROOT, compile, compile_with_options, passed};

const HEADER: Header<'static> = Header { app: "app", experience: "standalone", version: 1 };

fn crates_dir() -> PathBuf {
    let manifest = PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
    manifest.parent().expect("crates dir").to_path_buf()
}

#[test]
fn standalone_reference_tests_pass_and_report_live_properties() {
    let fixture_dir = crates_dir().join("nux-cli/fixtures/standalone-reference");
    let main_pr = fs::read_to_string(fixture_dir.join("main.pr")).unwrap();
    let test_pr = fs::read_to_string(fixture_dir.join("main.test.pr")).unwrap();
    let shader = fs::read_to_string(fixture_dir.join("shaders/aurora.wgsl")).unwrap();
    let account_lib = fs::read_to_string(fixture_dir.join("libs/acme/account.pr")).unwrap();
    let shader_len = shader.len() as u64;
    let files = [
        ("main.pr", main_pr.as_str()),
        ("main.test.pr", test_pr.as_str()),
        ("shaders/aurora.wgsl", shader.as_str()),
    ];
    let assets = [Asset {
        path: "shaders/aurora.wgsl",
        kind: AssetKind::Shader,
        bytes: shader_len,
    }];
    let lib_modules = [("acme/account", account_lib.as_str())];
    let built = match compile_with_options(
        &Folder {
            root: ROOT,
            header: HEADER,
            files: &files,
            assets: &assets,
            drawings: &[],
        },
        CompileOptions {
            catalog: CatalogSpec::STANDALONE,
            packages: ExternalPackages {
                prefixes: &["acme"],
                modules: &lib_modules,
                ..Default::default()
            },
            ..CompileOptions::default()
        },
    ) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("standalone-reference refused:\n{}", refused.text(&files)),
    };

    let tested = test_folder_with_properties(&built, &files, "standalone-reference");
    assert_eq!(tested.len(), 3, "{tested:?}");
    let failures: Vec<String> = tested
        .iter()
        .filter_map(|t| t.failure.as_ref().map(ToString::to_string))
        .collect();
    assert!(passed(&tested), "failures:\n{}", failures.join("\n\n"));
}

#[test]
fn client_component_tests_and_takes_pass_and_snapshot_live_properties() {
    let main = "\
use Welcome from \"welcome\"

routes nav
  welcome \"/\"

event client signed_up(plan: string)

component Hello
  on signed_up
    start

  action start(plan: string)
    nav = push(nav, path(\"welcome\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Welcome(close=close)  presentation=\"sheet\" swipe=\"close\"

take departure
  event signed_up plan=\"free\"
  expect route welcome
  expect text \"title\" == \"Ten quiet minutes, every day.\"
  tap \"close\"
  expect ended
";
    let welcome = "\
component Welcome
  props
    close: action

  view
    column
      text \"Ten quiet minutes, every day.\" id=\"title\"
      button id=\"close\" press=close
        text \"Begin\"
";
    let test_file = "\
test \"a tap closes the welcome\"
  event signed_up plan=\"free\"
  expect route welcome
  expect has \"title\"
  tap \"close\"
  expect route none
  expect ended

test \"stays on welcome for live properties\"
  event signed_up plan=\"pro\"
  expect route welcome
  expect text \"title\" == \"Ten quiet minutes, every day.\"
";
    let files = [
        ("main.pr", main),
        ("welcome.pr", welcome),
        ("main.test.pr", test_file),
    ];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("folder compiles");
    };

    let tested = test_folder_with_properties(&built, &files, "hello");
    assert!(passed(&tested), "{tested:?}");
    assert_eq!(tested.len(), 3);
    assert_eq!(tested.iter().filter(|t| t.kind == "take").count(), 1);
    assert_eq!(tested.iter().filter(|t| t.kind == "component").count(), 2);

    let live_test = tested
        .iter()
        .find(|t| t.name == "stays on welcome for live properties")
        .expect("live test");
    assert!(
        !live_test.properties.is_empty(),
        "passing test ending on a presented screen snapshots live properties"
    );
}

#[test]
fn timers_controls_and_closed_app_catchup_work_standalone() {
    let main = "\
routes nav
  form \"/\"

event client opened()
send submitted(note: string, enabled: boolean)  needs client

component App
  state note: string = \"\"
  state enabled: boolean = false
  state expired: boolean = false
  state armed: boolean = false

  on opened
    start

  task expire  when armed
    after(5m, mark_expired)

  action start
    armed = true
    nav = push(nav, path(\"form\"))

  action mark_expired
    expired = true
    armed = false

  action set_note(v: string)
    note = v

  action set_enabled(v: boolean)
    enabled = v

  action finish
    submitted(note=note, enabled=enabled)
    exit

  view
    for e in stack(nav) key=e.id
      Form(note=note, enabled=enabled, expired=expired, on_note=set_note, on_enabled=set_enabled, on_finish=finish)

component Form
  props
    note: string
    enabled: boolean
    expired: boolean
    on_note: action(string)
    on_enabled: action(boolean)
    on_finish: action

  view
    column
      input id=\"note\" label=\"Note\" value=note change=on_note
      toggle id=\"opt\" label=\"Enable\" checked=enabled change=on_enabled
      if expired
        text \"Timed out\" id=\"status_expired\"
      else
        text \"Active\" id=\"status_active\"
      button id=\"send\" press=on_finish
        text \"Send\"
";
    let test_file = "\
test \"controls, sends, and closed-app catch-up\"
  event opened
  expect route form
  expect text \"status_active\" == \"Active\"
  type \"note\" \"hello\"
  tap \"opt\"
  expect state note == \"hello\"
  expect state enabled == true
  app closes
  clock +6m
  app opens
  expect state expired == true
  expect text \"status_expired\" == \"Timed out\"
  tap \"send\"
  expect sent submitted note=\"hello\" enabled=true
  expect ended
";
    let files = [("main.pr", main), ("main.test.pr", test_file)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("form refused:\n{}", refused.text(&files)),
    };
    let tested = test_folder(&built, &files, "form");
    assert!(passed(&tested), "{tested:?}");
}

#[test]
fn failing_assertion_reports_written_location_and_formatted_text() {
    let main = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      text \"Hello\" id=\"greeting\"
";
    let test_file = "\
test \"wrong greeting\"
  event opened
  expect text \"greeting\" == \"Goodbye\"
";
    let files = [("main.pr", main), ("main.test.pr", test_file)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("compiles");
    };
    let tested = test_folder(&built, &files, "demo");
    assert!(!passed(&tested));
    let failure = tested[0].failure.as_ref().expect("fails");
    assert_eq!(failure.at.file, "main.test.pr");
    assert_eq!(failure.at.line, 3);
    assert_eq!(failure.at.source, "expect text \"greeting\" == \"Goodbye\"");
    assert_eq!(failure.expected, "`greeting` says \"Goodbye\"");
    assert_eq!(failure.found, vec!["`greeting` says \"Hello\""]);
    assert!(failure.to_string().contains("demo: wrong greeting\nmain.test.pr:3"));
}

#[test]
fn server_only_tests_fail_cleanly_in_standalone_runner() {
    let connector_dir = crates_dir().join("primer-compile/fixtures/connector");
    let main_pr = fs::read_to_string(connector_dir.join("main.pr")).unwrap();
    let crm_pr = fs::read_to_string(connector_dir.join("crm.pr")).unwrap();
    let test_pr = fs::read_to_string(connector_dir.join("main.test.pr")).unwrap();
    let files = [
        ("crm.pr", crm_pr.as_str()),
        ("main.pr", main_pr.as_str()),
        ("main.test.pr", test_pr.as_str()),
    ];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("connector compiles");
    };

    let tested = test_folder(&built, &files, "connector");
    let call_tests: Vec<_> = tested.iter().filter(|t| t.kind == "call").collect();
    assert_eq!(call_tests.len(), 2);
    for call_test in call_tests {
        let failure = call_test.failure.as_ref().expect("call test cleanly refused");
        assert!(
            failure.found.iter().any(|line| line.contains("Nuxie Cloud")),
            "expected Nuxie Cloud explanation, got: {failure}"
        );
    }
}

#[test]
fn owed_task_within_and_else_and_app_open_work_end_to_end() {
    let main = "\
use app from \"nux/app\"

routes nav
  home \"/\"
  offer \"/offer\"
  nudge \"/nudge\"

event client started()

component App
  state armed = false  persist
  state active = false  persist
  state lapsed = false  persist
  state saw_open = false  persist

  on started
    begin

  task greet  needs ui
    change(note_open)

  task nudge  when active  needs ui
    after(10m, show_nudge)

  task offer  when armed
    after(1h, show_offer)  within 6h  else give_up

  action begin
    armed = true
    active = true
    nav = push(nav, path(\"home\"))

  action note_open
    saw_open = app.open

  action show_nudge
    active = false
    nav = push(nav, path(\"nudge\"))

  action show_offer
    armed = false
    nav = push(nav, path(\"offer\"))

  action give_up
    armed = false
    lapsed = true

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home
      if e.name == \"offer\"
        Offer
      if e.name == \"nudge\"
        Nudge

component Home
  view
    text \"Home\" id=\"title\"

component Offer
  view
    text \"Evening Offer\" id=\"title\"

component Nudge
  view
    text \"Foreground Nudge\" id=\"title\"
";
    let test_file = "\
test \"owed task delivers on return within window and foreground timer resets on close\"
  provide ui, client
  event started
  expect route home
  expect state saw_open == true
  clock +5m
  app closes
  clock +2h
  app opens
  expect route offer
  expect state lapsed == false
  expect text \"title\" == \"Evening Offer\"

test \"owed task expires into else action when return misses within window\"
  event started
  expect route home
  app closes
  clock +8h
  app opens
  expect route home
  expect state lapsed == true
";
    let files = [("main.pr", main), ("main.test.pr", test_file)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("owed task program refused:\n{}", refused.text(&files)),
    };
    let tested = test_folder(&built, &files, "owed-task");
    let failures: Vec<String> = tested
        .iter()
        .filter_map(|t| t.failure.as_ref().map(ToString::to_string))
        .collect();
    assert!(passed(&tested), "owed-task failures:\n{}", failures.join("\n\n"));
}

#[test]
fn provide_none_blocks_ui_while_provide_ui_allows_presentation() {
    let main = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    open

  action open  needs ui
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Welcome\" id=\"title\"
";
    let test_blocks = "\
test \"provide none prevents UI route from opening\"
  provide none
  event started
  expect route none

test \"provide ui allows UI route to open\"
  provide ui
  event started
  expect route home
  expect text \"title\" == \"Welcome\"
";
    let files = [("main.pr", main), ("main.test.pr", test_blocks)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("provide test program compiles");
    };
    let tested = test_folder(&built, &files, "provide-ui");
    let failures: Vec<String> = tested
        .iter()
        .filter_map(|t| t.failure.as_ref().map(ToString::to_string))
        .collect();
    assert!(passed(&tested), "provide-ui failures:\n{}", failures.join("\n\n"));

    // Negative assertion: expecting `home` after `provide none` must FAIL.
    let test_negative = "\
test \"provide none fails expect route home\"
  provide none
  event started
  expect route home
";
    let neg_files = [("main.pr", main), ("main.test.pr", test_negative)];
    let Compiled::Built(neg_built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &neg_files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("negative provide program compiles");
    };
    let neg_tested = test_folder(&neg_built, &neg_files, "provide-neg");
    assert!(!passed(&neg_tested), "provide none must not satisfy expect route home");
}

#[test]
fn provide_enforces_exact_capabilities_for_device_and_hearing_needs() {
    // 1. `action check  needs device`: allowed under `provide device` (with
    //    `app.open == false`), blocked under `provide ui` (missing `device`).
    let device_main = "\
use app from \"nux/app\"

event client ping()

component App
  state ran: boolean = false
  state saw_open: boolean = true

  on ping
    check

  action check  needs client
    saw_open = app.open
    ran = true
";
    let device_pass = "\
test \"provide client runs client-only action with app.open false\"
  provide client
  event ping
  expect state ran == true
  expect state saw_open == false
";
    let pass_files = [("main.pr", device_main), ("main.test.pr", device_pass)];
    let Compiled::Built(pass_built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &pass_files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("device provide program compiles");
    };
    let tested = test_folder(&pass_built, &pass_files, "provide-device-pass");
    let failures: Vec<String> = tested
        .iter()
        .filter_map(|t| t.failure.as_ref().map(ToString::to_string))
        .collect();
    assert!(passed(&tested), "provide-device-pass failures:\n{}", failures.join("\n\n"));

    let device_blocked = "\
test \"provide ui blocks client-only action\"
  provide ui
  event ping
  expect state ran == true
";
    let blocked_files = [("main.pr", device_main), ("main.test.pr", device_blocked)];
    let Compiled::Built(blocked_built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &blocked_files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("device blocked program compiles");
    };
    let blocked_tested = test_folder(&blocked_built, &blocked_files, "provide-device-blocked");
    assert!(!passed(&blocked_tested), "provide ui must block action declaring needs client");

    // 2. `on started  needs ui` on a state-only action: blocked under
    //    `provide none`, allowed under `provide ui`.
    let hearing_main = "\
event client started()

component App
  state marked: boolean = false

  on started  needs ui
    mark

  action mark
    marked = true
";
    let hearing_pass = "\
test \"provide ui allows hearing with needs ui\"
  provide ui
  event started
  expect state marked == true
";
    let h_pass_files = [("main.pr", hearing_main), ("main.test.pr", hearing_pass)];
    let Compiled::Built(h_pass_built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &h_pass_files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("hearing provide program compiles");
    };
    let h_pass = test_folder(&h_pass_built, &h_pass_files, "provide-hearing-pass");
    let h_failures: Vec<String> = h_pass
        .iter()
        .filter_map(|t| t.failure.as_ref().map(ToString::to_string))
        .collect();
    assert!(passed(&h_pass), "provide-hearing-pass failures:\n{}", h_failures.join("\n\n"));

    let hearing_blocked = "\
test \"provide none blocks hearing with needs ui even on state-only action\"
  provide none
  event started
  expect state marked == true
";
    let h_blocked_files = [("main.pr", hearing_main), ("main.test.pr", hearing_blocked)];
    let Compiled::Built(h_blocked_built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &h_blocked_files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("hearing blocked program compiles");
    };
    let h_blocked = test_folder(&h_blocked_built, &h_blocked_files, "provide-hearing-blocked");
    assert!(!passed(&h_blocked), "provide none must block `on started  needs ui`");
}

#[test]
fn leading_provide_none_blocks_at_rest_ui_task_until_provide_ui() {
    let main = "\
routes nav
  home \"/\"

component App
  task greet  needs ui
    change(open)

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hello\" id=\"hello\"
";
    let test_blocks = "\
test \"leading provide none suppresses at-rest ui task until provide ui\"
  provide none
  expect route none
  provide ui
  expect route home
  expect text \"hello\" == \"Hello\"
";
    let files = [("main.pr", main), ("main.test.pr", test_blocks)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("at-rest provide program compiles");
    };
    let tested = test_folder(&built, &files, "provide-at-rest");
    let failures: Vec<String> = tested
        .iter()
        .filter_map(|t| t.failure.as_ref().map(ToString::to_string))
        .collect();
    assert!(passed(&tested), "provide-at-rest failures:\n{}", failures.join("\n\n"));

    let neg = "\
test \"leading provide none must not start at-rest task\"
  provide none
  expect route home
";
    let neg_files = [("main.pr", main), ("main.test.pr", neg)];
    let Compiled::Built(neg_built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &neg_files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("at-rest neg program compiles");
    };
    let neg_tested = test_folder(&neg_built, &neg_files, "provide-at-rest-neg");
    assert!(!passed(&neg_tested), "leading provide none must prevent at-rest task startup");
}

#[test]
fn provide_gates_in_experience_tasks_device_only_tasks_shared_rest_and_scene_handlers() {
    // 1. In-experience task requiring `device` is held under `provide ui` and
    //    fires once `provide ui, device` grants it.
    let in_exp_main = "\
event client started()

component App
  state ready: boolean = false
  state marked: boolean = false

  on started
    arm

  task watch  when ready  needs client
    change(mark)

  action arm
    ready = true

  action mark
    marked = true
";
    let in_exp_test = "\
test \"provide ui blocks in-experience client task until provide ui, client\"
  provide ui
  event started
  expect state ready == true
  expect state marked == false
  provide ui, client
  expect state marked == true
";
    let files = [("main.pr", in_exp_main), ("main.test.pr", in_exp_test)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("in-experience task program compiles");
    };
    let tested = test_folder(&built, &files, "provide-in-exp-task");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "provide-in-exp-task failures:\n{}", failures.join("\n\n"));

    // 2. Device-only at-rest task starts under `provide device` (without `ui`),
    //    keeping `app.open == false`, and stays blocked under `provide ui`.
    let dev_rest_main = "\
use app, device from \"nux/app\"

component App
  state marked: boolean = false
  state saw_open: boolean = true

  task watch  when device.onLine  needs client
    change(mark)

  action mark
    saw_open = app.open
    marked = true
";
    let dev_rest_pass = "\
test \"provide client starts client-only at-rest task with app.open false\"
  provide client
  expect state marked == true
  expect state saw_open == false
";
    let files = [("main.pr", dev_rest_main), ("main.test.pr", dev_rest_pass)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("device-only rest task program compiles");
    };
    let tested = test_folder(&built, &files, "provide-dev-rest-pass");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "provide-dev-rest-pass failures:\n{}", failures.join("\n\n"));

    let dev_rest_blocked = "\
test \"provide ui blocks client-only at-rest task\"
  provide ui
  expect state marked == true
";
    let files = [("main.pr", dev_rest_main), ("main.test.pr", dev_rest_blocked)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("device-only rest blocked program compiles");
    };
    let tested = test_folder(&built, &files, "provide-dev-rest-blocked");
    assert!(!passed(&tested), "provide ui must block client-only at-rest task");

    // 3. Shared `On::Rest(None)` runs the eligible `needs ui` task while
    //    holding the sibling `needs ui, device` task until `device` is provided.
    let shared_rest_main = "\
use app from \"nux/app\"

component App
  state a_ran: boolean = false
  state b_ran: boolean = false

  task blocked  when app.open  needs ui, client
    change(run_a)

  task allowed  when app.open  needs ui
    change(run_b)

  action run_a
    a_ran = true

  action run_b
    b_ran = true
";
    let shared_rest_test = "\
test \"shared on-rest runs eligible task and holds blocked sibling\"
  provide ui
  expect state b_ran == true
  expect state a_ran == false
  provide ui, client
  expect state a_ran == true
";
    let files = [("main.pr", shared_rest_main), ("main.test.pr", shared_rest_test)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("shared rest program compiles");
    };
    let tested = test_folder(&built, &files, "provide-shared-rest");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "provide-shared-rest failures:\n{}", failures.join("\n\n"));

    // 4. UI-triggered scene handler bound to root action declaring `needs device`
    //    is blocked under `provide ui` and executes after `provide ui, device`.
    let scene_main = "\
routes nav
  home \"/\"

event client started()

component App
  state ran: boolean = false

  on started
    open

  action open
    nav = push(nav, path(\"home\"))

  action run_device  needs client
    ran = true

  view
    for e in stack(nav) key=e.id
      Home(go=run_device)

component Home
  props
    go: action

  view
    button id=\"go\" press=go
      text \"Go\"
";
    let scene_test = "\
test \"scene handler respects provide override on root action\"
  provide ui
  event started
  expect route home
  tap \"go\"
  expect state ran == false
  provide ui, client
  tap \"go\"
  expect state ran == true
";
    let files = [("main.pr", scene_main), ("main.test.pr", scene_test)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("scene handler provide program compiles");
    };
    let tested = test_folder(&built, &files, "provide-scene-handler");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "provide-scene-handler failures:\n{}", failures.join("\n\n"));
}

#[test]
fn provide_handles_device_timers_spent_reset_denied_fallback_owed_debt_and_offline() {
    // 1. Device-only timer fires on clock advance under `provide device`.
    let dev_timer_main = "\
use device from \"nux/app\"

component App
  state marked: boolean = false

  task watch  when device.onLine  needs client
    after(1m, mark)

  action mark
    marked = true
";
    let dev_timer_test = "\
test \"device-only timer wakes under provide client\"
  provide client
  expect state marked == false
  clock +2m
  expect state marked == true
";
    let files = [("main.pr", dev_timer_main), ("main.test.pr", dev_timer_test)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("dev timer compiles");
    };
    let tested = test_folder(&built, &files, "provide-dev-timer");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "provide-dev-timer failures:\n{}", failures.join("\n\n"));

    // 2. Spent `when app.open needs ui` task resets when `provide none` drops
    //    `app.open`, so the next `provide ui` fires it again.
    let spent_reset_main = "\
use app from \"nux/app\"

routes nav
  home \"/\"

component App
  state count: number = 0  persist

  task greet  when app.open  needs ui
    change(bump)

  action bump
    count = count + 1
    nav = go(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    let spent_reset_test = "\
test \"spent ui task resets when provide none makes when false\"
  provide ui
  expect state count == 1
  provide none
  clock +1s
  provide ui
  expect state count == 2
";
    let files = [("main.pr", spent_reset_main), ("main.test.pr", spent_reset_test)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("spent reset refused:\n{}", refused.text(&files)),
    };
    let tested = test_folder(&built, &files, "provide-spent-reset");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "provide-spent-reset failures:\n{}", failures.join("\n\n"));

    // 3. Expired owed task whose `else` action lacks a capability settles cleanly
    //    without faulting `action.check`.
    let denied_else_main = "\
routes nav
  home \"/\"
  offer \"/offer\"

event client started()

component App
  state armed: boolean = false
  state expired: boolean = false

  on started
    open

  task offer_due  when armed
    after(1m, show_offer)  within 5m  else expire

  action open
    armed = true
    nav = push(nav, path(\"home\"))

  action show_offer
    nav = push(nav, path(\"offer\"))

  action expire  needs audit.write
    expired = true

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home
      if e.name == \"offer\"
        Offer

component Home
  view
    text \"Home\"

component Offer
  view
    text \"Offer\"
";
    let denied_else_test = "\
test \"expired owed task with denied else settles without fault\"
  provide ui
  event started
  expect route home
  provide none
  clock +7m
  provide ui
  expect route home
  expect state expired == false
";
    let files = [("main.pr", denied_else_main), ("main.test.pr", denied_else_test)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("denied else refused:\n{}", refused.text(&files)),
    };
    let tested = test_folder(&built, &files, "provide-denied-else");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "provide-denied-else failures:\n{}", failures.join("\n\n"));

    // 4. Newly owed timed task stays owed when `provide none` + `app opens`
    //    denies `show` via gate, then runs once `provide ui` grants `ui`.
    let owed_debt_main = "\
routes nav
  offer \"/offer\"

event client started()

component App
  state armed: boolean = false

  on started
    arm

  task offer_due  when armed
    after(1m, show_offer)  within 5m

  action arm
    armed = true

  action show_offer
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      Offer

component Offer
  view
    text \"Offer\"
";
    let owed_debt_test = "\
test \"newly owed task preserved when gate denies execution after app opens\"
  provide none
  event started
  app opens
  clock +2m
  expect route none
  provide ui
  expect route offer
";
    let files = [("main.pr", owed_debt_main), ("main.test.pr", owed_debt_test)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("owed debt compiles");
    };
    let tested = test_folder(&built, &files, "provide-owed-debt");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "provide-owed-debt failures:\n{}", failures.join("\n\n"));

    // 5. Connectivity changes (`offline`) propagate to device-only tasks while closed.
    let offline_main = "\
use device from \"nux/app\"

event client started()

component App
  state ready: boolean = false
  state went_offline: boolean = false
  state kept: boolean = false

  on started
    arm

  task keepalive  when ready  needs client
    after(1h, noop)

  task watch_offline  when ready and not device.onLine  needs client
    change(mark_offline)

  action arm  needs client
    ready = true

  action noop
    kept = true

  action mark_offline
    went_offline = true
";
    let offline_test = "\
test \"offline propagates to device-only task under provide client\"
  provide client
  event started
  expect state ready == true
  expect state went_offline == false
  offline
  expect state went_offline == true
";
    let files = [("main.pr", offline_main), ("main.test.pr", offline_test)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("offline device task compiles");
    };
    let tested = test_folder(&built, &files, "provide-offline-dev");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "provide-offline-dev failures:\n{}", failures.join("\n\n"));
}

#[test]
fn nuxie_records_runs_deterministically_with_provide_given_answers_and_fails() {
    let main = r#"use customerRecord, publicRecords from "nuxie/records"

shape CampaignCard
  headline: string
  creator_name: option<string>
  offer_product_id: string

shape Wrapped2026
  total_workouts: number
  archetype: string

routes nav
  home "/"

event client started()

component App
  resource wrapped: option<Wrapped2026> = customerRecord("wrapped_2026", "2026")
  resource campaigns: CampaignCard[] = publicRecords("campaigns")
  state seen_archetype: string = ""

  on started
    open

  action open
    nav = push(nav, path("home"))

  action capture_wrapped
    match wrapped
      case some(w)
        seen_archetype = w.archetype
      case none
        seen_archetype = "none"

  view
    for e in stack(nav) key=e.id
      Home(
        wrapped=wrapped,
        campaigns=campaigns,
        campaigns_failed=failed(campaigns),
        capture=capture_wrapped
      )

component Home
  props
    wrapped: option<Wrapped2026>
    campaigns: CampaignCard[]
    campaigns_failed: boolean
    capture: action

  derive wrapped_label = match wrapped { case some(w) => `${w.archetype} (${w.total_workouts})`, case none => "No recap" }
  derive campaign_label = campaigns_failed ? "Campaigns unavailable" : `${length(campaigns)} campaigns`

  view
    column
      text wrapped_label id="wrapped"
      text campaign_label id="campaign_status"
      button id="capture" press=capture
        text "Capture"
"#;
    let test_file = r#"test "given hydrates nuxie/records resources under provide"
  provide ui, server, records.customer.wrapped_2026, records.public.campaigns
  given wrapped = some(Wrapped2026(total_workouts=42, archetype="Trailblazer"))
  given campaigns = [CampaignCard(headline="Winter Drop", creator_name=some("Maya"), offer_product_id="pro_yearly")]
  event started
  expect route home
  expect text "wrapped" == "Trailblazer (42)"
  expect text "campaign_status" == "1 campaigns"
  tap "capture"
  expect state seen_archetype == "Trailblazer"

test "answers none and list values resolve dynamically"
  provide ui, server, records.customer.wrapped_2026, records.public.campaigns
  event started
  expect route home
  customerRecord answers none
  publicRecords answers [CampaignCard(headline="Spring", creator_name=none, offer_product_id="pro")]
  expect text "wrapped" == "No recap"
  expect text "campaign_status" == "1 campaigns"
  tap "capture"
  expect state seen_archetype == "none"

test "answers some and fails settle cleanly"
  provide ui, server, records.customer.wrapped_2026, records.public.campaigns
  event started
  customerRecord answers some(Wrapped2026(total_workouts=10, archetype="Sprinter"))
  publicRecords fails "offline"
  expect state failed(campaigns)
  expect text "wrapped" == "Sprinter (10)"
  expect text "campaign_status" == "Campaigns unavailable"

test "missing records capability blocks action reading customerRecord"
  provide ui, server
  given wrapped = some(Wrapped2026(total_workouts=7, archetype="Blocked"))
  given campaigns = []
  event started
  expect route home
  tap "capture"
  expect state seen_archetype == ""
  provide ui, server, records.customer.wrapped_2026
  tap "capture"
  expect state seen_archetype == "Blocked"
"#;
    let files = [("main.pr", main), ("main.test.pr", test_file)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("nuxie/records test refused:\n{}", refused.text(&files)),
    };
    let tested = test_folder(&built, &files, "nuxie-records");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "nuxie-records failures:\n{}", failures.join("\n\n"));
}

#[test]
fn w54_function_target_externs_run_with_provide_answers_fails_and_expect_called() {
    let main = r#"shape ChatMessage
  id: string
  body: string

shape ThreadMessages
  messages: ChatMessage[]

shape SendAck
  ok: boolean
  message_id: option<string>

source listMessages(thread_id: string): ThreadMessages  needs server, functions.support.list_messages
send sendMessage(thread_id: string, body: string): SendAck  needs server, functions.support.send_message

routes nav
  chat "/"

event client started()

component App
  resource thread = listMessages(thread_id="t1")
  mutation sent: SendAck  then record_ack
  state draft_body: string = ""
  state last_id: string = ""

  on started
    open

  action open
    nav = push(nav, path("chat"))

  action set_draft(value: string)
    draft_body = value

  action submit_message
    send sent = sendMessage(thread_id="t1", body=draft_body)

  action record_ack
    match sent
      case some(ack)
        match ack.message_id
          case some(id)
            last_id = id
          case none
            last_id = "none"
      case none
        last_id = "empty"

  view
    for e in stack(nav) key=e.id
      Chat(
        count=length(thread.messages),
        draft=draft_body,
        send_failed=failed(sent),
        on_draft=set_draft,
        on_send=submit_message
      )

component Chat
  props
    count: number
    draft: string
    send_failed: boolean
    on_draft: action(string)
    on_send: action

  derive status_label = send_failed ? "Send failed" : "Ready"

  view
    column
      text `${count} messages` id="count"
      input id="draft" label="Message" value=draft change=on_draft
      text status_label id="status"
      button id="send_btn" press=on_send
        text "Send"
"#;
    let test_file = r#"test "function target source and send succeed with provide, answers, and expect called"
  provide ui, server, functions.support.list_messages, functions.support.send_message
  event started
  expect route chat
  expect called listMessages thread_id="t1"
  listMessages answers messages=[ChatMessage(id="m1", body="Hi there")]
  expect text "count" == "1 messages"
  type "draft" "Need help"
  tap "send_btn"
  expect called sendMessage thread_id="t1" body="Need help"
  sendMessage answers ok=true message_id="m2"
  expect state last_id == "m2"
  expect text "status" == "Ready"

test "function target send failure surfaces through failed(sent)"
  provide ui, server, functions.support.list_messages, functions.support.send_message
  event started
  listMessages answers messages=[]
  type "draft" "Retry me"
  tap "send_btn"
  expect called sendMessage thread_id="t1" body="Retry me"
  sendMessage fails "offline"
  expect state failed(sent)
  expect text "status" == "Send failed"

test "provide gates functions.support.send_message until explicitly granted"
  provide ui, server, functions.support.list_messages
  event started
  listMessages answers messages=[]
  type "draft" "Blocked first"
  tap "send_btn"
  expect not called sendMessage
  provide ui, server, functions.support.list_messages, functions.support.send_message
  tap "send_btn"
  expect called sendMessage thread_id="t1" body="Blocked first"
  sendMessage answers ok=true message_id=none
  expect state last_id == "none"
"#;
    let files = [("main.pr", main), ("main.test.pr", test_file)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("function target test refused:\n{}", refused.text(&files)),
    };
    let tested = test_folder(&built, &files, "function-targets");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "function-targets failures:\n{}", failures.join("\n\n"));
}

#[test]
fn nuxie_realtime_runs_deterministically_with_provide_given_answers_fails_and_refetch() {
    let main = r#"use watchTopic from "nuxie/realtime"

shape ChatMessage
  id: string
  body: string

shape ThreadMessages
  messages: ChatMessage[]

source listMessages(thread_id: string, tick: number): ThreadMessages  needs server, functions.support.list_messages

routes nav
  chat "/"

event client started()

component App
  state thread_id = "t1"
  resource live_tick = watchTopic("support", "inbox")
  resource thread = listMessages(thread_id=thread_id, tick=live_tick)
  state seen_tick: number = 0

  on started
    open

  action open
    nav = push(nav, path("chat"))

  action capture_tick
    seen_tick = live_tick

  view
    for e in stack(nav) key=e.id
      Chat(
        tick=live_tick,
        tick_failed=failed(live_tick),
        count=length(thread.messages),
        capture=capture_tick
      )

component Chat
  props
    tick: number
    tick_failed: boolean
    count: number
    capture: action

  derive tick_label = tick_failed ? "Realtime offline" : `rev ${tick}`

  view
    column
      text tick_label id="tick"
      text `${count} messages` id="count"
      button id="capture" press=capture
        text "Capture"
"#;
    let test_file = r#"test "given hydrates live_tick and passes revision into dependent resource"
  provide ui, server, realtime.support.inbox, functions.support.list_messages
  given live_tick = 1
  given thread = ThreadMessages(messages=[ChatMessage(id="m1", body="Hello")])
  event started
  expect route chat
  expect text "tick" == "rev 1"
  expect text "count" == "1 messages"
  tap "capture"
  expect state seen_tick == 1

test "watchTopic answers bumps revision and triggers dependent resource refetch"
  provide ui, server, realtime.support.inbox, functions.support.list_messages
  event started
  expect route chat
  expect called watchTopic tool="support" topic="inbox"
  expect called listMessages thread_id="t1" tick=0
  listMessages answers messages=[ChatMessage(id="m1", body="Initial")]
  expect text "count" == "1 messages"
  watchTopic answers 2
  expect text "tick" == "rev 2"
  expect called listMessages thread_id="t1" tick=2
  listMessages answers messages=[ChatMessage(id="m1", body="Hi"), ChatMessage(id="m2", body="Update")]
  expect text "count" == "2 messages"
  tap "capture"
  expect state seen_tick == 2

test "watchTopic failure surfaces through failed(live_tick)"
  provide ui, server, realtime.support.inbox, functions.support.list_messages
  event started
  watchTopic fails "offline"
  expect state failed(live_tick)
  expect text "tick" == "Realtime offline"

test "missing realtime capability blocks action reading live_tick until provided"
  provide ui, server, functions.support.list_messages
  given live_tick = 5
  given thread = ThreadMessages(messages=[])
  event started
  expect route chat
  tap "capture"
  expect state seen_tick == 0
  provide ui, server, realtime.support.inbox, functions.support.list_messages
  tap "capture"
  expect state seen_tick == 5
"#;
    let files = [("main.pr", main), ("main.test.pr", test_file)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("nuxie/realtime test refused:\n{}", refused.text(&files)),
    };
    let tested = test_folder(&built, &files, "nuxie-realtime");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "nuxie-realtime failures:\n{}", failures.join("\n\n"));
}

#[test]
fn presentationend_and_e_presented_auto_settle_across_all_modes_and_enforce_chain_cap() {
    // 1. All 6 presentation modes + `e.presented` (with and without `presentationend=`) + nested `open(...)` bottom-to-top!
    let main = r#"routes nav
  root "/"
  child "/child"
    grand "/grand"
  sheet "/sheet"
  fade "/fade"
  custom "/custom"
  cut "/cut"

event client opened()

component App
  state log = ""

  on opened
    start

  action start
    nav = push(nav, path("root"))

  action open_nested
    nav = open(nav, path("grand"))

  action push_sheet
    nav = push(nav, path("sheet"))

  action push_fade
    nav = push(nav, path("fade"))

  action push_custom
    nav = push(nav, path("custom"))

  action push_cut
    nav = push(nav, path("cut"))

  action pop_one
    nav = back(nav)

  action on_root
    log = `${log}root,`

  action on_child
    log = `${log}child,`

  action on_grand
    log = `${log}grand,`

  action on_sheet
    log = `${log}sheet,`

  action on_fade
    log = `${log}fade,`

  action on_custom
    log = `${log}custom,`

  action on_cut
    log = `${log}cut,`

  view
    for e in stack(nav) key=e.id
      if e.name == "root"
        Page(label="root", presented=e.presented, go_nested=open_nested, go_sheet=push_sheet, go_fade=push_fade, go_custom=push_custom, go_cut=push_cut, go_back=pop_one) presentation="cover" presentationend=on_root
      if e.name == "child"
        Page(label="child", presented=e.presented, go_nested=open_nested, go_sheet=push_sheet, go_fade=push_fade, go_custom=push_custom, go_cut=push_cut, go_back=pop_one) presentation="push" presentationend=on_child
      if e.name == "grand"
        Page(label="grand", presented=e.presented, go_nested=open_nested, go_sheet=push_sheet, go_fade=push_fade, go_custom=push_custom, go_cut=push_cut, go_back=pop_one) presentation="none" presentationend=on_grand
      if e.name == "sheet"
        BarePage(presented=e.presented, go_back=pop_one) presentation="sheet" swipe=none presentationend=on_sheet
      if e.name == "fade"
        BarePage(presented=e.presented, go_back=pop_one) presentation="fade" presentationend=on_fade
      if e.name == "custom"
        BarePage(presented=e.presented, go_back=pop_one) presentation="custom" presentationend=on_custom
      if e.name == "cut"
        BarePage(presented=e.presented, go_back=pop_one) presentation="none"

component Page
  props
    label: string
    presented: boolean
    go_nested: action
    go_sheet: action
    go_fade: action
    go_custom: action
    go_cut: action
    go_back: action
  view
    column
      if presented
        text `${label}:live` id="status_live"
      else
        text `${label}:rising` id="status_rising"
      button id="nested" press=go_nested
        text "Nested"
      button id="sheet" press=go_sheet
        text "Sheet"
      button id="fade" press=go_fade
        text "Fade"
      button id="custom" press=go_custom
        text "Custom"
      button id="cut" press=go_cut
        text "Cut"
      button id="back" press=go_back
        text "Back"

component BarePage
  props
    presented: boolean
    go_back: action
  view
    column
      if presented
        text "bare:live" id="bare_live"
      else
        text "bare:rising" id="bare_rising"
      button id="back" press=go_back
        text "Back"
"#;
    let test_file = r#"test "all 6 presentation modes and e.presented settle deterministically bottom-to-top"
  event opened
  expect route root
  expect state log == "root,"
  expect text "status_live" == "root:live"
  tap "nested"
  expect route grand
  expect state log == "root,child,grand,"
  expect text "status_live" == "grand:live"
  tap "back"
  expect route child
  expect state log == "root,child,grand,"
  expect text "status_live" == "child:live"
  tap "sheet"
  expect route sheet
  expect state log == "root,child,grand,sheet,"
  expect text "bare_live" == "bare:live"
  tap "back"
  tap "fade"
  expect route fade
  expect state log == "root,child,grand,sheet,fade,"
  tap "back"
  tap "custom"
  expect route custom
  expect state log == "root,child,grand,sheet,fade,custom,"
  tap "back"
  tap "cut"
  expect route cut
  expect text "bare_live" == "bare:live"
"#;
    let files = [("main.pr", main), ("main.test.pr", test_file)];
    let Compiled::Built(built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("presentationend standalone test must compile");
    };
    let tested = test_folder(&built, &files, "presentationend-all-modes");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "presentationend-all-modes failures:\n{}", failures.join("\n\n"));

    // 2. Cyclic `presentationend=` hits the 16-step settlement chain cap cleanly.
    let cycle_main = r#"routes nav
  a "/"
  b "/b"

event client opened()

component App
  on opened
    go_a
  action go_a
    nav = replace(nav, path("a"))
  action go_b
    nav = replace(nav, path("b"))
  view
    for e in stack(nav) key=e.id
      if e.name == "a"
        Leaf presentation="cover" presentationend=go_b
      if e.name == "b"
        Leaf presentation="cover" presentationend=go_a

component Leaf
  view
    text "loop"
"#;
    let cycle_test = r#"test "cyclic presentationend hits cap"
  event opened
  expect route a
"#;
    let cycle_files = [("main.pr", cycle_main), ("main.test.pr", cycle_test)];
    let Compiled::Built(cycle_built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &cycle_files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("cyclic presentationend test must compile");
    };
    let cycle_tested = test_folder(&cycle_built, &cycle_files, "presentationend-cycle");
    assert!(!passed(&cycle_tested), "cyclic presentationend= must fail cleanly at the 16-step cap");
    let msg = cycle_tested[0].failure.as_ref().expect("expected failure").to_string();
    assert!(msg.contains("16-step"), "expected 16-step chain cap error, got:\n{msg}");

    // 3. A legal 20-entry nested `open(...)` chain (exceeding 16, within `MAX_PRESENTED = 32`)
    //    settles all 20 entries cleanly bottom-to-top without tripping the cyclic chain cap!
    let mut deep_routes = String::from("routes nav\n");
    let mut deep_rows = String::new();
    for i in 0..20usize {
        let indent = "  ".repeat(i + 1);
        deep_routes.push_str(&format!("{indent}r{i} \"/r{i}\"\n"));
        deep_rows.push_str(&format!(
            "      if e.name == \"r{i}\"\n        DeepPage(presented=e.presented) presentation=\"push\" presentationend=on_step\n"
        ));
    }
    let deep_main = format!(
        "{deep_routes}\nevent client opened()\n\ncomponent App\n  state count = 0\n  on opened\n    open_deep\n  action open_deep\n    nav = open(nav, path(\"r19\"))\n  action on_step\n    count = count + 1\n  view\n    for e in stack(nav) key=e.id\n{deep_rows}\ncomponent DeepPage\n  props\n    presented: boolean\n  view\n    if presented\n      text \"deep:live\" id=\"deep_live\"\n    else\n      text \"deep:rising\" id=\"deep_rising\"\n"
    );
    let deep_test = "test \"20-entry open chain settles all 20 entries cleanly\"\n  event opened\n  expect route r19\n  expect state count == 20\n  expect text \"deep_live\" == \"deep:live\"\n";
    let deep_files = [("main.pr", deep_main.as_str()), ("main.test.pr", deep_test)];
    let Compiled::Built(deep_built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &deep_files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("20-entry nested open test must compile");
    };
    let deep_tested = test_folder(&deep_built, &deep_files, "presentationend-deep-20");
    let deep_failures: Vec<String> = deep_tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&deep_tested), "20-entry nested open failures:\n{}", deep_failures.join("\n\n"));
}

#[test]
fn anchored_overlays_and_declarative_focus_work_standalone() {
    let main = r#"routes nav
  home "/"
  step2 "/step2"
  plain "/plain"

event client opened()

component App
  state dismissed = 0
  state blur_count = 0

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action go_step2
    nav = push(nav, path("step2"))

  action go_plain
    nav = push(nav, path("plain"))

  action record_dismiss
    dismissed = dismissed + 1

  action record_blur
    blur_count = blur_count + 1

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Screen(on_dismiss=record_dismiss, on_blur=record_blur, on_next=go_step2, on_plain=go_plain)
      if e.name == "step2"
        Step2()
      if e.name == "plain"
        Plain()

component Step2
  state note = ""

  action set_note(v: string)
    note = v

  view
    column
      input id="auto_note" label="Note" value=note change=set_note autofocus=true

component Plain
  view
    column
      text "No autofocus here" id="plain_title"

component Screen
  props
    on_dismiss: action
    on_blur: action
    on_next: action
    on_plain: action

  state show_anchor = true
  state show_tip = false
  state show_modal = false
  state show_inner_tip = false
  state show_sticky_modal = false
  state show_clearing_tip = false
  state show_disabled_modal = false
  state show_nested_anchor = true
  state show_sticky_nested_tip = false
  state active: option<enum<"email", "code">> = some("email")
  state email = ""
  state code = ""
  state lock_code = false

  action toggle_tip
    show_tip = not show_tip

  action close_tip
    show_tip = false
    on_dismiss

  action toggle_modal
    show_modal = not show_modal

  action close_modal
    show_modal = false
    show_inner_tip = false

  action toggle_inner_tip
    show_inner_tip = not show_inner_tip

  action close_inner_tip
    show_inner_tip = false

  action open_sticky_modal
    show_sticky_modal = true

  action open_clearing_tip
    show_clearing_tip = true

  action open_disabled_modal
    show_disabled_modal = true

  action open_sticky_nested_tip
    show_sticky_nested_tip = true

  action hide_both_anchors
    show_anchor = false
    show_nested_anchor = false

  action hide_anchor
    show_anchor = false

  action hide_anchor_and_go_code
    show_anchor = false
    active = some("code")

  action set_email(v: string)
    email = v

  action set_code(v: string)
    code = v

  action go_code
    active = some("code")

  action clear_active
    active = none

  action lock
    lock_code = true

  view
    column
      input id="email" label="Email" value=email change=set_email focus=(active == some("email")) blur=on_blur
      input id="code" label="Code" value=code change=set_code focus=(active == some("code")) blur=on_blur disabled=lock_code
      button id="go_code" press=go_code
        text "Next"
      button id="clear_active" press=clear_active
        text "Clear"
      button id="lock" press=lock
        text "Lock"
      button id="static_disabled" disabled=true press=lock
        text "Locked"
      button id="hide_anchor" press=hide_anchor
        text "Hide Anchor"
      button id="hide_anchor_and_go_code" press=hide_anchor_and_go_code
        text "Hide Anchor And Focus Code"
      button id="open_modal" anchor="--modal" press=toggle_modal
        text "Open Modal"
      button id="open_sticky_modal" anchor="--sticky-modal" press=open_sticky_modal
        text "Open Sticky Modal"
      button id="open_clearing_tip" anchor="--clearing-tip" press=open_clearing_tip
        text "Open Clearing Tip"
      button id="open_disabled_modal" anchor="--disabled-modal" press=open_disabled_modal
        text "Open Disabled Modal"
      button id="hide_both_anchors" press=hide_both_anchors
        text "Hide Both Anchors"
      button id="to_step2" press=on_next
        text "Step 2"
      if show_anchor
        button id="info" anchor="--info" press=toggle_tip
          text "Info"
      if show_tip
        overlay anchor="--info" placement="bottom-start" offset=8 flip=true dismiss=close_tip
          box id="tip_box"
            text "Billed annually" id="tip_text"
            button id="close_inside" press=close_tip
              text "Done"
            button id="push_plain_inside" press=on_plain
              text "Leave"
      if show_modal
        overlay anchor="--modal" placement="bottom" trap-focus=true dismiss=close_modal
          box id="modal_box"
            text "Modal open" id="modal_text"
            if show_sticky_nested_tip
              overlay anchor="--nested-anchor" placement="bottom" dismiss=on_dismiss
                box id="sticky_nested_box"
                  button id="sticky_nested_btn" press=on_dismiss
                    text "Nested Hidden"
            if show_nested_anchor
              button id="nested_anchor_btn" anchor="--nested-anchor" press=open_sticky_nested_tip
                text "Nested Anchor"
            button id="close_tip_from_modal" press=close_tip
              text "Close Tip"
            button id="modal_tip_anchor" anchor="--modal-tip" press=toggle_inner_tip
              text "Modal Tip"
            button id="close_modal_btn" press=close_modal
              text "Close Modal"
            if show_inner_tip
              overlay anchor="--modal-tip" placement="bottom" dismiss=close_inner_tip
                box id="inner_tip_box"
                  text "Inner tip" id="inner_tip_text"
                  button id="close_inner_tip_btn" press=close_inner_tip
                    text "Close Inner"
      if show_sticky_modal
        overlay anchor="--sticky-modal" placement="bottom" trap-focus=true dismiss=on_dismiss
          box id="sticky_modal_box"
            text "Sticky modal" id="sticky_modal_text"
            button id="sticky_modal_btn" press=on_dismiss
              text "Stay"
      if show_clearing_tip
        overlay anchor="--clearing-tip" placement="bottom" dismiss=clear_active
          box id="clearing_tip_box"
            text "Clearing tip" id="clearing_tip_text"
      if show_disabled_modal
        overlay anchor="--disabled-modal" placement="bottom" trap-focus=true dismiss=on_dismiss
          box id="disabled_modal_box"
            button id="only_disabled_modal_btn" disabled=true press=on_dismiss
              text "Disabled Only"
"#;

    let test_pr = r#"test "declarative focus transitions, manual focus/blur, and Escape dismiss with focus restore"
  event opened
  expect route home
  expect focused "email"
  expect state blur_count == 0

  // Programmatic true -> false transition moves focus without spurious blur=
  tap "go_code"
  expect focused "code"
  expect state blur_count == 0

  // Programmatic clear removes focus without firing blur=
  tap "clear_active"
  expect focused none
  expect state blur_count == 0

  // Explicit user focus and blur fires blur=
  focus "email"
  expect focused "email"
  blur "email"
  expect focused none
  expect state blur_count == 1

  // Moving focus between controls via user action blurs the previous control
  focus "email"
  focus "info"
  expect focused "info"
  expect state blur_count == 2

  // Open overlay while an unrelated control ("email") is focused, press Escape -> restores live anchor "info"
  focus "email"
  tap "info"
  expect has "tip_text"
  expect text "tip_text" == "Billed annually"
  press key "Escape"
  expect missing "tip_text"
  expect state dismissed == 1
  expect focused "info"

  // Closing an overlay via action without prior focus inside it still restores live anchor "info"
  focus "email"
  tap "info"
  tap "close_inside"
  expect missing "tip_text"
  expect focused "info"

  // Focus inside overlay and close via action -> restores live anchor "info"
  tap "info"
  focus "close_inside"
  expect focused "close_inside"
  tap "close_inside"
  expect missing "tip_text"
  expect focused "info"

  // Navigating to a screen with autofocus=true clears stale focus first so autofocus claims focus
  tap "to_step2"
  expect route step2
  expect focused "auto_note"

test "pushing a route without autofocus from inside a focused overlay does not restore covered anchor focus"
  event opened
  expect route home
  tap "info"
  focus "push_plain_inside"
  expect focused "push_plain_inside"
  tap "push_plain_inside"
  expect route plain
  expect focused none

test "anchor unmount auto-dismisses mounted overlay"
  event opened
  expect route home
  tap "info"
  expect has "tip_text"
  tap "hide_anchor"
  expect missing "tip_text"
  expect state dismissed == 1

test "anchor unmount in same action as explicit declarative focus keeps new focus"
  event opened
  expect route home
  expect focused "email"
  tap "info"
  expect has "tip_text"
  tap "hide_anchor_and_go_code"
  expect missing "tip_text"
  expect state dismissed == 1
  expect focused "code"

test "closing an unrelated overlay respects a still-mounted trap-focus overlay"
  event opened
  expect route home
  // Action close of background tooltip while modal trap-focus=true holds focus
  tap "info"
  tap "open_modal"
  expect has "tip_text"
  expect has "modal_text"
  focus "close_tip_from_modal"
  expect focused "close_tip_from_modal"
  tap "close_tip_from_modal"
  expect missing "tip_text"
  expect has "modal_text"
  expect focused "close_tip_from_modal"
  // Escape closing topmost tooltip opened above modal also keeps focus inside trapped modal
  tap "info"
  expect has "tip_text"
  expect focused "close_tip_from_modal"
  press key "Escape"
  expect missing "tip_text"
  expect has "modal_text"
  expect focused "close_tip_from_modal"
  // Closing the trapped modal itself restores focus to its anchor
  tap "close_modal_btn"
  expect missing "modal_text"
  expect focused "open_modal"

test "focus restoration enforces active trap containment and fallback"
  event opened
  expect route home
  // 1. External tooltip opened while modal holds focus, then focused inside tooltip and dismissed via Escape:
  //    anchor `info` is outside modal, so restoration uses in-trap trigger `close_tip_from_modal` instead of escaping.
  tap "open_modal"
  focus "close_tip_from_modal"
  tap "info"
  expect has "tip_text"
  focus "close_inside"
  expect focused "close_inside"
  press key "Escape"
  expect missing "tip_text"
  expect has "modal_text"
  expect focused "close_tip_from_modal"
  tap "close_modal_btn"
  expect missing "modal_text"
  // 2. External tooltip opened before modal (both anchor `info` and trigger `email` outside modal),
  //    then focused inside tooltip and closed -> falls back to first focusable control inside modal.
  focus "email"
  tap "info"
  tap "open_modal"
  focus "close_inside"
  tap "close_inside"
  expect missing "tip_text"
  expect has "modal_text"
  expect focused "nested_anchor_btn"
  // 3. Tooltip anchored INSIDE the modal still restores its in-trap anchor even when another modal button is focused.
  tap "modal_tip_anchor"
  expect has "inner_tip_text"
  focus "close_modal_btn"
  expect focused "close_modal_btn"
  tap "close_inner_tip_btn"
  expect missing "inner_tip_text"
  expect focused "modal_tip_anchor"
  tap "close_modal_btn"
  expect missing "modal_text"
  expect focused "open_modal"

test "Escape on a trapping overlay whose dismiss does not unmount it still restores trigger"
  event opened
  expect route home
  tap "open_sticky_modal"
  expect has "sticky_modal_text"
  focus "sticky_modal_btn"
  expect focused "sticky_modal_btn"
  press key "Escape"
  expect has "sticky_modal_text"
  expect state dismissed == 1
  expect focused "open_sticky_modal"

test "Escape preserves explicit declarative focus clear even when overlay stays mounted"
  event opened
  expect route home
  expect focused "email"
  tap "open_sticky_modal"
  tap "open_clearing_tip"
  expect has "clearing_tip_text"
  press key "Escape"
  expect has "clearing_tip_text"
  expect focused none

test "empty or all-disabled remaining focus trap clears external focus instead of leaving it outside"
  event opened
  expect route home
  expect focused "email"
  tap "info"
  tap "open_disabled_modal"
  tap "close_inside"
  expect missing "tip_text"
  expect focused none

test "fallback skips controls under overlays hidden by unmounted anchors"
  event opened
  expect route home
  expect focused "email"
  tap "info"
  tap "open_modal"
  tap "nested_anchor_btn"
  focus "sticky_nested_btn"
  expect focused "sticky_nested_btn"
  tap "hide_both_anchors"
  expect missing "tip_text"
  expect focused "close_tip_from_modal"
"#;

    let files = [("main.pr", main), ("main.test.pr", test_pr)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("overlay/focus fixture refused:\n{}", r.text(&files)),
    };
    let tested = test_folder(&built, &files, "overlay-focus");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "overlay/focus failures:\n{}", failures.join("\n\n"));
    assert_eq!(tested.len(), 10);

    // Focusing a disabled control fails cleanly.
    let disabled_test = r#"test "disabled control cannot take focus"
  event opened
  tap "lock"
  focus "code"
"#;
    let disabled_files = [("main.pr", main), ("main.test.pr", disabled_test)];
    let Compiled::Built(disabled_built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &disabled_files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("disabled focus fixture compiles");
    };
    let disabled_tested = test_folder(&disabled_built, &disabled_files, "overlay-focus-disabled");
    assert!(!passed(&disabled_tested), "focusing disabled control must fail");
    let msg = disabled_tested[0].failure.as_ref().unwrap().to_string();
    assert!(msg.contains("disabled"), "expected disabled focus failure, got:\n{msg}");

    // Focusing a statically disabled custom button (`disabled=true` in SemanticData stateFlags) fails cleanly.
    let static_disabled_test = r#"test "statically disabled button cannot take focus"
  event opened
  focus "static_disabled"
"#;
    let static_disabled_files = [("main.pr", main), ("main.test.pr", static_disabled_test)];
    let Compiled::Built(static_disabled_built) = compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &static_disabled_files,
        assets: &[],
        drawings: &[],
    }) else {
        panic!("static disabled focus fixture compiles");
    };
    let static_disabled_tested = test_folder(&static_disabled_built, &static_disabled_files, "overlay-focus-static-disabled");
    assert!(!passed(&static_disabled_tested), "focusing statically disabled button must fail");
    let static_msg = static_disabled_tested[0].failure.as_ref().unwrap().to_string();
    assert!(static_msg.contains("disabled"), "expected disabled focus failure, got:\n{static_msg}");
}

#[test]
fn for_row_scoped_anchors_work_across_multiple_rows() {
    let main = r#"routes nav
  list "/"

event client opened()

shape RowItem
  id: string
  label: string

component App
  state open_id: option<string> = none
  state dismissed = 0

  on opened
    start

  action start
    nav = push(nav, path("list"))

  action open_row(id: string)
    open_id = some(id)

  action close_row
    open_id = none
    dismissed = dismissed + 1

  view
    for e in stack(nav) key=e.id
      ListScreen(open_id=open_id, open_row=open_row, close_row=close_row)

component ListScreen
  props
    open_id: option<string>
    open_row: action(string)
    close_row: action

  state rows = [RowItem(id="a", label="Alpha"), RowItem(id="b", label="Beta")]

  action open_b
    open_row("b")

  view
    column
      button id="open_b" press=open_b
        text "Open B"
      for row in rows key=row.id
        column
          button anchor="--menu" press=open_row(row.id)
            text row.label
          if open_id == some(row.id)
            overlay anchor="--menu" placement="bottom-end" dismiss=close_row
              text row.label
"#;

    let test_pr = r#"test "sibling for-rows each scope their own --menu anchor cleanly and Escape dismisses"
  event opened
  expect route list
  tap "open_b"
  expect state open_id == some("b")
  press key "Escape"
  expect state open_id == none
  expect state dismissed == 1
"#;

    let files = [("main.pr", main), ("main.test.pr", test_pr)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("for-row anchor fixture refused:\n{}", r.text(&files)),
    };
    let tested = test_folder(&built, &files, "for-row-anchors");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "for-row anchor failures:\n{}", failures.join("\n\n"));
}

#[test]
fn wave2_nested_components_and_keyed_for_rows_work_end_to_end() {
    let main = r#"shape Plan
  id: string
  label: string

routes nav
  shop "/"

event client opened()

component App
  state picked = ""
  state modal_open = false
  state email = ""
  state submitted = false
  state focused_input = false

  on opened
    start

  action start
    nav = push(nav, path("shop"))

  action choose(id: string)
    picked = id

  action toggle_modal
    modal_open = not modal_open

  action close_modal
    modal_open = false

  action set_email(v: string)
    email = v

  action submit_email
    submitted = true

  action clear_focus
    focused_input = false

  view
    for e in stack(nav) key=e.id
      Shop(
        picked=picked,
        modal_open=modal_open,
        email=email,
        focused_input=focused_input,
        choose=choose,
        toggle_modal=toggle_modal,
        close_modal=close_modal,
        set_email=set_email,
        submit_email=submit_email,
        clear_focus=clear_focus
      )

component Shop
  props
    picked: string
    modal_open: boolean
    email: string
    focused_input: boolean
    choose: action(string)
    toggle_modal: action
    close_modal: action
    set_email: action(string)
    submit_email: action
    clear_focus: action

  state plans = [Plan(id="pro", label="Pro Plan"), Plan(id="max", label="Max Plan")]

  view
    column
      // Unambiguous nested component with overlay + focus + input
      HeaderBar(
        modal_open=modal_open,
        email=email,
        focused_input=focused_input,
        toggle_modal=toggle_modal,
        close_modal=close_modal,
        set_email=set_email,
        submit_email=submit_email,
        clear_focus=clear_focus
      )

      // Repeated nested component disambiguated by `in "<scope>"`
      PlanCard(title="Annual", pick=choose("annual")) id="annual"
      PlanCard(title="Monthly", pick=choose("monthly")) id="monthly"

      // Mixed standalone + keyed `for` list with the SAME inner id ("buy")
      for p in plans key=p.id
        PlanRow(title=p.label, pick=choose(p.id)) id="row"

      // Inline `for` loop with nested `if` guard
      for p in plans key=p.id
        column
          text p.label id="inline_label"
          button id="inline_pick" press=choose(p.id)
            text p.label
          if picked == p.id
            text "Selected" id="selected_badge"

component HeaderBar
  props
    modal_open: boolean
    email: string
    focused_input: boolean
    toggle_modal: action
    close_modal: action
    set_email: action(string)
    submit_email: action
    clear_focus: action

  view
    column
      button id="open_modal" anchor="--help" press=toggle_modal
        text "Help"
      if modal_open
        overlay anchor="--help" placement="bottom-start" trap-focus=true dismiss=close_modal
          column
            text "Contact Support" id="modal_title"
            input id="support_email" label="Email" value=email change=set_email submit=submit_email focus=focused_input blur=clear_focus
            button id="modal_done" press=close_modal
              text "Done"

component PlanCard
  props
    title: string
    pick: action

  view
    column
      text title id="card_title"
      button id="buy" press=pick
        text title

component PlanRow
  props
    title: string
    pick: action

  view
    button id="buy" press=pick
      text title
"#;

    let test_pr = r#"test "nested components, scopes, component-for, inline-for, and nested overlays all resolve"
  event opened
  expect route shop

  // Unambiguous nested component + overlay + focus + type + key "Enter"
  expect missing "modal_title"
  tap "open_modal"
  expect has "modal_title"
  expect text "modal_title" == "Contact Support"
  focus "support_email"
  expect focused "support_email"
  type "support_email" "hi@nuxie.io"
  type "support_email" key "Enter"
  expect state email == "hi@nuxie.io"
  expect state submitted == true
  blur "support_email"
  expect focused none
  tap "modal_done"
  expect missing "modal_title"

  // Scoped repeated components
  expect text "card_title" in "annual" == "Annual"
  expect text "card_title" in "monthly" == "Monthly"
  tap "buy" in "monthly"
  expect state picked == "monthly"
  tap "buy" in "annual"
  expect state picked == "annual"

  // Component-row `for` via Row(...) id="row" (leads) AND nested id="buy"
  expect text "row" key="pro" == "Pro Plan"
  tap "row" key="max"
  expect state picked == "max"
  tap "buy" key="pro"
  expect state picked == "pro"
  expect missing "row" key="enterprise"

  // Inline `for` + inner `if` guard
  expect text "inline_label" key="pro" == "Pro Plan"
  expect has "selected_badge" key="pro"
  expect missing "selected_badge" key="max"
  tap "inline_pick" key="max"
  expect state picked == "max"
  expect has "selected_badge" key="max"
  expect missing "selected_badge" key="pro"
  expect missing "inline_pick" key="ghost"
"#;

    let files = [("main.pr", main), ("main.test.pr", test_pr)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("wave2 end-to-end fixture refused:\n{}", r.text(&files)),
    };
    let tested = test_folder(&built, &files, "wave2-e2e");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "wave2 end-to-end failures:\n{}", failures.join("\n\n"));

    // Verify missing row key failure reports present keys cleanly!
    let bad_key_test = r#"test "missing row key diagnostic"
  event opened
  tap "inline_pick" key="ghost"
"#;
    let bad_files = [("main.pr", main), ("main.test.pr", bad_key_test)];
    let bad_built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &bad_files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("missing-key fixture refused:\n{}", r.text(&bad_files)),
    };
    let bad_tested = test_folder(&bad_built, &bad_files, "wave2-missing-key");
    let msg = bad_tested[0]
        .failure
        .as_ref()
        .expect("missing row key must fail")
        .to_string();
    assert!(
        msg.contains("no row has key `\"ghost\"`") && msg.contains("`\"pro\"`") && msg.contains("`\"max\"`"),
        "expected missing row key diagnostic with present keys, got:\n{msg}"
    );
}

#[test]
fn wave2_all_row_key_types_mixed_disambiguation_and_nested_for_keys_work() {
    let main = r#"type Tier = enum<"free", "pro">

shape EnumRow
  tier: Tier
  label: string

shape NumRow
  id: number
  label: string

shape BoolRow
  active: boolean
  label: string

shape DurRow
  wait: duration
  label: string

shape Group
  id: string
  children: EnumRow[]

routes nav
  home "/"

event client opened()

component App
  state hit = ""

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action mark(tag: string)
    hit = tag

  view
    for e in stack(nav) key=e.id
      Home(mark=mark)

component Home
  props
    mark: action(string)

  state enum_rows = [EnumRow(tier="free", label="Free"), EnumRow(tier="pro", label="Pro")]
  state num_rows = [NumRow(id=0, label="Zero"), NumRow(id=-3, label="MinusThree")]
  state bool_rows = [BoolRow(active=true, label="On"), BoolRow(active=false, label="Off")]
  state dur_rows = [DurRow(wait=500ms, label="HalfSec"), DurRow(wait=2s, label="TwoSec")]
  state groups = [Group(id="g1", children=[EnumRow(tier="pro", label="NestedPro")])]

  view
    column
      // Standalone + keyed `for` sharing nested component id="buy"
      BuyButton(label="Standalone", pick=mark("standalone"))
      for r in enum_rows key=r.tier
        BuyButton(label=r.label, pick=mark(`enum:${r.label}`))
      for r in num_rows key=r.id
        button id="num_btn" press=mark(`num:${r.label}`)
          text r.label
      for r in bool_rows key=r.active
        button id="bool_btn" press=mark(`bool:${r.label}`)
          text r.label
      for r in dur_rows key=r.wait
        button id="dur_btn" press=mark(`dur:${r.label}`)
          text r.label
      for g in groups key=g.id
        column
          for c in g.children key=c.tier
            button id="nested_btn" press=mark(`nested:${g.id}:${c.label}`)
              text c.label

component BuyButton
  props
    label: string
    pick: action
  view
    button id="buy" press=pick
      text label
"#;

    let test_pr = r#"test "mixed standalone + enum, number (-0.0), bool, duration, and 2-level nested for keys"
  event opened
  tap "buy"
  expect state hit == "standalone"
  tap "buy" key="pro"
  expect state hit == "enum:Pro"
  tap "num_btn" key=-0.0
  expect state hit == "num:Zero"
  tap "num_btn" key=-3
  expect state hit == "num:MinusThree"
  tap "bool_btn" key=true
  expect state hit == "bool:On"
  tap "bool_btn" key=false
  expect state hit == "bool:Off"
  tap "dur_btn" key=500ms
  expect state hit == "dur:HalfSec"
  tap "dur_btn" key=2s
  expect state hit == "dur:TwoSec"
  tap "nested_btn" key="g1", "pro"
  expect state hit == "nested:g1:NestedPro"
"#;

    let files = [("main.pr", main), ("main.test.pr", test_pr)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("wave2 key-types fixture refused:\n{}", r.text(&files)),
    };
    let tested = test_folder(&built, &files, "wave2-key-types");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "wave2 key-types failures:\n{}", failures.join("\n\n"));

    // Verify all compile-time refusals:
    // 1. Bad enum member
    let bad_enum = "test \"bad enum\"\n  event opened\n  tap \"buy\" key=\"vip\"\n";
    let r = match compile(&Folder { root: ROOT, header: HEADER, files: &[("main.pr", main), ("main.test.pr", bad_enum)], assets: &[], drawings: &[] }) {
        Compiled::Refused(r) => r,
        Compiled::Built(_) => panic!("unknown enum member key must be refused"),
    };
    assert!(r.refusals.iter().any(|x| x.id == "test.key_type_mismatch"), "got {:?}", r.refusals);

    // 2. Wrong key count for 2-level nested `for`
    let bad_count = "test \"bad count\"\n  event opened\n  tap \"nested_btn\" key=\"g1\"\n";
    let r = match compile(&Folder { root: ROOT, header: HEADER, files: &[("main.pr", main), ("main.test.pr", bad_count)], assets: &[], drawings: &[] }) {
        Compiled::Refused(r) => r,
        Compiled::Built(_) => panic!("wrong key count must be refused"),
    };
    assert!(r.refusals.iter().any(|x| x.id == "test.key_type_mismatch"), "got {:?}", r.refusals);

    // 3. `take` with ambiguous standalone + for-row bare id must refuse with `test.ambiguous_id`
    let main_with_take = format!("{main}\ntake walk\n  event opened\n  tap \"buy\"\n");
    let r = match compile(&Folder { root: ROOT, header: HEADER, files: &[("main.pr", &main_with_take)], assets: &[], drawings: &[] }) {
        Compiled::Refused(r) => r,
        Compiled::Built(_) => panic!("ambiguous bare id in take must be refused"),
    };
    assert!(r.refusals.iter().any(|x| x.id == "test.ambiguous_id"), "got {:?}", r.refusals);

    // 4. `moment` key refused with `test.key_type_mismatch`
    let moment_main = r#"shape EventRow
  at: moment
  title: string

routes nav
  home "/"

event client opened()

component App
  resource items: EventRow[] needs client
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(items=items, leave=leave)

component Home
  props
    items: EventRow[]
    leave: action
  view
    column
      for item in items key=item.at
        button id="ev" press=leave
          text item.title
"#;
    let moment_test = "test \"moment key\"\n  event opened\n  tap \"ev\" key=0\n";
    let r = match compile(&Folder { root: ROOT, header: HEADER, files: &[("main.pr", moment_main), ("main.test.pr", moment_test)], assets: &[], drawings: &[] }) {
        Compiled::Refused(r) => r,
        Compiled::Built(_) => panic!("moment key must be refused"),
    };
    assert!(r.refusals.iter().any(|x| x.id == "test.key_type_mismatch"), "got {:?}", r.refusals);
}

#[test]
fn wave2_slot_children_in_receiver_for_scope_alias_and_diagnostics() {
    // 1. Slot children rendered inside a receiver's keyed `for` loop (both
    //    unspecialized inline `for`, specialized dynamic-color `for`, and
    //    component-row `for`), plus component use `id` matching its root
    //    element `id` (`Card id="buy"` with root `button id="buy"`).
    let main = r#"routes nav
  home "/"

event client opened()

component App
  state hit = ""

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action mark(tag: string)
    hit = tag

  view
    for e in stack(nav) key=e.id
      Home(mark=mark)

component Home
  props
    mark: action(string)

  view
    column
      Repeat id="plain_repeat"
        button id="plain_btn" press=mark("plain")
          text "Plain"
      StyledRepeat id="styled_repeat"
        button id="styled_btn" press=mark("styled")
          text "Styled"
      RowRepeat id="row_repeat"
        button id="row_btn" press=mark("row")
          text "Row"
      NestedStyledRepeat id="nested_styled"
        button id="nested_styled_btn" press=mark("nested-styled")
          text "NestedStyled"
      DualRepeat id="dual"
        button id="dual_btn" press=mark("dual")
          text "Dual"
      Card id="buy" press=mark("card-buy")
      Card id="monthly" press=mark("card-monthly")
      Outer id="outer" press=mark("nested")

component Repeat
  slot
  state keys = ["a", "b"]
  view
    column
      for x in keys key=x
        column
          children

component StyledRepeat
  slot
  state bright = true
  state keys = ["x", "y"]
  view
    column color=(bright ? #2563EB : #EF4444)
      for k in keys key=k
        column
          children

component NestedStyledRepeat
  slot
  state bright = true
  state outer_keys = ["x"]
  state inner_keys = ["y"]
  view
    column
      for a in outer_keys key=a
        column
          for b in inner_keys key=b
            column color=(bright ? #2563EB : #EF4444)
              children

component DualRepeat
  slot
  state first_keys = ["a"]
  state second_keys = ["b"]
  view
    column
      for a in first_keys key=a
        RowWrap id="first"
          children
      for b in second_keys key=b
        RowWrap id="second"
          children

component RowRepeat
  slot
  state keys = ["r1", "r2"]
  view
    column
      for k in keys key=k
        RowWrap
          children

component RowWrap
  slot
  view
    column
      children

component Card
  props
    press: action
  view
    button id="buy" press=press
      text "Buy"

component Outer
  props
    press: action
  view
    Inner id="inner" press=press

component Inner
  props
    press: action
  view
    button id="deep" press=press
      text "Deep"
"#;

    let test_pr = r#"test "receiver-for slot children and scope alias disambiguation work"
  event opened
  expect has "plain_btn" in "plain_repeat" key="a"
  expect missing "plain_btn" in "plain_repeat" key="z"
  tap "plain_btn" in "plain_repeat" key="b"
  expect state hit == "plain"
  expect has "styled_btn" in "styled_repeat" key="x"
  expect missing "styled_btn" in "styled_repeat" key="missing"
  tap "styled_btn" in "styled_repeat" key="y"
  expect state hit == "styled"
  expect has "row_btn" in "row_repeat" key="r1"
  expect missing "row_btn" in "row_repeat" key="r9"
  tap "row_btn" in "row_repeat" key="r2"
  expect state hit == "row"
  expect has "nested_styled_btn" in "nested_styled" key="x", "y"
  expect missing "nested_styled_btn" in "nested_styled" key="x", "z"
  tap "nested_styled_btn" in "nested_styled" key="x", "y"
  expect state hit == "nested-styled"
  expect has "dual_btn" in "dual" in "first" key="a"
  expect missing "dual_btn" in "dual" in "first" key="b"
  expect has "dual_btn" in "dual" in "second" key="b"
  expect missing "dual_btn" in "dual" in "second" key="a"
  tap "dual_btn" in "dual" in "second" key="b"
  expect state hit == "dual"
  tap "buy" in "buy"
  expect state hit == "card-buy"
  tap "buy" in "monthly"
  expect state hit == "card-monthly"
  tap "deep" in "outer" in "inner"
  expect state hit == "nested"
"#;

    let files = [("main.pr", main), ("main.test.pr", test_pr)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("wave2 receiver-for fixture refused:\n{}", r.text(&files)),
    };
    let tested = test_folder(&built, &files, "wave2-receiver-for");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "wave2 receiver-for failures:\n{}", failures.join("\n\n"));

    // Unqualified target across two receiver `for` loops with distinct scopes must refuse as `test.ambiguous_id`.
    let ambig_dual = "test \"ambiguous dual\"\n  event opened\n  tap \"dual_btn\" in \"dual\" key=\"a\"\n";
    let r = match compile(&Folder { root: ROOT, header: HEADER, files: &[("main.pr", main), ("main.test.pr", ambig_dual)], assets: &[], drawings: &[] }) {
        Compiled::Refused(r) => r,
        Compiled::Built(_) => panic!("unqualified dual receiver loop target must be refused as ambiguous"),
    };
    assert!(r.refusals.iter().any(|x| x.id == "test.ambiguous_id"), "got {:?}", r.refusals);

    // Missing `key=` on slot child inside receiver's `for` loop is refused with `test.not_built`.
    let missing_key = "test \"missing key\"\n  event opened\n  expect missing \"plain_btn\" in \"plain_repeat\"\n";
    let r = match compile(&Folder { root: ROOT, header: HEADER, files: &[("main.pr", main), ("main.test.pr", missing_key)], assets: &[], drawings: &[] }) {
        Compiled::Refused(r) => r,
        Compiled::Built(_) => panic!("slot child inside receiver `for` without `key=` must be refused"),
    };
    assert!(r.refusals.iter().any(|x| x.id == "test.not_built"), "got {:?}", r.refusals);

    // Multi-qualifier failing later scope blames `"bad"` and lists nested `"inner"`.
    let bad_later_scope = "test \"bad later scope\"\n  event opened\n  tap \"deep\" in \"outer\" in \"bad\"\n";
    let r = match compile(&Folder { root: ROOT, header: HEADER, files: &[("main.pr", main), ("main.test.pr", bad_later_scope)], assets: &[], drawings: &[] }) {
        Compiled::Refused(r) => r,
        Compiled::Built(_) => panic!("bad later scope must be refused"),
    };
    let scope_err = r.refusals.iter().find(|x| x.id == "test.unknown_scope").expect("expected test.unknown_scope");
    assert!(scope_err.message.contains("`bad`"), "expected message to blame `bad`, got: {}", scope_err.message);
    assert!(scope_err.message.contains("\"inner\""), "expected message to list nested \"inner\", got: {}", scope_err.message);

    // Bare `for`-row target inside `take` gives a `take`-safe remedy (does not advise adding `key=` inside `take`).
    let take_row = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(leave=leave)

component Home
  props
    leave: action
  state rows = ["a", "b"]
  view
    column
      for r in rows key=r
        button id="row_btn" press=leave
          text r

take walk
  event opened
  tap "row_btn"
"#;
    let r = match compile(&Folder { root: ROOT, header: HEADER, files: &[("main.pr", take_row)], assets: &[], drawings: &[] }) {
        Compiled::Refused(r) => r,
        Compiled::Built(_) => panic!("bare for-row in take must be refused"),
    };
    let row_err = r.refusals.iter().find(|x| x.id == "test.not_built").expect("expected test.not_built");
    assert!(row_err.message.contains("`take`"), "expected take-specific message, got: {}", row_err.message);

    // Cross-file receiver loop span collision: two files define `for` loops at
    // identical line/column coordinates (one string-keyed, one number-keyed),
    // both forwarding `children` inside one receiver.
    let alpha = "component Alpha\n  slot\n  state ks = [\"a\"]\n  view\n    column\n      for k in ks key=k\n        column\n          children\n";
    let bravo = "component Bravo\n  slot\n  state ns = [1]\n  view\n    column\n      for n in ns key=n\n        column\n          children\n";
    let cross_main = r#"use Alpha from "alpha"
use Bravo from "bravo"

routes nav
  home "/"

event client opened()

component App
  state hit = 0
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action bump
    hit = hit + 1
  view
    for e in stack(nav) key=e.id
      Home(bump=bump)

component Home
  props
    bump: action
  view
    DualHost
      button id="btn" press=bump
        text "Hit"

component DualHost
  slot
  view
    column
      Alpha
        children
      Bravo
        children
"#;
    let cross_test = "test \"cross-file same-span receiver loops stay distinct\"\n  event opened\n  expect has \"btn\" key=\"a\"\n  expect has \"btn\" key=1\n  tap \"btn\" key=1\n  expect state hit == 1\n";
    let cross_files = [
        ("main.pr", cross_main),
        ("alpha.pr", alpha),
        ("bravo.pr", bravo),
        ("main.test.pr", cross_test),
    ];
    let cross_built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &cross_files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("cross-file receiver loop fixture refused:\n{}", r.text(&cross_files)),
    };
    let cross_tested = test_folder(&cross_built, &cross_files, "wave2-cross-file-spans");
    let cross_failures: Vec<String> = cross_tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&cross_tested), "cross-file receiver loop failures:\n{}", cross_failures.join("\n\n"));

    // Performance/meter regression: a screen invoking a large ID-free SVG icon
    // component 30 times with 1,500 test steps (50 rounds of 30 taps) trips
    // `limit.work` without subtree pruning, and stays well within budget with it.
    let mut icon_branches = String::new();
    for i in 0..30 {
        icon_branches.push_str(&format!(
            "      if idx == {i}\n        svg viewBox=\"0 0 24 24\" width=24\n          path d=\"M0 0L24 24\" fill=#111111\n          circle cx=12 cy=12 r=6 fill=#222222\n          rect x=2 y=2 width=4 height=4 fill=#333333\n"
        ));
    }
    let mut buttons = String::new();
    for i in 0..30 {
        buttons.push_str(&format!(
            "      button id=\"b{i}\" label=\"B{i}\" press=bump\n        HeavyIcon(idx={i})\n"
        ));
    }
    let mut taps = String::new();
    for _ in 0..50 {
        for i in 0..30 {
            taps.push_str(&format!("  tap \"b{i}\"\n"));
        }
    }
    let heavy_main = format!(
        "routes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  state count = 0\n  on opened\n    start\n  action start\n    nav = push(nav, path(\"home\"))\n  action bump\n    count = count + 1\n  view\n    for e in stack(nav) key=e.id\n      Home(bump=bump)\n\ncomponent Home\n  props\n    bump: action\n  view\n    column\n{buttons}\ncomponent HeavyIcon\n  props\n    idx: number\n  view\n    box width=24 height=24\n{icon_branches}"
    );
    let heavy_test = format!(
        "test \"many taps beside heavy ID-free icon subtrees stay within work budget\"\n  event opened\n{taps}  expect state count == 1500\n"
    );
    let heavy_files = [("main.pr", heavy_main.as_str()), ("main.test.pr", heavy_test.as_str())];
    let heavy_built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &heavy_files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("heavy icon subtree fixture refused:\n{}", r.text(&heavy_files)),
    };
    let heavy_tested = test_folder(&heavy_built, &heavy_files, "wave2-heavy-icons");
    let heavy_failures: Vec<String> = heavy_tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&heavy_tested), "heavy icon subtree failures:\n{}", heavy_failures.join("\n\n"));
}

#[test]
fn wave_a1_collections_open_match_and_spread_execute_end_to_end() {
    let main_pr = r#"routes nav
  home "/"

event client opened()

shape Profile
  id: string
  name: string
  age: number

shape Overview
  mrr: number
  churn: number
  internal_only: string

shape Summary
  mrr: number
  churn: number
  status: string
  tier: string = "standard"

component App
  state count = 0
  state nums: number[] = [1, 2, 2, 3]
  state tier: string = "trial"
  state code: number = -0.0
  state profile = Profile(..Profile(id="1", name="Old", age=28), name="Ada")
  state ov = Overview(mrr=500, churn=1, internal_only="skip")
  derive all = true

  derive summary = Summary(..ov, status=match tier { case "free", "trial" => "starter", case _ => "paid" })
  derive has_two = contains(nums, 2)
  derive two_count = count(nums, x => x == 2)
  derive any_gt_2 = any(nums, x => x > 2)
  derive all_pos = all(nums, x => x > 0)
  derive first_gt_1 = find(nums, x => x > 1) ?? -1

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action remove
    nums = remove(nums, 2)
    profile = Profile(..profile, name="Levi")
    tier = "enterprise"
    code = 404
    match code
      case 0
      case 404, 500
        count = count + 1
      case _
        count = count + 10

  view
    for e in stack(nav) key=e.id
      Screen(
        tier=tier,
        code=code,
        profile_name=profile.name,
        profile_age=profile.age,
        summary_mrr=summary.mrr,
        summary_status=summary.status,
        summary_tier=summary.tier,
        two_count=two_count,
        first_gt_1=first_gt_1,
        has_two=has_two,
        any_gt_2=any_gt_2,
        all_pos=all_pos,
        on_go=remove
      )

component Screen
  props
    tier: string
    code: number
    profile_name: string
    profile_age: number
    summary_mrr: number
    summary_status: string
    summary_tier: string
    two_count: number
    first_gt_1: number
    has_two: boolean
    any_gt_2: boolean
    all_pos: boolean
    on_go: action
  view
    column
      match tier
        case "free", "trial" => text "Starter View" id="tier_starter"
        case "pro", "enterprise" => text "Paid View" id="tier_paid"
        case _ => text "Other View" id="tier_other"
      match code
        case 0 => text "Zero" id="code_zero"
        case 404, 500 => text "Error" id="code_err"
        case _ => text "Other" id="code_other"
      text `${profile_name}:${profile_age}` id="profile"
      text `${summary_mrr}:${summary_status}:${summary_tier}` id="summary"
      text `${two_count}:${first_gt_1}:${has_two ? "y" : "n"}:${any_gt_2 ? "y" : "n"}:${all_pos ? "y" : "n"}` id="stats"
      button id="go" press=on_go
        text "Go"
"#;
    let test_pr = r#"test "wave A1 end-to-end collections, open-value match, and shape spread"
  event opened
  expect has "tier_starter"
  expect missing "tier_paid"
  expect has "code_zero"
  expect missing "code_err"
  expect text "profile" == "Ada:28"
  expect text "summary" == "500:starter:standard"
  expect text "stats" == "2:2:y:y:y"
  tap "go"
  expect has "tier_paid"
  expect missing "tier_starter"
  expect has "code_err"
  expect missing "code_zero"
  expect text "profile" == "Levi:28"
  expect text "summary" == "500:paid:standard"
  expect text "stats" == "0:3:n:y:y"
  expect state count == 0
  tap "go"
  expect state count == 1
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("Wave A1 end-to-end fixture refused:\n{}", r.text(&files)),
    };
    let tested = test_folder(&built, &files, "wave-a1-e2e");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "Wave A1 end-to-end failures:\n{}", failures.join("\n\n"));
}

#[test]
fn wave_b1_enums_append_toggle_views_in_place_and_keep_if_case_e2e() {
    let main_pr = r#"enum Panel
  closed
  creating(draft: string)
  searching(query: string)

routes nav
  home "/"

event client opened()

component App
  state panel: Panel = closed  persist
  state tags: string[] = ["alpha"]
  state opt_nums: option<number>[] = []
  state eval_count = 0

  derive is_open = not (panel is closed)
  derive active_text = match panel { case creating(d), searching(d) => d, case closed => "none" }

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action open_creating(seed: string)
    panel = creating(seed)

  action edit_draft(next: string)
    panel = Panel.creating(next)

  action open_searching(q: string)
    panel = searching(q)

  action close_panel
    panel = closed

  action add_tag(t: string)
    tags = append(tags, t)

  action flip_tag(t: string)
    tags = toggle(tags, t)

  action push_opt(n: number)
    opt_nums = append(opt_nums, n)

  view
    for e in stack(nav) key=e.id
      Screen(
        panel=panel,
        tags=tags,
        opt_len=length(opt_nums),
        is_open=is_open,
        active_text=active_text,
        on_open_creating=open_creating,
        on_edit_draft=edit_draft,
        on_open_searching=open_searching,
        on_close=close_panel,
        on_add_tag=add_tag,
        on_flip_tag=flip_tag,
        on_push_opt=push_opt
      )

component InlineCounter
  state clicks = 0
  action bump
    clicks = clicks + 1
  view
    column
      text `inline:${clicks}` id="inline_count"
      button id="inline_bump" press=bump
        text "Bump"

component KeptClosedCounter
  state clicks = 0
  action bump
    clicks = clicks + 1
  view
    column
      text `kept_closed:${clicks}` id="kept_closed_count"
      button id="kept_closed_bump" press=bump
        text "Bump"

component KeptCreatingCounter
  state clicks = 0
  action bump
    clicks = clicks + 1
  view
    column
      text `kept_creating:${clicks}` id="kept_creating_count"
      button id="kept_creating_bump" press=bump
        text "Bump"

component Screen
  props
    panel: Panel
    tags: string[]
    opt_len: number
    is_open: boolean
    active_text: string
    on_open_creating: action(string)
    on_edit_draft: action(string)
    on_open_searching: action(string)
    on_close: action
    on_add_tag: action(string)
    on_flip_tag: action(string)
    on_push_opt: action(number)
  view
    column
      text `${is_open ? "open" : "shut"}:${active_text}` id="summary"
      text `${length(tags)}:${opt_len}` id="counts"

      // 1. In-place view update on same active variant: editing `draft` while in `creating`
      //    MUST preserve focus on `draft_input` AND preserve child `InlineCounter` local state!
      if case creating(draft) = panel
        column
          input id="draft_input" label="Draft" value=draft change=on_edit_draft
          InlineCounter()
      else if case searching(q) = panel
        text `search:${q}` id="search_view"
      else
        text "closed_view" id="closed_view"

      // 2. Retained `keep if case` with zero binders and wildcard payload:
      //    starts hidden (panel is closed initially -> creating(_) does not match),
      //    never faults on non-match, and preserves child state across hide/show transitions!
      keep if case closed = panel
        KeptClosedCounter()
      keep if case creating(_) = panel
        KeptCreatingCounter()

      button id="btn_open_create" press=on_open_creating("a")
        text "Create"
      button id="btn_open_search" press=on_open_searching("rust")
        text "Search"
      button id="btn_close" press=on_close
        text "Close"
      button id="btn_append" press=on_add_tag("beta")
        text "Append"
      button id="btn_toggle_beta" press=on_flip_tag("beta")
        text "Toggle Beta"
      button id="btn_push_opt" press=on_push_opt(7)
        text "Push Opt"
"#;
    let test_pr = r#"test "wave B1 enums, append/toggle, in-place payload updates, and keep if case retention"
  event opened
  expect state panel is closed
  expect state panel == closed
  expect state panel == Panel.closed
  expect text "summary" == "shut:none"
  expect has "closed_view"
  expect text "kept_closed_count" == "kept_closed:0"
  tap "kept_closed_bump"
  expect text "kept_closed_count" == "kept_closed:1"

  // Transition to `creating("a")`: `kept_closed` hides, `kept_creating` mounts for first time.
  tap "btn_open_create"
  expect state panel is creating
  expect state panel is Panel.creating
  expect state panel == creating("a")
  expect state panel == Panel.creating("a")
  expect text "summary" == "open:a"
  expect text "inline_count" == "inline:0"
  expect text "kept_creating_count" == "kept_creating:0"
  tap "inline_bump"
  tap "kept_creating_bump"
  expect text "inline_count" == "inline:1"
  expect text "kept_creating_count" == "kept_creating:1"

  // Focus `draft_input` and type while staying in `creating`:
  // MUST update in place WITHOUT losing focus OR resetting `inline_count`!
  focus "draft_input"
  expect focused "draft_input"
  type "draft_input" "ab"
  expect state panel == creating("ab")
  expect text "summary" == "open:ab"
  expect focused "draft_input"
  expect text "inline_count" == "inline:1"

  // Switch to `searching("rust")`, then back to `closed` and `creating("a")`:
  // `kept_closed` and `kept_creating` retain their local click counts across hide/show!
  tap "btn_open_search"
  expect state panel is searching
  expect text "search_view" == "search:rust"
  tap "btn_close"
  expect state panel is closed
  expect text "kept_closed_count" == "kept_closed:1"
  tap "btn_open_create"
  expect state panel == creating("a")
  expect text "kept_creating_count" == "kept_creating:1"

  // `append`, `toggle`, and `option<T>[]` auto-lifting
  expect text "counts" == "1:0"
  tap "btn_append"
  expect text "counts" == "2:0"
  tap "btn_toggle_beta"
  expect text "counts" == "1:0"
  tap "btn_toggle_beta"
  expect text "counts" == "2:0"
  tap "btn_push_opt"
  expect text "counts" == "2:1"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("Wave B1 end-to-end fixture refused:\n{}", r.text(&files)),
    };
    let tested = test_folder(&built, &files, "wave-b1-e2e");
    let failures: Vec<String> = tested.iter().filter_map(|t| t.failure.as_ref().map(ToString::to_string)).collect();
    assert!(passed(&tested), "Wave B1 end-to-end failures:\n{}", failures.join("\n\n"));
}

#[test]
fn wave_c2a_resource_retry_stories_cover_deadlines_exhaustion_cancellation_terminal_and_resume() {
    let main_pr = r#"
shape Catalog
  label: string

source fetch_catalog(region: string): Catalog  needs client

routes nav
  home "/"

event client opened()

component App
  state region = "us"
  state online = true
  resource catalog = fetch_catalog(region) when online retry=backoff(2, base=500ms, max=5s)
  derive status = pending(catalog) ? "loading" : (failed(catalog) ? "failed" : catalog.label)

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action switch_eu
    region = "eu"

  action go_offline
    online = false

  action go_online
    online = true

  action reload
    refresh catalog

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(
          status=status,
          switch_eu=switch_eu,
          go_offline=go_offline,
          go_online=go_online,
          reload=reload
        )

component Home
  props
    status: string
    switch_eu: action
    go_offline: action
    go_online: action
    reload: action
  view
    column
      text status id="status"
      button id="eu" press=switch_eu
        text "EU"
      button id="offline" press=go_offline
        text "Offline"
      button id="online" press=go_online
        text "Online"
      button id="reload" press=reload
        text "Reload"
"#;

    let test_pr = r#"
test "retry backoff boundaries and recovery"
  event opened
  expect called fetch_catalog region="us"
  expect text "status" == "loading"
  fetch_catalog fails "offline"
  // Still pending during backoff wait (not failed yet)
  expect text "status" == "loading"
  clock + 499ms
  expect not called fetch_catalog
  clock + 1ms
  expect called fetch_catalog region="us"
  fetch_catalog fails "timeout"
  expect text "status" == "loading"
  clock + 999ms
  expect not called fetch_catalog
  clock + 1ms
  expect called fetch_catalog region="us"
  fetch_catalog answers label="Recovered US"
  expect text "status" == "Recovered US"

test "retry exhaustion exposes final failure"
  event opened
  expect called fetch_catalog region="us"
  fetch_catalog fails "offline"
  clock + 500ms
  expect called fetch_catalog region="us"
  fetch_catalog fails "offline"
  clock + 1s
  expect called fetch_catalog region="us"
  fetch_catalog fails "error"
  expect text "status" == "failed"
  clock + 5s
  expect not called fetch_catalog

test "terminal refused fails immediately without retrying"
  event opened
  expect called fetch_catalog region="us"
  fetch_catalog fails "refused"
  expect text "status" == "failed"
  clock + 5s
  expect not called fetch_catalog

test "arg change, when false, and refresh cancel backoff cleanly"
  event opened
  expect called fetch_catalog region="us"
  fetch_catalog fails "offline"
  // Arg change cancels backoff and dispatches fresh attempt immediately
  tap "eu"
  expect called fetch_catalog region="eu"
  fetch_catalog fails "offline"
  // `when` false cancels backoff; clock advancing past 500ms does not fire
  tap "offline"
  clock + 2s
  expect not called fetch_catalog
  // `when` true starts fresh attempt
  tap "online"
  expect called fetch_catalog region="eu"
  fetch_catalog fails "offline"
  // Explicit refresh cancels backoff immediately
  tap "reload"
  expect called fetch_catalog region="eu"
  fetch_catalog answers label="EU Live"
  expect text "status" == "EU Live"

test "app closes and app opens catches up overdue retry"
  event opened
  expect called fetch_catalog region="us"
  fetch_catalog fails "offline"
  app closes
  clock + 2s
  app opens
  expect called fetch_catalog region="us"
  fetch_catalog answers label="After Resume"
  expect text "status" == "After Resume"
"#;

    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("Wave C2a retry stories refused:\n{}", r.text(&files)),
    };
    let tested = test_folder(&built, &files, "wave-c2a-retry");
    let failures: Vec<String> = tested
        .iter()
        .filter_map(|t| t.failure.as_ref().map(ToString::to_string))
        .collect();
    assert!(
        passed(&tested),
        "Wave C2a retry story failures:\n{}",
        failures.join("\n\n")
    );
}

#[test]
fn drag_step_on_scene3d_canvas_and_orbit_model3d_passes_standalone_harness_without_drag_source() {
    const SCENE3D_SCRIPT: &str = r#"
type Inputs = {}
type Events = {}

return function(scene: Scene3D<Inputs, Events>)
    return {}
end
"#;
    const CANVAS_SCRIPT: &str = r#"
type Inputs = {}

return function(): Node<Inputs>
    return {}
end
"#;
    let main_pr = r#"use scene3d, canvas, model3d from "nux/graphics"

routes nav
  stage "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("stage"))
  view
    for e in stack(nav) key=e.id
      Stage()

component Stage
  view
    column width=320 height=640
      scene3d "scripts/arena.luau" id="arena" width=240 height=160
      canvas "scripts/pad.luau" id="pad" width=240 height=120
      model3d "assets/trophy.glb" id="trophy" width=120 height=120 orbit="drag"

take showcase
  event opened
  drag "arena" by 120 -30 from=0.25 0.5 duration=300ms
  drag "pad" by 80 20 from=0.5 0.5 duration=250ms
  drag "trophy" by 90 15 duration=200ms
"#;
    let test_pr = r#"test "drag steps on pointer-interactive graphics targets run cleanly"
  event opened
  expect route stage
  drag "arena" by 120 -30
  drag "pad" by 80 20
  drag "trophy" by 90 15
"#;

    let files = [
        ("main.pr", main_pr),
        ("main.test.pr", test_pr),
        ("scripts/arena.luau", SCENE3D_SCRIPT),
        ("scripts/pad.luau", CANVAS_SCRIPT),
    ];
    let assets = [Asset {
        path: "assets/trophy.glb",
        kind: AssetKind::Model3d,
        bytes: 1024,
    }];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &assets,
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("drag targets refused:\n{}", r.text(&files)),
    };

    let tables = primer_plan::decode_plan(&built.plan).expect("decode plan");
    let drag_sources = tables
        .element_objects
        .iter()
        .filter(|obj| primer_compile::engine_keys::type_symbol_for_key(obj.kind) == Some("DragSourceBase"))
        .count();
    assert_eq!(drag_sources, 0, "no DragSourceBase should be emitted");

    let tested = test_folder(&built, &files, "drag-pointer-targets");
    assert_eq!(tested.len(), 2, "expected 1 test + 1 take: {tested:?}");
    let failures: Vec<String> = tested
        .iter()
        .filter_map(|t| t.failure.as_ref().map(ToString::to_string))
        .collect();
    assert!(passed(&tested), "failures:\n{}", failures.join("\n\n"));
    for item in &tested {
        assert_eq!(
            item.needs_screen.len(),
            3,
            "{} should report 3 drag needs_screen entries: {:?}",
            item.name,
            item.needs_screen
        );
        assert!(item.needs_screen.iter().all(|s| s.step == "drag"));
    }
}
