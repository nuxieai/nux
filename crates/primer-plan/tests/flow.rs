//! The flow's tables: components, routes, handlers and their arguments,
//! entries with their exits, side, `on`, `if`, frequency and goals, the
//! goals, and the request instructions.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_plan::limits::{MAX_GOAL_WITHIN_MS, MAX_PLAN_SIZE};
use primer_plan::{
    ActionId, ArgumentRow, Builder, ComponentId, EntryId, ExitRow, FactId, Frequency, Goal, HandlerId,
    Does, Instr, LoadError, Malformed, ObjectId, On, Place, Plan, PlanGoal, Presentation, Problem, Provides, RouteId, Rows,
    StrId, Table, Tables, TaskId, TaskSchedule, Value,
};

/// A component with two routes, a handler with one argument, and an entry
/// with one exit.
fn flow() -> Builder {
    let mut b = Builder::new("app", "flow", 1);
    let num = b.number();
    let n = b.slot("n", num, |e| {
        e.number(0.0);
    });
    let main = b.component("Main");
    let first = b.route("first", main, Presentation::Push);
    b.route("second", main, Presentation::Sheet);
    let open = b.action("open", &[], &[], |e| {
        e.go(first, false);
    });
    let set = b.action("set", &[("to", num)], &[n], |e| {
        e.param(0).store(n);
        e.back().dismiss_with(Some("done")).exit();
    });
    b.handler(main, "press", &[("value", num)], set, &[&|e| {
        e.param(0);
    }]);
    b.entry(open, &[&|e| {
        e.slot(n).number(3.0).greater_or_equal();
    }]);
    b
}

fn malformed(tables: Tables) -> Malformed {
    match Plan::load(tables, &Provides::nothing()) {
        Err(LoadError::Malformed(m)) => m,
        other => panic!("expected a malformed plan, got {other:?}"),
    }
}

fn expect(m: &Malformed, table: Table, row: u32, field: &str, at: Option<u32>, problem: Problem) {
    assert_eq!((m.table, m.row, m.field, m.at, m.problem), (table, row, field, at, problem), "{m}");
}

#[test]
fn a_well_formed_flow_loads_and_dumps_a_line_per_row() {
    let plan = Plan::load(flow().finish(), &Provides::nothing()).unwrap();
    let dump = plan.dump();
    for line in [
        "component 0 name=s",
        "route 0 name=s",
        "route 1 name=s",
        "handler 0 component=c0 object=o1 event=s",
        "prop 0 component=c0 name=s",
        "route_prop 0 route=p0 fill=action a1 leading=0+0",
        "argument 0 handler=h0 body=",
        "entry 0 starts=client on=api if=none frequency=always action=a0 exits=0+1",
        "exit 0 entry=e0 condition=",
    ] {
        assert!(dump.lines().any(|l| l.starts_with(line)), "no {line:?} in\n{dump}");
    }
    assert!(dump.contains("presentation=sheet"));
    for instr in ["go p0 replace=false", "back", "dismiss", "exit"] {
        assert!(dump.lines().any(|l| l.ends_with(instr)), "no {instr:?} in\n{dump}");
    }
}

#[test]
fn rows_pointing_past_their_tables_are_refused() {
    let mut tables = flow().finish();
    tables.routes[1].component = ComponentId(9);
    expect(&malformed(tables), Table::Routes, 1, "component", None, Problem::OutOfRange);

    let mut tables = flow().finish();
    tables.handlers[0].component = ComponentId(9);
    expect(&malformed(tables), Table::Handlers, 0, "component", None, Problem::OutOfRange);

    let mut tables = flow().finish();
    tables.handlers[0].does = Does::Action(9);
    expect(&malformed(tables), Table::Handlers, 0, "does", None, Problem::OutOfRange);

    let mut tables = flow().finish();
    tables.handlers[0].does = Does::Prop(9);
    expect(&malformed(tables), Table::Handlers, 0, "does", None, Problem::OutOfRange);

    let mut tables = flow().finish();
    tables.handlers[0].object = ObjectId(9);
    expect(&malformed(tables), Table::Handlers, 0, "object", None, Problem::OutOfRange);

    let mut tables = flow().finish();
    tables.entries[0].action = ActionId(9);
    expect(&malformed(tables), Table::Entries, 0, "action", None, Problem::OutOfRange);

    // Rows outside every owner's range, so the owner side finds nothing.
    let mut tables = flow().finish();
    let condition = tables.exits[0].condition;
    tables.exits.push(ExitRow {
        entry: EntryId(9),
        condition,
    });
    expect(&malformed(tables), Table::Exits, 1, "entry", None, Problem::OutOfRange);

    let mut tables = flow().finish();
    let body = tables.arguments[0].body;
    tables.arguments.push(ArgumentRow {
        handler: HandlerId(9),
        body,
    });
    expect(&malformed(tables), Table::Arguments, 1, "handler", None, Problem::OutOfRange);
}

