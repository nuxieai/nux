//! Acceptance tests for bounded deterministic failure-path exploration
//! (`nux test --explore`), covering Spec §1.4 and the Foodvisor / Darkroom
//! silent-offline regressions.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_standalone_harness::{
    ExploreFindingKind, ExploreOptions, explore_folder, test_folder,
};
use primer_compile::Header;
use primer_folder::{Compiled, Folder, ROOT, compile, passed};

const HEADER: Header<'static> = Header {
    app: "app",
    experience: "explore-tests",
    version: 1,
};

fn compile_and_assert_passing(files: &[(&str, &str)]) -> primer_folder::Built {
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("compile refused:\n{}", r.text(files)),
    };
    let tested = test_folder(&built, files, "explore-tests");
    assert!(
        passed(&tested),
        "baseline tests must pass:\n{:#?}",
        tested
            .iter()
            .filter_map(|t| t.failure.as_ref().map(ToString::to_string))
            .collect::<Vec<_>>()
    );
    built
}

/// Foodvisor regression: `buy` clears a prior store-failure `notice` on dispatch,
/// `receipt` has a dead `case none` arm, and no `else` handler exists. On the
/// second purchase attempt (retry after store rejection), `purchase fails "offline"`
/// clears the spinner and leaves `notice == ""` — which differs from `pre_call`
/// (`notice == "Purchase failed..."`) yet equals `dispatched_idle`. Must be flagged!
#[test]
fn foodvisor_second_purchase_offline_retry_is_flagged_with_verified_repro() {
    let main_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"
  done "/done"

event client opened()

component App
  resource family = product(ios="io.foodvisor.inspo.family")
  mutation transaction: Purchase then receipt
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy
    notice = ""
    if not pending(transaction)
      send transaction = purchase(family)

  action receipt
    match transaction
      case some(result)
        if result.status == "completed"
          nav = replace(nav, path("done"))
        else if result.status == "failed"
          notice = "Purchase failed. Please try again."
      case none
        notice = "Please check your connection and try again."

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(busy=pending(transaction), notice=notice, buy=buy)
      if e.name == "done"
        Done()

component Paywall
  props
    busy: boolean
    notice: string
    buy: action

  view
    column
      if notice != ""
        text notice id="notice"
      button id="buy" disabled=busy press=buy
        text (busy ? "Processing..." : "Continue")

component Done
  view
    column
      text "Welcome" id="done"
"#;
    let test_pr = r#"
test "family purchase can fail and be retried"
  given family.id = "io.foodvisor.inspo.family"
  event opened
  expect route paywall
  tap "buy"
  expect called purchase product.id="io.foodvisor.inspo.family"
  purchase answers status="failed"
  expect route paywall
  expect state notice == "Purchase failed. Please try again."
  expect text "notice" == "Purchase failed. Please try again."
  tap "buy"
  purchase answers status="completed"
  expect route done
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    let silent_offline: Vec<_> = report
        .findings
        .iter()
        .filter(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::SilentTransportFailure {
                    extern_name,
                    code,
                    ..
                } if extern_name == "purchase" && code == "offline"
            )
        })
        .collect();

    // Must flag BOTH the first tap (line 6) AND the retry tap after store rejection (line 12).
    assert!(
        silent_offline.len() >= 2,
        "expected silent offline failure on both 1st and 2nd purchase tap, got: {:#?}",
        report.findings
    );
    let retry_finding = silent_offline
        .iter()
        .find(|f| f.repro_test.contains("purchase answers status=\"failed\""))
        .expect("second-purchase offline retry repro must include prior store rejection");
    assert!(retry_finding.repro_verified);
    assert!(retry_finding.repro_test.contains("purchase fails \"offline\""));
}

