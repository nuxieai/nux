//! Arms on the created route: showing one writes a `Create` for each object
//! its content makes and a `SetId` for each constant, and a `SetId` for
//! each binding target of a made object; hiding one writes one `Drop` of
//! its root element, and nothing for content made inside it; every id comes
//! from the shown component's counter, in view order, never given twice;
//! the counter running out ends the Experience and writes nothing; and
//! each made object sits after the nearest earlier sibling present.
//!
//! Oracle: the plan below, worked by hand: its elements' objects in row
//! order, the seats it names, and a counter that starts at 1.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use nux_machine::{
    CommandValue, Effect, Ending, Event, EventKind, FaultCode, Heard, Instance, Moment, ObjectRef, Record, RecordId, Side, StepResult, View, Write,
    load_plan, step,
};
use primer_plan::property::ValueKind;
use primer_plan::{
    Arm, ArmId, Builder, ComponentId, Does, ElementAt, ElementId, EngineValue, EntryId, HandlerId, MadeObject, MadeTarget, ObjectId, Place, Plan,
    Presentation, Provides, RegionKind, Seat,
};

/// The handlers of [`plan`], in order.
struct Handlers {
    flip: HandlerId,
    turn: HandlerId,
    more: HandlerId,
    relabel: HandlerId,
}

/// The objects of [`plan`]'s `Sheet` the writes name.
const ROOT: ObjectId = ObjectId(0);
const BEFORE: ObjectId = ObjectId(1);

/// A `Sheet` with own slots `open` (false), `inner` (true), `extra` (false)
/// and `label` ("Hi"). Its regions, in order:
///
/// - `r0`, `if open` in `root`, seated after `before` at order 0: its first
///   arm made (element A: `card`, then `title` and `inner box` under it;
///   element D, under `card`: `footer`), its second `empty`, which the
///   file holds.
/// - `r1`, `if inner` in `inner box`, which A makes, seated first: made
///   (element B: `deep`).
/// - `r2`, `if extra` in `root`, seated after `before` at order 1: made
///   (element C: `late`).
///
/// `title`'s text is bound to `label`, written to its run (268).
fn plan() -> (Plan, Handlers) {
    let mut b = Builder::new("app", "created", 1);
    let boolean = b.boolean();
    let text = b.text();
    let sheet = b.component("Sheet");
    for (name, start) in [("open", false), ("inner", true), ("extra", false)] {
        b.own_slot(sheet, name, boolean, |e| {
            e.boolean(start);
        });
    }
    b.own_slot(sheet, "label", text, |e| {
        e.text("Hi");
    });
    let flip = b.component_action(sheet, "flip", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let turn = b.component_action(sheet, "turn", &[], |e| {
        e.own(1).not().store_own(1);
    });
    let more = b.component_action(sheet, "more", &[], |e| {
        e.own(2).not().store_own(2);
    });
    let relabel = b.component_action(sheet, "relabel", &[], |e| {
        e.text("Bye").store_own(3);
    });
    // Object 0 is the component's root.
    let root = ROOT;
    let names = ["before", "empty", "card", "title", "inner box", "footer", "deep", "late", "flipper", "turner", "more", "relabeler"];
    let [before, empty, card, title, inner_box, footer, deep, late, flipper, turner, adder, relabeler] = names.map(|name| b.object(sheet, name));
    assert_eq!(before, BEFORE);
    let r0 = b.region(
        sheet,
        RegionKind::If,
        root,
        |e| {
            e.own(0);
        },
        &[Arm::Created(card), Arm::Object(empty)],
    );
    b.seat(r0, Seat { after: Some(before), order: 0 });
    let r1 = b.region(
        sheet,
        RegionKind::If,
        inner_box,
        |e| {
            e.own(1);
        },
        &[Arm::Created(deep)],
    );
    b.seat(r1, Seat { after: None, order: 0 });
    let r2 = b.region(
        sheet,
        RegionKind::If,
        root,
        |e| {
            e.own(2);
        },
        &[Arm::Created(late)],
    );
    b.seat(r2, Seat { after: Some(before), order: 1 });
    let words = b.string("Hello");
    let a = b.element(
        sheet,
        ElementAt::Arm(b.arm_of(r0, 0).unwrap()),
        &[
            MadeObject { kind: 1, parent: None, object: Some(card), constants: &[(4, EngineValue::Number(1.5))] },
            MadeObject {
                kind: 134,
                parent: Some(0),
                object: Some(title),
                constants: &[(268, EngineValue::Text(words)), (5, EngineValue::Object(0))],
            },
            MadeObject { kind: 1, parent: Some(0), object: Some(inner_box), constants: &[] },
        ],
    );
    b.element(
        sheet,
        ElementAt::Under { element: a, position: 0 },
        &[MadeObject { kind: 1, parent: None, object: Some(footer), constants: &[(7, EngineValue::Color(0xff11_2233))] }],
    );
    b.element(
        sheet,
        ElementAt::Arm(b.arm_of(r1, 0).unwrap()),
        &[MadeObject { kind: 2, parent: None, object: Some(deep), constants: &[(11, EngineValue::Bool(true))] }],
    );
    b.element(sheet, ElementAt::Arm(b.arm_of(r2, 0).unwrap()), &[MadeObject { kind: 1, parent: None, object: Some(late), constants: &[] }]);
    b.bind_made(sheet, title, "text", &[MadeTarget { element: a, position: 1, property: 268, kind: ValueKind::Text }], |e| {
        e.own(3);
    });
    let handlers = Handlers {
        flip: b.on(sheet, flipper, "tap", &[], Does::Action(flip), &[]),
        turn: b.on(sheet, turner, "tap", &[], Does::Action(turn), &[]),
        more: b.on(sheet, adder, "tap", &[], Does::Action(more), &[]),
        relabel: b.on(sheet, relabeler, "tap", &[], Does::Action(relabel), &[]),
    };
    let route = b.route("sheet", sheet, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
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

    fn next_id(&self) -> u64 {
        self.view.of(self.top()).unwrap().next_id
    }
}

/// The writes of every `scene` effect, as text: `create 1 kind 1 in root
/// after before`, `set 2 268 "Hello"`, `drop 1`, `show r0 a1`.
fn said(effects: &[Effect]) -> Vec<String> {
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
        .map(|write| match write {
            Write::Hide { region, arm, .. } => format!("hide r{} a{arm}", region.0),
            Write::Reset { region, arm, .. } => format!("reset r{} a{arm}", region.0),
            Write::Show { region, arm, .. } => format!("show r{} a{arm}", region.0),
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
                    CommandValue::Unsigned(n) => format!("{n}"),
                    CommandValue::Bool(b) => format!("{b}"),
                    CommandValue::Color(c) => format!("{c:#x}"),
                    CommandValue::Text(text) => format!("{text:?}"),
                    CommandValue::Bytes(bytes) => format!("{bytes:?}"),
                    CommandValue::Id(id) => format!("id {id}"),
                    CommandValue::Asset(name) => format!("asset {name}"),
                };
                format!("set {id} {property} {value}")
            }
            Write::Drop { id, exit: None, .. } => format!("drop {id}"),
            Write::Drop { id, exit: Some(exit), .. } => format!("drop {id} exit {} {:?}", exit.definition, exit.targets),
            other => panic!("{other:?}"),
        })
        .collect()
}

/// What showing `r0` with `r1` inside it writes, its ids from `first`.
fn r0_shown(first: u64) -> Vec<String> {
    let [card, title, inner, footer, deep] = [0, 1, 2, 3, 4].map(|k| first + k);
    vec![
        "hide r0 a1".to_owned(),
        "reset r0 a1".to_owned(),
        format!("create {card} kind 1 in root after before"),
        format!("create {title} kind 134 in {card} first"),
        format!("create {inner} kind 1 in {card} after {title}"),
        format!("create {footer} kind 1 in {card} after {inner}"),
        format!("create {deep} kind 2 in {inner} first"),
        format!("set {card} 4 1.5"),
        format!("set {title} 268 \"Hello\""),
        format!("set {title} 5 id {card}"),
        format!("set {footer} 7 0xff112233"),
        format!("set {deep} 11 true"),
        format!("set {title} 268 \"Hi\""),
    ]
}

#[test]
fn showing_an_arm_creates_its_content_in_one_batch_creates_first_with_ids_in_view_order() {
    let (mut run, h, effects) = Run::started();
    // The file's arm: nothing made, and the counter has given nothing.
    assert_eq!(said(&effects), ["show r0 a1"]);
    assert_eq!(run.next_id(), 1);
    let effects = run.tap(h.flip);
    let batches = effects.iter().filter(|effect| matches!(effect, Effect::Scene { .. })).count();
    assert_eq!(batches, 1);
    assert_eq!(said(&effects), r0_shown(1));
    assert_eq!(run.next_id(), 6);
    // Ids given in the batch's order.
    let created: Vec<u64> = effects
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
        .collect();
    assert!(created.windows(2).all(|pair| pair[0] < pair[1]), "{created:?}");
    // A made binding writes its target by id when it changes.
    assert_eq!(said(&run.tap(h.relabel)), ["set 2 268 \"Bye\""]);
}

#[test]
fn hiding_drops_the_root_element_only_and_nested_content_goes_with_it() {
    let (mut run, h, _) = Run::started();
    run.tap(h.flip);
    // The nested arm alone: its own drop, then made again with a new id.
    assert_eq!(said(&run.tap(h.turn)), ["drop 5"]);
    assert_eq!(said(&run.tap(h.turn)), ["create 6 kind 2 in 3 first", "set 6 11 true"]);
    // The outer arm: one drop for its root element, nothing for what was
    // made inside it, and the file's arm shown.
    assert_eq!(said(&run.tap(h.flip)), ["show r0 a1", "drop 1"]);
    let state = run.view.of(run.top()).unwrap().state.clone().unwrap();
    assert_eq!(state.made, vec![None, None, None]);
    // Shown again: everything new, the binding's value written again.
    assert_eq!(said(&run.tap(h.flip)), r0_shown(7));
}

#[test]
fn made_content_sits_after_the_nearest_earlier_sibling_present() {
    let (mut run, h, _) = Run::started();
    // `r2` with `r0` not made: after the seat's own sibling.
    assert_eq!(said(&run.tap(h.more)), ["create 1 kind 1 in root after before"]);
    // `r0` comes before `r2` in seat order: after `before` still.
    let shown = said(&run.tap(h.flip));
    assert_eq!(shown[2], "create 2 kind 1 in root after before");
    // `r2` made again while `r0` is present: after `r0`'s root.
    assert_eq!(said(&run.tap(h.more)), ["drop 1"]);
    assert_eq!(said(&run.tap(h.more)), ["create 7 kind 1 in root after 2"]);
    // `r1`'s seat names no sibling and it has none: first in its holder.
    assert!(shown.contains(&"create 6 kind 2 in 4 first".to_owned()), "{shown:?}");
}

#[test]
fn a_thousand_flips_give_ids_that_only_increase() {
    let (mut run, h, _) = Run::started();
    run.tap(h.flip);
    let mut last = 0;
    for _ in 0..1000 {
        for write in said(&run.tap(h.turn)) {
            if let Some(id) = write.strip_prefix("create ").and_then(|rest| rest.split(' ').next()) {
                let id: u64 = id.parse().unwrap();
                assert!(id > last, "{id} after {last}");
                last = id;
            }
        }
    }
    assert_eq!(last, 5 + 500);
}