#[test]
fn a_go_to_a_route_that_does_not_exist_is_refused() {
    let mut tables = flow().finish();
    let open = tables.actions[0].body;
    let at = (open.start..open.start + open.len)
        .find(|i| matches!(tables.code[*i as usize], Instr::Go { .. }))
        .unwrap();
    tables.code[at as usize] = Instr::Go {
        route: RouteId(2),
        replace: false,
    };
    expect(&malformed(tables), Table::Actions, 0, "body", Some(at - open.start), Problem::OutOfRange);
}

#[test]
fn a_request_in_a_derive_or_a_starting_value_is_refused() {
    let mut b = flow();
    let num = b.number();
    b.derive("d", num, |e| {
        e.exit();
        e.number(1.0);
    });
    expect(&malformed(b.finish()), Table::Derives, 0, "body", Some(0), Problem::RequestNotAllowed);

    let mut b = flow();
    let num = b.number();
    b.slot("s", num, |e| {
        e.back();
        e.number(1.0);
    });
    expect(&malformed(b.finish()), Table::Slots, 1, "start", Some(0), Problem::RequestNotAllowed);
}

#[test]
fn a_request_in_an_exit_condition_or_an_argument_is_refused() {
    let mut b = flow();
    let open = ActionId(0);
    b.entry(open, &[&|e| {
        e.number(1.0).some().dismiss();
        e.boolean(true);
    }]);
    expect(&malformed(b.finish()), Table::Exits, 1, "condition", Some(2), Problem::RequestNotAllowed);

    let mut b = flow();
    let main = ComponentId(0);
    let set = ActionId(1);
    b.handler(main, "other", &[], set, &[&|e| {
        e.exit();
        e.number(1.0);
    }]);
    expect(&malformed(b.finish()), Table::Arguments, 1, "body", Some(0), Problem::RequestNotAllowed);
}

#[test]
fn a_request_inside_a_region_is_refused() {
    let mut b = flow();
    let num = b.number();
    let list = b.list(num);
    b.action("each", &[("items", list)], &[], |e| {
        let item = e.local();
        e.param(0);
        e.map(item, |e| {
            e.back();
            e.get_local(item);
        });
        e.set_local(item);
    });
    // The region starts at offset 2 (after `param`, `map`).
    expect(&malformed(b.finish()), Table::Actions, 2, "body", Some(2), Problem::RequestNotAllowed);
}

#[test]
fn a_handler_argument_body_that_stores_is_refused() {
    let mut b = flow();
    let main = ComponentId(0);
    let set = ActionId(1);
    let n = primer_plan::SlotId(0);
    b.handler(main, "other", &[], set, &[&|e| {
        e.number(1.0).store(n);
        e.number(1.0);
    }]);
    expect(&malformed(b.finish()), Table::Arguments, 1, "body", Some(1), Problem::StoreNotAllowed);
}

#[test]
fn a_handler_argument_reads_only_the_values_its_event_carries() {
    let mut b = flow();
    let main = ComponentId(0);
    let set = ActionId(1);
    b.handler(main, "other", &[], set, &[&|e| {
        e.param(0);
    }]);
    expect(&malformed(b.finish()), Table::Arguments, 1, "body", Some(0), Problem::OutOfRange);
}

