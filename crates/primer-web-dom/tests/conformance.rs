//! End-to-end conformance tests compiling real Primer `.pr` programs via
//! `primer-compile` -> `PRMP` bytes -> `primer-web-dom` ES module + CSS + manifest.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{Asset, AssetKind, Header, compile_with_scene, compile_with_scene_in};
use primer_plan::{Builder, Plan, Provides, encode_plan};
use primer_web_dom::{CompileOptions, compile_plan, compile_plan_with_options, compile_prmp_bytes, sample_spring_linear_css};

fn header() -> Header<'static> {
    Header {
        app: "nuxie.test",
        experience: "web-dom-conformance",
        version: 1,
    }
}

fn compile_source(files: &[(&str, &str)], root: &str) -> primer_plan::Plan {
    match compile_with_scene(files, root, &header()) {
        Ok((plan, _, _)) => plan,
        Err(refused) => panic!("Primer compile failed:\n{}", refused.text(files)),
    }
}

#[test]
fn counter_and_conditional_compiles_with_zero_wasm() {
    let main_pr = r#"
routes nav
  home "/"

event client opened()

component App
  state count = 0

  derive doubled = count * 2
  derive ratio = count / 0

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action inc
    count = count + 1

  action dec
    count = count - 1

  view
    for e in stack(nav) key=e.id
      Counter(count=count, doubled=doubled, ratio=ratio, inc=inc, dec=dec)

component Counter
  props
    count: number
    doubled: number
    ratio: number
    inc: action
    dec: action

  view
    column id="counter_root" gap=12 padding=16
      text `Count: ${count}` id="count_label"
      text `Doubled: ${doubled}` id="doubled_label"
      text `Ratio: ${ratio}` id="ratio_label"
      if count > 0
        text "Positive" id="pos_badge"
      else
        text "Zero or less" id="zero_badge"
      row gap=8
        button id="inc_btn" press=inc
          text "+"
        button id="dec_btn" press=dec
          text "-"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let prmp = encode_plan(plan.tables()).expect("encode_plan");
    let bundle = compile_prmp_bytes(&prmp).expect("compile_prmp_bytes");

    assert!(!bundle.manifest.has_canvas_islands, "pure-DOM counter must ship 0 WASM");
    assert!(!bundle.manifest.needs_wasm_islands, "pure-DOM counter must ship 0 WASM");
    assert!(bundle.manifest.wasm_island_nodes.is_empty());
    assert_eq!(bundle.manifest.routes, vec!["home"]);

    assert!(!bundle.module_js.contains("import * as rt"), "must not emit bare runtime imports");
    assert!(!bundle.module_js.contains("@nuxie/nux-web-rt"), "must emit zero bare @nuxie/* imports");
    assert!(bundle.module_js.contains("export function createBundle(rt) {"));
    assert!(bundle.module_js.contains("export default createBundle;"));
    assert!(bundle.module_js.contains("Symbol.for(\"nux.web.dom.registry.v1\")"));
    assert!(!bundle.module_js.contains("canvasIsland"), "pure-DOM counter must not import canvasIsland");
    assert!(!bundle.module_js.contains("islandCanvas"), "pure-DOM counter must not import islandCanvas");
    assert!(bundle.module_js.contains("function renderToHtml("));
    assert!(bundle.module_js.contains("function renderDocument("));
    assert!(bundle.module_js.contains("export const stylesCss ="));
    assert_eq!(bundle.manifest.declared_entry_events.len(), 1);
    assert_eq!(bundle.manifest.declared_entry_events[0].name, "opened");
    assert!(bundle.manifest.declared_entry_events[0].params.is_empty());
    assert!(bundle.module_js.contains("when("));
    assert!(bundle.module_js.contains("div("));
    assert!(bundle.module_js.contains("routeStack("));
    assert!(bundle.module_js.contains("\"inc_btn\""));
    assert!(bundle.module_js.contains("\"dec_btn\""));
    assert!(bundle.module_js.contains("Object.assign(Object.create(null)"));
    // [P2-1] `if count > 0` sits before `row` (holding `inc_btn`) via `seat.after`
    let when_pos = bundle.module_js.find("when(").expect("when(");
    let row_pos = bundle.module_js.find("\"inc_btn\"").expect("inc_btn");
    assert!(when_pos < row_pos, "seated `if` region must precede `row` in DOM order");
    assert!(bundle.styles_css.contains("light-dark("));
    assert!(bundle.styles_css.contains("env(safe-area-inset-top"));
    assert!(bundle.styles_css.contains(":active"));
    assert!(bundle.styles_css.contains(".pr-root [hidden]"));

    // Verify `compile_plan` matches `compile_prmp_bytes` bit-for-bit.
    let direct = compile_plan(&plan).expect("compile_plan");
    assert_eq!(direct, bundle);
}

#[test]
fn keyed_for_list_emits_each_and_zero_wasm() {
    let main_pr = r#"
routes nav
  list "/"

event client opened()

shape Todo
  id: string
  title: string

component App
  state items: Todo[] = [Todo(id="a", title="First"), Todo(id="b", title="Second")]

  on opened
    start

  action start
    nav = push(nav, path("list"))

  action swap
    items = [Todo(id="b", title="Second"), Todo(id="a", title="First")]

  view
    for e in stack(nav) key=e.id
      TodoList(items=items, swap=swap)

component TodoList
  props
    items: Todo[]
    swap: action

  view
    column id="list_root"
      button id="swap_btn" press=swap
        text "Swap"
      for item in items key=item.id
        TodoRow(title=item.title)

component TodoRow
  props
    title: string

  view
    row
      text title
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile_plan");

    assert!(!bundle.manifest.needs_wasm_islands);
    assert!(bundle.module_js.contains("each("));
    assert!(bundle.module_js.contains("\"swap_btn\""));
}

#[test]
fn native_form_controls_and_validation_rules_lower_to_semantic_html() {
    let main_pr = r#"
routes nav
  form "/"

event client opened()

shape Signup
  email: string  required  format="email"

component App
  state email = ""
  state subscribed = false
  state volume = 50
  state plan = "starter"

  derive intake = Signup(email=email)
  derive form_ok = valid(intake)
  derive email_err = problem(intake.email)

  on opened
    start

  action start
    nav = push(nav, path("form"))

  action set_email(v: string)
    email = v

  action set_sub(v: boolean)
    subscribed = v

  action set_vol(v: number)
    volume = v

  action set_plan(v: string)
    plan = v

  view
    for e in stack(nav) key=e.id
      FormView(email=email, subscribed=subscribed, volume=volume, plan=plan, ok=form_ok, on_email=set_email, on_sub=set_sub, on_vol=set_vol, on_plan=set_plan)

component FormView
  props
    email: string
    subscribed: boolean
    volume: number
    plan: string
    ok: boolean
    on_email: action(string)
    on_sub: action(boolean)
    on_vol: action(number)
    on_plan: action(string)

  view
    column id="form_root" gap=12
      input id="email_input" type="email" label="Email" maxlength=120 value=email placeholder="you@example.com" change=on_email
      toggle id="sub_toggle" checked=subscribed label="Subscribe" change=on_sub
      slider id="vol_slider" value=volume min=0 max=100 step=5 label="Volume" change=on_vol
      select id="plan_select" value=plan label="Plan" change=on_plan
        option value="starter" label="Starter"
        option value="pro" label="Pro"
      button id="submit_btn" disabled=(not ok) press=on_email(email)
        text (ok ? "Ready" : "Invalid")
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile_plan");

    assert!(!bundle.manifest.needs_wasm_islands);
    assert!(bundle.module_js.contains("h(\"input\""));
    assert!(bundle.module_js.contains("type: \"email\""));
    assert!(bundle.module_js.contains("maxlength: 120"));
    assert!(bundle.module_js.contains("type: \"checkbox\", role: \"switch\""));
    assert!(bundle.module_js.contains("type: \"range\""));
    assert!(bundle.module_js.contains("h(\"select\""));
    assert!(bundle.module_js.contains("h(\"option\""));
    assert!(bundle.module_js.contains("valid("));
    assert!(bundle.module_js.contains("problem("));
    // Ternary `(ok ? "Ready" : "Invalid")` folds inline without `_j` state machine.
    assert!(bundle.module_js.contains("? \"Ready\" : \"Invalid\""));
    assert!(bundle.module_js.contains("format: \"email\""));
    assert!(bundle.styles_css.contains("::placeholder"));
    assert!(bundle.styles_css.contains(":checked"));
    assert!(bundle.styles_css.contains(":disabled"));
}

#[test]
fn input_keyboard_attributes_and_keyboard_env_insets_lower_to_web_dom() {
    let main_pr = r#"
routes nav
  form "/"

event client started()

component App
  state code = ""
  state note = ""

  on started
    open

  action open
    nav = push(nav, path("form"))

  action set_code(v: string)
    code = v

  action set_note(v: string)
    note = v

  view
    for e in stack(nav) key=e.id
      Form(code=code, note=note, set_code=set_code, set_note=set_note)

component Form
  props
    code: string
    note: string
    set_code: action(string)
    set_note: action(string)

  view
    column id="form_root" padding-bottom="calc(env(bottom-inset) + 16)"
      input id="otp" type="tel" label="Code" value=code change=set_code autofocus=true autocomplete="one-time-code" return-key="done" margin-bottom="env(keyboard-inset-height)"
      input id="secret" type="text" label="Note" value=note change=set_note autocomplete="off"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile_plan");

    assert!(bundle.module_js.contains("autofocus: true"), "missing autofocus: {}", bundle.module_js);
    assert!(bundle.module_js.contains("autocomplete: \"one-time-code\""), "missing one-time-code: {}", bundle.module_js);
    assert!(bundle.module_js.contains("autocomplete: \"off\""), "missing explicit autocomplete=off: {}", bundle.module_js);
    assert!(bundle.module_js.contains("enterkeyhint: \"done\""), "missing enterkeyhint: {}", bundle.module_js);
    assert!(bundle.module_js.contains("\"padding-bottom\":"), "missing dynamic padding-bottom: {}", bundle.module_js);
    assert!(bundle.module_js.contains("\"margin-bottom\":"), "missing dynamic margin-bottom: {}", bundle.module_js);
    assert!(bundle.module_js.contains("keyboardInsetHeight"), "missing keyboardInsetHeight env: {}", bundle.module_js);
}

#[test]
fn stillwater_paywall_compiles_cleanly_with_zero_wasm() {
    let paywall_pr = r#"
use Product, Purchase, product, purchase from "nux/store"

routes nav
  paywall "/"
  done "/done"

event client upgrade_tapped()

fn first_month(plan: Product): option<string> = plan.offer_eligible == some(true) and plan.offer == some("pay_as_you_go") and plan.offer_period == some("month") and plan.offer_units == some(1) and plan.offer_periods == some(1) ? plan.offer_price : none
fn free_week(plan: Product): boolean = plan.offer_eligible == some(true) and plan.offer == some("free_trial") and plan.offer_periods == some(1) and ((plan.offer_period == some("week") and plan.offer_units == some(1)) or (plan.offer_period == some("day") and plan.offer_units == some(7)))

component Upgrade
  resource annual_product = product(ios="app.pro.yearly", android="pro:yearly")
  resource monthly_product = product(ios="app.pro.monthly", android="pro:monthly")

  state plan: enum<"annual", "monthly"> = "annual"

  derive chosen = plan == "annual" ? annual_product : monthly_product

  mutation bought: Purchase  then landed

  on upgrade_tapped
    start

  action start
    nav = push(nav, path("paywall"))

  action choose(picked: enum<"annual", "monthly">)
    plan = picked

  action buy
    if not pending(bought)
      send bought = purchase(chosen)

  action landed
    match bought
      case some(bought)
        if bought.status == "completed"
          nav = replace(nav, path("done"))
      case none

  action close
    exit

  action finish
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == "paywall"
        Paywall(yearly=annual_product, month=monthly_product, waiting=pending(bought), select=choose, buy=buy, close=close)  presentation="sheet" swipe="close"
      if e.name == "done"
        Done(close=finish)

component Paywall
  props
    yearly: Product
    month: Product
    waiting: boolean
    select: action(enum<"annual", "monthly">)
    buy: action
    close: action

  view
    column
      text "Choose a plan" id="title"
      button id="annual" press=select("annual")
        text "Yearly"
        text yearly.price id="annual_price"
        if free_week(yearly)
          text "7 days free" id="annual_trial"
      button id="monthly" press=select("monthly")
        text "Monthly"
        text month.price id="monthly_price"
        match first_month(month)
          case some(price)
            text `${price} the first month` id="monthly_offer"
          case none
      button id="buy" press=buy
        text (waiting ? "Waiting for the store." : "Continue")
      button id="close" press=close
        text "Not now"

component Done
  props
    close: action

  view
    column
      text "You are all set."
      button id="close" press=close
        text "Done"
"#;

    let plan = compile_source(&[("main.pr", paywall_pr)], "main");
    let bundle = compile_plan_with_options(&plan, &CompileOptions::default())
    .expect("compile paywall");

    assert!(!bundle.manifest.needs_wasm_islands);
    assert_eq!(bundle.manifest.routes, vec!["paywall", "done"]);
    assert!(!bundle.module_js.contains("import * as rt"));
    assert!(bundle.module_js.contains("res("));
    assert!(bundle.module_js.contains("mut("));
    assert!(bundle.module_js.contains("routerPush("));
    assert!(bundle.module_js.contains("routerReplace("));
    // Primitive `===` fast path + inline ternary folding for `plan == "annual"` and `waiting ? ... : ...`
    assert!(bundle.module_js.contains("slots[1]() === \"annual\""));
    assert!(bundle.module_js.contains("? \"Waiting for the store.\" : \"Continue\""));
    assert!(bundle.module_js.contains("\"annual_price\""));
    assert!(bundle.module_js.contains("\"monthly_offer\""));
    assert!(bundle.module_js.contains("\"buy\""));
    assert!(bundle.module_js.contains("presentation: \"sheet\""));

    // [P1-4] `compile_prmp_bytes` must load & compile real plans with externs/reads/features.
    let prmp = encode_plan(plan.tables()).expect("encode paywall PRMP");
    let from_bytes = compile_prmp_bytes(&prmp).expect("compile_prmp_bytes on paywall");
    assert_eq!(from_bytes, bundle);
}

