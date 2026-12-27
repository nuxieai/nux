//! Refusal checks for the `tasks` family.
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
/// A task whose `when` holds only while the person is here runs what
/// shows a component.
#[test]
fn a_task_when_here_shows_a_component() {
    let source = format!("{}  task w  needs ui\n    change(open)\n", BASE.split("\ncomponent Home").next().unwrap());
    clean(&[("main.pr", &format!("{source}\ncomponent Home\n  props\n    close: action\n"))]);
}

/// A timed task whose action needs `ui`/`device` must disambiguate between
/// foreground time (`needs ui` or `and app.open`) and wall-clock owed delivery
/// (`within <dur>`). An immediate `change(...)` task waits implicitly for
/// `ui`/`device` and is refused only when its `when` contradicts `app.open`.
#[test]
fn a_task_that_shows_a_component_needs_here_in_its_when() {
    let timed = |header: &str, schedule: &str| {
        let root = BASE.split("\ncomponent Home").next().unwrap();
        let states = "  state ready = false\n  state a = false\n  state b = false\n  derive present = app.open\n";
        format!("use app from \"nux/app\"\n{root}{states}  task w  {header}\n    {schedule}\n\ncomponent Home\n  props\n    close: action\n")
    };
    for header in [
        "needs ui",
        "when ready  needs ui",
        "when app.open",
        "when app.open and ready",
        "when ready and app.open",
        "when (app.open and a) and b",
        "when a and (b and app.open)",
    ] {
        clean(&[("main.pr", &timed(header, "after(1h, open)"))]);
    }
    clean(&[("main.pr", &timed("when ready", "after(1h, open)  within 6h"))]);
    for when in ["app.open or ready", "ready or app.open", "not app.open", "ready", "not (app.open and ready)", "ready and present"] {
        refused(&timed(&format!("when {when}"), "after(1h, open)"), "task.here", &format!("{when}\n    after(1h, open)"));
    }
    // Immediate `change(open)` works with zero annotation, unless `when` contradicts `app.open`.
    clean(&[("main.pr", &timed("when ready", "change(open)"))]);
    refused(&timed("when not app.open", "change(open)"), "task.here", "not app.open\n    change(open)");
}

/// The live list's two tasks (`BUILD-11-s4-step5-live-list-plan.md`):
/// due at a time of day, flipping state. An action that only writes state
/// needs no one in the app, so the task needs no `here`; the same task
/// whose action presents is refused.
#[test]
fn a_task_whose_action_needs_no_one_needs_no_here() {
    let root = BASE.split("\ncomponent Home").next().unwrap();
    let tasks = |action: &str| {
        format!(
            "{root}  state ahead = true\n  state live = false\n  task starts  when ahead\n    after(next 18:00, {action})\n  action begin\n    ahead = false\n    live = true\n  task ends  when live\n    after(next 20:00, finish)\n  action finish\n    live = false\n\ncomponent Home\n  props\n    close: action\n"
        )
    };
    clean(&[("main.pr", &tasks("begin"))]);
    refused(&tasks("open"), "task.here", &format!("ahead\n    after(next 18:00, open)"));
}

/// An action that makes a `send client` needs the person here as much as
/// one that presents, itself or through an action it runs.
#[test]
fn a_task_whose_action_sends_to_the_client_needs_here() {
    let program = |when: &str| {
        let root = BASE.split("\ncomponent Home").next().unwrap();
        format!(
            "send buzz()  needs client\n{root}  state ready = false\n  task w  when {when}\n    after(1h, nudge)\n  action nudge\n    ping\n  action ping\n    buzz()\n\ncomponent Home\n  props\n    close: action\n"
        )
    };
    clean(&[("main.pr", &program("ready  needs ui"))]);
    refused(&program("ready"), "task.here", "ready\n    after(1h, nudge)");
}

