#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{Header, compile};
use primer_fmt::{
    FormatOptions, check_formatted, format_line_snippet, format_source, format_source_with_options,
};

const HEADER: Header<'static> = Header {
    app: "app",
    experience: "fmt-test",
    version: 1,
};

fn assert_idempotent_and_compile_equivalent(before: &str) -> String {
    let before_plan = compile(&[("main.pr", before)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("input failed to compile:\n{}", r.text(&[("main.pr", before)])));

    let formatted = format_source(before);
    let second = format_source(&formatted);
    assert_eq!(
        formatted, second,
        "formatter is not idempotent:\n--- pass 1 ---\n{formatted}\n--- pass 2 ---\n{second}"
    );
    assert!(
        check_formatted(&formatted),
        "check_formatted returned false on formatted output"
    );

    let after_plan = compile(&[("main.pr", &formatted)], "main", &HEADER).unwrap_or_else(|r| {
        panic!(
            "formatted output failed to compile:\n{formatted}\n{}",
            r.text(&[("main.pr", &formatted)])
        )
    });

    assert_eq!(
        before_plan.name(),
        after_plan.name(),
        "compiled plan hash changed after formatting!\n--- formatted ---\n{formatted}"
    );
    assert_eq!(
        before_plan.dump(),
        after_plan.dump(),
        "compiled plan dump changed after formatting!\n--- formatted ---\n{formatted}"
    );
    formatted
}

#[test]
fn normalizes_line_endings_tabs_trailing_whitespace_and_blank_lines() {
    let src = "\r\n\r\n// file header  \r\nroutes nav\r\n\thome \"/\"\r\n\r\n\r\nevent client opened()\r\n\r\ncomponent App   \r\n\tstate count = 0  \r\n\ton opened\r\n\t\tbegin\r\n\taction begin\r\n\t\tnav = push(nav, path(\"home\"))\r\n\r\n\r\n\tview\t\r\n\t\tfor e in stack(nav) key=e.id\r\n\t\t\tif e.name == \"home\"\r\n\t\t\t\tHome   \r\n\r\ncomponent Home\r\n\tview\r\n\t\tbox\r\n\r\n\r\n";
    let formatted = format_source(src);
    assert_eq!(formatted, format_source(&formatted));
    assert!(check_formatted(&formatted));
    assert!(formatted.starts_with(
        "// file header\nroutes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  state count = 0\n"
    ));
    assert!(!formatted.contains('\t'));
    assert!(!formatted.contains('\r'));
    assert!(!formatted.contains("\n\n\n"));
    assert!(formatted.ends_with("component Home\n  view\n    box\n"));
    compile(&[("main.pr", &formatted)], "main", &HEADER).unwrap_or_else(|r| {
        panic!(
            "tab-normalized file failed to compile:\n{formatted}\n{}",
            r.text(&[("main.pr", &formatted)])
        )
    });
}

#[test]
fn whitespace_only_file_formats_to_empty() {
    assert_eq!(format_source("   \r\n\t\n  \n"), "");
    assert!(check_formatted(""));
}

#[test]
fn keeps_long_use_single_line_and_sorts_imported_names() {
    // Modeled on tools/experiments/main.pr:6-9 with >120 columns on one `use`.
    let helper = "\
export shape AlphaItem
  id: string

export shape BetaItem
  id: string

export shape GammaItem
  id: string

export shape DeltaItem
  id: string

export shape EpsilonItem
  id: string

export shape ZetaItem
  id: string

export shape EtaItem
  id: string

export shape ThetaItem
  id: string
";
    let main_before = "\
use ZetaItem, GammaItem as RenamedGamma, AlphaItem, ThetaItem, DeltaItem, BetaItem, EtaItem, EpsilonItem from \"models\"

event client opened()

component App
  state a: option<AlphaItem> = none
  state b: option<BetaItem> = none
  state g: option<RenamedGamma> = none
  state d: option<DeltaItem> = none
  state e: option<EpsilonItem> = none
  state z: option<ZetaItem> = none
  state h: option<EtaItem> = none
  state t: option<ThetaItem> = none
  on opened
    noop
  action noop
    a = none
";
    let before_files = [("main.pr", main_before), ("models.pr", helper)];
    let before_plan = compile(&before_files, "main", &HEADER)
        .unwrap_or_else(|r| panic!("input failed:\n{}", r.text(&before_files)));

    let formatted_main = format_source(main_before);
    assert_eq!(formatted_main, format_source(&formatted_main));
    let first_line = formatted_main.lines().next().expect("has first line");
    assert!(
        first_line.len() > 100,
        "expected long single-line use (>100 chars), got: {first_line}"
    );
    assert_eq!(
        first_line,
        "use AlphaItem, BetaItem, DeltaItem, EpsilonItem, EtaItem, GammaItem as RenamedGamma, ThetaItem, ZetaItem from \"models\""
    );

    let after_files = [("main.pr", formatted_main.as_str()), ("models.pr", helper)];
    let after_plan = compile(&after_files, "main", &HEADER)
        .unwrap_or_else(|r| panic!("formatted failed:\n{formatted_main}\n{}", r.text(&after_files)));
    assert_eq!(before_plan.name(), after_plan.name());
    assert_eq!(before_plan.dump(), after_plan.dump());
}

#[test]
fn canonicalizes_declaration_and_clause_spacing() {
    let src = "\
routes nav
  home \"/\"

shape Purchase
  status: string

event client opened()
send buy(sku: string): Purchase   needs   client

component App
  state  count:  number  =  0   persist
  state  status  =  \"\"
  mutation  bought:  Purchase   queue   then  on_bought   else  on_failed

  on opened
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action  start_buy
    send  bought  =  buy( sku = \"pro\" )

  action  on_bought(res:  Purchase)
    status  =  res.status

  action  on_failed
    status  =  \"offline\"

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(start_buy=start_buy)

component Home
  props
    start_buy: action
  view
    button   id = \"buy\"   press = start_buy
      text  \"Buy\"
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(formatted.contains("send buy(sku: string): Purchase needs client\n"));
    assert!(formatted.contains("  state count: number = 0 persist\n"));
    assert!(
        formatted.contains("  mutation bought: Purchase queue then on_bought else on_failed\n")
    );
    assert!(formatted.contains("    send bought = buy(sku=\"pro\")\n"));
    assert!(formatted.contains("  action on_bought(res: Purchase)\n"));
    assert!(formatted.contains("    button id=\"buy\" press=start_buy\n"));
}

#[test]
fn wraps_long_component_calls_shape_constructors_and_lists_within_100_cols() {
    let src = "\
routes nav
  home \"/\"

event client opened()

shape CardProps
  title: string
  subtitle: string
  badge_label: string
  footer_note: string
  accent_label: string

component App
  state labels = [\"first-feature-label\", \"second-feature-label\", \"third-feature-label\", \"fourth-feature-label\", \"fifth-feature-label\"]
  derive summary = CardProps(title=\"Unlimited Access\", subtitle=\"Sync across every device\", badge_label=\"Popular\", footer_note=\"Cancel anytime\", accent_label=\"Save 40%\")
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        FeatureCard(title=summary.title, subtitle=summary.subtitle, badge_label=summary.badge_label, footer_note=summary.footer_note, accent_label=summary.accent_label)

component FeatureCard
  props
    title: string
    subtitle: string
    badge_label: string
    footer_note: string
    accent_label: string
  view
    column
      text title
      text subtitle
      text badge_label
      text footer_note
      text accent_label
";
    let formatted = assert_idempotent_and_compile_equivalent(src);

    // Every wrapped line must stay within 100 columns and obey lines.rs (`inner <= above + 2`).
    for line in formatted.lines() {
        assert!(
            line.chars().count() <= 100,
            "expected wrapped line <= 100 chars, got {} chars: {line}",
            line.chars().count()
        );
    }
    // Simple string list literals bin-pack compactly within 100 columns.
    assert!(formatted.contains(
        "  state labels = [\n    \"first-feature-label\", \"second-feature-label\", \"third-feature-label\", \"fourth-feature-label\",\n    \"fifth-feature-label\"\n  ]\n"
    ), "formatted:\n{formatted}");
    // Complex/long named args (>28 chars or dotted expressions) keep 1-item-per-line layout.
    assert!(formatted.contains("  derive summary = CardProps(\n    title=\"Unlimited Access\",\n"));
    assert!(formatted.contains("        FeatureCard(\n          title=summary.title,\n"));
}

#[test]
fn unwraps_short_multiline_call_back_to_single_line() {
    let src = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Badge(
          label=\"Pro\",
          tone=\"good\"
        )

component Badge
  props
    label: string
    tone: string
  view
    text label
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(
        formatted.contains("        Badge(label=\"Pro\", tone=\"good\")\n"),
        "expected short wrapped call to unwrap:\n{formatted}"
    );
}

#[test]
fn preserves_comments_above_lines_inside_continuations_and_at_eof() {
    let src = "\
// Top banner comment
routes nav
  home \"/\"

event client opened()

component App
  // State comment
  state ready = true
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        // Before card
        Card(
          // Title comment
          title=\"Hello\",
          // Subtitle comment
          subtitle=\"World\"
        )

component Card
  props
    title: string
    subtitle: string
  view
    column
      text title
      text subtitle
// Trailing EOF comment
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(formatted.contains("// Top banner comment\n"));
    assert!(formatted.contains("  // State comment\n"));
    assert!(formatted.contains("        // Before card\n"));
    assert!(formatted.contains("          // Title comment\n"));
    assert!(formatted.contains("          // Subtitle comment\n"));
    assert!(formatted.contains("// Trailing EOF comment\n"));
}

#[test]
fn canonicalizes_match_layout_expand_and_collapse() {
    let src = "\
type Tier = enum<\"free\", \"pro\", \"team\">

event client opened()

component App
  state tier: Tier = \"free\"
  state picked: option<number> = none

  // >2 arms inline match expands to canonical multi-line block form
  derive tier_price = match tier { case \"free\" => 0, case \"pro\" => 9, case \"team\" => 29 }

  // Short 2-arm option block match collapses to compact inline form
  derive resolved =
    match picked
      case some(v) => v
      case none => 0

  on opened
    noop
  action noop
    tier = \"free\"
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(
        formatted.contains(
            "  derive tier_price =\n    match tier\n      case \"free\" => 0\n      case \"pro\" => 9\n      case \"team\" => 29\n"
        ),
        "expected >2-arm match to expand:\n{formatted}"
    );
    assert!(
        formatted.contains(
            "  derive resolved = match picked { case some(v) => v, case none => 0 }\n"
        ),
        "expected short 2-arm option match to collapse:\n{formatted}"
    );
}

#[test]
fn expanding_inline_match_with_long_list_subject_is_single_pass_idempotent() {
    let src = "\
event client opened()

component App
  state idx = 0
  derive greeting = match [\"First really long greeting message for user one\", \"Second really long greeting message for user two\", \"Third really long greeting message\"].at(idx) { case some(v) => v, case none => \"\" }
  on opened
    noop
  action noop
    idx = 0
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(
        formatted.contains("  derive greeting =\n    match [\n"),
        "expected long-subject match to expand and wrap in pass 1:\n{formatted}"
    );
}

#[test]
fn preserves_style_theme_keyframes_ternary_templates_and_vendor_attributes() {
    let src = "\
routes nav
  home \"/\"

event client opened()

theme
  ink = #000000
  snow = #ffffff

style Entry
  color=\"snow\" letter-spacing=-0.55
  ::placeholder
    color=\"snow\"
  :disabled
    opacity=0.5

keyframes fade
  from opacity=1
  to opacity=0

component App
  state count = 2
  derive label = count > 1 ? `Items: ${count  +  1}` : \"One\"
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(label=label)

component Home
  props
    label: string
  view
    column
      if label != \"\"
        box -primer-exit-animation=\"fade 200ms\"
          text (label)
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(formatted.contains("  ink = #000000\n"));
    assert!(formatted.contains("  color=\"snow\" letter-spacing=-0.55\n"));
    assert!(formatted.contains("  ::placeholder\n"));
    assert!(formatted.contains("  :disabled\n"));
    assert!(formatted.contains("  derive label = count > 1 ? `Items: ${count + 1}` : \"One\"\n"));
    assert!(formatted.contains("        box -primer-exit-animation=\"fade 200ms\"\n"));
    assert!(formatted.contains("          text (label)\n"));
}

#[test]
fn format_line_snippet_and_options_work() {
    let line =
        format_line_snippet("mutation  bought:  Purchase   then  receipt   else  receipt_failed", 2);
    assert_eq!(
        line,
        "  mutation bought: Purchase then receipt else receipt_failed"
    );

    let res = format_source_with_options(
        "event client opened()\n\ncomponent App\n  on opened\n    noop\n  action noop\n    exit\n",
        FormatOptions { max_width: 80 },
    );
    assert!(!res.changed);
}

#[test]
fn preserves_standalone_cr_inside_comments_and_strings() {
    // Standalone `\r` is NOT a line break in `primer-compile/src/lines.rs` (`str::lines`).
    let src = "event client opened()\n\ncomponent App\n  state x = 1\n  on opened\n    go_next\n  action go_next\n    // disabled\r    x = 2\n    x = 1\n";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(
        formatted.contains("    // disabled\r    x = 2\n"),
        "standalone CR inside comment must not activate commented-out code:\n{formatted:?}"
    );
}

#[test]
fn generic_returning_fn_and_wrapped_fn_signature_are_idempotent() {
    let src = "\
shape Choice
  id: string

fn first_choice(xs: Choice[]): option<Choice> = none

fn pick_default_choice(primary_choices: Choice[], fallback_choices: Choice[], preferred_id: string): option<Choice> = none

event client opened()

component App
  state picked: option<Choice> = first_choice([])
  on opened
    noop
  action noop
    picked = pick_default_choice([], [], \"a\")
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(
        formatted.contains("fn first_choice(xs: Choice[]): option<Choice> = none\n"),
        "expected spaces around `=` on generic-returning fn:\n{formatted}"
    );
    assert!(
        formatted.contains("): option<Choice> = none\n"),
        "expected spaces around `=` after wrapped fn signature:\n{formatted}"
    );
}

#[test]
fn preserves_tight_calls_to_contextual_keyword_identifiers() {
    let src = "\
fn given(x: number): number = x + 1

event client opened()

component App
  state  count  =  0
  on opened
    bump
  action bump
    count = given(count)
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(
        formatted.contains("    count = given(count)\n"),
        "tight call `given(count)` must not gain a space:\n{formatted}"
    );
    assert!(
        formatted.contains("  state count = 0\n"),
        "unrelated spacing in the same file must still be formatted:\n{formatted}"
    );
}

#[test]
fn keeps_needs_capability_placeholders_tight_while_formatting_imports() {
    let helper = "export shape Item\n  id: string\n";
    let src = "\
use Beta, Alpha from \"models\"

source watch(topic: string): string needs server, realtime.<tool>.<topic>

event client opened()

component App
  state x = \"\"
  on opened
    noop
  action noop
    x = \"ok\"
";
    let formatted = format_source(src);
    assert_eq!(formatted, format_source(&formatted));
    assert!(
        formatted.starts_with("use Alpha, Beta from \"models\"\n"),
        "imports must still sort when needs placeholders exist:\n{formatted}"
    );
    assert!(
        formatted.contains("source watch(topic: string): string needs server, realtime.<tool>.<topic>\n"),
        "capability placeholders must stay tight without spaces around `<` / `>`:\n{formatted}"
    );
    // Verify the formatted file parses cleanly with zero refusals.
    assert!(
        primer_compile::read(&formatted).refusals.is_empty(),
        "formatted needs clause produced parse refusals:\n{formatted}"
    );
    let _ = helper;
}

#[test]
fn normalizes_match_in_fn_export_derive_and_state() {
    let src = "\
type Tier = enum<\"free\", \"pro\", \"team\">

fn default_tier(): Tier = \"free\"

fn price(tier: Tier): number = match tier { case \"free\" => 0, case \"pro\" => 9, case \"team\" => 29 }

fn unwrap_or_zero(v: option<number>): number =
  match v
    case some(n) => n
    case none => 0

event client opened()

component App
  state initial_price: number = match default_tier() { case \"free\" => 0, case \"pro\" => 9, case \"team\" => 29 }
  on opened
    noop
  action noop
    initial_price = price(\"pro\") + unwrap_or_zero(some(1))
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(
        formatted.contains("fn price(tier: Tier): number =\n  match tier\n    case \"free\" => 0\n"),
        "expected >2-arm fn match to expand:\n{formatted}"
    );
    assert!(
        formatted.contains(
            "fn unwrap_or_zero(v: option<number>): number = match v { case some(n) => n, case none => 0 }\n"
        ),
        "expected short 2-arm option fn match to collapse:\n{formatted}"
    );
    assert!(
        formatted.contains(
            "  state initial_price: number =\n    match default_tier()\n      case \"free\" => 0\n"
        ),
        "expected >2-arm state match to expand:\n{formatted}"
    );
}

#[test]
fn wraps_sibling_overlong_lists_and_single_item_long_lists() {
    let src = "\
event client opened()

component App
  state idx = 0
  state banner = [\"This is an intentionally long single-element list item that exceeds one hundred columns when inline\"]
  derive chosen = [\"first-sibling-entry-alpha\", \"first-sibling-entry-beta\", \"first-sibling-entry-gamma\"].at(idx) ?? [\"second-sibling-entry-alpha\", \"second-sibling-entry-beta\", \"second-sibling-entry-gamma\"].at(idx) ?? \"\"
  on opened
    noop
  action noop
    idx = 0
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(
        formatted.contains("  state banner = [\n    \"This is an intentionally long"),
        "expected single-item long list to wrap:\n{formatted}"
    );
    assert!(
        formatted.contains("].at(idx) ?? [\n    \"second-sibling-entry-alpha\","),
        "expected second sibling overlong list to wrap as well:\n{formatted}"
    );
    for line in formatted.lines() {
        assert!(
            line.chars().count() <= 105,
            "expected wrapped lines near 100-col limit, got {} chars: {line}",
            line.chars().count()
        );
    }
}

#[test]
fn avoids_destructive_rewrites_on_refused_source() {
    // Inline comment after code (refused with `comment.after_code`) must stay verbatim
    // rather than mangling `//` into `/ /`.
    let refused_comment = "component App\n  state x = 1 // set when closed  \r\n";
    let formatted = format_source(refused_comment);
    assert_eq!(formatted, "component App\n  state x = 1 // set when closed\n");
    assert_eq!(formatted, format_source(&formatted));

    // Foreign braces fixture must also remain idempotent without destructive edits.
    let refused_braces = "component App {\n  state x = 1\n}\n";
    let formatted_braces = format_source(refused_braces);
    assert_eq!(formatted_braces, format_source(&formatted_braces));
    assert_eq!(formatted_braces, refused_braces);
}

#[test]
fn round2_regression_spaced_fn_params_earlier_sibling_contextual_calls_indented_needs_child_match_and_terminal_cr()
{
    // 1. Spaced single-parameter declaration wraps cleanly in ONE pass.
    let spaced_fn = "\
shape CustomerNotificationSettings
  enabled: boolean

fn default_customer_preference (settings: option<CustomerNotificationSettings>): option<CustomerNotificationSettings> = settings

event client opened()

component App
  state s: option<CustomerNotificationSettings> = default_customer_preference(none)
  on opened
    noop
  action noop
    s = none
";
    let fmt_spaced = assert_idempotent_and_compile_equivalent(spaced_fn);
    assert!(
        fmt_spaced.contains("fn default_customer_preference(\n  settings: option<CustomerNotificationSettings>\n): option<CustomerNotificationSettings> = settings\n"),
        "expected spaced single-param fn to wrap in pass 1:\n{fmt_spaced}"
    );

    // 2. Earlier eligible group wraps when a later opening (`some(...)`) is already > 100 cols.
    let earlier_sibling = "\
shape CustomerNotificationSettings
  enabled: boolean

fn wrap_customer_preference(settings: CustomerNotificationSettings): option<CustomerNotificationSettings> = some(settings)

event client opened()

component App
  state s: option<CustomerNotificationSettings> = wrap_customer_preference(CustomerNotificationSettings(enabled=true))
  on opened
    noop
  action noop
    s = none
";
    let fmt_earlier = assert_idempotent_and_compile_equivalent(earlier_sibling);
    assert!(
        fmt_earlier.contains("fn wrap_customer_preference(\n  settings: CustomerNotificationSettings\n): option<CustomerNotificationSettings> = some(settings)\n"),
        "expected earlier fn param group to wrap so line 1 stays <= 100 cols:\n{fmt_earlier}"
    );

    // 3. Contextual identifiers `while`, `in`, and `return` stay tight when called.
    let contextual = "\
fn while(x: number): number = x + 1
fn in(x: number): number = x + 2
fn return(x: number): number = x + 3

event client opened()

component App
  state  count  =  0
  on opened
    bump
  action bump
    count = while(in(return(count)))
";
    let fmt_ctx = assert_idempotent_and_compile_equivalent(contextual);
    assert!(fmt_ctx.contains("  state count = 0\n"));
    assert!(fmt_ctx.contains("    count = while(in(return(count)))\n"));

    // 4. Indented `needs` block & embedded `<placeholder>` literals keep tight placeholders
    //    across hyphens, digits, underscores, and dots.
    let indented_needs = "\
use Beta, Alpha from \"models\"

source watch_embedded(topic: string): string needs server, realtime.tool_<tool>.<topic>, realtime.<topic>-updates, realtime.<topic>2, realtime.tool-<topic>

operation sync_items(): string
  needs
    server
    realtime.<tool>.<topic>
    realtime.<topic>-updates
    realtime.<topic>2
    realtime.tool-<topic>
  \"ok\"
";
    let fmt_needs = format_source(indented_needs);
    assert_eq!(fmt_needs, format_source(&fmt_needs));
    assert!(fmt_needs.starts_with("use Alpha, Beta from \"models\"\n"));
    assert!(fmt_needs.contains("needs server, realtime.tool_<tool>.<topic>, realtime.<topic>-updates, realtime.<topic>2, realtime.tool-<topic>\n"));
    assert!(fmt_needs.contains("    realtime.<tool>.<topic>\n"));
    assert!(fmt_needs.contains("    realtime.<topic>-updates\n"));
    assert!(fmt_needs.contains("    realtime.<topic>2\n"));
    assert!(fmt_needs.contains("    realtime.tool-<topic>\n"));
    assert!(
        primer_compile::read(&fmt_needs).refusals.is_empty(),
        "indented/embedded needs produced parse refusals:\n{fmt_needs}"
    );

    // 5. Braced match written beneath declaration header normalizes cleanly.
    let child_braced_match = "\
type Tier = enum<\"free\", \"pro\", \"team\">

fn price(tier: Tier): number =
  match tier { case \"free\" => 0, case \"pro\" => 9, case \"team\" => 29 }

event client opened()

component App
  state p = price(\"pro\")
  on opened
    noop
  action noop
    p = 0
";
    let fmt_child_match = assert_idempotent_and_compile_equivalent(child_braced_match);
    assert!(
        fmt_child_match.contains("fn price(tier: Tier): number =\n  match tier\n    case \"free\" => 0\n"),
        "expected braced match beneath header to expand:\n{fmt_child_match}"
    );

    // 6. Terminal CR without LF normalizes cleanly in one pass.
    let trailing_cr = "event client opened()\n// trailing comment\r";
    let fmt_cr = format_source(trailing_cr);
    assert_eq!(fmt_cr, "event client opened()\n// trailing comment\n");
    assert_eq!(fmt_cr, format_source(&fmt_cr));
}

#[test]
fn preserves_needs_clause_boundaries_and_needs_identifier_in_expressions() {
    // 1. `on opened needs ui within 3d` must not glue `within 3d` into `ui`.
    let on_within = "\
event server opened()

component App
  state seen = false
  on opened needs ui within 3d
    mark
  action mark needs ui
    seen = true
";
    let fmt_on = assert_idempotent_and_compile_equivalent(on_within);
    assert!(
        fmt_on.contains("  on opened needs ui within 3d\n"),
        "expected `within 3d` to remain separated from `needs ui`:\n{fmt_on}"
    );

    // 2. A state/variable named `needs` inside an expression must NOT activate
    //    capability-clause spacing (which would turn `+ count - 1` into `+count-1`).
    let expr_needs = "\
event client opened()

component App
  state needs = 10
  state count = 5
  derive total = needs + count - 1
  on opened
    bump
  action bump
    needs = total
";
    let fmt_expr = assert_idempotent_and_compile_equivalent(expr_needs);
    assert!(
        fmt_expr.contains("  derive total = needs + count - 1\n"),
        "expected `needs + count - 1` expression to keep normal operator spacing:\n{fmt_expr}"
    );

    // 3. `task show when needs < 3 needs ui` and `task show needs ui when needs < 3`
    //    must keep `< 3` spaced as a comparison while preserving `needs ui`.
    let task_needs = "\
event client opened()

component App
  state needs = 1
  task show when needs < 3 needs ui
    change(bump)
  on opened
    bump
  action bump needs ui
    needs = needs + 1
";
    let fmt_task = assert_idempotent_and_compile_equivalent(task_needs);
    assert!(
        fmt_task.contains("  task show when needs < 3 needs ui\n"),
        "expected `when needs < 3` comparison to stay spaced:\n{fmt_task}"
    );

    // 4. Commented multiline `source` continuation keeps `needs` placeholder spacing
    //    on its closing line.
    let commented_source = "\
use Beta, Alpha from \"models\"

source watch(
  // target topic
  topic: string
): string needs server, realtime.<topic>
";
    let fmt_commented = format_source(commented_source);
    assert_eq!(fmt_commented, format_source(&fmt_commented));
    assert!(fmt_commented.starts_with("use Alpha, Beta from \"models\"\n"));
    assert!(fmt_commented.contains("): string needs server, realtime.<topic>\n"));
    assert!(primer_compile::read(&fmt_commented).refusals.is_empty());

    // 5. Generic return type (`option<string>`) followed by `needs` placeholder clause
    //    must not mistake closing `>` for a comparison operator.
    let generic_ret_needs = "\
use Beta, Alpha from \"models\"

source  watch(topic: string): option<string>  needs server, realtime.<topic>
";
    let fmt_generic = format_source(generic_ret_needs);
    assert_eq!(fmt_generic, format_source(&fmt_generic));
    assert!(fmt_generic.starts_with("use Alpha, Beta from \"models\"\n"));
    assert!(fmt_generic.contains("source watch(topic: string): option<string> needs server, realtime.<topic>\n"));
    assert!(primer_compile::read(&fmt_generic).refusals.is_empty());

    // 6. Comparison `result < 3 and count > needs` must NOT mistake `result <` for
    //    a generic type or `>` for a generic close before `needs`.
    let cmp_needs = "\
event client opened()

component App
  state result = 1
  state count = 2
  state needs = 1
  task show when result < 3 and count > needs key=count+1
    change(bump)
  on opened
    bump
  action bump
    count = count + 1
";
    let fmt_cmp = assert_idempotent_and_compile_equivalent(cmp_needs);
    assert!(
        fmt_cmp.contains("  task show when result < 3 and count > needs key=count + 1\n"),
        "expected comparison `result < 3 and count > needs` to preserve expression spacing:\n{fmt_cmp}"
    );
}

#[test]
fn formats_anchored_overlays_focus_blur_and_new_test_steps_idempotently() {
    let src = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state show_tip = false
  state email = \"\"
  state active: option<string> = some(\"email\")

  action toggle
    show_tip = not show_tip

  action close
    show_tip = false

  action set_email(v: string)
    email = v

  action clear
    active = none

  view
    column
      input  id=\"email\"  label=\"Email\"  value=email  change=set_email  focus=(active == some(\"a\"))  blur=clear
      button  id=\"info\"  anchor=\"--info\"  press=toggle
        text \"Info\"
      if show_tip
        overlay  anchor=\"--info\"  placement=\"bottom-start\"  offset=8  flip=true  trap-focus=false  dismiss=close
          box
            text \"Tip\"
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(formatted.contains("overlay anchor=\"--info\" placement=\"bottom-start\" offset=8 flip=true trap-focus=false dismiss=close\n"));
    assert!(
        formatted.contains("focus=(active == some(\"a\")) blur=clear\n")
            || formatted.contains("focus=(\n        active == some(\"a\")\n      ) blur=clear\n"),
        "formatted:\n{formatted}"
    );

    let test_src = "\
test \"focus and escape\"
  event opened
  focus  \"email\"
  expect  focused  \"email\"
  blur  \"email\"
  expect  focused  none
  tap  \"info\"
  press  key  \"Escape\"
";
    let fmt_test = format_source(test_src);
    assert_eq!(fmt_test, format_source(&fmt_test));
    assert!(fmt_test.contains("  focus \"email\"\n"));
    assert!(fmt_test.contains("  expect focused \"email\"\n"));
    assert!(fmt_test.contains("  blur \"email\"\n"));
    assert!(fmt_test.contains("  expect focused none\n"));
    assert!(fmt_test.contains("  press key \"Escape\"\n"));
}

#[test]
fn formats_nested_in_and_key_test_selectors_canonically() {
    let test_src = "\
test \"scoped and keyed selectors\"
  event opened
  tap  \"buy\"   in  \"annual\"   key = \"pro\"
  expect  text  \"price\"  in  \"annual\"  key = \"pro\"  ==  \"$59\"
  type  \"email\"  in  \"form\"  key = 1 ,  true  key  \"Enter\"
  expect  missing  \"row\"  key = 500ms
";
    let formatted = format_source(test_src);
    assert_eq!(formatted, format_source(&formatted));
    assert!(formatted.contains("  tap \"buy\" in \"annual\" key=\"pro\"\n"), "{formatted}");
    assert!(
        formatted.contains("  expect text \"price\" in \"annual\" key=\"pro\" == \"$59\"\n"),
        "{formatted}"
    );
    assert!(
        formatted.contains("  type \"email\" in \"form\" key=1, true key \"Enter\"\n"),
        "{formatted}"
    );
    assert!(formatted.contains("  expect missing \"row\" key=500ms\n"), "{formatted}");
}

#[test]
fn packs_simple_shorthand_and_literal_groups_and_keeps_short_one_arg_calls_intact() {
    // 1. Finch-style 13-prop shorthand component call packs into 4 lines (<= 100 cols)
    //    while mixed complex calls remain 1-item-per-line.
    let src = "\
routes nav
  home \"/\"

event client opened()

component App
  state flock = 1
  state tone = 2
  state phase = 3
  state email = \"\"
  state filled = false
  state repeated = false
  state returning = false
  state count = 0
  state notice_msg = \"\"
  state items = [\"alpha\", \"beta\", \"gamma\"]
  derive long_notice = count == 0 ? \"The purchase did not go through. Please try again.\" : count == 1 ? \"Unable to restore purchases. Please try again.\" : notice_msg
  derive has_first = count > 0 ? true : match first(items) { case some(v) => v == \"alpha\", case none => false }
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  action toggle
    filled = not filled
  action sample
    repeated = not repeated
  action confirm
    returning = true
  action skip
    count = count + 1
  action advance
    count = count + 2
  action previous
    count = 0
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        AccountPage(flock, tone, phase, email, filled, repeated, returning, toggle, sample, confirm, skip, advance, previous) presentation=\"push\"

component AccountPage
  props
    flock: number
    tone: number
    phase: number
    email: string
    filled: boolean
    repeated: boolean
    returning: boolean
    toggle: action
    sample: action
    confirm: action
    skip: action
    advance: action
    previous: action
  view
    column
      text email
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    let expected_call = "\
        AccountPage(
          flock, tone, phase, email, filled, repeated, returning, toggle, sample, confirm, skip,
          advance, previous
        ) presentation=\"push\"
";
    assert!(
        formatted.contains(expected_call),
        "expected 13-prop shorthand call to pack into 4 lines:\n{formatted}"
    );
    // Short 1-arg call `first(items)` inside a long ternary must NOT be split across lines.
    assert!(
        formatted.contains("match first(items)"),
        "expected `first(items)` to stay intact:\n{formatted}"
    );
    assert!(
        !formatted.contains("first(\n"),
        "must not split short 1-arg call `first(items)`:\n{formatted}"
    );

    // 2. NBA-style `failed(restored)` inside a long ternary stays intact without splitting,
    //    while outer grouping parens enclosing a protected short call still wrap within 100 cols.
    let nba_like = "\
shape Purchase
  status: string

send buy(): Purchase needs client
send restore_cmd(): Purchase needs client

event client opened()

component App
  mutation order: Purchase
  mutation restored: Purchase
  state message = \"\"
  derive notice = failed(order) ? \"The purchase did not go through. Please try again.\" : failed(restored) ? \"Unable to restore purchases. Please try again.\" : message
  derive restore_notice = (failed(restored) ? \"Unable to restore your previous purchases. Please try again.\" : message)
  on opened
    go_buy
  action go_buy
    send order = buy()
    send restored = restore_cmd()
";
    let fmt_nba = assert_idempotent_and_compile_equivalent(nba_like);
    assert!(
        fmt_nba.contains("failed(restored)"),
        "expected `failed(restored)` to remain intact:\n{fmt_nba}"
    );
    assert!(
        !fmt_nba.contains("failed(\n"),
        "must not split `failed(restored)` across lines:\n{fmt_nba}"
    );
    assert!(
        fmt_nba.contains(
            "  derive restore_notice = (\n    failed(restored) ? \"Unable to restore your previous purchases. Please try again.\" : message\n  )\n"
        ),
        "expected outer grouping parens around protected short call to still wrap:\n{fmt_nba}"
    );

    // 3. Short flat `name=ident` / `name=literal` calls pack, while calls containing
    //    a nested call or >28-char argument stay 1-item-per-line.
    let mixed = "\
routes nav
  home \"/\"

event client opened()

component App
  state a = 1
  state b = 2
  state c = 3
  state d = 4
  state e_val = 5
  state f = 6
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(a, b, c, d, e_val, f)

component Home
  props
    a: number
    b: number
    c: number
    d: number
    e_val: number
    f: number
  view
    column
      Grid(a=a, b=b, c=c, d=d, e=e_val, f=f, label=\"Short\", flag=true, count=-1, delay=500ms, extra=\"ok\")
      Grid(a=a, b=(b + 1), c=c, d=d, e=e_val, f=f, label=\"Short\", flag=true, count=-1, delay=500ms, extra=\"ok\")

component Grid
  props
    a: number
    b: number
    c: number
    d: number
    e: number
    f: number
    label: string
    flag: boolean
    count: number
    delay: duration
    extra: string
  view
    text label
";
    let fmt_mixed = assert_idempotent_and_compile_equivalent(mixed);
    assert!(
        fmt_mixed.contains("        a=a, b=b, c=c, d=d, e=e_val, f=f,"),
        "expected flat simple `name=ident|literal` call to bin-pack:\n{fmt_mixed}"
    );
    assert!(
        fmt_mixed.contains("        a=a,\n        b=(b + 1),\n"),
        "expected call with parenthesized expression arg to stay 1-per-line:\n{fmt_mixed}"
    );
}

#[test]
fn wave_a1_formats_open_match_or_patterns_shape_spread_and_collections_idempotently() {
    let src = "\
shape Profile
  id: string
  name: string
  bio: string
  role: string

shape Overview
  mrr: number
  churn: number
  retention: number

shape RevenueHealthSummary
  mrr: number
  churn: number
  retention: number
  status: string
  banner: string

event client opened()

component App
  state profile = Profile(id=\"1\", name=\"Ada\", bio=\"hello\", role=\"admin\")
  state ov = Overview(mrr=100, churn=1, retention=99)
  state nums = [1, 2, 3, 2]
  state code = \"a\"
  state n = -1
  derive m1 = match code { case \"a\", \"b\" => 1, case _ => 2 }
  derive m2 = match n { case -1, -2 => \"neg\", case _ => \"ok\" }
  derive updated = Profile(.. profile, name = \"Levi\")
  derive summary = RevenueHealthSummary(.. ov, status=\"healthy\", banner=\"All revenue health metrics are looking great this quarter\")
  derive has_two = contains(nums, 2)
  derive kept = remove(nums, 2)
  derive any_big = any(nums, x => x > 2)
  derive all_pos = all(nums, x => x > 0)
  derive cnt = count(nums, x => x == 2)
  derive first_big = find(nums, x => x > 2)
  on opened
    noop
  action noop
    profile = Profile(..profile, name=\"Next\")
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(
        formatted.contains("  derive m1 = match code { case \"a\", \"b\" => 1, case _ => 2 }\n"),
        "expected braced open-value match with OR pattern to remain intact without premature comma split:\n{formatted}"
    );
    assert!(
        formatted.contains("  derive m2 = match n { case -1, -2 => \"neg\", case _ => \"ok\" }\n"),
        "expected braced negative-number OR match to remain intact:\n{formatted}"
    );
    assert!(
        formatted.contains("  derive updated = Profile(..profile, name=\"Levi\")\n"),
        "expected tight `..profile` with no space after `..`:\n{formatted}"
    );
    assert!(
        formatted.contains("..ov,"),
        "expected tight `..ov` inside wrapped cross-shape projection:\n{formatted}"
    );
}

#[test]
fn wave_b1_formats_enums_is_if_case_patterns_and_story_is_idempotently() {
    let src = "\
enum Panel
  closed
  searching( query : string )
  creating( draft : string , hint : option<string> )

routes nav
  home \"/\"

event client opened()

component App
  state panel : Panel = Panel.creating( \"Notes\" , none )
  state items : string[] = [\"a\"]
  state tags : string[] = [\"a\"]
  derive is_open = not (panel is closed)
  derive is_qual = panel is Panel.creating
  derive query_text = match panel { case searching(q), creating(q, _) => q, case closed => \"\" }
  derive block_text =
    match panel
      case closed => \"idle\"
      case searching(q) => q
      case creating(draft, _) => draft
  on opened
    start
  action start
    nav = push(nav, path(\"home\"))
  action update
    items = append(items, \"b\")
    tags = toggle(tags, \"a\")
    if case creating(draft, _) = panel
      panel = searching(draft)
    else if case searching(q) = panel
      panel = Panel.creating(q, some(\"next\"))
    else
      panel = closed
  view
    for e in stack(nav) key=e.id
      Screen(panel=panel, on_update=update)

component Screen
  props
    panel: Panel
    on_update: action
  view
    column
      if case creating(draft, _) = panel
        text draft
      else if case searching(q) = panel
        text q
      else
        text \"closed\"
      keep if case closed = panel
        text \"retained closed\"
      keep if case creating(_, _) = panel
        text \"retained creating\"
      match panel
        case closed => text \"Closed\"
        case searching(q), creating(q, _) => text q
      button press=on_update
        text \"Update\"
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(
        formatted.contains("enum Panel\n  closed\n  searching(query: string)\n  creating(draft: string, hint: option<string>)\n"),
        "expected normalized enum declaration:\n{formatted}"
    );
    assert!(
        formatted.contains("  state panel: Panel = Panel.creating(\"Notes\", none)\n"),
        "expected normalized qualified constructor call:\n{formatted}"
    );
    assert!(
        formatted.contains("  derive is_open = not (panel is closed)\n"),
        "expected normalized `is` expression:\n{formatted}"
    );
    assert!(
        formatted.contains("  derive is_qual = panel is Panel.creating\n"),
        "expected normalized qualified `is` expression:\n{formatted}"
    );
    assert!(
        formatted.contains("  derive query_text = match panel { case searching(q), creating(q, _) => q, case closed => \"\" }\n"),
        "expected normalized shared-arm braced match:\n{formatted}"
    );
    assert!(
        formatted.contains("    if case creating(draft, _) = panel\n"),
        "expected normalized action `if case`:\n{formatted}"
    );
    assert!(
        formatted.contains("    else if case searching(q) = panel\n"),
        "expected normalized action `else if case`:\n{formatted}"
    );
    assert!(
        formatted.contains("      keep if case closed = panel\n"),
        "expected normalized view `keep if case`:\n{formatted}"
    );
    assert!(
        formatted.contains("      keep if case creating(_, _) = panel\n"),
        "expected normalized view wildcard `keep if case`:\n{formatted}"
    );

    // Format a story file containing `expect state panel is creating` and verify idempotence.
    let story_src = "\
test \"tagged enum assertions\"
  event opened
  expect state panel   is   creating
  expect state panel == creating(\"Notes\", none)
  expect state panel == Panel.creating(\"Notes\", none)
";
    let story_once = format_source(story_src);
    let story_twice = format_source(&story_once);
    assert_eq!(story_once, story_twice, "story formatting must be idempotent");
    assert!(
        story_once.contains("  expect state panel is creating\n"),
        "expected normalized story `is` assertion:\n{story_once}"
    );
}

#[test]
fn formats_resource_retry_backoff_canonically_and_idempotently() {
    let src = "\
shape Catalog
  count: number

source fetch(r: string): Catalog  needs server

event client opened()

component App
  state ok = true
  state r = \"us\"
  resource cat = fetch(r)  when  ok  retry = backoff( 3 , max = 5s , base = 500ms )  transient
  resource backup = fetch(r)  retry=backoff(2,base=250ms,max=2s)
  resource long_catalog = fetch(r)  when  ok  retry = backoff( 4 , max = 10s , base = 500ms )  transient
  on opened
    noop
  action noop
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(
        formatted.contains(
            "  resource cat = fetch(r) when ok retry=backoff(3, base=500ms, max=5s) transient\n"
        ),
        "expected canonical single-line resource retry clause:\n{formatted}"
    );
    assert!(
        formatted.contains("  resource backup = fetch(r) retry=backoff(2, base=250ms, max=2s)\n"),
        "expected canonical spacing inside backoff(...):\n{formatted}"
    );
    assert!(
        formatted.contains("base=500ms, max=10s"),
        "expected canonical base/max order even when line wraps:\n{formatted}"
    );
}

#[test]
fn formats_named_slots_and_fallbacks_idempotently() {
    let src = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Card
  slot leading
  slot badge
  view
    column
      children leading
        text \"Fallback\"
      children badge

component Home
  view
    Card
      slot leading
        text \"Lead\"
      slot badge
        text \"Pro\"
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(formatted.contains("  slot leading\n  slot badge\n"));
    assert!(formatted.contains("      children leading\n        text \"Fallback\"\n"));
    assert!(formatted.contains("      slot leading\n        text \"Lead\"\n"));
}

#[test]
fn formats_has_slot_calls_idempotently() {
    let src = "routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Card
  slot
  slot badge
  view
    column
      if has_slot(badge)
        children badge
      else
        text \"None\"
      if has_slot()
        children

component Home
  view
    Card
      slot badge
        text \"Pro\"
      text \"Body\"
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(formatted.contains("if has_slot(badge)"));
    assert!(formatted.contains("if has_slot()"));
}

#[test]
fn formats_instance_overrides_idempotently() {
    let src = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Card
  props
    title: string
  view
    column padding=12
      text title id=\"title\"
      box id=\"badge\"
        text \"Standard\" id=\"badge_text\"

component Home
  view
    Card(title=\"Annual\") background-color=#16A34A border-radius=12
      override \"badge\"
        visibility=\"hidden\"
      override \"badge_text\"
        text \"Best value\"
        color=#FFFFFF
";
    let formatted = assert_idempotent_and_compile_equivalent(src);
    assert!(formatted.contains("override \"badge\""));
    assert!(formatted.contains("override \"badge_text\""));
    assert!(formatted.contains("text \"Best value\""));
}

