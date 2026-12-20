//! The text dump is stable, and a plan's name follows it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_plan::{Builder, Emitter, FieldId, Format, Instr, Place, Plan, Provides, RuleKind, Tables, TaskSchedule, TypeId, Value};

fn build() -> Tables {
    let mut b = Builder::new("Stillwater", "Paywall", 7);
    let num = b.number();
    let boolean = b.boolean();
    let text = b.text();
    let plan_type = b.enumeration(&["annual", "monthly"]);
    let failed = b.slot("failed", boolean, |e| {
        e.boolean(false);
    });
    let picked = b.slot("plan", plan_type, |e| {
        e.text("annual");
    });
    b.slot("price", num, |e| {
        e.constant(Value::number(-0.0).unwrap());
    });
    b.derive("line", text, |e| {
        e.if_else(
            |e| {
                e.slot(failed);
            },
            |e| {
                e.text("That didn't go through \"again\"\n");
            },
            |e| {
                e.text("");
            },
        );
    });
    b.action("choose", &[("picked", plan_type)], &[picked], |e| {
        e.param(0).store(picked);
    });
    b.finish()
}

#[test]
fn the_same_plan_built_twice_dumps_identically_and_has_the_same_name() {
    let first = Plan::load(build(), &Provides::nothing()).unwrap();
    let second = Plan::load(build(), &Provides::nothing()).unwrap();
    assert_eq!(first.dump(), second.dump());
    assert_eq!(first.name(), second.name());
}

