//! The view's second half in the plan: regions and their arms, animator and
//! script inputs, and engine events. A plan using each loads and dumps; the
//! loader refuses a region of the wrong shape, a component that instances
//! itself, nesting one past `MAX_VIEW_DEPTH`, a fixed view past
//! `MAX_INSTANCES`, and two writers of one target (two bindings, a binding
//! and an input, two inputs, two engine events); each body kind they add
//! is refused at its row when it brings in `now` to misuse it; a value
//! handed ahead reads the item and its index in a `for` and no parameter
//! outside one; the rows saying which objects sit beneath which arm are
//! checked one by one and against the arms and regions they describe; and
//! the check against
//! animations, which needs the scene pool, refuses a binding the pool says
//! an animation keys, asked of a stand-in.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_plan::limits::{MAX_ARMS, MAX_PLAN_SIZE, MAX_VIEW_DEPTH};
use primer_plan::{
    Arm, ArmFill, ArmId, ArmPropFill, Builder, ComponentId, Does, Emitter, HandedId, LoadError, Malformed, ObjectArmRow, ObjectId, Plan,
    Presentation, Problem, Provides, RegionKind, Rows, Table, Tables, TypeId, check_animated,
};

fn malformed(tables: Tables) -> Malformed {
    match Plan::load(tables, &Provides::nothing()) {
        Err(LoadError::Malformed(m)) => m,
        other => panic!("expected a malformed plan, got {other:?}"),
    }
}

fn expect(m: &Malformed, table: Table, row: u32, field: &str, problem: Problem) {
    assert_eq!((m.table, m.row, m.field, m.problem), (table, row, field, problem), "{m}");
}

/// A `Screen` with a boolean prop `open` and a list prop `items` (numbers),
/// and a `Card` with a number prop `value`; nothing under the screen yet.
struct Base {
    b: Builder,
    screen: ComponentId,
    card: ComponentId,
    panel: ObjectId,
    list: ObjectId,
    knob: ObjectId,
}

fn fresh() -> Base {
    let mut b = Builder::new("app", "regions", 1);
    let boolean = b.boolean();
    let num = b.number();
    let numbers = b.list(num);
    let card = b.component("Card");
    b.value_prop(card, "value", num);
    let screen = b.component("Screen");
    b.value_prop(screen, "open", boolean);
    b.value_prop(screen, "items", numbers);
    let [panel, list, knob] = ["panel", "list", "knob"].map(|name| b.object(screen, name));
    let route = b.route("screen", screen, Presentation::Sheet);
    b.fill_value(route, 0, |e| {
        e.boolean(true);
    })
    .fill_value(route, 1, |e| {
        e.list(0);
    });
    Base {
        b,
        screen,
        card,
        panel,
        list,
        knob,
    }
}

/// The base with an `if` on `open` holding a `Card` showing 1, a `for` over
/// `items` keyed by the item holding a `Card` showing its item, an animator
/// input and an engine event.
fn whole() -> Base {
    let mut base = fresh();
    let Base {
        b,
        screen,
        card,
        panel,
        list,
        knob,
    } = &mut base;
    let num = b.number();
    b.region(
        *screen,
        RegionKind::If,
        *panel,
        |e| {
            e.prop(0);
        },
        &[Arm::Component(*card, &[ArmFill::Value(&|e| {
            e.number(1.0);
        })])],
    );
    b.for_each(
        *screen,
        *list,
        num,
        |e| {
            e.prop(1);
        },
        |e| {
            e.param(0);
        },
        Arm::Component(*card, &[ArmFill::Value(&|e| {
            e.param(0);
        })]),
    );
    b.input(*screen, *knob, "level", num, |e| {
        e.number(0.5);
    });
    let toggle = b.component_action(*screen, "noop", &[], |_| {});
    b.engine_event(*screen, *knob, "finished", &[], Does::Action(toggle), &[]);
    base
}

#[test]
fn a_plan_with_regions_inputs_and_engine_events_loads_and_dumps() {
    let plan = Plan::load(whole().b.finish(), &Provides::nothing()).unwrap();
    let t = plan.tables();
    assert_eq!((t.regions.len(), t.arms.len(), t.arm_props.len()), (2, 2, 2));
    assert_eq!((t.inputs.len(), t.engine_events.len()), (1, 1));
    let text = plan.tables().dump();
    for line in ["region ", "arm ", "arm_prop ", "input ", "engine_event "] {
        assert!(text.contains(line), "{line}: {text}");
    }
    // The `for` names its item type, and the `if` has none.
    let number = t.types.iter().position(|ty| *ty == primer_plan::TypeKind::Number).unwrap();
    let region = |kind: &str| text.lines().find(|line| line.contains(&format!("kind={kind} "))).unwrap();
    assert!(region("for").contains(&format!(" item=t{number} ")), "{text}");
    assert!(region("if").contains(" item=none "), "{text}");
    // A plan without view rows dumps no view lines.
    let plain = Plan::load(fresh().b.finish(), &Provides::nothing()).unwrap();
    assert!(!plain.tables().dump().contains("component_view"));
}

