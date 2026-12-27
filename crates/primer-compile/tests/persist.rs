//! `persist`, last on a root state's line: how the line reads, the slot row
//! it marks saved, every place the word is refused and by which id, and
//! `expect saved`. Beside it, the compiler's own mark: a root state a
//! task's `when` reads is saved with no word, and the
//! router never is. And `persist.missing`: an action that can run once a
//! state nothing saves is back at its starting value may not read it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod common;

use common::{members, span};
use primer_compile::syntax::{Does, Member, Span};
use primer_compile::{Header, compile, compile_with_tests, read};
use primer_plan::{Plan, RowId};

const HEADER: Header<'static> = Header { app: "app", experience: "persist", version: 1 };

/// A root with the given member lines, started by `opened` with an action
/// that ends it.
fn program(lines: &str) -> String {
    format!(
        "\
event client opened()

component App
{lines}
  on opened
    begin

  action begin
    exit
"
    )
}

fn compiled(lines: &str) -> Plan {
    let main = program(lines);
    compile(&[("main.pr", main.as_str())], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&[("main.pr", main.as_str())])))
}

/// Each slot's name, and whether its row is saved.
fn saved(plan: &Plan) -> Vec<(String, bool)> {
    let t = plan.tables();
    t.slots.iter().map(|row| (t.string(row.name).unwrap().to_owned(), row.saved)).collect()
}

/// Each refusal of `files`, rooted at `main`, as its id and place.
fn refusals(files: &[(&str, &str)]) -> Vec<(String, Span)> {
    match compile(files, "main", &HEADER) {
        Ok(_) => panic!("compiled:\n{files:?}"),
        Err(refused) => refused.refusals.iter().map(|refusal| (refusal.id.to_owned(), refusal.at)).collect(),
    }
}

/// The refusals of the program with these member lines in its root.
fn refused(lines: &str) -> Vec<(String, Span)> {
    let main = program(lines);
    refusals(&[("main.pr", main.as_str())])
}

fn one(id: &str, at: Span) -> Vec<(String, Span)> {
    vec![(id.to_owned(), at)]
}

#[test]
fn the_word_reads_last_on_a_state_s_line() {
    let parsed = read("component App\n  state goal = \"\"  persist\n  state other = 1\n");
    assert_eq!(parsed.refusals, Vec::new());
    let [Member::State(goal), Member::State(other)] = members(&parsed.file) else { panic!("{:?}", parsed.file) };
    assert_eq!(goal.persist, [span(2, 20, 2, 27)]);
    assert_eq!(goal.value.span, span(2, 16, 2, 18));
    assert!(other.persist.is_empty());
}

#[test]
fn a_marked_root_state_s_slot_is_saved_and_an_unmarked_one_is_not() {
    let plan = compiled("  state goal = \"\"  persist\n  state count: number = 0\n");
    assert_eq!(saved(&plan), [("goal".to_owned(), true), ("count".to_owned(), false)]);
    assert_eq!(plan.saved_slots().len(), 1);
}

/// The word adds only the slot's marks, saved and persist: without it, the
/// plan is the one the same program made before the word existed.
#[test]
fn a_program_without_the_word_compiles_to_the_same_plan_less_the_mark() {
    let marked = compiled("  state goal = \"\"  persist\n");
    let plain = compiled("  state goal = \"\"\n");
    assert_ne!(marked.name(), plain.name());
    assert!(!plain.dump().contains("saved"), "{}", plain.dump());
    assert_eq!(marked.dump().replace(" saved=yes persist=yes", ""), plain.dump());
}

#[test]
fn on_a_component_s_state_it_is_refused_at_the_word() {
    let main = "\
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
  state open = false  persist
";
    assert_eq!(refusals(&[("main.pr", main)]), one("persist.root", span(16, 23, 16, 30)));
}

#[test]
fn on_a_derive_it_is_refused_at_the_word() {
    assert_eq!(refused("  state count = 0\n  derive doubled = count * 2  persist\n"), one("persist.derive", span(5, 31, 5, 38)));
    // At the top of a file too.
    let main = "derive limit = 3  persist\n\ncomponent App\n";
    assert_eq!(refusals(&[("main.pr", main)]), one("persist.derive", span(1, 19, 1, 26)));
    // Before its name or its value, the reader refuses it with the same id.
    assert_eq!(refused("  state count = 0\n  derive persist doubled = count\n"), one("persist.derive", span(5, 10, 5, 17)));
    assert_eq!(refused("  state count = 0\n  derive doubled = persist count\n"), one("persist.derive", span(5, 20, 5, 27)));
}