#[test]
fn canvas_scripted_drawable_marks_needs_wasm_islands_and_emits_lazy_island() {
    let main_pr = r#"
use canvas from "nux/graphics"

routes nav
  aurora "/"

event client opened()

component App
  on opened
    show

  action show
    nav = push(nav, path("aurora"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Aurora(close=close)

component Aurora
  props
    close: action

  state speed = 0.6

  action boost
    speed = 1.4

  view
    column id="aurora_page" gap=16 padding=24
      canvas "scripts/aurora.luau" id="aurora" width=320 height=180 speed=speed
      button id="boost" press=boost
        text "Boost"
      button id="close" press=close
        text "Done"
"#;

    let luau = r#"
type Inputs = { speed: Input<number> }
return function(): Node<Inputs>
  return {
    speed = 0.6,
    init = function(self: Inputs, context: Context): boolean
      return true
    end,
    draw = function(self: Inputs, renderer: Renderer)
    end,
  }
end
"#;

    let files = [("main.pr", main_pr), ("scripts/aurora.luau", luau)];
    let assets: [Asset<'_>; 0] = [];
    let (plan, _, _) = compile_with_scene_in(&files, &assets, &[], "main", &header())
        .unwrap_or_else(|refused| panic!("compile canvas failed:\n{}", refused.text(&files)));

    let bundle = compile_plan(&plan).expect("compile canvas bundle");
    assert!(bundle.manifest.has_canvas_islands, "canvas flow must flag hasCanvasIslands");
    assert!(bundle.manifest.needs_wasm_islands, "canvas flow must flag needsWasmIslands");
    assert_eq!(bundle.manifest.wasm_island_nodes.len(), 1);
    let node = &bundle.manifest.wasm_island_nodes[0];
    assert_eq!(node.id, "aurora");
    assert_eq!(node.kind, "canvas");
    assert_eq!(node.script.as_deref(), Some("scripts/aurora.luau"));
    assert_eq!(node.asset.as_deref(), Some("scripts/aurora.luau"));
    assert_eq!(node.width, Some(320.0));
    assert_eq!(node.height, Some(180.0));
    assert!(bundle.module_js.contains("canvasIsland("));
    assert!(bundle.module_js.contains("\"speed\": () => (own[0]())"));
    assert!(bundle.manifest.to_json().contains("\"hasCanvasIslands\": true"));
    assert!(bundle.manifest.to_json().contains("\"needsWasmIslands\": true"));
}

#[test]
fn map_and_filter_do_not_redeclare_bound_param_or_shadow_outer_locals() {
    let mut b = Builder::new("nuxie.test", "map-filter", 1);
    let num = b.number();
    let num_list = b.list(num);
    let offset_slot = b.slot("offset", num, |e| {
        e.number(10.0);
    });
    let nums_slot = b.slot("nums", num_list, |e| {
        e.number(1.0);
        e.number(2.0);
        e.number(3.0);
        e.number(4.0);
        e.list(4);
    });
    b.derive("filtered_mapped", num_list, |e| {
        let l0 = e.local();
        let l1 = e.local();
        let l2 = e.local();
        // Store offset into outer local 0, then filter with item in local 1, then map with item in local 1 using inner local 2.
        e.slot(offset_slot);
        e.set_local(l0);
        e.slot(nums_slot);
        e.filter(l1, |e| {
            e.get_local(l1);
            e.number(2.0);
            e.remainder();
            e.number(0.0);
            e.equal();
        });
        e.map(l1, |e| {
            e.get_local(l1);
            e.get_local(l0);
            e.add();
            e.set_local(l2);
            e.get_local(l2);
        });
    });

    let plan = Plan::load(b.finish(), &Provides::nothing()).expect("load map_filter plan");
    let bundle = compile_plan(&plan).expect("compile map_filter");
    assert!(bundle.module_js.contains(".filter((_l1) => {"));
    assert!(bundle.module_js.contains(".map((_l1) => {"));
    // Bound parameter `_l1` and outer local `_l0` must NOT be redeclared inside callbacks.
    assert!(!bundle.module_js.contains("(_l1) => {\n  let _l1"), "must not redeclare callback param");
    assert!(!bundle.module_js.contains("(_l1) => {\n  let _l0"), "must not shadow outer local");
    assert!(bundle.module_js.contains("let _l2;"), "new inner local should be declared");
    // Primitive `=== 0` fast path used inside filter predicate!
    assert!(bundle.module_js.contains("=== _s1") || bundle.module_js.contains("=== 0"));
}

#[test]
fn deep_stack_declares_all_slots_past_64() {
    let mut b = Builder::new("nuxie.test", "deep-stack", 1);
    let num = b.number();
    let num_list = b.list(num);
    let list_slot = b.slot("big", num_list, |e| {
        e.list(0);
    });
    // Actions lower through `lower_region`; push 70 items to exercise uncapped stack slots.
    b.action("fill_big", &[], &[list_slot], |e| {
        for i in 0..70 {
            e.number(f64::from(i));
        }
        e.list(70);
        e.store(list_slot);
    });

    let plan = Plan::load(b.finish(), &Provides::nothing()).expect("load deep_stack plan");
    let bundle = compile_plan(&plan).expect("compile deep_stack");
    assert!(bundle.module_js.contains("_s69"), "stack slots above 64 must be declared");
}

#[test]
fn long_strings_are_pooled_into_module_constants() {
    let long_copy = "Subscriptions renew automatically unless canceled at least 24 hours before the end of the current billing period.";
    assert!(long_copy.len() >= 64);

    let mut b = Builder::new("nuxie.test", "string-pool", 1);
    let text_ty = b.text();
    let bool_ty = b.boolean();
    let flag = b.slot("flag", bool_ty, |e| {
        e.boolean(true);
    });
    b.derive("copy_a", text_ty, |e| {
        e.if_else(
            |e| {
                e.slot(flag);
            },
            |e| {
                e.text(long_copy);
            },
            |e| {
                e.text(long_copy);
            },
        );
    });

    let plan = Plan::load(b.finish(), &Provides::nothing()).expect("load string_pool plan");
    let bundle = compile_plan(&plan).expect("compile string_pool");
    assert!(bundle.module_js.contains("const _str0 = "), "long string must be pooled");
    assert!(bundle.module_js.contains("(_str0 : _str0)") || bundle.module_js.contains("? _str0 : _str0"), "both uses must reference _str0");
    assert_eq!(bundle.module_js.matches(long_copy).count(), 1, "pooled string literal emitted only once");
}

#[test]
fn spring_solver_handles_all_three_damping_regimes() {
    // 1. Underdamped (zeta < 1): overshoots past 1.0
    let (under_css, under_ms) = sample_spring_linear_css(0.35, 300.0, 14.0, 1.0);
    assert!(under_css.starts_with("linear(0, "));
    assert!(under_css.ends_with(", 1)"));
    assert!(under_css.contains('%'), "stops should include percentage offsets");
    assert!(under_ms > 100.0 && under_ms < 5000.0, "realistic settle duration: {under_ms}");
    let has_overshoot = under_css
        .split([',', ' ', '(', ')'])
        .filter_map(|tok| tok.parse::<f64>().ok())
        .any(|v| v > 1.02);
    assert!(has_overshoot, "underdamped spring must overshoot 1.0: {under_css}");

    // 2. Critically damped (zeta == 1.0): stiffness=100, mass=1 => critical damping = 2*sqrt(100)=20
    let (crit_css, crit_ms) = sample_spring_linear_css(0.0, 100.0, 20.0, 1.0);
    assert!(crit_css.starts_with("linear(0, "));
    assert!(crit_css.ends_with(", 1)"));
    assert!(crit_ms > 100.0 && crit_ms < 5000.0);
    let crit_overshoot = crit_css
        .split([',', ' ', '(', ')'])
        .filter_map(|tok| tok.parse::<f64>().ok())
        .any(|v| v > 1.001);
    assert!(!crit_overshoot, "critically damped spring must not overshoot: {crit_css}");

    // 3. Overdamped (zeta > 1) and near-critical overdamped (zeta = 1.0005, exercises exp_m1 stability)
    let (over_css, over_ms) = sample_spring_linear_css(0.0, 100.0, 40.0, 1.0);
    assert!(over_css.starts_with("linear(0, "));
    assert!(over_css.ends_with(", 1)"));
    assert!(over_ms > crit_ms, "overdamped spring ({over_ms}ms) settles slower than critical ({crit_ms}ms)");
    let (near_css, near_ms) = sample_spring_linear_css(0.0, 100.0, 20.01, 1.0);
    assert!(near_css.starts_with("linear(0, "));
    assert!(!near_css.contains("NaN") && !near_css.contains("Infinity"));
    assert!((near_ms - crit_ms).abs() < 80.0, "near-critical overdamped ({near_ms}ms) must match critical ({crit_ms}ms) smoothly");
}

#[test]
fn progress_element_lowers_to_aria_progressbar_with_reactive_fill() {
    let main_pr = r#"
routes nav
  home "/"

event client opened()

component App
  state step = 2

  on opened
    start

  action start
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      StepBar(step=step)

component StepBar
  props
    step: number

  view
    column gap=8
      progress id="setup_progress" value=step max=4 label="Setup progress"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let prmp = encode_plan(plan.tables()).expect("encode_plan");
    let bundle = compile_prmp_bytes(&prmp).expect("compile_prmp_bytes");

    assert!(bundle.module_js.contains("role: \"progressbar\""), "must emit role=progressbar: {}", bundle.module_js);
    assert!(bundle.module_js.contains("\"aria-valuemin\": \"0\""));
    assert!(bundle.module_js.contains("\"aria-valuemax\": \"100\""));
    assert!(bundle.module_js.contains("\"aria-valuenow\": () =>"));
    assert!(bundle.module_js.contains("\"aria-valuetext\": () =>"));
    assert!(bundle.module_js.contains("pr-progress-fill"));
    assert!(bundle.module_js.contains("+ \"%\""));
    assert!(bundle.styles_css.contains(".pr-progress "));
    assert!(bundle.styles_css.contains(".pr-progress-fill "));
}

#[test]
fn shaders_effects_paints_and_model3d_emit_canvas_islands() {
    let aurora_wgsl = r#"
struct Inputs {
    /// default=0.6 range=0..3
    speed: f32,
    /// color default=#3399ff
    tint: vec4<f32>,
    /// bool default=true
    active: u32,
    offset: vec2<f32>,
};

@group(1) @binding(0) var<uniform> input: Inputs;
@group(1) @binding(1) var art: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let n = nux_noise2d(in.uv * 4.0 + input.offset + vec2<f32>(nux.time * input.speed, 0.0));
    let tex = textureSample(art, art_sampler, in.uv);
    let glow = select(0.25, 1.0, input.active != 0u);
    return vec4<f32>(mix(tex.rgb, input.tint.rgb, n * glow), 1.0);
}
"#;
    let peel_wgsl = r#"
struct Inputs {
    /// default=0.0 range=0..1
    progress: f32,
};

@group(1) @binding(0) var<uniform> input: Inputs;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let base = textureSample(nux_layer, nux_sampler, in.uv);
    return vec4<f32>(base.rgb * (1.0 - input.progress * 0.5), base.a);
}
"#;
    let foil_wgsl = r#"
struct Inputs {
    /// default=0.5 range=0..1
    shimmer: f32,
};

@group(1) @binding(0) var<uniform> input: Inputs;

fn paint(p: NuxPaint) -> vec4<f32> {
    let band = 0.5 + 0.5 * sin(p.uv.x * 12.0 + nux.time);
    return vec4<f32>(band * input.shimmer, 0.7, 1.0, 1.0);
}
"#;
    let main_pr = r#"use shader, shader-effect, shader-paint, model3d from "nux/graphics"

theme
  accent = "light-dark(#2288cc, #cc8822)"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state speed = 1.2
  state tear = 0.4
  state tilt = 12
  state active = true
  view
    column width=320 height=640
      shader "shaders/aurora.wgsl" id="aurora_shader" width=320 height=180 speed=speed tint="accent" active=active offset="0.25, 0.75" art="assets/hero.png"
      column id="card" width=240 height=120
        shader-paint "shaders/foil.wgsl" opacity=0.9 shimmer=0.8
        text "Pro Tier"
      shader-effect "shaders/peel.wgsl" target="card" pad=32 progress=tear
      model3d "assets/trophy.glb" id="trophy" width=200 height=200 yaw=30 pitch=tilt orbit="drag"
"#;

    let files = [
        ("main.pr", main_pr),
        ("shaders/aurora.wgsl", aurora_wgsl),
        ("shaders/peel.wgsl", peel_wgsl),
        ("shaders/foil.wgsl", foil_wgsl),
    ];
    let assets = [
        Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 256, height: 256 }, bytes: 1024 },
        Asset { path: "assets/trophy.glb", kind: AssetKind::Model3d, bytes: 4096 },
    ];
    let (plan, _, _) = compile_with_scene_in(&files, &assets, &[], "main", &header())
        .unwrap_or_else(|refused| panic!("compile shaders/model3d failed:\n{}", refused.text(&files)));

    let bundle = compile_plan(&plan).expect("compile shaders/model3d bundle");
    assert!(bundle.manifest.has_canvas_islands);
    assert!(bundle.manifest.needs_wasm_islands);
    let kinds: Vec<&str> = bundle.manifest.wasm_island_nodes.iter().map(|n| n.kind.as_str()).collect();
    assert!(kinds.contains(&"shader"), "expected shader island in {kinds:?}");
    assert!(kinds.contains(&"model3d"), "expected model3d island in {kinds:?}");
    assert!(
        kinds.contains(&"shader-effect") || kinds.contains(&"shader-paint"),
        "expected shader-effect or shader-paint island in {kinds:?}"
    );
    assert!(bundle.module_js.contains("canvasIsland("));
    assert!(bundle.module_js.contains("kind: \"shader\""));
    assert!(bundle.module_js.contains("kind: \"model3d\""));
    assert!(bundle.module_js.contains("shaders/aurora.wgsl"));
    assert!(bundle.module_js.contains("assets/trophy.glb"));
}

#[test]
fn reactive_shader_media_texture_emits_dynamic_input_and_manifests_choices() {
    let media_pr = r#"use picture, Picture from "nuxie/media"

source mood_sky(mood: enum<"day", "night">): Picture  needs server
  let sky = picture(model="xai/grok-imagine-image-2.0", prompt=`${mood == "day" ? "day" : "night"}`)
  sky
"#;
    let main_pr = r#"use mood_sky from "media"
use shader from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  state mood: enum<"day", "night"> = "day"
  resource sky = mood_sky(mood=mood)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action toggle
    mood = mood == "day" ? "night" : "day"

  view
    for e in stack(nav) key=e.id
      Home(art=sky.address, toggle=toggle)

component Home
  props
    art: string
    toggle: action

  view
    column
      shader "shaders/sky.wgsl" id="sky_box" width=240 height=120 art=art
      button id="flip" press=toggle
        text "Flip"
"#;
    let sky_wgsl = r#"
@group(1) @binding(1) var art: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(art, art_sampler, in.uv).rgb, 1.0);
}
"#;
    let files = [
        ("main.pr", main_pr),
        ("media.pr", media_pr),
        ("shaders/sky.wgsl", sky_wgsl),
    ];
    let (plan, _, _) = compile_with_scene_in(&files, &[], &[], "main", &header())
        .unwrap_or_else(|refused| panic!("compile reactive shader media failed:\n{}", refused.text(&files)));
    let bundle = compile_plan(&plan).expect("compile reactive shader media bundle");
    assert!(bundle.manifest.has_canvas_islands);
    assert!(
        bundle.manifest.assets.iter().any(|a| a == "media/sky/day/sky")
            && bundle.manifest.assets.iter().any(|a| a == "media/sky/night/sky"),
        "expected both reactive media choices in web-dom manifest: {:?}",
        bundle.manifest.assets
    );
    assert!(
        bundle.module_js.contains("\"art\": () => ("),
        "expected reactive art getter in web-dom module:\n{}",
        bundle.module_js
    );
}

#[test]
fn reactive_shader_video_and_shared_input_name_collect_all_manifest_assets() {
    let media_pr = r#"use picture, Picture, video, Video from "nuxie/media"

source mood_sky(mood: enum<"day", "night">): Picture  needs server
  let sky = picture(model="xai/grok-imagine-image-2.0", prompt=`${mood == "day" ? "day" : "night"}`)
  sky

source mood_reel(mood: enum<"day", "night">): Video  needs server
  let clip = video(model="xai/grok-imagine-video", prompt=`${mood == "day" ? "day" : "night"}`)
  clip
"#;
    let main_pr = r#"use mood_sky, mood_reel from "media"
use shader, shader-effect, shader-paint from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  state mood: enum<"day", "night"> = "day"
  resource sky = mood_sky(mood=mood)
  resource reel = mood_reel(mood=mood)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action toggle
    mood = mood == "day" ? "night" : "day"

  view
    for e in stack(nav) key=e.id
      Home(sky=sky.address, clip=reel.address, toggle=toggle)

component Home
  props
    sky: string
    clip: string
    toggle: action

  view
    column
      shader "shaders/reel.wgsl" id="reel_box" width=240 height=120 reel=clip
      box id="card" width=240 height=80
        shader-paint "shaders/paint_static.wgsl" tex="assets/static.png"
        text "Ready"
      shader-effect "shaders/fx_reactive.wgsl" target="card" tex=sky
      button id="flip" press=toggle
        text "Flip"
"#;
    let reel_wgsl = r#"
@group(1) @binding(1) var reel: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(reel, reel_sampler, in.uv).rgb, 1.0);
}
"#;
    let paint_static_wgsl = r#"
@group(1) @binding(1) var tex: texture_2d<f32>;

fn paint(p: NuxPaint) -> vec4<f32> {
    return vec4<f32>(textureSample(tex, tex_sampler, p.uv).rgb, 1.0);
}
"#;
    let fx_reactive_wgsl = r#"
@group(1) @binding(1) var tex: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let base = textureSample(nux_layer, nux_sampler, in.uv);
    let m = textureSample(tex, tex_sampler, in.uv).r;
    return vec4<f32>(base.rgb * m, base.a * m);
}
"#;
    let files = [
        ("main.pr", main_pr),
        ("media.pr", media_pr),
        ("shaders/reel.wgsl", reel_wgsl),
        ("shaders/paint_static.wgsl", paint_static_wgsl),
        ("shaders/fx_reactive.wgsl", fx_reactive_wgsl),
    ];
    let assets = [
        Asset { path: "assets/static.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
    ];
    let (plan, _, _) = compile_with_scene_in(&files, &assets, &[], "main", &header())
        .unwrap_or_else(|refused| panic!("compile failed:\n{}", refused.text(&files)));
    let bundle = compile_plan(&plan).expect("compile bundle");

    assert!(
        bundle.manifest.assets.iter().any(|a| a == "media/reel/day/clip.mp4")
            && bundle.manifest.assets.iter().any(|a| a == "media/reel/night/clip.mp4"),
        "expected both reactive video choices in web-dom manifest: {:?}",
        bundle.manifest.assets
    );
    assert!(
        bundle.module_js.contains("\"reel\": () => ("),
        "expected reactive reel getter in web-dom module:\n{}",
        bundle.module_js
    );
    // Even though static `shader-paint` and reactive `shader-effect` on `card` share
    // texture input name `tex`, pass 1 must collect both static AND reactive picture choices.
    assert!(
        bundle.manifest.assets.iter().any(|a| a == "assets/static.png")
            && bundle.manifest.assets.iter().any(|a| a == "media/sky/day/sky")
            && bundle.manifest.assets.iter().any(|a| a == "media/sky/night/sky"),
        "expected static paint picture and both reactive effect picture choices in web-dom manifest: {:?}",
        bundle.manifest.assets
    );
}

#[test]
fn scene3d_emits_canvas_island_with_model3d_material3d_and_trigger_inputs() {
    let holo_wgsl = r#"/// @material3d
struct Inputs {
    /// default=1.0 range=0..4
    pulse: f32,
}
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    var mat = nux_pbr_default(f);
    mat.emissive = vec3<f32>(0.2, 0.5, 1.0) * input.pulse;
    return mat;
}
"#;
    let luau_mat_wgsl = r#"fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    return nux_pbr_default(f);
}
"#;
    let glow_wgsl = r#"@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_sampler, in.uv);
}
"#;
    let scene_luau = r#"
type Inputs = {
    trophy: Input<Model3d>,
    holo: Input<Material3d>,
    burst: Input<Trigger>,
}
return function(scene: Scene3D<Inputs>)
    scene:model("assets/extra.glb")
    scene:material("shaders/extra.wgsl")
    scene:image("assets/extra.png")
    return {}
end
"#;
    let main_pr = r#"use scene3d, shader-effect from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state pulse = 0
  state env_name = "neon"
  view
    column width=360 height=480
      scene3d "scripts/arena.luau" id="arena" width=320 height=240 environment=env_name tone-mapping="aces" shadow="directional" reduce-motion="pause" exposure=1.5 trophy="assets/trophy.glb" holo="shaders/holo.wgsl" burst=pulse
        shader-effect "shaders/glow.wgsl"
"#;

    let files = [
        ("main.pr", main_pr),
        ("scripts/arena.luau", scene_luau),
        ("shaders/holo.wgsl", holo_wgsl),
        ("shaders/extra.wgsl", luau_mat_wgsl),
        ("shaders/glow.wgsl", glow_wgsl),
    ];
    let assets = [
        Asset { path: "assets/trophy.glb", kind: AssetKind::Model3d, bytes: 4096 },
        Asset { path: "assets/extra.glb", kind: AssetKind::Model3d, bytes: 2048 },
        Asset { path: "assets/extra.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 512 },
    ];
    let (plan, _, _) = compile_with_scene_in(&files, &assets, &[], "main", &header())
        .unwrap_or_else(|refused| panic!("compile scene3d failed:\n{}", refused.text(&files)));

    let bundle = compile_plan(&plan).expect("compile scene3d bundle");
    assert!(bundle.manifest.has_canvas_islands);
    assert!(bundle.manifest.needs_wasm_islands);
    assert_eq!(bundle.manifest.wasm_island_nodes.len(), 1);
    assert_eq!(bundle.manifest.wasm_island_nodes[0].kind, "scene3d", "nested shader-effect must preserve scene3d island");
    assert!(bundle.manifest.assets.contains(&"assets/trophy.glb".to_owned()));
    assert!(bundle.manifest.assets.contains(&"shaders/holo.wgsl".to_owned()));
    assert!(bundle.manifest.assets.contains(&"assets/extra.glb".to_owned()), "Luau-only model must be in manifest: {:?}", bundle.manifest.assets);
    assert!(bundle.manifest.assets.contains(&"shaders/extra.wgsl".to_owned()), "Luau-only material must be in manifest: {:?}", bundle.manifest.assets);
    assert!(bundle.manifest.assets.contains(&"assets/extra.png".to_owned()), "Luau-only image must be in manifest: {:?}", bundle.manifest.assets);
    assert!(bundle.manifest.assets.contains(&"shaders/glow.wgsl".to_owned()), "attached shader-effect must be in manifest: {:?}", bundle.manifest.assets);
    assert!(bundle.module_js.contains("kind: \"scene3d\""), "js:\n{}", bundle.module_js);
    assert!(bundle.module_js.contains("\"trophy\": () => \"assets/trophy.glb\""), "js:\n{}", bundle.module_js);
    assert!(bundle.module_js.contains("\"holo\": () => \"shaders/holo.wgsl\""), "js:\n{}", bundle.module_js);
    assert!(bundle.module_js.contains("\"burst\": () =>"), "js:\n{}", bundle.module_js);
    assert!(bundle.module_js.contains("\"environment\": () => (() => {"), "reactive environment must normalize numeric presets to strings:\n{}", bundle.module_js);
    assert!(bundle.module_js.contains("\"studio\", \"warm\", \"cool\", \"dark\", \"sunset\", \"neon\""), "js:\n{}", bundle.module_js);
    assert!(bundle.module_js.contains("\"tone-mapping\": () => \"aces\""), "js:\n{}", bundle.module_js);
    assert!(bundle.module_js.contains("\"shadow\": () => \"directional\""), "js:\n{}", bundle.module_js);
    assert!(bundle.module_js.contains("\"reduce-motion\": () => \"pause\""), "js:\n{}", bundle.module_js);
    assert!(bundle.module_js.contains("\"exposure\": () => 1.5"), "js:\n{}", bundle.module_js);
    assert!(bundle.module_js.contains("\"shader-effect\": () => \"shaders/glow.wgsl\""), "js:\n{}", bundle.module_js);
}

#[test]
fn complex_blended_animator_routes_component_to_canvas_island() {
    let main_pr = r#"
keyframes idle
  "pip"
    0ms opacity=1
    400ms opacity=0.8

keyframes cheer
  "pip"
    0ms opacity=0.8
    200ms opacity=0.4

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      MascotPage(close=close)

component MascotPage
  props
    close: action
  state busy = true
  state cheers = 0

  action cheered
    cheers = cheers + 1

  animator
    layer pip
      entry
        to idle
      state idle animation="idle infinite alternate"
        to cheer when=(not busy) duration=150ms
      state cheer animation="cheer" entered=cheered
        to idle when=busy exit-time=50%

  view
    column id="mascot_root" width=320 height=240
      text "Pip" id="pip"
      button press=close
        text "Close"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile complex animator");
    assert!(bundle.manifest.has_canvas_islands, "cross-fade/exit-time animator must flag hasCanvasIslands");
    assert!(
        bundle.manifest.wasm_island_nodes.iter().any(|n| n.kind == "animator"),
        "expected animator island node: {:?}",
        bundle.manifest.wasm_island_nodes
    );
    assert!(bundle.module_js.contains("canvasIsland("));
    assert!(bundle.module_js.contains("kind: \"animator\""));
}

#[test]
fn unsupported_follow_animation_returns_typed_unsupported_error() {
    let main_pr = r#"
keyframes grow
  0% font-size=16
  100% font-size=24

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      FollowPage(close=close)

component FollowPage
  props
    close: action
  view
    column
      box swiperight=close -primer-drag-timeline="--drag x"
        text "Card"
      text "Dragging" animation="grow linear" animation-timeline="--drag"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    assert!(
        !plan.tables().follows.is_empty(),
        "fixture must emit at least one follow row"
    );

    let err = compile_plan(&plan).expect_err("follow animation must return WebDomError::Unsupported");
    match err {
        primer_web_dom::WebDomError::Unsupported(reason) => {
            assert!(
                reason.contains("follow animations"),
                "unexpected unsupported reason: {reason}"
            );
        }
        other => panic!("expected WebDomError::Unsupported, got {other:?}"),
    }

    let prmp = encode_plan(plan.tables()).expect("encode_plan");
    let prmp_err =
        compile_prmp_bytes(&prmp).expect_err("compile_prmp_bytes must preserve Unsupported");
    assert!(
        matches!(prmp_err, primer_web_dom::WebDomError::Unsupported(_)),
        "expected WebDomError::Unsupported from compile_prmp_bytes, got {prmp_err:?}"
    );
}