#[test]
fn the_dump_has_one_line_per_row_and_instruction() {
    let tables = build();
    let dump = tables.dump();
    let lines: Vec<&str> = dump.lines().collect();
    let count = |prefix: &str| lines.iter().filter(|line| line.starts_with(prefix)).count();
    assert_eq!(count("code "), tables.code.len());
    assert_eq!(count("slot "), tables.slots.len());
    assert_eq!(count("string "), tables.strings.len());
    // A text with a quote and a line break stays on its line.
    assert!(lines.iter().any(|line| line.contains(r#""That didn't go through \"again\"\u{a}""#)), "{dump}");
}

#[test]
fn changing_one_instruction_changes_the_name() {
    let tables = build();
    let name = tables.name();
    let mut changed = tables.clone();
    let at = changed.code.iter().position(|instr| *instr == Instr::Bool(false)).unwrap();
    changed.code[at] = Instr::Bool(true);
    assert_ne!(changed.name(), name);
    assert_ne!(changed.dump(), tables.dump());
}

#[test]
fn negative_zero_and_zero_compare_equal_but_dump_differently() {
    let zero = Value::number(0.0).unwrap();
    let negative = Value::number(-0.0).unwrap();
    assert_eq!(zero, negative);

    let tables = build();
    let mut other = tables.clone();
    other.data[0] = zero;
    assert_ne!(other.name(), tables.name());
}

/// A read's line says `transient=yes` only for a transient read, and each
/// read to prepare is a line of its own after the reads. A plan with
/// neither writes neither, so its dump and its name stay as they were.
#[test]
fn transient_and_prepared_reads_are_written_only_where_they_are() {
    let dump = build().dump();
    assert!(!dump.contains("transient=") && !dump.contains("prepare "), "{dump}");
    let mut b = Builder::new("app", "exp", 1);
    let text = b.text();
    let answer = b.shape(&[("id", text)]);
    let check = b.declare_source("check", &[("code", text)], Place::Server, answer);
    let plain = b.read("plain", check, 1, |e| {
        e.text("a");
    });
    let kept = b.read("kept", check, 1, |e| {
        e.text("b");
    });
    b.read_transient(kept);
    b.prepare(plain);
    b.prepare(kept);
    let tables = b.finish();
    let dump = tables.dump();
    let lines: Vec<&str> = dump.lines().collect();
    let at = |prefix: &str| lines.iter().position(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix} in {dump}"));
    assert!(!lines[at("read 0 ")].contains("transient"), "{dump}");
    assert!(lines[at("read 1 ")].ends_with(" transient=yes"), "{dump}");
    assert_eq!(lines[at("prepare 0 ")], "prepare 0 read=q0");
    assert_eq!(lines[at("prepare 1 ")], "prepare 1 read=q1");
    assert!(at("prepare 0 ") > at("read 1 "), "{dump}");
    let mut plain_again = tables.clone();
    plain_again.prepared.clear();
    plain_again.reads[1].transient = false;
    assert_ne!(plain_again.name(), tables.name());
}

/// Each rule is a line after the fields, and `valid` and `problem` name
/// what they judge. A plan with no rule writes no rule line: taking the
/// rule lines out of a dump gives the dump of the same plan without its
/// rules, so a plan with none keeps its dump and its name.
#[test]
fn each_rule_is_a_line_and_a_plan_with_none_writes_none() {
    assert!(!build().dump().lines().any(|line| line.starts_with("rule ")));
    let with = |rules: bool| {
        let mut b = Builder::new("app", "exp", 1);
        let text = b.text();
        let num = b.number();
        let boolean = b.boolean();
        let form = b.shape(&[("name", text), ("age", num)]);
        if rules {
            b.rule(form, "name", RuleKind::Required)
                .rule(form, "name", RuleKind::Format(Format::Email))
                .rule(form, "age", RuleKind::Least(-0.0))
                .rule(form, "age", RuleKind::Most(120.5));
        }
        b.slot("ok", boolean, |e| {
            e.boolean(false);
        });
        b.finish()
    };
    let dump = with(true).dump();
    let lines: Vec<&str> = dump.lines().collect();
    let rules: Vec<&str> = lines.iter().copied().filter(|line| line.starts_with("rule ")).collect();
    assert_eq!(
        rules,
        [
            "rule 0 field=0 required",
            "rule 1 field=0 format=email",
            "rule 2 field=1 least=-0.0#8000000000000000",
            "rule 3 field=1 most=120.5#405e200000000000",
        ]
    );
    let last_field = lines.iter().rposition(|line| line.starts_with("field ")).unwrap();
    assert_eq!(lines[last_field + 1], rules[0], "{dump}");
    let without: Vec<&str> = lines.iter().copied().filter(|line| !line.starts_with("rule ")).collect();
    assert_eq!(without.join("\n") + "\n", with(false).dump());

    let mut tables = with(false);
    tables.code = vec![Instr::Valid(TypeId(2)), Instr::Problem(FieldId(1))];
    let dump = tables.dump();
    assert!(dump.lines().any(|line| line.ends_with(" valid t2")), "{dump}");
    assert!(dump.lines().any(|line| line.ends_with(" problem field=1")), "{dump}");
}

/// Each task is a line, naming its `when`, its key, its schedule and its
/// action. A plan with no task writes none.
#[test]
fn each_task_is_a_line_and_a_plan_with_none_writes_none() {
    let dump = build().dump();
    assert!(!dump.lines().any(|line| line.starts_with("task ")), "{dump}");
    let tasks = |with: bool| {
        let mut b = Builder::new("app", "exp", 1);
        let boolean = b.boolean();
        let flag = b.slot("flag", boolean, |e| {
            e.boolean(false);
        });
        let ping = b.action("ping", &[], &[], |_| {});
        if with {
            b.task("after", |e| {
                e.slot(flag);
            }, TaskSchedule::After(250), ping);
            let moment = |e: &mut Emitter| {
                e.moment(5).some();
            };
            let keyed = b.task("moment", |e| {
                e.slot(flag);
            }, TaskSchedule::AfterMoment(&moment), ping);
            b.task_key(keyed, |e| {
                e.text("k");
            });
            b.task("every", |e| {
                e.slot(flag);
            }, TaskSchedule::Every(1000), ping);
            b.task("change", |e| {
                e.slot(flag);
            }, TaskSchedule::Change, ping);
        }
        b.finish()
    };
    let tables = tasks(true);
    let dump = tables.dump();
    let lines: Vec<&str> = dump.lines().filter(|line| line.starts_with("task ")).collect();
    assert_eq!(lines.len(), 4, "{dump}");
    let strings = |name: &str| tables.strings.iter().position(|s| s == name).unwrap();
    let code = |c: primer_plan::Code| format!("{}+{}/{}", c.start, c.len, c.locals);
    let t = &tables.tasks;
    assert_eq!(lines[0], format!("task 0 name=s{} when={} key=none after=250 action=a0", strings("after"), code(t[0].when)));
    let primer_plan::Schedule::AfterMoment(moment) = t[1].schedule else { panic!() };
    assert_eq!(
        lines[1],
        format!("task 1 name=s{} when={} key={} moment={} action=a0", strings("moment"), code(t[1].when), code(t[1].key.unwrap()), code(moment))
    );
    assert_eq!(lines[2], format!("task 2 name=s{} when={} key=none every=1000 action=a0", strings("every"), code(t[2].when)));
    assert_eq!(lines[3], format!("task 3 name=s{} when={} key=none change action=a0", strings("change"), code(t[3].when)));
    // Without its tasks, the plan dumps as one that never had any.
    let mut none = tables.clone();
    none.tasks.clear();
    assert!(!none.dump().contains("task "), "{}", none.dump());
    assert_ne!(none.name(), tables.name());
    let mut changed = tables.clone();
    changed.tasks[2].schedule = primer_plan::Schedule::Every(1001);
    assert_ne!(changed.name(), tables.name());
}

/// A task's line says `phone=yes` only for a task marked her phone's, so a
/// plan with none keeps its dump and its name; a marked plan loads and
/// dumps as itself.
#[test]
fn a_task_marked_her_phones_is_written_only_where_it_is() {
    let tasks = |mark: bool| {
        let mut b = Builder::new("app", "exp", 1);
        let boolean = b.boolean();
        let owns = b.resource("owns", boolean, Place::Client, false);
        let ping = b.action("ping", &[], &[], |_| {});
        b.task("plain", |e| {
            e.here_fact();
        }, TaskSchedule::Change, ping);
        let marked = b.task("marked", |e| {
            e.resource(owns).none().not_equal();
        }, TaskSchedule::Change, ping);
        if mark {
            b.task_phone(marked);
        }
        b.finish()
    };
    let plain = tasks(false);
    assert!(!plain.dump().contains("phone="), "{}", plain.dump());
    let tables = tasks(true);
    let dump = tables.dump();
    let lines: Vec<&str> = dump.lines().filter(|line| line.starts_with("task ")).collect();
    let strings = |name: &str| tables.strings.iter().position(|s| s == name).unwrap();
    let code = |c: primer_plan::Code| format!("{}+{}/{}", c.start, c.len, c.locals);
    let t = &tables.tasks;
    assert_eq!(lines[0], format!("task 0 name=s{} when={} key=none change action=a0", strings("plain"), code(t[0].when)));
    assert_eq!(lines[1], format!("task 1 name=s{} when={} key=none change action=a0 phone=yes", strings("marked"), code(t[1].when)));
    assert_ne!(plain.name(), tables.name());
    let plan = Plan::load(tables.clone(), &Provides::nothing()).unwrap();
    assert_eq!(plan.dump(), dump);
    assert!(plan.tables().tasks[1].phone && !plan.tables().tasks[0].phone);
}

/// A task's line names its waiting condition as `waits=` only where it has
/// one: a standing task writes none, as a plan built before the field was
/// added does, so the two print differently and the plan with a waiting
/// condition is another plan. It loads and dumps as itself.
#[test]
fn a_waiting_condition_is_written_only_where_it_is() {
    let tasks = |waits: bool| {
        let mut b = Builder::new("app", "exp", 1);
        let boolean = b.boolean();
        let ready = b.slot("ready", boolean, |e| {
            e.boolean(false);
        });
        let ping = b.action("ping", &[], &[], |_| {});
        let show = b.task("show", |e| {
            e.and(|e| {
                e.slot(ready);
            }, |e| {
                e.here_fact();
            });
        }, TaskSchedule::Change, ping);
        if waits {
            b.task_waits(show, |e| {
                e.slot(ready);
            });
        }
        b.finish()
    };
    let standing = tasks(false);
    let tables = tasks(true);
    let dump = tables.dump();
    assert!(!standing.dump().contains("waits="), "{}", standing.dump());
    let line = dump.lines().find(|line| line.starts_with("task ")).unwrap();
    let strings = |name: &str| tables.strings.iter().position(|s| s == name).unwrap();
    let code = |c: primer_plan::Code| format!("{}+{}/{}", c.start, c.len, c.locals);
    let t = &tables.tasks;
    assert_eq!(
        line,
        format!("task 0 name=s{} when={} key=none change action=a0 waits={}", strings("show"), code(t[0].when), code(t[0].waits.unwrap()))
    );
    assert_ne!(standing.name(), tables.name());
    let plan = Plan::load(tables.clone(), &Provides::nothing()).unwrap();
    assert_eq!(plan.dump(), dump);
}

/// A resource's line and a fact's line say whether the row is
/// holder-owned: `holder=no` as the builder makes it, `holder=yes` once it
/// is marked. A marked plan is another plan, and loads and dumps as itself.
#[test]
fn a_holder_owned_row_is_written_so() {
    let rows = |mark: bool| {
        let mut b = Builder::new("app", "exp", 1);
        let boolean = b.boolean();
        let moment = b.moment();
        let seen_ty = b.optional(moment);
        let owns = b.resource("owns", boolean, Place::Client, false);
        let seen = b.fact("last_seen", seen_ty, Value::None);
        if mark {
            b.resource_holder(owns);
            b.fact_holder(seen);
        }
        b.finish()
    };
    let rows_of = |dump: &str| -> Vec<String> {
        dump.lines().filter(|line| line.starts_with("resource ") || line.starts_with("fact ")).map(str::to_owned).collect()
    };
    let plain = rows(false);
    let lines = rows_of(&plain.dump());
    assert_eq!(lines.len(), 2, "{}", plain.dump());
    assert!(lines.iter().all(|line| line.ends_with(" holder=no")), "{lines:?}");
    let tables = rows(true);
    let dump = tables.dump();
    let lines = rows_of(&dump);
    assert!(lines.iter().all(|line| line.ends_with(" holder=yes")), "{lines:?}");
    assert_ne!(plain.name(), tables.name());
    let plan = Plan::load(tables, &Provides::nothing()).unwrap();
    assert_eq!(plan.dump(), dump);
    assert!(plan.tables().resources[0].holder && plan.tables().facts[0].holder);
}

/// A slot's line says `saved=yes` only for a saved slot, so a plan with
/// none keeps its dump and its name; a marked plan loads and dumps as
/// itself.
#[test]
fn a_saved_slot_is_written_only_where_it_is() {
    let tables = build();
    let dump = tables.dump();
    assert!(!dump.contains("saved="), "{dump}");
    let mut b = Builder::new("app", "exp", 1);
    let text = b.text();
    b.slot("plain", text, |e| {
        e.text("");
    });
    let goal = b.slot("goal", text, |e| {
        e.text("");
    });
    b.slot_saved(goal);
    let marked = b.finish();
    let dump = marked.dump();
    let lines: Vec<&str> = dump.lines().collect();
    let at = |prefix: &str| lines.iter().position(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix} in {dump}"));
    assert!(!lines[at("slot 0 ")].contains("saved"), "{dump}");
    assert!(lines[at("slot 1 ")].ends_with(" record=yes saved=yes"), "{dump}");
    let plan = Plan::load(marked.clone(), &Provides::nothing()).unwrap();
    assert_eq!(plan.dump(), dump);
    assert_eq!(plan.name(), marked.name());
    let mut unmarked = marked.clone();
    unmarked.slots[1].saved = false;
    assert!(!unmarked.dump().contains("saved="));
    assert_ne!(unmarked.name(), marked.name());
}

/// A plan whose stack is a router slot, with one route of each kind of
/// detent and a fill that reads the entry.
fn build_router() -> Tables {
    use primer_plan::{Detent, Presentation, RouterOp};
    let mut b = Builder::new("Stillwater", "Paywall", 7);
    let text = b.text();
    let nav = b.router("nav");
    let home = b.component("Home");
    let detail = b.component("Detail");
    let title = b.value_prop(detail, "title", text);
    let start = b.stack_route("home", "/", &[], home, Presentation::Push);
    let shown = b.stack_route("detail", "/detail/:id", &["id"], detail, Presentation::Sheet);
    b.detent(shown, Detent::Medium).detent(shown, Detent::Points(320.0)).detent(shown, Detent::FitContent);
    b.swipe_control(shown, "close");
    b.stack_fill_value(shown, title, |e| {
        e.param(0).entry_param(0);
    });
    b.action("begin", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(start, 0);
        });
    });
    b.action("open", &[("id", text)], &[nav], |e| {
        e.change_router(nav, RouterOp::Replace, |e| {
            e.param(0).path(shown, 1);
        });
    });
    b.finish()
}