#[test]
fn a_region_of_the_wrong_shape_is_refused() {
    // A key on an `if`.
    let mut t = whole().b.finish();
    t.regions[0].key = t.regions[1].key;
    expect(&malformed(t), Table::Regions, 0, "key", Problem::WrongKind);
    // A `for` without one.
    let mut t = whole().b.finish();
    t.regions[1].key = None;
    expect(&malformed(t), Table::Regions, 1, "key", Problem::WrongKind);
    // A `for` with no item type, an item type on an `if`, and one that is
    // no type of the plan.
    let mut t = whole().b.finish();
    t.regions[1].item = None;
    expect(&malformed(t), Table::Regions, 1, "item", Problem::WrongKind);
    let mut t = whole().b.finish();
    t.regions[0].item = t.regions[1].item;
    expect(&malformed(t), Table::Regions, 0, "item", Problem::WrongKind);
    let mut t = whole().b.finish();
    t.regions[1].item = Some(TypeId(u32::try_from(t.types.len()).unwrap()));
    expect(&malformed(t), Table::Regions, 1, "item", Problem::OutOfRange);
    // An `if` that keeps its state, and a hidden form that resets.
    let mut t = whole().b.finish();
    t.regions[0].reset = false;
    expect(&malformed(t), Table::Regions, 0, "reset", Problem::WrongKind);
    let mut t = whole().b.finish();
    t.regions[0].kind = RegionKind::Hidden;
    expect(&malformed(t), Table::Regions, 0, "reset", Problem::WrongKind);
    // An `if` with three arms.
    let mut base = fresh();
    let panel = base.panel;
    base.b.region(
        base.screen,
        RegionKind::If,
        panel,
        |e| {
            e.boolean(true);
        },
        &[Arm::Object(panel), Arm::Object(panel), Arm::Object(panel)],
    );
    expect(&malformed(base.b.finish()), Table::Regions, 0, "arms", Problem::WrongCount);
    // A `match` with `MAX_ARMS` arms loads; one more is refused.
    // Each arm shows an object of its own, held by the screen's root: an
    // object sits beneath one arm at most.
    for (count, refused) in [(MAX_ARMS, false), (MAX_ARMS + 1, true)] {
        let mut base = fresh();
        let screen = base.screen;
        let arms: Vec<Arm> = (0..count).map(|i| Arm::Object(base.b.object(screen, &format!("side{i}")))).collect();
        base.b.region(
            base.screen,
            RegionKind::Match,
            ObjectId(0),
            |e| {
                e.number(0.0);
            },
            &arms,
        );
        let loaded = Plan::load(base.b.finish(), &Provides::nothing());
        match (loaded, refused) {
            (Ok(_), false) => {}
            (Err(LoadError::Malformed(m)), true) => expect(&m, Table::Regions, 0, "arms", Problem::TooLarge),
            (other, _) => panic!("{count} arms: {other:?}"),
        }
    }
    // A `for` whose row is an object.
    let mut base = fresh();
    let (list, screen) = (base.list, base.screen);
    let num = base.b.number();
    base.b.for_each(
        screen,
        list,
        num,
        |e| {
            e.prop(1);
        },
        |e| {
            e.param(0);
        },
        Arm::Object(list),
    );
    expect(&malformed(base.b.finish()), Table::Regions, 0, "arms", Problem::WrongKind);
    // An arm whose fills do not match its component's props.
    let mut base = fresh();
    let (panel, screen, card) = (base.panel, base.screen, base.card);
    base.b.region(
        screen,
        RegionKind::If,
        panel,
        |e| {
            e.prop(0);
        },
        &[Arm::Component(card, &[])],
    );
    expect(&malformed(base.b.finish()), Table::Arms, 0, "props", Problem::WrongCount);
    // An arm fill that reads a row's item outside a `for`.
    let mut base = fresh();
    let (panel, screen, card) = (base.panel, base.screen, base.card);
    base.b.region(
        screen,
        RegionKind::If,
        panel,
        |e| {
            e.prop(0);
        },
        &[Arm::Component(card, &[ArmFill::Value(&|e| {
            e.param(0);
        })])],
    );
    let m = malformed(base.b.finish());
    assert_eq!((m.table, m.row), (Table::ArmProps, 0), "{m}");
}

