//! The tests of a test file, compiled beside the plan
//! (`compile_with_tests`): Stillwater's tests (`main.test.pr`) as the
//! source writes them, each step with nothing left to resolve; the clock
//! and the `given`s a test folds; and damaged test blocks, which never
//! panic the compiler and stay inside its work budget.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::limits::{MAX_NAME_BYTES, MAX_REFUSALS};
use primer_compile::refusals::{self, Refused};
use primer_compile::{
    Act, Compare, CompiledTest, Conversion, Header, HostRow, ReadIs, ReadPart, ReplyParts, RootRow, Typed, check, compile, compile_with_tests, emit_tests_with_work,
};
use primer_plan::{Place, Plan, Value};

const HEADER: Header<'static> = Header { app: "app", experience: "stillwater", version: 1 };

/// Stillwater's test file.
const TESTS: &str = include_str!("../fixtures/stillwater/main.test.pr");

const STILLWATER: [(&str, &str); 6] = [
    ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
    ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
    ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
    ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
    ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
    ("main.test.pr", TESTS),
];

/// A program and its tests: `main.pr` and its test file, `main.test.pr`.
struct Tested {
    main: String,
    tests: String,
}

impl Tested {
    fn new(main: impl Into<String>, tests: impl Into<String>) -> Self {
        Self { main: main.into(), tests: tests.into() }
    }

    /// The two files, as the compiler is handed them.
    fn files(&self) -> [(&str, &str); 2] {
        [("main.pr", self.main.as_str()), ("main.test.pr", self.tests.as_str())]
    }

    /// The line of the test file that `text` starts on, from 1.
    fn line_of(&self, text: &str) -> usize {
        self.tests[..self.tests.find(text).expect("the text is in the tests")].matches('\n').count() + 1
    }
}

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