#[test]
fn unsupported_swipe_handler_without_follow_returns_typed_unsupported_error() {
    let main_pr = r#"
routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      SwipeCard(close=close)

component SwipeCard
  props
    close: action
  view
    column
      box swiperight=close
        text "Swipe me"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    assert!(
        plan.tables().follows.is_empty(),
        "fixture must not rely on follow rows"
    );

    let err = compile_plan(&plan).expect_err("standalone swiperight must return Unsupported");
    match err {
        primer_web_dom::WebDomError::Unsupported(reason) => {
            assert!(
                reason.contains("swiperight"),
                "expected swiperight in unsupported reason, got: {reason}"
            );
        }
        other => panic!("expected WebDomError::Unsupported, got {other:?}"),
    }
}

#[test]
fn unsupported_media_press_and_animationend_return_typed_unsupported_error() {
    let media_press_pr = r#"
routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      HeroCard(close=close)

component HeroCard
  props
    close: action
  view
    column
      image "assets/hero.png" width=120 height=80 press=close
"#;
    let assets = [Asset {
        path: "assets/hero.png",
        kind: AssetKind::Picture {
            width: 120,
            height: 80,
        },
        bytes: 512,
    }];
    let (media_plan, _, _) =
        compile_with_scene_in(&[("main.pr", media_press_pr)], &assets, &[], "main", &header())
            .expect("compile media press fixture");
    let media_err =
        compile_plan(&media_plan).expect_err("image press handler must return Unsupported");
    assert!(
        matches!(media_err, primer_web_dom::WebDomError::Unsupported(_)),
        "expected WebDomError::Unsupported for image press, got {media_err:?}"
    );

    let anim_end_pr = r#"
keyframes fade
  0% opacity=0
  100% opacity=1

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      AnimCard(close=close)

component AnimCard
  props
    close: action
  view
    column
      text "Hello" animation="fade 200ms" animationend=close
"#;
    let anim_plan = compile_source(&[("main.pr", anim_end_pr)], "main");
    let anim_err =
        compile_plan(&anim_plan).expect_err("animationend handler must return Unsupported");
    match anim_err {
        primer_web_dom::WebDomError::Unsupported(reason) => {
            assert!(
                reason.contains("engine event"),
                "expected engine event in unsupported reason, got: {reason}"
            );
        }
        other => panic!("expected WebDomError::Unsupported for animationend, got {other:?}"),
    }

    let svg_press_pr = r##"
routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      SvgCard(close=close)

component SvgCard
  props
    close: action
  view
    column
      svg viewBox="0 0 24 24" width=24 height=24 press=close
        path d="M0 0 L24 24" stroke=#ffffff
"##;
    let svg_plan = compile_source(&[("main.pr", svg_press_pr)], "main");
    let svg_err =
        compile_plan(&svg_plan).expect_err("svg press handler must return Unsupported");
    assert!(
        matches!(svg_err, primer_web_dom::WebDomError::Unsupported(_)),
        "expected WebDomError::Unsupported for svg press, got {svg_err:?}"
    );

    // Phase 4c: `presentation="custom"`, `presentation-timing=`, `presentationend=`,
    // dynamic `shared-element=`, `animation-timeline="-primer-presentation"`, and in-page
    // `-primer-exit-animation=` all compile cleanly to AOT web DOM.
    let custom_pres_pr = r##"
routes nav
  first "/"
  second "/second"

event client opened()

keyframes fade_in
  0% opacity=0
  100% opacity=1

keyframes fade_out
  0% opacity=1
  100% opacity=0

component App
  state landed = 0
  state picked = "card-1"
  on opened
    start
  action start
    nav = push(nav, path("first"))
  action go_back
    nav = back(nav)
  action on_landed
    landed = landed + 1
  view
    for e in stack(nav) key=e.id
      if e.name == "first"
        First(picked=picked) presentation="cover"
      if e.name == "second"
        Second(picked=picked, back=go_back) presentation="custom" presentation-timing="320ms -primer-spring(0.25) / 200ms ease-in" swipe="back_btn down" presentationend=on_landed

component First
  props
    picked: string
  state show_chip = true
  view
    column
      box shared-element=`hero-${picked}` width=120 height=80 background-color="#2255dd"
      if show_chip
        box width=40 height=20 -primer-exit-animation="fade_out 180ms ease-in"
          text "Chip"

component Second
  props
    picked: string
    back: action
  view
    column
      box shared-element=`hero-${picked}` width=300 height=180 background-color="#2255dd"
      box width=100 height=30 animation="fade_in" animation-timeline="-primer-presentation"
      button id="back_btn" press=back
        text "Back"
"##;
    let custom_plan = compile_source(&[("main.pr", custom_pres_pr)], "main");
    let custom_bundle =
        compile_plan(&custom_plan).expect("custom presentation + presentationend + shared-element must compile to AOT web DOM");
    assert!(custom_bundle.module_js.contains("presentation: \"custom\""));
    assert!(custom_bundle.module_js.contains("swipeMode: \"down\""));
    assert!(custom_bundle.module_js.contains("presentationEnd:"));
    assert!(custom_bundle.module_js.contains("onPresentationEnd:"));
    assert!(custom_bundle.module_js.contains("spring-bounce"));
    assert!(custom_bundle.module_js.contains("\"data-shared-element\":"));
    assert!(custom_bundle.module_js.contains("\"data-pr-pres-kf\": \"pr-kf-f0\""));
    assert!(custom_bundle.module_js.contains("\"data-pr-exit-kf\": \"pr-kf-x0\""));
    assert!(custom_bundle.styles_css.contains("@keyframes pr-kf-x0"));
    assert!(custom_bundle.styles_css.contains("@keyframes pr-kf-f0"));
}

#[test]
fn e_presented_and_generalized_presentationend_emit_reactive_settled_entries_js() {
    // Route using `e.presented` WITHOUT `presentationend=` must still wire `onPresentationEnd` + `settledEntries`.
    let bare_pr = r##"routes nav
  pack "/"

event client opened()

component App
  state reduced = false
  on opened
    begin
  action begin
    nav = push(nav, path("pack"))
  view
    for e in stack(nav) key=e.id
      if e.name == "pack"
        Pack(presented=e.presented, active=(e.presented and not reduced)) presentation="cover"

component Pack
  props
    presented: boolean
    active: boolean
  view
    column
      if presented
        text "live"
      else
        text "rising"
      if active
        text "active"
"##;
    let bare_plan = compile_source(&[("main.pr", bare_pr)], "main");
    let bare_bundle = compile_plan(&bare_plan).expect("e.presented without presentationend= compiles to web DOM");
    assert!(bare_bundle.module_js.contains("const settledEntries ="));
    assert!(bare_bundle.module_js.contains("const isEntryPresented ="));
    assert!(bare_bundle.module_js.contains("const markEntryPresented ="));
    assert!(bare_bundle.module_js.contains("isEntryPresented("));
    assert!(bare_bundle.module_js.contains("routerEntries("));
    assert!(bare_bundle.module_js.contains("onPresentationEnd: (entry, route) => { markEntryPresented(entry);"));
    assert!(!bare_bundle.module_js.contains("route.presentationEnd"));

    // Route combining BOTH `e.presented` AND `presentationend=` on native `"cover"`.
    let both_pr = bare_pr
        .replace(
            "  action begin\n    nav = push(nav, path(\"pack\"))",
            "  state chimes = 0\n  action begin\n    nav = push(nav, path(\"pack\"))\n  action play_chime\n    chimes = chimes + 1",
        )
        .replace(
            "presentation=\"cover\"",
            "presentation=\"cover\" presentationend=play_chime",
        );
    let both_plan = compile_source(&[("main.pr", &both_pr)], "main");
    let both_bundle = compile_plan(&both_plan).expect("e.presented + presentationend= on cover compiles to web DOM");
    assert!(both_bundle.module_js.contains("markEntryPresented(entry); if (typeof route.presentationEnd === \"number\""));
    assert!(both_bundle.module_js.contains("presentationEnd:"));
}

fn compile_app_source(source: &str, host_modules: &[&str]) -> primer_web_dom::WebDomBundle {
    let opts = primer_compile::CheckOptions {
        catalog: primer_compile::CatalogSpec::STANDALONE,
        budget: primer_plan::AdmissionBudget::Desktop,
        host_features: primer_compile::HostFeatures {
            allow_hatches: true,
            allow_host_modules: !host_modules.is_empty(),
            host_modules,
        },
        ..primer_compile::CheckOptions::default()
    };
    let checked = primer_compile::check_with_options(&[("main.pr", source)], opts, "main.pr")
        .unwrap_or_else(|e| panic!("check failed:\n{}", e.text(&[("main.pr", source)])));
    let plan = primer_compile::emit(&checked, &header())
        .unwrap_or_else(|e| panic!("emit failed:\n{}", e.text(&[("main.pr", source)])));
    let prmp = encode_plan(plan.tables()).expect("encode_plan");
    primer_web_dom::compile_prmp_bytes_for_budget_with_options(
        &prmp,
        primer_plan::AdmissionBudget::Desktop,
        &CompileOptions {
            allow_host_features: true,
            ..CompileOptions::default()
        },
    )
    .expect("compile_prmp_bytes_for_budget_with_options")
}

#[test]
fn app_profile_lowers_desktop_styles_pseudo_parts_and_inset_shadow() {
    let source = r#"
routes nav
  home "/"

event client opened()

theme
  surface = #18181b
  surfaceHover = #27272a
  accent = #6366f1
  ink = #f4f4f5
  border = #3f3f46

style PillBase
  background-color="surface"
  border-width=1
  border-style="solid"
  border-color="border"
  cursor="pointer"
  backdrop-filter="blur(12px)"
  font-variant-numeric="tabular-nums"
  box-shadow="inset 0 1 2 #ffffff20"
  :hover
    background-color="surfaceHover"
    opacity=0.95
    color="ink"
    border-color="accent"
  :focus-visible
    outline-color="accent"

style PillActive from PillBase
  z-index=20
  :hover
    background-color="accent"

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  state active = false
  action toggle
    active = not active
  view
    row flex-wrap="wrap" align-content="stretch" row-gap=6 column-gap=8 overflow-x="hidden" overflow-y="auto" z-index=10
      button class=(active ? PillActive : PillBase) press=toggle
        text "Zoom 100%"
"#;

    let bundle = compile_app_source(source, &[]);
    assert!(!bundle.manifest.has_canvas_islands);
    assert!(!bundle.module_js.contains("hatch"));
    assert!(!bundle.module_js.contains("hostModule"));
    assert!(!bundle.module_js.contains("bindCommand"));
    assert!(!bundle.module_js.contains("canvasIsland"));

    assert!(bundle.styles_css.contains("flex-wrap: wrap;"));
    assert!(bundle.styles_css.contains("align-content: stretch;"));
    assert!(bundle.styles_css.contains("row-gap: 6px;"));
    assert!(bundle.styles_css.contains("column-gap: 8px;"));
    assert!(bundle.styles_css.contains("overflow-x: hidden;"));
    assert!(bundle.styles_css.contains("overflow-y: auto;"));
    assert!(bundle.styles_css.contains("z-index: 10;"));
    assert!(bundle.styles_css.contains("cursor: pointer;"));
    assert!(bundle.styles_css.contains("backdrop-filter: blur(12px);"));
    assert!(bundle.styles_css.contains("-webkit-backdrop-filter: blur(12px);"));
    assert!(bundle.styles_css.contains("font-variant-numeric: tabular-nums;"));
    assert!(bundle.styles_css.contains("box-shadow: inset 0px 1px 2px 0px"));
    assert!(bundle.styles_css.contains(":hover {"));
    assert!(bundle.styles_css.contains("background-color: var(--pr-hover-bg);"));
    assert!(bundle.styles_css.contains("opacity: 0.95;"));
    assert!(bundle.styles_css.contains(":focus-visible { outline: 2px solid #6366f1; outline-offset: 2px; }"));
    assert!(bundle.module_js.contains("\"--pr-hover-bg\": () =>"));
    assert!(bundle.module_js.contains("\"z-index\": () => String("));
}

#[test]
fn app_profile_lowers_overlays_hatch_data_attrs_and_desktop_events() {
    let source = r#"
routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  state hovered = false
  state count = 0
  state last_key = ""
  state query = ""

  action on_hover(over: boolean)
    hovered = over
  action on_ctx
    count = count + 1
  action on_dbl
    count = count + 2
  action on_key(k: string)
    last_key = k
  action on_keyup
    last_key = ""
  action on_query(next: string)
    query = next
  action on_submit
    count = count + 10

  view
    column hatch="selection-bar" data-static="ok" data-count=count data-hovered=hovered hover=on_hover contextmenu=on_ctx dblclick=on_dbl key=on_key keyup=on_keyup
      button popovertarget="insert-menu" commandfor="insert-menu" command="toggle-popover"
        text "Insert"
      box id="insert-menu" popover="auto"
        text "Menu"
      input value=query change=on_query submit=on_submit key=on_key label="Search"
"#;

    let bundle = compile_app_source(source, &[]);
    assert!(bundle.module_js.contains("bindCommand"));
    assert!(bundle.module_js.contains("hatch"));
    assert!(!bundle.module_js.contains("hostModule"));
    assert!(bundle.module_js.contains("\"data-pr-hatch\": \"selection-bar\""));
    assert!(bundle.module_js.contains("\"data-static\": \"ok\""));
    assert!(bundle.module_js.contains("\"data-count\": () => String("));
    assert!(bundle.module_js.contains("\"data-hovered\": () => (Boolean("));
    assert!(bundle.module_js.contains("hatch("));
    assert!(bundle.module_js.contains("\"selection-bar\""));
    assert!(bundle.module_js.contains("\"count\": () => Number("));
    assert!(bundle.module_js.contains("\"hovered\": () => Boolean("));
    assert!(bundle.module_js.contains("popovertarget: (\"insert-menu\" + _ovSfx)"));
    assert!(bundle.module_js.contains("commandfor: (\"insert-menu\" + _ovSfx)"));
    assert!(bundle.module_js.contains("command: \"toggle-popover\""));
    assert!(bundle.module_js.contains("bindCommand("));
    assert!(bundle.module_js.contains("popover: \"auto\""));
    assert!(bundle.styles_css.contains(":not(:popover-open) { display: none; }"));
    assert!(bundle.module_js.contains("onPointerenter: (e) => { if (e.pointerType !== \"touch\")"));
    assert!(bundle.module_js.contains("onPointerleave: (e) => { if (e.pointerType !== \"touch\")"));
    assert!(bundle.module_js.contains("onContextmenu: (e) => { e.preventDefault();"));
    assert!(bundle.module_js.contains("onDblclick:"));
    assert!(bundle.module_js.contains("onKeydown:"));
    assert!(bundle.module_js.contains("onKeyup:"));
    // Input with both `submit` and `key` merges into a single onKeydown handler without duplicate keys.
    assert!(bundle.module_js.contains("if (e.key === \"Enter\")"));
}

#[test]
fn app_profile_lowers_host_module_tag_props_precision_events_and_builtins() {
    let source = r#"
routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  state zoom = 1
  state cmd = "zoom-in"
  state selected = ""
  state ready_flag = false
  state items: number[] = [-3, 0, 2, 5]

  derive positive = filter(items, n => n > 0)
  derive doubled = map(positive, n => abs(n) * 2)
  derive count = length(doubled)

  action on_select(id: string)
    selected = id
  action on_change(payload: string)
    selected = payload
  action on_ready
    ready_flag = true

  view
    stack width="100%" height="100%"
      nuxie-canvas id="viewport" flex=1 zoom=zoom command=cmd grid=true data-id=16777217 selection=on_select change=on_change ready=on_ready
      text `${count}:${selected}`
"#;

    let bundle = compile_app_source(source, &["nuxie-canvas"]);
    assert!(!bundle.manifest.has_canvas_islands);
    assert!(!bundle.module_js.contains("canvasIsland"));
    assert!(!bundle.module_js.contains("bindCommand"));
    assert!(!bundle.module_js.contains("hatch"));
    assert!(bundle.module_js.contains("hostModule"));
    assert!(bundle.module_js.contains("hostModule(\"nuxie-canvas\", {"));
    assert!(bundle.module_js.contains("id: \"viewport\""));
    assert!(bundle.module_js.contains("\"data-id\": \"16777217\""));
    assert!(bundle.module_js.contains("\"data-id\": () => 16777217"));
    assert!(bundle.module_js.contains("\"grid\": () => true"));
    assert!(bundle.module_js.contains("\"zoom\": () => Number("));
    assert!(bundle.module_js.contains("\"command\": () => String("));
    assert!(bundle.module_js.contains("\"selection\": (e) =>"));
    assert!(bundle.module_js.contains("\"change\": (e) =>"));
    assert!(bundle.module_js.contains("\"ready\": (e) =>"));
    assert!(bundle.module_js.contains(".filter("));
    assert!(bundle.module_js.contains(".map("));
    assert!(bundle.module_js.contains("Math.abs("));
    assert!(bundle.module_js.contains(".length"));
}

#[test]
fn experience_profile_imports_zero_app_profile_runtime_symbols() {
    let source = r#"
routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Card()

component Card
  view
    column padding=16 gap=8
      text "Hello"
"#;
    let plan = compile_source(&[("main.pr", source)], "main");
    let bundle = compile_plan(&plan).expect("compile_plan");
    assert!(!bundle.module_js.contains("hatch"));
    assert!(!bundle.module_js.contains("hostModule"));
    assert!(!bundle.module_js.contains("bindCommand"));
    assert!(!bundle.styles_css.contains(":hover"));
    assert!(!bundle.styles_css.contains(":focus-visible"));
}

#[test]
fn app_profile_round1_regressions_popovers_modals_reactive_pseudo_and_hatches() {
    let source = r#"
routes nav
  home "/"

event client opened()

style DimBase
  background-color=#202020
  opacity=0.5

style HotActive from DimBase
  opacity=0.9
  :hover
    opacity=1
  :active
    opacity=0.7
    background-color=#404040

style DisabledInset
  :disabled
    box-shadow="inset 0 1 2 #00000040"

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  state hot = false
  state off = true
  state hovered = false
  state choice = "a"

  action on_hover(over: boolean)
    hovered = over
  action pick(next: string)
    choice = next

  view
    column font-variant-numeric="tabular-nums"
      text "Reset" font-variant-numeric="normal"
      button class=(hot ? HotActive : DimBase)
        text "Reactive Hover+Active"
      button class=DisabledInset disabled=off
        text "Inset Disabled"
      button commandfor="export-modal" command="show-modal"
        text "Export"
      box id="export-modal"
        text "Dialog Body"
      nuxie-canvas hatch="viewport" data-mode="hatch" mode="module"
      progress value=50 label="Upload" hover=on_hover data-state="ok"
      select value=choice change=pick label="Pick"
        option value="a" label="A" hatch="opt-a"
"#;

    let bundle = compile_app_source(source, &["nuxie-canvas"]);

    // 1. Explicit `font-variant-numeric="normal"` reset is preserved.
    assert!(bundle.styles_css.contains("font-variant-numeric: tabular-nums;"));
    assert!(bundle.styles_css.contains("font-variant-numeric: normal;"));

    // 2. Modal target emits `<dialog>` with closed `:not([open]) { display: none; }` rule and scoped IDs.
    assert!(bundle.module_js.contains("h(\"dialog\","));
    assert!(bundle.styles_css.contains(":not([open]) { display: none; }"));
    assert!(bundle.module_js.contains("const _ovSfx ="));

    // 3. Reactive hover + active opacity/bg uses custom properties with `--pr-base-opacity` and `initial` reset,
    //    never promoting placeholder `-1` sentinels.
    assert!(!bundle.styles_css.contains("opacity: -1"));
    assert!(bundle.styles_css.contains("--pr-hover-opacity: initial;"));
    assert!(bundle.styles_css.contains("--pr-active-opacity: initial;"));
    assert!(bundle.styles_css.contains("--pr-active-bg: initial;"));
    assert!(bundle.styles_css.contains("var(--pr-hover-opacity, var(--pr-base-opacity, 1)) !important;"));
    assert!(bundle.styles_css.contains("var(--pr-active-opacity, var(--pr-base-opacity, 1)) !important;"));
    assert!(bundle.module_js.contains("\"--pr-base-opacity\": () => String("));
    assert!(bundle.module_js.contains("\"--pr-active-opacity\": () =>"));
    assert!(bundle.module_js.contains("\"--pr-active-bg\": () =>"));

    // 4. Reactive `:disabled` inset `box-shadow` emits reactive inline getter and skips static 0px placeholder.
    assert!(!bundle.styles_css.contains("box-shadow: inset 0px 0px 0px 0px"));
    assert!(bundle.module_js.contains("\"box-shadow\": () => { const _s = String("));
    assert!(bundle.module_js.contains("\"inset \""));

    // 5. Host module + hatch keeps `data-mode="hatch"` separate from module prop `mode="module"` (no duplicate key).
    let hatch_idx = bundle.module_js.find("\"viewport\", {").expect("viewport hatch");
    let hatch_tail = &bundle.module_js[hatch_idx..];
    let hatch_obj_end = hatch_tail.find("}, host)").expect("hatch data object end");
    let hatch_obj = &hatch_tail[..hatch_obj_end];
    assert_eq!(
        hatch_obj.matches("\"mode\":").count(),
        1,
        "hatch data must only include data-mode, not module prop `mode`: {hatch_obj}"
    );
    assert!(hatch_obj.contains("\"hatch\""), "hatch data must preserve data-mode value: {hatch_obj}");

    // 6. `progress` emits desktop events + `data-*`, and `option` emits `hatch`.
    assert!(bundle.module_js.contains("\"data-state\": \"ok\""));
    assert!(bundle.module_js.contains("onPointerenter:"));
    assert!(bundle.module_js.contains("\"opt-a\""));
}

