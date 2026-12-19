#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use primer_compile::partial::{EditCompletion, EditEntry, complete_edit, complete_edits, complete_write};
use primer_compile::{
    CheckOptions, Header, check_with_options, checks_run, emit_for_host, emit_preview, read,
};
use primer_plan::encode_plan;

const HEADER: Header<'static> = Header {
    app: "test-app",
    experience: "preview-partial",
    version: 1,
};

#[test]
fn verify_edits_false_runs_check_once_on_multi_refusal_program() {
    // Multiple auto-fixable refusals (numbers passed where strings are expected)
    // that trigger `edits_tried` -> extra whole-program verification checks.
    let broken = r#"routes nav
  home "/"

component App
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state n = 1
  view
    column gap=12
      text n
      text 2
      text 3
      if n
        text "Truthy"
"#;

    let before_true = checks_run();
    let res_true = check_with_options(
        &[("main.pr", broken)],
        CheckOptions {
            verify_edits: true,
            ..CheckOptions::default()
        },
        "main",
    );
    let delta_true = checks_run() - before_true;
    assert!(res_true.is_err());

    let before_false = checks_run();
    let res_false = check_with_options(
        &[("main.pr", broken)],
        CheckOptions {
            verify_edits: false,
            ..CheckOptions::default()
        },
        "main",
    );
    let delta_false = checks_run() - before_false;
    assert!(res_false.is_err());

    assert_eq!(
        delta_false, 1,
        "verify_edits: false must run check_once exactly once"
    );
    assert!(
        delta_true > 1,
        "fixture should exercise verify_edits trials when true (ran {delta_true}x)"
    );
}

#[test]
fn preview_empty_root_synthesizes_valid_non_drawing_root_for_sibling_screens() {
    let files = [
        ("main.pr", "// blank starter\n"),
        (
            "welcome.pr",
            r#"component Welcome
  view
    column gap=12 padding=24
      text "Welcome aboard"
"#,
        ),
    ];

    // Standard check still refuses blank main.pr when sibling components exist.
    let standard = check_with_options(&files, CheckOptions::default(), "main");
    let err = standard.expect_err("standard check should refuse blank main.pr");
    assert!(
        err.refusals.iter().any(|r| r.id == "root.no_component"),
        "expected root.no_component, got: {:?}",
        err.refusals.iter().map(|r| r.id).collect::<Vec<_>>()
    );

    // Preview mode synthesizes non-drawing `$preview_root` and emits `Welcome`.
    let checked = check_with_options(
        &files,
        CheckOptions {
            verify_edits: false,
            preview_empty_root: true,
            ..CheckOptions::default()
        },
        "main",
    )
    .expect("preview_empty_root must check clean");

    let built = emit_preview(&checked, &files, &HEADER).expect("emit_preview must succeed");
    assert!(
        built.map.components.iter().any(|c| c.name == "Welcome"),
        "preview map should contain sibling component Welcome"
    );
    assert!(
        !built.map.components.iter().any(|c| c.name == "$preview_root"),
        "synthetic root must not appear as a drawable component"
    );
}

#[test]
fn emit_preview_matches_emit_for_host_plan_bytes_and_map_components() {
    let main = r#"routes nav
  welcome "/"
  pricing "/pricing"

event client started()

style card
  padding=16
  border-radius=12
  background-color=#111827

component App
  state plan = "pro"
  on started
    begin
  action begin
    nav = push(nav, path("welcome"))
  view
    for e in stack(nav) key=e.id
      if e.name == "welcome"
        Welcome(tier=plan)
      if e.name == "pricing"
        Pricing()

component Welcome
  props
    tier: string
  view
    column class=card gap=8
      text "Hello" id="greeting"
      text tier

component Pricing
  view
    column gap=12
      text "Pro Plan"

preview "Welcome Pro"
  Welcome(tier="pro")
"#;
    let test_file = r#"test "starts on welcome"
  event started
  expect text "greeting" == "Hello"
"#;

    let files = [("main.pr", main), ("main.test.pr", test_file)];
    let checked = check_with_options(&files, CheckOptions::default(), "main")
        .expect("program must check clean");

    let host = emit_for_host(&checked, &files, &HEADER).expect("emit_for_host must succeed");
    let preview = emit_preview(&checked, &files, &HEADER).expect("emit_preview must succeed");

    let host_bytes = encode_plan(host.plan.tables()).expect("encode host plan");
    let preview_bytes = encode_plan(preview.plan.tables()).expect("encode preview plan");

    assert_eq!(
        preview_bytes, host_bytes,
        "emit_preview plan bytes must be byte-for-byte identical to emit_for_host"
    );
    assert_eq!(preview.scene_assets, host.scene.assets);
    assert_eq!(preview.map.components, host.map.components);
}