#[test]
fn an_exit_condition_that_reads_a_parameter_or_stores_is_refused() {
    let mut b = flow();
    b.entry(ActionId(0), &[&|e| {
        e.param(0);
    }]);
    expect(&malformed(b.finish()), Table::Exits, 1, "condition", Some(0), Problem::ReadNotAllowed);
}

#[test]
fn a_handler_with_the_wrong_number_of_arguments_is_refused() {
    let mut b = flow();
    b.handler(ComponentId(0), "other", &[], ActionId(1), &[]);
    expect(&malformed(b.finish()), Table::Handlers, 1, "arguments", None, Problem::WrongCount);
}

#[test]
fn a_handlers_values_must_be_a_shape() {
    let mut tables = flow().finish();
    tables.handlers[0].values = primer_plan::TypeId(0);
    expect(&malformed(tables), Table::Handlers, 0, "values", None, Problem::WrongKind);
}

#[test]
fn ownership_of_arguments_and_exits_is_checked_both_ways() {
    // An argument row inside a handler's range that names another handler.
    let mut b = flow();
    b.handler(ComponentId(0), "other", &[], ActionId(0), &[]);
    let mut tables = b.finish();
    tables.arguments[0].handler = HandlerId(1);
    expect(&malformed(tables), Table::Handlers, 0, "arguments", None, Problem::NotOwned);

    // An argument row outside the range of the handler it names.
    let mut tables = flow().finish();
    let body = tables.arguments[0].body;
    tables.arguments.push(ArgumentRow {
        handler: HandlerId(0),
        body,
    });
    expect(&malformed(tables), Table::Arguments, 1, "handler", None, Problem::NotOwned);

    // An exit row outside the range of the entry it names.
    let mut tables = flow().finish();
    let condition = tables.exits[0].condition;
    tables.exits.push(ExitRow {
        entry: EntryId(0),
        condition,
    });
    expect(&malformed(tables), Table::Exits, 1, "entry", None, Problem::NotOwned);

    // An entry whose range holds another entry's exit.
    let mut b = flow();
    b.entry(ActionId(0), &[]);
    let mut tables = b.finish();
    tables.entries[1].exits = primer_plan::Rows::new(0, 1);
    expect(&malformed(tables), Table::Entries, 1, "exits", None, Problem::NotOwned);
}

#[test]
fn the_new_tables_count_toward_the_admitted_size() {
    let mut tables = flow().finish();
    let route = tables.routes[0].clone();
    tables.routes = vec![route; MAX_PLAN_SIZE as usize];
    let m = malformed(tables);
    assert_eq!((m.table, m.field, m.problem), (Table::Routes, "size", Problem::TooLarge), "{m}");
}

#[test]
fn an_honest_plan_of_many_handlers_loads_within_its_work_budget() {
    // Rows near the limit, each with the longest dump line of the new
    // tables, each on its own object (two for one event of one object are
    // refused): checking and naming them must fit the loader's budget.
    let mut b = flow();
    b.handler(ComponentId(0), "tap", &[], ActionId(0), &[]);
    let mut tables = b.finish();
    let mut handler = tables.handlers[1].clone();
    handler.arguments = Rows::empty();
    let used = 64 + tables.code.len() + tables.strings.iter().map(|s| s.len() + 1).sum::<usize>();
    let count = MAX_PLAN_SIZE as usize - used;
    tables.arguments.clear();
    tables.components[0].objects = u32::try_from(count).unwrap();
    tables.handlers = (0..count)
        .map(|k| primer_plan::HandlerRow {
            object: ObjectId(u32::try_from(k).unwrap()),
            ..handler.clone()
        })
        .collect();
    let plan = Plan::load(tables, &Provides::nothing()).unwrap();
    assert_eq!(plan.tables().handlers.len(), count);
}

/// An entry on a boolean fact `vip`, `do quiet` (it exits), and `build`
/// changing the plan before it is finished.
fn starting(build: impl FnOnce(&mut Builder, EntryId)) -> Tables {
    let mut b = Builder::new("app", "starting", 1);
    let boolean = b.boolean();
    b.fact("vip", boolean, Value::Bool(false));
    let quiet = b.action("quiet", &[], &[], |e| {
        e.exit();
    });
    let entry = b.entry(quiet, &[]);
    build(&mut b, entry);
    b.finish()
}