#[test]
fn app_profile_round2_regressions_isolation_cross_modal_svg_and_gap_units() {
    // 1. Experience profile with conditional :active and reactive box-shadow stays 100% isolated (no app custom props).
    let exp_src = r#"
routes nav
  home "/"

event client opened()

style BtnA
  background-color=#202020
  opacity=0.8
  box-shadow="0 2 6 #00000040"
  :active
    opacity=0.6
    background-color=#303030

style BtnB from BtnA
  opacity=1
  box-shadow="none"

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  state alt = false
  action flip
    alt = not alt
  view
    button class=(alt ? BtnB : BtnA) press=flip
      text "Tap"
"#;
    let exp_plan = compile_source(&[("main.pr", exp_src)], "main");
    let exp_bundle = compile_plan(&exp_plan).expect("compile_plan");
    assert!(!exp_bundle.styles_css.contains("--pr-active-"));
    assert!(!exp_bundle.styles_css.contains("--pr-base-opacity"));
    assert!(!exp_bundle.styles_css.contains("--pr-hover-"));
    assert!(!exp_bundle.styles_css.contains("--pr-focus-"));
    assert!(!exp_bundle.module_js.contains("--pr-active-"));
    assert!(!exp_bundle.module_js.contains("hatch("));
    assert!(!exp_bundle.module_js.contains("hostModule("));
    assert!(!exp_bundle.module_js.contains("bindCommand("));
    assert!(exp_bundle.module_js.contains("\"box-shadow\":"));

    // 2. Cross-component modal target, interactive modal box (`press=`), component-namespaced `_ovSfx`,
    //    SVG reactive app styles, mixed-unit `row-gap`, and unset hover/focus branches.
    let app_src = r##"
routes nav
  home "/"

event client opened()

style IconBase
  cursor="default"

style IconHot from IconBase
  cursor="pointer"
  :hover
    opacity=0.8
    color=#f4f4f5
  :focus-visible
    outline-color=#6366f1

style GapPct
  row-gap="20%"

style GapPx
  row-gap=10

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Screen()

component ModalTrigger
  view
    button commandfor="shared-modal" command="show-modal"
      text "Open Modal"

component Screen
  state hot = false
  state clicks = 0

  action bump
    clicks = clicks + 1

  view
    column class=(hot ? GapPct : GapPx)
      ModalTrigger()
      box id="shared-modal" press=bump
        text "Interactive Modal"
      svg class=(hot ? IconHot : IconBase) viewBox="0 0 24 24" width=16 height=16
        path d="M0 0 L16 16" stroke=#ffffff
"##;
    let bundle = compile_app_source(app_src, &[]);
    // Cross-component modal target with `press=` becomes `<dialog>` (not hidden `<button>`), with closed rule.
    assert!(bundle.module_js.contains("h(\"dialog\","));
    assert!(bundle.styles_css.contains(":not([open]) { display: none; }"));
    // Reactive mixed-unit row-gap normalizes numeric strings to px while preserving "%".
    assert!(bundle.module_js.contains("\"row-gap\": () => { const _s = String("));
    assert!(bundle.module_js.contains("/^-?\\d+(?:\\.\\d+)?$/.test(_s)"));
    // SVG receives reactive app styles (`cursor`, `--pr-hover-opacity`, `--pr-hover-color`, `--pr-focus-outline`).
    assert!(bundle.module_js.contains("cursor: () => String("));
    assert!(bundle.module_js.contains("\"--pr-focus-outline\":"));
    assert!(bundle.styles_css.contains("outline: var(--pr-focus-outline, auto);"));
    assert!(bundle.styles_css.contains("color: var(--pr-hover-color, inherit);"));
}

#[test]
fn profileless_round1_host_admission_transitions_and_local_modal_scoping() {
    // 1. Host features (`hatch=`, `data-*`, `[modules]`) fail closed under default
    //    `CompileOptions` (`allow_host_features: false`) even when fitting Mobile limits.
    let hatch_src = r#"
routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  view
    box hatch="sel-bar" data-kind="primary"
      text "Host bar"
"#;
    let hatch_opts = primer_compile::CheckOptions {
        catalog: primer_compile::CatalogSpec::STANDALONE,
        budget: primer_plan::AdmissionBudget::Mobile,
        host_features: primer_compile::HostFeatures {
            allow_hatches: true,
            allow_host_modules: false,
            host_modules: &[],
        },
        ..primer_compile::CheckOptions::default()
    };
    let hatch_checked = primer_compile::check_with_options(&[("main.pr", hatch_src)], hatch_opts, "main.pr")
        .expect("check hatch plan");
    let hatch_plan = primer_compile::emit(&hatch_checked, &header()).expect("emit hatch plan");
    let hatch_prmp = encode_plan(hatch_plan.tables()).expect("encode hatch plan");
    let err = primer_web_dom::compile_prmp_bytes(&hatch_prmp)
        .expect_err("default compile_prmp_bytes must reject host hatch/data-* without allow_host_features");
    assert!(matches!(err, primer_web_dom::WebDomError::Unsupported(_)), "unexpected err: {err:?}");
    let allowed = primer_web_dom::compile_prmp_bytes_with_options(
        &hatch_prmp,
        &CompileOptions {
            allow_host_features: true,
            ..CompileOptions::default()
        },
    )
    .expect("explicit allow_host_features must succeed");
    assert!(allowed.module_js.contains("hatch("));

    // 2. Independent `row-gap`/`column-gap` transitions, `z-index` transitions,
    //    explicit `overflow-y="scroll"` vs `<scroll>`, and local modal ID scoping.
    let universal_src = r#"
keyframes spread_gap
  0% gap=4
  100% gap=20

keyframes spread_gap_pct
  0% gap="5%"
  100% gap="20%"

keyframes spread_gap_zero_pct
  0% gap="0%"
  100% gap="20%"

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Screen()

component LocalDialog
  view
    column
      button commandfor="details" command="show-modal"
        text "Open local"
      box id="details"
        text "Local modal body"

component UnrelatedPanel
  view
    box id="details"
      text "Plain unrelated box"

component Screen
  state wide = false
  state raised = false
  view
    column
      row row-gap=(wide ? 12 : 4) column-gap=(wide ? 24 : 8) transition="row-gap 250ms ease, column-gap 1s ease"
        text "A"
        text "B"
      row animation="spread_gap 300ms ease"
        text "K1"
        text "K2"
      row animation="spread_gap_pct 300ms ease"
        text "P1"
        text "P2"
      row animation="spread_gap_zero_pct 300ms ease"
        text "Z1"
        text "Z2"
      box z-index=(raised ? 10 : 1) transition="z-index 250ms ease"
        text "Layered"
      box height=100 overflow-y="scroll"
        text "Overflow scroll box"
      scroll height=100
        text "Explicit scroll element"
      LocalDialog()
      UnrelatedPanel()
"#;
    let plan = compile_source(&[("main.pr", universal_src)], "main.pr");
    let bundle = compile_plan(&plan).expect("compile universal plan");
    assert!(
        bundle.styles_css.contains("row-gap 250ms ") && bundle.styles_css.contains("column-gap 1000ms "),
        "expected independent row-gap and column-gap transitions in:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.styles_css.contains("row-gap: 4px;")
            && bundle.styles_css.contains("row-gap: 20px;")
            && !bundle.styles_css.contains("row-gap: 0px;")
            && !bundle.styles_css.contains("column-gap: 0px;")
            && bundle.styles_css.contains("row-gap: 5%;")
            && bundle.styles_css.contains("column-gap: 5%;")
            && bundle.styles_css.contains("row-gap: 20%;")
            && bundle.styles_css.contains("row-gap: 0%;"),
        "gap keyframes must preserve pixel and percentage units without zeroed overrides:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.styles_css.contains("z-index 250ms "),
        "expected z-index transition in:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.styles_css.contains("overflow-y: scroll;"),
        "explicit overflow-y=\"scroll\" on box must emit CSS scroll, not auto:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.module_js.contains("pr-scroll") && bundle.styles_css.contains("overflow-y: auto;"),
        "expected pr-scroll + overflow-y: auto for explicit <scroll> element"
    );
    assert!(
        !bundle.module_js.contains("pr-scroll pr-s5"),
        "box with overflow-y=\"scroll\" must not receive the <scroll>-only pr-scroll base class:\n{}",
        bundle.module_js
    );
    // LocalDialog turns its local `id="details"` into `<dialog>`, while UnrelatedPanel's
    // `id="details"` stays a plain `<div>`.
    assert_eq!(
        bundle.module_js.matches("h(\"dialog\",").count(),
        1,
        "only LocalDialog's local `details` must become a <dialog>, not UnrelatedPanel's:\n{}",
        bundle.module_js
    );
}

#[test]
fn emits_declared_entry_events_packaged_fonts_and_client_resources() {
    let main_pr = r#"
font "Brand"
  400 = "assets/brand.ttf"

shape UserInfo
  name: string
  age: number

resource profile: UserInfo  needs client

event client launched(tier: enum<"free", "pro">, user: UserInfo, tags: string[], coupon: option<string>)

routes nav
  home "/"

component App
  derive user_name = profile.name

  on launched
    start

  action start(t: enum<"free", "pro">, u: UserInfo, labels: string[], promo: option<string>)
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home(name=user_name)

component Home
  props
    name: string

  view
    column
      text `Ready ${name}` font-family="Brand"
"#;

    let assets = [Asset {
        path: "assets/brand.ttf",
        kind: AssetKind::Font,
        bytes: 2048,
    }];
    let (plan, _, _) =
        compile_with_scene_in(&[("main.pr", main_pr)], &assets, &[], "main", &header())
            .unwrap_or_else(|refused| {
                panic!("compile failed:\n{}", refused.text(&[("main.pr", main_pr)]))
            });
    let bundle = compile_plan(&plan).expect("compile_plan");

    // Zero bare imports & self-registering factory output.
    assert!(!bundle.module_js.contains("import "));
    assert!(bundle.module_js.contains("export function createBundle(rt) {"));
    assert!(bundle.module_js.contains("setResource(name, val)"));
    assert!(
        bundle.module_js.contains("batch(() => { if (val === undefined)"),
        "setResource must batch value + state transitions:\n{}",
        bundle.module_js
    );
    assert!(bundle.module_js.contains("host.initialResources"));
    assert!(!bundle.styles_css.contains("@font-face"));

    // Packaged font family is referenced in CSS and listed in manifest (never via @font-face).
    assert_eq!(bundle.manifest.packaged_fonts.len(), 1);
    let font = &bundle.manifest.packaged_fonts[0];
    assert_eq!(font.path, "assets/brand.ttf");
    assert!(font.family.starts_with("nux-font-"));
    assert!(
        bundle.styles_css.contains(&font.family),
        "expected font family {} in CSS:\n{}",
        font.family,
        bundle.styles_css
    );

    // Declared entry event schema uses public event names from tables.hearings
    // (NOT private action parameter names `t`, `u`, `labels`, `promo`).
    assert_eq!(bundle.manifest.declared_entry_events.len(), 1);
    let ev = &bundle.manifest.declared_entry_events[0];
    assert_eq!(ev.name, "launched");
    assert_eq!(ev.params.len(), 4);
    assert_eq!(ev.params[0].name, "tier");
    assert!(ev.params[0].required);
    assert_eq!(ev.params[1].name, "user");
    assert!(ev.params[1].required);
    assert_eq!(ev.params[2].name, "tags");
    assert!(ev.params[2].required);
    assert_eq!(ev.params[3].name, "coupon");
    assert!(!ev.params[3].required);

    let json = bundle.manifest.to_json();
    assert!(json.contains("\"declaredEntryEvents\""));
    assert!(json.contains("\"kind\": \"enum\""));
    assert!(json.contains("\"kind\": \"shape\""));
    assert!(json.contains("\"kind\": \"list\""));
    assert!(json.contains("\"kind\": \"optional\""));
    assert!(json.contains("\"required\": false"));
    assert!(json.contains("\"packagedFonts\""));
    assert!(json.contains("assets/brand.ttf"));
}

#[test]
fn rejects_exponential_declared_entry_event_schema_expansion() {
    // 10 levels of 3-way shape reuse => 3^10 = 59,049 expanded nodes, exceeding the 1,024 node budget
    // despite staying well under the 32-level nesting depth limit.
    let main_pr = r#"
shape S0
  x: string

shape S1
  a: option<S0>
  b: option<S0>
  c: option<S0>

shape S2
  a: option<S1>
  b: option<S1>
  c: option<S1>

shape S3
  a: option<S2>
  b: option<S2>
  c: option<S2>

shape S4
  a: option<S3>
  b: option<S3>
  c: option<S3>

shape S5
  a: option<S4>
  b: option<S4>
  c: option<S4>

shape S6
  a: option<S5>
  b: option<S5>
  c: option<S5>

shape S7
  a: option<S6>
  b: option<S6>
  c: option<S6>

event client boom(payload: S7)

routes nav
  home "/"

component App
  on boom
    start

  action start(payload: S7)
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    column
      text "Hi"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let err = compile_plan(&plan).expect_err("exponential entry schema must hit node budget");
    match err {
        primer_web_dom::WebDomError::Unsupported(msg) => {
            assert!(
                msg.contains("maximum node budget"),
                "expected node budget error, got: {msg}"
            );
        }
        other => panic!("expected WebDomError::Unsupported, got {other:?}"),
    }
}

#[test]
fn excludes_router_navigate_and_server_resources_and_rejects_reactive_font_faces() {
    // 1. `on navigate` is excluded from `declaredEntryEvents`, and `resource server` is excluded from host setters.
    let main_pr = r#"
use navigate from "nux/app"

resource client_name: string  needs client
resource server_secret: string  needs server

event client opened()

routes nav
  home "/"
  detail "/detail"

component App
  derive label = `${client_name}:${server_secret}`

  on opened
    start

  on navigate
    route_to

  action start
    nav = push(nav, path("home"))

  action route_to(loc: Location)
    nav = push(nav, loc)

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(label=label)
      if e.name == "detail"
        Home(label=label)

component Home
  props
    label: string

  view
    column
      text label
"#;
    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile_plan");
    let names: Vec<&str> = bundle
        .manifest
        .declared_entry_events
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(names, vec!["opened"], "on navigate must not appear in declaredEntryEvents: {names:?}");
    let resource_map_section = bundle
        .module_js
        .split("const resourceByName =")
        .nth(1)
        .and_then(|rest| rest.split("});").next())
        .expect("resourceByName map");
    assert!(resource_map_section.contains("\"client_name\": 0"));
    assert!(!resource_map_section.contains("\"server_secret\""));

    // 1b. Direct PRMP plan with server-owned and host_sets=false resources: neither is exposed to host setters.
    let mut b = primer_plan::Builder::new("nuxie.test", "resource_ownership", 1);
    let str_ty = b.text();
    let _client_settable = b.resource("user_tier", str_ty, primer_plan::Place::Client, true);
    let _client_device = b.resource("device", str_ty, primer_plan::Place::Client, true);
    let _client_internal = b.resource("internal_flag", str_ty, primer_plan::Place::Client, false);
    let _server_only = b.resource("server_entitlement", str_ty, primer_plan::Place::Server, true);
    let root = b.component("Root");
    b.route("home", root, primer_plan::Presentation::Push);
    let ownership_plan = primer_plan::Plan::load(b.finish(), &primer_plan::Provides::nothing())
        .expect("ownership plan loads");
    let ownership_bundle = compile_plan(&ownership_plan).expect("compile ownership plan");
    assert!(ownership_bundle.module_js.contains("host.initialResources, \"user_tier\""));
    assert!(!ownership_bundle.module_js.contains("host.initialResources, \"internal_flag\""));
    assert!(!ownership_bundle.module_js.contains("host.initialResources, \"server_entitlement\""));
    assert!(ownership_bundle.module_js.contains("\"user_tier\": 0"));
    assert!(!ownership_bundle.module_js.contains("\"internal_flag\":"));
    assert!(!ownership_bundle.module_js.contains("\"server_entitlement\":"));
    let declared_res_names: Vec<&str> = ownership_bundle
        .manifest
        .declared_resources
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(
        declared_res_names,
        vec!["user_tier"],
        "declaredResources must include only host-settable non-runtime-owned client resources"
    );
    assert!(ownership_bundle.manifest.to_json().contains("\"declaredResources\""));

    // 2. Reactive packaged font face switching (`ValueKind::Face`) returns WebDomError::Unsupported.
    let font_pr = r#"
font "Brand"
  400 = "assets/brand.ttf"
  700 = "assets/brand-bold.ttf"

event client opened()

routes nav
  home "/"

component App
  on opened
    start

  action start
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      FaceSwitch()

component FaceSwitch
  state bold = false

  action flip
    bold = not bold

  view
    column
      button press=flip
        text "Toggle" font-family="Brand" font-weight=(bold ? 700 : 400)
"#;
    let assets = [
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 2048 },
        Asset { path: "assets/brand-bold.ttf", kind: AssetKind::Font, bytes: 2048 },
    ];
    let (font_plan, _, _) =
        compile_with_scene_in(&[("main.pr", font_pr)], &assets, &[], "main", &header())
            .unwrap_or_else(|refused| {
                panic!("compile reactive font failed:\n{}", refused.text(&[("main.pr", font_pr)]))
            });
    let err = compile_plan(&font_plan).expect_err("reactive packaged font face must return Unsupported");
    assert!(
        matches!(err, primer_web_dom::WebDomError::Unsupported(ref msg) if msg.contains("font face")),
        "expected WebDomError::Unsupported for reactive font face, got {err:?}"
    );
}

