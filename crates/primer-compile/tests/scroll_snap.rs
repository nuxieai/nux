//! Compiler validation & plan emission tests for controlled snapped `<scroll>`
//! (`snap`, `snap-align`, `index`, `change`, `scroll-to`) and deterministic
//! snapped scroll test steps (`swipe "<scroll_id>" left/right/up/down` and
//! `scroll "<scroll_id>" to <target>`).

use primer_compile::{Header, compile_with_scene};
use primer_plan::EngineValue;
use primer_plan::property::{app_keys, words};

fn header() -> Header<'static> {
    Header {
        app: "nuxie.test",
        experience: "scroll-snap-test",
        version: 1,
    }
}

fn compile_single(src: &str) -> Result<primer_plan::Plan, String> {
    let files = [("main.pr", src)];
    compile_with_scene(&files, "main", &header())
        .map(|(plan, _, _)| plan)
        .map_err(|refused| refused.text(&files))
}

#[test]
fn valid_controlled_snapped_carousel_wheel_and_scroll_to_emit_expected_plan() {
    let src = "\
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
  state month = 2
  state offset = 0

  action set_page(next: number)
    page = next

  action set_month(next: number)
    month = next

  view
    column height=\"100%\"
      scroll id=\"pages\" axis=\"x\" snap=\"page\" index=page change=set_page height=200
        row height=\"100%\"
          box width=390 height=\"100%\"
            text \"A\"
          box width=390 height=\"100%\"
            text \"B\"
      scroll id=\"wheel\" axis=\"y\" snap=\"item\" snap-align=\"center\" index=month change=set_month height=166
        column padding=\"67 0\"
          box height=32
            text \"Jan\"
          box height=32
            text \"Feb\"
          box height=32
            text \"Mar\"
      scroll id=\"countries\" flex=1 scroll-to=offset
        column
          text \"Argentina\"
          text \"Zimbabwe\"
";

    let plan = compile_single(src).expect("snapped scroll program must compile cleanly");
    let t = plan.tables();

    let has_page_mode = t.constants.iter().any(|c| {
        c.property == app_keys::PROP_SCROLL_SNAP_MODE
            && c.value == EngineValue::Unsigned(app_keys::SCROLL_SNAP_PAGE)
    });
    let has_item_mode = t.constants.iter().any(|c| {
        c.property == app_keys::PROP_SCROLL_SNAP_MODE
            && c.value == EngineValue::Unsigned(app_keys::SCROLL_SNAP_ITEM)
    });
    let has_center_align = t.constants.iter().any(|c| {
        c.property == app_keys::PROP_SCROLL_SNAP_ALIGN
            && c.value == EngineValue::Unsigned(app_keys::SCROLL_SNAP_ALIGN_CENTER)
    });
    assert!(has_page_mode, "expected PROP_SCROLL_SNAP_MODE = Page");
    assert!(has_item_mode, "expected PROP_SCROLL_SNAP_MODE = Item");
    assert!(has_center_align, "expected PROP_SCROLL_SNAP_ALIGN = Center");

    let has_index_binding = t.binding_targets.iter().any(|bt| bt.property == app_keys::PROP_SCROLL_TARGET_INDEX);
    let has_scroll_to_binding = t.binding_targets.iter().any(|bt| bt.property == app_keys::PROP_SCROLL_TO);
    assert!(has_index_binding, "expected binding target for PROP_SCROLL_TARGET_INDEX");
    assert!(has_scroll_to_binding, "expected binding target for PROP_SCROLL_TO");

    let change_handlers = t
        .handlers
        .iter()
        .filter(|h| t.string(h.event) == Some(words::CHANGE))
        .count();
    assert_eq!(change_handlers, 2, "expected 2 scroll change= handlers");

    // Snapped scrolls must NOT emit platform control island rows.
    assert!(t.islands.is_empty(), "scroll must not emit IslandRow entries");
}

#[test]
fn invalid_scroll_snap_attribute_combinations_and_types_are_refused() {
    let wrap = |scroll_line: &str| {
        format!(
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
  state n = 0
  state s = \"hi\"
  action on_num(v: number)
    n = v
  action on_str(v: string)
    s = v
  view
    column height=\"100%\"
      {scroll_line}
        column
          text \"Item\"
"
        )
    };

    let cases = [
        ("scroll id=\"a\" index=n flex=1", "requires `snap=\"page\"` or `snap=\"item\"`"),
        ("scroll id=\"a\" change=on_num flex=1", "requires `snap=\"page\"` or `snap=\"item\"`"),
        ("scroll id=\"a\" snap-align=\"center\" flex=1", "requires `snap=\"page\"` or `snap=\"item\"`"),
        ("scroll id=\"a\" snap=\"page\" index=n scroll-to=n flex=1", "not both"),
        ("scroll id=\"a\" axis=\"both\" snap=\"page\" flex=1", "not `axis=\"both\"`"),
        ("scroll id=\"a\" axis=\"both\" scroll-to=n flex=1", "not `axis=\"both\"`"),
        ("scroll id=\"a\" snap=\"bogus\" flex=1", "not a scroll snap mode"),
        ("scroll id=\"a\" snap=\"item\" snap-align=\"end\" flex=1", "not a scroll snap alignment"),
        ("scroll id=\"a\" snap=\"page\" index=s flex=1", "takes a `number`"),
        ("scroll id=\"a\" scroll-to=s flex=1", "takes a `number`"),
        ("scroll id=\"a\" snap=\"page\" change=on_str flex=1", "number"),
    ];

    for (scroll_line, needle) in cases {
        let err = compile_single(&wrap(scroll_line))
            .expect_err(&format!("expected refusal for `{scroll_line}`"));
        assert!(
            err.contains(needle),
            "refusal for `{scroll_line}` did not contain `{needle}`:\n{err}"
        );
    }
}
