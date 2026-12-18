//! Content made with an instance (`ElementAt::Instance`): a fresh
//! instance's first batch creates every object of it and sets every
//! constant and binding, ids from the presented instance's counter in view
//! order; a carried instance keeps its ids and creates nothing; an instance
//! that ends while its engine occurrence lives on (a reset arm's) drops each
//! of its roots there; one whose occurrence ends with it (a removed row, a
//! popped page) sends nothing; and a binding outside made content that
//! targets it writes both the file's object and the made one.
//!
//! Oracle: the plan below, worked by hand: its elements' objects in row
//! order, the seats it names, and a counter that starts at 1.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use nux_machine::{CommandValue, Effect, Event, EventKind, Heard, Instance, Key, Moment, ObjectRef, Record, RecordId, Side, Step, StepResult, View, Write, load_plan, step};
use primer_plan::property::ValueKind;
use primer_plan::{
    Arm, ArmFill, Builder, Does, ElementAt, Emitter, EngineValue, EntryId, HandlerId, MadeObject, MadeTarget, ObjectId, Place, Plan, Presentation,
    Provides, RegionId, RegionKind, Seat, SiteTarget, Tables, Value,
};

/// The handlers of [`plan`], in order.
struct Handlers {
    /// Toggles `late`, the created arm seated after the instance's root.
    late: HandlerId,
    /// Toggles `early`, the created arm seated before it.
    early: HandlerId,
    /// Toggles the reset arm that shows a `Badge`.
    badge: HandlerId,
    relabel: HandlerId,
    retint: HandlerId,
    /// Leaves one row of the `for`.
    trim: HandlerId,
    /// Presents a second `Sheet`.
    again: HandlerId,
}

const ROOT: ObjectId = ObjectId(0);
const BEFORE: ObjectId = ObjectId(1);
/// The reset `if` that shows a `Badge`, the use of one, and the `for` of
/// them.
const SHOWN: RegionId = RegionId(2);
const USE: RegionId = RegionId(3);
const ROWS: RegionId = RegionId(4);

/// A `Sheet` with own slots `late` (false), `early` (false), `shown`
/// (false), `label` ("Hi"), `tint` (1) and `items` ([1, 2]), and an action
/// prop `more` its route fills with a root action that presents another.
///
/// In `root`, after `before`: element S made with each instance at order 1
/// (`sticker`, kind 1, with `words`, a text, under it), `r0` (`if late`,
/// created arm `late`) at order 2, `r1` (`if early`, created arm `early`)
/// at order 0. `words`'s text is bound to `label`; `before`'s `opacity` is
/// bound to `tint`, and so is `sticker`'s property 4, a made target of that
/// binding of the file's object. `r2` is `if shown` showing a `Badge`, `r3`
/// a use of one, and `r4` a `for` of one per item.
///
/// A `Badge` makes element B with each instance: `pip`, kind 1, first in
/// its root.
fn plan() -> (Plan, Handlers) {
    let mut b = Builder::new("app", "instance-made", 1);
    let boolean = b.boolean();
    let text = b.text();
    let number = b.number();
    let numbers = b.list(number);
    let sheet = b.component("Sheet");
    let badge = b.component("Badge");
    for name in ["late", "early", "shown"] {
        b.own_slot(sheet, name, boolean, |e| {
            e.boolean(false);
        });
    }
    b.own_slot(sheet, "label", text, |e| {
        e.text("Hi");
    });
    b.own_slot(sheet, "tint", number, |e| {
        e.number(1.0);
    });
    b.own_slot(sheet, "items", numbers, |e| {
        e.number(1.0).number(2.0).list(2);
    });
    let more = b.action_prop(sheet, "more", &[]);
    let toggle = |b: &mut Builder, name: &str, slot: u16| {
        b.component_action(sheet, name, &[], |e| {
            e.own(slot).not().store_own(slot);
        })
    };
    let late_action = toggle(&mut b, "late", 0);
    let early_action = toggle(&mut b, "early", 1);
    let shown_action = toggle(&mut b, "shown", 2);
    let relabel = b.component_action(sheet, "relabel", &[], |e| {
        e.text("Bye").store_own(3);
    });
    let retint = b.component_action(sheet, "retint", &[], |e| {
        e.number(0.5).store_own(4);
    });
    let trim = b.component_action(sheet, "trim", &[], |e| {
        e.number(1.0).list(1).store_own(5);
    });
    let names = ["before", "sticker", "words", "late", "early", "host", "slot", "list", "a", "b", "c", "d", "e", "f", "g"];
    let [before, sticker, words, late, early, host, slot, list, a, bb, c, d, e2, f, g] = names.map(|name| b.object(sheet, name));
    assert_eq!(before, BEFORE);
    let r0 = b.region(
        sheet,
        RegionKind::If,
        ROOT,
        |e| {
            e.own(0);
        },
        &[Arm::Created(late)],
    );
    b.seat(r0, Seat { after: Some(before), order: 2 });
    let r1 = b.region(
        sheet,
        RegionKind::If,
        ROOT,
        |e| {
            e.own(1);
        },
        &[Arm::Created(early)],
    );
    b.seat(r1, Seat { after: Some(before), order: 0 });
    let r2 = b.region(
        sheet,
        RegionKind::If,
        host,
        |e| {
            e.own(2);
        },
        &[Arm::Component(badge, &[])],
    );
    assert_eq!(r2, SHOWN);
    assert_eq!(b.use_of(sheet, slot, Arm::Component(badge, &[])), USE);
    let r4 = b.for_each(
        sheet,
        list,
        number,
        |e| {
            e.own(5);
        },
        |e| {
            e.param(0);
        },
        Arm::Component(badge, &[]),
    );
    assert_eq!(r4, ROWS);
    let hello = b.string("Hello");
    let s = b.element(
        sheet,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: Some(before), order: 1 } },
        &[
            MadeObject { kind: 1, parent: None, object: Some(sticker), constants: &[(4, EngineValue::Number(1.5))] },
            MadeObject { kind: 134, parent: Some(0), object: Some(words), constants: &[(268, EngineValue::Text(hello))] },
        ],
    );
    b.element(sheet, ElementAt::Arm(b.arm_of(r1, 0).unwrap()), &[MadeObject { kind: 1, parent: None, object: Some(early), constants: &[] }]);
    b.element(sheet, ElementAt::Arm(b.arm_of(r0, 0).unwrap()), &[MadeObject { kind: 1, parent: None, object: Some(late), constants: &[] }]);
    b.element(
        badge,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 1, parent: None, object: None, constants: &[(4, EngineValue::Number(2.0))] }],
    );
    b.bind_made(sheet, words, "text", &[MadeTarget { element: s, position: 1, property: 268, kind: ValueKind::Text }], |e| {
        e.own(3);
    });
    b.bind(sheet, before, "opacity", |e| {
        e.own(4);
    });
    assert!(b.made_targets(sheet, before, "opacity", &[MadeTarget { element: s, position: 0, property: 4, kind: ValueKind::Number }]));
    let handlers = Handlers {
        late: b.on(sheet, a, "tap", &[], Does::Action(late_action), &[]),
        early: b.on(sheet, bb, "tap", &[], Does::Action(early_action), &[]),
        badge: b.on(sheet, c, "tap", &[], Does::Action(shown_action), &[]),
        relabel: b.on(sheet, d, "tap", &[], Does::Action(relabel), &[]),
        retint: b.on(sheet, e2, "tap", &[], Does::Action(retint), &[]),
        trim: b.on(sheet, f, "tap", &[], Does::Action(trim), &[]),
        again: b.on(sheet, g, "tap", &[], Does::Prop(more), &[]),
    };
    let route = b.route("sheet", sheet, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let again = b.action("again", &[], &[], |e| {
        e.go(route, false);
    });
    b.fill_action(route, more, again, &[]);
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    (load_plan(b.finish(), &Provides::nothing()).expect("the plan loads"), handlers)
}

struct Run {
    plan: Plan,
    record: Record,
    view: View,
    now: i64,
}

