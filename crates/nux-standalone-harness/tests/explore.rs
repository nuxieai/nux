//! Acceptance tests for bounded deterministic failure-path exploration
//! (`nux test --explore`), covering Spec §1.4 and the Foodvisor / Darkroom
//! silent-offline regressions.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_standalone_harness::{
    ExploreCategory, ExploreFindingKind, ExploreOptions, ExploreSeverity, ExploreTrigger,
    explore_folder, test_folder,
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

/// Per-branch `"offline"`/`"timeout"` code collapse: when both codes fail silently
/// on the same dispatched call, ONE finding is emitted with `codes: ["offline", "timeout"]`;
/// when `"offline"` is handled explicitly via `failure(m)?.code == "offline"`, only
/// `codes: ["timeout"]` is emitted with a `"timeout"` repro.
#[test]
fn offline_and_timeout_collapse_and_split_when_only_one_is_silent() {
    let both_silent = r#"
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
    send order = purchase(yearly)

  action on_done(result: Purchase)
    if result.status == "completed"
      unlocked = true

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(buy=buy)

component Paywall
  props
    buy: action

  view
    column
      text "Upgrade"
      button id="buy" press=buy
        text "Buy"
"#;
    let test_pr = r#"
test "buy completes"
  given yearly.id = "app.yearly"
  event opened
  tap "buy"
  purchase answers status="completed"
  expect state unlocked == true
"#;
    let files = [("main.pr", both_silent), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    let silent_mutations: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.category == ExploreCategory::SilentMutationFailure)
        .collect();
    assert_eq!(
        silent_mutations.len(),
        1,
        "offline and timeout on the same call must collapse into 1 finding, got: {:#?}",
        silent_mutations
    );
    let f = silent_mutations[0];
    assert_eq!(f.severity, ExploreSeverity::Error);
    assert_eq!(f.trigger, ExploreTrigger::UserAction);
    assert_eq!(f.codes, vec!["offline".to_owned(), "timeout".to_owned()]);
    assert!(f.repro_verified);
    assert!(f.repro_test.contains("purchase fails \"offline\""));

    // Now handle ONLY "offline" reactively via `failure(order)?.code == "offline"`.
    let offline_handled_timeout_silent = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation order: Purchase then on_done
  state unlocked = false
  derive offline_msg = match failure(order) { case some(f) => f.code == "offline" ? "No internet" : "", case none => "" }

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy
    send order = purchase(yearly)

  action on_done(result: Purchase)
    if result.status == "completed"
      unlocked = true

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(msg=offline_msg, buy=buy)

component Paywall
  props
    msg: string
    buy: action

  view
    column
      text "Upgrade"
      if msg != ""
        text msg id="err"
      button id="buy" press=buy
        text "Buy"
"#;
    let files2 = [
        ("main.pr", offline_handled_timeout_silent),
        ("main.test.pr", test_pr),
    ];
    let built2 = compile_and_assert_passing(&files2);
    let report2 = explore_folder(&built2, &files2, ROOT, None, ExploreOptions::default());
    let silent2: Vec<_> = report2
        .findings
        .iter()
        .filter(|f| f.category == ExploreCategory::SilentMutationFailure)
        .collect();
    assert_eq!(
        silent2.len(),
        1,
        "only timeout should remain silent, got: {:#?}",
        silent2
    );
    assert_eq!(silent2[0].codes, vec!["timeout".to_owned()]);
    assert!(silent2[0].repro_verified);
    assert!(silent2[0].repro_test.contains("purchase fails \"timeout\""));
}

/// Passing route-only story whose initial resource supplies ALL visible text on
/// the active screen (with NO `pending(read)` binding and NO `answers` in the story)
/// must still be classified as a `warning` (`blocking_read_failure`).
#[test]
fn route_only_blocking_initial_read_without_pending_binding_emits_warning() {
    let main_pr = r#"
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
    let test_pr = r#"
test "opens home route"
  event opened
  expect route home
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert_eq!(report.findings.len(), 1, "expected 1 blocking read finding: {:#?}", report.findings);
    let f = &report.findings[0];
    assert_eq!(f.severity, ExploreSeverity::Warning);
    assert_eq!(f.category, ExploreCategory::BlockingReadFailure);
    assert_eq!(f.trigger, ExploreTrigger::BackgroundRead);
    assert_eq!(f.codes, vec!["offline".to_owned(), "timeout".to_owned()]);
    assert!(f.summary.contains("no visible text"), "summary should name heuristic: {}", f.summary);
    assert!(f.repro_verified);
    assert!(report.has_findings_at_or_above(ExploreSeverity::Warning));
    assert!(!report.has_findings_at_or_above(ExploreSeverity::Error));
}

/// When a resource fails silently and static heading text stays visible, but EVERY
/// interactive control on the active top screen is disabled, classify as `warning`
/// (`blocking_read_failure`) rather than `info`.
#[test]
fn all_disabled_controls_on_read_failure_emits_blocking_warning() {
    let main_pr = r#"
use product from "nux/store"

routes nav
  offer "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  state tapped = false

  on opened
    open

  action open
    nav = push(nav, path("offer"))

  action buy
    tapped = true

  view
    for e in stack(nav) key=e.id
      if e.name == "offer"
        Offer(ready=yearly.price != "", buy=buy)

component Offer
  props
    ready: boolean
    buy: action

  view
    column
      text "Choose a plan"
      button id="buy" disabled=(not ready) press=buy
        text "Subscribe"
"#;
    let test_pr = r#"
test "offer opens"
  event opened
  expect route offer
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert_eq!(report.findings.len(), 1, "expected 1 blocking read finding: {:#?}", report.findings);
    let f = &report.findings[0];
    assert_eq!(f.severity, ExploreSeverity::Warning);
    assert_eq!(f.category, ExploreCategory::BlockingReadFailure);
    assert!(
        f.summary.contains("all interactive controls on the active screen are disabled"),
        "summary should explain disabled controls: {}",
        f.summary
    );
}

/// Quiet background read with fallback text and usable controls emits `info`
/// (`quiet_background_read`) and does NOT trip `has_findings_at_or_above(Warning)`.
#[test]
fn quiet_background_read_with_fallback_ui_emits_info_advisory() {
    let main_pr = r#"
use product from "nux/store"

routes nav
  offer "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  state picked = false
  derive price = yearly.price == "" ? "$49.99" : yearly.price

  on opened
    open

  action open
    nav = push(nav, path("offer"))

  action choose
    picked = true

  view
    for e in stack(nav) key=e.id
      if e.name == "offer"
        Offer(price=price, choose=choose)

component Offer
  props
    price: string
    choose: action

  view
    column
      text price id="price"
      button id="choose" press=choose
        text "Continue"
"#;
    let test_pr = r#"
test "product price loads"
  event opened
  product answers id="app.yearly" title="Yearly" price="$59.99" period="year" per_month="$4.99" owned=false offer=none offer_period=none offer_units=none offer_periods=none offer_price=none offer_eligible=none
  expect text "price" == "$59.99"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    assert_eq!(report.findings.len(), 1, "expected 1 collapsed info finding: {:#?}", report.findings);
    let f = &report.findings[0];
    assert_eq!(f.severity, ExploreSeverity::Info);
    assert_eq!(f.category, ExploreCategory::QuietBackgroundRead);
    assert_eq!(f.trigger, ExploreTrigger::BackgroundRead);
    assert_eq!(f.codes, vec!["offline".to_owned(), "timeout".to_owned()]);
    assert!(!report.has_findings_at_or_above(ExploreSeverity::Warning));
    assert!(report.has_findings_at_or_above(ExploreSeverity::Info));
    let counts = report.counts();
    assert_eq!((counts.error, counts.warning, counts.info), (0, 0, 1));
}

/// Direct non-tap user refresh (e.g. `type` / `change=`) emits `warning`
/// (`blocking_read_failure`), whereas an automatic follow-up read dispatched from
/// a mutation `then`/`else` handler at `depth > 0` with fallback UI emits `info`
/// (`quiet_background_read`).
#[test]
fn direct_non_tap_user_refresh_emits_warning_while_automatic_followup_read_emits_info() {
    let direct_refresh_pr = r#"
shape Feed
  headline: string

source load_feed(q: string): Feed  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "top"
  resource feed = load_feed(q=query)
  derive title = feed.headline == "" ? "Fallback headline" : feed.headline

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action search(next: string)
    query = next

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(title=title, query=query, search=search)

component Home
  props
    title: string
    query: string
    search: action(string)

  view
    column
      text title id="title"
      input id="query" label="Search" value=query change=search
"#;
    let direct_test = r#"
test "typing refreshes feed"
  event opened
  load_feed answers headline="Initial"
  type "query" "sports"
  load_feed answers headline="Sports"
  expect text "title" == "Sports"
"#;
    let files1 = [("main.pr", direct_refresh_pr), ("main.test.pr", direct_test)];
    let built1 = compile_and_assert_passing(&files1);
    let report1 = explore_folder(&built1, &files1, ROOT, None, ExploreOptions::default());

    assert!(
        report1.findings.iter().any(|f| {
            f.severity == ExploreSeverity::Info
                && f.category == ExploreCategory::QuietBackgroundRead
                && f.trigger == ExploreTrigger::BackgroundRead
        }),
        "initial load with fallback text should be quiet info advisory: {:#?}",
        report1.findings
    );
    assert!(
        report1.findings.iter().any(|f| {
            f.severity == ExploreSeverity::Warning
                && f.category == ExploreCategory::BlockingReadFailure
                && f.trigger == ExploreTrigger::UserAction
                && f.summary.contains("direct user refresh")
        }),
        "direct non-tap `type` refresh must be classified as warning blocking_read_failure: {:#?}",
        report1.findings
    );

    // Automatic follow-up read dispatched from `else` handler (`depth == 1`) while
    // the screen retains fallback content and enabled controls -> `info`, NOT `warning`.
    let followup_read_pr = r#"
shape Feed
  headline: string

shape SaveResult
  ok: boolean

source load_feed(): Feed  needs client
send save_item(): SaveResult  needs client

routes nav
  home "/"

event client opened()

component App
  resource feed = load_feed()
  mutation saving: SaveResult then saved else save_failed
  state notice = ""
  derive title = feed.headline == "" ? "Fallback" : feed.headline

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action submit
    send saving = save_item()

  action saved(r: SaveResult)
    notice = "Saved"

  action save_failed(err: Failure)
    notice = "Could not save"
    refresh feed

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(title=title, notice=notice, submit=submit)

component Home
  props
    title: string
    notice: string
    submit: action

  view
    column
      text title id="title"
      if notice != ""
        text notice id="notice"
      button id="save" press=submit
        text "Save"
"#;
    let followup_test = r#"
test "save succeeds"
  event opened
  load_feed answers headline="Loaded"
  tap "save"
  save_item answers ok=true
  expect text "notice" == "Saved"
"#;
    let files2 = [("main.pr", followup_read_pr), ("main.test.pr", followup_test)];
    let built2 = compile_and_assert_passing(&files2);
    let report2 = explore_folder(&built2, &files2, ROOT, None, ExploreOptions::default());

    let depth1_reads: Vec<_> = report2
        .findings
        .iter()
        .filter(|f| f.depth == 1)
        .collect();
    assert!(
        !depth1_reads.is_empty(),
        "expected depth-1 follow-up refresh read to be explored: {:#?}",
        report2.findings
    );
    assert!(
        depth1_reads.iter().all(|f| {
            f.severity == ExploreSeverity::Info
                && f.category == ExploreCategory::QuietBackgroundRead
                && f.trigger == ExploreTrigger::BackgroundRead
        }),
        "non-blocking automatic follow-up refresh read at depth > 0 must be `info`, not `warning`: {:#?}",
        depth1_reads
    );
}

/// Separate causal recovery branches at `depth == 1` dispatching the same follow-up
/// extern must NOT be conflated by deduplication.
#[test]
fn separate_recovery_branches_do_not_conflate_followup_findings() {
    let main_pr = r#"
shape FirstOutcome
  status: enum<"a", "b">
  ok: boolean
  tags: string[]

shape FallbackOutcome
  ok: boolean

send submit_answers(): FirstOutcome  needs client
send fallback(): FallbackOutcome  needs client

routes nav
  home "/"

event client opened()

component App
  mutation m1: FirstOutcome then on_first else on_first_fail
  mutation m2: FallbackOutcome then on_fallback
  state msg = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action go
    send m1 = submit_answers()

  action on_first(res: FirstOutcome)
    if res.status == "a"
      msg = "branch_a"
      send m2 = fallback()
    else
      msg = "branch_b"
      send m2 = fallback()

  action on_first_fail(err: Failure)
    msg = "failed"

  action on_fallback(res: FallbackOutcome)
    msg = "recovered"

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
    // Deliberately use an extern name containing `answers` (`submit_answers`),
    // reversed field order, and compact compound literal spacing (`["one","two"]`)
    // to verify structured causal dedup matches explorer-generated outcomes without
    // string-parsing fragility.
    let test_pr = r#"
test "first runs fallback"
  event opened
  tap "go"
  submit_answers answers ok = true tags=["one","two"] status="a"
  fallback answers ok=true
  expect state msg == "recovered"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    let fallback_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::SilentTransportFailure { extern_name, .. }
                if extern_name == "fallback"
            )
        })
        .collect();
    assert_eq!(
        fallback_findings.len(),
        2,
        "both causal enum branches (`status=\"a\"` and `status=\"b\"`) must produce exactly 2 total findings (deduplicating reordered story replay of `status=\"a\"`): {:#?}",
        fallback_findings
    );
    assert_eq!(report.findings.len(), 2, "must not duplicate `status=\"a\"` during story replay: {:#?}", report.findings);
    assert!(fallback_findings.iter().any(|f| f.repro_test.contains("status=\"a\"")));
    assert!(fallback_findings.iter().any(|f| f.repro_test.contains("status=\"b\"")));
}

