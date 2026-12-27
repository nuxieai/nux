//! Hand-written oracle tests for top-level `goal "<event>" within <duration>`
//! checking and plan emission (UNIV-7250, UNIV-7721).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{Header, check, compile, compile_with_server};
use primer_plan::Goal;

const HEADER: Header<'static> = Header { app: "app", experience: "goal", version: 1 };

fn app_with_top(top: &str) -> String {
    format!(
        "\
use app_opened from \"nux/app\"
{top}
component App
  on app_opened
    begin
  action begin
    exit
"
    )
}

fn refuse_ids(files: &[(&str, &str)]) -> Vec<&'static str> {
    let err = check(files, "main").expect_err("expected program to be refused");
    err.refusals.iter().map(|r| r.id).collect()
}

#[test]
fn goal_line_compiles_into_plan() {
    let main = app_with_top("goal \"$purchase_completed\" within 14d\n");
    let plan = compile(&[("main.pr", &main)], "main", &HEADER).expect("compiles");
    assert_eq!(plan.tables().goal(), Some(Goal { event: "$purchase_completed", within_ms: 1_209_600_000 }));
}

#[test]
fn goal_line_absent_yields_none() {
    let main = app_with_top("");
    let plan = compile(&[("main.pr", &main)], "main", &HEADER).expect("compiles");
    assert_eq!(plan.tables().goal(), None);
}

#[test]
fn goal_line_accepts_whole_minute_bounds() {
    for (dur, expected_ms) in [
        ("60s", 60_000_i64),
        ("1m", 60_000_i64),
        ("15m", 900_000_i64),
        ("24h", 86_400_000_i64),
        ("90d", 7_776_000_000_i64),
    ] {
        let main = app_with_top(&format!("goal \"upgraded\" within {dur}\n"));
        let plan = compile(&[("main.pr", &main)], "main", &HEADER).unwrap_or_else(|e| panic!("{dur} should compile: {e:?}"));
        assert_eq!(plan.tables().goal(), Some(Goal { event: "upgraded", within_ms: expected_ms }), "{dur}");
    }
}

#[test]
fn second_goal_line_refuses() {
    let main = app_with_top("goal \"$purchase_completed\" within 14d\ngoal \"trial_started\" within 7d\n");
    assert_eq!(refuse_ids(&[("main.pr", &main)]), vec!["goal.place"]);
}

#[test]
fn goal_line_in_non_root_file_refuses() {
    let main = "\
use Card from \"card\"
use app_opened from \"nux/app\"

routes nav
  home \"/\"

component App
  on app_opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Card()
";
    let card = "\
goal \"$purchase_completed\" within 14d

component Card
  view
    text \"Hi\"
";
    assert_eq!(refuse_ids(&[("main.pr", main), ("card.pr", card)]), vec!["goal.place"]);
}

#[test]
fn goal_line_inside_component_refuses() {
    let main = "\
use app_opened from \"nux/app\"

component App
  goal \"$purchase_completed\" within 14d
  on app_opened
    begin
  action begin
    exit
";
    assert_eq!(refuse_ids(&[("main.pr", main)]), vec!["goal.place"]);
}

#[test]
fn goal_line_in_test_file_refuses() {
    let main = app_with_top("");
    let test = "\
goal \"$purchase_completed\" within 14d

test \"runs\"
  event app_opened
  expect ended
";
    assert_eq!(refuse_ids(&[("main.pr", &main), ("main.test.pr", test)]), vec!["goal.place"]);
}