#[test]
fn a_router_plan_dumps_its_router_rows_and_functions() {
    let plan = Plan::load(build_router(), &Provides::nothing()).unwrap();
    let dump = plan.dump();
    for line in [
        "router slot=v0",
        "path_param 0 route=w1 name=s",
        "detent 0 route=w1 detent=medium",
        "detent 1 route=w1 detent=points 320",
        "detent 2 route=w1 detent=fit-content",
        "stack_prop 0 route=w1 fill=value",
        "router_new",
        "router_push",
        "router_replace",
        "path w1 1",
        "entry_param 0",
    ] {
        assert!(dump.contains(line), "missing {line:?} in\n{dump}");
    }
    assert!(dump.contains("presentation=sheet detents=0+3"), "{dump}");
    assert!(dump.lines().any(|l| l.starts_with("stack_route 1 ") && l.contains(" swipe=s")), "{dump}");
    assert_eq!(Plan::load(build_router(), &Provides::nothing()).unwrap().name(), plan.name());
}

/// A row nested under another writes its parent at the end of its line,
/// then which of its parameters fills each of the parent's, and `open` is
/// written by its name; a plan with no nested row writes no parent
/// anywhere, so its dump and its name are as they were. Nesting a row, or
/// filling a parent from another of its parameters, gives the plan another
/// name.
#[test]
fn a_nested_row_dumps_its_parent_and_open_its_name() {
    use primer_plan::{Presentation, RouterOp};
    let plain = Plan::load(build_router(), &Provides::nothing()).unwrap();
    assert!(!plain.dump().contains("parent="), "{}", plain.dump());
    let mut b = Builder::new("app", "exp", 1);
    let text = b.text();
    let nav = b.router("nav");
    let home = b.component("Home");
    let start = b.stack_route("home", "/", &[], home, Presentation::Push);
    let shown = b.stack_route("detail", "/detail/:id", &["id"], home, Presentation::Sheet);
    let part = b.stack_route("part", "/detail/:id/part/:part", &["part", "id"], home, Presentation::Push);
    b.stack_route_parent(shown, start, &[]).stack_route_parent(part, shown, &[1]);
    b.action("nest", &[("id", text)], &[nav], |e| {
        e.change_router(nav, RouterOp::Open, |e| {
            e.text("intro").param(0).path(part, 2);
        });
    });
    let tables = b.finish();
    let mut unnested = tables.clone();
    unnested.stack_routes[1].parent = None;
    let mut other_fill = tables.clone();
    other_fill.stack_routes[2].fills = vec![0];
    let nested = Plan::load(tables, &Provides::nothing()).unwrap();
    let dump = nested.dump();
    let line = |n: usize| dump.lines().find(|l| l.starts_with(&format!("stack_route {n} "))).unwrap();
    assert!(!line(0).contains("parent="), "{dump}");
    assert!(line(1).ends_with(" parent=w0 fills=[]"), "{}", line(1));
    assert!(line(2).ends_with(" parent=w1 fills=[1]"), "{}", line(2));
    assert!(dump.contains("router_open"), "{dump}");
    let unnested = Plan::load(unnested, &Provides::nothing()).unwrap();
    assert_ne!(unnested.name(), nested.name());
    let other_fill = Plan::load(other_fill, &Provides::nothing()).unwrap();
    assert_ne!(other_fill.name(), nested.name());
}

