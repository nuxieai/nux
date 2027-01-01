//! Refusal checks for the `tests` family.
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
/// A test may send what any `on` line of the root hears; an event none
/// hears is refused with what each hears.
#[test]
fn a_test_event_is_one_an_on_line_hears() {
    clean(&Tested::new(TWO_WAYS_IN, TWO_WAYS_IN_TESTS).files());
    let program = Tested::new(TWO_WAYS_IN, TWO_WAYS_IN_TESTS.replace("event push_opened\n  expect", "event pushed\n  expect"));
    refused_test(&program, "test.unknown_event", "pushed");
    let refusals = refusals_of(&program.files());
    let [refusal] = refusals.as_slice() else { panic!("{refusals:#?}") };
    assert!(refusal.message.contains("`opened`") && refusal.message.contains("`push_opened`"), "{}", refusal.message);
}

/// A test sends only what an `on` line hears: a root that hears no event
/// is refused at the step, and told it has no `on` line.
#[test]
fn a_test_event_when_no_on_line_hears_one() {
    let source = "component App\n  state seen = false\n  task w  when not seen\n    change(leave)\n  action leave\n    seen = true\n";
    let program = Tested::new(source, "test \"it opens\"\n  event started\n  expect route none\n");
    refused_test(&program, "test.unknown_event", "started\n  expect");
    let refusals = refusals_of(&program.files());
    assert!(refusals.iter().all(|refusal| refusal.message.contains("the root has no `on` line")), "{refusals:#?}");
}

/// A root, which checks clean with its test, [`WITH_TEST_TESTS`]. The
/// programs below each change one step of that test, `{step}`.
const WITH_TEST: &str = "\
use customer from \"nuxie/person\"
use product, purchase from \"nux/store\"

routes nav
  home \"/\"

event client started()

shape Customer
  plan: option<string>

