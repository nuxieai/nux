//! Stillwater, the four fixture files with the libraries the compiler
//! ships, checks clean, and the checked program says what the documents
//! say about it: the redesign's sections 3 and 17 for the types and the
//! calls, and the machine document's section 7 for where each action may
//! run and whether the program needs the server.

mod support;

use primer_compile::checked::{Checked, ComponentDecl, Fill, Frequency, Home, Schedule, Step, Ty};
use primer_compile::syntax::Side;
use support::{show, show_fill, show_steps};

const STILLWATER: &[(&str, &str)] = &[
    ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
    ("main.test.pr", include_str!("../fixtures/stillwater/main.test.pr")),
    ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
    ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
    ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
    ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
];

/// Stillwater, checked: the same each time, and with nothing anywhere that
/// stands for what was refused.
fn stillwater() -> Checked {
    support::clean(STILLWATER, "main")
}

fn root(checked: &Checked) -> &ComponentDecl {
    &checked.components[checked.root.0]
}

/// The enum of these members, in this order.
fn enum_of(checked: &Checked, members: &[&str]) -> Ty {
    Ty::Enum(checked.enum_written(members).unwrap_or_else(|| panic!("no enum {members:?}")))
}

const PLAN: &[&str] = &["annual", "monthly", "annual_offer"];
const HEADLINE: &[&str] = &["calm", "sleep"];

fn shape_named(checked: &Checked, name: &str) -> Ty {
    let index = checked.shapes.iter().position(|s| s.name.text == name).unwrap_or_else(|| panic!("no shape {name}"));
    Ty::Shape(primer_compile::checked::ShapeId(index))
}

fn action<'c>(component: &'c ComponentDecl, name: &str) -> (usize, &'c primer_compile::checked::ActionDecl) {
    component
        .actions
        .iter()
        .enumerate()
        .find(|(_, action)| action.name.text == name)
        .unwrap_or_else(|| panic!("no action {name}"))
}

/// Every step of an action, its `if` branches and `match` cases included.
fn all_steps(steps: &[Step]) -> Vec<&Step> {
    let mut out = Vec::new();
    for step in steps {
        out.push(step);
        match step {
            Step::If { then, otherwise, .. } => {
                out.extend(all_steps(then));
                if let Some(otherwise) = otherwise {
                    out.extend(all_steps(otherwise));
                }
            }
            Step::Match { cases, .. } => {
                for case in cases {
                    out.extend(all_steps(&case.steps));
                }
            }
            _ => {}
        }
    }
    out
}

#[test]
fn stillwater_checks_clean() {
    let checked = stillwater();
    assert_eq!(root(&checked).name.text, "Stillwater");
    assert!(root(&checked).root);
    let shipped: Vec<&str> = checked.files.iter().filter(|file| file.shipped).map(|file| file.path.as_str()).collect();
    assert_eq!(shipped, ["nux/store", "nuxie/person", "nuxie/experiments", "nux/app", "nux/built_in"]);
}

/// Redesign section 17: each product is a read of `product`, a
/// `Product`, and `chosen` the one `plan` picks; `headline` is the enum
/// its read states; `headline_text` is a choice of strings; `plan` starts
/// as a value of its enum.
#[test]
fn the_types_the_documents_give() {
    let checked = stillwater();
    let root = root(&checked);
    let plan = enum_of(&checked, PLAN);
    let product = shape_named(&checked, "Product");
    let derive = |name: &str| root.derives.iter().find(|d| d.name.text == name).unwrap_or_else(|| panic!("no derive {name}"));
    let state = |name: &str| root.states.iter().find(|s| s.name.text == name).unwrap_or_else(|| panic!("no state {name}"));
    for name in ["annual_product", "monthly_product", "offer_product"] {
        assert_eq!(root.reads.iter().find(|read| read.name.text == name).expect(name).ty, product, "{name}");
    }
    assert_eq!(derive("chosen").ty, product);
    assert_eq!(derive("headline_text").ty, Ty::Text);
    assert_eq!(root.reads.iter().find(|read| read.name.text == "headline").expect("headline").ty, enum_of(&checked, HEADLINE));
    assert_eq!(state("plan").ty, plan);
    // The paywall's `selected` is the root's own enum, written again in place.
    let paywall = checked.components.iter().find(|c| c.name.text == "Paywall").expect("Paywall");
    let selected = paywall.props.iter().find(|p| p.name.text == "selected").expect("selected");
    assert_eq!(selected.ty, enum_of(&checked, PLAN));
}