#[test]
fn on_a_resource_of_either_form_it_is_refused_at_the_word() {
    let handed = "shape Year\n  minutes: number\n\nresource year: Year  persist  needs server\n\ncomponent App\n";
    assert_eq!(refusals(&[("main.pr", handed)]), one("persist.resource", span(4, 22, 4, 29)));
    let asked = "\
event client opened()

shape Answer
  ok: boolean

source check(code: string): Answer  needs server

component App
  resource answer = check(code=\"a\")  persist
  on opened
    begin

  action begin
    exit
";
    assert_eq!(refusals(&[("main.pr", asked)]), one("persist.resource", span(9, 38, 9, 45)));
    // Beside `transient`, in either order.
    let both = asked.replace("  persist\n", "  persist  transient\n");
    assert_eq!(refusals(&[("main.pr", both.as_str())]), one("persist.resource", span(9, 38, 9, 45)));
}

#[test]
fn written_twice_it_is_refused_at_the_second_word() {
    assert_eq!(refused("  state goal = \"\"  persist persist\n"), one("persist.twice", span(4, 28, 4, 35)));
}

#[test]
fn where_a_state_s_line_cannot_carry_it_it_is_refused_at_the_word() {
    // Before the name.
    assert_eq!(refused("  state persist goal = \"\"\n"), one("persist.place", span(4, 9, 4, 16)));
    // Before the value.
    assert_eq!(refused("  state goal persist = \"\"\n"), one("persist.place", span(4, 14, 4, 21)));
    assert_eq!(refused("  state goal = persist \"\"\n"), one("persist.place", span(4, 16, 4, 23)));
    assert_eq!(refused("  state goal: string persist = \"\"\n"), one("persist.place", span(4, 22, 4, 29)));
    // On a state whose value is on the line beneath, or on that value.
    assert_eq!(refused("  state goal = persist\n    \"\"\n"), one("persist.place", span(4, 16, 4, 23)));
    assert_eq!(refused("  state goal =\n    \"\" persist\n"), one("persist.place", span(5, 8, 5, 15)));
    // With more written after it.
    assert_eq!(refused("  state goal = \"\"  persist 1\n"), one("persist.place", span(4, 20, 4, 27)));
}

const MARKED: &str = "\
event client started()

component App
  state goal = \"\"  persist
  state count = 0
  on started
    pick
  action pick
    goal = \"calm\"
";

/// The refusals of a test file holding `steps` after the event that
/// starts `MARKED`.
fn test_refused(steps: &str) -> Vec<(String, Span)> {
    let tests = format!("test \"it is saved\"\n  event started\n{steps}");
    let files = [("main.pr", MARKED), ("main.test.pr", tests.as_str())];
    match compile_with_tests(&files, "main", &HEADER) {
        Ok(_) => panic!("compiled:\n{tests}"),
        Err(refused) => refused.refusals.iter().map(|refusal| (refusal.id.to_owned(), refusal.at)).collect(),
    }
}

#[test]
fn expect_saved_reads_and_compiles() {
    let parsed = read("test \"it is saved\"\n  expect saved goal != \"calm\"\n");
    assert_eq!(parsed.refusals, Vec::new());
    let tests = "test \"it is saved\"\n  event started\n  expect saved goal == \"calm\"\n  expect saved goal != \"\"\n";
    let files = [("main.pr", MARKED), ("main.test.pr", tests)];
    let (_, compiled) = compile_with_tests(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(compiled.len(), 1);
    let [test] = parsed.file.tests.as_slice() else { panic!("{:?}", parsed.file) };
    assert!(matches!(test.steps[0].does, Does::ExpectSaved { equal: false, .. }));
}

#[test]
fn expect_saved_names_only_a_root_state_marked_persist() {
    assert_eq!(test_refused("  expect saved count == 0\n"), one("test.saved", span(3, 16, 3, 21)));
    assert_eq!(test_refused("  expect saved pick == 0\n"), one("test.saved", span(3, 16, 3, 20)));
    assert_eq!(test_refused("  expect saved nothing == 0\n"), one("test.saved", span(3, 16, 3, 23)));
    // The value fits the state's type, and is written out.
    assert_eq!(test_refused("  expect saved goal == 1\n")[0].0, "type.mismatch");
    assert_eq!(test_refused("  expect saved goal == goal\n")[0].0, "test.value_not_fixed");
}

/// An enum's value `"persist"` is quoted text, so a state that starts at
/// it can itself be marked: the quoted word is the value and the bare one
/// the mark.
#[test]
fn a_value_named_persist_can_be_marked() {
    let main = program(
        "  state choice: enum<\"persist\", \"discard\"> = \"persist\" persist\n  state other: enum<\"persist\", \"discard\"> = \"persist\"\n",
    );
    let plan = compile(&[("main.pr", main.as_str())], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&[("main.pr", main.as_str())])));
    assert_eq!(saved(&plan), [("choice".to_owned(), true), ("other".to_owned(), false)]);
}