#[test]
fn ids_past_u32_are_given_and_kept() {
    let (mut run, h, _) = Run::started();
    let top = run.top();
    let at = run.view.instances.iter().position(|one| one.instance == top).unwrap();
    run.view.instances[at].next_id = u64::from(u32::MAX) + 10;
    let first = u64::from(u32::MAX) + 10;
    assert_eq!(said(&run.tap(h.flip)), r0_shown(first));
    assert_eq!(run.next_id(), first + 5);
}

#[test]
fn ids_run_out_end_the_experience_and_write_nothing() {
    let (mut run, h, _) = Run::started();
    let top = run.top();
    let at = run.view.instances.iter().position(|one| one.instance == top).unwrap();
    // Four ids left, and showing `r0` takes five.
    run.view.instances[at].next_id = u64::MAX - 4;
    let effects = run.tap(h.flip);
    assert!(effects.iter().all(|effect| !matches!(effect, Effect::Scene { .. })), "{effects:?}");
    assert_eq!(run.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
    // Five left: it is made, its last id the counter's last.
    let (mut run, h, _) = Run::started();
    let at = run.view.instances.iter().position(|one| one.instance == run.top()).unwrap();
    run.view.instances[at].next_id = u64::MAX - 5;
    assert_eq!(said(&run.tap(h.flip)), r0_shown(u64::MAX - 5));
    assert_eq!(run.next_id(), u64::MAX);
}

#[test]
fn a_view_whose_made_ids_do_not_fit_its_counter_is_built_again() {
    let (mut run, h, _) = Run::started();
    run.tap(h.flip);
    let top = run.top();
    let at = run.view.instances.iter().position(|one| one.instance == top).unwrap();
    // A made content whose ids the counter has not given: the tree is
    // worked out again from nothing, and the counter kept.
    run.view.instances[at].next_id = 3;
    let settled = nux_machine::settle(&run.plan, &run.record, run.view.clone());
    assert_eq!(settled.instances[at].state, None);
    assert_eq!(settled.instances[at].next_id, 3);
    // A counter of 0 starts at 1.
    let mut zero = run.view.clone();
    zero.instances[at].state = None;
    zero.instances[at].next_id = 0;
    assert_eq!(nux_machine::settle(&run.plan, &run.record, zero).instances[at].next_id, 1);
}

/// Oracle: [`plan`]'s note, worked by hand. Its elements are A (`r0`'s
/// first arm: `card`, `title`, `inner box`), D (under A: `footer`), B
/// (`r1`: `deep`) and C (`r2`: `late`), in that order; its arms are `r0`'s
/// two, then `r1`'s and `r2`'s. The plan says each arm's content and the
/// ids it takes, and each element's place in it, as it loads, so a step
/// reads them instead of walking the elements.
#[test]
fn the_plan_works_out_each_arms_content_as_it_loads() {
    let (plan, _) = plan();
    let [a, d, b, c] = [0, 1, 2, 3].map(ElementId);
    assert_eq!(plan.arm_content(ArmId(0)), [a, d]);
    assert_eq!(plan.content_size(ArmId(0)), 4);
    assert!(plan.arm_content(ArmId(1)).is_empty(), "the file's arm makes nothing");
    assert_eq!(plan.content_size(ArmId(1)), 0);
    assert_eq!((plan.arm_content(ArmId(2)), plan.content_size(ArmId(2))), (&[b][..], 1));
    assert_eq!((plan.arm_content(ArmId(3)), plan.content_size(ArmId(3))), (&[c][..], 1));
    assert_eq!(
        [a, d, b, c].map(|element| plan.element_place(element)),
        [Some((ArmId(0), 0)), Some((ArmId(0), 3)), Some((ArmId(2), 0)), Some((ArmId(3), 0))]
    );
    // `title` is A's second object, `footer` D's first; `before` is the
    // file's.
    let sheet = ComponentId(0);
    assert_eq!(plan.made_object(sheet, ObjectId(4)), Some((a, 1)));
    assert_eq!(plan.made_object(sheet, ObjectId(6)), Some((d, 0)));
    assert_eq!(plan.made_object(sheet, BEFORE), None);
}

/// A `Sheet` whose `if open` makes `card` and `title`, with `title`'s text
/// bound to `label` through `targets` targets, all on its run (268), and
/// `relabel` setting `label` to `long`.
fn many_targets(targets: usize, long: &str) -> (Plan, HandlerId, HandlerId) {
    let mut b = Builder::new("app", "targets", 1);
    let boolean = b.boolean();
    let text = b.text();
    let sheet = b.component("Sheet");
    b.own_slot(sheet, "open", boolean, |e| {
        e.boolean(false);
    });
    b.own_slot(sheet, "label", text, |e| {
        e.text("Hi");
    });
    let flip = b.component_action(sheet, "flip", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let relabel = b.component_action(sheet, "relabel", &[], |e| {
        e.text(long).store_own(1);
    });
    let [card, title, flipper, relabeler] = ["card", "title", "flipper", "relabeler"].map(|name| b.object(sheet, name));
    let r0 = b.region(
        sheet,
        RegionKind::If,
        ROOT,
        |e| {
            e.own(0);
        },
        &[Arm::Created(card)],
    );
    b.seat(r0, Seat { after: None, order: 0 });
    let a = b.element(
        sheet,
        ElementAt::Arm(b.arm_of(r0, 0).unwrap()),
        &[
            MadeObject { kind: 1, parent: None, object: Some(card), constants: &[] },
            MadeObject { kind: 134, parent: Some(0), object: Some(title), constants: &[] },
        ],
    );
    let each = MadeTarget { element: a, position: 1, property: 268, kind: ValueKind::Text };
    b.bind_made(sheet, title, "text", &vec![each; targets], |e| {
        e.own(1);
    });
    let flip = b.on(sheet, flipper, "tap", &[], Does::Action(flip), &[]);
    let relabel = b.on(sheet, relabeler, "tap", &[], Does::Action(relabel), &[]);
    let route = b.route("sheet", sheet, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    (load_plan(b.finish(), &Provides::nothing()).expect("the plan loads"), flip, relabel)
}

/// Oracle: the view's budget (`MAX_VIEW_STEPS`, 2^22) and the rule that
/// each write a made binding makes is charged its path and its own copy of
/// the value. A long text written to a few targets is written to each; to
/// a hundred, it runs past the budget and ends the Experience before the
/// copies are made.
#[test]
fn each_target_of_a_made_binding_is_charged_its_copy_of_the_value() {
    let long = "x".repeat(60_000);
    let start = |targets: usize| {
        let (plan, flip, relabel) = many_targets(targets, &long);
        let record = Record::new(&plan, RecordId(1)).unwrap();
        let mut run = Run { plan, record, view: View::default(), now: 1_000 };
        run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
        run.tap(flip);
        (run, relabel)
    };
    let (mut run, relabel) = start(4);
    let effects = run.tap(relabel);
    assert_eq!(said(&effects).len(), 4, "a few targets: each written");
    assert_eq!(run.record.ended(), None);
    let (mut run, relabel) = start(100);
    let effects = run.tap(relabel);
    assert!(effects.iter().all(|effect| !matches!(effect, Effect::Scene { .. })), "nothing written: {}", said(&effects).len());
    assert!(matches!(run.record.ended(), Some(Ending::Fault(_))), "{:?}", run.record.ended());
}

/// A `ValueKind::Face` target on a made element and on a placed use's
/// `site_targets` resolves weight and slant through `Tables::faces` and writes
/// `CommandValue::Asset(name)` by created id, including when hidden and shown
/// again or changed while hidden.
#[test]
fn face_targets_write_asset_names_on_made_elements_and_placed_sites() {
    let mut b = Builder::new("app", "faces", 1);
    let boolean = b.boolean();
    let text = b.text();
    let reg = b.string("assets/brand.ttf");
    let bold = b.string("assets/brand-bold.ttf");
    let italic = b.string("assets/brand-italic.ttf");
    let face_table = b.face(&[
        primer_plan::FaceSlot { weights: (400.0, 400.0), italic: false, asset: reg },
        primer_plan::FaceSlot { weights: (700.0, 700.0), italic: false, asset: bold },
        primer_plan::FaceSlot { weights: (400.0, 400.0), italic: true, asset: italic },
    ]);

    let child = b.component("Child");
    let child_style = b.object(child, "style");
    b.element(
        child,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 1, parent: None, object: None, constants: &[] },
            MadeObject { kind: 137, parent: Some(0), object: Some(child_style), constants: &[(279, EngineValue::Asset(reg))] },
        ],
    );

    let sheet = b.component("Sheet");
    let shown = b.own_slot(sheet, "shown", boolean, |e| { e.boolean(true); });
    let face = b.own_slot(sheet, "face", text, |e| { e.text("400 normal"); });
    let toggle = b.component_action(sheet, "toggle", &[], |e| { e.own(shown).not().store_own(shown); });
    let make_bold = b.component_action(sheet, "bold", &[], |e| { e.text("700 normal").store_own(face); });
    let make_italic = b.component_action(sheet, "italic", &[], |e| { e.text("400 italic").store_own(face); });
    let [root, card, site_obj, btn_toggle, btn_bold, btn_italic] =
        ["root", "card", "site_obj", "btn_toggle", "btn_bold", "btn_italic"].map(|name| b.object(sheet, name));

    let r_arm = b.region(sheet, RegionKind::If, root, |e| { e.own(shown); }, &[Arm::Created(card)]);
    b.seat(r_arm, Seat { after: None, order: 0 });
    let arm_el = b.element(
        sheet,
        ElementAt::Arm(b.arm_of(r_arm, 0).unwrap()),
        &[
            MadeObject { kind: 1, parent: None, object: Some(card), constants: &[] },
            MadeObject { kind: 137, parent: Some(0), object: None, constants: &[(279, EngineValue::Asset(reg))] },
        ],
    );
    b.bind_made(
        sheet,
        card,
        "face",
        &[MadeTarget { element: arm_el, position: 1, property: 279, kind: ValueKind::Face(face_table) }],
        |e| { e.own(face); },
    );

    let r_use = b.use_of(sheet, root, Arm::Placed(child, &[]));
    b.seat(r_use, Seat { after: None, order: 1 });
    let use_arm = b.arm_of(r_use, 0).unwrap();
    b.bind_site(
        sheet,
        site_obj,
        "face",
        &[primer_plan::SiteTarget { arm: use_arm, root: 0, position: 1, property: 279, kind: ValueKind::Face(face_table) }],
        |e| { e.own(face); },
    );

    let h_toggle = b.on(sheet, btn_toggle, "tap", &[], Does::Action(toggle), &[]);
    let h_bold = b.on(sheet, btn_bold, "tap", &[], Does::Action(make_bold), &[]);
    let h_italic = b.on(sheet, btn_italic, "tap", &[], Does::Action(make_italic), &[]);
    let route = b.route("sheet", sheet, Presentation::Push);
    let open = b.action("open", &[], &[], |e| { e.go(route, false); });
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("face plan loads");
    let record = Record::new(&plan, RecordId(1)).unwrap();
    let mut run = Run { plan, record, view: View::default(), now: 1_000 };

    let start = run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    let start_said = said(&start);
    assert!(start_said.iter().any(|line| line == "set 2 279 asset assets/brand.ttf"), "{start_said:?}");
    assert!(start_said.iter().any(|line| line == "set 4 279 asset assets/brand.ttf"), "{start_said:?}");

    // Change while shown: both arm target (id 2) and placed site target (id 4) switch to bold.
    let bold_fx = run.tap(h_bold);
    assert_eq!(
        said(&bold_fx),
        vec!["set 2 279 asset assets/brand-bold.ttf", "set 4 279 asset assets/brand-bold.ttf"]
    );

    // Hide arm, change face while hidden, then show arm again: new created style gets italic immediately.
    let _ = run.tap(h_toggle);
    let italic_fx = run.tap(h_italic);
    assert_eq!(said(&italic_fx), vec!["set 4 279 asset assets/brand-italic.ttf"]);
    let show_fx = run.tap(h_toggle);
    let show_said = said(&show_fx);
    assert!(show_said.iter().any(|line| line == "set 6 279 asset assets/brand-italic.ttf"), "{show_said:?}");
}

/// Regression (Codex review on PR #10070): a placed component with a command-route
/// follow motion caches its parentless definition parts on its owning artboard
/// rather than on the placed child's own `ComponentView`. Unmounting and remounting
/// the placed child repeatedly creates the follow definition once and reuses that
/// definition id on every subsequent `PlayFollow`.
#[test]
fn placed_child_follow_definition_is_cached_on_owning_artboard_across_remounts() {
    use primer_plan::{FollowId, FollowRef, MadeFollowPart};

    let mut b = Builder::new("app", "placed-follow-cache", 1);
    let boolean = b.boolean();

    // Placed child component `Deck` with one made card + DragSource and one follow.
    let deck = b.component("Deck");
    let card_obj = b.object(deck, "card");
    let card = b.element(
        deck,
        ElementAt::Instance { holder: ROOT, seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 409, parent: None, object: Some(card_obj), constants: &[] },
            MadeObject { kind: 60007, parent: Some(0), object: None, constants: &[] },
        ],
    );
    b.follow(
        deck,
        None,
        &[
            MadeFollowPart { kind: 31, constants: &[(55, EngineValue::Unsigned(1000))] },
            MadeFollowPart { kind: 60006, constants: &[(60040, EngineValue::Number(80.0))] },
        ],
        0,
        &[FollowRef::Made { element: card, position: 0 }],
        FollowRef::Made { element: card, position: 1 },
    );

    // Parent `Page` toggles a conditional placed `use` of `Deck`.
    let page = b.component("Page");
    b.own_slot(page, "open", boolean, |e| {
        e.boolean(true);
    });
    let flip = b.component_action(page, "flip", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let holder = b.object(page, "holder");
    let button = b.object(page, "button");
    let r0 = b.region(
        page,
        RegionKind::If,
        holder,
        |e| {
            e.own(0);
        },
        &[Arm::Placed(deck, &[])],
    );
    b.seat(r0, Seat { after: None, order: 0 });
    let flip_handler = b.on(page, button, "tap", &[], Does::Action(flip), &[]);

    let route = b.route("page", page, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("placed follow plan loads");
    let record = Record::new(&plan, RecordId(1)).unwrap();
    let mut run = Run { plan, record, view: View::default(), now: 1_000 };

    let parentless_creates = |effects: &[Effect]| -> Vec<u64> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { writes, .. } => Some(writes.iter()),
                _ => None,
            })
            .flatten()
            .filter_map(|w| match w {
                Write::Create { id, parent: None, .. } => Some(*id),
                _ => None,
            })
            .collect()
    };
    let play_follows = |effects: &[Effect]| -> Vec<(u64, u64)> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { writes, .. } => Some(writes.iter()),
                _ => None,
            })
            .flatten()
            .filter_map(|w| match w {
                Write::PlayFollow { motion, definition, .. } => Some((*motion, *definition)),
                _ => None,
            })
            .collect()
    };
    let ends = |effects: &[Effect]| -> Vec<u64> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { writes, .. } => Some(writes.iter()),
                _ => None,
            })
            .flatten()
            .filter_map(|w| match w {
                Write::End { motion, .. } => Some(*motion),
                _ => None,
            })
            .collect()
    };

    // Initial mount creates the 2 parentless definition parts once on the owning artboard.
    let e0 = run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    assert_eq!(run.record.ended(), None);
    let defs0 = parentless_creates(&e0);
    assert_eq!(defs0.len(), 2, "initial mount creates the 2 parentless follow definition parts");
    let plays0 = play_follows(&e0);
    assert_eq!(plays0.len(), 1, "initial mount plays the follow motion once");
    let (motion0, def_id) = plays0[0];
    assert_eq!(def_id, defs0[0], "PlayFollow references the LinearAnimation part id");
    assert_eq!(
        run.view.instances[0].state.as_ref().unwrap().follow_defs,
        vec![(FollowId(0), def_id)],
        "follow definition is cached on the owning artboard"
    );
    assert!(
        run.view.instances[0].nested[0].state.follow_defs.is_empty(),
        "placed child keeps no follow_defs of its own"
    );

    // Hide and remount twice: End stops each prior motion, zero new definition parts
    // are created, and each PlayFollow reuses the exact cached `def_id`.
    let mut prev_motion = motion0;
    for round in 0..2 {
        let hide = run.tap(flip_handler);
        assert_eq!(run.record.ended(), None, "round {round} hide stays live");
        assert_eq!(ends(&hide), vec![prev_motion], "round {round} hide ends live follow motion");
        assert!(parentless_creates(&hide).is_empty(), "round {round} hide creates no definitions");
        assert_eq!(
            run.view.instances[0].state.as_ref().unwrap().follow_defs,
            vec![(FollowId(0), def_id)],
            "round {round} hide preserves cached follow definition on owning artboard"
        );

        let show = run.tap(flip_handler);
        assert_eq!(run.record.ended(), None, "round {round} remount stays live");
        assert!(
            parentless_creates(&show).is_empty(),
            "round {round} remount creates ZERO duplicate follow definition parts"
        );
        let plays = play_follows(&show);
        assert_eq!(plays.len(), 1, "round {round} remount starts PlayFollow");
        assert_eq!(plays[0].1, def_id, "round {round} remount reuses cached definition id");
        assert_ne!(plays[0].0, prev_motion, "round {round} remount gets fresh motion id");
        assert!(
            run.view.instances[0].nested[0].state.follow_defs.is_empty(),
            "round {round} remounted placed child keeps no follow_defs of its own"
        );
        prev_motion = plays[0].0;
    }
}

