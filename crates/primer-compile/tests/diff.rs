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

/// Regression: swapping `then` and `else` of an `if` branch, changing `disabled=`,
/// changing a `derive` SKU, changing mutation mode, and changing persisted shape fields
/// must all surface cleanly; reordering named fn args and shape fields must stay empty.
#[test]
fn branch_polarity_disabled_derive_named_args_mode_and_persisted_shape_schema() {
    let base = r#"
use product, purchase, Purchase from "nux/store"

shape Pref
  first: string
  last: string

fn pick_sku(flag: boolean, other: boolean): string =
  flag ? "sku.pro" : "sku.std"

routes nav
  paywall "/"

event client opened()

component App
  derive target_sku = pick_sku(flag=true, other=false)
  resource plan = product(ios=target_sku)
  mutation tx: Purchase then on_done else on_err
  state pref: Pref = Pref(first="a", last="b") persist
  state notice = ""

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action buy
    if not pending(tx)
      send tx = purchase(plan)
    else
      notice = "busy"

  action on_done(result: Purchase)
    notice = "ok"

  action on_err(err: Failure)
    notice = "err"

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(buy=buy, blocked=(notice != ""))

component Paywall
  props
    buy: action
    blocked: boolean

  view
    button id="buy" disabled=blocked press=buy
      text "Buy"
"#;

    // 1. Named argument reorder + shape field declaration reorder -> empty diff!
    let reordered = base
        .replace(
            "shape Pref\n  first: string\n  last: string",
            "shape Pref\n  last: string\n  first: string",
        )
        .replace(
            "pick_sku(flag=true, other=false)",
            "pick_sku(other=false, flag=true)",
        );
    let b = check_ok(&[("main.pr", base)]);
    let r = check_ok(&[("main.pr", reordered.as_str())]);
    assert!(
        diff_programs(&b, &r).is_empty(),
        "reordering named args and shape fields must produce empty diff:\n{}",
        diff_programs(&b, &r).text()
    );

    // 2. Swapping `then` and `else` of `if not pending(tx)` must NOT be empty!
    let swapped_branch = base.replace(
        "    if not pending(tx)\n      send tx = purchase(plan)\n    else\n      notice = \"busy\"",
        "    if not pending(tx)\n      notice = \"busy\"\n    else\n      send tx = purchase(plan)",
    );
    let sb = check_ok(&[("main.pr", swapped_branch.as_str())]);
    let d_branch = diff_programs(&b, &sb);
    assert!(
        !d_branch.is_empty(),
        "swapping if/else branch polarity must surface in diff"
    );

    // 3. Changing `disabled=` predicate must surface in control guards!
    let flipped_disabled = base.replace("blocked=(notice != \"\")", "blocked=(notice == \"\")");
    let fd = check_ok(&[("main.pr", flipped_disabled.as_str())]);
    assert!(
        !diff_programs(&b, &fd).is_empty(),
        "changing disabled= expression must surface in diff"
    );

    // 4. Changing `derive target_sku` must surface on `resource:plan`!
    let changed_derive = base.replace("\"sku.pro\"", "\"sku.pro.v2\"");
    let cd = check_ok(&[("main.pr", changed_derive.as_str())]);
    let d_derive = diff_programs(&b, &cd);
    assert!(
        d_derive.entries.iter().any(|e| e.key == "resource:plan"),
        "derive edit must surface on resource:plan:\n{}",
        d_derive.text()
    );

    // 5. Changing mutation mode (`latest` -> `queue`) must surface in JSON and text!
    let queued = base.replace(
        "mutation tx: Purchase then on_done else on_err",
        "mutation tx: Purchase queue then on_done else on_err",
    );
    let q = check_ok(&[("main.pr", queued.as_str())]);
    let d_queue = diff_programs(&b, &q);
    assert!(
        d_queue.text().contains("mode=queue"),
        "mutation mode delta must appear in text output:\n{}",
        d_queue.text()
    );

    // 6. Changing persisted shape field type (`last: string` -> `last: number`) must surface in schema!
    let schema_changed = base
        .replace("  last: string", "  last: number")
        .replace("Pref(first=\"a\", last=\"b\")", "Pref(first=\"a\", last=1)");
    let sc = check_ok(&[("main.pr", schema_changed.as_str())]);
    let d_schema = diff_programs(&b, &sc);
    assert!(
        d_schema.schema.changed_persist.iter().any(|(n, _, _)| n == "pref"),
        "persisted shape field type change must appear in schema diff:\n{}",
        d_schema.text()
    );
}

/// Regression: route `swipe="close"` -> `swipe="buy"` surfaces a route swipe hook delta,
/// and moving a nested route to top-level surfaces in schema.routes.
#[test]
fn route_swipe_hook_and_parent_relationship_changes_surface() {
    let before = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  home "/"
    sheet "/sheet"

event client opened()

component App
  resource plan = product(ios="sku.pro")
  mutation tx: Purchase then done else on_err
  state closed = false

  on opened
    start

  action start
    nav = open(nav, path("sheet"))

  action close
    closed = true
    nav = back(nav)

  action buy
    send tx = purchase(plan)

  action done(result: Purchase)
    closed = true

  action on_err(err: Failure)
    closed = false

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home()
      if e.name == "sheet"
        Sheet(close=close, buy=buy) presentation="sheet" swipe="close"

component Home
  view
    text "Home"

component Sheet
  props
    close: action
    buy: action

  view
    column
      button id="close" press=close
        text "Close"
      button id="buy" press=buy
        text "Buy"
"#;
    let after_swipe = before.replace("swipe=\"close\"", "swipe=\"buy\"");
    let b = check_ok(&[("main.pr", before)]);
    let s = check_ok(&[("main.pr", after_swipe.as_str())]);
    let d_swipe = diff_programs(&b, &s);
    assert!(
        d_swipe.entries.iter().any(|e| {
            e.key == "route:sheet::swipe"
                && e.added_calls.iter().any(|c| c.target == "nux/store.purchase")
        }),
        "changing sheet swipe target from close to buy must surface nux/store.purchase:\n{}",
        d_swipe.text()
    );

    let after_unnested = before
        .replace(
            "  home \"/\"\n    sheet \"/sheet\"",
            "  home \"/\"\n  sheet \"/sheet\"",
        )
        .replace(
            "nav = open(nav, path(\"sheet\"))",
            "nav = push(nav, path(\"sheet\"))",
        );
    let u = check_ok(&[("main.pr", after_unnested.as_str())]);
    let d_parent = diff_programs(&b, &u);
    assert!(
        d_parent.schema.changed_routes.iter().any(|(n, _, _)| n == "sheet"),
        "unnesting route must appear in schema.changed_routes:\n{}",
        d_parent.text()
    );
}

