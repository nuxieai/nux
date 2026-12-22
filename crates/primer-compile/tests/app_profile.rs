#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{CatalogSpec, CheckOptions, ExternalPackages, Header, HostFeatures, check_with_options, emit};
use primer_plan::property::app_keys;
use primer_plan::{AdmissionBudget, EngineValue, Plan, Provides, Tables};

const HEADER: Header<'static> = Header { app: "app", experience: "editor_shell", version: 1 };

const ROOT_HARNESS: &str = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Screen
";

fn with_root(body: &str) -> String {
    format!("{ROOT_HARNESS}\n{body}")
}

fn app_opts<'a>(host_modules: &'a [&'a str]) -> CheckOptions<'a> {
    CheckOptions {
        catalog: CatalogSpec::STANDALONE,
        budget: AdmissionBudget::Desktop,
        host_features: HostFeatures {
            allow_hatches: true,
            allow_host_modules: !host_modules.is_empty(),
            host_modules,
        },
        ..CheckOptions::default()
    }
}

fn compile_app(body: &str, host_modules: &[&str]) -> Plan {
    let source = with_root(body);
    let checked = check_with_options(&[("main.pr", &source)], app_opts(host_modules), "main.pr")
        .unwrap_or_else(|e| panic!("expected program to check, got:\n{}", e.text(&[("main.pr", &source)])));
    let plan = emit(&checked, &HEADER)
        .unwrap_or_else(|e| panic!("expected program to emit, got:\n{}", e.text(&[("main.pr", &source)])));
    let bytes = primer_plan::encode_plan(plan.tables()).expect("PRMP encode");
    let decoded = primer_plan::decode_plan(&bytes).expect("PRMP decode");
    Plan::load_for_budget(decoded, &primer_plan::Provides::default(), AdmissionBudget::Desktop)
        .expect("Plan::load_for_budget(Desktop)")
}

fn find_constant<'a>(tables: &'a Tables, prop_key: u16) -> Option<&'a EngineValue> {
    tables
        .constants
        .iter()
        .find(|row| row.property == prop_key)
        .map(|row| &row.value)
}

fn constant_text<'a>(tables: &'a Tables, prop_key: u16) -> Option<&'a str> {
    match find_constant(tables, prop_key) {
        Some(EngineValue::Text(id)) => tables.string(*id),
        _ => None,
    }
}

#[test]
fn app_profile_compiles_desktop_layout_styles_pseudo_parts_and_inset_shadow() {
    let body = r#"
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

component Screen
  state active = false
  action toggle
    active = not active
  view
    row flex-wrap="wrap" align-content="stretch" row-gap=6 column-gap=8 overflow-x="hidden" overflow-y="auto" z-index=10
      button class=(active ? PillActive : PillBase) press=toggle
        text "Zoom 100%"
"#;

    let plan = compile_app(body, &[]);
    let tables = plan.tables();

    assert_eq!(constant_text(tables, app_keys::PROP_FLEX_WRAP), Some("wrap"));
    assert_eq!(constant_text(tables, app_keys::PROP_FONT_VARIANT_NUMERIC), Some("tabular-nums"));
    assert_eq!(constant_text(tables, app_keys::PROP_CURSOR_STYLE), Some("pointer"));
    assert_eq!(find_constant(tables, 61132), Some(&EngineValue::Number(12.0)));
    assert_eq!(find_constant(tables, app_keys::PROP_BOX_SHADOW_INSET), Some(&EngineValue::Bool(true)));
    assert_eq!(find_constant(tables, app_keys::PROP_HOVER_BACKGROUND_COLOR), Some(&EngineValue::Color(0xFF27_272A)));
    assert_eq!(find_constant(tables, app_keys::PROP_HOVER_OPACITY), Some(&EngineValue::Number(0.95)));
    assert_eq!(find_constant(tables, app_keys::PROP_HOVER_COLOR), Some(&EngineValue::Color(0xFFF4_F4F5)));
    assert_eq!(find_constant(tables, app_keys::PROP_HOVER_BORDER_COLOR), Some(&EngineValue::Color(0xFF63_66F1)));
    assert_eq!(find_constant(tables, app_keys::PROP_FOCUS_RING_COLOR), Some(&EngineValue::Color(0xFF63_66F1)));

    // Verify z-index emits native LayoutCssStyleBase::zIndexKind (61099) + zIndex (61100)
    // both as constants (row = 10) and reactive binding targets (active pill restoring "auto").
    const PROP_CSS_Z_INDEX_KIND: u16 = 61099;
    const PROP_CSS_Z_INDEX: u16 = 61100;
    const PROP_CSS_OVERFLOW_X: u16 = 61003;
    const PROP_CSS_OVERFLOW_Y: u16 = 61004;
    let has_z_binding = tables
        .binding_targets
        .iter()
        .any(|t| t.property == PROP_CSS_Z_INDEX_KIND)
        && tables
            .binding_targets
            .iter()
            .any(|t| t.property == PROP_CSS_Z_INDEX);
    assert!(has_z_binding, "expected reactive native z-index binding targets on conditional style");
    assert_eq!(find_constant(tables, PROP_CSS_Z_INDEX_KIND), Some(&EngineValue::Unsigned(1)));
    assert_eq!(find_constant(tables, PROP_CSS_Z_INDEX), Some(&EngineValue::Number(10.0)));
    // Verify align-content uses extended key, while overflow-x/y emit native CSS overflow keys.
    assert_eq!(constant_text(tables, app_keys::PROP_ALIGN_CONTENT), Some("stretch"));
    assert_eq!(find_constant(tables, PROP_CSS_OVERFLOW_X), Some(&EngineValue::Unsigned(2)));
    assert_eq!(find_constant(tables, PROP_CSS_OVERFLOW_Y), Some(&EngineValue::Unsigned(4)));
    // Verify row-gap (61075 = 6.0) and column-gap (61077 = 8.0).
    assert_eq!(find_constant(tables, 61075), Some(&EngineValue::Number(6.0)));
    assert_eq!(find_constant(tables, 61077), Some(&EngineValue::Number(8.0)));

    // Verify native Overflow keyword table supports scroll=3 and auto=4.
    assert_eq!(primer_plan::property::Keywords::Overflow.value("scroll"), Some(3));
    assert_eq!(primer_plan::property::Keywords::Overflow.value("auto"), Some(4));
    assert_eq!(primer_plan::property::Keywords::Justify.value("stretch"), None);
}