/// Components `C0` to `C(count - 1)`, each `Ck` holding `C(k + 1)` under an
/// `if`; `C0` presented.
fn chain(count: usize) -> Tables {
    let mut b = Builder::new("app", "chain", 1);
    let components: Vec<ComponentId> = (0..count).map(|k| b.component(&format!("C{k}"))).collect();
    let inners: Vec<ObjectId> = components.iter().map(|c| b.object(*c, "inner")).collect();
    for k in 0..count.saturating_sub(1) {
        b.region(
            components[k],
            RegionKind::If,
            inners[k],
            |e| {
                e.boolean(true);
            },
            &[Arm::Component(components[k + 1], &[])],
        );
    }
    b.route("top", components[0], Presentation::Sheet);
    b.finish()
}

#[test]
fn nesting_is_bounded_and_never_recursive() {
    let deepest = MAX_VIEW_DEPTH as usize + 1;
    Plan::load(chain(deepest), &Provides::nothing()).unwrap();
    expect(&malformed(chain(deepest + 1)), Table::Components, 0, "regions", Problem::TooDeep);

    // A component that instances itself, and two that instance each other.
    let mut b = Builder::new("app", "loop", 1);
    let c = b.component("Loop");
    let inner = b.object(c, "inner");
    b.region(
        c,
        RegionKind::If,
        inner,
        |e| {
            e.boolean(true);
        },
        &[Arm::Component(c, &[])],
    );
    expect(&malformed(b.finish()), Table::Arms, 0, "component", Problem::Recursive);
    let mut b = Builder::new("app", "loop", 1);
    let a = b.component("A");
    let c = b.component("B");
    let [ia, ic] = [b.object(a, "inner"), b.object(c, "inner")];
    b.region(
        a,
        RegionKind::Hidden,
        ia,
        |e| {
            e.boolean(true);
        },
        &[Arm::Component(c, &[])],
    );
    b.region(
        c,
        RegionKind::Hidden,
        ic,
        |e| {
            e.boolean(true);
        },
        &[Arm::Component(a, &[])],
    );
    expect(&malformed(b.finish()), Table::Arms, 1, "component", Problem::Recursive);

    // Hidden arms all count: `Mid` holds 64 regions of two `Leaf`s (128
    // instances); `Top` holding 64 regions of two `Mid`s would hold far past
    // `MAX_INSTANCES`.
    let wide = |b: &mut Builder, holder: ComponentId, held: ComponentId| {
        let objects: Vec<ObjectId> = (0..64).map(|k| b.object(holder, &format!("o{k}"))).collect();
        for object in objects {
            b.region(
                holder,
                RegionKind::Hidden,
                object,
                |e| {
                    e.boolean(true);
                },
                &[Arm::Component(held, &[]), Arm::Component(held, &[])],
            );
        }
    };
    let mut b = Builder::new("app", "wide", 1);
    let leaf = b.component("Leaf");
    let mid = b.component("Mid");
    wide(&mut b, mid, leaf);
    Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let mut b = Builder::new("app", "wide", 1);
    let leaf = b.component("Leaf");
    let mid = b.component("Mid");
    let top = b.component("Top");
    wide(&mut b, mid, leaf);
    wide(&mut b, top, mid);
    expect(&malformed(b.finish()), Table::Components, 2, "regions", Problem::TooLarge);
}

/// A `Screen` using a `Button` under `panel`, its `press(n)` filled with
/// `does` of the screen handing `values` ahead. The button has an action
/// prop `press(n: number)`; the screen a value prop `open`, an action prop
/// `done(n: number)` its route fills with a root action, own actions
/// `add(by: number, n: number)` and `tag(by: number, n: text)` storing its
/// own `count`. A `Screen` action is `Does::Action(0)` (`add`) or `(1)`
/// (`tag`); its props are `Does::Prop(0)` (`open`) and `(1)` (`done`).
fn used(does: Does, values: &[&dyn Fn(&mut Emitter)]) -> Tables {
    let mut b = Builder::new("app", "uses", 1);
    let boolean = b.boolean();
    let num = b.number();
    let text = b.text();
    let button = b.component("Button");
    let press = b.action_prop(button, "press", &[("n", num)]);
    let tap = b.component_action(button, "tap", &[], |e| {
        e.number(1.0);
        e.call_prop(press, 1);
    });
    let face = b.object(button, "face");
    b.on(button, face, "tap", &[], Does::Action(tap), &[]);
    let screen = b.component("Screen");
    b.value_prop(screen, "open", boolean);
    let done = b.action_prop(screen, "done", &[("n", num)]);
    let count = b.own_slot(screen, "count", num, |e| {
        e.number(0.0);
    });
    b.component_action(screen, "add", &[("by", num), ("n", num)], |e| {
        e.param(0).param(1).add().store_own(count);
    });
    b.component_action(screen, "tag", &[("by", num), ("n", text)], |e| {
        e.param(0).store_own(count);
    });
    let panel = b.object(screen, "panel");
    let finish = b.action("finish", &[("n", num)], &[], |_| {});
    let route = b.route("screen", screen, Presentation::Sheet);
    b.fill_value(route, 0, |e| {
        e.boolean(true);
    });
    b.fill_action(route, done, finish, &[]);
    b.use_of(screen, panel, Arm::Component(button, &[ArmFill::Action(does, values)]));
    b.finish()
}