/// A router with a location type, a `notfound` row and an `on navigate`
/// line writes each at the end of its line, and `query` is written by its
/// name with its name's string; a router with none writes none, so its dump
/// and its name are as they were. Each gives the plan another name.
#[test]
fn a_router_dumps_its_notfound_row_its_navigate_line_and_query() {
    use primer_plan::{Place, Presentation, RouterOp};
    let plain = Plan::load(build_router(), &Provides::nothing()).unwrap();
    assert!(!plain.dump().contains("notfound="), "{}", plain.dump());
    assert!(!plain.dump().contains("navigate="), "{}", plain.dump());
    assert!(!plain.dump().contains("location="), "{}", plain.dump());
    let mut b = Builder::new("app", "exp", 1);
    let text = b.text();
    let nav = b.router("nav");
    let home = b.component("Home");
    let plans = b.component("Plans");
    let code = b.value_prop(plans, "code", text);
    let start = b.stack_route("home", "/", &[], home, Presentation::Push);
    let shown = b.stack_route("plans", "/plans", &[], plans, Presentation::Sheet);
    let missing = b.stack_route("notfound", "/notfound", &[], home, Presentation::Push);
    b.stack_fill_value(shown, code, |e| {
        e.param(0).router_query("code");
    });
    let begin = b.action("begin", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(start, 0);
        });
    });
    let location = b.location_type();
    let follow = b.action("follow", &[("to", location)], &[nav], |e| {
        e.change_router(nav, RouterOp::Go, |e| {
            e.param(0);
        });
    });
    b.entry(begin, &[]);
    let hears = b.entry(follow, &[]);
    b.entry_on_event(hears, Place::Client, "navigate");
    b.router_notfound(missing).router_navigate(hears);
    let tables = b.finish();
    let mut no_notfound = tables.clone();
    no_notfound.router.as_mut().unwrap().notfound = None;
    // The location type alone: a plan whose root hears no address may
    // still hold a location.
    let mut located = no_notfound.clone();
    located.router.as_mut().unwrap().navigate = None;
    let both = Plan::load(tables, &Provides::nothing()).unwrap();
    let dump = both.dump();
    let line = format!("router slot=v0 location=t{} notfound=w{} navigate=e{}", location.0, missing.0, hears.0);
    assert!(dump.lines().any(|l| l == line), "{dump}");
    let string = dump.lines().find_map(|l| l.split("router_query s").nth(1)).unwrap();
    assert!(dump.lines().any(|l| l == format!("string {string} \"code\"")), "{dump}");
    // The `notfound` row is apart from the location type and the line.
    let no_notfound = Plan::load(no_notfound, &Provides::nothing()).unwrap();
    let line = format!("router slot=v0 location=t{} navigate=e{}", location.0, hears.0);
    assert!(no_notfound.dump().lines().any(|l| l == line), "{}", no_notfound.dump());
    assert_ne!(no_notfound.name(), both.name());
    let located = Plan::load(located, &Provides::nothing()).unwrap();
    let line = format!("router slot=v0 location=t{}", location.0);
    assert!(located.dump().lines().any(|l| l == line), "{}", located.dump());
    assert_ne!(located.name(), no_notfound.name());
}