/// Regression (UNIV-8296 P1 #1): `start_from` charges `follows_len` before
/// allocating `follow_motions`, and `fits`/`measured` include
/// `follow_motions.len()` in both work and cumulative `MAX_VIEW_SIZE` so an
/// untrusted plan with many inactive `follows` mounted across `for` rows
/// cannot bypass view/step budgets.
#[test]
fn follow_motions_allocation_is_charged_and_counted_in_view_size() {
    use nux_machine::{ComponentView, InstanceView, Key, Nested, RowItem, Step};
    use primer_plan::{FollowRef, MadeFollowPart, Number, RegionId, Value};

    let build_plan = |follows_per_row: usize, group_count: usize| -> Plan {
        let mut b = Builder::new("app", "follow-motions-budget", 1);
        let boolean = b.boolean();
        let number = b.number();

        let row = b.component("Row");
        b.own_slot(row, "active", boolean, |e| {
            e.boolean(false);
        });
        let holder = b.object(row, "holder");
        let arm_obj = b.object(row, "card");
        let r0 = b.region(
            row,
            RegionKind::If,
            holder,
            |e| {
                e.own(0);
            },
            &[Arm::Created(arm_obj)],
        );
        b.seat(r0, Seat { after: None, order: 0 });
        let arm_id = ArmId(0);
        let card = b.element(
            row,
            ElementAt::Arm(arm_id),
            &[
                MadeObject { kind: 409, parent: None, object: Some(arm_obj), constants: &[] },
                MadeObject { kind: 60007, parent: Some(0), object: None, constants: &[] },
            ],
        );
        for _ in 0..follows_per_row {
            b.follow(
                row,
                Some(arm_id),
                &[
                    MadeFollowPart { kind: 31, constants: &[(55, EngineValue::Unsigned(1000))] },
                    MadeFollowPart { kind: 60006, constants: &[(60040, EngineValue::Number(80.0))] },
                ],
                0,
                &[FollowRef::Made { element: card, position: 0 }],
                FollowRef::Made { element: card, position: 1 },
            );
        }

        // Region 1: each Group mounts 100 Rows (100 <= MAX_ROWS = 256).
        let group = b.component("Group");
        let group_holder = b.object(group, "rows");
        b.for_each(
            group,
            group_holder,
            number,
            |e| {
                for i in 0..100u32 {
                    e.number(f64::from(i));
                }
                e.list(100);
            },
            |e| {
                e.param(0);
            },
            Arm::Component(row, &[]),
        );

        // Region 2: Page mounts `group_count` Groups via a root slot (0 at rest so admission passes).
        let page = b.component("Page");
        let num_list = b.list(number);
        let groups_slot = b.slot("groups", num_list, |e| {
            e.list(0);
        });
        let groups_prop = b.value_prop(page, "groups", num_list);
        let page_holder = b.object(page, "list");
        b.for_each(
            page,
            page_holder,
            number,
            move |e| {
                e.prop(groups_prop);
            },
            |e| {
                e.param(0);
            },
            Arm::Component(group, &[]),
        );

        let route = b.route("page", page, Presentation::Push);
        b.fill_value(route, groups_prop, move |e| {
            e.slot(groups_slot);
        });
        let open = b.action("open", &[], &[groups_slot], move |e| {
            for i in 0..group_count {
                e.number(i as f64);
            }
            e.list(u16::try_from(group_count).unwrap());
            e.store(groups_slot);
            e.go(route, false);
        });
        let entry = b.entry(open, &[]);
        b.entry_on_event(entry, Place::Client, "go");

        load_plan(b.finish(), &Provides::nothing()).expect("plan loads")
    };

    // 1a. Live run: 20 groups x 100 rows x 1,200 inactive follows = 2,400,000 follow_motions
    //     (> MAX_VIEW_SIZE = 2,097,152, < MAX_VIEW_STEPS = 4,194,304).
    //     `measured` trips a view-size fault cleanly instead of returning an oversized view.
    let plan_size = build_plan(1_200, 20);
    let record_size = Record::new(&plan_size, RecordId(1)).unwrap();
    let mut run_size = Run { plan: plan_size, record: record_size, view: View::default(), now: 1_000 };
    let _ = run_size.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    assert!(
        matches!(run_size.record.ended(), Some(Ending::Fault(_))),
        "exceeding MAX_VIEW_SIZE via inactive follow_motions must fault: {:?}",
        run_size.record.ended()
    );

    // 1b. Live run: 36 groups x 100 rows x 1,200 inactive follows = 4,320,000 follow_motions
    //     (> MAX_VIEW_STEPS = 4,194,304).
    //     `start_from` charges `follows_len` before allocating and trips StepLimit cleanly.
    let plan_steps = build_plan(1_200, 36);
    let record_steps = Record::new(&plan_steps, RecordId(1)).unwrap();
    let mut run_steps = Run { plan: plan_steps, record: record_steps, view: View::default(), now: 1_000 };
    let _ = run_steps.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    assert!(
        matches!(run_steps.record.ended(), Some(Ending::Fault(_))),
        "exceeding MAX_VIEW_STEPS via inactive follow_motions allocation must fault: {:?}",
        run_steps.record.ended()
    );

    // 2. Caller-supplied oversized View on a live started Record:
    //    20 groups x 100 rows x 1,200 follow_motions = 2,400,000 > MAX_VIEW_SIZE (2,097,152).
    //    On a no-op Wake (groups_slot unchanged), `fits` must reject this view and
    //    reset Instance(1) fresh instead of keeping the 2,020-node tampered tree.
    let plan2 = build_plan(1_200, 0);
    let record2 = Record::new(&plan2, RecordId(1)).unwrap();
    let mut run2 = Run { plan: plan2, record: record2, view: View::default(), now: 1_000 };
    let _ = run2.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    assert!(run2.record.ended().is_none(), "0-group start must succeed cleanly");
    assert_eq!(run2.view.instances.len(), 1);
    let live_instance = run2.view.instances[0].instance;

    let mut nested = Vec::with_capacity(20 * 101);
    for g in 0..20u32 {
        let g_val = Value::Number(Number::new(f64::from(g)).unwrap());
        let group_idx = u32::try_from(nested.len()).unwrap();
        nested.push(Nested {
            parent: None,
            step: Step { region: RegionId(2), key: Key::Row(g_val.clone()) },
            state: ComponentView {
                slots: vec![],
                props: vec![],
                item: Some(RowItem { item: g_val, index: g }),
                written: vec![],
                inputs: vec![],
                showing: vec![Some(100)],
                made: vec![None],
                made_with: None,
                exit_defs: vec![],
                follow_defs: vec![],
                follow_motions: vec![],
                motion_defs: vec![],
                live_motions: vec![],
                carry_easing: None,
                carry_defs: None,
                shared_defs: vec![],
                fresh: false,
            },
        });
        for r in 0..100u32 {
            let r_val = Value::Number(Number::new(f64::from(r)).unwrap());
            nested.push(Nested {
                parent: Some(group_idx),
                step: Step { region: RegionId(1), key: Key::Row(r_val.clone()) },
                state: ComponentView {
                    slots: vec![Value::Bool(false)],
                    props: vec![],
                    item: Some(RowItem { item: r_val, index: r }),
                    written: vec![],
                    inputs: vec![],
                    showing: vec![None],
                    made: vec![None],
                    made_with: None,
                    exit_defs: vec![],
                    follow_defs: vec![],
                    follow_motions: vec![None; 1_200],
                    motion_defs: vec![],
                    live_motions: vec![],
                    carry_easing: None,
                    carry_defs: None,
                    shared_defs: vec![],
                    fresh: false,
                },
            });
        }
    }
    let oversized_view = View {
        instances: vec![InstanceView {
            instance: live_instance,
            state: Some(ComponentView {
                slots: vec![],
                props: vec![Value::List(vec![])],
                item: None,
                written: vec![],
                inputs: vec![],
                showing: vec![Some(20)],
                made: vec![None],
                made_with: None,
                exit_defs: vec![],
                follow_defs: vec![],
                follow_motions: vec![],
                motion_defs: vec![],
                live_motions: vec![],
                carry_easing: None,
                carry_defs: None,
                shared_defs: vec![],
                fresh: false,
            }),
            nested,
            place: Default::default(),
            next_id: 1,
            asleep: false,
        }],
        left: vec![],
        environment: Default::default(),
        shared_surface: false,
    };
    let e_wake = Event {
        now: Moment(2_000),
        side: Side::Client,
        plan: run2.plan.name(),
        generation: run2.record.generation(),
        kind: EventKind::Wake,
    };
    let out = step(&run2.plan, run2.record, oversized_view, e_wake);
    assert!(out.record.ended().is_none(), "settling an oversized view resets it instead of faulting");
    assert_eq!(
        out.view.instances[0].nested.len(),
        0,
        "fits must reject oversized follow_motions view and reset the instance to 0 rows"
    );
}