/// A root whose tasks read `asked` in a `when`, and `ready` through a
/// derive, and whose `count` only a screen's view reads.
const WATCHED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  state asked = false
  state ready = false
  state count = 0
  derive waiting = ready and not asked

  on opened
    begin

  action begin
    asked = true
    count = 1
    nav = push(nav, path(\"home\"))

  task nudge  when asked
    after(1h, ping)

  task later  when waiting
    change(ping)

  action ping
    ready = false

  view
    for e in stack(nav) key=e.id
      Tally(n=count)  presentation=\"sheet\" swipe=none

component Tally
  props
    n: number

  view
    column
      if n > 0
        text \"Counted\"
";

/// `WATCHED` with no screen, and its tasks' action reading `count`, which
/// nothing saves.
const PINGED: &str = "\
event client opened()

component App
  state asked = false
  state ready = false
  state count = 0
  derive waiting = ready and not asked

  on opened
    begin

  action begin
    asked = true

  task nudge  when asked
    after(1h, ping)

  task later  when waiting
    change(ping)

  action ping
    count = count + 1
";

fn compiled_main(main: &str) -> Plan {
    compile(&[("main.pr", main)], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&[("main.pr", main)])))
}

/// What a task's `when` reads, directly or through a derive, is saved with
/// no word from the author, and the plan loads.
#[test]
fn a_state_a_task_s_when_reads_is_saved_with_no_word() {
    let saved = saved(&compiled_main(WATCHED));
    assert!(saved.contains(&("asked".to_owned(), true)), "{saved:?}");
    assert!(saved.contains(&("ready".to_owned(), true)), "{saved:?}");
}

/// What only a screen's view reads stays the author's to mark.
#[test]
fn a_state_only_a_view_reads_is_not_saved() {
    assert_eq!(saved(&compiled_main(WATCHED)), [("nav".to_owned(), false), ("asked".to_owned(), true), ("ready".to_owned(), true), ("count".to_owned(), false)]);
    let marked = WATCHED.replace("  state count = 0\n", "  state count = 0  persist\n");
    assert_eq!(saved(&compiled_main(&marked)), [("nav".to_owned(), false), ("asked".to_owned(), true), ("ready".to_owned(), true), ("count".to_owned(), true)]);
}

/// A task's action that reads a state nothing saves is refused at the
/// read, once though two tasks run it; marked `persist`, the same program
/// compiles and saves it.
#[test]
fn a_task_s_action_that_reads_a_state_nothing_saves_is_refused() {
    assert_eq!(refusals(&[("main.pr", PINGED)]), one("persist.missing", span(22, 13, 22, 18)));
    let marked = PINGED.replace("  state count = 0\n", "  state count = 0  persist\n");
    assert_eq!(saved(&compiled_main(&marked)), [("asked".to_owned(), true), ("ready".to_owned(), true), ("count".to_owned(), true)]);
}

/// A program whose task's action reads `asked`, the task's `when` given
/// `when`.
fn read_by_a_task(when: &str) -> String {
    format!(
        "\
event client opened()

component App
  state asked = false
  state other = false
  on opened
    begin
  action begin
    asked = true
    other = true
  task nudge  when {when}
    after(1h, ping)
  action ping
    if asked
      exit
"
    )
}

