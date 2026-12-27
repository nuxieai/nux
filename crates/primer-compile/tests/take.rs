//! Unit tests for top-level `take` blocks: reading, checking, name lookup
//! across files (`take_context`), duplicate take names, placement refusals,
//! and refusing a broken take or preview, which stops publish like any other
//! broken line.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{Header, TestKind, check, compile_with_tests, emit_for_host, read};
use primer_compile::map::{ArgumentType, MapPreviewValue, MapScheme};
use primer_plan::Number;

const HEADER: Header<'static> = Header { app: "app", experience: "take-test", version: 1 };

const MAIN: &str = "\
use Welcome from \"welcome\"

routes nav
  welcome \"/\"

event client signed_up(plan: string)

component Hello
  state chosen = \"\"

  on signed_up
    start

  action start(plan: string)
    chosen = plan
    nav = push(nav, path(\"welcome\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Welcome(close=close)  presentation=\"sheet\" swipe=\"close\"
";

const WELCOME: &str = "\
component Welcome
  props
    close: action

  view
    column
      text \"Hello\" id=\"title\"
      button id=\"close\" press=close
        text \"Begin\"
";

#[test]
fn reader_reads_top_level_take_and_its_steps() {
    let parsed = read("take departure\n  event signed_up plan=\"free\"\n  tap \"close\"\n  expect ended\n");
    assert!(parsed.refusals.is_empty(), "{:?}", parsed.refusals);
    assert_eq!(parsed.file.takes.len(), 1);
    let take = &parsed.file.takes[0];
    assert_eq!(take.name.text, "departure");
    assert_eq!(take.steps.len(), 3);
}

#[test]
fn reader_refuses_quoted_take_name_and_empty_take() {
    let quoted = read("take \"departure\"\n  event signed_up\n");
    assert_eq!(quoted.refusals.len(), 1);
    assert_eq!(quoted.refusals[0].id, "syntax.expected");
    assert!(quoted.refusals[0].message.contains("take departure"));

    let empty = read("take departure\n");
    assert_eq!(empty.refusals.len(), 1);
    assert_eq!(empty.refusals[0].id, "syntax.nothing_beneath");
}

#[test]
fn reader_refuses_take_in_any_non_top_level_place() {
    let cases = [
        (
            "component",
            "component App\n  take departure\n    event signed_up\n",
        ),
        (
            "action",
            "component App\n  action go\n    take departure\n      event signed_up\n",
        ),
        (
            "view",
            "component App\n  view\n    column\n      take departure\n        event signed_up\n",
        ),
        (
            "shape",
            "shape Card\n  take departure\n    event signed_up\n",
        ),
        (
            "test",
            "test \"outer\"\n  take departure\n    event signed_up\n",
        ),
    ];
    for (where_at, source) in cases {
        let parsed = read(source);
        assert_eq!(parsed.refusals.len(), 1, "{where_at}: {:?}", parsed.refusals);
        assert_eq!(parsed.refusals[0].id, "take.place", "{where_at}: {:?}", parsed.refusals);
    }
}

#[test]
fn take_in_main_and_in_subfolder_compiles_via_root_context() {
    let main = format!(
        "{MAIN}\ntake departure\n  event signed_up plan=\"free\"\n  expect route welcome\n  expect state chosen == \"free\"\n  tap \"close\"\n  expect ended\n"
    );
    let story = "\
take subfolder_story
  event signed_up plan=\"pro\"
  expect route welcome
  expect state chosen == \"pro\"
  expect has \"title\"
  tap \"close\"
  expect ended
";
    let files = [("main.pr", main.as_str()), ("welcome.pr", WELCOME), ("recordings/launch.pr", story)];
    let (_, compiled) = compile_with_tests(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let takes: Vec<(&str, &str)> = compiled
        .iter()
        .filter(|item| item.kind == TestKind::Take)
        .map(|item| (item.name.as_str(), item.file.as_str()))
        .collect();
    assert_eq!(takes, [("departure", "main.pr"), ("subfolder_story", "recordings/launch.pr")]);
}

#[test]
fn take_in_test_file_is_refused() {
    let test_file = "\
take departure
  event signed_up plan=\"free\"
  expect ended
";
    let files = [("main.pr", MAIN), ("welcome.pr", WELCOME), ("main.test.pr", test_file)];
    let refused = check(&files, "main").expect_err("take in test file is refused");
    assert_eq!(refused.refusals.len(), 1, "{}", refused.text(&files));
    assert_eq!(refused.refusals[0].id, "take.test_file");
    assert_eq!(refused.refusals[0].file, "main.test");
}

#[test]
fn duplicate_take_names_across_files_are_refused() {
    let main = format!("{MAIN}\ntake departure\n  event signed_up plan=\"free\"\n  tap \"close\"\n");
    let other = "take departure\n  event signed_up plan=\"pro\"\n  tap \"close\"\n";
    let files = [("main.pr", main.as_str()), ("welcome.pr", WELCOME), ("recordings/second.pr", other)];
    let refused = check(&files, "main").expect_err("duplicate take name is refused");
    assert_eq!(refused.refusals.len(), 1, "{}", refused.text(&files));
    assert_eq!(refused.refusals[0].id, "name.declared_twice");
    assert_eq!(refused.refusals[0].file, "recordings/second");
    assert_eq!(refused.refusals[0].also.len(), 1);
    assert_eq!(refused.refusals[0].also[0].file, "main");
}

#[test]
fn take_and_test_may_share_a_name() {
    let main = format!("{MAIN}\ntake departure\n  event signed_up plan=\"free\"\n  tap \"close\"\n");
    let test_file = "test \"departure\"\n  event signed_up plan=\"free\"\n  tap \"close\"\n";
    let files = [("main.pr", main.as_str()), ("welcome.pr", WELCOME), ("main.test.pr", test_file)];
    let (_, compiled) = compile_with_tests(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(compiled.len(), 2);
    assert_eq!(compiled[0].kind, TestKind::Component);
    assert_eq!(compiled[1].kind, TestKind::Take);
}

#[test]
fn wrong_step_in_take_reuses_test_refusal() {
    let broken = "\
take broken
  event signed_up plan=\"free\"
  tap \"missing\"
";
    let files = [("main.pr", MAIN), ("welcome.pr", WELCOME), ("recordings/broken.pr", broken)];
    let refused = check(&files, "main").expect_err("bad step in take is refused");
    assert_eq!(refused.refusals[0].id, "test.unknown_id");
    assert_eq!(refused.refusals[0].file, "recordings/broken");
}

#[test]
fn take_whose_own_line_does_not_tokenize_is_refused() {
    let lexical_take = "take \"unfinished\n  event signed_up plan=\"free\"\n  tap \"also_unclosed\n";
    let main_with_lexical = format!("{MAIN}\n{lexical_take}");

    let separate = [("main.pr", MAIN), ("welcome.pr", WELCOME), ("recordings/lexical.pr", lexical_take)];
    let refused = check(&separate, "main").expect_err("unclosed quote on take line is refused");
    assert_eq!(refused.refusals[0].id, "syntax.unclosed", "{}", refused.text(&separate));

    let in_main = [("main.pr", main_with_lexical.as_str()), ("welcome.pr", WELCOME)];
    let refused_main = check(&in_main, "main").expect_err("unclosed quote on take line in main is refused");
    assert_eq!(refused_main.refusals[0].id, "syntax.unclosed", "{}", refused_main.text(&in_main));
}

#[test]
fn reader_reads_top_level_preview_and_multiline_use() {
    let source = "\
preview \"Checked\"
  PlanCard(
    name=\"Yearly\",
    price=\"$59.99\",
    on=true
  )
    color-scheme=\"dark\"
";
    let parsed = read(source);
    assert!(parsed.refusals.is_empty(), "{:?}", parsed.refusals);
    assert_eq!(parsed.file.previews.len(), 1);
    let preview = &parsed.file.previews[0];
    assert_eq!(preview.name.text, "Checked");
    assert_eq!(preview.nodes.len(), 1);
}

#[test]
fn reader_refuses_bad_preview_heading_and_empty_preview() {
    let unquoted = read("preview Checked\n  PlanCard(name=\"Yearly\")\n");
    assert_eq!(unquoted.refusals.len(), 1, "{:?}", unquoted.refusals);
    assert_eq!(unquoted.refusals[0].id, "syntax.expected");

    let blank = read("preview \"   \"\n  PlanCard(name=\"Yearly\")\n");
    assert_eq!(blank.refusals.len(), 1, "{:?}", blank.refusals);
    assert_eq!(blank.refusals[0].id, "syntax.expected");

    let empty = read("preview \"Checked\"\n");
    assert_eq!(empty.refusals.len(), 1, "{:?}", empty.refusals);
    assert_eq!(empty.refusals[0].id, "syntax.nothing_beneath");
}

#[test]
fn reader_refuses_preview_in_any_non_top_level_place() {
    let cases = [
        (
            "component",
            "component App\n  preview \"Checked\"\n    PlanCard(name=\"Yearly\")\n",
        ),
        (
            "action",
            "component App\n  action go\n    preview \"Checked\"\n      PlanCard(name=\"Yearly\")\n",
        ),
        (
            "view",
            "component App\n  view\n    column\n      preview \"Checked\"\n        PlanCard(name=\"Yearly\")\n",
        ),
        (
            "shape",
            "shape Card\n  preview \"Checked\"\n    PlanCard(name=\"Yearly\")\n",
        ),
        (
            "test",
            "test \"outer\"\n  preview \"Checked\"\n    PlanCard(name=\"Yearly\")\n",
        ),
    ];
    for (where_at, source) in cases {
        let parsed = read(source);
        assert_eq!(parsed.refusals.len(), 1, "{where_at}: {:?}", parsed.refusals);
        assert_eq!(parsed.refusals[0].id, "preview.place", "{where_at}: {:?}", parsed.refusals);
    }
}

#[test]
fn preview_placements_check_and_emit_without_fault() {
    let main = "\
use PlanCard, Badge, EmptyBanner from \"cards\"

routes nav
  card \"/\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"card\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      PlanCard(name=\"Yearly\", price=\"$59.99\", on=true, tags=[], press=close)
";
    let cards = "\
shape Tag
  label: string
  note: option<string>

derive yearly_name = \"Yearly\"
derive yearly_price = \"$59.99\"
derive default_tag = Tag(label=\"Best\", note=some(\"Save 40%\"))

preview \"Before component\"
  PlanCard(name=yearly_name, price=yearly_price, on=true, tags=[default_tag, Tag(label=\"Trial\", note=none)])

component PlanCard
  props
    name: string
    price: string
    on: boolean
    tags: Tag[]
    press: action

  view
    button role=\"radio\" checked=on press=press
      text name
      text price

preview \"Between components\"
  PlanCard(
    name=\"Monthly\",
    price=\"$9.99\",
    on=false,
    tags=[]
  )
    color-scheme=\"dark\"

preview \"Light scheme\"
  PlanCard(name=\"Annual\", price=\"$49.99\", on=true, tags=[])  color-scheme=\"light\"

component Badge
  props
    label: string

  view
    text label

preview \"Before component\"
  Badge(label=\"New\")

component EmptyBanner
  props
    close: action

  view
    button press=close
      text \"Done\"

preview \"Action only\"
  EmptyBanner
";
    let files = [("main.pr", main), ("cards.pr", cards)];
    let checked = check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(host.map.previews.len(), 5, "{:#?}", host.map.previews);

    let first = &host.map.previews[0];
    assert_eq!(first.component_name, "PlanCard");
    assert_eq!(first.name, "Before component");
    assert_eq!(first.color_scheme, None);
    assert_eq!(first.props.len(), 4);
    assert_eq!(first.props[0].name, "name");
    assert_eq!(first.props[0].ty, ArgumentType::String);
    assert!(!first.props[0].literal);
    assert_eq!(first.props[0].value, MapPreviewValue::String("Yearly".to_owned()));
    assert_eq!(first.props[1].value, MapPreviewValue::String("$59.99".to_owned()));
    assert_eq!(first.props[2].value, MapPreviewValue::Boolean(true));
    assert!(first.props[2].literal);
    assert!(!first.props[3].literal, "list referencing a top-level derive is not a literal");
    assert_eq!(
        first.props[3].value,
        MapPreviewValue::List(vec![
            MapPreviewValue::Record {
                shape: Some("Tag".to_owned()),
                names: vec!["label".to_owned(), "note".to_owned()],
                fields: vec![
                    MapPreviewValue::String("Best".to_owned()),
                    MapPreviewValue::Some(Box::new(MapPreviewValue::String("Save 40%".to_owned()))),
                ],
            },
            MapPreviewValue::Record {
                shape: Some("Tag".to_owned()),
                names: vec!["label".to_owned(), "note".to_owned()],
                fields: vec![MapPreviewValue::String("Trial".to_owned()), MapPreviewValue::None],
            },
        ])
    );

    let dark = &host.map.previews[1];
    assert_eq!(dark.name, "Between components");
    assert_eq!(dark.color_scheme, Some(MapScheme::Dark));
    assert_eq!(dark.props[0].value, MapPreviewValue::String("Monthly".to_owned()));
    assert_eq!(dark.props[2].value, MapPreviewValue::Boolean(false));
    assert_eq!(dark.props[3].value, MapPreviewValue::List(vec![]));
    assert!(dark.props[3].literal, "empty list literal is literal");

    let light = &host.map.previews[2];
    assert_eq!(light.name, "Light scheme");
    assert_eq!(light.color_scheme, Some(MapScheme::Light));

    // Unreached component with the same preview name as PlanCard's first preview.
    let badge = &host.map.previews[3];
    assert_eq!(badge.component_name, "Badge");
    assert_eq!(badge.name, "Before component");
    assert_eq!(badge.props.len(), 1);
    assert_eq!(badge.props[0].value, MapPreviewValue::String("New".to_owned()));

    // Action-only component with zero non-action props.
    let empty = &host.map.previews[4];
    assert_eq!(empty.component_name, "EmptyBanner");
    assert_eq!(empty.name, "Action only");
    assert!(empty.props.is_empty());

    let json = host.map.json();
    assert!(json.contains("\"previews\":[{\"component\":"), "{json}");
    assert!(json.contains("\"componentName\":\"PlanCard\""), "{json}");
    assert!(json.contains("\"colorScheme\":\"dark\""), "{json}");
    assert!(
        json.contains("\"kind\":\"record\",\"shape\":\"Tag\",\"names\":[\"label\",\"note\"],\"fields\":[{\"kind\":\"string\",\"value\":\"Best\"}"),
        "{json}"
    );
    let _ = Number::ZERO;
}

#[test]
fn every_preview_refusal_refuses_wrong_and_accepts_fixed() {
    let base_main = "\
use Card from \"card\"
use device from \"nux/app\"

routes nav
  card \"/\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"card\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Card(name=\"Yearly\", on=device.onLine, press=close)
";
    let base_card = "\
use app, device from \"nux/app\"

derive online = device.onLine

component Card
  props
    name: string
    on: boolean
    press: action

  state expanded = false

  view
    button role=\"radio\" checked=on press=press
      text name
";
    let expect_refused = |label: &str, files: &[(&str, &str)], id: &str| {
        let Err(refused) = check(files, "main") else {
            panic!("{label}: expected refusal `{id}`, but compiled");
        };
        assert!(refused.faults.is_empty(), "{label}: faults: {:?}", refused.faults);
        assert!(
            refused.refusals.iter().any(|r| r.id == id),
            "{label}: expected `{id}`, got:\n{}",
            refused.text(files)
        );
    };
    let expect_clean = |label: &str, files: &[(&str, &str)]| {
        let checked = check(files, "main").unwrap_or_else(|refused| panic!("{label}: {}", refused.text(files)));
        emit_for_host(&checked, files, &HEADER).unwrap_or_else(|refused| panic!("{label}: {}", refused.text(files)));
    };

    // 1. preview.place
    let in_component = format!("{base_card}  preview \"Checked\"\n    Card(name=\"Yearly\", on=true)\n");
    let at_top = format!("{base_card}\npreview \"Checked\"\n  Card(name=\"Yearly\", on=true)\n");
    expect_refused("preview.place", &[("main.pr", base_main), ("card.pr", &in_component)], "preview.place");
    expect_clean("preview.place fixed", &[("main.pr", base_main), ("card.pr", &at_top)]);

    // 2. preview.test_file
    expect_refused(
        "preview.test_file",
        &[("main.pr", base_main), ("card.pr", base_card), ("main.test.pr", "preview \"Checked\"\n  Card(name=\"Yearly\", on=true)\n")],
        "preview.test_file",
    );
    expect_clean(
        "preview.test_file fixed",
        &[("main.pr", base_main), ("card.pr", &at_top), ("main.test.pr", "test \"opens\"\n  event opened\n")],
    );

    // 3. preview.body (tag, two lines, control flow)
    for (kind, body) in [
        ("tag", "  column\n    text \"Hi\"\n"),
        ("two lines", "  Card(name=\"A\", on=true)\n  Card(name=\"B\", on=false)\n"),
        ("if", "  if true\n    Card(name=\"A\", on=true)\n"),
    ] {
        let wrong = format!("{base_card}\npreview \"Bad\"\n{body}");
        expect_refused(&format!("preview.body {kind}"), &[("main.pr", base_main), ("card.pr", &wrong)], "preview.body");
    }

    // 4. preview.other_file (with `use` and without `use`)
    let main_preview = format!("{base_main}\npreview \"Checked\"\n  Card(name=\"Yearly\", on=true)\n");
    expect_refused("preview.other_file with use", &[("main.pr", &main_preview), ("card.pr", base_card)], "preview.other_file");
    let extra = "preview \"Checked\"\n  Card(name=\"Yearly\", on=true)\n";
    expect_refused(
        "preview.other_file without use",
        &[("main.pr", base_main), ("card.pr", base_card), ("extra.pr", extra)],
        "preview.other_file",
    );
    expect_clean("preview.other_file fixed", &[("main.pr", base_main), ("card.pr", &at_top)]);

    // 5. preview.root (in main.pr, and in another file with or without `use`)
    let root_preview = format!("{base_main}\npreview \"Start\"\n  App\n");
    expect_refused("preview.root", &[("main.pr", &root_preview), ("card.pr", base_card)], "preview.root");
    let extra_root = "preview \"Start\"\n  App\n";
    expect_refused(
        "preview.root from other file without use",
        &[("main.pr", base_main), ("card.pr", base_card), ("extra.pr", extra_root)],
        "preview.root",
    );
    let extra_root_with_use = "use App from \"main\"\n\npreview \"Start\"\n  App\n";
    expect_refused(
        "preview.root from other file with use",
        &[("main.pr", base_main), ("card.pr", base_card), ("extra.pr", extra_root_with_use)],
        "preview.root",
    );

    // 6. preview.attribute (including part override `::placeholder`)
    for attr in ["width=200", "id=\"card\"", "margin=8"] {
        let wrong = format!("{base_card}\npreview \"Bad\"\n  Card(name=\"Yearly\", on=true)  {attr}\n");
        expect_refused(&format!("preview.attribute {attr}"), &[("main.pr", base_main), ("card.pr", &wrong)], "preview.attribute");
    }
    let with_part = format!("{base_card}\npreview \"Bad\"\n  Card(name=\"Yearly\", on=true)\n    ::placeholder\n      color=#8e8e93\n");
    let refused_part = check(&[("main.pr", base_main), ("card.pr", &with_part)], "main").expect_err("part override in preview refused");
    assert_eq!(refused_part.refusals[0].id, "preview.attribute");
    assert!(refused_part.refusals[0].fix.contains("::placeholder"), "{}", refused_part.refusals[0].fix);
    assert!(!refused_part.refusals[0].fix.contains("declare it as a prop"), "{}", refused_part.refusals[0].fix);

    // 7. preview.action
    let with_action = format!("{base_card}\npreview \"Bad\"\n  Card(name=\"Yearly\", on=true, press=close)\n");
    expect_refused("preview.action", &[("main.pr", base_main), ("card.pr", &with_action)], "preview.action");

    // 8. preview.value (resource, app.open, non-static derive, worked expression, template)
    for (kind, value) in [
        ("resource", "device.onLine"),
        ("app.open", "app.open"),
        ("non-static derive", "online"),
        ("worked expr", "not false"),
    ] {
        let wrong = format!("{base_card}\npreview \"Bad\"\n  Card(name=\"Yearly\", on={value})\n");
        expect_refused(&format!("preview.value {kind}"), &[("main.pr", base_main), ("card.pr", &wrong)], "preview.value");
    }

    // 9. name.declared_twice
    let dup = format!("{at_top}\npreview \"Checked\"\n  Card(name=\"Monthly\", on=false)\n");
    expect_refused("name.declared_twice", &[("main.pr", base_main), ("card.pr", &dup)], "name.declared_twice");

    // 10. props.missing
    let missing = format!("{base_card}\npreview \"Missing\"\n  Card(name=\"Yearly\")\n");
    expect_refused("props.missing", &[("main.pr", base_main), ("card.pr", &missing)], "props.missing");

    // 11. props.unknown (component state + typo)
    let sets_state = format!("{base_card}\npreview \"State\"\n  Card(name=\"Yearly\", on=true, expanded=true)\n");
    let refused_state = check(&[("main.pr", base_main), ("card.pr", &sets_state)], "main").expect_err("setting state refused");
    assert_eq!(refused_state.refusals[0].id, "props.unknown");
    assert!(refused_state.refusals[0].message.contains("sets props only"), "{}", refused_state.refusals[0].message);

    // 12. type.mismatch, enum.not_member, and color_scheme.value
    let wrong_type = format!("{base_card}\npreview \"Type\"\n  Card(name=\"Yearly\", on=\"yes\")\n");
    expect_refused("type.mismatch", &[("main.pr", base_main), ("card.pr", &wrong_type)], "type.mismatch");
    let bad_scheme = format!("{base_card}\npreview \"Scheme\"\n  Card(name=\"Yearly\", on=true)  color-scheme=\"auto\"\n");
    expect_refused("enum.not_member", &[("main.pr", base_main), ("card.pr", &bad_scheme)], "enum.not_member");
    let worked_scheme = format!("{base_card}\npreview \"Scheme\"\n  Card(name=\"Yearly\", on=true)  color-scheme=(true ? \"dark\" : \"light\")\n");
    expect_refused("color_scheme.value", &[("main.pr", base_main), ("card.pr", &worked_scheme)], "color_scheme.value");
}

#[test]
fn broken_and_lexical_previews_and_takes_are_refused() {
    let broken_card = format!("{WELCOME}\npreview \"Broken\"\n  Welcome(unknown=1)\n");
    let files = [("main.pr", MAIN), ("welcome.pr", broken_card.as_str())];
    let refused = check(&files, "main").expect_err("broken preview fails check");
    assert_eq!(refused.refusals[0].id, "props.unknown", "{}", refused.text(&files));

    let lexical_card = format!("{WELCOME}\npreview \"unfinished\n  Welcome(name=\"unclosed\n");
    let lex_files = [("main.pr", MAIN), ("welcome.pr", lexical_card.as_str())];
    let refused_lex = check(&lex_files, "main").expect_err("lexical preview fails check");
    assert_eq!(refused_lex.refusals[0].id, "syntax.unclosed", "{}", refused_lex.text(&lex_files));

    // Line-level faults inside `preview` and `take` blocks (odd indent,
    // 1-space indent, tab indent, `--` comment, and past MAX_LEVELS) are
    // refused like the same faults anywhere else.
    let deep = " ".repeat(70);
    for (label, suffix, expected_id) in [
        ("preview 3-space indent", "\npreview \"Bad\"\n   Welcome(name=\"Hi\")\n", "syntax.bad_indent"),
        ("preview 1-space indent", "\npreview \"Bad\"\n Welcome(name=\"Hi\")\n", "syntax.bad_indent"),
        ("preview tab indent", "\npreview \"Bad\"\n\tWelcome(name=\"Hi\")\n", "syntax.bad_indent"),
        ("preview dashed comment", "\npreview \"Bad\"\n  -- note\n  Welcome(name=\"Hi\")\n", "comment.dashes"),
        ("preview past MAX_LEVELS", &format!("\npreview \"Bad\"\n{deep}Welcome(name=\"Hi\")\n"), "limit.levels"),
    ] {
        let card = format!("{WELCOME}{suffix}");
        let files = [("main.pr", MAIN), ("welcome.pr", card.as_str())];
        let refused = check(&files, "main").expect_err(label).refusals;
        assert!(refused.iter().any(|r| r.id == expected_id), "{label}: expected {expected_id}, got {refused:#?}");
    }
    for (label, suffix, expected_id) in [
        ("take 3-space indent", "\ntake bad_indent\n   event signed_up plan=\"free\"\n", "syntax.bad_indent"),
        ("take tab indent", "\ntake tab_indent\n\tevent signed_up plan=\"free\"\n", "syntax.bad_indent"),
        ("take dashed comment", "\ntake dashed_comment\n  -- note\n  event signed_up plan=\"free\"\n", "comment.dashes"),
    ] {
        let main = format!("{MAIN}{suffix}");
        let files = [("main.pr", main.as_str()), ("welcome.pr", WELCOME)];
        let refused = check(&files, "main").expect_err(label).refusals;
        assert!(refused.iter().any(|r| r.id == expected_id), "{label}: expected {expected_id}, got {refused:#?}");
    }
}

const GESTURE_APP: &str = "\
routes nav
  home \"/\"
  detail \"/detail\"
  sheet \"/sheet\"

event client started()

component App
  state count = 0
  state swiped_r = false
  state swiped_l = false
  state later = false

  on started
    open

  action open
    nav = push(nav, path(\"home\"))

  action bump
    count = count + 1

  action on_right
    swiped_r = true

  action on_left
    swiped_l = true

  action go_detail
    nav = push(nav, path(\"detail\"))

  action open_sheet
    nav = push(nav, path(\"sheet\"))

  action close_sheet
    nav = back(nav)

  action done_later
    later = true

  task due  when count >= 1
    after(2d, done_later)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        HomeView(bump=bump, on_right=on_right, on_left=on_left, go_detail=go_detail, open_sheet=open_sheet)
      if e.name == \"detail\"
        DetailView()
      if e.name == \"sheet\"
        SheetView(close=close_sheet)  presentation=\"sheet\" swipe=\"close_sheet\"

component HomeView
  props
    bump: action
    on_right: action
    on_left: action
    go_detail: action
    open_sheet: action

  state note = \"\"

  action set_note(v: string)
    note = v

  view
    column
      scroll id=\"feed\" height=300
        box id=\"card\" swiperight=on_right swipeleft=on_left -primer-drag-timeline=\"--drag x\"
          text \"Card\"
        box id=\"plain\"
          text \"Plain\"
        button id=\"go\" press=bump
          text \"Go\"
        button id=\"detail_btn\" press=go_detail
          text \"Detail\"
        button id=\"sheet_btn\" press=open_sheet
          text \"Sheet\"
        input id=\"note\" value=note change=set_note label=\"Note\"

component DetailView
  view
    column
      text \"Detail\" id=\"detail_title\"

component SheetView
  props
    close: action
  view
    column
      text \"Sheet\" id=\"sheet_title\"
      button id=\"close_sheet\" press=close
        text \"Done\"
";

/// [`GESTURE_APP`] ready to compile with each route row drawn by a component.
fn gesture_app_compiling() -> String {
    GESTURE_APP.to_string()
}

#[test]
fn reader_reads_every_gesture_and_pacing_word() {
    use primer_compile::syntax::{Does, StepPacingKind};
    use primer_compile::SwipeDirection;

    let src = "\
take every_form
  size 390x844 at=0s
  event started at=100ms
  wait 500ms
  tap \"go\" hold=250ms from=0.5 0.5 at=1s
  tap \"go\" twice hold=120ms from=0.25 0.75
  press \"go\" hold=800ms from=0.5 0.5
  swipe \"card\" right 0.75 duration=400ms from=0.1 0.5
  swipe \"card\" left
  swipe \"card\" up 0.5
  swipe \"card\" down
  flick \"feed\" up duration=180ms from=0.5 0.8
  flick \"feed\" down
  flick \"feed\" left
  flick \"feed\" right
  scroll \"feed\" by 0 -240 duration=500ms from=0.5 0.5
  drag \"card\" by 120 -30 duration=600ms from=0.2 0.5
  pull sheet by 0 180 duration=300ms
  swipe duration=320ms
  swipe back duration=300ms
  type \"note\" \"hi\" duration=250ms
  back at=20s
";
    let parsed = read(src);
    assert!(parsed.refusals.is_empty(), "{:?}", parsed.refusals);
    assert_eq!(parsed.file.takes.len(), 1);
    let steps = &parsed.file.takes[0].steps;
    assert_eq!(steps.len(), 21);

    assert!(matches!(steps[0].does, Does::Size { .. }));
    assert_eq!(steps[0].pacing.len(), 1);
    assert!(matches!(steps[0].pacing[0].kind, StepPacingKind::At(_)));

    assert!(matches!(steps[2].does, Does::Wait(_)));
    assert!(matches!(steps[3].does, Does::Tap { twice: false, .. }));
    assert_eq!(steps[3].pacing.len(), 3);
    assert!(matches!(steps[4].does, Does::Tap { twice: true, .. }));
    assert_eq!(steps[4].pacing.len(), 2);
    assert!(matches!(steps[5].does, Does::Press(_)));
    assert!(matches!(steps[6].does, Does::SwipeElement { direction: SwipeDirection::Right, share: Some(_), .. }));
    assert!(matches!(steps[7].does, Does::SwipeElement { direction: SwipeDirection::Left, share: None, .. }));
    assert!(matches!(steps[8].does, Does::SwipeElement { direction: SwipeDirection::Up, share: Some(_), .. }));
    assert!(matches!(steps[9].does, Does::SwipeElement { direction: SwipeDirection::Down, share: None, .. }));
    assert!(matches!(steps[10].does, Does::Flick { direction: SwipeDirection::Up, .. }));
    assert!(matches!(steps[14].does, Does::Scroll { x, y, .. } if x == 0.0 && y == -240.0));
    assert!(matches!(steps[15].does, Does::Drag { x, y, .. } if x == 120.0 && y == -30.0));
    assert!(matches!(steps[16].does, Does::PullSheet { x, y } if x == 0.0 && y == 180.0));
    assert!(matches!(steps[17].does, Does::Swipe));
    assert!(matches!(steps[18].does, Does::SwipeBack));
    assert!(matches!(steps[19].does, Does::Type { .. }));
    assert!(matches!(steps[20].does, Does::Back));
}

#[test]
fn take_and_test_compile_every_gesture_and_pacing_placement_with_exact_clock() {
    use primer_compile::take_clock::{
        DOUBLE_TAP_GAP_MS, DRAG_DURATION_MS, FLICK_DURATION_MS, GESTURE_AFTER_MS, GESTURE_LEAD_MS, PRESS_HOLD_MS,
        PULL_SHEET_DURATION_MS, SCROLL_DURATION_MS, SWIPE_DURATION_MS, TAP_HOLD_MS,
    };
    use primer_compile::{Act, StepTiming, SwipeDirection};

    // Validated through `compile_with_tests` for both a `take` (with pacing) and a `test` (without pacing).
    let take_src = "\
take full_pacing
  size 390x844 at=0s
  event started at=100ms
  wait 500ms
  tap \"go\" hold=200ms from=0.5 0.5
  tap \"go\" twice hold=100ms from=0.25 0.75
  press \"go\"
  press \"go\" hold=750ms from=0.5 0.5
  swipe \"card\" right 0.8 duration=400ms from=0.1 0.5
  swipe \"card\" left
  swipe \"card\" up 0.5
  swipe \"card\" down
  flick \"feed\" up duration=180ms from=0.5 0.8
  scroll \"feed\" by 0 -200 duration=500ms from=0.5 0.5
  drag \"card\" by 100 0 duration=450ms from=0.2 0.5
  type \"note\" \"hello\" duration=300ms
  tap \"detail_btn\"
  swipe back duration=300ms
  tap \"detail_btn\"
  back
  tap \"sheet_btn\"
  pull sheet by 0 180 duration=250ms
  swipe duration=350ms
  clock +2d
  clock to 18:00
  expect state later == true at=25s
";
    let test_src = "\
test \"every gesture in a test\"
  event started
  tap \"go\"
  tap \"go\" twice
  press \"go\"
  swipe \"card\" right 0.8
  swipe \"card\" left
  swipe \"card\" up 0.5
  swipe \"card\" down
  flick \"feed\" up
  scroll \"feed\" by 0 -200
  drag \"card\" by 100 0
  tap \"detail_btn\"
  swipe back
  tap \"detail_btn\"
  back
  tap \"sheet_btn\"
  pull sheet by 0 180
  swipe
  clock +2d
  expect state later == true
";
    // Note: presentation="sheet" goes on the component call, so wrap `sheet` view in a helper component.
    let app = gesture_app_compiling();
    let files = [("main.pr", app.as_str()), ("main.test.pr", test_src), ("recordings/full.pr", take_src)];
    let (_, compiled) = compile_with_tests(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(compiled.len(), 2);

    let test = compiled.iter().find(|t| t.kind == TestKind::Component).expect("component test");
    assert_eq!(test.duration_ms, None);
    assert!(test.steps.iter().all(|s| s.timing.is_none()), "tests carry no take timing");

    let take = compiled.iter().find(|t| t.kind == TestKind::Take).expect("take");
    assert!(take.duration_ms.is_some());
    assert!(take.steps.iter().all(|s| s.timing.is_some()), "every take step carries timing");

    // Verify exact take clock arithmetic for key steps:
    // 0: size at=0s -> start 0, dur 0
    assert_eq!(take.steps[0].timing, Some(StepTiming { start_ms: 0, duration_ms: 0, from: None }));
    // 1: event at=100ms -> start 100, dur 0
    assert_eq!(take.steps[1].timing, Some(StepTiming { start_ms: 100, duration_ms: 0, from: None }));
    // 2: wait 500ms -> start 100, dur 500 -> clock at 600
    assert_eq!(take.steps[2].timing, Some(StepTiming { start_ms: 100, duration_ms: 500, from: None }));
    // 3: tap "go" hold=200ms from=0.5 0.5 -> start 600, dur 400+200+300=900 -> clock at 1500
    assert_eq!(
        take.steps[3].timing,
        Some(StepTiming { start_ms: 600, duration_ms: GESTURE_LEAD_MS + 200 + GESTURE_AFTER_MS, from: Some((0.5, 0.5)) })
    );
    // 4: tap "go" twice hold=100ms from=0.25 0.75 -> start 1500, dur 400+100+120+100+300=1020 -> clock at 2520
    let dbl_dur = GESTURE_LEAD_MS + 100 + DOUBLE_TAP_GAP_MS + 100 + GESTURE_AFTER_MS;
    assert_eq!(
        take.steps[4].timing,
        Some(StepTiming { start_ms: 1500, duration_ms: dbl_dur, from: Some((0.25, 0.75)) })
    );
    // 5: press "go" (default PRESS_HOLD_MS)
    let after_dbl = 1500 + dbl_dur;
    let press_default = GESTURE_LEAD_MS + PRESS_HOLD_MS + GESTURE_AFTER_MS;
    assert_eq!(
        take.steps[5].timing,
        Some(StepTiming { start_ms: after_dbl, duration_ms: press_default, from: None })
    );
    assert!(matches!(take.steps[5].act, Act::Press { .. }));
    assert!(matches!(take.steps[7].act, Act::SwipeElement { direction: SwipeDirection::Right, share, .. } if (share - 0.8).abs() < 1e-9));

    // Verify `clock +2d` and `clock to 18:00` take 0 ms on the take's own clock!
    let clock_step_1 = &take.steps[take.steps.len() - 3];
    let clock_step_2 = &take.steps[take.steps.len() - 2];
    let expect_last = &take.steps[take.steps.len() - 1];
    assert_eq!(clock_step_1.timing.unwrap().duration_ms, 0);
    assert_eq!(clock_step_2.timing.unwrap().duration_ms, 0);
    assert_eq!(clock_step_1.timing.unwrap().start_ms, clock_step_2.timing.unwrap().start_ms);
    assert_eq!(expect_last.timing, Some(StepTiming { start_ms: 25_000, duration_ms: 0, from: None }));
    assert_eq!(take.duration_ms, Some(25_000));

    // Confirm built-in defaults are used when `duration=` is omitted in a minimal take.
    let defaults_take = "\
take defaults
  event started
  tap \"go\"
  swipe \"card\" left
  flick \"feed\" down
  scroll \"feed\" by 0 -100
  drag \"card\" by 50 0
  tap \"sheet_btn\"
  pull sheet by 0 100
  back
";
    let files2 = [("main.pr", app.as_str()), ("recordings/defaults.pr", defaults_take)];
    let (_, compiled2) = compile_with_tests(&files2, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files2)));
    let d = &compiled2[0];
    assert_eq!(d.steps[1].timing.unwrap().duration_ms, GESTURE_LEAD_MS + TAP_HOLD_MS + GESTURE_AFTER_MS);
    assert_eq!(d.steps[2].timing.unwrap().duration_ms, GESTURE_LEAD_MS + SWIPE_DURATION_MS + GESTURE_AFTER_MS);
    assert_eq!(d.steps[3].timing.unwrap().duration_ms, GESTURE_LEAD_MS + FLICK_DURATION_MS + GESTURE_AFTER_MS);
    assert_eq!(d.steps[4].timing.unwrap().duration_ms, GESTURE_LEAD_MS + SCROLL_DURATION_MS + GESTURE_AFTER_MS);
    assert_eq!(d.steps[5].timing.unwrap().duration_ms, GESTURE_LEAD_MS + DRAG_DURATION_MS + GESTURE_AFTER_MS);
    assert_eq!(d.steps[7].timing.unwrap().duration_ms, GESTURE_LEAD_MS + PULL_SHEET_DURATION_MS + GESTURE_AFTER_MS);
    assert_eq!(d.steps[8].timing.unwrap().duration_ms, GESTURE_LEAD_MS + TAP_HOLD_MS + GESTURE_AFTER_MS);
}

#[test]
fn take_at_works_on_attribute_taking_steps() {
    let main = "\
use product, purchase, Purchase from \"nux/store\"
use track from \"nuxie/person\"

routes nav
  home \"/\"
  done \"/done\"

event client started(code: string)

component App
  resource annual = product(ios=\"pro.yearly\", android=\"pro:yearly\")
  mutation bought: Purchase  then purchased

  on started
    open

  action open(code: string)
    track(\"seen\")
    nav = push(nav, path(\"home\"))

  action buy
    send bought = purchase(annual)

  action purchased
    match bought
      case some(b)
        if b.status == \"completed\"
          nav = replace(nav, path(\"done\"))
      case none

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        BuyView(buy=buy)
      if e.name == \"done\"
        DoneView()

component BuyView
  props
    buy: action
  view
    column
      button id=\"buy\" press=buy
        text \"Buy\"

component DoneView
  view
    column
      text \"Done\" id=\"done_title\"

take purchase_story
  given annual.id = \"pro.yearly\" at=0s
  event started code=\"vip\" at=100ms
  expect sent track name=\"seen\" at=200ms
  tap \"buy\" at=500ms
  expect called purchase product.id=\"pro.yearly\" at=2s
  purchase answers status=\"completed\" at=2500ms
  expect route done at=3s
";
    let files = [("main.pr", main)];
    let (_, compiled) = compile_with_tests(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(compiled.len(), 1);
    let take = &compiled[0];
    // `given` folds into `take.given`; the remaining 6 steps carry their `at=` moments.
    let starts: Vec<i64> = take.steps.iter().map(|step| step.timing.unwrap().start_ms).collect();
    assert_eq!(starts, [100, 200, 500, 2_000, 2_500, 3_000]);
    assert_eq!(take.duration_ms, Some(3_000));
}

/// Decimal times (`1.2s`, the reader's `Time` token) pace a take as whole
/// times do, held as whole milliseconds: on `wait`, `hold=`, `duration=`
/// and `at=`, and on a step that takes attributes (`event ... at=1.5s`).
/// A time finer than a millisecond is refused where it is written.
#[test]
fn decimal_times_pace_a_take_in_whole_milliseconds() {
    use primer_compile::StepTiming;
    use primer_compile::take_clock::{GESTURE_AFTER_MS, GESTURE_LEAD_MS};

    let take_src = "\
take decimals
  event started at=1.5s
  wait 0.5s
  press \"go\" hold=0.6s
  swipe \"card\" right duration=0.25s at=4.2s
";
    let app = gesture_app_compiling();
    let files = [("main.pr", app.as_str()), ("recordings/decimals.pr", take_src)];
    let (_, compiled) = compile_with_tests(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let take = compiled.iter().find(|t| t.kind == TestKind::Take).expect("take");
    assert_eq!(take.steps[0].timing, Some(StepTiming { start_ms: 1_500, duration_ms: 0, from: None }));
    assert_eq!(take.steps[1].timing, Some(StepTiming { start_ms: 1_500, duration_ms: 500, from: None }));
    assert_eq!(take.steps[2].timing, Some(StepTiming { start_ms: 2_000, duration_ms: GESTURE_LEAD_MS + 600 + GESTURE_AFTER_MS, from: None }));
    assert_eq!(take.steps[3].timing, Some(StepTiming { start_ms: 4_200, duration_ms: GESTURE_LEAD_MS + 250 + GESTURE_AFTER_MS, from: None }));

    let finer = "take finer\n  event started\n  wait 0.0005s\n";
    let finer_files = [("main.pr", app.as_str()), ("recordings/finer.pr", finer)];
    let refused = compile_with_tests(&finer_files, "main", &HEADER).err().expect("a time finer than a millisecond is refused");
    assert!(refused.text(&finer_files).contains("whole milliseconds"), "{}", refused.text(&finer_files));
}

#[test]
fn take_compiles_health_auth_and_system_answers() {
    let main = r#"use HealthAccessResult, requestHealthAccess from "nux/health"
use AuthCredential, WebAuthResult, BiometricResult, signInWithApple, authenticateWeb, authenticateBiometric from "nux/auth"
use ShareResult, MediaPickResult, ContactPickResult, share, pickMedia, pickContact from "nux/system"

routes nav
  home "/"

event client started()

component App
  mutation health: HealthAccessResult
  mutation apple: AuthCredential
  mutation web: WebAuthResult
  mutation bio: BiometricResult
  mutation shared: ShareResult
  mutation media: MediaPickResult
  mutation contact: ContactPickResult

  on started
    open

  action open
    nav = push(nav, path("home"))

  action ask_health
    send health = requestHealthAccess(read=["steps", "sleep"], write=["workouts"])

  action ask_apple
    send apple = signInWithApple(scopes=["email", "full_name"])

  action ask_web
    send web = authenticateWeb(url="https://auth.example.com/oauth", callback_scheme="example")

  action ask_bio
    send bio = authenticateBiometric(reason="Verify identity")

  action ask_share
    send shared = share(text="Try this app", url="https://example.com")

  action ask_media
    send media = pickMedia(kind="images", limit=1)

  action ask_contact
    send contact = pickContact()

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        HomeView(ask_health=ask_health, ask_apple=ask_apple, ask_web=ask_web, ask_bio=ask_bio, ask_share=ask_share, ask_media=ask_media, ask_contact=ask_contact)

component HomeView
  props
    ask_health: action
    ask_apple: action
    ask_web: action
    ask_bio: action
    ask_share: action
    ask_media: action
    ask_contact: action
  view
    column
      button id="b_health" press=ask_health
        text "Health"
      button id="b_apple" press=ask_apple
        text "Apple"
      button id="b_web" press=ask_web
        text "Web"
      button id="b_bio" press=ask_bio
        text "Bio"
      button id="b_share" press=ask_share
        text "Share"
      button id="b_media" press=ask_media
        text "Media"
      button id="b_contact" press=ask_contact
        text "Contact"

take system_surfaces_phase3
  event started
  tap "b_health"
  requestHealthAccess answers status="completed" read_granted=none write_granted=["workouts"]
  tap "b_apple"
  signInWithApple answers status="completed" provider="apple" token=some("tok_1") email=some("alex@example.com") display_name=some("Alex")
  tap "b_web"
  authenticateWeb answers status="completed" callback_url=some("example://cb?code=1")
  tap "b_bio"
  authenticateBiometric answers status="authenticated"
  tap "b_share"
  share answers status="shared" activity=some("messages")
  tap "b_media"
  pickMedia answers status="selected" items=[]
  tap "b_contact"
  pickContact answers status="selected" display_name=some("Alex") email=some("alex@example.com") phone=none
"#;
    let files = [("main.pr", main)];
    let (_, compiled) = compile_with_tests(&files, "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(compiled.len(), 1);
    assert_eq!(compiled[0].kind, TestKind::Take);
}