/// A program whose root reads what only the person's device knows:
/// a product read from `nux/store`, two `resource client`s and a
/// derive of the product; `{lines}` are written in the
/// root.
fn reading_the_device(lines: &str) -> String {
    format!(
        "use product from \"nux/store\"\nresource late: boolean  needs client\nresource seen: boolean  needs client\n\ncomponent App\n  resource pro = product(ios=\"app.pro\", android=\"pro\")\n  state ready = false\n  derive pro_owned = pro.owned\n{lines}  action mark\n    ready = true\n  action leave\n    exit\n"
    )
}

/// The message of the one refusal of `source`.
fn message_of(source: &str) -> String {
    let refusals = refusals_of(&[("main.pr", source)]);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    refusals[0].message.clone()
}

/// Immediate `change(...)` tasks whose `when` or key reads what only the
/// person's device knows work cleanly with zero annotation; timed tasks
/// reading device state must explicitly declare `needs device` (or `needs ui`)
/// so on-device timer arming is explicit (`task.device_timer`).
#[test]
fn a_task_that_reads_what_only_the_device_knows_needs_here() {
    let change_task = |when: &str| reading_the_device(&format!("  task w  when {when}\n    change(mark)\n"));
    for when in [
        "pro.owned  needs ui",
        "ready and pro.owned",
        "late",
        "not seen",
        "pro_owned",
    ] {
        clean(&[("main.pr", &change_task(when))]);
    }
    let timed_task = |when: &str| reading_the_device(&format!("  task w  when {when}\n    after(10s, mark)\n"));
    refused(&timed_task("ready and pro.owned"), "task.device_timer", "after(10s, mark)");
    refused(&timed_task("late"), "task.device_timer", "after(10s, mark)");
    refused(&timed_task("not seen"), "task.device_timer", "after(10s, mark)");
    refused(&timed_task("pro_owned"), "task.device_timer", "after(10s, mark)");
    let keyed = reading_the_device("  task w  when ready key=late\n    after(10s, mark)\n");
    refused(&keyed, "task.device_timer", "after(10s, mark)");
    assert!(message_of(&timed_task("pro_owned")).contains("this task's `when` reads `pro`, which only the client knows"));
    assert!(message_of(&timed_task("not seen")).contains("reads `seen`"));
    assert!(message_of(&keyed).contains("this task's key reads `late`"));
}

/// A timed task (`after`, `every`, `after(next ...)`) whose `when` reads what
/// only the person's device knows is refused at the schedule
/// (`task.device_timer`) unless it explicitly marks `needs device` (or
/// `needs ui`), making on-device timer arming explicit.
#[test]
fn a_task_that_reads_what_only_the_device_knows_has_no_timer() {
    let task = |schedule: &str| reading_the_device(&format!("  task w  when pro.owned\n    {schedule}\n"));
    clean(&[("main.pr", &task("change(mark)"))]);
    for schedule in ["after(10s, mark)", "every(1h, mark)", "after(next 18:00, mark)"] {
        refused(&task(schedule), "task.device_timer", schedule);
    }
    assert!(message_of(&task("after(10s, mark)")).contains("add `needs client`"));
    // Fix 1: declare `needs device` on the task.
    let marked = reading_the_device("  task w  when pro.owned  needs client\n    after(10s, leave)\n");
    clean(&[("main.pr", &marked)]);
    // Fix 2: `change` sets state, and a second task is timed from it.
    let fixed = reading_the_device(
        "  state marked = false\n  task seen_it  when pro.owned\n    change(note)\n  task later  when marked\n    after(10s, leave)\n  action note\n    marked = true\n",
    );
    clean(&[("main.pr", &fixed)]);
}

