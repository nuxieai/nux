//! The view's tables: a component's props, own slots, own actions and
//! bindings, what each route gives its props, and the handlers that run an
//! own action or call an action prop.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_plan::limits::{MAX_ARGUMENTS, MAX_BINDINGS, MAX_COMPONENT_ACTIONS, MAX_COMPONENT_SLOTS, MAX_PROPS};
use primer_plan::{
    BindingId, Builder, ComponentId, DeriveId, Does, EnvField, LoadError, Malformed, ObjectId, Plan, Presentation, Problem,
    PropRow, PropType, Provides, Read, RoutePropId, Rows, SlotId, StrId, Table, Tables, Value,
};

/// A root slot `count` with a derive `double`; a component `Card` with a
/// number prop `total` (filled with `count + double`), an action prop
/// `bump(by)` (filled with the root's `add(1, by)`), an own slot `open`, an
/// own action `toggle`, and two bindings on its `heading`.
fn view() -> Builder {
    let mut b = Builder::new("app", "view", 1);
    let num = b.number();
    let boolean = b.boolean();
    let count = b.slot("count", num, |e| {
        e.number(0.0);
    });
    let double = b.derive("double", num, |e| {
        e.slot(count).number(2.0).multiply();
    });
    let card = b.component("Card");
    let total = b.value_prop(card, "total", num);
    let bump = b.action_prop(card, "bump", &[("by", num)]);
    b.own_slot(card, "open", boolean, |e| {
        e.boolean(false);
    });
    let toggle = b.component_action(card, "toggle", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let heading = b.object(card, "heading");
    b.bind(card, heading, "text", |e| {
        e.prop(0);
    });
    b.bind(card, heading, "visible", |e| {
        e.own(0);
    });
    let add = b.action("add", &[("step", num), ("by", num)], &[count], |e| {
        e.slot(count).param(0).add().param(1).add().store(count);
    });
    let route = b.route("card", card, Presentation::Push);
    b.fill_value(route, total, |e| {
        e.slot(count).derive(double).add();
    });
    b.fill_action(route, bump, add, &[Value::number(1.0).unwrap()]);
    b.on(card, heading, "tap", &[], Does::Action(toggle), &[]);
    b.on(card, heading, "press", &[("by", num)], Does::Prop(bump), &[&|e| {
        e.param(0);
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
fn a_component_with_props_slots_actions_and_bindings_loads_and_dumps() {
    let plan = Plan::load(view().finish(), &Provides::nothing()).unwrap();
    let dump = plan.dump();
    for line in [
        "component 0 name=s",
        "prop 0 component=c0 name=s",
        "prop 1 component=c0 name=s",
        "component_slot 0 component=c0 name=s",
        "component_action 0 component=c0 name=s",
        "binding 0 component=c0 object=o1 key=s",
        "binding 1 component=c0 object=o1 key=s",
        "route_prop 0 route=p0 fill=value ",
        "route_prop 1 route=p0 fill=action a0 leading=0+1",
        "handler 0 component=c0 object=o1 event=s",
    ] {
        assert!(dump.lines().any(|l| l.starts_with(line)), "no {line:?} in\n{dump}");
    }
    assert!(dump.contains("does=action 0") && dump.contains("does=prop 1"), "{dump}");
    assert!(dump.contains("objects=2 root=o0"), "{dump}");
}

#[test]
fn the_loader_works_out_what_each_binding_and_value_prop_reads() {
    let plan = Plan::load(view().finish(), &Provides::nothing()).unwrap();
    assert_eq!(plan.binding_reads(BindingId(0)), &[Read::Prop(0)]);
    assert_eq!(plan.binding_reads(BindingId(1)), &[Read::Own(0)]);
    assert_eq!(plan.prop_reads(RoutePropId(0)), &[Read::Slot(SlotId(0)), Read::Derive(DeriveId(0))]);
    assert_eq!(plan.prop_reads(RoutePropId(1)), &[] as &[Read]);
    assert_eq!(plan.derive_reads(DeriveId(0)), &[Read::Slot(SlotId(0))]);
}

#[test]
fn view_rows_pointing_past_their_ranges_are_refused() {
    let mut t = view().finish();
    t.components[0].root = ObjectId(2);
    expect(&malformed(t), Table::Components, 0, "root", None, Problem::OutOfRange);

    let mut t = view().finish();
    t.bindings[0].object = ObjectId(2);
    expect(&malformed(t), Table::Bindings, 0, "object", None, Problem::OutOfRange);

    let mut t = view().finish();
    t.props.push(PropRow {
        component: ComponentId(3),
        name: StrId(0),
        ty: PropType::Value(primer_plan::TypeId(0)),
    });
    expect(&malformed(t), Table::Props, 2, "component", None, Problem::OutOfRange);

    let mut t = view().finish();
    t.components[0].bindings = Rows::new(0, 3);
    expect(&malformed(t), Table::Components, 0, "bindings", None, Problem::OutOfRange);

    // A prop outside its component's range.
    let mut t = view().finish();
    t.components[0].props = Rows::new(0, 1);
    expect(&malformed(t), Table::Props, 1, "component", None, Problem::NotOwned);

    // A range holding another component's row.
    let mut b = view();
    let other = b.component("Other");
    b.value_prop(other, "x", primer_plan::TypeId(0));
    let mut t = b.finish();
    t.components[0].props = Rows::new(0, 3);
    expect(&malformed(t), Table::Components, 0, "rows", None, Problem::NotOwned);

    // A route gives every prop of its component a row.
    let mut t = view().finish();
    t.routes[0].props = Rows::new(0, 1);
    expect(&malformed(t), Table::Routes, 0, "props", None, Problem::WrongCount);

    let mut t = view().finish();
    t.handlers[0].does = Does::Prop(0);
    expect(&malformed(t), Table::Handlers, 0, "does", None, Problem::WrongKind);
}

#[test]
fn a_route_fills_a_prop_with_its_own_kind_and_an_action_prop_with_a_fitting_action() {
    let mut t = view().finish();
    t.route_props.swap(0, 1);
    t.route_props[0].route = primer_plan::RouteId(0);
    expect(&malformed(t), Table::RouteProps, 0, "fill", None, Problem::WrongKind);

    // The root action needs the constants and then the prop's arguments.
    let with = |leading: &[Value], params: &dyn Fn(&mut Builder) -> Vec<primer_plan::TypeId>| {
        let mut b = view();
        let types = params(&mut b);
        let named: Vec<(String, primer_plan::TypeId)> =
            types.iter().enumerate().map(|(i, ty)| (format!("p{i}"), *ty)).collect();
        let named: Vec<(&str, primer_plan::TypeId)> = named.iter().map(|(n, ty)| (n.as_str(), *ty)).collect();
        let other = b.action("other", &named, &[], |_| {});
        let route = b.route("again", ComponentId(0), Presentation::Sheet);
        b.fill_value(route, 0, |e| {
            e.number(1.0);
        });
        b.fill_action(route, 1, other, leading);
        b.finish()
    };
    let one = [Value::number(1.0).unwrap()];
    assert!(Plan::load(with(&one, &|b| vec![b.number(), b.number()]), &Provides::nothing()).is_ok());
    expect(&malformed(with(&[], &|b| vec![b.number(), b.number()])), Table::RouteProps, 3, "action", None, Problem::WrongCount);
    expect(
        &malformed(with(&[Value::Bool(true)], &|b| vec![b.number(), b.number()])),
        Table::RouteProps,
        3,
        "leading",
        None,
        Problem::WrongKind,
    );
    expect(&malformed(with(&one, &|b| vec![b.number(), b.boolean()])), Table::RouteProps, 3, "action", None, Problem::WrongKind);

    // An enum the prop's argument is and the enum the action's parameter
    // is hold the same values when they list the same words, in whatever
    // order each was written; a word more or a word changed is another
    // type.
    let picked = |prop: &[&str], param: &[&str]| {
        let mut b = view();
        let theirs = b.enumeration(prop);
        let mine = b.enumeration(param);
        let picker = b.component("Picker");
        let pick = b.action_prop(picker, "pick", &[("mood", theirs)]);
        let set = b.action("set", &[("mood", mine)], &[], |_| {});
        let route = b.route("picker", picker, Presentation::Sheet);
        b.fill_action(route, pick, set, &[]);
        b.finish()
    };
    assert!(Plan::load(picked(&["calm", "busy"], &["calm", "busy"]), &Provides::nothing()).is_ok());
    assert!(Plan::load(picked(&["calm", "busy"], &["busy", "calm"]), &Provides::nothing()).is_ok());
    expect(&malformed(picked(&["calm", "busy"], &["calm", "sleep"])), Table::RouteProps, 2, "action", None, Problem::WrongKind);
    expect(&malformed(picked(&["calm", "busy"], &["calm", "busy", "sleep"])), Table::RouteProps, 2, "action", None, Problem::WrongKind);

    // A map keyed by an enum is a record in the text order of its words, so
    // two such maps share a layout only when their enums hold the same
    // words. An enum that lists a word twice holds as many rows as one of
    // two words while holding one word: were it loaded, a map keyed by
    // `a, a` would pass for one keyed by `a, b` and its second field would
    // be read as `b`. The loader refuses the repeated word before any two
    // enums are compared: the prop's enum is the first written, its rows
    // the first in `enum_values`, so the repeat is that table's row 1.
    let keyed = |prop: &[&str], param: &[&str]| {
        let mut b = view();
        let num = b.number();
        let theirs = b.enumeration(prop);
        let mine = b.enumeration(param);
        let their_map = b.ty(primer_plan::TypeKind::Map { key: theirs, value: num });
        let my_map = b.ty(primer_plan::TypeKind::Map { key: mine, value: num });
        let picker = b.component("Picker");
        let pick = b.action_prop(picker, "pick", &[("scores", their_map)]);
        let set = b.action("set", &[("scores", my_map)], &[], |_| {});
        let route = b.route("picker", picker, Presentation::Sheet);
        b.fill_action(route, pick, set, &[]);
        b.finish()
    };
    assert!(Plan::load(keyed(&["a", "b"], &["b", "a"]), &Provides::nothing()).is_ok());
    expect(&malformed(keyed(&["a", "a"], &["a", "b"])), Table::EnumValues, 1, "name", None, Problem::Duplicate);
    expect(&malformed(keyed(&["a", "b"], &["a", "a"])), Table::EnumValues, 3, "name", None, Problem::Duplicate);

    // A route that gives a prop nothing is refused.
    let mut b = view();
    b.route("bare", ComponentId(0), Presentation::Sheet);
    let m = malformed(b.finish());
    assert_eq!(m.table, Table::RouteProps, "{m}");
}

/// The view plan with one more binding on `heading`.
fn binding(value: impl FnOnce(&mut primer_plan::Emitter)) -> Tables {
    let mut b = view();
    b.bind(ComponentId(0), ObjectId(1), "extra", value);
    b.finish()
}

#[test]
fn a_binding_reads_only_its_components_slots_and_value_props_and_does_nothing() {
    expect(
        &malformed(binding(|e| {
            e.slot(SlotId(0));
        })),
        Table::Bindings,
        2,
        "value",
        Some(0),
        Problem::ReadNotAllowed,
    );
    expect(
        &malformed(binding(|e| {
            e.prop(1);
        })),
        Table::Bindings,
        2,
        "value",
        Some(0),
        Problem::WrongKind,
    );
    expect(
        &malformed(binding(|e| {
            e.own(1);
        })),
        Table::Bindings,
        2,
        "value",
        Some(0),
        Problem::OutOfRange,
    );
    expect(
        &malformed(binding(|e| {
            e.boolean(true).store_own(0);
            e.number(1.0);
        })),
        Table::Bindings,
        2,
        "value",
        Some(1),
        Problem::StoreNotAllowed,
    );
    expect(
        &malformed(binding(|e| {
            e.number(1.0).call_prop(1, 1);
            e.none();
        })),
        Table::Bindings,
        2,
        "value",
        Some(2),
        Problem::RequestNotAllowed,
    );
    expect(
        &malformed(binding(|e| {
            e.now();
        })),
        Table::Bindings,
        2,
        "value",
        Some(0),
        Problem::ReadNotAllowed,
    );
    // An every-frame binding is checked the same way.
    let mut b = view();
    b.bind_every_frame(ComponentId(0), ObjectId(1), "spin", |e| {
        e.slot(SlotId(0));
    });
    expect(&malformed(b.finish()), Table::Bindings, 2, "value", Some(0), Problem::ReadNotAllowed);
}

#[test]
fn only_a_binding_reads_the_environment_and_lists_each_field_it_reads() {
    let plan = Plan::load(
        binding(|e| {
            e.env(EnvField::InsetTop).env(EnvField::TextSize).add();
        }),
        &Provides::nothing(),
    )
    .unwrap();
    assert_eq!(plan.binding_reads(BindingId(2)), &[Read::Env(EnvField::TextSize), Read::Env(EnvField::InsetTop)]);
    assert!(plan.dump().contains("env inset-top"), "{}", plan.dump());

    // Root logic: a slot's start, a derive, an action. Each may run on the
    // server, where there is no environment.
    let mut b = view();
    let boolean = b.boolean();
    b.slot("lit", boolean, |e| {
        e.env(EnvField::Dark);
    });
    expect(&malformed(b.finish()), Table::Slots, 1, "start", Some(0), Problem::ReadNotAllowed);
    let mut b = view();
    let num = b.number();
    b.derive("wide", num, |e| {
        e.number(1.0).env(EnvField::Width).add();
    });
    expect(&malformed(b.finish()), Table::Derives, 1, "body", Some(1), Problem::ReadNotAllowed);
    let mut b = view();
    b.action("look", &[], &[SlotId(0)], |e| {
        e.env(EnvField::Height).store(SlotId(0));
    });
    expect(&malformed(b.finish()), Table::Actions, 1, "body", Some(0), Problem::ReadNotAllowed);

    // An own slot's start does not read the environment; a component action
    // runs on the client and may read the environment (e.g. `env(platform)`,
    // `env(width)`), while still refusing root slots.
    let mut b = view();
    let boolean = b.boolean();
    b.own_slot(ComponentId(0), "lit", boolean, |e| {
        e.env(EnvField::Dark);
    });
    expect(&malformed(b.finish()), Table::ComponentSlots, 1, "start", Some(0), Problem::ReadNotAllowed);
    let mut b = view();
    b.component_action(ComponentId(0), "look", &[], |e| {
        e.env(EnvField::Dark).store_own(0);
    });
    assert!(Plan::load(b.finish(), &Provides::nothing()).is_ok());
    // Reading a root slot inside a component action is still refused at its index.
    let mut b = view();
    b.component_action(ComponentId(0), "look", &[], |e| {
        e.env(EnvField::Dark).slot(SlotId(0)).equal().store_own(0);
    });
    expect(&malformed(b.finish()), Table::ComponentActions, 1, "body", Some(1), Problem::ReadNotAllowed);
}

#[test]
fn an_own_slot_starts_from_props_and_constants_only() {
    let mut b = view();
    let num = b.number();
    b.own_slot(ComponentId(0), "from_total", num, |e| {
        e.prop(0);
    });
    assert!(Plan::load(b.finish(), &Provides::nothing()).is_ok());
    let mut b = view();
    let boolean = b.boolean();
    b.own_slot(ComponentId(0), "copy", boolean, |e| {
        e.own(0);
    });
    expect(&malformed(b.finish()), Table::ComponentSlots, 1, "start", Some(0), Problem::ReadNotAllowed);
}

/// The view plan with one more own action of `Card`.
fn own_action(body: impl FnOnce(&mut primer_plan::Emitter)) -> Tables {
    let mut b = view();
    b.component_action(ComponentId(0), "more", &[], body);
    b.finish()
}

#[test]
fn an_own_action_writes_its_own_slots_and_reaches_the_root_only_through_an_action_prop() {
    assert!(
        Plan::load(
            own_action(|e| {
                e.number(2.0).call_prop(1, 1);
                e.boolean(true).store_own(0);
            }),
            &Provides::nothing()
        )
        .is_ok()
    );
    expect(
        &malformed(own_action(|e| {
            let l = e.local();
            e.slot(SlotId(0));
            e.set_local(l);
        })),
        Table::ComponentActions,
        1,
        "body",
        Some(0),
        Problem::ReadNotAllowed,
    );
    expect(
        &malformed(own_action(|e| {
            e.number(1.0).store(SlotId(0));
        })),
        Table::ComponentActions,
        1,
        "body",
        Some(1),
        Problem::StoreNotAllowed,
    );
    expect(
        &malformed(own_action(|e| {
            e.go(primer_plan::RouteId(0), false);
        })),
        Table::ComponentActions,
        1,
        "body",
        Some(0),
        Problem::RequestNotAllowed,
    );
    expect(
        &malformed(own_action(|e| {
            e.number(1.0).call_prop(0, 1);
        })),
        Table::ComponentActions,
        1,
        "body",
        Some(2),
        Problem::WrongKind,
    );
    expect(
        &malformed(own_action(|e| {
            e.boolean(true).store_own(4);
        })),
        Table::ComponentActions,
        1,
        "body",
        Some(1),
        Problem::OutOfRange,
    );
}

#[test]
fn root_code_never_reads_or_writes_a_component() {
    let mut b = view();
    b.action("peek", &[], &[], |e| {
        let l = e.local();
        e.own(0);
        e.set_local(l);
    });
    let m = malformed(b.finish());
    assert_eq!((m.table, m.field, m.at, m.problem), (Table::Actions, "body", Some(0), Problem::ReadNotAllowed), "{m}");

    let mut b = view();
    let route = b.route("again", ComponentId(0), Presentation::Sheet);
    b.fill_value(route, 0, |e| {
        e.prop(0);
    });
    b.fill_action(route, 1, primer_plan::ActionId(0), &[Value::number(1.0).unwrap()]);
    expect(&malformed(b.finish()), Table::RouteProps, 2, "value", Some(0), Problem::ReadNotAllowed);

    let mut b = view();
    let route = b.route("again", ComponentId(0), Presentation::Sheet);
    b.fill_value(route, 0, |e| {
        e.param(0);
    });
    b.fill_action(route, 1, primer_plan::ActionId(0), &[Value::number(1.0).unwrap()]);
    expect(&malformed(b.finish()), Table::RouteProps, 2, "value", Some(0), Problem::ReadNotAllowed);
}

#[test]
fn a_handlers_arguments_read_the_component_and_the_event_but_not_the_root() {
    let mut b = view();
    let num = b.number();
    b.on(ComponentId(0), ObjectId(1), "more", &[], Does::Prop(1), &[&|e| {
        e.prop(0);
    }]);
    assert!(Plan::load(b.finish(), &Provides::nothing()).is_ok());
    let mut b = view();
    b.on(ComponentId(0), ObjectId(1), "more", &[("by", num)], Does::Prop(1), &[&|e| {
        e.slot(SlotId(0));
    }]);
    expect(&malformed(b.finish()), Table::Arguments, 1, "body", Some(0), Problem::ReadNotAllowed);
    let mut b = view();
    b.on(ComponentId(0), ObjectId(1), "more", &[], Does::Prop(1), &[&|e| {
        e.prop(1);
    }]);
    expect(&malformed(b.finish()), Table::Arguments, 1, "body", Some(0), Problem::WrongKind);
}

/// A plan of one component holding `n` rows of one kind.
fn many(n: u32, add: impl Fn(&mut Builder, ComponentId, primer_plan::TypeId)) -> Tables {
    let mut b = Builder::new("app", "many", 1);
    let num = b.number();
    let big = b.component("Big");
    for _ in 0..n {
        add(&mut b, big, num);
    }
    b.finish()
}

#[test]
fn each_component_bound_admits_its_limit_and_refuses_one_more() {
    let props = |b: &mut Builder, c: ComponentId, num: primer_plan::TypeId| {
        b.value_prop(c, "p", num);
    };
    let slots = |b: &mut Builder, c: ComponentId, num: primer_plan::TypeId| {
        b.own_slot(c, "s", num, |e| {
            e.number(0.0);
        });
    };
    let actions = |b: &mut Builder, c: ComponentId, _: primer_plan::TypeId| {
        b.component_action(c, "a", &[], |_| {});
    };
    // Each on its own property: two on one are refused.
    let key = std::cell::Cell::new(0u32);
    let bindings = |b: &mut Builder, c: ComponentId, _: primer_plan::TypeId| {
        key.set(key.get() + 1);
        b.bind(c, ObjectId(0), &format!("k{}", key.get()), |e| {
            e.number(1.0);
        });
    };
    let cases: [(&str, u32, &dyn Fn(&mut Builder, ComponentId, primer_plan::TypeId)); 4] = [
        ("props", MAX_PROPS, &props),
        ("slots", MAX_COMPONENT_SLOTS, &slots),
        ("actions", MAX_COMPONENT_ACTIONS, &actions),
        ("bindings", MAX_BINDINGS, &bindings),
    ];
    for (field, limit, add) in cases {
        key.set(0);
        assert!(Plan::load(many(limit, add), &Provides::nothing()).is_ok(), "{field}");
        key.set(0);
        expect(&malformed(many(limit + 1, add)), Table::Components, 0, field, None, Problem::TooLarge);
    }
}

/// One writer per property: two bindings of a component on the same
/// property of the same object are refused, whether they follow changes or
/// every frame, and whatever string row names the property. One handler per
/// event of an object: two handlers of a component for the same event kind
/// on the same object are refused. The same key on another object, another
/// key on the same object and the same object and key in another component
/// all load. A route's fills cannot repeat: it has one row per prop, by
/// position.
#[test]
fn two_rows_with_one_target_are_refused() {
    let card = ComponentId(0);
    let heading = ObjectId(1);
    let mut b = view();
    b.bind(card, heading, "text", |e| {
        e.number(1.0);
    });
    expect(&malformed(b.finish()), Table::Bindings, 2, "key", None, Problem::SameTarget);

    let mut b = view();
    b.bind_every_frame(card, heading, "visible", |e| {
        e.own(0);
    });
    expect(&malformed(b.finish()), Table::Bindings, 2, "key", None, Problem::SameTarget);

    // The same text under another string row.
    let mut t = view().finish();
    let mut again = t.bindings[0].clone();
    t.strings.push("text".to_owned());
    again.key = StrId(u32::try_from(t.strings.len() - 1).unwrap());
    t.bindings.push(again);
    t.components[0].bindings = Rows::new(0, 3);
    expect(&malformed(t), Table::Bindings, 2, "key", None, Problem::SameTarget);

    // A second `tap` on `heading`.
    let mut b = view();
    b.on(card, heading, "tap", &[], Does::Action(0), &[]);
    expect(&malformed(b.finish()), Table::Handlers, 2, "event", None, Problem::SameTarget);

    // Other targets load.
    let mut b = view();
    let other = b.object(card, "other");
    b.bind(card, other, "text", |e| {
        e.number(1.0);
    });
    b.bind(card, heading, "size", |e| {
        e.number(1.0);
    });
    b.on(card, other, "tap", &[], Does::Action(0), &[]);
    b.on(card, heading, "hold", &[], Does::Action(0), &[]);
    let second = b.component("Second");
    let its = b.object(second, "heading");
    assert_eq!(its, heading);
    b.bind(second, its, "text", |e| {
        e.number(1.0);
    });
    let toggle = b.component_action(second, "toggle", &[], |_| {});
    let _ = toggle;
    b.on(second, its, "tap", &[], Does::Action(0), &[]);
    Plan::load(b.finish(), &Provides::nothing()).unwrap();
}

/// A route's value fill passes the time check (a fill is read once, a
/// snapshot): `if flag { now == now } else false` compares two times worked
/// out from `now`, which the machine trips on, so the plan is refused at
/// load even though the branch is not taken over a new record.
#[test]
fn a_value_fill_that_misuses_time_is_refused() {
    let mut b = Builder::new("app", "fill", 1);
    let boolean = b.boolean();
    let flag = b.slot("flag", boolean, |e| {
        e.boolean(false);
    });
    let card = b.component("Card");
    let shown = b.value_prop(card, "shown", boolean);
    let route = b.route("card", card, Presentation::Push);
    b.fill_value(route, shown, |e| {
        e.if_else(
            |e| {
                e.slot(flag);
            },
            |e| {
                e.now().now().equal();
            },
            |e| {
                e.boolean(false);
            },
        );
    });
    let m = malformed(b.finish());
    assert_eq!((m.table, m.row, m.field, m.problem), (Table::RouteProps, 0, "value", Problem::TimeMisused), "{m}");
}

/// A handler or engine event of `count` arguments, doing an own action of
/// as many number parameters.
fn arguments(count: u32, engine: bool) -> Tables {
    let mut b = Builder::new("app", "arguments", 1);
    let num = b.number();
    let top = b.component("Top");
    let names: Vec<String> = (0..count).map(|i| format!("p{i}")).collect();
    let params: Vec<(&str, primer_plan::TypeId)> = names.iter().map(|name| (name.as_str(), num)).collect();
    let take = b.component_action(top, "take", &params, |_| {});
    let button = b.object(top, "button");
    let one = |e: &mut primer_plan::Emitter| {
        e.number(1.0);
    };
    let bodies: Vec<&dyn Fn(&mut primer_plan::Emitter)> = (0..count).map(|_| &one as &dyn Fn(&mut primer_plan::Emitter)).collect();
    if engine {
        b.engine_event(top, button, "ping", &[], Does::Action(take), &bodies);
    } else {
        b.on(top, button, "tap", &[], Does::Action(take), &bodies);
    }
    b.finish()
}

/// A handler and an engine event each give at most `MAX_ARGUMENTS`
/// arguments: one at the limit loads, one past it is refused.
#[test]
fn arguments_load_at_their_limit_and_are_refused_one_past() {
    for (engine, table) in [(false, Table::Handlers), (true, Table::EngineEvents)] {
        assert!(Plan::load(arguments(MAX_ARGUMENTS, engine), &Provides::nothing()).is_ok(), "{table:?}");
        expect(&malformed(arguments(MAX_ARGUMENTS + 1, engine)), table, 0, "arguments", None, Problem::TooLarge);
    }
}
