//! Focused Phase 1 regression tests for Rev 2 presentations, timing, dynamic
//! `shared-element=`, `-primer-presentation` timelines, `-primer-spring(...)`,
//! and `swipe=` modes on `"custom"` / `"fade"`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{Header, compile_with_scene};
use primer_plan::property::ValueKind;
use primer_plan::{
    FollowRef, Presentation, SharedElementKey, Swipe, SwipeMode, TimingCurve, TimingHalf,
};

const HEADER: Header<'static> = Header { app: "app", experience: "phase1", version: 1 };

fn compile_ok(src: &str) -> primer_plan::Plan {
    let files = [("main.pr", src)];
    compile_with_scene(&files, "main", &HEADER)
        .unwrap_or_else(|refused| panic!("expected compile ok:\n{}", refused.text(&files)))
        .0
}

fn compile_err_ids(src: &str) -> Vec<&'static str> {
    let files = [("main.pr", src)];
    match compile_with_scene(&files, "main", &HEADER) {
        Ok(_) => panic!("expected compile refusal"),
        Err(refused) => refused.refusals.iter().map(|r| r.id).collect(),
    }
}

#[test]
fn hard_cut_refuses_presentation_move_and_moveend() {
    let move_src = r##"routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home
      if e.name == "detail"
        Detail presentation="move"

component Home
  view
    box width=40 height=40

component Detail
  view
    box width=80 height=80
"##;
    assert_eq!(compile_err_ids(move_src), vec!["enum.not_member"]);

    let moveend_src = move_src.replace(
        "Detail presentation=\"move\"",
        "Detail presentation=\"custom\" moveend=begin",
    );
    assert_eq!(compile_err_ids(&moveend_src), vec!["props.unknown"]);
}

#[test]
fn presentation_timing_and_presentationend_on_custom_and_fade() {
    let src = r##"routes nav
  home "/"
  detail "/detail"
  sheet_like "/fade"

event client opened()

component App
  state landed = 0
  on opened
    begin
  action begin
    nav = push(nav, path("home"))
  action on_done
    landed = landed + 1
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home presentation="cover"
      if e.name == "detail"
        Detail presentation="custom" presentation-timing="380ms -primer-spring(0.35) / 240ms cubic-bezier(0.2, 0, 0, 1)" presentationend=on_done
      if e.name == "sheet_like"
        Faded presentation="fade" presentation-timing="220ms ease-out" presentationend=on_done

component Home
  view
    column
      box shared-element="card" width=80 height=80 background-color="#ff0000"

component Detail
  view
    column
      box shared-element="card" width=200 height=200 background-color="#00ff00"

component Faded
  view
    column
      text "Faded"
"##;
    let plan = compile_ok(src);
    let t = plan.tables();
    assert_eq!(t.stack_routes[1].presentation, Presentation::Custom);
    assert!(t.stack_routes[1].presentationend.is_some());
    let detail_timing = t.stack_routes[1].timing.expect("detail timing");
    assert_eq!(
        detail_timing.enter,
        TimingHalf { duration_ms: 380, curve: TimingCurve::SpringBounce { duration_ms: 380, bounce: 0.35 } }
    );
    assert_eq!(
        detail_timing.exit,
        TimingHalf { duration_ms: 240, curve: TimingCurve::CubicBezier([0.2, 0.0, 0.0, 1.0]) }
    );

    assert_eq!(t.stack_routes[2].presentation, Presentation::Fade);
    assert!(t.stack_routes[2].presentationend.is_some());
    let fade_timing = t.stack_routes[2].timing.expect("fade timing");
    assert_eq!(fade_timing.enter.duration_ms, 220);
    assert_eq!(fade_timing.exit.duration_ms, 220);

    // Refused on push/cover/sheet/none.
    let bad_place = src.replace(
        "Home presentation=\"cover\"",
        "Home presentation=\"cover\" presentation-timing=\"300ms ease\"",
    );
    assert_eq!(compile_err_ids(&bad_place), vec!["presentation.timing_place"]);

    // Malformed timing values refused.
    let bad_zero = src.replace("220ms ease-out", "0ms ease-out");
    assert_eq!(compile_err_ids(&bad_zero), vec!["presentation.timing_value"]);
    let bad_steps = src.replace("220ms ease-out", "220ms steps(4)");
    assert_eq!(compile_err_ids(&bad_steps), vec!["presentation.timing_value"]);
    let bad_spring = src.replace("220ms ease-out", "-primer-spring(0, 20, 1)");
    assert_eq!(compile_err_ids(&bad_spring), vec!["presentation.timing_value"]);
}