/// `RegionKind::Children` + `ArmRow::slot`: a forwarded slot (`Sheet -> Outer -> Card -> children`)
/// seats the passed content between `Card`'s header and footer, routes a tap inside the slot back
/// to `Sheet`'s action (skipping `Card` and `Outer`), updates slot props live, toggles cleanly
/// when `children` is conditional, and survives `settle` unchanged at every step.
#[test]
fn children_slot_forwarding_order_live_updates_press_and_toggle() {
    use nux_machine::{Instance, Key, Step, settle};
    use primer_plan::{ArmFill, HandlerId};

    let mut b = Builder::new("app", "children_slot", 1);
    let boolean = b.boolean();
    let text = b.text();

    // Card: box containing [header (object 1), if open { children } (after header), footer (object 2)].
    let card = b.component("Card");
    let card_open = b.own_slot(card, "open", boolean, |e| { e.boolean(true); });
    let card_toggle = b.component_action(card, "toggle", &[], |e| { e.own(card_open).not().store_own(card_open); });
    let card_box = b.object(card, "box");
    let card_btn = b.object(card, "btn");
    b.element(
        card,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 409, parent: None, object: Some(card_box), constants: &[] },
            MadeObject { kind: 134, parent: Some(0), object: Some(card_btn), constants: &[] },
            MadeObject { kind: 134, parent: Some(0), object: None, constants: &[] },
        ],
    );
    let card_children = b.children_when(card, card_box, Seat { after: Some(card_btn), order: 0 }, |e| { e.own(card_open); });
    let h_card_toggle = b.on(card, card_btn, "tap", &[], Does::Action(card_toggle), &[]);

    // OuterSlot: synthetic slot fill passed by Outer into Card; forwards Outer's own children.
    let outer_slot = b.component("OuterSlot");
    let outer_slot_children = b.children(outer_slot, ObjectId(0), Seat { after: None, order: 0 });

    // Outer: places Card and passes OuterSlot as its slot.
    let outer = b.component("Outer");
    let outer_use_card = b.use_of(outer, ObjectId(0), Arm::Placed(card, &[]));
    b.seat(outer_use_card, Seat { after: None, order: 0 });
    let outer_card_arm = b.arm_of(outer_use_card, 0).unwrap();
    b.arm_slot(outer_card_arm, outer_slot, &[]);

    // SheetSlot: content passed by Sheet into Outer; reads `label` prop and calls `on_tap` prop.
    let sheet_slot = b.component("SheetSlot");
    let p_label = b.value_prop(sheet_slot, "label", text);
    let p_tap = b.action_prop(sheet_slot, "on_tap", &[]);
    let slot_text = b.object(sheet_slot, "slot_text");
    let slot_el = b.element(
        sheet_slot,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 135, parent: None, object: Some(slot_text), constants: &[] }],
    );
    b.bind_made(
        sheet_slot,
        slot_text,
        "text",
        &[MadeTarget { element: slot_el, position: 0, property: 268, kind: ValueKind::Text }],
        |e| { e.prop(p_label); },
    );
    let h_slot_tap: HandlerId = b.on(sheet_slot, slot_text, "tap", &[], Does::Prop(p_tap), &[]);

    // Sheet: owns `label` slot and `bump` action; places Outer with SheetSlot.
    let sheet = b.component("Sheet");
    let label = b.own_slot(sheet, "label", text, |e| { e.text("before"); });
    let bump = b.component_action(sheet, "bump", &[], |e| { e.text("after").store_own(label); });
    let root = b.object(sheet, "root");
    let r_outer = b.use_of(sheet, root, Arm::Placed(outer, &[]));
    b.seat(r_outer, Seat { after: None, order: 0 });
    let outer_arm = b.arm_of(r_outer, 0).unwrap();
    let fill_label = move |e: &mut primer_plan::Emitter<'_>| { e.own(label); };
    b.arm_slot(
        outer_arm,
        sheet_slot,
        &[
            ArmFill::Value(&fill_label),
            ArmFill::Action(Does::Action(bump), &[]),
        ],
    );

    let route = b.route("sheet", sheet, Presentation::Push);
    let open = b.action("open", &[], &[], |e| { e.go(route, false); });
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("children slot plan loads");
    let record = Record::new(&plan, RecordId(1)).unwrap();
    let mut run = Run { plan, record, view: View::default(), now: 1_000 };

    // Start: Card creates box(1), header(2), footer(3); then OuterSlot -> SheetSlot creates slot_text(4)
    // inside box(1) right after header(2) (before footer(3)), and sets its text to "before".
    let start_fx = run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    let start_said = said(&start_fx);
    assert!(start_said.iter().any(|s| s == "create 1 kind 409 in before first"), "{start_said:?}");
    assert!(start_said.iter().any(|s| s == "create 2 kind 134 in 1 first"), "{start_said:?}");
    assert!(start_said.iter().any(|s| s == "create 3 kind 134 in 1 after 2"), "{start_said:?}");
    assert!(start_said.iter().any(|s| s == "create 4 kind 135 in 1 after 2"), "{start_said:?}");
    assert!(start_said.iter().any(|s| s == "set 4 268 \"before\""), "{start_said:?}");
    assert_eq!(settle(&run.plan, &run.record, run.view.clone()), run.view);

    // Press inside SheetSlot: path is Sheet -> Outer -> Card -> card_children -> outer_slot_children.
    let slot_path = vec![
        Step { region: r_outer, key: Key::Arm(0) },
        Step { region: outer_use_card, key: Key::Arm(0) },
        Step { region: card_children, key: Key::Arm(0) },
        Step { region: outer_slot_children, key: Key::Arm(0) },
    ];
    let tap_fx = run.deliver(EventKind::Scene {
        instance: Instance(1),
        path: slot_path,
        heard: nux_machine::Heard::Handler(h_slot_tap),
        values: vec![],
    });
    assert_eq!(said(&tap_fx), vec!["set 4 268 \"after\""]);
    assert_eq!(settle(&run.plan, &run.record, run.view.clone()), run.view);

    // Toggle Card's `open` off: drops slot_text(4).
    let card_path = vec![
        Step { region: r_outer, key: Key::Arm(0) },
        Step { region: outer_use_card, key: Key::Arm(0) },
    ];
    let hide_fx = run.deliver(EventKind::Scene {
        instance: Instance(1),
        path: card_path.clone(),
        heard: nux_machine::Heard::Handler(h_card_toggle),
        values: vec![],
    });
    assert_eq!(said(&hide_fx), vec!["drop 4"]);
    assert_eq!(settle(&run.plan, &run.record, run.view.clone()), run.view);

    // Toggle Card's `open` back on: creates fresh slot_text(5) after header(2) with "after".
    let show_fx = run.deliver(EventKind::Scene {
        instance: Instance(1),
        path: card_path,
        heard: nux_machine::Heard::Handler(h_card_toggle),
        values: vec![],
    });
    let show_said = said(&show_fx);
    assert!(show_said.iter().any(|s| s == "create 5 kind 135 in 1 after 2"), "{show_said:?}");
    assert!(show_said.iter().any(|s| s == "set 5 268 \"after\""), "{show_said:?}");
    assert_eq!(settle(&run.plan, &run.record, run.view.clone()), run.view);
}