fn one(e: &mut Emitter) {
    e.number(1.0);
}

#[test]
fn a_use_and_its_action_fill_load_and_dump() {
    // The screen's own action, handed one value; and its action prop,
    // handed none.
    for (does, values) in [(Does::Action(0), &[&one as &dyn Fn(&mut Emitter)][..]), (Does::Prop(1), &[][..])] {
        let plan = Plan::load(used(does, values), &Provides::nothing()).unwrap();
        let t = plan.tables();
        assert_eq!(t.regions[0].kind, RegionKind::Use);
        assert_eq!((t.regions[0].subject, t.regions[0].reset), (None, false));
        assert_eq!(t.handed.len(), values.len());
        let text = t.dump();
        assert!(text.contains("subject=none"), "{text}");
        assert!(text.contains("does "), "{text}");
    }
}

#[test]
fn a_use_of_the_wrong_shape_is_refused() {
    let good = || used(Does::Action(0), &[&one]);
    // A use whose arm is not a component.
    let mut t = good();
    t.arms[0].shows = primer_plan::Shows::Object(ObjectId(0));
    expect(&malformed(t), Table::Regions, 0, "arms", Problem::WrongKind);
    // A use with a subject; an `if` without one.
    let mut t = good();
    t.regions[0].subject = Some(t.handed[0].body);
    expect(&malformed(t), Table::Regions, 0, "subject", Problem::WrongKind);
    let mut t = whole().b.finish();
    t.regions[0].subject = None;
    expect(&malformed(t), Table::Regions, 0, "subject", Problem::WrongKind);
    // A use that resets.
    let mut t = good();
    t.regions[0].reset = true;
    expect(&malformed(t), Table::Regions, 0, "reset", Problem::WrongKind);
    // A use with two arms.
    let mut t = good();
    t.arms.push(t.arms[0].clone());
    t.regions[0].arms = Rows::new(0, 2);
    expect(&malformed(t), Table::Regions, 0, "arms", Problem::WrongCount);
}

#[test]
fn an_action_fill_names_an_action_of_the_instance_above_with_its_values() {
    // An action the instance above does not have: past its own actions, past
    // its props, and a value prop.
    expect(&malformed(used(Does::Action(2), &[&one])), Table::ArmProps, 0, "does", Problem::OutOfRange);
    expect(&malformed(used(Does::Prop(2), &[])), Table::ArmProps, 0, "does", Problem::OutOfRange);
    expect(&malformed(used(Does::Prop(0), &[])), Table::ArmProps, 0, "does", Problem::WrongKind);
    // Too few or too many values for what it does.
    expect(&malformed(used(Does::Action(0), &[])), Table::ArmProps, 0, "values", Problem::WrongCount);
    expect(&malformed(used(Does::Action(0), &[&one, &one])), Table::ArmProps, 0, "values", Problem::WrongCount);
    expect(&malformed(used(Does::Prop(1), &[&one])), Table::ArmProps, 0, "values", Problem::WrongCount);
    // What the child hands is not of the type what it does takes: `tag`'s
    // last parameter is text, `press` hands a number.
    expect(&malformed(used(Does::Action(1), &[&one])), Table::ArmProps, 0, "does", Problem::WrongKind);
    // A value for an action prop.
    let mut t = used(Does::Action(0), &[&one]);
    t.arm_props[0].fill = ArmPropFill::Value(t.handed[0].body);
    expect(&malformed(t), Table::ArmProps, 0, "fill", Problem::WrongKind);
    // Values out of range, and a value row its fill does not own.
    let mut t = used(Does::Action(0), &[&one]);
    t.arm_props[0].fill = ArmPropFill::Action {
        does: Does::Action(0),
        values: Rows::<HandedId>::new(1, 1),
    };
    expect(&malformed(t), Table::ArmProps, 0, "values", Problem::OutOfRange);
    let mut t = used(Does::Action(0), &[&one]);
    t.handed.push(t.handed[0].clone());
    expect(&malformed(t), Table::Handed, 1, "fill", Problem::NotOwned);
}