component App
  resource who: Customer = customer()
  resource yearly = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  on started
    open
  action open
    if (who.plan == none or who.plan == some(\"free\")) and not yearly.owned
      nav = push(nav, path(\"home\"))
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
";

/// The test of [`WITH_TEST`], with a step to come, `{step}`.
const WITH_TEST_TESTS: &str = "\
test \"it opens\"
  given who.plan = \"free\"
  given yearly.owned = false
  clock to 09:00
  event started
  tap \"close\"
  app closes
  clock +2d
  app opens
  offline
  online
  expect route home
  expect owed leave
  expect held client
  expect ended
{step}
";

fn with_step(step: &str) -> Tested {
    Tested::new(WITH_TEST, WITH_TEST_TESTS.replace("{step}", &format!("  {step}")))
}

#[test]
fn a_root_with_tests_checks_clean() {
    clean(&Tested::new(WITH_TEST, WITH_TEST_TESTS.replace("{step}\n", "")).files());
    clean(&with_step("expect route none").files());
}

/// An experiment's version, read from `nuxie/experiments` with the type
/// stated at the read. `{read}` is the line that reads it.
const EXPERIMENT: &str = "\
use assigned, exposed from \"nuxie/experiments\"

routes nav
  home \"/\"

event client started()

component App
  on started
    open
{read}
  derive words = headline == \"calm\" ?\"Ten quiet minutes, every day.\" : \"Fall asleep in ten minutes.\"
  action open
    exposed(\"headline\")
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(title=words, close=leave)

component Home
  props
    title: string
    close: action
  view
    column
      text title id=\"title\"
      button id=\"close\" press=close
        text \"Close\"
";

/// [`EXPERIMENT`] with `read` as its read.
fn experiment(read: &str) -> String {
    EXPERIMENT.replace("{read}", read)
}

const HEADLINE_READ: &str = "  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")";

/// The read of `assigned` with its type stated checks clean, and its
/// tests may say what the server assigned before the first step.
#[test]
fn an_experiment_is_read_with_its_versions_stated() {
    clean(&[("main.pr", &experiment(HEADLINE_READ))]);
    let tests = "test \"the sleep words\"\n  given headline = \"sleep\"\n  event started\n  expect text \"title\" == \"Fall asleep in ten minutes.\"\n";
    clean(&Tested::new(experiment(HEADLINE_READ), tests).files());
}

/// The versions handed to `assigned` in the call: `call.arguments` at the
/// call, alone, saying the read to write with the program's own names.
#[test]
fn the_versions_handed_to_a_source_say_the_read_to_write() {
    let program = experiment("  derive headline = assigned(\"headline\", [\"calm\", \"sleep\"], fallback=\"calm\")");
    refused(&program, "call.arguments", "assigned(\"headline\", [");
    let [refusal] = refusals_of(&[("main.pr", &program)]).try_into().unwrap_or_else(|found: Vec<Refusal>| panic!("{found:#?}"));
    assert_eq!(
        refusal.message,
        "`assigned` takes the experiment's name, with optional `split=` and `holdout=`. Say the versions where the answer is read, `resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")`, or `option<enum<\"calm\", \"sleep\">>` with `holdout=`."
    );
    // A source of the program's own, handed a shape it does not take.
    let own = "shape Found\n  id: string\n\nsource lookup(key: string)  needs server\n\ncomponent App\n  derive hit = lookup(\"a\", Found)\n";
    refused(own, "call.arguments", "lookup(\"a\", Found");
    let [refusal] = refusals_of(&[("main.pr", own)]).try_into().unwrap_or_else(|found: Vec<Refusal>| panic!("{found:#?}"));
    assert_eq!(refusal.message, "`lookup` takes `key` alone. Say the shape where the answer is read: `resource found: Found = lookup(\"a\")`.");
}

/// `given assigned "headline" = "sleep"`: a `given` names the read by its
/// own name. The reader refuses the quoted name, and its edit writes the
/// name alone.
#[test]
fn a_given_names_the_read_itself() {
    let tests = "test \"the sleep words\"\n  given assigned \"headline\" = \"sleep\"\n  event started\n  expect text \"title\" == \"Fall asleep in ten minutes.\"\n";
    let program = Tested::new(experiment(HEADLINE_READ), tests);
    refused_test(&program, "syntax.expected", "assigned \"headline\"");
    let [refusal] = refusals_of(&program.files()).try_into().unwrap_or_else(|found: Vec<Refusal>| panic!("{found:#?}"));
    assert!(refusal.message.contains("`given headline = \"sleep\"`"), "{}", refusal.message);
    assert_eq!(refusal.write.as_ref().map(|edit| edit.text.as_str()), Some("headline"), "{refusal:#?}");
    clean(&Tested::new(experiment(HEADLINE_READ), tests.replace("assigned \"headline\"", "headline")).files());
}

/// An offer on two of the person's devices; its tests are written by
/// [`on_steps`].
const TWO_DEVICES: &str = "\
use app_opened from \"nux/app\"

routes nav
  offer \"/\"

component Offer
  on app_opened
    once(show)

  action show
    nav = push(nav, path(\"offer\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Deal(close=close)  presentation=\"sheet\" swipe=\"close\"

component Deal
  props
    close: action

  view
    column
      text \"Half off this week.\" id=\"title\"
      button id=\"close\" press=close
        text \"Not now\"
";

/// [`TWO_DEVICES`] with one test of these steps, each line indented.
fn on_steps(steps: &str) -> Tested {
    Tested::new(TWO_DEVICES, format!("test \"on two devices\"\n{steps}"))
}

/// `on` and a name, with a step after it, is a step a test runs.
#[test]
fn on_and_a_name_compiles() {
    clean(&on_steps("  event app_opened\n  tap \"close\"\n  on ipad\n  app opens\n  event app_opened\n  expect route none\n").files());
    clean(&on_steps("  on phone\n  app opens\n  event app_opened\n  on ipad\n  app opens\n  on phone\n  expect route offer\n").files());
}

/// An `on` line at the end of a test names a device nothing acts on.
#[test]
fn on_with_nothing_after_it_is_refused() {
    refused_test(&on_steps("  event app_opened\n  tap \"close\"\n  on ipad\n"), "test.on_alone", "on ipad");
    let said = refusals_of(&on_steps("  event app_opened\n  on ipad\n").files()).into_iter().map(|refusal| refusal.message).collect::<Vec<_>>();
    assert_eq!(said, ["nothing acts on `ipad` after this line"]);
}

/// An `on` line followed only by another names a device nothing acts on:
/// the first is refused, and the second, followed by a step, is not.
#[test]
fn on_followed_only_by_another_on_is_refused() {
    refused_test(&on_steps("  event app_opened\n  on ipad\n  on laptop\n  app opens\n"), "test.on_alone", "on ipad");
}

/// `clock` moves the person's clock, not a device: after an `on` line it
/// is not a step that acts on that device.
#[test]
fn on_followed_only_by_clock_is_refused() {
    refused_test(&on_steps("  event app_opened\n  on ipad\n  clock +1d\n  on phone\n  app opens\n"), "test.on_alone", "on ipad");
    refused_test(&on_steps("  event app_opened\n  on ipad\n  clock to 18:00\n"), "test.on_alone", "on ipad");
}

/// A test plays at most `MAX_TEST_DEVICES` devices: the one its first
/// steps act on, when a step comes before the first `on` line, and each
/// name. One past it is refused at the name that makes it, and a name
/// written again is no new device.
#[test]
fn four_devices_compile_and_a_fifth_is_refused() {
    use primer_compile::limits::MAX_TEST_DEVICES;
    let names = ["ipad", "laptop", "tv", "watch", "car"];
    let each = |names: &[&str]| names.iter().map(|name| format!("  on {name}\n  app opens\n")).collect::<String>();
    // With a step before the first `on`, the device with no name counts.
    let unnamed = |count: usize| format!("  event app_opened\n{}", each(&names[..count]));
    clean(&on_steps(&unnamed(MAX_TEST_DEVICES - 1)).files());
    refused_test(&on_steps(&unnamed(MAX_TEST_DEVICES)), "test.devices", names[MAX_TEST_DEVICES - 1]);
    // A test that starts with `on` has no device without a name.
    clean(&on_steps(&each(&names[..MAX_TEST_DEVICES])).files());
    refused_test(&on_steps(&each(&names[..=MAX_TEST_DEVICES])), "test.devices", names[MAX_TEST_DEVICES]);
    // A name written again is the same device.
    let again = format!("{}{}", each(&names[..MAX_TEST_DEVICES]), each(&names[..MAX_TEST_DEVICES]));
    clean(&on_steps(&again).files());
}

/// A test that starts with `call` runs a send's steps: an `on` line in it
/// is refused as every step that plays a person is.
#[test]
fn on_in_a_test_of_a_sends_steps_is_refused() {
    let main = "event client started()\n\nsend post_message(text: string)  needs server\n\nsend book_call(email: string)  needs server\n  post_message(text=email)\n\ncomponent App\n  on started\n    book\n  action book\n    book_call(email=\"ana@example.com\")\n";
    let tests = "test \"booking tells sales\"\n  call book_call email=\"ana@example.com\"\n  on ipad\n  expect sent post_message text=\"ana@example.com\"\n";
    refused_test(&Tested::new(main, tests), "test.place", "on ipad");
}

/// A root that hears `signed_up` on an `on` line; its tests are written by
/// [`hearing_steps`].
const HEARS_SIGNED_UP: &str = "\
event client signed_up(plan: string)

component App
  state chosen = \"\"

  on signed_up
    begin

  action begin(plan: string)
    chosen = plan
    exit
";

/// [`HEARS_SIGNED_UP`] with one test of these steps, each line indented.
fn hearing_steps(steps: &str) -> Tested {
    Tested::new(HEARS_SIGNED_UP, format!("test \"she signs up\"\n{steps}"))
}

/// The root's `on` line written as a test step: in a test `on` names a
/// device, so `on signed_up`, an event the root hears, is refused at the
/// step, with the remedy that writes the `event` step. With a step after
/// it, it is not taken for a device named `signed_up`.
#[test]
fn a_heard_event_after_on_in_a_test_names_the_event_step() {
    let wrong = hearing_steps("  on signed_up\n  expect ended\n");
    refused_test(&wrong, "test.on_event", "on signed_up");
    let refusals = refusals_of(&wrong.files());
    assert!(refusals.iter().all(|refusal| refusal.written == Some(refusals::Written::OnHeardEvent)), "{refusals:#?}");
    clean(&hearing_steps("  event signed_up plan=\"pro\"\n  expect ended\n").files());
    // A device's name the root does not hear stays a device.
    clean(&hearing_steps("  on ipad\n  app opens\n  event signed_up plan=\"pro\"\n  expect ended\n").files());
}

/// A test's `on ipad` written as a line of the root: `on` there hears an
/// event, so a name no `event` line declares is refused at the name, as
/// `on.not_event`, whose remedy declares the event.
#[test]
fn a_device_after_on_in_the_root_is_refused_as_no_event() {
    let main = HEARS_SIGNED_UP.replace("  on signed_up\n    begin\n", "  on signed_up\n    begin\n\n  on ipad\n    begin\n");
    refused(&main, "on.not_event", "ipad");
}

/// A test is written in a test file: one inside a component, the root or
/// another, or at the top of a file that is not a test file, is refused
/// once, at its `test` line, and nothing in it is refused besides.
#[test]
fn a_test_outside_a_test_file() {
    let in_screen = WITH_TEST.replace("        text \"Close\"\n", "        text \"Close\"\n  test \"a screen\"\n    tap \"nothing\"\n");
    refused(&in_screen, "test.file", "test \"a screen\"");
    let in_root = WITH_TEST.replace("  action leave\n    exit\n", "  action leave\n    exit\n  test \"it opens\"\n    event nothing\n");
    refused(&in_root, "test.file", "test \"it opens\"");
    let at_top = format!("{WITH_TEST}\ntest \"it opens\"\n  event nothing\n");
    refused(&at_top, "test.file", "test \"it opens\"");
    let said = |source: &str| refusals_of(&[("main.pr", source)]).into_iter().map(|refusal| refusal.message).collect::<Vec<_>>();
    assert_eq!(said(&in_screen), ["a test is written in a test file, not inside `Home`"]);
    assert_eq!(said(&in_root), ["a test is written in a test file, not inside `App`"]);
    assert_eq!(said(&at_top), ["a test is written in a test file, and `main.pr` is not one"]);
}

/// A `given` sets what a host answers: never component state.
#[test]
fn test_not_answered() {
    refused_test(&with_step("given plan = \"monthly\""), "test.not_answered", "plan = \"monthly\"");
}

/// A root with a read of a source, `headline`, of an enum, and `glow`, of
/// a shape: what the Experience starts with may be given for each.
const WITH_HELD: &str = "\
event client started()

shape Lamp
  lamp: number
  label: string
source variant_of(name: string)  needs client
source look(name: string): Lamp  needs client

component App
  resource headline: enum<\"calm\", \"sleep\"> = variant_of(name=\"headline\")
  resource glow = look(name=\"glow\")
  on started
    leave
  action leave
    if headline == \"sleep\" and glow.lamp > 1
      exit
";

/// Before a test's first step, a `given` of a read of the root, whole or
/// one field of it, is the answer the Experience starts with, and checks
/// clean; after it, it is refused at the read with the message and fix
/// that name the read, its source and the value as written.
#[test]
fn a_given_of_a_read_of_the_root_comes_before_the_first_step() {
    let tests = |steps: &str| Tested::new(WITH_HELD, format!("test \"it leaves\"\n{steps}  expect ended\n"));
    clean(&tests("  given headline = \"sleep\"\n  given glow.lamp = 2\n  event started\n").files());
    clean(&tests("  on phone\n  given glow = Lamp(lamp=2, label=\"a\")\n  event started\n").files());
    let cases = [
        (
            "  event started\n  given headline = \"sleep\"\n",
            "headline = \"sleep\"",
            "`headline` was asked when the Experience started; answer an ask made during the test with `variant_of answers …`",
            "Move this `given` above the test's first step, or answer the ask: `variant_of answers \"sleep\"`.",
        ),
        (
            "  event started\n  given glow.lamp = 2\n",
            "glow.lamp = 2",
            "`glow.lamp` was asked when the Experience started; answer an ask made during the test with `look answers …`",
            "Move this `given` above the test's first step, or answer the ask: `look answers lamp=2`.",
        ),
    ];
    for (steps, needle, message, fix) in cases {
        let source = tests(steps);
        let (line, column) = place(&source.tests, needle, 0);
        let found = refusals_of(&source.files());
        assert!(
            found.len() == 1 && found[0].id == "test.not_answered" && found[0].at.start.line == line && found[0].at.start.column == column,
            "{steps}: {found:#?}"
        );
        assert_eq!((found[0].message.as_str(), found[0].fix.as_str()), (message, fix), "{steps}");
    }
}

/// A root whose names a `given` cannot set: a state, derives worked out
/// from one thing a host answers (a read of the root, a count among them,
/// a field of a resource, a field of a key of a resource, a field of a
/// call's shape), and a derive worked out from two. The programs below
/// each add one step, `{step}`.
const WITH_WORKED_OUT: &str = "\
use access, count, customer from \"nuxie/person\"

event client started()

shape Price
  amount: number
  label: string

shape Customer
  plan: option<string>

resource prices: map(enum<\"annual\", \"monthly\">, Price)  needs client
resource deal: Price  needs client

component App
  resource who: Customer = customer()
  resource paid = access(\"pro\")
  state plan = \"free\"
  resource counted = count(\"opened\")
  derive pro = paid
  derive opened = counted
  derive busy = counted > 3 and who.plan == some(\"pro\")
  derive amount = prices[\"annual\"].amount
  derive offered = deal.amount
  on started
    leave
  action leave
    if not pro and opened < 9 and not busy and amount < 9 and offered < 9
      exit
";

/// The test of [`WITH_WORKED_OUT`], with a step to come, `{step}`.
const WORKED_OUT_TESTS: &str = "\
test \"it leaves\"
{step}
  event started
  expect ended
";

/// A `given` of a name the program holds or works out says what the name
/// is: of state, that the program's actions set it; of a derive worked out
/// from one thing a host answers, that read; of one worked out from more,
/// that it is worked out from other values. Each is at the `given`'s read.
/// The rule for the fix: a refusal whose fix names a `given` to write
/// (`GivenDerive`) names one that `given` takes, so the form in the fix,
/// written in place of the refused `given`, checks clean; one that cannot
/// name such a form keeps the general fix. A shape field of a resource,
/// or of one key of a resource that holds a map keyed by an enum, is one
/// a `given` sets, so the fix names that field.
#[test]
fn a_given_of_a_name_the_program_works_out_says_what_it_is() {
    use refusals::Written;
    let cases: [(&str, &str, &[&str], Option<(&str, &str)>); 6] = [
        ("given pro = false", "pro = false", &["`pro`", "`derive`", "`paid`"], Some(("paid", "false"))),
        ("given opened = 3", "opened = 3", &["`opened`", "`derive`", "`counted`"], Some(("counted", "3"))),
        ("given amount = 1", "amount = 1", &["`amount`", "`derive`", "`prices[\"annual\"].amount`"], Some(("prices[\"annual\"].amount", "1"))),
        ("given offered = 1", "offered = 1", &["`offered`", "`derive`", "`deal.amount`"], Some(("deal.amount", "1"))),
        ("given plan = \"pro\"", "plan = \"pro\"", &["`plan`", "`state`", "actions"], None),
        ("given busy = true", "busy = true", &["`busy`", "`derive`", "other values"], None),
    ];
    let program = |step: &str| Tested::new(WITH_WORKED_OUT, WORKED_OUT_TESTS.replace("{step}", &format!("  {step}")));
    for (step, needle, said, follow) in cases {
        let source = program(step);
        let (line, column) = place(&source.tests, needle, 0);
        let found = refusals_of(&source.files());
        assert!(
            found.len() == 1 && found[0].id == "test.not_answered" && found[0].at.start.line == line && found[0].at.start.column == column,
            "{step}: {found:#?}"
        );
        for words in said {
            assert!(found[0].message.contains(words), "{step}: {words} in {found:#?}");
        }
        // The form the fix names, between "`given " and " = …`".
        let named = found[0].fix.split_once("`given ").and_then(|(_, rest)| rest.split_once(" = …`")).map(|(form, _)| form.to_string());
        assert_eq!(found[0].written == Some(Written::GivenDerive), named.is_some(), "{step}: {found:#?}");
        assert_eq!(named.as_deref(), follow.map(|(form, _)| form), "{step}: {found:#?}");
        if let (Some(form), Some((_, value))) = (named, follow) {
            clean(&program(&format!("given {form} = {value}")).files());
        }
    }
    // A field of one key of a resource is given as it is read.
    clean(&program("given prices[\"annual\"].amount = 1").files());
}

/// A `given`'s value is typed against the type the program reads its row
/// as: `who.plan` is read as an `option<string>`.
#[test]
fn a_given_of_another_type() {
    let held = Tested::new(WITH_TEST, WITH_TEST_TESTS.replace("given who.plan = \"free\"", "given who.plan = 3").replace("{step}\n", ""));
    refused_test(&held, "type.mismatch", "3\n");
}

/// A test's value is written out.
#[test]
fn test_value_not_fixed() {
    let held = Tested::new(WITH_TEST, WITH_TEST_TESTS.replace("given yearly.owned = false", "given yearly.owned = yearly.owned").replace("{step}\n", ""));
    refused_test(&held, "test.value_not_fixed", "yearly.owned\n");
    // Written out is one rule, the checker's: a choice between values
    // written out is worked out, so it is not.
    let chosen = Tested::new(WITH_TEST, WITH_TEST_TESTS.replace("given yearly.owned = false", "given yearly.owned = true ? false : true").replace("{step}\n", ""));
    refused_test(&chosen, "test.value_not_fixed", "true ?");
}

/// What a step names is found as every other name is, and refused with
/// the ids the rest of the program uses.
#[test]
fn a_test_step_names_what_the_program_declares() {
    refused_test(&with_step("expect route away"), "path.unknown", "away");
    refused_test(&with_step("expect route plan"), "path.unknown", "plan\n");
    refused_test(&with_step("expect owed nothing"), "name.unknown", "nothing");
    refused_test(&with_step("expect owed plan"), "name.wrong_role", "plan\n");
    refused_test(&with_step("purchase answers state=\"completed\""), "test.answer_fields", "state=\"completed\"");
    refused_test(&with_step("purchase fails \"lost\""), "enum.not_member", "\"lost\"");
    refused_test(&with_step("paying answers status=\"completed\""), "name.unknown", "paying");
    let held = Tested::new(WITH_TEST, WITH_TEST_TESTS.replace("given yearly.owned = false", "given yearly.owned = \"yes\"").replace("{step}\n", ""));
    refused_test(&held, "type.mismatch", "\"yes\"");
    let twice = Tested::new(WITH_TEST, WITH_TEST_TESTS.replace("{step}\n", "\ntest \"it opens\"\n  event started\n"));
    refused_test_nth(&twice, "name.declared_twice", "\"it opens\"", 1);
}

/// The root with a test, holding a state or a derive of each type
/// `expect state` reads: the programs below each add one step, `{step}`.
fn with_state(step: &str) -> Tested {
    let main = WITH_TEST
        .replace(
            "use product, purchase from \"nux/store\"\n",
            "use product, purchase from \"nux/store\"\n\nshape Price\n  amount: number\n  label: string\n\nresource prices: map(enum<\"annual\", \"monthly\">, number)  needs client\n",
        )
        .replace(
            "  state plan: enum<\"annual\", \"monthly\"> = \"annual\"\n",
            "  state plan: enum<\"annual\", \"monthly\"> = \"annual\"\n  state seen = false\n  state names: string[] = [\"a\"]\n  state offer: option<Price> = none\n  derive costs = prices\n  derive greeting = seen ? \"back\" : \"hi\"\n",
        );
    Tested::new(main, WITH_TEST_TESTS.replace("{step}", &format!("  {step}")))
}

/// `expect state` reads a state or a derive of the root, whole or down
/// its fields, keys and items, and compares it with a value of the type
/// it reaches, written out.
#[test]
fn expect_state_reads_a_state_or_a_derive() {
    for step in [
        "expect state seen == true",
        "expect state plan == \"monthly\"",
        "expect state names == [\"a\", \"b\"]",
        "expect state names[0] == \"a\"",
        "expect state offer == none",
        "expect state offer == Price(amount=1, label=\"x\")",
        "expect state offer.label == \"x\"",
        "expect state costs[\"annual\"] == 4.99",
        "expect state greeting == \"hi\"",
    ] {
        clean(&with_state(step).files());
    }
}

/// What `expect state` names is found as every other name is; what it
/// reads below it is held to the type each part reaches; and its value
/// is typed against what it reads, and written out. Each refusal is at
/// the one thing wrong, with the remedy of its place.
#[test]
fn expect_state_refusals() {
    use refusals::Written;
    let cases: [(&str, &str, &str, Option<Written>); 13] = [
        ("expect state nothing == true", "name.unknown", "nothing", Some(Written::UnknownHeld)),
        ("expect state home == true", "name.wrong_role", "home ==", Some(Written::ExpectStateRoute)),
        ("expect state leave == true", "name.wrong_role", "leave ==", Some(Written::ExpectStateRole)),
        ("expect state seen == 3", "type.mismatch", "3\n", Some(Written::SetExpect)),
        ("expect state seen == seen", "test.value_not_fixed", "seen\n", Some(Written::ExpectStateValue)),
        ("expect state seen == not false", "test.value_not_fixed", "not false", Some(Written::ExpectStateValue)),
        ("expect state costs[plan] == 1", "test.value_not_fixed", "plan] == 1", Some(Written::ExpectStateKey)),
        ("expect state names[-1] == \"a\"", "test.value_not_fixed", "-1]", Some(Written::ExpectStateItem)),
        ("expect state seen.label == 1", "type.mismatch", "label ==", Some(Written::ExpectStateNoField)),
        ("expect state seen[0] == true", "type.mismatch", "0] ==", Some(Written::ExpectStateNotIndexable)),
        ("expect state offer.price == 1", "shape.unknown_field", "price ==", None),
        ("expect state seen < true", "syntax.expected", "< true", None),
        ("expect state offer?.label == \"x\"", "syntax.expected", "label ==", None),
    ];
    for (step, id, needle, written) in cases {
        let source = with_state(step);
        let at = source.tests.find(step).unwrap();
        let (line, column) = place(&source.tests, needle, source.tests[..at].matches(needle).count());
        let found = refusals_of(&source.files());
        assert!(
            found.len() == 1 && found[0].id == id && found[0].at.start.line == line && found[0].at.start.column == column,
            "{step}: expected only {id} at {line}:{column}, found {found:#?}"
        );
        assert_eq!(found[0].written, written, "{step}: {found:#?}");
        assert!(!found[0].fix.is_empty(), "{step}: {found:#?}");
    }
    // A route offers `expect route` in its place, as an edit.
    let found = refusals_of(&with_state("expect state home == true").files());
    assert_eq!(found[0].write.as_ref().map(|edit| edit.text.as_str()), Some("expect route home"), "{found:#?}");
    // A read the form does not take, and a step with no `==`, show the
    // whole form.
    for (step, needle) in [("expect state length(names) == 1", "length(names)"), ("expect state seen true", "true")] {
        let source = with_state(step);
        let at = source.tests.find(step).unwrap();
        let (line, column) = place(&source.tests, needle, source.tests[..at].matches(needle).count());
        let found = refusals_of(&source.files());
        assert!(
            found.len() == 1 && found[0].id == "syntax.expected" && found[0].at.start.line == line && found[0].at.start.column == column,
            "{step}: expected only syntax.expected at {line}:{column}, found {found:#?}"
        );
        assert!(found[0].message.contains("expect state"), "{step}: {found:#?}");
    }
}

/// A root whose test makes three sends: one declared in its own
/// file, with a parameter that is an enum and one that may be `none`, and
/// one from each of two libraries, `track` with a rest. The programs below
/// each add one step, `{step}`.
const WITH_SEND: &str = "\
use track from \"nuxie/person\"
use exposed from \"nuxie/experiments\"

routes nav
  home \"/\"

event client started()

send shown(name: string, count: number, size: enum<\"small\", \"large\">, note: option<string>)  needs server
fn twice(x: number): number = x * 2
shape Pong
  ok: boolean
shape Opened
  place: string
send ping(): Pong  needs client

component App
  state seen = false
  on started
    open
  action open
    shown(name=\"a\", count=1, size=\"small\", note=none)
    track(\"opened\", props=Opened(place=\"home\"))
    exposed(\"headline\")
    nav = push(nav, path(\"home\"))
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
";

fn with_send(step: &str) -> Tested {
    Tested::new(WITH_SEND, format!("test \"it opens\"\n  event started\n  {step}\n"))
}

/// `expect sent` names a send in reach of the root, its own file's or a
/// library's, with no fields, one, or several, a value of an enum or
/// `none` among them; `expect not sent` names one alone.
#[test]
fn expect_sent_names_a_send_in_reach() {
    for step in [
        "expect sent shown",
        "expect sent shown name=\"a\"",
        "expect sent shown name=\"a\" count=1 size=\"small\"",
        "expect sent shown note=none",
        "expect sent track name=\"opened\"",
        "expect sent track name=\"opened\" props.place=\"home\"",
        "expect sent exposed name=\"headline\"",
        "expect not sent shown",
        "expect not sent exposed",
    ] {
        clean(&with_send(step).files());
    }
}

/// What `expect sent` and `expect not sent` name is found as every other
/// name is, each field is a parameter of the send, once, and each value
/// is typed against its parameter and written out. Each refusal is at the
/// one thing wrong, with the remedy of its place and the number of ways
/// it offers.
#[test]
fn expect_sent_refusals() {
    use refusals::Written;
    let cases: [(&str, &str, &str, Option<Written>, usize); 15] = [
        ("expect sent zzzzzz", "name.unknown", "zzzzzz", Some(Written::UnknownSent), 3),
        ("expect sent leave", "name.wrong_role", "leave\n", Some(Written::ExpectSentRole), 1),
        ("expect sent twice", "name.wrong_role", "twice\n", Some(Written::ExpectSentRole), 1),
        ("expect sent seen", "name.wrong_role", "seen\n", Some(Written::ExpectSentRole), 1),
        ("expect not sent ping", "name.wrong_role", "ping\n", Some(Written::ExpectSentCall), 2),
        ("expect sent shown title=\"a\"", "test.sent", "title", Some(Written::SentFieldUnknown), 1),
        ("expect sent track where=\"home\"", "test.sent", "where=\"home\"\n", Some(Written::SentFieldUnknown), 1),
        ("expect sent shown name=\"a\" name=\"b\"", "test.sent", "name=\"b\"", Some(Written::SentFieldTwice), 1),
        ("expect sent shown count=\"a\"", "type.mismatch", "\"a\"\n", Some(Written::SetSent), 1),
        ("expect sent shown size=\"large2\"", "enum.not_member", "\"large2\"", Some(Written::TextNotMember), 1),
        ("expect sent shown count=twice(1)", "test.value_not_fixed", "twice(1)", Some(Written::ExpectSentValue), 1),
        ("expect sent \"shown\"", "syntax.expected", "\"shown\"", Some(Written::ExpectSentQuoted), 1),
        ("expect not sent shown name=\"a\"", "syntax.expected", "name=\"a\"", Some(Written::ExpectNotSentFields), 2),
        ("expect event \"shown\"", "foreign.expect_event", "expect event", None, 1),
        ("expect tracked shown", "foreign.expect_tracked", "expect tracked", None, 1),
    ];
    for (step, id, needle, written, ways) in cases {
        let source = with_send(step);
        let at = source.tests.find(step).unwrap();
        let (line, column) = place(&source.tests, needle, source.tests[..at].matches(needle).count());
        let found = refusals_of(&source.files());
        assert!(
            found.len() == 1 && found[0].id == id && found[0].at.start.line == line && found[0].at.start.column == column,
            "{step}: expected only {id} at {line}:{column}, found {found:#?}"
        );
        assert_eq!((found[0].written, found[0].ways), (written, ways), "{step}: {found:#?}");
        assert!(!found[0].fix.is_empty(), "{step}: {found:#?}");
    }
    // A name spelled near one send is given the edit to it.
    let found = refusals_of(&with_send("expect sent shwon").files());
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!((found[0].id, found[0].write.as_ref().map(|edit| edit.text.as_str())), ("name.unknown", Some("shown")), "{found:#?}");
    // With nothing after it, each form is refused on its own line with
    // the whole form.
    for step in ["expect sent", "expect not sent"] {
        let source = with_send(step);
        let (line, _) = place(&source.tests, step, 0);
        let found = refusals_of(&source.files());
        assert!(found.len() == 1 && found[0].id == "syntax.expected" && found[0].at.start.line == line, "{step}: {found:#?}");
        assert_eq!(found[0].written, Some(Written::ExpectSentForm), "{step}: {found:#?}");
    }
    // `not` names only `sent` after it.
    let found = refusals_of(&with_send("expect not shown").files());
    assert!(found.len() == 1 && found[0].id == "syntax.expected", "{found:#?}");
}

/// A root whose test sends three sends with an answer type into
/// mutations: two of its own, one with parameters and one with none, and
/// `purchase`, handed a product read; and a map of codes a host answers.
/// The programs below each add one step, `{step}`.
const WITH_CALL: &str = "\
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
send shown(name: string)  needs server
fn twice(x: number): number = x * 2
resource codes: map(enum<\"annual\", \"monthly\">, Code)  needs client

component App
  resource yearly = product(ios=\"a.yearly\")
  derive catalog = codes
  derive cheaper = catalog
  state chosen: enum<\"annual\", \"monthly\"> = \"annual\"
  mutation redeemed: Done
  mutation bought: Purchase  then leave
  on started
    open
  action open
    send redeemed = redeem(code=\"SPRING\", count=1)
    shown(name=\"a\")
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
";

fn with_call(step: &str) -> Tested {
    Tested::new(WITH_CALL, format!("test \"it opens\"\n  event started\n  {step}\n"))
}

/// `expect called` names a send with an answer type in reach of the root,
/// its own file's or a library's, with no parameters, one or
/// several, each written out or one key of what a host answers, by the
/// root's `derive` or the resource read whole, or a field of that key;
/// `expect not called` names one alone; and a `given` names one key of
/// what a host answers, or a field of it.
#[test]
fn expect_called_names_an_extern_in_reach() {
    for step in [
        "expect called redeem",
        "expect called ping",
        "expect called redeem code=\"SPRING\"",
        "expect called redeem code=\"SPRING\" count=1",
        "expect called purchase product.id=\"a.yearly\"",
        "expect called redeem code=catalog[\"monthly\"].code",
        "expect called redeem code=codes[\"monthly\"].code",
        "expect not called redeem",
        "expect not called purchase",
        "given catalog[\"monthly\"].label = \"Monthly\"",
    ] {
        clean(&with_call(step).files());
    }
    // A product read is given before the test's first step.
    clean(&Tested::new(WITH_CALL, "test \"it opens\"\n  given yearly.price = \"$59.99\"\n  event started\n").files());
}

/// What `expect called` and `expect not called` name is found as every
/// other name is, each parameter is one the send declares, once, and
/// each value is typed against its parameter and written out or one key
/// of what a host answers. Each refusal is at the one thing wrong, with
/// the remedy of its place and the number of ways it offers.
#[test]
fn expect_called_refusals() {
    use refusals::Written;
    let cases: [(&str, &str, &str, Option<Written>, usize); 17] = [
        ("expect called zzzzzz", "name.unknown", "zzzzzz", Some(Written::UnknownExtern), 3),
        ("expect called leave", "name.wrong_role", "leave\n", Some(Written::ExpectCalledRole), 1),
        ("expect called chosen", "name.wrong_role", "chosen\n", Some(Written::ExpectCalledRole), 1),
        ("expect called shown", "name.wrong_role", "shown\n", Some(Written::ExpectCalledSend), 1),
        ("expect called redeem title=\"a\"", "test.called", "title", Some(Written::CalledParamUnknown), 1),
        ("expect called redeem code=\"a\" code=\"b\"", "test.called", "code=\"b\"", Some(Written::CalledParamTwice), 1),
        ("expect called redeem count=\"a\"", "type.mismatch", "\"a\"\n", Some(Written::SetCalled), 1),
        ("expect called redeem count=twice(1)", "test.value_not_fixed", "twice(1)", Some(Written::ExpectCalledValue), 1),
        ("expect called redeem code=cheaper[\"annual\"].code", "test.not_answered", "cheaper[\"annual\"]", Some(Written::HostKeyDerive), 1),
        ("expect called redeem code=catalog[chosen].code", "test.value_not_fixed", "chosen]", Some(Written::HostKeyKey), 1),
        ("given cheaper[\"annual\"].label = \"x\"", "test.not_answered", "cheaper[\"annual\"]", Some(Written::HostKeyDerive), 1),
        ("given catalog = 1", "test.not_answered", "catalog = 1", Some(Written::HostKeyNoKey), 1),
        ("expect called \"redeem\"", "syntax.expected", "\"redeem\"", Some(Written::ExpectCalledQuoted), 1),
        ("expect not called redeem code=\"a\"", "syntax.expected", "code=\"a\"", Some(Written::ExpectNotCalledFields), 2),
        ("expect not sent ping", "name.wrong_role", "ping\n", Some(Written::ExpectSentCall), 2),
        ("expect sent redeem", "name.wrong_role", "redeem\n", Some(Written::ExpectSentCall), 2),
        ("expect queued redeem", "foreign.expect_queued", "expect queued", None, 1),
    ];
    for (step, id, needle, written, ways) in cases {
        let source = with_call(step);
        let at = source.tests.find(step).unwrap();
        let (line, column) = place(&source.tests, needle, source.tests[..at].matches(needle).count());
        let found = refusals_of(&source.files());
        assert!(
            found.len() == 1 && found[0].id == id && found[0].at.start.line == line && found[0].at.start.column == column,
            "{step}: expected only {id} at {line}:{column}, found {found:#?}"
        );
        assert_eq!((found[0].written, found[0].ways), (written, ways), "{step}: {found:#?}");
        assert!(!found[0].fix.is_empty(), "{step}: {found:#?}");
    }
    // The key the message shows is written as an author writes one,
    // quoted.
    let found = refusals_of(&with_call("expect called redeem count=twice(1)").files());
    assert!(found[0].message.contains("`prices[\"annual\"]`") && !found[0].message.contains("[annual]"), "{found:#?}");
    // With nothing after it, each form is refused on its own line with
    // the whole form.
    for step in ["expect called", "expect not called"] {
        let source = with_call(step);
        let (line, _) = place(&source.tests, step, 0);
        let found = refusals_of(&source.files());
        assert!(found.len() == 1 && found[0].id == "syntax.expected" && found[0].at.start.line == line, "{step}: {found:#?}");
        assert_eq!(found[0].written, Some(Written::ExpectCalledForm), "{step}: {found:#?}");
    }
}

/// `enum` written alone lists no values, and a handed-in resource holds no
/// lines: a parameter typed `enum` is refused at `enum` with the rule's own
/// fix (`enum.member_unquoted`), and a `test answers` line under a resource
/// the app hands in is refused as indented under it.
#[test]
fn enum_type_and_test_answers_refused() {
    let main = "use seat from \"seats\"\n\nevent client started()\n\ncomponent App\n  resource chosen = seat(\"window\")\n  on started\n    leave\n  action leave\n    exit\n";
    let typed = "source seat(kind: enum): string  needs client\n";
    let found = refusals_of(&[("main.pr", main), ("seats.pr", typed)]);
    let (line, column) = place(typed, "enum)", 0);
    let refusal = found.iter().find(|refusal| refusal.id == "enum.member_unquoted").unwrap_or_else(|| panic!("{found:#?}"));
    assert_eq!((refusal.file.as_str(), refusal.at.start.line, refusal.at.start.column), ("seats", line, column), "{found:#?}");
    assert_eq!(refusal.written, None, "{found:#?}");
    let main = "use seats from \"seats\"\n\nevent client started()\n\ncomponent App\n  derive chosen = seats[\"window\"]\n  on started\n    leave\n  action leave\n    exit\n";
    let answered = "resource seats: map(enum<\"window\", \"aisle\">, string)  needs client\n  test answers code = \"w1\"\n";
    refused_at(&[("main.pr", main), ("seats.pr", answered)], "syntax.bad_indent", "seats", "test answers", 0);
}

/// `expect text`, `expect has` and `expect missing` name an element of a
/// Screen the root presents, wherever its view puts it, and `expect text`
/// compares its words with text written out.
#[test]
fn element_steps_read_each_element() {
    for step in [
        "expect text \"title\" == \"Choose a plan\"",
        "expect text \"note\" == \"x\"",
        "expect text \"label\" == \"Pick one\"",
        "expect text \"close\" == \"Close\"",
        "expect text \"error\" == \"It failed\"",
        "expect text \"deep\" == \"Deep\"",
        "expect text \"ready\" == \"Ready\"",
        "expect text \"far\" == \"Elsewhere\"",
        "expect text \"title\" == `Choose a plan`",
        "expect text \"card\" == \"Annual\"",
        "expect has \"mark\"",
        "expect has \"error\"",
        "expect missing \"deep\"",
        "expect has \"ready\"",
        "expect has \"empty\"",
        "expect missing \"far\"",
        "expect has \"partly\"",
        // An `if` inside the element, around what gives no words, does
        // not change the lines `expect text` reads.
        "expect text \"framed\" == \"Annual\"",
        "expect has \"framed\"",
        "tap \"close\"",
    ] {
        clean(&with_element_step(step).files());
    }
}

/// Each refusal of a step that names an element, by its data: its id, the
/// text it covers the start of, the remedy of its place, and how many ways
/// that remedy offers.
#[test]
fn element_step_refusals() {
    use refusals::Written;
    let cases: [(&str, &str, &str, Option<Written>, usize); 8] = [
        ("expect has \"titel\"", "test.unknown_id", "\"titel\"", Some(Written::UnknownId), 2),
        ("tap \"titel\"", "test.unknown_id", "\"titel\"", Some(Written::UnknownId), 2),
        ("expect text \"title\" != \"Choose a plan\"", "syntax.expected", "!=", Some(Written::ExpectTextForm), 1),
        ("expect text \"title\" \"Choose a plan\"", "syntax.expected", "\"Choose a plan\"", Some(Written::ExpectTextForm), 1),
        ("expect text \"title\" ==", "syntax.expected", "==\n", Some(Written::ExpectTextForm), 1),
        ("expect text \"title\" == note", "test.value_not_fixed", "note\n", Some(Written::ExpectTextValue), 1),
        ("expect text \"title\" == `${note}`", "test.value_not_fixed", "`${note}`", Some(Written::ExpectTextValue), 1),
        ("expect text \"empty\" == \"\"", "test.no_text", "\"empty\"", Some(Written::NoText), 3),
    ];
    for (step, id, needle, written, ways) in cases {
        let source = with_element_step(step);
        let at = source.tests.find(step).unwrap();
        let (line, column) = place(&source.tests, needle, source.tests[..at].matches(needle).count());
        let found = refusals_of(&source.files());
        assert!(
            found.len() == 1 && found[0].id == id && found[0].at.start.line == line && found[0].at.start.column == column,
            "{step}: expected only {id} at {line}:{column}, found {found:#?}"
        );
        assert_eq!(found[0].written, written, "{step}: {found:#?}");
        assert_eq!(found[0].ways, ways, "{step}: {found:#?}");
        assert!(found[0].write.is_none(), "{step}: {found:#?}");
    }
}

#[test]
fn a_test_step_names_no_row() {
    let source = rows("      for plan in plans key=plan.id\n        Row(title=plan.title, place=0, choose=close) id=\"row\"\n");
    let program = Tested::new(source, "test \"a step names a row\"\n  event started\n  tap \"row\"\n  expect ended\n");
    refused_test(&program, "test.not_built", "\"row\"");
}

/// A program that works out a derive from the connection alone: whole, a
/// field of it, and the connection itself.
const WITH_CONNECTION: &str = "\
use Device, device from \"nux/app\"

event client started()

component App
  derive connected = device.onLine
  derive link = device
  on started
    leave
  action leave
    if connected and link.onLine
      exit
";

/// A `given` of a derive worked out from the connection alone, whole or a
/// field of it, is refused as a `given` of the connection is: the steps
/// `offline` and `online` set it. The message names the derive and what it
/// is worked out from, and the fix names the steps and no `given`, so the
/// fix followed, `offline` in place of the `given`, checks clean.
#[test]
fn a_given_of_a_derive_of_the_connection_is_set_by_the_steps() {
    let program = |step: &str| Tested::new(WITH_CONNECTION, WORKED_OUT_TESTS.replace("{step}", &format!("  {step}")));
    let cases: [(&str, &str, &[&str]); 3] = [
        ("given connected = false", "connected = false", &["`connected`", "`device.onLine`", "`offline`", "`online`"]),
        ("given link = Device(onLine=false, prefersReducedMotion=false)", "link = Device", &["`link`", "`device`", "`offline`", "`online`"]),
        ("given link.onLine = false", "link.onLine = false", &["`link`", "`device`", "`offline`", "`online`"]),
    ];
    for (step, needle, said) in cases {
        let source = program(step);
        let (line, column) = place(&source.tests, needle, 0);
        let found = refusals_of(&source.files());
        assert!(
            found.len() == 1 && found[0].id == "test.given_connection" && found[0].at.start.line == line && found[0].at.start.column == column,
            "{step}: {found:#?}"
        );
        for words in said {
            assert!(found[0].message.contains(words), "{step}: {words} in {found:#?}");
        }
        assert!(!found[0].fix.contains("`given "), "{step}: the fix names no `given` to write: {found:#?}");
        assert!(found[0].fix.contains("`offline`") && found[0].fix.contains("`online`"), "{step}: {found:#?}");
        clean(&program("offline").files());
    }
}

/// A `given` of a derive worked out from `device.prefersReducedMotion`, or
/// `.prefersReducedMotion` on a derive aliasing whole `device`, is refused as
/// `test.given_preference` and names `prefer prefers-reduced-motion`.
#[test]
fn a_given_of_a_derive_of_reduced_motion_is_set_by_prefer() {
    let main = "\
use Device, device from \"nux/app\"

event client started()

component App
  derive calm = device.prefersReducedMotion
  derive link = device
  on started
    leave
  action leave
    if calm and link.prefersReducedMotion
      exit
";
    let program = |step: &str| Tested::new(main, WORKED_OUT_TESTS.replace("{step}", &format!("  {step}")));
    let cases: [(&str, &str, &[&str]); 2] = [
        ("given calm = true", "calm = true", &["`calm`", "`device.prefersReducedMotion`", "`prefer prefers-reduced-motion reduce`"]),
        ("given link.prefersReducedMotion = true", "link.prefersReducedMotion = true", &["`link`", "`device`", "`prefer prefers-reduced-motion reduce`"]),
    ];
    for (step, needle, said) in cases {
        let source = program(step);
        let (line, column) = place(&source.tests, needle, 0);
        let found = refusals_of(&source.files());
        assert!(
            found.len() == 1 && found[0].id == "test.given_preference" && found[0].at.start.line == line && found[0].at.start.column == column,
            "{step}: {found:#?}"
        );
        for words in said {
            assert!(found[0].message.contains(words), "{step}: {words} in {found:#?}");
        }
        assert!(!found[0].fix.contains("`given "), "{step}: the fix names no `given` to write: {found:#?}");
        assert!(
            found[0].fix.contains("`prefer prefers-reduced-motion reduce`") && found[0].fix.contains("`prefer prefers-reduced-motion no-preference`"),
            "{step}: {found:#?}"
        );
        clean(&program("prefer prefers-reduced-motion reduce").files());
    }
}

/// A test gives a count as it gives any read of the root, before its
/// first step; the call is refused with the read to give, and nothing
/// answers a count, which is never asked.
#[test]
fn a_test_gives_a_count_by_its_read() {
    let main = counted("    if shown < 3\n      offered = true\n");
    let tests = |step: &str| format!("test \"it shows\"\n{step}  event app_opened\n  expect state offered == true\n");
    clean(&Tested::new(main.clone(), tests("  given shown = 2\n")).files());
    let call = Tested::new(main.clone(), tests("  given count(\"offer_shown\") = 2\n"));
    refused_test(&call, "name.wrong_role", "count(");
    let refusals = refusals_of(&call.files());
    assert_eq!(refusals[0].fix, "Give the read: `given shown = 2`.");
    let answers = Tested::new(main.clone(), tests("  count answers 2\n"));
    refused_test(&answers, "test.not_answered", "count answers");
    let refusals = refusals_of(&answers.files());
    assert_eq!(
        (refusals[0].message.as_str(), refusals[0].fix.as_str()),
        ("`count` is never asked, so no answer is waiting for it", "Say the number the test starts from: `given shown = 2`.")
    );
    // After the first step, a count is moved by the steps that track.
    let later = Tested::new(main, "test \"it shows\"\n  event app_opened\n  given shown = 2\n  expect state offered == true\n");
    refused_test(&later, "test.not_answered", "shown");
    let refusals = refusals_of(&later.files());
    assert_eq!(refusals[0].fix, "Move this `given` above the test's first step.");
}

/// The base the tests of a test's size, scheme and text size change: a
/// root that shows one page when it hears `started`.
const SETTINGS_BASE: &str = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
";

/// [`SETTINGS_BASE`] with one test, `lines` before its steps, and `top`
/// at the top of its test file.
fn set_steps(top: &str, lines: &str) -> Tested {
    Tested::new(SETTINGS_BASE, format!("{top}test \"home opens\"\n{lines}  event started\n  expect route home\n"))
}

/// `size`, `prefer` and `text-size` before a test's first step, at the top
/// of its test file, and between steps are each a step a test runs.
#[test]
fn a_tests_size_scheme_and_text_size_compile() {
    clean(&set_steps("", "  size 390x844\n  prefer prefers-color-scheme dark\n  text-size 23\n").files());
    clean(&set_steps("size 390x844\nprefer prefers-color-scheme light\ntext-size 17.5\n\n", "").files());
    clean(&Tested::new(SETTINGS_BASE, "test \"home opens\"\n  event started\n  size 390x844\n  prefer prefers-color-scheme dark\n  text-size 23\n  expect route home\n").files());
    // The same kind once before the first step and again after a step is
    // a change.
    clean(&Tested::new(SETTINGS_BASE, "test \"home opens\"\n  size 390x844\n  event started\n  size 844x390\n  expect route home\n").files());
    // Once on each device.
    clean(&set_steps("", "  on phone\n  size 390x844\n  on ipad\n  size 820x1180\n  app opens\n").files());
}

/// `size` takes two whole numbers with an `x` between them, each above
/// zero: anything else is refused at what is written after it, or at
/// `size` when nothing is.
#[test]
fn a_size_not_written_as_a_width_x_a_height_is_refused_at_what_is_written() {
    refused_test(&set_steps("", "  size 390 844\n"), "test.size", "390 844");
    refused_test(&set_steps("", "  size 390.5x844\n"), "test.size", "390.5x844");
    refused_test(&set_steps("", "  size 0x844\n"), "test.size", "0x844");
    refused_test(&set_steps("", "  size\n"), "test.size", "size");
    refused_test(&set_steps("size 390,844\n\n", ""), "test.size", "390,844");
}

/// `prefer` names `prefers-color-scheme` (`dark` or `light`) or
/// `prefers-reduced-motion` (`reduce` or `no-preference`): a value alone is
/// refused at the value, and another name at the name, with a message that
/// says what `prefer` takes.
#[test]
fn a_prefer_of_an_unknown_preference_or_value_is_refused() {
    refused_test(&set_steps("", "  prefer dark\n"), "test.prefer", "dark");
    refused_test(&set_steps("", "  prefer reduce\n"), "test.prefer", "reduce");
    let contrast = set_steps("", "  prefer prefers-contrast more\n");
    refused_test(&contrast, "test.prefer", "prefers-contrast");
    let refusals = refusals_of(&contrast.files());
    assert_eq!(
        refusals.iter().map(|refusal| refusal.message.as_str()).collect::<Vec<_>>(),
        ["`prefer` takes `prefers-color-scheme` (dark or light) or `prefers-reduced-motion` (reduce or no-preference), and not `prefers-contrast`"],
        "{refusals:#?}"
    );
    refused_test(&set_steps("", "  prefer prefers-color-scheme dim\n"), "test.prefer", "dim");
    refused_test(&set_steps("", "  prefer prefers-reduced-motion true\n"), "test.prefer", "true");
    refused_test(&set_steps("", "  prefer reduce-motion\n"), "test.prefer", "reduce-motion");
}

/// `text-size` is a number of points above zero.
#[test]
fn a_text_size_that_is_not_a_number_above_zero_is_refused() {
    refused_test(&set_steps("", "  text-size large\n"), "test.text_size", "large");
    refused_test(&set_steps("", "  text-size 0\n"), "test.text_size", "0");
}

/// Before a test's first step each kind is written once for each device;
/// the second is refused at its word, with the first named.
#[test]
fn a_setting_written_twice_before_the_first_step_is_refused_at_the_second() {
    let twice = set_steps("", "  size 390x844\n  size 320x568\n");
    refused_test_nth(&twice, "test.set_twice", "size", 1);
    let refusals = refusals_of(&twice.files());
    assert_eq!(refusals[0].message, "this test gives `size` before its first step already", "{refusals:#?}");
    assert_eq!(refusals[0].also.len(), 1, "{refusals:#?}");
    refused_test_nth(&set_steps("", "  prefer prefers-color-scheme dark\n  prefer prefers-color-scheme light\n"), "test.set_twice", "prefer prefers", 1);
    refused_test_nth(&set_steps("", "  prefer prefers-reduced-motion reduce\n  prefer prefers-reduced-motion no-preference\n"), "test.set_twice", "prefer prefers", 1);
    refused_test_nth(&set_steps("", "  on phone\n  text-size 20\n  text-size 23\n  app opens\n"), "test.set_twice", "text-size", 1);
    let top = set_steps("size 390x844\nsize 320x568\n\n", "");
    refused_test_nth(&top, "test.set_twice", "size", 1);
    assert_eq!(refusals_of(&top.files())[0].message, "`main.test.pr` gives `size` at its top already");
}

/// A line that sets what a test file's tests start with, written at the
/// top of a file that is not a test file, is refused at its word.
#[test]
fn a_setting_outside_a_test_file_is_refused() {
    let main = format!("size 390x844\n\n{SETTINGS_BASE}");
    refused_at(&[("main.pr", main.as_str())], "test.file", "main", "size", 0);
}

/// A line at the top of a test file sets every test in it that writes no
/// line of its kind, and a test's own line before its first step wins.
#[test]
fn a_test_files_leading_line_reaches_its_tests_and_loses_to_a_tests_own() {
    const HEADER: Header<'static> = Header { app: "app", experience: "settings", version: 1 };
    let tests = "\
size 390x844
prefer prefers-color-scheme dark

test \"home opens\"
  event started
  expect route home

test \"home opens on a small phone\"
  size 320x568
  text-size 23
  event started
  expect route home
";
    let files = [("main.pr", SETTINGS_BASE), ("main.test.pr", tests)];
    let (_, compiled) = primer_compile::compile_with_tests(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let [first, second] = compiled.as_slice() else { panic!("two tests: {compiled:#?}") };
    assert_eq!(first.settings, primer_compile::TestSettings { size: Some((390, 844)), dark: Some(true), reduce_motion: None, text_size: None });
    assert_eq!(second.settings, primer_compile::TestSettings { size: Some((320, 568)), dark: Some(true), reduce_motion: None, text_size: Some(23.0) });
    // A line after a step is a step of the test, not what it starts with.
    let later = "test \"home opens\"\n  event started\n  size 320x568\n  expect route home\n";
    let files = [("main.pr", SETTINGS_BASE), ("main.test.pr", later)];
    let (_, compiled) = primer_compile::compile_with_tests(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(compiled[0].settings, primer_compile::TestSettings::default());
    assert!(compiled[0].steps.iter().any(|step| step.act == primer_compile::Act::Size { width: 320, height: 568 }), "{:#?}", compiled[0].steps);
}

/// A line at a test file's top written after a test is the file's as much
/// as one before its tests: both tests start at its size.
#[test]
fn a_test_files_line_after_a_test_sets_every_test_in_it() {
    const HEADER: Header<'static> = Header { app: "app", experience: "settings", version: 1 };
    let tests = "\
test \"home opens\"
  event started
  expect route home

size 390x844

test \"home opens again\"
  event started
  expect route home
";
    let files = [("main.pr", SETTINGS_BASE), ("main.test.pr", tests)];
    let (_, compiled) = primer_compile::compile_with_tests(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let sizes: Vec<Option<(u32, u32)>> = compiled.iter().map(|test| test.settings.size).collect();
    assert_eq!(sizes, [Some((390, 844)), Some((390, 844))]);
}

/// A second `size` at a test file's top, one before its test and one after
/// it, is refused at the second, as the file's.
#[test]
fn a_second_size_at_a_test_files_top_after_a_test_is_refused() {
    let program = Tested::new(SETTINGS_BASE, "size 390x844\n\ntest \"home opens\"\n  event started\n  expect route home\n\nsize 320x568\n");
    refused_test_nth(&program, "test.set_twice", "size", 1);
    let refusals = refusals_of(&program.files());
    assert_eq!(refusals[0].message, "`main.test.pr` gives `size` at its top already", "{refusals:#?}");
}

/// A root the reader refused a line of says nothing to a test of what
/// that line may have held: a test that expects a route and an owed
/// action the root does not show is refused only at the root's line, the
/// reader's. With the line read, the same test is refused at what it
/// names.
#[test]
fn a_test_of_a_root_with_a_refused_line_names_none_of_its_routes_or_actions() {
    let root = |view: &str| {
        format!(
            "\
routes nav
  home \"/\"

event client started()

component App
  state count = 0
  on started
    open
  action open
    count = 1
  action leave
    exit
  {view}
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
"
        )
    };
    let tests = "test \"home opens\"\n  event started\n  expect route home\n  expect owed finish\n";
    let broken = Tested::new(root("on event \"open\""), tests);
    let refusals = refusals_of(&broken.files());
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert_eq!(refusals[0].file, "main", "{refusals:#?}");
    assert!(refusals::reader_gives(refusals[0].id), "{refusals:#?}");
    // With the root's line read, the test is refused at the action it
    // names, and its route is the root's.
    refused_test(&Tested::new(root("view"), tests), "name.unknown", "finish");
}

const GESTURE_REFUSAL_BASE: &str = "\
routes nav
  home \"/\"

event client started()

component App
  state count = 0

  on started
    open

  action open
    nav = push(nav, path(\"home\"))

  action bump
    count = count + 1

  view
    for e in stack(nav) key=e.id
      HomeView(bump=bump)  presentation=\"sheet\" swipe=\"go\"

component HomeView
  props
    bump: action

  state note = \"\"

  action set_note(v: string)
    note = v

  view
    column
      scroll id=\"feed\" height=300
        box id=\"card\" swiperight=bump -primer-drag-timeline=\"--drag x\"
          text \"Card\"
        box id=\"plain\"
          text \"Plain\"
        button id=\"go\" press=bump
          text \"Go\"
        input id=\"note\" value=note change=set_note label=\"Note\"
";

#[test]
fn pacing_words_and_wait_are_refused_in_tests_with_clock_fix() {
    for (step, needle) in [
        ("wait 1s", "wait 1s"),
        ("tap \"go\" hold=500ms", "hold=500ms"),
        ("swipe \"card\" right duration=300ms", "duration=300ms"),
        ("tap \"go\" at=2s", "at=2s"),
        ("tap \"go\" from=0.5 0.5", "from=0.5 0.5"),
        ("event started at=1s", "at=1s"),
        ("size 390x844 at=0s", "at=0s"),
    ] {
        let program = Tested::new(GESTURE_REFUSAL_BASE, format!("test \"no pacing\"\n  event started\n  {step}\n"));
        refused_test(&program, "step.pacing_in_test", needle);
        let refusals = refusals_of(&program.files());
        assert!(refusals[0].fix.contains("clock +"), "{step}: {}", refusals[0].fix);
    }
    // File-level setting with `at=` in a test file is also refused.
    let top = Tested::new(GESTURE_REFUSAL_BASE, "size 390x844 at=0s\n\ntest \"no pacing\"\n  event started\n");
    refused_test(&top, "step.pacing_in_test", "at=0s");
}

#[test]
fn pacing_word_rules_values_and_take_at_past_are_enforced() {
    let take_of = |steps: &str| format!("{GESTURE_REFUSAL_BASE}\ntake demo\n  event started\n{steps}");

    // Disallowed pacing words on steps that do not accept them.
    for (step, needle) in [
        ("swipe \"card\" right hold=200ms", "hold=200ms"),
        ("tap \"go\" duration=200ms", "duration=200ms"),
        ("back hold=200ms", "hold=200ms"),
        ("back duration=200ms", "duration=200ms"),
        ("back from=0.5 0.5", "from=0.5 0.5"),
        ("wait 1s hold=200ms", "hold=200ms"),
        ("wait 1s duration=200ms", "duration=200ms"),
        ("wait 1s from=0.5 0.5", "from=0.5 0.5"),
        ("swipe duration=300ms from=0.5 0.5", "from=0.5 0.5"),
        ("swipe back from=0.5 0.5", "from=0.5 0.5"),
        ("event started hold=200ms", "hold=200ms"),
        ("expect route home duration=200ms", "duration=200ms"),
        ("type \"note\" \"hi\" hold=200ms", "hold=200ms"),
        // Duplicate pacing words on the same step.
        ("tap \"go\" hold=200ms hold=300ms", "hold=300ms"),
        ("tap \"go\" at=1s at=2s", "at=2s"),
    ] {
        let src = take_of(&format!("  {step}\n"));
        refused_at(&[("main.pr", src.as_str())], "step.pacing_word", "main", needle, 0);
    }

    // Invalid pacing values (non-positive durations, out-of-range from=, out-of-range swipe share).
    for (step, needle) in [
        ("wait 0s", "0s"),
        ("tap \"go\" hold=0ms", "0ms"),
        ("swipe \"card\" right duration=0s", "0s"),
        ("tap \"go\" from=1.5 0.5", "from=1.5 0.5"),
        ("tap \"go\" from=-0.1 0.5", "from=-0.1 0.5"),
        ("swipe \"card\" right 0", "0"),
        ("swipe \"card\" right 1.5", "1.5"),
        // A tap held as long as a long press is a `press`, and a press
        // held shorter is a `tap`: the two never name the same touch.
        ("tap \"go\" hold=500ms", "500ms"),
        ("tap \"go\" twice hold=1s", "1s"),
        ("press \"go\" hold=499ms", "499ms"),
    ] {
        let src = take_of(&format!("  {step}\n"));
        let files = [("main.pr", src.as_str())];
        let refusals = refusals_of(&files);
        assert_eq!(refusals.len(), 1, "{step}: {refusals:#?}");
        assert_eq!(refusals[0].id, "step.pacing_value", "{step}: {refusals:#?}");
        assert!(src.contains(needle));
    }

    // `at=` earlier than the take's clock names the earliest moment it could be.
    let past = take_of("  wait 2s\n  tap \"go\" at=1500ms\n");
    let past_files = [("main.pr", past.as_str())];
    refused_at(&past_files, "take.at_past", "main", "at=1500ms", 0);
    let past_refusal = &refusals_of(&past_files)[0];
    assert!(past_refusal.message.contains("2s"), "{}", past_refusal.message);
    assert!(past_refusal.fix.contains("at=2s"), "{}", past_refusal.fix);

    // There is no `lead=` or `after=` word.
    for bogus in ["tap \"go\" lead=200ms", "tap \"go\" after=200ms"] {
        let src = take_of(&format!("  {bogus}\n"));
        let refusals = refusals_of(&[("main.pr", src.as_str())]);
        assert!(!refusals.is_empty(), "{bogus} must be refused");
    }
}

#[test]
fn gesture_target_refusals_cover_swipe_drag_scroll_pull_sheet_and_inputs() {
    let take_of = |step: &str| format!("{GESTURE_REFUSAL_BASE}\ntake demo\n  event started\n  {step}\n");

    // swipe left on element with only swiperight=
    refused_at(&[("main.pr", take_of("swipe \"card\" left").as_str())], "step.swipe_target", "main", "\"card\"", 1);
    // swipe right on element with no swipe handler
    refused_at(&[("main.pr", take_of("swipe \"plain\" right").as_str())], "step.swipe_target", "main", "\"plain\"", 1);
    // drag on element without -primer-drag-timeline=
    refused_at(&[("main.pr", take_of("drag \"plain\" by 80 0").as_str())], "step.drag_target", "main", "\"plain\"", 1);
    // scroll on element that is not a scroll
    refused_at(&[("main.pr", take_of("scroll \"plain\" by 0 -100").as_str())], "step.scroll_target", "main", "\"plain\"", 1);
    // pull sheet when no route shows a sheet
    let no_sheet = format!(
        "{}\ntake demo\n  event started\n  pull sheet by 0 180\n",
        GESTURE_REFUSAL_BASE.replace("  presentation=\"sheet\" swipe=\"go\"", "")
    );
    refused_at(&[("main.pr", no_sheet.as_str())], "step.pull_no_sheet", "main", "pull sheet", 0);
    // press / tap twice on an input are refused with test.tap_input
    refused_at(&[("main.pr", take_of("press \"note\"").as_str())], "test.tap_input", "main", "\"note\"", 1);
    refused_at(&[("main.pr", take_of("tap \"note\" twice").as_str())], "test.tap_input", "main", "\"note\"", 1);
    // unknown id on new gesture steps
    for step in ["press \"nope\"", "tap \"nope\" twice", "swipe \"nope\" right", "flick \"nope\" up", "scroll \"nope\" by 0 -10", "drag \"nope\" by 10 0"] {
        refused_at(&[("main.pr", take_of(step).as_str())], "test.unknown_id", "main", "\"nope\"", 0);
    }
}

#[test]
fn drag_targets_allow_scene3d_canvas_and_orbit_model3d_without_drag_timeline() {
    const SCENE3D_SCRIPT: &str = "\
type Inputs = {}
type Events = {}

return function(scene: Scene3D<Inputs, Events>)
    return {}
end
";
    const CANVAS_SCRIPT: &str = "\
type Inputs = {}

return function(): Node<Inputs>
    return {}
end
";
    const SHADER_WGSL: &str = "\
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}
";

    let assets = [Asset { path: "assets/trophy.glb", kind: AssetKind::Model3d, bytes: 1024 }];

    let main_ok = r#"use scene3d, canvas, model3d from "nux/graphics"
use scene3d as World3D from "nux/graphics"

routes nav
  stage "/"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path("stage"))
  view
    for e in stack(nav) key=e.id
      Stage()

component WrappedScene
  view
    box width=160 height=120
      scene3d "scripts/arena.luau" id="wrapped_arena" width=160 height=120

component NestedPad
  view
    canvas "scripts/pad.luau" id="nested_pad" width=160 height=120

component Stage
  state interactive = true
  state show_nested = true
  view
    column width=320 height=640
      scene3d "scripts/arena.luau" id="arena" width=240 height=160
      World3D "scripts/arena.luau" id="aliased_world" width=160 height=120
      WrappedScene() id="wrapped_panel"
      canvas "scripts/pad.luau" id="pad" width=240 height=120
      if show_nested
        NestedPad()
      model3d "assets/trophy.glb" id="trophy_drag" width=120 height=120 orbit="drag"
      model3d "assets/trophy.glb" id="trophy_true" width=120 height=120 orbit=true
      model3d "assets/trophy.glb" id="trophy_bound" width=120 height=120 orbit=interactive
      model3d "assets/trophy.glb" id="trophy_const_true" width=120 height=120 orbit=(not false)

take drag_all
  event started
  drag "arena" by 120 -40 from=0.25 0.5 duration=400ms
  drag "aliased_world" by 40 20
  drag "wrapped_arena" by 50 -10
  drag "pad" by 80 30 from=0.2 0.8 duration=300ms
  drag "nested_pad" by 60 0
  drag "trophy_drag" by 90 15 from=0.5 0.5 duration=250ms
  drag "trophy_true" by -60 0
  drag "trophy_bound" by 45 10
  drag "trophy_const_true" by 30 -15
"#;

    let test_ok = r#"test "drag works on scene3d, canvas, and orbiting model3d without drag timeline"
  event started
  drag "arena" by 120 -40
  drag "aliased_world" by 40 20
  drag "wrapped_arena" in "wrapped_panel" by 50 -10
  drag "pad" by 80 30
  drag "nested_pad" by 60 0
  drag "trophy_drag" by 90 15
  drag "trophy_true" by -60 0
  drag "trophy_bound" by 45 10
  drag "trophy_const_true" by 30 -15
"#;

    let files = [
        ("main.pr", main_ok),
        ("main.test.pr", test_ok),
        ("scripts/arena.luau", SCENE3D_SCRIPT),
        ("scripts/pad.luau", CANVAS_SCRIPT),
    ];
    let (plan, tests) = primer_compile::compile_with_tests_in(&files, &assets, &[], "main", &Header { app: "app", experience: "drag-targets", version: 1 })
        .unwrap_or_else(|r| panic!("expected clean compile:\n{}", r.text(&files)));

    // No DragSourceBase object should be emitted anywhere in the plan.
    let drag_sources = plan
        .tables()
        .element_objects
        .iter()
        .filter(|obj| primer_compile::engine_keys::type_symbol_for_key(obj.kind) == Some("DragSourceBase"))
        .count();
    assert_eq!(drag_sources, 0, "native pointer-drag targets must not require or emit DragSourceBase");

    // Take lowers directly to TakeAction::Drag with preserved from= and duration=.
    let take_test = tests.iter().find(|t| t.kind == primer_compile::TestKind::Take && t.name == "drag_all").expect("drag_all take");
    let take_program = primer_compile::lower_take(take_test).expect("lower_take");
    let arena_step = take_program
        .steps
        .iter()
        .find(|s| matches!(&s.action, primer_plan::take::TakeAction::Drag { id, .. } if id == "arena"))
        .expect("arena drag step");
    assert!(
        matches!(&arena_step.action, primer_plan::take::TakeAction::Drag { id, x, y } if id == "arena" && (*x - 120.0).abs() < 1e-6 && (*y + 40.0).abs() < 1e-6),
        "{arena_step:?}"
    );
    assert_eq!(arena_step.timing.from, Some((0.25, 0.5)));
    assert_eq!(arena_step.timing.active_ms, 400);

    // Non-draggable targets MUST still be refused with `step.drag_target`.
    let main_refused_base = r#"use model3d, shader from "nux/graphics"

routes nav
  stage "/"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path("stage"))
  action bump
    nav = nav
  view
    for e in stack(nav) key=e.id
      Stage(bump=bump)

component Stage
  props
    bump: action
  state interactive = true
  view
    column width=320 height=640
      box id="plain"
        text "Plain"
      box id="swipe_only" swiperight=bump
        text "Swipe Only"
      model3d "assets/trophy.glb" id="trophy_no_orbit" width=120 height=120
      model3d "assets/trophy.glb" id="trophy_orbit_false" width=120 height=120 orbit=false
      model3d "assets/trophy.glb" id="trophy_orbit_none" width=120 height=120 orbit="none"
      model3d "assets/trophy.glb" id="trophy_const_false" width=120 height=120 orbit=(not true)
      model3d "assets/trophy.glb" id="trophy_and_false" width=120 height=120 orbit=(interactive and false)
      model3d "assets/trophy.glb" id="trophy_cmp_false" width=120 height=120 orbit=(1 == 2)
      model3d "assets/trophy.glb" id="trophy_if_false" width=120 height=120 orbit=(interactive ? false : false)
      shader "shaders/fx.wgsl" id="fx" width=120 height=120
"#;

    for (target_id, expect_orbit_hint) in [
        ("plain", false),
        ("swipe_only", false),
        ("trophy_no_orbit", true),
        ("trophy_orbit_false", true),
        ("trophy_orbit_none", true),
        ("trophy_const_false", true),
        ("trophy_and_false", true),
        ("trophy_cmp_false", true),
        ("trophy_if_false", true),
        ("fx", false),
    ] {
        let src = format!("{main_refused_base}\ntake demo\n  event started\n  drag \"{target_id}\" by 80 0\n");
        let check_files = [
            ("main.pr", src.as_str()),
            ("shaders/fx.wgsl", SHADER_WGSL),
        ];
        let refused = check_in(&check_files, &assets, &[], "main").expect_err(&format!("{target_id} must be refused"));
        assert_eq!(refused.refusals.len(), 1, "{target_id}: {refused:#?}");
        assert_eq!(refused.refusals[0].id, "step.drag_target", "{target_id}: {refused:#?}");
        if expect_orbit_hint {
            assert!(
                refused.refusals[0].message.contains("model3d") && refused.refusals[0].message.contains("orbit"),
                "{target_id}: {}",
                refused.refusals[0].message
            );
        }
    }
}