#[test]
fn dynamic_shared_element_inside_for_and_empty_string_opt_out() {
    let src = r##"routes nav
  list "/"
  detail "/detail"

event client opened()

shape Item
  id: string
  title: string

component App
  state picked = "b"
  on opened
    begin
  action begin
    nav = push(nav, path("list"))
  action open_item(which: string)
    picked = which
    nav = push(nav, path("detail"))
  view
    for e in stack(nav) key=e.id
      if e.name == "list"
        List(open=open_item) presentation="cover"
      if e.name == "detail"
        Detail(item_id=picked) presentation="custom"

component List
  props
    open: action(string)
  state items: Item[] = [Item(id="a", title="A"), Item(id="b", title="B")]
  view
    column
      for item in items key=item.id
        box id="row_box" shared-element=`card-${item.id}` width=120 height=60 background-color="#336699"
          text item.title
      box id="plain_id_only" width=40 height=40 background-color="#111111"
      box shared-element="" width=40 height=40 background-color="#222222"

component Detail
  props
    item_id: string
  view
    column
      box id="plain_id_only" shared-element=`card-${item_id}` width=300 height=200 background-color="#336699"
"##;
    let plan = compile_ok(src);
    let t = plan.tables();
    // Both List's inline `for` row and Detail emit dynamic `SharedElementKey::Binding`
    // rows backed by `ValueKind::FlightKey`, while `id="plain_id_only"` without
    // `shared-element=` and `shared-element=""` do NOT emit shared element rows.
    let dynamic_rows: Vec<_> = t
        .shared_elements
        .iter()
        .filter(|r| matches!(r.key, SharedElementKey::Binding(_)))
        .collect();
    assert_eq!(dynamic_rows.len(), 2, "expected 2 dynamic shared elements: {:?}", t.shared_elements);
    assert_eq!(
        t.shared_elements.len(),
        2,
        "plain id= and empty shared-element=\"\" must not emit shared_elements: {:?}",
        t.shared_elements
    );
    assert!(
        t.binding_targets.iter().any(|bt| matches!(bt.kind, ValueKind::FlightKey)),
        "dynamic shared-element= must target ValueKind::FlightKey"
    );
}

#[test]
fn presentation_timeline_and_route_root_exit_animation_option_a() {
    let valid_src = r##"routes nav
  home "/"
  detail "/detail"

event client opened()

keyframes fade_in
  0% opacity=0
  100% opacity=1

keyframes slide_up
  0% translate="0 40"
  100% translate="0 0"

component App
  on opened
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home presentation="cover"
      if e.name == "detail"
        Detail presentation="custom"

component Home
  view
    column
      text "Home"

component Detail
  state show_chip = true
  view
    column animation="fade_in" animation-timeline="-primer-presentation"
      box width=120 height=40 animation="slide_up" animation-timeline="-primer-presentation" animation-range="20% 100%"
      if show_chip
        box width=40 height=20 -primer-exit-animation="fade_in 200ms -primer-spring(0.25)"
"##;
    let plan = compile_ok(valid_src);
    let t = plan.tables();
    let pres_follows = t
        .follows
        .iter()
        .filter(|f| matches!(f.source, FollowRef::Presentation))
        .count();
    assert_eq!(pres_follows, 2, "expected 2 FollowRef::Presentation rows");

    // Option A: -primer-exit-animation= on a route root is refused with exit-animation.place.
    let root_exit_src = valid_src.replace(
        "column animation=\"fade_in\" animation-timeline=\"-primer-presentation\"",
        "column -primer-exit-animation=\"fade_in 200ms linear\"",
    );
    assert_eq!(compile_err_ids(&root_exit_src), vec!["exit-animation.place"]);
}

#[test]
fn swipe_modes_on_custom_and_fade_routes() {
    let src = r##"routes nav
  home "/"
  c1 "/c1"
  c2 "/c2"
  c3 "/c3"
  f1 "/f1"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path("home"))
  action go_back
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home presentation="cover"
      if e.name == "c1"
        Page(close=go_back) presentation="custom" swipe="back"
      if e.name == "c2"
        Page(close=go_back) presentation="custom" swipe="back edge-left"
      if e.name == "c3"
        Page(close=go_back) presentation="custom" swipe="back down"
      if e.name == "f1"
        Page(close=go_back) presentation="fade" swipe="back content-left"