impl Run {
    fn started() -> (Run, Handlers, Vec<Effect>) {
        let (plan, handlers) = plan();
        let record = Record::new(&plan, RecordId(1)).unwrap();
        let mut run = Run { plan, record, view: View::default(), now: 1_000 };
        let effects = run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
        (run, handlers, effects)
    }

    fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
        let event = Event { now: Moment(self.now), side: Side::Client, plan: self.plan.name(), generation: self.record.generation(), kind };
        self.now += 1_000;
        let StepResult { record, view, effects } = step(&self.plan, self.record.clone(), self.view.clone(), event);
        self.record = record;
        self.view = view;
        effects
    }

    fn top(&self) -> Instance {
        self.record.presented().last().unwrap().instance
    }

    fn tap(&mut self, handler: HandlerId) -> Vec<Effect> {
        let instance = self.top();
        self.deliver(EventKind::Scene { instance, path: vec![], heard: Heard::Handler(handler), values: vec![] })
    }

    fn said(&self, effects: &[Effect]) -> Vec<String> {
        said(self.plan.tables(), effects)
    }

    /// What a tap on `handler`'s object writes, as [`said`] says it.
    fn tapped(&mut self, handler: HandlerId) -> Vec<String> {
        let effects = self.tap(handler);
        self.said(&effects)
    }
}

/// A path as text: `@r3.0` for an arm or a use, `@r4#2` for a row.
fn at(path: &[Step]) -> String {
    path.iter()
        .map(|step| match &step.key {
            Key::Arm(arm) => format!("@r{}.{arm} ", step.region.0),
            Key::Row(Value::Number(n)) => format!("@r{}#{} ", step.region.0, n.get()),
            Key::Row(other) => format!("@r{}#{other:?} ", step.region.0),
        })
        .collect()
}

/// The writes of every `scene` effect, as text: `create 1 kind 1 in root
/// after before`, `set 2 268 "Hello"`, `put before opacity 1`, `drop 1`,
/// each after the path it names.
fn said(t: &Tables, effects: &[Effect]) -> Vec<String> {
    let object = |object: &ObjectRef| match object {
        ObjectRef::File(ROOT) => "root".to_owned(),
        ObjectRef::File(BEFORE) => "before".to_owned(),
        ObjectRef::File(other) => format!("file {}", other.0),
        ObjectRef::Id(id) => id.to_string(),
    };
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Scene { writes, .. } => Some(writes),
            _ => None,
        })
        .flatten()
        .map(|write| {
            let said = match write {
                Write::Hide { region, arm, .. } => format!("hide r{} a{arm}", region.0),
                Write::Reset { region, arm, .. } => format!("reset r{} a{arm}", region.0),
                Write::Show { region, arm, .. } => format!("show r{} a{arm}", region.0),
                Write::Mount { region, key: Value::Number(n), .. } => format!("mount r{} {}", region.0, n.get()),
                Write::Remove { region, key: Value::Number(n), .. } => format!("remove r{} {}", region.0, n.get()),
                Write::Create { id, kind, parent, after, .. } => {
                    let parent = parent.as_ref().map_or_else(|| "none".to_owned(), object);
                    let after = after.as_ref().map_or_else(|| "first".to_owned(), |after| format!("after {}", object(after)));
                    format!("create {id} kind {kind} in {parent} {after}")
                }
                Write::MoveId { id, parent, after, .. } => {
                    let parent = object(parent);
                    let after = after.as_ref().map_or_else(|| "first".to_owned(), |after| format!("after {}", object(after)));
                    format!("move {id} in {parent} {after}")
                }
                Write::SetId { id, property, value, .. } => {
                    let value = match value {
                        CommandValue::Number(n) => format!("{n}"),
                        CommandValue::Text(text) => format!("{text:?}"),
                        other => format!("{other:?}"),
                    };
                    format!("set {id} {property} {value}")
                }
                Write::Set { object: on, key, value, .. } => {
                    let value = match value {
                        Value::Number(n) => format!("{}", n.get()),
                        other => format!("{other:?}"),
                    };
                    format!("put {} {} {value}", object(&ObjectRef::File(*on)), t.string(*key).unwrap())
                }
                Write::Drop { id, exit: None, .. } => format!("drop {id}"),
                Write::Drop { id, exit: Some(exit), .. } => format!("drop {id} exit {} {:?}", exit.definition, exit.targets),
                Write::Sleep { root, asleep, motions, .. } => {
                    let state = if *asleep { "sleep" } else { "wake" };
                    if motions.is_empty() {
                        format!("{state} {}", object(root))
                    } else {
                        format!("{state} {} motions {:?}", object(root), motions)
                    }
                }
                Write::Fire { object: on, trigger, .. } => {
                    format!("fire {} {}", object(&ObjectRef::File(*on)), t.string(*trigger).unwrap())
                }
                Write::FireId { id, trigger, .. } => {
                    format!("fire_id {id} {}", t.string(*trigger).unwrap())
                }
                other => panic!("{other:?}"),
            };
            format!("{}{said}", at(write.at()))
        })
        .collect()
}

fn creates(effects: &[Effect]) -> Vec<u64> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Scene { writes, .. } => Some(writes),
            _ => None,
        })
        .flatten()
        .filter_map(|write| match write {
            Write::Create { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

#[test]
fn a_fresh_instance_makes_its_content_in_its_first_batch_with_rising_ids() {
    let (run, _, effects) = Run::started();
    assert_eq!(effects.iter().filter(|effect| matches!(effect, Effect::Scene { .. })).count(), 1);
    assert_eq!(
        run.said(&effects),
        [
            "mount r4 1",
            "mount r4 2",
            // The page's own content, then the use's, then each row's.
            "create 1 kind 1 in root after before",
            "create 2 kind 134 in 1 first",
            "@r3.0 create 3 kind 1 in root first",
            "@r4#1 create 4 kind 1 in root first",
            "@r4#2 create 5 kind 1 in root first",
            // Every constant, then every binding's value.
            "set 1 4 1.5",
            "set 2 268 \"Hello\"",
            "set 2 268 \"Hi\"",
            "set 1 4 1",
            "@r3.0 set 3 4 2",
            "@r4#1 set 4 4 2",
            "@r4#2 set 5 4 2",
            "put before opacity 1",
        ]
    );
    let ids = creates(&effects);
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "{ids:?}");
    let view = run.view.of(run.top()).unwrap();
    assert_eq!(view.next_id, 6);
    assert_eq!(view.state.as_ref().unwrap().made_with, Some(1));
}

#[test]
fn a_binding_writes_the_files_object_and_its_made_targets() {
    let (mut run, h, _) = Run::started();
    // A made object's binding writes it by its id alone.
    assert_eq!(run.tapped(h.relabel), ["set 2 268 \"Bye\""]);
    // The file's object's binding writes it, and the made object that
    // follows it.
    assert_eq!(run.tapped(h.retint), ["set 1 4 0.5", "put before opacity 0.5"]);
    // Nothing is made again.
    let state = run.view.of(run.top()).unwrap().state.clone().unwrap();
    assert_eq!(state.made_with, Some(1));
}

#[test]
fn made_content_sits_among_created_arms_by_seat_on_both_sides() {
    let (mut run, h, _) = Run::started();
    // `late`, seated after the instance's root: after its first object.
    assert_eq!(run.tapped(h.late), ["create 6 kind 1 in root after 1"]);
    // `early`, seated before it: after the seat's own sibling.
    assert_eq!(run.tapped(h.early), ["create 7 kind 1 in root after before"]);
    // Hidden, `late` drops alone; the instance's content stays.
    assert_eq!(run.tapped(h.late), ["drop 6"]);
    assert_eq!(run.tapped(h.late), ["create 8 kind 1 in root after 1"]);
}

#[test]
fn a_reset_arms_instance_drops_what_it_made_each_time_it_ends() {
    let (mut run, h, _) = Run::started();
    let mut last = 5;
    for _ in 0..10 {
        let id = last + 1;
        assert_eq!(run.tapped(h.badge), ["show r2 a0", format!("@r2.0 create {id} kind 1 in root first").as_str(), format!("@r2.0 set {id} 4 2").as_str()]);
        assert_eq!(run.tapped(h.badge), ["hide r2 a0", "reset r2 a0", format!("@r2.0 drop {id}").as_str()]);
        last = id;
    }
}

#[test]
fn a_removed_row_and_a_popped_page_send_no_drop() {
    let (mut run, h, _) = Run::started();
    assert_eq!(run.tapped(h.trim), ["remove r4 2"]);
    let instance = run.top();
    let effects = run.deliver(EventKind::Closed { instance });
    assert!(run.said(&effects).iter().all(|write| !write.contains("drop")), "{effects:?}");
}

#[test]
fn a_carried_instance_keeps_its_ids_and_the_use_it_left_makes_its_own() {
    let (mut run, h, _) = Run::started();
    let first = run.top();
    let effects = run.tap(h.again);
    let second = run.top();
    assert_ne!(first, second);
    // The second page makes its own content from its own counter.
    let said = run.said(&effects);
    assert!(said.contains(&"create 1 kind 1 in root after before".to_owned()), "{said:?}");
    assert!(said.contains(&"@r3.0 create 3 kind 1 in root first".to_owned()), "{said:?}");
    let path = vec![Step { region: USE, key: Key::Arm(0) }];
    let effects = run.deliver(EventKind::Carried { into: second, into_path: path.clone(), from: first, from_path: path.clone() });
    let writes: Vec<(Instance, String)> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Scene { instance, .. } => Some(run.said(core::slice::from_ref(effect)).into_iter().map(move |said| (*instance, said))),
            _ => None,
        })
        .flatten()
        .collect();
    // Where it went, nothing is made again; where it came from, the use
    // starts again and makes its content from that page's counter.
    assert!(writes.iter().all(|(instance, said)| *instance == first || !said.contains("create")), "{writes:?}");
    assert!(writes.contains(&(first, "@r3.0 create 6 kind 1 in root first".to_owned())), "{writes:?}");
    let carried = run.view.of(second).unwrap();
    let node = carried.nested.iter().find(|node| node.step == path[0]).unwrap();
    assert_eq!(node.state.made_with, Some(3));
    // Its ids stay its own: the counter it went into gives none of them.
    assert!(carried.next_id >= 6, "{}", carried.next_id);
}

