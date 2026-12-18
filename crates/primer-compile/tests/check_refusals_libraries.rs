//! Refusal checks for the `libraries` family.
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
/// The read table's two refused rows, for a `resource` of the root and a
/// `let` in steps: a read of a source that does not say what it answers
/// and writes no type (`resource.shape_missing`), and a type written on a
/// read of a source that declares another (`resource.shape_differs`),
/// whose edit takes the written type off and leaves a program that checks
/// clean.
#[test]
fn a_read_says_its_type_once_where_its_source_does_not() {
    let tops = "shape Product\n  id: string\n\nshape Plan\n  name: string\n\n\
                source server assigned(name: string)\n\nsource server product(ios: string): Product\n\n";
    let missing = format!("{tops}component App\n  resource headline = assigned(name=\"headline\")\n");
    refused(&missing, "resource.shape_missing", "headline =");
    let message = &refusals_of(&[("main.pr", &missing)])[0].message;
    assert!(message.contains("`resource headline = assigned(name=\"headline\")`"), "{message}");
    assert!(message.contains("`assigned` does not say what it answers"), "{message}");
    assert!(message.contains("`resource headline: Headline = assigned(name=\"headline\")`"), "{message}");
    // The values written in place, never an `enum` to declare: what the
    // message and the fix say compiles.
    let in_place = "resource headline: enum<\"a\", \"b\"> = assigned(name=\"headline\")";
    assert!(message.contains(&format!("`{in_place}`")), "{message}");
    assert!(!message.contains("enum Headline") && !message.contains("cases"), "{message}");
    let fix = &refusals_of(&[("main.pr", &missing)])[0].fix;
    assert!(fix.contains("inside `enum<` and `>`") && !fix.contains("Declare the shape or enum"), "{fix}");
    clean(&[("main.pr", &missing.replace("resource headline = assigned", "resource headline: enum<\"a\", \"b\"> = assigned"))]);

    let differs = format!("{tops}component App\n  resource annual: Plan = product(ios=\"app.pro.yearly\")\n");
    refused_nth(&differs, "resource.shape_differs", "Plan", 1);
    let refusal = &refusals_of(&[("main.pr", &differs)])[0];
    assert!(refusal.message.contains("`product` answers `Product`. Write `resource annual = product(…)`."), "{}", refusal.message);
    let edited = support::with_edit(&differs, refusal.write.as_ref().expect("an edit"));
    assert!(edited.contains("  resource annual = product(ios=\"app.pro.yearly\")\n"), "{edited}");
    clean(&[("main.pr", &edited)]);

    // In steps, the same two, said of the `let`.
    let steps = |line: &str| {
        format!("{tops}send server pick(): Product\n  {line}\n  annual\n\ncomponent App\n  mutation picked: Product\n  action choose\n    send picked = pick()\n")
    };
    let missing = steps("let annual = assigned(name=\"annual\")");
    refused(&missing, "resource.shape_missing", "annual =");
    let message = &refusals_of(&[("main.pr", &missing)])[0].message;
    assert!(message.contains("`let annual = assigned(name=\"annual\")`"), "{message}");
    assert!(message.contains("`let annual: Annual = assigned(name=\"annual\")`"), "{message}");
    let differs = steps("let annual: Plan = product(ios=\"app.pro.yearly\")");
    refused_nth(&differs, "resource.shape_differs", "Plan", 1);
    let refusal = &refusals_of(&[("main.pr", &differs)])[0];
    let edited = support::with_edit(&differs, refusal.write.as_ref().expect("an edit"));
    clean(&[("main.pr", &edited)]);
    clean(&[("main.pr", &steps("let annual: Product = assigned(name=\"annual\")"))]);
}

/// A source that does not declare its answer, read as two types, is
/// answered whole: an answer given field by field is refused where its
/// first field is, and the message names each type and gives the edit.
/// Read as one shape, it is answered field by field; read as an enum, or
/// by nothing, it has no fields.
#[test]
fn an_answer_by_fields_needs_one_stated_shape() {
    let program = |reads: &str, step: &str| {
        let main = format!(
            "routes nav\n  home \"/\"\n\nevent client started()\n\nshape Customer\n  plan: string\n\nsource server variant_of(name: string)\n\n\
             component App\n{reads}  on started\n    open\n  action open\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  \
             view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n\n\
             component Home\n  props\n    close: action\n  view\n    column\n      button id=\"close\" press=close\n        text \"Close\"\n"
        );
        Tested::new(main, format!("test \"it opens\"\n  event started\n  {step}\n"))
    };
    let two = "  resource headline: enum<\"calm\", \"sleep\"> = variant_of(name=\"headline\")\n  resource tone: enum<\"warm\", \"cool\"> = variant_of(name=\"tone\")\n";
    let refused_two = program(two, "variant_of answers name=\"x\"");
    refused_test(&refused_two, "test.answer_fields", "name=");
    let message = &refusals_of(&refused_two.files())[0].message;
    assert_eq!(
        message,
        "`variant_of` is read as `enum<\"calm\", \"sleep\">` and as `enum<\"warm\", \"cool\">`: give the answer as one value, `variant_of answers \"calm\"`"
    );
    clean(&program(two, "variant_of answers \"sleep\"").files());

    let one_enum = "  resource headline: enum<\"calm\", \"sleep\"> = variant_of(name=\"headline\")\n";
    let refused_one = program(one_enum, "variant_of answers name=\"x\"");
    refused_test(&refused_one, "test.answer_fields", "name=");
    let message = &refusals_of(&refused_one.files())[0].message;
    assert_eq!(message, "`variant_of` is read as an `enum<\"calm\", \"sleep\">`, which has no fields: give the answer as one value, `variant_of answers \"calm\"`");

    // A value of the enum written bare after `answers` is a name, and
    // refused as unquoted once, with the edit that quotes it; with the
    // edit put in place the program checks clean.
    let bare = program(one_enum, "variant_of answers sleep");
    refused_test(&bare, "value.unquoted", "sleep");
    let refusals = refusals_of(&bare.files());
    let [refusal] = refusals.as_slice() else { panic!("one refusal: {refusals:#?}") };
    let edit = refusal.write.as_ref().expect("an edit");
    assert_eq!(edit.text, "\"sleep\"", "{refusal:#?}");
    clean(&Tested::new(bare.main.clone(), support::with_edit(&bare.tests, edit)).files());

    let unread = program("", "variant_of answers name=\"x\"");
    refused_test(&unread, "test.answer_fields", "name=");

    let shape = "  resource who: Customer = variant_of(name=\"who\")\n";
    clean(&program(shape, "variant_of answers plan=\"pro\"").files());
    clean(&program(shape, "variant_of answers \"bad\"").files());
    clean(&program(shape, "variant_of answers Customer(plan=\"pro\")").files());
    refused_test(&program(shape, "variant_of answers plan=1"), "type.mismatch", "1");
}

/// A type written after a `let`'s name in steps holds its value to it.
#[test]
fn a_let_in_steps_holds_its_value_to_the_type_written() {
    let steps = |line: &str| format!("send server post_message(text: string)\n\nsend server tally()\n  {line}\n  post_message(text=\"told\")\n\ncomponent App\n  action leave\n    exit\n");
    clean(&[("main.pr", &steps("let n: option<number> = some(1)"))]);
    refused(&steps("let n: number = \"one\""), "type.mismatch", "\"one\"");
}

/// An answer that is not a shape is one value: written with fields beside
/// it, it is refused where the first field is, with nothing else, and the
/// edit takes the fields off. The same for a read that states the type and
/// for a source that declares it.
#[test]
fn an_answer_is_one_value_or_its_fields_not_both() {
    let program = |source: &str, read: &str| {
        let main = format!(
            "routes nav
  home \"/\"

event client started()

{source}

component App
  {read}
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
  view
    column
      button id=\"close\" press=close
        text \"Close\"
"
        );
        Tested::new(main, "test \"it opens\"\n  event started\n  variant_of answers \"sleep\" unexpected=missing_name\n")
    };
    let stated = program("source server variant_of(name: string)", "resource headline: enum<\"calm\", \"sleep\"> = variant_of(name=\"headline\")");
    let declared = program("source server variant_of(name: string): enum<\"calm\", \"sleep\">", "resource headline = variant_of(name=\"headline\")");
    for both in [stated, declared] {
        refused_test(&both, "test.answer_fields", "unexpected=");
        let refusals = refusals_of(&both.files());
        assert_eq!(refusals.len(), 1, "{refusals:#?}");
        assert_eq!(
            refusals[0].message,
            "`variant_of answers \"sleep\" unexpected=…`: an answer is one value or its fields, not both. Write `variant_of answers \"sleep\"`."
        );
        let edited = support::with_edit(&both.tests, refusals[0].write.as_ref().expect("an edit"));
        assert_eq!(edited, "test \"it opens\"\n  event started\n  variant_of answers \"sleep\"\n");
        clean(&Tested::new(both.main.clone(), edited).files());
    }
}

/// The one refusal of `source`, of `count.after_track`, at the first `needle`.
fn count_refused(source: &str, needle: &str) -> Refusal {
    refused(source, "count.after_track", needle);
    let refusals = refusals_of(&[("main.pr", source)]);
    let [refusal] = refusals.as_slice() else { panic!("one refusal: {refusals:#?}") };
    refusal.clone()
}

/// A `track` on the line above the read: the count read in the root
/// does not hold it.
#[test]
fn a_count_read_after_a_track_of_its_name_is_refused() {
    let source = counted("    track(\"offer_shown\")\n    if shown < 3\n      offered = true\n");
    let refusal = count_refused(&source, "shown < 3");
    assert_eq!(refusal.message, "`show_offer` reads `shown` after `track(\"offer_shown\")`; `shown` is `count(\"offer_shown\")` from before the action ran, so it does not hold that track");
}

/// A `track` in a branch of an `if` above the read may have run.
#[test]
fn a_count_read_after_an_if_one_of_whose_branches_tracks_is_refused() {
    let source = counted("    if offered\n      track(\"offer_shown\")\n    if shown < 3\n      offered = true\n");
    count_refused(&source, "shown < 3");
}

/// A `track` on one side of an `if` and a read on the other never run
/// together, for `else` and for a later `else if`.
#[test]
fn a_track_and_a_count_on_two_sides_of_one_if_check_clean() {
    clean(&[("main.pr", &counted("    if offered\n      track(\"offer_shown\")\n    else if shown < 3\n      offered = true\n"))]);
    clean(&[("main.pr", &counted("    if offered\n      track(\"offer_shown\")\n    else\n      offered = shown < 3\n"))]);
}

/// An action run above the read that tracks the name: the count does not
/// hold its track either.
#[test]
fn a_count_read_after_an_action_that_tracks_its_name_is_refused() {
    let source = counted("    log\n    if shown < 3\n      offered = true\n");
    count_refused(&source, "shown < 3");
}

/// A count over a span is refused the same, and says its span.
#[test]
fn a_count_within_a_span_read_after_a_track_of_its_name_is_refused() {
    let source = counted("    track(\"offer_shown\")\n    if recent < 3\n      offered = true\n");
    let refusal = count_refused(&source, "recent < 3");
    assert_eq!(
        refusal.message,
        "`show_offer` reads `recent` after `track(\"offer_shown\")`; `recent` is `count(\"offer_shown\", within=7d)` from before the action ran, so it does not hold that track"
    );
}

/// A track of another name is not what the count counts.
#[test]
fn a_count_read_after_a_track_of_another_name_checks_clean() {
    clean(&[("main.pr", &counted("    track(\"offer_closed\")\n    if shown < 3\n      offered = true\n"))]);
}

/// [`counted`] with two more actions: `check` reads the count, and
/// `relay` runs `check`.
fn counted_reader(body: &str) -> String {
    counted(&format!("{body}  action check\n    if shown < 3\n      offered = true\n  action relay\n    check\n"))
}

/// A `track`, then an action run whose body reads the count: the read
/// runs in the same run, after the track, and is refused where it is read,
/// naming the action that tracked.
#[test]
fn a_count_read_in_an_action_run_after_a_track_of_its_name_is_refused() {
    let source = counted_reader("    track(\"offer_shown\")\n    check\n");
    let refusal = count_refused(&source, "shown < 3");
    assert_eq!(refusal.message, "`show_offer` reads `shown` after `track(\"offer_shown\")`; `shown` is `count(\"offer_shown\")` from before the action ran, so it does not hold that track");
}

/// The action that reads runs first, and the track after it.
#[test]
fn an_action_run_that_reads_the_count_before_a_track_checks_clean() {
    clean(&[("main.pr", &counted_reader("    check\n    track(\"offer_shown\")\n"))]);
}

/// The track on one side of an `if`, the action that reads on the other.
#[test]
fn a_track_and_an_action_run_that_reads_on_two_sides_of_one_if_check_clean() {
    clean(&[("main.pr", &counted_reader("    if offered\n      track(\"offer_shown\")\n    else\n      check\n"))]);
}

/// The read two actions down: `relay` runs `check`, which reads.
#[test]
fn a_count_read_two_actions_down_after_a_track_of_its_name_is_refused() {
    let source = counted_reader("    track(\"offer_shown\")\n    relay\n");
    let refusal = count_refused(&source, "shown < 3");
    assert_eq!(refusal.message, "`show_offer` reads `shown` after `track(\"offer_shown\")`; `shown` is `count(\"offer_shown\")` from before the action ran, so it does not hold that track");
}