/// Regression: transitive server `send` steps, recording `take` exclusion from failure
/// coverage hints, resource argument capability attribution, deep (>64) expression
/// structural hashing, and `export operation` multi-branch returns.
#[test]
fn server_steps_take_exclusion_resource_args_deep_expr_and_export_op_branches() {
    // 1. Transitive server steps behind `send book_call ... needs server`.
    let crm = r#"
export shape Contact
  id: string

export send create_contact(email: string, source: string): Contact  needs server
export send post_message(channel: string, text: string)  needs server
"#;
    let main_before = r##"
use create_contact, post_message, Contact from "crm"

routes nav
  demo "/"

event client opened()

send book_call(email: string): Contact  needs server
  let contact = create_contact(email=email, source="coach_offer")
  post_message(channel="#sales", text=contact.id)
  contact

component Offer
  mutation booked: Contact

  on opened
    begin

  action begin
    nav = push(nav, path("demo"))

  action book
    send booked = book_call(email="ana@example.com")

  view
    for e in stack(nav) key=e.id
      if e.name == "demo"
        Demo(book=book)

component Demo
  props
    book: action

  view
    button id="book" press=book
      text "Book"
"##;
    let main_after = main_before.replace("channel=\"#sales\"", "channel=\"#vip-sales\"");
    let b = check_ok(&[("main.pr", main_before), ("crm.pr", crm)]);
    let a = check_ok(&[("main.pr", main_after.as_str()), ("crm.pr", crm)]);
    let d_server = diff_programs(&b, &a);
    let book_entry = d_server
        .entries
        .iter()
        .find(|e| e.key == "view:demo::#book::press")
        .expect("server step body edit must surface transitively on #book::press");
    assert!(
        book_entry
            .added_calls
            .iter()
            .any(|c| c.target.ends_with("post_message") && c.args_fingerprint.contains("#vip-sales")),
        "transitive server step call must include updated args: {book_entry:#?}"
    );

    // 2. Recording `take` with `fails` must NOT satisfy failure-test coverage.
    let take_before = r#"
use product from "nux/store"

routes nav
  home "/"

event client opened()

component App
  resource plan = product(ios="sku.v1")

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
    let take_after = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  home "/"

event client opened()

component App
  resource plan = product(ios="sku.v1")
  mutation tx: Purchase then done

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action buy
    send tx = purchase(plan)

  action done(r: Purchase)
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(buy=buy)

component Home
  props
    buy: action

  view
    button id="buy" press=buy
      text "Buy"

take marketing_recording
  event opened
  tap "buy"
  purchase fails "offline"
"#;
    let tb = check_ok(&[("main.pr", take_before)]);
    let ta = check_ok(&[("main.pr", take_after)]);
    let d_take = diff_programs(&tb, &ta);
    let buy = d_take
        .entries
        .iter()
        .find(|e| e.key == "view:home::#buy::press")
        .expect("buy entry must exist");
    assert!(
        buy.coverage_hints.iter().any(|h| h.contains("tx")),
        "recording `take` must NOT count as a real failure test: {buy:#?}"
    );

    // 3. Deep (>64 nested) expressions in action guard + `export operation` multi-branch returns.
    let mut deep_a = "1".to_owned();
    let mut deep_b = "2".to_owned();
    for _ in 0..72 {
        deep_a = format!("{deep_a} + 0");
        deep_b = format!("{deep_b} + 0");
    }
    let op_before = format!(
        r#"
shape Out
  value: number

export operation compute(flag: boolean): Out
  if flag
    Out(value=1)
  else
    Out(value=0)

event client ping()

component App
  state hit = 0

  on ping
    check_hit

  action check_hit
    if ({deep_a}) > 0
      hit = 1
"#
    );
    let op_after_deep = op_before.replace(&deep_a, &deep_b);
    let op_after_branch = format!(
        r#"
shape Out
  value: number

export operation compute(flag: boolean): Out
  if flag
    Out(value=0)
  else
    Out(value=1)

event client ping()

component App
  state hit = 0

  on ping
    check_hit

  action check_hit
    if ({deep_a}) > 0
      hit = 1
"#
    );
    let ob = check_ok(&[("main.pr", op_before.as_str())]);
    let od = check_ok(&[("main.pr", op_after_deep.as_str())]);
    let obr = check_ok(&[("main.pr", op_after_branch.as_str())]);
    assert!(
        !diff_programs(&ob, &od).is_empty(),
        "deep (>64) expression change must not collide under structural hash"
    );
    assert!(
        !diff_programs(&ob, &obr).is_empty(),
        "swapping export operation if/else returns must surface in diff"
    );

    // 4. Deep (>64) binary operator swap (`1 + 0` vs `1 - 0` at the leaf) must not collide.
    let op_after_op = op_before.replacen("1 + 0", "1 - 0", 1);
    let oo = check_ok(&[("main.pr", op_after_op.as_str())]);
    assert!(
        !diff_programs(&ob, &oo).is_empty(),
        "deep (>64) leaf binary operator change (+ -> -) must surface under hash_expr"
    );
}

