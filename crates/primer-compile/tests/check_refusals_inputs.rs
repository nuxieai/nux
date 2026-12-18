//! Refusal checks for the `inputs` family.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod support;

#[allow(unused_imports)]
use primer_compile::checked::{FaceDecl, ImageFit, Picture, ViewNode};
#[allow(unused_imports)]
use primer_compile::refusals::{self, Refusal};
#[allow(unused_imports)]
use primer_compile::syntax::{Pos, Span};
#[allow(unused_imports)]
use primer_compile::{Asset, AssetKind, Drawing, Header, check, check_in, emit};
#[allow(unused_imports)]
use support::refusals::*;
/// A field with every attribute it takes checks clean, and so does one
/// beside a button, under a `stack` written last, and read by a test.
#[test]
fn a_field_checks_clean() {
    clean(&[("main.pr", &with_field("column\n  input id=\"name\" value=name change=rename submit=send label=\"Username\" placeholder=\"ada\" maxlength=20 disabled=sent\n  text name"))]);
    clean(&[("main.pr", &with_field(&format!("row\n  {NAME}\n  button press=send label=\"Send\""))) ]);
    clean(&[("main.pr", &with_field(&format!("stack\n  box id=\"badge\"\n  {NAME}"))) ]);
    let tested = Tested::new(
        with_field(&format!("column\n  input id=\"name\" value=name change=rename submit=send label=\"Username\" maxlength=12\n  text name id=\"shown\"")),
        "test \"the name is typed and sent\"\n  event started\n  type \"name\" \"adalovelace\"\n  expect text \"name\" == \"adalovelace\"\n  expect text \"shown\" == \"adalovelace\"\n  type \"name\" key \"Enter\"\n",
    );
    clean(&tested.files());
}

/// What a field must be given: its `value`, of type `string`; its
/// `change`; its `label`. Each missing one is refused at the tag.
#[test]
fn a_field_with_no_value_change_or_label() {
    refused_field("column\n  input id=\"name\" change=rename label=\"Username\"", "input.value", "input", 0);
    refused_field("column\n  input id=\"name\" value=sent change=rename label=\"Username\"", "input.value", "sent", 0);
    refused_field("column\n  input id=\"name\" value=name label=\"Username\"", "input.change", "input", 0);
    refused_field("column\n  input id=\"name\" value=name change=rename placeholder=\"Username\"", "input.unnamed", "input", 0);
    // A label of no words, or only spaces, names nothing, as on a
    // `button`.
    for blank in ["", "  "] {
        refused_field(&format!("column\n  input id=\"name\" value=name change=rename label=\"{blank}\""), "input.unnamed", "input", 0);
    }
}

/// A field draws only its text: words after its tag, and an element
/// beneath it, are refused where they are written.
#[test]
fn a_field_holds_nothing() {
    refused_field(&format!("column\n  input \"Username\" id=\"name\" value=name change=rename label=\"Username\""), "input.holds", "\"Username\"", 0);
    refused_field(&format!("column\n  {NAME}\n    text \"Username\""), "input.holds", "text", 0);
}

/// A field in a pressed element, and one an element is drawn over, are
/// refused.
#[test]
fn a_field_is_its_own_island() {
    refused_field(&format!("button press=send label=\"Send\"\n  {NAME}"), "input.in_button", "input", 0);
    refused_field(&format!("stack\n  {NAME}\n  box id=\"badge\""), "island.covered", "box", 0);
}

/// A component of its own whose view is one field.
const NAME_FIELD: &str = "
component NameField
  state name = \"\"
  action rename(text: string)
    name = text
  view
    input id=\"name\" value=name change=rename label=\"Username\"
";

/// A component whose view holds [`NAME_FIELD`] through a use of its own.
const OUTER: &str = "
component Outer
  view
    column
      NameField
";

/// [`with_field`] with `view`, and [`NAME_FIELD`] and [`OUTER`] after it.
fn through_use(view: &str) -> String {
    format!("{}{NAME_FIELD}{OUTER}", with_field(view))
}