fn stillwater() -> (Plan, Vec<CompiledTest>) {
    let (plan, tests) = compile_with_tests(&STILLWATER, "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    carried_within_limits(&tests);
    (plan, tests)
}

/// Every value a compiled step carries is inside the plan's value limits,
/// which the machine admits an event's values by.
fn carried_within_limits(tests: &[CompiledTest]) {
    for test in tests {
        for step in &test.steps {
            let values: Vec<&Value> = match &step.act {
                Act::Given { value, .. } => vec![value],
                Act::Reply { reply: ReplyParts::Fields(fields), .. } => fields.iter().collect(),
                Act::Reply { reply: ReplyParts::One(value), .. } => vec![value],
                Act::Reply { reply: ReplyParts::Written(_), .. } => Vec::new(),
                Act::ClockTo(_)
                | Act::Fail { .. }
                | Act::ExpectAsked { .. }
                | Act::ExpectRead { .. }
                | Act::ExpectConstantRead { .. }
                | Act::ClockBy(_)
                | Act::Wait(_)
                | Act::Event { .. }
                | Act::Tap { .. }
                | Act::TapTwice(_)
                | Act::Press(_)
                | Act::PressKey(_)
                | Act::Focus(_)
                | Act::Blur(_)
                | Act::Type { .. }
                | Act::Slide { .. }
                | Act::Select { .. }
                | Act::Provide(_)
                | Act::AppCloses
                | Act::AppOpens
                | Act::Offline
                | Act::Online
                | Act::Size { .. }
                | Act::Scheme { .. }
                | Act::Motion { .. }
                | Act::TextSize(_)
                | Act::On(_)
                | Act::ExpectRoute(_)
                | Act::ExpectEntry(_)
                | Act::Swipe
                | Act::SwipeBack
                | Act::SwipeElement { .. }
                | Act::Flick { .. }
                | Act::Scroll { .. }
                | Act::ScrollTo { .. }
                | Act::Drag { .. }
                | Act::PullSheet { .. }
                | Act::Back
                | Act::Navigate { .. }
                | Act::ExpectOwed(_)
                | Act::ExpectHeld(_)
                | Act::ExpectEnded
                | Act::ExpectText { .. }
                | Act::ExpectHas(_)
                | Act::ExpectMissing(_)
                | Act::ExpectFocused(_)
                | Act::ExpectSavedIs { .. }
                | Act::ExpectNotSent { .. }
                | Act::ExpectNotCalled { .. }
                | Act::ExpectHaptic { .. }
                | Act::ExpectNotHaptic { .. }
                | Act::ExpectStatusBar(_)
                | Act::ExpectHomeBar(_) => Vec::new(),
                Act::ExpectState { value, empty, .. } => core::iter::once(value).chain(empty).collect(),
                Act::ExpectStateIs { empty, .. } => empty.iter().collect(),
                // A constant's value is worked out when the test is compiled;
                // both sides of the comparison are carried.
                Act::ExpectConstant { found, expected, .. } => vec![found, expected],
                Act::ExpectSaved { value, .. } => vec![value],
                // A value as written is measured as written when it is
                // compiled, and has no value until the step runs.
                Act::ExpectSent { fields, .. } => fields
                    .iter()
                    .filter_map(|field| match &field.value {
                        Compare::Written(value) => Some(value),
                        Compare::Answer(read) => Some(&read.empty),
                        Compare::Stated(_) => None,
                    })
                    .collect(),
                Act::ExpectCalled { fields, .. } => fields
                    .iter()
                    .filter_map(|field| match &field.value {
                        Compare::Written(value) => Some(value),
                        Compare::Answer(read) => Some(&read.empty),
                        Compare::Stated(_) => None,
                    })
                    .collect(),
            };
            assert!(values.iter().all(|value| value.within_limits()), "{}: {:?}", test.name, step.act);
        }
        assert!(test.answers.iter().all(|answered| answered.value.within_limits()), "{}: {:?}", test.name, test.answers);
    }
}

/// A step as text, every row named by the plan's name for it, so the
/// oracle below is written in the source's words.
fn shown(plan: &Plan, act: &Act) -> String {
    let t = plan.tables();
    let string = |id| t.string(id).unwrap_or("?").to_string();
    match act {
        Act::Given { row: HostRow::Fact(fact), value } => format!("given fact {} = {value:?}", string(t.facts[fact.0 as usize].name)),
        Act::Given { row: HostRow::Resource(resource), value } => {
            format!("given resource {} = {value:?}", string(t.resources[resource.0 as usize].name))
        }
        Act::Given { row: HostRow::Read(read), value } => format!("given read {} = {value:?}", string(t.reads[read.0 as usize].name)),
        Act::ClockTo(at) => format!("clock to {at}"),
        Act::ClockBy(length) => format!("clock by {length}"),
        Act::Event { name, side, fields } if fields.is_empty() => format!("event {name} on {side:?}"),
        Act::Event { name, side, fields } => format!("event {name} on {side:?} with {fields:?}"),
        Act::Wait(ms) => format!("wait {ms}ms"),
        Act::Tap(element) => format!("tap {}", element_shown(plan, element)),
        Act::TapTwice(element) => format!("tap {} twice", element_shown(plan, element)),
        Act::Press(element) => format!("press {}", element_shown(plan, element)),
        Act::PressKey(key) => format!("press key {key:?}"),
        Act::Focus(element) => format!("focus {}", element_shown(plan, element)),
        Act::Blur(element) => format!("blur {}", element_shown(plan, element)),
        Act::Type { element, typed: Typed::Text(text) } => format!("type {} {text:?}", element_shown(plan, element)),
        Act::Type { element, typed: Typed::Enter } => format!("type {} key Enter", element_shown(plan, element)),
        Act::Slide { element, value } => format!("slide {} {value}", element_shown(plan, element)),
        Act::Select { element, value } => format!("select {} {value:?}", element_shown(plan, element)),
        Act::ExpectText { element, words } => format!("expect text {} == {words:?}", element_shown(plan, element)),
        Act::ExpectHas(element) => format!("expect has {}", element_shown(plan, element)),
        Act::ExpectMissing(element) => format!("expect missing {}", element_shown(plan, element)),
        Act::ExpectFocused(Some(element)) => format!("expect focused {}", element_shown(plan, element)),
        Act::ExpectFocused(None) => "expect focused none".to_string(),
        Act::Provide(caps) => format!("provide {}", caps.join(", ")),
        Act::AppCloses => "app closes".to_string(),
        Act::AppOpens => "app opens".to_string(),
        Act::Offline => "offline".to_string(),
        Act::Online => "online".to_string(),
        Act::Size { width, height } => format!("size {width}x{height}"),
        Act::Scheme { dark: true } => "prefer dark".to_string(),
        Act::Scheme { dark: false } => "prefer light".to_string(),
        Act::Motion { reduce: true } => "prefer reduce".to_string(),
        Act::Motion { reduce: false } => "prefer no-preference".to_string(),
        Act::TextSize(size) => format!("text-size {size}"),
        Act::On(device) => format!("on {device}"),
        Act::Reply { ext, reply } => format!("{} answers {reply:?}", string(t.externs[ext.0 as usize].name)),
        Act::Fail { ext, code, reason, message } => format!("{} fails {code} {reason:?} {message:?}", string(t.externs[ext.0 as usize].name)),
        Act::ExpectAsked { name, failed, not, .. } => {
            let not = if *not { "not " } else { "" };
            let asked = if *failed { "failed" } else { "pending" };
            format!("expect state {not}{asked}({name})")
        }
        Act::ExpectRead { name, is, not, .. } => {
            let not = if *not { "not " } else { "" };
            let asked = match is {
                ReadIs::Pending => "pending",
                ReadIs::Failed => "failed",
                ReadIs::Current => "current",
            };
            format!("expect state {not}{asked}({name})")
        }
        Act::ExpectConstantRead { name, is, not } => {
            let not = if *not { "not " } else { "" };
            let asked = match is {
                ReadIs::Pending => "pending",
                ReadIs::Failed => "failed",
                ReadIs::Current => "current",
            };
            format!("expect state {not}{asked}({name}) of a constant")
        }
        Act::ExpectConstant { name, path, equal, found, expected, .. } => {
            let mark = if *equal { "==" } else { "!=" };
            format!("expect state constant {name} {path:?} {mark} {expected:?}, found {found:?}")
        }
        Act::ExpectRoute(None) => "expect route none".to_string(),
        Act::ExpectRoute(Some(route)) => format!("expect route {}", string(t.routes[route.0 as usize].name)),
        Act::ExpectEntry(None) => "expect route none".to_string(),
        Act::ExpectEntry(Some(route)) => format!("expect route {}", string(t.stack_routes[route.0 as usize].name)),
        Act::Swipe => "swipe".to_string(),
        Act::SwipeBack => "swipe back".to_string(),
        Act::SwipeElement { element, direction, share } => {
            format!("swipe {} {} {share}", element_shown(plan, element), direction.word())
        }
        Act::Flick { element, direction } => format!("flick {} {}", element_shown(plan, element), direction.word()),
        Act::Scroll { element, x, y } => format!("scroll {} by {x} {y}", element_shown(plan, element)),
        Act::ScrollTo { element, target } => format!("scroll {} to {target}", element_shown(plan, element)),
        Act::Drag { element, x, y } => format!("drag {} by {x} {y}", element_shown(plan, element)),
        Act::PullSheet { x, y } => format!("pull sheet by {x} {y}"),
        Act::Back => "back".to_string(),
        Act::Navigate { address, refused: false } => format!("navigate {address:?}"),
        Act::Navigate { address, refused: true } => format!("navigate {address:?} refused"),
        Act::ExpectOwed(action) => format!("expect owed {}", string(t.actions[action.0 as usize].name)),
        Act::ExpectHeld(place) => format!("expect held {place:?}"),
        Act::ExpectEnded => "expect ended".to_string(),
        Act::ExpectState { read, equal, value, .. } => {
            let mark = if *equal { "==" } else { "!=" };
            format!("expect state {:?} {} {:?} {mark} {value:?}", read.row, read.name, read.path)
        }
        Act::ExpectStateIs { read, variant, .. } => {
            format!("expect state {:?} {} {:?} is {variant}", read.row, read.name, read.path)
        }
        Act::ExpectSaved { slot, name, equal, value, .. } => {
            let mark = if *equal { "==" } else { "!=" };
            format!("expect saved {slot:?} {name} {mark} {value:?}")
        }
        Act::ExpectSavedIs { slot, name, variant, .. } => {
            format!("expect saved {slot:?} {name} is {variant}")
        }
        Act::ExpectSent { send, fields, .. } => {
            let fields: Vec<String> = fields.iter().map(|field| format!("{} = {:?}", [field.parameter.clone()].iter().chain(&field.path).cloned().collect::<Vec<_>>().join("."), field.value)).collect();
            format!("expect sent {} {}", string(t.externs[send.0 as usize].name), fields.join(" "))
        }
        Act::ExpectNotSent { send, .. } => format!("expect not sent {}", string(t.externs[send.0 as usize].name)),
        Act::ExpectCalled { ext, fields, .. } => {
            let fields: Vec<String> = fields
                .iter()
                .map(|field| {
                    let named = [field.parameter.clone()].iter().chain(&field.path).cloned().collect::<Vec<_>>().join(".");
                    match &field.value {
                        Compare::Written(value) => format!("{named} = {value:?}"),
                        Compare::Answer(read) => format!("{named} = {} {:?} {:?} {:?}", read.spelled, read.row, read.key, read.path),
                        Compare::Stated(stated) => format!("{named} = {:?} {:?}", stated.plain, stated.rows),
                    }
                })
                .collect();
            format!("expect called {} {}", string(t.externs[ext.0 as usize].name), fields.join(" "))
        }
        Act::ExpectNotCalled { ext, .. } => format!("expect not called {}", string(t.externs[ext.0 as usize].name)),
        Act::ExpectHaptic { preset, intensity } => match intensity {
            Some(intensity) => format!("expect haptic {preset:?} intensity={intensity}"),
            None => format!("expect haptic {preset:?}"),
        },
        Act::ExpectNotHaptic { preset } => match preset {
            Some(preset) => format!("expect not haptic {preset:?}"),
            None => "expect not haptic".to_string(),
        },
        Act::ExpectStatusBar(value) => format!("expect status-bar {:?}", value.as_str()),
        Act::ExpectHomeBar(value) => format!("expect home-bar {:?}", value.as_str()),
    }
}

/// An element a step names, as text: its `id`, then each Screen whose view
/// has it, by the plan's name.
fn element_shown(plan: &Plan, element: &primer_compile::Element) -> String {
    let t = plan.tables();
    let screens: Vec<String> = element.on.iter().map(|on| t.string(t.components[on.component.0 as usize].name).unwrap_or("?").to_string()).collect();
    format!("{} on {}", element.id, screens.join(" "))
}

/// The line of `main.test.pr` a step is written on, trimmed.
fn line_of(span: primer_compile::syntax::Span) -> &'static str {
    TESTS.lines().nth(span.start.line as usize - 1).unwrap_or("").trim()
}