/// Adding an `else` transport-failure handler to Foodvisor fixes the silent
/// offline failure completely on both the first attempt and the retry.
#[test]
fn foodvisor_variant_with_else_handler_passes_cleanly() {
    let main_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"
  done "/done"

event client opened()

component App
  resource family = product(ios="io.foodvisor.inspo.family")
  mutation transaction: Purchase then receipt else receipt_failed
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy
    notice = ""
    if not pending(transaction)
      send transaction = purchase(family)

  action receipt(result: Purchase)
    if result.status == "completed"
      nav = replace(nav, path("done"))
    else if result.status == "failed"
      notice = "Purchase failed. Please try again."

  action receipt_failed(err: Failure)
    notice = "Please check your connection and try again."

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(busy=pending(transaction), notice=notice, buy=buy)
      if e.name == "done"
        Done()

component Paywall
  props
    busy: boolean
    notice: string
    buy: action

  view
    column
      if notice != ""
        text notice id="notice"
      button id="buy" disabled=busy press=buy
        text (busy ? "Processing..." : "Continue")

component Done
  view
    column
      text "Welcome" id="done"
"#;
    let test_pr = r#"
test "family purchase can fail and be retried"
  given family.id = "io.foodvisor.inspo.family"
  event opened
  tap "buy"
  purchase answers status="failed"
  expect text "notice" == "Purchase failed. Please try again."
  tap "buy"
  purchase answers status="completed"
  expect route done
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert!(
        report.findings.is_empty(),
        "Foodvisor with `else` handler should have zero findings, got: {:#?}",
        report.findings
    );
}

/// A loading spinner / disabled CTA that disappears when the call fails offline
/// is NOT failure handling — `dispatched_idle` (pending masked false) equals `settled`.
#[test]
fn spinner_only_response_is_flagged_as_silent_failure() {
    let main_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation order: Purchase then on_done
  state unlocked = false

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy
    if not pending(order)
      send order = purchase(yearly)

  action on_done(result: Purchase)
    if result.status == "completed"
      unlocked = true

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(busy=pending(order), buy=buy)

component Paywall
  props
    busy: boolean
    buy: action

  view
    column
      if busy
        text "Loading..." id="spinner"
      button id="buy" disabled=busy press=buy
        text "Subscribe"
"#;
    let test_pr = r#"
test "buy completes"
  given yearly.id = "app.yearly"
  event opened
  tap "buy"
  purchase answers status="completed"
  expect state unlocked == true
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert!(
        report.findings.iter().any(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::SilentTransportFailure {
                    extern_name,
                    code,
                    ..
                } if extern_name == "purchase" && code == "offline"
            ) && f.repro_verified
        }),
        "spinner-only purchase must be flagged as SilentTransportFailure, got: {:#?}",
        report.findings
    );
}

/// Darkroom positive fixture: reactive `failed(order)` / `failed(recovery)` banner
/// passes cleanly on BOTH initial offline failure AND repeated offline retries.
#[test]
fn darkroom_initial_and_repeated_offline_retry_passes_cleanly() {
    let main_pr = r#"
use product, purchase, restore, Purchase from "nux/store"

routes nav
  offer "/plus"

event client opened()

component App
  resource yearly = product(ios="darkroom.plus.yearly")
  state message = ""
  state attempted: enum<"none", "buy", "restore"> = "none"
  derive store_error = (attempted == "buy" and failed(order)) or (attempted == "restore" and failed(recovery))
  derive feedback = store_error ? "Unable to reach the App Store." : message
  derive busy = pending(order) or pending(recovery)
  mutation order: Purchase then purchased
  mutation recovery: Purchase then recovered

  on opened
    open

  action open
    nav = push(nav, path("offer"))

  action buy
    if not busy
      message = ""
      attempted = "buy"
      send order = purchase(yearly)

  action purchased(result: Purchase)
    if result.status == "failed"
      message = "Purchase failed. Please try again."

  action restore_plans
    if not busy
      message = ""
      attempted = "restore"
      send recovery = restore()

  action recovered(result: Purchase)
    if result.status == "failed"
      message = "Unable to restore purchases."

  view
    for e in stack(nav) key=e.id
      if e.name == "offer"
        Offer(busy=busy, message=feedback, buy=buy, restore=restore_plans)

component Offer
  props
    busy: boolean
    message: string
    buy: action
    restore: action

  view
    column
      if message != ""
        text message id="store_error"
      button id="buy" disabled=busy press=buy
        text "Buy"
      button id="restore" disabled=busy press=restore
        text "Restore"
"#;
    let test_pr = r#"
test "initial offline failure and repeated offline retry both surface reactive banner"
  given yearly.id = "darkroom.plus.yearly"
  event opened
  tap "buy"
  expect called purchase product.id="darkroom.plus.yearly"
  tap "buy"
  expect not called purchase
  purchase fails "offline"
  expect has "store_error"
  tap "restore"
  expect missing "store_error"
  restore fails "error"
  expect text "store_error" == "Unable to reach the App Store."
  tap "buy"
  expect called purchase product.id="darkroom.plus.yearly"
  expect missing "store_error"
  purchase answers status="canceled"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert!(
        report.findings.is_empty(),
        "Darkroom reactive `failed(...)` banner must pass cleanly with zero findings, got: {:#?}",
        report.findings
    );
}