/// `only_mutations: true` skips all `resource` reads (including concurrent reads)
/// while still catching mutation failures.
#[test]
fn only_mutations_skips_resource_reads() {
    let main_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"

event client opened()

component App
  resource monthly = product(ios="app.monthly")
  resource yearly = product(ios="app.yearly")
  mutation order: Purchase then on_done
  state unlocked = false

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy
    send order = purchase(yearly)

  action on_done(r: Purchase)
    if r.status == "completed"
      unlocked = true

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(m=monthly.price, y=yearly.price, buy=buy)

component Paywall
  props
    m: string
    y: string
    buy: action

  view
    column
      text m
      text y
      button id="buy" press=buy
        text "Buy"
"#;
    let test_pr = r#"
test "buy yearly"
  event opened
  product answers id="app.monthly" title="Monthly" price="$5" period="month" per_month="$5" owned=false offer=none offer_period=none offer_units=none offer_periods=none offer_price=none offer_eligible=none
  product answers id="app.yearly" title="Yearly" price="$50" period="year" per_month="$4.17" owned=false offer=none offer_period=none offer_units=none offer_periods=none offer_price=none offer_eligible=none
  tap "buy"
  purchase answers status="completed"
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(
        &built,
        &files,
        ROOT,
        None,
        ExploreOptions {
            only_mutations: true,
            ..ExploreOptions::default()
        },
    );

    assert_eq!(report.total_skipped_non_oldest, 0, "skipped reads must not bump skipped_non_oldest");
    assert_eq!(report.findings.len(), 1, "only mutation finding expected: {:#?}", report.findings);
    assert_eq!(report.findings[0].category, ExploreCategory::SilentMutationFailure);
    assert_eq!(report.findings[0].severity, ExploreSeverity::Error);
}

/// Regression (Round 1 P2 #1 & #2):
/// 1. `visibility="hidden"` text and hidden enabled buttons must NOT mask a blank
///    or all-disabled screen on read failure.
/// 2. A visible `<input>` populated with non-empty `value=` (`TextInputBase::textPropertyKey`)
///    counts as visible fallback content (so a background read emits `info`, not `warning`).
#[test]
fn blocking_read_excludes_hidden_elements_and_counts_visible_input_values() {
    // (a) Hidden text must NOT prevent `blocking_read_failure` on an otherwise blank screen.
    let hidden_text_pr = r#"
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
      text "Loaded" visibility="hidden"
      text name id="name"
"#;
    let route_only_test = r#"
test "opens home"
  event opened
  expect route home
"#;
    let files_a = [("main.pr", hidden_text_pr), ("main.test.pr", route_only_test)];
    let built_a = compile_and_assert_passing(&files_a);
    let report_a = explore_folder(&built_a, &files_a, ROOT, None, ExploreOptions::default());
    assert_eq!(
        report_a.findings.len(),
        1,
        "hidden text must not mask blank screen: {:#?}",
        report_a.findings
    );
    assert_eq!(report_a.findings[0].severity, ExploreSeverity::Warning);
    assert_eq!(report_a.findings[0].category, ExploreCategory::BlockingReadFailure);

    // (b) Hidden enabled button must NOT mask an otherwise all-disabled screen.
    let hidden_btn_pr = r#"
use product from "nux/store"

routes nav
  offer "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  state tapped = false

  on opened
    open

  action open
    nav = push(nav, path("offer"))

  action buy
    tapped = true

  view
    for e in stack(nav) key=e.id
      if e.name == "offer"
        Offer(ready=yearly.price != "", buy=buy)

component Offer
  props
    ready: boolean
    buy: action

  view
    column
      text "Choose a plan"
      button id="buy" disabled=(not ready) press=buy
        text "Subscribe"
      button id="ghost" visibility="hidden" press=buy
        text "Ghost"
"#;
    let offer_test = r#"
test "opens offer"
  event opened
  expect route offer
"#;
    let files_b = [("main.pr", hidden_btn_pr), ("main.test.pr", offer_test)];
    let built_b = compile_and_assert_passing(&files_b);
    let report_b = explore_folder(&built_b, &files_b, ROOT, None, ExploreOptions::default());
    assert_eq!(
        report_b.findings.len(),
        1,
        "hidden enabled button must not mask disabled controls: {:#?}",
        report_b.findings
    );
    assert_eq!(report_b.findings[0].severity, ExploreSeverity::Warning);
    assert_eq!(report_b.findings[0].category, ExploreCategory::BlockingReadFailure);

    // (c) Visible populated `<input>` with non-empty value counts as visible fallback
    //     content, so a quiet background read emits `info` instead of `warning`.
    let input_value_pr = r#"
shape Feed
  headline: string

source load_feed(q: string): Feed  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "top"
  resource feed = load_feed(q=query)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action search(next: string)
    query = next

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, headline=feed.headline, search=search)

component Home
  props
    query: string
    headline: string
    search: action(string)

  view
    column
      input id="query" label="Search" value=query change=search
      text headline id="headline"
"#;
    let input_test = r#"
test "opens search"
  event opened
  load_feed answers headline="Breaking"
  expect text "headline" == "Breaking"
"#;
    let files_c = [("main.pr", input_value_pr), ("main.test.pr", input_test)];
    let built_c = compile_and_assert_passing(&files_c);
    let report_c = explore_folder(&built_c, &files_c, ROOT, None, ExploreOptions::default());
    assert_eq!(
        report_c.findings.len(),
        1,
        "populated visible input should classify initial read as info advisory: {:#?}",
        report_c.findings
    );
    assert_eq!(report_c.findings[0].severity, ExploreSeverity::Info);
    assert_eq!(report_c.findings[0].category, ExploreCategory::QuietBackgroundRead);
}

/// Regression (Round 1 P2 #4): `StuckAfterFailure` must attribute and key by the
/// failing recovery extern (not the original `expect_ext`), so two distinct sends
/// dispatched into the same parallel recovery mutation both produce distinct stuck
/// findings naming their own failing externs while still asserting retry of the
/// triggering extern.
#[test]
fn stuck_after_failure_attributes_and_keys_by_failing_recovery_extern() {
    let main_pr = r#"
shape StepResult
  ok: boolean

send primary(): StepResult  needs client
send recover_a(): StepResult  needs client
send recover_b(): StepResult  needs client

routes nav
  home "/"

event client opened()

component App
  mutation m1: StepResult then done1 else on_fail1
  mutation recovery: StepResult parallel
  state busy = false
  state msg = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action start
    if not busy
      busy = true
      send m1 = primary()

  action done1(r: StepResult)
    busy = false
    msg = "done"

  action on_fail1(err: Failure)
    // Dispatches two distinct recovery externs into the same parallel mutation
    // while leaving `busy = true`.
    send recovery = recover_a()
    send recovery = recover_b()

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(msg=msg, go=start)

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
test "primary completes"
  event opened
  tap "go"
  primary answers ok=true
  expect state busy == false
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    // Run with depth 3 and generous branches so recovery branch settles both
    // `recover_a` and `recover_b` (when the first settles, the second is in-flight,
    // and when the second settles, the control is stuck!).
    let report = explore_folder(
        &built,
        &files,
        ROOT,
        None,
        ExploreOptions {
            max_depth: 3,
            max_branches: 128,
            ..ExploreOptions::default()
        },
    );

    let stuck_externs: Vec<&str> = report
        .findings
        .iter()
        .filter_map(|f| match &f.kind {
            ExploreFindingKind::StuckAfterFailure { extern_name, .. } => Some(extern_name.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        stuck_externs.contains(&"recover_a") && stuck_externs.contains(&"recover_b"),
        "stuck findings must attribute the actual failing recovery externs (`recover_a`, `recover_b`), not `primary`: {:#?}",
        report.findings
    );
    for f in report
        .findings
        .iter()
        .filter(|f| f.category == ExploreCategory::StuckAfterFailure)
    {
        assert!(
            f.repro_test.contains("expect called primary"),
            "retry repro must still assert re-issuing `primary`:\n{}",
            f.repro_test
        );
    }
}

/// Regression (Wave 4B Round 1 P2 #1 & #2):
/// 1. Unrelated background read failing while startup is still waiting on another
///    pending read (empty nav stack, other pending call in-flight) must NOT emit
///    a false `blocking_read_failure` warning.
/// 2. Fully transparent text (`color="#00000000"`) must NOT count as visible
///    fallback content on a blank screen.
#[test]
fn startup_concurrent_read_is_not_blocking_and_transparent_text_is_excluded() {
    // (a) Darkroom-style startup: `product` fails while `gate` is still pending
    //     before the initial route is pushed -> `info`, not `warning`.
    let startup_pr = r#"
use product from "nux/store"

shape Gate
  ready: boolean

source check_gate(): Gate  needs client

routes nav
  welcome "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  resource gate = check_gate()
  state started = false

  on opened
    start

  action start
    started = true

  task route_in when started and not pending(gate) and depth(nav) == 0 needs ui
    change(open_welcome)

  action open_welcome
    nav = push(nav, path("welcome"))

  view
    for e in stack(nav) key=e.id
      if e.name == "welcome"
        Welcome(price=yearly.price == "" ? "$9.99" : yearly.price)

component Welcome
  props
    price: string

  view
    column
      text price id="price"
"#;
    let startup_test = r#"
test "startup waits on gate then shows welcome"
  event opened
  check_gate answers ready=true
  product answers id="app.yearly" title="Yearly" price="$19.99" period="year" per_month="$1.66" owned=false offer=none offer_period=none offer_units=none offer_periods=none offer_price=none offer_eligible=none
  expect route welcome
"#;
    let files_a = [("main.pr", startup_pr), ("main.test.pr", startup_test)];
    let built_a = compile_and_assert_passing(&files_a);
    let report_a = explore_folder(&built_a, &files_a, ROOT, None, ExploreOptions::default());
    let product_findings: Vec<_> = report_a
        .findings
        .iter()
        .filter(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::SilentTransportFailure { extern_name, .. }
                if extern_name == "product"
            )
        })
        .collect();
    assert_eq!(
        product_findings.len(),
        1,
        "expected 1 quiet startup-wait advisory for `product`: {:#?}",
        report_a.findings
    );
    assert_eq!(product_findings[0].severity, ExploreSeverity::Info);
    assert_eq!(product_findings[0].category, ExploreCategory::QuietBackgroundRead);
    assert!(
        product_findings[0]
            .summary
            .contains("while startup is waiting on another pending call"),
        "startup advisory must not claim an active screen exists: {}",
        product_findings[0].summary
    );

    // (a2) Canceled conditional startup read must NOT suppress a genuine empty-stack
    //      `blocking_read_failure` warning when `gate` fails and cancels the other read.
    let canceled_startup_pr = r#"
shape Gate
  ready: boolean

shape Extra
  note: string

source check_gate(): Gate  needs client
source load_extra(): Extra  needs client

routes nav
  welcome "/"

event client opened()

component App
  resource gate = check_gate()
  resource extra = load_extra() when pending(gate)
  state started = false

  on opened
    start

  action start
    started = true

  task stay_alive when started needs ui
    after(1h, noop)

  task route_in when started and gate.ready and depth(nav) == 0 needs ui
    change(open_welcome)

  action noop
    started = started

  action open_welcome
    nav = push(nav, path("welcome"))

  view
    for e in stack(nav) key=e.id
      if e.name == "welcome"
        Welcome(note=extra.note)

component Welcome
  props
    note: string

  view
    column
      text note
"#;
    let canceled_test = r#"
test "gate succeeds then opens welcome"
  event opened
  check_gate answers ready=true
  expect route welcome
"#;
    let files_a2 = [("main.pr", canceled_startup_pr), ("main.test.pr", canceled_test)];
    let built_a2 = compile_and_assert_passing(&files_a2);
    let report_a2 = explore_folder(&built_a2, &files_a2, ROOT, None, ExploreOptions::default());
    assert!(
        report_a2.findings.iter().any(|f| {
            f.severity == ExploreSeverity::Warning
                && f.category == ExploreCategory::BlockingReadFailure
                && matches!(
                    &f.kind,
                    ExploreFindingKind::SilentTransportFailure { extern_name, .. }
                    if extern_name == "check_gate"
                )
        }),
        "canceled conditional read must not suppress blocking warning for `check_gate`: {:#?}",
        report_a2.findings
    );

    // (b) Fully transparent text (`color=#00000000`) must not mask a blank screen.
    let transparent_pr = r##"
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
      text "Hidden" color=#00000000
      text name id="name"
"##;
    let route_test = r#"
test "opens home"
  event opened
  expect route home
"#;
    let files_b = [("main.pr", transparent_pr), ("main.test.pr", route_test)];
    let built_b = compile_and_assert_passing(&files_b);
    let report_b = explore_folder(&built_b, &files_b, ROOT, None, ExploreOptions::default());
    assert_eq!(
        report_b.findings.len(),
        1,
        "transparent `#00000000` text must not mask blank screen: {:#?}",
        report_b.findings
    );
    assert_eq!(report_b.findings[0].severity, ExploreSeverity::Warning);
    assert_eq!(report_b.findings[0].category, ExploreCategory::BlockingReadFailure);
}

fn assert_repro_replays_and_fails_on_expect(main_pr: &str, repro_test: &str) {
    let files = [("main.pr", main_pr), ("repro.test.pr", repro_test)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => panic!("generated repro failed to compile:\n{repro_test}\n{}", r.text(&files)),
    };
    let tested = test_folder(&built, &files, "explore-repro");
    assert_eq!(tested.len(), 1, "expected 1 test in repro");
    assert!(
        tested[0].failure.is_some(),
        "expected self-replaying repro to fail on its regression assertion:\n{repro_test}"
    );
}

/// Wave C1a: Paywall dismiss (`close` button on fade paywall AND `swipe` on
/// sheet paywall) while `purchase` is pending + late completion detects
/// `late_reply_duplicate_navigation` with self-replaying repro; clean guarded
/// paywall emits 0 findings.
#[test]
fn paywall_dismiss_close_and_swipe_while_purchase_pending_detects_duplicate_navigation() {
    // (a) Fade paywall dismissed via `tap "close"` (flight-tracker style double `back(nav)`).
    let close_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  intro "/"
  paywall "/plus"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation order: Purchase then purchased else purchased_failed
  state subscribed = false
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("intro"))

  action show_offer
    notice = ""
    nav = push(nav, path("paywall"))

  action buy
    notice = ""
    send order = purchase(yearly)

  action purchased(result: Purchase)
    if result.status == "completed"
      subscribed = true
      nav = back(nav)
    else if result.status == "failed"
      notice = "Purchase failed."

  action purchased_failed(err: Failure)
    notice = "Offline."

  action leave_offer
    notice = ""
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "intro"
        Intro(show_offer=show_offer)
      if e.name == "paywall"
        Offer(busy=pending(order), notice=notice, buy=buy, close=leave_offer) presentation="fade" swipe=none

component Intro
  props
    show_offer: action
  view
    column
      text "Welcome"
      button id="continue" press=show_offer
        text "Upgrade"

component Offer
  props
    busy: boolean
    notice: string
    buy: action
    close: action
  view
    column
      text "Go Pro"
      if notice != ""
        text notice id="notice"
      button id="close" press=close label="Close"
        text "Close"
      button id="buy" disabled=busy press=buy
        text "Buy"