/// A `Paywall` with a list prop `plans` (texts) and an own action
/// `choose(name: text, place: number)`, holding a `Card` whose action prop
/// `pick()` is filled with `choose` and `values` handed ahead: under a `for`
/// over `plans` keyed by the item when `in_for`, under a use otherwise.
fn picked(in_for: bool, values: &[&dyn Fn(&mut Emitter)]) -> Tables {
    let mut b = Builder::new("app", "picked", 1);
    let num = b.number();
    let text = b.text();
    let texts = b.list(text);
    let card = b.component("Card");
    b.action_prop(card, "pick", &[]);
    let paywall = b.component("Paywall");
    let plans = b.value_prop(paywall, "plans", texts);
    let chosen = b.own_slot(paywall, "chosen", text, |e| {
        e.text("");
    });
    let choose = b.component_action(paywall, "choose", &[("name", text), ("place", num)], |e| {
        e.param(0).store_own(chosen);
    });
    let cards = b.object(paywall, "cards");
    let route = b.route("paywall", paywall, Presentation::Sheet);
    b.fill_value(route, plans, |e| {
        e.list(0);
    });
    let fills = [ArmFill::Action(Does::Action(choose), values)];
    let arm = Arm::Component(card, &fills);
    if in_for {
        b.for_each(
            paywall,
            cards,
            text,
            |e| {
                e.prop(plans);
            },
            |e| {
                e.param(0);
            },
            arm,
        );
    } else {
        b.use_of(paywall, cards, arm);
    }
    b.finish()
}

fn item(e: &mut Emitter) {
    e.param(0);
}

fn index(e: &mut Emitter) {
    e.param(1);
}

fn third(e: &mut Emitter) {
    e.param(2);
}

#[test]
fn a_value_handed_ahead_in_a_for_reads_the_item_and_its_index_and_nothing_else_does() {
    // In a `for`: the item and its index load.
    let plan = Plan::load(picked(true, &[&item, &index]), &Provides::nothing()).unwrap();
    assert_eq!(plan.tables().handed.len(), 2);
    // Outside a `for` there is no item.
    expect(&malformed(picked(false, &[&item, &index])), Table::Handed, 0, "body", Problem::ReadNotAllowed);
    // In a `for`, no third parameter.
    expect(&malformed(picked(true, &[&item, &third])), Table::Handed, 1, "body", Problem::ReadNotAllowed);
}

/// Components `C0` to `C(count - 1)`, each `Ck` using `C(k + 1)`; `C0`
/// presented.
fn used_chain(count: usize) -> Tables {
    let mut b = Builder::new("app", "chain", 1);
    let components: Vec<ComponentId> = (0..count).map(|k| b.component(&format!("C{k}"))).collect();
    let inners: Vec<ObjectId> = components.iter().map(|c| b.object(*c, "inner")).collect();
    for k in 0..count.saturating_sub(1) {
        b.use_of(components[k], inners[k], Arm::Component(components[k + 1], &[]));
    }
    b.route("top", components[0], Presentation::Sheet);
    b.finish()
}

#[test]
fn nesting_counts_uses() {
    // Depth: a chain of uses as deep as the limit loads; one more is refused.
    let deepest = MAX_VIEW_DEPTH as usize + 1;
    Plan::load(used_chain(deepest), &Provides::nothing()).unwrap();
    expect(&malformed(used_chain(deepest + 1)), Table::Components, 0, "regions", Problem::TooDeep);
    // A component that uses itself.
    let mut b = Builder::new("app", "loop", 1);
    let c = b.component("Loop");
    let inner = b.object(c, "inner");
    b.use_of(c, inner, Arm::Component(c, &[]));
    expect(&malformed(b.finish()), Table::Arms, 0, "component", Problem::Recursive);
    // Instances: `Mid` uses 64 `Leaf`s and `Top` 64 `Mid`s, 64 * 65 past
    // `MAX_INSTANCES`; with 63 `Mid`s, 63 * 65 = 4095 fits.
    let wide = |b: &mut Builder, holder: ComponentId, held: ComponentId, count: usize| {
        let objects: Vec<ObjectId> = (0..count).map(|k| b.object(holder, &format!("o{k}"))).collect();
        for object in objects {
            b.use_of(holder, object, Arm::Component(held, &[]));
        }
    };
    for (mids, refused) in [(63, false), (64, true)] {
        let mut b = Builder::new("app", "wide", 1);
        let leaf = b.component("Leaf");
        let mid = b.component("Mid");
        let top = b.component("Top");
        wide(&mut b, mid, leaf, 64);
        wide(&mut b, top, mid, mids);
        match (Plan::load(b.finish(), &Provides::nothing()), refused) {
            (Ok(_), false) => {}
            (Err(LoadError::Malformed(m)), true) => expect(&m, Table::Components, 2, "regions", Problem::TooLarge),
            (other, _) => panic!("{mids}: {other:?}"),
        }
    }
}