#[test]
fn an_entrys_side_on_if_frequency_and_goal_load_and_dump() {
    let t = starting(|b, entry| {
        b.entry_on_event(entry, Place::Server, "trial_will_end")
            .entry_frequency(entry, Frequency::Every(7))
            .entry_if(entry, |e| {
                e.fact(FactId(0));
            });
        b.goal("$purchase_completed", 1_209_600_000);
    });
    let plan = Plan::load(t, &Provides::nothing()).unwrap();
    assert_eq!(plan.tables().goal(), Some(Goal { event: "$purchase_completed", within_ms: 1_209_600_000 }));
    let dump = plan.dump();
    for part in [
        "entry 0 starts=server on=event(s",
        " frequency=every(7) action=a0 ",
        "goal event=s",
        " within_ms=1209600000",
    ] {
        assert!(dump.contains(part), "no {part:?} in\n{dump}");
    }
    assert!(!dump.contains("if=none"), "{dump}");
    for (on, text) in [
        (On::Becomes(FactId(0)), "on=becomes(f0)"),
        (On::BecomesNot(FactId(0)), "on=becomes_not(f0)"),
        (On::Api, "on=api"),
    ] {
        let t = starting(|b, entry| {
            b.entry_on(entry, Place::Client, on).entry_frequency(entry, Frequency::Once);
        });
        let dump = Plan::load(t, &Provides::nothing()).unwrap().dump();
        assert!(dump.contains(text) && dump.contains("frequency=once"), "{dump}");
    }
}

#[test]
fn an_entrys_on_names_an_event_or_a_boolean_fact_and_a_do_that_takes_nothing() {
    let mut t = starting(|_, _| {});
    t.entries[0].on = On::Event(StrId(9_999));
    expect(&malformed(t), Table::Entries, 0, "on", None, Problem::OutOfRange);
    let t = starting(|b, entry| {
        b.entry_on(entry, Place::Client, On::Becomes(FactId(1)));
    });
    expect(&malformed(t), Table::Entries, 0, "on", None, Problem::OutOfRange);
    let t = starting(|b, entry| {
        let num = b.number();
        let count = b.fact("count", num, Value::number(0.0).unwrap());
        b.entry_on(entry, Place::Client, On::BecomesNot(count));
    });
    expect(&malformed(t), Table::Entries, 0, "on", None, Problem::WrongKind);
    let mut t = starting(|b, _| {
        let text = b.text();
        let greet = b.action("greet", &[("name", text)], &[], |e| {
            e.exit();
        });
        let entry = b.entry(greet, &[]);
        b.entry_on(entry, Place::Client, On::Becomes(FactId(0)));
    });
    expect(&malformed(t.clone()), Table::Entries, 1, "on", None, Problem::WrongCount);
    // The same `do` on an API request carries its fields.
    t.entries[1].on = On::Api;
    assert!(Plan::load(t, &Provides::nothing()).is_ok());
}

#[test]
fn every_takes_a_period_of_no_less_than_nothing() {
    let t = starting(|b, entry| {
        b.entry_frequency(entry, Frequency::Every(-1));
    });
    expect(&malformed(t), Table::Entries, 0, "frequency", None, Problem::OutOfRange);
    let t = starting(|b, entry| {
        b.entry_frequency(entry, Frequency::Every(0));
    });
    assert!(Plan::load(t, &Provides::nothing()).is_ok());
}

#[test]
fn the_server_starts_a_do_that_needs_a_client_only_with_a_within() {
    let presenting = |within: Option<i64>, starts: Place| {
        starting(|b, _| {
            let main = b.component("Main");
            let route = b.route("main", main, Presentation::Sheet);
            let open = b.action("open", &[], &[], |e| {
                e.go(route, false);
            });
            let entry = b.entry(open, &[]);
            b.entry_on_event(entry, starts, "go");
            if let Some(ms) = within {
                b.entry_within(entry, ms);
            }
        })
    };
    expect(&malformed(presenting(None, Place::Server)), Table::Entries, 1, "within", None, Problem::NoDeadline);
    assert!(Plan::load(presenting(Some(1), Place::Server), &Provides::nothing()).is_ok());
    assert!(Plan::load(presenting(None, Place::Client), &Provides::nothing()).is_ok());
    // A server entry whose `do` needs no client needs no `within`.
    let t = starting(|b, entry| {
        b.entry_on_event(entry, Place::Server, "go");
    });
    assert!(Plan::load(t, &Provides::nothing()).is_ok());
}