/// Darkroom negative fixture: keeps `attempted = "buy"` dispatch-time state write,
/// removes the reactive `failed(order)` banner. Must be flagged as SilentTransportFailure!
#[test]
fn darkroom_negative_without_reactive_banner_is_flagged() {
    let main_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  offer "/plus"

event client opened()

component App
  resource yearly = product(ios="darkroom.plus.yearly")
  state message = ""
  state attempted: enum<"none", "buy"> = "none"
  derive busy = pending(order)
  mutation order: Purchase then purchased

  on opened
    open

  action open
    nav = push(nav, path("offer"))

  action buy
    if not busy
      message = ""
      attempted = "buy"
      send order = purchase(yearly)

  action purchased(result: Purchase)
    if result.status == "failed"
      message = "Purchase failed. Please try again."

  view
    for e in stack(nav) key=e.id
      if e.name == "offer"
        Offer(busy=busy, message=message, buy=buy)

component Offer
  props
    busy: boolean
    message: string
    buy: action

  view
    column
      if message != ""
        text message id="store_error"
      button id="buy" disabled=busy press=buy
        text "Buy"
"#;
    let test_pr = r#"
test "buy with attempted write but no reactive banner"
  given yearly.id = "darkroom.plus.yearly"
  event opened
  tap "buy"
  purchase answers status="canceled"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert!(
        report.findings.iter().any(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::SilentTransportFailure {
                    extern_name,
                    code,
                    ..
                } if extern_name == "purchase" && code == "offline"
            ) && f.repro_verified
        }),
        "dispatch-time `attempted = \"buy\"` without reactive banner must be flagged, got: {:#?}",
        report.findings
    );
}

/// Unguarded repeat-tap while pending must emit a verified `DuplicateCallWhilePending`.
#[test]
fn unguarded_repeat_tap_while_pending_is_flagged() {
    let main_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation order: Purchase queue then on_done else on_fail
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy
    send order = purchase(yearly)

  action on_done(result: Purchase)
    notice = "ok"

  action on_fail(err: Failure)
    notice = "offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(notice=notice, buy=buy)

component Paywall
  props
    notice: string
    buy: action

  view
    column
      text notice id="notice"
      button id="buy" press=buy
        text "Buy"
"#;
    let test_pr = r#"
test "buy queues"
  given yearly.id = "app.yearly"
  event opened
  tap "buy"
  purchase answers status="completed"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert!(
        report.findings.iter().any(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::DuplicateCallWhilePending {
                    extern_name,
                    control_id,
                } if extern_name == "purchase" && control_id == "buy"
            ) && f.repro_verified
        }),
        "unguarded repeat-tap while pending must be flagged, got: {:#?}",
        report.findings
    );
}