/// A count is a read of the root: it types as a number, a stated
/// `number` is the same read, and `within=` is written on it.
#[test]
fn a_count_is_read_in_the_root_as_a_number() {
    let program = |read: &str| counted(&format!("    if {read} < 3\n      offered = true\n")).replace("  resource recent = count(\"offer_shown\", within=7d)\n", "");
    clean(&[("main.pr", &program("shown"))]);
    let stated = program("shown").replace("resource shown = ", "resource shown: number = ");
    clean(&[("main.pr", &stated)]);
    let within = program("shown").replace("count(\"offer_shown\")", "count(\"offer_shown\", within=30d)");
    clean(&[("main.pr", &within)]);
    let text = program("shown").replace("resource shown = ", "resource shown: string = ");
    refused(&text, "resource.shape_differs", "string = ");
}

/// The count written as a call is refused where it is written, and the
/// fix writes the read, named for what it counts.
#[test]
fn a_count_written_as_a_call_is_refused_with_the_read_to_write() {
    let source = counted("    if count(\"offer_closed\") < 3\n      offered = true\n");
    refused(&source, "name.wrong_role", "count(\"offer_closed\")");
    let refusals = refusals_of(&[("main.pr", &source)]);
    assert_eq!(refusals[0].fix, "Read it in the root, `resource offer_closed = count(\"offer_closed\")`, and write `offer_closed` here.");
    // Where the name it counts is no name, or one in reach, the read is
    // named `counted`.
    for event in ["$purchase_completed", "offered"] {
        let source = counted(&format!("    if count(\"{event}\") < 3\n      offered = true\n"));
        let refusals = refusals_of(&[("main.pr", &source)]);
        assert_eq!(refusals[0].fix, format!("Read it in the root, `resource counted = count(\"{event}\")`, and write `counted` here."));
    }
}

/// The words a count cannot honor are refused, each with its own fix:
/// `refresh` and `refreshes`, `when`, `transient`, and the words that wait
/// for an answer.
#[test]
fn a_count_takes_no_word_that_asks() {
    let refresh = counted("    track(\"offer_shown\")\n    refresh shown\n");
    refused(&refresh, "count.not_asked", "shown\n");
    let refusals = refusals_of(&[("main.pr", &refresh)]);
    assert_eq!(
        (refusals[0].message.as_str(), refusals[0].fix.as_str()),
        (
            "`shown` is a count, and nothing asks a count again: the next step reads the number with this action's tracks in it",
            "Remove `refresh shown`. Read `shown` in a later step, or act on it in a task: `task enough  when shown >= 3`."
        )
    );
    let refreshes = counted("    offered = true\n")
        .replace("  state offered = false\n", "  state offered = false\n  mutation logged: Logged  refreshes shown\n")
        .replace("component App\n", "shape Logged\n  ok: boolean\n\ncomponent App\n");
    refused_nth(&refreshes, "count.not_asked", "shown", 3);
    let when = counted("    if shown < 3\n      offered = true\n").replace("count(\"offer_shown\")\n", "count(\"offer_shown\")  when offered\n");
    refused(&when, "count.not_asked", "offered");
    let refusals = refusals_of(&[("main.pr", &when)]);
    assert_eq!(
        (refusals[0].message.as_str(), refusals[0].fix.as_str()),
        ("`when` holds back an ask, and a count is never asked", "Remove `when offered` and write it where `shown` is read: `if offered and shown < 3`.")
    );
    let transient = counted("    if shown < 3\n      offered = true\n").replace("count(\"offer_shown\")\n", "count(\"offer_shown\")  transient\n");
    refused(&transient, "count.not_asked", "transient");
    for word in ["pending", "failed", "failure", "current"] {
        let waits = counted(&format!("    if {word}(shown) != false\n      offered = true\n"));
        refused_nth(&waits, "count.not_asked", "shown", 4);
        let refusals = refusals_of(&[("main.pr", &waits)]);
        assert_eq!(
            (refusals[0].message.as_str(), refusals[0].fix.as_str()),
            ("`shown` is a count, and a count always has a number, 0 before her device hears one", "Read `shown` itself."),
            "{word}"
        );
    }
}

#[test]
fn a_parameter_whose_call_states_its_shape_checks_clean() {
    clean(&[("main.pr", &stated("log(\"closed\", props=Closed(reason=\"later\"))"))]);
    // A test matches a stated parameter's field by its path.
    let tests = "test \"bought\"\n  event started\n  expect sent log name=\"bought\" props.plan=\"annual\"\n";
    let program = Tested::new(stated("log(\"closed\", props=Closed(reason=\"later\"))"), tests);
    clean(&program.files());
}

#[test]
fn a_stated_parameter_handed_a_plain_value_is_refused_at_the_value() {
    refused(&stated("log(\"closed\", props=\"later\")"), "call.shape_needed", "\"later\"");
    let source = stated("log(\"closed\", props=\"later\")");
    let refusals = refusals_of(&[("main.pr", &source)]);
    assert!(refusals[0].message.contains("shape Closed"), "{refusals:#?}");
    assert!(refusals[0].message.contains("props=Closed(plan=\"later\")"), "{refusals:#?}");
}

#[test]
fn a_read_that_hands_a_stated_parameter_a_number_is_refused() {
    let source = stated("log(\"again\")").replace("lookup(key=Key(id=\"calm\"))", "lookup(key=1)");
    refused(&source, "call.shape_needed", "1)");
}

#[test]
fn a_named_argument_a_stated_call_lacks_is_folded_into_a_shape() {
    let source = stated("log(\"closed\", reason=\"later\")");
    refused(&source, "call.arguments", "reason=");
    let refusals = refusals_of(&[("main.pr", &source)]);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert!(refusals[0].message.contains("has no `reason`") && refusals[0].message.contains("shape "), "{refusals:#?}");
}

/// The library lines type as written: the reads check clean in a
/// condition and as a boolean, `track` sends a shape and a test names a
/// field within it, and a read of `access` is no text.
#[test]
fn the_person_and_segments_lines_type_as_written() {
    let bought = person("track(\"bought\", props=Bought(plan=\"annual\"))");
    clean(&[("main.pr", &bought)]);
    let tests = "test \"bought\"\n  given who.plan = \"free\"\n  given pro = false\n  given beta = true\n  event started\n  expect state flag == true\n  expect sent track name=\"bought\" props.plan=\"annual\"\n";
    clean(&Tested::new(bought, tests).files());
    refused_nth(&person("label = pro"), "type.mismatch", "pro\n", 1);
}

/// The two ways of handing `track` its properties that miss the shape:
/// as named values, `call.arguments` at the first; as a value of no
/// shape, `call.shape_needed` at the value. Each is the only refusal.
#[test]
fn a_track_that_misses_its_shape_is_refused_at_the_value() {
    let named = person("track(\"left\", plan=1)");
    refused(&named, "call.arguments", "plan=1");
    assert_eq!(refusals_of(&[("main.pr", &named)]).len(), 1);
    let text = person("track(\"left\", props=\"annual\")");
    refused(&text, "call.shape_needed", "\"annual\"");
    assert_eq!(refusals_of(&[("main.pr", &text)]).len(), 1);
}

/// A bare read of a source of `nuxie/person` with the source in reach is
/// refused at the source's name, with the read to write in the root in
/// its fix, and in its message only what is wrong.
#[test]
fn a_bare_person_read_names_the_read_to_write() {
    let source = "use customer, access from \"nuxie/person\"\n\nevent client started()\n\ncomponent App\n  state flag = false\n  state seen = false\n  on started\n    open\n  action open\n    if customer.plan == \"free\"\n      flag = true\n    if access.pro\n      seen = true\n";
    let refusals = refusals_of(&[("main.pr", source)]);
    assert!(refusals.iter().all(|refusal| refusal.id == "name.wrong_role"), "{refusals:#?}");
    assert!(refusals.iter().all(|refusal| !refusal.message.contains("resource who") && !refusal.message.contains("resource pro")), "{refusals:#?}");
    let fixes: Vec<&str> = refusals.iter().map(|refusal| refusal.fix.as_str()).collect();
    assert!(fixes.iter().any(|fix| fix.contains("`resource who: Customer = customer()`") && fix.contains("`who.plan`")), "{fixes:#?}");
    assert!(fixes.iter().any(|fix| fix.contains("`resource pro = access(\"pro\")`")), "{fixes:#?}");
}

/// A bare read of a source that takes nothing, where the root already
/// holds a resource that asks it, is refused with that resource to read.
#[test]
fn a_bare_read_of_a_source_the_root_asks_names_the_resource() {
    let source = "use customer from \"nuxie/person\"\n\nshape Customer\n  plan: option<string>\n\nevent client started()\n\ncomponent App\n  resource who: Customer = customer()\n  state flag = false\n  on started\n    open\n  action open\n    if customer.plan == \"free\"\n      flag = true\n";
    let refusals = refusals_of(&[("main.pr", source)]);
    let [refusal] = refusals.as_slice() else { panic!("{refusals:#?}") };
    assert_eq!(refusal.id, "name.wrong_role", "{refusal:#?}");
    assert_eq!(refusal.fix, "Read `who.plan` here: `who` asks `customer` in the root.", "{refusal:#?}");
}

#[test]
fn a_parameter_with_no_type_is_refused_where_no_call_states_it() {
    refused("fn double(n): number = n * 2\ncomponent App\n", "parameter.type_missing", "n)");
    refused(&BASE.replace("  action leave\n", "  action pick(n)\n    exit\n  action leave\n"), "parameter.type_missing", "n)");
    refused("event client went(at)\ncomponent App\n", "parameter.type_missing", "at)");
    refused(
        "send server post_message(text: string)\nsend server book(email)\n  post_message(text=\"x\")\ncomponent App\n",
        "parameter.type_missing",
        "email)",
    );
    // A `?` with no type names an optional parameter only where the call
    // states its type.
    refused("fn double(n?): number = 2\ncomponent App\n", "parameter.type_missing", "n?)");
}

#[test]
fn a_sent_path_names_a_field_within_a_parameter() {
    // Within a parameter whose type each call states, a field one of the
    // shapes handed has is read by its name from what was sent when the
    // step runs; within a declared type, it is a field of that type.
    let tests = "test \"closed\"\n  event started\n  expect sent log name=\"closed\" props.reason=\"later\"\n";
    clean(&Tested::new(stated("log(\"closed\", props=Closed(reason=\"later\"))"), tests).files());
    let tests = "test \"bought\"\n  event started\n  expect sent log name.first=\"bought\"\n";
    refused_test(&Tested::new(stated("log(\"again\")"), tests), "test.sent", "first");
}

/// A field a test names within a parameter with no type, which no shape
/// the program's calls hand it has, is refused where the field is
/// written (`test.sent`): with the edit to the field near it when there
/// is one, and otherwise with each shape handed and its fields. The
/// shapes are the program's: `Bought` and `Closed`, handed by `open`.
#[test]
fn a_sent_path_no_handed_shape_has_is_refused_at_the_field() {
    let program = |line: &str| Tested::new(stated("log(\"closed\", props=Closed(reason=\"later\"))"), &format!("test \"bought\"\n  event started\n  {line}\n"));
    let near = program("expect sent log name=\"bought\" props.plna=\"annual\"");
    refused_test(&near, "test.sent", "plna");
    let refusals = refusals_of(&near.files());
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert_eq!(refusals[0].write.as_ref().map(|edit| edit.text.as_str()), Some("plan"), "{refusals:#?}");
    assert!(refusals[0].fix.contains("`props.plan`"), "{refusals:#?}");
    let far = program("expect sent log name=\"bought\" props.colour=\"red\"");
    refused_test(&far, "test.sent", "colour");
    let refusals = refusals_of(&far.files());
    assert_eq!(refusals[0].write, None, "{refusals:#?}");
    for named in ["`Bought` has `plan`", "`Closed` has `reason`"] {
        assert!(refusals[0].message.contains(named), "{refusals:#?}");
    }
    assert!(refusals[0].fix.contains("`props.plan` and `props.reason`"), "{refusals:#?}");
    // A field of a shape a call hands stays to be matched when the step
    // runs, whichever shape a send carries.
    clean(&program("expect sent log name=\"bought\" props.plan=\"annual\"").files());
    // A parameter no call hands a shape has no fields to name.
    let none = Tested::new(stated("log(\"again\")").replace("    log(\"bought\", props=Bought(plan=\"annual\"))\n", ""), "test \"shown\"\n  event started\n  expect sent log props.plan=\"annual\"\n");
    refused_test(&none, "test.sent", "plan=");
}

/// Within a parameter with no type, a test's value is carried as written
/// and given its type by what each send carried, so a value that needs a
/// type to be read compiles: `none` for an optional field, `[]` for a
/// list, and a value of an enum a handed shape's field has, quoted.
#[test]
fn a_value_within_a_stated_parameter_needs_no_type_of_its_own() {
    let program = STATED.replace(
        "shape Key\n",
        "shape Chosen\n  plan: option<string>\n  items: string[]\n  tier: enum<\"basic\", \"plus\">\nshape Key\n",
    );
    let program = program.replace("{line}", "log(\"chosen\", props=Chosen(plan=none, items=[], tier=\"plus\"))");
    for line in ["expect sent log props.plan=none", "expect sent log props.items=[]", "expect sent log props.tier=\"plus\"","expect sent log props.plan=\"annual\" props.items=[\"a\"]"] {
        clean(&Tested::new(program.clone(), &format!("test \"chosen\"\n  event started\n  {line}\n")).files());
    }
}

