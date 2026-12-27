//! Conformance tests for Primer `surface="web"`, `event web`, static web
//! refusals/warnings, and `primer-web-dom` manifest metadata (`UNIV-8755`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{ExternalPackages, Header, check_in_with_packages, emit, emit_for_host};
use primer_plan::{EntrySurface, RouteSurface, decode_plan, encode_plan};
use primer_web_dom::compile_plan;

fn compile_source(main: &str, name: &str) -> (primer_compile::ForHost, primer_web_dom::WebDomBundle) {
    let files = [("main.pr", main)];
    let checked = check_in_with_packages(&files, &[], &[], &[], ExternalPackages::default(), "main")
        .unwrap_or_else(|r| panic!("{name} should check clean:\n{}", r.text(&files)));
    let header = Header {
        app: "app",
        experience: name,
        version: 1,
    };
    let host = emit_for_host(&checked, &files, &header)
        .unwrap_or_else(|r| panic!("{name} emit failed:\n{}", r.text(&files)));
    let bundle = compile_plan(&host.plan).expect("web dom compile");
    (host, bundle)
}

#[test]
fn hybrid_native_paywall_to_web_checkout_emits_manifest_and_prmp_metadata() {
    let main = r#"
use Product, Purchase, product, purchase from "nux/store"

routes nav
  paywall "/paywall"
  web_checkout "/checkout"  surface="web"
  thank_you "/thanks"

event client upgrade_tapped()

component HybridPaywall
  resource annual = product(ios="pro.annual", android="pro.annual", web="price_annual")
  state selected_plan = "annual" persist
  mutation buy: Purchase

  on upgrade_tapped
    open_paywall

  action open_paywall
    nav = push(nav, path("paywall"))

  action open_web_checkout
    selected_plan = "annual"
    nav = push(nav, path("web_checkout"))

  action start_purchase
    send buy = purchase(product=annual)

  action finish_checkout
    nav = replace(nav, path("thank_you"))

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        PaywallView(go_web=open_web_checkout, close=leave)
      if e.name == "web_checkout"
        WebCheckoutView(plan=selected_plan, buy=start_purchase, done=finish_checkout)
      if e.name == "thank_you"
        ThankYouView(close=leave)

component PaywallView
  props
    go_web: action
    close: action
  view
    column
      text "Upgrade to Pro"
      button press=go_web
        text "Checkout on Web"
      button press=close
        text "Not now"

component WebCheckoutView
  props
    plan: string
    buy: action
    done: action
  view
    column
      text plan
      box id="checkout_slot"
        text "Embedded Checkout"
      button press=buy
        text "Pay"
      button press=done
        text "Continue"

component ThankYouView
  props
    close: action
  view
    column
      text "Welcome to Pro"
      button press=close
        text "Done"
"#;
    let (host, bundle) = compile_source(main, "hybrid_paywall");
    assert!(
        host.warnings.warnings.is_empty(),
        "expected zero warnings for valid hybrid checkout, got: {:?}",
        host.warnings.warnings
    );

    // PRMP binary round-trip preserves RouteSurface and EntrySurface.
    let tables = host.plan.tables();
    let encoded = encode_plan(tables).expect("encode plan");
    let decoded = decode_plan(&encoded).expect("decode plan");
    assert_eq!(decoded.stack_routes[0].surface, RouteSurface::Default);
    assert_eq!(decoded.stack_routes[1].surface, RouteSurface::Web);
    assert_eq!(decoded.stack_routes[2].surface, RouteSurface::Default);
    assert_eq!(decoded.entries[0].entry_surface, EntrySurface::Client);

    // WebDomManifest structured fields + JSON serialization.
    assert!(bundle.manifest.has_web_surface);
    assert_eq!(bundle.manifest.web_entry_event, None);
    assert_eq!(bundle.manifest.web_routes, vec!["web_checkout"]);
    assert_eq!(bundle.manifest.native_to_web_transitions, vec!["paywall"]);

    let json = bundle.manifest.to_json();
    assert!(json.contains("\"hasWebSurface\": true"), "{json}");
    assert!(json.contains("\"webEntryEvent\": null"), "{json}");
    assert!(json.contains("\"webRoutes\": [\"web_checkout\"]"), "{json}");
    assert!(json.contains("\"nativeToWebTransitions\": [\"paywall\"]"), "{json}");

    // STACK_ROUTES carries per-route surface metadata in bundle.mjs.
    assert!(
        bundle.module_js.contains("name: \"web_checkout\", path: \"/checkout\", surface: \"web\""),
        "expected web surface on STACK_ROUTES:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("name: \"paywall\", path: \"/paywall\", surface: \"default\""),
        "expected default surface on STACK_ROUTES:\n{}",
        bundle.module_js
    );
}