"#;
    let close_test = r#"
size 390x844

test "paywall purchase completes"
  given yearly.id = "app.yearly"
  event opened
  tap "continue"
  expect route paywall
  tap "buy"
  purchase answers status="completed"
  expect route intro
  expect state subscribed == true
"#;
    let files_a = [("main.pr", close_pr), ("main.test.pr", close_test)];
    let built_a = compile_and_assert_passing(&files_a);
    let report_a = explore_folder(&built_a, &files_a, ROOT, None, ExploreOptions::default());

    let dup_a = report_a
        .findings
        .iter()
        .find(|f| f.category == ExploreCategory::LateReplyDuplicateNavigation)
        .expect("expected late_reply_duplicate_navigation after `tap \"close\"`");
    assert_eq!(dup_a.severity, ExploreSeverity::Error);
    assert!(dup_a.repro_verified);
    assert!(dup_a.repro_test.contains("size 390x844"));
    assert!(dup_a.repro_test.contains("tap \"close\""));
    assert!(dup_a.repro_test.contains("purchase answers status=\"completed\""));
    assert!(dup_a.repro_test.contains("expect route intro"));
    assert_repro_replays_and_fails_on_expect(close_pr, &dup_a.repro_test);

    // (b) Sheet paywall dismissed via `swipe` (nba `archive` sheet style double `pop`).
    let swipe_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  discover "/"
  profile "/profile"
  archive "/archive"

event client opened()

component App
  resource monthly = product(ios="app.monthly")
  mutation order: Purchase then paid else paid_failed
  state member = false
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("discover"))

  action open_profile
    nav = push(nav, path("profile"))

  action open_archive
    notice = ""
    nav = push(nav, path("archive"))

  action pop
    nav = back(nav)

  action subscribe
    notice = ""
    send order = purchase(monthly)

  action paid(result: Purchase)
    if result.status == "completed"
      member = true
      pop
    else if result.status == "failed"
      notice = "Failed."

  action paid_failed(err: Failure)
    notice = "Offline."

  view
    for e in stack(nav) key=e.id
      if e.name == "discover"
        Discover(open_profile=open_profile)
      if e.name == "profile"
        Profile(open_archive=open_archive)
      if e.name == "archive"
        Archive(busy=pending(order), notice=notice, buy=subscribe, close=pop) presentation="sheet" detent="large" swipe="dismiss"

component Discover
  props
    open_profile: action
  view
    column
      text "Discover"
      button id="profile" press=open_profile
        text "Profile"

component Profile
  props
    open_archive: action
  view
    column
      text "Profile"
      button id="subscribe_account" press=open_archive
        text "Plans"

component Archive
  props
    busy: boolean
    notice: string
    buy: action
    close: action
  view
    column
      text "Archive Pass"
      if notice != ""
        text notice id="notice"
      button id="dismiss" press=close label="Dismiss"
        text "Dismiss"
      button id="subscribe" disabled=busy press=buy
        text "Subscribe"
"#;
    let swipe_test = r#"
test "sheet paywall completes"
  given monthly.id = "app.monthly"
  event opened
  tap "profile"
  tap "subscribe_account"
  expect route archive
  tap "subscribe"
  purchase answers status="completed"
  expect route profile
"#;
    let files_b = [("main.pr", swipe_pr), ("main.test.pr", swipe_test)];
    let built_b = compile_and_assert_passing(&files_b);
    let report_b = explore_folder(&built_b, &files_b, ROOT, None, ExploreOptions::default());

    let dup_b = report_b
        .findings
        .iter()
        .find(|f| f.category == ExploreCategory::LateReplyDuplicateNavigation)
        .expect("expected late_reply_duplicate_navigation after sheet `swipe`");
    assert_eq!(dup_b.severity, ExploreSeverity::Error);
    assert!(dup_b.repro_verified);
    assert!(dup_b.repro_test.contains("swipe"));
    assert!(dup_b.repro_test.contains("purchase answers status=\"completed\""));
    assert!(dup_b.repro_test.contains("expect route profile"));
    assert_repro_replays_and_fails_on_expect(swipe_pr, &dup_b.repro_test);

    // (c) Clean guarded paywall (checks `top(nav)?.name == "paywall"` before popping) emits 0 findings!
    let clean_pr = close_pr.replace(
        "      subscribed = true\n      nav = back(nav)",
        "      subscribed = true\n      match top(nav)\n        case some(page)\n          if page.name == \"paywall\"\n            nav = back(nav)\n        case none",
    );
    let files_c = [("main.pr", clean_pr.as_str()), ("main.test.pr", close_test)];
    let built_c = compile_and_assert_passing(&files_c);
    let report_c = explore_folder(&built_c, &files_c, ROOT, None, ExploreOptions::default());
    assert!(
        report_c.findings.is_empty(),
        "clean guarded paywall must emit 0 false positives, got: {:#?}",
        report_c.findings
    );
}

/// Wave C1a: Back button (`previous`) while permission request is pending +
/// late answer detects `late_reply_route_hijack` with self-replaying repro;
/// clean guarded handler emits 0 findings.
#[test]
fn back_button_while_permission_pending_detects_route_hijack() {
    // NBA-style multi-step `teams` screen (`step == 1` -> `tap "previous"` -> `step == 0`),
    // followed by late `requestNotificationPermission answers state="granted"` hijacking to `discover`.
    let nba_perm_pr = r#"
use PermissionStatus, notificationStatus, requestNotificationPermission from "nux/app"

routes nav
  welcome "/"
  teams "/teams"
  discover "/discover"

event client opened()

component App
  resource notifications = notificationStatus()
  mutation requested: PermissionStatus then dashboard else perm_failed
  state step = 0
  state notice = ""

  on opened
    start

  action start
    nav = push(nav, path("welcome"))

  action choose
    nav = push(nav, path("teams"))

  action advance
    step = 1

  action previous
    if step == 1
      step = 0
    else
      nav = back(nav)

  action enable
    notice = ""
    send requested = requestNotificationPermission()

  action dashboard(status: PermissionStatus)
    step = 0
    nav = push(empty(nav), path("discover"))

  action perm_failed(err: Failure)
    notice = "Couldn't enable notifications."

  view
    for e in stack(nav) key=e.id
      if e.name == "welcome"
        Welcome(start=choose) presentation="none"
      if e.name == "teams"
        Teams(step=step, waiting=pending(requested), notice=notice, next=advance, pop=previous, allow=enable) presentation="none"
      if e.name == "discover"
        Discover() presentation="none"

component Welcome
  props
    start: action
  view
    column
      text "NBA"
      button id="get_started" press=start
        text "Get Started"

component Teams
  props
    step: number
    waiting: boolean
    notice: string
    next: action
    pop: action
    allow: action
  view
    column
      button id="previous" press=pop label="Back"
        text "Back"
      if step == 0
        column
          text "Follow Teams"
          button id="advance" press=next
            text "Next"
      else
        column
          text "Notifications"
          if notice != ""
            text notice id="notice"
          button id="allow" disabled=waiting press=allow
            text "Enable Notifications"

component Discover
  view
    column
      text "Discover" id="discover"
"#;
    let perm_test = r#"
test "allow notifications opens discover"
  given notifications.state = "prompt"
  given notifications.can_prompt = true
  event opened
  tap "get_started"
  tap "advance"
  expect state step == 1
  tap "allow"
  requestNotificationPermission answers state="granted" can_prompt=false
  expect route discover
"#;
    let files = [("main.pr", nba_perm_pr), ("main.test.pr", perm_test)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    let hijack = report
        .findings
        .iter()
        .find(|f| f.category == ExploreCategory::LateReplyRouteHijack)
        .expect("expected late_reply_route_hijack after `tap \"previous\"`");
    assert_eq!(hijack.severity, ExploreSeverity::Error);
    assert!(hijack.repro_verified);
    assert!(hijack.repro_test.contains("tap \"previous\""));
    assert!(
        hijack
            .repro_test
            .contains("requestNotificationPermission answers state=\"granted\" can_prompt=false")
    );
    assert!(hijack.repro_test.contains("expect route teams"));
    assert!(matches!(
        &hijack.kind,
        ExploreFindingKind::LateReplyRouteHijack {
            destination_route: Some(dest),
            ..
        } if dest == "discover"
    ));
    assert_repro_replays_and_fails_on_expect(nba_perm_pr, &hijack.repro_test);

    // Also test a pushed 2-route stack where platform `back` pops `teams -> welcome`
    // and the late permission answer hijacks back onto `discover`.
    let pushed_pr = nba_perm_pr.replace(" presentation=\"none\"", "");
    let files_pushed = [("main.pr", pushed_pr.as_str()), ("main.test.pr", perm_test)];
    let built_pushed = compile_and_assert_passing(&files_pushed);
    let report_pushed = explore_folder(&built_pushed, &files_pushed, ROOT, None, ExploreOptions::default());
    let back_hijack = report_pushed
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyRouteHijack
                && f.repro_test.contains("\n  back\n")
        })
        .expect("expected late_reply_route_hijack via platform `back` on pushed route");
    assert!(back_hijack.repro_verified);
    assert!(back_hijack.repro_test.contains("expect route welcome"));
    assert_repro_replays_and_fails_on_expect(&pushed_pr, &back_hijack.repro_test);

    // Clean guarded version: only navigates to `discover` if still on `teams` step 1.
    let clean_pr = nba_perm_pr.replace(
        "  action dashboard(status: PermissionStatus)\n    step = 0\n    nav = push(empty(nav), path(\"discover\"))",
        "  action dashboard(status: PermissionStatus)\n    if step == 1\n      step = 0\n      nav = push(empty(nav), path(\"discover\"))",
    );
    let files_clean = [("main.pr", clean_pr.as_str()), ("main.test.pr", perm_test)];
    let built_clean = compile_and_assert_passing(&files_clean);
    let report_clean = explore_folder(&built_clean, &files_clean, ROOT, None, ExploreOptions::default());
    assert!(
        report_clean.findings.is_empty(),
        "clean guarded permission handler must emit 0 findings, got: {:#?}",
        report_clean.findings
    );
}

/// Wave C1a: Overlay `Escape` dismissal while pending + late reply detects
/// `late_reply_route_hijack` and `late_reply_stale_write`, while a clean
/// guarded overlay emits 0 findings.
#[test]
fn overlay_escape_dismissal_while_pending_detects_hijack_and_stale_write_and_clean_guard() {
    // (a) Late reply hijacks route after `press key "Escape"` dismissed overlay.
    let hijack_pr = r#"
shape SaveResult
  ok: boolean

send save_note(): SaveResult  needs client

routes nav
  home "/"
  done "/done"

event client opened()

component App
  mutation saving: SaveResult then saved else save_failed
  state show_modal = false
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action open_modal
    show_modal = true

  action close_modal
    show_modal = false

  action submit
    notice = ""
    send saving = save_note()

  action saved(r: SaveResult)
    show_modal = false
    if r.ok
      nav = push(nav, path("done"))

  action save_failed(err: Failure)
    if show_modal
      notice = "Save failed."

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(show_modal=show_modal, busy=pending(saving), notice=notice, open_modal=open_modal, close_modal=close_modal, submit=submit)
      if e.name == "done"
        Done()

component Home
  props
    show_modal: boolean
    busy: boolean
    notice: string
    open_modal: action
    close_modal: action
    submit: action
  view
    column
      text "Home"
      button id="open_modal" anchor="--modal" press=open_modal
        text "Edit"
      if show_modal
        overlay anchor="--modal" placement="bottom" trap-focus=true dismiss=close_modal
          column
            text "Confirm save"
            if notice != ""
              text notice id="notice"
            button id="save" disabled=busy press=submit
              text "Save"

component Done
  view
    column
      text "Saved!" id="done"
"#;
    let overlay_test = r#"
test "save in modal completes"
  event opened
  tap "open_modal"
  tap "save"
  save_note answers ok=true
  expect route done
"#;
    let files_a = [("main.pr", hijack_pr), ("main.test.pr", overlay_test)];
    let built_a = compile_and_assert_passing(&files_a);
    let report_a = explore_folder(&built_a, &files_a, ROOT, None, ExploreOptions::default());

    let hijack = report_a
        .findings
        .iter()
        .find(|f| f.category == ExploreCategory::LateReplyRouteHijack)
        .expect("expected late_reply_route_hijack after Escape overlay dismissal");
    assert_eq!(hijack.severity, ExploreSeverity::Error);
    assert!(hijack.repro_verified);
    assert!(hijack.repro_test.contains("press key \"Escape\""));
    assert!(hijack.repro_test.contains("save_note answers ok=true"));
    assert!(hijack.repro_test.contains("expect route home"));
    assert_repro_replays_and_fails_on_expect(hijack_pr, &hijack.repro_test);

    // (b) Late reply mutates parent state after `press key "Escape"` dismissed overlay -> stale write.
    let stale_pr = hijack_pr
        .replace(
            "  state notice = \"\"",
            "  state notice = \"\"\n  state banner = \"\"",
        )
        .replace(
            "  action saved(r: SaveResult)\n    show_modal = false\n    if r.ok\n      nav = push(nav, path(\"done\"))",
            "  action saved(r: SaveResult)\n    show_modal = false\n    if r.ok\n      banner = \"Saved\"",
        );
    let stale_test = r#"
test "save in modal sets banner"
  event opened
  tap "open_modal"
  tap "save"
  save_note answers ok=true
  expect state banner == "Saved"
"#;
    let files_b = [("main.pr", stale_pr.as_str()), ("main.test.pr", stale_test)];
    let built_b = compile_and_assert_passing(&files_b);
    let report_b = explore_folder(&built_b, &files_b, ROOT, None, ExploreOptions::default());
    let stale = report_b
        .findings
        .iter()
        .find(|f| f.category == ExploreCategory::LateReplyStaleWrite)
        .expect("expected late_reply_stale_write after Escape overlay dismissal");
    assert!(stale.repro_verified);
    assert!(stale.repro_test.contains("press key \"Escape\""));
    assert!(stale.repro_test.contains("expect state banner == \"\""));
    assert_repro_replays_and_fails_on_expect(&stale_pr, &stale.repro_test);

    // (c) Clean guarded overlay (`if show_modal` in `saved`) emits 0 findings!
    let clean_pr = hijack_pr.replace(
        "  action saved(r: SaveResult)\n    show_modal = false\n    if r.ok\n      nav = push(nav, path(\"done\"))",
        "  action saved(r: SaveResult)\n    if show_modal\n      show_modal = false\n      if r.ok\n        nav = push(nav, path(\"done\"))",
    );
    let files_c = [("main.pr", clean_pr.as_str()), ("main.test.pr", overlay_test)];
    let built_c = compile_and_assert_passing(&files_c);
    let report_c = explore_folder(&built_c, &files_c, ROOT, None, ExploreOptions::default());
    assert!(
        report_c.findings.is_empty(),
        "clean guarded overlay must emit 0 false positives, got: {:#?}",
        report_c.findings
    );
}