/// `source` is refused with `input.in_button`, only, once at each use
/// in `uses` (the `nth` `name` of each), saying `name` holds an `input`
/// used inside a pressed `tag`, with a note at the one `input`.
fn refused_at_uses(source: &str, name: &str, uses: &[(usize, &str)]) {
    let refusals = refusals_of(&[("main.pr", source)]);
    let (line, column) = place(source, "input", 0);
    let input = Span::new(Pos::new(line, column), Pos::new(line, column + 5));
    let mut found: Vec<(u32, u32, String)> = Vec::new();
    for refusal in &refusals {
        assert_eq!(refusal.id, "input.in_button", "{refusals:#?}");
        let [also] = refusal.also.as_slice() else { panic!("one other place: {refusal:#?}") };
        assert_eq!((also.file.as_str(), also.at, also.note.as_str()), ("main", input, "the `input` is here"), "{refusal:#?}");
        found.push((refusal.at.start.line, refusal.at.start.column, refusal.message.clone()));
    }
    let wanted: Vec<(u32, u32, String)> = uses
        .iter()
        .map(|(nth, tag)| {
            let (line, column) = place(source, name, *nth);
            (line, column, format!("`{name}` holds an `input`, and it is used inside a `{tag}` that is pressed"))
        })
        .collect();
    assert_eq!(found, wanted, "{refusals:#?}");
}

/// A field a used component holds is the same island. In a pressed
/// element it is refused at the outermost use inside the element, with a
/// note at the field: through a use, through two, and through a `for`'s
/// rows; each press that holds a use is refused at its own. An element
/// written after a use that holds one in a `stack` is drawn over it.
#[test]
fn a_field_through_a_use_is_its_own_island() {
    refused_at_uses(&through_use("button press=send label=\"Send\"\n  NameField"), "NameField", &[(0, "button")]);
    let twice = "column\n  button press=send label=\"Send\"\n    NameField\n  box press=send label=\"Also\"\n    NameField";
    refused_at_uses(&through_use(twice), "NameField", &[(0, "button"), (1, "box")]);
    refused_at_uses(&through_use("button press=send label=\"Send\"\n  Outer"), "Outer", &[(0, "button")]);
    let rows = "  derive all = [1, 2]\n  view\n    column\n      button press=send label=\"Send\"\n        for n in all key=n\n          NameField\n";
    // `Home`'s view, the last line of `FIELD_HOME`, with the rows.
    let source = format!("{}{rows}{NAME_FIELD}", FIELD_HOME.strip_suffix("  view\n").expect("Home's view last"));
    refused_at_uses(&source, "NameField", &[(0, "button")]);
    refused(&through_use("stack\n  NameField\n  box id=\"badge\""), "island.covered", "box");
}

/// A `scroll` with round corners may hold an `input`, itself or through a
/// use, with its `border-radius` written out, worked out or given by its
/// style: the field is cut to the round corners as it runs.
#[test]
fn a_round_scroll_may_hold_a_field() {
    clean(&[("main.pr", &with_field(&format!("scroll border-radius=12 height=200\n  {NAME}")))]);
    clean(&[("main.pr", &with_field(&format!("scroll border-radius=12\n  {NAME}")))]);
    clean(&[("main.pr", &through_use("scroll border-radius=12\n  NameField"))]);
    clean(&[("main.pr", &with_field(&format!("scroll border-radius=(sent ? 12 : 0)\n  {NAME}")))]);
    let styled = format!("{}\nstyle Card\n  border-radius=12\n", with_field(&format!("scroll class=Card\n  {NAME}")));
    clean(&[("main.pr", &styled)]);
    clean(&[("main.pr", &with_field(&format!("scroll border-radius=0\n  {NAME}")))]);
    clean(&[("main.pr", &with_field(&format!("box border-radius=12 padding=12\n  scroll\n    {NAME}")))]);
}

/// `maxlength` is a whole number from 1 to 16383, written out.
#[test]
fn a_maxlength_past_what_a_field_takes() {
    for written in ["99999", "0", "2.5"] {
        refused_field(&format!("column\n  {NAME} maxlength={written}"), "maxlength.value", written, 0);
    }
}