#[test]
fn a_view_whose_made_content_does_not_fit_is_built_again() {
    let (run, _, _) = Run::started();
    let top = run.top();
    let at = run.view.instances.iter().position(|one| one.instance == top).unwrap();
    // Worked out, with no content made: started again from nothing.
    let mut none = run.view.clone();
    none.instances[at].state.as_mut().unwrap().made_with = None;
    assert_eq!(nux_machine::settle(&run.plan, &run.record, none).instances[at].state, None);
    // Made with ids the counter has not given.
    let mut past = run.view.clone();
    past.instances[at].state.as_mut().unwrap().made_with = Some(5);
    assert_eq!(nux_machine::settle(&run.plan, &run.record, past).instances[at].state, None);
    // A row whose content names id 0, which the counter never gives.
    let mut row = run.view.clone();
    let node = row.instances[at].nested.iter_mut().find(|node| node.step.region == ROWS).unwrap();
    node.state.made_with = Some(0);
    assert_eq!(nux_machine::settle(&run.plan, &run.record, row).instances[at].state, None);
    // As it was: kept.
    assert_eq!(nux_machine::settle(&run.plan, &run.record, run.view.clone()), run.view);
}

/// Start a hand-built plan with one client `go` entry and return the runner
/// and initial effects.
fn start_plan(plan: Plan) -> (Run, Vec<Effect>) {
    let record = Record::new(&plan, RecordId(1)).unwrap();
    let mut run = Run { plan, record, view: View::default(), now: 1_000 };
    let effects = run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    (run, effects)
}

#[test]
fn a_placed_use_between_static_siblings_and_two_uses_in_one_holder() {
    let mut b = Builder::new("app", "placed-two", 1);
    let text = b.text();
    let badge = b.component("Badge");
    b.value_prop(badge, "label", text);
    b.own_slot(badge, "extra", text, |e| {
        e.text("");
    });
    let retitle = b.component_action(badge, "retitle", &[], |e| {
        e.text("Tapped").store_own(0);
    });
    let [b_box, b_text] = ["box", "text"].map(|name| b.object(badge, name));
    let b_el = b.element(
        badge,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 1, parent: None, object: Some(b_box), constants: &[(4, EngineValue::Number(1.0))] },
            MadeObject { kind: 134, parent: Some(0), object: Some(b_text), constants: &[] },
        ],
    );
    b.bind_made(badge, b_text, "text", &[MadeTarget { element: b_el, position: 1, property: 268, kind: ValueKind::Text }], |e| {
        e.prop(0).own(0).concat();
    });
    let badge_tap = b.on(badge, b_box, "tap", &[], Does::Action(retitle), &[]);

    let page = b.component("Page");
    let [before, holder, after_sib] = ["before", "holder", "after"].map(|name| b.object(page, name));
    let _ = after_sib;
    // Two placed uses seated between `before` and `after_sib` in `holder`.
    let u1 = b.use_of(
        page,
        holder,
        Arm::Placed(
            badge,
            &[primer_plan::ArmFill::Value(&|e| {
                e.text("One");
            })],
        ),
    );
    b.seat(u1, Seat { after: Some(before), order: 0 });
    let u2 = b.use_of(
        page,
        holder,
        Arm::Placed(
            badge,
            &[primer_plan::ArmFill::Value(&|e| {
                e.text("Two");
            })],
        ),
    );
    b.seat(u2, Seat { after: Some(before), order: 1 });
    // A placed use between two static made siblings in `ROOT`.
    b.element(
        page,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 1, parent: None, object: None, constants: &[] }],
    );
    let u3 = b.use_of(
        page,
        ROOT,
        Arm::Placed(
            badge,
            &[primer_plan::ArmFill::Value(&|e| {
                e.text("Mid");
            })],
        ),
    );
    b.seat(u3, Seat { after: None, order: 1 });
    b.element(
        page,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 2 } },
        &[MadeObject { kind: 1, parent: None, object: None, constants: &[] }],
    );
    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (mut run, effects) = start_plan(plan);
    assert_eq!(
        run.said(&effects),
        [
            // Page's own made siblings in ROOT (ids 1, 2).
            "create 1 kind 1 in root first",
            "create 2 kind 1 in root after 1",
            // First placed use in holder (after `before`), ids 3, 4, at path [].
            "create 3 kind 1 in file 2 after before",
            "create 4 kind 134 in 3 first",
            // Second placed use in holder (after first use's root 3), ids 5, 6, at path [].
            "create 5 kind 1 in file 2 after 3",
            "create 6 kind 134 in 5 first",
            // Third placed use in ROOT between 1 and 2 (after 1), ids 7, 8, at path [].
            "create 7 kind 1 in root after 1",
            "create 8 kind 134 in 7 first",
            // Constants and bindings, all carrying the owning artboard's path [].
            "set 3 4 1",
            "set 4 268 \"One\"",
            "set 5 4 1",
            "set 6 268 \"Two\"",
            "set 7 4 1",
            "set 8 268 \"Mid\"",
        ]
    );
    // Events still name the placed instance by its own logical path.
    let instance = run.top();
    let effects = run.deliver(EventKind::Scene {
        instance,
        path: vec![Step { region: u1, key: Key::Arm(0) }],
        heard: Heard::Handler(badge_tap),
        values: vec![],
    });
    assert_eq!(run.said(&effects), ["set 4 268 \"OneTapped\""]);
    // Settle keeps a valid view with placed instances and refuses bad ids.
    assert_eq!(nux_machine::settle(&run.plan, &run.record, run.view.clone()), run.view);
    let mut bad = run.view.clone();
    bad.instances[0].next_id = 5;
    assert_eq!(nux_machine::settle(&run.plan, &run.record, bad).instances[0].state, None);
    let mut bad_parent_made = run.view.clone();
    bad_parent_made.instances[0].state.as_mut().unwrap().made[0] = Some(3);
    assert_eq!(nux_machine::settle(&run.plan, &run.record, bad_parent_made).instances[0].state, None);
}