/// A value of an enum a stated parameter's field holds, written bare in
/// `expect sent` or `expect called` where it names nothing in reach, is
/// quoted text unquoted: refused once (`value.unquoted`) with the edit
/// that quotes it, and the test with the edit put in place checks clean.
/// A bare word that names something in reach, a state of the root, keeps
/// that reading: it is read as the state, which a test does not compare
/// with (`test.value_not_fixed`).
#[test]
fn a_bare_value_within_a_stated_parameter_is_unquoted() {
    let program = |members: &str| {
        STATED
            .replace("shape Key\n", "shape Chosen\n  tier: enum<\"basic\", \"plus\">\nshape Key\n")
            .replace("send server log(name: string, props?)\n", "send server log(name: string, props?)\nsend server remember(props?): Found\n")
            .replace("component App\n", &format!("component App\n  mutation got: Found\n{members}"))
            .replace("{line}", "log(\"chosen\", props=Chosen(tier=\"plus\"))\n    send got = remember(props=Chosen(tier=\"basic\"))")
    };
    let tested = |members: &str, line: &str| Tested::new(program(members), format!("test \"chosen\"\n  event started\n  {line}\n"));
    for (line, word) in [("expect sent log props.tier=plus", "plus"), ("expect called remember props.tier=basic", "basic")] {
        let bare = tested("", line);
        refused_test(&bare, "value.unquoted", word);
        let refusals = refusals_of(&bare.files());
        let [refusal] = refusals.as_slice() else { panic!("{line}: one refusal: {refusals:#?}") };
        let edit = refusal.write.as_ref().expect("an edit");
        assert_eq!(edit.text, format!("\"{word}\""), "{line}: {refusal:#?}");
        clean(&Tested::new(bare.main.clone(), support::with_edit(&bare.tests, edit)).files());
    }
    let named = tested("  state plus = false\n", "expect sent log props.tier=plus");
    refused_test(&named, "test.value_not_fixed", "plus");
}

/// A whole parameter with no type compared with a shape written out is
/// compared with a shape a call hands it: one no call hands is refused
/// where it is written (`test.sent`), naming the shapes the calls hand.
#[test]
fn a_whole_stated_parameter_is_compared_with_a_shape_a_call_hands_it() {
    let program = |line: &str| {
        let main = STATED.replace("shape Key\n", "shape Picked\n  plan: string\nshape Key\n").replace("{line}", "log(\"closed\", props=Closed(reason=\"later\"))");
        Tested::new(main, &format!("test \"bought\"\n  event started\n  {line}\n"))
    };
    clean(&program("expect sent log props=Bought(plan=\"annual\")").files());
    clean(&program("expect sent log props=none").files());
    let picked = program("expect sent log props=Picked(plan=\"annual\")");
    refused_test(&picked, "test.sent", "Picked(");
    let refusals = refusals_of(&picked.files());
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert!(refusals[0].message.contains("never a `Picked`"), "{refusals:#?}");
    assert!(refusals[0].fix.contains("a `Bought` or a `Closed`"), "{refusals:#?}");
}