/// Saved is what is saved, not what is marked: a state a task's `when`
/// reads may be read by a task's action with no `persist`. The same
/// program whose `when` reads another state is refused at the read, with
/// the remedy of its own that marks it.
#[test]
fn a_task_s_action_may_read_what_a_when_saves() {
    assert_eq!(saved(&compiled_main(&read_by_a_task("asked"))), [("asked".to_owned(), true), ("other".to_owned(), false)]);
    let main = read_by_a_task("other");
    let Err(refused) = compile(&[("main.pr", main.as_str())], "main", &HEADER) else { panic!("compiled:\n{main}") };
    let [refusal] = refused.refusals.as_slice() else { panic!("{:#?}", refused.refusals) };
    assert_eq!((refusal.id, refusal.at), ("persist.missing", span(14, 8, 14, 13)));
    assert_eq!(refusal.written, Some(primer_compile::refusals::Written::PersistMissing));
}

/// A state that holds an entry may not be saved (`entry.value`), so a
/// task's action that reads one is not told to write `persist` on it: the
/// fix is `entry.value`'s, a state of its own set where the entry is kept,
/// marked `persist`. Followed, the program compiles.
#[test]
fn a_task_s_action_that_reads_an_entry_is_told_to_keep_what_it_needs() {
    let program = |kept: &str, read: &str| {
        format!(
            "\
routes nav
  home \"/home\"

event client started()

component App
  state kept: option<Entry> = none
  state has_kept = false  persist
  state due = false
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
    kept = top(nav)
{kept}    due = true
  task later  when due
    after(1h, remind)
  action remind
    due = false
    if {read}
      exit
  action close
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Card(close=close)  presentation=\"sheet\" swipe=\"close\"

component Card
  props
    close: action
  view
    button id=\"close\" press=close
      text \"Close\"
"
        )
    };
    let main = program("", "kept != none");
    let Err(refused) = compile(&[("main.pr", main.as_str())], "main", &HEADER) else { panic!("compiled:\n{main}") };
    let [refusal] = refused.refusals.as_slice() else { panic!("{:#?}", refused.refusals) };
    assert_eq!((refusal.id, refusal.at), ("persist.missing", span(20, 8, 20, 12)));
    assert_eq!(refusal.written, Some(primer_compile::refusals::Written::PersistMissingEntry));
    assert_eq!(
        refusal.message,
        "`remind` reads `kept`, and `task later` can run it after the Experience has left the person's device; `kept` holds an entry, which is not saved, so it is back at its starting value by then"
    );
    assert_eq!(
        refusal.fix,
        "Keep what `remind` needs in a state of its own marked `persist`, set where the entry is kept: `has_kept = true`, `kept_name = e.name`."
    );
    compiled_main(&program("    has_kept = true\n", "has_kept"));
}

/// A starting action may read state nothing saves only where it cannot
/// start while the Experience is alive: refused in a root with a task
/// whose `on` line can start it again, and not with `once` on that line
/// or with no task.
#[test]
fn a_starting_action_is_refused_only_where_it_can_start_while_alive() {
    let program = |start: &str, task: &str| {
        format!(
            "\
event client opened()

component App
  state declined = false
  state asked = false
  on opened
    {start}
  action begin
    asked = true
    if declined
      exit
{task}"
        )
    };
    let task = "  task remind  when asked\n    after(1d, settle)\n  action settle\n    asked = false\n";
    let main = program("begin", task);
    assert_eq!(refusals(&[("main.pr", main.as_str())]), one("persist.missing", span(10, 8, 10, 16)));
    compiled_main(&program("once(begin)", task));
    compiled_main(&program("begin", ""));
}