/// The server runs what an `event server` starts, and is never told what
/// only the person's device knows (`event.reads_device`): a read in the
/// action, in an action it runs on a line, and in the `then` of a mutation
/// it sends into is refused at the read. One that shows a screen is
/// refused for that (`event.away`), whatever it reads. Heard as an `event
/// client`, or read in the action a task runs once she is here, it is
/// clean.
#[test]
fn what_a_server_event_runs_reads_nothing_only_the_device_knows() {
    let heard = |side: &str, lines: &str| {
        let source = reading_the_device(&format!(
            "  state asked = false\n  on lapsed\n    begin\n  task check  when asked  needs ui\n    change(open)\n{lines}  action open\n    asked = false\n    nav = push(nav, path(\"home\"))\n"
        ));
        let sends = if lines.contains("save()") { "shape Saved\n  id: string\nsend save(): Saved  needs server\n" } else { "" };
        let source = source.replacen("\ncomponent App\n", &format!("{sends}routes nav\n  home \"/home\"\n\nevent {side} lapsed()\n\ncomponent App\n"), 1);
        format!("{source}  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n")
    };
    let own = "  action begin\n    if not pro.owned\n      asked = true\n";
    let on_a_line = "  action begin\n    note\n  action note\n    asked = late\n";
    let in_then = "  mutation saved: Saved  then landed\n  action begin\n    send saved = save()\n  action landed\n    asked = seen\n";
    let shows = "  action begin\n    if pro_owned\n      nav = push(nav, path(\"home\"))\n";
    refused_nth(&heard("server", own), "event.reads_device", "pro.owned", 1);
    refused(&heard("server", on_a_line), "event.reads_device", "late\n  action open");
    refused(&heard("server", in_then), "event.reads_device", "seen\n  action open");
    refused(&heard("server", shows), "event.away", "begin\n  task");
    assert!(message_of(&heard("server", own)).contains(
        "the server runs this when `lapsed` arrives, and is never told `pro`, which only her device knows: add `needs ui  within 3d` on `on lapsed`, or set state and read `pro` in a `change(...)` task"
    ));
    clean(&[("main.pr", &heard("client", own))]);
    let fixed = "  action begin\n    asked = true\n";
    clean(&[("main.pr", &heard("server", fixed).replace("    asked = false\n    nav = push(nav, path(\"home\"))\n", "    asked = false\n    if not pro.owned\n      nav = push(nav, path(\"home\"))\n"))]);
}

/// The line beneath an `on` line in `once(…)`: a `per=` of no length is
/// refused at the length (`once.per`), and so is a second value that is
/// not `per=` a length of time; `once` with no action, with the action
/// named, or with more than two values is refused as a whole (`on.action`).
#[test]
fn once_beneath_an_on_line_takes_its_action_and_a_length_of_time() {
    let heard = |line: &str| format!("event client opened()\n\ncomponent App\n  state seen = false\n  on opened\n    {line}\n  action begin\n    seen = true\n");
    clean(&[("main.pr", &heard("once(begin, per=7d)"))]);
    refused(&heard("once(begin, per=0d)"), "once.per", "0d");
    assert!(message_of(&heard("once(begin, per=0d)")).contains("`per=` is a length of time more than none"));
    refused(&heard("once(begin, every=7d)"), "once.per", "every=7d");
    refused(&heard("once(begin, per=7)"), "once.per", "per=7");
    for line in ["once()", "once(action=begin)", "once(begin, per=7d, per=1d)"] {
        refused(&heard(line), "on.action", line);
        assert!(message_of(&heard(line)).contains("`once` takes the action it starts, `once(begin)`"), "{line}");
    }
}

/// UNIV-7013, the checker's part: no task form compiles and does
/// nothing. A request where an action is named, a key that never changes
/// or cannot be compared, an action that takes values, and a task outside
/// the root are each refused.
#[test]
fn no_task_form_compiles_and_does_nothing() {
    let root = BASE.split("\ncomponent Home").next().unwrap();
    let home = "\ncomponent Home\n  props\n    close: action\n";
    let task = |lines: &str| format!("{root}  state ready = false\n  state names: string[] = [\"a\"]\n{lines}{home}");
    refused(&task("  task w  when ready\n    after(6h, exit)\n"), "task.action", "exit)");
    refused(&task("  task w  when ready  key=3\n    after(6h, leave)\n"), "task.key_fixed", "3\n");
    refused(&task("  task w  when ready  key=names\n    after(6h, leave)\n"), "task.key_type", "names\n");
    refused(&task("  task w  when ready\n    after(6h, pick)\n  action pick(n: number)\n    ready = false\n"), "call.arguments", "pick)");
    clean(&[("main.pr", &task("  task w  when ready  key=ready\n    every(1h, leave)\n"))]);
    let outside = format!("{BASE}  state ready = false\n  task w  when ready\n    after(6h, close)\n");
    refused(&outside, "root.only", "task w");
}