#[test]
fn packaged_font_family_includes_asset_digest_for_multi_embed_isolation() {
    use std::collections::BTreeMap;

    let main_pr = r#"
font "Brand"
  400 = "assets/brand.ttf"

event client opened()

routes nav
  home "/"

component App
  on opened
    start

  action start
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Card()

component Card
  view
    column
      text "Hello" font-family="Brand"
"#;
    let assets = [Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 2048 }];
    let (plan, _, _) =
        compile_with_scene_in(&[("main.pr", main_pr)], &assets, &[], "main", &header())
            .unwrap_or_else(|refused| {
                panic!("compile font plan failed:\n{}", refused.text(&[("main.pr", main_pr)]))
            });

    let digest_a = "a1b2c3d4e5f60718".repeat(4);
    let digest_b = "9988776655443322".repeat(4);

    let bundle_a = compile_plan_with_options(
        &plan,
        &CompileOptions {
            asset_digests: BTreeMap::from([("assets/brand.ttf".to_owned(), digest_a.to_ascii_uppercase())]),
            ..CompileOptions::default()
        },
    )
    .expect("compile bundle A");
    let bundle_b = compile_plan_with_options(
        &plan,
        &CompileOptions {
            asset_digests: BTreeMap::from([("assets/brand.ttf".to_owned(), digest_b.clone())]),
            ..CompileOptions::default()
        },
    )
    .expect("compile bundle B");

    assert_eq!(bundle_a.manifest.packaged_fonts.len(), 1);
    assert_eq!(bundle_b.manifest.packaged_fonts.len(), 1);
    let fam_a = &bundle_a.manifest.packaged_fonts[0].family;
    let fam_b = &bundle_b.manifest.packaged_fonts[0].family;
    assert_ne!(
        fam_a, fam_b,
        "distinct font byte digests at the same path must produce distinct font-family names"
    );
    assert!(fam_a.ends_with("-a1b2c3d4e5f60718"), "unexpected family A: {fam_a}");
    assert!(fam_b.ends_with("-9988776655443322"), "unexpected family B: {fam_b}");
    assert!(bundle_a.styles_css.contains(&format!("font-family: \"{fam_a}\"")));
    assert!(bundle_b.styles_css.contains(&format!("font-family: \"{fam_b}\"")));
    assert!(!bundle_a.styles_css.contains("@font-face"));
    assert!(!bundle_b.styles_css.contains("@font-face"));

    // Packaged-font CSS rules must use distinct content-hashed `.pr-sf-<hash>`
    // selectors so two hosted Experiences with unscoped stylesheets in the same
    // document never overwrite each other's computed font-family.
    let selector_a = bundle_a
        .styles_css
        .lines()
        .find(|line| line.contains(&format!("font-family: \"{fam_a}\"")))
        .and_then(|line| line.split_whitespace().next())
        .expect("packaged font rule A selector");
    let selector_b = bundle_b
        .styles_css
        .lines()
        .find(|line| line.contains(&format!("font-family: \"{fam_b}\"")))
        .and_then(|line| line.split_whitespace().next())
        .expect("packaged font rule B selector");
    assert!(selector_a.starts_with(".pr-sf-"), "unexpected selector A: {selector_a}");
    assert!(selector_b.starts_with(".pr-sf-"), "unexpected selector B: {selector_b}");
    let class_a = selector_a
        .split('.')
        .nth(1)
        .expect("class name A");
    let class_b = selector_b
        .split('.')
        .nth(1)
        .expect("class name B");
    assert_eq!(selector_a, format!(".{class_a}.{class_a}"));
    assert_eq!(selector_b, format!(".{class_b}.{class_b}"));
    assert_ne!(
        class_a, class_b,
        "distinct packaged font digests must not collide on CSS class selector"
    );
    assert!(bundle_a.module_js.contains(class_a));
    assert!(bundle_b.module_js.contains(class_b));

    // Invalid SHA-256 digest fails closed instead of silently dropping isolation.
    let err = compile_plan_with_options(
        &plan,
        &CompileOptions {
            asset_digests: BTreeMap::from([("assets/brand.ttf".to_owned(), "not-a-digest".to_owned())]),
            ..CompileOptions::default()
        },
    )
    .expect_err("malformed asset digest must fail closed");
    assert!(matches!(err, primer_web_dom::WebDomError::Emit(_)));
}

#[test]
fn emits_css_filter_backdrop_filter_transitions_and_reduced_transparency() {
    let source = r#"
keyframes shimmer
  0% filter="blur(0px) brightness(100%)" backdrop-filter="blur(0px)"
  100% filter="blur(12px) brightness(120%)" backdrop-filter="blur(16px) saturate(150%)"

routes nav
  home "/"
  anim "/anim"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Screen()
      if e.name == "anim"
        AnimatedScreen()

component Screen
  state active = false
  state text_val = ""
  action toggle
    active = not active
  action edit(next: string)
    text_val = next
  view
    column
      box filter="blur(8px) brightness(110%) drop-shadow(0 6px 12px #00000040)" backdrop-filter="blur(20px) saturate(180%)"
      box filter=(active ? "blur(4px)" : "none") backdrop-filter=(active ? "blur(12px)" : "none") transition="filter 200ms ease, backdrop-filter 250ms ease"
      box backdrop-filter=(active ? "blur(10px)" : "none")
      input value=text_val label="Search" change=edit filter=(active ? "blur(3px)" : "none")

component AnimatedScreen
  view
    column
      box animation="shimmer 300ms ease"
"#;
    let plan = compile_source(&[("main.pr", source)], "main.pr");
    let bundle = compile_plan(&plan).expect("compile filter plan to web dom");
    assert!(
        bundle.styles_css.contains("filter: blur(8px) brightness(1.1) drop-shadow(0px 6px 12px rgba(0, 0, 0, 0.251));")
            || bundle.styles_css.contains("filter: blur(8px) brightness(1.1) drop-shadow(0px 6px 12px "),
        "missing static CSS filter in:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.styles_css.contains("backdrop-filter: blur(20px) saturate(1.8); -webkit-backdrop-filter: blur(20px) saturate(1.8);"),
        "missing static CSS backdrop-filter in:\n{}",
        bundle.styles_css
    );
    assert!(
        !bundle.styles_css.contains("1.100000"),
        "static f32 filter constant leaked float noise:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.styles_css.matches("@media (prefers-reduced-transparency: reduce)").count() >= 3,
        "expected reduced-transparency media override for static and reactive backdrop-filter elements:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.styles_css.contains("filter: blur(12px) brightness(1.2);"),
        "expected aggregated filter keyframe in:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.styles_css.contains("backdrop-filter: blur(16px) saturate(1.5); -webkit-backdrop-filter: blur(16px) saturate(1.5);"),
        "expected aggregated backdrop-filter keyframe in:\n{}",
        bundle.styles_css
    );
    assert!(
        !bundle.styles_css.contains("filter: 12px;"),
        "unexpected per-channel px keyframe in:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.styles_css.contains("filter 200ms") && bundle.styles_css.contains("backdrop-filter 250ms"),
        "missing CSS filter transitions in:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.module_js.matches("filter: () => String(").count() >= 2,
        "expected reactive filter binding on both box and specialized input element:\n{}",
        bundle.module_js
    );
    assert!(bundle.module_js.contains("\"-webkit-backdrop-filter\": () => String("));
}

#[test]
fn deduplicates_styles_css_by_default_and_compacts_bundle_output() {
    let source = r#"
routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home

component Home
  state enabled = false
  view
    column gap=12 padding=16
      toggle label="Notifications" checked=enabled
      text "Continue"
"#;
    let plan = compile_source(&[("main.pr", source)], "main");
    let default_bundle = compile_plan(&plan).expect("compile default bundle");
    let embedded_bundle = compile_plan_with_options(
        &plan,
        &CompileOptions {
            embed_styles_css: true,
            ..CompileOptions::default()
        },
    )
    .expect("compile embedded-css bundle");

    // Default bundle avoids duplicating `styles_css` inside `bundle.mjs` while
    // keeping the full stylesheet in `styles_css` and preserving the `stylesCss` export.
    assert!(
        default_bundle.module_js.contains("export const stylesCss = \"\";"),
        "default bundle.mjs must not duplicate bundle.css inline:\n{}",
        default_bundle.module_js
    );
    assert!(
        !default_bundle.module_js.contains(".pr-root{"),
        "default bundle.mjs must not embed base CSS rules"
    );
    assert!(
        default_bundle.styles_css.contains(".pr-root{"),
        "bundle.css must still contain base CSS rules"
    );

    // Explicit `embed_styles_css: true` embeds the stylesheet in `bundle.mjs`.
    assert!(embedded_bundle.module_js.contains(".pr-root{"));
    assert!(
        default_bundle.module_js.len() + default_bundle.styles_css.len()
            < embedded_bundle.module_js.len() + embedded_bundle.styles_css.len(),
        "default non-embedded output must be strictly smaller than embedded output"
    );

    // Embedded `manifest` in `bundle.mjs` is compact single-line JSON matching `to_json()`.
    let compact_manifest = default_bundle.manifest.to_compact_json();
    assert!(!compact_manifest.contains('\n'));
    assert!(
        default_bundle
            .module_js
            .contains(&format!("export const manifest = {compact_manifest};")),
        "bundle.mjs must embed compact manifest JSON"
    );

    // No emitted CSS class rule repeats the same property declaration twice.
    for line in default_bundle.styles_css.lines() {
        if let Some((_, body)) = line.split_once('{')
            && let Some(decls) = body.strip_suffix('}')
        {
            let mut seen = std::collections::BTreeSet::new();
            for decl in decls.split(';') {
                let trimmed = decl.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some((prop, _)) = trimmed.split_once(':') {
                    let prop = prop.trim();
                    assert!(
                        seen.insert(prop.to_owned()),
                        "duplicate CSS property `{prop}` in rule: {line}"
                    );
                }
            }
        }
    }
}

#[test]
fn compiled_one_shot_animation_with_haptics_stays_dom_only_without_animator_island() {
    let main_pr = r#"
keyframes pop
  0ms opacity=0
  400ms opacity=1
  haptic
    100ms duration=30ms intensity=0.9
    250ms duration=20ms

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action confirm
    haptic "success" intensity=0.8
    exit
  view
    for e in stack(nav) key=e.id
      Home(confirm=confirm)

component Home
  props
    confirm: action
  view
    column
      box id="hero" animation="pop 400ms"
        text "Ready"
      button id="cta" press=confirm
        text "Confirm"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile DOM experience with haptics");
    assert!(
        !bundle.manifest.has_canvas_islands,
        "compiled one-shot with haptics must stay DOM-only: {:?}",
        bundle.manifest.wasm_island_nodes
    );
    assert!(!bundle.manifest.needs_wasm_islands);
    assert!(bundle.manifest.wasm_island_nodes.is_empty());
    assert!(
        !bundle.module_js.contains("canvasIsland("),
        "compiled one-shot must not emit a canvas/animator island:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("host.onHaptic?.({ kind: \"preset\", preset: _hp, intensity: Math.min(1, _hi) })")
            && bundle.module_js.contains("Number.isFinite(_hi) && _hi > 0"),
        "missing hydration-buffered action haptic emission with runtime preset/intensity guard:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("hapticTracks:"),
        "missing DOM hapticTracks prop on animated element:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("atMs: 100, durationMs: 30, intensity: 0.9")
            && bundle.module_js.contains("atMs: 250, durationMs: 20, intensity: 0.5"),
        "missing expected pulse entries in hapticTracks:\n{}",
        bundle.module_js
    );
}

#[test]
fn haptic_only_keyframes_block_emits_haptic_tracks_decoupled_from_css() {
    let main_pr = r#"
keyframes rumble
  haptic
    0ms duration=25ms
    200ms duration=40ms intensity=0.75

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  view
    column
      box id="card" animation="rumble 240ms 100ms infinite alternate"
        text "Buzz"
      button press=close
        text "Done"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile haptic-only keyframes DOM experience");
    assert!(!bundle.manifest.has_canvas_islands);
    assert!(bundle.manifest.wasm_island_nodes.is_empty());
    assert!(
        !bundle.styles_css.contains("@keyframes"),
        "haptic-only keyframes block should emit zero CSS @keyframes:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.module_js.contains("hapticTracks:")
            && bundle.module_js.contains("delayMs: 100")
            && bundle.module_js.contains("loop: \"alternate\"")
            && bundle.module_js.contains("atMs: 0, durationMs: 25, intensity: 0.5")
            && bundle.module_js.contains("atMs: 200, durationMs: 40, intensity: 0.75"),
        "haptic-only keyframes must still emit independent JS hapticTracks:\n{}",
        bundle.module_js
    );
}

#[test]
fn haptic_conditional_animator_routes_to_animator_island_without_mount_tracks() {
    let main_pr = r#"
keyframes alert_pulse
  haptic
    0ms duration=30ms intensity=0.9

routes nav
  home "/"

event client opened()

component App
  state armed = false
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action arm
    armed = true
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(armed=armed, arm=arm, close=close)

component Home
  props
    armed: boolean
    arm: action
    close: action
  animator
    layer main
      entry
        to idle
      state idle
        to active when=armed
      state active animation="alert_pulse"
  view
    column
      button press=arm
        text "Arm"
      button press=close
        text "Close"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile conditional animator with haptic state");
    assert!(
        bundle.manifest.has_canvas_islands
            && bundle
                .manifest
                .wasm_island_nodes
                .iter()
                .any(|node| node.kind == "animator"),
        "conditional when-gated haptic animator must route to animator WASM island: {:?}",
        bundle.manifest.wasm_island_nodes
    );
    assert!(
        !bundle.module_js.contains("hapticTracks:"),
        "conditional animator must not emit mount-time DOM hapticTracks:\n{}",
        bundle.module_js
    );
}

#[test]
fn haptic_single_state_unconditional_animator_respects_state_speed() {
    let main_pr = r#"
keyframes pulse
  haptic
    100ms duration=30ms intensity=0.8
    200ms duration=20ms intensity=0.6

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  animator
    layer main
      entry
        to fast
      state fast animation="pulse" speed=2
  view
    column
      box id="hero"
        text "Fast"
      button press=close
        text "Close"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile 1-state unconditional animator with speed=2");
    assert!(
        !bundle.manifest.has_canvas_islands,
        "1-state unconditional animator stays pure DOM: {:?}",
        bundle.manifest.wasm_island_nodes
    );
    assert!(
        bundle.module_js.contains("atMs: 50, durationMs: 30, intensity: 0.8")
            && bundle.module_js.contains("atMs: 100, durationMs: 20, intensity: 0.6")
            && bundle.module_js.contains("durationMs: 110"),
        "1-state animator hapticTracks must divide pulse timing and duration by AnimationState.speed=2:\n{}",
        bundle.module_js
    );

    // Zero-speed single-state animator freezes at start_frame: only pulses at 0ms emit, never 1e6-scaled.
    let zero_speed_pr = main_pr
        .replace("100ms duration=30ms intensity=0.8", "0ms duration=30ms intensity=0.8")
        .replace("speed=2", "speed=0");
    let zero_plan = compile_source(&[("main.pr", zero_speed_pr.as_str())], "main");
    let zero_bundle = compile_plan(&zero_plan).expect("compile 1-state animator with speed=0");
    assert!(
        zero_bundle.module_js.contains("atMs: 0, durationMs: 30, intensity: 0.8")
            && !zero_bundle.module_js.contains("durationMs: 20")
            && zero_bundle.module_js.contains("durationMs: 0, loop: \"once\""),
        "speed=0 animator must emit only start-frame pulses at 0ms without 1e6 scaling:\n{}",
        zero_bundle.module_js
    );
}

#[test]
fn exit_haptic_tracks_work_area_exit_ms_haptic_only_and_grouped_exits() {
    // 1. Mixed exit with work area (`work-start=100ms work-end=300ms` -> 200ms span)
    //    and out-of-window pulse filtered out, plus haptic-only exit and grouped exit.
    let main_pr = r#"
keyframes trimmed_exit work-start=100ms work-end=300ms
  0ms opacity=1
  400ms opacity=0
  haptic
    50ms duration=15ms intensity=0.4
    200ms duration=30ms intensity=0.85

keyframes haptic_only_exit
  haptic
    40ms duration=25ms intensity=0.7

keyframes group_parent_exit
  0ms opacity=1
  200ms opacity=0

keyframes group_child_exit
  haptic
    50ms duration=20ms intensity=0.9

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  state open = true
  action hide
    open = false
  view
    column
      if open
        box id="trimmed" -primer-exit-animation="trimmed_exit"
          text "Trimmed"
      if open
        box id="haptic_only" -primer-exit-animation="haptic_only_exit"
          text "HapticOnly"
      if open
        column id="group_root" -primer-exit-animation="group_parent_exit"
          box id="group_child" -primer-exit-animation="group_child_exit 200ms 50ms"
            text "GroupedChild"
      button press=hide
        text "Hide"
      button press=close
        text "Close"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile DOM exits with haptics");
    assert!(!bundle.manifest.has_canvas_islands);

    // Trimmed exit: work area [100ms, 300ms] => data-pr-exit-ms = "200" (not 400!),
    // pulse at 200ms rebases to atMs: 100, and pulse at 50ms outside work area is omitted.
    assert!(
        bundle.module_js.contains("\"data-pr-exit-ms\": \"200\""),
        "trimmed exit must compute data-pr-exit-ms from work area (200ms):\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("exitHapticTracks: [{ id: \"x0\", delayMs: 0, durationMs: 200, loop: \"once\", pulses: [{ atMs: 100, durationMs: 30, intensity: 0.85 }] }]"),
        "trimmed exit must emit rebased exitHapticTracks without out-of-window 50ms pulse:\n{}",
        bundle.module_js
    );
    assert!(
        !bundle.module_js.contains("durationMs: 15"),
        "out-of-work-area pulse (50ms) must not appear in exitHapticTracks:\n{}",
        bundle.module_js
    );

    // Haptic-only exit: emits both data-pr-exit-ms and exitHapticTracks.
    assert!(
        bundle.module_js.contains("exitHapticTracks: [{ id: \"x1\", delayMs: 0, durationMs: 65, loop: \"once\", pulses: [{ atMs: 40, durationMs: 25, intensity: 0.7 }] }]"),
        "haptic-only exit must emit exitHapticTracks:\n{}",
        bundle.module_js
    );

    // Grouped exit: leaving root gets data-pr-exit-ms="250" (max(200ms, 50ms+200ms)),
    // and descendant child gets exitHapticTracks with id "x2".
    assert!(
        bundle.module_js.contains("\"data-pr-exit-ms\": \"250\""),
        "grouped exit leaving root must have merged 250ms exit duration:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("exitHapticTracks: [{ id: \"x2\", delayMs: 0, durationMs: 250, loop: \"once\", pulses: [{ atMs: 193, durationMs: 20, intensity: 0.9 }] }]"),
        "grouped exit descendant must emit exitHapticTracks referencing x2:\n{}",
        bundle.module_js
    );
}

#[test]
fn presentation_haptic_tracks_emit_for_mixed_work_area_and_haptic_only_presentation_follows() {
    let main_pr = r#"
keyframes pres_trimmed work-start=200ms work-end=800ms
  0ms opacity=0.2
  1000ms opacity=1
  haptic
    100ms duration=15ms intensity=0.4
    500ms duration=30ms intensity=0.8
    900ms duration=20ms intensity=0.6

keyframes pres_haptic_only
  haptic
    25% duration=20ms intensity=0.75

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close) presentation="custom"

component Home
  props
    close: action
  view
    column
      box id="mixed" animation="pres_trimmed" animation-timeline="-primer-presentation" animation-range="20% 80%"
        text "Mixed"
      box id="haptic_only" animation="pres_haptic_only" animation-timeline="-primer-presentation"
        text "HapticOnly"
      button press=close
        text "Close"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile DOM presentation follows with haptics");
    assert!(!bundle.manifest.has_canvas_islands);
    assert!(
        bundle.module_js.contains("presentationHapticTracks: [{ id: \"f0\", rangeStart: 0.2, rangeEnd: 0.8, startSec: 0.2, durationSec: 0.6, pulses: [{ atSec: 0.5, durationMs: 30, intensity: 0.8 }] }]"),
        "mixed presentation follow must emit rangeStart/rangeEnd/startSec/durationSec with pulses filtered to work area:\n{}",
        bundle.module_js
    );
    assert!(
        !bundle.module_js.contains("durationMs: 15") && !bundle.module_js.contains("atSec: 0.9"),
        "pulses outside [startSec, endSec] must be filtered out:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("presentationHapticTracks: [{ id: \"f1\", rangeStart: 0, rangeEnd: 1, startSec: 0, durationSec: 1, pulses: [{ atSec: 0.25, durationMs: 20, intensity: 0.75 }] }]"),
        "haptic-only presentation follow must emit presentationHapticTracks:\n{}",
        bundle.module_js
    );
    // Haptic-only presentation follow must NOT emit a dangling data-pr-pres-kf.
    assert!(
        !bundle.module_js.contains("\"data-pr-pres-kf\": \"pr-kf-f1\""),
        "haptic-only presentation follow must not emit data-pr-pres-kf:\n{}",
        bundle.module_js
    );
}

#[test]
fn presentation_follow_haptic_only_parent_does_not_receive_child_visual_pres_kf() {
    let main_pr = r#"
keyframes split_pres
  "child"
    0% opacity=0.2
    100% opacity=1
  haptic
    50% duration=25ms intensity=0.8

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close) presentation="custom"

component Home
  props
    close: action
  view
    column id="parent" animation="split_pres" animation-timeline="-primer-presentation"
      box id="child"
        text "Child"
      button press=close
        text "Close"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile split presentation follow");
    // Locate the parent vs child element prop bags in Comp_0.
    let parent_idx = bundle.module_js.find("id: \"parent\"").expect("parent element");
    let child_idx = bundle.module_js.find("id: \"child\"").expect("child element");
    let parent_slice = &bundle.module_js[parent_idx..child_idx];
    let child_slice = &bundle.module_js[child_idx..];

    assert!(
        parent_slice.contains("presentationHapticTracks: [{ id: \"f0\""),
        "haptic-owning parent must receive presentationHapticTracks:\n{parent_slice}"
    );
    assert!(
        !parent_slice.contains("data-pr-pres-kf"),
        "haptic-only parent must NOT receive child's visual data-pr-pres-kf:\n{parent_slice}"
    );
    assert!(
        child_slice.contains("\"data-pr-pres-kf\": \"pr-kf-f0\""),
        "visually-keyed child must receive data-pr-pres-kf:\n{child_slice}"
    );
    assert!(
        !child_slice.contains("presentationHapticTracks"),
        "visually-keyed child must NOT receive parent's presentationHapticTracks:\n{child_slice}"
    );
}

#[test]
fn exit_css_keyframes_trim_and_rebase_to_work_area_matching_haptics() {
    let main_pr = r#"
keyframes synced_exit work-start=100ms work-end=300ms
  0ms opacity=1
  150ms opacity=0.5
  400ms opacity=0
  haptic
    150ms duration=20ms intensity=0.8

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  state open = true
  action hide
    open = false
  view
    column
      if open
        box id="synced" -primer-exit-animation="synced_exit"
          text "Synced"
      button press=hide
        text "Hide"
      button press=close
        text "Close"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile trimmed exit with synchronized CSS + haptics");

    // 400ms timeline trimmed to [100ms, 300ms] => 200ms duration; 150ms pulse rebases to 50ms (25%).
    assert!(bundle.module_js.contains("\"data-pr-exit-ms\": \"200\""));
    assert!(
        bundle.module_js.contains("exitHapticTracks: [{ id: \"x0\", delayMs: 0, durationMs: 200, loop: \"once\", pulses: [{ atMs: 50, durationMs: 20, intensity: 0.8 }] }]"),
        "exitHapticTracks must rebase 150ms into 50ms (25% of 200ms):\n{}",
        bundle.module_js
    );
    // CSS @keyframes pr-kf-x0 must ALSO rebase 150ms to 25% (NOT 38%) and interpolate boundaries
    // at 100ms & 300ms using Primer's default `ease` cubic-bezier(0.25, 0.1, 0.25, 1.0)!
    let kf_start = bundle.styles_css.find("@keyframes pr-kf-x0").expect("pr-kf-x0 in styles_css");
    let kf_end = bundle.styles_css[kf_start..].find("\n}\n").expect("closing brace") + kf_start + 3;
    let kf_block = &bundle.styles_css[kf_start..kf_end];
    assert!(
        kf_block.contains("25% { opacity: 0.5; }"),
        "trimmed exit CSS keyframe at 150ms must rebase to 25% (synchronized with atMs: 50):\n{kf_block}"
    );
    assert!(
        !kf_block.contains("38%"),
        "trimmed exit CSS keyframe must not use un-rebased 38%:\n{kf_block}"
    );
    // Extract 0% and 100% opacities and assert they follow `ease` (NOT linear 0.667 / 0.200!).
    let parse_pct_opacity = |block: &str, pct: &str| -> f64 {
        let marker = format!("  {pct}% {{ opacity: ");
        let start = block.find(&marker).unwrap_or_else(|| panic!("missing {marker} in:\n{block}")) + marker.len();
        let end = block[start..].find(';').expect("semicolon") + start;
        block[start..end].parse::<f64>().expect("float opacity")
    };
    let op_start = parse_pct_opacity(kf_block, "0");
    let op_end = parse_pct_opacity(kf_block, "100");
    // For ease(0.25, 0.1, 0.25, 1.0): at t=2/3 (100/150) eased ~= 0.925 => opacity ~= 0.538 (linear would be 0.667).
    assert!(
        (op_start - 0.538).abs() < 0.01,
        "0% boundary must follow cubic ease (~0.538), not linear (0.667); got {op_start} in:\n{kf_block}"
    );
    // At t=0.6 (150/250) eased ~= 0.892 => opacity ~= 0.054 (linear would be 0.2).
    assert!(
        (op_end - 0.054).abs() < 0.015,
        "100% boundary must follow cubic ease (~0.054), not linear (0.2); got {op_end} in:\n{kf_block}"
    );

    // Also verify Hold (`step-end`) boundary sampling keeps 1.0 across [0ms..200ms] when trimmed to [100ms..300ms].
    let hold_pr = main_pr.replace(
        "  0ms opacity=1\n  150ms opacity=0.5\n  400ms opacity=0",
        "  0ms opacity=1 animation-timing-function=\"step-end\"\n  200ms opacity=0.25\n  400ms opacity=0",
    );
    let hold_plan = compile_source(&[("main.pr", hold_pr.as_str())], "main");
    let hold_bundle = compile_plan(&hold_plan).expect("compile trimmed Hold exit");
    let h_start = hold_bundle.styles_css.find("@keyframes pr-kf-x0").expect("hold pr-kf-x0");
    let h_end = hold_bundle.styles_css[h_start..].find("\n}\n").expect("hold closing brace") + h_start + 3;
    let h_block = &hold_bundle.styles_css[h_start..h_end];
    assert!(
        h_block.contains("0% { opacity: 1; }"),
        "Hold (`step-end`) segment must stay at opacity: 1 at 100ms work-start boundary (not linear 0.625):\n{h_block}"
    );

    // Also verify `-primer-spring(0.3)` boundary sampling uses the damped harmonic spring curve
    // (undershooting/overshooting past linear 0.667 at t=2/3 of 0ms..150ms).
    let spring_pr = main_pr.replace(
        "-primer-exit-animation=\"synced_exit\"",
        "-primer-exit-animation=\"synced_exit -primer-spring(0.3)\"",
    );
    let spring_plan = compile_source(&[("main.pr", spring_pr.as_str())], "main");
    let spring_bundle = compile_plan(&spring_plan).expect("compile trimmed spring exit");
    let s_start = spring_bundle.styles_css.find("@keyframes pr-kf-x0").expect("spring pr-kf-x0");
    let s_end = spring_bundle.styles_css[s_start..].find("\n}\n").expect("spring closing brace") + s_start + 3;
    let s_block = &spring_bundle.styles_css[s_start..s_end];
    let sp_start = parse_pct_opacity(s_block, "0");
    // For bounce=0.3 (zeta=0.7), at factor=2/3 the spring overshoots slightly past 1.0 (~1.015),
    // driving opacity(100ms) slightly below 0.5 (~0.492), very distinct from linear (0.667)!
    assert!(
        (sp_start - 0.5).abs() < 0.03 && sp_start < 0.52,
        "0% work-start boundary under -primer-spring(0.3) must follow spring curve (~0.49), not linear (0.667); got {sp_start} in:\n{s_block}"
    );
}

#[test]
fn mount_animation_with_trailing_restoration_timeline_preserves_css_keyframe_percentages() {
    // A 400ms one-shot mount animation with a 150ms interior key also emits a trailing 1ms
    // restoration timeline (`puts_back`). `build_keyframes` must evaluate each `LinearAnimation`
    // with its own duration so 150ms stays at 38% (NOT 100% from the trailing 1ms timeline!).
    let main_pr = r#"
keyframes pop_in
  0ms opacity=0.25
  150ms opacity=0.5
  400ms opacity=0.75

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  view
    column
      box id="hero" animation="pop_in 400ms linear"
        text "Hero"
      button press=close
        text "Close"
"#;
    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile mount animation with restoration timeline");
    let kf_start = bundle.styles_css.find("@keyframes pr-kf-m0").expect("pr-kf-m0 in styles_css");
    let kf_end = bundle.styles_css[kf_start..].find("\n}\n").expect("closing brace") + kf_start + 3;
    let kf_block = &bundle.styles_css[kf_start..kf_end];
    assert!(
        kf_block.contains("0% { opacity: 0.25; }") && !kf_block.contains("opacity: 1;"),
        "auxiliary 1ms restoration timeline must not append duplicate `opacity: 1` overriding `0% {{ opacity: 0.25; }}`:\n{kf_block}"
    );
    assert!(
        kf_block.contains("38% { opacity: 0.5; }"),
        "400ms mount animation with trailing 1ms restoration timeline must preserve 150ms -> 38%:\n{kf_block}"
    );
}

#[test]
fn specialized_web_elements_emit_host_module_haptics_and_fail_closed_on_canvas_island_haptics() {
    // 1. App-profile host module (`nuxie-canvas`) with haptic-only exit AND presentation follow
    //    must emit exitHapticTracks, data-pr-exit-ms, and presentationHapticTracks in hostModule attrs.
    let app_src = r#"
keyframes mod_exit
  haptic
    40ms duration=25ms intensity=0.8

keyframes mod_pres
  haptic
    50% duration=20ms intensity=0.7

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Screen() presentation="custom"

component Screen
  state open = true
  action hide
    open = false
  view
    column
      if open
        nuxie-canvas id="mod_exit_el" -primer-exit-animation="mod_exit"
      nuxie-canvas id="mod_pres_el" animation="mod_pres" animation-timeline="-primer-presentation"
      button press=hide
        text "Hide"
"#;
    let app_bundle = compile_app_source(app_src, &["nuxie-canvas"]);
    assert!(
        app_bundle.module_js.contains("hostModule(\"nuxie-canvas\"")
            && app_bundle.module_js.contains("exitHapticTracks: [{ id: \"x0\", delayMs: 0, durationMs: 65, loop: \"once\", pulses: [{ atMs: 40, durationMs: 25, intensity: 0.8 }] }]")
            && app_bundle.module_js.contains("\"data-pr-exit-ms\": \"65\"")
            && app_bundle.module_js.contains("presentationHapticTracks: [{ id: \"f0\", rangeStart: 0, rangeEnd: 1, startSec: 0, durationSec: 1, pulses: [{ atSec: 0.5, durationMs: 20, intensity: 0.7 }] }]"),
        "hostModule must emit exitHapticTracks, data-pr-exit-ms, and presentationHapticTracks:\n{}",
        app_bundle.module_js
    );

    // 2. Canvas island element (`shader-paint`) carrying presentation follow or exit haptic tracks
    //    must fail closed with WebDomError::Unsupported rather than silently dropping them.
    let foil_wgsl = r#"struct Inputs {
    shimmer: f32,
}
@group(1) @binding(0) var<uniform> input: Inputs;
fn paint(p: NuxPaint) -> vec4<f32> {
    return vec4<f32>(input.shimmer, 0.7, 1.0, 1.0);
}
"#;
    let island_pres_pr = r#"use shader-paint from "nux/graphics"

keyframes island_pres_haptic
  haptic
    50% duration=25ms intensity=0.8

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close) presentation="custom"

component Home
  props
    close: action
  view
    column id="island_col" width=240 height=120 animation="island_pres_haptic" animation-timeline="-primer-presentation"
      shader-paint "shaders/foil.wgsl" opacity=0.9 shimmer=0.8
      text "Shader"
      button press=close
        text "Close"
"#;
    let pres_plan = compile_source(&[("main.pr", island_pres_pr), ("shaders/foil.wgsl", foil_wgsl)], "main");
    let pres_err = compile_plan(&pres_plan).expect_err("canvas island with presentation follow haptics must fail closed");
    assert!(
        matches!(pres_err, primer_web_dom::WebDomError::Unsupported(_)),
        "expected WebDomError::Unsupported for canvas island presentation haptics, got {pres_err:?}"
    );

    let island_exit_pr = r#"use shader-paint from "nux/graphics"

keyframes island_exit_haptic
  haptic
    30ms duration=20ms intensity=0.75

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  state open = true
  action hide
    open = false
  view
    column
      if open
        column id="island_exit" width=240 height=120 -primer-exit-animation="island_exit_haptic"
          shader-paint "shaders/foil.wgsl" opacity=0.9 shimmer=0.8
          text "Bye"
      button press=hide
        text "Hide"
      button press=close
        text "Close"
"#;
    let exit_plan = compile_source(&[("main.pr", island_exit_pr), ("shaders/foil.wgsl", foil_wgsl)], "main");
    let exit_err = compile_plan(&exit_plan).expect_err("canvas island with exit haptics must fail closed");
    assert!(
        matches!(exit_err, primer_web_dom::WebDomError::Unsupported(_)),
        "expected WebDomError::Unsupported for canvas island exit haptics, got {exit_err:?}"
    );

    // 3. Conditional `if open` descendant (`ElementAt::Arm`) inside a `shader-paint` canvas island
    //    carrying exit or presentation haptics must ALSO fail closed via arm->region->holder walk.
    let island_arm_exit_pr = r#"use shader-paint from "nux/graphics"

keyframes arm_exit_haptic
  haptic
    30ms duration=20ms intensity=0.75

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Home
  props
    close: action
  state open = true
  action hide
    open = false
  view
    column
      column id="island_holder" width=240 height=120
        shader-paint "shaders/foil.wgsl" opacity=0.9 shimmer=0.8
        if open
          box id="cond_child" -primer-exit-animation="arm_exit_haptic"
            text "ConditionalChild"
      button press=hide
        text "Hide"
      button press=close
        text "Close"
"#;
    let arm_exit_plan = compile_source(&[("main.pr", island_arm_exit_pr), ("shaders/foil.wgsl", foil_wgsl)], "main");
    let arm_exit_err = compile_plan(&arm_exit_plan).expect_err("conditional child inside canvas island with exit haptics must fail closed");
    assert!(
        matches!(arm_exit_err, primer_web_dom::WebDomError::Unsupported(_)),
        "expected WebDomError::Unsupported for conditional canvas-island descendant exit haptics, got {arm_exit_err:?}"
    );

    let island_arm_pres_pr = r#"use shader-paint from "nux/graphics"

keyframes arm_pres_haptic
  haptic
    50% duration=20ms intensity=0.8

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close) presentation="custom"

component Home
  props
    close: action
  state open = true
  view
    column
      column id="island_holder" width=240 height=120
        shader-paint "shaders/foil.wgsl" opacity=0.9 shimmer=0.8
        if open
          box id="cond_pres" animation="arm_pres_haptic" animation-timeline="-primer-presentation"
            text "ConditionalPres"
      button press=close
        text "Close"
"#;
    let arm_pres_plan = compile_source(&[("main.pr", island_arm_pres_pr), ("shaders/foil.wgsl", foil_wgsl)], "main");
    let arm_pres_err = compile_plan(&arm_pres_plan).expect_err("conditional child inside canvas island with presentation haptics must fail closed");
    assert!(
        matches!(arm_pres_err, primer_web_dom::WebDomError::Unsupported(_)),
        "expected WebDomError::Unsupported for conditional canvas-island descendant presentation haptics, got {arm_pres_err:?}"
    );
}