/// Default single-flight mutations automatically ignore repeat-taps while pending
/// (0 `DuplicateCallWhilePending`), whereas explicit `latest` still flags them.
#[test]
fn default_single_flight_mutation_prevents_duplicate_call_while_explicit_latest_is_flagged() {
    let template = |mode_kw: &str| {
        format!(
            r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation order: Purchase {mode_kw} then on_done else on_fail
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy
    send order = purchase(yearly)

  action on_done(result: Purchase)
    notice = "ok"

  action on_fail(err: Failure)
    notice = "offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(notice=notice, buy=buy)

component Paywall
  props
    notice: string
    buy: action

  view
    column
      text notice id="notice"
      button id="buy" press=buy
        text "Buy"
"#
        )
    };
    let test_pr = r#"
test "buy settles"
  given yearly.id = "app.yearly"
  event opened
  tap "buy"
  purchase answers status="completed"
"#;

    let default_main = template("");
    let default_files = [("main.pr", default_main.as_str()), ("main.test.pr", test_pr)];
    let default_built = compile_and_assert_passing(&default_files);
    let default_report = explore_folder(&default_built, &default_files, ROOT, None, ExploreOptions::default());
    assert!(
        !default_report
            .findings
            .iter()
            .any(|f| matches!(f.kind, ExploreFindingKind::DuplicateCallWhilePending { .. })),
        "default single-flight mutation must not emit DuplicateCallWhilePending, got: {:#?}",
        default_report.findings
    );

    let latest_main = template("latest");
    let latest_files = [("main.pr", latest_main.as_str()), ("main.test.pr", test_pr)];
    let latest_built = compile_and_assert_passing(&latest_files);
    let latest_report = explore_folder(&latest_built, &latest_files, ROOT, None, ExploreOptions::default());
    assert!(
        latest_report.findings.iter().any(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::DuplicateCallWhilePending {
                    extern_name,
                    control_id,
                } if extern_name == "purchase" && control_id == "buy"
            ) && f.repro_verified
        }),
        "explicit `latest` mutation without guard must still emit DuplicateCallWhilePending, got: {:#?}",
        latest_report.findings
    );
}

/// Manual `busy` flag not cleared in `else` leaves the retry button stuck after
/// an offline failure and must emit a verified `StuckAfterFailure`.
#[test]
fn stuck_control_after_offline_failure_is_flagged() {
    let main_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation order: Purchase then on_done else on_fail
  state busy = false
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy
    if not busy
      busy = true
      send order = purchase(yearly)

  action on_done(result: Purchase)
    busy = false
    notice = "done"

  action on_fail(err: Failure)
    // Bug: forgets `busy = false`!
    notice = "offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(notice=notice, buy=buy)

component Paywall
  props
    notice: string
    buy: action

  view
    column
      text notice id="notice"
      button id="buy" press=buy
        text "Buy"
"#;
    let test_pr = r#"
test "buy completes"
  given yearly.id = "app.yearly"
  event opened
  tap "buy"
  purchase answers status="completed"
  expect state busy == false
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert!(
        report.findings.iter().any(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::StuckAfterFailure {
                    extern_name,
                    control_id,
                    code,
                } if extern_name == "purchase" && control_id == "buy" && code == "offline"
            ) && f.repro_verified
        }),
        "control stuck after offline failure must be flagged, got: {:#?}",
        report.findings
    );
}

/// Multiple concurrent pending calls for the same extern (`product`) must fork
/// strictly on the oldest call and record non-oldest calls in `skipped_non_oldest`.
#[test]
fn multi_pending_same_extern_only_forks_oldest_and_counts_skipped() {
    let main_pr = r#"
use product from "nux/store"

routes nav
  home "/"

event client opened()

component App
  resource monthly = product(ios="app.monthly")
  resource yearly = product(ios="app.yearly")

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(m=monthly.price, y=yearly.price)

component Home
  props
    m: string
    y: string

  view
    column
      text m id="m"
      text y id="y"
"#;
    let test_pr = r#"
test "two products load"
  event opened
  product answers id="app.monthly" title="Monthly" price="$5" period="month" per_month="$5" owned=false offer=none offer_period=none offer_units=none offer_periods=none offer_price=none offer_eligible=none
  product answers id="app.yearly" title="Yearly" price="$50" period="year" per_month="$4.17" owned=false offer=none offer_period=none offer_units=none offer_periods=none offer_price=none offer_eligible=none
  expect text "m" == "$5"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert!(
        report.total_skipped_non_oldest >= 1,
        "second concurrent `product` call must be counted in skipped_non_oldest: {:#?}",
        report
    );
    assert!(
        report.findings.iter().all(|f| f.repro_verified),
        "every emitted finding must have a verified repro"
    );
}