/// Wave C1a: Arg-change (`type` and `select`, plus Frenzy single-`type` +
/// 215ms timer) while pending + stale late reply detects `late_reply_stale_write`;
/// clean guarded handlers emit 0 findings.
#[test]
fn arg_change_while_pending_detects_stale_write_and_clean_guards_pass() {
    // (a) Subsequent `type` in story alters active search query while pending.
    let search_pr = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  mutation lookup: SearchResult then got_result else lookup_failed
  state query = ""
  state result = ""
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action update_query(next: string)
    query = next

  action run_search
    notice = ""
    send lookup = search_api(q=query)

  action got_result(r: SearchResult)
    result = r.title

  action lookup_failed(err: Failure)
    notice = "Search failed."

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, result=result, notice=notice, busy=pending(lookup), update=update_query, go=run_search)

component Home
  props
    query: string
    result: string
    notice: string
    busy: boolean
    update: action(string)
    go: action
  view
    column
      input id="query" label="Search" value=query change=update
      button id="go" disabled=busy press=go
        text "Search"
      if notice != ""
        text notice id="notice"
      text result id="result"
"#;
    let search_test = r#"
test "search cats then dogs"
  event opened
  type "query" "cats"
  tap "go"
  search_api answers title="Cat Facts"
  expect state result == "Cat Facts"
  type "query" "dogs"
  tap "go"
  search_api answers title="Dog Facts"
  expect state result == "Dog Facts"
"#;
    let files_a = [("main.pr", search_pr), ("main.test.pr", search_test)];
    let built_a = compile_and_assert_passing(&files_a);
    let report_a = explore_folder(&built_a, &files_a, ROOT, None, ExploreOptions::default());

    let stale_a = report_a
        .findings
        .iter()
        .find(|f| f.category == ExploreCategory::LateReplyStaleWrite)
        .expect("expected late_reply_stale_write after typing new query while search pending");
    assert_eq!(stale_a.severity, ExploreSeverity::Warning);
    assert!(stale_a.repro_verified);
    assert!(stale_a.repro_test.contains("type \"query\" \"dogs\""));
    assert!(stale_a.repro_test.contains("search_api answers title=\"Cat Facts\""));
    assert!(stale_a.repro_test.contains("expect state result == \"\""));
    assert_repro_replays_and_fails_on_expect(search_pr, &stale_a.repro_test);

    // (b) Clean guarded search (`if pending_query == query`) emits 0 findings!
    let clean_search_pr = search_pr
        .replace(
            "  state query = \"\"",
            "  state query = \"\"\n  state pending_query = \"\"",
        )
        .replace(
            "  action run_search\n    notice = \"\"\n    send lookup = search_api(q=query)",
            "  action run_search\n    notice = \"\"\n    pending_query = query\n    send lookup = search_api(q=query)",
        )
        .replace(
            "  action got_result(r: SearchResult)\n    result = r.title",
            "  action got_result(r: SearchResult)\n    if pending_query == query\n      result = r.title",
        )
        .replace(
            "  action lookup_failed(err: Failure)\n    notice = \"Search failed.\"",
            "  action lookup_failed(err: Failure)\n    if pending_query == query\n      notice = \"Search failed.\"",
        );
    let files_clean = [("main.pr", clean_search_pr.as_str()), ("main.test.pr", search_test)];
    let built_clean = compile_and_assert_passing(&files_clean);
    let report_clean = explore_folder(&built_clean, &files_clean, ROOT, None, ExploreOptions::default());
    assert!(
        report_clean.findings.is_empty(),
        "clean guarded arg-change handler must emit 0 false positives, got: {:#?}",
        report_clean.findings
    );

    // (c) Frenzy-style single-`type` username check + 215ms advance task:
    //     editing `"username"` while `check_username` is pending leaves stale
    //     `checked = true` which arms `task advance` -> elevated to `Error`!
    let frenzy_pr = r#"
shape Availability
  available: boolean

send check_username(username: string): Availability  needs client

routes nav
  handle "/"
  portrait "/portrait"

event client frenzy_started()

component App
  state checked = false
  state unavailable = false
  state check_failed = false
  mutation validation: Availability then validated else validated_failed

  on frenzy_started
    open

  action open
    nav = push(nav, path("handle"))

  action verify(username: string)
    unavailable = false
    check_failed = false
    send validation = check_username(username=username)

  action validated(result: Availability)
    checked = result.available
    unavailable = not result.available

  action validated_failed(err: Failure)
    check_failed = true

  task advance when checked needs ui
    after(215ms, profile)

  action profile
    checked = false
    nav = replace(nav, path("portrait"))

  view
    for e in stack(nav) key=e.id
      if e.name == "handle"
        Handle(next=verify, checked=checked, unavailable=unavailable, failed=check_failed)
      if e.name == "portrait"
        Portrait()

component Handle
  props
    next: action(string)
    checked: boolean
    unavailable: boolean
    failed: boolean
  state name = ""

  action update(value: string)
    name = value

  action submit
    if name != ""
      next(name)

  view
    column
      if unavailable
        text "Try another username"
      if failed
        text "Couldn't check username."
      if checked
        text "Username available"
      input id="username" label="Username" value=name change=update maxlength=15
      button id="continue" press=submit disabled=(name == "")
        text "Continue"

component Portrait
  view
    column
      text "Portrait"
"#;
    let frenzy_test = r#"
test "username validates and advances after 215ms"
  event frenzy_started
  type "username" "raffi"
  tap "continue"
  check_username answers available=true
  clock + 215ms
  expect route portrait
"#;
    let files_c = [("main.pr", frenzy_pr), ("main.test.pr", frenzy_test)];
    let built_c = compile_and_assert_passing(&files_c);
    let report_c = explore_folder(&built_c, &files_c, ROOT, None, ExploreOptions::default());

    let stale_frenzy = report_c
        .findings
        .iter()
        .find(|f| f.category == ExploreCategory::LateReplyStaleWrite)
        .expect("expected late_reply_stale_write on Frenzy username edit while pending");
    assert_eq!(
        stale_frenzy.severity,
        ExploreSeverity::Error,
        "stale write arming timed navigation task must elevate to Error"
    );
    assert!(stale_frenzy.repro_verified);
    assert!(stale_frenzy.repro_test.contains("type \"username\" \"raffi2\""));
    assert!(stale_frenzy.repro_test.contains("expect state checked == false"));
    assert_repro_replays_and_fails_on_expect(frenzy_pr, &stale_frenzy.repro_test);

    // (d) Subsequent `select` while pending alters active region argument.
    let select_pr = r#"
shape Quote
  price: string

send fetch_quote(region: string): Quote  needs client

routes nav
  home "/"

event client opened()

component App
  mutation quote: Quote then got_quote else quote_failed
  state region = "us"
  state price = ""
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action set_region(next: string)
    region = next

  action load
    notice = ""
    send quote = fetch_quote(region=region)

  action got_quote(q: Quote)
    price = q.price

  action quote_failed(err: Failure)
    notice = "Offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(region=region, price=price, notice=notice, busy=pending(quote), set_region=set_region, load=load)

component Home
  props
    region: string
    price: string
    notice: string
    busy: boolean
    set_region: action(string)
    load: action
  view
    column
      select id="region" label="Region" value=region change=set_region
        option value="us" label="US"
        option value="eu" label="EU"
      button id="load" disabled=busy press=load
        text "Load"
      if notice != ""
        text notice id="notice"
      text price id="price"
"#;
    let select_test = r#"
test "quote for us then eu"
  event opened
  tap "load"
  fetch_quote answers price="$10"
  select "region" "eu"
  tap "load"
  fetch_quote answers price="€9"
"#;
    let files_d = [("main.pr", select_pr), ("main.test.pr", select_test)];
    let built_d = compile_and_assert_passing(&files_d);
    let report_d = explore_folder(&built_d, &files_d, ROOT, None, ExploreOptions::default());

    let stale_d = report_d
        .findings
        .iter()
        .find(|f| f.category == ExploreCategory::LateReplyStaleWrite)
        .expect("expected late_reply_stale_write after select change while pending");
    assert!(stale_d.repro_verified);
    assert!(stale_d.repro_test.contains("select \"region\" \"eu\""));
    assert_repro_replays_and_fails_on_expect(select_pr, &stale_d.repro_test);
}

/// Wave C1a: Virtual clock advance across `record.wake()` armed task deadline
/// while pending + late reply detects late-reply defects, reports unfired armed
/// tasks as structured `coverage_gaps` (NOT false-positive findings) when
/// budget is exhausted, and emits 0 false positives on harmless periodic timers.
#[test]
fn clock_advance_across_armed_task_while_pending_and_coverage_gaps() {
    let timed_paywall_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  intro "/"
  paywall "/plus"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation order: Purchase then purchased else purchased_failed
  state promo_active = false
  state subscribed = false
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("intro"))

  action open_offer
    promo_active = true
    notice = ""
    nav = push(nav, path("paywall"))

  task auto_close when promo_active needs ui
    after(500ms, expire_offer)

  action expire_offer
    promo_active = false
    nav = back(nav)

  action buy
    notice = ""
    send order = purchase(yearly)

  action purchased(result: Purchase)
    promo_active = false
    if result.status == "completed"
      subscribed = true
      nav = back(nav)
    else if result.status == "failed"
      notice = "Failed."

  action purchased_failed(err: Failure)
    notice = "Offline."

  view
    for e in stack(nav) key=e.id
      if e.name == "intro"
        Intro(open_offer=open_offer)
      if e.name == "paywall"
        Offer(busy=pending(order), notice=notice, buy=buy) presentation="fade" swipe=none

component Intro
  props
    open_offer: action
  view
    column
      text "Intro"
      button id="open_offer" press=open_offer
        text "Offer"

component Offer
  props
    busy: boolean
    notice: string
    buy: action
  view
    column
      text "Limited Offer"
      if notice != ""
        text notice id="notice"
      button id="buy" disabled=busy press=buy
        text "Buy"
"#;
    let timed_test = r#"
test "buy before offer expires"
  given yearly.id = "app.yearly"
  event opened
  tap "open_offer"
  expect route paywall
  tap "buy"
  purchase answers status="completed"
  expect route intro
"#;
    let files = [("main.pr", timed_paywall_pr), ("main.test.pr", timed_test)];
    let built = compile_and_assert_passing(&files);

    // (a) Default budget: clock advances +500ms across `auto_close` while `purchase` is
    //     pending -> `expire_offer` pops paywall, then late `purchase` pops AGAIN!
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());
    let dup = report
        .findings
        .iter()
        .find(|f| f.category == ExploreCategory::LateReplyDuplicateNavigation)
        .expect("expected late_reply_duplicate_navigation after clock + 500ms");
    assert_eq!(dup.severity, ExploreSeverity::Error);
    assert!(dup.repro_verified);
    assert!(dup.repro_test.contains("clock + 500ms"));
    assert!(dup.repro_test.contains("purchase answers status=\"completed\""));
    assert!(dup.repro_test.contains("expect route intro"));
    assert_repro_replays_and_fails_on_expect(timed_paywall_pr, &dup.repro_test);
    assert!(
        report.coverage_gaps.is_empty(),
        "auto_close fired during clock-advance exploration, so no coverage gap expected: {:#?}",
        report.coverage_gaps
    );

    // (b) Tight branch budget (`max_branches: 2`): transport failure probes use
    //     both branches, so `auto_close` NEVER fires -> reported as structured
    //     `coverage_gaps` (JSON and text), NOT a false-positive finding!
    let tight = explore_folder(
        &built,
        &files,
        ROOT,
        None,
        ExploreOptions {
            max_branches: 2,
            ..ExploreOptions::default()
        },
    );
    assert!(tight.any_truncated);
    assert!(
        tight.findings.is_empty(),
        "unfired armed task must NOT emit false-positive findings: {:#?}",
        tight.findings
    );
    assert_eq!(tight.coverage_gaps.len(), 1, "expected 1 coverage gap: {:#?}", tight.coverage_gaps);
    let gap = &tight.coverage_gaps[0];
    assert_eq!(gap.task, "auto_close");
    assert_eq!(gap.kind, "unfired_armed_task");
    assert_eq!(gap.due_ms, Some(500));
    let json = tight.json_object();
    assert!(json.contains("\"coverage_gaps\":[{\"test\":"));
    assert!(json.contains("\"task\":\"auto_close\""));
    assert!(json.contains("\"kind\":\"unfired_armed_task\""));
    assert!(json.contains("\"due_ms\":500"));
    let text = tight.text();
    assert!(text.contains("coverage gaps (1 unfired armed task)"));
    assert!(text.contains("task `auto_close` (due +500ms)"));

    // (c) Harmless periodic `every(1s, tick)` task while clean guarded mutation is pending
    //     must emit 0 false-positive findings!
    let ticker_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"
  done "/done"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation order: Purchase then purchased else purchased_failed
  state elapsed = 0 persist
  state active = false
  state notice = ""

  on opened
    open

  action open
    active = true
    nav = push(nav, path("paywall"))

  task heartbeat when active needs ui
    every(1s, tick)

  action tick
    elapsed = elapsed + 1

  action buy
    notice = ""
    send order = purchase(yearly)

  action purchased(result: Purchase)
    if result.status == "completed"
      active = false
      nav = replace(nav, path("done"))
    else if result.status == "failed"
      notice = "Failed."

  action purchased_failed(err: Failure)
    notice = "Offline."

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Offer(busy=pending(order), notice=notice, buy=buy)
      if e.name == "done"
        Done()

component Offer
  props
    busy: boolean
    notice: string
    buy: action
  view
    column
      text "Upgrade"
      if notice != ""
        text notice id="notice"
      button id="buy" disabled=busy press=buy
        text "Buy"

component Done
  view
    column
      text "Done"
"#;
    let ticker_test = r#"
test "buy completes while heartbeat ticks"
  given yearly.id = "app.yearly"
  event opened
  tap "buy"
  purchase answers status="completed"
  expect route done
"#;
    let files_tick = [("main.pr", ticker_pr), ("main.test.pr", ticker_test)];
    let built_tick = compile_and_assert_passing(&files_tick);
    let report_tick = explore_folder(&built_tick, &files_tick, ROOT, None, ExploreOptions::default());
    assert!(
        report_tick.findings.is_empty(),
        "harmless periodic timer must emit 0 false positives, got: {:#?}",
        report_tick.findings
    );
}