#[test]
fn plan_goal_checks_event_and_within_ms_bounds() {
    let with_goal = |event: &str, within_ms: i64| {
        starting(|b, _| {
            b.goal(event, within_ms);
        })
    };
    let loaded = Plan::load(with_goal("$purchase_completed", MAX_GOAL_WITHIN_MS), &Provides::nothing()).unwrap();
    assert_eq!(loaded.tables().goal(), Some(Goal { event: "$purchase_completed", within_ms: MAX_GOAL_WITHIN_MS }));
    let no_goal = Plan::load(starting(|_, _| {}), &Provides::nothing()).unwrap();
    assert_eq!(no_goal.tables().goal(), None);

    expect(&malformed(with_goal("", 60_000)), Table::Goal, 0, "event", None, Problem::EmptyEvent);
    expect(&malformed(with_goal("$experience_started", 60_000)), Table::Goal, 0, "event", None, Problem::ReservedEvent);
    expect(&malformed(with_goal("$experiment_exposure", 60_000)), Table::Goal, 0, "event", None, Problem::ReservedEvent);
    expect(&malformed(with_goal("$journey_leg_entered", 60_000)), Table::Goal, 0, "event", None, Problem::ReservedEvent);
    expect(&malformed(with_goal("$purchase_completed", 0)), Table::Goal, 0, "within_ms", None, Problem::OutOfRange);
    expect(&malformed(with_goal("$purchase_completed", -1)), Table::Goal, 0, "within_ms", None, Problem::OutOfRange);
    expect(&malformed(with_goal("$purchase_completed", 30_000)), Table::Goal, 0, "within_ms", None, Problem::OutOfRange);
    expect(&malformed(with_goal("$purchase_completed", 60_001)), Table::Goal, 0, "within_ms", None, Problem::OutOfRange);
    expect(&malformed(with_goal("$purchase_completed", MAX_GOAL_WITHIN_MS + 1)), Table::Goal, 0, "within_ms", None, Problem::OutOfRange);

    let mut bad_str = with_goal("$purchase_completed", 60_000);
    bad_str.goal = Some(PlanGoal { event: StrId(999), within_ms: 60_000 });
    expect(&malformed(bad_str), Table::Goal, 0, "event", None, Problem::OutOfRange);

    let mut b = Builder::new("app", "srv", 1);
    b.server_program();
    b.goal("$purchase_completed", 60_000);
    let m = match Plan::load(b.finish(), &Provides::nothing().on_server()) {
        Err(LoadError::Malformed(m)) => m,
        other => panic!("expected a malformed server plan with a goal, got {other:?}"),
    };
    expect(&m, Table::Goal, 0, "kind", None, Problem::NotOnServer);
}

#[test]
fn an_if_reads_no_state_parameters_or_requests() {
    let with_slot = |write: &dyn Fn(&mut Builder, EntryId, primer_plan::SlotId)| {
        starting(|b, entry| {
            let boolean = b.boolean();
            let seen = b.slot("seen", boolean, |e| {
                e.boolean(false);
            });
            write(b, entry, seen);
        })
    };
    let t = with_slot(&|b, entry, seen| {
        b.entry_if(entry, |e| {
            e.slot(seen);
        });
    });
    let m = malformed(t);
    assert_eq!((m.table, m.row, m.field, m.problem), (Table::Entries, 0, "if", Problem::ReadNotAllowed), "{m}");
    let t = starting(|b, entry| {
        b.entry_if(entry, |e| {
            e.param(0);
        });
    });
    let m = malformed(t);
    assert_eq!((m.table, m.field, m.problem), (Table::Entries, "if", Problem::ReadNotAllowed), "{m}");
}