#[test]
fn app_profile_compiles_overlays_hatch_data_attrs_and_desktop_events() {
    let body = r#"
component Screen
  state hovered = false
  state count = 0
  state last_key = ""
  state mode: enum<"design", "animate"> = "design"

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

  view
    column hatch="selection-bar" data-static="ok" data-count=count data-mode=mode data-hovered=hovered hover=on_hover contextmenu=on_ctx dblclick=on_dbl key=on_key keyup=on_keyup
      button popovertarget="insert-menu" commandfor="insert-menu" command="toggle-popover"
        text "Insert"
      box id="insert-menu" popover="auto"
        text "Menu"
"#;

    let plan = compile_app(body, &[]);
    let tables = plan.tables();

    assert_eq!(constant_text(tables, app_keys::PROP_HATCH_NAME), Some("selection-bar"));
    assert_eq!(constant_text(tables, app_keys::PROP_POPOVER_MODE), Some("auto"));
    assert_eq!(constant_text(tables, app_keys::PROP_POPOVER_TARGET), Some("insert-menu"));
    assert_eq!(constant_text(tables, app_keys::PROP_COMMAND_FOR), Some("insert-menu"));
    assert_eq!(constant_text(tables, app_keys::PROP_COMMAND_NAME), Some("toggle-popover"));

    let data_objs: Vec<_> = tables
        .element_objects
        .iter()
        .filter(|obj| obj.kind == app_keys::TYPE_DATA_ATTR)
        .collect();
    assert_eq!(data_objs.len(), 4, "expected 4 TYPE_DATA_ATTR objects");

    // Static data-static="ok" should emit a constant value; reactive ones emit binding targets.
    assert_eq!(constant_text(tables, app_keys::PROP_DATA_ATTR_VALUE), Some("ok"));
    let data_bindings = tables
        .binding_targets
        .iter()
        .filter(|t| t.property == app_keys::PROP_DATA_ATTR_VALUE)
        .count();
    assert_eq!(data_bindings, 3, "expected 3 reactive data-* binding targets");

    let events: Vec<&str> = tables
        .handlers
        .iter()
        .filter_map(|h| tables.string(h.event))
        .collect();
    assert!(events.contains(&"hover"));
    assert!(events.contains(&"contextmenu"));
    assert!(events.contains(&"dblclick"));
    assert!(events.contains(&"keydown"));
    assert!(events.contains(&"keyup"));
}