/// High-arity enum return shape (4 x 4 x 4 = 64 > default cap 16) must bound
/// outcomes deterministically and report `truncated: true` with `max_enum_outcomes`.
#[test]
fn high_arity_enum_shape_truncates_cleanly_at_max_enum_outcomes() {
    let main_pr = r#"
shape BigOutcome
  a: enum<"a1", "a2", "a3", "a4">
  b: enum<"b1", "b2", "b3", "b4">
  c: enum<"c1", "c2", "c3", "c4">

send probe(): BigOutcome  needs client

routes nav
  home "/"

event client opened()

component App
  mutation res: BigOutcome then on_done else on_fail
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

  action on_fail(err: Failure)
    msg = "failed"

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
test "probe returns"
  event opened
  tap "go"
  probe answers a="a1" b="b1" c="c1"
  expect state msg == "a1"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert!(report.any_truncated, "expected truncation on 4x4x4 enum shape: {:#?}", report);
    assert_eq!(report.stories.len(), 1);
    assert_eq!(
        report.stories[0].truncation_reason.as_deref(),
        Some("max_enum_outcomes")
    );
    assert!(
        report.stories[0].explored_branches <= ExploreOptions::default().max_branches,
        "must stay within max_branches"
    );
}

/// Regression: unmounting a stateless conditional Spinner component must NOT count
/// as an imperative settlement write.
#[test]
fn stateless_conditional_spinner_component_is_still_flagged_as_silent_failure() {
    let main_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  home "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation order: Purchase then on_done
  state unlocked = false

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action buy
    if not pending(order)
      send order = purchase(yearly)

  action on_done(result: Purchase)
    if result.status == "completed"
      unlocked = true

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(busy=pending(order), buy=buy)

component Spinner
  view
    text "Loading..."

component Home
  props
    busy: boolean
    buy: action

  view
    column
      if busy
        Spinner()
      button id="buy" disabled=busy press=buy
        text "Buy"
"#;
    let test_pr = r#"
test "buy with spinner component"
  given yearly.id = "app.yearly"
  event opened
  tap "buy"
  purchase answers status="completed"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert!(
        report.findings.iter().any(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::SilentTransportFailure { extern_name, code, .. }
                if extern_name == "purchase" && code == "offline"
            ) && f.repro_verified
        }),
        "unmounting stateless Spinner component must not hide silent failure: {:#?}",
        report.findings
    );
}

/// Regression: file-level `size 390x844` must be preserved in reproducers,
/// and `else` handler follow-up calls must be explored recursively (and mark
/// `max_depth` truncation when cut off).
#[test]
fn file_level_settings_and_else_followup_and_depth_truncation_work() {
    let main_pr = r#"
shape StepResult
  status: enum<"ok", "retry">

send first(): StepResult  needs client
send fallback(): StepResult  needs client

routes nav
  home "/"

event client opened()

component App
  mutation m1: StepResult then done1 else on_fail1
  mutation m2: StepResult then done2
  state msg = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action start
    if not pending(m1)
      send m1 = first()

  action done1(val: StepResult)
    msg = "done"

  action on_fail1(err: Failure)
    send m2 = fallback()

  action done2(val: StepResult)
    msg = "recovered"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=start, msg=msg)

component Home
  props
    go: action
    msg: string

  view
    column
      text msg id="msg"
      if env(width) == 390
        button id="go" press=go
          text "Go"
"#;
    let test_pr = r#"
size 390x844

test "start completes"
  event opened
  tap "go"
  first answers status="ok"
  expect state msg == "done"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);

    // At depth 2, fallback mutation m2 dispatched from `else on_fail1` is discovered and flagged!
    let deep = explore_folder(
        &built,
        &files,
        ROOT,
        None,
        ExploreOptions {
            max_depth: 2,
            ..ExploreOptions::default()
        },
    );
    assert!(
        deep.findings.iter().any(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::SilentTransportFailure { extern_name, .. }
                if extern_name == "fallback"
            ) && f.repro_verified && f.repro_test.contains("size 390x844")
        }),
        "expected verified fallback silent failure with preserved size 390x844, got: {:#?}",
        deep.findings
    );

    // At depth 1, fallback call is hidden by depth cutoff -> must report `max_depth` truncation!
    let shallow = explore_folder(
        &built,
        &files,
        ROOT,
        None,
        ExploreOptions {
            max_depth: 1,
            ..ExploreOptions::default()
        },
    );
    assert!(shallow.any_truncated, "depth cutoff must set truncated=true");
    assert_eq!(
        shallow.stories[0].truncation_reason.as_deref(),
        Some("max_depth")
    );
}