/// An `input`'s `type` is one of seven words, written out in quotes: any
/// other word is none of them, one of them written bare is quoted by the
/// edit, one worked out is refused, and each of the seven checks clean.
#[test]
fn an_input_type_that_is_not_one_of_the_seven() {
    for written in ["date", "color", "emailAddress"] {
        refused_field(&format!("column\n  {NAME} type={written}"), "enum.not_member", written, 0);
        refused_field(&format!("column\n  {NAME} type=\"{written}\""), "enum.not_member", &format!("\"{written}\""), 0);
    }
    refused_field(&format!("column\n  {NAME} type=(sent ? \"email\" : \"text\")"), "input.type", "sent ?", 0);
    for kind in ["text", "email", "password", "search", "tel", "url", "number"] {
        refused_field(&format!("column\n  {NAME} type={kind}"), "value.unquoted", kind, 0);
        clean(&[("main.pr", &with_field(&format!("column\n  {NAME} type=\"{kind}\"")))]);
    }
}

/// Each event goes on the element that raises it, and its action takes
/// the event's value last.
#[test]
fn an_event_on_the_wrong_element_or_action() {
    refused_field("column\n  input id=\"name\" value=name change=send label=\"Username\"", "event.action", "send", 0);
    refused_field("column\n  button press=send change=rename label=\"Go\"", "view.event", "change", 0);
    refused_field("column\n  text \"Go\" submit=send", "view.event", "submit", 0);
    refused_field(&format!("column\n  {NAME} press=send"), "view.event", "press", 0);
}

/// Each refusal of a `type` step, and of a `tap` into a field, at the
/// step.
#[test]
fn a_type_step_that_types_into_nothing() {
    refused_test(&typed(NAME, "type \"shown\" \"ada\""), "test.type_target", "\"shown\"");
    refused_test(&typed(NAME, "tap \"name\""), "test.tap_input", "\"name\"");
    let short = "input id=\"name\" value=name change=rename label=\"Username\" maxlength=8";
    refused_test(&typed(short, "type \"name\" \"adalovelace\""), "test.typed_length", "\"adalovelace\"");
    // Seven code units, two of them written as two bytes, fit in eight.
    clean(&typed(short, "type \"name\" \"adélaïd\"").files());
    // An emoji takes two UTF-16 code units: five are ten, four are eight.
    refused_test(&typed(short, "type \"name\" \"😀😀😀😀😀\""), "test.typed_length", "\"😀😀😀😀😀\"");
    clean(&typed(short, "type \"name\" \"😀😀😀😀\"").files());
    // A field of one line keeps each run of line breaks as one space, so
    // `a`, two breaks and `b` are three characters.
    let three = "input id=\"name\" value=name change=rename label=\"Username\" maxlength=3";
    clean(&typed(three, "type \"name\" \"a\\n\\nb\"").files());
    let submitted = "input id=\"name\" value=name change=rename submit=send label=\"Username\"";
    refused_test(&typed(submitted, "type \"name\" key \"Tab\""), "test.key", "\"Tab\"");
    refused_test(&typed(NAME, "type \"name\" key \"Enter\""), "test.no_submit", "\"name\"");
    clean(&typed(submitted, "type \"name\" key \"Enter\"").files());
}

/// A field's `format=` takes `"email"`, `"url"` or `"tel"`: one written
/// bare is quoted by the edit, and `phone` is offered `"tel"`.
#[test]
fn a_format_takes_its_word_in_quotes() {
    let shape = |format: &str| format!("shape Intake\n  email: string  format={format}\n\ncomponent App\n  state intake: Intake = Intake(email=\"\")\n  derive ready = valid(intake)\n");
    for (format, id, edit) in [
        ("email", "value.unquoted", Some("\"email\"")),
        ("phone", "enum.not_member", Some("\"tel\"")),
        ("\"phone\"", "enum.not_member", Some("\"tel\"")),
        ("\"fax\"", "enum.not_member", None),
    ] {
        let found = refusals_of(&[("main.pr", &shape(format))]);
        let edits: Vec<(&str, Option<&str>)> = found.iter().map(|refusal| (refusal.id, refusal.write.as_ref().map(|edit| edit.text.as_str()))).collect();
        assert_eq!(edits, [(id, edit)], "{format}\n{found:#?}");
    }
    for format in ["\"email\"", "\"url\"", "\"tel\""] {
        clean(&[("main.pr", &shape(format))]);
    }
}