component Home
  view
    box width=40 height=40

component Page
  props
    close: action
  view
    column
      button id="back" press=close
        text "Back"
"##;
    let plan = compile_ok(src);
    let t = plan.tables();
    assert!(matches!(t.stack_routes[1].swipe, Swipe::Control { mode: SwipeMode::ContentLeft, .. }));
    assert!(matches!(t.stack_routes[2].swipe, Swipe::Control { mode: SwipeMode::EdgeLeft, .. }));
    assert!(matches!(t.stack_routes[3].swipe, Swipe::Control { mode: SwipeMode::Down, .. }));
    assert!(matches!(t.stack_routes[4].swipe, Swipe::Control { mode: SwipeMode::ContentLeft, .. }));
}

#[test]
fn univ_8924_presentation_cover_timeline_compile_rules_and_warning_suppression() {
    let valid_src = r##"routes nav
  home "/"
  detail "/detail"

event client opened()

keyframes fade_out
  0% opacity=1
  100% opacity=0

component App
  on opened
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home presentation="cover"
      if e.name == "detail"
        Detail presentation="custom"

component Home
  view
    column
      text "Outgoing copy" animation="fade_out linear" animation-timeline="-primer-presentation-cover" animation-range="0% 45%"

component Detail
  view
    column
      text "Incoming copy"
"##;
    let files = [("main.pr", valid_src)];
    let checked = primer_compile::check_in(&files, &[], &[], "main")
        .unwrap_or_else(|r| panic!("expected check ok:\n{}", r.text(&files)));
    let (res, warnings) = primer_compile::emit_with_warnings(&checked, &files, &HEADER);
    let (plan, _, _, _) = res.unwrap_or_else(|r| panic!("expected emit ok:\n{}", r.text(&files)));
    assert!(
        warnings.warnings.iter().all(|w| w.id != "move.nothing_flies"),
        "custom route over covered route with -primer-presentation-cover must not emit move.nothing_flies: {:?}",
        warnings.warnings
    );

    let t = plan.tables();
    let cover_follows: Vec<_> = t
        .follows
        .iter()
        .filter(|f| matches!(f.source, FollowRef::Presentation))
        .collect();
    assert_eq!(cover_follows.len(), 1, "expected 1 FollowRef::Presentation row for cover");
    let follow = cover_follows[0];
    let p_start = follow.parts.start as usize;
    let p_end = follow.parts.end().unwrap_or(follow.parts.start) as usize;
    let mut saw_axis_3 = false;
    let mut saw_range_end = None;
    for part in &t.follow_parts[p_start..p_end] {
        let c_start = part.constants.start as usize;
        let c_end = part.constants.end().unwrap_or(part.constants.start) as usize;
        for c in &t.follow_constants[c_start..c_end] {
            if c.property == 60040 && matches!(c.value, primer_plan::EngineValue::Unsigned(3)) {
                saw_axis_3 = true;
            }
            if c.property == 60043
                && let primer_plan::EngineValue::Number(v) = c.value
            {
                saw_range_end = Some(v);
            }
        }
    }
    assert!(saw_axis_3, "expected FOLLOW_AXIS_PRESENTATION_COVER (3) on FollowRow");
    assert!((saw_range_end.expect("range_end") - 0.45).abs() < 1e-5);

    // Refused when stack has NO "custom" or "fade" route.
    let no_custom_src = valid_src.replace("Detail presentation=\"custom\"", "Detail presentation=\"push\"");
    assert_eq!(compile_err_ids(&no_custom_src), vec!["animation-timeline.unknown"]);

    // Point range refused on -primer-presentation-cover.
    let bad_points = valid_src.replace("animation-range=\"0% 45%\"", "animation-range=\"0 120\"");
    assert_eq!(compile_err_ids(&bad_points), vec!["animation-range.value"]);
}