/// [`starting`]'s plan with the action `nothing` (no parameters, nothing
/// in it) and a task `t` (when `vip`, on change, running `nothing`), and
/// `build` adding `on rest` rows and marks.
fn at_rest(build: impl FnOnce(&mut Builder, ActionId, TaskId)) -> Tables {
    starting(|b, _| {
        let nothing = b.action("nothing", &[], &[], |_| {});
        let task = b.task(
            "t",
            |e| {
                e.fact(FactId(0));
            },
            TaskSchedule::Change,
            nothing,
        );
        build(b, nothing, task);
    })
}

/// The shared `on rest` entry for `place`, doing `action`.
fn rest_row(b: &mut Builder, action: ActionId, place: Place) -> EntryId {
    let entry = b.entry(action, &[]);
    b.entry_on(entry, place, On::Rest(None));
    entry
}

/// `task`'s own `on rest` entry for `place`, doing `action`, once ever.
fn own_row(b: &mut Builder, action: ActionId, place: Place, task: TaskId) -> EntryId {
    let entry = b.entry(action, &[]);
    b.entry_on(entry, place, On::Rest(Some(task))).entry_frequency(entry, Frequency::Once);
    entry
}

#[test]
fn an_on_rest_row_and_a_task_that_starts_a_record_load_and_dump() {
    let t = at_rest(|b, nothing, task| {
        let rest = rest_row(b, nothing, Place::Client);
        rest_row(b, nothing, Place::Server);
        b.task_starts(task, rest);
    });
    let dump = Plan::load(t, &Provides::nothing()).unwrap().dump();
    for part in ["entry 1 starts=client on=rest ", "entry 2 starts=server on=rest "] {
        assert!(dump.contains(part), "no {part:?} in\n{dump}");
    }
    let task = dump.lines().find(|l| l.starts_with("task 0 ")).unwrap();
    assert!(task.ends_with(" starts=e1"), "{task}");
    // A task's own row names it, starts once, and is its `starts`.
    let t = at_rest(|b, nothing, task| {
        rest_row(b, nothing, Place::Client);
        let own = own_row(b, nothing, Place::Client, task);
        b.task_starts(task, own);
    });
    let dump = Plan::load(t, &Provides::nothing()).unwrap().dump();
    assert!(dump.contains("entry 2 starts=client on=rest(task0) if=none frequency=once "), "{dump}");
    let task = dump.lines().find(|l| l.starts_with("task 0 ")).unwrap();
    assert!(task.ends_with(" starts=e2"), "{task}");
    // A task that starts nothing dumps as it did.
    let dump = Plan::load(at_rest(|_, _, _| {}), &Provides::nothing()).unwrap().dump();
    let task = dump.lines().find(|l| l.starts_with("task 0 ")).unwrap();
    assert!(!task.contains("starts="), "{task}");
}