#[test]
fn placed_for_reconciles_inserts_reorders_deletes_and_site_targets() {
    use primer_plan::{ArmFill, ExitObject, ExitTargetRow, Value};

    let mut b = Builder::new("app", "placed_for", 1);
    let text = b.text();
    let list_text = b.list(text);
    let number = b.number();

    // Row component with one root box + text child, plus an exit animation.
    let row = b.component("Row");
    b.value_prop(row, "label", text);
    let row_root = b.object(row, "box");
    let row_text = b.object(row, "text");
    let row_el = b.element(
        row,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 1, parent: None, object: Some(row_root), constants: &[] },
            MadeObject { kind: 134, parent: Some(0), object: Some(row_text), constants: &[] },
        ],
    );
    b.bind_made(
        row,
        row_text,
        "text",
        &[MadeTarget { element: row_el, position: 1, property: 268, kind: ValueKind::Text }],
        |e| {
            e.prop(0);
        },
    );
    b.exit_animation(
        row_el,
        0,
        vec![ExitObject { kind: 31, constants: Vec::new() }],
        vec![ExitTargetRow { element: row_el, position: 0 }],
    );

    let sheet = b.component("Sheet");
    let items_slot = b.own_slot(sheet, "items", list_text, |e| {
        e.text("a").text("b").list(2);
    });
    let width_slot = b.own_slot(sheet, "w", number, |e| {
        e.number(100.0);
    });
    let root = ROOT;
    let before = b.object(sheet, "before");
    let site_obj = b.object(sheet, "");
    let btn = b.object(sheet, "btn");

    let for_region = b.for_each(
        sheet,
        root,
        text,
        |e| {
            e.own(items_slot);
        },
        |e| {
            e.param(0);
        },
        Arm::Placed(
            row,
            &[ArmFill::Value(&|e| {
                e.param(0);
            })],
        ),
    );
    b.seat(for_region, Seat { after: Some(before), order: 0 });
    let for_arm = b.arm_of(for_region, 0).unwrap();
    b.site_constant(for_arm, 0, 0, 5, EngineValue::Number(12.0));
    b.bind_site(
        sheet,
        site_obj,
        "width",
        &[primer_plan::SiteTarget { arm: for_arm, root: 0, position: 0, property: 4, kind: ValueKind::Number }],
        |e| {
            e.own(width_slot);
        },
    );

    let set_items = b.component_action(sheet, "set_items", &[("next", list_text)], |e| {
        e.param(0);
        e.store_own(items_slot);
    });
    let set_w = b.component_action(sheet, "set_w", &[("next", number)], |e| {
        e.param(0);
        e.store_own(width_slot);
    });
    let h_items = b.on(sheet, btn, "items", &[("next", list_text)], Does::Action(set_items), &[&|e| {
        e.param(0);
    }]);
    let h_w = b.on(sheet, btn, "w", &[("next", number)], Does::Action(set_w), &[&|e| {
        e.param(0);
    }]);

    let route = b.route("sheet", sheet, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("placed for plan loads");
    let record = Record::new(&plan, RecordId(1)).unwrap();
    let mut run = Run { plan, record, view: View::default(), now: 1_000 };

    // 1. Initial mount ["a", "b"]: 0 moves, seated after `before` then after row "a" (id 1).
    let start = run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    let s = said(&start);
    assert!(s.iter().all(|l| !l.starts_with("move ")), "initial mount emits 0 moves: {s:?}");
    assert!(s.contains(&"create 1 kind 1 in root after before".to_owned()), "{s:?}");
    // Exit def created once on first row (id 3), so row "b" starts at id 4.
    assert!(s.contains(&"create 4 kind 1 in root after 1".to_owned()), "{s:?}");
    assert!(s.contains(&"set 1 4 100".to_owned()) && s.contains(&"set 4 4 100".to_owned()), "{s:?}");
    assert!(s.contains(&"set 1 5 12".to_owned()) && s.contains(&"set 4 5 12".to_owned()), "{s:?}");

    // Helper to send a new list to the sheet.
    let send_list = |run: &mut Run, items: &[&str]| {
        let list = Value::List(items.iter().map(|s| Value::text(*s)).collect());
        run.deliver(EventKind::Scene {
            instance: Instance(1),
            path: vec![],
            heard: Heard::Handler(h_items),
            values: vec![list],
        })
    };

    // 2. Prepend + middle insert + append: ["z", "a", "m", "b", "y"] -> 0 moves!
    let fx = send_list(&mut run, &["z", "a", "m", "b", "y"]);
    let s = said(&fx);
    assert!(s.iter().all(|l| !l.starts_with("move ")), "pure inserts emit 0 moves: {s:?}");
    // "z" (id 6) after before; "m" (id 8) after 1 ("a"); "y" (id 10) after 4 ("b").
    assert!(s.contains(&"create 6 kind 1 in root after before".to_owned()), "{s:?}");
    assert!(s.contains(&"create 8 kind 1 in root after 1".to_owned()), "{s:?}");
    assert!(s.contains(&"create 10 kind 1 in root after 4".to_owned()), "{s:?}");
    // New rows also receive site_targets width=100!
    assert!(s.contains(&"set 6 4 100".to_owned()) && s.contains(&"set 8 4 100".to_owned()) && s.contains(&"set 10 4 100".to_owned()), "{s:?}");

    // 3. Reorder + delete ("m" deleted with exit def 3!) + insert ("n" new):
    // From ["z"(6), "a"(1), "m"(8), "b"(4), "y"(10)] -> ["y"(10), "n"(new 12), "b"(4), "z"(6), "a"(1)]
    // Surviving old order mapped to new indices: z->3, a->4, b->2, y->0.
    // LIS of [3, 4, 2, 0] is [3, 4] (z, a stay!). Only y(10) and b(4) move; n(12) is new and NEVER moves!
    let fx = send_list(&mut run, &["y", "n", "b", "z", "a"]);
    let s = said(&fx);
    assert!(s.contains(&"drop 8 exit 3 [8]".to_owned()), "deleted row plays exit: {s:?}");
    // New row "n" (id 12) created right after `before` (since y(10) hasn't moved yet); NEVER moved!
    assert!(s.contains(&"create 12 kind 1 in root after before".to_owned()), "{s:?}");
    assert!(s.iter().all(|l| !l.starts_with("move 12 ")), "new object must never move: {s:?}");
    // Exact minimal moves: y(10) after before, b(4) after 12 ("n"); z(6) and a(1) stay stationary!
    let moves: Vec<&String> = s.iter().filter(|l| l.starts_with("move ")).collect();
    assert_eq!(moves, vec!["move 10 in root after before", "move 4 in root after 12"], "{s:?}");

    // 4. Site target update writes to all 5 live rows.
    let fx = run.deliver(EventKind::Scene {
        instance: Instance(1),
        path: vec![],
        heard: Heard::Handler(h_w),
        values: vec![Value::number(250.0).unwrap()],
    });
    let s = said(&fx);
    for id in [10, 12, 4, 6, 1] {
        assert!(s.contains(&format!("set {id} 4 250")), "row {id} missing site update: {s:?}");
    }
}