/// A root that submits `answers`, an `Intake` with rules when `ruled`,
/// from `finish`, whose lines are `body`, and `send_it`, whose lines are
/// `other`.
fn submitting(ruled: bool, body: &str, other: &str) -> String {
    let rules = if ruled { "  required  format=\"email\"" } else { "" };
    format!(
        "use app_opened from \"nux/app\"
use submit from \"nuxie/responses\"

shape Intake
  email: string{rules}

component App
  state answers: Intake = Intake(email=\"maya@example.com\")
  state ready = true

  on app_opened
    finish

  action finish
{body}
  action send_it
{other}"
    )
}

/// Each form the checked set does not take is refused as an unchecked
/// `submit`: the `else` of `if not valid(…)`, a check in the action that
/// runs this one, an `or`, a check of another value or of a value written
/// out, and a check after the `submit`.
#[test]
fn a_submit_not_beneath_its_own_check_is_unchecked() {
    let bodies = [
        "    if not valid(answers)\n      ready = false\n    else\n      submit(answers)\n",
        "    if valid(answers) or ready\n      submit(answers)\n",
        "    if valid(Intake(email=answers.email))\n      submit(answers)\n",
        "    submit(answers)\n    if valid(answers)\n      ready = false\n",
    ];
    for body in bodies {
        refused(&submitting(true, body, "    ready = false\n"), "submit.unchecked", "submit(answers)");
    }
    let from_a_check = submitting(true, "    if valid(answers)\n      send_it\n", "    submit(answers)\n");
    refused(&from_a_check, "submit.unchecked", "submit(answers)");
}

/// A line between the check and the `submit` that sets the value, itself
/// or beneath an `if` of its own, is refused at the `submit`, and the
/// refusal names the line.
#[test]
fn a_value_set_between_its_check_and_its_submit_is_changed() {
    let bodies = [
        "    if valid(answers)\n      answers = Intake(email=\"\")\n      submit(answers)\n",
        "    if valid(answers)\n      if ready\n        answers = Intake(email=\"\")\n      submit(answers)\n",
    ];
    for body in bodies {
        let source = submitting(true, body, "    ready = false\n");
        refused(&source, "submit.changed", "submit(answers)");
        let refusals = refusals_of(&[("main.pr", source.as_str())]);
        let (line, _) = place(&source, "answers = Intake(email=\"\")", 0);
        // The line is named at the name it sets.
        assert!(refusals[0].also.iter().any(|seen| seen.at.start.line == line), "{refusals:#?}");
    }
}

/// Only the rules' own `valid` checks a value: beneath a function an
/// author named `valid`, a `submit` is unchecked.
#[test]
fn a_function_named_valid_checks_nothing() {
    let source = submitting(true, "    if valid(answers)\n      submit(answers)\n", "    ready = false\n").replace("shape Intake", "fn valid(value: Intake): boolean = true\n\nshape Intake");
    refused(&source, "submit.unchecked", "submit(answers)");
}

/// The two arms of an `if` never both run: a value one arm sets is still
/// checked in the other, and is set for the lines after the `if`.
#[test]
fn a_value_set_in_one_arm_is_still_checked_in_the_other() {
    let other_arm = "    if valid(answers)\n      if ready\n        answers = Intake(email=\"\")\n      else\n        submit(answers)\n";
    let source = submitting(true, other_arm, "    ready = false\n");
    clean(&[("main.pr", source.as_str())]);
    for after in [
        "    if valid(answers)\n      if ready\n        ready = false\n      else\n        answers = Intake(email=\"\")\n      submit(answers)\n",
        "    if valid(answers)\n      if ready\n        answers = Intake(email=\"\")\n      else\n        ready = false\n      submit(answers)\n",
    ] {
        refused(&submitting(true, after, "    ready = false\n"), "submit.changed", "submit(answers)");
    }
}

/// The plain form, an `and` beside it, a nested `if` beneath it and a
/// line that sets the value after the `submit` are each taken; so is a
/// shape with no rules submitted with no check, and a shape whose rules
/// only a `submit` reads is not `shape.rules_unread`.
#[test]
fn a_submit_beneath_its_check_is_taken() {
    let bodies = [
        "    if valid(answers)\n      submit(answers)\n",
        "    if valid(answers) and ready\n      submit(answers)\n",
        "    if ready and valid(answers)\n      if ready\n        submit(answers)\n",
        "    if valid(answers)\n      submit(answers)\n      answers = Intake(email=\"\")\n",
    ];
    for body in bodies {
        let source = submitting(true, body, "    ready = false\n");
        clean(&[("main.pr", source.as_str())]);
    }
    let rule_free = submitting(false, "    submit(answers)\n", "    ready = false\n");
    clean(&[("main.pr", rule_free.as_str())]);
}

/// `submit` takes one value of a declared shape, written as a name or a
/// path: text, a shape written out (put in a `let` first) and two values
/// are refused as `submit.value`, never as `call.shape_needed`.
#[test]
fn a_submit_of_anything_but_a_named_shape_value_is_refused() {
    for (body, needle) in [
        ("    submit(answers.email)\n", "answers.email"),
        ("    submit(Intake(email=\"maya@example.com\"))\n", "Intake(email=\"maya@example.com\")"),
        ("    submit(answers, answers)\n", "submit(answers, answers)"),
    ] {
        for ruled in [true, false] {
            let source = submitting(ruled, body, "    ready = false\n");
            refused_nth(&source, "submit.value", needle, usize::from(needle.starts_with("Intake")));
        }
    }
}

/// A read of a shape nothing in the Experience submits is
/// `response.not_submitted`, at its type, naming the shape.
#[test]
fn a_read_of_a_shape_nothing_submits_is_not_submitted() {
    let source = reading(Some("option<Feedback>"), true, true);
    refused(&source, "response.not_submitted", "option<Feedback>");
    let refusals = refusals_of(&[("main.pr", source.as_str())]);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert_eq!(
        refusals[0].message,
        "`resource earlier: option<Feedback> = response()`: nothing in this Experience submits a `Feedback`, so there is nothing to read back. Write `submit(answers)` for a `Feedback` in this Experience, or state the shape it does submit."
    );
    let none_sent = reading(Some("option<Intake>"), true, false);
    refused(&none_sent, "response.not_submitted", "option<Intake>");
}

/// A read whose type is a shape alone, or anything but an option of a
/// shape, is `response.shape` and only that: the shape alone is given
/// the edit that writes it in an option.
#[test]
fn a_read_of_response_that_is_not_an_optional_shape_is_refused() {
    let bare = reading(Some("Intake"), true, true);
    refused_nth(&bare, "response.shape", "Intake", 3);
    let refusals = refusals_of(&[("main.pr", bare.as_str())]);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert_eq!(
        refusals[0].message,
        "`resource earlier: Intake = response()`: the person may not have submitted an `Intake` yet, so the read is an `option<Intake>`. Write `resource earlier: option<Intake> = response()`."
    );
    assert!(refusals[0].write.is_some(), "{refusals:#?}");
    // A shape no `submit` hands over is refused for its form alone.
    let unsent = reading(Some("Feedback"), true, true);
    refused_nth(&unsent, "response.shape", "Feedback", 1);
    assert_eq!(refusals_of(&[("main.pr", unsent.as_str())]).len(), 1);
    let text = reading(Some("option<string>"), true, true);
    refused(&text, "response.shape", "option<string>");
    let refusals = refusals_of(&[("main.pr", text.as_str())]);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert_eq!(
        refusals[0].message,
        "`resource earlier: option<string> = response()`: `response` reads back a form, so its type is an option of a shape you declare, such as `option<Intake>`."
    );
}

/// A read of `response` with no type stays `resource.shape_missing`, with
/// a message that writes the read out.
#[test]
fn a_read_of_response_with_no_type_is_shape_missing() {
    let source = reading(None, true, true);
    refused(&source, "resource.shape_missing", "earlier");
    let refusals = refusals_of(&[("main.pr", source.as_str())]);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert_eq!(refusals[0].message, "`resource earlier = response()`: say which form by its shape, as an option: `resource earlier: option<Intake> = response()`.");
}

/// `response` called for a value with something handed is told the read
/// to write: an optional of the shape handed, or of one the program
/// declares.
#[test]
fn response_called_with_a_value_is_told_its_read() {
    let read = "  resource earlier: option<Intake> = response()\n";
    for (handed, shape) in [("Feedback", "Feedback"), ("4", "Intake")] {
        let source = reading(Some("option<Intake>"), true, true).replace(read, &format!("  derive earlier = response({handed})\n"));
        let refusals = refusals_of(&[("main.pr", source.as_str())]);
        assert_eq!(refusals.len(), 1, "{refusals:#?}");
        assert_eq!(refusals[0].id, "call.arguments");
        let named = shape.to_lowercase();
        assert_eq!(
            refusals[0].message,
            format!("`response` takes nothing. Say which form by its shape, as an option, where the answer is read: `resource {named}: option<{shape}> = response()`.")
        );
    }
}

/// A `let` in steps that reads `response` is judged as a `resource` is,
/// said of the `let`: no type, a shape alone, and a shape nothing
/// submits; an option of a shape the root submits is taken.
#[test]
fn a_let_that_reads_response_is_judged_as_a_resource_is() {
    let steps = |line: &str| {
        format!(
            "use submit, response from \"nuxie/responses\"\n\nshape Intake\n  email: string\n\nshape Feedback\n  reason: string\n\n\
             send server greet(): Intake\n  {line}\n  Intake(email=\"maya@example.com\")\n\n\
             component App\n  state answers: Intake = Intake(email=\"maya@example.com\")\n  mutation greeted: Intake\n\n  action choose\n    submit(answers)\n    send greeted = greet()\n"
        )
    };
    let missing = steps("let earlier = response()");
    refused(&missing, "resource.shape_missing", "earlier");
    assert_eq!(refusals_of(&[("main.pr", &missing)])[0].message, "`let earlier = response()`: say which form by its shape, as an option: `let earlier: option<Intake> = response()`.");
    let bare = steps("let earlier: Intake = response()");
    refused_nth(&bare, "response.shape", "Intake", 2);
    let unsent = steps("let earlier: option<Feedback> = response()");
    refused(&unsent, "response.not_submitted", "option<Feedback>");
    clean(&[("main.pr", &steps("let earlier: option<Intake> = response()"))]);
}

/// A read of a shape the Experience submits is taken, with rules on the
/// shape or with none.
#[test]
fn a_read_of_a_submitted_shape_is_taken() {
    for ruled in [true, false] {
        let source = reading(Some("option<Intake>"), ruled, true);
        clean(&[("main.pr", source.as_str())]);
    }
}

/// `update_customer` from `nuxie/person` takes one shape whose fields may
/// hold any value kind the language allows in a shape: `string`, `number`,
/// `boolean`, `enum<…>`, `option<…>`, `moment`, `duration`, lists, maps, and
/// nested shapes (including nested shapes holding lists and maps). A bare
/// non-shape value is refused with `call.shape_needed` and offers a shape
/// that compiles when followed; named attribute arguments are refused with
/// `call.arguments` and offer a shape that compiles when followed.
#[test]
fn update_customer_accepts_every_attribute_kind_and_requires_a_shape() {
    let valid = "\
use app_opened from \"nux/app\"
use last_seen, update_customer from \"nuxie/person\"

shape Address
  city: string
  tags: string[]
  scores: map(enum<\"a\", \"b\">, number)

shape Profile
  name: string
  minutes: number
  reminders: boolean
  goal: enum<\"calm\", \"sleep\">
  maybe_name: option<string>
  maybe_minutes: option<number>
  maybe_reminders: option<boolean>
  maybe_goal: option<enum<\"calm\", \"sleep\">>
  goals: string[]
  maybe_goals: option<string[]>
  wait: duration
  maybe_wait: option<duration>
  seen: option<moment>
  scores: map(enum<\"a\", \"b\">, number)
  maybe_scores: option<map(enum<\"a\", \"b\">, number)>
  address: Address
  maybe_address: option<Address>

resource server scores: map(enum<\"a\", \"b\">, number)

component App
  on app_opened
    save
  action save
    update_customer(Profile(
      name=\"Maya\",
      minutes=10,
      reminders=true,
      goal=\"calm\",
      maybe_name=none,
      maybe_minutes=some(5),
      maybe_reminders=some(false),
      maybe_goal=some(\"sleep\"),
      goals=[\"calm\", \"sleep\"],
      maybe_goals=some([\"focus\"]),
      wait=10m,
      maybe_wait=some(5s),
      seen=last_seen,
      scores=scores,
      maybe_scores=some(scores),
      address=Address(city=\"Lisbon\", tags=[\"home\"], scores=scores),
      maybe_address=none
    ))
";
    clean(&[("main.pr", valid)]);

    // A `send server`'s own steps calling `update_customer` accept every kind too.
    let in_steps = "\
use update_customer from \"nuxie/person\"

shape Nested
  tags: string[]

shape Profile
  goals: string[]
  wait: duration
  nested: Nested

send server save_it()
  update_customer(Profile(goals=[\"calm\"], wait=10m, nested=Nested(tags=[\"sleep\"])))

component App
  action go
    save_it()
";
    clean(&[("main.pr", in_steps)]);

    // Bare non-shape arguments (text, list, duration, moment) are refused by
    // `call.shape_needed` and offer a shape that compiles when followed.
    let bare_text = "\
use app_opened from \"nux/app\"
use update_customer from \"nuxie/person\"

component App
  on app_opened
    save
  action save
    update_customer(\"calm\")
";
    refused(bare_text, "call.shape_needed", "\"calm\"");

    let bare_list = "\
use app_opened from \"nux/app\"
use update_customer from \"nuxie/person\"

component App
  on app_opened
    save
  action save
    update_customer([\"calm\"])
";
    refused(bare_list, "call.shape_needed", "[\"calm\"]");
    let found = refusals_of(&[("main.pr", bare_list)]);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.contains("shape UpdateCustomer"), "{found:#?}");
    assert!(found[0].message.contains("plan: string[]"), "{found:#?}");

    let bare_duration = "\
use app_opened from \"nux/app\"
use update_customer from \"nuxie/person\"

component App
  on app_opened
    save
  action save
    update_customer(10m)
";
    refused(bare_duration, "call.shape_needed", "10m");
    let found = refusals_of(&[("main.pr", bare_duration)]);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.contains("shape UpdateCustomer"), "{found:#?}");
    assert!(found[0].message.contains("plan: duration"), "{found:#?}");

    let bare_moment = "\
use app_opened from \"nux/app\"
use last_seen, update_customer from \"nuxie/person\"

component App
  on app_opened
    save
  action save
    update_customer(last_seen)
";
    refused_nth(bare_moment, "call.shape_needed", "last_seen", 1);
    let found = refusals_of(&[("main.pr", bare_moment)]);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].message.contains("shape UpdateCustomer"), "{found:#?}");
    assert!(found[0].message.contains("last_seen: option<moment>"), "{found:#?}");

    // Named attribute arguments are refused with `call.arguments` offering a
    // shape with those fields, including lists.
    let named_list = "\
use app_opened from \"nux/app\"
use update_customer from \"nuxie/person\"

component App
  on app_opened
    save
  action save
    update_customer(goals=[\"calm\"])
";
    let found = refusals_of(&[("main.pr", named_list)]);
    assert!(
        found.iter().any(|r| r.id == "call.arguments" && r.message.contains("goals: string[]")),
        "named list argument must offer a shape with `goals: string[]`: {found:#?}"
    );

    let named_mixed = "\
use app_opened from \"nux/app\"
use update_customer from \"nuxie/person\"

component App
  on app_opened
    save
  action save
    update_customer(goal=\"calm\", goals=[\"calm\"])
";
    let found = refusals_of(&[("main.pr", named_mixed)]);
    assert!(
        found.iter().any(|r| r.id == "call.arguments" && r.message.contains("goal: string") && r.message.contains("goals: string[]")),
        "mixed named arguments must offer a shape with both fields: {found:#?}"
    );

    // Following each offered shape compiles cleanly.
    for followed in [
        "\
use app_opened from \"nux/app\"
use update_customer from \"nuxie/person\"

shape UpdateCustomer
  plan: string[]

component App
  on app_opened
    save
  action save
    update_customer(UpdateCustomer(plan=[\"calm\"]))
",
        "\
use app_opened from \"nux/app\"
use update_customer from \"nuxie/person\"

shape UpdateCustomer
  plan: duration

component App
  on app_opened
    save
  action save
    update_customer(UpdateCustomer(plan=10m))
",
        "\
use app_opened from \"nux/app\"
use last_seen, update_customer from \"nuxie/person\"

shape UpdateCustomer
  last_seen: option<moment>

component App
  on app_opened
    save
  action save
    update_customer(UpdateCustomer(last_seen=last_seen))
",
        "\
use app_opened from \"nux/app\"
use update_customer from \"nuxie/person\"

shape UpdateCustomer
  goal: string
  goals: string[]

component App
  on app_opened
    save
  action save
    update_customer(attributes=UpdateCustomer(goal=\"calm\", goals=[\"calm\"]))
",
    ] {
        clean(&[("main.pr", followed)]);
    }
}

/// `unset_customer` from `nuxie/person` takes one list of property names
/// (`string[]`), in an action or beneath a `send server`'s steps. An empty
/// list compiles (a list built at run time may be empty). Handing a bare
/// string, several bare strings, a non-string list element, a shape, or no
/// argument is refused with a fix that compiles when followed.
#[test]
fn unset_customer_takes_a_list_of_property_names() {
    let valid = "\
use app_opened from \"nux/app\"
use unset_customer from \"nuxie/person\"

send server clear_it()
  unset_customer([\"goal\", \"minutes\"])

component App
  on app_opened
    clear
  action clear
    unset_customer([\"goal\"])
    unset_customer([\"goal\", \"reminder_time\", \"level\"])
    unset_customer(names=[\"goal\"])
    unset_customer([])
    clear_it()
";
    clean(&[("main.pr", valid)]);

    // A bare string is refused with `type.mismatch` offering `unset_customer(["goal"])`.
    let bare_string = "\
use app_opened from \"nux/app\"
use unset_customer from \"nuxie/person\"

component App
  on app_opened
    clear
  action clear
    unset_customer(\"goal\")
";
    refused(bare_string, "type.mismatch", "\"goal\"");
    let found = refusals_of(&[("main.pr", bare_string)]);
    assert_eq!(found.len(), 1, "bare string must produce one refusal: {found:#?}");
    assert!(
        found[0].fix.contains("unset_customer([\"goal\"])"),
        "bare string fix must offer unset_customer([\"goal\"]): {found:#?}"
    );

    // Several bare strings are refused with one `call.arguments` offering `unset_customer(["plan", "goal"])`.
    let many_args = "\
use app_opened from \"nux/app\"
use unset_customer from \"nuxie/person\"

component App
  on app_opened
    clear
  action clear
    unset_customer(\"plan\", \"goal\")
";
    refused(many_args, "call.arguments", "\"plan\", \"goal\"");
    let found = refusals_of(&[("main.pr", many_args)]);
    assert_eq!(found.len(), 1, "several bare strings must produce one refusal: {found:#?}");
    assert!(
        found[0].fix.contains("unset_customer([\"plan\", \"goal\"])"),
        "many args fix must offer unset_customer([\"plan\", \"goal\"]): {found:#?}"
    );

    // A non-string element (number or boolean) is refused with `type.mismatch`,
    // and following the fix compiles.
    let number_element = "\
use app_opened from \"nux/app\"
use unset_customer from \"nuxie/person\"

component App
  on app_opened
    clear
  action clear
    unset_customer([1])
";
    refused(number_element, "type.mismatch", "1");
    let number_followed = number_element.replace("unset_customer([1])", "unset_customer([`${1}`])");
    clean(&[("main.pr", &number_followed)]);

    let bool_element = "\
use app_opened from \"nux/app\"
use unset_customer from \"nuxie/person\"

component App
  state some_bool = true
  on app_opened
    clear
  action clear
    unset_customer([some_bool])
";
    refused_nth(bool_element, "type.mismatch", "some_bool", 1);
    let bool_followed = bool_element.replace("unset_customer([some_bool])", "unset_customer([\"goal\"])");
    clean(&[("main.pr", &bool_followed)]);

    let shape_arg = "\
use app_opened from \"nux/app\"
use unset_customer from \"nuxie/person\"

shape Profile
  goal: option<string>

component App
  on app_opened
    clear
  action clear
    unset_customer(Profile(goal=none))
";
    refused(shape_arg, "type.mismatch", "Profile(goal=none)");

    let no_args = "\
use app_opened from \"nux/app\"
use unset_customer from \"nuxie/person\"

component App
  on app_opened
    clear
  action clear
    unset_customer()
";
    refused(no_args, "call.arguments", "unset_customer()");
}

/// `assigned` accepts optional `split=` and `holdout=` literals, allows
/// `option<enum<...>>` with or without `holdout=`, and refuses malformed
/// types, splits, holdouts, non-fixed values and duplicate names.
#[test]
fn assigned_split_and_holdout_are_checked() {
    let base = |read: &str| {
        format!(
            "use assigned from \"nuxie/experiments\"\n\ncomponent App\n  {read}\n"
        )
    };
    clean(&[("main.pr", &base("resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")"))]);
    clean(&[("main.pr", &base("resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\", split=\"80 20\")"))]);
    clean(&[("main.pr", &base("resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\")"))]);
    clean(&[("main.pr", &base("resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", split=\"72 18\", holdout=10)"))]);
    clean(&[("main.pr", &base("resource headline: option<enum<\"a\", \"b\", \"c\", \"d\", \"e\", \"f\">> = assigned(\"headline\", holdout=10)"))]);

    // Non-enum, single-case, empty, or reserved `$holdout` enum cases refused.
    refused(&base("resource headline: string = assigned(\"headline\")"), "assigned.type", "string");
    refused(&base("resource headline: enum<\"only\"> = assigned(\"headline\")"), "assigned.type", "enum<\"only\">");
    refused(&base("resource headline: enum<\"\", \"sleep\"> = assigned(\"headline\")"), "assigned.type", "enum<\"\", \"sleep\">");
    refused(&base("resource headline: enum<\"   \", \"sleep\"> = assigned(\"headline\")"), "assigned.type", "enum<\"   \", \"sleep\">");
    refused(
        &base("resource headline: option<enum<\"calm\", \"$holdout\">> = assigned(\"headline\", holdout=10)"),
        "assigned.type",
        "option<enum<\"calm\", \"$holdout\">>",
    );

    // `holdout=` requires `option<enum<...>>` and offers an auto-fix edit.
    let no_opt = base("resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\", holdout=10)");
    refused(&no_opt, "assigned.holdout_option", "enum<\"calm\", \"sleep\">");
    let [refusal] = refusals_of(&[("main.pr", &no_opt)]).try_into().unwrap_or_else(|found: Vec<Refusal>| panic!("{found:#?}"));
    assert_eq!(refusal.write.as_ref().map(|edit| edit.text.as_str()), Some("option<enum<\"calm\", \"sleep\">>"));

    // Split syntax, count, and total checks (including `split=` + `holdout=` == 100).
    refused(&base("resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\", split=\"0.8 0.2\")"), "assigned.split", "\"0.8 0.2\"");
    refused(&base("resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\", split=\"80 0\")"), "assigned.split", "\"80 0\"");
    refused(&base("resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\", split=\"100\")"), "assigned.split", "\"100\"");
    refused(&base("resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\", split=\"60 30\")"), "assigned.split", "\"60 30\"");
    refused(
        &base("resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", split=\"80 20\", holdout=10)"),
        "assigned.split",
        "\"80 20\"",
    );
    refused(
        &base("resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", split=\"60 20\", holdout=10)"),
        "assigned.split",
        "\"60 20\"",
    );
    refused(
        &base("resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", split=\"1 1\", holdout=99)"),
        "assigned.split",
        "\"1 1\"",
    );

    // Holdout range checks.
    refused(&base("resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", holdout=0)"), "assigned.holdout", "0");
    refused(&base("resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", holdout=100)"), "assigned.holdout", "100");
    refused(&base("resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", split=\"72 18\", holdout=100)"), "assigned.holdout", "100");
    refused(&base("resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", holdout=10.5)"), "assigned.holdout", "10.5");
    refused(&base("resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", holdout=-5)"), "assigned.holdout", "-5");

    // Non-fixed and empty arguments, and `when` guards on `assigned(...)`.
    refused(
        &base("resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\", split=`${80} 20`)"),
        "assigned.not_fixed",
        "`${80} 20`",
    );
    refused(&base("resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", holdout=5 + 5)"), "assigned.not_fixed", "5 + 5");
    refused(&base("resource headline: enum<\"calm\", \"sleep\"> = assigned(\"\")"), "assigned.not_fixed", "\"\"");
    let guarded = "use assigned from \"nuxie/experiments\"\n\ncomponent App\n  state ready = false\n  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")  when ready == true\n";
    refused(guarded, "assigned.not_fixed", "ready == true");

    // Duplicate experiment name in one Experience.
    let dup = "use assigned from \"nuxie/experiments\"\n\ncomponent App\n  resource a: enum<\"calm\", \"sleep\"> = assigned(\"headline\")\n  resource b: enum<\"calm\", \"sleep\"> = assigned(\"headline\")\n";
    let [refusal] = refusals_of(&[("main.pr", dup)])
        .try_into()
        .unwrap_or_else(|found: Vec<Refusal>| panic!("{found:#?}"));
    assert_eq!(refusal.id, "assigned.duplicate");
    assert_eq!(refusal.at.start.line, 5);

    // `assigned(...)` is out of reach inside `send server` steps.
    let in_steps = "\
use assigned from \"nuxie/experiments\"

shape Done
  ok: boolean

send server run(): Done
  let h: enum<\"calm\", \"sleep\"> = assigned(\"headline\", split=\"bad\", holdout=999)
  Done(ok=true)

component App
";
    refused(in_steps, "steps.reach", "assigned(\"headline\", split=\"bad\", holdout=999)");
}

/// Refusal tests for `nux/recording`: size, animation, shipping, use,
/// unknown take, children beneath `recording-device`, unknown `preview=`,
/// quoted/bare value rules, `id.unknown` on `target` / `target-device`,
/// and `asset.missing` on `recording-audio`.
#[test]
fn recording_library_refusals() {
    let base = |launch_body: &str| {
        format!(
            "\
use recording-device, recording-camera, recording-audio, recording-export from \"nux/recording\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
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
      text \"Welcome\" id=\"title\"
      button id=\"close\" press=close
        text \"Close\"

take departure
  event started
  tap \"close\"
  expect ended

keyframes launch
  0s opacity=1
  3s opacity=1

keyframes pct
  0% opacity=1
  100% opacity=1

component Launch
  view
{launch_body}
"
        )
    };

    // Odd height -> recording.size
    let odd_height = base("    column width=1920 height=1081 animation=\"launch\"\n      recording-device id=\"phone\" take=departure");
    refused(&odd_height, "recording.size", "height=1081");

    // Missing size -> recording.size
    let no_size = base("    column animation=\"launch\"\n      recording-device id=\"phone\" take=departure");
    refused(&no_size, "recording.size", "column animation");

    // Percent size -> recording.size
    let pct_size = base("    column width=\"100%\" height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departure");
    refused(&pct_size, "recording.size", "width=\"100%\"");

    // Missing animation -> recording.animation
    let no_anim = base("    column width=1920 height=1080\n      recording-device id=\"phone\" take=departure");
    refused(&no_anim, "recording.animation", "column width=1920");

    // Percent keyframes -> recording.animation
    let pct_anim = base("    column width=1920 height=1080 animation=\"pct 3s\"\n      recording-device id=\"phone\" take=departure");
    refused(&pct_anim, "recording.animation", "\"pct 3s\"");

    // Infinite animation -> recording.animation
    let inf_anim = base("    column width=1920 height=1080 animation=\"launch infinite\"\n      recording-device id=\"phone\" take=departure");
    refused(&inf_anim, "recording.animation", "\"launch infinite\"");

    // Delay -> recording.animation
    let delay_anim = base("    column width=1920 height=1080 animation=\"launch 3s 500ms\"\n      recording-device id=\"phone\" take=departure");
    refused(&delay_anim, "recording.animation", "\"launch 3s 500ms\"");

    // Direction -> recording.animation
    let dir_anim = base("    column width=1920 height=1080 animation=\"launch alternate\"\n      recording-device id=\"phone\" take=departure");
    refused(&dir_anim, "recording.animation", "\"launch alternate\"");

    // Fill -> recording.animation
    let fill_anim = base("    column width=1920 height=1080 animation=\"launch none\"\n      recording-device id=\"phone\" take=departure");
    refused(&fill_anim, "recording.animation", "\"launch none\"");

    // Child beneath recording-device -> tag.inside
    let with_child = base("    column width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n        text \"Overlay\"");
    refused(&with_child, "tag.inside", "text \"Overlay\"");

    // `preview=` is not accepted on recording-device -> tag.attribute
    let with_preview = base("    column width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departure preview=\"home\"");
    refused(&with_preview, "tag.attribute", "preview=");

    // Quoted take name -> tag.value
    let quoted_take = base("    column width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=\"departure\"");
    refused(&quoted_take, "tag.value", "\"departure\"");

    // Bare look=none / touches=none refused -> tag.value
    let bare_look = base("    column width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=none");
    refused(&bare_look, "tag.value", "none");

    let bare_touches = base("    column width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departure touches=none");
    refused(&bare_touches, "tag.value", "none");

    // Unknown take -> take.unknown listing existing take
    let bad_take = base("    column width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departre");
    refused(&bad_take, "take.unknown", "departre");
    let bad_take_refusals = refusals_of(&[("main.pr", &bad_take)]);
    assert!(bad_take_refusals[0].message.contains("`departure`"), "{bad_take_refusals:#?}");

    // Unknown camera target -> id.unknown
    let bad_target = base("    column width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera target=\"missing\"");
    refused(&bad_target, "id.unknown", "\"missing\"");

    // Unknown camera target-device -> id.unknown
    let bad_device = base("    column width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera target-device=\"missing\"");
    refused(&bad_device, "id.unknown", "\"missing\"");

    // Camera target-device pointing at a non-device element -> tag.value
    let non_device = base("    column id=\"stage\" width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera target-device=\"stage\"");
    refused_nth(&non_device, "tag.value", "\"stage\"", 1);

    // Missing audio file -> asset.missing
    let bad_audio = base("    column width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-audio file=\"assets/missing.wav\"");
    refused(&bad_audio, "asset.missing", "\"assets/missing.wav\"");

    // Stray recording-camera in non-recording component -> recording.ships
    let stray = base("    column width=1920 height=1080 animation=\"launch\"\n      recording-camera yaw=10");
    refused(&stray, "recording.ships", "recording-camera yaw=10");

    // Preview of a recording component -> recording.used, naming every `nux/recording` tag in its fix
    let with_rec_preview = format!(
        "{}\npreview \"Launch\"\n  Launch\n",
        base("    column width=1920 height=1080 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera yaw=10")
    );
    refused_nth(&with_rec_preview, "recording.used", "Launch", 2);
    let preview_refusals = refusals_of(&[("main.pr", &with_rec_preview)]);
    assert!(
        preview_refusals[0].fix.contains("remove every `nux/recording` tag from it"),
        "expected recording.used fix to name every nux/recording tag: {preview_refusals:#?}"
    );
    assert!(
        !preview_refusals[0].fix.contains("remove `recording-device` from it"),
        "recording.used fix should not tell authors to remove only recording-device: {preview_refusals:#?}"
    );
}

/// Refusal tests for `on` and `task` inside a recording component: root-only
/// hearing/task forms (`on navigate`, `once` on `on` and `task`) stay refused
/// with recording-specific messages, type/event/action mistakes check in the
/// recording's own context, and non-recording non-root components still refuse
/// `on` (`on.place`) and `task` (`root.only`).
#[test]
fn recording_on_and_task_refusals() {
    let rec_with = |extra_top: &str, members: &str| {
        format!(
            "\
use recording-device from \"nux/recording\"
{extra_top}
routes nav
  home \"/\"

event client started(plan: string)

component App
  on started
    begin
  action begin(plan: string)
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

take departure
  event started plan=\"free\"
  tap \"close\"
  expect ended

keyframes launch
  0s opacity=1
  3s opacity=1

component Launch
{members}  view
    column width=1920 height=1080 animation=\"launch\"
      recording-device id=\"phone\" take=departure
"
        )
    };

    // `on navigate` in a recording -> navigate.routes (recording has no router)
    let on_nav = rec_with(
        "use navigate from \"nux/app\"\n",
        "  state seen = false\n  on navigate\n    follow\n  action follow(to: Location)\n    seen = true\n",
    );
    refused(&on_nav, "navigate.routes", "on navigate");
    let on_nav_r = refusals_of(&[("main.pr", &on_nav)]);
    assert!(on_nav_r[0].message.contains("recording `Launch` has no router"), "{on_nav_r:#?}");

    // `once(...)` on `on` in a recording -> once.inside
    let on_once = rec_with(
        "",
        "  state seen = false\n  on started\n    once(mark)\n  action mark\n    seen = true\n",
    );
    refused(&on_once, "once.inside", "once");
    let on_once_r = refusals_of(&[("main.pr", &on_once)]);
    assert!(on_once_r[0].message.contains("recording `Launch` never starts an Experience"), "{on_once_r:#?}");

    // `once(..., per=7d)` on `on` in a recording -> once.inside
    let on_once_per = rec_with(
        "",
        "  state seen = false\n  on started\n    once(mark, per=7d)\n  action mark\n    seen = true\n",
    );
    refused(&on_once_per, "once.inside", "7d");

    // `change(once(...))` on `task` in a recording (even reading an outside resource) -> once.inside
    let task_once = rec_with(
        "resource client active: boolean\n",
        "  state seen = false\n  task kick  when active\n    change(once(mark))\n  action mark\n    seen = true\n",
    );
    refused(&task_once, "once.inside", "once");
    let task_once_r = refusals_of(&[("main.pr", &task_once)]);
    assert!(task_once_r[0].message.contains("recording `Launch` never starts an Experience"), "{task_once_r:#?}");

    // Unknown event on `on` in a recording -> on.not_event
    let bad_event = rec_with(
        "",
        "  state seen = false\n  on missing_event\n    mark\n  action mark\n    seen = true\n",
    );
    refused(&bad_event, "on.not_event", "missing_event");

    // Duplicate `on` in a recording -> on.twice
    let dup_event = rec_with(
        "",
        "  state seen = false\n  on started\n    mark\n  on started\n    mark\n  action mark\n    seen = true\n",
    );
    refused_nth(&dup_event, "on.twice", "on started", 2);

    // Wrong parameter type on `on` action in a recording -> on.action
    let bad_on_action = rec_with(
        "",
        "  state count = 0\n  on started\n    mark\n  action mark(plan: number)\n    count = plan\n",
    );
    refused(&bad_on_action, "on.action", "mark");

    // Non-boolean `when` on `task` in a recording -> type.mismatch
    let bad_when = rec_with(
        "",
        "  state count = 0\n  task tick  when count\n    after(1s, bump)\n  action bump\n    count = count + 1\n",
    );
    refused_nth(&bad_when, "type.mismatch", "count", 1);

    // Task naming an action that takes parameters -> call.arguments
    let task_takes_param = rec_with(
        "",
        "  state ready = false\n  state count = 0\n  task tick  when ready\n    after(1s, bump)\n  action bump(n: number)\n    count = n\n",
    );
    refused(&task_takes_param, "call.arguments", "bump");

    // Task naming a request (`exit`) -> task.action
    let task_request = rec_with(
        "",
        "  state ready = false\n  task tick  when ready\n    after(1s, exit)\n",
    );
    refused_nth(&task_request, "task.action", "exit", 1);

    // Task with a fixed key -> task.key_fixed
    let task_fixed_key = rec_with(
        "",
        "  state ready = false\n  state count = 0\n  task tick  when ready  key=\"constant\"\n    after(1s, bump)\n  action bump\n    count = count + 1\n",
    );
    refused(&task_fixed_key, "task.key_fixed", "\"constant\"");

    // Non-recording non-root component still refuses `on` (on.place) and `task` (root.only)
    let non_rec_on = "\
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
  state seen = false
  on started
    mark
  action mark
    seen = true
  view
    column
      text \"Hi\"
";
    refused_nth(non_rec_on, "on.place", "on started", 1);

    let non_rec_task = "\
routes nav
  home \"/\"

component App
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state ready = false
  task tick  when ready
    after(1s, mark)
  action mark
    ready = false
  view
    column
      text \"Hi\"
";
    refused(non_rec_task, "root.only", "task tick  when ready\n    after(1s, mark)");
}

/// Refusals for keying `nux/recording` tag attributes: non-keyable and
/// unknown attributes (listing keyable ones), `recording-export` (no keyable
/// attributes), wrong key value types (`tag.value`), unknown `target` id
/// (`id.unknown`), invalid ranges on tag headings (`keyframes.range`), invalid
/// spring curve (`easing.value`), tag heading outside player
/// (`keyframes.heading_outside`), duplicate attribute at same time across two
/// frames (`keyframes.key_twice`), and engine tag (`text-motion`) still
/// refused with `id.unknown` unchanged.
#[test]
fn recording_keying_refusals() {
    let base = |kf: &str, launch_body: &str| {
        format!(
            "\
use recording-device, recording-camera, recording-audio, recording-export from \"nux/recording\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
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
      text \"Welcome\" id=\"title\"
      button id=\"close\" press=close
        text \"Close\"

take departure
  event started
  tap \"close\"
  expect ended

{kf}

component Launch
  view
{launch_body}
"
        )
    };

    let device_view = "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera id=\"camera\"\n      recording-audio id=\"vo\" file=\"assets/vo.wav\"\n      recording-export id=\"exp\"";
    let device_no_audio_view = "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera id=\"camera\"\n      recording-export id=\"exp\"";

    // Non-keyable attributes on recording-device (`look`, `take`, `shadow`, `touches`) -> keyframes.tag_attribute with keyable list
    for (attr, val) in [("look", "\"flat\""), ("take", "departure"), ("shadow", "\"soft\""), ("touches", "\"dot\"")] {
        let src = base(&format!("keyframes launch\n  \"phone\"\n    0s {attr}={val}\n    2s rotate-y=0"), device_no_audio_view);
        refused(&src, "keyframes.tag_attribute", &format!("{attr}="));
        let r = refusals_of(&[("main.pr", &src)]);
        assert!(r[0].message.contains("`rotate-y`"), "{attr}: {}", r[0].message);
        assert!(r[0].message.contains("`time`"), "{attr}: {}", r[0].message);
    }

    // Non-keyable attribute on recording-camera (`target-device`) -> keyframes.tag_attribute
    let cam_non_keyable = base("keyframes launch\n  \"camera\"\n    0s target-device=\"phone\"\n    2s zoom=1", device_no_audio_view);
    refused(&cam_non_keyable, "keyframes.tag_attribute", "target-device");
    let r = refusals_of(&[("main.pr", &cam_non_keyable)]);
    assert!(r[0].message.contains("`target`") && r[0].message.contains("`zoom`"), "{}", r[0].message);

    // Unknown attribute on recording-device (`spin`) -> keyframes.tag_attribute with keyable list
    let unknown_attr = base("keyframes launch\n  \"phone\"\n    0s spin=10\n    2s rotate-y=0", device_no_audio_view);
    refused(&unknown_attr, "keyframes.tag_attribute", "spin");
    let r = refusals_of(&[("main.pr", &unknown_attr)]);
    assert!(r[0].message.contains("`rotate-y`") && r[0].message.contains("`translate-x`"), "{}", r[0].message);

    // Near-spelling hint on misspelled keyable attribute (`opacit`) -> keyframes.tag_attribute
    let near_attr = base("keyframes launch\n  \"phone\"\n    0s opacit=0.5\n    2s rotate-y=0", device_no_audio_view);
    refused(&near_attr, "keyframes.tag_attribute", "opacit");
    let r = refusals_of(&[("main.pr", &near_attr)]);
    assert!(r[0].message.contains("`opacity` is spelled near it"), "{}", r[0].message);

    // `recording-export` has no keyable attributes -> keyframes.tag_attribute
    let export_fps = base("keyframes launch\n  \"exp\"\n    0s fps=30\n    2s fps=60", device_no_audio_view);
    refused(&export_fps, "keyframes.tag_attribute", "fps");
    let r = refusals_of(&[("main.pr", &export_fps)]);
    assert!(r[0].message.contains("has no attributes a key can move"), "{}", r[0].message);

    // Wrong value types on tag keys -> tag.value
    let bad_num = base("keyframes launch\n  \"phone\"\n    0s rotate-y=\"fast\"\n    2s rotate-y=0", device_no_audio_view);
    refused(&bad_num, "tag.value", "\"fast\"");

    let bad_time = base("keyframes launch\n  \"phone\"\n    0s time=5\n    2s time=1s", device_no_audio_view);
    refused(&bad_time, "tag.value", "5");

    let bad_target_selector = base("keyframes launch\n  \"camera\"\n    0s target=\"#title\"\n    2s target=none", device_no_audio_view);
    refused(&bad_target_selector, "tag.value", "\"#title\"");

    // Unknown element id in `target` key -> id.unknown
    let unknown_target = base("keyframes launch\n  \"camera\"\n    0s target=none\n    2s target=\"missing\"", device_no_audio_view);
    refused(&unknown_target, "id.unknown", "\"missing\"");

    // Invalid range on a tag heading (`from` past `to`) -> keyframes.range
    let bad_range = base("keyframes launch\n  \"phone\" from=2s to=1s\n    0s rotate-y=0\n    3s rotate-y=10", device_no_audio_view);
    refused(&bad_range, "keyframes.range", "1s");

    // Invalid spring on a tag key -> easing.value
    let bad_spring = base("keyframes launch\n  \"phone\"\n    0s rotate-y=-10 animation-timing-function=\"-primer-spring(100, 0, 1)\"\n    2s rotate-y=0", device_no_audio_view);
    refused(&bad_spring, "easing.value", "\"-primer-spring(100, 0, 1)\"");

    // Springs in `keyframes` are accepted only under host-read tag headings:
    // an ordinary element heading (both in a recording's mixed block and in a
    // shipped component, and even when its `id` matches a host tag elsewhere)
    // refuses `-primer-spring(...)` with `easing.value` and main's exact text.
    let element_spring_bounce = base(
        "keyframes launch\n  \"phone\"\n    0s rotate-y=-10 animation-timing-function=\"-primer-spring(0.3)\"\n    2s rotate-y=0\n  \"caption\"\n    0s opacity=0 animation-timing-function=\"-primer-spring(0.3)\"\n    2s opacity=1",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      text \"Hi\" id=\"caption\"",
    );
    refused_nth(&element_spring_bounce, "easing.value", "\"-primer-spring(0.3)\"", 1);
    let r = refusals_of(&[("main.pr", &element_spring_bounce)]);
    assert_eq!(r[0].message, "`-primer-spring(0.3)` is not a curve a key eases along");

    let shipped_element_spring = "\
routes nav
  home \"/\"

event client started()

keyframes fade_title
  \"title\"
    0ms opacity=0 animation-timing-function=\"-primer-spring(180, 22, 1)\"
    300ms opacity=1

component App
  on started
    begin
  action begin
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
    column animation=\"fade_title\"
      text \"Welcome\" id=\"title\"
      button id=\"close\" press=close
        text \"Close\"
";
    refused(shipped_element_spring, "easing.value", "\"-primer-spring(180, 22, 1)\"");
    let r = refusals_of(&[("main.pr", shipped_element_spring)]);
    assert_eq!(r[0].message, "`-primer-spring(180, 22, 1)` is not a curve a key eases along");

    // Deferred heading whose `id` matches a host tag in a recording, but
    // resolved to an ordinary element in a shipped component, also refuses
    // `-primer-spring(...)` with main's exact `easing.value` message.
    let shadowed_element_spring = "\
use recording-device from \"nux/recording\"

routes nav
  home \"/\"

event client started()

keyframes fade_box
  \"phone\"
    0ms opacity=0 animation-timing-function=\"-primer-spring(0.3)\"
    300ms opacity=1

keyframes rec_anim
  \"phone\"
    0s rotate-y=-10 animation-timing-function=\"-primer-spring(0.3)\"
    2s rotate-y=0

component App
  on started
    begin
  action begin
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
    column animation=\"fade_box\"
      text \"Welcome\" id=\"phone\"
      button id=\"close\" press=close
        text \"Close\"

take departure
  event started
  tap \"close\"
  expect ended

component Launch
  view
    column width=360 height=640 animation=\"rec_anim\"
      recording-device id=\"phone\" take=departure
";
    refused(shadowed_element_spring, "easing.value", "\"-primer-spring(0.3)\"");
    let r = refusals_of(&[("main.pr", shadowed_element_spring)]);
    assert_eq!(r[0].message, "`-primer-spring(0.3)` is not a curve a key eases along");

    // Same attribute keyed twice at the same time across two frames -> keyframes.key_twice
    let key_twice = base("keyframes launch\n  \"phone\"\n    1s rotate-y=-10 animation-timing-function=\"linear\"\n    1s rotate-y=10 animation-timing-function=\"ease-out\"\n    2s rotate-y=0", device_no_audio_view);
    refused_nth(&key_twice, "keyframes.key_twice", "rotate-y", 1);

    // Host tag outside the player -> keyframes.heading_outside
    let outside = base(
        "keyframes launch\n  \"phone\"\n    0s rotate-y=-10\n    2s rotate-y=0",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      column animation=\"launch\"\n        text \"inside\"",
    );
    refused_nth(&outside, "keyframes.heading_outside", "\"launch\"", 1);

    // Non-keyable `file` on `recording-audio` -> keyframes.tag_attribute (with audio asset handed in)
    let audio_file = base("keyframes launch\n  \"vo\"\n    0s file=\"assets/vo.wav\"\n    2s volume=0", device_view);
    let audio_asset = primer_compile::Asset { path: "assets/vo.wav", kind: primer_compile::AssetKind::Other, bytes: 1024 };
    let audio_err = primer_compile::check_in(&[("main.pr", &audio_file)], &[audio_asset], &[], "main").unwrap_err();
    assert_eq!(audio_err.refusals[0].id, "keyframes.tag_attribute", "{:?}", audio_err.refusals);
    assert!(audio_err.refusals[0].message.contains("`volume`") && audio_err.refusals[0].message.contains("`muted`"), "{}", audio_err.refusals[0].message);

    // Goal 2 Ask A7: `text-motion` (`opacity`, `x`, `y`) and `text-range`
    // (`modify-from`, `modify-to`, `falloff-from`, `falloff-to`, `offset`) are
    // keyable in `keyframes` blocks and emit keyframes onto their engine
    // records (with `TextModifierGroup.modifierFlags` covering keyed properties).
    let engine_tag = "\
use text-motion, text-range from \"nux/text\"

routes nav
  home \"/\"

event client started()

keyframes move_text
  \"tm\"
    0ms opacity=0 y=12
    300ms opacity=1 y=0
  \"tr\"
    0ms offset=-0.2 modify-from=0 modify-to=0.5 falloff-from=0 falloff-to=0.4
    300ms offset=1.2 modify-from=0 modify-to=1 falloff-from=0 falloff-to=1

component App
  on started
    begin
  action begin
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
    column animation=\"move_text\"
      text \"Welcome\" id=\"title\"
      text-motion id=\"tm\" target=\"title\"
        text-range id=\"tr\" unit=\"word\"
      button id=\"close\" press=close
        text \"Close\"
";
    let files = [("main.pr", engine_tag)];
    let checked = primer_compile::check(&files, "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let home = checked.components.iter().find(|c| c.name.text == "Home").expect("Home component");
    let has_tm_and_tr_joins = |nodes: &[primer_compile::checked::ViewNode]| -> (usize, usize) {
        let mut tm = 0usize;
        let mut tr = 0usize;
        let mut stack: Vec<&primer_compile::checked::ViewNode> = nodes.iter().collect();
        while let Some(node) = stack.pop() {
            if let primer_compile::checked::ViewNode::Element(el) = node {
                for tag in &el.tags {
                    if tag.id.as_ref().is_some_and(|id| id.text == "tm") {
                        tm += tag.joins.len();
                    }
                    for child in &tag.children {
                        if child.id.as_ref().is_some_and(|id| id.text == "tr") {
                            tr += child.joins.len();
                        }
                    }
                }
                stack.extend(&el.children);
            }
        }
        (tm, tr)
    };
    assert_eq!(has_tm_and_tr_joins(&home.view), (1, 1), "both text-motion and text-range should attach TagJoin");
    let header = primer_compile::Header { app: "app", experience: "text-motion-keyed", version: 1 };
    let host = primer_compile::emit_for_host(&checked, &files, &header).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let tables = host.plan.tables();
    assert!(!tables.motions.is_empty(), "emits command-made motion for keyed text-motion/text-range");
    // 2 keyed objects (`TextModifierGroup` and `TextModifierRange`) carrying the 7 keyed properties.
    assert_eq!(tables.motion_targets.len(), 2, "expected 2 keyed objects (text-motion + text-range): {:?}", tables.motion_targets);
    assert!(host.warnings.warnings.is_empty(), "unexpected warnings: {:?}", host.warnings.warnings);

    // Also works when keyed directly from the text element's own `animation=`.
    let on_text = engine_tag
        .replace("column animation=\"move_text\"", "column")
        .replace("text \"Welcome\" id=\"title\"", "text \"Welcome\" id=\"title\" animation=\"move_text\"");
    let on_text_files = [("main.pr", on_text.as_str())];
    let on_text_checked = primer_compile::check(&on_text_files, "main").unwrap_or_else(|r| panic!("{}", r.text(&on_text_files)));
    let on_text_host = primer_compile::emit_for_host(&on_text_checked, &on_text_files, &header).unwrap_or_else(|r| panic!("{}", r.text(&on_text_files)));
    assert_eq!(on_text_host.plan.tables().motion_targets.len(), 2);

    // Non-keyable `target` on `text-motion` and `unit` on `text-range` are
    // refused with `keyframes.tag_attribute`.
    let bad_tm = engine_tag.replace("0ms opacity=0 y=12", "0ms target=\"title\"");
    refused(&bad_tm, "keyframes.tag_attribute", "target=");
    let bad_tr = engine_tag.replace("0ms offset=-0.2 modify-from=0 modify-to=0.5 falloff-from=0 falloff-to=0.4", "0ms unit=\"letter\"");
    refused(&bad_tr, "keyframes.tag_attribute", "unit=");
}

/// Refusals for recording-only checks (piece 5):
/// `camera.one`, `export.one`, `export.fps`, `audio.kind`, `camera.needs_3d`,
/// `camera.target_device`, `device.key_unused`, `recording.time_curve`, and
/// `recording.value` (written and keyed, raised and not raised, including
/// cross-file `keyframes` and offered edits).
#[test]
fn recording_only_check_refusals() {
    let base = |kf: &str, launch_body: &str| {
        format!(
            "\
use recording-device, recording-camera, recording-audio, recording-export from \"nux/recording\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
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
      text \"Welcome\" id=\"title\"
      button id=\"close\" press=close
        text \"Close\"

take departure
  event started
  tap \"close\"
  expect ended

{kf}

component Launch
  view
{launch_body}
"
        )
    };
    let plain_kf = "keyframes launch\n  0s opacity=1\n  3s opacity=1";
    let audio_assets = [
        primer_compile::Asset { path: "assets/vo.wav", kind: primer_compile::AssetKind::Other, bytes: 1024 },
        primer_compile::Asset { path: "assets/vo.m4a", kind: primer_compile::AssetKind::Other, bytes: 1024 },
        primer_compile::Asset { path: "assets/vo.mp3", kind: primer_compile::AssetKind::Other, bytes: 1024 },
        primer_compile::Asset { path: "assets/vo.ogg", kind: primer_compile::AssetKind::Other, bytes: 1024 },
        primer_compile::Asset { path: "assets/vo.WAV", kind: primer_compile::AssetKind::Other, bytes: 1024 },
        primer_compile::Asset { path: "assets/vo.flac", kind: primer_compile::AssetKind::Other, bytes: 1024 },
        primer_compile::Asset { path: "assets/clip.mp4", kind: primer_compile::AssetKind::Other, bytes: 1024 },
        primer_compile::Asset { path: "assets/hero.jpg", kind: primer_compile::AssetKind::Picture { width: 100, height: 100 }, bytes: 1024 },
        primer_compile::Asset { path: "assets/noext", kind: primer_compile::AssetKind::Other, bytes: 1024 },
    ];
    let check_ok = |src: &str| {
        if let Err(err) = primer_compile::check_in(&[("main.pr", src)], &audio_assets, &[], "main") {
            panic!("expected to compile, got:\n{}", err.text(&[("main.pr", src)]));
        }
    };
    fn span_text(src: &str, at: Span) -> &str {
        let offset = |pos: Pos| -> usize {
            let line_start: usize = src.split_inclusive('\n').take(pos.line.saturating_sub(1) as usize).map(str::len).sum();
            let line = src.get(line_start..).unwrap_or_default();
            line_start + line.char_indices().nth(pos.column.saturating_sub(1) as usize).map_or(line.len(), |(index, _)| index)
        };
        let (start, end) = (offset(at.start), offset(at.end));
        src.get(start..end).unwrap_or_default()
    }
    let check_refused = |src: &str, id: &str, cover: &str| {
        let err = primer_compile::check_in(&[("main.pr", src)], &audio_assets, &[], "main")
            .err()
            .unwrap_or_else(|| panic!("expected `{id}` refusal, but compiled:\n{src}"));
        let first = err.refusals.first().expect("a refusal");
        assert_eq!(first.id, id, "expected `{id}`, got:\n{}", err.text(&[("main.pr", src)]));
        let actual = span_text(src, first.at);
        assert_eq!(actual, cover, "expected `{id}` covering `{cover}`, got `{actual}`:\n{}", err.text(&[("main.pr", src)]));
        err
    };

    // 1. camera.one
    let two_cams = base(
        plain_kf,
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera id=\"c1\"\n      recording-camera id=\"c2\"",
    );
    let err = check_refused(&two_cams, "camera.one", "recording-camera");
    assert_eq!(err.refusals[0].also.len(), 1, "camera.one should point at first camera");

    // Two separate recording components each with one camera -> ok
    let two_recs = format!(
        "{}\ncomponent Second\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera id=\"c1\"\n      recording-export fps=30\n",
        base(
            plain_kf,
            "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera id=\"c1\"\n      recording-export fps=60"
        )
    );
    check_ok(&two_recs);

    // 2. export.one & export.fps
    let two_exports = base(
        plain_kf,
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-export fps=60\n      recording-export fps=30",
    );
    let err = check_refused(&two_exports, "export.one", "recording-export");
    assert_eq!(err.refusals[0].also.len(), 1, "export.one should point at first export");

    for bad_fps in ["24", "0", "-30", "120", "30.5", "\"60\""] {
        let src = base(
            plain_kf,
            &format!("    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-export fps={bad_fps}"),
        );
        check_refused(&src, "export.fps", bad_fps);
    }
    for good_fps in ["30", "60"] {
        let src = base(
            plain_kf,
            &format!("    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-export fps={good_fps}"),
        );
        check_ok(&src);
    }

    // 3. audio.kind
    for bad_file in ["assets/vo.flac", "assets/clip.mp4", "assets/hero.jpg", "assets/noext"] {
        let src = base(
            plain_kf,
            &format!("    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-audio id=\"vo\" file=\"{bad_file}\""),
        );
        check_refused(&src, "audio.kind", &format!("\"{bad_file}\""));
    }
    for good_file in ["assets/vo.m4a", "assets/vo.mp3", "assets/vo.wav", "assets/vo.ogg", "assets/vo.WAV"] {
        let src = base(
            plain_kf,
            &format!("    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-audio id=\"vo\" file=\"{good_file}\""),
        );
        check_ok(&src);
    }
    // Missing audio file with wrong extension still reports `asset.missing` first
    let missing_flac = base(
        plain_kf,
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-audio id=\"vo\" file=\"assets/absent.flac\"",
    );
    check_refused(&missing_flac, "asset.missing", "\"assets/absent.flac\"");

    // 4. camera.needs_3d (written and keyed, on both look="flat" and look="none")
    for (attr, val) in [("yaw", "15"), ("pitch", "-5"), ("focal-length", "35"), ("aperture", "2.8"), ("focus", "100")] {
        for look in ["flat", "none"] {
            let written = base(
                plain_kf,
                &format!("    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"{look}\"\n      recording-camera id=\"cam\" {attr}={val}"),
            );
            check_refused(&written, "camera.needs_3d", &format!("{attr}={val}"));

            let keyed = base(
                &format!("keyframes launch\n  \"cam\"\n    0s {attr}={val}\n    2s {attr}=1"),
                &format!("    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"{look}\"\n      recording-camera id=\"cam\""),
            );
            check_refused(&keyed, "camera.needs_3d", &format!("{attr}={val}"));
        }
        // Allowed when one device is 3d (default or explicit) beside a flat device
        let mixed_ok = base(
            &format!("keyframes launch\n  \"cam\"\n    0s {attr}={val}\n    2s {attr}=1"),
            &format!("    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"flat_dev\" take=departure look=\"flat\"\n      recording-device id=\"solid_dev\" take=departure\n      recording-camera id=\"cam\" {attr}={val}"),
        );
        check_ok(&mixed_ok);
    }
    // 2D camera attributes are allowed with no 3D device
    let cam_2d_ok = base(
        "keyframes launch\n  \"cam\"\n    0s roll=5 pan-x=10 pan-y=-10 zoom=1.2 target=\"title\" target-framing=0.4 target-strength=0.9\n    2s roll=0 pan-x=0 pan-y=0 zoom=1 target=none target-framing=0.5 target-strength=1",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"flat\"\n      recording-camera id=\"cam\" roll=2 pan-x=1 pan-y=1 zoom=1.1 target=\"title\" target-framing=0.5 target-strength=1",
    );
    check_ok(&cam_2d_ok);

    // 5. camera.target_device (written and keyed; named and unnamed devices; not raised for target=none or 1 device or when target-device is written)
    let two_dev_written = base(
        plain_kf,
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-device id=\"tablet\" take=departure\n      recording-camera id=\"cam\" target=\"title\"",
    );
    let err = check_refused(&two_dev_written, "camera.target_device", "target=\"title\"");
    assert!(err.refusals[0].fix.contains("target-device=\"phone\""), "{}", err.refusals[0].fix);

    let two_dev_keyed = base(
        "keyframes launch\n  \"cam\"\n    0s target=none\n    2s target=\"title\"\n    3s target=none",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-device id=\"tablet\" take=departure\n      recording-camera id=\"cam\"",
    );
    check_refused(&two_dev_keyed, "camera.target_device", "target=\"title\"");

    let two_dev_unnamed = base(
        plain_kf,
        "    column width=360 height=640 animation=\"launch\"\n      recording-device take=departure\n      recording-device take=departure\n      recording-camera id=\"cam\" target=\"title\"",
    );
    let err = check_refused(&two_dev_unnamed, "camera.target_device", "target=\"title\"");
    assert!(err.refusals[0].fix.contains("id=\"phone\""), "{}", err.refusals[0].fix);

    // Not raised when target is only `none` (written or keyed), or with 1 device, or with `target-device=`
    let two_dev_none_ok = base(
        "keyframes launch\n  \"cam\"\n    0s target=none\n    2s target=none",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-device id=\"tablet\" take=departure\n      recording-camera id=\"cam\" target=none",
    );
    check_ok(&two_dev_none_ok);

    let two_dev_named_ok = base(
        "keyframes launch\n  \"cam\"\n    0s target=none\n    2s target=\"title\"",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-device id=\"tablet\" take=departure\n      recording-camera id=\"cam\" target=\"title\" target-device=\"phone\"",
    );
    check_ok(&two_dev_named_ok);

    let one_dev_ok = base(
        "keyframes launch\n  \"cam\"\n    0s target=\"title\"\n    2s target=none",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera id=\"cam\" target=\"title\"",
    );
    check_ok(&one_dev_ok);

    // 6. device.key_unused (written and keyed, flat vs none)
    for attr in ["rotate-x", "rotate-y", "translate-z"] {
        let flat_written = base(
            plain_kf,
            &format!("    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"flat\" {attr}=10"),
        );
        check_refused(&flat_written, "device.key_unused", &format!("{attr}=10"));

        let flat_keyed = base(
            &format!("keyframes launch\n  \"phone\"\n    0s {attr}=10\n    2s {attr}=0"),
            "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"flat\"",
        );
        check_refused(&flat_keyed, "device.key_unused", &format!("{attr}=10"));
    }
    // `rotate` is allowed on `look="flat"`, refused on `look="none"`
    let flat_rotate_ok = base(
        "keyframes launch\n  \"phone\"\n    0s rotate=-5\n    2s rotate=0",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"flat\" rotate=5",
    );
    check_ok(&flat_rotate_ok);

    for attr in ["rotate-x", "rotate-y", "rotate", "translate-z"] {
        let none_written = base(
            plain_kf,
            &format!("    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"none\" {attr}=10"),
        );
        check_refused(&none_written, "device.key_unused", &format!("{attr}=10"));

        let none_keyed = base(
            &format!("keyframes launch\n  \"phone\"\n    0s {attr}=10\n    2s {attr}=0"),
            "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure look=\"none\"",
        );
        check_refused(&none_keyed, "device.key_unused", &format!("{attr}=10"));
    }

    // 7. recording.time_curve (device `time` and audio `current-time`, edit verified, last key exempt)
    let dev_time_no_curve = base(
        "keyframes launch\n  \"phone\"\n    0s time=0s\n    3s time=3s",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure",
    );
    let err = check_refused(&dev_time_no_curve, "recording.time_curve", "time=0s");
    let edit = err.refusals[0].write.as_ref().expect("recording.time_curve should offer an edit on single-line frames");
    assert_eq!(edit.text, " animation-timing-function=\"linear\"");
    let fixed = support::with_edit(&dev_time_no_curve, edit);
    check_ok(&fixed);

    let audio_time_no_curve = base(
        "keyframes launch\n  \"vo\"\n    0s current-time=500ms\n    3s current-time=3.5s",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-audio id=\"vo\" file=\"assets/vo.m4a\"",
    );
    let err = check_refused(&audio_time_no_curve, "recording.time_curve", "current-time=500ms");
    let edit = err.refusals[0].write.as_ref().expect("recording.time_curve should offer an edit for current-time");
    let fixed = support::with_edit(&audio_time_no_curve, edit);
    check_ok(&fixed);

    // Last key for `time`/`current-time` needs no curve even if another attribute has a later frame,
    // and an explicit non-linear curve is accepted, and a single time key needs no curve.
    let time_curve_ok = base(
        "keyframes launch\n  \"phone\"\n    0s time=0s animation-timing-function=\"ease-in-out\"\n    2s time=2s\n    4s opacity=0.5\n  \"vo\"\n    1s current-time=0s",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-audio id=\"vo\" file=\"assets/vo.m4a\"",
    );
    check_ok(&time_curve_ok);

    // Invalid curve on `time` refuses `easing.value` only, without cascading `recording.time_curve`
    let time_bad_curve = base(
        "keyframes launch\n  \"phone\"\n    0s time=0s animation-timing-function=\"bogus\"\n    2s time=2s",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure",
    );
    let err = check_refused(&time_bad_curve, "easing.value", "\"bogus\"");
    assert_eq!(err.refusals.len(), 1, "must not cascade recording.time_curve when a curve was written");

    // 8. recording.value (written and keyed for all 9 bounded attributes)
    let dev_view = "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera id=\"cam\"\n      recording-audio id=\"vo\" file=\"assets/vo.m4a\"";
    // Shares (0 to 1)
    for (tag, heading, attr, bad) in [
        ("recording-device id=\"phone\" take=departure", "phone", "opacity", "-0.1"),
        ("recording-device id=\"phone\" take=departure", "phone", "opacity", "1.1"),
        ("recording-camera id=\"cam\"", "cam", "target-framing", "-0.5"),
        ("recording-camera id=\"cam\"", "cam", "target-framing", "1.5"),
        ("recording-camera id=\"cam\"", "cam", "target-strength", "-1"),
        ("recording-camera id=\"cam\"", "cam", "target-strength", "2"),
        ("recording-audio id=\"vo\" file=\"assets/vo.m4a\"", "vo", "volume", "-0.1"),
        ("recording-audio id=\"vo\" file=\"assets/vo.m4a\"", "vo", "volume", "1.2"),
    ] {
        let extra = if tag.starts_with("recording-device") {
            format!("    column width=360 height=640 animation=\"launch\"\n      {tag} {attr}={bad}")
        } else {
            format!("    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      {tag} {attr}={bad}")
        };
        let err = check_refused(&base(plain_kf, &extra), "recording.value", bad);
        assert!(err.refusals[0].message.contains("0") && err.refusals[0].message.contains("1"), "{}", err.refusals[0].message);

        let keyed = base(&format!("keyframes launch\n  \"{heading}\"\n    0s {attr}={bad}\n    2s {attr}=0.5"), dev_view);
        check_refused(&keyed, "recording.value", bad);
    }
    // Positive (> 0)
    for (tag, heading, attr, bad) in [
        ("recording-device id=\"phone\" take=departure", "phone", "scale", "0"),
        ("recording-device id=\"phone\" take=departure", "phone", "scale", "-1"),
        ("recording-camera id=\"cam\"", "cam", "zoom", "0"),
        ("recording-camera id=\"cam\"", "cam", "zoom", "-0.5"),
        ("recording-camera id=\"cam\"", "cam", "focal-length", "0"),
        ("recording-camera id=\"cam\"", "cam", "focal-length", "-20"),
        ("recording-audio id=\"vo\" file=\"assets/vo.m4a\"", "vo", "playback-rate", "0"),
        ("recording-audio id=\"vo\" file=\"assets/vo.m4a\"", "vo", "playback-rate", "-1"),
    ] {
        let extra = if tag.starts_with("recording-device") {
            format!("    column width=360 height=640 animation=\"launch\"\n      {tag} {attr}={bad}")
        } else {
            format!("    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      {tag} {attr}={bad}")
        };
        let err = check_refused(&base(plain_kf, &extra), "recording.value", bad);
        assert!(err.refusals[0].message.contains("above `0`"), "{}", err.refusals[0].message);

        let keyed = base(&format!("keyframes launch\n  \"{heading}\"\n    0s {attr}={bad}\n    2s {attr}=1"), dev_view);
        check_refused(&keyed, "recording.value", bad);
    }
    // Nonnegative (>= 0)
    let bad_aperture_written = base(
        plain_kf,
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=departure\n      recording-camera id=\"cam\" aperture=-0.5",
    );
    let err = check_refused(&bad_aperture_written, "recording.value", "-0.5");
    assert!(err.refusals[0].message.contains("`0` or above"), "{}", err.refusals[0].message);
    let bad_aperture_keyed = base("keyframes launch\n  \"cam\"\n    0s aperture=-1\n    2s aperture=0", dev_view);
    check_refused(&bad_aperture_keyed, "recording.value", "-1");

    // No artificial cap on devices, length, or unbounded attributes
    let no_caps = base(
        "keyframes launch\n  \"d1\"\n    0s translate-x=-500 rotate-y=-720\n    600s translate-x=500 rotate-y=720\n  \"cam\"\n    0s yaw=-180 pitch=-90 focus=-200\n    600s yaw=180 pitch=90 focus=500",
        "    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"d1\" take=departure\n      recording-device id=\"d2\" take=departure\n      recording-device id=\"d3\" take=departure\n      recording-device id=\"d4\" take=departure\n      recording-device id=\"d5\" take=departure\n      recording-camera id=\"cam\"",
    );
    check_ok(&no_caps);

    // Cross-file keyframes block reports keyed refusals in the keyframes file
    let main_file = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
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
      text \"Welcome\" id=\"title\"
      button id=\"close\" press=close
        text \"Close\"

take departure
  event started
  tap \"close\"
  expect ended
";
    let anim_file = "\
keyframes cross_tl
  \"phone\"
    0s time=0s
    2s time=2s
";
    let rec_file = "\
use recording-device from \"nux/recording\"

component CrossLaunch
  view
    column width=360 height=640 animation=\"cross_tl\"
      recording-device id=\"phone\" take=departure
";
    let cross_files = [("main.pr", main_file), ("anim.pr", anim_file), ("launch.pr", rec_file)];
    let cross_err = primer_compile::check_in(&cross_files, &[], &[], "main").expect_err("cross-file time_curve");
    assert_eq!(cross_err.refusals[0].id, "recording.time_curve");
    assert_eq!(cross_err.refusals[0].file, "anim");
    assert_eq!(span_text(anim_file, cross_err.refusals[0].at), "time=0s");
    let edit = cross_err.refusals[0].write.as_ref().expect("cross-file edit");
    let fixed_anim = support::with_edit(anim_file, edit);
    primer_compile::check_in(&[("main.pr", main_file), ("anim.pr", &fixed_anim), ("launch.pr", rec_file)], &[], &[], "main")
        .unwrap_or_else(|e| panic!("cross-file edit should compile:\n{}", e.text(&cross_files)));
}

#[test]
fn recording_root_must_be_one_plain_element() {
    let base = |extra_components: &str, launch_body: &str| {
        format!(
            "\
use recording-device from \"nux/recording\"

event client started()

component App
  on started
    finish
  action finish
    exit

take departure
  event started
  expect ended
{extra_components}
component Launch
  view
{launch_body}
"
        )
    };
    let check_ids = |src: &str, expected: &[&str]| {
        let err = primer_compile::check_in(&[("main.pr", src)], &[], &[], "main")
            .err()
            .unwrap_or_else(|| panic!("expected {expected:?}, but compiled:\n{src}"));
        let actual: Vec<&str> = err.refusals.iter().map(|r| r.id).collect();
        assert_eq!(actual, expected, "unexpected refusals:\n{}", err.text(&[("main.pr", src)]));
    };

    // 1. Whole view is `recording-device` alone (host-read tag, no ViewNode) -> one `recording.size` refusal.
    let device_only = base("", "    recording-device id=\"phone\" take=departure");
    check_ids(&device_only, &["recording.size"]);

    // Even with `width`/`height` on the host-read tag itself, it is not a plain root element.
    let device_sized = base("", "    recording-device id=\"phone\" take=departure width=360 height=640");
    check_ids(&device_sized, &["recording.size"]);

    // 2. Root view node is a component use `Phone()` rather than a plain element -> one `recording.size` refusal.
    let phone_component = "\ncomponent Phone\n  view\n    column\n      text \"Hi\"\n";
    let use_root = base(
        phone_component,
        "    Phone()\n    recording-device id=\"phone\" take=departure",
    );
    check_ids(&use_root, &["recording.size"]);

    let use_root_sized = base(
        phone_component,
        "    Phone() width=360 height=640\n    recording-device id=\"phone\" take=departure",
    );
    check_ids(&use_root_sized, &["recording.size"]);

    // 3. When a checker refusal was already raised inside the single written root element,
    //    do not add a secondary `recording.size` refusal on top of it.
    let device_bad_take = base("", "    recording-device id=\"phone\" take=missing");
    check_ids(&device_bad_take, &["take.unknown"]);

    let device_with_child = base("", "    recording-device id=\"phone\" take=departure\n      text \"Overlay\"");
    check_ids(&device_with_child, &["tag.inside"]);
}

/// UNIV-8400 P2 #2: keying the same `text-motion` / `text-range` property in
/// both `animation=` and `-primer-exit-animation=` must compile cleanly without a
/// false `keyframes.heading_overlap` refusal, while keying the same property
/// twice in two entrance animations is still refused.
#[test]
fn text_motion_enter_and_exit_animations_may_key_same_property() {
    let valid = "\
use text-motion, text-range from \"nux/text\"

routes nav
  home \"/\"

keyframes enter_sweep
  \"sweep\"
    0% offset=0
    100% offset=1

keyframes exit_sweep
  \"sweep\"
    0% offset=1
    100% offset=0

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home()

component Home
  state show = true
  view
    column
      if show
        Banner()

component Banner
  view
    column animation=\"enter_sweep 400ms\" -primer-exit-animation=\"exit_sweep 300ms\"
      text \"Hello world\" id=\"title\"
      text-motion target=\"title\" opacity=0
        text-range id=\"sweep\" unit=\"word\" offset=0
";
    clean(&[("main.pr", valid)]);

    // Overlapping two entrance animations on the same `text-range` property is still refused.
    let overlap_enter = "\
use text-motion, text-range from \"nux/text\"

routes nav
  home \"/\"

keyframes enter_a
  \"sweep\"
    0% offset=0
    100% offset=1

keyframes enter_b
  \"sweep\"
    0% offset=0.5
    100% offset=1

component App
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    column animation=\"enter_a 400ms\"
      row animation=\"enter_b 400ms\"
        text \"Hello world\" id=\"title\"
        text-motion target=\"title\" opacity=0
          text-range id=\"sweep\" unit=\"word\" offset=0
";
    refused(overlap_enter, "keyframes.heading_overlap", "\"enter_b 400ms\"");
}

/// Hard-cut namespace split (Phase 2A): open-core stdlib lives under `nux/*`
/// with zero legacy `nuxie/*` aliases, and both `nux/` and `nuxie/` prefixes
/// are reserved against local Experience files.
#[test]
fn open_core_stdlib_uses_nux_namespace_and_reserves_both_prefixes() {
    let valid = r#"use product from "nux/store"
use device from "nux/app"
use text-motion, text-range from "nux/text"

routes nav
  home "/"

event client opened()

component App
  resource plan = product(ios="pro")
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home title=plan.title online=device.onLine

component Home
  props
    title: string
    online: boolean
  view
    column
      text title id="t"
      text-motion target="t" opacity=0
        text-range unit="word" offset=0
"#;
    clean(&[("main.pr", valid)]);

    // Legacy `nuxie/{store,app,graphics,text,recording}` paths are refused fail-closed.
    for (name, legacy_path) in [
        ("product", "nuxie/store"),
        ("device", "nuxie/app"),
        ("shader", "nuxie/graphics"),
        ("text-motion", "nuxie/text"),
        ("recording-device", "nuxie/recording"),
    ] {
        let src = format!("use {name} from \"{legacy_path}\"\n\ncomponent App\n");
        let got = refusals_of(&[("main.pr", &src)]);
        assert!(
            got.iter().any(|r| r.id == "use.not_found"),
            "legacy `{legacy_path}` must fail with use.not_found: {got:#?}"
        );
    }

    // Both `nux/*` and `nuxie/*` namespaces are reserved against local Experience files.
    for reserved_file in ["nux/custom.pr", "nux/app.pr", "nuxie/custom.pr", "nuxie/person.pr"] {
        let got = refusals_of(&[
            ("main.pr", "component App\n"),
            (reserved_file, "shape Local\n  x: number\n"),
        ]);
        assert!(
            got.iter().any(|r| r.id == "file.library_path"),
            "local file `{reserved_file}` must be refused with file.library_path: {got:#?}"
        );
    }
}