#[test]
fn web_to_app_funnel_emits_web_entry_event_and_multiple_web_routes() {
    let main = r#"
use Product, Purchase, product, purchase from "nux/store"

routes nav
  quiz "/"  surface="web"
  offer "/offer"  surface="web"
  welcome "/welcome"

event web landed(utm_source: option<string>)
event client app_opened()

component OnboardingFunnel
  resource annual = product(ios="pro.annual", web="price_annual")
  state goal = "" persist
  state paid = false persist
  mutation buy: Purchase

  on landed
    open_quiz

  on app_opened
    open_welcome

  action open_quiz(utm_source: option<string>)
    nav = push(nav, path("quiz"))

  action pick_goal
    goal = "fitness"
    nav = push(nav, path("offer"))

  action start_purchase
    send buy = purchase(product=annual)

  action finish_web
    paid = true
    nav = replace(nav, path("welcome"))

  action open_welcome
    nav = push(nav, path("welcome"))

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == "quiz"
        QuizView(pick=pick_goal)
      if e.name == "offer"
        OfferView(goal=goal, buy=start_purchase, finish=finish_web)
      if e.name == "welcome"
        WelcomeView(goal=goal, close=leave)

component QuizView
  props
    pick: action
  view
    column
      text "Pick your goal"
      button press=pick
        text "Fitness"

component OfferView
  props
    goal: string
    buy: action
    finish: action
  view
    column
      text goal
      box id="pr_checkout_slot"
        text "Checkout"
      button press=buy
        text "Subscribe"
      button press=finish
        text "Open App"

component WelcomeView
  props
    goal: string
    close: action
  view
    column
      text goal
      button press=close
        text "Start"
"#;
    let (host, bundle) = compile_source(main, "web_funnel");
    assert!(
        host.warnings.warnings.is_empty(),
        "expected zero warnings for web funnel, got: {:?}",
        host.warnings.warnings
    );

    let tables = host.plan.tables();
    assert_eq!(tables.entries[0].entry_surface, EntrySurface::Web);
    assert_eq!(tables.entries[1].entry_surface, EntrySurface::Client);

    assert!(bundle.manifest.has_web_surface);
    assert_eq!(bundle.manifest.web_entry_event.as_deref(), Some("landed"));
    assert_eq!(bundle.manifest.web_routes, vec!["quiz", "offer"]);
    assert!(bundle.manifest.native_to_web_transitions.is_empty());

    let json = bundle.manifest.to_json();
    assert!(json.contains("\"hasWebSurface\": true"), "{json}");
    assert!(json.contains("\"webEntryEvent\": \"landed\""), "{json}");
    assert!(json.contains("\"webRoutes\": [\"quiz\", \"offer\"]"), "{json}");
    assert!(json.contains("\"nativeToWebTransitions\": []"), "{json}");
    assert!(
        bundle
            .manifest
            .declared_entry_events
            .iter()
            .any(|ev| ev.name == "landed" && ev.params.len() == 1 && !ev.params[0].required),
        "expected landed(utm_source?: string) in declaredEntryEvents: {:?}",
        bundle.manifest.declared_entry_events
    );
}

