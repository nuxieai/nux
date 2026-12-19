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

#[test]
fn verify_edits_false_withholds_unverified_autofix_writes_while_keeping_guidance() {
    let broken = r#"routes nav
  home "/"

component App
  state n = if true then "text" else 1
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    text "Hi"
"#;

    let refused = check_with_options(
        &[("main.pr", broken)],
        CheckOptions {
            verify_edits: false,
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("broken program must be refused");

    assert!(!refused.refusals.is_empty());
    for refusal in &refused.refusals {
        assert!(
            refusal.write.is_none(),
            "verify_edits: false must withhold unverified candidate edit on {}: {:?}",
            refusal.id,
            refusal.write
        );
        assert!(!refusal.message.is_empty());
        assert!(!refusal.fix.is_empty());
    }
}

#[test]
fn complete_edits_handles_same_line_replace_all_newline_boundary_trailing_escape_and_scale_bounds() {
    // 1. Multiple replaceAll cuts on the SAME line must merge into one line-region
    //    and NEVER corrupt or delete untouched following lines.
    let same_line = "component Home\n  view\n    column width=12 height=12 gap=12 opacity=1\n      text \"suffix\"\n";
    let repaired_same_line = complete_edit(same_line, "12", "(", true, false);
    let EditCompletion::Completed(text) = repaired_same_line else {
        panic!("expected Completed, got {repaired_same_line:?}");
    };
    assert!(
        text.contains("text \"suffix\""),
        "untouched following line must survive same-line replaceAll repair:\n{text}"
    );
    assert!(
        read(&text).refusals.is_empty(),
        "repaired same-line replaceAll must read cleanly:\n{text}"
    );

    // 2. Replacing a newline-terminated line with replacement text that has not
    //    reached its trailing newline yet preserves BOTH replacement lines and sibling.
    let with_sibling = "component Home\n  view\n    column\n      text \"Hello\"\n      text \"Sibling\"\n";
    let repaired_nl = complete_edit(
        with_sibling,
        "      text \"Hello\"\n",
        "      text \"One\"\n      text \"Two\"",
        false,
        false,
    );
    assert_eq!(
        repaired_nl,
        EditCompletion::Completed(
            "component Home\n  view\n    column\n      text \"One\"\n      text \"Two\"\n      text \"Sibling\"\n"
                .into()
        )
    );

    // 3. Trailing lone `\` escape inside an existing string retains untouched inline suffix (`id="hi"`).
    let with_attr = "component Home\n  view\n    text \"Hello\" id=\"hi\"\n";
    assert_eq!(
        complete_edit(with_attr, "Hello", "Wel\\", false, false),
        EditCompletion::Completed(
            "component Home\n  view\n    text \"Wel\" id=\"hi\"\n".into()
        )
    );

    // 4. Childless view `if` and `keep if` headers are pruned so `check_with_options` succeeds!
    for cond in ["if ready", "keep if ready"] {
        let partial = format!(
            "routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home()\n\ncomponent Home\n  state ready = true\n  view\n    column\n      text \"Hi\"\n      {cond}"
        );
        let completed = complete_write(&partial);
        assert!(
            check_with_options(
                &[("main.pr", &completed)],
                CheckOptions {
                    verify_edits: false,
                    ..CheckOptions::default()
                },
                "main"
            )
            .is_ok(),
            "completed prefix with childless `{cond}` must check clean:\n{completed}"
        );
    }

    // 5. Large replaceAll expansion exceeding MAX_SOURCE_BYTES is rejected cleanly before allocation.
    let huge_before = "a".repeat(65_536);
    let huge_new = "b".repeat(65_536);
    assert_eq!(
        complete_edit(&huge_before, "a", &huge_new, true, true),
        EditCompletion::Unmatched
    );
    assert_eq!(
        complete_edit(&huge_before, "a", &huge_new, true, false),
        EditCompletion::Unmatched
    );

    // 6. Batched replaceAll across 400 matches runs in linear time (bounded reads).
    let mut big = String::from("component Home\n  view\n    column\n");
    for _ in 0..400 {
        big.push_str("      text \"Hello\"\n");
    }
    let start = std::time::Instant::now();
    let EditCompletion::Completed(repaired_big) =
        complete_edit(&big, "text \"Hello\"", "text \"Wel", true, false)
    else {
        panic!("expected Completed for 400-match replaceAll");
    };
    let elapsed = start.elapsed();
    assert_eq!(repaired_big.matches("text \"Wel\"").count(), 400);
    assert!(read(&repaired_big).refusals.is_empty());
    assert!(
        elapsed.as_secs() < 2,
        "400-match batched replaceAll repair should stay fast (took {elapsed:?})"
    );
}

#[test]
fn complete_edits_round2_regressions_same_line_decimal_inline_suffix_comment_newline_brackets_kmp_and_max_bytes() {
    // 1. Preserve valid inline suffix (`id="hi"`) when trimming an incomplete attribute
    //    on the replacement prefix.
    let attr_before = "component Home\n  view\n    text \"Hello\" id=\"hi\"\n";
    assert_eq!(
        complete_edit(attr_before, "text \"Hello\"", "text \"New\" width=", false, false),
        EditCompletion::Completed("component Home\n  view\n    text \"New\" id=\"hi\"\n".into())
    );

    // 2. Same-line replaceAll with partial decimal (`12.`): keep `column`, `opacity=1`,
    //    and child `text "suffix"` with zero read refusals.
    let same_line = "component Home\n  view\n    column width=12 height=12 gap=12 opacity=1\n      text \"suffix\"\n";
    let EditCompletion::Completed(decimal_repaired) =
        complete_edit(same_line, "12", "12.", true, false)
    else {
        panic!("expected Completed for same-line decimal replaceAll");
    };
    assert!(
        decimal_repaired.contains("column opacity=1"),
        "expected column and untouched opacity=1 preserved:\n{decimal_repaired}"
    );
    assert!(
        decimal_repaired.contains("      text \"suffix\""),
        "expected child text preserved:\n{decimal_repaired}"
    );
    assert!(
        read(&decimal_repaired).refusals.is_empty(),
        "repaired same-line decimal must read clean:\n{decimal_repaired}"
    );

    // 3. Restoring consumed newline prevents `// note` from commenting out sibling and
    //    prevents trailing spaces from re-indenting sibling.
    let sib = "component Home\n  view\n    column\n      text \"Hello\"\n      text \"Sibling\"\n";
    assert_eq!(
        complete_edit(sib, "      text \"Hello\"\n", "      // note", false, false),
        EditCompletion::Completed(
            "component Home\n  view\n    column\n      // note\n      text \"Sibling\"\n".into()
        )
    );
    assert_eq!(
        complete_edit(sib, "      text \"Hello\"\n", "      text \"One\"\n  ", false, false),
        EditCompletion::Completed(
            "component Home\n  view\n    column\n      text \"One\"\n  \n      text \"Sibling\"\n"
                .into()
        )
    );

    // 4. Replacing closing bracket of a multi-line list keeps enclosing construct valid.
    let list_before = "component Home\n  state items = [\n    1,\n    2\n  ]\n  view\n    text \"Hi\"\n";
    let EditCompletion::Completed(list_after) =
        complete_edit(list_before, "2\n  ]", "3", false, false)
    else {
        panic!("expected Completed for multiline list edit");
    };
    assert!(
        read(&list_after).refusals.is_empty(),
        "multiline list streaming edit must not leave broken enclosing bracket:\n{list_after}"
    );

    // 5. Removing a single dangling line before a blank line preserves the blank line.
    let blank_before = "component Home\n  view\n    column\n      text \"Hello\"\n\n      text \"Sibling\"\n";
    assert_eq!(
        complete_edit(blank_before, "text \"Hello\"", "if true", false, false),
        EditCompletion::Completed(
            "component Home\n  view\n    column\n\n      text \"Sibling\"\n".into()
        )
    );

    // 6. Enforce MAX_SOURCE_BYTES even after lexical repair appends a closing quote.
    let mut padded = String::from("component Home\n  view\n    text \"A\"\n");
    let pad_needed = primer_compile::limits::MAX_SOURCE_BYTES - padded.len();
    padded.push_str(&" ".repeat(pad_needed));
    assert_eq!(padded.len(), primer_compile::limits::MAX_SOURCE_BYTES);
    assert_eq!(
        complete_edit(&padded, "text \"A\"", "text \"AA", false, false),
        EditCompletion::Unmatched
    );

    // 7. Linear-time KMP overlapping copy search and O(1) indexed same-line replaceAll.
    let kmp_before = "a".repeat(40_000);
    let kmp_new = "a".repeat(20_000);
    let t0 = std::time::Instant::now();
    assert_eq!(
        complete_edit(&kmp_before, "a", &kmp_new, true, false),
        EditCompletion::AlreadyApplied
    );
    assert!(
        t0.elapsed().as_secs() < 1,
        "KMP overlapping already-applied check must run in linear time (took {:?})",
        t0.elapsed()
    );

    let long_line = format!("component Home\n  view\n    text \"{}\"\n", "a".repeat(40_000));
    let t1 = std::time::Instant::now();
    let EditCompletion::Completed(long_after) =
        complete_edit(&long_line, "a", "b", true, false)
    else {
        panic!("expected Completed for long single-line replaceAll");
    };
    assert!(long_after.contains(&"b".repeat(40_000)));
    assert!(
        t1.elapsed().as_secs() < 1,
        "single-line replaceAll over 40k matches must run in linear time (took {:?})",
        t1.elapsed()
    );
}

#[test]
fn complete_edits_round3_regressions_empty_newline_midline_nl_brackets_parenthesized_attrs_zero_width_and_write_limit() {
    // 1. Empty streaming replacement for mid-line newline-terminated `old` preserves sibling B.
    let sib_ab = "component Home\n  view\n    column\n      text \"A\"\n      text \"B\"\n";
    let EditCompletion::Completed(ab_after) =
        complete_edit(sib_ab, "text \"A\"\n", "", false, false)
    else {
        panic!("expected Completed");
    };
    assert!(
        ab_after.contains("      text \"B\""),
        "sibling B must be preserved when old excludes leading indent:\n{ab_after}"
    );
    assert!(read(&ab_after).refusals.is_empty(), "{ab_after}");

    // 2. Newly inserted `\n` before mid-line inline suffix does not leave dangling ` id="hi"`.
    let inline_nl = "component Home\n  view\n    text \"Hello\" id=\"hi\"\n";
    let EditCompletion::Completed(inline_nl_after) =
        complete_edit(inline_nl, "text \"Hello\"", "text \"New\"\n", false, false)
    else {
        panic!("expected Completed");
    };
    assert!(
        read(&inline_nl_after).refusals.is_empty(),
        "mid-line inserted newline must not leave unreadable inline suffix:\n{inline_nl_after}"
    );

    // 3. Incomplete decimal inside existing multiline list detects refusal on closing `]`
    //    and preserves readable balanced source.
    let list_before = "component Home\n  state items = [\n    1,\n    2\n  ]\n  view\n    text \"Hi\"\n";
    let EditCompletion::Completed(list_dec) =
        complete_edit(list_before, "2", "3.", false, false)
    else {
        panic!("expected Completed");
    };
    assert!(
        read(&list_dec).refusals.is_empty(),
        "incomplete value inside multiline bracket must not return unreadable splice:\n{list_dec}"
    );

    // 4. Dangling `if ready` followed by trailing whitespace or comment before sibling is pruned.
    let if_sib = "component Home\n  state ready = true\n  view\n    column\n      text \"A\"\n      text \"B\"\n";
    for partial_new in ["if ready\n        ", "if ready\n      // note"] {
        let EditCompletion::Completed(pruned) =
            complete_edit(if_sib, "text \"A\"", partial_new, false, false)
        else {
            panic!("expected Completed");
        };
        assert!(
            !pruned.contains("if ready"),
            "childless `if ready` with trailing spaces/comment must be pruned:\n{pruned}"
        );
        assert!(pruned.contains("text \"B\""), "{pruned}");
    }

    // 5. Cut inside parenthesized attribute expression preserves untouched attributes.
    let paren_attr = "component Home\n  view\n    column width=(12 + 3) height=20 opacity=1\n      text \"child\"\n";
    let EditCompletion::Completed(paren_after) =
        complete_edit(paren_attr, "12", "12.", false, false)
    else {
        panic!("expected Completed");
    };
    assert!(
        paren_after.contains("column height=20 opacity=1"),
        "untouched attributes outside parenthesized expression must be preserved:\n{paren_after}"
    );
    assert!(read(&paren_after).refusals.is_empty(), "{paren_after}");

    // 6. Zero-width cuts (`12` -> `""`) in same-line replaceAll excise broken `attr=` tokens
    //    and preserve `column`, `opacity=1`, and child text.
    let zero_cut = "component Home\n  view\n    column width=12 height=12 opacity=1\n      text \"child\"\n";
    let EditCompletion::Completed(zero_after) =
        complete_edit(zero_cut, "12", "", true, false)
    else {
        panic!("expected Completed");
    };
    assert!(
        zero_after.contains("column opacity=1"),
        "zero-width cuts must excise broken width=/height= attributes:\n{zero_after}"
    );
    assert!(zero_after.contains("      text \"child\""), "{zero_after}");
    assert!(read(&zero_after).refusals.is_empty(), "{zero_after}");

    // 7. Linear-time whitespace replaceAll (6,000 matches) and merged-token excision.
    let ws_before = format!("component Home\n  view\n    text \"{}\"\n", "a".repeat(6_000));
    let t0 = std::time::Instant::now();
    let EditCompletion::Completed(ws_after) =
        complete_edit(&ws_before, "a", " ", true, false)
    else {
        panic!("expected Completed");
    };
    assert!(ws_after.contains(&" ".repeat(6_000)));
    assert!(t0.elapsed().as_millis() < 500, "took {:?}", t0.elapsed());

    // 8. `complete_write` enforces MAX_SOURCE_BYTES even when closing a trailing quote.
    let prefix = "component Home\n  view\n    column\n      text \"ok\"\n";
    let tail = "      text \"";
    let filler_len = primer_compile::limits::MAX_SOURCE_BYTES - prefix.len() - tail.len();
    let mut exact = String::with_capacity(primer_compile::limits::MAX_SOURCE_BYTES);
    exact.push_str(prefix);
    exact.push_str(tail);
    exact.push_str(&"x".repeat(filler_len));
    assert_eq!(exact.len(), primer_compile::limits::MAX_SOURCE_BYTES);
    let completed = complete_write(&exact);
    assert!(
        completed.len() <= primer_compile::limits::MAX_SOURCE_BYTES,
        "complete_write must never exceed MAX_SOURCE_BYTES (got {})",
        completed.len()
    );
    assert!(read(&completed).refusals.is_empty(), "bounded write must read clean");
}

#[test]
fn complete_edits_round4_regressions_zero_width_line_delete_enclosing_indent_unbalanced_attrs_space_sep_and_oversized_fallback() {
    // 1. Zero-width deletion of `"    column\n"` above an indented child must NEVER
    //    consume the child or emit an unreadable file.
    let col_child = "component Home\n  view\n    column\n      text \"Child\"\n";
    let EditCompletion::Completed(col_after) =
        complete_edit(col_child, "    column\n", "", false, false)
    else {
        panic!("expected Completed");
    };
    assert!(col_after.contains("text \"Child\""), "child must survive:\n{col_after}");
    assert!(read(&col_after).refusals.is_empty(), "{col_after}");

    // 2. Pruning a broken value under an indentation-based header (`state number =\n    12`)
    //    must not return a file with a new `syntax.nothing_beneath` refusal.
    let indented_state = "component Home\n  state number =\n    12\n  view\n    text \"Hi\"\n";
    let EditCompletion::Completed(state_after) =
        complete_edit(indented_state, "12", "3.", false, false)
    else {
        panic!("expected Completed");
    };
    assert!(read(&state_after).refusals.is_empty(), "{state_after}");

    // 3. Unbalanced same-line replaceAll (`12` -> `(`) preserves untouched `opacity=1`.
    let unbalanced = "component Home\n  view\n    column width=12 height=12 opacity=1\n      text \"child\"\n";
    let EditCompletion::Completed(unbal_after) =
        complete_edit(unbalanced, "12", "(", true, false)
    else {
        panic!("expected Completed");
    };
    assert!(
        unbal_after.contains("column opacity=1"),
        "untouched opacity=1 must survive unbalanced replaceAll:\n{unbal_after}"
    );
    assert!(read(&unbal_after).refusals.is_empty(), "{unbal_after}");

    // 4. Restoring consumed horizontal separator (`"width=12 "` -> `"width=16"`) keeps
    //    both untouched trailing attributes (`height=20 opacity=1`).
    let space_sep = "component Home\n  view\n    column width=12 height=20 opacity=1\n";
    assert_eq!(
        complete_edit(space_sep, "width=12 ", "width=16", false, false),
        EditCompletion::Completed(
            "component Home\n  view\n    column width=16 height=20 opacity=1\n".into()
        )
    );

    // 5. Oversized base input (`MAX_SOURCE_BYTES + 1`) is rejected up front even if
    //    shrinking partial replacement falls back to `contents`.
    let mut oversized = String::from("component Home\n  state items = [\n    1,\n    2\n  ]\n  view\n    text \"Hi\"\n");
    let pad = primer_compile::limits::MAX_SOURCE_BYTES + 1 - oversized.len();
    oversized.push_str(&" ".repeat(pad));
    assert_eq!(oversized.len(), primer_compile::limits::MAX_SOURCE_BYTES + 1);
    assert_eq!(
        complete_edit(&oversized, "2\n  ]", "3.", false, false),
        EditCompletion::Unmatched
    );

    // 6. Monotonic sweep over many multiline lists + many matches stays strictly linear.
    let mut many_lists = String::from("component Home\n");
    for i in 0..2_000 {
        many_lists.push_str(&format!("  state l{i} = [\n    1,\n    2\n  ]\n"));
    }
    many_lists.push_str(&format!("  view\n    text \"{}\"\n", "a".repeat(20_000)));
    let t0 = std::time::Instant::now();
    let EditCompletion::Completed(_) = complete_edit(&many_lists, "a", "b", true, false) else {
        panic!("expected Completed");
    };
    assert!(t0.elapsed().as_secs() < 1, "monotonic sweep took {:?}", t0.elapsed());
}