/// Wave C1a: Causal grouping deduplicates repeated findings by
/// `(entry_point, target, failure_kind, causal_path)` while preserving every
/// individual verified minimal repro, and separates distinct entry points.
#[test]
fn causal_grouping_groups_by_entry_target_kind_path_and_preserves_repros() {
    let main_pr = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  intro "/"
  paywall "/plus"

event client opened()
event client upgrade()

component App
  resource yearly = product(ios="app.yearly")
  mutation order: Purchase then purchased else purchased_failed
  state tier = "yearly"
  state notice = ""

  on opened
    open

  on upgrade
    open_from_upgrade

  action open
    nav = push(nav, path("intro"))

  action open_from_upgrade
    nav = push(nav, path("intro"))

  action show_offer
    nav = push(nav, path("paywall"))

  action pick_monthly
    tier = "monthly"

  action buy
    notice = ""
    send order = purchase(yearly)

  action purchased(result: Purchase)
    if result.status == "completed"
      nav = back(nav)

  action purchased_failed(err: Failure)
    notice = "Offline."

  action close_offer
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "intro"
        Intro(show_offer=show_offer)
      if e.name == "paywall"
        Offer(busy=pending(order), notice=notice, pick_monthly=pick_monthly, buy=buy, close=close_offer) presentation="fade" swipe=none

component Intro
  props
    show_offer: action
  view
    column
      text "Intro"
      button id="continue" press=show_offer
        text "Continue"

component Offer
  props
    busy: boolean
    notice: string
    pick_monthly: action
    buy: action
    close: action
  view
    column
      text "Offer"
      if notice != ""
        text notice id="notice"
      button id="monthly" disabled=busy press=pick_monthly
        text "Monthly"
      button id="close" press=close label="Close"
        text "Close"
      button id="buy" disabled=busy press=buy
        text "Buy"
"#;
    let test_pr = r#"
test "opened story A"
  given yearly.id = "app.yearly"
  event opened
  tap "continue"
  tap "buy"
  purchase answers status="completed"
  expect route intro

test "opened story B via monthly"
  given yearly.id = "app.yearly"
  event opened
  tap "continue"
  tap "monthly"
  tap "buy"
  purchase answers status="completed"
  expect route intro

test "upgrade story C"
  given yearly.id = "app.yearly"
  event upgrade
  tap "continue"
  tap "buy"
  purchase answers status="completed"
  expect route intro
"#;
    let files = [("main.pr", main_pr), ("main.test.pr", test_pr)];
    let built = compile_and_assert_passing(&files);
    let report = explore_folder(&built, &files, ROOT, None, ExploreOptions::default());

    let dup_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.category == ExploreCategory::LateReplyDuplicateNavigation)
        .collect();
    assert_eq!(dup_findings.len(), 3, "expected 3 individual findings across 3 stories");
    assert!(dup_findings.iter().all(|f| f.repro_verified));

    let dup_groups: Vec<_> = report
        .groups
        .iter()
        .filter(|g| g.category == ExploreCategory::LateReplyDuplicateNavigation)
        .collect();
    assert_eq!(
        dup_groups.len(),
        2,
        "2 `opened` stories must collapse into 1 group while `upgrade` forms a 2nd group: {:#?}",
        dup_groups
    );

    let opened_group = dup_groups
        .iter()
        .find(|g| g.entry_point == "opened")
        .expect("expected `opened` group");
    assert_eq!(opened_group.target, "order");
    assert_eq!(opened_group.failure_kind, "late_reply_duplicate_navigation");
    assert_eq!(opened_group.count, 2);
    assert_eq!(opened_group.repros.len(), 2);
    assert!(opened_group.repros.iter().all(|r| r.repro_verified));

    let upgrade_group = dup_groups
        .iter()
        .find(|g| g.entry_point == "upgrade")
        .expect("expected `upgrade` group");
    assert_eq!(upgrade_group.count, 1);
    assert_eq!(upgrade_group.repros.len(), 1);

    let json = report.json_object();
    assert!(json.contains("\"groups\":["));
    assert!(json.contains("\"entry_point\":\"opened\""));
    assert!(json.contains("\"entry_point\":\"upgrade\""));
    let text = report.text();
    assert!(text.contains("2 occurrences"));
    assert!(text.contains("also reproduced in:"));
}

/// Round 1 Codex review regressions:
/// 1. Non-dismissing button (`expand`) inside an open overlay must not trigger
///    a false `late_reply_route_hijack`.
/// 2. Unrelated tap (`toggle_details`) before a later `type` in a guarded
///    search must not trigger a false `late_reply_stale_write`.
/// 3. Unrelated heartbeat incrementing `elapsed` from `0 -> 1` while a guarded
///    call sends `page=0` must not trigger a false `late_reply_stale_write`.
/// 4. Clock-driven argument change + guarded success + unguarded offline
///    failure handler MUST detect `late_reply_stale_write` on late offline failure.
/// 5. UI-only reactive `failed(lookup)` stale banner MUST include a failing
///    observable assertion (`expect missing "notice"`) that reproduces on replay.
/// 6. Distinct read failure categories (`quiet_background_read` vs
///    `blocking_read_failure`) must stay in separate causal groups.
#[test]
fn round1_review_regressions_soundness_clock_offline_ui_assertion_and_grouping() {
    // 1. Non-dismissing button inside guarded overlay -> 0 false positives.
    let overlay_expand_pr = r#"
shape SaveResult
  ok: boolean

send save_note(): SaveResult  needs client

routes nav
  home "/"
  done "/done"

event client opened()

component App
  mutation saving: SaveResult then saved else save_failed
  state show_modal = false
  state expanded = false
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action open_modal
    show_modal = true

  action close_modal
    show_modal = false

  action toggle_details
    expanded = not expanded

  action submit
    notice = ""
    send saving = save_note()

  action saved(r: SaveResult)
    if show_modal
      show_modal = false
      if r.ok
        nav = push(nav, path("done"))

  action save_failed(err: Failure)
    if show_modal
      notice = "Save failed."

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(show_modal=show_modal, expanded=expanded, busy=pending(saving), notice=notice, open_modal=open_modal, close_modal=close_modal, toggle_details=toggle_details, submit=submit)
      if e.name == "done"
        Done()

component Home
  props
    show_modal: boolean
    expanded: boolean
    busy: boolean
    notice: string
    open_modal: action
    close_modal: action
    toggle_details: action
    submit: action
  view
    column
      text "Home"
      button id="open_modal" anchor="--modal" press=open_modal
        text "Edit"
      if show_modal
        overlay anchor="--modal" placement="bottom" trap-focus=true dismiss=close_modal
          column
            text "Confirm save"
            button id="expand" press=toggle_details
              text (expanded ? "Less" : "More")
            if notice != ""
              text notice id="notice"
            button id="save" disabled=busy press=submit
              text "Save"

component Done
  view
    column
      text "Saved!" id="done"
"#;
    let overlay_expand_test = r#"
test "save in modal with details toggle"
  event opened
  tap "open_modal"
  tap "save"
  save_note answers ok=true
  expect route done
"#;
    let files1 = [("main.pr", overlay_expand_pr), ("main.test.pr", overlay_expand_test)];
    let built1 = compile_and_assert_passing(&files1);
    let report1 = explore_folder(&built1, &files1, ROOT, None, ExploreOptions::default());
    assert!(
        report1.findings.is_empty(),
        "non-dismissing `expand` button inside open overlay must emit 0 false positives: {:#?}",
        report1.findings
    );

    // 2 & 3. Guarded search sending `page=0` with unrelated `toggle_details` tap
    //        before `type "query" "dogs"` AND unrelated heartbeat `elapsed: 0 -> 1` -> 0 findings!
    let guarded_search_pr = r#"
shape SearchResult
  title: string

send search_api(q: string, page: number): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  mutation lookup: SearchResult then got_result else lookup_failed
  state query = ""
  state pending_query = ""
  state page = 0
  state details = false
  state elapsed = 0 persist
  state active = false
  state result = ""
  state notice = ""

  on opened
    open

  action open
    active = true
    nav = push(nav, path("home"))

  task heartbeat when active needs ui
    every(1s, tick)

  action tick
    elapsed = elapsed + 1

  action toggle_details
    details = not details

  action update_query(next: string)
    query = next

  action run_search
    notice = ""
    pending_query = query
    send lookup = search_api(q=query, page=page)

  action got_result(r: SearchResult)
    if pending_query == query
      result = r.title

  action lookup_failed(err: Failure)
    if pending_query == query
      notice = "Search failed."

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, result=result, notice=notice, details=details, busy=pending(lookup), update=update_query, toggle=toggle_details, go=run_search)

component Home
  props
    query: string
    result: string
    notice: string
    details: boolean
    busy: boolean
    update: action(string)
    toggle: action
    go: action
  view
    column
      input id="query" label="Search" value=query change=update
      button id="toggle_details" press=toggle
        text (details ? "Hide" : "Show")
      button id="go" disabled=busy press=go
        text "Search"
      if notice != ""
        text notice id="notice"
      text result id="result"
"#;
    let guarded_search_test = r#"
test "guarded search with details toggle and heartbeat"
  event opened
  type "query" "cats"
  tap "go"
  search_api answers title="Cat Facts"
  expect state result == "Cat Facts"
  tap "toggle_details"
  type "query" "dogs"
  tap "go"
  search_api answers title="Dog Facts"
  expect state result == "Dog Facts"
"#;
    let files2 = [("main.pr", guarded_search_pr), ("main.test.pr", guarded_search_test)];
    let built2 = compile_and_assert_passing(&files2);
    let report2 = explore_folder(&built2, &files2, ROOT, None, ExploreOptions::default());
    assert!(
        report2.findings.is_empty(),
        "unrelated details tap and heartbeat incrementing 0->1 must emit 0 false positives: {:#?}",
        report2.findings
    );

    // 4. Clock-driven argument change + guarded success + unguarded offline failure handler
    //    MUST detect `late_reply_stale_write` on late offline failure!
    let clock_offline_pr = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  mutation lookup: SearchResult then got_result else lookup_failed
  state query = "cats"
  state pending_query = ""
  state auto_switch = false
  state result = ""
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action run_search
    notice = ""
    pending_query = query
    auto_switch = true
    send lookup = search_api(q=query)

  task switch_query when auto_switch needs ui
    after(300ms, switch_to_dogs)

  action switch_to_dogs
    auto_switch = false
    query = "dogs"

  action got_result(r: SearchResult)
    if pending_query == query
      result = r.title

  action lookup_failed(err: Failure)
    // Bug: unguarded failure handler writes notice even after timer switched query to "dogs"!
    notice = "Search failed."

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, result=result, notice=notice, busy=pending(lookup), go=run_search)

component Home
  props
    query: string
    result: string
    notice: string
    busy: boolean
    go: action
  view
    column
      text query id="query_label"
      button id="go" disabled=busy press=go
        text "Search"
      if notice != ""
        text notice id="notice"
      text result id="result"
"#;
    let clock_offline_test = r#"
test "search completes before auto switch"
  event opened
  tap "go"
  search_api answers title="Cat Facts"
  expect state result == "Cat Facts"
"#;
    let files4 = [("main.pr", clock_offline_pr), ("main.test.pr", clock_offline_test)];
    let built4 = compile_and_assert_passing(&files4);
    let report4 = explore_folder(&built4, &files4, ROOT, None, ExploreOptions::default());
    let clock_stale = report4
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("clock + 300ms")
                && f.repro_test.contains("search_api fails \"offline\"")
        })
        .expect("expected clock-driven stale write on late offline failure");
    assert!(clock_stale.repro_verified);
    assert!(clock_stale.repro_test.contains("expect state notice == \"\""));
    assert_repro_replays_and_fails_on_expect(clock_offline_pr, &clock_stale.repro_test);

    // 5. UI-only reactive `failed(lookup)` stale banner (no root state write!)
    //    MUST emit an observable failing assertion (`expect missing "notice"`).
    let reactive_banner_pr = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  mutation lookup: SearchResult then got_result
  state query = ""
  state pending_query = ""
  state result = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action update_query(next: string)
    query = next

  action run_search
    pending_query = query
    send lookup = search_api(q=query)

  action got_result(r: SearchResult)
    if pending_query == query
      result = r.title

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, result=result, failed=failed(lookup), busy=pending(lookup), update=update_query, go=run_search)

component Home
  props
    query: string
    result: string
    failed: boolean
    busy: boolean
    update: action(string)
    go: action
  view
    column
      input id="query" label="Search" value=query change=update
      button id="go" disabled=busy press=go
        text "Search"
      if failed
        text "Search failed." id="notice"
      text result id="result"
"#;
    let reactive_banner_test = r#"
test "search cats then dogs with reactive banner"
  event opened
  type "query" "cats"
  tap "go"
  search_api answers title="Cat Facts"
  type "query" "dogs"
  tap "go"
  search_api answers title="Dog Facts"
"#;
    let files5 = [("main.pr", reactive_banner_pr), ("main.test.pr", reactive_banner_test)];
    let built5 = compile_and_assert_passing(&files5);
    let report5 = explore_folder(&built5, &files5, ROOT, None, ExploreOptions::default());
    let reactive_stale = report5
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("search_api fails \"offline\"")
        })
        .expect("expected stale write for reactive `failed(lookup)` banner");
    assert!(reactive_stale.repro_verified);
    assert!(
        reactive_stale.repro_test.contains("expect missing \"notice\""),
        "UI-only stale banner repro must include `expect missing \"notice\"`:\n{}",
        reactive_stale.repro_test
    );
    assert_repro_replays_and_fails_on_expect(reactive_banner_pr, &reactive_stale.repro_test);

    // 6. Distinct read failure categories (`quiet_background_read` vs `blocking_read_failure`)
    //    must stay in separate causal groups and render the warning repro cleanly.
    let read_groups_pr = r#"
shape Feed
  headline: string

source load_feed(q: string): Feed  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "top"
  resource feed = load_feed(q=query)
  derive title = feed.headline == "" ? "Fallback headline" : feed.headline

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action search(next: string)
    query = next

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(title=title, query=query, search=search)

component Home
  props
    title: string
    query: string
    search: action(string)
  view
    column
      text title id="title"
      input id="query" label="Search" value=query change=search
"#;
    let read_groups_test = r#"
test "typing refreshes feed"
  event opened
  load_feed answers headline="Initial"
  type "query" "sports"
  load_feed answers headline="Sports"