#[test]
fn complete_write_16_byte_prefix_sweep_never_panics_and_produces_readable_output() {
    let fixture = r#"theme
  ink = #111827
  accent = #2563eb

style card
  padding=16
  radius=12
  :hover
    opacity=0.9

keyframes fade
  "hero"
    0ms opacity=0
    300ms opacity=1

routes nav
  home "/"

component App
  state ready = true
  action toggle
    if ready
      ready = false
    else
      ready = true
  view
    for e in stack(nav) key=e.id
      Home(ready=ready)

component Home
  props
    ready: boolean
  view
    column style=card gap=12
      text "Café 🚀 Welcome"
      if ready
        text "Ready now"
      else
        text "Loading..."

preview "Default"
  Home(ready=true)

test "renders"
  expect text "Ready now"
"#;

    let mut cut = 0usize;
    while cut <= fixture.len() {
        let mut boundary = cut;
        while boundary < fixture.len() && !fixture.is_char_boundary(boundary) {
            boundary += 1;
        }
        let prefix = &fixture[..boundary];
        let completed = complete_write(prefix);
        let parsed = read(&completed);
        assert!(
            parsed.refusals.is_empty(),
            "prefix ending at byte {boundary} produced read refusals {:?}\n--- prefix ---\n{prefix}\n--- completed ---\n{completed}",
            parsed.refusals.iter().map(|r| (r.id, r.at, &r.message)).collect::<Vec<_>>()
        );
        if cut == fixture.len() {
            break;
        }
        cut = (cut + 16).min(fixture.len());
    }
}

#[test]
fn complete_write_handles_live_typing_escapes_incomplete_attrs_and_dangling_headers() {
    // 1. Live typing open `text "..."` literal
    assert_eq!(
        complete_write("component Welcome\n  view\n    text \"Hello wor"),
        "component Welcome\n  view\n    text \"Hello wor\""
    );

    // 2. Trailing lone `\` escape is stripped before closing quote
    assert_eq!(
        complete_write("component Welcome\n  view\n    text \"Hello \\"),
        "component Welcome\n  view\n    text \"Hello \""
    );

    // 3. Even backslashes stay escaped
    assert_eq!(
        complete_write("component Welcome\n  view\n    text \"Hello \\\\"),
        "component Welcome\n  view\n    text \"Hello \\\\\""
    );

    // 4. Incomplete trailing attribute trimmed while keeping element header
    assert_eq!(
        complete_write("component Welcome\n  view\n    column gap=12 bg=#1"),
        "component Welcome\n  view\n    column gap=12"
    );
    assert_eq!(
        complete_write("component Welcome\n  view\n    column gap=12 bg="),
        "component Welcome\n  view\n    column gap=12"
    );
    assert_eq!(
        complete_write("component Welcome\n  view\n    text \"Hi\" font=\"Int"),
        "component Welcome\n  view\n    text \"Hi\""
    );

    // 5. Nested dangling block headers pruned iteratively
    assert_eq!(
        complete_write("component Welcome\n  view\n    text \"Hi\"\n\nstyle card\n  :hover"),
        "component Welcome\n  view\n    text \"Hi\"\n"
    );

    // 6. Dangling `else` and bare `=` pruned
    assert_eq!(
        complete_write("component Welcome\n  state ready = true\n  view\n    if ready\n      text \"Yes\"\n    else"),
        "component Welcome\n  state ready = true\n  view\n    if ready\n      text \"Yes\""
    );
    assert_eq!(
        complete_write("component Welcome\n  state count ="),
        "component Welcome"
    );

    // 7. Unclosed multiline bracket continuation dropped cleanly
    assert_eq!(
        complete_write("component Welcome\n  view\n    text \"Hi\"\n    column gap=(\n      12"),
        "component Welcome\n  view\n    text \"Hi\""
    );
}