/// Regression for Round 2 review findings:
/// 1. Route swipe resolution stays within page's own controls (ignoring child component IDs).
/// 2. Swapping mutation `then` vs `else` bodies (same names) surfaces distinct polarity.
/// 3. Nested server step answer changes propagate into awaited locals and unconditional answers.
/// 4. Ternary navigation expression polarity swaps surface in diff.
/// 5. Bound press arguments propagate resource capabilities to the control entry.
/// 6. 14-derive doubling DAG stays compact and fast while detecting leaf edits.
#[test]
fn round2_swipe_namespace_mutation_polarity_server_answer_nav_ternary_press_needs_and_derive_dag() {
    // 1. Route swipe namespace: child has `id="close"` wired to `buy`, page has `id="close"` wired to `close`.
    let swipe_before = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  home "/"
    sheet "/sheet"

event client opened()

component App
  resource plan = product(ios="sku.pro")
  mutation tx: Purchase then done else on_err
  state closed = false

  on opened
    start

  action start
    nav = open(nav, path("sheet"))

  action close
    closed = true
    nav = back(nav)

  action buy
    send tx = purchase(plan)

  action done(result: Purchase)
    closed = true

  action on_err(err: Failure)
    closed = false

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home()
      if e.name == "sheet"
        Sheet(close=close, buy=buy) presentation="sheet" swipe="close"

component Home
  view
    text "Home"

component ChildClose
  props
    act: action

  view
    button id="close" press=act
      text "Child"

component Sheet
  props
    close: action
    buy: action

  view
    column
      ChildClose(act=buy)
      button id="close" press=close
        text "Close"
      button id="buy" press=buy
        text "Buy"
"#;
    let swipe_after = swipe_before.replace("swipe=\"close\"", "swipe=\"buy\"");
    let sb = check_ok(&[("main.pr", swipe_before)]);
    let sa = check_ok(&[("main.pr", swipe_after.as_str())]);
    let d_swipe = diff_programs(&sb, &sa);
    assert!(
        d_swipe.entries.iter().any(|e| {
            e.key == "route:sheet::swipe"
                && e.added_calls.iter().any(|c| c.target == "nux/store.purchase")
        }),
        "route swipe must resolve page's #close (not ChildClose's #close):\n{}",
        d_swipe.text()
    );

    // 2. Swapping mutation `then` vs `else` bodies (same names) between `nav = back(nav)` and `exit`.
    let mut_before = r#"
use product, purchase, Purchase from "nux/store"

routes nav
  paywall "/"

event client opened()

component App
  resource plan = product(ios="sku.pro")
  mutation tx: Purchase then on_done else on_err

  on opened
    start

  action start
    nav = push(nav, path("paywall"))

  action buy
    send tx = purchase(plan)

  action on_done(result: Purchase)
    nav = back(nav)

  action on_err(err: Failure)
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(buy=buy)

component Paywall
  props
    buy: action

  view
    button id="buy" press=buy
      text "Buy"
"#;
    let mut_after = mut_before
        .replace("  action on_done(result: Purchase)\n    nav = back(nav)\n\n  action on_err(err: Failure)\n    exit",
                 "  action on_done(result: Purchase)\n    exit\n\n  action on_err(err: Failure)\n    nav = back(nav)");
    let mb = check_ok(&[("main.pr", mut_before)]);
    let ma = check_ok(&[("main.pr", mut_after.as_str())]);
    assert!(
        !diff_programs(&mb, &ma).is_empty(),
        "swapping mutation then/else bodies must produce non-empty diff"
    );

    // 3. Nested server send answer change propagates through awaited local into downstream send.
    let crm = r#"
export shape Contact
  id: string

export send post_message(channel: string, text: string)  needs server
"#;
    let srv_before = r##"
use post_message, Contact from "crm"

routes nav
  demo "/"

event client opened()

send make_contact(email: string): Contact  needs server
  Contact(id=email)

send book_call(email: string): Contact  needs server
  let contact = make_contact(email=email)
  post_message(channel="#sales", text=contact.id)
  contact

component Offer
  mutation booked: Contact

  on opened
    begin

  action begin
    nav = push(nav, path("demo"))

  action book
    send booked = book_call(email="ana@example.com")

  view
    for e in stack(nav) key=e.id
      if e.name == "demo"
        Demo(book=book)

component Demo
  props
    book: action

  view
    button id="book" press=book
      text "Book"
"##;
    let srv_after = srv_before.replace("Contact(id=email)", "Contact(id=\"constant\")");
    let svb = check_ok(&[("main.pr", srv_before), ("crm.pr", crm)]);
    let sva = check_ok(&[("main.pr", srv_after.as_str()), ("crm.pr", crm)]);
    let d_srv = diff_programs(&svb, &sva);
    assert!(
        d_srv.entries.iter().any(|e| {
            e.key == "view:demo::#book::press"
                && e.added_calls
                    .iter()
                    .any(|c| c.target.ends_with("post_message") && c.args_fingerprint.contains("constant"))
        }),
        "nested server step answer change must propagate into downstream post_message args:\n{}",
        d_srv.text()
    );

    // 4. Conditional ternary nav expression polarity swap.
    let nav_before = r#"
routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  state closed = false

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action go_next
    nav = closed ? back(nav) : push(nav, path("detail"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Page(act=go_next)
      if e.name == "detail"
        Page(act=go_next)

component Page
  props
    act: action

  view
    button id="go" press=act
      text "Go"
"#;
    let nav_after = nav_before.replace(
        "nav = closed ? back(nav) : push(nav, path(\"detail\"))",
        "nav = closed ? push(nav, path(\"detail\")) : back(nav)",
    );
    let nb = check_ok(&[("main.pr", nav_before)]);
    let na = check_ok(&[("main.pr", nav_after.as_str())]);
    assert!(
        !diff_programs(&nb, &na).is_empty(),
        "swapping ternary nav branches must produce non-empty diff"
    );

    // 5. Bound press arguments attribute resource capabilities to the control entry.
    let res_lib_a = r#"
export resource notice: string  needs alpha.read
"#;
    let res_lib_b = r#"
export resource notice: string  needs beta.read
"#;
    let press_main = r#"
use notice from "ext"

routes nav
  home "/"

event client opened()

component App
  state last = ""

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action save(msg: string)
    last = msg

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(save=save, msg=notice)

component Home
  props
    save: action(string)
    msg: string

  view
    button id="save" press=save(msg)
      text "Save"
"#;
    let pb = check_ok(&[("main.pr", press_main), ("ext.pr", res_lib_a)]);
    let pa = check_ok(&[("main.pr", press_main), ("ext.pr", res_lib_b)]);
    let d_press = diff_programs(&pb, &pa);
    let save_entry = d_press
        .entries
        .iter()
        .find(|e| e.key == "view:home::#save::press")
        .expect("resource capability change on bound press arg must attribute to #save::press");
    assert!(save_entry.added_needs.iter().any(|n| n == "beta.read"));
    assert!(save_entry.removed_needs.iter().any(|n| n == "alpha.read"));

    // 6. 14-derive doubling DAG stays compact and fast while still detecting leaf edits.
    let mut dag_lines = String::from("  derive d0 = 1\n");
    for i in 1..=14 {
        let prev = i - 1;
        dag_lines.push_str(&format!("  derive d{i} = d{prev} + d{prev}\n"));
    }
    let dag_before = format!(
        r#"
use product from "nux/store"

routes nav
  home "/"

event client opened()

component App
{dag_lines}  resource plan = product(ios="sku.v1") when d14 > 0

  on opened
    start

  action start
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home()

component Home
  view
    text "Home"
"#
    );
    let dag_after = dag_before.replace("  derive d0 = 1\n", "  derive d0 = 2\n");
    let db = check_ok(&[("main.pr", dag_before.as_str())]);
    let da = check_ok(&[("main.pr", dag_after.as_str())]);
    let d_dag = diff_programs(&db, &da);
    assert!(
        d_dag.entries.iter().any(|e| e.key == "resource:plan"),
        "leaf edit in 14-derive doubling DAG must surface on resource:plan"
    );
    assert!(
        d_dag.text().len() < 4096,
        "14-derive doubling DAG diff output must stay compact (got {} bytes)",
        d_dag.text().len()
    );
}

/// Regression for Round 3 review findings:
/// 1. Nested doubling `fn twice(x) = x + x` stays compact & fast.
/// 2. Server step answers are keyed by invocation arguments (distinct calls stay distinct).
/// 3. View `match msg { case some(label) ... press=save(label) }` attributes resource needs.
/// 4. Deep `depth(back(nav))` vs `depth(nav)` is distinguished under `hash_expr`.
/// 5. Named argument reordering with mixed depths on a cached derive stays cosmetically invariant.
#[test]
fn round3_bounded_fn_keyed_server_answer_matched_needs_deep_router_and_order_independent_derive_cache() {
    // 1. Nested 24x `twice(x) = x + x` in a non-nav ternary stays fast and compact.
    let mut nested = "1".to_owned();
    for _ in 0..24 {
        nested = format!("twice({nested})");
    }
    let fn_before = format!(
        r#"
fn twice(x: number): number = x + x

event client ping()

component App
  state count = 0

  on ping
    bump

  action bump
    count = ({nested}) > 0 ? 1 : 2
"#
    );
    let fn_after = fn_before.replace("1 : 2", "2 : 1");
    let fb = check_ok(&[("main.pr", fn_before.as_str())]);
    let fa = check_ok(&[("main.pr", fn_after.as_str())]);
    let d_fn = diff_programs(&fb, &fa);
    assert!(d_fn.text().len() < 4096);

    // 2. Server step answer keyed by invocation args across swapped calls.
    let srv_before = r#"
shape Contact
  id: string

send make_contact(email: string, other: string): Contact  needs server
  Contact(id=email)

event client ping()

component App
  mutation m1: Contact
  mutation m2: Contact

  on ping
    run

  action run
    send m1 = make_contact(email="a", other="b")
    send m2 = make_contact(email="b", other="a")
"#;
    let srv_after = srv_before.replace("Contact(id=email)", "Contact(id=other)");
    let svb = check_ok(&[("main.pr", srv_before)]);
    let sva = check_ok(&[("main.pr", srv_after.as_str())]);
    assert!(
        !diff_programs(&svb, &sva).is_empty(),
        "server answer keyed by invocation args must detect Contact(id=email) -> Contact(id=other)"
    );

    // 3. `match msg { case some(label) button press=save(label) }` attributes resource needs.
    let ext_a = "export resource notice: string  needs alpha.read\n";
    let ext_b = "export resource notice: string  needs beta.read\n";
    let matched_main = r#"
use notice from "ext"

routes nav
  home "/"

event client opened()

component App
  state last = ""

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action save(msg: string)
    last = msg

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(save=save, msg=some(notice))

component Home
  props
    save: action(string)
    msg: option<string>

  view
    match msg
      case some(label)
        button id="save" press=save(label)
          text "Save"
      case none
        text "Empty"
"#;
    let mb = check_ok(&[("main.pr", matched_main), ("ext.pr", ext_a)]);
    let ma = check_ok(&[("main.pr", matched_main), ("ext.pr", ext_b)]);
    let d_matched = diff_programs(&mb, &ma);
    let save_entry = d_matched
        .entries
        .iter()
        .find(|e| e.key == "view:home::#save::press")
        .expect("matched press arg must attribute resource capability change to #save::press");
    assert!(save_entry.added_needs.iter().any(|n| n == "beta.read"));

    // 4. Deep `depth(back(nav))` vs `depth(nav)` beneath 70 additions.
    let mut deep_nav = "depth(nav)".to_owned();
    for _ in 0..70 {
        deep_nav = format!("{deep_nav} + 0");
    }
    let router_before = format!(
        r#"
routes nav
  home "/"

event client ping()

component App
  state hit = 0

  on ping
    check_nav

  action check_nav
    if ({deep_nav}) > 0
      hit = 1

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home()

component Home
  view
    text "Home"
"#
    );
    let router_after = router_before.replacen("depth(nav)", "depth(back(nav))", 1);
    let rb = check_ok(&[("main.pr", router_before.as_str())]);
    let ra = check_ok(&[("main.pr", router_after.as_str())]);
    assert!(
        !diff_programs(&rb, &ra).is_empty(),
        "deep router operand change depth(nav) -> depth(back(nav)) must surface"
    );

    // 5. Named argument reordering with mixed depths on a cached derive stays cosmetically empty.
    let mut deep_y = "d0".to_owned();
    for _ in 0..61 {
        deep_y = format!("{deep_y} + 0");
    }
    let cache_a = format!(
        r#"
fn total(x: number, y: number): number = x + y

event client ping()

component App
  derive d0 = 1 + 2
  state hit = 0

  on ping
    check_it

  action check_it
    if total(x=d0, y={deep_y}) > 0
      hit = 1
"#
    );
    let cache_b = cache_a.replace(
        &format!("total(x=d0, y={deep_y})"),
        &format!("total(y={deep_y}, x=d0)"),
    );
    let cb = check_ok(&[("main.pr", cache_a.as_str())]);
    let ca = check_ok(&[("main.pr", cache_b.as_str())]);
    assert!(
        diff_programs(&cb, &ca).is_empty(),
        "reordering named args at different depths must not alter cached derive fingerprint:\n{}",
        diff_programs(&cb, &ca).text()
    );

    // 6. Reordering server send parameter declarations stays cosmetically empty, and a
    // 300-deep derive chain does not overflow the default Rust worker stack.
    let srv_reordered = srv_before.replace(
        "send make_contact(email: string, other: string): Contact  needs server",
        "send make_contact(other: string, email: string): Contact  needs server",
    );
    let svr = check_ok(&[("main.pr", srv_reordered.as_str())]);
    assert!(
        diff_programs(&svb, &svr).is_empty(),
        "reordering server send parameters must stay cosmetically empty:\n{}",
        diff_programs(&svb, &svr).text()
    );

    let mut long_chain = String::from("  derive d0 = 1\n");
    for i in 1..=300 {
        let prev = i - 1;
        long_chain.push_str(&format!("  derive d{i} = d{prev} + 1\n"));
    }
    let long_src = format!(
        r#"
event client ping()

component App
{long_chain}  state hit = 0

  on ping
    check_long

  action check_long
    if d300 > 0
      hit = 1
"#
    );
    let lc = check_ok(&[("main.pr", long_src.as_str())]);
    assert!(diff_programs(&lc, &lc).is_empty());
}

#[test]
fn overlay_dismiss_and_control_blur_surface_in_semantic_diff() {
    let before = r#"
send log_event(tag: string)  needs client

routes nav
  home "/"

event client opened()

component App
  state open = false
  state note = ""

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action toggle
    open = not open

  action close
    open = false

  action set_note(v: string)
    note = v

  action on_blur
    note = note

  view
    for e in stack(nav) key=e.id
      Screen(open=open, note=note, toggle=toggle, close=close, set_note=set_note, on_blur=on_blur)

component Screen
  props
    open: boolean
    note: string
    toggle: action
    close: action
    set_note: action(string)
    on_blur: action

  view
    column
      input id="note" label="Note" value=note change=set_note blur=on_blur
      button id="info" anchor="--info" press=toggle
        text "Info"
      if open
        overlay id="tip" anchor="--info" dismiss=close
          text "Tip"
"#;
    let after = before
        .replace("  action close\n    open = false", "  action close\n    open = false\n    log_event(tag=\"dismissed\")")
        .replace("  action on_blur\n    note = note", "  action on_blur\n    log_event(tag=\"blurred\")");

    let b = check_ok(&[("main.pr", before)]);
    let a = check_ok(&[("main.pr", &after)]);
    let diff = diff_programs(&b, &a);

    assert!(
        diff.entries.iter().any(|e| {
            e.binding_name.as_deref() == Some("dismiss")
                && e.added_calls.iter().any(|c| c.target == "log_event")
        }),
        "overlay dismiss effect addition must surface in diff:\n{}",
        diff.text()
    );
    assert!(
        diff.entries.iter().any(|e| {
            e.binding_name.as_deref() == Some("blur")
                && e.added_calls.iter().any(|c| c.target == "log_event")
        }),
        "control blur effect addition must surface in diff:\n{}",
        diff.text()
    );
}

#[test]
fn wave_a1_open_match_and_shape_spread_semantic_diff() {
    // 1. Refactoring explicit field copying to cross-shape `..ov` spread gives an EMPTY semantic diff.
    let explicit_copy = r#"
shape Overview
  mrr: number
  churn: number
  extra: string

shape Summary
  mrr: number
  churn: number
  status: string
  tier: string = "standard"

send report(summary: Summary)  needs client

event client ping()

component App
  state ov = Overview(mrr=100, churn=2, extra="x")
  on ping
    update
  action update
    report(summary=Summary(mrr=ov.mrr, churn=ov.churn, status="ok", tier="standard"))
"#;
    let spread_copy = explicit_copy.replace(
        "report(summary=Summary(mrr=ov.mrr, churn=ov.churn, status=\"ok\", tier=\"standard\"))",
        "report(summary=Summary(..ov, status=\"ok\"))",
    );
    let b = check_ok(&[("main.pr", explicit_copy)]);
    let a = check_ok(&[("main.pr", &spread_copy)]);
    let diff = diff_programs(&b, &a);
    assert!(
        diff.is_empty(),
        "refactoring explicit field copy to `..ov` spread must produce an empty semantic diff:\n{}",
        diff.text()
    );

    // 2. Schema evolution adding a newly matching field `tier` to source `Overview`
    //    (replacing destination default `"standard"` with `ov.tier`) MUST surface in diff!
    let evolved = spread_copy
        .replace("  extra: string\n", "  extra: string\n  tier: string\n")
        .replace(
            "state ov = Overview(mrr=100, churn=2, extra=\"x\")",
            "state ov = Overview(mrr=100, churn=2, extra=\"x\", tier=\"pro\")",
        );
    let e = check_ok(&[("main.pr", &evolved)]);
    let evo_diff = diff_programs(&a, &e);
    assert!(
        !evo_diff.is_empty(),
        "schema evolution causing `..ov` to copy newly matching `tier` field must surface in semantic diff"
    );

    // 3. Open-value match normalizes OR-arm ordering and `-0.0` == `0.0`, while detecting arm changes.
    let match_a = r#"
event client ping()
component App
  state tier = "pro"
  state code = 0
  state out = ""
  on ping
    classify
  action classify
    match tier
      case "a", "b"
        out = match code { case 0 => "zero", case _ => "other" }
      case _
        out = "fallback"
"#;
    let match_b = match_a
        .replace("case \"a\", \"b\"", "case \"b\", \"a\"")
        .replace("case 0 => \"zero\"", "case -0.0 => \"zero\"");
    let match_c = match_a.replace("case \"a\", \"b\"", "case \"a\", \"c\"");
    let ma = check_ok(&[("main.pr", match_a)]);
    let mb = check_ok(&[("main.pr", &match_b)]);
    let mc = check_ok(&[("main.pr", &match_c)]);
    assert!(
        diff_programs(&ma, &mb).is_empty(),
        "reordering OR literals and `-0.0` vs `0` must be semantically equivalent:\n{}",
        diff_programs(&ma, &mb).text()
    );
    assert!(
        !diff_programs(&ma, &mc).is_empty(),
        "changing matched string literal must surface in semantic diff"
    );

    // 4. Nested collection lambda binder identity: swapping outer binder `x` for inner binder `y`
    //    MUST surface in diff, while alpha-renaming `(x, y)` -> `(a, b)` gives an EMPTY diff.
    let nested_xy = r#"
send report(found: boolean)  needs client
event client ping()
component App
  state xs = [1, 2]
  state ys = [2, 3]
  on ping
    check_overlap
  action check_overlap
    report(found=any(xs, x => any(ys, y => x == y)))
"#;
    let nested_yy = nested_xy.replace("x == y", "y == y");
    let nested_ab = nested_xy.replace("x => any(ys, y => x == y)", "a => any(ys, b => a == b)");
    let d_xy = check_ok(&[("main.pr", nested_xy)]);
    let d_yy = check_ok(&[("main.pr", &nested_yy)]);
    let d_ab = check_ok(&[("main.pr", &nested_ab)]);
    assert!(
        !diff_programs(&d_xy, &d_yy).is_empty(),
        "swapping outer vs inner collection lambda binder (`x == y` -> `y == y`) must surface in semantic diff"
    );
    assert!(
        diff_programs(&d_xy, &d_ab).is_empty(),
        "alpha-renaming nested collection lambda binders (`x, y` -> `a, b`) must produce an empty semantic diff:\n{}",
        diff_programs(&d_xy, &d_ab).text()
    );

    // 5. Outer lambda binder passed through a helper function containing another lambda:
    //    inlining the helper gives an EMPTY diff, while swapping `needle == y` to `y == y` SURFACES!
    let helper_xy = r#"
fn overlap(needle: number, items: number[]): boolean = any(items, y => needle == y)
send report(found: boolean)  needs client
event client ping()
component App
  state xs = [1, 2]
  state ys = [2, 3]
  on ping
    check_overlap
  action check_overlap
    report(found=any(xs, x => overlap(x, ys)))
"#;
    let helper_yy = helper_xy.replace("needle == y", "y == y");
    let h_xy = check_ok(&[("main.pr", helper_xy)]);
    let h_yy = check_ok(&[("main.pr", &helper_yy)]);
    assert!(
        diff_programs(&h_xy, &d_xy).is_empty(),
        "inlining helper function containing nested lambda must produce an empty semantic diff:\n{}",
        diff_programs(&h_xy, &d_xy).text()
    );
    assert!(
        !diff_programs(&h_xy, &h_yy).is_empty(),
        "swapping outer bound param `needle` for inner lambda binder `y` must surface in semantic diff"
    );

    // 6. Argument-local lambda passed into a helper containing another lambda (`gate(xs, any(ys, y => y == 1))`):
    //    MUST differ from `any(xs, x => any(ys, y => x == 1))`, and MUST match its exact inlining
    //    `any(xs, x => any(ys, y => y == 1))` (including when combined with outer lambda capture and deep nesting >64).
    let gate_helper = r#"
fn gate(items: number[], ok: boolean): boolean = any(items, x => ok)
send report(found: boolean)  needs client
event client ping()
component App
  state xs = [1, 2]
  state ys = [2, 3]
  on ping
    check_gate
  action check_gate
    report(found=gate(xs, any(ys, y => y == 1)))
"#;
    let gate_inlined_y = r#"
send report(found: boolean)  needs client
event client ping()
component App
  state xs = [1, 2]
  state ys = [2, 3]
  on ping
    check_gate
  action check_gate
    report(found=any(xs, x => any(ys, y => y == 1)))
"#;
    let gate_wrong_x = gate_inlined_y.replace("y == 1", "x == 1");
    let g_h = check_ok(&[("main.pr", gate_helper)]);
    let g_y = check_ok(&[("main.pr", gate_inlined_y)]);
    let g_x = check_ok(&[("main.pr", &gate_wrong_x)]);
    assert!(
        diff_programs(&g_h, &g_y).is_empty(),
        "inlining `gate(xs, any(ys, y => y == 1))` must produce an empty semantic diff:\n{}",
        diff_programs(&g_h, &g_y).text()
    );
    assert!(
        !diff_programs(&g_h, &g_x).is_empty(),
        "`gate(xs, any(ys, y => y == 1))` vs `any(xs, x => any(ys, y => x == 1))` must surface in semantic diff"
    );

    // Combined outer capture + argument-local lambda:
    let combined_helper = r#"
fn gate(items: number[], ok: boolean): boolean = any(items, x => ok)
send report(found: boolean)  needs client
event client ping()
component App
  state zs = [1, 2]
  state xs = [2, 3]
  state ys = [1, 3]
  on ping
    check_both
  action check_both
    report(found=any(zs, z => gate(xs, any(ys, y => y == z))))
"#;
    let combined_inlined = r#"
send report(found: boolean)  needs client
event client ping()
component App
  state zs = [1, 2]
  state xs = [2, 3]
  state ys = [1, 3]
  on ping
    check_both
  action check_both
    report(found=any(zs, z => any(xs, x => any(ys, y => y == z))))
"#;
    let combined_wrong = combined_inlined.replace("y == z", "y == x");
    let c_h = check_ok(&[("main.pr", combined_helper)]);
    let c_i = check_ok(&[("main.pr", combined_inlined)]);
    let c_w = check_ok(&[("main.pr", &combined_wrong)]);
    assert!(
        diff_programs(&c_h, &c_i).is_empty(),
        "inlining helper with both outer capture and arg-local lambda must produce an empty diff:\n{}",
        diff_programs(&c_h, &c_i).text()
    );
    assert!(
        !diff_programs(&c_h, &c_w).is_empty(),
        "changing outer capture `z` to inner binder `x` must surface in semantic diff"
    );

    // Deep (>64 nested) `hash_expr` path preserves the same `gate` distinction and inlining invariance.
    // Append `and flag` (left-associative) so the target expression sits at depth 70 (inside `hash_expr`).
    let mut deep_gate = "gate(xs, any(ys, y => y == 1))".to_owned();
    let mut deep_inlined = "any(xs, x => any(ys, y => y == 1))".to_owned();
    let mut deep_wrong = "any(xs, x => any(ys, y => x == 1))".to_owned();
    for _ in 0..70 {
        deep_gate = format!("{deep_gate} and flag");
        deep_inlined = format!("{deep_inlined} and flag");
        deep_wrong = format!("{deep_wrong} and flag");
    }
    let mk_deep = |fn_decl: &str, expr: &str| {
        format!(
            "{fn_decl}\nsend report(found: boolean)  needs client\nevent client ping()\ncomponent App\n  state flag = true\n  state xs = [1, 2]\n  state ys = [2, 3]\n  on ping\n    go\n  action go\n    report(found={expr})\n"
        )
    };
    let dg_h = check_ok(&[("main.pr", mk_deep("fn gate(items: number[], ok: boolean): boolean = any(items, x => ok)", &deep_gate).as_str())]);
    let dg_i = check_ok(&[("main.pr", mk_deep("", &deep_inlined).as_str())]);
    let dg_w = check_ok(&[("main.pr", mk_deep("", &deep_wrong).as_str())]);
    assert!(
        diff_programs(&dg_h, &dg_i).is_empty(),
        "deep (>64) hash_expr path must keep `gate` equivalent to its inlining:\n{}",
        diff_programs(&dg_h, &dg_i).text()
    );
    assert!(
        !diff_programs(&dg_h, &dg_w).is_empty(),
        "deep (>64) hash_expr path must distinguish arg-local `y` from callee binder `x`"
    );

    // 7. Thunk substitution stays transparent to the depth-64 inline threshold:
    //    `gate(xs, flag)` followed by 62 `and flag` matches inlined `any(xs, x => flag)` identically.
    let mut boundary_gate = "gate(xs, flag)".to_owned();
    let mut boundary_inlined = "any(xs, x => flag)".to_owned();
    for _ in 0..62 {
        boundary_gate = format!("{boundary_gate} and flag");
        boundary_inlined = format!("{boundary_inlined} and flag");
    }
    let bg_h = check_ok(&[("main.pr", mk_deep("fn gate(items: number[], ok: boolean): boolean = any(items, x => ok)", &boundary_gate).as_str())]);
    let bg_i = check_ok(&[("main.pr", mk_deep("", &boundary_inlined).as_str())]);
    assert!(
        diff_programs(&bg_h, &bg_i).is_empty(),
        "thunk substitution near depth-64 boundary must stay transparent to beta-reduction:\n{}",
        diff_programs(&bg_h, &bg_i).text()
    );

    // 8. Multi-use parameter memoization inside deep `hash_expr` prevents exponential blowup on
    //    15 nested `twice(x) = x + x` while still distinguishing trailing subexpressions.
    let mut nested_twice = "1".to_owned();
    for _ in 0..15 {
        nested_twice = format!("twice({nested_twice})");
    }
    let mut deep_twice_1 = format!("({nested_twice} > 0) and any(xs, x => x == 1)");
    let mut deep_twice_2 = format!("({nested_twice} > 0) and any(xs, x => x == 2)");
    for _ in 0..70 {
        deep_twice_1 = format!("{deep_twice_1} and flag");
        deep_twice_2 = format!("{deep_twice_2} and flag");
    }
    let dt1 = check_ok(&[("main.pr", mk_deep("fn twice(x: number): number = x + x", &deep_twice_1).as_str())]);
    let dt2 = check_ok(&[("main.pr", mk_deep("fn twice(x: number): number = x + x", &deep_twice_2).as_str())]);
    assert!(
        !diff_programs(&dt1, &dt2).is_empty(),
        "trailing lambda edit after 15 nested `twice` calls inside deep `hash_expr` must still surface in diff"
    );
}

#[test]
fn resource_retry_policy_changes_surface_in_semantic_diff() {
    let base = r#"
shape Catalog
  count: number
source fetch_catalog(): Catalog  needs server
component App
  resource catalog = fetch_catalog()
"#;
    let with_retry = r#"
shape Catalog
  count: number
source fetch_catalog(): Catalog  needs server
component App
  resource catalog = fetch_catalog() retry=backoff(3, base=500ms, max=5s)
"#;
    let changed_retry = r#"
shape Catalog
  count: number
source fetch_catalog(): Catalog  needs server
component App
  resource catalog = fetch_catalog() retry=backoff(5, base=500ms, max=10s)
"#;
    let a = check_ok(&[("main.pr", base)]);
    let b = check_ok(&[("main.pr", with_retry)]);
    let c = check_ok(&[("main.pr", changed_retry)]);

    let d1 = diff_programs(&a, &b);
    assert!(!d1.is_empty(), "adding retry= must appear in semantic diff");
    assert!(
        d1.text().contains("retry: none -> backoff(3,base=500ms,max=5000ms)"),
        "unexpected diff text:\n{}",
        d1.text()
    );

    let d2 = diff_programs(&b, &c);
    assert!(!d2.is_empty(), "changing retry= parameters must appear in semantic diff");
    assert!(
        d2.text().contains("retry: backoff(3,base=500ms,max=5000ms) -> backoff(5,base=500ms,max=10000ms)"),
        "unexpected diff text:\n{}",
        d2.text()
    );
}

#[test]
fn named_slots_effects_resolved_at_render_placements() {
    let base = r#"
routes nav
  home "/"

send ping(tag: string)  needs client
event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action act_a
    ping(tag="a")
  action act_b
    ping(tag="b")
  view
    for e in stack(nav) key=e.id
      Home(act_a=act_a, act_b=act_b)

component Card
  props
    flag: boolean = true
  slot lead
  slot backup
  view
    column
      if flag
        children lead
          children backup

component Home
  props
    act_a: action
    act_b: action
  view
    Card
      slot lead
        button id="lead_btn" press=act_a
          text "Lead"
      slot backup
        button id="bak_btn" press=act_a
          text "Backup"
"#;
    // 1. Flipping `if flag` -> `if not flag` around `children lead` MUST surface in diff.
    let flipped_guard = base.replace("if flag", "if not flag");
    let c_base = check_ok(&[("main.pr", base)]);
    let c_flip = check_ok(&[("main.pr", &flipped_guard)]);
    assert!(
        !diff_programs(&c_base, &c_flip).is_empty(),
        "changing receiver guard around `children lead` must surface in semantic diff"
    );

    // 2. Removing `children lead` placement MUST surface removal of `lead_btn`.
    let removed_slot = base.replace("      if flag\n        children lead\n          children backup\n", "      text \"Static\"\n");
    let c_removed = check_ok(&[("main.pr", &removed_slot)]);
    assert!(
        !diff_programs(&c_base, &c_removed).is_empty(),
        "removing `children lead` placement must surface in semantic diff"
    );

    // 3. Changing `bak_btn`'s action in an overridden fallback slot MUST produce an EMPTY diff.
    let changed_dead_backup = base.replace("button id=\"bak_btn\" press=act_a", "button id=\"bak_btn\" press=act_b");
    let c_dead = check_ok(&[("main.pr", &changed_dead_backup)]);
    assert!(
        diff_programs(&c_base, &c_dead).is_empty(),
        "editing a button inside an overridden fallback slot must produce an empty diff:\n{}",
        diff_programs(&c_base, &c_dead).text()
    );

    // 4. Conditional empty forwarding (`if show { children label }`) with `label` omitted
    //    must NOT hide the receiver's fallback button effects.
    let cond_fwd_base = r#"
routes nav
  home "/"
send ping(tag: string)  needs client
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action act_a
    ping(tag="a")
  action act_b
    ping(tag="b")
  view
    for e in stack(nav) key=e.id
      Home(act_a=act_a, act_b=act_b)
component Inner
  props
    go: action
  slot caption
  view
    children caption
      button id="fb_btn" press=go
        text "FB"
component Wrap
  props
    go: action
    show: boolean = true
  slot label
  view
    Inner(go=go)
      slot caption
        if show
          children label
component Home
  props
    act_a: action
    act_b: action
  view
    Wrap(go=act_a)
"#;
    let cond_fwd_changed = cond_fwd_base.replace("Wrap(go=act_a)", "Wrap(go=act_b)");
    let c_cf_a = check_ok(&[("main.pr", cond_fwd_base)]);
    let c_cf_b = check_ok(&[("main.pr", &cond_fwd_changed)]);
    assert!(
        !diff_programs(&c_cf_a, &c_cf_b).is_empty(),
        "omitting conditionally forwarded slot must keep inner fallback button visible in semantic diff"
    );

    // 5. Codex R2 P1 #1: Self-nested `Card { slot lead { Card { slot lead { button } } } }`
    //    must not treat the inner `Card` as a cycle in semantic diff.
    let nested_card_a = r#"
routes nav
  home "/"
send ping(tag: string)  needs client
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action act_a
    ping(tag="a")
  action act_b
    ping(tag="b")
  view
    for e in stack(nav) key=e.id
      Home(act_a=act_a, act_b=act_b)
component Card
  slot lead
  view
    column
      children lead
component Home
  props
    act_a: action
    act_b: action
  view
    Card
      slot lead
        Card
          slot lead
            button id="inner_btn" press=act_a
              text "Inner"
"#;
    let nested_card_b = nested_card_a.replace("button id=\"inner_btn\" press=act_a", "button id=\"inner_btn\" press=act_b");
    let c_nc_a = check_ok(&[("main.pr", nested_card_a)]);
    let c_nc_b = check_ok(&[("main.pr", &nested_card_b)]);
    assert!(
        !diff_programs(&c_nc_a, &c_nc_b).is_empty(),
        "editing button inside self-nested Card slot fill must surface in semantic diff"
    );

    // 6. Codex R2 P1 #2: Caller button in `slot lead` sharing `id="tap"` with receiver's
    //    own `button id="tap"` must not be overwritten in diff entry map.
    let same_id_a = r#"
routes nav
  home "/"
send ping(tag: string)  needs client
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action act_a
    ping(tag="a")
  action act_b
    ping(tag="b")
  view
    for e in stack(nav) key=e.id
      Home(act_a=act_a, act_b=act_b)
component Card
  props
    own_act: action
  slot lead
  view
    column
      children lead
      button id="tap" press=own_act
        text "Own"
component Home
  props
    act_a: action
    act_b: action
  view
    Card(own_act=act_a)
      slot lead
        button id="tap" press=act_a
          text "Supplied"
"#;
    let same_id_b = same_id_a.replace(
        "      slot lead\n        button id=\"tap\" press=act_a",
        "      slot lead\n        button id=\"tap\" press=act_b",
    );
    let c_si_a = check_ok(&[("main.pr", same_id_a)]);
    let c_si_b = check_ok(&[("main.pr", &same_id_b)]);
    assert!(
        !diff_programs(&c_si_a, &c_si_b).is_empty(),
        "editing slot-supplied button sharing id with receiver button must surface in semantic diff"
    );
}

#[test]
fn diff_folds_has_slot_in_views_actions_and_dead_branches() {
    let base = r#"routes nav
  home "/"

event client started()
send ping_a()  needs client
send ping_b()  needs client
send ping_c()  needs client

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action do_a
    ping_a()
  action do_b
    ping_b()
  action do_c
    ping_c()
  view
    for e in stack(nav) key=e.id
      Home(a=do_a, b=do_b, c=do_c)

component Card
  props
    a: action
    b: action
    c: action
  slot badge
  slot footer
  action go
    if has_slot(badge)
      a()
    else
      b()
  view
    column
      if has_slot(badge)
        button id="act-badge" press=go
          text "Badged"
      else if has_slot(footer)
        button id="act-footer" press=go
          text "Footer"
      else
        button id="act-plain" press=go
          text "Plain"

component Home
  props
    a: action
    b: action
    c: action
  view
    Card(a=a, b=b, c=c)
"#;

    // 1. Adding `slot badge` changes active view & action sends (`ping_b` -> `ping_a`).
    let with_badge = base.replace(
        "component Home\n  props\n    a: action\n    b: action\n    c: action\n  view\n    Card(a=a, b=b, c=c)\n",
        "component Home\n  props\n    a: action\n    b: action\n    c: action\n  view\n    Card(a=a, b=b, c=c)\n      slot badge\n        text \"Pro\"\n",
    );
    let c_base = check_ok(&[("main.pr", base)]);
    let c_badge = check_ok(&[("main.pr", &with_badge)]);
    assert!(
        !diff_programs(&c_base, &c_badge).is_empty(),
        "supplying `slot badge` to a component using `has_slot(badge)` must surface in semantic diff"
    );

    // 2. Editing a DEAD `if has_slot(badge)` action branch when `slot badge` is NOT supplied
    //    must NOT produce a spurious semantic diff!
    let edit_dead_branch = base.replace("      a()\n", "      c()\n");
    let c_dead = check_ok(&[("main.pr", &edit_dead_branch)]);
    assert!(
        diff_programs(&c_base, &c_dead).is_empty(),
        "editing dead `if has_slot(badge)` branch when `slot badge` is omitted should produce empty diff, got: {:?}",
        diff_programs(&c_base, &c_dead)
    );

    // 3. Editing the LIVE `if has_slot(badge)` action branch when `slot badge` IS supplied
    //    MUST surface in semantic diff.
    let edit_live_branch = with_badge.replace("      a()\n", "      c()\n");
    let c_live = check_ok(&[("main.pr", &edit_live_branch)]);
    assert!(
        !diff_programs(&c_badge, &c_live).is_empty(),
        "editing live `if has_slot(badge)` branch when `slot badge` is supplied must surface in semantic diff"
    );

    // 4. Codex R1-1: ordinary caller passing `slot badge { if false { text "Dead" } }`
    //    matches emission (`has_slot(badge) == true`), so editing the live `has_slot(badge)` branch
    //    MUST surface in semantic diff.
    let with_literal_false_fill = base.replace(
        "component Home\n  props\n    a: action\n    b: action\n    c: action\n  view\n    Card(a=a, b=b, c=c)\n",
        "component Home\n  props\n    a: action\n    b: action\n    c: action\n  view\n    Card(a=a, b=b, c=c)\n      slot badge\n        if false\n          text \"Dead\"\n",
    );
    let with_literal_false_fill_edited = with_literal_false_fill.replace("      a()\n", "      c()\n");
    let c_lf_a = check_ok(&[("main.pr", &with_literal_false_fill)]);
    let c_lf_b = check_ok(&[("main.pr", &with_literal_false_fill_edited)]);
    assert!(
        !diff_programs(&c_lf_a, &c_lf_b).is_empty(),
        "literal `if false` inside a slot fill does not drop the fill at emit; editing the live `has_slot(badge)` action branch must surface in diff"
    );

    // 5. Codex R1-4: conditional expression `has_slot(badge) ? "dead" : "live"` inside an action call
    //    eliminates the dead operand from semantic fingerprints & structural hashes.
    let expr_base = r#"routes nav
  home "/"

event client started()
send track(tag: string)  needs client

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action log_tag(tag: string)
    track(tag)
  view
    for e in stack(nav) key=e.id
      Home(on_tag=log_tag)

component Card
  props
    on_tag: action(string)
  slot badge
  action go
    on_tag(has_slot(badge) ? "dead" : "live")
  view
    button id="go-btn" press=go
      text "Go"

component Home
  props
    on_tag: action(string)
  view
    Card(on_tag=on_tag)
"#;
    let expr_edit_dead = expr_base.replace("\"dead\"", "\"dead2\"");
    let expr_edit_live = expr_base.replace("\"live\"", "\"live2\"");
    let c_eb = check_ok(&[("main.pr", expr_base)]);
    let c_ed = check_ok(&[("main.pr", &expr_edit_dead)]);
    let c_el = check_ok(&[("main.pr", &expr_edit_live)]);
    assert!(
        diff_programs(&c_eb, &c_ed).is_empty(),
        "editing dead operand of `has_slot(badge) ? \"dead\" : \"live\"` when badge is omitted must produce empty diff, got: {:?}",
        diff_programs(&c_eb, &c_ed)
    );
    assert!(
        !diff_programs(&c_eb, &c_el).is_empty(),
        "editing live operand of `has_slot(badge) ? \"dead\" : \"live\"` must surface in diff"
    );

    // 6. Codex R2-3: no-`else` mixed conditional chain preserves its runtime guard (`n == 0` -> `n == 1`)
    //    when the `has_slot(a)` arm is omitted.
    let no_else_a = r#"routes nav
  home "/"

event client started()
send ping()  needs client

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action do_ping
    ping()
  view
    for e in stack(nav) key=e.id
      Home(go=do_ping)

component Card
  props
    go: action
  slot a
  state n = 0
  view
    column
      if has_slot(a)
        text "A"
      else if n == 0
        button id="act" press=go
          text "Act"

component Home
  props
    go: action
  view
    Card(go=go)
"#;
    let no_else_b = no_else_a.replace("else if n == 0", "else if n == 1");
    let c_ne_a = check_ok(&[("main.pr", no_else_a)]);
    let c_ne_b = check_ok(&[("main.pr", &no_else_b)]);
    assert!(
        !diff_programs(&c_ne_a, &c_ne_b).is_empty(),
        "changing remaining runtime condition `n == 0` -> `n == 1` in a no-else mixed chain must surface in diff"
    );

    // 7. Codex R2-4: folded short-circuit boolean `has_slot(a) and flag` (with omitted `a`)
    //    must not attribute `flag`'s resource capability to the control.
    let bool_cap_a = r#"routes nav
  home "/"

event client started()
resource flag: boolean  needs client
send save(v: boolean)  needs client

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action do_save(v: boolean)
    save(v)
  view
    for e in stack(nav) key=e.id
      Home(on_save=do_save, flag=flag)

component Card
  props
    on_save: action(boolean)
    flag: boolean
  slot a
  view
    button id="save" press=on_save(has_slot(a) and flag)
      text "Save"

component Home
  props
    on_save: action(boolean)
    flag: boolean
  view
    Card(on_save=on_save, flag=flag)
"#;
    let bool_cap_b = bool_cap_a.replace("has_slot(a) and flag", "has_slot(a) and true");
    let c_bc_a = check_ok(&[("main.pr", bool_cap_a)]);
    let c_bc_b = check_ok(&[("main.pr", &bool_cap_b)]);
    assert!(
        diff_programs(&c_bc_a, &c_bc_b).is_empty(),
        "folded `has_slot(a) and flag` vs `has_slot(a) and true` when `a` is omitted must produce empty diff, got: {:?}",
        diff_programs(&c_bc_a, &c_bc_b)
    );

    // 8. Codex R3-1: unpruned runtime match forwarding omitted slots drops to
    //    empty in emission, so receiver fallback must also be live in diff.
    let unpruned_match_a = r#"routes nav
  home "/"

event client started()
send ping_a()  needs client
send ping_b()  needs client

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action do_a
    ping_a()
  action do_b
    ping_b()
  view
    for e in stack(nav) key=e.id
      Home(go_a=do_a, go_b=do_b)

component Receiver
  props
    go: action
  slot badge
  view
    box
      children badge
        button id="fb" press=go
          text "Fallback"

component Forward
  props
    go: action
  slot a
  slot b
  state n = 0
  view
    Receiver(go=go)
      slot badge
        if n == 0
          children a
        else if n == 1
          children b

component Home
  props
    go_a: action
    go_b: action
  view
    Forward(go=go_a)
"#;
    let unpruned_match_b = unpruned_match_a.replace("Forward(go=go_a)", "Forward(go=go_b)");
    let c_um_a = check_ok(&[("main.pr", unpruned_match_a)]);
    let c_um_b = check_ok(&[("main.pr", &unpruned_match_b)]);
    assert!(
        !diff_programs(&c_um_a, &c_um_b).is_empty(),
        "editing action of emitted fallback button when unpruned runtime match forwards omitted slots must surface in diff"
    );

    // 9. Codex R3-2: dead-branch `has_slot` inside `(true ? "no" : (has_slot(a) ? "no" : "yes")) == "yes"`
    //    must not participate in folding equality in either emission or diff.
    let dead_eq_a = r#"routes nav
  home "/"

event client started()
send ping_a()  needs client
send ping_b()  needs client

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action do_a
    ping_a()
  action do_b
    ping_b()
  view
    for e in stack(nav) key=e.id
      Home(go_a=do_a, go_b=do_b)

component Receiver
  props
    go: action
  slot badge
  view
    box
      children badge
        button id="fb" press=go
          text "Fallback"

component Forward
  props
    go: action
  slot a
  view
    Receiver(go=go)
      slot badge
        if (true ? "no" : (has_slot(a) ? "no" : "yes")) == "yes"
          text "Dead"

component Home
  props
    go_a: action
    go_b: action
  view
    Forward(go=go_a)
"#;
    let dead_eq_b = dead_eq_a.replace("Forward(go=go_a)", "Forward(go=go_b)");
    let c_de_a = check_ok(&[("main.pr", dead_eq_a)]);
    let c_de_b = check_ok(&[("main.pr", &dead_eq_b)]);
    assert!(
        diff_programs(&c_de_a, &c_de_b).is_empty(),
        "dead-branch `has_slot` equality must stay unpruned so fallback remains dead in diff, got: {:?}",
        diff_programs(&c_de_a, &c_de_b)
    );

    // 10. Codex R4-1: constant outer `if true { children a } else if has_slot(a) { text "Never" }`
    //     still folds the inner `else if has_slot(a)` arm, so with `a` omitted all reachable arms
    //     specialize to empty and the receiver fallback is live in both emission and diff.
    let nested_pruned_a = r#"routes nav
  home "/"

event client started()
send ping_a()  needs client
send ping_b()  needs client

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action do_a
    ping_a()
  action do_b
    ping_b()
  view
    for e in stack(nav) key=e.id
      Home(go_a=do_a, go_b=do_b)

component Receiver
  props
    go: action
  slot badge
  view
    box
      children badge
        button id="fb" press=go
          text "Fallback"

component Forward
  props
    go: action
  slot a
  view
    Receiver(go=go)
      slot badge
        if true
          children a
        else if has_slot(a)
          text "Never"

component Home
  props
    go_a: action
    go_b: action
  view
    Forward(go=go_a)
"#;
    let nested_pruned_b = nested_pruned_a.replace("Forward(go=go_a)", "Forward(go=go_b)");
    let c_np_a = check_ok(&[("main.pr", nested_pruned_a)]);
    let c_np_b = check_ok(&[("main.pr", &nested_pruned_b)]);
    assert!(
        !diff_programs(&c_np_a, &c_np_b).is_empty(),
        "nested pruned `else if has_slot(a)` under `if true` must leave receiver fallback live in diff"
    );
}

#[test]
fn instance_override_press_surfaces_in_semantic_diff() {
    let base = r#"routes nav
  home "/"

event client started()
send ping_a()  needs client
send ping_b()  needs client

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action do_a
    ping_a()
  action do_b
    ping_b()
  view
    for e in stack(nav) key=e.id
      Home(go_a=do_a, go_b=do_b)

component Inner
  view
    box id="inner_btn"
      text "Go"

component Card
  view
    column
      Inner id="wrap"

component Home
  props
    go_a: action
    go_b: action
  view
    column
      Card press=go_a
        override "wrap.inner_btn"
          press=go_a
"#;
    let changed_root = base.replace("Card press=go_a", "Card press=go_b");
    let changed_nested = base.replace("press=go_a\n", "press=go_b\n");
    let c_base = check_ok(&[("main.pr", base)]);
    let c_root = check_ok(&[("main.pr", &changed_root)]);
    let c_nested = check_ok(&[("main.pr", &changed_nested)]);
    assert!(
        !diff_programs(&c_base, &c_root).is_empty(),
        "changing root press override on a use must surface in semantic diff"
    );
    assert!(
        !diff_programs(&c_base, &c_nested).is_empty(),
        "changing nested dotted press override must surface in semantic diff"
    );

    // Round 1 regression: descendant text override updates the parent control's
    // semantic text hint in diff summary output.
    let hint_src = r#"routes nav
  home "/"

event client started()
send ping_a()  needs client

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action do_a
    ping_a()
  view
    for e in stack(nav) key=e.id
      Home(go=do_a)

component ActionCard
  view
    box
      text "Default" id="badge"

component Home
  props
    go: action
  view
    ActionCard press=go
      override "badge"
        text "Buy now"
"#;
    let c_hint = check_ok(&[("main.pr", hint_src)]);
    let c_empty = check_ok(&[(
        "main.pr",
        &hint_src.replace("    ActionCard press=go\n      override \"badge\"\n        text \"Buy now\"", "    box"),
    )]);
    let diffs = diff_programs(&c_empty, &c_hint);
    let summary_text = format!("{diffs:?}");
    assert!(
        summary_text.contains("Buy now") && !summary_text.contains("Default"),
        "expected overridden descendant text hint \"Buy now\" in diff, got: {summary_text}"
    );
}