#[test]
fn external_library_host_widgets_emit_typed_props_and_events_without_enabling_raw_host_features() {
    use primer_compile::{CatalogSpec, CheckOptions, ExternalPackages, Header, HostFeatures, check_with_options, emit_for_host};

    let ui_lib = "\
export shape GridRow
  id: string
  cells: string[]

export tag acme-grid host=\"acme-ui\"
  rows: GridRow[]
  selected_id: option<string>
  sort_dir: enum<\"asc\", \"desc\">
  loading: boolean
  event on_select(id: string)
  event on_sort(key: string, dir: string)
  event on_load_more()
";

    let app_pr = "\
use GridRow, acme-grid from \"acme/ui\"

routes nav
  home \"/\"

event client opened()

component App
  state selected: option<string> = none
  state sort_key = \"name\"
  state page = 1

  derive rows = [
    GridRow(id=\"r1\", cells=[\"Alpha\", \"Running\"])
  ]

  on opened
    start

  action start
    nav = push(nav, path(\"home\"))

  action pick(id: string)
    selected = some(id)

  action load_more
    page = page + 1

  view
    for e in stack(nav) key=e.id
      Home(rows=rows, selected=selected, pick=pick, load_more=load_more)

component Home
  props
    rows: GridRow[]
    selected: option<string>
    pick: action(string)
    load_more: action
  state sort_key = \"name\"
  action sort_by(key: string, dir: string)
    sort_key = key
  view
    column
      acme-grid rows=rows selected_id=selected sort_dir=\"asc\" loading=false on_select=pick on_sort=sort_by on_load_more=load_more
";

    let files = [("main.pr", app_pr)];
    let checked = check_with_options(
        &files,
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["acme"],
                modules: &[("acme/ui", ui_lib)],
                ..Default::default()
            },
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("widget app should check:\n{}", r.text(&files)));
    let header = Header {
        app: "widget-test",
        experience: "widget-test",
        version: 1,
    };
    let host = emit_for_host(&checked, &files, &header).expect("emit_for_host");

    // 1. Default CompileOptions (`allow_library_widgets: false`) must fail closed.
    let err = compile_plan_with_options(&host.plan, &CompileOptions::default())
        .expect_err("library widgets require CompileOptions::allow_library_widgets");
    assert!(
        matches!(err, primer_web_dom::WebDomError::Unsupported(_)),
        "expected WebDomError::Unsupported, got {err:?}"
    );

    // 2. Enabling `allow_library_widgets: true` with `allow_host_features: false` succeeds
    //    and emits typed props + custom event handlers for `acme-grid`.
    let bundle = compile_plan_with_options(
        &host.plan,
        &CompileOptions {
            allow_host_features: false,
            allow_library_widgets: true,
            ..CompileOptions::default()
        },
    )
    .expect("compile_plan_with_options with allow_library_widgets=true");

    assert!(
        bundle.module_js.contains("hostModule(\"acme-grid\",")
            && bundle.module_js.contains("props: {")
            && bundle.module_js.contains("handlers: {"),
        "expected hostModule for acme-grid:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("\"rows\"")
            && bundle.module_js.contains("\"selected_id\"")
            && bundle.module_js.contains("\"sort_dir\"")
            && bundle.module_js.contains("\"loading\""),
        "expected declared widget props in emitted module_js:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("\"on_select\"")
            && bundle.module_js.contains("\"on_sort\"")
            && bundle.module_js.contains("\"on_load_more\""),
        "expected declared widget events in emitted module_js:\n{}",
        bundle.module_js
    );

    // 3. `allow_library_widgets: true` with `allow_host_features: false` MUST STILL refuse
    //    arbitrary `[modules]` custom host tags and `hatch=`.
    let raw_host_pr = "\
routes nav
  home \"/\"

component App
  view
    for e in stack(nav) key=e.id
      RawHome()

component RawHome
  view
    column hatch=\"escape\"
      custom-host title=\"nope\"
";
    let raw_files = [("main.pr", raw_host_pr)];
    let raw_checked = check_with_options(
        &raw_files,
        CheckOptions {
            catalog: CatalogSpec::STANDALONE,
            host_features: HostFeatures {
                allow_hatches: true,
                allow_host_modules: true,
                host_modules: &["custom-host"],
            },
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("raw host app should check under STANDALONE:\n{}", r.text(&raw_files)));
    let raw_host = emit_for_host(&raw_checked, &raw_files, &header).expect("emit raw host");
    let raw_err = compile_plan_with_options(
        &raw_host.plan,
        &CompileOptions {
            allow_host_features: false,
            allow_library_widgets: true,
            ..CompileOptions::default()
        },
    )
    .expect_err("allow_library_widgets must NOT admit raw hatches or custom [modules] tags");
    assert!(
        matches!(raw_err, primer_web_dom::WebDomError::Unsupported(_)),
        "expected WebDomError::Unsupported, got {raw_err:?}"
    );
}

#[test]
fn univ_7324_svg_emits_real_viewbox_and_preserve_aspect_ratio() {
    let source = r##"routes nav
  home "/"

component App
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state big = false
  view
    column width=300 height=400
      svg id="sliced" viewBox="10 20 300 280" width=60 preserveAspectRatio="xMinYMax slice"
        circle cx=150 cy=140 r=80 fill=#e28743
      svg id="responsive" viewBox="0 0 300 280" width="100%" height="100%" preserveAspectRatio="none"
        rect x=0 y=0 width=300 height=280 fill=#111111
      svg id="auto_ratio" viewBox="0 0 300 280" width="50%"
        circle cx=150 cy=140 r=80 fill=#222222
      svg id="bound_size" viewBox="0 0 300 280" width=(big ? 160 : 80) height=(big ? 140 : 70)
        circle cx=150 cy=140 r=80 fill=#333333
      svg id="bound_limits" viewBox="0 0 300 280" width="100%" max-width=(big ? 160 : 80) aspect-ratio=(big ? 2 : 1)
        circle cx=150 cy=140 r=80 fill=#444444
      svg id="bound_flex_border" viewBox="0 0 24 24" flex=(big ? 2 : 1) border-left-width=(big ? 8 : 0)
        circle cx=12 cy=12 r=8 fill=#555555
      svg id="dashed_border" viewBox="0 0 24 24" width=32 height=32 border-style="dashed" border-right-width=(big ? 6 : 0)
        circle cx=12 cy=12 r=8 fill=#666666
      svg id="static_dashed_border" viewBox="0 0 24 24" width=32 height=32 border-style="dashed" border-right-width=6
        circle cx=12 cy=12 r=8 fill=#777777
"##;
    let plan = compile_source(&[("main.pr", source)], "main");
    let bundle = compile_plan(&plan).expect("compile_plan");
    assert!(
        bundle.module_js.contains("viewBox: \"10 20 300 280\""),
        "expected static svg real viewBox in module_js:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("preserveAspectRatio: \"xMinYMax slice\""),
        "expected preserveAspectRatio=\"xMinYMax slice\" in module_js:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("viewBox: \"0 0 300 280\""),
        "expected responsive svg real viewBox in module_js:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("preserveAspectRatio: \"none\""),
        "expected preserveAspectRatio=\"none\" in module_js:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("\"width\": () =>")
            && bundle.module_js.contains("\"height\": () =>")
            && bundle.module_js.contains("\"max-width\": () =>")
            && bundle.module_js.contains("\"aspect-ratio\": () =>")
            && bundle.module_js.contains("\"flex\": () =>")
            && bundle.module_js.contains("\"border-left-width\": () =>")
            && bundle.module_js.contains("\"border-left-style\": () =>")
            && !bundle.module_js.contains("\"border-right-style\": () =>"),
        "expected bound dynamic sizing style entries and default border-style only when unspecified in module_js:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.styles_css.contains("border-width: 0;") && bundle.styles_css.contains("border-style: dashed;"),
        "expected explicit border-style to zero unspecified sides in styles_css:\n{}",
        bundle.styles_css
    );
    let static_rule = bundle
        .styles_css
        .lines()
        .find(|line| line.contains("border-right-width: 6px;"))
        .expect("static dashed border rule with border-right-width: 6px");
    let reset_pos = static_rule.find("border-width: 0;").expect("border-width: 0 reset");
    let right_pos = static_rule.find("border-right-width: 6px;").expect("border-right-width: 6px");
    assert!(
        reset_pos < right_pos,
        "border-width: 0 reset must precede static border-right-width: 6px in rule:\n{static_rule}"
    );
    assert!(
        bundle.styles_css.contains("aspect-ratio:"),
        "expected automatic aspect-ratio CSS for responsive svg:\n{}",
        bundle.styles_css
    );
}

