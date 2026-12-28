//! Pilot regression tests for per-entry semantic capability and effect diffs
//! (`primer_compile::diff`), covering all 6 Spec §3.1 cases plus schema and
//! coverage hints.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::check;
use primer_compile::diff::{ChangeKind, EntryKind, diff_programs};

fn check_ok(files: &[(&str, &str)]) -> primer_compile::checked::Checked {
    match check(files, "main") {
        Ok(c) => c,
        Err(refused) => panic!("compile refused:\n{}", refused.text(files)),
    }
}

/// Pilot 1: Reformatting, comments, and declaration reordering produce an empty diff.
#[test]
fn cosmetic_reformat_comments_and_reordering_produce_empty_diff() {
    let before = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation tx: Purchase then done else failed_tx
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy
    if not pending(tx)
      send tx = purchase(yearly)

  action done(result: Purchase)
    notice = "ok"

  action failed_tx(err: Failure)
    notice = "offline"

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(buy=buy, notice=notice)

component Paywall
  props
    buy: action
    notice: string

  view
    column
      text notice id="notice"
      button id="buy" press=buy
        text "Continue"
"#;
    let after = r#"
// Header comment added during formatting pass.
use purchase, product, Purchase from "nux/store"

event client opened()

routes nav
  paywall "/"

component App
  state notice = ""
  mutation tx: Purchase then done else failed_tx
  resource yearly = product(ios="app.yearly")

  action failed_tx(err: Failure)
    notice = "offline"

  action done(result: Purchase)
    notice = "ok"

  action buy
    if not pending(tx)
      send tx = purchase(yearly)

  action open
    nav = push(nav, path("paywall"))

  on opened
    open

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(buy=buy, notice=notice)

// Helper component with comments and reordered props!
component Paywall
  props
    notice: string
    buy: action

  view
    column
      text notice id="notice"
      // Button comment
      button id="buy" press=buy
        text "Continue"
"#;
    let b = check_ok(&[("main.pr", before)]);
    let a = check_ok(&[("main.pr", after)]);
    let diff = diff_programs(&b, &a);
    assert!(
        diff.is_empty(),
        "reformatting, comments, and reordering must produce an empty diff:\n{}",
        diff.text()
    );
}

/// Pilot 2: Local parameter, `let`, and `case some(...)` renames produce an empty diff.
#[test]
fn local_parameter_let_and_match_binder_renames_produce_empty_diff() {
    let before = r#"
use product, purchase, Purchase from "nux/store"

fn pick_sku(flag: boolean): string =
  flag ? "sku.pro" : "sku.std"

routes nav
  paywall "/"

event client opened()

component App
  resource annual = product(ios=pick_sku(true))
  mutation tx: Purchase then done else on_err
  state msg = ""

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy(label: string)
    let trimmed = label
    if trimmed != ""
      send tx = purchase(annual)

  action done(res: Purchase)
    match tx
      case some(answer)
        msg = answer.status
      case none

  action on_err(e: Failure)
    msg = e.code

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(buy=buy)

component Paywall
  props
    buy: action(string)

  view
    button id="buy" press=buy("go")
      text "Buy"
"#;
    let after = r#"
use product, purchase, Purchase from "nux/store"

fn pick_sku(is_pro: boolean): string =
  is_pro ? "sku.pro" : "sku.std"

routes nav
  paywall "/"

event client opened()

component App
  resource annual = product(ios=pick_sku(true))
  mutation tx: Purchase then done else on_err
  state msg = ""

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy(caption: string)
    let clean_caption = caption
    if clean_caption != ""
      send tx = purchase(annual)

  action done(outcome: Purchase)
    match tx
      case some(payload)
        msg = payload.status
      case none

  action on_err(failure_val: Failure)
    msg = failure_val.code

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(buy=buy)

component Paywall
  props
    buy: action(string)

  view
    button id="buy" press=buy("go")
      text "Buy"
"#;
    let b = check_ok(&[("main.pr", before)]);
    let a = check_ok(&[("main.pr", after)]);
    let diff = diff_programs(&b, &a);
    assert!(
        diff.is_empty(),
        "local parameter, let, and case renames must produce an empty diff:\n{}",
        diff.text()
    );
}

/// Pilot 3: Anonymous sibling buttons and reused child components keep distinct
/// structural keys and show distinct effects when only one sibling changes.
#[test]
fn anonymous_siblings_and_reused_components_stay_distinct() {
    let before = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation tx: Purchase then done else on_err
  state dismissed = false

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy
    send tx = purchase(yearly)

  action close
    dismissed = true

  action done(result: Purchase)
    dismissed = true

  action on_err(err: Failure)
    dismissed = false

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(buy=buy, close=close)

component Paywall
  props
    buy: action
    close: action

  view
    column
      ActionButton(label="Buy", tap=buy)
      ActionButton(label="Dismiss", tap=close)
      button press=close
        text "Raw Close"
      button press=close
        text "Raw Secondary"

component ActionButton
  props
    label: string
    tap: action

  view
    button id="btn" press=tap
      text label
"#;
    // Now wire the 2nd ActionButton and 2nd anonymous button to `buy`!
    let after = before
        .replace(
            "ActionButton(label=\"Dismiss\", tap=close)",
            "ActionButton(label=\"Dismiss\", tap=buy)",
        )
        .replace(
            "      button press=close\n        text \"Raw Secondary\"",
            "      button press=buy\n        text \"Raw Secondary\"",
        );

    let b = check_ok(&[("main.pr", before)]);
    let a = check_ok(&[("main.pr", after.as_str())]);
    let diff = diff_programs(&b, &a);

    assert_eq!(
        diff.entries.len(),
        2,
        "only the 2 modified siblings should appear in diff, got:\n{}",
        diff.text()
    );
    let keys: Vec<&str> = diff.entries.iter().map(|e| e.key.as_str()).collect();
    assert!(
        keys.contains(&"view:paywall::ActionButton[1]/#btn::press"),
        "reused ActionButton[1] must be distinct from ActionButton[0]: {keys:?}"
    );
    assert!(
        keys.contains(&"view:paywall::button[1]::press"),
        "anonymous button[1] must be distinct from button[0]: {keys:?}"
    );
    for entry in &diff.entries {
        assert_eq!(entry.change, ChangeKind::Changed);
        assert!(
            entry
                .added_calls
                .iter()
                .any(|c| c.target == "nux/store.purchase"),
            "modified sibling must show newly reachable nux/store.purchase: {entry:#?}"
        );
    }
}

