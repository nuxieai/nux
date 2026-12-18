//! Emits compiled `.mjs`, `.css`, and `manifest.json` fixtures from real
//! Primer programs for end-to-end execution in `@nuxie/nux-web-rt` Vitest
//! differential tests.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use primer_compile::{Asset, Header, compile_with_scene, compile_with_scene_in};
use primer_plan::{Builder, Plan, Provides};
use primer_web_dom::{CompileOptions, compile_plan_with_options};

fn header(name: &str) -> Header<'_> {
    Header {
        app: "nuxie.fixture",
        experience: name,
        version: 1,
    }
}

fn emit_fixture(
    out_root: &std::path::Path,
    name: &str,
    files: &[(&str, &str)],
    root: &str,
    with_assets: bool,
    emit_prmp: bool,
) {
    let plan = if with_assets {
        let assets: [Asset<'_>; 0] = [];
        compile_with_scene_in(files, &assets, &[], root, &header(name))
            .unwrap_or_else(|r| panic!("compile {name} failed:\n{}", r.text(files)))
            .0
    } else {
        compile_with_scene(files, root, &header(name))
            .unwrap_or_else(|r| panic!("compile {name} failed:\n{}", r.text(files)))
            .0
    };
    let opts = CompileOptions {
        embed_styles_css: true,
        ..CompileOptions::default()
    };
    let bundle = compile_plan_with_options(&plan, &opts).expect("compile_plan_with_options");
    let dir = out_root.join(name);
    bundle.write_to(&dir).expect("write_to");
    if emit_prmp {
        let prmp = primer_plan::encode_plan(plan.tables()).expect("encode_plan");
        std::fs::write(out_root.join(format!("{name}.prmp")), prmp).expect("write prmp");
    }
}

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .expect("usage: emit_fixtures <out_dir> [--prmp]");
    let emit_prmp = std::env::args().nth(2).as_deref() == Some("--prmp");

    let counter_pr = r#"
routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  state count = 0

  derive doubled = count * 2
  derive safe_div = count / 0

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action inc
    count = count + 1

  action dec
    count = count - 1

  action open_detail
    nav = push(nav, path("detail"))

  action go_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(count=count, doubled=doubled, safe_div=safe_div, inc=inc, dec=dec, open_detail=open_detail)
      if e.name == "detail"
        Detail(count=count, back=go_back)

component Home
  props
    count: number
    doubled: number
    safe_div: number
    inc: action
    dec: action
    open_detail: action

  view
    column id="home_root" gap=12 padding=16
      text `Count: ${count}` id="count_label"
      text `Doubled: ${doubled}` id="doubled_label"
      text `SafeDiv: ${safe_div}` id="safediv_label"
      if count > 0
        text "Positive" id="pos_badge"
      else
        text "NonPositive" id="zero_badge"
      row gap=8
        button id="inc_btn" press=inc
          text "+"
        button id="dec_btn" press=dec
          text "-"
        button id="detail_btn" press=open_detail
          text "Details"

component Detail
  props
    count: number
    back: action

  view
    column id="detail_root"
      text `Detail Count: ${count}` id="detail_count"
      button id="back_btn" press=back
        text "Back"
"#;

    let form_pr = r#"
routes nav
  form "/"

event client opened()

shape Profile
  email: string  required  format="email"

component App
  state email = ""
  state subscribed = false
  state volume = 40
  state tier = "starter"
  state submitted = false

  derive profile = Profile(email=email)
  derive ok = valid(profile)
  derive email_problem = problem(profile.email)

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

  action set_tier(v: string)
    tier = v

  action submit_form
    if ok
      submitted = true

  view
    for e in stack(nav) key=e.id
      FormView(email=email, subscribed=subscribed, volume=volume, tier=tier, ok=ok, submitted=submitted, on_email=set_email, on_sub=set_sub, on_vol=set_vol, on_tier=set_tier, on_submit=submit_form)

component FormView
  props
    email: string
    subscribed: boolean
    volume: number
    tier: string
    ok: boolean
    submitted: boolean
    on_email: action(string)
    on_sub: action(boolean)
    on_vol: action(number)
    on_tier: action(string)
    on_submit: action

  view
    column id="form_root" gap=12
      input id="email_input" type="email" label="Email" maxlength=100 value=email placeholder="you@example.com" change=on_email submit=on_submit
      toggle id="sub_toggle" checked=subscribed label="Newsletter" change=on_sub
      slider id="vol_slider" value=volume min=0 max=100 step=5 label="Volume" change=on_vol
      select id="tier_select" value=tier label="Tier" change=on_tier
        option value="starter" label="Starter"
        option value="pro" label="Pro"
      text `Summary: ${tier} / ${volume}` id="summary_label"
      button id="submit_btn" disabled=(not ok) press=on_submit
        text (submitted ? "Submitted" : "Save")
"#;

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
      text "You are all set." id="done_text"
      button id="close" press=close
        text "Done"
"#;

    let aurora_pr = r#"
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

    let aurora_luau = r#"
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

    emit_fixture(&out_dir, "counter", &[("main.pr", counter_pr)], "main", false, emit_prmp);
    emit_fixture(&out_dir, "form", &[("main.pr", form_pr)], "main", false, emit_prmp);
    emit_fixture(&out_dir, "paywall", &[("main.pr", paywall_pr)], "main", false, emit_prmp);
    emit_fixture(
        &out_dir,
        "aurora",
        &[("main.pr", aurora_pr), ("scripts/aurora.luau", aurora_luau)],
        "main",
        true,
        emit_prmp,
    );

    // Emit a verified `Instr::Map` + `Instr::Filter` fixture with outer & inner locals.
    let mut b = Builder::new("nuxie.fixture", "map_filter", 1);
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
    b.derive("evens_plus_offset", num_list, |e| {
        let l0 = e.local();
        let l1 = e.local();
        let l2 = e.local();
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
    let mf_plan = Plan::load(b.finish(), &Provides::nothing()).expect("load map_filter");
    let mf_bundle = compile_plan_with_options(&mf_plan, &CompileOptions::default())
        .expect("compile map_filter");
    mf_bundle.write_to(&out_dir.join("map_filter")).expect("write map_filter");

    if emit_prmp {
        let unsupported_follow_pr = r#"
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
        let follow_files = [("main.pr", unsupported_follow_pr)];
        let (follow_plan, _, _) =
            compile_with_scene(&follow_files, "main", &header("unsupported_follow"))
                .unwrap_or_else(|r| panic!("compile unsupported_follow failed:\n{}", r.text(&follow_files)));
        let follow_prmp = primer_plan::encode_plan(follow_plan.tables()).expect("encode follow plan");
        std::fs::write(out_dir.join("unsupported-follow.prmp"), follow_prmp)
            .expect("write unsupported-follow.prmp");
    }
}