#[test]
fn app_profile_compiles_host_module_tag_props_and_events() {
    let body = r#"
component Screen
  state zoom = 1
  state mode: enum<"design", "animate"> = "design"
  state selected = ""
  state ready_flag = false

  action on_select(id: string)
    selected = id

  action on_ready
    ready_flag = true

  action on_change(payload: string)
    selected = payload

  view
    stack width="100%" height="100%"
      nuxie-canvas id="viewport" flex=1 zoom=zoom mode=mode grid=true selection=on_select change=on_change ready=on_ready
"#;

    let plan = compile_app(body, &["nuxie-canvas"]);
    let tables = plan.tables();

    let host_objs: Vec<_> = tables
        .element_objects
        .iter()
        .filter(|obj| obj.kind == app_keys::TYPE_HOST_MODULE)
        .collect();
    assert_eq!(host_objs.len(), 1, "expected 1 TYPE_HOST_MODULE object");
    assert_eq!(constant_text(tables, app_keys::PROP_HOST_MODULE_TAG), Some("nuxie-canvas"));

    let prop_objs: Vec<_> = tables
        .element_objects
        .iter()
        .filter(|obj| obj.kind == app_keys::TYPE_DATA_ATTR)
        .collect();
    assert_eq!(prop_objs.len(), 3, "expected 3 host-module prop objects (zoom, mode, grid)");

    let events: Vec<&str> = tables
        .handlers
        .iter()
        .filter_map(|h| tables.string(h.event))
        .collect();
    assert!(events.contains(&"selection"));
    assert!(events.contains(&"change"));
    assert!(events.contains(&"ready"));
}

#[test]
fn app_profile_refuses_children_and_inline_text_on_host_module() {
    let with_child = with_root(
        "\
component Screen
  view
    nuxie-canvas
      text \"nope\"
",
    );
    assert!(
        check_with_options(&[("main.pr", &with_child)], app_opts(&["nuxie-canvas"]), "main.pr").is_err(),
        "host module with children must be refused"
    );

    let with_text = with_root(
        "\
component Screen
  view
    nuxie-canvas \"nope\"
",
    );
    assert!(
        check_with_options(&[("main.pr", &with_text)], app_opts(&["nuxie-canvas"]), "main.pr").is_err(),
        "host module with inline text must be refused"
    );
}

#[test]
fn app_profile_compiles_pure_expression_builtins() {
    let body = "\
component Screen
  state items: number[] = [-3, 0, 2, 5]
  derive positive = filter(items, n => n > 0)
  derive doubled = map(positive, n => abs(n) * 2)
  derive count = length(doubled)
  derive mag = abs(-42)

  view
    column
      text `${count} / ${mag}`
";

    let plan = compile_app(body, &[]);
    let tables = plan.tables();
    assert!(
        tables.code.iter().any(|i| matches!(i, primer_plan::Instr::Filter { .. })),
        "expected Instr::Filter in bytecode"
    );
    assert!(
        tables.code.iter().any(|i| matches!(i, primer_plan::Instr::Map { .. })),
        "expected Instr::Map in bytecode"
    );
    assert!(
        tables.code.iter().any(|i| matches!(i, primer_plan::Instr::Call(0))),
        "expected Builtin::Length in bytecode"
    );
    assert!(
        tables.code.iter().any(|i| matches!(i, primer_plan::Instr::Call(1))),
        "expected Builtin::Abs in bytecode"
    );
}

#[test]
fn app_profile_validates_command_pairing_hatch_and_event_payloads() {
    let missing_commandfor = with_root(
        "\
component Screen
  view
    button command=\"toggle-popover\"
      text \"Go\"
",
    );
    assert!(check_with_options(&[("main.pr", &missing_commandfor)], app_opts(&[]), "main.pr").is_err());

    let missing_command = with_root(
        "\
component Screen
  view
    button commandfor=\"menu\"
      text \"Go\"
",
    );
    assert!(check_with_options(&[("main.pr", &missing_command)], app_opts(&[]), "main.pr").is_err());

    let bad_hatch = with_root(
        "\
component Screen
  view
    box hatch=\"Bad Name!\"
      text \"x\"
",
    );
    assert!(check_with_options(&[("main.pr", &bad_hatch)], app_opts(&[]), "main.pr").is_err());

    let bad_hover_payload = with_root(
        "\
component Screen
  state last = 0
  action wrong(n: number)
    last = n
  view
    box hover=wrong
      text \"x\"
",
    );
    assert!(check_with_options(&[("main.pr", &bad_hover_payload)], app_opts(&[]), "main.pr").is_err());
}