#[test]
fn a_placed_use_at_the_top_of_a_placed_component_spans_three_levels() {
    let mut b = Builder::new("app", "three-levels", 1);
    let leaf = b.component("Leaf");
    b.element(
        leaf,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 1, parent: None, object: None, constants: &[(4, EngineValue::Number(3.0))] }],
    );
    let mid = b.component("Mid");
    let u_leaf = b.use_of(mid, ROOT, Arm::Placed(leaf, &[]));
    b.seat(u_leaf, Seat { after: None, order: 0 });
    let pin = b.component("Pin");
    b.element(
        pin,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 2, parent: None, object: None, constants: &[] }],
    );
    let page = b.component("Page");
    let [before, holder] = ["before", "holder"].map(|name| b.object(page, name));
    let u_mid = b.use_of(page, holder, Arm::Placed(mid, &[]));
    b.seat(u_mid, Seat { after: Some(before), order: 0 });
    let u_pin = b.use_of(page, holder, Arm::Placed(pin, &[]));
    b.seat(u_pin, Seat { after: Some(before), order: 1 });
    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (run, effects) = start_plan(plan);
    // Leaf's root walks up through Mid to Page's holder after `before`;
    // Pin's root walks down through Mid into Leaf to sit after Leaf's root 1.
    assert_eq!(
        run.said(&effects),
        [
            "create 1 kind 1 in file 2 after before",
            "create 2 kind 2 in file 2 after 1",
            "set 1 4 3",
        ]
    );
}

#[test]
fn an_empty_placed_component_and_a_top_level_if_that_flips() {
    let mut b = Builder::new("app", "empty-and-if", 1);
    let boolean = b.boolean();
    let empty = b.component("Empty");
    let toggle = b.component("Toggle");
    b.value_prop(toggle, "on", boolean);
    let dot = b.object(toggle, "dot");
    let t_if = b.region(
        toggle,
        RegionKind::If,
        ROOT,
        |e| {
            e.prop(0);
        },
        &[Arm::Created(dot)],
    );
    b.seat(t_if, Seat { after: None, order: 0 });
    b.element(toggle, ElementAt::Arm(b.arm_of(t_if, 0).unwrap()), &[MadeObject { kind: 1, parent: None, object: Some(dot), constants: &[] }]);

    let page = b.component("Page");
    b.own_slot(page, "on", boolean, |e| {
        e.boolean(false);
    });
    b.own_slot(page, "after_on", boolean, |e| {
        e.boolean(false);
    });
    let flip_toggle = b.component_action(page, "flip_toggle", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let flip_after = b.component_action(page, "flip_after", &[], |e| {
        e.own(1).not().store_own(1);
    });
    let flip_both = b.component_action(page, "flip_both", &[], |e| {
        e.own(0).not().store_own(0);
        e.own(1).not().store_own(1);
    });
    let [before, holder, tail, b1, b2, b3] = ["before", "holder", "tail", "b1", "b2", "b3"].map(|name| b.object(page, name));
    let u_empty = b.use_of(page, holder, Arm::Placed(empty, &[]));
    b.seat(u_empty, Seat { after: Some(before), order: 0 });
    let u_toggle = b.use_of(
        page,
        holder,
        Arm::Placed(
            toggle,
            &[primer_plan::ArmFill::Value(&|e| {
                e.own(0);
            })],
        ),
    );
    b.seat(u_toggle, Seat { after: Some(before), order: 1 });
    let r_after = b.region(
        page,
        RegionKind::If,
        holder,
        |e| {
            e.own(1);
        },
        &[Arm::Created(tail)],
    );
    b.seat(r_after, Seat { after: Some(before), order: 2 });
    b.element(page, ElementAt::Arm(b.arm_of(r_after, 0).unwrap()), &[MadeObject { kind: 2, parent: None, object: Some(tail), constants: &[] }]);
    let h_toggle = b.on(page, b1, "tap", &[], Does::Action(flip_toggle), &[]);
    let h_after = b.on(page, b2, "tap", &[], Does::Action(flip_after), &[]);
    let h_both = b.on(page, b3, "tap", &[], Does::Action(flip_both), &[]);
    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (mut run, effects) = start_plan(plan);
    // Neither Empty nor Toggle creates anything at start.
    assert_eq!(run.said(&effects), Vec::<String>::new());
    assert_eq!(run.view.of(run.top()).unwrap().next_id, 1);
    // Show `r_after` while both placed uses are empty: falls back to `before`.
    assert_eq!(run.tapped(h_after), ["create 1 kind 2 in file 2 after before"]);
    // Flip `Toggle` on: its dot sits after `before` (skipping `Empty`).
    assert_eq!(run.tapped(h_toggle), ["create 2 kind 1 in file 2 after before"]);
    // Hide and re-show `r_after`: now sits after `Toggle`'s dot (id 2).
    assert_eq!(run.tapped(h_after), ["drop 1"]);
    assert_eq!(run.tapped(h_after), ["create 3 kind 2 in file 2 after 2"]);
    // Hide `r_after`, then in ONE step turn `Toggle` off and `r_after` on:
    // `Toggle` drops 2 first, so `r_after` does NOT name dropped id 2.
    assert_eq!(run.tapped(h_after), ["drop 3"]);
    assert_eq!(run.tapped(h_both), ["drop 2", "create 4 kind 2 in file 2 after before"]);
}

#[test]
fn a_placed_if_arm_makes_drops_top_level_only_and_remakes_with_fresh_ids() {
    let mut b = Builder::new("app", "placed-if-arm", 1);
    let boolean = b.boolean();
    let text = b.text();
    let inner = b.component("Inner");
    b.element(
        inner,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 3, parent: None, object: None, constants: &[] }],
    );
    let top_sub = b.component("TopSub");
    b.element(
        top_sub,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 4, parent: None, object: None, constants: &[] }],
    );
    let card = b.component("Card");
    b.value_prop(card, "label", text);
    let [card_box, card_text, pip] = ["card", "text", "pip"].map(|name| b.object(card, name));
    let c_el = b.element(
        card,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 1, parent: None, object: Some(card_box), constants: &[(4, EngineValue::Number(2.5))] },
            MadeObject { kind: 134, parent: Some(0), object: Some(card_text), constants: &[] },
        ],
    );
    b.bind_made(card, card_text, "text", &[MadeTarget { element: c_el, position: 1, property: 268, kind: ValueKind::Text }], |e| {
        e.prop(0);
    });
    // Placed use inside Card's made root box (must NOT emit its own Drop when Card ends).
    let u_inner = b.use_of(card, card_box, Arm::Placed(inner, &[]));
    b.seat(u_inner, Seat { after: Some(card_text), order: 0 });
    // Top-level created arm and top-level placed use of Card (each MUST drop when Card ends).
    let r_pip = b.region(
        card,
        RegionKind::If,
        ROOT,
        |e| {
            e.boolean(true);
        },
        &[Arm::Created(pip)],
    );
    b.seat(r_pip, Seat { after: Some(card_box), order: 1 });
    b.element(card, ElementAt::Arm(b.arm_of(r_pip, 0).unwrap()), &[MadeObject { kind: 2, parent: None, object: Some(pip), constants: &[] }]);
    let u_sub = b.use_of(card, ROOT, Arm::Placed(top_sub, &[]));
    b.seat(u_sub, Seat { after: Some(card_box), order: 2 });

    let page = b.component("Page");
    b.own_slot(page, "open", boolean, |e| {
        e.boolean(false);
    });
    let flip = b.component_action(page, "flip", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let [before, holder, btn] = ["before", "holder", "btn"].map(|name| b.object(page, name));
    let r_card = b.region(
        page,
        RegionKind::If,
        holder,
        |e| {
            e.own(0);
        },
        &[Arm::Placed(
            card,
            &[primer_plan::ArmFill::Value(&|e| {
                e.text("Hello");
            })],
        )],
    );
    b.seat(r_card, Seat { after: Some(before), order: 0 });
    let h_flip = b.on(page, btn, "tap", &[], Does::Action(flip), &[]);
    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (mut run, effects) = start_plan(plan);
    assert_eq!(run.said(&effects), Vec::<String>::new());

    // First show: fresh ids 1..=5, constants and binding written, no Write::Show.
    let first_show = run.tapped(h_flip);
    assert!(first_show.iter().all(|line| !line.contains("show ") && !line.contains("hide ") && !line.contains("reset ")), "{first_show:?}");
    assert_eq!(
        first_show,
        [
            "create 1 kind 1 in file 2 after before",
            "create 2 kind 134 in 1 first",
            "create 3 kind 3 in 1 after 2",
            "create 4 kind 2 in file 2 after 1",
            "create 5 kind 4 in file 2 after 4",
            "set 1 4 2.5",
            "set 2 268 \"Hello\"",
        ]
    );
    // Hide: drops ONLY top-level objects (1, 4, 5), NOT 3 (which sits inside dropped 1).
    let hidden = run.tapped(h_flip);
    assert_eq!(hidden, ["drop 1", "drop 4", "drop 5"]);
    // Shown again: fresh ids 6..=10, constants and binding written again.
    let second_show = run.tapped(h_flip);
    assert_eq!(
        second_show,
        [
            "create 6 kind 1 in file 2 after before",
            "create 7 kind 134 in 6 first",
            "create 8 kind 3 in 6 after 7",
            "create 9 kind 2 in file 2 after 6",
            "create 10 kind 4 in file 2 after 9",
            "set 6 4 2.5",
            "set 7 268 \"Hello\"",
        ]
    );
}