/// Stillwater's seventeen tests, compiled: each step as the source writes it,
/// the clock in milliseconds from midnight of day zero, and the
/// `next 18:00` and `next 20:00` rows the test's host works out.
#[test]
fn stillwater_s_tests_compile_to_their_steps() {
    let (plan, tests) = stillwater();
    let t = plan.tables();
    let names: Vec<&str> = tests.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "the offer waits for her to come back",
            "an offer nobody came back for is given up",
            "she already paid on her tablet",
            "she buys the plan chosen when the paywall opens",
            "a purchase that does not go through says so",
            "a busy buy button takes no press",
            "the trial's terms open and close",
            "the evening offer joins the plans while she looks",
            "the evening offer leaves when it ends",
            "an offer missed while she was away is skipped",
            "an offer she comes back to in time leaves at 20:00",
            "a paywall first opened after 18:00 has no offer tonight",
            "a new person with no plan yet sees the paywall",
            "the paywall waits for her answers",
            "someone who paid is shown nothing, though her answers come late",
            "the paywall waits for the store's answer",
            "the start still decides when the store fails"
        ]
    );
    for test in &tests {
        let times: Vec<(String, u8, u8)> =
            test.times.iter().map(|time| (t.string(t.resources[time.row.0 as usize].name).unwrap().to_string(), time.hour, time.minute)).collect();
        assert_eq!(times, [("next 18:00".to_string(), 18, 0), ("next 20:00".to_string(), 20, 0)]);
    }
    let paywall_tap = "tap close on Paywall Offer Thanks Done".to_string();
    let steps = |index: usize| -> Vec<String> { tests[index].steps.iter().map(|step| shown(&plan, &step.act)).collect() };
    assert_eq!(
        steps(0),
        [
            format!("clock to {}", 9 * HOUR),
            format!("event onboarding_completed on {:?}", Place::Client),
            format!("expect text title on Paywall == {:?}", "Ten quiet minutes,\nevery day."),
            paywall_tap.clone(),
            "app closes".to_string(),
            format!("clock to {}", 18 * HOUR),
            "expect route none".to_string(),
            // Her ending went to the server as the paywall closed: no
            // Experience is open on her device.
            format!("expect held {:?}", Place::Server),
            format!("clock to {}", 20 * HOUR),
            "app opens".to_string(),
            "expect route offer".to_string(),
            format!("expect text buy on Paywall Offer == {:?}", "Claim the offer"),
        ]
    );
    assert_eq!(
        steps(1),
        [
            format!("clock to {}", 9 * HOUR),
            format!("event onboarding_completed on {:?}", Place::Client),
            paywall_tap,
            "app closes".to_string(),
            format!("clock by {}", 2 * DAY),
            "app opens".to_string(),
            "expect route none".to_string(),
            "expect ended".to_string(),
        ]
    );
    // What a read starts with is what the host answers it from the start,
    // never a step: her plan, her access and her purchase on the tablet are
    // no steps.
    assert_eq!(
        steps(2),
        [
            format!("event onboarding_completed on {:?}", Place::Client),
            "expect route thanks".to_string(),
            format!("expect text close on Paywall Offer Thanks Done == {:?}", "Done"),
        ]
    );
    // Each step keeps the line it is written on.
    let lines: Vec<&str> = tests[2].steps.iter().map(|step| line_of(step.span)).collect();
    assert_eq!(
        lines,
        ["event onboarding_completed", "expect route thanks", "expect text \"close\" == \"Done\""]
    );
}