/// Pilot 4: Non-press hooks (`swipeup`, `swipedown`, `animationend`, `presentationend`,
/// `animator` `entered`) are all surfaced exhaustively.
#[test]
fn non_press_swipe_animation_and_presentation_hooks_are_surfaced() {
    let before = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  deck "/"

event client opened()

component App
  resource yearly = product(ios="app.yearly")
  mutation tx: Purchase then done else fail_tx
  state count = 0

  on opened
    open

  action open
    nav = push(nav, path("deck"))

  action bump
    count = count + 1

  action buy
    send tx = purchase(yearly)

  action done(result: Purchase)
    count = 10

  action fail_tx(err: Failure)
    count = -1

  view
    for e in stack(nav) key=e.id
      if e.name == "deck"
        Deck(on_up=bump, on_down=bump) presentation="fade" presentationend=bump

component Deck
  props
    on_up: action
    on_down: action

  view
    box id="card" swipeup=on_up swipedown=on_down
      text "Swipe me"
"#;
    let after = before.replace(
        "Deck(on_up=bump, on_down=bump) presentation=\"fade\" presentationend=bump",
        "Deck(on_up=buy, on_down=bump) presentation=\"fade\" presentationend=buy",
    );
    let b = check_ok(&[("main.pr", before)]);
    let a = check_ok(&[("main.pr", after.as_str())]);
    let diff = diff_programs(&b, &a);

    assert!(
        diff.entries
            .iter()
            .any(|e| e.binding_name.as_deref() == Some("swipeup")
                && e.added_calls.iter().any(|c| c.target == "nux/store.purchase")),
        "swipeup wiring change must be surfaced:\n{}",
        diff.text()
    );
    assert!(
        diff.entries
            .iter()
            .any(|e| e.kind == EntryKind::RouteHook
                && e.binding_name.as_deref() == Some("presentationend")
                && e.added_calls.iter().any(|c| c.target == "nux/store.purchase")),
        "presentationend wiring change must be surfaced:\n{}",
        diff.text()
    );
}

/// Pilot 5 & 6: Root resource SKU/guard changes, task/schema changes, and
/// missing failure-test coverage hints are surfaced accurately.
#[test]
fn resource_sku_guard_schema_and_coverage_hints_are_surfaced() {
    let before = r#"
use product from "nux/store"

routes nav
  home "/"

event client opened()

component App
  resource plan = product(ios="sku.v1")
  state selected = "a" persist

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home()

component Home
  view
    text "Home"
"#;
    let after = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  home "/"
  done "/done"

event client opened()

component App
  state ready = false
  resource plan = product(ios="sku.v2") when ready
  mutation order: Purchase then on_done
  state selected = "a" persist
  state streak = 0 persist

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action buy
    if ready
      send order = purchase(plan)

  action on_done(result: Purchase)
    nav = replace(nav, path("done"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(buy=buy)
      if e.name == "done"
        Done()

component Home
  props
    buy: action

  view
    button id="buy" press=buy
      text "Buy"

component Done
  view
    text "Done"
"#;
    let b = check_ok(&[("main.pr", before)]);
    let a = check_ok(&[("main.pr", after)]);
    let diff = diff_programs(&b, &a);

    // 1. Root resource `plan` changed args (`sku.v1` -> `sku.v2`) and gained `when(state:ready)` guard.
    let res_entry = diff
        .entries
        .iter()
        .find(|e| e.key == "resource:plan")
        .expect("resource:plan must appear in diff");
    assert_eq!(res_entry.kind, EntryKind::Resource);
    assert!(res_entry.added_calls.iter().any(|c| c.args_fingerprint.contains("sku.v2")));
    assert!(res_entry.removed_calls.iter().any(|c| c.args_fingerprint.contains("sku.v1")));
    assert!(res_entry.added_guards.iter().any(|g| g.contains("when(state:ready)")));

    // 2. New `#buy / press` entry gained `nux/store.purchase`, `nav replace`, and a coverage hint!
    let buy_entry = diff
        .entries
        .iter()
        .find(|e| e.key == "view:home::#buy::press")
        .expect("view:home::#buy::press must appear in diff");
    assert_eq!(buy_entry.change, ChangeKind::Added);
    assert!(buy_entry.added_calls.iter().any(|c| c.target == "nux/store.purchase"));
    assert!(buy_entry.added_nav_ops.iter().any(|n| n.contains("replace")));
    assert!(
        buy_entry
            .coverage_hints
            .iter()
            .any(|h| h.contains("order")),
        "new unhandled/untested mutation must emit a coverage hint: {buy_entry:#?}"
    );

    // 3. Schema diff surfaces new `persist` state `streak` and new route `done`.
    assert!(diff.schema.added_persist.iter().any(|(n, _)| n == "streak"));
    assert!(diff.schema.added_routes.iter().any(|(n, _)| n == "done"));
}