#[test]
fn an_on_rest_row_holds_only_an_action_that_takes_nothing_and_needs_no_client() {
    let refused = |what: &str, field: &str, problem: Problem, build: &dyn Fn(&mut Builder, ActionId, EntryId)| {
        let t = at_rest(|b, nothing, _| {
            let rest = rest_row(b, nothing, Place::Client);
            build(b, nothing, rest);
        });
        let m = malformed(t);
        assert_eq!((m.table, m.row, m.field, m.problem), (Table::Entries, 1, field, problem), "{what}: {m}");
    };
    refused("an if", "if", Problem::NotAtRest, &|b, _, rest| {
        b.entry_if(rest, |e| {
            e.fact(FactId(0));
        });
    });
    refused("once", "frequency", Problem::NotAtRest, &|b, _, rest| {
        b.entry_frequency(rest, Frequency::Once);
    });
    refused("a within", "within", Problem::NotAtRest, &|b, _, rest| {
        b.entry_within(rest, 1_000);
    });
    refused("a within and an else", "within", Problem::NotAtRest, &|b, nothing, rest| {
        b.entry_within(rest, 1_000).entry_else(rest, nothing);
    });
    // An exit, and an action that needs a client.
    let t = at_rest(|b, nothing, _| {
        let rest = b.entry(nothing, &[&|e| {
            e.fact(FactId(0));
        }]);
        b.entry_on(rest, Place::Client, On::Rest(None));
    });
    let m = malformed(t);
    assert_eq!((m.table, m.row, m.field, m.problem), (Table::Entries, 1, "exits", Problem::NotAtRest), "{m}");
    // A task's own row starts once ever, and names a task there is.
    let t = at_rest(|b, nothing, task| {
        let own = own_row(b, nothing, Place::Client, task);
        b.entry_frequency(own, Frequency::Always).task_starts(task, own);
    });
    let m = malformed(t);
    assert_eq!((m.table, m.row, m.field, m.problem), (Table::Entries, 1, "frequency", Problem::NotAtRest), "{m}");
    let t = at_rest(|b, nothing, _| {
        own_row(b, nothing, Place::Client, TaskId(7));
    });
    let m = malformed(t);
    assert_eq!((m.table, m.row, m.field, m.problem), (Table::Entries, 1, "on", Problem::OutOfRange), "{m}");
    let t = at_rest(|b, _, _| {
        let main = b.component("Main");
        let route = b.route("main", main, Presentation::Push);
        let open = b.action("open", &[], &[], |e| {
            e.go(route, false);
        });
        rest_row(b, open, Place::Client);
    });
    let m = malformed(t);
    assert_eq!((m.table, m.row, m.field, m.problem), (Table::Entries, 1, "action", Problem::NotAtRest), "{m}");
    // An action with a parameter.
    let t = at_rest(|b, _, _| {
        let num = b.number();
        let takes = b.action("takes", &[("n", num)], &[], |_| {});
        rest_row(b, takes, Place::Client);
    });
    let m = malformed(t);
    assert_eq!((m.table, m.row, m.field, m.problem), (Table::Entries, 1, "action", Problem::WrongCount), "{m}");
}

#[test]
fn one_on_rest_row_for_each_side_and_each_task_and_a_starting_task_names_its_row() {
    let t = at_rest(|b, nothing, _| {
        rest_row(b, nothing, Place::Client);
        rest_row(b, nothing, Place::Client);
    });
    expect(&malformed(t), Table::Entries, 2, "on", None, Problem::RestTwice);
    let t = at_rest(|b, nothing, task| {
        let own = own_row(b, nothing, Place::Client, task);
        own_row(b, nothing, Place::Client, task);
        b.task_starts(task, own);
    });
    expect(&malformed(t), Table::Entries, 2, "on", None, Problem::RestTwice);
    // A task starts through an `on rest` entry, and only its own when that
    // entry names a task.
    let t = at_rest(|b, _, task| {
        b.task_starts(task, EntryId(0));
    });
    expect(&malformed(t), Table::Tasks, 0, "starts", None, Problem::NoRest);
    let t = at_rest(|b, _, task| {
        b.task_starts(task, EntryId(9));
    });
    expect(&malformed(t), Table::Tasks, 0, "starts", None, Problem::OutOfRange);
    let t = at_rest(|b, nothing, task| {
        let other = b.task(
            "u",
            |e| {
                e.fact(FactId(0));
            },
            TaskSchedule::Change,
            nothing,
        );
        let own = own_row(b, nothing, Place::Client, other);
        b.task_starts(other, own).task_starts(task, own);
    });
    expect(&malformed(t), Table::Tasks, 0, "starts", None, Problem::NotItsRest);
    // A task's own row is the one its task starts through.
    let t = at_rest(|b, nothing, task| {
        let rest = rest_row(b, nothing, Place::Client);
        own_row(b, nothing, Place::Client, task);
        b.task_starts(task, rest);
    });
    expect(&malformed(t), Table::Entries, 2, "on", None, Problem::NotItsRest);
    // A task marked her phone's starts only on a client.
    let t = at_rest(|b, nothing, task| {
        let rest = rest_row(b, nothing, Place::Server);
        b.task_phone(task).task_starts(task, rest);
    });
    expect(&malformed(t), Table::Tasks, 0, "starts", None, Problem::PhoneOnServer);
    let t = at_rest(|b, nothing, task| {
        let own = own_row(b, nothing, Place::Client, task);
        b.task_phone(task).task_starts(task, own);
    });
    assert!(Plan::load(t, &Provides::nothing()).is_ok());
}