#[test]
fn a_plan_with_no_router_writes_no_router_line() {
    let dump = build().dump();
    for word in ["router", "stack_route", "path_param", "detent", "stack_prop", "entry_"] {
        assert!(!dump.lines().any(|line| line.starts_with(word)), "{word} in\n{dump}");
    }
}

/// A fact's line names the call it answers, when it answers one: the
/// library and the function as strings, the parameters' shape and the
/// arguments' rows of the data pool. A fact that answers none is written
/// as before, so its plan keeps its name.
#[test]
fn a_facts_line_names_the_call_it_answers() {
    let mut b = Builder::new("app", "exp", 1);
    let number = b.number();
    let text = b.text();
    let duration = b.duration();
    let within = b.optional(duration);
    b.fact("vip", number, Value::number(0.0).unwrap());
    let opened = b.fact("count(\"opened\")", number, Value::number(0.0).unwrap());
    b.fact_call(opened, "nuxie/person", "count", &[("event", text), ("within", within)], &[Value::text("opened"), Value::None]);
    let tables = b.finish();
    let dump = tables.dump();
    let lines: Vec<&str> = dump.lines().filter(|line| line.starts_with("fact ")).collect();
    let string = |text: &str| tables.strings.iter().position(|known| known == text).unwrap();
    let call = tables.facts[1].call.unwrap();
    assert_eq!(lines[0], "fact 0 name=s2 type=t0 start=d0 holder=no");
    assert_eq!(
        lines[1],
        format!(
            "fact 1 name=s{} type=t0 start=d1 holder=no call=s{}.s{} params=t{} arguments=2+2",
            string("count(\"opened\")"),
            string("nuxie/person"),
            string("count"),
            call.params.0
        )
    );
    assert!(tables.facts[0].call.is_none());
    let plan = Plan::load(tables, &Provides::nothing()).unwrap();
    assert_eq!(plan.tables().data[2..], [Value::text("opened"), Value::None]);
}