#[test]
fn native_only_experience_reports_no_web_surface() {
    let main = r#"
routes nav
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
      Home(close=leave)

component Home
  props
    close: action
  view
    button press=close
      text "Close"
"#;
    let (_, bundle) = compile_source(main, "native_only");
    assert!(!bundle.manifest.has_web_surface);
    assert_eq!(bundle.manifest.web_entry_event, None);
    assert!(bundle.manifest.web_routes.is_empty());
    assert!(bundle.manifest.native_to_web_transitions.is_empty());
}

#[test]
fn static_web_refusals_trigger_expected_ids() {
    // 1. route.surface.nested: nested child surface disagrees with parent.
    let nested_mismatch = r#"
routes nav
  parent "/app"
    child "/app/web"  surface="web"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("parent"))
  view
    for e in stack(nav) key=e.id
      if e.name == "parent"
        Screen()
      if e.name == "child"
        Screen()

component Screen
  view
    text "Hello"
"#;
    let refused = check_in_with_packages(
        &[("main.pr", nested_mismatch)],
        &[],
        &[],
        &[],
        ExternalPackages::default(),
        "main",
    )
    .expect_err("nested surface mismatch must be refused");
    assert!(
        refused.refusals.iter().any(|r| r.id == "route.surface.nested"),
        "expected route.surface.nested, got: {:#?}",
        refused.refusals
    );

    // 2. event.web.multiple: two `event web` heard by `on`.
    let multiple_web = r#"
routes nav
  quiz "/"  surface="web"

event web landed()
event web promo()

component App
  on landed
    open_quiz
  on promo
    open_quiz
  action open_quiz
    nav = push(nav, path("quiz"))
  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  view
    text "Hello"
"#;
    let refused = check_in_with_packages(
        &[("main.pr", multiple_web)],
        &[],
        &[],
        &[],
        ExternalPackages::default(),
        "main",
    )
    .expect_err("multiple event web entries must be refused");
    assert!(
        refused.refusals.iter().any(|r| r.id == "event.web.multiple"),
        "expected event.web.multiple, got: {:#?}",
        refused.refusals
    );

    // 3. event.web.parameter: required string parameter on `event web`.
    let bad_param = r#"
routes nav
  quiz "/"  surface="web"

event web landed(utm: string)

component App
  on landed
    open_quiz
  action open_quiz(utm: string)
    nav = push(nav, path("quiz"))
  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  view
    text "Hello"
"#;
    let refused = check_in_with_packages(
        &[("main.pr", bad_param)],
        &[],
        &[],
        &[],
        ExternalPackages::default(),
        "main",
    )
    .expect_err("required parameter on event web must be refused");
    assert!(
        refused.refusals.iter().any(|r| r.id == "event.web.parameter"),
        "expected event.web.parameter, got: {:#?}",
        refused.refusals
    );

    // 4. event.web.route_surface: `event web` pushes a default-surface route.
    let bad_route = r#"
routes nav
  native_home "/"
  web_home "/web"  surface="web"

event web landed()

component App
  on landed
    start
  action start
    nav = push(nav, path("native_home"))
  view
    for e in stack(nav) key=e.id
      if e.name == "native_home"
        Screen()
      if e.name == "web_home"
        Screen()

component Screen
  view
    text "Hello"
"#;
    let refused = check_in_with_packages(
        &[("main.pr", bad_route)],
        &[],
        &[],
        &[],
        ExternalPackages::default(),
        "main",
    )
    .expect_err("event web opening native route must be refused");
    assert!(
        refused.refusals.iter().any(|r| r.id == "event.web.route_surface"),
        "expected event.web.route_surface, got: {:#?}",
        refused.refusals
    );
}