/// [`NAME`] with words to show while its value is empty, which a
/// `::placeholder` colors.
const HINTED: &str = "input id=\"name\" value=name change=rename label=\"Username\" placeholder=\"ada\"";

/// A `::placeholder` block under an `input` with a `placeholder=` takes
/// one `color`, written out or worked out, and checks clean. Any other
/// property, a second `color`, a second block, a block under any other
/// element, a component's use included, one on an `input` with no
/// `placeholder=`, any other `::` part and a flat `placeholder-color=` are
/// each refused once where written.
#[test]
fn an_inputs_placeholder_block_takes_one_color() {
    clean(&[("main.pr", &with_field(&format!("{HINTED}\n  ::placeholder\n    color=#8e8e93")))]);
    clean(&[("main.pr", &with_field(&format!("{HINTED}\n  ::placeholder\n    color=(sent ? \"#8e8e93\" : \"#aeaeb2\")")))]);
    refused_field(&format!("{HINTED}\n  ::placeholder\n    font-size=14"), "placeholder.property", "font-size", 0);
    refused_field(&format!("{HINTED}\n  ::placeholder\n    color=#8e8e93\n    opacity=0.5"), "placeholder.property", "opacity", 0);
    refused_field(&format!("{HINTED}\n  ::placeholder\n    color=#8e8e93\n    color=#000000"), "attribute.twice", "color", 1);
    refused_field(&format!("{HINTED}\n  ::placeholder\n    color=#8e8e93\n  ::placeholder\n    color=#000000"), "syntax.twice", "::placeholder", 1);
    refused_field("column\n  text \"Hi\"\n    ::placeholder\n      color=#8e8e93", "placeholder.element", "::placeholder", 0);
    refused_field(&format!("{NAME}\n  ::placeholder\n    color=#8e8e93"), "placeholder.unused", "::placeholder", 0);
    for part in ["::before", "::after", "::selection", "::marker"] {
        refused_field(&format!("{HINTED}\n  {part}\n    color=#8e8e93"), "view.part", part, 0);
    }
    refused_field(&format!("{HINTED} placeholder-color=#8e8e93"), "view.unknown_attribute", "placeholder-color", 0);
    let used = through_use("NameField\n  ::placeholder\n    color=#8e8e93");
    refused(&used, "placeholder.element", "::placeholder");
    assert_eq!(refusals_of(&[("main.pr", &used)])[0].message, "`NameField` is a component; write the `::placeholder` under the `input` inside it.");
    refused(&through_use("NameField\n  ::before\n    color=#8e8e93"), "view.part", "::before");
}

/// A style's `::placeholder` colors the placeholder of each `input` with a
/// `placeholder=` that takes it, itself or through a style that starts
/// from it, and does nothing on any other element, as `:checked` does
/// nothing on one with no `checked`. A style that elements take, none of
/// them an `input` with a `placeholder=`, is refused at its
/// `::placeholder`; one no element takes is not. Any other property in
/// the block, any other `::` part and a flat `placeholder-color` are
/// refused where written.
#[test]
fn a_styles_placeholder_colors_the_inputs_that_take_it() {
    let field = "style Field\n  ::placeholder\n    color=#8e8e93\n";
    let other = "input id=\"other\" value=name change=rename label=\"Other\" placeholder=\"bea\" class=Field";
    clean(&[("main.pr", &styled(field, &format!("{HINTED} class=Field")))]);
    clean(&[("main.pr", &styled(field, &format!("column\n  {NAME} class=Field\n  box class=Field\n  {other}")))]);
    clean(&[("main.pr", &styled(field, NAME))]);
    let based = "style Base\n  ::placeholder\n    color=#8e8e93\nstyle Field from Base\n  padding=2\n";
    clean(&[("main.pr", &styled(based, &format!("{HINTED} class=Field")))]);
    refused(&styled(based, &format!("{NAME} class=Field")), "placeholder.unused", "::placeholder");
    refused(&styled(field, &format!("{NAME} class=Field")), "placeholder.unused", "::placeholder");
    refused(&styled(field, "box class=Field"), "placeholder.unused", "::placeholder");
    refused(&styled("style Field\n  ::placeholder\n    font-size=14\n", &format!("{HINTED} class=Field")), "placeholder.property", "font-size");
    refused(&styled("style Field\n  ::before\n    color=#8e8e93\n", &format!("{HINTED} class=Field")), "style.part", "::before");
    refused(&styled("style Field\n  placeholder-color=#8e8e93\n", &format!("{HINTED} class=Field")), "style.unknown_property", "placeholder-color");
}