#[test]
fn two_writers_of_one_target_are_refused() {
    // A binding and an input on one object and key.
    let mut base = fresh();
    let (screen, knob) = (base.screen, base.knob);
    let num = base.b.number();
    base.b.bind(screen, knob, "level", |e| {
        e.number(1.0);
    });
    base.b.input(screen, knob, "level", num, |e| {
        e.number(1.0);
    });
    expect(&malformed(base.b.finish()), Table::Inputs, 0, "input", Problem::SameTarget);
    // Two inputs.
    let mut base = fresh();
    let (screen, knob) = (base.screen, base.knob);
    let num = base.b.number();
    for _ in 0..2 {
        base.b.input(screen, knob, "level", num, |e| {
            e.number(1.0);
        });
    }
    expect(&malformed(base.b.finish()), Table::Inputs, 1, "input", Problem::SameTarget);
    // Two engine events.
    let mut base = fresh();
    let (screen, knob) = (base.screen, base.knob);
    let noop = base.b.component_action(screen, "noop", &[], |_| {});
    for _ in 0..2 {
        base.b.engine_event(screen, knob, "finished", &[], Does::Action(noop), &[]);
    }
    expect(&malformed(base.b.finish()), Table::EngineEvents, 1, "event", Problem::SameTarget);
    // Other targets load: another input name, another object, another event.
    let mut base = fresh();
    let (screen, knob, panel) = (base.screen, base.knob, base.panel);
    let num = base.b.number();
    base.b.bind(screen, knob, "level", |e| {
        e.number(1.0);
    });
    base.b.input(screen, knob, "speed", num, |e| {
        e.number(1.0);
    });
    base.b.input(screen, panel, "level", num, |e| {
        e.number(1.0);
    });
    let noop = base.b.component_action(screen, "noop", &[], |_| {});
    base.b.engine_event(screen, knob, "finished", &[], Does::Action(noop), &[]);
    base.b.engine_event(screen, knob, "resized", &[], Does::Action(noop), &[]);
    Plan::load(base.b.finish(), &Provides::nothing()).unwrap();
}

#[test]
fn a_binding_an_animation_keys_is_refused_by_whoever_holds_the_pool() {
    let mut base = fresh();
    let (screen, knob) = (base.screen, base.knob);
    base.b.bind(screen, knob, "x", |e| {
        e.number(1.0);
    });
    base.b.bind(screen, knob, "opacity", |e| {
        e.number(1.0);
    });
    let plan = Plan::load(base.b.finish(), &Provides::nothing()).unwrap();
    // The stand-in pool keys `opacity` of `knob` on `Screen`.
    let mut asked = Vec::new();
    let refused = check_animated(&plan, |component, object, key| {
        asked.push(key.to_owned());
        component == screen && object == knob && key == "opacity"
    });
    expect(&refused.unwrap_err(), Table::Bindings, 1, "key", Problem::Animated);
    assert_eq!(asked, ["x", "opacity"]);
    // A pool that keys nothing the plan binds.
    assert!(check_animated(&plan, |_, _, key| key == "rotation").is_ok());
}

/// `if false { now == now } else false`: a comparison of two times worked
/// out from `now`, which the machine trips on, behind a branch a new record
/// never takes.
fn misuse(e: &mut primer_plan::Emitter) {
    e.if_else(
        |e| {
            e.boolean(false);
        },
        |e| {
            e.now().now().equal();
        },
        |e| {
            e.boolean(false);
        },
    );
}