#[test]
fn universal_primer_admits_language_constructs_while_host_features_stay_strictly_gated() {
    let universal_cases: &[(&str, &str)] = &[
        ("z-index", "component Screen\n  view\n    box z-index=10\n"),
        ("flex-wrap", "component Screen\n  view\n    row flex-wrap=\"wrap\"\n"),
        ("align-content", "component Screen\n  view\n    row align-content=\"center\"\n"),
        ("row-gap", "component Screen\n  view\n    row row-gap=8\n"),
        ("column-gap", "component Screen\n  view\n    row column-gap=8\n"),
        ("overflow-x", "component Screen\n  view\n    box overflow-x=\"hidden\"\n"),
        ("overflow-y", "component Screen\n  view\n    box overflow-y=\"auto\"\n"),
        ("font-variant-numeric", "component Screen\n  view\n    text \"123\" font-variant-numeric=\"tabular-nums\"\n"),
        ("cursor", "component Screen\n  view\n    box cursor=\"pointer\"\n"),
        ("inset shadow", "component Screen\n  view\n    box box-shadow=\"inset 0 1 2 #00000040\"\n"),
        (":hover part", "style S\n  :hover\n    opacity=0.8\ncomponent Screen\n  view\n    box class=S\n"),
        (":focus-visible part", "style S\n  :focus-visible\n    outline-color=#6366f1\ncomponent Screen\n  view\n    box class=S\n"),
        ("popover", "component Screen\n  view\n    box popover=\"auto\"\n"),
        ("popovertarget", "component Screen\n  view\n    button popovertarget=\"m\"\n      text \"Hi\"\n"),
        ("commandfor+command", "component Screen\n  view\n    button commandfor=\"m\" command=\"toggle-popover\"\n      text \"Hi\"\n"),
        ("hover event", "component Screen\n  state n = 0\n  action go\n    n = n + 1\n  view\n    box hover=go\n"),
        ("contextmenu event", "component Screen\n  state n = 0\n  action go\n    n = n + 1\n  view\n    box contextmenu=go\n"),
        ("dblclick event", "component Screen\n  state n = 0\n  action go\n    n = n + 1\n  view\n    box dblclick=go\n"),
        ("key event", "component Screen\n  state n = 0\n  action go\n    n = n + 1\n  view\n    box key=go\n"),
        ("keyup event", "component Screen\n  state n = 0\n  action go\n    n = n + 1\n  view\n    box keyup=go\n"),
        ("length builtin", "component Screen\n  state xs: number[] = [1, 2]\n  derive n = length(xs)\n  view\n    text `${n}`\n"),
        ("abs builtin", "component Screen\n  derive n = abs(-1)\n  view\n    text `${n}`\n"),
        ("map builtin", "component Screen\n  state xs: number[] = [1]\n  derive ys = map(xs, x => x + 1)\n  derive n = length(ys)\n  view\n    text `${n}`\n"),
        ("filter builtin", "component Screen\n  state xs: number[] = [1]\n  derive ys = filter(xs, x => x > 0)\n  derive n = length(ys)\n  view\n    text `${n}`\n"),
    ];

    // 1. All 24 universal constructs check and emit cleanly under default options (CustomerCloud + Mobile).
    for (label, body) in universal_cases {
        let src = with_root(body);
        let checked = check_with_options(&[("main.pr", &src)], CheckOptions::default(), "main.pr")
            .unwrap_or_else(|e| {
                panic!(
                    "expected universal Primer to accept `{label}`, got:\n{}",
                    e.text(&[("main.pr", &src)])
                )
            });
        emit(&checked, &HEADER).unwrap_or_else(|e| {
            panic!(
                "expected universal Primer to emit `{label}`, got:\n{}",
                e.text(&[("main.pr", &src)])
            )
        });
    }

    // 2. Trusted host escape hatches (`hatch`, `data-*`) and custom `[modules]` tags stay strictly gated.
    let hatch_cases: &[(&str, &str)] = &[
        ("hatch", "component Screen\n  view\n    box hatch=\"bar\"\n"),
        ("data-attr", "component Screen\n  view\n    box data-id=\"a\"\n"),
    ];
    let module_src = with_root("component Screen\n  view\n    nuxie-canvas\n");

    let all_host = HostFeatures {
        allow_hatches: true,
        allow_host_modules: true,
        host_modules: &["nuxie-canvas"],
    };

    // Refused under default options, AND refused under CustomerCloud / WorkspaceTool even if HostFeatures is passed.
    for denied_opts in [
        CheckOptions::default(),
        CheckOptions {
            catalog: CatalogSpec::HOSTED,
            host_features: all_host,
            ..CheckOptions::default()
        },
        CheckOptions {
            catalog: CatalogSpec::SANDBOXED,
            host_features: all_host,
            ..CheckOptions::default()
        },
        CheckOptions {
            catalog: CatalogSpec::CLOSED,
            host_features: all_host,
            ..CheckOptions::default()
        },
    ] {
        for (label, body) in hatch_cases {
            let src = with_root(body);
            assert!(
                check_with_options(&[("main.pr", &src)], denied_opts, "main.pr").is_err(),
                "expected `{label}` to be refused under {:?}",
                denied_opts.catalog
            );
        }
        assert!(
            check_with_options(&[("main.pr", &module_src)], denied_opts, "main.pr").is_err(),
            "expected host module tag to be refused under {:?}",
            denied_opts.catalog
        );
    }

    // Under EditorPanel, hatches and host modules are independently gated.
    let hatches_only = CheckOptions {
        catalog: CatalogSpec::STANDALONE,
        host_features: HostFeatures { allow_hatches: true, ..HostFeatures::default() },
        ..CheckOptions::default()
    };
    let modules_only = CheckOptions {
        catalog: CatalogSpec::STANDALONE,
        host_features: HostFeatures {
            allow_host_modules: true,
            host_modules: &["nuxie-canvas"],
            ..HostFeatures::default()
        },
        ..CheckOptions::default()
    };
    for (label, body) in hatch_cases {
        let src = with_root(body);
        assert!(check_with_options(&[("main.pr", &src)], hatches_only, "main.pr").is_ok(), "{label} should pass with allow_hatches");
        assert!(check_with_options(&[("main.pr", &src)], modules_only, "main.pr").is_err(), "{label} must fail without allow_hatches");
    }
    assert!(check_with_options(&[("main.pr", &module_src)], modules_only, "main.pr").is_ok());
    assert!(check_with_options(&[("main.pr", &module_src)], hatches_only, "main.pr").is_err());
}