#[test]
fn complete_edits_matches_authority_still_to_replace_overlap_and_streaming_rules() {
    // 1. Suffix preservation: `Hello` -> `Wel` preserves closing quote
    let before = "component Home\n  view\n    text \"Hello\"\n";
    assert_eq!(
        complete_edit(before, "Hello", "Wel", false, false),
        EditCompletion::Completed("component Home\n  view\n    text \"Wel\"\n".into())
    );

    // 2. `still_to_replace`: `2.4` -> `2.4.1` on `2.4.1` is AlreadyApplied (never `2.4.1.1`)
    let v_before = "component Home\n  view\n    text \"v2.4.1\"\n";
    assert_eq!(
        complete_edit(v_before, "2.4", "2.4.1", false, false),
        EditCompletion::AlreadyApplied
    );

    // 3. Batch where entry 0 succeeds and entry 1 is AlreadyApplied preserves entry 0
    let batch_before = "component Home\n  view\n    text \"Old\"\n    text \"v2.4.1\"\n";
    assert_eq!(
        complete_edits(
            batch_before,
            &[
                EditEntry {
                    old: "Old",
                    new: "New",
                    replace_all: false,
                },
                EditEntry {
                    old: "2.4",
                    new: "2.4.1",
                    replace_all: false,
                },
            ],
            false,
        ),
        EditCompletion::Completed(
            "component Home\n  view\n    text \"New\"\n    text \"v2.4.1\"\n".into()
        )
    );

    // 4. Overlap with earlier entry rejected in both partial and complete modes
    for complete in [false, true] {
        assert_eq!(
            complete_edits(
                "component Home\n  view\n    text \"Alpha\"\n",
                &[
                    EditEntry {
                        old: "Alpha",
                        new: "Beta",
                        replace_all: false,
                    },
                    EditEntry {
                        old: "Beta",
                        new: "Gamma",
                        replace_all: false,
                    },
                ],
                complete,
            ),
            EditCompletion::Unmatched
        );
    }

    // 5. Whole-batch replayability rejected when `complete == true`, tolerated while streaming
    let swap_before = "component Home\n  view\n    text \"Alpha\"\n    text \"Gamma\"\n";
    let swap_edits = [
        EditEntry {
            old: "Alpha",
            new: "Beta",
            replace_all: false,
        },
        EditEntry {
            old: "Gamma",
            new: "Alpha",
            replace_all: false,
        },
    ];
    assert_eq!(
        complete_edits(swap_before, &swap_edits, true),
        EditCompletion::Unmatched
    );
    assert_eq!(
        complete_edits(swap_before, &swap_edits, false),
        EditCompletion::Completed(
            "component Home\n  view\n    text \"Beta\"\n    text \"Alpha\"\n".into()
        )
    );

    // 6. Multi-match without replaceAll: AmbiguousPending while streaming, Unmatched when complete
    let dup_before = "component Home\n  view\n    text \"Hello\"\n    text \"Hello\"\n";
    assert_eq!(
        complete_edit(dup_before, "Hello", "Wel", false, false),
        EditCompletion::AmbiguousPending
    );
    assert_eq!(
        complete_edit(dup_before, "Hello", "Wel", false, true),
        EditCompletion::Unmatched
    );

    // 7. `replaceAll: true`: clean suffix preservation AND broken cut boundary repair
    assert_eq!(
        complete_edit(dup_before, "Hello", "Wel", true, false),
        EditCompletion::Completed(
            "component Home\n  view\n    text \"Wel\"\n    text \"Wel\"\n".into()
        )
    );
    assert_eq!(
        complete_edit(dup_before, "text \"Hello\"", "text \"Wel", true, false),
        EditCompletion::Completed(
            "component Home\n  view\n    text \"Wel\"\n    text \"Wel\"\n".into()
        )
    );

    // 8. Streaming prefix equal to `old` does not withdraw while `!complete`, refuses once complete
    assert_eq!(
        complete_edit(before, "Hello", "Hello", false, false),
        EditCompletion::AlreadyApplied
    );
    assert_eq!(
        complete_edit(before, "Hello", "Hello", false, true),
        EditCompletion::Unmatched
    );
}