#[test]
fn univ_8924_presentation_cover_emits_cover_kf_range_and_haptics() {
    let main_pr = r#"
keyframes cover_fade_out
  0% opacity=1
  100% opacity=0
  haptic
    50% duration=20ms intensity=0.6

keyframes cover_haptic_only
  haptic
    40% duration=15ms intensity=0.5

keyframes arrive_fade_in
  0% opacity=0
  100% opacity=1

routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action go_detail
    nav = push(nav, path("detail"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(next=go_detail) presentation="cover"
      if e.name == "detail"
        Detail(close=close) presentation="custom"

component Home
  props
    next: action
  view
    column
      box id="outgoing_copy" animation="cover_fade_out linear" animation-timeline="-primer-presentation-cover" animation-range="0% 45%"
        text "Outgoing"
      box id="cover_haptic" animation="cover_haptic_only linear" animation-timeline="-primer-presentation-cover"
        text "Haptic"
      button press=next
        text "Next"

component Detail
  props
    close: action
  view
    column
      box id="incoming_copy" animation="arrive_fade_in linear" animation-timeline="-primer-presentation" animation-range="55% 100%"
        text "Incoming"
      button press=close
        text "Close"
"#;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile presentation cover web DOM");
    assert!(!bundle.manifest.has_canvas_islands);
    assert!(
        bundle.module_js.contains("\"data-pr-pres-cover-kf\": \"pr-kf-f0\"")
            && bundle.module_js.contains("\"data-pr-pres-cover-range\": \"0 0.45\""),
        "outgoing copy must emit data-pr-pres-cover-kf and data-pr-pres-cover-range:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("\"data-pr-pres-kf\": \"pr-kf-f2\"")
            && bundle.module_js.contains("\"data-pr-pres-range\": \"0.55 1\""),
        "incoming copy must emit data-pr-pres-kf and data-pr-pres-range:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("cover: true, rangeStart: 0, rangeEnd: 0.45")
            && bundle.module_js.contains("cover: true, rangeStart: 0, rangeEnd: 1"),
        "cover presentation haptic tracks must carry cover: true:\n{}",
        bundle.module_js
    );
    assert!(
        !bundle.module_js.contains("\"data-pr-pres-cover-kf\": \"pr-kf-f1\""),
        "haptic-only cover follow must NOT emit dangling data-pr-pres-cover-kf:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.styles_css.contains("@keyframes pr-kf-f0")
            && bundle.styles_css.contains("@keyframes pr-kf-f2"),
        "expected @keyframes for cover and arrive presentation follows:\n{}",
        bundle.styles_css
    );
}