/// Every body kind the regions add is in the one list of bodies, read once
/// when it runs (a snapshot), and none may read `now` (a read of what is
/// known), so no value in one carries a mark for the time check to follow:
/// a body that brings `now` in to misuse it is refused at load, at its own
/// row and field, before anything could trip the machine's time rule.
#[test]
fn each_view_body_that_misuses_time_is_refused() {
    // A region's subject.
    let mut base = fresh();
    base.b.region(base.screen, RegionKind::If, base.panel, misuse, &[Arm::Component(base.card, &[ArmFill::Value(&|e| {
        e.number(1.0);
    })])]);
    expect(&malformed(base.b.finish()), Table::Regions, 0, "subject", Problem::ReadNotAllowed);

    // A `for`'s key.
    let mut base = fresh();
    let num = base.b.number();
    base.b.for_each(
        base.screen,
        base.list,
        num,
        |e| {
            e.prop(1);
        },
        misuse,
        Arm::Component(base.card, &[ArmFill::Value(&|e| {
            e.param(0);
        })]),
    );
    expect(&malformed(base.b.finish()), Table::Regions, 0, "key", Problem::ReadNotAllowed);

    // The value an arm gives a prop.
    let mut base = fresh();
    let boolean_b = base.b.boolean();
    let flag = base.b.component("Flag");
    base.b.value_prop(flag, "on", boolean_b);
    base.b.region(
        base.screen,
        RegionKind::If,
        base.panel,
        |e| {
            e.prop(0);
        },
        &[Arm::Component(flag, &[ArmFill::Value(&misuse)])],
    );
    expect(&malformed(base.b.finish()), Table::ArmProps, 0, "value", Problem::ReadNotAllowed);

    // An input's value.
    let mut base = fresh();
    let boolean_i = base.b.boolean();
    base.b.input(base.screen, base.knob, "on", boolean_i, misuse);
    expect(&malformed(base.b.finish()), Table::Inputs, 0, "value", Problem::ReadNotAllowed);

    // An engine event's argument.
    let mut base = fresh();
    let boolean_e = base.b.boolean();
    let take = base.b.component_action(base.screen, "take", &[("on", boolean_e)], |_| {});
    base.b.engine_event(base.screen, base.knob, "finished", &[], Does::Action(take), &[&misuse]);
    expect(&malformed(base.b.finish()), Table::EventArguments, 0, "body", Problem::ReadNotAllowed);
}

/// The screen with an `if` on `open`, held by its root, whose arms show the
/// objects `shown` and `other`; the knob sits beneath the first arm and
/// has a binding. The card has an `if` of its own, and the screen a `for`
/// over `items`. Returns the plan's tables and the screen's first arm.
fn beneath() -> (Tables, ComponentId, ObjectId, ObjectId, ArmId) {
    let Base {
        mut b,
        screen,
        card,
        list,
        knob,
        ..
    } = fresh();
    let num = b.number();
    let face = b.object(card, "face");
    b.region(
        card,
        RegionKind::If,
        ObjectId(0),
        |e| {
            e.boolean(true);
        },
        &[Arm::Object(face)],
    );
    let [shown, other] = ["shown", "other"].map(|name| b.object(screen, name));
    let region = b.region(
        screen,
        RegionKind::If,
        ObjectId(0),
        |e| {
            e.prop(0);
        },
        &[Arm::Object(shown), Arm::Object(other)],
    );
    let first = b.arm_of(region, 0).unwrap();
    b.under(screen, knob, first);
    b.bind(screen, knob, "opacity", |e| {
        e.number(1.0);
    });
    b.for_each(
        screen,
        list,
        num,
        |e| {
            e.prop(1);
        },
        |e| {
            e.param(0);
        },
        Arm::Component(card, &[ArmFill::Value(&|e| {
            e.param(0);
        })]),
    );
    (b.finish(), screen, shown, knob, first)
}

/// Where the row for `object` of `component` is.
fn row_of(t: &Tables, component: ComponentId, object: ObjectId) -> u32 {
    let at = t.object_arms.iter().position(|one| (one.component, one.object) == (component, object)).unwrap();
    u32::try_from(at).unwrap()
}

#[test]
fn the_rows_beneath_arms_load_and_dump() {
    let (t, screen, shown, knob, first) = beneath();
    let plan = Plan::load(t, &Provides::nothing()).unwrap();
    let t = plan.tables();
    // The card's side, then the screen's two sides and the knob, in order.
    let rows: Vec<_> = t.object_arms.iter().map(|one| (one.component, one.object)).collect();
    let mut sorted = rows.clone();
    sorted.sort();
    assert_eq!((rows.len(), &rows), (4, &sorted));
    assert_eq!(t.object_arms[row_of(t, screen, knob) as usize].arm, first);
    assert_eq!(t.object_arms[row_of(t, screen, shown) as usize].arm, first);
    let text = t.dump();
    let line = format!("component=c{} object=o{} arm=m{}", screen.0, knob.0, first.0);
    assert!(text.lines().any(|l| l.starts_with("object_arm ") && l.ends_with(&line)), "{text}");
    // The knob's binding is beneath the screen's `if`, its first arm; the
    // `for` is beneath nothing.
    let binding = plan.binding_under(primer_plan::BindingId(0)).unwrap();
    assert_eq!((binding.region, binding.arm), (0, 0));
    let screen_regions = t.components[screen.0 as usize].regions;
    assert!(plan.region_under(primer_plan::RegionId(screen_regions.start + 1)).is_none());
}