#[test]
fn goal_segment_spellings_refuse() {
    for line in [
        "goal segment \"pro\" within 14d\n",
        "goal segment=\"pro\" within 14d\n",
        "goal in_segment(\"pro\") within 14d\n",
        "goal(\"purchased\", segment=\"pro\", within=14d)\n",
    ] {
        let main = app_with_top(line);
        assert_eq!(refuse_ids(&[("main.pr", &main)]), vec!["goal.segment"], "{line}");
    }

    let action_segment = "\
use app_opened from \"nux/app\"

component App
  on app_opened
    begin
  action begin
    goal(\"purchased\", segment=\"pro\", within=14d)
    exit
";
    assert_eq!(refuse_ids(&[("main.pr", action_segment)]), vec!["goal.segment"]);
}

#[test]
fn goal_missing_within_refuses() {
    for line in [
        "goal \"$purchase_completed\"\n",
        "goal \"$purchase_completed\" 14d\n",
        "goal \"$purchase_completed\" within\n",
        "goal \"$purchase_completed\" within=14d\n",
    ] {
        let main = app_with_top(line);
        assert_eq!(refuse_ids(&[("main.pr", &main)]), vec!["goal.within"], "{line}");
    }
}

#[test]
fn goal_zero_negative_or_over_90d_refuses() {
    for line in [
        "goal \"$purchase_completed\" within 0d\n",
        "goal \"$purchase_completed\" within 0m\n",
        "goal \"$purchase_completed\" within -1d\n",
        "goal \"$purchase_completed\" within 91d\n",
        "goal \"$purchase_completed\" within 2161h\n",
    ] {
        let main = app_with_top(line);
        assert_eq!(refuse_ids(&[("main.pr", &main)]), vec!["goal.limit"], "{line}");
    }
}

#[test]
fn goal_sub_minute_limit_refuses() {
    for line in [
        "goal \"$purchase_completed\" within 30s\n",
        "goal \"$purchase_completed\" within 90s\n",
        "goal \"$purchase_completed\" within 500ms\n",
        "goal \"$purchase_completed\" within 1.5s\n",
    ] {
        let main = app_with_top(line);
        assert_eq!(refuse_ids(&[("main.pr", &main)]), vec!["goal.minute"], "{line}");
    }
}

#[test]
fn goal_system_events_refuse() {
    for event in ["$experience_started", "$experiment_exposure", "$journey_leg_started", "$journey_leg_completed"] {
        let main = app_with_top(&format!("goal \"{event}\" within 14d\n"));
        assert_eq!(refuse_ids(&[("main.pr", &main)]), vec!["goal.system_event"], "{event}");
    }
}

#[test]
fn goal_empty_event_refuses() {
    let main = app_with_top("goal \"\" within 14d\n");
    assert_eq!(refuse_ids(&[("main.pr", &main)]), vec!["goal.event"]);
}

#[test]
fn goal_event_matches_persisted_policy_contract() {
    // 128 UTF-16 code units is the persisted ExperiencePolicySchema boundary.
    let exact_max = "a".repeat(128);
    let main = app_with_top(&format!("goal \"{exact_max}\" within 14d\n"));
    let plan = compile(&[("main.pr", &main)], "main", &HEADER).expect("128-char goal compiles");
    assert_eq!(
        plan.tables().goal(),
        Some(Goal { event: exact_max.as_str(), within_ms: 1_209_600_000 })
    );

    // 129 ASCII chars and 129 UTF-16 code units (64 astral chars + 'a') refuse.
    let over_ascii = "a".repeat(129);
    let over_utf16 = format!("{}a", "🎉".repeat(64));
    for bad in [over_ascii.as_str(), over_utf16.as_str(), "   ", " upgraded", "upgraded ", "\u{FEFF}upgraded"] {
        let main = app_with_top(&format!("goal \"{bad}\" within 14d\n"));
        assert_eq!(refuse_ids(&[("main.pr", &main)]), vec!["goal.event"], "{bad:?}");
    }

    // Unsupported `$`-prefixed system events refuse at compile time instead of failing at publish.
    for bad_sys in ["$unknown_system_event", "$custom_goal"] {
        let main = app_with_top(&format!("goal \"{bad_sys}\" within 14d\n"));
        assert_eq!(refuse_ids(&[("main.pr", &main)]), vec!["goal.system_event"], "{bad_sys}");
    }
}

#[test]
fn removed_nuxie_goals_library_and_call_refuse() {
    let with_use = "\
use app_opened from \"nux/app\"
use goal from \"nuxie/goals\"

component App
  on app_opened
    begin
  action begin
    goal(\"purchased\", event=\"$purchase_completed\", within=14d)
    exit
";
    assert_eq!(refuse_ids(&[("main.pr", with_use)]), vec!["goal.removed"]);

    let bare_call = "\
use app_opened from \"nux/app\"

component App
  on app_opened
    begin
  action begin
    goal(\"purchased\", event=\"$purchase_completed\", within=14d)
    exit
";
    assert_eq!(refuse_ids(&[("main.pr", bare_call)]), vec!["goal.removed"]);
}

#[test]
fn goal_line_with_server_steps_emits_goal_only_on_experience_plan() {
    let main = "\
use app_opened from \"nux/app\"
use track from \"nuxie/person\"

goal \"$purchase_completed\" within 14d

send notify_signup()  needs server
  track(\"signed_up\")

component App
  on app_opened
    begin
  action begin
    notify_signup()
    exit
";
    let (plan, server, _) = compile_with_server(&[("main.pr", main)], "main", &HEADER).expect("compiles with server steps");
    assert_eq!(plan.tables().goal(), Some(Goal { event: "$purchase_completed", within_ms: 1_209_600_000 }));
    let server = server.expect("server program emitted");
    assert_eq!(server.tables().goal(), None, "server program must not carry Experience goal");
}

#[test]
fn sub_millisecond_goal_duration_refuses_with_goal_limit() {
    let main = "\
use app_opened from \"nux/app\"

goal \"purchase\" within 0.0000000001s

component App
  on app_opened
    begin
  action begin
    exit
";
    assert_eq!(refuse_ids(&[("main.pr", main)]), vec!["goal.limit"]);
}