/// Where an `input`'s `class=` chooses between a style with a
/// `::placeholder` and one with none, the side with none shows its text
/// color at a third: the input's own `color`, else the style's, else the
/// color above it in the view, however far up. A text color written out,
/// in one value or one for each scheme, checks clean; one worked out as
/// the view runs is refused at the `class=`, and so is a `:disabled`
/// color on that side under a `disabled=` worked out. An `input` with no
/// `placeholder=` has no placeholder to fade, so its text color is free.
#[test]
fn a_chosen_placeholder_fades_a_text_color_written_out() {
    let styles = "style Field\n  ::placeholder\n    color=#8e8e93\nstyle Bare\n  padding=2\nstyle Dim\n  color=#333333\n  :disabled\n    color=#999999\n";
    let input = |more: &str| format!("{HINTED}{more} class=(sent ? Field : Bare)");
    let class = "class=(sent ? Field : Bare)";
    clean(&[("main.pr", &styled(styles, &format!("column color=#1d1d1f\n  {}", input(""))))]);
    clean(&[("main.pr", &styled(styles, &input(" color=#123456")))]);
    clean(&[("main.pr", &styled(styles, &format!("column color=\"light-dark(#101010, #f0f0f0)\"\n  {}", input(""))))]);
    clean(&[("main.pr", &styled(styles, &format!("{HINTED} disabled=true class=(sent ? Field : Dim)")))]);
    refused(&styled(styles, &input(" color=(sent ? \"#111111\" : \"#222222\")")), "placeholder.chosen", class);
    refused(&styled(styles, &format!("column color=(sent ? \"#111111\" : \"#222222\")\n  column\n    {}", input(""))), "placeholder.chosen", class);
    refused(&styled(styles, &format!("{HINTED} disabled=sent class=(sent ? Field : Dim)")), "placeholder.chosen", "class=(sent ? Field : Dim)");
    let bare = "input id=\"plain\" value=name change=rename label=\"Plain\" color=(sent ? \"#111111\" : \"#222222\") class=(sent ? Field : Bare)";
    clean(&[("main.pr", &styled(styles, &format!("column\n  {HINTED} class=Field\n  {bare}")))]);
}

/// `problem` reads one field's own rules, and never a shape that field
/// holds: an `Intake` whose `contact` holds a `Contact` with rules of its
/// own, checked only by `problem(intake.contact)`, leaves the `Contact`'s
/// rules unread, refused at its first rule. `valid(intake)` reads every
/// shape `Intake` holds, and the same program checks clean.
#[test]
fn problem_reads_only_its_field_s_own_rules() {
    let program = |check: &str| {
        format!(
            "shape Contact\n  email: string  required\n\nshape Intake\n  contact: option<Contact>  required\n\ncomponent App\n  state intake: Intake = Intake(contact=none)\n  derive {check}\n"
        )
    };
    let problem = program("missing = problem(intake.contact)");
    refused_at(&[("main.pr", problem.as_str())], "shape.rules_unread", "main", "required", 0);
    let valid = program("ready = valid(intake)");
    clean(&[("main.pr", valid.as_str())]);
}

