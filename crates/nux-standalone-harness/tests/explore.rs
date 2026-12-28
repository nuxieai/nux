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