#[test]
fn a_placed_use_inside_a_for_row_carries_the_rows_path_and_ids_past_u32_max() {
    let mut b = Builder::new("app", "placed-in-row", 1);
    let number = b.number();
    let numbers = b.list(number);
    let boolean = b.boolean();
    let chip = b.component("Chip");
    b.element(
        chip,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 1, parent: None, object: None, constants: &[(4, EngineValue::Number(1.0))] }],
    );
    let tag = b.component("Tag");
    b.element(
        tag,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 2, parent: None, object: None, constants: &[] }],
    );
    let row = b.component("Row");
    b.own_slot(row, "tagged", boolean, |e| {
        e.boolean(false);
    });
    let toggle_tag = b.component_action(row, "toggle_tag", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let r_btn = b.object(row, "btn");
    let u_chip = b.use_of(row, ROOT, Arm::Placed(chip, &[]));
    b.seat(u_chip, Seat { after: None, order: 0 });
    let r_tag = b.region(
        row,
        RegionKind::If,
        ROOT,
        |e| {
            e.own(0);
        },
        &[Arm::Placed(tag, &[])],
    );
    b.seat(r_tag, Seat { after: None, order: 1 });
    let h_tag = b.on(row, r_btn, "tap", &[], Does::Action(toggle_tag), &[]);

    let page = b.component("Page");
    b.own_slot(page, "items", numbers, |e| {
        e.number(1.0).number(2.0).list(2);
    });
    let trim = b.component_action(page, "trim", &[], |e| {
        e.number(1.0).list(1).store_own(0);
    });
    let [list, trim_btn] = ["list", "trim"].map(|name| b.object(page, name));
    let r_for = b.for_each(
        page,
        list,
        number,
        |e| {
            e.own(0);
        },
        |e| {
            e.param(0);
        },
        Arm::Component(row, &[]),
    );
    let h_trim = b.on(page, trim_btn, "tap", &[], Does::Action(trim), &[]);
    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (mut run, effects) = start_plan(plan);
    let r = r_for.0;
    assert_eq!(
        run.said(&effects),
        [
            format!("mount r{r} 1"),
            format!("mount r{r} 2"),
            format!("@r{r}#1 create 1 kind 1 in root first"),
            format!("@r{r}#2 create 2 kind 1 in root first"),
            format!("@r{r}#1 set 1 4 1"),
            format!("@r{r}#2 set 2 4 1"),
        ]
    );
    // Advance counter past u32::MAX, then toggle Tag inside row #1.
    let big = u64::from(u32::MAX) + 10;
    run.view.instances[0].next_id = big;
    let instance = run.top();
    let row1 = vec![Step { region: r_for, key: Key::Row(Value::number(1.0).unwrap()) }];
    let show_tag = run.deliver(EventKind::Scene {
        instance,
        path: row1.clone(),
        heard: Heard::Handler(h_tag),
        values: vec![],
    });
    assert_eq!(run.said(&show_tag), [format!("@r{r}#1 create {big} kind 2 in root after 1")]);
    assert_eq!(nux_machine::settle(&run.plan, &run.record, run.view.clone()), run.view);
    let hide_tag = run.deliver(EventKind::Scene {
        instance,
        path: row1,
        heard: Heard::Handler(h_tag),
        values: vec![],
    });
    assert_eq!(run.said(&hide_tag), [format!("@r{r}#1 drop {big}")]);
    // Removing row #2 drops nothing (the row artboard goes with it).
    assert_eq!(run.tapped(h_trim), [format!("remove r{r} 2")]);
}

#[test]
fn placed_after_walk_charges_budget_and_trips_cleanly() {
    let mut b = Builder::new("app", "placed-budget", 1);
    let boolean = b.boolean();
    let number = b.number();
    let numbers = b.list(number);
    let s_rows = b.slot("rows", numbers, |e| {
        e.list(0);
    });
    let s_open = b.slot("open", boolean, |e| {
        e.boolean(false);
    });

    let empty = b.component("Empty");
    let mid = b.component("Mid");
    for order in 0..40u32 {
        let u = b.use_of(mid, ObjectId(0), Arm::Placed(empty, &[]));
        b.seat(u, Seat { after: None, order });
    }
    let row = b.component("Row");
    b.value_prop(row, "open", boolean);
    let item = b.object(row, "item");
    for order in 0..40u32 {
        let u = b.use_of(row, ObjectId(0), Arm::Placed(mid, &[]));
        b.seat(u, Seat { after: None, order });
    }
    let r_trigger = b.region(
        row,
        RegionKind::If,
        ObjectId(0),
        |e| {
            e.prop(0);
        },
        &[Arm::Created(item)],
    );
    b.seat(r_trigger, Seat { after: None, order: 40 });
    b.element(
        row,
        ElementAt::Arm(b.arm_of(r_trigger, 0).unwrap()),
        &[MadeObject { kind: 1, parent: None, object: Some(item), constants: &[] }],
    );

    let page = b.component("Page");
    b.value_prop(page, "rows", numbers);
    b.value_prop(page, "open", boolean);
    let p_push = b.action_prop(page, "on_push", &[]);
    let p_open = b.action_prop(page, "on_open", &[]);
    let [list_box, btn_push, btn_open] = ["list_box", "btn_push", "btn_open"].map(|name| b.object(page, name));
    b.for_each(
        page,
        list_box,
        number,
        |e| {
            e.prop(0);
        },
        |e| {
            e.param(0);
        },
        Arm::Component(
            row,
            &[ArmFill::Value(&|e: &mut Emitter| {
                e.prop(1);
            })],
        ),
    );
    let h_push = b.on(page, btn_push, "tap", &[], Does::Prop(p_push), &[]);
    let h_open = b.on(page, btn_open, "tap", &[], Does::Prop(p_open), &[]);

    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[s_rows], |e| {
        e.number(1.0).list(1).store(s_rows).go(route, false);
    });
    let push_more = b.action("push_more", &[], &[], |e| {
        e.go(route, false);
    });
    let open_all = b.action("open_all", &[], &[s_open], |e| {
        e.boolean(true).store(s_open);
    });
    b.fill_value(route, 0, move |e| {
        e.slot(s_rows);
    });
    b.fill_value(route, 1, move |e| {
        e.slot(s_open);
    });
    b.fill_action(route, 2, push_more, &[]);
    b.fill_action(route, 3, open_all, &[]);
    let e_go = b.entry(go, &[]);
    b.entry_on_event(e_go, Place::Client, "go");

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (mut run, _) = start_plan(plan);
    // Stack 27 presented instances (each holding 1 Row -> 40 Mids -> 1,600
    // Emptys = 1,641 instances, below MAX_INSTANCES): each push stays well
    // within MAX_VIEW_STEPS while `open` is false because no `after` walk runs.
    for _ in 0..26 {
        run.tap(h_push);
        assert_eq!(run.record.ended(), None, "push should stay within budget");
    }
    // Flipping `open` triggers the `after` walk over all 1,640 empty placed
    // instances in each of the 27 presented pages, tripping the view budget
    // cleanly with no scene writes landed.
    let effects = run.tap(h_open);
    assert!(effects.iter().all(|effect| !matches!(effect, Effect::Scene { .. })), "nothing written on budget trip: {effects:?}");
    assert_eq!(run.record.ended(), Some(nux_machine::Ending::Fault(nux_machine::FaultCode::ActionCheck)));
}