/// Command-route motions (`Play` / `Bind` / `MotionInput` / `End`):
/// 1. A placed child with `has_events == false` caches its definition on the
///    owning artboard (`motion_defs`) and reuses it across hide/remount rounds.
/// 2. A placed child with `has_events == true` allocates a fresh definition per
///    live motion and rewrites `EventBase` (`kind == 128`, key `4`) names to
///    `#m <def_base> <orig>` so sibling placed children never collide.
/// 3. An animator motion on a component emits `MotionInput` on initial `Play`
///    and only again when the input value changes, plus `Bind` when an arm
///    target opens or reopens.
#[test]
fn command_motions_cache_defs_tag_placed_events_and_bind_inputs() {
    use nux_machine::{CommandValue, Effect, Write};
    use primer_plan::{Arm, Builder, Does, ElementAt, EngineValue, EntryId, MadeMotionPart, MadeObject, MotionId, MotionTarget, ObjectId, Place, Presentation, Provides, RegionKind, Seat};

    let mut b = Builder::new("app", "x", 1);
    let bool_ty = b.boolean();

    // Child 1 (`QuietChild`): placed child with `has_events == false` -> caches def on Page.
    let quiet = b.component("QuietChild");
    let q_root = b.object(quiet, "q");
    let q_el = b.element(
        quiet,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, object: Some(q_root), constants: &[] }],
    );
    b.motion(
        quiet,
        None,
        &[MadeMotionPart { kind: 53, constants: &[] }],
        0,
        &[MotionTarget::Made { element: q_el, position: 0 }],
        &[],
        false,
    );

    // Child 2 (`EventChild`): placed child with `has_events == true` -> fresh def + `#m <def_base> <orig>`.
    let ev_child = b.component("EventChild");
    let e_root = b.object(ev_child, "e");
    let e_el = b.element(
        ev_child,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, object: Some(e_root), constants: &[] }],
    );
    let ev_name = b.string("animationend 1");
    b.motion(
        ev_child,
        None,
        &[
            MadeMotionPart { kind: 128, constants: &[(4, EngineValue::Text(ev_name))] },
            MadeMotionPart { kind: 53, constants: &[] },
        ],
        1,
        &[MotionTarget::Made { element: e_el, position: 0 }],
        &[],
        true,
    );

    // Page: toggles `shown` (arms for QuietChild, EventChild, and a box targeted by Page's animator)
    // and toggles `busy` (drives Page's animator `MotionInput`).
    let page = b.component("Page");
    b.own_slot(page, "shown", bool_ty, |e| {
        e.boolean(true);
    });
    b.own_slot(page, "busy", bool_ty, |e| {
        e.boolean(false);
    });
    let flip_shown = b.component_action(page, "flip_shown", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let flip_busy = b.component_action(page, "flip_busy", &[], |e| {
        e.own(1).not().store_own(1);
    });
    b.input(page, ObjectId(0), "nux.move 0", bool_ty, |e| {
        e.own(1);
    });
    let holder = b.object(page, "holder");
    let btn_shown = b.object(page, "btn_shown");
    let btn_busy = b.object(page, "btn_busy");
    let arm_box_obj = b.object(page, "arm_box");
    let r_quiet = b.region(
        page,
        RegionKind::If,
        holder,
        |e| {
            e.own(0);
        },
        &[Arm::Placed(quiet, &[])],
    );
    b.seat(r_quiet, Seat { after: None, order: 0 });
    let r_ev = b.region(
        page,
        RegionKind::If,
        holder,
        |e| {
            e.own(0);
        },
        &[Arm::Placed(ev_child, &[])],
    );
    b.seat(r_ev, Seat { after: None, order: 1 });
    let r_ev2 = b.region(
        page,
        RegionKind::If,
        holder,
        |e| {
            e.own(0);
        },
        &[Arm::Placed(ev_child, &[])],
    );
    b.seat(r_ev2, Seat { after: None, order: 2 });
    let r_box = b.region(
        page,
        RegionKind::If,
        holder,
        |e| {
            e.own(0);
        },
        &[Arm::Created(arm_box_obj)],
    );
    b.seat(r_box, Seat { after: None, order: 3 });
    let arm_box = b.arm_of(r_box, 0).unwrap();
    let arm_el = b.element(
        page,
        ElementAt::Arm(arm_box),
        &[MadeObject { kind: 409, parent: None, object: Some(arm_box_obj), constants: &[] }],
    );
    let page_motion = b.motion(
        page,
        None,
        &[
            MadeMotionPart { kind: 53, constants: &[] },
            MadeMotionPart { kind: 56, constants: &[] },
        ],
        0,
        &[MotionTarget::Made { element: arm_el, position: 0 }],
        &[("nux.move 0", 1)],
        false,
    );
    let h_shown = b.on(page, btn_shown, "tap", &[], Does::Action(flip_shown), &[]);
    let h_busy = b.on(page, btn_busy, "tap", &[], Does::Action(flip_busy), &[]);

    let route = b.route("page", page, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("command motion plan loads");
    let record = Record::new(&plan, RecordId(1)).unwrap();
    let mut run = Run { plan, record, view: View::default(), now: 1_000 };

    let writes_of = |effects: &[Effect]| -> Vec<Write> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { writes, .. } => Some(writes.iter().cloned()),
                _ => None,
            })
            .flatten()
            .collect()
    };

    // Initial mount:
    // - QuietChild caches MotionId(0) once on Page's `motion_defs`
    // - Two concurrent EventChild siblings each get a distinct `def_base` cached
    //   on Page's `motion_defs`, rewriting EventBase name to `#m <def_base> animationend 1`
    // - Page caches `page_motion` on `motion_defs` and writes initial `MotionInput` = 0.0
    let e0 = writes_of(&run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] }));
    assert_eq!(run.record.ended(), None);
    let page_state = run.view.instances[0].state.as_ref().unwrap();
    assert_eq!(page_state.motion_defs.len(), 4, "QuietChild + 2 sibling EventChilds + Page defs cached on owning artboard");
    assert!(page_state.motion_defs.iter().any(|(id, _)| *id == MotionId(0)));
    assert!(page_state.motion_defs.iter().any(|(id, _)| *id == page_motion));
    let ev1_base = run.view.instances[0].nested[1].state.live_motions[0].as_ref().unwrap().def_base;
    let ev2_base = run.view.instances[0].nested[2].state.live_motions[0].as_ref().unwrap().def_base;
    assert_ne!(ev1_base, ev2_base, "concurrent sibling EventChilds get distinct def_base values");
    for base in [ev1_base, ev2_base] {
        let tagged = e0.iter().find_map(|w| match w {
            Write::SetId { id, property: 4, value: CommandValue::Text(s), .. } if *id == base => Some(s.clone()),
            _ => None,
        });
        assert_eq!(tagged.as_deref(), Some(format!("#m {base} animationend 1").as_str()));
    }
    let init_inputs: Vec<_> = e0.iter().filter(|w| matches!(w, Write::MotionInput { .. })).collect();
    assert_eq!(init_inputs.len(), 1, "initial Play writes initial MotionInput once");
    assert!(matches!(init_inputs[0], Write::MotionInput { value: CommandValue::Number(v), .. } if (*v - 0.0).abs() < f32::EPSILON));
    assert_eq!(nux_machine::settle(&run.plan, &run.record, run.view.clone()), run.view);

    // Flip `busy`: emits `MotionInput` = 1.0, NO duplicate Play/Create/Bind.
    let e1 = writes_of(&run.tap(h_busy));
    assert_eq!(run.record.ended(), None);
    let inputs1: Vec<_> = e1.iter().filter(|w| matches!(w, Write::MotionInput { .. })).collect();
    assert_eq!(inputs1.len(), 1, "changing input emits MotionInput once");
    assert!(matches!(inputs1[0], Write::MotionInput { value: CommandValue::Number(v), .. } if (*v - 1.0).abs() < f32::EPSILON));
    assert!(e1.iter().all(|w| !matches!(w, Write::Play { .. } | Write::Bind { .. } | Write::Create { parent: None, .. })));

    // Toggle `shown` off and on 5 times (UNIV-8308 P1 #5: zero definition leak):
    // - QuietChild AND both EventChild siblings reuse cached definitions with ZERO
    //   new parentless `Create` writes and constant `motion_defs.len() == 4`.
    // - Page's animator emits `Bind` for slot 0 when `arm_el` reopens, and does NOT resend `MotionInput`.
    for round in 0..5 {
        let hide = writes_of(&run.tap(h_shown));
        assert_eq!(run.record.ended(), None, "round {round} hide");
        assert_eq!(hide.iter().filter(|w| matches!(w, Write::End { .. })).count(), 3, "round {round}: all 3 child motions end on hide");
        assert!(hide.iter().all(|w| !matches!(w, Write::Bind { .. } | Write::MotionInput { .. })));
        assert_eq!(nux_machine::settle(&run.plan, &run.record, run.view.clone()), run.view);

        let show = writes_of(&run.tap(h_shown));
        assert_eq!(run.record.ended(), None, "round {round} show");
        let new_ev1 = run.view.instances[0].nested[1].state.live_motions[0].as_ref().unwrap().def_base;
        let new_ev2 = run.view.instances[0].nested[2].state.live_motions[0].as_ref().unwrap().def_base;
        assert_eq!((new_ev1, new_ev2), (ev1_base, ev2_base), "round {round}: both sibling EventChilds reuse their cached def_base values");
        assert_eq!(
            show.iter().filter(|w| matches!(w, Write::Create { parent: None, .. })).count(),
            0,
            "round {round}: zero new motion definitions created on remount"
        );
        assert_eq!(
            run.view.instances[0].state.as_ref().unwrap().motion_defs.len(),
            4,
            "round {round}: motion_defs count stays constant"
        );
        assert_eq!(
            show.iter().filter(|w| matches!(w, Write::Bind { slot: 0, .. })).count(),
            1,
            "round {round}: reopening arm_el emits Bind for slot 0 of Page's live animator"
        );
        assert!(
            show.iter().all(|w| !matches!(w, Write::MotionInput { .. })),
            "round {round}: unchanged animator input is not resent on arm reopen"
        );
        assert_eq!(nux_machine::settle(&run.plan, &run.record, run.view.clone()), run.view);
    }
}