/// The tests change nothing in the plan: `compile` writes the same one.
#[test]
fn the_tests_leave_the_plan_as_compile_writes_it() {
    let (plan, _) = stillwater();
    let alone = compile(&STILLWATER, "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert_eq!(plan.dump(), alone.dump());
}

/// A root which reads `owned`, a map the app answers, and has a task due
/// at the next 18:00, with one test of `steps`.
fn one_test(steps: &str) -> Tested {
    let main = format!(
        "\
routes nav
  home \"/\"

event client started()

resource owned: map(enum<\"annual\", \"monthly\", \"yearly\">, boolean)  needs client

component App
  state due = false
  on started
    open
  action open
    if not owned[\"annual\"]
      due = true
      nav = push(nav, path(\"home\"))
  action leave
    exit
  task evening  when due
    after(next 18:00, leave)
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      button id=\"close\" press=close
        text \"Close\"
"
    );
    Tested::new(main, format!("test \"t\"\n{steps}"))
}

fn acts(source: &Tested) -> Vec<Act> {
    let (_, tests) = compile_with_tests(&source.files(), "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    carried_within_limits(&tests);
    tests.into_iter().next().expect("one test").steps.into_iter().map(|step| step.act).collect()
}

/// `clock to` moves to the next moment the clock shows that time, at or
/// after now: the same time stays, an earlier one is the next day.
#[test]
fn the_clock_moves_on_to_the_next_time_it_shows() {
    let moments: Vec<Act> = acts(&one_test("  clock to 09:00\n  clock to 09:00\n  clock to 08:30\n  clock +90s\n  clock to 08:30\n"));
    assert_eq!(
        moments,
        [Act::ClockTo(9 * HOUR), Act::ClockTo(9 * HOUR), Act::ClockTo(DAY + 8 * HOUR + HOUR / 2), Act::ClockBy(90_000), Act::ClockTo(2 * DAY + 8 * HOUR + HOUR / 2)]
    );
}

/// The one test of `source`, compiled.
fn the_test(source: &Tested) -> CompiledTest {
    let (_, tests) = compile_with_tests(&source.files(), "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    tests.into_iter().next().expect("one test")
}

/// Each `on` step names its device by number, the device with no name
/// first; a name written again is the same number, and the test keeps each
/// name in the order of its first use.
#[test]
fn a_name_used_again_is_the_same_device() {
    let test = the_test(&one_test("  event started\n  on ipad\n  app opens\n  on laptop\n  app opens\n  on ipad\n  tap \"close\"\n"));
    let on: Vec<u8> = test.steps.iter().filter_map(|step| if let Act::On(device) = step.act { Some(device) } else { None }).collect();
    assert_eq!(on, [1, 2, 1]);
    assert_eq!(test.devices, ["ipad", "laptop"]);
    assert!(test.unnamed);
}

/// A test that starts with `on` has no device without a name: its first
/// name is device 0. A test with no `on` line has only the one with none.
#[test]
fn a_test_that_starts_with_on_has_no_unnamed_device() {
    let test = the_test(&one_test("  on phone\n  app opens\n  event started\n  on ipad\n  app opens\n  on phone\n  tap \"close\"\n"));
    let on: Vec<u8> = test.steps.iter().filter_map(|step| if let Act::On(device) = step.act { Some(device) } else { None }).collect();
    assert_eq!(on, [0, 1, 0]);
    assert_eq!(test.devices, ["phone", "ipad"]);
    assert!(!test.unnamed);
    let alone = the_test(&one_test("  event started\n  tap \"close\"\n"));
    assert!(alone.devices.is_empty() && alone.unnamed);
}

/// Each `given` of one key of a map gives the row's whole value: the keys
/// given before in the same test, and the rest empty.
#[test]
fn givens_of_one_row_fold_into_its_value() {
    let given = acts(&one_test("  given owned[\"monthly\"] = true\n  given owned[\"yearly\"] = true\n  given owned[\"monthly\"] = false\n"));
    let values: Vec<Vec<bool>> = given
        .iter()
        .map(|act| match act {
            Act::Given { value: Value::Record(fields), .. } => fields.iter().map(|field| *field == Value::Bool(true)).collect(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(values, [[false, true, false], [false, true, true], [false, false, true]]);
}

/// `owned` is answered by the app, so each device folds its own `given`s:
/// the iPad's `yearly` starts from nothing given on it, and the phone's
/// `yearly` adds to the `monthly` it was given, not to the iPad's.
#[test]
fn givens_of_a_row_the_app_answers_fold_on_each_device() {
    let given = acts(&one_test("  on phone\n  given owned[\"monthly\"] = true\n  on ipad\n  given owned[\"yearly\"] = true\n  on phone\n  given owned[\"yearly\"] = true\n"));
    let values: Vec<Vec<bool>> = given
        .iter()
        .filter_map(|act| match act {
            Act::Given { value: Value::Record(fields), .. } => Some(fields.iter().map(|field| *field == Value::Bool(true)).collect()),
            Act::Given { .. } => panic!("{act:?}"),
            _ => None,
        })
        .collect();
    assert_eq!(values, [[false, true, false], [false, false, true], [false, true, true]]);
}

/// A root with two reads of sources: `headline`, of an enum, and `glow`, of
/// a shape, which the start's action reads; with one test of `steps`.
fn held_test(steps: &str) -> Tested {
    let main = "\
event client started()

shape Lamp
  lamp: number
  label: string
source variant_of(name: string)  needs client
source look(name: string): Lamp  needs server

component App
  resource headline: enum<\"calm\", \"sleep\"> = variant_of(name=\"headline\")
  resource glow = look(name=\"glow\")
  on started
    leave
  action leave
    if headline == \"sleep\" and glow.lamp > 1
      exit
";
    Tested::new(main, format!("test \"t\"\n{steps}  event started\n"))
}

/// A `given` of a read of the root, before the first step, is the answer
/// the read starts with: of the read whole, its value; of one field, folded
/// with the fields given before it on the same read, the rest empty. The
/// test's host holds each from the start ([`CompiledTest::answers`]), so
/// no step carries it.
#[test]
fn a_given_of_a_read_of_the_root_is_what_it_starts_with() {
    let (plan, tests) = compile_with_tests(
        &held_test("  given headline = \"sleep\"\n  given glow.lamp = 2\n  given glow.label = \"a\"\n").files(),
        "main",
        &HEADER,
    )
    .unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    carried_within_limits(&tests);
    // No step carries them: they are what the host answers from the start.
    assert!(!tests[0].steps.iter().any(|step| matches!(step.act, Act::Given { row: HostRow::Read(_), .. })));
    let answers: Vec<String> = tests[0]
        .answers
        .iter()
        .map(|answered| shown(&plan, &Act::Given { row: answered.row, value: answered.value.clone() }))
        .collect();
    // The enum's value `"sleep"` is held as its word.
    let two = Value::number(2.0).unwrap();
    assert_eq!(
        answers,
        [format!("given read headline = {:?}", Value::text("sleep")), format!("given read glow = {:?}", Value::Record(vec![two, Value::text("a")]))]
    );
}

/// Damages each line of Stillwater's tests: left out, cut short at each
/// word, each word changed for another, and written twice.
fn damaged() -> Vec<String> {
    const WORDS: &[&str] = &[
        "given", "clock", "to", "+2d", "18:00", "99:99", "event", "tap", "app", "closes", "opens", "expect", "route", "owed", "held",
        "ended", "none", "offline", "online", "on", "purchase", "answers", "fails", "completed", "bought", "state", "queued", "sent", "assigned", "\"x\"", "=", "[", "]",
        "annual_product.owned", "who.plan", "plan", "show_offer", "offer", "client", "server", "\"close\"", "test", "",
    ];
    let lines: Vec<&str> = TESTS.lines().collect();
    let mut out = Vec::new();
    for at in 0..lines.len() {
        let mut variant = |line: Option<String>, twice: bool| {
            let mut text = String::new();
            for (index, written) in lines.iter().enumerate() {
                if index == at {
                    if let Some(line) = &line {
                        text.push_str(line);
                        text.push('\n');
                        if twice {
                            text.push_str(line);
                            text.push('\n');
                        }
                    }
                } else {
                    text.push_str(written);
                    text.push('\n');
                }
            }
            out.push(text);
        };
        let line = lines[at];
        variant(None, false);
        variant(Some(line.to_string()), true);
        let indent = &line[..line.len() - line.trim_start().len()];
        let words: Vec<&str> = line.split_whitespace().collect();
        for cut in 0..words.len() {
            variant(Some(format!("{indent}{}", words[..cut].join(" "))), false);
            for word in WORDS {
                let mut changed = words.clone();
                changed[cut] = *word;
                variant(Some(format!("{indent}{}", changed.join(" "))), false);
            }
        }
    }
    out
}

/// No damaged test block panics the compiler or takes it past its
/// budget, and every refusal is one of the table's and none is the
/// compiler's own fault.
#[test]
fn damaged_test_blocks_never_panic_and_stay_inside_the_budget() {
    let mut written = 0;
    let variants = damaged();
    assert!(variants.len() > 1000, "{}", variants.len());
    for tests in &variants {
        let files: Vec<(&str, &str)> = STILLWATER[..5].iter().copied().chain(std::iter::once(("main.test.pr", tests.as_str()))).collect();
        let Ok(program) = check(&files, "main") else { continue };
        let (result, work) = emit_tests_with_work(&program, &HEADER);
        assert!(work.spent <= work.budget + 1, "{work:?}\n{tests}");
        match result {
            Ok((_, tests)) => {
                carried_within_limits(&tests);
                written += 1;
            }
            Err(Refused { refusals, faults, .. }) => {
                assert!(!refusals.is_empty() && refusals.len() <= MAX_REFUSALS, "{refusals:#?}");
                assert!(refusals.iter().all(|refusal| refusals::kind_of(refusal.id).is_some()), "{refusals:#?}");
                assert!(faults.is_empty(), "{faults:#?}\n{tests}");
            }
        }
    }
    assert!(written > 100, "{written} of {} written", variants.len());
}

/// Many tests, each of many steps, cost work linear in their text: the
/// budget the text gives covers them however many there are.
#[test]
fn many_tests_stay_inside_the_budget() {
    let step = "  given owned[\"monthly\"] = true\n  clock to 09:00\n  event started\n  tap \"close\"\n  expect route home\n";
    for count in [1, 10, 100, 400] {
        let mut steps = String::new();
        for index in 0..count {
            if index > 0 {
                steps.push_str(&format!("test \"t{index}\"\n"));
            }
            for _ in 0..8 {
                steps.push_str(step);
            }
        }
        let source = one_test(&steps);
        let program = check(&source.files(), "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
        let (result, work) = emit_tests_with_work(&program, &HEADER);
        let (_, tests) = result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
        carried_within_limits(&tests);
        assert_eq!(tests.len(), count);
        assert!(work.spent <= work.budget, "{count} tests: {work:?}");
    }
}

/// Thousands of rows of the stack each showing one component, times
/// thousands of tests each named as long as a name may be and tapping an
/// `id` as long as a name may be: the emitter stays inside its budget.
#[test]
fn longest_quoted_names_times_stack_rows_and_tests_stay_inside_the_budget() {
    let id = "i".repeat(MAX_NAME_BYTES);
    let table: String = (0..2000).map(|i| format!("  r{i} \"/r{i}\"\n")).collect();
    let rows: String = (0..2000).map(|i| format!("      if e.name == \"r{i}\"\n        Home(close=leave)\n")).collect();
    let written: String =
        (0..2000).map(|i| format!("test \"{:t<width$}\"\n  tap \"{id}\"\n", format!("t{i}_"), width = MAX_NAME_BYTES)).collect();
    let source = format!(
        "routes nav\n{table}\nevent client started()\n\ncomponent App\n  on started\n    open\n  action open\n    nav = push(nav, path(\"r0\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n{rows}\
\ncomponent Home\n  props\n    close: action\n  view\n    column\n      button id=\"{id}\" press=close\n        text \"Close\"\n"
    );
    let program = check(&[("main.pr", &source), ("main.test.pr", &written)], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    let (result, work) = emit_tests_with_work(&program, &HEADER);
    let (_, tests) = result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert_eq!(tests.len(), 2000);
    assert!(work.spent <= work.budget, "{work:?}");
}

/// A root that reads `who.plan` and a map of text by an enum, and
/// sends into a mutation a send whose answer carries text, with one test
/// of `steps`.
fn carrying(steps: &str) -> Tested {
    let main = format!(
        "\
use customer from \"nuxie/person\"

routes nav
  home \"/\"

event client started()

resource notes: map(enum<\"annual\", \"monthly\">, string)  needs client
shape Answered
  note: string
shape Customer
  plan: option<string>
send ask(): Answered  needs client

component App
  resource who: Customer = customer()
  mutation asked: Answered  then got
  on started
    open
  action open
    if (who.plan == none or who.plan == some(\"free\")) and notes[\"annual\"] == \"\"
      send asked = ask()
      nav = push(nav, path(\"home\"))
  action got
    exit
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      button id=\"close\" press=close
        text \"Close\"
"
    );
    Tested::new(main, format!("test \"t\"\n{steps}"))
}

/// Each kind of step that carries a value, with a value past the plan's
/// value limits, is refused where it is written (`limit.plan`),
/// never compiled into a step the machine would turn away; the same steps
/// with a short value compile. A `given` of one key is held to the
/// limits twice: its own value, and the row's value it folds into.
#[test]
fn a_value_past_the_plan_s_limits_is_refused_where_it_is_written() {
    let past = "x".repeat(70_000);
    let half = "y".repeat(40_000);
    let cases = [
        format!("  given who.plan = \"{past}\""),
        format!("  given notes[\"annual\"] = \"{past}\""),
        format!("  given notes[\"annual\"] = \"{half}\"\n  given notes[\"monthly\"] = \"{half}\""),
        format!("  ask answers note=\"{past}\""),
    ];
    for steps in &cases {
        let short = steps.replace(&past, "fine").replace(&half, "fine");
        acts(&carrying(&short));
        let source = carrying(steps);
        let program = check(&source.files(), "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
        assert!(primer_compile::emit(&program, &HEADER).is_ok(), "the plan alone is written");
        let refusals = compile_with_tests(&source.files(), "main", &HEADER).err().expect("the test is refused").refusals;
        assert!(refusals.iter().all(|refusal| refusal.id == "limit.plan"), "{refusals:#?}");
        let line = source.line_of(steps.lines().last().unwrap());
        assert!(
            refusals.iter().any(|refusal| refusal.file == "main.test" && refusal.at.start.line as usize == line),
            "expected a refusal on line {line} of the test file: {refusals:#?}"
        );
    }
}

/// A root whose send's answer carries `count` text fields, and whose
/// program reads a text resource, with one test of `steps`.
fn carrying_many(count: usize, steps: &str) -> Tested {
    let fields: String = (0..count).map(|i| format!("  f{i}: string\n")).collect();
    let main = format!(
        "\
event client started()

resource note: string  needs client
shape Answered
{fields}send client ask(): Answered

component App
  state kept = \"\"
  mutation asked: Answered  then got
  on started
    open
  action open
    kept = note
    send asked = ask()
  action got
    exit
"
    );
    Tested::new(main, format!("test \"t\"\n{steps}\n"))
}

/// The steps that carry values, at the most the machine admits and one
/// unit past it. A text's size is one unit and one a byte, and a value is
/// at most `MAX_VALUE_SIZE` (65,536). An answer is held in its mutation as
/// one record of its fields and read inside a `some`, so it is measured as
/// that: one unit for the `some`, one for the record and each field's
/// own. Seventeen texts, one of 65,517 bytes and sixteen empty, come to
/// exactly the most, and with the last a byte long, one unit past it. A `given` carries one value, so a value at
/// the most a value may be is the most it carries.
#[test]
fn a_step_carries_at_most_what_one_value_holds() {
    use primer_plan::Measure;
    use primer_plan::limits::MAX_VALUE_SIZE;
    assert_eq!(MAX_VALUE_SIZE, 65_536);
    let full = "x".repeat(65_535);
    let answer = |last: &str| {
        let mut fields = vec![format!("f0=\"{}\"", "y".repeat(65_517))];
        fields.extend((1..16).map(|i| format!("f{i}=\"\"")));
        fields.push(format!("f16=\"{last}\""));
        format!("  event started\n  ask answers {}", fields.join(" "))
    };
    let at = answer("");
    let past = answer("z");
    let given_at = format!("  given note = \"{full}\"");
    let given_past = format!("  given note = \"{full}x\"");
    for steps in [&at, &given_at] {
        let source = carrying_many(17, steps);
        let carried = acts(&source);
        let held = carried
            .iter()
            .map(|act| match act {
                Act::Given { value, .. } => value.size().unwrap(),
                Act::Reply { reply: ReplyParts::Fields(fields), .. } => Measure::holding([Measure::holding(fields.iter().map(|value| value.measure().unwrap()))]).size,
                _ => 0,
            })
            .max()
            .unwrap();
        assert_eq!(held, MAX_VALUE_SIZE);
    }
    for steps in [&past, &given_past] {
        let source = carrying_many(17, steps);
        let program = check(&source.files(), "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
        assert!(primer_compile::emit(&program, &HEADER).is_ok(), "the plan alone is written");
        let refusals = compile_with_tests(&source.files(), "main", &HEADER).err().expect("the step is refused").refusals;
        assert!(refusals.iter().all(|refusal| refusal.id == "limit.plan"), "{refusals:#?}");
        let line = source.line_of(steps.lines().last().unwrap());
        assert!(
            refusals.iter().any(|refusal| refusal.file == "main.test" && refusal.at.start.line as usize == line),
            "expected a refusal on line {line} of the test file: {refusals:#?}"
        );
    }
}

/// The words a step of a test begins with, written out here, so a change
/// to the reader's table shows as a difference from this one.
const STEP_WORDS: [&str; 26] = [
    "given", "provide", "clock", "event", "wait", "tap", "press", "type", "slide", "select", "app", "offline", "online", "on", "expect", "call", "swipe", "flick", "scroll", "drag", "pull", "back", "navigate", "size", "prefer", "text-size",
];

/// The words no value is named (`check::names`): `exit`, `since`,
/// `here`, the values written out, `match` and its `case`, and `some`.
/// `pending`, `failed` and `failure` are the built-ins only when called,
/// so a send may be named one.
const VALUE_WORDS: [&str; 8] = ["exit", "since", "none", "true", "false", "match", "case", "some"];

/// The words that are never a value: the reader refuses one where a send
/// of that name is written, and the checker refuses the send's name where
/// it is declared.
const NOT_VALUES: [&str; 6] = ["if", "then", "else", "and", "or", "not"];

/// A root that sends a send named `name` into a mutation, with one test
/// that answers it with `steps`.
fn answering(name: &str, steps: &str) -> Tested {
    let main = format!(
        "\
event client started()

send {name}(): Landing  needs client
shape Landing
  got_it: boolean

component App
  mutation landed: Landing  then leave_now
  on started
    start_call
  action start_call
    send landed = {name}()
  action leave_now
    exit
"
    );
    Tested::new(main, format!("test \"t\"\n  event started\n{steps}"))
}

/// Every name a send could be given: each word of the language (each name
/// the reader's word table spells) and two ordinary names. A send named a
/// word a step begins with is refused `name.reserved` where it is
/// declared, as one named a value word is (a word that is never a value is
/// refused by the reader where the send is written); for every other name
/// the step `<send> answers got_it=true` compiles to a reply to that send,
/// never to the step a word would begin (`app opens`).
#[test]
fn a_send_s_name_begins_only_the_step_that_answers_it() {
    fn collect_rs(dir: &std::path::Path, out: &mut String) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
            .map(|entry| entry.expect("an entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                collect_rs(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push_str(&std::fs::read_to_string(&path).expect("a words source file"));
                out.push('\n');
            }
        }
    }
    let crate_dir = std::path::PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
    let mut table = String::new();
    collect_rs(&crate_dir.join("src/words"), &mut table);
    let table = table.as_str();
    let quotes: Vec<usize> = table.match_indices('"').map(|(at, _)| at).collect();
    let mut names: Vec<&str> = quotes
        .windows(2)
        .map(|pair| &table[pair[0] + 1..pair[1]])
        .filter(|word| word.chars().next().is_some_and(|c| c.is_ascii_lowercase()))
        .filter(|word| word.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        // `text-size` is a name with a hyphen in it, which the filter
        // above leaves out.
        .chain(["purchase", "ask", "text-size"])
        .collect();
    names.sort_unstable();
    names.dedup();
    for word in STEP_WORDS {
        assert!(names.contains(&word), "`{word}` is not in the reader's word table");
    }
    let (mut answered, mut reserved) = (0, 0);
    for name in &names {
        let answer = format!("  {name} answers got_it=true\n");
        let source = answering(name, &answer);
        let result = compile_with_tests(&source.files(), "main", &HEADER);
        let at_declaration =
            |refusal: &refusals::Refusal| refusal.id == "name.reserved" && refusal.file == "main" && refusal.at.start.line == 3 && refusal.at.start.column == 13;
        if NOT_VALUES.contains(name) {
            let refusals = result.err().unwrap_or_else(|| panic!("a send named `{name}` compiled")).refusals;
            let reader = refusals.iter().filter(|refusal| refusals::reader_gives(refusal.id)).count();
            let declared = refusals.iter().filter(|refusal| at_declaration(refusal)).count();
            assert!(reader > 0 && declared == 1 && reader + declared == refusals.len(), "`{name}`: {refusals:#?}");
            reserved += 1;
            continue;
        }
        if STEP_WORDS.contains(name) || VALUE_WORDS.contains(name) {
            // A call or a step written with the word is the word's own form,
            // or refused by the reader, so the declaration is checked alone.
            let declared = format!("send {name}(): Landing  needs client\nshape Landing\n  got_it: boolean\ncomponent App\n");
            let refusals = check(&[("main.pr", &declared)], "main").err().unwrap_or_else(|| panic!("a send named `{name}` compiled")).refusals;
            let named = format!("`{name}` is a word of the language");
            let at_declaration = |refusal: &&refusals::Refusal| {
                refusal.id == "name.reserved" && refusal.at.start.line == 1 && refusal.at.start.column == 13 && refusal.message.contains(&named)
            };
            assert!(refusals.iter().any(|refusal| at_declaration(&refusal)), "`{name}`: {refusals:#?}");
            reserved += 1;
            continue;
        }
        let (plan, tests) = result.unwrap_or_else(|refusals| panic!("a send named `{name}`: {refusals:#?}"));
        let t = plan.tables();
        let steps: Vec<&Act> = tests[0].steps.iter().map(|step| &step.act).collect();
        let [Act::Event { .. }, Act::Reply { ext, reply: ReplyParts::Fields(fields) }] = steps.as_slice() else {
            panic!("a send named `{name}`: {steps:?}");
        };
        assert_eq!(t.string(t.externs[ext.0 as usize].name), Some(*name));
        assert_eq!(fields.as_slice(), [Value::Bool(true)], "`{name}` answered with `got_it=true`");
        answered += 1;
    }
    assert_eq!(reserved, STEP_WORDS.len() + VALUE_WORDS.len() + NOT_VALUES.len());
    // The reported program: `app opens` is the app's own step, so the
    // send `app` is refused rather than left unanswered.
    let refusals = compile_with_tests(&answering("app", "  app opens\n").files(), "main", &HEADER).err().expect("refused").refusals;
    assert!(refusals.iter().any(|refusal| refusal.id == "name.reserved" && refusal.at.start.line == 3), "{refusals:#?}");
    assert!(answered >= 90, "{answered} names answered");
    eprintln!("{answered} send names answered, {reserved} refused");
}

/// A root that buys one product and reads a map of codes a host answers,
/// and sends two sends of its own into a mutation, with one test of
/// `steps`.
fn buying(steps: &str) -> Tested {
    let main = format!(
        "\
use product, purchase, Purchase from \"nux/store\"

routes nav
  home \"/\"

event client started()

shape Done
  ok: boolean
shape Code
  code: string
  label: string
send redeem(code: string, count: number): Done  needs client
send ping(): Done  needs client
resource codes: map(enum<\"annual\", \"monthly\", \"lifetime\">, Code)  needs client

component App
  resource yearly = product(ios=\"app.yearly\", android=\"app:yearly\")
  derive catalog = codes
  state plan: enum<\"annual\", \"monthly\", \"lifetime\"> = \"annual\"
  mutation redeemed: Done
  mutation bought: Purchase  then leave
  on started
    open
  action open
    send redeemed = redeem(code=catalog[plan].code, count=1)
    nav = push(nav, path(\"home\"))
  action buy
    send bought = purchase(yearly)
  action asking
    send redeemed = ping()
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      button id=\"close\" press=close
        text \"Close\"
"
    );
    Tested::new(main, format!("test \"t\"\n{steps}"))
}

/// `expect called` compiles with no parameter, one, several, a value
/// written out, a field within a parameter, one key of what a host answers
/// by the root's `derive` or by the resource written whole, a field of that
/// key, and `expect not called`, of sends with an answer type.
#[test]
fn expect_called_compiles_each_form() {
    let source = buying(
        "  event started
  expect called redeem
  expect called redeem code=\"app.yearly\"
  expect called redeem code=catalog[\"annual\"].code count=1
  expect called purchase product.id=\"app.yearly\"
  expect called redeem code=codes[\"lifetime\"].code
  expect not called ping
  expect not called redeem
",
    );
    let (plan, tests) = compile_with_tests(&source.files(), "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    carried_within_limits(&tests);
    let steps: Vec<String> = tests[0].steps.iter().skip(1).map(|step| shown(&plan, &step.act)).collect();
    // The keys of the map, to say which are equal, and its row: in the
    // order the map holds them, the text order of its keys.
    let Act::ExpectCalled { fields, .. } = &tests[0].steps[3].act else { panic!() };
    let Compare::Answer(read) = &fields[0].value else { panic!() };
    assert_eq!((read.base.as_str(), read.keys.clone()), ("catalog", vec!["annual".to_string(), "lifetime".to_string(), "monthly".to_string()]));
    let row = read.row;
    let key = |at: u32, name: &str| ReadPart::Key { at, name: name.to_string() };
    let code = vec![ReadPart::Field { at: 0, name: "code".to_string() }];
    assert_eq!(
        steps,
        [
            "expect called redeem ".to_string(),
            format!("expect called redeem code = {:?}", Value::text("app.yearly")),
            format!("expect called redeem code = catalog[\"annual\"].code {row:?} {:?} {code:?} count = {:?}", key(0, "annual"), Value::number(1.0).unwrap()),
            format!("expect called purchase product.id = {:?}", Value::text("app.yearly")),
            format!("expect called redeem code = codes[\"lifetime\"].code {row:?} {:?} {code:?}", key(1, "lifetime")),
            "expect not called ping".to_string(),
            "expect not called redeem".to_string(),
        ]
    );
    // A field of a map of `Code` handed to a `string` is compared as it is.
    assert_eq!(read.conversion, Conversion::Same);
}

/// A `given` of one key of what a host answers gives the whole entry; a
/// field of it gives that field and keeps the rest of the entry as given
/// before it, empty where nothing was; a later one for the same place
/// wins. The map holds its values in the text order of its keys:
/// `annual`, `lifetime`, `monthly`.
#[test]
fn a_given_of_one_key_keeps_the_rest_of_the_answer() {
    let given = acts(&buying(
        "  given catalog[\"monthly\"].label = \"Monthly\"
  given catalog[\"annual\"] = Code(code=\"x\", label=\"Yearly\")
  given catalog[\"monthly\"].label = \"Month\"
  given catalog[\"annual\"].label = \"Annual\"
",
    ));
    let code = |code: &str, label: &str| Value::Record(vec![Value::text(code), Value::text(label)]);
    let values: Vec<Value> = given
        .iter()
        .map(|act| match act {
            Act::Given { value, .. } => value.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        values,
        [
            Value::Record(vec![code("", ""), code("", ""), code("", "Monthly")]),
            Value::Record(vec![code("x", "Yearly"), code("", ""), code("", "Monthly")]),
            Value::Record(vec![code("x", "Yearly"), code("", ""), code("", "Month")]),
            Value::Record(vec![code("x", "Annual"), code("", ""), code("", "Month")]),
        ]
    );
}

/// A root that asks a source as its name changes, with one test of
/// `steps`.
fn asking(steps: &str) -> Tested {
    let main = format!(
        "\
routes nav
  home \"/\"

event client started()

shape Availability
  taken: boolean

source check_username(name: string): Availability  needs server

component Signup
  state name = \"ada\"
  resource check = check_username(name=name)
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      text \"Pick a name\"
"
    );
    Tested::new(main, format!("test \"t\"\n{steps}"))
}

/// `expect state` reads a resource that asks a source as it reads a
/// mutation: `pending`, `failed` and `current` of it, each with `not`, on
/// the read's row; and its answer, whole or by a field, from the read's
/// row, with the shape's empty value as what it reads before an answer.
#[test]
fn expect_state_reads_a_resource_that_asks_a_source() {
    let source = asking(
        "  event started\n  expect state pending(check)\n  expect state not failed(check)\n  expect state not current(check)\n  expect state check.taken == false\n  check_username answers taken=true\n  expect state current(check)\n  expect state check == Availability(taken=true)\n",
    );
    let (plan, tests) = compile_with_tests(&source.files(), "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    carried_within_limits(&tests);
    let steps: Vec<String> = tests[0].steps.iter().map(|step| shown(&plan, &step.act)).collect();
    assert_eq!(&steps[1..4], ["expect state pending(check)", "expect state not failed(check)", "expect state not current(check)"]);
    assert_eq!(steps[6], "expect state current(check)");
    let read = RootRow::Read(primer_plan::ReadId(0));
    let empty = Some(Value::Record(vec![Value::Bool(false)]));
    match &tests[0].steps[4].act {
        Act::ExpectState { read: state, equal: true, value: Value::Bool(false), empty: held, .. } => {
            assert_eq!((state.row, state.name.as_str(), &state.path, held), (read, "check", &vec![ReadPart::Field { at: 0, name: "taken".to_string() }], &empty));
        }
        other => panic!("{other:?}"),
    }
    match &tests[0].steps[7].act {
        Act::ExpectState { read: state, equal: true, value, empty: held, .. } => {
            assert_eq!((state.row, state.path.is_empty(), value, held), (read, true, &Value::Record(vec![Value::Bool(true)]), &empty));
        }
        other => panic!("{other:?}"),
    }
}

/// `current` names a resource that asks a source alone: of a state it is
/// refused, as it is in a value.
#[test]
fn expect_state_current_of_a_state_is_refused() {
    let source = asking("  event started\n  expect state current(name)\n");
    let refusals = compile_with_tests(&source.files(), "main", &HEADER).err().expect("the step is refused").refusals;
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["pending.argument"], "{refusals:#?}");
}

/// What a resource's `when` and arguments read is made for the host as a
/// derive's body makes it (a fact the server works out, a resource the
/// host sets), and the plan needs the server where a task reads the
/// resource whose `when` reads a fact, as it does where the task reads a
/// derive with that body.
#[test]
fn a_resource_s_bodies_ask_the_host_as_a_derive_s_body_does() {
    let program = |derive: &str, when: &str, until: &str| {
        format!(
            "use count from \"nuxie/person\"\n\
             resource flag: boolean  needs client\n\
             shape Availability\n  taken: boolean\n\
             source check_username(name: string): Availability  needs server\n\
             component App\n  resource bought = count(\"purchase\")\n  state name = \"ada\"\n  derive d = {derive}\n  \
             resource check = check_username(name=name)  when {when}\n  \
             task w  when {until}  needs ui\n    change(leave)\n  \
             action leave\n    exit\n"
        )
    };
    let body = "bought >= 1 and flag";
    let hosts = |plan: &Plan| {
        let t = plan.tables();
        let name = |id| t.string(id).unwrap_or("?").to_string();
        let facts: Vec<String> = t.facts.iter().map(|fact| name(fact.name)).collect();
        let resources: Vec<String> = t.resources.iter().map(|resource| name(resource.name)).collect();
        (facts, resources, t.header.needs_server)
    };
    let compiled = |source: String| compile(&[("main.pr", &source)], "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    let by_derive = hosts(&compiled(program(body, "name != \"\"", "d")));
    let by_read = hosts(&compiled(program("name == \"\"", body, "current(check)")));
    assert_eq!(by_read, by_derive);
    assert!(by_read.2 && !by_read.0.is_empty() && !by_read.1.is_empty(), "{by_read:?}");
}

#[test]
fn expect_status_bar_and_home_bar_compile_and_refuse_invalid_values() {
    let main_pr = "\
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
      Home

component Home
  view
    column status-bar=\"light-content\" home-bar=\"auto-hide\"
      text \"Hi\"
";
    let valid_test = "\
test \"all resolved status-bar and home-bar values compile\"
  event opened
  expect status-bar \"light-content\"
  expect status-bar \"dark-content\"
  expect status-bar \"hidden\"
  expect home-bar \"light-content\"
  expect home-bar \"dark-content\"
  expect home-bar \"auto-hide\"
";
    let (plan, tests) = compile_with_tests(&[("main.pr", main_pr), ("main.test.pr", valid_test)], "main", &HEADER)
        .unwrap_or_else(|refusals| panic!("expected valid test to compile: {refusals:#?}"));
    assert_eq!(tests.len(), 1);
    let steps: Vec<String> = tests[0].steps.iter().map(|s| shown(&plan, &s.act)).collect();
    assert_eq!(
        steps,
        [
            "event opened on Client",
            "expect status-bar \"light-content\"",
            "expect status-bar \"dark-content\"",
            "expect status-bar \"hidden\"",
            "expect home-bar \"light-content\"",
            "expect home-bar \"dark-content\"",
            "expect home-bar \"auto-hide\"",
        ]
    );

    // `"auto"` is an authoring input, not a resolved assertion value.
    let bad_status = "test \"auto rejected\"\n  event opened\n  expect status-bar \"auto\"\n";
    let err = compile_with_tests(&[("main.pr", main_pr), ("main.test.pr", bad_status)], "main", &HEADER).unwrap_err();
    assert!(err.refusals.iter().any(|r| r.id == "enum.not_member"), "expected enum.not_member, got {err:#?}");

    // `"hidden"` is invalid for `home-bar` (which uses `"auto-hide"`).
    let bad_home = "test \"hidden rejected\"\n  event opened\n  expect home-bar \"hidden\"\n";
    let err = compile_with_tests(&[("main.pr", main_pr), ("main.test.pr", bad_home)], "main", &HEADER).unwrap_err();
    assert!(err.refusals.iter().any(|r| r.id == "enum.not_member"), "expected enum.not_member, got {err:#?}");
}