/// `exposed("headline")` is a send of `nuxie/experiments`, written as a
/// plain call.
#[test]
fn exposed_is_a_send() {
    let checked = stillwater();
    let (_, decide) = action(root(&checked), "decide");
    let sends: Vec<&str> = all_steps(&decide.steps)
        .into_iter()
        .filter_map(|step| match step {
            Step::Send { send, .. } => Some(checked.sends[send.0].name.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(sends, ["exposed"]);
}

/// `purchase` runs on the client and answers a `Purchase`; `buy` sends it
/// into the root's mutation `bought`, whose `then` runs `purchased`.
#[test]
fn purchase_is_a_client_send_that_answers_a_purchase() {
    let checked = stillwater();
    let purchase = checked.externs.iter().find(|e| e.name.text == "purchase").expect("purchase");
    assert_eq!(purchase.place, Side::Client);
    assert_eq!(purchase.answer, Some(shape_named(&checked, "Purchase")));
    let root = root(&checked);
    let (_, buy) = action(root, "buy");
    let (purchased, _) = action(root, "purchased");
    let (mutation, ext) = all_steps(&buy.steps)
        .into_iter()
        .find_map(|step| match step {
            Step::SendInto { mutation, ext, .. } => Some((*mutation, *ext)),
            _ => None,
        })
        .expect("a send into a mutation");
    assert_eq!(checked.externs[ext.0].name.text, "purchase");
    let bought = &root.mutations[mutation];
    assert_eq!(bought.name.text, "bought");
    assert_eq!(bought.ty, shape_named(&checked, "Purchase"));
    assert_eq!(bought.then, Some(purchased));
}

/// The machine document, section 7: an action that presents or sends a
/// client send needs a client; the others run anywhere. No task reads a
/// fact only the server works out and no action a task runs sends or
/// calls the server, but `offer_lapses` can run while she is away, so the
/// server judges it with no Experience open: Stillwater needs the server.
#[test]
fn where_each_action_may_run() {
    let checked = stillwater();
    let root = root(&checked);
    for name in ["decide", "show_offer", "buy", "buy_offer", "restore_purchases", "purchased"] {
        assert_eq!(action(root, name).1.home, Home::Client, "{name}");
    }
    for name in ["start", "choose", "close", "skip_offer", "begin_offer", "end_offer", "give_up", "decline", "finish"] {
        assert_eq!(action(root, name).1.home, Home::Either, "{name}");
    }
    assert!(checked.needs_server);
}

/// The checked program says how many bytes the check read: each file's
/// path as handed in and its text, and each library a `use` names, by
/// the path it is named by.
#[test]
fn the_bytes_read() {
    let checked = stillwater();
    let handed: usize = STILLWATER.iter().map(|(path, text)| path.len() + text.len()).sum();
    let libraries: usize = ["nux/store", "nuxie/person", "nuxie/experiments", "nux/app"]
        .iter()
        .map(|path| path.len() + primer_compile::library(path).expect("a library").len())
        .sum();
    assert_eq!(checked.bytes, handed + libraries);
}

/// An answer lands where its send was made: an action that sends into a
/// mutation whose `then` needs a client needs a client too, however it
/// reaches the send. One whose `then` runs anywhere keeps its own home.
#[test]
fn an_answer_that_needs_a_client_makes_its_send_need_one() {
    let source = "\
shape Checked
  valid: boolean
send check(code: string): Checked  needs server
routes nav
  done \"/\"

component App
  mutation shown: Checked  then show
  mutation kept: Checked  then leave
  action ask
    send shown = check(\"x\")
  action ask_then_leave
    send kept = check(\"x\")
  action asks
    ask
  action show
    nav = push(nav, path(\"done\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Done(close=leave)
component Done
  props
    close: action
";
    let checked = support::clean(&[("main.pr", source)], "main");
    let root = root(&checked);
    for name in ["ask", "asks", "show"] {
        assert_eq!(action(root, name).1.home, Home::Client, "{name}");
    }
    assert_eq!(action(root, "ask_then_leave").1.home, Home::Server);
    assert_eq!(action(root, "leave").1.home, Home::Either);
}

/// An action that reads what only the person's device knows runs there,
/// though it only sets state: on a line, in what it sends, or through a
/// derive or an action it runs. An immediate `change(...)` task waits for
/// `device` automatically, while a timed task needs `needs ui` / `and here`
/// or `within <dur>` (`task.here`), and a task is marked her phone's only
/// where its own `when` reads a device fact or declares `needs device`.
#[test]
fn an_action_that_reads_what_only_the_device_knows_runs_there() {
    let program = |when: &str, schedule: &str| {
        format!(
            "use product from \"nux/store\"\nuse track from \"nuxie/person\"\nresource late: boolean  needs client\nshape Late\n  late: boolean\n\
             component App\n  resource pro = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")\n  state ready = false\n  state set = false\n  derive pro_owned = pro.owned\n  \
             task w  when {when}\n    {schedule}\n  task v  when late  needs ui\n    change(sets)\n  \
             action mark\n    if pro.owned\n      ready = true\n  \
             action tell\n    track(\"x\", props=Late(late=late))\n  \
             action through\n    set = pro_owned\n  \
             action runs\n    mark\n  \
             action sets\n    set = true\n"
        )
    };
    let checked = support::clean(&[("main.pr", &program("ready  needs ui", "change(mark)"))], "main");
    let root = root(&checked);
    for name in ["mark", "tell", "through", "runs"] {
        assert_eq!(action(root, name).1.home, Home::Client, "{name}");
    }
    assert_eq!(action(root, "sets").1.home, Home::Either);
    let marks: Vec<(&str, bool)> = root.tasks.iter().map(|task| (task.name.text.as_str(), task.phone)).collect();
    assert_eq!(marks, [("w", false), ("v", true)]);
    // Immediate `change(mark)` waits implicitly without requiring `and here`.
    support::clean(&[("main.pr", &program("ready", "change(mark)"))], "main");
    // Timed `after(5s, mark)` requires explicit disambiguation (`needs ui` or `within`).
    let refusals = support::refused(&[("main.pr", &program("ready", "after(5s, mark)"))], "main");
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["task.here"], "{refusals:#?}");
    support::clean(&[("main.pr", &program("ready  needs ui", "after(5s, mark)"))], "main");
    support::clean(&[("main.pr", &program("ready", "after(5s, mark)  within 1h"))], "main");
}

/// The rows of the stack hand the root's actions to the screens' action props,
/// and the `on` line and the tasks run root actions: the start decided once
/// her answers are in, the offer missed, joining and leaving the plans, the
/// evening offer coming due, shown while she is here and given up while she
/// is away; only the task that decides the start and the one that shows
/// the evening offer hold only while she is here.
#[test]
fn routes_entry_and_tasks() {
    let checked = stillwater();
    let root = root(&checked);
    let paywall = &root.router.as_ref().expect("a router").routes[0];
    assert_eq!(paywall.name.text, "paywall");
    let component = &checked.components[paywall.component.0];
    let select = component.props.iter().position(|p| p.name.text == "select").expect("select");
    let (choose, _) = action(root, "choose");
    assert!(matches!(&paywall.fills[select], Fill::Action { action, leading, .. } if *action == choose && leading.is_empty()));
    let [hearing] = root.hearings.as_slice() else { panic!("one `on` line") };
    let (start, _) = action(root, "start");
    assert_eq!((hearing.event.text.as_str(), hearing.host.as_str(), hearing.side), ("onboarding_completed", "onboarding_completed", Side::Client));
    assert_eq!(hearing.limit, Frequency::Once);
    assert_eq!(hearing.action, start);
    let task = |name: &str| root.tasks.iter().find(|task| task.name.text == name).unwrap_or_else(|| panic!("no task {name}"));
    let names: Vec<&str> = root.tasks.iter().map(|task| task.name.text.as_str()).collect();
    assert_eq!(names, ["begin", "offer_missed", "offer_starts", "offer_ends", "offer_time", "evening_offer", "offer_lapses"]);
    for (name, runs, only_here) in [
        ("begin", "decide", true),
        ("offer_missed", "skip_offer", false),
        ("offer_starts", "begin_offer", false),
        ("offer_ends", "end_offer", false),
        ("offer_time", "offer_ready", false),
        ("evening_offer", "show_offer", true),
        ("offer_lapses", "give_up", false),
    ] {
        let (runs, _) = action(root, runs);
        assert_eq!(task(name).action, runs, "{name}");
        assert_eq!(task(name).only_here, only_here, "{name}");
    }
}

/// One path writes a state once, counting the actions run on a line: the
/// writes the checker lists are each action's own.
#[test]
fn writes() {
    let checked = stillwater();
    let root = root(&checked);
    let state = |name: &str| root.states.iter().position(|s| s.name.text == name).expect(name);
    assert_eq!(action(root, "buy").1.writes, [state("purchase_failed")]);
    assert_eq!(action(root, "close").1.writes, [state("nav"), state("offer_due"), state("offer_ahead"), state("offer_live")]);
    assert_eq!(action(root, "offer_ready").1.writes, [state("offer_due"), state("ready")]);
    assert_eq!(action(root, "show_offer").1.writes, [state("nav"), state("ready")]);
    assert_eq!(action(root, "give_up").1.writes, [state("ready")]);
    assert_eq!(action(root, "start").1.writes, [state("asked")]);
    assert_eq!(action(root, "decide").1.writes, [state("nav"), state("asked"), state("offer_ahead")]);
    assert_eq!(action(root, "purchased").1.writes, [state("nav"), state("offer_ahead"), state("offer_live"), state("purchase_failed")]);
    assert_eq!(action(root, "skip_offer").1.writes, [state("offer_ahead")]);
    assert_eq!(action(root, "begin_offer").1.writes, [state("plan"), state("offer_ahead"), state("offer_live")]);
    assert_eq!(action(root, "end_offer").1.writes, [state("plan"), state("offer_live")]);
}

/// What each value of the root reads, written out with what each name
/// denotes. The expected text is the fixture's own (`main.pr`, which is
/// the redesign's section 17), not what the checker gave.
#[test]
fn what_each_value_of_the_root_reads() {
    let checked = stillwater();
    let root = root(&checked);
    // Whether to show anything, and the goal, are lines of `decide`
    // (`what_each_action_runs`).

    let state = |name: &str| show(&checked, root, &root.states.iter().find(|s| s.name.text == name).expect(name).value);
    assert_eq!(state("plan"), "\"annual\"");
    assert_eq!(state("asked"), "false");
    assert_eq!(state("offer_due"), "false");
    assert_eq!(state("ready"), "false");
    assert_eq!(state("offer_ahead"), "false");
    assert_eq!(state("offer_live"), "false");
    assert_eq!(state("purchase_failed"), "false");

    let derive = |name: &str| root.derives.iter().find(|d| d.name.text == name).expect(name);
    assert_eq!(
        show(&checked, root, &derive("chosen").value),
        r#"((state:plan == "annual") ? read:annual_product : ((state:plan == "monthly") ? read:monthly_product : read:offer_product))"#
    );
    // Each product is a read of `product`, which her device asks the
    // store when the Experience starts: never one the server prepares.
    let names: Vec<&str> = root.reads.iter().map(|read| read.name.text.as_str()).collect();
    assert_eq!(names, ["who", "pro", "annual_product", "monthly_product", "offer_product", "headline"]);
    for read in &root.reads[2..5] {
        assert_eq!(checked.externs[read.source.0].name.text, "product", "{}", read.name.text);
        assert!(!read.prepared && read.when.is_none(), "{}", read.name.text);
    }
    // `headline` is a read of `assigned` that states its answer: one of
    // its enum's values, asked ahead of time by the server.
    let headline = &root.reads[5];
    assert_eq!(checked.externs[headline.source.0].name.text, "assigned");
    assert_eq!(headline.ty, enum_of(&checked, HEADLINE));
    assert!(headline.prepared && headline.when.is_none());
    assert_eq!(
        show(&checked, root, &derive("headline_text").value),
        r#"((read:headline == "calm") ? "Ten quiet minutes,\nevery day." : "Fall asleep\nin ten minutes.")"#
    );
    assert_eq!(show(&checked, root, &derive("yearly").value), r#"Choice(plan="annual", name="Yearly", product=read:annual_product)"#);
    assert_eq!(
        show(&checked, root, &derive("offer_choice").value),
        r#"Choice(plan="annual_offer", name="Tonight only", product=read:offer_product)"#
    );
    assert_eq!(
        show(&checked, root, &derive("offered").value),
        "(state:offer_live ? [derive:offer_choice, derive:yearly, derive:monthly_choice] : [derive:yearly, derive:monthly_choice])"
    );
    // `chosen` reads the store, which a client knows; `headline_text`
    // reads the read `headline`, whose answer the Experience holds as it
    // holds any read's, and whose arguments read nothing the server works
    // out.
    assert!(!derive("chosen").server);
    assert!(!headline.server);
    assert!(!derive("headline_text").server);

    let task = |name: &str| root.tasks.iter().find(|task| task.name.text == name).unwrap_or_else(|| panic!("no task {name}"));
    for (name, armed, hour, runs) in [
        ("offer_missed", "state:offer_ahead", 20, "skip_offer"),
        ("offer_starts", "state:offer_ahead", 18, "begin_offer"),
        ("offer_ends", "state:offer_live", 20, "end_offer"),
        ("offer_time", "state:offer_due", 18, "offer_ready"),
    ] {
        let task = task(name);
        assert_eq!(show(&checked, root, &task.when), armed, "{name}");
        assert!(matches!(task.schedule, Schedule::AfterNext(time) if time.hour == hour && time.minute == 0), "{name}");
        assert_eq!(root.actions[task.action].name.text, runs, "{name}");
        assert!(task.key.is_none(), "{name}");
    }
    let begin = task("begin");
    assert_eq!(
        show(&checked, root, &begin.when),
        "(((((state:asked and not pending(read:who)) and not pending(read:pro)) and not pending(read:annual_product)) and not pending(read:monthly_product)) and app.open)"
    );
    assert!(matches!(begin.schedule, Schedule::Change));
    assert_eq!(root.actions[begin.action].name.text, "decide");
    let evening = task("evening_offer");
    assert_eq!(show(&checked, root, &evening.when), "(state:ready and app.open)");
    assert!(matches!(evening.schedule, Schedule::Change));
    let lapses = task("offer_lapses");
    assert_eq!(show(&checked, root, &lapses.when), "(state:ready and not app.open)");
    assert!(matches!(lapses.schedule, Schedule::After(length) if length.count == 6));
}

/// Each row of the stack gives every prop of its component, in the props' order.
#[test]
fn what_each_route_row_gives() {
    let checked = stillwater();
    let root = root(&checked);
    let fills = |name: &str| -> Vec<String> {
        let route = root.router.as_ref().expect("a router").routes.iter().find(|r| r.name.text == name).expect(name);
        route.fills.iter().map(|fill| show_fill(&checked, root, fill)).collect()
    };
    assert_eq!(
        fills("paywall"),
        [
            "derive:headline_text",
            "derive:offered",
            "state:plan",
            "pending(bought)",
            "state:purchase_failed",
            "action:choose",
            "action:buy",
            "action:restore_purchases",
            "action:close",
        ]
    );
    assert_eq!(fills("offer"), ["read:offer_product", "pending(bought)", "action:buy_offer", "action:decline"]);
    assert_eq!(fills("thanks"), ["action:finish"]);
    assert_eq!(fills("done"), ["action:finish"]);
}

/// The lines of the root's actions, and of the paywall's own.
#[test]
fn what_each_action_runs() {
    let checked = stillwater();
    let root = root(&checked);
    let steps = |name: &str| show_steps(&checked, root, &action(root, name).1.steps);
    assert_eq!(steps("start"), ["state:asked = true"]);
    assert_eq!(
        steps("decide"),
        [
            "state:asked = false",
            r#"if (((read:who.plan == none) or (read:who.plan == "free")) and not read:pro)"#,
            "  if (read:annual_product.owned or read:monthly_product.owned)",
            "    state:nav = Push(state:nav, path:2())",
            "  else",
            r#"    send:exposed(name="headline")"#,
            "    state:offer_ahead = true",
            "    state:nav = Push(state:nav, path:0())",
            "else",
            "  exit",
        ]
    );
    assert_eq!(steps("choose"), ["state:plan = parameter:0"]);
    assert_eq!(
        steps("buy"),
        [
            "state:purchase_failed = false",
            "send mutation:bought = purchase(product=derive:chosen)",
        ]
    );
    assert_eq!(steps("restore_purchases"), ["send mutation:bought = restore()"]);
    assert_eq!(
        steps("close"),
        [
            "state:offer_ahead = false",
            "state:offer_live = false",
            "state:offer_due = true",
            r#"send:track(name="paywall_closed")"#,
            "state:nav = Empty(state:nav)",
        ]
    );
    assert_eq!(steps("skip_offer"), ["state:offer_ahead = false"]);
    assert_eq!(
        steps("begin_offer"),
        ["state:offer_ahead = false", "state:offer_live = true", r#"if (state:plan == "annual")"#, r#"  state:plan = "annual_offer""#]
    );
    assert_eq!(steps("end_offer"), ["state:offer_live = false", r#"if (state:plan == "annual_offer")"#, r#"  state:plan = "annual""#]);
    let paywall = checked.components.iter().find(|c| c.name.text == "Paywall").expect("Paywall");
    assert_eq!(show(&checked, paywall, &paywall.states[0].value), "false");
    assert_eq!(show_steps(&checked, paywall, &paywall.actions[0].steps), ["state:details_open = not state:details_open"]);
}

/// A function's body reads only what it is handed, so a call reads what
/// its arguments read: a task that reads `purchases(tally)` reads
/// `tally`, which only the server works out, as surely as one that reads
/// `tally` itself (the redesign, section 3, and the machine document,
/// section 7).
#[test]
fn a_function_call_needs_what_its_arguments_read() {
    let program = |condition: &str| {
        format!(
            "resource tally: number  needs server\n\
             fn purchases(n: number): number = through(n)\n\
             fn through(n: number): number = n\n\
             fn plain(n: number): number = n + 1\n\
             component App\n  derive bought = purchases(tally) >= 1\n  task w  when {condition}\n    after(3d, leave)\n  action leave\n    exit\n"
        )
    };
    for condition in ["tally >= 1", "purchases(tally) >= 1", "through(tally) >= 1", "bought"] {
        let source = program(condition);
        let checked = support::clean(&[("main.pr", &source)], "main");
        assert!(checked.needs_server, "{condition}");
        assert!(root(&checked).derives[0].server, "{condition}");
    }
    // A task that reads only what the client knows needs no server.
    let checked = support::clean(&[("main.pr", &program("plain(1) >= 1"))], "main");
    assert!(!checked.needs_server);
}

/// A resource's `when` and arguments are worked out again as the root's
/// values change, as a derive's body is, so whatever reads the resource
/// reads what they read, in each of the five ways of reading it: a task,
/// a task that ends the Experience (`change(leave)`, which exits) or a
/// derive over a resource whose `when` or arguments read
/// what only the server works out needs the server, as one over a derive
/// with that body does.
#[test]
fn a_resource_needs_what_its_when_and_arguments_read() {
    let program = |bodies: (&str, &str), over: &str, until: &str, exit: &str| {
        let (argument, when) = bodies;
        let stop = if exit == "false" { String::new() } else { format!("task stop  when {exit}\n    change(leave)\n  ") };
        format!(
            "use count from \"nuxie/person\"\n\
             event client started()\n\
             resource label: string  needs server\n\
             shape Availability\n  taken: boolean\n\
             source check_username(name: string): Availability  needs server\n\
             component App\n  state name = \"ada\"\n  derive bought = purchases >= 1\n  \
             resource check = check_username(name={argument})  when {when}\n  derive over = {over}\n  \
             resource purchases = count(\"purchase\")\n  \
             derive later = purchases >= 2\n  \
             task w  when {until}\n    after(3d, leave)\n  \
             {stop}\
             on started\n    leave\n  \
             action leave\n    exit\n"
        )
    };
    // Through a derive written before the resource, and one written after
    // it: the resource's bodies are checked once what they read is.
    let server = [("name", "purchases >= 1"), ("label", "name != \"\""), ("name", "bought"), ("name", "later")];
    let client = ("name", "name != \"\"");
    let ways = ["check.taken", "pending(check)", "current(check)", "failed(check)", "failure(check) != none"];
    let plain = "name == \"x\"";
    for way in ways {
        for bodies in server.into_iter().chain([client]) {
            let needs = bodies != client;
            // Read by a task, by a task that ends the Experience, and by a
            // derive a task reads.
            for (over, until, exit, site) in [(plain, way, "false", "task"), (plain, plain, way, "exit"), (way, "over", "false", "derive")] {
                let source = program(bodies, over, until, exit);
                let checked = support::clean(&[("main.pr", &source)], "main");
                let root = root(&checked);
                assert_eq!(root.reads[0].server, needs, "{way} {bodies:?} {site}");
                assert_eq!(checked.needs_server, needs, "{way} {bodies:?} {site}");
                assert_eq!(root.derives[1].server, needs && site == "derive", "{way} {bodies:?} {site}");
            }
        }
    }
}

/// The read table (`Checker::read_type`): a read's type is its source's
/// when the source says what it answers, and the one written after the
/// read's name when it does not; the same type written on both is
/// accepted. The refused rows are earned in `check_refusals.rs`.
#[test]
fn a_reads_type_is_its_sources_or_the_one_it_writes() {
    let program = |source: &str, read: &str| {
        format!("shape Customer\n  name: string\n\n{source}\n\ncomponent App\n  {read}\n  derive who_name = who.name\n")
    };
    let typed = "source customer_record(): Customer  needs server";
    let untyped = "source customer_record()  needs server";
    for (source, read) in [
        (typed, "resource who = customer_record()"),
        (untyped, "resource who: Customer = customer_record()"),
        (typed, "resource who: Customer = customer_record()"),
    ] {
        let checked = support::clean(&[("main.pr", &program(source, read))], "main");
        let root = root(&checked);
        assert_eq!(root.reads[0].ty, shape_named(&checked, "Customer"), "{source} / {read}");
        assert_eq!(root.derives[0].ty, Ty::Text, "{source} / {read}");
    }
}

/// A source may answer any type a state may hold, declared on it or
/// written at the read, and a read of it reads as that value, in a
/// condition and with `pending`, `failed`, `failure` and `current`.
#[test]
fn a_read_answers_a_boolean_a_number_an_enum_a_list_or_an_optional_shape() {
    let program = |answer: &str, use_it: &str, declared: bool| {
        let (source, read) = if declared {
            (format!("source ask_it(): {answer}  needs server"), "resource it = ask_it()".to_owned())
        } else {
            ("source ask_it()  needs server".to_owned(), format!("resource it: {answer} = ask_it()"))
        };
        format!(
            "shape Customer\n  name: string\n\n{source}\n\ncomponent App\n  {read}\n  \
             derive used = {use_it}\n  derive waiting = pending(it)\n  derive broke = failed(it)\n  \
             derive why = failure(it) != none\n  derive fresh = current(it)\n"
        )
    };
    // Each read in a condition, but the list, which a derive holds whole.
    let cases: [(&str, &str, fn(&Checked) -> Ty, fn(&Checked) -> Ty); 5] = [
        ("boolean", "not it", |_| Ty::Boolean, |_| Ty::Boolean),
        ("number", "it < 3", |_| Ty::Number, |_| Ty::Boolean),
        ("enum<\"calm\", \"sleep\">", "it == \"calm\"", |checked| enum_of(checked, HEADLINE), |_| Ty::Boolean),
        ("number[]", "it", |_| Ty::List(Box::new(Ty::Number)), |_| Ty::List(Box::new(Ty::Number))),
        ("option<Customer>", "it == none", |checked| Ty::Optional(Box::new(shape_named(checked, "Customer"))), |_| Ty::Boolean),
    ];
    for (answer, use_it, ty, used) in cases {
        for declared in [true, false] {
            let checked = support::clean(&[("main.pr", &program(answer, use_it, declared))], "main");
            let root = root(&checked);
            assert_eq!(root.reads[0].ty, ty(&checked), "{answer}, declared on the source: {declared}");
            for (at, derive) in root.derives.iter().enumerate() {
                let expected = if at == 0 { used(&checked) } else { Ty::Boolean };
                assert_eq!(derive.ty, expected, "{answer}, declared on the source: {declared}, derive {at}");
            }
        }
    }
}

/// Two reads of one source that declares no answer type, each stating
/// its own: two reads, of two types.
#[test]
fn two_reads_of_one_source_may_state_two_types() {
    let source = "source assigned(name: string)  needs server\n\ncomponent App\n  \
                  resource headline: enum<\"calm\", \"sleep\"> = assigned(name=\"headline\")\n  \
                  resource seats: number = assigned(name=\"seats\")\n  \
                  derive calm_now = headline == \"calm\"\n  derive few = seats < 3\n";
    let checked = support::clean(&[("main.pr", source)], "main");
    let root = root(&checked);
    assert_eq!(root.reads[0].source, root.reads[1].source);
    assert_eq!(root.reads[0].ty, enum_of(&checked, HEADLINE));
    assert_eq!(root.reads[1].ty, Ty::Number);
}

/// `nux/app`'s four permission calls check cleanly: the two status reads
/// are client sources answering `PermissionStatus`, the two asks are client
/// sends answering `PermissionStatus`, and an ask may run directly from an
/// event's action with no press (2026-12-05 rulings).
#[test]
fn permission_calls_in_nuxie_app_check_and_may_run_from_any_action() {
    let shape = primer_compile::library::PERMISSION_STATUS_SHAPE;
    let field = primer_compile::library::PERMISSION_STATUS_FIELD;
    let source = format!(
        r#"use {shape}, notificationStatus, requestNotificationPermission, trackingStatus, requestTrackingPermission from "nux/app"

event client session_finished()

component App
  resource notifications = notificationStatus()
  resource tracking = trackingStatus()
  mutation asked_notifications: {shape}
  mutation asked_tracking: {shape}
  derive can_ask_notifications = notifications.{field} == "prompt"
  derive can_ask_tracking = tracking.{field} == "prompt"
  on session_finished
    ask_now
  action ask_now
    send asked_notifications = requestNotificationPermission()
    send asked_tracking = requestTrackingPermission()
"#
    );
    let checked = support::clean(&[("main.pr", &source)], "main");
    let status = shape_named(&checked, shape);
    let root = root(&checked);
    assert_eq!(root.reads.len(), 2);
    assert_eq!(root.reads[0].ty, status);
    assert_eq!(root.reads[1].ty, status);
    for (name, is_source) in [
        ("notificationStatus", true),
        ("trackingStatus", true),
        ("requestNotificationPermission", false),
        ("requestTrackingPermission", false),
    ] {
        let ext = checked.externs.iter().find(|one| one.name.text == name).unwrap_or_else(|| panic!("no extern {name}"));
        assert_eq!(ext.place, Side::Client, "{name}");
        assert_eq!(ext.source, is_source, "{name}");
        assert_eq!(ext.answer, Some(status.clone()), "{name}");
    }
    assert_eq!(action(root, "ask_now").1.home, Home::Client);
}

#[test]
fn exhaustive_permissions_settings_and_store_review_check_and_emit_required_capabilities() {
    use primer_compile::Header;
    use primer_plan::RequiredCapability;

    let source = r#"use PermissionStatus, LimitedPermissionStatus, LocationPermissionStatus, AppSettingsOutcome from "nux/app"
use notificationStatus, requestNotificationPermission, cameraStatus, requestCameraPermission from "nux/app"
use photosStatus, requestPhotosPermission, locationStatus, requestLocationPermission, requestBackgroundLocationPermission from "nux/app"
use contactsStatus, requestContactsPermission, calendarStatus, requestCalendarPermission from "nux/app"
use screenTimeStatus, requestScreenTimePermission, exactAlarmStatus, requestExactAlarmPermission, openAppSettings from "nux/app"
use ReviewOutcome, StoreSheetOutcome, requestReview, manageSubscriptions, redeemOfferCode from "nux/store"

event client opened()

component App
  resource notif = notificationStatus()
  resource cam = cameraStatus()
  resource photos = photosStatus()
  resource loc = locationStatus()
  resource contacts = contactsStatus()
  resource cal = calendarStatus(access="full")
  resource screen_time = screenTimeStatus()
  resource alarms = exactAlarmStatus()
  mutation m_notif: PermissionStatus
  mutation m_cam: PermissionStatus
  mutation m_photos: LimitedPermissionStatus
  mutation m_loc: LocationPermissionStatus
  mutation m_bg_loc: LocationPermissionStatus
  mutation m_contacts: LimitedPermissionStatus
  mutation m_cal: PermissionStatus
  mutation m_screen_time: PermissionStatus
  mutation m_alarms: PermissionStatus
  mutation m_settings: AppSettingsOutcome
  mutation m_review: ReviewOutcome
  mutation m_manage: StoreSheetOutcome
  mutation m_redeem: StoreSheetOutcome

  derive needs_settings = notif.state == "denied" and (not notif.can_prompt)
  derive has_precise_location = loc.state == "when_in_use" and loc.accuracy == "precise"
  derive has_limited_photos = photos.state == "limited"

  on opened
    run_all

  action run_all
    send m_notif = requestNotificationPermission(provisional=true)
    send m_cam = requestCameraPermission()
    send m_photos = requestPhotosPermission()
    send m_loc = requestLocationPermission(accuracy="precise")
    send m_bg_loc = requestBackgroundLocationPermission()
    send m_contacts = requestContactsPermission()
    send m_cal = requestCalendarPermission(access="write_only")
    send m_screen_time = requestScreenTimePermission()
    send m_alarms = requestExactAlarmPermission()
    send m_settings = openAppSettings(section="notifications")
    send m_review = requestReview()
    send m_manage = manageSubscriptions()
    send m_redeem = redeemOfferCode()
"#;
    let checked = support::clean(&[("main.pr", source)], "main");
    let plan = primer_compile::emit(
        &checked,
        &Header { app: "test.app", experience: "perms", version: 1 },
    )
    .expect("emits plan");
    let caps = plan.required_capabilities();
    assert_eq!(
        caps,
        vec![
            RequiredCapability::Notifications,
            RequiredCapability::Camera,
            RequiredCapability::Photos,
            RequiredCapability::Location,
            RequiredCapability::BackgroundLocation,
            RequiredCapability::Contacts,
            RequiredCapability::Calendar,
            RequiredCapability::ScreenTime,
            RequiredCapability::ExactAlarm,
            RequiredCapability::AppSettings,
            RequiredCapability::StoreReview,
            RequiredCapability::StoreManageSubscriptions,
            RequiredCapability::StoreRedeemOfferCode,
        ]
    );
    // Capabilities NOT referenced by the Experience must never be included.
    assert!(!caps.contains(&RequiredCapability::Bluetooth));
    assert!(!caps.contains(&RequiredCapability::Microphone));
    assert!(!caps.contains(&RequiredCapability::StorePurchase));
}

#[test]
fn health_auth_and_system_libraries_check_and_emit_required_capabilities() {
    use primer_compile::Header;
    use primer_plan::RequiredCapability;

    let source = r#"use HealthAvailability, HealthAccessResult, healthAvailability, requestHealthAccess from "nux/health"
use AuthCredential, WebAuthResult, BiometricCapability, BiometricResult from "nux/auth"
use biometricCapability, signInWithApple, signInWithGoogle, authenticatePasskey, authenticateWeb, authenticateBiometric from "nux/auth"
use ShareResult, PickedMediaItem, MediaPickResult, ContactPickResult, share, pickMedia, pickContact from "nux/system"

event client opened()

component App
  resource health_avail = healthAvailability()
  resource bio = biometricCapability()
  mutation m_health: HealthAccessResult
  mutation m_apple: AuthCredential
  mutation m_google: AuthCredential
  mutation m_passkey: AuthCredential
  mutation m_web: WebAuthResult
  mutation m_bio: BiometricResult
  mutation m_share: ShareResult
  mutation m_media: MediaPickResult
  mutation m_contact: ContactPickResult

  derive health_ready = health_avail.state == "available" and health_avail.platform_provider == "healthkit"
  derive has_face_id = bio.available and bio.kind == "face_id"

  on opened
    run_all

  action run_all
    send m_health = requestHealthAccess(read=["steps", "sleep", "heart_rate", "menstrual_flow"], write=["workouts", "water"])
    send m_apple = signInWithApple(scopes=["email", "full_name"])
    send m_google = signInWithGoogle(auto_select=true)
    send m_passkey = authenticatePasskey(challenge="nonce-123")
    send m_web = authenticateWeb(url="https://auth.example.com/oauth", callback_scheme="myapp", ephemeral=true)
    send m_bio = authenticateBiometric(reason="Unlock your vault", allow_passcode=true)
    send m_share = share(text="Check this out", url="https://example.com", title="Share")
    send m_media = pickMedia(kind="images", limit=3)
    send m_contact = pickContact()
"#;
    let checked = support::clean(&[("main.pr", source)], "main");
    let plan = primer_compile::emit(
        &checked,
        &Header { app: "test.app", experience: "phase3", version: 1 },
    )
    .expect("emits plan");
    let caps = plan.required_capabilities();
    assert_eq!(
        caps,
        vec![
            RequiredCapability::Health,
            RequiredCapability::AuthApple,
            RequiredCapability::AuthGoogle,
            RequiredCapability::AuthPasskey,
            RequiredCapability::AuthWeb,
            RequiredCapability::AuthBiometric,
            RequiredCapability::SystemShare,
            RequiredCapability::SystemPickMedia,
            RequiredCapability::SystemPickContact,
        ]
    );
    assert!(!caps.contains(&RequiredCapability::Camera));
    assert!(!caps.contains(&RequiredCapability::StorePurchase));
}