#[test]
fn app_open_resource_lowers_and_enforces_rules() {
    use primer_compile::{CatalogSpec, CheckOptions, check_with_options, compile_with_tests};
    use primer_plan::{FactRef, Instr};

    let main = "\
use app from \"nux/app\"

routes nav
  home \"/\"

event client started()

component App
  state snap_open = false  persist
  state missed = false  persist

  on started
    note

  derive away_long_enough =
    match since(app.open)
      case some(d) => d >= 1h
      case none => false

  task away_long  when not app.open and away_long_enough
    change(mark_missed)

  action note
    let current = app
    snap_open = current.open
    nav = push(nav, path(\"home\"))

  action mark_missed
    missed = true

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    let header = Header { app: "app", experience: "app_open", version: 1 };
    let checked = check(&[("main.pr", main)], "main").expect("clean");
    let plan = emit(&checked, &header).expect("emit");
    let tables = plan.tables();
    assert!(tables.resources.is_empty(), "nux/app `app` must emit zero host resource rows");
    assert!(
        tables.code.iter().any(|instr| matches!(instr, Instr::AppOpen)),
        "app.open / bare app must lower to Instr::AppOpen"
    );
    assert!(
        tables.code.iter().any(|instr| matches!(instr, Instr::SinceFact(FactRef::AppOpen))),
        "since(app.open) must lower to Instr::SinceFact(FactRef::AppOpen)"
    );

    // `app` is portable in SANDBOXED and STANDALONE catalogs.
    let portable = "\
use app from \"nux/app\"

event client started()

component App
  state open_now = false
  on started
    record
  action record
    open_now = app.open
";
    for catalog in [CatalogSpec::SANDBOXED, CatalogSpec::STANDALONE] {
        check_with_options(
            &[("main.pr", portable)],
            CheckOptions { catalog, ..CheckOptions::default() },
            "main",
        )
        .unwrap_or_else(|e| panic!("app.open must compile in {catalog:?}: {}", e.text(&[("main.pr", portable)])));
    }

    // `given app = ...` and `given app.open = ...` are refused in `.test.pr`.
    let test_bad_field = "test \"cannot stub app.open\"\n  given app.open = false\n  event started\n";
    let err_field = compile_with_tests(&[("main.pr", main), ("main.test.pr", test_bad_field)], "main", &header)
        .expect_err("given app.open must refuse");
    assert!(
        err_field.refusals.iter().any(|r| r.id == "test.not_answered" && r.message.contains("app opens")),
        "expected test.not_answered mentioning `app opens`, got: {err_field:#?}"
    );
    let test_bad_whole = "test \"cannot stub app\"\n  given app = App(open=false)\n  event started\n";
    let err_whole = compile_with_tests(&[("main.pr", main), ("main.test.pr", test_bad_whole)], "main", &header)
        .expect_err("given app must refuse");
    assert!(
        err_whole.refusals.iter().any(|r| r.id == "test.not_answered" && r.message.contains("app opens")),
        "expected test.not_answered mentioning `app opens`, got: {err_whole:#?}"
    );

    // `app` is not readable inside `export operation` or `send server` steps.
    let bad_op = "\
use app from \"nux/app\"

shape Out
  open: boolean

export operation is_open(): Out
  Out(open=app.open)

event client started()

component App
  on started
    done
  action done
    exit
";
    let op_err = check(&[("main.pr", bad_op)], "main").expect_err("app in operation must refuse");
    assert!(
        op_err.refusals.iter().any(|r| r.id == "operation.body"),
        "expected operation.body refusal: {op_err:#?}"
    );

    let bad_steps = "\
use app from \"nux/app\"

send notify(flag: boolean)  needs server

send run()  needs server
  notify(flag=app.open)

event client started()

component App
  on started
    go
  action go
    run()
";
    let steps_err = check(&[("main.pr", bad_steps)], "main").expect_err("app in send server steps must refuse");
    assert!(
        steps_err.refusals.iter().any(|r| r.id == "steps.reach"),
        "expected steps.reach refusal: {steps_err:#?}"
    );
}

#[test]
fn task_needs_ui_within_and_else_rules() {
    let header = Header { app: "app", experience: "task_within", version: 1 };
    let build = |task_block: &str| {
        format!(
            "\
use app from \"nux/app\"

routes nav
  offer \"/\"

event client started()

component App
  state armed = false  persist
  state lapsed = false  persist

  on started
    arm

{task_block}

  action arm
    armed = true

  action show_offer
    nav = push(nav, path(\"offer\"))

  action give_up
    lapsed = true

  view
    for e in stack(nav) key=e.id
      Offer

component Offer
  view
    text \"Offer\"
"
        )
    };

    // 1. Omitted `when` with `needs ui` works cleanly.
    clean(&[("main.pr", &build("  task greet  needs ui\n    change(show_offer)"))]);

    // 2. Foreground timer with `needs ui` compiles cleanly.
    clean(&[("main.pr", &build("  task nudge  when armed  needs ui\n    after(5m, show_offer)"))]);

    // 3. Wall-clock timer + finite `within` + `else` emits TaskRow.{within, else_}.
    let owed_src = build("  task offer  when armed\n    after(next 18:00, show_offer)  within 6h  else give_up");
    let owed_checked = check(&[("main.pr", &owed_src)], "main").expect("clean owed task");
    let owed_plan = emit(&owed_checked, &header).expect("emit owed task");
    let row = &owed_plan.tables().tasks[0];
    assert_eq!(row.within, Some(6 * 3_600_000));
    assert!(row.else_.is_some());

    // 4. Away-only timer with owed delivery (`when not app.open / after(...) within 6h else give_up`) is valid.
    clean(&[(
        "main.pr",
        &build("  task welcome_back  when not app.open\n    after(10m, show_offer)  within 6h  else give_up"),
    )]);

    // 5. Refusals: both `needs ui` and `within`, `within` on `change`, `within > 90d`, `within 0s`,
    //    `else` needing UI, `within` on non-client action, and `not app.open` + `needs ui`.
    refused(
        &build("  task bad  when armed  needs ui\n    after(5m, show_offer)  within 6h"),
        "task.length",
        "6h",
    );
    refused(
        &build("  task bad  when armed\n    change(show_offer)  within 6h"),
        "task.length",
        "6h",
    );
    refused(
        &build("  task bad  when armed\n    after(5m, show_offer)  within 91d"),
        "task.length",
        "91d",
    );
    refused(
        &build("  task bad  when armed\n    after(5m, show_offer)  within 0s"),
        "task.length",
        "0s",
    );
    refused(
        &build("  task bad  when armed\n    after(5m, show_offer)  within 6h  else show_offer"),
        "task.here",
        "6h",
    );
    refused(
        &build("  task bad  when armed\n    after(5m, give_up)  within 6h"),
        "task.length",
        "6h",
    );
    refused(
        &build("  task bad  when not app.open  needs ui\n    after(5m, show_offer)"),
        "task.here",
        "not app.open",
    );
    refused(
        &build("  task bad  when not app.open\n    change(show_offer)"),
        "task.here",
        "not app.open",
    );
}

#[test]
fn server_event_hearing_needs_ui_within_and_else_rules() {
    let header = Header { app: "app", experience: "hearing_within", version: 1 };
    let build = |event_decl: &str, on_header: &str| {
        format!(
            "\
routes nav
  invite \"/\"

{event_decl}

component App
  state lapsed = false  persist

  {on_header}
    show_invite

  action show_invite
    nav = push(nav, path(\"invite\"))

  action give_up
    lapsed = true

  view
    for e in stack(nav) key=e.id
      Invite

component Invite
  view
    text \"Invited\"
"
        )
    };

    // Valid server event with `needs ui  within 3d  else give_up` lowers to EntryRow.{within, else_}.
    let ok = build("event server invited()", "on invited  needs ui  within 3d  else give_up");
    let checked = check(&[("main.pr", &ok)], "main").expect("clean hearing within");
    let plan = emit(&checked, &header).expect("emit hearing within");
    let entry = &plan.tables().entries[0];
    assert_eq!(entry.within, Some(3 * 86_400_000));
    assert!(entry.else_.is_some());

    // Bare `needs ui` without `within` on `event server` is refused.
    refused(
        &build("event server invited()", "on invited  needs ui"),
        "event.away",
        "needs ui",
    );
    // `within > 90d` is refused.
    refused(
        &build("event server invited()", "on invited  needs ui  within 91d"),
        "task.length",
        "91d",
    );
    // `else` action needing UI is refused.
    refused(
        &build("event server invited()", "on invited  needs ui  within 3d  else show_invite"),
        "event.away",
        "3d",
    );
    // `within` on `event client` is refused.
    refused(
        &build("event client opened()", "on opened  within 3d"),
        "event.away",
        "3d",
    );
}

#[test]
fn action_optional_needs_checked_against_inferred() {
    let base = "\
use product, purchase, Purchase from \"nux/store\"

routes nav
  home \"/\"

event client started()

component App
  resource pro = product(ios=\"pro\")
  mutation bought: Purchase

  on started
    open

  {actions}

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    // Inline and indented matching `needs` compile cleanly.
    let ok = base.replace(
        "{actions}",
        "\
action open  needs ui
    nav = push(nav, path(\"home\"))

  action buy
    needs
      ui
      client
    send bought = purchase(pro)",
    );
    clean(&[("main.pr", &ok)]);

    // Missing `ui` on a route-pushing action refuses with `action.needs`.
    let missing_ui = base.replace(
        "{actions}",
        "\
action open  needs server
    nav = push(nav, path(\"home\"))",
    );
    refused_nth(&missing_ui, "action.needs", "open", 1);

    // Missing `client` on an action calling `purchase` (`needs ui, client`) refuses with `action.needs`.
    let missing_device = base.replace(
        "{actions}",
        "\
action open  needs ui
    nav = push(nav, path(\"home\"))
    send bought = purchase(pro)",
    );
    let err = refusals_of(&[("main.pr", &missing_device)]);
    assert_eq!(err.iter().map(|r| r.id).collect::<Vec<_>>(), vec!["action.needs"]);
    assert!(err[0].message.contains("`client`"), "{}", err[0].message);
}

#[test]
fn provide_step_in_tests() {
    use primer_compile::{Act, compile_with_tests};

    let main = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    let test_ok = "\
test \"provide capabilities\"
  provide ui, client, drafts.read
  event started
  expect route home
  provide none
";
    let header = Header { app: "app", experience: "provide", version: 1 };
    let (_, tests) = compile_with_tests(&[("main.pr", main), ("main.test.pr", test_ok)], "main", &header)
        .unwrap_or_else(|e| panic!("provide test must compile: {e:#?}"));
    assert!(matches!(
        &tests[0].steps[0].act,
        Act::Provide(caps) if caps == &vec!["client".to_owned(), "drafts.read".to_owned(), "ui".to_owned()]
    ));
    assert!(matches!(
        &tests[0].steps[3].act,
        Act::Provide(caps) if caps.is_empty()
    ));

    let test_bad = "\
test \"bad provide\"
  provide Bad.Cap
  event started
";
    let err = compile_with_tests(&[("main.pr", main), ("main.test.pr", test_bad)], "main", &header)
        .expect_err("invalid provide capability must refuse");
    assert!(
        err.refusals.iter().any(|r| r.id == "capability.invalid_annotation"),
        "expected capability.invalid_annotation: {err:#?}"
    );
}

#[test]
fn codex_round1_regressions_for_capabilities_hearings_timers_and_standalone() {
    use primer_compile::{CatalogSpec, CheckOptions, check_with_options};

    let header = Header { app: "app", experience: "r1", version: 1 };

    // 1. P1-2: `on invited  needs ui  within 1h  else expired` targeting a state-only action
    //    is refused unless the action itself needs client (`needs ui`).
    let hearing_non_client = "\
event server invited()

component App
  state seen = false  persist
  state lapsed = false  persist

  on invited  needs ui  within 1h  else expired
    note

  action note
    seen = true

  action expired
    lapsed = true
";
    refused(hearing_non_client, "event.away", "1h");
    let hearing_with_action_ui = hearing_non_client.replace("action note", "action note  needs ui");
    let checked_h = check(&[("main.pr", &hearing_with_action_ui)], "main").expect("action with needs ui passes");
    let plan_h = emit(&checked_h, &header).expect("emits cleanly");
    assert!(plan_h.tables().actions[0].needs_client());
    assert_eq!(plan_h.tables().entries[0].within, Some(3_600_000));

    // 2. P1-4: `needs device` timer combined with `within` is refused during checking
    //    (never producing an unloadable plan with both `phone` and `within`).
    let device_within = "\
routes nav
  offer \"/\"

event client started()

component App
  state armed = false  persist
  on started
    arm
  task t  when armed  needs client
    after(1h, show)  within 6h
  action arm
    armed = true
  action show
    nav = push(nav, path(\"offer\"))
  view
    for e in stack(nav) key=e.id
      Offer

component Offer
  view
    text \"Offer\"
";
    refused(device_within, "task.device_timer", "6h");

    // 3. P2-6: `not (app.open and ready)` is NOT away-only (De Morgan), while
    //    `not (app.open or ready)` IS away-only.
    let de_morgan_ok = "\
use app from \"nux/app\"

routes nav
  home \"/\"

event client started()

component App
  state ready = false  persist
  on started
    open
  task w  when not (app.open and ready)  needs ui
    change(open)
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    clean(&[("main.pr", de_morgan_ok)]);
    let de_morgan_away = "\
use app from \"nux/app\"

routes nav
  home \"/\"

event client started()

component App
  state ready = false  persist
  on started
    open
  task bad  when not (app.open or ready)
    change(open)
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
    refused(de_morgan_away, "task.here", "not (app.open or ready)");

    // 4. P2-7: Action inference collects resource & derived resource capabilities
    //    (both domain caps like `flags.read` and core caps like `cloud` on `last_seen`).
    let res_caps_missing = "\
resource enabled: boolean  needs client, flags.read

event client started()

component App
  state flag = false
  derive flag_copy = enabled
  on started
    check_flag
  action check_flag  needs client
    flag = flag_copy
";
    let res_err = refusals_of(&[("main.pr", res_caps_missing)]);
    assert_eq!(res_err.iter().map(|r| r.id).collect::<Vec<_>>(), vec!["action.needs"]);
    assert!(res_err[0].message.contains("`flags.read`"), "{}", res_err[0].message);
    clean(&[(
        "main.pr",
        &res_caps_missing.replace("action check_flag  needs client", "action check_flag  needs client, flags.read"),
    )]);

    let cloud_res_missing = "\
use last_seen from \"nuxie/person\"

event client started()

component App
  state saw_last = false
  on started
    peek
  action peek  needs ui
    saw_last = last_seen != none
";
    let cloud_res_err = refusals_of(&[("main.pr", cloud_res_missing)]);
    assert_eq!(cloud_res_err.iter().map(|r| r.id).collect::<Vec<_>>(), vec!["action.needs"]);
    assert!(cloud_res_err[0].message.contains("`server`"), "{}", cloud_res_err[0].message);
    clean(&[(
        "main.pr",
        &cloud_res_missing.replace("needs ui", "needs ui, server"),
    )]);

    // 5. P2-8: Parameterized send/extern capability patterns resolve concrete string literals
    //    for `action.needs` checking.
    let param_send = "\
shape Ack
  ok: boolean

send log(name: string)  needs audit.<name>
send save(kind: string): Ack  needs store.<kind>

event client started()

component App
  mutation saved: Ack
  on started
    arm
  action arm  needs ui
    log(name=\"foo\")
    send saved = save(kind=\"bar\")
";
    let param_err = refusals_of(&[("main.pr", param_send)]);
    assert_eq!(param_err.iter().map(|r| r.id).collect::<Vec<_>>(), vec!["action.needs"]);
    assert!(param_err[0].message.contains("`audit.foo`"), "{}", param_err[0].message);
    assert!(param_err[0].message.contains("`store.bar`"), "{}", param_err[0].message);
    clean(&[(
        "main.pr",
        &param_send.replace("action arm  needs ui", "action arm  needs ui, audit.foo, store.bar"),
    )]);

    // 6. P2-9: Action declaring `needs cloud` sets `needs_server` and is refused in standalone tasks.
    let standalone_cloud_action = "\
event client started()

component App
  state armed = false  persist
  state done = false  persist
  on started
    arm
  task run_cloud  when armed
    change(go)
  action arm
    armed = true
  action go  needs server
    done = true
";
    let nuxie_checked = check(&[("main.pr", standalone_cloud_action)], "main").expect("valid in Nuxie mode");
    assert!(nuxie_checked.needs_server, "action declaring `needs server` must set needs_server");
    let standalone_err = check_with_options(
        &[("main.pr", standalone_cloud_action)],
        CheckOptions { catalog: CatalogSpec::STANDALONE, ..CheckOptions::default() },
        "main",
    )
    .expect_err("standalone must refuse task running `needs server` action");
    assert_eq!(
        standalone_err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec!["standalone.server_only_task"]
    );
}

#[test]
fn action_needs_tracks_refresh_resource_when_args_and_status_calls() {
    use primer_compile::{CheckOptions, ExternalPackages, check_with_options};

    let lib = "\
resource audit: string  needs audit.read
resource user_id: string  needs profile.read
source flag(id: string): boolean  needs flags.<id>
source lookup(who: string): string  needs lookup.read
";
    let mods = [("acme/flags", lib)];
    let opts = || CheckOptions {
        external: ExternalPackages {
            prefixes: &["acme"],
            modules: &mods,
            ..ExternalPackages::default()
        },
        ..CheckOptions::default()
    };

    // 1. `refresh enabled` requires `flags.beta`
    let refresh_missing = "\
use flag from \"acme/flags\"

event client started()

component App
  resource enabled = flag(id=\"beta\")

  on started
    ping

  action ping  needs client
    refresh enabled
";
    let err = check_with_options(&[("main.pr", refresh_missing)], opts(), "main")
        .expect_err("refresh must infer source's parameterized capability");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), vec!["action.needs"]);
    assert!(err.refusals[0].message.contains("flags.beta"), "{}", err.refusals[0].message);

    let refresh_ok = refresh_missing.replace("action ping  needs client", "action ping  needs flags.beta");
    check_with_options(&[("main.pr", &refresh_ok)], opts(), "main")
        .expect("refresh with matching needs compiles");

    // 2. Reading `beta` or `current(beta)` must also pull in `beta`'s arguments
    //    (`profile.read`) and `when` guard (`audit.read`).
    let status_missing = "\
use audit, user_id, lookup from \"acme/flags\"

event client started()

component App
  state ready = false
  resource beta = lookup(who=user_id) when audit != \"\"

  on started
    inspect

  action inspect  needs lookup.read
    ready = current(beta)
";
    let err = check_with_options(&[("main.pr", status_missing)], opts(), "main")
        .expect_err("current(beta) must infer resource's args and when capabilities");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), vec!["action.needs"]);
    assert!(err.refusals[0].message.contains("audit.read"), "{}", err.refusals[0].message);
    assert!(err.refusals[0].message.contains("profile.read"), "{}", err.refusals[0].message);

    let status_ok = status_missing.replace(
        "action inspect  needs lookup.read",
        "action inspect  needs lookup.read, audit.read, profile.read",
    );
    check_with_options(&[("main.pr", &status_ok)], opts(), "main")
        .expect("current(beta) with full transitive needs compiles");
}