/// UNIV-8308 regressions (P1 #4, P1 #8, P2 #9):
/// - Carrying a placed animated component onto a new page registers its carried
///   `def_base` on the destination page so `settle` preserves its state.
/// - Replacing a carry placeholder ends BOTH the placeholder's own live motion
///   AND an inner placed child's live motion inside its made holder (with no
///   duplicate `End` writes).
/// - Pushing a covering route over an animated page puts BOTH the page's and
///   its placed children's `live_motions` into `Write::Sleep { asleep: true }`,
///   and popping wakes them with `asleep: false`.
#[test]
fn carried_animated_component_retains_motion_through_settle_ends_replaced_inner_and_sleeps_on_cover() {
    use nux_machine::{Effect, Instance, Key, Step, Write, settle};
    use primer_plan::{Arm, Builder, Does, ElementAt, EntryId, MadeMotionPart, MadeObject, MotionTarget, ObjectId, Place, Presentation, Provides, Seat};

    let mut b = Builder::new("app", "carry_sleep_motion", 1);

    // Inner: placed animated child mounted inside Card's made box.
    let inner = b.component("Inner");
    let inner_root = b.object(inner, "inner_root");
    let inner_el = b.element(
        inner,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, object: Some(inner_root), constants: &[] }],
    );
    b.motion(
        inner,
        None,
        &[MadeMotionPart { kind: 53, constants: &[] }],
        0,
        &[MotionTarget::Made { element: inner_el, position: 0 }],
        &[],
        false,
    );

    // Card: placed animated component whose made box holds `Inner`.
    let card = b.component("Card");
    let card_root = b.object(card, "card_root");
    let card_el = b.element(
        card,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, object: Some(card_root), constants: &[] }],
    );
    let r_inner = b.use_of(card, card_root, Arm::Placed(inner, &[]));
    b.seat(r_inner, Seat { after: None, order: 0 });
    b.motion(
        card,
        None,
        &[MadeMotionPart { kind: 53, constants: &[] }],
        0,
        &[MotionTarget::Made { element: card_el, position: 0 }],
        &[],
        false,
    );

    // Cover: a covering page pushed on top of Page.
    let cover = b.component("Cover");
    let p_pop = b.action_prop(cover, "on_pop", &[]);
    let cover_root = b.object(cover, "cover_root");
    b.element(
        cover,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, object: Some(cover_root), constants: &[] }],
    );
    let cover_close_btn = b.object(cover, "close");

    // Page: wholly made component with its own motion + placed `Card`.
    let page = b.component("Page");
    let p_push_page = b.action_prop(page, "on_push_page", &[]);
    let p_push_cover = b.action_prop(page, "on_push_cover", &[]);
    let page_root = b.object(page, "page_root");
    let page_btn = b.object(page, "push_btn");
    let page_el = b.element(
        page,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, object: Some(page_root), constants: &[] }],
    );
    let r_card = b.use_of(page, page_root, Arm::Placed(card, &[]));
    b.seat(r_card, Seat { after: None, order: 0 });
    b.motion(
        page,
        None,
        &[MadeMotionPart { kind: 53, constants: &[] }],
        0,
        &[MotionTarget::Made { element: page_el, position: 0 }],
        &[],
        false,
    );

    let route_page = b.route("page", page, Presentation::Fade);
    let route_cover = b.route("cover", cover, Presentation::Fade);
    let open = b.action("open", &[], &[], |e| {
        e.go(route_page, false);
    });
    let push_page = b.action("push_page", &[], &[], |e| {
        e.go(route_page, false);
    });
    let push_cover = b.action("push_cover", &[], &[], |e| {
        e.go(route_cover, false);
    });
    let pop_top = b.action("pop_top", &[], &[], |e| {
        e.back();
    });
    b.fill_action(route_page, p_push_page, push_page, &[]);
    b.fill_action(route_page, p_push_cover, push_cover, &[]);
    b.fill_action(route_cover, p_pop, pop_top, &[]);
    let h_push_page = b.on(page, page_btn, "tap", &[], Does::Prop(p_push_page), &[]);
    let h_push_cover = b.on(page, page_root, "tap", &[], Does::Prop(p_push_cover), &[]);
    let h_pop = b.on(cover, cover_close_btn, "tap", &[], Does::Prop(p_pop), &[]);
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("carry/sleep plan loads");
    let record = Record::new(&plan, RecordId(1)).unwrap();
    let mut run = Run {
        plan,
        record,
        view: View { shared_surface: true, ..View::default() },
        now: 1_000,
    };

    let writes_for = |effects: &[Effect], target: Instance| -> Vec<Write> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == target => Some(writes.iter().cloned()),
                _ => None,
            })
            .flatten()
            .collect()
    };

    // 1. Open Page 1 (`first`), then push Page 2 (`second`).
    let _ = run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    let first = run.view.instances[0].instance;
    let first_page_motion = run.view.instances[0].state.as_ref().unwrap().live_motions[0].as_ref().unwrap().motion;
    let first_card_motion = run.view.instances[0].nested[0].state.live_motions[0].as_ref().unwrap().motion;
    let first_inner_motion = run.view.instances[0].nested[1].state.live_motions[0].as_ref().unwrap().motion;
    let first_card_def = run.view.instances[0].nested[0].state.live_motions[0].as_ref().unwrap().def_base;

    let push_fx = run.tap(h_push_page);
    let second = run.view.instances[1].instance;
    assert_ne!(first, second);
    // P2 #9: pushing Page 2 over Page 1 puts Page 1's own motion + Card's + Inner's to sleep!
    let first_sleep: Vec<u64> = writes_for(&push_fx, first)
        .into_iter()
        .filter_map(|w| match w {
            Write::Sleep { asleep: true, motions, .. } => Some(motions),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(first_sleep.contains(&first_page_motion), "Page motion sleeps on cover: {first_sleep:?}");
    assert!(first_sleep.contains(&first_card_motion), "Card motion sleeps on cover: {first_sleep:?}");
    assert!(first_sleep.contains(&first_inner_motion), "Inner placed child motion sleeps on cover: {first_sleep:?}");

    // 2. Carry Card from `first` into `second`, replacing `second`'s Card + Inner placeholder.
    let replaced_card_motion = run.view.instances[1].nested[0].state.live_motions[0].as_ref().unwrap().motion;
    let replaced_inner_motion = run.view.instances[1].nested[1].state.live_motions[0].as_ref().unwrap().motion;
    let card_path = vec![Step { region: r_card, key: Key::Arm(0) }];
    let carry_fx = run.deliver(EventKind::Carried {
        into: second,
        into_path: card_path.clone(),
        from: first,
        from_path: card_path,
    });
    assert_eq!(run.record.ended(), None);
    // P1 #8: replacing `second`'s placeholder emits End for BOTH replaced Card AND its inner placed child, with NO duplicates.
    let second_ends: Vec<u64> = writes_for(&carry_fx, second)
        .into_iter()
        .filter_map(|w| match w {
            Write::End { motion, .. } => Some(motion),
            _ => None,
        })
        .collect();
    assert_eq!(
        second_ends.iter().filter(|&&m| m == replaced_card_motion).count(),
        1,
        "replaced Card motion ends exactly once: {second_ends:?}"
    );
    assert_eq!(
        second_ends.iter().filter(|&&m| m == replaced_inner_motion).count(),
        1,
        "replaced inner placed child motion ends exactly once: {second_ends:?}"
    );
    // P1 #4: `second` keeps the carried Card's `def_base` and survives `settle` unchanged!
    assert_eq!(
        run.view.instances[1].nested[0].state.live_motions[0].as_ref().unwrap().def_base,
        first_card_def,
        "carried Card keeps its original def_base"
    );
    assert_eq!(settle(&run.plan, &run.record, run.view.clone()), run.view, "carried animated component survives settle");

    // 3. Push Cover over `second`, then pop Cover: `second`'s live motions sleep then wake.
    let sec_page_m = run.view.instances[1].state.as_ref().unwrap().live_motions[0].as_ref().unwrap().motion;
    let sec_card_m = run.view.instances[1].nested[0].state.live_motions[0].as_ref().unwrap().motion;
    let sec_inner_m = run.view.instances[1].nested[1].state.live_motions[0].as_ref().unwrap().motion;
    let cover_fx = run.tap(h_push_cover);
    let slept: Vec<u64> = writes_for(&cover_fx, second)
        .into_iter()
        .filter_map(|w| match w {
            Write::Sleep { asleep: true, motions, .. } => Some(motions),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(slept.contains(&sec_page_m) && slept.contains(&sec_card_m) && slept.contains(&sec_inner_m), "all live motions sleep on cover: {slept:?}");

    let pop_fx = run.tap(h_pop);
    let woke: Vec<u64> = writes_for(&pop_fx, second)
        .into_iter()
        .filter_map(|w| match w {
            Write::Sleep { asleep: false, motions, .. } => Some(motions),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(woke.contains(&sec_page_m) && woke.contains(&sec_card_m) && woke.contains(&sec_inner_m), "all live motions wake on reveal: {woke:?}");
}

/// UNIV-8304 P1 #1: on the host `.riv` route (`shared_surface == false`), a
/// non-placed (`Arm::Component`) carried component retains its own artboard
/// and command handles; carrying it into a destination whose `next_id` is lower
/// must still advance `target.next_id` to at least `source_next` so `settle`
/// accepts the carried handles and future allocations never collide.
#[test]
fn host_route_non_placed_carry_syncs_target_next_id() {
    use nux_machine::{Key, Step, settle};

    let mut b = Builder::new("app", "host_carry_next_id", 1);
    let boolean = b.boolean();

    // Child component (non-placed `Arm::Component`) with a conditional created
    // arm so toggling `show` on `first` advances `first.next_id` past `second.next_id`.
    let child = b.component("Child");
    let show = b.own_slot(child, "show", boolean, |e| {
        e.boolean(false);
    });
    let child_btn = b.object(child, "btn");
    let toggle = b.component_action(child, "toggle", &[], |e| {
        e.own(show).not().store_own(show);
    });
    let h_toggle = b.on(child, child_btn, "tap", &[], Does::Action(toggle), &[]);
    let arm_obj = b.object(child, "badge");
    let r_if = b.region(
        child,
        RegionKind::If,
        ROOT,
        |e| {
            e.own(show);
        },
        &[Arm::Created(arm_obj)],
    );
    b.seat(r_if, Seat { after: None, order: 0 });
    let arm_id = b.arm_of(r_if, 0).unwrap();
    b.element(
        child,
        ElementAt::Arm(arm_id),
        &[
            MadeObject { kind: 409, parent: None, object: Some(arm_obj), constants: &[] },
            MadeObject { kind: 410, parent: Some(0), object: None, constants: &[] },
            MadeObject { kind: 134, parent: Some(0), object: None, constants: &[] },
            MadeObject { kind: 135, parent: Some(2), object: None, constants: &[] },
        ],
    );

    let page = b.component("Page");
    let p_push = b.action_prop(page, "push_second", &[]);
    let holder = b.object(page, "slot");
    let r_child = b.use_of(page, holder, Arm::Component(child, &[]));
    let page_btn = b.object(page, "next");

    let route_first = b.route("first", page, Presentation::Push);
    let route_second = b.route("second", page, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route_first, false);
    });
    let push_second = b.action("push_second", &[], &[], |e| {
        e.go(route_second, false);
    });
    b.fill_action(route_first, p_push, push_second, &[]);
    b.fill_action(route_second, p_push, push_second, &[]);
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let h_next = b.on(page, page_btn, "tap", &[], Does::Prop(p_push), &[]);

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let record = Record::new(&plan, RecordId(1)).unwrap();
    let mut run = Run { plan, record, view: View::default(), now: 1_000 };
    assert!(!run.view.shared_surface, "host .riv route uses shared_surface = false");

    run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    let first = run.record.stack()[0].instance;
    let child_path = vec![Step { region: r_child, key: Key::Arm(0) }];

    // Toggle `show` on -> off -> on inside `first`'s Child so `first.next_id` advances far ahead.
    for _ in 0..3 {
        run.deliver(EventKind::Scene {
            instance: first,
            path: child_path.clone(),
            heard: nux_machine::Heard::Handler(h_toggle),
            values: vec![],
        });
    }
    let first_next_before = run.view.instances[0].next_id;
    assert!(first_next_before >= 9, "first.next_id advanced by Child arm creations: {first_next_before}");

    // Push `second` (whose Child has `show == false`, so `second.next_id == 1`).
    run.deliver(EventKind::Scene {
        instance: first,
        path: vec![],
        heard: nux_machine::Heard::Handler(h_next),
        values: vec![],
    });
    let second = run.record.stack()[1].instance;
    assert_eq!(run.view.instances[1].next_id, 1, "second starts with next_id = 1");

    // Carry non-placed Child from `first` into `second`.
    run.deliver(EventKind::Carried {
        into: second,
        into_path: child_path.clone(),
        from: first,
        from_path: child_path,
    });
    assert_eq!(run.record.ended(), None);
    let second_next_after = run.view.instances[1].next_id;
    assert!(
        second_next_after >= first_next_before,
        "target.next_id ({second_next_after}) must sync with source_next ({first_next_before}) on host-route non-placed carry"
    );
    assert_eq!(
        settle(&run.plan, &run.record, run.view.clone()),
        run.view,
        "carried host-route Child with high-water handles survives settle"
    );
}

/// UNIV-8308 round 3:
/// - P1 #1: carrying an event-bearing placed component on `shared_surface = true`
///   from a still-presented source row into a destination row reserves the
///   carried `def_base` across all rows on the shared surface, so the source
///   row's fresh placeholder allocates a distinct `def_base` and never collides
///   with the carried copy on `#m <base>`.
/// - P2 #3: carrying an animated placed component from a sleeping row to an
///   awake row wakes its surviving `live_motions` via `Write::Sleep { asleep: false }`.
/// - P2 #4: opening an animated conditional arm on an already-covered row emits
///   `Write::Sleep { asleep: true }` for the newly played motion in the same batch.
#[test]
fn shared_surface_carry_reserves_event_defs_and_aligns_sleep() {
    use nux_machine::{CommandValue, Effect, Instance, Key, ObjectRef, Step, Write, settle};
    use primer_plan::{
        Arm, Builder, Does, ElementAt, EngineValue, EntryId, MadeMotionPart, MadeObject, MotionTarget, ObjectId, Place, Presentation, Provides,
        RegionKind, Seat,
    };

    let mut b = Builder::new("app", "shared_event_carry_and_sleep", 1);
    let boolean = b.boolean();

    // EventCard: placed component with an event-bearing command motion (`has_events = true`).
    let card = b.component("EventCard");
    let card_root = b.object(card, "card_root");
    let card_el = b.element(
        card,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, object: Some(card_root), constants: &[] }],
    );
    let end_str = b.string("animationend 1");
    b.motion(
        card,
        None,
        &[
            MadeMotionPart { kind: 53, constants: &[] },
            MadeMotionPart { kind: 128, constants: &[(4, EngineValue::Text(end_str))] },
        ],
        0,
        &[MotionTarget::Made { element: card_el, position: 0 }],
        &[],
        true,
    );

    // Page: wholly made component with placed `EventCard` plus a conditional animated arm.
    let page = b.component("Page");
    let arm_shown = b.own_slot(page, "arm_shown", boolean, |e| {
        e.boolean(false);
    });
    let p_push_page = b.action_prop(page, "on_push_page", &[]);
    let page_root = b.object(page, "page_root");
    let page_push_btn = b.object(page, "push_btn");
    let page_arm_btn = b.object(page, "arm_btn");
    let arm_obj = b.object(page, "arm_box");
    b.element(
        page,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, object: Some(page_root), constants: &[] }],
    );
    let r_card = b.use_of(page, page_root, Arm::Placed(card, &[]));
    b.seat(r_card, Seat { after: None, order: 0 });
    let r_arm = b.region(
        page,
        RegionKind::If,
        page_root,
        |e| {
            e.own(arm_shown);
        },
        &[Arm::Created(arm_obj)],
    );
    b.seat(r_arm, Seat { after: None, order: 1 });
    let arm_id = b.arm_of(r_arm, 0).unwrap();
    let arm_el = b.element(
        page,
        ElementAt::Arm(arm_id),
        &[MadeObject { kind: 409, parent: None, object: Some(arm_obj), constants: &[] }],
    );
    b.motion(
        page,
        Some(arm_id),
        &[MadeMotionPart { kind: 53, constants: &[] }],
        0,
        &[MotionTarget::Made { element: arm_el, position: 0 }],
        &[],
        false,
    );
    let toggle_arm = b.component_action(page, "toggle_arm", &[], |e| {
        e.own(arm_shown).not().store_own(arm_shown);
    });

    let route_page = b.route("page", page, Presentation::Fade);
    let open = b.action("open", &[], &[], |e| {
        e.go(route_page, false);
    });
    let push_page = b.action("push_page", &[], &[], |e| {
        e.go(route_page, false);
    });
    b.fill_action(route_page, p_push_page, push_page, &[]);
    let h_push = b.on(page, page_push_btn, "tap", &[], Does::Prop(p_push_page), &[]);
    let h_arm = b.on(page, page_arm_btn, "tap", &[], Does::Action(toggle_arm), &[]);
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let record = Record::new(&plan, RecordId(1)).unwrap();
    let mut run = Run {
        plan,
        record,
        view: View { shared_surface: true, ..View::default() },
        now: 1_000,
    };

    let writes_for = |effects: &[Effect], target: Instance| -> Vec<Write> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == target => Some(writes.iter().cloned()),
                _ => None,
            })
            .flatten()
            .collect()
    };
    let sleep_ids = |writes: &[Write], want_asleep: bool| -> Vec<u64> {
        let mut ids = Vec::new();
        for w in writes {
            if let Write::Sleep { root, asleep, motions, .. } = w
                && *asleep == want_asleep
            {
                if let ObjectRef::Id(id) = *root {
                    ids.push(id);
                }
                ids.extend(motions.iter().copied());
            }
        }
        ids
    };

    // 1. Open Page 1 (`first`) and push Page 2 (`second`, covering `first`).
    run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    let first = run.view.instances[0].instance;
    let first_card_def = run.view.instances[0].nested[0].state.live_motions[0].as_ref().unwrap().def_base;
    let first_card_motion = run.view.instances[0].nested[0].state.live_motions[0].as_ref().unwrap().motion;

    run.tap(h_push);
    let second = run.view.instances[1].instance;
    assert!(run.view.instances[0].asleep, "first row is covered and asleep");
    assert!(!run.view.instances[1].asleep, "second row is top and awake");

    // 2. P2 #4: open the animated conditional arm on already-covered `first`.
    // The late-write scanner must put the newly played motion to sleep in the same batch.
    let late_fx = run.deliver(EventKind::Scene {
        instance: first,
        path: vec![],
        heard: nux_machine::Heard::Handler(h_arm),
        values: vec![],
    });
    assert_eq!(run.record.ended(), None);
    let late_arm_motion = run.view.instances[0].state.as_ref().unwrap().live_motions[0].as_ref().unwrap().motion;
    let late_writes = writes_for(&late_fx, first);
    assert!(
        late_writes.iter().any(|w| matches!(w, Write::Play { motion, .. } if *motion == late_arm_motion)),
        "opening conditional arm emits Write::Play for late_arm_motion"
    );
    let late_slept = sleep_ids(&late_writes, true);
    assert!(
        late_slept.contains(&late_arm_motion),
        "late Write::Play on covered row must sleep in the same batch: {late_slept:?}"
    );

    // 3. P1 #1 + P2 #3: carry EventCard from sleeping `first` into awake `second`.
    let card_path = vec![Step { region: r_card, key: Key::Arm(0) }];
    let carry_fx = run.deliver(EventKind::Carried {
        into: second,
        into_path: card_path.clone(),
        from: first,
        from_path: card_path,
    });
    assert_eq!(run.record.ended(), None);

    let placeholder_live = run.view.instances[0].nested[0].state.live_motions[0].as_ref().unwrap();
    let carried_live = run.view.instances[1].nested[0].state.live_motions[0].as_ref().unwrap();
    assert_eq!(carried_live.def_base, first_card_def, "carried EventCard keeps its original def_base");
    assert_eq!(carried_live.motion, first_card_motion, "carried EventCard keeps its live motion id");
    assert_ne!(
        placeholder_live.def_base, carried_live.def_base,
        "source row's fresh placeholder must NOT reuse the carried EventCard's def_base on a shared surface"
    );

    let first_carry_writes = writes_for(&carry_fx, first);
    let expected_tag = format!("#m {} animationend 1", placeholder_live.def_base);
    assert!(
        first_carry_writes.iter().any(|w| matches!(
            w,
            Write::SetId { property: 4, value: CommandValue::Text(name), .. } if name == &expected_tag
        )),
        "source placeholder tags its EventBase with its own distinct def_base ({expected_tag})"
    );
    let placeholder_slept = sleep_ids(&first_carry_writes, true);
    assert!(
        placeholder_slept.contains(&placeholder_live.motion),
        "fresh placeholder motion on covered source row sleeps in the same batch: {placeholder_slept:?}"
    );

    // P2 #3: carried EventCard's surviving live motion wakes on awake `second`.
    let second_carry_writes = writes_for(&carry_fx, second);
    let woke = sleep_ids(&second_carry_writes, false);
    assert!(
        woke.contains(&first_card_motion),
        "carried live motion wakes when moved from sleeping row to awake row: {woke:?}"
    );

    assert_eq!(
        settle(&run.plan, &run.record, run.view.clone()),
        run.view,
        "shared-surface carry with event-bearing motions survives settle"
    );
}