/// A task's `when` that reads the router, by `depth(nav)` or through a
/// derive of `top(nav)`, leaves the router's slot unsaved: the loader
/// refuses a saved router.
#[test]
fn the_router_is_not_saved_when_a_task_s_when_reads_it() {
    let main = "\
routes nav
  home \"/home\"

event client started()

component App
  state count = 0
  derive on_top = match top(nav) { case some(entry) => entry.name, case none => \"\" }

  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  task deep  when depth(nav) > 1
    change(ping)

  task home  when on_top == \"home\"
    change(ping)

  action ping
    count = 1

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page()

component Page
  view
    column
      text \"Home\"
";
    let plan = compiled_main(main);
    assert!(plan.tables().router.is_some());
    assert_eq!(saved(&plan), [("nav".to_owned(), false), ("count".to_owned(), false)]);
}

/// The refusals of a test file holding `steps` after the event that
/// starts `WATCHED`: none when it compiles.
fn watched_test(steps: &str) -> Vec<(String, Span)> {
    let tests = format!("test \"it is saved\"\n  event opened\n{steps}");
    let files = [("main.pr", WATCHED), ("main.test.pr", tests.as_str())];
    match compile_with_tests(&files, "main", &HEADER) {
        Ok(_) => Vec::new(),
        Err(refused) => refused.refusals.iter().map(|refusal| (refusal.id.to_owned(), refusal.at)).collect(),
    }
}

/// `expect saved` reads a state the compiler saves. One that nothing saves
/// is refused at its name once the plan is written.
#[test]
fn expect_saved_reads_a_state_the_compiler_saves() {
    assert_eq!(watched_test("  expect saved asked == true\n  expect saved ready == false\n"), Vec::new());
    assert_eq!(watched_test("  expect saved count == 0\n"), one("test.saved", span(3, 16, 3, 21)));
    let files = [("main.pr", WATCHED), ("main.test.pr", "test \"t\"\n  event opened\n  expect saved count == 0\n")];
    let Err(refused) = compile_with_tests(&files, "main", &HEADER) else { panic!("compiled") };
    assert_eq!(refused.stage, primer_compile::refusals::Stage::Writing);
}

/// A root whose task that ends the Experience reads `done`, which its
/// action sets, and `bought`, and whose `count` nothing but an action
/// reads. It starts once, so its starting action may read `count`.
const EXITED: &str = "\
event client opened()

component App
  state done = false
  state bought = false
  state count = 0

  on opened
    once(begin)

  task stop  when done and bought
    change(leave)

  action begin
    count = count + 1
    done = true

  action leave
    exit
";

/// What the `when` of a task that ends the Experience reads is saved with
/// no word. The compiler hands back only a plan that loaded.
#[test]
fn a_state_a_task_that_ends_the_experience_reads_is_saved_with_no_word() {
    let plan = compiled_main(EXITED);
    assert_eq!(saved(&plan), [("done".to_owned(), true), ("bought".to_owned(), true), ("count".to_owned(), false)]);
    assert_eq!(plan.saved_slots().len(), 2);
}

/// `expect saved` reads a state the `when` of a task that ends the
/// Experience reads.
#[test]
fn expect_saved_reads_a_state_a_task_that_ends_the_experience_reads() {
    let tests = "test \"it is saved\"\n  event opened\n  expect saved done == true\n";
    let files = [("main.pr", EXITED), ("main.test.pr", tests)];
    let (_, compiled) = compile_with_tests(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(compiled.len(), 1);
}

/// One state only the author marks, one only a task's `when` reads, one
/// both.
const BOTH_MARKS: &str = "\
event client opened()

component App
  state answer = \"\"  persist
  state done = false
  state bought = false  persist

  on opened
    once(begin)

  task stop  when done and bought
    change(leave)

  action begin
    answer = \"calm\"
    done = true

  action leave
    exit
";

/// The plan tells the author's mark from the compiler's: `answer`, only
/// `persist`, is (persist, saved); `done`, only read by the task's `when`,
/// is (not persist, saved); `bought`, both, is (persist, saved). Oracle:
/// the source's words, and the build plan's 2.7, a slot with both marks
/// behaves as the author's.
#[test]
fn the_plan_marks_which_saved_slots_the_author_marked_persist() {
    let plan = compiled_main(BOTH_MARKS);
    let t = plan.tables();
    let marks: Vec<_> = t.slots.iter().map(|row| (t.string(row.name).unwrap().to_owned(), row.persist, row.saved)).collect();
    assert_eq!(marks, [("answer".to_owned(), true, true), ("done".to_owned(), false, true), ("bought".to_owned(), true, true)]);
    let persist: Vec<_> = plan.persist_slots().iter().map(|slot| t.string(t.slots[slot.index()].name).unwrap().to_owned()).collect();
    assert_eq!(persist, ["answer", "bought"]);
    assert_eq!(plan.saved_slots().len(), 3);
}