#[test]
fn site_constant_overrides_roots_own_constant_with_one_set_id() {
    let mut b = Builder::new("app", "site-const-override", 1);
    let ok_text = b.string("ok");
    let chip = b.component("Chip");
    b.element(
        chip,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[
            MadeObject {
                kind: 1,
                parent: None,
                object: None,
                constants: &[(10, EngineValue::Number(80.0)), (4, EngineValue::Number(0.9))],
            },
            MadeObject {
                kind: 134,
                parent: Some(0),
                object: None,
                constants: &[(268, EngineValue::Text(ok_text))],
            },
        ],
    );
    let page = b.component("Page");
    let u = b.use_of(page, ROOT, Arm::Placed(chip, &[]));
    b.seat(u, Seat { after: None, order: 0 });
    let arm = b.arm_of(u, 0).unwrap();
    b.site_constant(arm, 0, 0, 10, EngineValue::Number(140.0));
    b.site_constant(arm, 0, 0, 12, EngineValue::Number(16.0));

    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (run, effects) = start_plan(plan);
    // One SetId for property 10 (the use's 140, not Chip's 80), in the same
    // batch after Creates and Chip's own non-overridden constants.
    assert_eq!(
        run.said(&effects),
        [
            "create 1 kind 1 in root first",
            "create 2 kind 134 in 1 first",
            "set 1 4 0.9",
            "set 2 268 \"ok\"",
            "set 1 10 140",
            "set 1 12 16",
        ]
    );
}

#[test]
fn site_override_suppresses_components_own_binding_at_make_and_later() {
    let mut b = Builder::new("app", "site-override-binding", 1);
    let number = b.number();
    let pill = b.component("Pill");
    b.own_slot(pill, "w", number, |e| {
        e.number(50.0);
    });
    b.own_slot(pill, "op", number, |e| {
        e.number(0.5);
    });
    let bump = b.component_action(pill, "bump", &[], |e| {
        e.number(99.0).store_own(0);
        e.number(0.8).store_own(1);
    });
    let p_box = b.object(pill, "box");
    let p_el = b.element(
        pill,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 1, parent: None, object: Some(p_box), constants: &[] }],
    );
    b.bind_made(pill, p_box, "width", &[MadeTarget { element: p_el, position: 0, property: 10, kind: ValueKind::Number }], |e| {
        e.own(0);
    });
    b.bind_made(pill, p_box, "opacity", &[MadeTarget { element: p_el, position: 0, property: 4, kind: ValueKind::Number }], |e| {
        e.own(1);
    });
    let h_bump = b.on(pill, p_box, "tap", &[], Does::Action(bump), &[]);

    let page = b.component("Page");
    b.own_slot(page, "pw", number, |e| {
        e.number(200.0);
    });
    let grow = b.component_action(page, "grow", &[], |e| {
        e.number(240.0).store_own(0);
    });
    let [site_obj, grow_btn] = ["site_obj", "grow_btn"].map(|name| b.object(page, name));
    // Use 1 overrides property 10 with a site_constant.
    let u1 = b.use_of(page, ROOT, Arm::Placed(pill, &[]));
    b.seat(u1, Seat { after: None, order: 0 });
    let arm1 = b.arm_of(u1, 0).unwrap();
    b.site_constant(arm1, 0, 0, 10, EngineValue::Number(120.0));
    // Use 2 overrides property 10 with a parent binding site_target.
    let u2 = b.use_of(page, ROOT, Arm::Placed(pill, &[]));
    b.seat(u2, Seat { after: None, order: 1 });
    let arm2 = b.arm_of(u2, 0).unwrap();
    b.bind_site(page, site_obj, "width", &[SiteTarget { arm: arm2, root: 0, position: 0, property: 10, kind: ValueKind::Number }], |e| {
        e.own(0);
    });
    let h_grow = b.on(page, grow_btn, "tap", &[], Does::Action(grow), &[]);

    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (mut run, effects) = start_plan(plan);
    // Neither use runs Pill's own binding for property 10 (50).
    assert_eq!(
        run.said(&effects),
        [
            "create 1 kind 1 in root first",
            "create 2 kind 1 in root after 1",
            "set 1 10 120",
            "set 1 4 0.5",
            "set 2 4 0.5",
            "set 2 10 200",
        ]
    );
    // Later, Pill's own action mutates both `w` and `op`: only `op` (4) is
    // written on either use; Pill's binding for `w` (10) is suppressed.
    let instance = run.top();
    let e1 = run.deliver(EventKind::Scene {
        instance,
        path: vec![Step { region: u1, key: Key::Arm(0) }],
        heard: Heard::Handler(h_bump),
        values: vec![],
    });
    assert_eq!(run.said(&e1), ["set 1 4 0.8"]);
    let e2 = run.deliver(EventKind::Scene {
        instance,
        path: vec![Step { region: u2, key: Key::Arm(0) }],
        heard: Heard::Handler(h_bump),
        values: vec![],
    });
    assert_eq!(run.said(&e2), ["set 2 4 0.8"]);
    // Parent slot change updates Use 2's width through its site_target.
    assert_eq!(run.tapped(h_grow), ["set 2 10 240"]);
}

#[test]
fn parent_binding_with_site_target_writes_at_make_on_change_and_after_hide_and_show() {
    let mut b = Builder::new("app", "site-target-lifecycle", 1);
    let boolean = b.boolean();
    let number = b.number();
    let card = b.component("Card");
    b.element(
        card,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject {
            kind: 1,
            parent: None,
            object: None,
            constants: &[(10, EngineValue::Number(50.0)), (4, EngineValue::Number(1.0))],
        }],
    );

    let page = b.component("Page");
    b.own_slot(page, "open", boolean, |e| {
        e.boolean(false);
    });
    b.own_slot(page, "w", number, |e| {
        e.number(100.0);
    });
    b.own_slot(page, "tick", number, |e| {
        e.number(0.0);
    });
    let toggle_open = b.component_action(page, "toggle_open", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let set_w_200 = b.component_action(page, "set_w_200", &[], |e| {
        e.number(200.0).store_own(1);
    });
    let set_w_300 = b.component_action(page, "set_w_300", &[], |e| {
        e.number(300.0).store_own(1);
    });
    let bump_tick = b.component_action(page, "bump_tick", &[], |e| {
        e.number(1.0).store_own(2);
    });
    let [site_obj, btn_open, btn_200, btn_300, btn_tick] = ["site_obj", "btn_open", "btn_200", "btn_300", "btn_tick"].map(|name| b.object(page, name));
    let r_card = b.region(
        page,
        RegionKind::If,
        ROOT,
        |e| {
            e.own(0);
        },
        &[Arm::Placed(card, &[])],
    );
    b.seat(r_card, Seat { after: None, order: 0 });
    let card_arm = b.arm_of(r_card, 0).unwrap();
    b.bind_site(page, site_obj, "width", &[SiteTarget { arm: card_arm, root: 0, position: 0, property: 10, kind: ValueKind::Number }], |e| {
        e.own(1);
    });
    let h_open = b.on(page, btn_open, "tap", &[], Does::Action(toggle_open), &[]);
    let h_200 = b.on(page, btn_200, "tap", &[], Does::Action(set_w_200), &[]);
    let h_300 = b.on(page, btn_300, "tap", &[], Does::Action(set_w_300), &[]);
    let h_tick = b.on(page, btn_tick, "tap", &[], Does::Action(bump_tick), &[]);

    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (mut run, effects) = start_plan(plan);
    // While the placed arm is hidden, nothing is written (neither Set nor SetId).
    assert_eq!(run.said(&effects), Vec::<String>::new());
    // Changing `w` while hidden writes nothing.
    assert_eq!(run.tapped(h_200), Vec::<String>::new());
    // Showing the placed arm makes id 1, skips Card's own constant 10=50,
    // and writes the parent's site_target 10=200.
    assert_eq!(
        run.tapped(h_open),
        [
            "create 1 kind 1 in root first",
            "set 1 4 1",
            "set 1 10 200",
        ]
    );
    // Changing `w` while shown updates id 1.
    assert_eq!(run.tapped(h_300), ["set 1 10 300"]);
    // An unrelated change does not rewrite `w`.
    assert_eq!(run.tapped(h_tick), Vec::<String>::new());
    // Hide drops id 1.
    assert_eq!(run.tapped(h_open), ["drop 1"]);
    // Show again with `w` unchanged at 300: remade writes 10=300 to fresh id 2.
    assert_eq!(
        run.tapped(h_open),
        [
            "create 2 kind 1 in root first",
            "set 2 4 1",
            "set 2 10 300",
        ]
    );
}

