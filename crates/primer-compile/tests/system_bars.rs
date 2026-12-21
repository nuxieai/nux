//! Integration tests for root `status-bar=` and `home-bar=` attributes.

use primer_compile::{Header, compile};
use primer_plan::{HomeBarAppearance, RootColorScheme, StatusBarAppearance};

fn compile_main(src: &str) -> Result<primer_plan::Plan, String> {
    let files = [("main.pr", src)];
    let header = Header { app: "app", experience: "sysbars", version: 1 };
    compile(&files, "main.pr", &header).map_err(|refused| refused.text(&files))
}

#[test]
fn static_status_bar_and_home_bar_emit_component_metadata() {
    let src = r##"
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
      Home

component Home
  view
    column status-bar="light-content" home-bar="dark-content" background-color="#101820"
      text "Hello"
"##;
    let plan = compile_main(src).expect("should compile");
    let t = plan.tables();
    let home = t.components.iter().find(|c| t.string(c.name) == Some("Home")).expect("Home component");
    assert_eq!(home.system_bars.status_bar, StatusBarAppearance::LightContent);
    assert_eq!(home.system_bars.home_bar, HomeBarAppearance::DarkContent);
    assert_eq!(home.system_bars.root_color_scheme, RootColorScheme::None);
    assert_eq!(home.system_bars.root_backdrop_light, 0xff10_1820);
    assert_eq!(home.system_bars.root_backdrop_dark, 0xff10_1820);
}

#[test]
fn reactive_status_bar_and_home_bar_emit_host_state_bindings_and_load() {
    let src = r##"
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
      Intro

component Intro
  state settled = false
  action reveal
    settled = true
  view
    column status-bar=(settled ? "light-content" : "hidden") home-bar=(settled ? "dark-content" : "auto-hide") color-scheme="dark"
      button id="go" press=reveal
        text "Reveal"
"##;
    let plan = compile_main(src).expect("reactive system bars should compile and load");
    let t = plan.tables();
    let idx = t.components.iter().position(|c| t.string(c.name) == Some("Intro")).expect("Intro");
    let comp_id = primer_plan::ComponentId(idx as u32);
    let intro = &t.components[idx];
    assert_eq!(intro.system_bars.status_bar, StatusBarAppearance::Auto);
    assert_eq!(intro.system_bars.home_bar, HomeBarAppearance::Auto);
    assert_eq!(intro.system_bars.root_color_scheme, RootColorScheme::Dark);

    let bindings = t.bindings_of(comp_id).expect("bindings");
    assert!(bindings.iter().any(|b| b.object == intro.root && t.string(b.key) == Some("status-bar")));
    assert!(bindings.iter().any(|b| b.object == intro.root && t.string(b.key) == Some("home-bar")));
}

#[test]
fn adaptive_theme_token_backdrop_populates_light_and_dark_argb() {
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
      Home

component Home
  view
    column background-color="surface"
      text "Adaptive"
"##;
    let plan = compile_main(src).expect("adaptive theme token should compile");
    let t = plan.tables();
    let home = t.components.iter().find(|c| t.string(c.name) == Some("Home")).expect("Home");
    assert_eq!(home.system_bars.root_backdrop_light, 0xfff8_f9fa);
    assert_eq!(home.system_bars.root_backdrop_dark, 0xff0b_0c10);
}

#[test]
fn refuses_non_root_system_bars() {
    let src = r##"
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
      Home

component Home
  view
    column
      box status-bar="light-content"
        text "Nested"
"##;
    let err = compile_main(src).expect_err("non-root status-bar must be refused");
    assert!(err.contains("root element"), "expected root element refusal, got: {err}");
}

#[test]
fn refuses_invalid_system_bar_literals_and_non_string_expressions() {
    let bad_status = r##"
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
      Home

component Home
  view
    column status-bar="dark"
      text "Wrong word"
"##;
    let err = compile_main(bad_status).expect_err("ambiguous 'dark' must be refused");
    assert!(
        err.contains("light-content") && err.contains("dark-content"),
        "expected valid words in refusal, got: {err}"
    );

    let bad_home = r##"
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
      Home

component Home
  view
    column home-bar="hidden"
      text "Use auto-hide"
"##;
    let err = compile_main(bad_home).expect_err("'hidden' on home-bar must be refused");
    assert!(err.contains("auto-hide"), "expected auto-hide in refusal, got: {err}");

    let bad_type = r##"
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
      Home

component Home
  view
    column status-bar=42
      text "Bad type"
"##;
    assert!(compile_main(bad_type).is_err(), "numeric status-bar must be refused");
}