#[test]
fn static_web_warnings_fire_for_missing_web_id_and_missing_checkout_slot() {
    let main = r#"
use Product, Purchase, product, purchase from "nux/store"

routes nav
  checkout "/checkout"  surface="web"

event web landed()

component App
  resource annual = product(ios="pro.annual")
  mutation buy: Purchase

  on landed
    open_checkout

  action open_checkout
    nav = push(nav, path("checkout"))

  action pay
    send buy = purchase(product=annual)

  view
    for e in stack(nav) key=e.id
      CheckoutView(buy=pay)

component CheckoutView
  props
    buy: action
  view
    column
      button press=buy
        text "Pay"
"#;
    let (host, _) = compile_source(main, "web_warnings");
    let ids: Vec<&str> = host.warnings.warnings.iter().map(|w| w.id).collect();
    assert!(
        ids.contains(&"web.product.missing_web_id"),
        "expected web.product.missing_web_id warning, got: {ids:?}"
    );
    assert!(
        ids.contains(&"web.checkout_slot.missing"),
        "expected web.checkout_slot.missing warning, got: {ids:?}"
    );

    // Also verify `emit` standalone helper succeeds cleanly.
    let checked = check_in_with_packages(&[("main.pr", main)], &[], &[], &[], ExternalPackages::default(), "main")
        .expect("check");
    let plan = emit(&checked, &Header { app: "app", experience: "w", version: 1 }).expect("emit");
    assert!(plan.tables().has_web_surface());
}