#[test]
fn univ_8924_multi_heading_presentation_cover_emits_distinct_target_keyframes() {
    let main_pr = r##"
keyframes split_cover
  "title"
    0% opacity=1 background-color="#112233"
    100% opacity=0 background-color="#445566"
  "subtitle"
    0% translate="0 0"
    100% translate="0 24"

keyframes single_multi_slot
  0% opacity=1 background-color="#111111"
  100% opacity=0 background-color="#222222"

keyframes own_opacity
  0% opacity=1
  100% opacity=0.25

routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action go_detail
    nav = push(nav, path("detail"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(next=go_detail) presentation="cover"
      if e.name == "detail"
        Detail(close=close) presentation="custom"

component Home
  props
    next: action
  view
    column id="hero_wrap" animation="split_cover linear" animation-timeline="-primer-presentation-cover" animation-range="0% 45%"
      box id="title" background-color="#112233"
        text "Title"
      box id="subtitle" animation="own_opacity linear" animation-timeline="-primer-presentation-cover" animation-range="20% 80%"
        text "Subtitle"
      box id="single_box" background-color="#111111" animation="single_multi_slot linear" animation-timeline="-primer-presentation-cover"
        text "Single"
      button press=next
        text "Next"

component Detail
  props
    close: action
  view
    column
      button press=close
        text "Close"
"##;

    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile multi-heading presentation cover");
    let title_idx = bundle.module_js.find("id: \"title\"").expect("title element");
    let subtitle_idx = bundle.module_js.find("id: \"subtitle\"").expect("subtitle element");
    let single_idx = bundle.module_js.find("id: \"single_box\"").expect("single_box element");
    let title_slice = &bundle.module_js[title_idx..subtitle_idx];
    let subtitle_slice = &bundle.module_js[subtitle_idx..single_idx];
    let single_slice = &bundle.module_js[single_idx..];

    let extract_kf = |slice: &str, label: &str| -> String {
        let marker = "\"data-pr-pres-cover-kf\": \"";
        let start = slice.find(marker).unwrap_or_else(|| panic!("{label} missing cover kf:\n{slice}")) + marker.len();
        let rest = &slice[start..];
        let end = rest.find('"').expect("closing quote");
        rest[..end].to_owned()
    };
    let title_kf = extract_kf(title_slice, "title");
    let subtitle_kfs = extract_kf(subtitle_slice, "subtitle");
    let single_kf = extract_kf(single_slice, "single_box");
    let subtitle_parts: Vec<&str> = subtitle_kfs.split(',').collect();
    assert_eq!(
        subtitle_parts.len(),
        2,
        "subtitle targeted by both parent heading (translate) and own cover animation (opacity) must preserve both keyframe names: {subtitle_kfs}"
    );
    assert!(
        subtitle_slice.contains("\"data-pr-pres-cover-range\": \"0 0.45,0.2 0.8\"")
            || subtitle_slice.contains("\"data-pr-pres-cover-range\": \"0.2 0.8,0 0.45\""),
        "subtitle must preserve per-follow ranges aligned with keyframe names:\n{subtitle_slice}"
    );
    let subtitle_heading_kf = subtitle_parts
        .iter()
        .copied()
        .find(|kf| kf.starts_with("pr-kf-f0-e"))
        .expect("parent heading keyframe on subtitle");
    let subtitle_own_kf = subtitle_parts
        .iter()
        .copied()
        .find(|kf| *kf != subtitle_heading_kf)
        .expect("own keyframe on subtitle");
    assert_ne!(title_kf, subtitle_heading_kf, "distinct visual headings must get distinct keyframe names");
    assert!(title_kf.starts_with("pr-kf-f0-e"), "multi-element title kf expected pr-kf-f0-e*: {title_kf}");
    assert!(single_kf.starts_with("pr-kf-f") && !single_kf.contains("-e"), "single-element multi-slot follow must keep single rule: {single_kf}");

    let extract_rule = |name: &str| -> &str {
        let needle = format!("@keyframes {name} {{");
        let start = bundle.styles_css.find(&needle).unwrap_or_else(|| panic!("missing {needle} in:\n{}", bundle.styles_css));
        let rest = &bundle.styles_css[start..];
        let end = rest.find("\n}\n").map(|i| i + 2).unwrap_or(rest.len());
        &rest[..end]
    };
    let title_rule = extract_rule(&title_kf);
    let subtitle_heading_rule = extract_rule(subtitle_heading_kf);
    let subtitle_own_rule = extract_rule(subtitle_own_kf);
    let single_rule = extract_rule(&single_kf);
    assert!(
        title_rule.contains("opacity:") && title_rule.contains("background-color:") && !title_rule.contains("transform:"),
        "title keyframe rule must merge both opacity and background-color (not subtitle's transform):\n{title_rule}"
    );
    assert!(
        subtitle_heading_rule.contains("transform:") && !subtitle_heading_rule.contains("opacity:") && !subtitle_heading_rule.contains("background-color:"),
        "subtitle heading keyframe rule must contain only transform:\n{subtitle_heading_rule}"
    );
    assert!(
        subtitle_own_rule.contains("opacity:") && !subtitle_own_rule.contains("transform:"),
        "subtitle own keyframe rule must contain only opacity:\n{subtitle_own_rule}"
    );
    assert!(
        single_rule.contains("opacity:") && single_rule.contains("background-color:"),
        "single-element multi-slot keyframe rule must keep BOTH opacity and background-color:\n{single_rule}"
    );
}

#[test]
fn snapped_controlled_scroll_lowers_to_css_scroll_snap_and_reactive_sync() {
    let files = [(
        "main.pr",
        "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    show
  action show
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home()  presentation=\"cover\"

component Home
  state page = 0
  state list_offset = 0

  action set_page(next: number)
    page = next

  action jump_down
    list_offset = 240

  view
    column height=\"100%\"
      scroll id=\"pages\" axis=\"x\" snap=\"page\" snap-align=\"center\" index=page change=set_page height=200
        row height=\"100%\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"One\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Two\"
      scroll id=\"jump_list\" flex=1 scroll-to=list_offset
        column
          button id=\"jump\" press=jump_down
            text \"Jump\"
",
    )];
    let plan = compile_source(&files, "main");
    let bundle = compile_plan(&plan).expect("snapped scroll must compile to AOT web DOM");

    assert!(
        bundle.styles_css.contains("scroll-snap-type: x mandatory;"),
        "expected CSS scroll-snap-type on horizontal pager:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.styles_css.contains("scroll-snap-align: center; scroll-snap-stop: always;"),
        "expected CSS scroll-snap-align + scroll-snap-stop on pager children:\n{}",
        bundle.styles_css
    );
    assert!(
        bundle.module_js.contains("scrollend")
            && bundle.module_js.contains("scrollTo")
            && bundle.module_js.contains("_reported"),
        "expected controlled scroll sync + echo guard in module_js:\n{}",
        bundle.module_js
    );
    // P1 #2: deferred initial mount via requestAnimationFrame / cancelAnimationFrame when disconnected or unmeasured.
    assert!(
        bundle.module_js.contains("el.isConnected")
            && bundle.module_js.contains("requestAnimationFrame")
            && bundle.module_js.contains("cancelAnimationFrame"),
        "expected rAF deferred mount guard in module_js:\n{}",
        bundle.module_js
    );
    // P1 #3: getBoundingClientRect() relative geometry instead of offsetParent-dependent offsetLeft/offsetTop.
    assert!(
        bundle.module_js.contains("getBoundingClientRect()")
            && !bundle.module_js.contains("offsetLeft")
            && !bundle.module_js.contains("offsetTop"),
        "expected getBoundingClientRect() stop calculation without offsetLeft/offsetTop:\n{}",
        bundle.module_js
    );
    // P1 #4: window-level pointerup/pointercancel listeners so releasing outside el never locks _dragging.
    assert!(
        bundle.module_js.contains("window.addEventListener(\"pointerup\", _up)")
            && bundle.module_js.contains("window.addEventListener(\"pointercancel\", _up)")
            && bundle.module_js.contains("window.removeEventListener(\"pointerup\", _up)")
            && bundle.module_js.contains("window.removeEventListener(\"pointercancel\", _up)"),
        "expected window pointerup/pointercancel registration & cleanup:\n{}",
        bundle.module_js
    );
    // P2 #9: mid-drag and programmatic smooth-scroll suppression + clearTimeout inside _commit.
    assert!(
        bundle.module_js.contains("clearTimeout(_timer); if (_dragging) return; if (_prog)")
            && bundle.module_js.contains("el.addEventListener(\"wheel\", _wheel"),
        "expected _dragging + _prog suppression and clearTimeout in _commit:\n{}",
        bundle.module_js
    );
}

#[test]
fn opt_in_element_sources_emit_data_pr_attrs_on_dom_and_library_widgets() {
    use primer_compile::{
        CatalogSpec, CheckOptions, ExternalPackages, Header, check_with_options, emit_for_host,
    };
    use primer_web_dom::ElementSourceAttr;
    use std::collections::BTreeMap;

    let widget_lib_pr = "\
shape GridRow
  id: string
  label: string

tag acme-grid host=\"acme-ui\"
  rows: GridRow[]
  event on_select(id: string)
";
    let app_pr = "\
use GridRow, acme-grid from \"acme/ui\"

routes nav
  home \"/\"

component App
  state show_banner = true
  state items = [GridRow(id=\"r1\", label=\"Alpha\")]

  action select_row(id: string)
    show_banner = not show_banner

  view
    for e in stack(nav) key=e.id
      Home(show_banner=show_banner, items=items, on_pick=select_row)

component Home
  props
    show_banner: boolean
    items: GridRow[]
    on_pick: action(string)

  view
    column id=\"home_root\"
      text \"Overview\"
      if show_banner
        button id=\"cta\" press=on_pick(\"r1\")
          text \"Inspect\"
      for row in items key=row.id
        text row.label
      acme-grid rows=items on_select=on_pick
";

    let files = [("main.pr", app_pr)];
    let checked = check_with_options(
        &files,
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["acme"],
                modules: &[("acme/ui", widget_lib_pr)],
                ..Default::default()
            },
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("app should check:\n{}", r.text(&files)));

    let header = Header {
        app: "source-attr-test",
        experience: "source-attr-test",
        version: 1,
    };
    let host = emit_for_host(&checked, &files, &header).expect("emit_for_host");

    // 1. Default empty `element_sources` produces byte-identical output and omits all `data-pr-src`.
    let baseline_a = compile_plan_with_options(
        &host.plan,
        &CompileOptions {
            allow_host_features: false,
            allow_library_widgets: true,
            ..CompileOptions::default()
        },
    )
    .expect("baseline compile A");
    let baseline_b = compile_plan_with_options(
        &host.plan,
        &CompileOptions {
            allow_host_features: false,
            allow_library_widgets: true,
            element_sources: BTreeMap::new(),
            ..CompileOptions::default()
        },
    )
    .expect("baseline compile B");
    assert_eq!(baseline_a.module_js, baseline_b.module_js);
    assert_eq!(baseline_a.styles_css, baseline_b.styles_css);
    assert!(!baseline_a.module_js.contains("data-pr-src"));
    assert!(!baseline_a.module_js.contains("data-pr-tag"));
    assert!(!baseline_a.module_js.contains("data-pr-component"));

    // 2. Populate `element_sources` from `host.map` using `ElementKey` `(component.0, element)`.
    let mut element_sources = BTreeMap::new();
    for comp in &host.map.components {
        for el in &comp.elements {
            let file_path = host
                .map
                .files
                .get(el.at.file as usize)
                .map_or("main.pr", |f| f.path.as_str());
            let line = el.at.span.start.line.max(1);
            element_sources.insert(
                (el.key.component.0, el.key.element),
                ElementSourceAttr {
                    src: format!("tools/demo/{file_path}:{line}"),
                    tag: el.tag.clone(),
                    component: Some(comp.name.clone()),
                },
            );
        }
    }

    let attributed = compile_plan_with_options(
        &host.plan,
        &CompileOptions {
            allow_host_features: false,
            allow_library_widgets: true,
            element_sources,
            ..CompileOptions::default()
        },
    )
    .expect("attributed compile with allow_host_features=false");

    // Regular DOM elements (root column, text, conditional button inside `if`) carry attributes.
    assert!(
        attributed.module_js.contains("\"data-pr-tag\": \"column\"")
            && attributed.module_js.contains("\"data-pr-tag\": \"button\"")
            && attributed.module_js.contains("\"data-pr-tag\": \"text\"")
            && attributed.module_js.contains("\"data-pr-component\": \"Home\"")
            && attributed.module_js.contains("\"data-pr-src\": \"tools/demo/main.pr:"),
        "expected data-pr-src/tag/component on regular & conditional DOM elements:\n{}",
        attributed.module_js
    );

    // Library widget (`acme-grid`) carries `data-pr-src`, `data-pr-tag`, and `data-pr-component`
    // in its `hostModule(..., { attrs: { ... } })` options even with `allow_host_features: false`.
    let widget_start = attributed
        .module_js
        .find("hostModule(\"acme-grid\",")
        .expect("acme-grid hostModule call");
    let widget_slice = &attributed.module_js[widget_start..];
    assert!(
        widget_slice.contains("attrs: {")
            && widget_slice.contains("\"data-pr-tag\": \"acme-grid\"")
            && widget_slice.contains("\"data-pr-component\": \"Home\"")
            && widget_slice.contains("\"data-pr-src\": \"tools/demo/main.pr:"),
        "expected data-pr-src/tag/component on library widget root attrs:\n{widget_slice}"
    );
}

#[test]
fn emits_live_push_route_for_router_navigate_legacy_and_single_view_plans() {
    // 1. Flat router-based Primer Tool without `on navigate` and without any `open(...)` call in Primer source:
    //    must still import `routerOpen` + `routerPath` and emit live `pushRoute`.
    let flat_tool_pr = r#"
routes nav
  home "/"
  detail "/experiments/:id"
  notfound "/404"

component App
  task boot  when depth(nav) == 0
    change(open_home)

  action open_home
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Page(label="home")
      if e.name == "detail"
        Page(label=`${e.params.id}:${query(e, "tab")}`)
      if e.name == "notfound"
        Page(label="404")

component Page
  props
    label: string
  view
    text label
"#;
    let flat_plan = compile_source(&[("main.pr", flat_tool_pr)], "main");
    let flat_bundle = compile_plan(&flat_plan).expect("compile flat router tool");
    assert!(
        flat_bundle.module_js.contains("function resolveRoutePush(route, params, query) {"),
        "router bundle must emit resolveRoutePush helper:\n{}",
        flat_bundle.module_js
    );
    assert!(
        flat_bundle.module_js.contains("routerOpen") && flat_bundle.module_js.contains("routerPath"),
        "flat router bundle without open() call must still import routerOpen and routerPath:\n{}",
        flat_bundle.module_js
    );
    assert!(
        flat_bundle.module_js.contains(
            "pushRoute(route, params, query) { if (endedSig.peek()) return false; const _r = resolveRoutePush(route, params, query); if (!_r) return false; slots[0].set(routerOpen(slots[0].peek(), routerPath(_r[0], _r[1], _r[2]), STACK_ROUTES)); return true; },"
        ),
        "flat router bundle must emit live routerOpen pushRoute:\n{}",
        flat_bundle.module_js
    );

    // 1b. Nested router-based Primer Tool (`home` -> `detail` -> `metrics`): preserves parent/fills in STACK_ROUTES.
    let nested_tool_pr = r#"
routes nav
  home "/"
    detail "/experiments/:id"
      metrics "/experiments/:id/metrics"

component App
  task boot  when depth(nav) == 0
    change(open_home)

  action open_home
    nav = push(nav, path("home"))

  action open_metrics(id: string)
    nav = open(nav, path("metrics", id))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Page(label="home", go_metrics=open_metrics)
      if e.name == "detail"
        Page(label=e.params.id, go_metrics=open_metrics)
      if e.name == "metrics"
        Page(label=`${e.params.id}:${query(e, "tab")}`, go_metrics=open_metrics)

component Page
  props
    label: string
    go_metrics: action(string)
  view
    column
      text label
      button press=go_metrics("exp_1")
        text "Metrics"
"#;
    let nested_plan = compile_source(&[("main.pr", nested_tool_pr)], "main");
    let nested_bundle = compile_plan(&nested_plan).expect("compile nested router tool");
    assert!(
        nested_bundle.module_js.contains("name: \"metrics\", path: \"/experiments/:id/metrics\"")
            && nested_bundle.module_js.contains("parent: 1, fills: [0]"),
        "nested router bundle must preserve parent/fills chain metadata:\n{}",
        nested_bundle.module_js
    );
    assert!(
        nested_bundle.module_js.contains(
            "pushRoute(route, params, query) { if (endedSig.peek()) return false; const _r = resolveRoutePush(route, params, query); if (!_r) return false; slots[0].set(routerOpen(slots[0].peek(), routerPath(_r[0], _r[1], _r[2]), STACK_ROUTES)); return true; },"
        ),
        "nested router bundle must emit live routerOpen pushRoute:\n{}",
        nested_bundle.module_js
    );

    // 2. Router-based Experience WITH `on navigate`: delegates Location to the navigate action.
    let nav_pr = r#"
use navigate from "nux/app"

routes nav
  home "/"
  detail "/items/:id"

event client opened()

component App
  on opened
    start

  on navigate
    follow

  action start
    nav = push(nav, path("home"))

  action follow(loc: Location)
    nav = go(nav, loc)

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Page(label="home")
      if e.name == "detail"
        Page(label=e.params.id)

component Page
  props
    label: string
  view
    text label
"#;
    let nav_plan = compile_source(&[("main.pr", nav_pr)], "main");
    let nav_bundle = compile_plan(&nav_plan).expect("compile on-navigate plan");
    assert!(
        nav_bundle.module_js.contains("function resolveRoutePush(route, params, query) {"),
        "on-navigate bundle must emit resolveRoutePush:\n{}",
        nav_bundle.module_js
    );
    assert!(
        nav_bundle.module_js.contains("actions[1](routerPath(_r[0], _r[1], _r[2])); return true;"),
        "on-navigate bundle must dispatch Location to navigate action:\n{}",
        nav_bundle.module_js
    );
    assert!(
        !nav_bundle.module_js.contains("routerOpen("),
        "on-navigate bundle should delegate to navigate action instead of bypassing it with routerOpen:\n{}",
        nav_bundle.module_js
    );

    // 3. Legacy non-router route-stack plan (`tables.routes` non-empty, `tables.router` None).
    let mut legacy_builder = primer_plan::Builder::new("nuxie.test", "legacy_routes", 1);
    let home_comp = legacy_builder.component("Home");
    let detail_comp = legacy_builder.component("Detail");
    legacy_builder.route("home", home_comp, primer_plan::Presentation::Push);
    legacy_builder.route("detail", detail_comp, primer_plan::Presentation::Push);
    let legacy_plan = primer_plan::Plan::load(
        legacy_builder.finish(),
        &primer_plan::Provides::nothing(),
    )
    .expect("legacy plan loads");
    let legacy_bundle = compile_plan(&legacy_plan).expect("compile legacy route stack");
    assert!(
        !legacy_bundle.module_js.contains("function resolveRoutePush("),
        "legacy route bundle should not emit router resolveRoutePush:\n{}",
        legacy_bundle.module_js
    );
    assert!(
        legacy_bundle.module_js.contains("pushRoute(route, _params, _query) {")
            && legacy_bundle.module_js.contains("presentRoute(_idx, false); return true;"),
        "legacy route bundle must emit ROUTE_NAMES pushRoute:\n{}",
        legacy_bundle.module_js
    );

    // 4. Single-view plan with no router and no legacy routes: returns false cleanly.
    let mut single_builder = primer_plan::Builder::new("nuxie.test", "single_view", 1);
    let _root_comp = single_builder.component("Root");
    let single_plan = primer_plan::Plan::load(
        single_builder.finish(),
        &primer_plan::Provides::nothing(),
    )
    .expect("single-view plan loads");
    let single_bundle = compile_plan(&single_plan).expect("compile single-view plan");
    assert!(
        !single_bundle.module_js.contains("function resolveRoutePush("),
        "single-view bundle must not emit resolveRoutePush:\n{}",
        single_bundle.module_js
    );
    assert!(
        single_bundle.module_js.contains("pushRoute() { return false; },"),
        "single-view bundle must emit no-op pushRoute returning false:\n{}",
        single_bundle.module_js
    );
}

#[test]
fn wave1_type_aliases_exhaustive_enum_match_and_option_ergonomics_emit_web_dom_js() {
    let types_pr = r#"export type Tier = enum<"free", "pro", "team">

export shape Profile
  nick: option<string>
  name: string
"#;
    let reexport_pr = r#"export use Tier, Profile from "types"
"#;
    let main_pr = r#"use Tier, Profile from "reexport"

routes nav
  home "/"

event client opened()

component App
  state tier: Tier = "free"
  state user: option<Profile> = none
  state fallback: option<string> = none
  state clicks = 0

  derive tier_label = match tier { case "free" => "Free", case "pro", "team" => "Paid" }
  derive greeting =
    match tier
      case "free" => "Welcome"
      case "pro" => "Welcome Pro"
      case "team" => "Welcome Team"
  derive display_name = user?.nick ?? fallback ?? user?.name ?? "Guest"

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action bump
    match tier
      case "free"
      case "pro", "team"
        clicks = clicks + 1

  view
    for e in stack(nav) key=e.id
      Home(tier=tier, label=tier_label, greeting=greeting, name=display_name, bump=bump)

component Home
  props
    tier: Tier
    label: string
    greeting: string
    name: string
    bump: action

  view
    column
      text label
      text greeting
      text name
      match tier
        case "free" => text "Upgrade"
        case "pro", "team" => text "Active"
      button press=bump
        text "Bump"
"#;
    let plan = compile_source(
        &[("main.pr", main_pr), ("reexport.pr", reexport_pr), ("types.pr", types_pr)],
        "main",
    );
    let bundle = compile_plan(&plan).expect("compile Wave 1 web-dom bundle");
    assert!(
        bundle.module_js.contains("matchArm("),
        "expected view enum matchArm in web-dom JS:\n{}",
        bundle.module_js
    );
}

#[test]
fn wave2_shorthand_defaults_and_optional_auto_wrapping_emit_web_dom_js() {
    let main_pr = r#"type Tone = enum<"neutral", "accent">

shape CardConfig
  title: string = "Untitled"
  tone: Tone = "neutral"
  subtitle: option<string>

routes nav
  home "/"

event client opened()

component App
  state tone: Tone = "accent"
  state selected: option<string> = "starter"
  derive cfg = CardConfig(tone, subtitle="Popular")

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action pick
    selected = "pro"

  view
    for e in stack(nav) key=e.id
      Home(cfg, pick)

component Home
  props
    cfg: CardConfig
    pick: action
    badge: string = "New"
    note: option<string>

  view
    column
      text cfg.title
      text badge
      text (note ?? cfg.subtitle ?? "Empty")
      button press=pick
        text "Select"
"#;
    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile Wave 2 web-dom bundle");
    assert!(
        bundle.module_js.contains("\"Untitled\"") && bundle.module_js.contains("\"New\""),
        "expected materialized default literals in web-dom JS:\n{}",
        bundle.module_js
    );
}

#[test]
fn wave3_mutation_then_else_and_parse_builtins_emit_web_dom_js() {
    let main_pr = r#"shape Pong
  label: string

send ping(tag: string): Pong  needs client

routes nav
  home "/"

event client opened()

component App
  state label = ""
  state err_code = ""
  state raw_mm = "04"
  state raw_int = "-42"
  state raw_num = "3.5"

  derive mm = parse_digits(raw_mm, 2) ?? 0
  derive n = parse_int(raw_int) ?? 0
  derive r = parse_number(raw_num) ?? 0

  mutation pong: Pong  then on_pong  else on_pong_failed

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action go
    send pong = ping("hi")

  action on_pong(res: Pong)
    label = res.label

  action on_pong_failed(err: Failure)
    err_code = err.code

  view
    for e in stack(nav) key=e.id
      Home(label, err_code, mm, n, r, go)

component Home
  props
    label: string
    err_code: string
    mm: number
    n: number
    r: number
    go: action

  view
    column
      text label
      text err_code
      text `${mm} ${n} ${r}`
      button press=go
        text "Go"
"#;
    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile Wave 3 web-dom bundle");
    assert!(
        bundle.module_js.contains("mode: \"drop\"")
            && bundle.module_js.contains("then: (v) => actions[")
            && bundle.module_js.contains("onFail: (e) => actions["),
        "expected drop default mode and unwrapped then/onFail mutation hooks in web-dom JS:\n{}",
        bundle.module_js
    );
    // Verify explicit `latest` mode still emits `mode: "newest"` in web-dom JS.
    let latest_pr = main_pr.replace(
        "mutation pong: Pong  then on_pong  else on_pong_failed",
        "mutation pong: Pong  then on_pong  else on_pong_failed\n  mutation pong_latest: Pong latest",
    );
    let latest_plan = compile_source(&[("main.pr", &latest_pr)], "main");
    let latest_bundle = compile_plan(&latest_plan).expect("compile latest mode web-dom bundle");
    assert!(
        latest_bundle.module_js.contains("name: \"pong\", mode: \"drop\"")
            && latest_bundle.module_js.contains("name: \"pong_latest\", mode: \"newest\""),
        "expected drop and newest modes in web-dom JS:\n{}",
        latest_bundle.module_js
    );
    assert!(
        bundle.module_js.contains("parseDigits(")
            && bundle.module_js.contains("parseInt(")
            && bundle.module_js.contains("parseNumber("),
        "expected parseDigits/parseInt/parseNumber runtime calls in web-dom JS:\n{}",
        bundle.module_js
    );
}

#[test]
fn anchored_overlays_for_row_scoping_and_control_focus_blur_lower_to_web_dom() {
    let main_pr = r#"
shape Item
  id: string
  label: string

routes nav
  home "/"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  state show_tip = false
  state active: option<enum<"email", "toggle", "slider", "select", "btn">> = some("email")
  state email = ""
  state flag = false
  state vol = 50
  state plan = "a"
  state rows = [Item(id="r1", label="One"), Item(id="r2", label="Two")]
  state open_row: option<string> = none

  action toggle_tip
    show_tip = not show_tip

  action close_tip
    show_tip = false

  action set_email(v: string)
    email = v

  action set_flag(v: boolean)
    flag = v

  action set_vol(v: number)
    vol = v

  action set_plan(v: string)
    plan = v

  action clear_focus
    active = none

  action pick_row(id: string)
    open_row = some(id)

  action close_row
    open_row = none

  view
    column
      input id="email" label="Email" value=email change=set_email focus=(active == some("email")) blur=clear_focus
      toggle id="flag" label="Flag" checked=flag change=set_flag focus=(active == some("toggle")) blur=clear_focus
      slider id="vol" label="Vol" value=vol min=0 max=100 change=set_vol focus=(active == some("slider")) blur=clear_focus
      select id="plan" label="Plan" value=plan change=set_plan focus=(active == some("select")) blur=clear_focus
        option value="a" label="A"
        option value="b" label="B"
      button id="info" anchor="--info" press=toggle_tip focus=(active == some("btn")) blur=clear_focus
        text "Info"
      if show_tip
        overlay id="tip" anchor="--info" placement="bottom-start" offset=12 flip=true trap-focus=true press=toggle_tip dismiss=close_tip
          box
            text "Billed annually"
      for row in rows key=row.id
        column
          button anchor="--menu" press=pick_row(row.id)
            text row.label
          if open_row == some(row.id)
            overlay anchor="--menu" placement="bottom-end" dismiss=close_row
              text row.label
"#;
    let plan = compile_source(&[("main.pr", main_pr)], "main");
    let bundle = compile_plan(&plan).expect("compile Wave 6 web-dom bundle");

    assert!(!bundle.manifest.needs_wasm_islands);
    // Per-instance anchor ID allocation for both Screen (`--info`) and the `for`-row component (`--menu`).
    assert!(
        bundle.module_js.contains("anchorId(\"--info\")")
            && bundle.module_js.contains("anchorId(\"--menu\")"),
        "expected per-instance anchorId() calls:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("anchorName: _anc_0"),
        "expected anchorName binding on anchored trigger:\n{}",
        bundle.module_js
    );
    assert!(
        bundle.module_js.contains("overlay({")
            && bundle.module_js.contains("anchor: _anc_0")
            && bundle.module_js.contains("placement: \"bottom-start\"")
            && bundle.module_js.contains("offset: 12")
            && bundle.module_js.contains("flip: true")
            && bundle.module_js.contains("trapFocus: true")
            && bundle.module_js.contains("onClick:")
            && bundle.module_js.contains("onDismiss:"),
        "expected overlay() runtime call with all attributes:\n{}",
        bundle.module_js
    );
    // Declarative focus= and blur= emitted across all 5 focusable controls.
    assert_eq!(
        bundle.module_js.matches("focus: () => Boolean(").count(),
        5,
        "expected focus binding on all 5 controls:\n{}",
        bundle.module_js
    );
    assert_eq!(
        bundle.module_js.matches("onBlur:").count(),
        5,
        "expected onBlur handler on all 5 controls:\n{}",
        bundle.module_js
    );
    assert!(bundle.styles_css.contains(".pr-overlay{"));
}

#[test]
fn wave_b1_append_checked_budget_and_tagged_enum_web_dom_lowering() {
    use primer_plan::limits::{MAX_VALUE_SIZE, PlanLimits, WORKSPACE_TOOL_MAX_VALUE_SIZE};
    use primer_web_dom::DeclaredEntryType;

    let main_pr = r#"
enum Panel
  closed
  creating(draft: string)

routes nav
  home "/"

event client opened()

component App
  state panel: Panel = closed
  state items: string[] = ["a"]
  state tags: string[] = ["a"]

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action add_item(label: string)
    items = append(items, label)
    tags = toggle(tags, "a")
    panel = Panel.creating(label)

  action close_panel
    panel = closed

  view
    for e in stack(nav) key=e.id
      Screen(panel=panel, items=items, on_add=add_item, on_close=close_panel)

component Screen
  props
    panel: Panel
    items: string[]
    on_add: action(string)
    on_close: action
  view
    column
      if case creating(draft) = panel
        text draft id="draft"
      else
        text "idle" id="idle"
      keep if case closed = panel
        text "kept" id="kept"
      match panel
        case closed => text "Closed" id="m_closed"
        case creating(d) => text d id="m_creating"
      text `${length(items)}` id="count"
      button id="add" press=on_add("b")
        text "Add"
      button id="close" press=on_close
        text "Close"
"#;

    // 1. Mobile budget: emits appendChecked(..., ..., MAX_VALUE_SIZE) and compiles TaggedEnum cleanly.
    let mobile_plan = compile_source(&[("main.pr", main_pr)], "main");
    let mobile_bundle = compile_plan(&mobile_plan).expect("compile mobile Wave B1 bundle");
    assert!(!mobile_bundle.manifest.needs_wasm_islands);
    assert!(
        mobile_bundle.module_js.contains("appendChecked"),
        "expected appendChecked helper import/call:\n{}",
        mobile_bundle.module_js
    );
    let mobile_cap = format!(", {MAX_VALUE_SIZE})");
    assert!(
        mobile_bundle.module_js.contains(&mobile_cap),
        "expected mobile MAX_VALUE_SIZE ({MAX_VALUE_SIZE}) passed to appendChecked:\n{}",
        mobile_bundle.module_js
    );

    // 2. WorkspaceTool budget: re-load the exact same tables under PlanLimits::workspace_tool()
    //    and verify appendChecked receives WORKSPACE_TOOL_MAX_VALUE_SIZE.
    let raw_bytes = encode_plan(mobile_plan.tables()).expect("encode v43 PRMP plan");
    let decoded_tables = primer_plan::decode_plan(&raw_bytes).expect("decode v43 PRMP plan");
    let tool_plan = Plan::load_with_limits(
        decoded_tables,
        &Provides::nothing(),
        PlanLimits::workspace_tool(),
    )
    .expect("load under WorkspaceTool limits");
    let tool_bundle = compile_plan(&tool_plan).expect("compile WorkspaceTool Wave B1 bundle");
    let tool_cap = format!(", {WORKSPACE_TOOL_MAX_VALUE_SIZE})");
    assert!(
        tool_bundle.module_js.contains(&tool_cap),
        "expected WORKSPACE_TOOL_MAX_VALUE_SIZE ({WORKSPACE_TOOL_MAX_VALUE_SIZE}) passed to appendChecked:\n{}",
        tool_bundle.module_js
    );

    // 3. DeclaredEntryType::TaggedEnum manifest emission when an entry carries a TaggedEnum param.
    let mut b = Builder::new("app", "entry_enum", 1);
    let text = b.text();
    let panel_ty = b.tagged_enum(&[
        ("closed", &[]),
        ("creating", &[("draft", text)]),
    ]);
    let act = b.action("open_panel", &[("panel", panel_ty)], &[], |_| {});
    let entry = b.entry(act, &[]);
    b.entry_on_event(entry, primer_plan::Place::Client, "open_panel");
    let entry_plan = Plan::load(b.finish(), &Provides::nothing()).expect("load entry TaggedEnum plan");
    let entry_bundle = compile_plan(&entry_plan).expect("compile entry TaggedEnum bundle");
    let ev = entry_bundle
        .manifest
        .declared_entry_events
        .iter()
        .find(|e| e.name == "open_panel")
        .expect("declared open_panel entry event");
    assert_eq!(ev.params.len(), 1);
    assert!(
        matches!(
            &ev.params[0].ty,
            DeclaredEntryType::TaggedEnum { variants }
                if variants.len() == 2
                    && variants[0].0 == "closed"
                    && variants[0].1.is_empty()
                    && variants[1].0 == "creating"
                    && variants[1].1.len() == 1
                    && variants[1].1[0].0 == "draft"
                    && variants[1].1[0].1 == DeclaredEntryType::Text
        ),
        "expected DeclaredEntryType::TaggedEnum in manifest, got: {:?}",
        ev.params[0].ty
    );
}

#[test]
fn wave_c2a_resource_retry_emits_retry_policy_object_on_declared_reads() {
    let pr = "\
routes nav
  home \"/\"

shape Catalog
  count: number

source fetch_catalog(region: string): Catalog  needs server

event client opened()

component App
  state online = true
  state region = \"us\"
  resource catalog = fetch_catalog(region) when online retry=backoff(3, base=500ms, max=5s)
  resource plain = fetch_catalog(region)
  on opened
    start
  action start
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home

component Home
  view
    column
      text \"ok\"
";
    let header = Header {
        app: "retry-web-dom",
        experience: "retry-web-dom",
        version: 1,
    };
    let plan = primer_compile::compile(&[("main.pr", pr)], "main", &header)
        .unwrap_or_else(|r| panic!("compile failed:\n{}", r.text(&[("main.pr", pr)])));
    let bundle = compile_plan(&plan).expect("compile_plan");

    assert!(
        bundle.module_js.contains("name: \"catalog\"")
            && bundle
                .module_js
                .contains(", retry: { maxAttempts: 3, baseMs: 500, maxMs: 5000 }"),
        "expected retry policy emitted on `catalog` read:\n{}",
        bundle.module_js
    );
    let plain_line = bundle
        .module_js
        .lines()
        .find(|line| line.contains("name: \"plain\""))
        .expect("expected `plain` read line");
    assert!(
        !plain_line.contains("retry:"),
        "read without retry= must omit retry property: {plain_line}"
    );
}