#[test]
fn presentationend_generalized_across_all_six_modes_and_entry_presented_compiles() {
    let src = r##"routes nav
  cover_route "/"
  push_route "/push"
  sheet_route "/sheet"
  fade_route "/fade"
  custom_route "/custom"
  none_route "/none"

event client opened()

component App
  state settled_count = 0
  state reduced = false
  derive top_ready = top(nav)?.presented ?? false

  on opened
    begin

  action begin
    nav = push(nav, path("cover_route"))

  action on_settled
    if top(nav)?.presented ?? false
      settled_count = settled_count + 1

  action with_arg(n: number)
    settled_count = settled_count + n

  view
    for e in stack(nav) key=e.id
      if e.name == "cover_route"
        Screen(presented=e.presented, active=(e.presented and not reduced)) presentation="cover" presentationend=on_settled
      if e.name == "push_route"
        Screen(presented=e.presented, active=top_ready) presentation="push" presentationend=on_settled
      if e.name == "sheet_route"
        Screen(presented=e.presented, active=e.presented) presentation="sheet" swipe=none presentationend=on_settled
      if e.name == "fade_route"
        Screen(presented=e.presented, active=e.presented) presentation="fade" presentationend=on_settled
      if e.name == "custom_route"
        Screen(presented=e.presented, active=e.presented) presentation="custom" presentationend=on_settled
      if e.name == "none_route"
        Screen(presented=e.presented, active=e.presented) presentation="none" presentationend=on_settled

component Screen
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
    let plan = compile_ok(src);
    let t = plan.tables();
    assert_eq!(t.stack_routes.len(), 6);
    for (idx, route) in t.stack_routes.iter().enumerate() {
        assert!(route.presentationend.is_some(), "route {idx} ({:?}) must emit presentationend", route.presentation);
    }
    assert!(
        t.code.contains(&primer_plan::Instr::Router(primer_plan::RouterOp::EntryPresented)),
        "e.presented must lower to Instr::Router(RouterOp::EntryPresented)"
    );
    // `stack_prop_reads` and `derive_reads` must record `Read::EntryPresented`.
    assert!(
        plan.derive_reads(primer_plan::DeriveId(0)).contains(&primer_plan::Read::EntryPresented),
        "derive reading top(nav)?.presented must record Read::EntryPresented"
    );
    let cover_prop0 = primer_plan::StackPropId(t.stack_routes[0].props.start);
    assert!(
        plan.stack_prop_reads(cover_prop0).contains(&primer_plan::Read::EntryPresented),
        "stack prop `presented=e.presented` must record Read::EntryPresented"
    );
    let cover_prop1 = primer_plan::StackPropId(t.stack_routes[0].props.start + 1);
    assert!(
        plan.stack_prop_reads(cover_prop1).contains(&primer_plan::Read::EntryPresented),
        "compound stack prop `active=(e.presented and not reduced)` must record Read::EntryPresented"
    );

    // Non-zero-arg action on `presentationend=` is still refused (missing args -> call.arguments, bound args -> view.event).
    let bad_arg = src.replace("presentation=\"cover\" presentationend=on_settled", "presentation=\"cover\" presentationend=with_arg");
    assert_eq!(compile_err_ids(&bad_arg), vec!["call.arguments"]);
    let bad_bound_arg = src.replace("presentation=\"cover\" presentationend=on_settled", "presentation=\"cover\" presentationend=with_arg(1)");
    assert_eq!(compile_err_ids(&bad_bound_arg), vec!["view.event"]);

    // `presentation-timing=` remains refused on non-custom/fade routes.
    let bad_timing = src.replace(
        "presentation=\"cover\" presentationend=on_settled",
        "presentation=\"cover\" presentation-timing=\"200ms ease\" presentationend=on_settled",
    );
    assert_eq!(compile_err_ids(&bad_timing), vec!["presentation.timing_place"]);

    // `presentationend=` outside stack rows is still refused.
    let bad_place = src.replace("text \"live\"", "box width=10 height=10 presentationend=on_settled");
    assert_eq!(compile_err_ids(&bad_place), vec!["view.event"]);

    // Ephemeral `e.presented` is refused in task `when` conditions (direct and transitive via derive)
    // because task conditions are judged from saved checkpoints.
    let bad_task_direct = src.replace(
        "  on opened",
        "  task watch  when (top(nav)?.presented ?? false)\n    change(on_settled)\n\n  on opened",
    );
    assert_eq!(compile_err_ids(&bad_task_direct), vec!["entry.value"]);

    let bad_task_derive = src.replace(
        "  on opened",
        "  task watch  when top_ready\n    change(on_settled)\n\n  on opened",
    );
    assert_eq!(compile_err_ids(&bad_task_derive), vec!["entry.value"]);
}