#[test]
fn two_uses_of_one_component_with_different_site_rows() {
    let mut b = Builder::new("app", "two-uses-site-rows", 1);
    let number = b.number();
    let item = b.component("Item");
    b.own_slot(item, "gap", number, |e| {
        e.number(4.0);
    });
    let widen_gap = b.component_action(item, "widen_gap", &[], |e| {
        e.number(8.0).store_own(0);
    });
    let i_box = b.object(item, "box");
    let i_el = b.element(
        item,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject {
            kind: 1,
            parent: None,
            object: Some(i_box),
            constants: &[(10, EngineValue::Number(40.0)), (11, EngineValue::Number(20.0))],
        }],
    );
    b.bind_made(item, i_box, "gap", &[MadeTarget { element: i_el, position: 0, property: 12, kind: ValueKind::Number }], |e| {
        e.own(0);
    });
    let h_gap = b.on(item, i_box, "tap", &[], Does::Action(widen_gap), &[]);

    let page = b.component("Page");
    b.own_slot(page, "pgap", number, |e| {
        e.number(12.0);
    });
    let site_obj = b.object(page, "site_obj");
    let u1 = b.use_of(page, ROOT, Arm::Placed(item, &[]));
    b.seat(u1, Seat { after: None, order: 0 });
    let arm1 = b.arm_of(u1, 0).unwrap();
    b.site_constant(arm1, 0, 0, 10, EngineValue::Number(100.0));
    b.bind_site(page, site_obj, "gap", &[SiteTarget { arm: arm1, root: 0, position: 0, property: 12, kind: ValueKind::Number }], |e| {
        e.own(0);
    });
    let u2 = b.use_of(page, ROOT, Arm::Placed(item, &[]));
    b.seat(u2, Seat { after: None, order: 1 });
    let arm2 = b.arm_of(u2, 0).unwrap();
    b.site_constant(arm2, 0, 0, 11, EngineValue::Number(60.0));

    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (mut run, effects) = start_plan(plan);
    assert_eq!(
        run.said(&effects),
        [
            "create 1 kind 1 in root first",
            "create 2 kind 1 in root after 1",
            // u1 keeps own 11=20, overrides 10=100, suppresses own binding 12.
            "set 1 11 20",
            "set 1 10 100",
            // u2 keeps own 10=40, overrides 11=60, runs own binding 12=4.
            "set 2 10 40",
            "set 2 11 60",
            "set 2 12 4",
            // parent's site_target writes u1's 12=12.
            "set 1 12 12",
        ]
    );
    let instance = run.top();
    // u1's own action writes nothing (property 12 is owned by u1's site_target).
    let e1 = run.deliver(EventKind::Scene {
        instance,
        path: vec![Step { region: u1, key: Key::Arm(0) }],
        heard: Heard::Handler(h_gap),
        values: vec![],
    });
    assert_eq!(run.said(&e1), Vec::<String>::new());
    // u2's own action writes its own property 12.
    let e2 = run.deliver(EventKind::Scene {
        instance,
        path: vec![Step { region: u2, key: Key::Arm(0) }],
        heard: Heard::Handler(h_gap),
        values: vec![],
    });
    assert_eq!(run.said(&e2), ["set 2 12 8"]);
}

#[test]
fn site_rows_on_second_root_of_two_root_component() {
    let mut b = Builder::new("app", "two-root-site", 1);
    let text = b.text();
    let orig = b.string("orig");
    let pair = b.component("Pair");
    // Root 0 (id 1): keeps its own constant 10=30.
    b.element(
        pair,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject {
            kind: 1,
            parent: None,
            object: None,
            constants: &[(10, EngineValue::Number(30.0))],
        }],
    );
    // Root 1 (pos 0 -> id 2, pos 1 -> id 3): overridden by site_constant and site_target.
    b.element(
        pair,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 1 } },
        &[
            MadeObject {
                kind: 1,
                parent: None,
                object: None,
                constants: &[(10, EngineValue::Number(40.0)), (4, EngineValue::Number(1.0))],
            },
            MadeObject {
                kind: 134,
                parent: Some(0),
                object: None,
                constants: &[(268, EngineValue::Text(orig))],
            },
        ],
    );

    let page = b.component("Page");
    b.own_slot(page, "title", text, |e| {
        e.text("New");
    });
    let retitle = b.component_action(page, "retitle", &[], |e| {
        e.text("Updated").store_own(0);
    });
    let [site_obj, btn] = ["site_obj", "btn"].map(|name| b.object(page, name));
    let u = b.use_of(page, ROOT, Arm::Placed(pair, &[]));
    b.seat(u, Seat { after: None, order: 0 });
    let arm = b.arm_of(u, 0).unwrap();
    b.site_constant(arm, 1, 0, 10, EngineValue::Number(90.0));
    b.bind_site(page, site_obj, "text", &[SiteTarget { arm, root: 1, position: 1, property: 268, kind: ValueKind::Text }], |e| {
        e.own(0);
    });
    let h_retitle = b.on(page, btn, "tap", &[], Does::Action(retitle), &[]);

    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (mut run, effects) = start_plan(plan);
    assert_eq!(
        run.said(&effects),
        [
            "create 1 kind 1 in root first",
            "create 2 kind 1 in root after 1",
            "create 3 kind 134 in 2 first",
            // Root 0 untouched; Root 1 pos 0 skips 10=40, pos 1 skips 268="orig".
            "set 1 10 30",
            "set 2 4 1",
            "set 2 10 90",
            "set 3 268 \"New\"",
        ]
    );
    assert_eq!(run.tapped(h_retitle), ["set 3 268 \"Updated\""]);
}