/// `appearance="platform"` and `appearance="custom"` across `input`, `button`,
/// `toggle`, `slider`, and `select`, including restating defaults with no
/// warning, `input appearance="custom"` across all `type=` kinds (including
/// `"password"`), `island.covered` scoping, `input.in_button` nesting, and
/// `control.*` refusals.
#[test]
fn appearance_and_controls_acceptance_and_refusals() {
    let controls_program = |body: &str| {
        format!(
            "\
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

component Home
  state name = \"\"
  state secret = \"\"
  state alerts = false
  state volume = 50
  state plan = \"pro\"
  state disabled = false
  state items = [\"a\", \"b\"]
  action set_name(t: string)
    name = t
  action set_secret(t: string)
    secret = t
  action set_alerts(v: boolean)
    alerts = v
  action set_volume(v: number)
    volume = v
  action set_plan(v: string)
    plan = v
  action go
    alerts = not alerts
  view
    column
{body}
"
        )
    };

    // 1. All 5 controls compile cleanly with defaults, restated defaults, and opted-in appearance.
    let all_clean = controls_program(
        "      input id=\"n1\" value=name change=set_name label=\"Name\"
      input id=\"n2\" value=name change=set_name label=\"Name\" appearance=\"platform\"
      input id=\"n3\" value=name change=set_name label=\"Name\" appearance=\"custom\"
      input id=\"pw\" value=secret change=set_secret label=\"Password\" type=\"password\" appearance=\"custom\"
      input id=\"em\" value=name change=set_name label=\"Email\" type=\"email\" appearance=\"custom\"
      button id=\"b1\" press=go
        text \"Go\"
      button id=\"b2\" press=go appearance=\"custom\"
        text \"Go\"
      button id=\"b3\" press=go appearance=\"platform\"
        text \"Go\"
      toggle id=\"t1\" checked=alerts change=set_alerts label=\"Alerts\"
      toggle id=\"t2\" checked=alerts change=set_alerts label=\"Alerts\" appearance=\"custom\"
      toggle id=\"t3\" checked=alerts change=set_alerts label=\"Alerts\" appearance=\"platform\"
      slider id=\"s1\" value=volume min=0 max=100 step=5 change=set_volume label=\"Volume\"
      slider id=\"s2\" value=volume change=set_volume label=\"Volume\" appearance=\"custom\"
      slider id=\"s3\" value=volume change=set_volume label=\"Volume\" appearance=\"platform\"
      select id=\"p1\" value=plan change=set_plan placeholder=\"Pick\" label=\"Plan\"
        option \"Free\" value=\"free\"
        option value=\"pro\" label=\"Pro\"
        if alerts
          option \"Enterprise\" value=\"enterprise\" disabled=disabled
        for item in items key=item
          option item value=item
      select id=\"p2\" value=plan change=set_plan label=\"Plan\" appearance=\"custom\"
        option \"Free\" value=\"free\"
      select id=\"p3\" value=plan change=set_plan label=\"Plan\" appearance=\"platform\"
        option \"Free\" value=\"free\"
",
    );
    clean(&[("main.pr", &all_clean)]);
    let checked = primer_compile::check(&[("main.pr", all_clean.as_str())], "main").expect("controls check");
    // No warnings for restating defaults or `input appearance="custom" type="password"`.
    let (emitted, warnings) = primer_compile::emit_with_warnings(
        &checked,
        &[("main.pr", all_clean.as_str())],
        &primer_compile::Header { app: "app", experience: "controls", version: 1 },
    );
    emitted.expect("controls emit");
    assert!(warnings.warnings.is_empty(), "expected no warnings, got: {:#?}", warnings.warnings);

    // 2. `control.appearance` refusals: unquoted (with auto-fix), "none", "auto", unknown, dynamic.
    let unquoted = controls_program("      toggle id=\"t\" checked=alerts change=set_alerts label=\"Alerts\" appearance=platform");
    let found = refusals_of(&[("main.pr", &unquoted)]);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].id, "control.appearance");
    assert_eq!(found[0].write.as_ref().map(|e| e.text.as_str()), Some("\"platform\""));

    refused(&controls_program("      button id=\"b\" press=go appearance=\"none\"\n        text \"Go\""), "control.appearance", "\"none\"");
    refused(&controls_program("      button id=\"b\" press=go appearance=\"auto\"\n        text \"Go\""), "control.appearance", "\"auto\"");
    refused(&controls_program("      button id=\"b\" press=go appearance=\"native\"\n        text \"Go\""), "control.appearance", "\"native\"");
    refused(&controls_program("      button id=\"b\" press=go appearance=(alerts ? \"platform\" : \"custom\")\n        text \"Go\""), "control.appearance", "alerts ? \"platform\" : \"custom\"");

    // 3. `appearance` on non-control tag -> `view.unknown_attribute`; in `style` block -> `style.unknown_property`.
    refused(&controls_program("      box appearance=\"platform\""), "view.unknown_attribute", "appearance");
    let in_style = format!(
        "style Bad\n  appearance=\"platform\"\n\n{}",
        controls_program("      box class=Bad"),
    );
    refused(&in_style, "style.unknown_property", "appearance");

    // 4. `island.covered`: applies to ALL platform controls, NOT to `appearance="custom"`, and fix never steers to `appearance="custom"`.
    for platform_line in [
        "input id=\"i\" value=name change=set_name label=\"Name\"",
        "button id=\"b\" press=go appearance=\"platform\"\n          text \"Go\"",
        "toggle id=\"t\" checked=alerts change=set_alerts label=\"Alerts\" appearance=\"platform\"",
        "slider id=\"s\" value=volume change=set_volume label=\"Volume\" appearance=\"platform\"",
        "select id=\"p\" value=plan change=set_plan label=\"Plan\" appearance=\"platform\"\n          option \"Pro\" value=\"pro\"",
    ] {
        let covered = controls_program(&format!("      stack\n        {platform_line}\n        box width=10 height=10"));
        let found = refusals_of(&[("main.pr", &covered)]);
        assert!(found.iter().any(|r| r.id == "island.covered"), "{platform_line}: {found:#?}");
        for r in &found {
            if r.id == "island.covered" {
                assert!(!r.fix.contains("appearance=\"custom\""), "island.covered fix must not steer to custom: {}", r.fix);
            }
        }
    }
    // Custom controls (including `input appearance="custom"`) are NOT covered islands.
    let custom_covered = controls_program(
        "      stack
        input id=\"i\" value=name change=set_name label=\"Name\" appearance=\"custom\"
        box width=10 height=10
      stack
        toggle id=\"t\" checked=alerts change=set_alerts label=\"Alerts\"
        box width=10 height=10
      stack
        slider id=\"s\" value=volume change=set_volume label=\"Volume\"
        box width=10 height=10
      stack
        select id=\"p\" value=plan change=set_plan label=\"Plan\"
          option \"Pro\" value=\"pro\"
        box width=10 height=10
",
    );
    clean(&[("main.pr", &custom_covered)]);

    // 5. `input.in_button`: forbids `input` (platform or custom), `toggle`, `slider`, `select` inside a `button`.
    for nested in [
        "input id=\"i\" value=name change=set_name label=\"Name\" appearance=\"custom\"",
        "toggle id=\"t\" checked=alerts change=set_alerts label=\"Alerts\"",
        "slider id=\"s\" value=volume change=set_volume label=\"Volume\"",
        "select id=\"p\" value=plan change=set_plan label=\"Plan\"\n          option \"Pro\" value=\"pro\"",
    ] {
        let inside = controls_program(&format!("      button press=go\n        {nested}"));
        let found = refusals_of(&[("main.pr", &inside)]);
        assert!(found.iter().any(|r| r.id == "input.in_button"), "{nested}: {found:#?}");
    }

    // 6. Control-specific refusals: `control.no_label`, `control.value`, `control.children`.
    refused(&controls_program("      toggle id=\"t\" checked=alerts change=set_alerts"), "control.no_label", "toggle");
    refused(&controls_program("      slider id=\"s\" value=volume change=set_volume"), "control.no_label", "slider");
    refused(&controls_program("      select id=\"p\" value=plan change=set_plan\n        option \"Pro\" value=\"pro\""), "control.no_label", "select");
    refused(&controls_program("      slider id=\"s\" value=volume min=10 max=10 change=set_volume label=\"Volume\""), "control.value", "max");
    refused_nth(&controls_program("      slider id=\"s\" value=volume step=0 change=set_volume label=\"Volume\""), "control.value", "0", 1);
    refused(&controls_program("      option \"Lonely\" value=\"lonely\""), "control.children", "option");
    refused(&controls_program("      select id=\"p\" value=plan change=set_plan label=\"Plan\"\n        text \"Not an option\""), "control.children", "text");
    refused(&controls_program("      toggle id=\"t\" checked=alerts change=set_alerts label=\"Alerts\"\n        text \"Child\""), "control.children", "text");
}