#[test]
fn a_bad_row_beneath_an_arm_is_refused() {
    let (base, screen, shown, knob, first) = beneath();
    let knob_row = row_of(&base, screen, knob);
    let set = |change: &dyn Fn(&mut ObjectArmRow)| {
        let mut t = base.clone();
        change(&mut t.object_arms[knob_row as usize]);
        malformed(t)
    };
    // A component, an object or an arm that is not there.
    expect(&set(&|one| one.component = ComponentId(9)), Table::ObjectArms, knob_row, "component", Problem::OutOfRange);
    expect(&set(&|one| one.object = ObjectId(99)), Table::ObjectArms, knob_row, "object", Problem::OutOfRange);
    expect(&set(&|one| one.arm = ArmId(99)), Table::ObjectArms, knob_row, "arm", Problem::OutOfRange);
    // An arm of the card's `if`, or the screen's `for`.
    let card_arm = base.regions.iter().position(|r| r.component != screen).map(|r| base.regions[r].arms.start).unwrap();
    expect(&set(&|one| one.arm = ArmId(card_arm)), Table::ObjectArms, knob_row, "arm", Problem::NotOwned);
    let for_arm = base.regions.iter().find(|r| r.kind == RegionKind::For).unwrap().arms.start;
    expect(&set(&|one| one.arm = ArmId(for_arm)), Table::ObjectArms, knob_row, "arm", Problem::WrongKind);
    // Two rows for one object, and rows out of order.
    let shown_row = row_of(&base, screen, shown);
    let mut t = base.clone();
    t.object_arms[knob_row as usize].object = shown;
    let later = knob_row.max(shown_row);
    expect(&malformed(t), Table::ObjectArms, later, "object", Problem::Duplicate);
    let mut t = base.clone();
    t.object_arms.swap(knob_row as usize, shown_row as usize);
    expect(&malformed(t), Table::ObjectArms, later, "object", Problem::OutOfOrder);
    // An object an arm shows with no row, or a row naming the other arm.
    let side = base.arms.iter().position(|arm| arm.shows == primer_plan::Shows::Object(shown)).unwrap();
    let side = u32::try_from(side).unwrap();
    let mut t = base.clone();
    t.object_arms.remove(shown_row as usize);
    expect(&malformed(t), Table::Arms, side, "shows", Problem::WrongKind);
    let mut t = base.clone();
    t.object_arms[shown_row as usize].arm = ArmId(first.0 + 1);
    expect(&malformed(t), Table::Arms, side, "shows", Problem::WrongKind);
    // Rows past the plan's size.
    let mut t = base.clone();
    let last = *t.object_arms.last().unwrap();
    t.object_arms.resize(MAX_PLAN_SIZE as usize + 1, last);
    let m = malformed(t);
    assert_eq!((m.table, m.field, m.problem), (Table::ObjectArms, "size", Problem::TooLarge), "{m}");
}

#[test]
fn a_region_held_beneath_an_arm_comes_after_it_and_is_never_a_use() {
    let Base { mut b, screen, card, panel, .. } = fresh();
    let region = b.region(
        screen,
        RegionKind::If,
        ObjectId(0),
        |e| {
            e.prop(0);
        },
        &[Arm::Object(panel)],
    );
    let arm = b.arm_of(region, 0).unwrap();
    // A use held beneath an arm.
    let inner = b.object(screen, "inner");
    b.under(screen, inner, arm);
    b.use_of(screen, inner, Arm::Component(card, &[ArmFill::Value(&one)]));
    let t = b.finish();
    let used = t.components[screen.0 as usize].regions.start + 1;
    expect(&malformed(t), Table::Regions, used, "object", Problem::WrongKind);
    // A `for` held beneath the arm of a region after it.
    let Base {
        mut b,
        screen,
        card,
        panel,
        list,
        ..
    } = fresh();
    let num = b.number();
    b.for_each(
        screen,
        list,
        num,
        |e| {
            e.prop(1);
        },
        |e| {
            e.param(0);
        },
        Arm::Component(card, &[ArmFill::Value(&|e| {
            e.param(0);
        })]),
    );
    let region = b.region(
        screen,
        RegionKind::If,
        ObjectId(0),
        |e| {
            e.prop(0);
        },
        &[Arm::Object(panel)],
    );
    let arm = b.arm_of(region, 0).unwrap();
    b.under(screen, list, arm);
    let t = b.finish();
    let first = t.components[screen.0 as usize].regions.start;
    expect(&malformed(t), Table::Regions, first, "object", Problem::WrongKind);
    // A region held by the object its own arm shows.
    let Base { mut b, screen, panel, .. } = fresh();
    b.region(
        screen,
        RegionKind::If,
        panel,
        |e| {
            e.prop(0);
        },
        &[Arm::Object(panel)],
    );
    let t = b.finish();
    let own = t.components[screen.0 as usize].regions.start;
    expect(&malformed(t), Table::Regions, own, "object", Problem::WrongKind);
}