#[test]
fn fire_in_placed_instance_uses_engine_path_and_made_id_or_place() {
    let mut b = Builder::new("app", "placed-fire", 1);
    let card = b.component("Card");
    let c_box = b.object(card, "box");
    let boom = b.component_action(card, "boom", &[], |e| {
        e.fire(c_box, "boom");
    });
    let ping = b.component_action(card, "ping", &[], |e| {
        e.fire(ROOT, "ping");
    });
    b.element(
        card,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 1, parent: None, object: Some(c_box), constants: &[] }],
    );
    let h_boom = b.on(card, c_box, "tap", &[], Does::Action(boom), &[]);
    let h_ping = b.on(card, ROOT, "tap", &[], Does::Action(ping), &[]);

    let page = b.component("Page");
    let holder = b.object(page, "holder");
    let made_holder_obj = b.object(page, "made_holder");
    b.element(
        page,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 1, parent: None, object: Some(made_holder_obj), constants: &[] }],
    );
    // Placed under file-held `holder` (id 1 for Card's box, since Page's made_holder is id 1 -> Card's box is id 2).
    let u_file = b.use_of(page, holder, Arm::Placed(card, &[]));
    b.seat(u_file, Seat { after: None, order: 0 });
    // Placed under made `made_holder_obj` (id 1 -> Card's box is id 3).
    let u_made = b.use_of(page, made_holder_obj, Arm::Placed(card, &[]));
    b.seat(u_made, Seat { after: None, order: 0 });

    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (mut run, _) = start_plan(plan);
    let instance = run.top();

    // Firing on Card's made box writes FireId on the owning artboard's engine path (root) with the made id.
    let e_boom_file = run.deliver(EventKind::Scene {
        instance,
        path: vec![Step { region: u_file, key: Key::Arm(0) }],
        heard: Heard::Handler(h_boom),
        values: vec![],
    });
    assert_eq!(run.said(&e_boom_file), ["fire_id 2 boom"]);

    // Firing on ObjectId(0) resolves through the instance's place to `holder` (file object 1) on the owning artboard.
    let e_ping_file = run.deliver(EventKind::Scene {
        instance,
        path: vec![Step { region: u_file, key: Key::Arm(0) }],
        heard: Heard::Handler(h_ping),
        values: vec![],
    });
    assert_eq!(run.said(&e_ping_file), ["fire before ping"]);

    // Under a made holder, firing on Card's box uses its made id (3), and ObjectId(0) resolves to the made holder's id (1).
    let e_boom_made = run.deliver(EventKind::Scene {
        instance,
        path: vec![Step { region: u_made, key: Key::Arm(0) }],
        heard: Heard::Handler(h_boom),
        values: vec![],
    });
    assert_eq!(run.said(&e_boom_made), ["fire_id 3 boom"]);

    let e_ping_made = run.deliver(EventKind::Scene {
        instance,
        path: vec![Step { region: u_made, key: Key::Arm(0) }],
        heard: Heard::Handler(h_ping),
        values: vec![],
    });
    assert_eq!(run.said(&e_ping_made), ["fire_id 1 ping"]);
}

#[test]
fn made_parent_binding_with_site_target_writes_both_own_and_site_targets() {
    let mut b = Builder::new("app", "made-binding-and-site-target", 1);
    let number = b.number();
    let chip = b.component("Chip");
    b.element(
        chip,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 1, parent: None, object: None, constants: &[] }],
    );

    let page = b.component("Page");
    b.own_slot(page, "op", number, |e| {
        e.number(0.5);
    });
    let set_op = b.component_action(page, "set_op", &[], |e| {
        e.number(0.8).store_own(0);
    });
    let [p_box, btn] = ["p_box", "btn"].map(|name| b.object(page, name));
    let p_el = b.element(
        page,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 1, parent: None, object: Some(p_box), constants: &[] }],
    );
    let u = b.use_of(page, p_box, Arm::Placed(chip, &[]));
    b.seat(u, Seat { after: None, order: 0 });
    let arm = b.arm_of(u, 0).unwrap();
    b.bind_made(page, p_box, "opacity", &[MadeTarget { element: p_el, position: 0, property: 4, kind: ValueKind::Number }], |e| {
        e.own(0);
    });
    assert!(b.site_targets(page, p_box, "opacity", &[SiteTarget { arm, root: 0, position: 0, property: 4, kind: ValueKind::Number }]));
    let h_op = b.on(page, btn, "tap", &[], Does::Action(set_op), &[]);

    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let (mut run, effects) = start_plan(plan);
    assert_eq!(
        run.said(&effects),
        [
            "create 1 kind 1 in root first",
            "create 2 kind 1 in 1 first",
            "set 1 4 0.5",
            "set 2 4 0.5",
        ]
    );
    assert_eq!(run.tapped(h_op), ["set 1 4 0.8", "set 2 4 0.8"]);
}

#[test]
fn placed_component_top_level_arm_receives_site_constants_and_site_targets() {
    let mut b = Builder::new("app", "placed-top-arm-site", 1);
    let boolean = b.boolean();

    let badge = b.component("Badge");
    b.value_prop(badge, "on", boolean);
    let arm_obj = b.object(badge, "arm_box");
    let choice = b.region(badge, RegionKind::If, ROOT, |e| { e.prop(0); }, &[Arm::Created(arm_obj)]);
    b.seat(choice, Seat { after: None, order: 0 });
    let badge_arm = b.arm_of(choice, 0).unwrap();
    // Own constant property 20 = 1 should be overridden by site_constant property 20 = 2.
    b.element(
        badge,
        ElementAt::Arm(badge_arm),
        &[
            MadeObject {
                kind: 1,
                parent: None,
                object: Some(arm_obj),
                constants: &[(20, EngineValue::Unsigned(1)), (22, EngineValue::Unsigned(7))],
            },
            MadeObject { kind: 2, parent: Some(0), object: None, constants: &[] },
        ],
    );

    let page = b.component("Page");
    b.own_slot(page, "on", boolean, |e| { e.boolean(false); });
    b.own_slot(page, "hidden", boolean, |e| { e.boolean(true); });
    let toggle_on = b.component_action(page, "toggle_on", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let toggle_hidden = b.component_action(page, "toggle_hidden", &[], |e| {
        e.own(1).not().store_own(1);
    });
    let [holder, site_obj, btn_on, btn_hide] = ["holder", "site", "btn_on", "btn_hide"].map(|name| b.object(page, name));
    let u = b.use_of(
        page,
        holder,
        Arm::Placed(badge, &[ArmFill::Value(&|e| { e.own(0); })]),
    );
    b.seat(u, Seat { after: None, order: 0 });
    let placed_arm = b.arm_of(u, 0).unwrap();
    b.site_constant(placed_arm, 0, 0, 20, EngineValue::Unsigned(2));
    b.bind_site(
        page,
        site_obj,
        "hidden",
        &[SiteTarget { arm: placed_arm, root: 0, position: 1, property: 21, kind: ValueKind::Bool }],
        |e| { e.own(1); },
    );
    let h_on = b.on(page, btn_on, "tap", &[], Does::Action(toggle_on), &[]);
    let h_hide = b.on(page, btn_hide, "tap", &[], Does::Action(toggle_hidden), &[]);

    let route = b.route("page", page, Presentation::Push);
    let go = b.action("go", &[], &[], |e| { e.go(route, false); });
    let entry = b.entry(go, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");

    // Start with `on = false`: Badge's arm is not created yet, so nothing is written.
    let (mut run, effects) = start_plan(plan);
    assert!(run.said(&effects).is_empty(), "no writes while arm hidden: {:?}", run.said(&effects));

    // Toggle `on = true` without changing `hidden`: arm creates with overridden site_constant
    // (20 = 2, not own 20 = 1), keeps non-overridden own constant (22 = 7), and receives
    // parent's current `hidden = true` via site_targets on object 2 (position 1).
    assert_eq!(
        run.tapped(h_on),
        [
            "create 1 kind 1 in before first",
            "create 2 kind 2 in 1 first",
            "set 1 22 Unsigned(7)",
            "set 1 20 Unsigned(2)",
            "set 2 21 Bool(true)",
        ]
    );

    // Toggle `hidden = false` while arm is open: updates object 2 directly.
    assert_eq!(run.tapped(h_hide), ["set 2 21 Bool(false)"]);

    // Toggle `on = false`: drops the arm.
    assert_eq!(run.tapped(h_on), ["drop 1"]);

    // Toggle `on = true` again: new ids (3, 4), gets site_constant (20 = 2) and current `hidden = false`.
    assert_eq!(
        run.tapped(h_on),
        [
            "create 3 kind 1 in before first",
            "create 4 kind 2 in 3 first",
            "set 3 22 Unsigned(7)",
            "set 3 20 Unsigned(2)",
            "set 4 21 Bool(false)",
        ]
    );
}
