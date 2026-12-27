//! End-to-end runtime tests for `Session::system_bars`: auto WCAG contrast,
//! split-hero independent top/bottom ink, reactive bindings, env(dark) flips,
//! and sheet / pushed-in-sheet rules.

use nux_machine::Environment;
use nux_machine_session::{Presentation, ResolvedSystemBars, Session, Status};
use primer_compile::Header;

fn open_and_start(src: &str, dark: bool) -> (Session, Presentation) {
    let files = [("main.pr", src)];
    let header = Header { app: "app", experience: "sysbars", version: 1 };
    let plan = primer_compile::compile(&files, "main.pr", &header)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");
    let (mut session, _) = Session::open(&bytes).expect("open session");
    session
        .delivery()
        .unwrap()
        .environment(Environment { dark, ..Environment::default() }, 0)
        .expect("set environment");
    session.delivery().unwrap().start("started", 0).expect("start");
    let count = session.presented_count();
    assert!(count > 0, "expected a presented screen");
    let top = session.presented(count - 1).unwrap().presentation;
    (session, top)
}

#[test]
fn dark_paywall_in_light_mode_resolves_light_ink_and_split_hero_decouples_bars() {
    let dark_src = r##"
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
      DarkPaywall

component DarkPaywall
  view
    column background-color="#0d0e14"
      text "Dark Paywall" color="#ffffff"
"##;
    let (session, top) = open_and_start(dark_src, false);
    assert_eq!(
        session.system_bars(top).expect("system_bars"),
        ResolvedSystemBars {
            status_light_ink: true,
            status_visible: true,
            home_light_ink: true,
            home_auto_hide: false,
        }
    );

    let split_src = r##"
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
      SplitHero

component SplitHero
  view
    column status-bar="light-content" home-bar="dark-content" background-color="#ffffff"
      text "Split Hero"
"##;
    let (session, top) = open_and_start(split_src, false);
    assert_eq!(
        session.system_bars(top).expect("system_bars"),
        ResolvedSystemBars {
            status_light_ink: true,
            status_visible: true,
            home_light_ink: false,
            home_auto_hide: false,
        }
    );
}

#[test]
fn adaptive_backdrop_flips_with_environment_dark() {
    let src = r##"
theme
  surface = "light-dark(#f8f9fa, #0b0c10)"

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
      Adaptive

component Adaptive
  view
    column background-color="surface"
      text "Adaptive"
"##;
    let (mut session, top) = open_and_start(src, false);
    assert!(!session.system_bars(top).expect("light env").status_light_ink);
    session
        .delivery()
        .unwrap()
        .environment(Environment { dark: true, ..Environment::default() }, 50)
        .expect("switch to dark");
    assert!(session.system_bars(top).expect("dark env").status_light_ink);
}

#[test]
fn reactive_system_bars_and_sheet_override_behave_accurately() {
    let src = r##"
routes nav
  intro "/"
  offer "/offer"
  detail "/detail"

event client started()

component App
  state settled = false
  state step = 0
  on started
    begin
  action begin
    nav = push(nav, path("intro"))
  task t_reveal when step == 0
    after(100ms, do_reveal)
  task t_sheet when step == 1  needs ui
    after(100ms, do_open_sheet)
  task t_detail when step == 2  needs ui
    after(100ms, do_push_detail)
  action do_reveal
    settled = true
    step = 1
  action do_open_sheet
    nav = push(nav, path("offer"))
    step = 2
  action do_push_detail
    nav = push(nav, path("detail"))
    step = 3
  view
    for e in stack(nav) key=e.id
      if e.name == "intro"
        Intro(settled=settled)
      if e.name == "offer"
        Offer presentation="sheet" swipe=none
      if e.name == "detail"
        Detail presentation="push"

component Intro
  props
    settled: boolean
  view
    column status-bar=(settled ? "light-content" : "hidden") home-bar=(settled ? "dark-content" : "auto-hide") background-color="#111111"
      text "Intro"

component Offer
  view
    column status-bar="hidden" home-bar="auto-hide" background-color="#ffffff"
      text "Offer"

component Detail
  view
    column status-bar="dark-content" home-bar="light-content" background-color="#ffffff"
      text "Detail"
"##;
    let (mut session, intro) = open_and_start(src, false);
    // Initial state: settled = false -> hidden status bar + auto-hide home bar.
    assert_eq!(
        session.system_bars(intro).expect("intro initial"),
        ResolvedSystemBars {
            status_light_ink: true,
            status_visible: false,
            home_light_ink: true,
            home_auto_hide: true,
        }
    );

    assert_eq!(
        session.system_bars(Presentation { journey: intro.journey, instance: 999_999 }),
        Err(Status::UnknownInstance)
    );

    // Wake at t=100 -> settled = true -> status-bar light-content, home-bar dark-content.
    session.delivery().unwrap().wake(100).expect("wake reveal");
    assert_eq!(
        session.system_bars(intro).expect("intro settled"),
        ResolvedSystemBars {
            status_light_ink: true,
            status_visible: true,
            home_light_ink: false,
            home_auto_hide: false,
        }
    );

    // Wake at t=200 -> open sheet -> sheet forces visible light status bar, keeps home-bar auto-hide.
    session.delivery().unwrap().wake(200).expect("wake open_sheet");
    let sheet = session.presented(session.presented_count() - 1).unwrap().presentation;
    assert_eq!(
        session.system_bars(sheet).expect("sheet bars"),
        ResolvedSystemBars {
            status_light_ink: true,
            status_visible: true,
            home_light_ink: false,
            home_auto_hide: true,
        }
    );

    // Wake at t=300 -> push Detail inside the sheet segment -> still inherits sheet top status bar rule.
    session.delivery().unwrap().wake(300).expect("wake push_detail");
    let detail = session.presented(session.presented_count() - 1).unwrap().presentation;
    assert_eq!(
        session.system_bars(detail).expect("detail in sheet bars"),
        ResolvedSystemBars {
            status_light_ink: true,
            status_visible: true,
            home_light_ink: true,
            home_auto_hide: false,
        }
    );
}