#[test]
fn dump_and_name_cover_v35_haptics_web_surface_transitions_shared_elements_and_filters() {
    use primer_plan::{
        ActionId, BindingId, BindingTargetRow, ComponentId, ComponentTransition, ElementId, EntrySurface,
        FlightSizeMode, FollowRef, FollowRow, IslandRow, ObjectId, PresentationTiming, RouteSurface, Rows,
        SharedElementKey, SharedElementRow, SharedElementTarget, StrId, Swipe, SwipeMode, TimingCurve, TimingHalf,
    };
    use primer_plan::property::{FilterPart, ValueKind};

    let mut tables = build_router();
    // FollowRef::Presentation
    tables.follows.push(FollowRow {
        component: ComponentId(0),
        arm: None,
        parts: Rows::empty(),
        animation: 0,
        targets: Rows::empty(),
        source: FollowRef::Presentation,
    });
    // StackRouteRow v35 fields: SwipeMode::EdgeLeft, presentationend, timing, surface=web
    tables.stack_routes[1].swipe = Swipe::Control { id: StrId(0), mode: SwipeMode::EdgeLeft };
    tables.stack_routes[1].presentationend = Some(ActionId(0));
    tables.stack_routes[1].timing = Some(PresentationTiming {
        enter: TimingHalf { duration_ms: 300, curve: TimingCurve::CubicBezier([0.2, 0.0, 0.0, 1.0]) },
        exit: TimingHalf { duration_ms: 250, curve: TimingCurve::SpringBounce { duration_ms: 250, bounce: 0.25 } },
    });
    tables.stack_routes[1].surface = RouteSurface::Web;
    // IslandRow autofocus, autocomplete, return_key
    tables.islands.push(IslandRow {
        component: ComponentId(0),
        object: ObjectId(0),
        control_kind: 0,
        appearance: 0,
        input_kind: 1,
        maxlength: 256,
        autofocus: true,
        autocomplete: 2,
        return_key: 3,
    });
    // EntrySurface::Web
    tables.entries.push(primer_plan::EntryRow {
        starts: Place::Client,
        on: primer_plan::On::Api,
        if_: None,
        frequency: primer_plan::Frequency::Always,
        action: ActionId(0),
        exits: Rows::empty(),
        within: None,
        else_: None,
        answers: None,
        wait_reads: Rows::empty(),
        entry_surface: EntrySurface::Web,
    });
    // ComponentTransition with SpringPhysics + SharedElementRow
    tables.transitions.push(ComponentTransition {
        component: ComponentId(0),
        timing: PresentationTiming {
            enter: TimingHalf {
                duration_ms: 420,
                curve: TimingCurve::SpringPhysics { stiffness: 300.0, damping: 25.0, mass: 1.0 },
            },
            exit: TimingHalf { duration_ms: 200, curve: TimingCurve::CubicBezier([0.4, 0.0, 1.0, 1.0]) },
        },
    });
    tables.shared_elements.push(SharedElementRow {
        component: ComponentId(0),
        target: SharedElementTarget::Element(ElementId(1)),
        key: SharedElementKey::Static(StrId(0)),
        size_mode: FlightSizeMode::Layout,
        solid: true,
        plain_corners: Some([4.0, 8.0, 8.0, 4.0]),
        rest_pose: Some([[1.0, 2.0], [0.0, 0.0], [1.0, 1.0]]),
        transferable: Some(ComponentId(1)),
    });
    tables.shared_elements.push(SharedElementRow {
        component: ComponentId(1),
        target: SharedElementTarget::Use(primer_plan::ArmId(2)),
        key: SharedElementKey::Binding(BindingId(3)),
        size_mode: FlightSizeMode::Scale,
        solid: false,
        plain_corners: None,
        rest_pose: None,
        transferable: None,
    });
    // Haptic instructions + Filter/FlightKey ValueKinds
    tables.code.push(Instr::Haptic { has_intensity: false });
    tables.code.push(Instr::Haptic { has_intensity: true });
    tables.binding_targets.push(BindingTargetRow {
        binding: BindingId(0),
        element: ElementId(0),
        position: 0,
        property: 10,
        kind: ValueKind::Filter(FilterPart::BackdropBlur),
    });
    tables.binding_targets.push(BindingTargetRow {
        binding: BindingId(0),
        element: ElementId(0),
        position: 1,
        property: 11,
        kind: ValueKind::FlightKey,
    });

    let dump = tables.dump();
    for expected in [
        "follow 0 component=c0 arm=none parts=0+0 animation=0 targets=0+0 source=presentation",
        "swipe=s0:edge-left",
        "presentationend=a0 timing=300ms:cubic(0.2,0,0,1)/250ms:spring(0.25) surface=web",
        "island 0 component=c0 object=o0 control_kind=0 appearance=0 input_kind=1 maxlength=256 autofocus=true autocomplete=2 return_key=3",
        "entry 0 starts=client on=api if=none frequency=always action=a0 exits=0+0 within=none else=none surface=web",
        "transition 0 component=c0 timing=420ms:spring(300,25,1)/200ms:cubic(0.4,0,1,1)",
        "shared_element 0 component=c0 target=e1 key=s0 size=layout solid=true corners=(4.0#4010000000000000,8.0#4020000000000000,8.0#4020000000000000,4.0#4010000000000000) pose=(1.0#3ff0000000000000,2.0#4000000000000000,0.0#0000000000000000,0.0#0000000000000000,1.0#3ff0000000000000,1.0#3ff0000000000000) transferable=c1",
        "shared_element 1 component=c1 target=a2 key=b3 size=scale solid=false",
        " haptic\n",
        " haptic intensity\n",
        "binding_target 0 binding=b0 element=e0 position=0 property=10 kind=filter backdrop_blur",
        "binding_target 1 binding=b0 element=e0 position=1 property=11 kind=flight_key",
    ] {
        assert!(dump.contains(expected), "missing {expected:?} in:\n{dump}");
    }

    // Streamed FNV-1a PlanName must match hashing the dump bytes directly.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in dump.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    assert_eq!(tables.name().0, hash);
}