#[test]
fn app_profile_handles_slot_lambdas_module_commands_precision_and_edge_cases() {
    // 1. filter/map inside slot children and inline `for` rows must keep lambda item local.
    let slot_and_for = "\
component Panel
  slot
  view
    column
      children

component Screen
  state items: number[] = [-2, 1, 4]
  state rows: string[] = [\"a\", \"b\"]
  view
    column
      Panel
        text `${length(filter(items, n => n > 0))}`
      for r in rows key=r
        text `${r}:${length(map(items, n => n * 2))}`
";
    let _ = compile_app(slot_and_for, &[]);

    // 2. Host module accepts reactive `command=` prop and preserves full f64 precision on `data-id=16777217`.
    let module_cmd_and_precision = "\
component Screen
  state cmd = \"zoom-in\"
  view
    nuxie-canvas command=cmd data-id=16777217
";
    let plan = compile_app(module_cmd_and_precision, &["nuxie-canvas"]);
    let tables = plan.tables();
    let has_full_precision_id = tables.constants.iter().any(|c| {
        c.property == app_keys::PROP_DATA_ATTR_VALUE
            && matches!(c.value, EngineValue::Text(id) if tables.string(id) == Some("16777217"))
    });
    assert!(has_full_precision_id, "expected full f64 precision '16777217' in PROP_DATA_ATTR_VALUE");
    let has_number_kind = tables
        .constants
        .iter()
        .any(|c| c.property == app_keys::PROP_DATA_ATTR_KIND && c.value == EngineValue::Unsigned(app_keys::DATA_ATTR_KIND_NUMBER));
    assert!(has_number_kind, "expected DATA_ATTR_KIND_NUMBER tag");

    // 3. Parenthesized host-module call syntax is explicitly refused instead of silently discarded.
    let paren_module = with_root("component Screen\n  view\n    nuxie-canvas(zoom=1)\n");
    assert!(check_with_options(&[("main.pr", &paren_module)], app_opts(&["nuxie-canvas"]), "main.pr").is_err());

    // 4. Shorthand gap / overflow overrides longhands in style inheritance order.
    let gap_override = "\
style Base
  gap=4

style Mid from Base
  row-gap=7

style Top from Mid
  gap=2

component Screen
  view
    column class=Top
      text \"ok\"
";
    let gap_plan = compile_app(gap_override, &[]);
    assert_eq!(find_constant(gap_plan.tables(), 61075), Some(&EngineValue::Number(2.0)));
    assert_eq!(find_constant(gap_plan.tables(), 61077), Some(&EngineValue::Number(2.0)));

    // 5. Mixing inset and outer shadows in a reactive box-shadow is refused; :disabled-only inset keeps marker.
    let mixed_shadow = with_root(
        "\
component Screen
  state active = false
  view
    box box-shadow=(active ? \"inset 0 1 2 #00000040\" : \"0 1 2 #00000040\")
",
    );
    assert!(check_with_options(&[("main.pr", &mixed_shadow)], app_opts(&[]), "main.pr").is_err());

    let disabled_inset = "\
style Btn
  :disabled
    box-shadow=\"inset 0 1 2 #00000040\"

component Screen
  state off = true
  view
    button class=Btn disabled=off
      text \"Go\"
";
    let dis_plan = compile_app(disabled_inset, &[]);
    assert_eq!(find_constant(dis_plan.tables(), app_keys::PROP_BOX_SHADOW_INSET), Some(&EngineValue::Bool(true)));

    // 6. scroll and input refuse overflow-x and overflow-y (`overflow.own`).
    let scroll_overflow_y = with_root(
        "\
component Screen
  view
    scroll height=120 overflow-y=\"hidden\"
      text \"hi\"
",
    );
    let checked = check_with_options(&[("main.pr", &scroll_overflow_y)], app_opts(&[]), "main.pr").unwrap();
    assert!(emit(&checked, &HEADER).is_err(), "scroll with overflow-y must be refused during emit");
}

#[test]
fn app_profile_round2_regressions_isolation_shadow_derive_gap_and_z_index() {
    // 1. Experience shadow::part strictly rejects `inset` (protects experience computed keyframes).
    assert_eq!(
        primer_plan::property::shadow::part(
            "inset 0 1 2 #00000040",
            primer_plan::property::shadow::ShadowPart::Color
        ),
        None
    );

    // 2. Lambda parameter with the same name as the enclosing `derive` does not trigger `derive.cycle`.
    let shadowed_derive = "\
component Screen
  state items: number[] = [-1, 2, 5]
  derive n = length(filter(items, n => n > 1))
  view
    text `${n}`
";
    let _ = compile_app(shadowed_derive, &[]);

    // 3. Fractional `z-index` literal is refused.
    let frac_z = with_root("component Screen\n  view\n    box z-index=1.5\n");
    assert!(check_with_options(&[("main.pr", &frac_z)], app_opts(&[]), "main.pr").is_err());

    // 4. `row-gap` / `column-gap` on non-flex containers (`scroll`) and disabled-only overflow on `input` are refused cleanly.
    let scroll_row_gap = with_root(
        "\
component Screen
  view
    scroll height=100 row-gap=8
      text \"hi\"
",
    );
    let checked = check_with_options(&[("main.pr", &scroll_row_gap)], app_opts(&[]), "main.pr").unwrap();
    assert!(emit(&checked, &HEADER).is_err(), "scroll with row-gap must be refused");

    let input_disabled_overflow = with_root(
        "\
style DisOverflow
  :disabled
    overflow-y=\"hidden\"

component Screen
  state off = true
  state val = \"\"
  action set_val(next: string)
    val = next
  view
    input class=DisOverflow disabled=off value=val change=set_val label=\"Name\"
",
    );
    let checked = check_with_options(&[("main.pr", &input_disabled_overflow)], app_opts(&[]), "main.pr").unwrap();
    let err = emit(&checked, &HEADER).expect_err("input with disabled-only overflow-y must be refused");
    assert!(err.faults.is_empty(), "expected clean refusal, not fault: {err:?}");
    assert!(
        err.refusals.iter().any(|r| r.id == "overflow.own"),
        "expected overflow.own refusal, got: {err:?}"
    );

    // 5. Unreachable `:disabled` inset shadow does not pollute an outer resting shadow when `disabled=false`.
    let unreachable_disabled_inset = "\
style Btn
  box-shadow=\"0 1 2 #00000040\"
  :disabled
    box-shadow=\"inset 0 1 2 #00000040\"

component Screen
  view
    button class=Btn disabled=false
      text \"Go\"
";
    let plan = compile_app(unreachable_disabled_inset, &[]);
    assert_eq!(find_constant(plan.tables(), app_keys::PROP_BOX_SHADOW_INSET), None);

    // 6. Uniform `gap` collapses back to `gap` so `transition` on `gap` still works in app profile.
    let gap_transition = "\
component Screen
  state open = false
  view
    row gap=(open ? 12 : 4) transition=\"gap 150ms ease\"
      text \"a\"
      text \"b\"
";
    let _ = compile_app(gap_transition, &[]);

    // 7. Conditional `:hover` color falls back to resting background-color instead of transparent black.
    let hover_fallback = "\
style Base
  background-color=#202020

style Hot from Base
  :hover
    background-color=#303030

component Screen
  state hot = false
  view
    button class=(hot ? Hot : Base)
      text \"Go\"
";
    let hover_plan = compile_app(hover_fallback, &[]);
    let hover_tables = hover_plan.tables();
    let hover_bg_binding = hover_tables
        .binding_targets
        .iter()
        .find(|t| t.property == app_keys::PROP_HOVER_BACKGROUND_COLOR)
        .expect("expected reactive hover background-color binding");
    let binding_expr = &hover_tables.bindings[hover_bg_binding.binding.0 as usize].value;
    let slice = &hover_tables.code[binding_expr.start as usize..(binding_expr.start + binding_expr.len) as usize];
    // Ensure the Base resting color (#202020) appears in the hover binding's constants/bytecode instead of transparent #00000000.
    fn value_contains_text(value: &primer_plan::Value, needle: &str) -> bool {
        match value {
            primer_plan::Value::Text(s) => s.eq_ignore_ascii_case(needle),
            primer_plan::Value::Some(inner) => value_contains_text(inner, needle),
            primer_plan::Value::Record(items) | primer_plan::Value::List(items) => {
                items.iter().any(|item| value_contains_text(item, needle))
            }
            _ => false,
        }
    }
    let pushed_has = |needle: &str| {
        slice.iter().any(|i| match *i {
            primer_plan::Instr::Text(id) => hover_tables.string(id).is_some_and(|s| s.eq_ignore_ascii_case(needle)),
            primer_plan::Instr::Const(id) => hover_tables
                .data
                .get(id.0 as usize)
                .is_some_and(|v| value_contains_text(v, needle)),
            _ => false,
        })
    };
    assert!(
        pushed_has("#202020") || pushed_has("#202020ff") || pushed_has("#ff202020"),
        "expected resting background-color fallback in hover expression: {slice:?}, data={:?}",
        hover_tables.data
    );
    assert!(
        !pushed_has("#00000000"),
        "hover fallback must not emit transparent #00000000: {slice:?}, data={:?}",
        hover_tables.data
    );
}

#[test]
fn host_modules_without_allow_hatches_refuses_hatch_and_data_attrs() {
    let wrap = |line: &str| {
        format!(
            "routes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    start\n  action start\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Screen()\n\ncomponent Screen\n  view\n    {line}\n"
        )
    };
    let opts = CheckOptions {
        catalog: CatalogSpec::STANDALONE,
        budget: AdmissionBudget::Desktop,
        host_features: HostFeatures {
            allow_hatches: false,
            allow_host_modules: true,
            host_modules: &["nuxie-canvas"],
        },
        ..CheckOptions::default()
    };
    let valid_mod = wrap("nuxie-canvas zoom=1");
    check_with_options(&[("main.pr", &valid_mod)], opts, "main.pr")
        .expect("custom module prop should compile when allow_host_modules is true");

    for line in [
        "nuxie-canvas hatch=\"foo\"",
        "nuxie-canvas data-id=\"a\"",
        "nuxie-canvas data-slot_id=1",
        "nuxie-canvas data-1=1",
    ] {
        let forbidden = wrap(line);
        let err = check_with_options(&[("main.pr", &forbidden)], opts, "main.pr")
            .expect_err("hatch= and data-* must be refused on host modules when allow_hatches is false");
        assert!(
            err.refusals.iter().any(|r| r.id == "view.unknown_attribute"),
            "expected view.unknown_attribute refusal for `{line}`, got: {:?}",
            err.refusals
        );
    }
}

#[test]
fn library_widget_wrapper_single_root_reserved_events_and_required_widgets() {
    let ui_lib = "\
shape GridColumn
  key: string
  label: string

shape GridRow
  id: string
  cells: string[]

tag ui-data-grid host=\"workspace-ui\"
  columns: GridColumn[]
  rows: GridRow[]
  sort_dir: enum<\"asc\", \"desc\">
  loading: boolean
  has_more: boolean
  event on_select(id: string)
  event on_sort(key: string, dir: string)
";
    let external = ExternalPackages {
        prefixes: &["workspace"],
        modules: &[("workspace/ui", ui_lib)],
        ..ExternalPackages::default()
    };
    let opts = CheckOptions {
        catalog: CatalogSpec::STANDALONE,
        budget: AdmissionBudget::WorkspaceTool,
        host_features: HostFeatures::default(),
        external,
        ..CheckOptions::default()
    };

    // Wrapper component whose sole root is a library widget counts as one root element (accepts height/id).
    let wrapper_src = format!(
        "use GridColumn, GridRow, ui-data-grid from \"workspace/ui\"\n\n{ROOT_HARNESS}\n\
component GridWrapper
  state cols: GridColumn[] = []
  state rows: GridRow[] = []
  view
    ui-data-grid columns=cols rows=rows sort_dir=\"asc\" loading=false has_more=false

component Screen
  view
    column flex=1
      GridWrapper id=\"grid\" height=240
"
    );
    let checked = check_with_options(&[("main.pr", &wrapper_src)], opts, "main.pr")
        .expect("typed host widget wrapper component must count as a single root element");
    let emitted = emit(&checked, &HEADER).expect("widget wrapper emits cleanly");
    let plan = Plan::load_for_budget(
        emitted.tables().clone(),
        &Provides::nothing(),
        AdmissionBudget::WorkspaceTool,
    )
    .expect("plan loads under WorkspaceTool");
    assert_eq!(plan.required_widgets(), vec!["ui-data-grid"]);

    // Reserved internal DOM and swipe event names are refused on widget tags.
    for reserved in [
        "tap",
        "keydown",
        "keyup",
        "hover",
        "contextmenu",
        "dblclick",
        "swiperight",
        "swipeleft",
        "swipeup",
        "swipedown",
    ] {
        let bad_lib = format!("tag ui-bad host=\"workspace-ui\"\n  event {reserved}(x: string)\n");
        let bad_ext = ExternalPackages {
            prefixes: &["workspace"],
            modules: &[("workspace/ui", bad_lib.as_str())],
            ..ExternalPackages::default()
        };
        let bad_app = format!(
            "use ui-bad from \"workspace/ui\"\n\n{ROOT_HARNESS}\ncomponent Screen\n  view\n    ui-bad\n"
        );
        let bad_opts = CheckOptions {
            catalog: CatalogSpec::STANDALONE,
            budget: AdmissionBudget::WorkspaceTool,
            host_features: HostFeatures::default(),
            external: bad_ext,
            ..CheckOptions::default()
        };
        let err = check_with_options(&[("main.pr", &bad_app)], bad_opts, "main.pr")
            .expect_err(&format!("expected refusal for reserved widget event `{reserved}`"));
        assert!(
            err.refusals.iter().any(|r| r.id == "tag.attribute"),
            "expected tag.attribute for reserved widget event `{reserved}`, got: {:?}",
            err.refusals
        );
    }
}

#[test]
fn workspace_tool_budget_raises_static_for_row_limit_above_mobile() {
    let items: String = (0..300).map(|i| i.to_string()).collect::<Vec<_>>().join(", ");
    let src = with_root(&format!(
        "component Screen\n  view\n    column\n      for n in [{items}] key=n\n        text `${{n}}`\n"
    ));
    let mobile_opts = CheckOptions {
        catalog: CatalogSpec::STANDALONE,
        budget: AdmissionBudget::Mobile,
        ..CheckOptions::default()
    };
    let mobile_err = check_with_options(&[("main.pr", &src)], mobile_opts, "main.pr")
        .expect_err("300 rows must exceed Mobile MAX_ROWS (256)");
    assert!(
        mobile_err.refusals.iter().any(|r| r.id == "limit.rows"),
        "expected limit.rows, got: {:?}",
        mobile_err.refusals
    );

    let tool_opts = CheckOptions {
        catalog: CatalogSpec::STANDALONE,
        budget: AdmissionBudget::WorkspaceTool,
        ..CheckOptions::default()
    };
    let checked = check_with_options(&[("main.pr", &src)], tool_opts, "main.pr")
        .expect("300 rows must be accepted by checker under WorkspaceTool budget (max 1024)");
    assert_eq!(checked.budget, AdmissionBudget::WorkspaceTool);
    let emitted = emit(&checked, &HEADER).expect("300-row fixed list emits via constant pool without exceeding MAX_STACK");
    let plan = Plan::load_for_budget(
        emitted.tables().clone(),
        &Provides::nothing(),
        AdmissionBudget::WorkspaceTool,
    )
    .expect("300-row fixed list plan loads cleanly under WorkspaceTool");
    assert_eq!(plan.limits().max_rows, primer_plan::limits::WORKSPACE_TOOL_MAX_ROWS);

    let too_many: String = (0..1025).map(|i| i.to_string()).collect::<Vec<_>>().join(", ");
    let over_src = with_root(&format!(
        "component Screen\n  view\n    column\n      for n in [{too_many}] key=n\n        text `${{n}}`\n"
    ));
    let over_err = check_with_options(&[("main.pr", &over_src)], tool_opts, "main.pr")
        .expect_err("1025 rows must exceed WorkspaceTool MAX_ROWS (1024)");
    assert!(
        over_err.refusals.iter().any(|r| r.id == "limit.rows"),
        "expected limit.rows, got: {:?}",
        over_err.refusals
    );
}