#[test]
fn indirect_web_entry_router_expressions_and_unused_locals_validate_accurately() {
    // 1. Derived router pointing at a default route must be refused.
    let via_derive = r#"
routes nav
  home "/home"
  quiz "/quiz"  surface="web"

event web landed()

component App
  derive to_home = push(nav, path("home"))

  on landed
    start

  action start
    nav = to_home

  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  view
    text "Hi"
"#;
    let err = check_in_with_packages(&[("main.pr", via_derive)], &[], &[], &[], ExternalPackages::default(), "main")
        .expect_err("derived default route push from event web must be refused");
    assert!(
        err.refusals.iter().any(|r| r.id == "event.web.route_surface"),
        "expected event.web.route_surface, got: {:#?}",
        err.refusals
    );

    // 2. Helper function returning default route push must be refused.
    let via_fn = r#"
routes nav
  home "/home"
  quiz "/quiz"  surface="web"

event web landed()

fn open_default(r: Router): Router = push(r, path("home"))

component App
  on landed
    start

  action start
    nav = open_default(nav)

  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  view
    text "Hi"
"#;
    let err = check_in_with_packages(&[("main.pr", via_fn)], &[], &[], &[], ExternalPackages::default(), "main")
        .expect_err("helper function pushing default route from event web must be refused");
    assert!(
        err.refusals.iter().any(|r| r.id == "event.web.route_surface"),
        "expected event.web.route_surface, got: {:#?}",
        err.refusals
    );

    // 3. Unused local referencing a default path while pushing web route must compile cleanly.
    let unused_local = r#"
routes nav
  home "/home"
  quiz "/quiz"  surface="web"

event web landed()

component App
  on landed
    start

  action start
    let ignored = push(nav, path("home"))
    nav = push(nav, path("quiz"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Screen()
      if e.name == "quiz"
        Screen()

component Screen
  view
    text "Hi"
"#;
    let checked = check_in_with_packages(&[("main.pr", unused_local)], &[], &[], &[], ExternalPackages::default(), "main");
    assert!(
        checked.is_ok(),
        "unused default path local must not refuse web-only navigation: {checked:?}"
    );
}

#[test]
fn derived_native_to_web_transition_and_scoped_warnings_behave_accurately() {
    // 1. Derived navigation target (`nav = web_nav`) populates `nativeToWebTransitions`.
    let derived_transition = r#"
routes nav
  paywall "/paywall"
  quiz "/quiz"  surface="web"

event client opened()

component App
  derive web_nav = push(nav, path("quiz"))

  on opened
    start

  action start
    nav = push(nav, path("paywall"))

  action open_quiz
    nav = web_nav

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(go=open_quiz)
      if e.name == "quiz"
        Quiz()

component Paywall
  props
    go: action
  view
    button press=go
      text "Go"

component Quiz
  view
    text "Quiz"
"#;
    let (_, bundle) = compile_source(derived_transition, "derived_transition");
    assert_eq!(bundle.manifest.native_to_web_transitions, vec!["paywall"]);

    // 2. Native-only purchase task (`device.platform == "ios"`) alongside an unrelated
    // hosted help page emits neither `web.product.missing_web_id` nor `web.checkout_slot.missing`.
    let native_task = r#"
use device from "nux/app"
use Product, Purchase, product, purchase from "nux/store"

routes nav
  paywall "/paywall"
  help "/help"  surface="web"

event client opened()

component App
  resource annual = product(ios="pro.annual")
  state trigger_ios = false
  mutation buy: Purchase

  on opened
    start

  action start
    nav = push(nav, path("paywall"))

  action buy_ios
    send buy = purchase(annual)

  task ios_buy  when device.platform == "ios" and trigger_ios  needs ui
    change(buy_ios)

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Screen()
      if e.name == "help"
        Screen()

component Screen
  view
    text "Screen"
"#;
    let (host, _) = compile_source(native_task, "native_task");
    let ids: Vec<&str> = host.warnings.warnings.iter().map(|w| w.id).collect();
    assert!(
        !ids.contains(&"web.product.missing_web_id") && !ids.contains(&"web.checkout_slot.missing"),
        "iOS-only task must not emit web warnings, got: {ids:?}"
    );

    // 3. Automatic web entry purchase on `checkout` (no slot) warns even when an
    // unrelated `help` web route declares `id="checkout_slot"`, and tracks `let choice = annual`.
    let scoped_slot_and_local = r#"
use Product, Purchase, product, purchase from "nux/store"

routes nav
  checkout "/checkout"  surface="web"
  help "/help"  surface="web"

event web landed()

component App
  resource annual = product(ios="pro.annual")
  mutation buy: Purchase

  on landed
    start_and_buy

  action start_and_buy
    nav = push(nav, path("checkout"))
    let choice = annual
    send buy = purchase(choice)

  view
    for e in stack(nav) key=e.id
      if e.name == "checkout"
        CheckoutNoSlot()
      if e.name == "help"
        HelpWithSlot()

component CheckoutNoSlot
  view
    column
      text "Checkout"

component HelpWithSlot
  view
    column id="checkout_slot"
      text "Help"
"#;
    let (host, _) = compile_source(scoped_slot_and_local, "scoped_slot_and_local");
    let ids: Vec<&str> = host.warnings.warnings.iter().map(|w| w.id).collect();
    assert!(
        ids.contains(&"web.product.missing_web_id"),
        "local binding `let choice = annual` must still emit web.product.missing_web_id: {ids:?}"
    );
    assert!(
        ids.contains(&"web.checkout_slot.missing"),
        "checkout route lacking slot must warn even if unrelated help route has one: {ids:?}"
    );
}

#[test]
fn multi_branch_web_entry_task_initial_route_chained_tasks_and_mutation_then_work() {
    // 1. Five-branch `event web` calling helper action `show(dest)` where first branch
    // passes a default route and remaining four pass web routes must STILL be refused.
    let five_branches = r#"
routes nav
  paywall "/paywall"
  w1 "/w1"  surface="web"
  w2 "/w2"  surface="web"
  w3 "/w3"  surface="web"
  w4 "/w4"  surface="web"

event web landed(step: option<string>)

component App
  on landed
    route_entry

  action show(dest: Location)
    nav = push(nav, dest)

  action route_entry(step: option<string>)
    if step == some("0")
      show(path("paywall"))
    if step == some("1")
      show(path("w1"))
    if step == some("2")
      show(path("w2"))
    if step == some("3")
      show(path("w3"))
    if step == some("4")
      show(path("w4"))

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Screen()
      if e.name == "w1"
        Screen()
      if e.name == "w2"
        Screen()
      if e.name == "w3"
        Screen()
      if e.name == "w4"
        Screen()

component Screen
  view
    text "Hi"
"#;
    let err = check_in_with_packages(&[("main.pr", five_branches)], &[], &[], &[], ExternalPackages::default(), "main")
        .expect_err("5-branch web entry passing default path must be refused");
    assert!(
        err.refusals.iter().any(|r| r.id == "event.web.route_surface"),
        "expected event.web.route_surface, got: {:#?}",
        err.refusals
    );

    // 2. Immediate `change(...)` task triggered by `event web` state write pushing a default
    // route must be refused (`event.web.route_surface`).
    let via_task = r#"
routes nav
  paywall "/paywall"
  quiz "/quiz"  surface="web"

event web landed()

component App
  state started = false

  on landed
    mark_started

  action mark_started
    started = true

  action open_paywall
    nav = push(nav, path("paywall"))

  task boot  when started  needs ui
    change(open_paywall)

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Screen()
      if e.name == "quiz"
        Screen()

component Screen
  view
    text "Hi"
"#;
    let err = check_in_with_packages(&[("main.pr", via_task)], &[], &[], &[], ExternalPackages::default(), "main")
        .expect_err("immediate task supplying default route for event web must be refused");
    assert!(
        err.refusals.iter().any(|r| r.id == "event.web.route_surface"),
        "expected event.web.route_surface, got: {:#?}",
        err.refusals
    );

    // 3. Multi-hop chained change tasks populate `nativeToWebTransitions`.
    let chained_tasks = r#"
routes nav
  paywall "/paywall"
  checkout "/checkout"  surface="web"

event client opened()

component App
  state started = false
  state ready = false

  on opened
    open_paywall

  action open_paywall
    nav = push(nav, path("paywall"))

  action begin_flow
    started = true

  action mark_ready
    ready = true

  action open_checkout
    nav = push(nav, path("checkout"))

  task step1  when started  needs ui
    change(mark_ready)

  task step2  when ready  needs ui
    change(open_checkout)

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(go=begin_flow)
      if e.name == "checkout"
        Screen()

component Paywall
  props
    go: action
  view
    button press=go
      text "Go"

component Screen
  view
    text "Screen"
"#;
    let (_, bundle) = compile_source(chained_tasks, "chained_tasks");
    assert_eq!(bundle.manifest.native_to_web_transitions, vec!["paywall"]);

    // 4. Mutation `then` continuation purchasing an iOS-only product triggers both warnings.
    let mutation_then = r#"
use Product, Purchase, product, purchase, restore from "nux/store"

routes nav
  checkout "/checkout"  surface="web"

event web landed()

component App
  resource annual = product(ios="pro.annual")
  mutation restored: Purchase  then buy
  mutation bought: Purchase

  on landed
    open_checkout

  action open_checkout
    nav = push(nav, path("checkout"))

  action start_restore
    send restored = restore()

  action buy
    send bought = purchase(annual)

  view
    for e in stack(nav) key=e.id
      CheckoutBtn(go=start_restore)

component CheckoutBtn
  props
    go: action
  view
    button press=go
      text "Continue"
"#;
    let (host, _) = compile_source(mutation_then, "mutation_then");
    let ids: Vec<&str> = host.warnings.warnings.iter().map(|w| w.id).collect();
    assert!(
        ids.contains(&"web.product.missing_web_id"),
        "mutation then purchase must emit web.product.missing_web_id: {ids:?}"
    );
    assert!(
        ids.contains(&"web.checkout_slot.missing"),
        "mutation then purchase must emit web.checkout_slot.missing: {ids:?}"
    );
}

#[test]
fn round3_nested_helper_platform_guard_mutation_task_and_state_slot_diagnostics() {
    // 1. Nested helper call `keep(open_default(nav))` from `event web` is refused.
    let nested_helper = r#"
routes nav
  home "/home"
  quiz "/quiz"  surface="web"

event web landed()

fn open_default(r: Router): Router = push(r, path("home"))
fn keep(r: Router): Router = r

component App
  on landed
    start

  action start
    nav = keep(open_default(nav))

  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  view
    text "Hi"
"#;
    let err = check_in_with_packages(&[("main.pr", nested_helper)], &[], &[], &[], ExternalPackages::default(), "main")
        .expect_err("nested helper pushing default route must be refused");
    assert!(
        err.refusals.iter().any(|r| r.id == "event.web.route_surface"),
        "expected event.web.route_surface, got: {:#?}",
        err.refusals
    );

    // 2. Platform-guarded `if device.platform == "ios"` native push in a shared
    // entry action is allowed on hosted web when the web branch opens a web route.
    let guarded_branch = r#"
use device from "nux/app"

routes nav
  home "/home"
  quiz "/quiz"  surface="web"

event web landed()

component App
  on landed
    start

  action start
    if device.platform == "ios"
      nav = push(nav, path("home"))
    else
      nav = push(nav, path("quiz"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Screen()
      if e.name == "quiz"
        Screen()

component Screen
  view
    text "Hi"
"#;
    let ok = check_in_with_packages(&[("main.pr", guarded_branch)], &[], &[], &[], ExternalPackages::default(), "main");
    assert!(ok.is_ok(), "iOS-guarded default branch must not be refused on event web: {ok:?}");

    // 3. Immediate change task triggered by router write (`depth(nav) > 0`) pushing
    // a default route is refused.
    let router_task_bad = r#"
routes nav
  home "/home"
  quiz "/quiz"  surface="web"

event web landed()

component App
  on landed
    start

  action start
    nav = push(nav, path("quiz"))

  action bad_redirect
    nav = push(nav, path("home"))

  task redirect  when depth(nav) > 0  needs ui
    change(bad_redirect)

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Screen()
      if e.name == "quiz"
        Screen()

component Screen
  view
    text "Hi"
"#;
    let err = check_in_with_packages(&[("main.pr", router_task_bad)], &[], &[], &[], ExternalPackages::default(), "main")
        .expect_err("router-triggered change task pushing default route must be refused");
    assert!(
        err.refusals.iter().any(|r| r.id == "event.web.route_surface"),
        "expected event.web.route_surface, got: {:#?}",
        err.refusals
    );

    // 4. Mutation-triggered task opening a `surface="web"` route populates `nativeToWebTransitions`.
    let mutation_task_web = r#"
use Purchase, restore from "nux/store"

routes nav
  paywall "/paywall"
  checkout "/checkout"  surface="web"

event client opened()

component App
  mutation restored: Purchase

  on opened
    open_paywall

  action open_paywall
    nav = push(nav, path("paywall"))

  action start_restore
    send restored = restore()

  action open_checkout
    nav = push(nav, path("checkout"))

  task watch_restore  when pending(restored)  needs ui
    change(open_checkout)

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(go=start_restore)
      if e.name == "checkout"
        Screen()

component Paywall
  props
    go: action
  view
    button press=go
      text "Go"

component Screen
  view
    text "Screen"
"#;
    let (_, bundle) = compile_source(mutation_task_web, "mutation_task_web");
    assert_eq!(bundle.manifest.native_to_web_transitions, vec!["paywall"]);

    // 5. Product routed through root `state` slot warns `web.product.missing_web_id`,
    // and `id="checkout_slot"` placed on a component use (not a real DOM element)
    // still emits `web.checkout_slot.missing`.
    let state_and_use_id = r#"
use Product, Purchase, product, purchase from "nux/store"

routes nav
  checkout "/checkout"  surface="web"

event web landed()

component App
  resource annual = product(ios="pro.annual")
  state chosen: option<Product> = none
  mutation bought: Purchase

  on landed
    open_checkout

  action open_checkout
    chosen = some(annual)
    nav = push(nav, path("checkout"))

  action buy
    match chosen
      case some(p)
        send bought = purchase(p)
      case none
        nav = nav

  view
    for e in stack(nav) key=e.id
      CheckoutPage(buy=buy)

component CheckoutPage
  props
    buy: action
  view
    column
      Placeholder id="checkout_slot"
      button press=buy
        text "Pay"

component Placeholder
  view
    text "Slot wrapper"
"#;
    let (host, _) = compile_source(state_and_use_id, "state_and_use_id");
    let ids: Vec<&str> = host.warnings.warnings.iter().map(|w| w.id).collect();
    assert!(
        ids.contains(&"web.product.missing_web_id"),
        "product stored in root state and purchased must warn: {ids:?}"
    );
    assert!(
        ids.contains(&"web.checkout_slot.missing"),
        "id=\"checkout_slot\" on a component use must not satisfy DOM element check: {ids:?}"
    );
}

#[test]
fn emits_declared_persisted_slots_for_optional_shape_and_map_types() {
    let source = r#"
shape UserProfile
  name: string
  coupon: option<string>

routes nav
  quiz "/"  surface="web"

event web landed()

component PersistedDemo
  state ephemeral = "temp"
  state note: option<string> = none persist
  state profile: UserProfile = UserProfile(name="Ada", coupon=none) persist
  state scores: option<map(enum<"starter", "pro">, option<number>)> = none persist
  state selected_tier: enum<"starter", "pro"> = "starter" persist

  on landed
    open_quiz

  action open_quiz
    nav = push(nav, path("quiz"))

  view
    for e in stack(nav) key=e.id
      Quiz(name=profile.name)

component Quiz
  props
    name: string
  view
    column
      text name
"#;
    let (_, bundle) = compile_source(source, "persisted_slots_demo");
    let slots = &bundle.manifest.declared_persisted_slots;
    assert!(
        !slots.contains_key("ephemeral"),
        "non-persisted slot must be excluded: {slots:?}"
    );
    assert!(
        !slots.contains_key("nav"),
        "router slot must be excluded: {slots:?}"
    );
    assert_eq!(slots.len(), 4, "expected 4 persisted slots: {slots:?}");
    assert_eq!(
        slots.get("note"),
        Some(&primer_web_dom::DeclaredEntryType::Optional(Box::new(
            primer_web_dom::DeclaredEntryType::Text
        )))
    );
    assert_eq!(
        slots.get("profile"),
        Some(&primer_web_dom::DeclaredEntryType::Shape {
            fields: vec![
                ("name".to_owned(), primer_web_dom::DeclaredEntryType::Text),
                (
                    "coupon".to_owned(),
                    primer_web_dom::DeclaredEntryType::Optional(Box::new(
                        primer_web_dom::DeclaredEntryType::Text
                    )),
                ),
            ],
        })
    );
    assert_eq!(
        slots.get("scores"),
        Some(&primer_web_dom::DeclaredEntryType::Optional(Box::new(
            primer_web_dom::DeclaredEntryType::Map {
                key: Box::new(primer_web_dom::DeclaredEntryType::Enum {
                    values: vec!["starter".to_owned(), "pro".to_owned()],
                }),
                value: Box::new(primer_web_dom::DeclaredEntryType::Optional(Box::new(
                    primer_web_dom::DeclaredEntryType::Number
                ))),
            }
        )))
    );
    assert_eq!(
        slots.get("selected_tier"),
        Some(&primer_web_dom::DeclaredEntryType::Enum {
            values: vec!["starter".to_owned(), "pro".to_owned()],
        })
    );

    let json = bundle.manifest.to_json();
    assert!(
        json.contains("\"declaredPersistedSlots\": {\"note\": {\"kind\": \"optional\", \"inner\": {\"kind\": \"text\"}}"),
        "manifest JSON must serialize declaredPersistedSlots:\n{json}"
    );
    assert!(
        bundle.module_js.contains("\"declaredPersistedSlots\":"),
        "bundle.mjs export const manifest must include declaredPersistedSlots"
    );
}