"#;
    let files6 = [("main.pr", read_groups_pr), ("main.test.pr", read_groups_test)];
    let built6 = compile_and_assert_passing(&files6);
    let report6 = explore_folder(&built6, &files6, ROOT, None, ExploreOptions::default());
    assert_eq!(
        report6.groups.len(),
        2,
        "quiet_background_read and blocking_read_failure must remain separate groups: {:#?}",
        report6.groups
    );
    assert!(
        report6.groups.iter().any(|g| {
            g.category == ExploreCategory::BlockingReadFailure
                && g.severity == ExploreSeverity::Warning
                && g.failure_kind == "blocking_read_failure"
        }),
        "expected dedicated blocking_read_failure warning group: {:#?}",
        report6.groups
    );
    assert!(
        report6.groups.iter().any(|g| {
            g.category == ExploreCategory::QuietBackgroundRead
                && g.severity == ExploreSeverity::Info
                && g.failure_kind == "quiet_background_read"
        }),
        "expected dedicated quiet_background_read info group: {:#?}",
        report6.groups
    );
    let text6 = report6.text();
    assert!(
        text6.contains("[warning:blocking_read_failure]")
            && !text6.contains("[warning:quiet_background_read]"),
        "text report must render blocking warning cleanly without conflating quiet advisory:\n{text6}"
    );
}

fn assert_repro_passes_against(fixed_main_pr: &str, repro_test: &str) {
    let files = [("main.pr", fixed_main_pr), ("repro.test.pr", repro_test)];
    let built = match compile(&Folder {
        root: ROOT,
        header: HEADER,
        files: &files,
        assets: &[],
        drawings: &[],
    }) {
        Compiled::Built(b) => b,
        Compiled::Refused(r) => {
            panic!("generated repro failed to compile against fixed program:\n{repro_test}\n{}", r.text(&files))
        }
    };
    let tested = test_folder(&built, &files, "explore-repro-fixed");
    assert_eq!(tested.len(), 1, "expected 1 test in repro");
    assert!(
        tested[0].failure.is_none(),
        "expected generated repro to PASS once the late-reply bug is fixed:\n{repro_test}\nfailure: {:#?}",
        tested[0].failure
    );
}

/// Regression tests for Codex Review Round 2 findings:
/// 1. Control-probe comparison prevents dispatch-action self-mutation (e.g.
///    `page = page + 1`) from falsely attributing unrelated edits or timers to
///    arg changes while still flagging genuine query edits.
/// 2. Clock-driven argument changes on non-tap dispatches (`event opened`)
///    detect stale writes on both late success and late offline failure.
/// 3. Tapping a `cancel` button that opens a confirmation overlay (`0 -> 1`
///    overlays) is not misclassified as backing out a step.
/// 4. Removing scalar-equality fallback prevents an unrelated `notes` input
///    sharing `"cats"` from falsely triggering `late_reply_stale_write`.
/// 5. Unnamed stale UI driven by derived state (`derive show_notice = failed(lookup)`)
///    emits a verified `expect state show_notice == false` repro.
/// 6. Earlier unasserted `send` calls (both at dispatch and during interleaving)
///    are checkpointed with `expect sent <name>` so `expect not sent <name>`
///    strictly isolates the late reply and passes once guarded.
#[test]
fn round2_review_regressions_control_probe_clock_event_confirm_overlay_derive_and_send_checkpoints() {
    // 1. Dispatch action increments `page = page + 1` on each call; unrelated
    //    `toggle_details` and `heartbeat` timer must emit 0 false stale-write
    //    findings, while editing `query` still flags genuine stale writes.
    let self_mutating_pr = r#"
shape SearchResult
  title: string

send search_api(q: string, page: number): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "cats"
  state page = 0
  state details = false
  state ticks = 0 persist
  state result = ""
  state notice = ""
  mutation lookup: SearchResult then got_result else got_failed

  on opened
    open

  task heartbeat when depth(nav) > 0
    every(5s, bump_ticks)

  action open
    nav = push(nav, path("home"))

  action bump_ticks
    ticks = ticks + 1

  action toggle_details
    details = not details

  action update_query(next: string)
    query = next

  action run_search
    page = page + 1
    notice = ""
    send lookup = search_api(q=query, page=page)

  action got_result(r: SearchResult)
    result = r.title

  action got_failed(err: Failure)
    notice = "Offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, details=details, result=result, notice=notice, busy=pending(lookup), update=update_query, toggle=toggle_details, go=run_search)

component Home
  props
    query: string
    details: boolean
    result: string
    notice: string
    busy: boolean
    update: action(string)
    toggle: action
    go: action
  view
    column
      input id="query" label="Search" value=query change=update
      button id="toggle_details" press=toggle
        text "Details"
      button id="go" disabled=busy press=go
        text "Search"
      if details
        text "Extra details"
      if notice != ""
        text notice id="notice"
      text result id="result"
"#;
    let self_mutating_test = r#"
test "toggle details and search"
  event opened
  tap "go"
  search_api answers title="Cat Page 1"
  tap "toggle_details"
  type "query" "dogs"
  tap "go"
  search_api answers title="Dog Page 2"
"#;
    let files1 = [("main.pr", self_mutating_pr), ("main.test.pr", self_mutating_test)];
    let built1 = compile_and_assert_passing(&files1);
    let report1 = explore_folder(&built1, &files1, ROOT, None, ExploreOptions::default());
    assert!(
        !report1.findings.iter().any(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::LateReplyStaleWrite { interleaving, .. }
                if interleaving.contains("toggle_details") || interleaving.starts_with("clock +")
            )
        }),
        "unrelated `toggle_details` and `heartbeat` timer must NOT trigger false stale-write findings when `run_search` increments `page`: {:#?}",
        report1.findings
    );
    assert!(
        report1.findings.iter().any(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("type \"query\" \"dogs\"")
        }),
        "genuine `type \"query\" \"dogs\"` edit must still flag stale write: {:#?}",
        report1.findings
    );

    // 2. Non-tap dispatch (`event opened`) + armed timer changing `query`
    //    must detect stale writes on both late success and late offline failure,
    //    while an unrelated `elapsed` timer emits 0 false positives.
    let event_clock_pr = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "cats"
  state result = ""
  state notice = ""
  mutation lookup: SearchResult then got_result else got_failed

  on opened
    boot

  task switch_query when query == "cats"
    after(1s, change_query)

  action boot
    nav = push(nav, path("home"))
    send lookup = search_api(q=query)

  action change_query
    query = "dogs"

  action got_result(r: SearchResult)
    result = r.title

  action got_failed(err: Failure)
    notice = "Offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, result=result, notice=notice)

component Home
  props
    query: string
    result: string
    notice: string
  view
    column
      text query
      if notice != ""
        text notice id="notice"
      text result id="result"
"#;
    let event_clock_test = r#"
test "opened starts search"
  event opened
  search_api answers title="Cat Facts"
  expect state result == "Cat Facts"
"#;
    let files2 = [("main.pr", event_clock_pr), ("main.test.pr", event_clock_test)];
    let built2 = compile_and_assert_passing(&files2);
    let report2 = explore_folder(&built2, &files2, ROOT, None, ExploreOptions::default());
    let clock_success = report2
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("clock + 1s")
                && f.repro_test.contains("search_api answers title=\"Cat Facts\"")
        })
        .expect("expected clock-driven stale write on late success for `event opened` dispatch");
    assert_repro_replays_and_fails_on_expect(event_clock_pr, &clock_success.repro_test);
    let clock_offline = report2
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("clock + 1s")
                && f.repro_test.contains("search_api fails \"offline\"")
        })
        .expect("expected clock-driven stale write on late offline failure for `event opened` dispatch");
    assert_repro_replays_and_fails_on_expect(event_clock_pr, &clock_offline.repro_test);

    // 3. `cancel` button opening a confirmation overlay (`0 -> 1` overlays)
    //    must NOT be misclassified as `StepBackedOut` / `late_reply_route_hijack`.
    let confirm_overlay_pr = r#"
shape SaveResult
  ok: boolean

send save_profile(): SaveResult  needs client

routes nav
  editor "/"
  done "/done"

event client opened()

component App
  state show_confirm = false
  state notice = ""
  mutation save: SaveResult then saved else save_failed

  on opened
    open

  action open
    nav = push(nav, path("editor"))

  action submit
    notice = ""
    send save = save_profile()

  action ask_cancel
    show_confirm = true

  action keep_editing
    show_confirm = false

  action saved(r: SaveResult)
    if r.ok
      show_confirm = false
      nav = push(nav, path("done"))

  action save_failed(err: Failure)
    notice = "Could not save"

  view
    for e in stack(nav) key=e.id
      if e.name == "editor"
        Editor(show_confirm=show_confirm, notice=notice, busy=pending(save), submit=submit, ask_cancel=ask_cancel, keep=keep_editing)
      if e.name == "done"
        Done()

component Editor
  props
    show_confirm: boolean
    notice: string
    busy: boolean
    submit: action
    ask_cancel: action
    keep: action
  view
    column
      text "Edit profile"
      if notice != ""
        text notice id="notice"
      button id="cancel" anchor="--cancel" press=ask_cancel label="Cancel"
        text "Cancel"
      button id="save" disabled=busy press=submit
        text "Save"
      if show_confirm
        overlay anchor="--cancel" dismiss=keep
          column
            text "Discard unsaved changes?"
            button id="keep" press=keep
              text "Keep editing"

component Done
  view
    column
      text "Saved!"
"#;
    let confirm_overlay_test = r#"
test "save finishes to done"
  event opened
  tap "save"
  save_profile answers ok=true
  expect route done
"#;
    let files3 = [("main.pr", confirm_overlay_pr), ("main.test.pr", confirm_overlay_test)];
    let built3 = compile_and_assert_passing(&files3);
    let report3 = explore_folder(&built3, &files3, ROOT, None, ExploreOptions::default());
    assert!(
        !report3.findings.iter().any(|f| {
            matches!(
                f.category,
                ExploreCategory::LateReplyRouteHijack
                    | ExploreCategory::LateReplyDuplicateNavigation
                    | ExploreCategory::LateReplyStaleWrite
            )
        }),
        "opening a confirmation overlay via `cancel` must NOT emit false late-reply findings: {:#?}",
        report3.findings
    );

    // 4. Unrelated `notes` input sharing `"cats"` with an `event opened`
    //    `search_api(q=query)` call must NOT trigger false `late_reply_stale_write`.
    let unrelated_notes_pr = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "cats"
  state notes = "cats"
  state result = ""
  state notice = ""
  mutation lookup: SearchResult then got_result else got_failed

  on opened
    boot

  action boot
    nav = push(nav, path("home"))
    send lookup = search_api(q=query)

  action edit_notes(next: string)
    notes = next

  action got_result(r: SearchResult)
    result = r.title

  action got_failed(err: Failure)
    notice = "Offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(notes=notes, result=result, notice=notice, edit_notes=edit_notes)

component Home
  props
    notes: string
    result: string
    notice: string
    edit_notes: action(string)
  view
    column
      input id="notes" label="Notes" value=notes change=edit_notes
      if notice != ""
        text notice id="notice"
      text result id="result"
"#;
    let unrelated_notes_test = r#"
test "opened searches while notes edited later"
  event opened
  search_api answers title="Cat Facts"
  type "notes" "dogs"
  expect state notes == "dogs"
"#;
    let files4 = [("main.pr", unrelated_notes_pr), ("main.test.pr", unrelated_notes_test)];
    let built4 = compile_and_assert_passing(&files4);
    let report4 = explore_folder(&built4, &files4, ROOT, None, ExploreOptions::default());
    assert!(
        !report4
            .findings
            .iter()
            .any(|f| f.category == ExploreCategory::LateReplyStaleWrite),
        "editing unrelated `notes` initialized to `\"cats\"` must NOT trigger false `late_reply_stale_write`: {:#?}",
        report4.findings
    );

    // 5. Unnamed stale banner driven by `derive show_notice = failed(lookup)`
    //    must emit a verified `expect state show_notice == false` repro that
    //    passes once stale mutation state is cleared on query change.
    let derive_banner_buggy = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "cats"
  state pending_query = ""
  state result = ""
  mutation lookup: SearchResult then got_result
  derive show_notice = failed(lookup)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action update_query(next: string)
    query = next

  action run_search
    pending_query = query
    send lookup = search_api(q=query)

  action got_result(r: SearchResult)
    if pending_query == query
      result = r.title

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, result=result, show_notice=show_notice, busy=pending(lookup), update=update_query, go=run_search)

component Home
  props
    query: string
    result: string
    show_notice: boolean
    busy: boolean
    update: action(string)
    go: action
  view
    column
      input id="query" label="Search" value=query change=update
      button id="go" disabled=busy press=go
        text "Search"
      if show_notice
        text "Search failed."
      text result id="result"
"#;
    let derive_banner_fixed = derive_banner_buggy.replace(
        "  derive show_notice = failed(lookup)",
        "  derive show_notice = failed(lookup) and pending_query == query",
    );
    let derive_banner_test = r#"
test "search cats then dogs with derived banner"
  event opened
  type "query" "cats"
  tap "go"
  search_api answers title="Cat Facts"
  type "query" "dogs"
  tap "go"
  search_api answers title="Dog Facts"
"#;
    let files5 = [("main.pr", derive_banner_buggy), ("main.test.pr", derive_banner_test)];
    let built5 = compile_and_assert_passing(&files5);
    let report5 = explore_folder(&built5, &files5, ROOT, None, ExploreOptions::default());
    let derive_stale = report5
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("search_api fails \"offline\"")
        })
        .expect("expected stale write for unnamed banner driven by `derive show_notice = failed(lookup)`");
    assert!(derive_stale.repro_verified);
    assert!(
        derive_stale.repro_test.contains("expect state show_notice == false"),
        "expected derived-state regression assertion:\n{}",
        derive_stale.repro_test
    );
    assert_repro_replays_and_fails_on_expect(derive_banner_buggy, &derive_stale.repro_test);
    assert_repro_passes_against(&derive_banner_fixed, &derive_stale.repro_test);

    // 6. Earlier unasserted `send track(...)` at dispatch AND during
    //    interleaving must be checkpointed with `expect sent track` so
    //    `expect not sent track` isolates ONLY the late reply and passes once
    //    the late handler is guarded.
    let send_checkpoint_buggy = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client