/// UNIV-8308 P2 #2: replacing an event-bearing placed child with another
/// instance of the same component in a single step must NOT immediately reuse
/// the ended child's `def_base` (which would misroute an already-queued end
/// report), while repeated single-step swaps remain bounded (ping-ponging
/// between at most two cached definitions with zero leak).
#[test]
fn same_step_event_motion_swap_defers_def_reuse_and_bounds_cache() {
    use nux_machine::{Effect, Write, settle};
    use primer_plan::{
        Arm, Builder, Does, ElementAt, EngineValue, EntryId, MadeMotionPart, MadeObject, MotionTarget, ObjectId, Place, Presentation, Provides,
        RegionKind, Seat,
    };

    let mut b = Builder::new("app", "same_step_swap_event_defs", 1);
    let boolean = b.boolean();

    let card = b.component("EventCard");
    let card_root = b.object(card, "card_root");
    let card_el = b.element(
        card,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, object: Some(card_root), constants: &[] }],
    );
    let end_str = b.string("animationend 1");
    b.motion(
        card,
        None,
        &[
            MadeMotionPart { kind: 53, constants: &[] },
            MadeMotionPart { kind: 128, constants: &[(4, EngineValue::Text(end_str))] },
        ],
        0,
        &[MotionTarget::Made { element: card_el, position: 0 }],
        &[],
        true,
    );

    let page = b.component("Page");
    let which = b.own_slot(page, "which", boolean, |e| {
        e.boolean(true);
    });
    let page_root = b.object(page, "page_root");
    let swap_btn = b.object(page, "swap_btn");
    b.element(
        page,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, object: Some(page_root), constants: &[] }],
    );
    let r_if = b.region(
        page,
        RegionKind::If,
        page_root,
        |e| {
            e.own(which);
        },
        &[Arm::Placed(card, &[]), Arm::Placed(card, &[])],
    );
    b.seat(r_if, Seat { after: None, order: 0 });
    let swap_act = b.component_action(page, "swap", &[], |e| {
        e.own(which).not().store_own(which);
    });
    let h_swap = b.on(page, swap_btn, "tap", &[], Does::Action(swap_act), &[]);

    let route = b.route("main", page, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let record = Record::new(&plan, RecordId(1)).unwrap();
    let mut run = Run { plan, record, view: View::default(), now: 1_000 };

    run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    let def_a = run.view.instances[0].nested[0].state.live_motions[0].as_ref().unwrap().def_base;
    assert_eq!(run.view.instances[0].state.as_ref().unwrap().motion_defs.len(), 1);

    // First single-step swap: arm 0 -> arm 1 MUST allocate a distinct def_base.
    run.tap(h_swap);
    let def_b = run.view.instances[0].nested[0].state.live_motions[0].as_ref().unwrap().def_base;
    assert_ne!(def_b, def_a, "same-step replacement must not reuse the ended child's def_base");
    assert_eq!(run.view.instances[0].state.as_ref().unwrap().motion_defs.len(), 2);

    // Subsequent single-step swaps ping-pong between `def_a` and `def_b` with
    // zero new definitions allocated and no immediate reuse of the just-ended base.
    let mut prev = def_b;
    for round in 0..6 {
        let fx = run.tap(h_swap);
        let cur = run.view.instances[0].nested[0].state.live_motions[0].as_ref().unwrap().def_base;
        assert_ne!(cur, prev, "round {round}: must not immediately reuse previous step's def_base");
        assert!(cur == def_a || cur == def_b, "round {round}: should reuse one of the two cached defs");
        assert_eq!(
            run.view.instances[0].state.as_ref().unwrap().motion_defs.len(),
            2,
            "round {round}: motion_defs bounded at 2 across continuous swaps"
        );
        let new_defs: usize = fx
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { writes, .. } => Some(writes.iter().filter(|w| matches!(w, Write::Create { parent: None, .. })).count()),
                _ => None,
            })
            .sum();
        assert_eq!(new_defs, 0, "round {round}: zero new parentless definitions allocated");
        prev = cur;
    }
    assert_eq!(settle(&run.plan, &run.record, run.view.clone()), run.view);
}

#[test]
fn runtime_image_asset_binding_writes_empty_then_url_then_clears() {
    let mut b = Builder::new("app", "runtime_image_asset", 1);
    let text = b.text();
    let page = b.component("Page");
    let url = b.own_slot(page, "url", text, |e| {
        e.text("");
    });
    let img_obj = b.object(page, "pic");
    let el = b.element(
        page,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 409, parent: None, object: Some(img_obj), constants: &[] },
            MadeObject { kind: 12, parent: Some(0), object: None, constants: &[] },
        ],
    );
    b.bind_made(
        page,
        img_obj,
        "image-asset",
        &[MadeTarget { element: el, position: 1, property: 206, kind: primer_plan::property::ValueKind::ImageAsset }],
        |e| {
            e.own(url);
        },
    );
    let set_url = b.component_action(page, "set_url", &[], |e| {
        e.text("https://cdn.nuxie.io/gen/sticker.png").store_own(url);
    });
    let clear_url = b.component_action(page, "clear_url", &[], |e| {
        e.text("").store_own(url);
    });
    let h_set = b.on(page, img_obj, "press", &[], Does::Action(set_url), &[]);
    let h_clear = b.on(page, img_obj, "clear", &[], Does::Action(clear_url), &[]);
    let route = b.route("main", page, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");

    let plan = load_plan(b.finish(), &Provides::nothing()).expect("runtime image plan loads");
    let record = Record::new(&plan, RecordId(1)).unwrap();
    let mut run = Run { plan, record, view: View::default(), now: 1_000 };

    let asset_writes = |fx: &[Effect]| -> Vec<(u64, String)> {
        fx.iter()
            .filter_map(|e| match e {
                Effect::Scene { writes, .. } => Some(writes.iter().filter_map(|w| match w {
                    Write::SetId { id, property: 206, value: CommandValue::Asset(name), .. } => Some((*id, name.clone())),
                    _ => None,
                })),
                _ => None,
            })
            .flatten()
            .collect()
    };

    let initial = run.deliver(EventKind::Start { entry: EntryId(0), fields: vec![] });
    let w0 = asset_writes(&initial);
    assert_eq!(w0.len(), 1, "initial empty string writes Asset(\"\") clear: {w0:?}");
    assert_eq!(w0[0].1, "");
    let image_id = w0[0].0;

    let updated = run.tap(h_set);
    assert_eq!(asset_writes(&updated), vec![(image_id, "https://cdn.nuxie.io/gen/sticker.png".to_owned())]);

    let cleared = run.tap(h_clear);
    assert_eq!(asset_writes(&cleared), vec![(image_id, String::new())]);
    assert_eq!(nux_machine::settle(&run.plan, &run.record, run.view.clone()), run.view);
}