/// Regression: canceled enum outcome leaving manual busy flag stuck must be caught,
/// and mixed duration+enum shapes + sorted enum sweep order must select `a="canceled"`
/// ahead of `z="z2"` when capped at 2 enum outcomes.
#[test]
fn canceled_outcome_stuck_and_sorted_mixed_duration_sweep() {
    let main_pr = r#"
shape Mixed
  z: enum<"z1", "z2", "z3">
  a: enum<"ok", "canceled", "other">
  ttl: duration

send probe(): Mixed  needs client

routes nav
  home "/"

event client opened()

component App
  mutation m: Mixed then done else failed_cb
  state busy = false
  state msg = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action go
    if not busy
      busy = true
      send m = probe()

  action done(val: Mixed)
    if val.a == "ok"
      busy = false
      msg = "ok"
    else
      // Bug: forgets `busy = false` on `"canceled"`!
      msg = val.a

  action failed_cb(err: Failure)
    busy = false
    msg = "err"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(msg=msg, go=go)

component Home
  props
    msg: string
    go: action

  view
    column
      text msg id="msg"
      button id="go" press=go
        text "Go"
"#;
    let test_pr = r#"
test "mixed duration shape"
  event opened
  tap "go"
  probe answers z="z1" a="ok" ttl=1s
  expect state msg == "ok"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    // Cap at 2 enum outcomes: sorted sweep MUST select `(z="z1", a="ok")` and
    // `(z="z1", a="canceled")` (field `a` before `z`), triggering the canceled
    // recovery probe and producing a verified `StuckAfterFailure` finding!
    let report = explore_folder(
        &built,
        &files,
        ROOT,
        None,
        ExploreOptions {
            max_enum_outcomes: 2,
            ..ExploreOptions::default()
        },
    );
    assert!(report.any_truncated);
    assert_eq!(
        report.stories[0].truncation_reason.as_deref(),
        Some("max_enum_outcomes")
    );
    let stuck = report
        .findings
        .iter()
        .find(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::StuckAfterFailure {
                    extern_name,
                    control_id,
                    code,
                } if extern_name == "probe" && control_id == "go" && code == "canceled"
            )
        })
        .expect("sorted sweep at cap=2 must hit a=\"canceled\" and flag stuck control");
    assert!(stuck.repro_verified);
    assert!(
        stuck.repro_test.contains("probe answers z=\"z1\" a=\"canceled\" ttl=1s"),
        "expected exact sorted enum outcome in reproducer:\n{}",
        stuck.repro_test
    );
}

#[test]
fn explore_repro_preserves_in_scope_and_key_selectors() {
    let main_pr = r#"shape Plan
  id: string
  label: string

shape Receipt
  status: enum<"completed", "failed">

send checkout(plan: string): Receipt needs client

routes nav
  shop "/"

event client opened()

component App
  state busy = false
  mutation order: Receipt latest then on_done

  on opened
    start

  action start
    nav = push(nav, path("shop"))

  action buy(plan: string)
    if not busy
      busy = true
      send order = checkout(plan)

  action on_done(r: Receipt)
    busy = false

  view
    for e in stack(nav) key=e.id
      Shop(buy=buy)

component Shop
  props
    buy: action(string)

  state plans = [Plan(id="pro", label="Pro"), Plan(id="max", label="Max")]

  view
    column
      for p in plans key=p.id
        PlanRow(label=p.label, buy=buy(p.id)) id="row"

component PlanRow
  props
    label: string
    buy: action

  view
    column
      button id="buy_btn" press=buy
        text label
"#;

    let test_pr = r#"test "buy keyed row settles"
  event opened
  tap "buy_btn" in "row" key="pro"
  checkout answers status="completed"
  expect state busy == false
"#;

    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());
    let stuck = report
        .findings
        .iter()
        .find(|f| matches!(&f.kind, ExploreFindingKind::StuckAfterFailure { .. }))
        .expect("expected StuckAfterFailure on keyed row button");
    assert!(stuck.repro_verified);
    assert!(
        stuck.repro_test.contains("tap \"buy_btn\" in \"row\" key=\"pro\""),
        "repro must preserve `in` and `key=` selectors:\n{}",
        stuck.repro_test
    );
}