send track(event: string)  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "cats"
  state pending_query = ""
  state notice = ""
  mutation lookup: SearchResult then got_result else got_failed

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action update_query(next: string)
    query = next
    track(event="query_edited")

  action run_search
    pending_query = query
    notice = ""
    track(event="search_started")
    send lookup = search_api(q=query)

  action got_result(r: SearchResult)
    track(event="search_finished")

  action got_failed(err: Failure)
    notice = "Offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, notice=notice, busy=pending(lookup), update=update_query, go=run_search)

component Home
  props
    query: string
    notice: string
    busy: boolean
    update: action(string)
    go: action
  view
    column
      input id="query" label="Search" value=query change=update
      button id="go" disabled=busy press=go
        text "Search"
      if notice != ""
        text notice id="notice"
"#;
    let send_checkpoint_fixed = send_checkpoint_buggy.replace(
        "  action got_result(r: SearchResult)\n    track(event=\"search_finished\")",
        "  action got_result(r: SearchResult)\n    if pending_query == query\n      track(event=\"search_finished\")",
    );
    let send_checkpoint_test = r#"
test "search emits telemetry without asserting sent"
  event opened
  tap "go"
  search_api answers title="Cat Facts"
  type "query" "dogs"
  tap "go"
  search_api answers title="Dog Facts"
"#;
    let files6 = [("main.pr", send_checkpoint_buggy), ("main.test.pr", send_checkpoint_test)];
    let built6 = compile_and_assert_passing(&files6);
    let report6 = explore_folder(&built6, &files6, ROOT, None, ExploreOptions::default());
    let send_stale = report6
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("expect not sent track")
        })
        .expect("expected late-send stale write with `expect not sent track`");
    assert!(send_stale.repro_verified);
    assert!(
        send_stale.repro_test.matches("expect sent track").count() >= 2,
        "expected `expect sent track` checkpoints after both dispatch and interleaving edit:\n{}",
        send_stale.repro_test
    );
    assert_repro_replays_and_fails_on_expect(send_checkpoint_buggy, &send_stale.repro_test);
    assert_repro_passes_against(&send_checkpoint_fixed, &send_stale.repro_test);
}

/// Regression tests for Codex Review Round 3 findings:
/// 1. Argument dependencies are scoped strictly to the originating dispatch
///    action (separate `find_notes` event sending `search_api(q=notes)` must
///    not taint `opened`'s `search_api(q=query)`).
/// 2. Statement-level dispatch guards (`if elapsed < 10 { send ... }`) are
///    kept separate from value-producing argument expressions (`use_alt ? alt : q`).
/// 3. Derived-state assertions prioritize the UI-driving leaf derive
///    (`show_notice`) over intermediate upstream settlement flags (`has_failed`),
///    so guarding `show_notice` makes the generated repro pass.
#[test]
fn round3_review_regressions_dispatch_site_guard_separation_and_ui_driving_derive() {
    // 1. Separate `find_notes` action sends `search_api(q=notes)` into the
    //    same mutation as `opened`'s `search_api(q=query)`; editing `notes`
    //    during `opened`'s pending call must emit 0 false stale writes, while
    //    editing `query` still flags genuine stale writes.
    let multi_sender_pr = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()
event client find_notes()

component App
  state query = "cats"
  state notes = "scratch"
  state result = ""
  state notice = ""
  mutation lookup: SearchResult then got_result else got_failed

  on opened
    boot

  on find_notes
    search_notes

  action boot
    nav = push(nav, path("home"))
    send lookup = search_api(q=query)

  action search_notes
    nav = push(nav, path("home"))
    send lookup = search_api(q=notes)

  action edit_notes(next: string)
    notes = next

  action edit_query(next: string)
    query = next

  action got_result(r: SearchResult)
    result = r.title

  action got_failed(err: Failure)
    notice = "Offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, notes=notes, result=result, notice=notice, edit_query=edit_query, edit_notes=edit_notes)

component Home
  props
    query: string
    notes: string
    result: string
    notice: string
    edit_query: action(string)
    edit_notes: action(string)
  view
    column
      input id="query" label="Query" value=query change=edit_query
      input id="notes" label="Notes" value=notes change=edit_notes
      if notice != ""
        text notice id="notice"
      text result id="result"
"#;
    let multi_sender_test = r#"
test "opened searches query then user edits notes"
  event opened
  search_api answers title="Cat Facts"
  type "notes" "updated"
  expect state notes == "updated"
"#;
    let files1 = [("main.pr", multi_sender_pr), ("main.test.pr", multi_sender_test)];
    let built1 = compile_and_assert_passing(&files1);
    let report1 = explore_folder(&built1, &files1, ROOT, None, ExploreOptions::default());
    assert!(
        !report1
            .findings
            .iter()
            .any(|f| f.category == ExploreCategory::LateReplyStaleWrite),
        "editing `notes` during `opened`'s `search_api(q=query)` must NOT inherit `find_notes`'s `notes` dependency: {:#?}",
        report1.findings
    );

    // 2a. Statement-level dispatch guard `if elapsed < 10 { send lookup = search_api(q=query) }`
    //     with timer incrementing `elapsed` `0 -> 1` must NOT emit false stale writes.
    let dispatch_guard_pr = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "cats" persist
  state elapsed = 0 persist
  state result = ""
  state notice = ""
  mutation lookup: SearchResult then got_result else got_failed

  on opened
    boot

  task tick when depth(nav) > 0
    every(1s, bump_elapsed)

  action boot
    nav = push(nav, path("home"))
    if elapsed < 10
      send lookup = search_api(q=query)

  action bump_elapsed
    elapsed = elapsed + 1

  action got_result(r: SearchResult)
    result = r.title

  action got_failed(err: Failure)
    notice = "Offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(result=result, notice=notice)

component Home
  props
    result: string
    notice: string
  view
    column
      text "Ready"
      if notice != ""
        text notice id="notice"
      text result id="result"
"#;
    let dispatch_guard_test = r#"
test "opened runs guarded search"
  event opened
  search_api answers title="Cat Facts"
  expect state result == "Cat Facts"
"#;
    let files2a = [("main.pr", dispatch_guard_pr), ("main.test.pr", dispatch_guard_test)];
    let built2a = compile_and_assert_passing(&files2a);
    let report2a = explore_folder(&built2a, &files2a, ROOT, None, ExploreOptions::default());
    assert!(
        !report2a
            .findings
            .iter()
            .any(|f| f.category == ExploreCategory::LateReplyStaleWrite),
        "statement-level dispatch guard `if elapsed < 10` must NOT be treated as an argument dependency when `elapsed` ticks 0 -> 1: {:#?}",
        report2a.findings
    );

    // 2b. Value-producing conditional expression `use_alt ? alt_q : query`
    //     feeding the argument STILL detects a stale write when a timer flips `use_alt`.
    let cond_arg_expr_pr = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "cats" persist
  state alt_q = "dogs" persist
  state use_alt = false persist
  state result = ""
  state notice = ""
  mutation lookup: SearchResult then got_result else got_failed

  on opened
    boot

  task flip_mode when not use_alt
    after(1s, enable_alt)

  action boot
    nav = push(nav, path("home"))
    send lookup = search_api(q=use_alt ? alt_q : query)

  action enable_alt
    use_alt = true

  action got_result(r: SearchResult)
    result = r.title

  action got_failed(err: Failure)
    notice = "Offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(result=result, notice=notice)

component Home
  props
    result: string
    notice: string
  view
    column
      text "Ready"
      if notice != ""
        text notice id="notice"
      text result id="result"
"#;
    let cond_arg_expr_test = r#"
test "opened runs conditional arg search"
  event opened
  search_api answers title="Cat Facts"
  expect state result == "Cat Facts"
"#;
    let files2b = [("main.pr", cond_arg_expr_pr), ("main.test.pr", cond_arg_expr_test)];
    let built2b = compile_and_assert_passing(&files2b);
    let report2b = explore_folder(&built2b, &files2b, ROOT, None, ExploreOptions::default());
    let cond_hit = report2b
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("clock + 1s")
        })
        .expect("value-producing ternary `use_alt ? alt_q : query` must still flag stale write when timer flips `use_alt`");
    assert_repro_replays_and_fails_on_expect(cond_arg_expr_pr, &cond_hit.repro_test);

    // 3. `derive has_failed = failed(lookup)` followed by `derive show_notice = has_failed`
    //    must assert `expect state show_notice == false` (the UI-driving leaf
    //    derive), NOT `expect state has_failed == false`, so guarding
    //    `show_notice` with `pending_query == query` makes the repro PASS.
    let chained_derive_buggy = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "cats"
  state pending_query = ""
  state result = ""
  mutation lookup: SearchResult then got_result
  derive has_failed = failed(lookup)
  derive show_notice = has_failed

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action update_query(next: string)
    query = next

  action run_search
    pending_query = query
    send lookup = search_api(q=query)

  action got_result(r: SearchResult)
    if pending_query == query
      result = r.title

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, result=result, show_notice=show_notice, busy=pending(lookup), update=update_query, go=run_search)

component Home
  props
    query: string
    result: string
    show_notice: boolean
    busy: boolean
    update: action(string)
    go: action
  view
    column
      input id="query" label="Search" value=query change=update
      button id="go" disabled=busy press=go
        text "Search"
      if show_notice
        text "Search failed."
      text result id="result"
"#;
    let chained_derive_fixed = chained_derive_buggy.replace(
        "  derive show_notice = has_failed",
        "  derive show_notice = has_failed and pending_query == query",
    );
    let chained_derive_test = r#"
test "search cats then dogs with chained derive banner"
  event opened
  type "query" "cats"
  tap "go"
  search_api answers title="Cat Facts"
  type "query" "dogs"
  tap "go"
  search_api answers title="Dog Facts"
"#;
    let files3 = [("main.pr", chained_derive_buggy), ("main.test.pr", chained_derive_test)];
    let built3 = compile_and_assert_passing(&files3);
    let report3 = explore_folder(&built3, &files3, ROOT, None, ExploreOptions::default());
    let chained_stale = report3
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("search_api fails \"offline\"")
        })
        .expect("expected stale write for chained derive banner");
    assert!(chained_stale.repro_verified);
    assert!(
        chained_stale.repro_test.contains("expect state show_notice == false")
            && !chained_stale.repro_test.contains("expect state has_failed == false"),
        "repro must assert UI-driving `show_notice`, not upstream `has_failed`:\n{}",
        chained_stale.repro_test
    );
    assert_repro_replays_and_fails_on_expect(chained_derive_buggy, &chained_stale.repro_test);
    assert_repro_passes_against(&chained_derive_fixed, &chained_stale.repro_test);
}

/// Regression tests for Codex Review Round 4 findings:
/// 1. Promoting a queued call (`mutation ... queue`) after an earlier call
///    settles preserves the originating enqueue action's argument dependencies
///    so stale-write exploration still fires on the promoted call.
/// 2. Moving focus (`focus "query"` -> `focus "notes"`) resolves the previous
///    control's `blur=` handler so blur-dispatched mutations retain their
///    argument dependencies.
#[test]
fn round4_review_regressions_queued_promotion_and_focus_blur_dispatch() {
    // 1. `queue` mutation promotes second search after first settles; editing
    //    `query` while the promoted second call is pending must still detect
    //    both late-success and late-offline stale writes.
    let queued_pr = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "cats"
  state result = ""
  state notice = ""
  mutation lookup: SearchResult queue then got_result else got_failed

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action update_query(next: string)
    query = next

  action run_search
    notice = ""
    send lookup = search_api(q=query)

  action got_result(r: SearchResult)
    result = r.title

  action got_failed(err: Failure)
    notice = "Offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, result=result, notice=notice, update=update_query, go=run_search)

component Home
  props
    query: string
    result: string
    notice: string
    update: action(string)
    go: action
  view
    column
      input id="query" label="Search" value=query change=update
      button id="go" press=go
        text "Search"
      if notice != ""
        text notice id="notice"
      text result id="result"
"#;
    let queued_test = r#"
test "queued searches promote second call"
  event opened
  tap "go"
  type "query" "dogs"
  tap "go"
  search_api answers title="Cat Facts"
  search_api answers title="Dog Facts"
  type "query" "birds"
  expect state query == "birds"
"#;
    let files1 = [("main.pr", queued_pr), ("main.test.pr", queued_test)];
    let built1 = compile_and_assert_passing(&files1);
    let report1 = explore_folder(&built1, &files1, ROOT, None, ExploreOptions::default());
    let promoted_success = report1
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("type \"query\" \"birds\"")
                && f.repro_test.contains("search_api answers title=\"Dog Facts\"")
        })
        .expect("expected late-success stale write on promoted queued call");
    assert_repro_replays_and_fails_on_expect(queued_pr, &promoted_success.repro_test);
    let promoted_offline = report1
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("type \"query\" \"birds\"")
                && f.repro_test.contains("search_api fails \"offline\"")
        })
        .expect("expected late-offline stale write on promoted queued call");
    assert_repro_replays_and_fails_on_expect(queued_pr, &promoted_offline.repro_test);

    // 2. Focus change (`focus "query"` -> `focus "notes"`) triggers `blur=run_search`
    //    on `"query"`, preserving `query` as the pending call's argument dependency.
    let focus_blur_pr = r#"
shape SearchResult
  title: string

send search_api(q: string): SearchResult  needs client

routes nav
  home "/"

event client opened()

component App
  state query = "cats"
  state notes = ""
  state result = ""
  state notice = ""
  mutation lookup: SearchResult then got_result else got_failed

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action update_query(next: string)
    query = next

  action update_notes(next: string)
    notes = next

  action run_search
    notice = ""
    send lookup = search_api(q=query)

  action got_result(r: SearchResult)
    result = r.title

  action got_failed(err: Failure)
    notice = "Offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(query=query, notes=notes, result=result, notice=notice, update_query=update_query, update_notes=update_notes, run_search=run_search)

component Home
  props
    query: string
    notes: string
    result: string
    notice: string
    update_query: action(string)
    update_notes: action(string)
    run_search: action
  view
    column
      input id="query" label="Search" value=query change=update_query blur=run_search
      input id="notes" label="Notes" value=notes change=update_notes
      if notice != ""
        text notice id="notice"
      text result id="result"
"#;
    let focus_blur_test = r#"
test "focus move triggers blur search"
  event opened
  focus "query"
  type "query" "cats"
  focus "notes"
  search_api answers title="Cat Facts"
  type "query" "dogs"
  expect state query == "dogs"
