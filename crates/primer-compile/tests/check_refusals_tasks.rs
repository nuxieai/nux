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
    let source = format!("{}  task w  when here\n    change(open)\n", BASE.split("\ncomponent Home").next().unwrap());
    clean(&[("main.pr", &format!("{source}\ncomponent Home\n  props\n    close: action\n"))]);
}

/// A task runs what needs the person here only when its `when` can be
/// true only while they are: `here`, or an `and` with such a side,
/// through brackets. Anything else can hold while they are away, and a
/// `derive` is not looked into (`task.here`).
#[test]
fn a_task_that_shows_a_component_needs_here_in_its_when() {
    let program = |when: &str| {
        let root = BASE.split("\ncomponent Home").next().unwrap();
        let states = "  state ready = false\n  state a = false\n  state b = false\n  derive present = here\n";
        format!("{root}{states}  task w  when {when}\n    change(open)\n\ncomponent Home\n  props\n    close: action\n")
    };
    for when in ["here", "here and ready", "ready and here", "(here and a) and b", "a and (b and here)"] {
        clean(&[("main.pr", &program(when))]);
    }
    for when in ["here or ready", "ready or here", "not here", "ready", "not (here and ready)", "ready and present"] {
        refused(&program(when), "task.here", &format!("{when}\n    change(open)"));
    }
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
            "send client buzz()\n{root}  state ready = false\n  task w  when {when}\n    after(1h, nudge)\n  action nudge\n    ping\n  action ping\n    buzz()\n\ncomponent Home\n  props\n    close: action\n"
        )
    };
    clean(&[("main.pr", &program("ready and here"))]);
    refused(&program("ready"), "task.here", "ready\n    after(1h, nudge)");
}

/// A program whose root reads what only the person's device knows:
/// a product read from `nux/store`, two `resource client`s and a
/// derive of the product; `{lines}` are written in the
/// root.
fn reading_the_device(lines: &str) -> String {
    format!(
        "use product from \"nux/store\"\nresource client late: boolean\nresource client seen: boolean\n\ncomponent App\n  resource pro = product(ios=\"app.pro\", android=\"pro\")\n  state ready = false\n  derive pro_owned = pro.owned\n{lines}  action mark\n    ready = true\n  action leave\n    exit\n"
    )
}

/// The message of the one refusal of `source`.
fn message_of(source: &str) -> String {
    let refusals = refusals_of(&[("main.pr", source)]);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    refusals[0].message.clone()
}

/// A task whose `when` or key reads what only the person's device knows
/// needs them here, whatever its action does: the server is never told
/// it (`task.here`). The refusal is at the read and names what was read,
/// through a derive too. An `and here` makes it clean.
#[test]
fn a_task_that_reads_what_only_the_device_knows_needs_here() {
    let task = |when: &str| reading_the_device(&format!("  task w  when {when}\n    change(mark)\n"));
    for when in ["here and pro.owned", "pro.owned and here", "here and late", "here and seen", "here and pro_owned"] {
        clean(&[("main.pr", &task(when))]);
    }
    refused_nth(&task("ready and pro.owned"), "task.here", "pro.owned", 1);
    refused(&task("pro.owned or here"), "task.here", "pro.owned or");
    refused(&task("late"), "task.here", "late\n    change");
    refused(&task("not seen"), "task.here", "seen\n    change");
    refused(&task("pro_owned"), "task.here", "pro_owned\n    change");
    let keyed = reading_the_device("  task w  when ready key=late\n    change(mark)\n");
    refused(&keyed, "task.here", "late\n    change");
    assert!(message_of(&task("pro_owned")).contains("this task's `when` reads `pro`, which only the person's device knows"));
    assert!(message_of(&task("not seen")).contains("reads `seen`"));
    assert!(message_of(&keyed).contains("this task's key reads `late`"));
}

/// A task whose `when` reads what only the person's device knows runs
/// with `change`: `after` and `every`, of a length or of a time of day,
/// are refused at the schedule (`task.device_timer`), standing or not.
#[test]
fn a_task_that_reads_what_only_the_device_knows_has_no_timer() {
    let task = |schedule: &str| reading_the_device(&format!("  task w  when here and pro.owned\n    {schedule}\n"));
    clean(&[("main.pr", &task("change(mark)"))]);
    for schedule in ["after(10s, mark)", "every(1h, mark)", "after(next 18:00, mark)"] {
        refused(&task(schedule), "task.device_timer", schedule);
    }
    assert!(message_of(&task("after(10s, mark)")).contains("so nobody can run its timer while the server holds the Experience"));
    // The fix: `change` sets state, and a second task is timed from it.
    let fixed = reading_the_device(
        "  state marked = false\n  task seen_it  when here and pro.owned\n    change(note)\n  task later  when marked\n    after(10s, leave)\n  action note\n    marked = true\n",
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
            "  state asked = false\n  on lapsed\n    begin\n  task check  when asked and here\n    change(open)\n{lines}  action open\n    asked = false\n    nav = push(nav, path(\"home\"))\n"
        ));
        let sends = if lines.contains("save()") { "shape Saved\n  id: string\nsend server save(): Saved\n" } else { "" };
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
        "the server runs this when `lapsed` arrives, and is never told `pro`, which only her device knows: set a state here, and read `pro` in the action a task runs `when` that state `and here`, or in an action an `event client` starts"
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