"#;
    let files2 = [("main.pr", focus_blur_pr), ("main.test.pr", focus_blur_test)];
    let built2 = compile_and_assert_passing(&files2);
    let report2 = explore_folder(&built2, &files2, ROOT, None, ExploreOptions::default());
    let blur_success = report2
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("type \"query\" \"dogs\"")
                && f.repro_test.contains("search_api answers title=\"Cat Facts\"")
        })
        .expect("expected late-success stale write for focus-triggered blur search");
    assert_repro_replays_and_fails_on_expect(focus_blur_pr, &blur_success.repro_test);
    let blur_offline = report2
        .findings
        .iter()
        .find(|f| {
            f.category == ExploreCategory::LateReplyStaleWrite
                && f.repro_test.contains("type \"query\" \"dogs\"")
                && f.repro_test.contains("search_api fails \"offline\"")
        })
        .expect("expected late-offline stale write for focus-triggered blur search");
    assert_repro_replays_and_fails_on_expect(focus_blur_pr, &blur_offline.repro_test);
}

#[test]
fn wave_c2a_explorer_tracks_logical_calls_vs_retry_attempts_and_walks_retry_exhaustion() {
    // 1. Retrying resource with reactive post-exhaustion UI: story walks 2 retries
    //    (3 total attempts for 1 logical call) -> logical_calls == 1, attempt_count == 3,
    //    and explorer reports zero silent-failure findings because post-exhaustion UI renders error.
    let handled_pr = r#"
shape Catalog
  title: string

source load_catalog(region: string): Catalog  needs client

routes nav
  home "/"

event client opened()

component App
  state region = "us"
  resource catalog = load_catalog(region) retry=backoff(2, base=500ms, max=5s)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(title=catalog.title, loading=pending(catalog), errored=failed(catalog))

component Home
  props
    title: option<string>
    loading: boolean
    errored: boolean
  view
    column
      if loading
        text "Loading..." id="spinner"
      if errored
        text "Could not load catalog." id="err"
      text (title ?? "") id="title"
"#;
    let handled_test = r#"
test "retrying catalog recovers on third attempt"
  event opened
  load_catalog fails "offline"
  clock + 500ms
  load_catalog fails "timeout"
  clock + 1s
  load_catalog answers title="Spring Catalog"
  expect text "title" == "Spring Catalog"
"#;
    let files_handled = [("main.pr", handled_pr), ("main.test.pr", handled_test)];
    let built_handled = compile_and_assert_passing(&files_handled);
    let report_handled = explore_folder(&built_handled, &files_handled, ROOT, None, ExploreOptions::default());
    assert_eq!(report_handled.total_logical_calls, 1, "expected 1 logical call across retries");
    assert_eq!(report_handled.total_attempt_count, 3, "expected 3 total attempts (initial + 2 retries)");
    assert_eq!(report_handled.stories[0].logical_calls, 1);
    assert_eq!(report_handled.stories[0].attempt_count, 3);
    assert!(
        report_handled.json_object().contains("\"logical_calls\":1,\"attempt_count\":3"),
        "expected logical_calls and attempt_count in JSON:\n{}",
        report_handled.json_object()
    );
    assert!(
        !report_handled
            .findings
            .iter()
            .any(|f| matches!(f.kind, ExploreFindingKind::SilentTransportFailure { .. })),
        "handled post-exhaustion UI should produce no silent failure findings, got: {:?}",
        report_handled.findings
    );

    // 2. Retrying resource with NO post-exhaustion failure UI: explorer walks
    //    the backoff schedule through exhaustion and emits a verified repro
    //    containing `clock + 500ms` and `clock + 1s`.
    let silent_pr = r#"
shape Catalog
  title: string

source load_catalog(region: string): Catalog  needs client

routes nav
  home "/"

event client opened()

component App
  state region = "us"
  resource catalog = load_catalog(region) retry=backoff(2, base=500ms, max=5s)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(title=catalog.title, loading=pending(catalog))

component Home
  props
    title: option<string>
    loading: boolean
  view
    column
      if loading
        text "Loading..." id="spinner"
      text (title ?? "Empty") id="title"
"#;
    let silent_test = r#"
test "catalog loads"
  event opened
  load_catalog answers title="Spring Catalog"
  expect text "title" == "Spring Catalog"
"#;
    let files_silent = [("main.pr", silent_pr), ("main.test.pr", silent_test)];
    let built_silent = compile_and_assert_passing(&files_silent);
    let report_silent = explore_folder(&built_silent, &files_silent, ROOT, None, ExploreOptions::default());
    assert_eq!(report_silent.total_logical_calls, 1);
    assert_eq!(report_silent.total_attempt_count, 1);
    let silent_hit = report_silent
        .findings
        .iter()
        .find(|f| matches!(f.kind, ExploreFindingKind::SilentTransportFailure { .. }))
        .expect("expected explorer to catch silent failure after retry exhaustion");
    assert!(silent_hit.repro_verified);
    assert!(
        silent_hit.repro_test.contains("clock + 500ms") && silent_hit.repro_test.contains("clock + 1s"),
        "repro must walk backoff deadlines through exhaustion:\n{}",
        silent_hit.repro_test
    );
}

#[test]
fn wave_c2a_round1_review_regressions_bounded_retry_oldest_call_followup_history_and_dispatch_counts() {
    // 1. Periodic task refreshing a retrying resource at the backoff deadline
    //    must NOT hang retry exploration, and multi-wake `clock + 3s` must count
    //    every dispatched attempt (4 attempts, 4 logical calls) rather than only
    //    surviving pending calls.
    let periodic_refresh_pr = r#"
shape Catalog
  title: string

source load_catalog(): Catalog  needs client

routes nav
  home "/"

event client opened()

component App
  state active = false
  resource catalog = load_catalog() retry=backoff(2, base=1s, max=5s)

  task poll when active needs ui
    every(1s, reload)

  on opened
    open

  action open
    active = true
    nav = push(nav, path("home"))

  action reload
    refresh catalog

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(title=catalog.title, loading=pending(catalog), errored=failed(catalog))

component Home
  props
    title: option<string>
    loading: boolean
    errored: boolean
  view
    column
      if errored
        text "Failed" id="error"
      else if loading
        text "Loading..." id="spinner"
      else
        text (title ?? "Empty") id="title"
"#;
    let periodic_test = r#"
test "periodic refresh across multi-wake clock step"
  event opened
  expect called load_catalog
  clock + 3s
  expect text "spinner" == "Loading..."
"#;
    let files_periodic = [("main.pr", periodic_refresh_pr), ("main.test.pr", periodic_test)];
    let built_periodic = compile_and_assert_passing(&files_periodic);
    let report_periodic = explore_folder(
        &built_periodic,
        &files_periodic,
        ROOT,
        None,
        ExploreOptions::default(),
    );
    assert_eq!(
        report_periodic.total_attempt_count, 4,
        "1 initial + 3 periodic refreshes during `clock + 3s` must count as 4 attempts"
    );
    assert_eq!(
        report_periodic.total_logical_calls, 4,
        "all 4 dispatches are fresh logical calls (none are backoff retries)"
    );

    // 2. Two resources sharing the same source where the second resource's
    //    original call is older than the first resource's retry: the explorer
    //    must NOT settle the second resource in place of the first retry and
    //    must NOT emit a false silent-failure finding while the retry is pending.
    let shared_source_pr = r#"
shape Item
  label: string

source fetch_item(kind: string): Item  needs client

routes nav
  home "/"

event client opened()

component App
  resource first = fetch_item("first") retry=backoff(2, base=500ms, max=5s)
  resource second = fetch_item("second")

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(
          first_label=first.label,
          first_loading=pending(first),
          second_label=second.label,
          second_failed=failed(second)
        )

component Home
  props
    first_label: option<string>
    first_loading: boolean
    second_label: option<string>
    second_failed: boolean
  view
    column
      if first_loading
        text "Loading first..." id="first_spinner"
      else
        text (first_label ?? "No first") id="first_label"
      if second_failed
        text "Second failed" id="second_error"
      else
        text (second_label ?? "No second") id="second_label"
"#;
    let shared_test = r#"
test "shared source loads both"
  event opened
  fetch_item answers label="First OK"
  fetch_item answers label="Second OK"
  expect text "first_label" == "First OK"
  expect text "second_label" == "Second OK"
"#;
    let files_shared = [("main.pr", shared_source_pr), ("main.test.pr", shared_test)];
    let built_shared = compile_and_assert_passing(&files_shared);
    let report_shared = explore_folder(
        &built_shared,
        &files_shared,
        ROOT,
        None,
        ExploreOptions::default(),
    );
    assert!(
        !report_shared.findings.iter().any(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::SilentTransportFailure { target_name, .. } if target_name == "first"
            )
        }),
        "must not emit a false silent failure for `first` when `second` is older than `first`'s retry: {:#?}",
        report_shared.findings
    );

    // 3. Fallback resource guarded by `when failed(catalog)` after `catalog`'s
    //    retries exhaust: explorer must carry the full retry clock/failure
    //    history and advanced timing into follow-up exploration so a silent
    //    fallback failure produces a verified repro.
    let fallback_pr = r#"
shape Catalog
  title: string

source load_primary(): Catalog  needs client
source load_fallback(): Catalog  needs client

routes nav
  home "/"

event client opened()

component App
  resource catalog = load_primary() retry=backoff(2, base=500ms, max=5s)
  resource backup = load_fallback() when failed(catalog)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(
          title=catalog.title,
          backup_title=backup.title,
          loading=pending(catalog) or pending(backup)
        )

component Home
  props
    title: option<string>
    backup_title: option<string>
    loading: boolean
  view
    column
      if loading
        text "Loading..." id="spinner"
      else
        text (title ?? backup_title ?? "Empty") id="title"
"#;
    let fallback_test = r#"
test "primary catalog succeeds"
  event opened
  load_primary answers title="Primary"
  expect text "title" == "Primary"
"#;
    let files_fallback = [("main.pr", fallback_pr), ("main.test.pr", fallback_test)];
    let built_fallback = compile_and_assert_passing(&files_fallback);
    let report_fallback = explore_folder(
        &built_fallback,
        &files_fallback,
        ROOT,
        None,
        ExploreOptions::default(),
    );
    let backup_hit = report_fallback
        .findings
        .iter()
        .find(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::SilentTransportFailure { target_name, .. } if target_name == "backup"
            )
        })
        .expect("expected verified silent failure finding for post-exhaustion `backup` fallback");
    assert!(backup_hit.repro_verified);
    assert!(
        backup_hit.repro_test.contains("clock + 500ms")
            && backup_hit.repro_test.contains("clock + 1s")
            && backup_hit.repro_test.contains("load_fallback fails"),
        "fallback repro must include full primary retry schedule + fallback failure:\n{}",
        backup_hit.repro_test
    );
}

#[test]
fn wave_c2a_round2_review_regressions_final_dispatch_followup_ids_and_clock_limit_truncation() {
    // 1. An unrelated periodic 500ms poll firing during a 1s retry backoff must
    //    NOT be misattributed as a recovery follow-up call of the exhausted
    //    retry, so tight `max_branches: 4` still catches the `when failed(catalog)`
    //    fallback failure instead of burning budget on the unrelated poll.
    let poll_and_fallback_pr = r#"
shape Catalog
  title: string

shape Heartbeat
  ok: boolean

source load_primary(): Catalog  needs client
source load_fallback(): Catalog  needs client
send ping(): Heartbeat  needs client

routes nav
  home "/"

event client opened()

component App
  state active = false
  mutation hb: Heartbeat
  resource catalog = load_primary() retry=backoff(1, base=1s, max=5s)
  resource backup = load_fallback() when failed(catalog)

  task heartbeat when active needs ui
    every(500ms, do_ping)

  on opened
    open

  action open
    active = true
    nav = push(nav, path("home"))

  action do_ping
    send hb = ping()

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(
          title=catalog.title,
          backup_title=backup.title,
          loading=pending(catalog) or pending(backup)
        )

component Home
  props
    title: option<string>
    backup_title: option<string>
    loading: boolean
  view
    column
      if loading
        text "Loading..." id="spinner"
      else
        text (title ?? backup_title ?? "Empty") id="title"
"#;
    let poll_test = r#"
test "primary succeeds before poll"
  event opened
  load_primary answers title="Primary"
  expect text "title" == "Primary"
"#;
    let files_poll = [("main.pr", poll_and_fallback_pr), ("main.test.pr", poll_test)];
    let built_poll = compile_and_assert_passing(&files_poll);
    let report_poll = explore_folder(
        &built_poll,
        &files_poll,
        ROOT,
        None,
        ExploreOptions {
            max_branches: 4,
            ..ExploreOptions::default()
        },
    );
    assert!(
        report_poll.findings.iter().any(|f| {
            matches!(
                &f.kind,
                ExploreFindingKind::SilentTransportFailure { target_name, .. } if target_name == "backup"
            )
        }),
        "expected `backup` silent failure even with max_branches=4 and 500ms poll during backoff; got: {:#?}",
        report_poll.findings
    );

    // 2. When advancing virtual clock to a retry deadline exceeds the runner's
    //    catch-up wake limit (e.g. 15s backoff alongside an `every(10ms, ...)`
    //    task), the explorer MUST report `truncated: true` with
    //    `truncation_reason: Some("retry_clock_limit")` rather than silently
    //    claiming complete exploration.
    let clock_limit_pr = r#"
shape Catalog
  title: string

source load_catalog(): Catalog  needs client

routes nav
  home "/"

event client opened()

component App
  state active = false
  state ticks = 0 persist
  resource catalog = load_catalog() retry=backoff(1, base=15s, max=30s)

  task fast_tick when active needs ui
    every(10ms, bump)

  on opened
    open

  action open
    active = true
    nav = push(nav, path("home"))

  action bump
    ticks = ticks + 1

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(title=catalog.title, loading=pending(catalog))

component Home
  props
    title: option<string>
    loading: boolean
  view
    column
      if loading
        text "Loading..." id="spinner"
      else
        text (title ?? "Empty") id="title"
"#;
    let clock_limit_test = r#"
test "catalog loads"
  event opened
  load_catalog answers title="Loaded"
  expect text "title" == "Loaded"
"#;
    let files_limit = [("main.pr", clock_limit_pr), ("main.test.pr", clock_limit_test)];
    let built_limit = compile_and_assert_passing(&files_limit);
    let report_limit = explore_folder(
        &built_limit,
        &files_limit,
        ROOT,
        None,
        ExploreOptions::default(),
    );
    assert!(
        report_limit.stories.iter().any(|s| s.truncated),
        "exceeding catch-up wake limit while walking retry backoff must mark story truncated: {:#?}",
        report_limit.stories
    );
    assert!(
        report_limit
            .stories
            .iter()
            .any(|s| s.truncation_reason.as_deref() == Some("retry_clock_limit")),
        "expected truncation_reason `retry_clock_limit`: {:#?}",
        report_limit.stories
    );
}






