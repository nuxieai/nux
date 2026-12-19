//! Created content in the plan: elements, their objects and constants,
//! the targets of bindings whose objects are made, the arms' routes and
//! the regions' seats. A plan holding each loads and dumps; the loader
//! refuses each pairing rule broken once, by name, and every reference out
//! of range; and a plan of the largest size made of element rows loads or
//! is refused within the work bound.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_plan::limits::MAX_PLAN_SIZE;
use primer_plan::property::{Keywords, Measure, ValueKind};
use primer_plan::{
    Arm, ArmId, ArmRoute, BindingId, Builder, ComponentId, Does, ElementAt, ElementId, EngineValue, LoadError, MadeObject, MadeTarget, Malformed,
    ObjectId, Plan, Presentation, Problem, Provides, RegionKind, RowId, Rows, Seat, Shows, StrId, Table, Tables,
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

/// The objects of the plan below, by name.
struct Names {
    screen: ComponentId,
    card: ComponentId,
    holder: ObjectId,
    sibling: ObjectId,
    empty: ObjectId,
    made_root: ObjectId,
    made_text: ObjectId,
    file_text: ObjectId,
}

/// A `Screen` whose `if` on its prop `open` has a created first arm, a
/// card made in `holder` after `sibling` holding a text bound to the prop
/// `label`, and a file second arm showing `empty`; and, made with each
/// instance, a box in `frame` with a child element under it. Every case of
/// a constant's value is in it.
fn created() -> (Tables, Names) {
    let mut b = Builder::new("app", "created", 1);
    let boolean = b.boolean();
    let text = b.text();
    let card = b.component("Card");
    b.value_prop(card, "value", text);
    let card_object = b.object(card, "body");
    b.bind(card, card_object, "text", |e| {
        e.prop(0);
    });
    let screen = b.component("Screen");
    b.value_prop(screen, "open", boolean);
    b.value_prop(screen, "label", text);
    let [holder, sibling, empty, frame, made_root, made_text, file_text] =
        ["holder", "sibling", "empty", "frame", "card", "text", "file text"].map(|name| b.object(screen, name));
    let region = b.region(
        screen,
        RegionKind::If,
        holder,
        |e| {
            e.prop(0);
        },
        &[Arm::Created(made_root), Arm::Object(empty)],
    );
    b.seat(region, Seat { after: Some(sibling), order: 0 });
    let arm = b.arm_of(region, 0).unwrap();
    let words = b.string("Hello");
    let picture = b.string("picture.png");
    let card_element = b.element(
        screen,
        ElementAt::Arm(arm),
        &[
            MadeObject { kind: 1, parent: None, object: Some(made_root), constants: &[(4, EngineValue::Number(-0.5))] },
            MadeObject {
                kind: 134,
                parent: Some(0),
                object: Some(made_text),
                constants: &[(268, EngineValue::Text(words)), (5, EngineValue::Object(0))],
            },
        ],
    );
    let boxed = b.element(
        screen,
        ElementAt::Instance { holder: frame, seat: Seat { after: None, order: 0 } },
        &[MadeObject {
            kind: 3,
            parent: None,
            object: None,
            constants: &[
                (7, EngineValue::Color(0xff11_2233)),
                (8, EngineValue::Bytes(vec![0, 1, 0xfe])),
                (9, EngineValue::Asset(picture)),
                (10, EngineValue::Unsigned(u32::MAX)),
            ],
        }],
    );
    b.element(
        screen,
        ElementAt::Under { element: boxed, position: 0 },
        &[
            MadeObject { kind: 2, parent: None, object: None, constants: &[(11, EngineValue::Bool(true))] },
            MadeObject { kind: 2, parent: Some(0), object: None, constants: &[] },
        ],
    );
    b.bind_made(
        screen,
        made_text,
        "text",
        &[
            MadeTarget { element: card_element, position: 1, property: 268, kind: ValueKind::Text },
            MadeTarget { element: card_element, position: 0, property: 4, kind: ValueKind::Points(Measure { side: 3, floor: true }) },
        ],
        |e| {
            e.prop(1);
        },
    );
    b.bind(screen, file_text, "text", |e| {
        e.prop(1);
    });
    let route = b.route("screen", screen, Presentation::Push);
    b.fill_value(route, 0, |e| {
        e.boolean(true);
    })
    .fill_value(route, 1, |e| {
        e.text("Hi");
    });
    let names = Names { screen, card, holder, sibling, empty, made_root, made_text, file_text };
    (b.finish(), names)
}

#[test]
fn a_plan_with_created_content_loads_and_dumps_every_row() {
    let (t, n) = created();
    let plan = Plan::load(t, &Provides::nothing()).unwrap();
    let t = plan.tables();
    assert_eq!(t.arms[0].route, ArmRoute::Created);
    assert_eq!(t.arms[1].route, ArmRoute::File);
    // The made binding sits beneath the created arm, worked out from the
    // element that makes its object; object_arms holds no made object.
    let made = t.bindings.iter().position(|b| b.component == n.screen && b.object == n.made_text).unwrap();
    let under = plan.binding_under(BindingId(made as u32)).unwrap();
    assert_eq!((under.region, under.arm), (0, 0));
    assert!(t.object_arms.iter().all(|one| one.object != n.made_root && one.object != n.made_text));
    let filed = t.bindings.iter().position(|b| b.component == n.screen && b.object == n.file_text).unwrap();
    assert_eq!(plan.binding_under(BindingId(filed as u32)), None);
    // The lookups the machine reads.
    assert_eq!(t.elements_of(n.screen).map(<[_]>::len), Some(3));
    assert_eq!(t.elements_of(n.card).map(<[_]>::len), Some(0));
    assert_eq!(t.element_objects_of(ElementId(0)).map(<[_]>::len), Some(2));
    assert_eq!(t.constants_of(t.elements[0].objects.start + 1).map(<[_]>::len), Some(2));
    assert_eq!(t.binding_targets_of(BindingId(made as u32)).len(), 2);
    assert_eq!(t.binding_targets_of(BindingId(filed as u32)).len(), 0);
    assert_eq!(t.root_element(ArmId(0)), Some(ElementId(0)));
    assert_eq!(t.root_element(ArmId(1)), None);
    let dump = t.dump();
    for line in [
        "region 0 component=c1 kind=if",
        "seat=after:o2,order:0",
        "arm 0 region=r0 route=created shows=object o5",
        "arm 1 region=r0 route=file shows=object o3",
        "element 0 component=c1 objects=0+2 at=arm m0",
        "element 1 component=c1 objects=2+1 at=instance holder=o4 seat=after:none,order:0",
        "element 2 component=c1 objects=3+2 at=under e1 position=0",
        "element_object 0 kind=1 parent=none object=o5 constants=0+1",
        "element_object 1 kind=134 parent=0 object=o6 constants=1+2",
        "constant 0 property=4 value=number -0.5#bf000000",
        "value=text s",
        "value=object 0",
        "constant 3 property=7 value=color 0xff112233",
        "constant 4 property=8 value=bytes 0001fe",
        "value=asset s",
        "constant 6 property=10 value=unsigned 4294967295",
        "constant 7 property=11 value=bool true",
        "binding_target 0 binding=b1 element=e0 position=1 property=268 kind=text",
        "binding_target 1 binding=b1 element=e0 position=0 property=4 kind=points side:3,floor:true",
    ] {
        assert!(dump.contains(line), "{line}\n{dump}");
    }
}

#[test]
fn a_constant_of_minus_zero_and_one_of_zero_give_plans_different_names() {
    let with = |n: f32| {
        let (mut t, _) = created();
        t.constants[0].value = EngineValue::Number(n);
        let bytes = primer_plan::encode_plan(&t).unwrap();
        (bytes, Plan::load(t, &Provides::nothing()).unwrap().name())
    };
    let (minus_bytes, minus) = with(-0.0);
    let (plus_bytes, plus) = with(0.0);
    assert_ne!(minus_bytes, plus_bytes);
    assert_ne!(minus, plus);
}

#[test]
fn every_value_kind_and_its_words_dump_and_round_trip() {
    let kinds = [
        ValueKind::Number,
        ValueKind::Size,
        ValueKind::Fraction,
        ValueKind::Unsigned,
        ValueKind::Bool,
        ValueKind::Color,
        ValueKind::Faded,
        ValueKind::Text,
        ValueKind::TextRole,
        ValueKind::Role,
        ValueKind::Enablable,
        ValueKind::CheckState,
        ValueKind::FocusFlags,
        ValueKind::PlatformOpacity,
        ValueKind::PlatformDisplay,
        ValueKind::Weight,
        ValueKind::LineHeight,
        ValueKind::Share,
        ValueKind::SizeKind,
        ValueKind::BasisKind,
        ValueKind::FlexShrink,
        ValueKind::FlexBasisLength,
        ValueKind::LimitKind,
        ValueKind::InsetKind,
        ValueKind::Points(Measure { side: 0, floor: false }),
        ValueKind::Percent(Measure { side: 2, floor: true }),
        ValueKind::Keyword(Keywords::Direction),
        ValueKind::Keyword(Keywords::Justify),
        ValueKind::Keyword(Keywords::Align),
        ValueKind::Keyword(Keywords::AlignSelf),
        ValueKind::Keyword(Keywords::TextAlign),
        ValueKind::Keyword(Keywords::Visibility),
        ValueKind::Keyword(Keywords::BorderStyle),
        ValueKind::Keyword(Keywords::Overflow),
        ValueKind::Keyword(Keywords::TextDecoration),
        ValueKind::Keyword(Keywords::TextOverflow),
        ValueKind::Keyword(Keywords::WhiteSpaceWrap),
        ValueKind::Keyword(Keywords::WhiteSpace),
        ValueKind::Keyword(Keywords::TextTransform),
        ValueKind::GradientStop { stop: 2, after: false },
        ValueKind::Shadow(primer_plan::property::ShadowPart::Blur),
        ValueKind::ImageAsset,
        ValueKind::VideoAsset,
        ValueKind::PlaybackRate,
        ValueKind::FlightKey,
    ];
    let (mut t, _) = created();
    let target = t.binding_targets[0];
    t.binding_targets = kinds.iter().map(|kind| primer_plan::BindingTargetRow { kind: *kind, ..target }).collect();
    let bytes = primer_plan::encode_plan(&t).unwrap();
    assert_eq!(primer_plan::decode_plan(&bytes).unwrap(), t);
    let plan = Plan::load(t, &Provides::nothing()).unwrap();
    let dump = plan.tables().dump();
    for name in ["kind=number\n", "kind=fraction", "kind=inset_kind", "kind=percent side:2,floor:true", "kind=keyword align_self", "kind=keyword text_align", "kind=keyword visibility", "kind=keyword border_style", "kind=keyword overflow", "kind=keyword text_decoration", "kind=keyword text_overflow", "kind=keyword white_space_wrap", "kind=keyword white_space", "kind=keyword text_transform", "kind=gradient_stop stop:2,after:false", "kind=shadow blur", "kind=image_asset", "kind=video_asset", "kind=playback_rate", "kind=flight_key"] {
        assert!(dump.contains(name), "{name}\n{dump}");
    }
}

#[test]
fn a_route_is_created_only_on_an_if_or_a_match_arm_that_shows_an_object() {
    let (base, n) = created();
    // The hidden form (`keep if`) also takes the created route while keeping
    // hidden arm state in place.
    let mut t = base.clone();
    t.regions[0].kind = RegionKind::Hidden;
    t.regions[0].reset = false;
    Plan::load(t, &Provides::nothing()).unwrap();
    // A match takes it.
    let mut t = base.clone();
    t.regions[0].kind = RegionKind::Match;
    Plan::load(t, &Provides::nothing()).unwrap();
    // A `for` takes the created route when its row component is placed (stage 7).
    let _ = n;
    let mut b = Builder::new("app", "for", 1);
    let num = b.number();
    let list = b.list(num);
    let row = b.component("Row");
    let screen = b.component("Screen");
    b.value_prop(screen, "items", list);
    let holder = b.object(screen, "holder");
    let region = b.for_each(
        screen,
        holder,
        num,
        |e| {
            e.prop(0);
        },
        |e| {
            e.param(0);
        },
        Arm::Component(row, &[]),
    );
    b.seat(region, Seat { after: None, order: 0 });
    let route = b.route("screen", screen, Presentation::Push);
    b.fill_value(route, 0, |e| {
        e.list(0);
    });
    let mut t = b.finish();
    t.arms[0].route = ArmRoute::Created;
    Plan::load(t, &Provides::nothing()).unwrap();
}

#[test]
fn a_created_arm_has_one_element_and_shows_its_first_object() {
    let (base, n) = created();
    // A created arm showing an object the file holds.
    let mut t = base.clone();
    t.arms[0].shows = Shows::Object(n.sibling);
    expect(&malformed(t), Table::Arms, 0, "shows", Problem::WrongKind);
    // A created arm showing the element's second object.
    let mut t = base.clone();
    t.arms[0].shows = Shows::Object(n.made_text);
    expect(&malformed(t), Table::Arms, 0, "shows", Problem::WrongKind);
    // A file arm showing a made object.
    let mut t = base.clone();
    t.arms[1].shows = Shows::Object(n.made_root);
    expect(&malformed(t), Table::Arms, 1, "shows", Problem::WrongKind);
    // A file arm showing an object made with each instance in a holder
    // beneath that arm: the object sits beneath the arm, but the scene
    // file does not hold it, so the file route cannot show it.
    let mut t = base.clone();
    let ElementAt::Instance { holder: frame, .. } = t.elements[1].at else { panic!("element 1 is made with each instance") };
    t.object_arms.retain(|row| row.object != n.empty);
    t.object_arms.push(primer_plan::ObjectArmRow { component: n.screen, object: frame, arm: ArmId(1) });
    t.object_arms.sort_by_key(|row| (row.component, row.object));
    let made = t.elements[1].objects.start as usize;
    t.element_objects[made].object = Some(n.empty);
    expect(&malformed(t), Table::Arms, 1, "shows", Problem::WrongKind);
    // A file route with created content: an element at a file arm.
    let mut t = base.clone();
    t.elements[0].at = ElementAt::Arm(ArmId(1));
    expect(&malformed(t), Table::Elements, 0, "at", Problem::WrongKind);
    // A created arm with no element: its element moved to the instance.
    let mut t = base.clone();
    t.elements[0].at = ElementAt::Instance { holder: n.holder, seat: Seat { after: None, order: 1 } };
    expect(&malformed(t), Table::Arms, 0, "route", Problem::WrongCount);
    // Two elements at one arm.
    let mut t = base.clone();
    t.elements[1].at = ElementAt::Arm(ArmId(0));
    expect(&malformed(t), Table::Elements, 1, "at", Problem::Duplicate);
    // An element at an arm of another component's region, or past the arms.
    let mut t = base.clone();
    t.elements[0].at = ElementAt::Arm(ArmId(9));
    expect(&malformed(t), Table::Elements, 0, "at", Problem::OutOfRange);
}

#[test]
fn a_region_has_a_seat_exactly_when_an_arm_is_created() {
    let (base, n) = created();
    let mut t = base.clone();
    t.regions[0].seat = None;
    expect(&malformed(t), Table::Regions, 0, "seat", Problem::WrongKind);
    let mut t = base.clone();
    t.arms[0].route = ArmRoute::File;
    expect(&malformed(t), Table::Regions, 0, "seat", Problem::WrongKind);
    // A sibling of another component (past this one's objects), or the
    // holder itself.
    let mut t = base.clone();
    t.regions[0].seat = Some(Seat { after: Some(ObjectId(99)), order: 0 });
    expect(&malformed(t), Table::Regions, 0, "after", Problem::OutOfRange);
    let mut t = base.clone();
    t.regions[0].seat = Some(Seat { after: Some(n.holder), order: 0 });
    expect(&malformed(t), Table::Regions, 0, "after", Problem::WrongKind);
    // Two seats of one holder with one order.
    let mut t = base.clone();
    t.elements[1].at = ElementAt::Instance { holder: n.holder, seat: Seat { after: None, order: 0 } };
    expect(&malformed(t), Table::Elements, 1, "seat", Problem::Duplicate);
    // An instance's holder past the component's objects, or one an element
    // makes.
    let mut t = base.clone();
    t.elements[1].at = ElementAt::Instance { holder: ObjectId(99), seat: Seat { after: None, order: 0 } };
    expect(&malformed(t), Table::Elements, 1, "holder", Problem::OutOfRange);
    let mut t = base.clone();
    t.elements[1].at = ElementAt::Instance { holder: n.made_text, seat: Seat { after: None, order: 0 } };
    expect(&malformed(t), Table::Elements, 1, "holder", Problem::WrongKind);
}

/// An instance makes its roots in one batch, each after the sibling its
/// seat finds: so no seat names a made object as its sibling, which may
/// not be made yet (or is the root itself), and an instance's roots in one
/// holder are listed in the order of their seats, each made after the
/// lower seats it may follow.
#[test]
fn a_seat_follows_an_object_the_file_holds_and_an_instance_s_roots_come_in_seat_order() {
    let (base, n) = created();
    let ElementAt::Instance { holder: frame, .. } = base.elements[1].at else { panic!("the box is made with the instance") };
    // An instance's root seated after an object an element makes, its own
    // or another's.
    for made in [n.made_root, n.made_text] {
        let mut t = base.clone();
        t.elements[1].at = ElementAt::Instance { holder: frame, seat: Seat { after: Some(made), order: 0 } };
        expect(&malformed(t), Table::Elements, 1, "seat", Problem::WrongKind);
    }
    // A region seated after an object its own arm makes.
    let mut t = base.clone();
    t.regions[0].seat = Some(Seat { after: Some(n.made_text), order: 0 });
    expect(&malformed(t), Table::Regions, 0, "seat", Problem::WrongKind);
    // Two roots in one holder, the second listed seated before the first.
    let mut t = base.clone();
    t.elements[1].at = ElementAt::Instance { holder: frame, seat: Seat { after: None, order: 1 } };
    t.elements[2].at = ElementAt::Instance { holder: frame, seat: Seat { after: None, order: 0 } };
    expect(&malformed(t), Table::Elements, 2, "seat", Problem::OutOfOrder);
    // In seat order they load.
    let mut t = base;
    t.elements[2].at = ElementAt::Instance { holder: frame, seat: Seat { after: None, order: 1 } };
    Plan::load(t, &Provides::nothing()).unwrap();
}

/// The seats of [`nested`], by name.
struct Nested {
    card: ObjectId,
    title: ObjectId,
    inner: ObjectId,
    first: ObjectId,
    second: ObjectId,
}

/// A `Screen` whose `if` (region 0) makes a card holding a title in
/// `holder`; a second `if` (region 1), held by the card, makes `inner`
/// after the title; a third (region 2), in `holder` too, makes `other`
/// first; and, made with each instance in `frame`, a box `first` and then
/// a box `second` after it (elements 3 and 4).
fn nested() -> (Tables, Nested) {
    let mut b = Builder::new("app", "nested", 1);
    let boolean = b.boolean();
    let screen = b.component("Screen");
    b.value_prop(screen, "open", boolean);
    let [holder, empty, frame, card, title, inner, other, first, second] =
        ["holder", "empty", "frame", "card", "title", "inner", "other", "first", "second"].map(|name| b.object(screen, name));
    let open = |e: &mut primer_plan::Emitter<'_>| {
        e.prop(0);
    };
    let outer = b.region(screen, RegionKind::If, holder, open, &[Arm::Created(card), Arm::Object(empty)]);
    b.seat(outer, Seat { after: None, order: 0 });
    let held = b.region(screen, RegionKind::If, card, open, &[Arm::Created(inner)]);
    b.seat(held, Seat { after: Some(title), order: 0 });
    let beside = b.region(screen, RegionKind::If, holder, open, &[Arm::Created(other)]);
    b.seat(beside, Seat { after: None, order: 1 });
    let named = |object: ObjectId| MadeObject { kind: 1, parent: None, object: Some(object), constants: &[] };
    let (outer_arm, held_arm, beside_arm) = (b.arm_of(outer, 0).unwrap(), b.arm_of(held, 0).unwrap(), b.arm_of(beside, 0).unwrap());
    b.element(screen, ElementAt::Arm(outer_arm), &[named(card), MadeObject { kind: 134, parent: Some(0), object: Some(title), constants: &[] }]);
    b.element(screen, ElementAt::Arm(held_arm), &[named(inner)]);
    b.element(screen, ElementAt::Arm(beside_arm), &[named(other)]);
    b.element(screen, ElementAt::Instance { holder: frame, seat: Seat { after: None, order: 0 } }, &[named(first)]);
    b.element(screen, ElementAt::Instance { holder: frame, seat: Seat { after: Some(first), order: 1 } }, &[named(second)]);
    let route = b.route("screen", screen, Presentation::Push);
    b.fill_value(route, 0, |e| {
        e.boolean(true);
    });
    (b.finish(), Nested { card, title, inner, first, second })
}

#[test]
fn a_seat_follows_a_made_sibling_made_with_its_holder_and_before_it() {
    let (base, n) = nested();
    // A region in a made card after the title made with it, and an
    // instance's second box after its first, load.
    Plan::load(base.clone(), &Provides::nothing()).unwrap();
    // A region after an object its own arm makes, or another region's arm
    // makes, or one that is not its holder's child.
    for (region, after) in [(1, n.inner), (2, n.card), (1, n.first), (0, n.first)] {
        let mut t = base.clone();
        t.regions[region].seat = Some(Seat { after: Some(after), order: t.regions[region].seat.unwrap().order });
        expect(&malformed(t), Table::Regions, region as u32, "seat", Problem::WrongKind);
    }
    // An instance's root after itself, after an arm's object, or after a
    // root listed after it.
    let ElementAt::Instance { holder: frame, .. } = base.elements[3].at else { panic!("the first box is made with the instance") };
    for (after, problem) in [(n.second, Problem::WrongKind), (n.title, Problem::WrongKind)] {
        let mut t = base.clone();
        t.elements[4].at = ElementAt::Instance { holder: frame, seat: Seat { after: Some(after), order: 1 } };
        expect(&malformed(t), Table::Elements, 4, "seat", problem);
    }
    let mut t = base;
    t.elements[3].at = ElementAt::Instance { holder: frame, seat: Seat { after: Some(n.second), order: 0 } };
    expect(&malformed(t), Table::Elements, 3, "seat", Problem::OutOfOrder);
}

#[test]
fn elements_nest_under_earlier_elements_of_their_component() {
    let (base, _) = created();
    for (under, problem) in [(2, Problem::ParentNotEarlier), (5, Problem::ParentNotEarlier)] {
        let mut t = base.clone();
        t.elements[2].at = ElementAt::Under { element: ElementId(under), position: 0 };
        expect(&malformed(t), Table::Elements, 2, "at", problem);
    }
    let mut t = base.clone();
    t.elements[2].at = ElementAt::Under { element: ElementId(1), position: 1 };
    expect(&malformed(t), Table::Elements, 2, "position", Problem::OutOfRange);
    // Out of component order, or of another component.
    let mut t = base.clone();
    t.elements[2].component = ComponentId(0);
    expect(&malformed(t), Table::Elements, 2, "component", Problem::OutOfOrder);
    let mut t = base.clone();
    t.elements[2].component = ComponentId(9);
    expect(&malformed(t), Table::Elements, 2, "component", Problem::OutOfRange);
}

#[test]
fn an_elements_objects_are_parents_first_and_its_ranges_tile_their_tables() {
    let (base, n) = created();
    let mut t = base.clone();
    t.element_objects[0].parent = Some(0);
    expect(&malformed(t), Table::ElementObjects, 0, "parent", Problem::WrongKind);
    let mut t = base.clone();
    t.element_objects[1].parent = None;
    expect(&malformed(t), Table::ElementObjects, 1, "parent", Problem::WrongKind);
    for parent in [1, 2] {
        let mut t = base.clone();
        t.element_objects[1].parent = Some(parent);
        expect(&malformed(t), Table::ElementObjects, 1, "parent", Problem::ParentNotEarlier);
    }
    // An element with no objects, a range that skips a row or runs past.
    let mut t = base.clone();
    t.elements[1].objects = Rows::new(2, 0);
    expect(&malformed(t), Table::Elements, 1, "objects", Problem::WrongCount);
    let mut t = base.clone();
    t.elements[1].objects = Rows::new(3, 1);
    expect(&malformed(t), Table::Elements, 1, "objects", Problem::NotOwned);
    let mut t = base.clone();
    t.elements[2].objects = Rows::new(3, 9);
    expect(&malformed(t), Table::Elements, 2, "objects", Problem::OutOfRange);
    let mut t = base.clone();
    t.element_objects.push(t.element_objects[4].clone());
    t.element_objects[5].constants = Rows::new(8, 0);
    expect(&malformed(t), Table::ElementObjects, 5, "element", Problem::NotOwned);
    let mut t = base.clone();
    t.constants.push(t.constants[0].clone());
    expect(&malformed(t), Table::Constants, 8, "object", Problem::NotOwned);
    // A named object past the component's, or named twice.
    let mut t = base.clone();
    t.element_objects[4].object = Some(ObjectId(99));
    expect(&malformed(t), Table::ElementObjects, 4, "object", Problem::OutOfRange);
    let mut t = base.clone();
    t.element_objects[4].object = Some(n.made_text);
    expect(&malformed(t), Table::Elements, 2, "objects", Problem::Duplicate);
    // A made object object_arms also holds.
    let mut t = base.clone();
    t.object_arms.insert(0, primer_plan::ObjectArmRow { component: n.screen, object: n.made_text, arm: ArmId(1) });
    expect(&malformed(t), Table::ObjectArms, 0, "object", Problem::WrongKind);
    // object_arms naming a created arm.
    let mut t = base.clone();
    let row = t.object_arms.iter().position(|one| one.object == n.empty).unwrap();
    t.object_arms[row].arm = ArmId(0);
    expect(&malformed(t), Table::ObjectArms, row as u32, "arm", Problem::WrongKind);
}

#[test]
fn parentless_element_objects_load_when_unnamed_and_cannot_hold_children() {
    let mut b = Builder::new("app", "parentless", 1);
    let screen = b.component("Screen");
    let frame = b.object(screen, "frame");
    // Position 0: box; position 1: parentless interpolator; position 2: transition under 0 naming 1.
    let boxed = b.element(
        screen,
        ElementAt::Instance { holder: frame, seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 409, parent: None, object: None, constants: &[] },
            MadeObject { kind: 28, parent: None, object: None, constants: &[(63, EngineValue::Number(0.4))] },
            MadeObject { kind: 60005, parent: Some(0), object: None, constants: &[(60036, EngineValue::Object(1))] },
        ],
    );
    b.element(
        screen,
        ElementAt::Under { element: boxed, position: 0 },
        &[MadeObject { kind: 409, parent: None, object: None, constants: &[] }],
    );
    b.route("screen", screen, Presentation::Push);
    let base = b.finish();
    let plan = Plan::load(base.clone(), &Provides::nothing()).expect("parentless unnamed interpolator loads");
    assert_eq!(plan.tables().element_objects[1].parent, None);

    // A later object of the same element cannot parent under a parentless object.
    let mut t = base.clone();
    t.element_objects[2].parent = Some(1);
    expect(&malformed(t), Table::ElementObjects, 2, "parent", Problem::WrongKind);

    // A child element cannot seat under a parentless object.
    let mut t = base.clone();
    t.elements[1].at = ElementAt::Under { element: boxed, position: 1 };
    expect(&malformed(t), Table::Elements, 1, "position", Problem::WrongKind);
}

#[test]
fn a_constant_holds_a_finite_number_a_string_or_an_object_of_its_element() {
    let (base, _) = created();
    let mut t = base.clone();
    t.constants[0].value = EngineValue::Number(f32::NAN);
    expect(&malformed(t), Table::Constants, 0, "value", Problem::NotFinite);
    let mut t = base.clone();
    t.constants[0].value = EngineValue::Number(f32::INFINITY);
    expect(&malformed(t), Table::Constants, 0, "value", Problem::NotFinite);
    let mut t = base.clone();
    t.constants[2].value = EngineValue::Object(2);
    expect(&malformed(t), Table::Constants, 2, "value", Problem::OutOfRange);
    for value in [EngineValue::Text(StrId(9_999)), EngineValue::Asset(StrId(9_999))] {
        let mut t = base.clone();
        t.constants[1].value = value;
        expect(&malformed(t), Table::Constants, 1, "value", Problem::OutOfRange);
    }
}

#[test]
fn a_binding_writes_made_targets_on_its_own_component_s_elements() {
    let (base, n) = created();
    // Face table index must be in `t.faces`.
    let mut t = base.clone();
    t.binding_targets[0].kind = ValueKind::Face(0);
    expect(&malformed(t), Table::BindingTargets, 0, "kind", Problem::OutOfRange);
    let mut t = base.clone();
    t.binding_targets[0].kind = ValueKind::Percent(Measure { side: 4, floor: false });
    expect(&malformed(t), Table::BindingTargets, 0, "kind", Problem::OutOfRange);
    // A binding of another component, a binding whose object is the
    // file's, a binding or element past the table, a position past the
    // element's objects.
    let card_binding = base.bindings.iter().position(|b| b.component == n.card).unwrap() as u32;
    let mut t = base.clone();
    t.binding_targets[0].binding = BindingId(card_binding);
    expect(&malformed(t), Table::BindingTargets, 0, "element", Problem::NotOwned);
    // A binding whose object is the file's may also write made targets, and
    // a made binding a target on another element (UNIV-7957): a text that
    // follows a `color` or a size worked out elsewhere.
    let filed = base.bindings.iter().position(|b| b.object == n.file_text).unwrap() as u32;
    let mut t = base.clone();
    let mut extra = t.binding_targets[1];
    extra.binding = BindingId(filed);
    t.binding_targets.push(extra);
    t.binding_targets.sort_by_key(|target| target.binding);
    let plan = Plan::load(t, &Provides::nothing()).expect("a file binding with a made target loads");
    assert!(!plan.binding_made(BindingId(filed)));
    assert!(plan.binding_made(base.binding_targets[0].binding));
    let mut t = base.clone();
    t.binding_targets[0].binding = BindingId(99);
    expect(&malformed(t), Table::BindingTargets, 0, "binding", Problem::OutOfRange);
    let mut t = base.clone();
    t.binding_targets[0].element = ElementId(99);
    expect(&malformed(t), Table::BindingTargets, 0, "element", Problem::OutOfRange);
    let mut t = base.clone();
    t.binding_targets[0].element = ElementId(1);
    t.binding_targets[0].position = 0;
    Plan::load(t, &Provides::nothing()).expect("a made binding's target on another element loads");
    let mut t = base.clone();
    t.binding_targets[0].position = 2;
    expect(&malformed(t), Table::BindingTargets, 0, "position", Problem::OutOfRange);
    // A made binding with no target.
    let made = base.binding_targets[0].binding;
    let mut t = base.clone();
    t.binding_targets.clear();
    expect(&malformed(t), Table::Bindings, made.0, "object", Problem::WrongCount);
}

#[test]
fn the_largest_plan_of_element_rows_loads_or_is_refused_within_the_work_bound() {
    let (base, _) = created();
    // Past the plan's size.
    let mut t = base.clone();
    let last = t.element_objects.last().unwrap().clone();
    t.element_objects.resize(MAX_PLAN_SIZE as usize + 1, last);
    let m = malformed(t);
    assert_eq!((m.table, m.field, m.problem), (Table::ElementObjects, "size", Problem::TooLarge), "{m}");
    // Near the size, one element of many objects in a chain loads, or is
    // refused for its work: each object is checked once.
    let mut t = base.clone();
    let start = t.element_objects.len() as u32;
    let count = MAX_PLAN_SIZE - 1_000;
    let constants = Rows::new(t.constants.len() as u32, 0);
    t.elements.push(primer_plan::ElementRow {
        component: t.elements[2].component,
        at: ElementAt::Under { element: ElementId(2), position: 1 },
        objects: Rows::new(start, count),
    });
    t.element_objects.extend((0..count).map(|position| primer_plan::ElementObjectRow {
        kind: 2,
        parent: position.checked_sub(1),
        constants,
        object: None,
    }));
    match Plan::load(t, &Provides::nothing()) {
        Ok(_) => {}
        Err(LoadError::Malformed(m)) => assert_eq!(m.problem, Problem::TooMuchWork, "{m}"),
        Err(other) => panic!("{other:?}"),
    }
}

/// A `Page` component with a placed use of `Badge` in `holder` after `sibling` (order
/// 0), and an `if` in `holder` (order 1) whose created arm shows `Empty` (no
/// roots). `Badge` has one root element at `ObjectId(0)` holding a text bound
/// to its prop `label`, a top-level created `if` showing `pip`, and a handler
/// on `ObjectId(0)` and on the made box.
fn placed_plan() -> (Tables, ComponentId, ComponentId, ObjectId) {
    let mut b = Builder::new("app", "placed", 1);
    let boolean = b.boolean();
    let text = b.text();
    let empty = b.component("Empty");
    let badge = b.component("Badge");
    b.value_prop(badge, "label", text);
    b.own_slot(badge, "on", boolean, |e| {
        e.boolean(false);
    });
    let flip = b.component_action(badge, "flip", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let [badge_box, badge_text, pip] = ["box", "text", "pip"].map(|name| b.object(badge, name));
    let badge_el = b.element(
        badge,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 1, parent: None, object: Some(badge_box), constants: &[] },
            MadeObject { kind: 134, parent: Some(0), object: Some(badge_text), constants: &[] },
        ],
    );
    let badge_if = b.region(
        badge,
        RegionKind::If,
        ObjectId(0),
        |e| {
            e.own(0);
        },
        &[Arm::Created(pip)],
    );
    b.seat(badge_if, Seat { after: Some(badge_box), order: 1 });
    b.element(badge, ElementAt::Arm(b.arm_of(badge_if, 0).unwrap()), &[MadeObject { kind: 1, parent: None, object: Some(pip), constants: &[] }]);
    b.bind_made(badge, badge_text, "text", &[MadeTarget { element: badge_el, position: 1, property: 268, kind: ValueKind::Text }], |e| {
        e.prop(0);
    });
    b.on(badge, ObjectId(0), "tap", &[], primer_plan::Does::Action(flip), &[]);
    b.on(badge, badge_box, "press", &[], primer_plan::Does::Action(flip), &[]);

    let page = b.component("Page");
    b.value_prop(page, "open", boolean);
    let [holder, sibling] = ["holder", "sibling"].map(|name| b.object(page, name));
    let used = b.use_of(
        page,
        holder,
        Arm::Placed(
            badge,
            &[primer_plan::ArmFill::Value(&|e| {
                e.text("Hi");
            })],
        ),
    );
    b.seat(used, Seat { after: Some(sibling), order: 0 });
    let shown = b.region(
        page,
        RegionKind::If,
        holder,
        |e| {
            e.prop(0);
        },
        &[Arm::Placed(empty, &[])],
    );
    b.seat(shown, Seat { after: Some(sibling), order: 1 });
    let route = b.route("page", page, Presentation::Push);
    b.fill_value(route, 0, |e| {
        e.boolean(true);
    });
    (b.finish(), badge, page, badge_box)
}

#[test]
fn a_placed_use_and_component_arm_load_dump_and_round_trip_at_format_19() {
    assert_eq!(primer_plan::PLAN_FORMAT_VERSION, 34);
    let (t, badge, _, _) = placed_plan();
    let bytes = primer_plan::encode_plan(&t).unwrap();
    assert_eq!(primer_plan::decode_plan(&bytes).unwrap(), t);
    // Older format bytes are refused, not read.
    let mut old = bytes.clone();
    old[4..6].copy_from_slice(&21u16.to_le_bytes());
    assert_eq!(
        primer_plan::decode_plan(&old),
        Err(primer_plan::BytesError::UnknownVersion { found: 21, known: 34 })
    );
    let plan = Plan::load(t.clone(), &Provides::nothing()).expect("placed use and if arm load");
    let dump = plan.tables().dump();
    assert!(dump.contains("kind=use ") && dump.contains("seat=after:o2,order:0"), "{dump}");
    assert!(dump.contains(&format!("route=created shows=component c{}", badge.0)), "{dump}");
    // A `match` arm showing a component on the created route also loads.
    let mut m = t;
    let if_region = m.regions.iter().position(|r| r.kind == RegionKind::If && r.component != badge).unwrap();
    m.regions[if_region].kind = RegionKind::Match;
    Plan::load(m, &Provides::nothing()).expect("placed match arm loads");
}

#[test]
fn a_placed_component_arm_refuses_missing_seat_element_at_arm_and_file_objects() {
    let (base, badge, _, badge_box) = placed_plan();

    // Missing seat on a placed use.
    let mut t = base.clone();
    let use_region = t.regions.iter().position(|r| r.kind == RegionKind::Use).unwrap();
    t.regions[use_region].seat = None;
    expect(&malformed(t), Table::Regions, use_region as u32, "seat", Problem::WrongKind);

    // An ElementAt::Arm pointing at a created arm that shows a component.
    let mut t = base.clone();
    let if_region = t.regions.iter().position(|r| r.kind == RegionKind::If && r.component != badge).unwrap();
    let if_arm = ArmId(t.regions[if_region].arms.start);
    let screen = t.regions[if_region].component;
    let start = t.element_objects.len() as u32;
    let c_start = t.constants.len() as u32;
    t.element_objects.push(primer_plan::ElementObjectRow {
        kind: 1,
        parent: None,
        constants: Rows::new(c_start, 0),
        object: None,
    });
    let el_row = t.elements.len() as u32;
    t.elements.push(primer_plan::ElementRow {
        component: screen,
        at: ElementAt::Arm(if_arm),
        objects: Rows::new(start, 1),
    });
    expect(&malformed(t), Table::Elements, el_row, "at", Problem::WrongKind);

    // A placed component's root with holder != ObjectId(0).
    let mut t = base.clone();
    let extra = ObjectId(t.components[badge.0 as usize].objects);
    t.components[badge.0 as usize].objects += 1;
    t.elements[0].at = ElementAt::Instance { holder: extra, seat: Seat { after: None, order: 0 } };
    expect(&malformed(t), Table::Elements, 0, "holder", Problem::WrongKind);

    // A placed component's root seated after a file object.
    let mut t = base.clone();
    let extra = ObjectId(t.components[badge.0 as usize].objects);
    t.components[badge.0 as usize].objects += 1;
    t.elements[0].at = ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: Some(extra), order: 0 } };
    expect(&malformed(t), Table::Elements, 0, "seat", Problem::WrongKind);

    // A placed component naming ObjectId(0) as a made object.
    let mut b3 = Builder::new("app", "o0arm", 1);
    let boolean = b3.boolean();
    let c = b3.component("C");
    b3.own_slot(c, "on", boolean, |e| {
        e.boolean(true);
    });
    let r_c = b3.region(c, RegionKind::If, ObjectId(0), |e| { e.own(0); }, &[Arm::Created(ObjectId(0))]);
    b3.seat(r_c, Seat { after: None, order: 0 });
    b3.element(c, ElementAt::Arm(b3.arm_of(r_c, 0).unwrap()), &[MadeObject { kind: 1, parent: None, object: Some(ObjectId(0)), constants: &[] }]);
    let top = b3.component("Top");
    let h = b3.object(top, "h");
    let r = b3.use_of(top, h, Arm::Component(c, &[]));
    b3.seat(r, Seat { after: None, order: 0 });
    b3.route("top", top, Presentation::Push);
    let mut t3 = b3.finish();
    let use_arm = t3.regions[r.0 as usize].arms.start as usize;
    t3.arms[use_arm].route = ArmRoute::Created;
    expect(&malformed(t3), Table::ElementObjects, 0, "object", Problem::WrongKind);

    // A placed component's region with holder != ObjectId(0) and not made.
    let mut t = base.clone();
    let extra = ObjectId(t.components[badge.0 as usize].objects);
    t.components[badge.0 as usize].objects += 1;
    let badge_region = t.regions.iter().position(|r| r.component == badge).unwrap();
    t.regions[badge_region].object = extra;
    t.regions[badge_region].seat = Some(Seat { after: None, order: 0 });
    expect(&malformed(t), Table::Regions, badge_region as u32, "object", Problem::WrongKind);

    // A placed component's region seated after a file object.
    let mut t = base.clone();
    let extra = ObjectId(t.components[badge.0 as usize].objects);
    t.components[badge.0 as usize].objects += 1;
    let badge_region = t.regions.iter().position(|r| r.component == badge).unwrap();
    t.regions[badge_region].seat = Some(Seat { after: Some(extra), order: 1 });
    expect(&malformed(t), Table::Regions, badge_region as u32, "seat", Problem::WrongKind);

    // A placed component's region with a file-route arm (e.g. a file `if` or `for`).
    let mut b = Builder::new("app", "file-arm", 1);
    let boolean = b.boolean();
    let c = b.component("C");
    b.own_slot(c, "on", boolean, |e| { e.boolean(true); });
    let leaf = b.component("Leaf");
    b.region(c, RegionKind::If, ObjectId(0), |e| { e.own(0); }, &[Arm::Component(leaf, &[])]);
    let top = b.component("Top");
    let h = b.object(top, "h");
    let r = b.use_of(top, h, Arm::Component(c, &[]));
    b.seat(r, Seat { after: None, order: 0 });
    b.route("top", top, Presentation::Push);
    let mut t = b.finish();
    let use_arm = t.regions[r.0 as usize].arms.start as usize;
    t.arms[use_arm].route = ArmRoute::Created;
    expect(&malformed(t), Table::Arms, 0, "route", Problem::WrongKind);

    // A placed component's binding naming ObjectId(0) with `binding_targets`
    // loads as a root-anchored made binding (e.g. the `1rem` unsized-text
    // sizer), whereas ObjectId(0) without `binding_targets` and any other
    // non-made file object are refused.
    let mut t = base.clone();
    t.bindings[0].object = ObjectId(0);
    let root_plan = Plan::load(t, &Provides::nothing()).expect("placed root-anchored binding with binding_targets loads");
    assert!(root_plan.binding_made(BindingId(0)));
    assert_eq!(root_plan.binding_under(BindingId(0)), None);

    let mut t = base.clone();
    t.bindings[0].object = ObjectId(0);
    t.binding_targets.clear();
    expect(&malformed(t), Table::Bindings, 0, "object", Problem::WrongKind);

    let mut t = base.clone();
    let extra = ObjectId(t.components[badge.0 as usize].objects);
    t.components[badge.0 as usize].objects += 1;
    t.bindings[0].object = extra;
    expect(&malformed(t), Table::Bindings, 0, "object", Problem::WrongKind);

    // A placed component's handler naming a file object != ObjectId(0).
    let mut t = base.clone();
    let extra = ObjectId(t.components[badge.0 as usize].objects);
    t.components[badge.0 as usize].objects += 1;
    t.handlers[0].object = extra;
    expect(&malformed(t), Table::Handlers, 0, "object", Problem::WrongKind);

    // A placed component with an input row.
    let mut b = Builder::new("app", "input", 1);
    let boolean = b.boolean();
    let c = b.component("C");
    b.input(c, ObjectId(0), "go", boolean, |e| { e.boolean(false); });
    let top = b.component("Top");
    let h = b.object(top, "h");
    let r = b.use_of(top, h, Arm::Component(c, &[]));
    b.seat(r, Seat { after: None, order: 0 });
    b.route("top", top, Presentation::Push);
    let mut t = b.finish();
    t.arms[0].route = ArmRoute::Created;
    expect(&malformed(t), Table::Inputs, 0, "object", Problem::WrongKind);

    // A placed component's root != ObjectId(0).
    let mut t = base.clone();
    t.components[badge.0 as usize].root = badge_box;
    expect(&malformed(t), Table::Components, badge.0, "root", Problem::WrongKind);

    // A placed component with an engine event or island naming a file object != ObjectId(0).
    let mut b = Builder::new("app", "event-file", 1);
    let c = b.component("C");
    let file_obj = b.object(c, "file");
    let noop = b.component_action(c, "noop", &[], |_| {});
    b.engine_event(c, file_obj, "done", &[], primer_plan::Does::Action(noop), &[]);
    let top = b.component("Top");
    let h = b.object(top, "h");
    let r = b.use_of(top, h, Arm::Component(c, &[]));
    b.seat(r, Seat { after: None, order: 0 });
    b.route("top", top, Presentation::Push);
    let mut t = b.finish();
    t.arms[0].route = ArmRoute::Created;
    expect(&malformed(t), Table::EngineEvents, 0, "object", Problem::WrongKind);

    let mut b = Builder::new("app", "island-file", 1);
    let c = b.component("C");
    let file_obj = b.object(c, "file");
    b.island(c, file_obj, 0, 100);
    let top = b.component("Top");
    let h = b.object(top, "h");
    let r = b.use_of(top, h, Arm::Placed(c, &[]));
    b.seat(r, Seat { after: None, order: 0 });
    b.route("top", top, Presentation::Push);
    expect(&malformed(b.finish()), Table::Islands, 0, "object", Problem::WrongKind);

    // A placed component firing a trigger on a file object != ObjectId(0).
    let mut b = Builder::new("app", "fire-file", 1);
    let c = b.component("C");
    let file_obj = b.object(c, "file");
    b.component_action(c, "go", &[], |e| {
        e.fire(file_obj, "boom");
    });
    let top = b.component("Top");
    let h = b.object(top, "h");
    let r = b.use_of(top, h, Arm::Placed(c, &[]));
    b.seat(r, Seat { after: None, order: 0 });
    b.route("top", top, Presentation::Push);
    expect(&malformed(b.finish()), Table::ComponentActions, 0, "body", Problem::WrongKind);
}

/// A `Page` with two placed uses (`u0`, `u1`) of a two-root `Card` component,
/// a file-route use (`u_file`) of `Card`, and a created inline `if` arm.
/// `u0` gives a `site_constants` row on root 0 and a `site_targets` binding on
/// root 1; `u1` gives its own `site_constants` row for the same `(0, 0, 10)`
/// property as `u0`, proving overrides are per arm.
fn site_plan() -> (Tables, ArmId, ArmId, ArmId, ArmId, ComponentId) {
    let mut b = Builder::new("app", "site-rows", 1);
    let number = b.number();
    let boolean = b.boolean();

    let card = b.component("Card");
    let [r0_box, r0_child, r1_box] = ["r0_box", "r0_child", "r1_box"].map(|name| b.object(card, name));
    b.element(
        card,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 1, parent: None, object: Some(r0_box), constants: &[(10, EngineValue::Number(50.0))] },
            MadeObject { kind: 134, parent: Some(0), object: Some(r0_child), constants: &[] },
        ],
    );
    b.element(
        card,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 1 } },
        &[MadeObject { kind: 1, parent: None, object: Some(r1_box), constants: &[] }],
    );

    let page = b.component("Page");
    b.value_prop(page, "w", number);
    b.value_prop(page, "open", boolean);
    let [holder, file_host, inline_obj, site_obj0, site_obj1] = ["holder", "file_host", "inline_obj", "site_obj0", "site_obj1"].map(|name| b.object(page, name));
    let u0 = b.use_of(page, holder, Arm::Placed(card, &[]));
    b.seat(u0, Seat { after: None, order: 0 });
    let u1 = b.use_of(page, holder, Arm::Placed(card, &[]));
    b.seat(u1, Seat { after: None, order: 1 });
    let u_file = b.use_of(page, file_host, Arm::Component(card, &[]));
    let r_inline = b.region(page, RegionKind::If, holder, |e| { e.prop(1); }, &[Arm::Created(inline_obj)]);
    b.seat(r_inline, Seat { after: None, order: 2 });
    let inline_arm = b.arm_of(r_inline, 0).unwrap();
    b.element(page, ElementAt::Arm(inline_arm), &[MadeObject { kind: 1, parent: None, object: Some(inline_obj), constants: &[] }]);

    let arm0 = b.arm_of(u0, 0).unwrap();
    let arm1 = b.arm_of(u1, 0).unwrap();
    let arm_file = b.arm_of(u_file, 0).unwrap();
    b.site_constant(arm0, 0, 0, 10, EngineValue::Number(120.0));
    b.site_constant(arm0, 0, 1, 11, EngineValue::Bool(true));
    b.site_constant(arm1, 0, 0, 10, EngineValue::Number(240.0));
    b.bind_site(
        page,
        site_obj0,
        "width",
        &[primer_plan::SiteTarget { arm: arm0, root: 1, position: 0, property: 10, kind: ValueKind::Size }],
        |e| {
            e.prop(0);
        },
    );
    b.bind_site(
        page,
        site_obj1,
        "width",
        &[primer_plan::SiteTarget { arm: arm1, root: 1, position: 0, property: 10, kind: ValueKind::Size }],
        |e| {
            e.prop(0);
        },
    );

    let route = b.route("page", page, Presentation::Push);
    b.fill_value(route, 0, |e| { e.number(80.0); });
    b.fill_value(route, 1, |e| { e.boolean(true); });
    (b.finish(), arm0, arm1, arm_file, inline_arm, card)
}

#[test]
fn site_constants_and_site_targets_round_trip_dump_and_expose_overrides() {
    assert_eq!(primer_plan::PLAN_FORMAT_VERSION, 34);
    let (t, arm0, arm1, arm_file, inline_arm, card) = site_plan();
    let bytes = primer_plan::encode_plan(&t).unwrap();
    assert_eq!(primer_plan::decode_plan(&bytes).unwrap(), t);
    // Older format bytes are still refused.
    let mut old = bytes.clone();
    old[4..6].copy_from_slice(&21u16.to_le_bytes());
    assert_eq!(
        primer_plan::decode_plan(&old),
        Err(primer_plan::BytesError::UnknownVersion { found: 21, known: 34 })
    );
    let plan = Plan::load(t.clone(), &Provides::nothing()).expect("site_constants and site_targets load");
    assert_eq!(plan.instance_roots(card).len(), 2);
    assert_eq!(plan.tables().site_constants_of(arm0).map(<[_]>::len), Some(2));
    assert_eq!(plan.tables().site_constants_of(arm1).map(<[_]>::len), Some(1));
    assert_eq!(plan.tables().site_constants_of(arm_file).map(<[_]>::len), Some(0));
    assert_eq!(plan.tables().site_constants_of(inline_arm).map(<[_]>::len), Some(0));
    assert_eq!(plan.tables().site_targets_of(BindingId(0)).len(), 1);
    assert!(plan.site_overrides(arm0, 0, 0, 10));
    assert!(plan.site_overrides(arm0, 0, 1, 11));
    assert!(plan.site_overrides(arm0, 1, 0, 10));
    assert!(!plan.site_overrides(arm0, 1, 0, 11));
    assert!(plan.site_overrides(arm1, 0, 0, 10));
    assert!(!plan.site_overrides(arm1, 0, 1, 11));

    let dump = plan.tables().dump();
    for line in [
        "site=0+2",
        "site=2+1",
        "site_constant 0 root=0 position=0 property=10 value=number 120.0#42f00000",
        "site_constant 1 root=0 position=1 property=11 value=bool true",
        "site_constant 2 root=0 position=0 property=10 value=number 240.0#43700000",
        &format!("site_target 0 binding=b0 arm=m{} root=1 position=0 property=10 kind=size", arm0.0),
        &format!("site_target 1 binding=b1 arm=m{} root=1 position=0 property=10 kind=size", arm1.0),
    ] {
        assert!(dump.contains(line), "{line}\n{dump}");
    }
}

#[test]
fn site_constants_and_site_targets_refuse_every_malformed_shape() {
    let (base, arm0, arm1, arm_file, inline_arm, _) = site_plan();

    // ArmRow::site out of range.
    let mut t = base.clone();
    t.arms[arm0.index()].site = Rows::new(0, 99);
    expect(&malformed(t), Table::Arms, arm0.0, "site", Problem::OutOfRange);

    // Non-empty ArmRow::site on a file-route component arm and on an inline created arm.
    let mut t = base.clone();
    t.arms[arm_file.index()].site = Rows::new(0, 1);
    expect(&malformed(t), Table::Arms, arm_file.0, "site", Problem::WrongKind);

    let mut t = base.clone();
    t.arms[inline_arm.index()].site = Rows::new(0, 1);
    expect(&malformed(t), Table::Arms, inline_arm.0, "site", Problem::WrongKind);

    // ArmRow::site not tiling site_constants, and trailing unowned site_constant.
    let mut t = base.clone();
    t.arms[arm0.index()].site = Rows::new(1, 1);
    expect(&malformed(t), Table::Arms, arm0.0, "site", Problem::NotOwned);

    let mut t = base.clone();
    t.site_constants.push(primer_plan::SiteConstantRow { root: 0, position: 0, property: 99, value: EngineValue::Bool(false) });
    expect(&malformed(t), Table::SiteConstants, 3, "arm", Problem::NotOwned);

    // site_constants: root out of range.
    let mut t = base.clone();
    t.site_constants[0].root = 2;
    expect(&malformed(t), Table::SiteConstants, 0, "root", Problem::OutOfRange);

    // site_constants: position out of range (root 0 has 2 objects: 0 and 1).
    let mut t = base.clone();
    t.site_constants[0].position = 2;
    expect(&malformed(t), Table::SiteConstants, 0, "position", Problem::OutOfRange);

    // site_constants: non-finite number, EngineValue::Object, and out-of-range string/asset.
    let mut t = base.clone();
    t.site_constants[0].value = EngineValue::Number(f32::NAN);
    expect(&malformed(t), Table::SiteConstants, 0, "value", Problem::NotFinite);

    let mut t = base.clone();
    t.site_constants[0].value = EngineValue::Object(0);
    expect(&malformed(t), Table::SiteConstants, 0, "value", Problem::WrongKind);

    let mut t = base.clone();
    t.site_constants[0].value = EngineValue::Text(primer_plan::StrId(999));
    expect(&malformed(t), Table::SiteConstants, 0, "value", Problem::OutOfRange);

    let mut t = base.clone();
    t.site_constants[0].value = EngineValue::Asset(primer_plan::StrId(999));
    expect(&malformed(t), Table::SiteConstants, 0, "value", Problem::OutOfRange);

    // site_targets: binding out of range, every-frame binding, and out of order.
    let mut t = base.clone();
    t.site_targets[0].binding = BindingId(99);
    expect(&malformed(t), Table::SiteTargets, 0, "binding", Problem::OutOfRange);

    let mut t = base.clone();
    let target_binding = t.site_targets[0].binding.index();
    t.bindings[target_binding].when = primer_plan::When::EveryFrame;
    expect(&malformed(t), Table::SiteTargets, 0, "binding", Problem::WrongKind);

    let mut t = base.clone();
    t.site_targets.swap(0, 1);
    expect(&malformed(t), Table::SiteTargets, 1, "binding", Problem::OutOfOrder);

    // site_targets: arm out of range, not placed (file component arm or created object arm), and not owned by binding's component.
    let mut t = base.clone();
    t.site_targets[0].arm = ArmId(99);
    expect(&malformed(t), Table::SiteTargets, 0, "arm", Problem::OutOfRange);

    let mut t = base.clone();
    t.site_targets[0].arm = arm_file;
    expect(&malformed(t), Table::SiteTargets, 0, "arm", Problem::WrongKind);

    let mut t = base.clone();
    t.site_targets[0].arm = inline_arm;
    expect(&malformed(t), Table::SiteTargets, 0, "arm", Problem::WrongKind);

    let mut b = Builder::new("app", "other-owner", 1);
    let number = b.number();
    let leaf = b.component("Leaf");
    b.element(leaf, ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } }, &[MadeObject { kind: 1, parent: None, object: None, constants: &[] }]);
    let mid = b.component("Mid");
    let u_leaf = b.use_of(mid, ObjectId(0), Arm::Placed(leaf, &[]));
    b.seat(u_leaf, Seat { after: None, order: 0 });
    let leaf_arm = b.arm_of(u_leaf, 0).unwrap();
    let top = b.component("Top");
    b.value_prop(top, "w", number);
    let [h, s_obj] = ["h", "s_obj"].map(|name| b.object(top, name));
    let u_mid = b.use_of(top, h, Arm::Placed(mid, &[]));
    b.seat(u_mid, Seat { after: None, order: 0 });
    b.bind_site(top, s_obj, "width", &[primer_plan::SiteTarget { arm: leaf_arm, root: 0, position: 0, property: 10, kind: ValueKind::Size }], |e| { e.prop(0); });
    let route = b.route("top", top, Presentation::Push);
    b.fill_value(route, 0, |e| { e.number(1.0); });
    expect(&malformed(b.finish()), Table::SiteTargets, 0, "arm", Problem::NotOwned);

    // site_targets: root out of range, position out of range, Face kind, invalid measure side.
    let mut t = base.clone();
    t.site_targets[0].root = 2;
    expect(&malformed(t), Table::SiteTargets, 0, "root", Problem::OutOfRange);

    let mut t = base.clone();
    t.site_targets[0].position = 1;
    expect(&malformed(t), Table::SiteTargets, 0, "position", Problem::OutOfRange);

    let mut t = base.clone();
    t.site_targets[0].kind = ValueKind::Face(0);
    expect(&malformed(t), Table::SiteTargets, 0, "kind", Problem::OutOfRange);

    let mut t = base.clone();
    t.site_targets[0].kind = ValueKind::Points(Measure { side: 4, floor: false });
    expect(&malformed(t), Table::SiteTargets, 0, "kind", Problem::OutOfRange);

    // Duplicate (root, position, property) on one arm:
    // 1) twice in site_constants
    let mut t = base.clone();
    t.site_constants[1] = primer_plan::SiteConstantRow { root: 0, position: 0, property: 10, value: EngineValue::Number(99.0) };
    expect(&malformed(t), Table::SiteConstants, 1, "property", Problem::Duplicate);

    // 2) twice in site_targets
    let mut t = base.clone();
    t.site_targets[1].arm = arm0;
    expect(&malformed(t), Table::SiteTargets, 1, "property", Problem::Duplicate);

    // 3) once in site_constants and once in site_targets
    let mut t = base.clone();
    t.site_targets[0].root = 0;
    t.site_targets[0].position = 0;
    t.site_targets[0].property = 10;
    expect(&malformed(t), Table::SiteTargets, 0, "property", Problem::Duplicate);

    // Sanity check: arm1 has its own distinct (0, 0, 10) and loads cleanly.
    assert_ne!(arm0, arm1);
    Plan::load(base, &Provides::nothing()).expect("distinct arms may override the same property");
}

#[test]
fn site_targets_refuse_file_held_parent_bindings_and_allow_dedicated_and_made_ones() {
    let make_base = || {
        let mut b = Builder::new("app", "site-file-parent", 1);
        let number = b.number();
        let chip = b.component("Chip");
        b.element(
            chip,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[MadeObject { kind: 1, parent: None, object: None, constants: &[] }],
        );
        let page = b.component("Page");
        b.value_prop(page, "w", number);
        let [holder, file_box, site_obj, made_box] = ["holder", "file_box", "site_obj", "made_box"].map(|name| b.object(page, name));
        let made_el = b.element(
            page,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[MadeObject { kind: 1, parent: None, object: Some(made_box), constants: &[] }],
        );
        let u = b.use_of(page, holder, Arm::Placed(chip, &[]));
        b.seat(u, Seat { after: None, order: 0 });
        let arm = b.arm_of(u, 0).unwrap();
        let route = b.route("page", page, Presentation::Push);
        b.fill_value(route, 0, |e| { e.number(80.0); });
        (b, page, holder, file_box, site_obj, made_box, made_el, arm)
    };

    // 1. Binding on ObjectId(0) (component root) with site_targets is refused.
    {
        let (mut b, page, _, _, _, _, _, arm) = make_base();
        b.bind_site(page, ObjectId(0), "width", &[primer_plan::SiteTarget { arm, root: 0, position: 0, property: 10, kind: ValueKind::Size }], |e| { e.prop(0); });
        expect(&malformed(b.finish()), Table::SiteTargets, 0, "binding", Problem::WrongKind);
    }

    // 2. Non-made binding with both binding_targets and site_targets is refused.
    {
        let (mut b, page, _, file_box, _, _, made_el, arm) = make_base();
        b.bind(page, file_box, "opacity", |e| { e.prop(0); });
        assert!(b.made_targets(page, file_box, "opacity", &[MadeTarget { element: made_el, position: 0, property: 4, kind: ValueKind::Number }]));
        assert!(b.site_targets(page, file_box, "opacity", &[primer_plan::SiteTarget { arm, root: 0, position: 0, property: 4, kind: ValueKind::Number }]));
        expect(&malformed(b.finish()), Table::SiteTargets, 0, "binding", Problem::WrongKind);
    }

    // 3. Binding on a file-held object (region holder) with site_targets is refused.
    {
        let (mut b, page, holder, _, _, _, _, arm) = make_base();
        b.bind_site(page, holder, "width", &[primer_plan::SiteTarget { arm, root: 0, position: 0, property: 10, kind: ValueKind::Size }], |e| { e.prop(0); });
        expect(&malformed(b.finish()), Table::SiteTargets, 0, "binding", Problem::WrongKind);
    }

    // 4. Binding on a file-held object that also carries a non-site binding is refused.
    {
        let (mut b, page, _, file_box, _, _, _, arm) = make_base();
        b.bind(page, file_box, "opacity", |e| { e.prop(0); });
        b.bind_site(page, file_box, "width", &[primer_plan::SiteTarget { arm, root: 0, position: 0, property: 10, kind: ValueKind::Size }], |e| { e.prop(0); });
        expect(&malformed(b.finish()), Table::SiteTargets, 0, "binding", Problem::WrongKind);
    }

    // 5. Binding on a file-held object that also has a handler is refused.
    {
        let (mut b, page, _, file_box, _, _, _, arm) = make_base();
        let noop = b.component_action(page, "noop", &[], |_| {});
        b.on(page, file_box, "tap", &[], Does::Action(noop), &[]);
        b.bind_site(page, file_box, "width", &[primer_plan::SiteTarget { arm, root: 0, position: 0, property: 10, kind: ValueKind::Size }], |e| { e.prop(0); });
        expect(&malformed(b.finish()), Table::SiteTargets, 0, "binding", Problem::WrongKind);
    }

    // 6. Firing a trigger on a dedicated site-binding object is refused.
    {
        let (mut b, page, _, _, site_obj, _, _, arm) = make_base();
        b.component_action(page, "boom", &[], |e| { e.fire(site_obj, "go"); });
        b.bind_site(page, site_obj, "width", &[primer_plan::SiteTarget { arm, root: 0, position: 0, property: 10, kind: ValueKind::Size }], |e| { e.prop(0); });
        expect(&malformed(b.finish()), Table::ComponentActions, 0, "body", Problem::WrongKind);
    }

    // 7. Dedicated site_obj with multiple site_targets bindings AND a made parent binding
    //    with both binding_targets and site_targets both load cleanly.
    {
        let (mut b, page, _, _, site_obj, made_box, made_el, arm) = make_base();
        b.bind_site(page, site_obj, "width", &[primer_plan::SiteTarget { arm, root: 0, position: 0, property: 10, kind: ValueKind::Size }], |e| { e.prop(0); });
        b.bind_site(page, site_obj, "height", &[primer_plan::SiteTarget { arm, root: 0, position: 0, property: 11, kind: ValueKind::Size }], |e| { e.prop(0); });
        b.bind_made(page, made_box, "opacity", &[MadeTarget { element: made_el, position: 0, property: 4, kind: ValueKind::Number }], |e| { e.prop(0); });
        assert!(b.site_targets(page, made_box, "opacity", &[primer_plan::SiteTarget { arm, root: 0, position: 0, property: 4, kind: ValueKind::Number }]));
        Plan::load(b.finish(), &Provides::nothing()).expect("dedicated site bindings and made parent bindings with site_targets load");
    }
}

#[test]
fn top_level_arm_roots_join_instance_roots_and_accept_site_rows() {
    let mut b = Builder::new("app", "top-level-arm-site", 1);
    let boolean = b.boolean();

    let badge = b.component("Badge");
    b.value_prop(badge, "on", boolean);
    let arm_obj = b.object(badge, "arm_box");
    let choice = b.region(badge, RegionKind::If, ObjectId(0), |e| { e.prop(0); }, &[Arm::Created(arm_obj)]);
    b.seat(choice, Seat { after: None, order: 0 });
    let badge_arm = b.arm_of(choice, 0).unwrap();
    let static_el = b.element(
        badge,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 1 } },
        &[MadeObject { kind: 1, parent: None, object: None, constants: &[] }],
    );
    let arm_el = b.element(
        badge,
        ElementAt::Arm(badge_arm),
        &[
            MadeObject { kind: 1, parent: None, object: Some(arm_obj), constants: &[] },
            MadeObject { kind: 2, parent: Some(0), object: None, constants: &[] },
        ],
    );

    let page = b.component("Page");
    b.value_prop(page, "on", boolean);
    b.value_prop(page, "hidden", boolean);
    let holder = b.object(page, "holder");
    let site_obj = b.object(page, "site");
    let u = b.use_of(
        page,
        holder,
        Arm::Placed(badge, &[primer_plan::ArmFill::Value(&|e| { e.prop(0); })]),
    );
    b.seat(u, Seat { after: None, order: 0 });
    let placed_arm = b.arm_of(u, 0).unwrap();
    // Root 0 is `static_el`, root 1 is `arm_el` (top-level arm under ObjectId(0)).
    b.site_constant(placed_arm, 0, 0, 20, EngineValue::Unsigned(2));
    b.site_constant(placed_arm, 1, 0, 20, EngineValue::Unsigned(2));
    b.bind_site(
        page,
        site_obj,
        "hidden",
        &[
            primer_plan::SiteTarget { arm: placed_arm, root: 0, position: 0, property: 21, kind: ValueKind::Bool },
            primer_plan::SiteTarget { arm: placed_arm, root: 1, position: 1, property: 21, kind: ValueKind::Bool },
        ],
        |e| { e.prop(1); },
    );

    let route = b.route("page", page, Presentation::Push);
    b.fill_value(route, 0, |e| { e.boolean(true); });
    b.fill_value(route, 1, |e| { e.boolean(true); });

    let plan = Plan::load(b.finish(), &Provides::nothing()).expect("top-level arm site rows load");
    assert_eq!(plan.instance_roots(badge), &[static_el, arm_el]);
    assert_eq!(plan.instance_root_index(static_el), Some(0));
    assert_eq!(plan.instance_root_index(arm_el), Some(1));
    assert!(plan.site_overrides(placed_arm, 0, 0, 20));
    assert!(plan.site_overrides(placed_arm, 1, 0, 20));
    assert!(plan.site_overrides(placed_arm, 1, 1, 21));
    assert!(!plan.site_overrides(placed_arm, 1, 0, 21));
}

#[test]
fn faces_and_face_targets_load_dump_and_reject_malformed() {
    let (mut base, _) = created();
    let reg = StrId(base.strings.len() as u32);
    base.strings.push("assets/brand.ttf".to_owned());
    let bold = StrId(base.strings.len() as u32);
    base.strings.push("assets/brand-bold.ttf".to_owned());
    let italic = StrId(base.strings.len() as u32);
    base.strings.push("assets/brand-italic.ttf".to_owned());
    base.faces = vec![primer_plan::FaceRow { slots: Rows::new(0, 3) }];
    base.face_slots = vec![
        primer_plan::FaceSlotRow { weights: (400.0, 400.0), italic: false, asset: reg },
        primer_plan::FaceSlotRow { weights: (700.0, 700.0), italic: false, asset: bold },
        primer_plan::FaceSlotRow { weights: (400.0, 400.0), italic: true, asset: italic },
    ];
    base.binding_targets[0].kind = ValueKind::Face(0);

    let bytes = primer_plan::encode_plan(&base).unwrap();
    assert_eq!(primer_plan::decode_plan(&bytes).unwrap(), base);
    let plan = Plan::load(base.clone(), &Provides::nothing()).expect("face table and target load");
    let t = plan.tables();
    assert_eq!(t.face_asset(0, &primer_plan::Value::text("400 normal")), Some("assets/brand.ttf"));
    assert_eq!(t.face_asset(0, &primer_plan::Value::text("700 normal")), Some("assets/brand-bold.ttf"));
    assert_eq!(t.face_asset(0, &primer_plan::Value::text("400 italic")), Some("assets/brand-italic.ttf"));
    assert_eq!(t.face_asset(0, &primer_plan::Value::text("not-a-face")), None);
    let dump = t.dump();
    assert!(dump.contains("face 0 slots=0+3"), "{dump}");
    let w700 = format!("700.0#{:016x}", 700.0_f64.to_bits());
    assert!(dump.contains(&format!("face_slot 1 weights={w700}..{w700} italic=false")), "{dump}");

    // Out-of-range face table index on binding_targets.
    let mut bad = base.clone();
    bad.binding_targets[0].kind = ValueKind::Face(1);
    expect(&malformed(bad), Table::BindingTargets, 0, "kind", Problem::OutOfRange);

    // Empty face row.
    let mut bad = base.clone();
    bad.faces[0].slots = Rows::new(0, 0);
    expect(&malformed(bad), Table::Faces, 0, "slots", Problem::WrongCount);

    // Out-of-range slots range.
    let mut bad = base.clone();
    bad.faces[0].slots = Rows::new(0, 4);
    expect(&malformed(bad), Table::Faces, 0, "slots", Problem::OutOfRange);

    // Unowned trailing slot.
    let mut bad = base.clone();
    bad.faces[0].slots = Rows::new(0, 2);
    expect(&malformed(bad), Table::FaceSlots, 2, "slots", Problem::NotOwned);

    // Non-finite weights.
    let mut bad = base.clone();
    bad.face_slots[0].weights.0 = f64::NAN;
    expect(&malformed(bad), Table::FaceSlots, 0, "weights", Problem::NotFinite);

    // Inverted weight range.
    let mut bad = base.clone();
    bad.face_slots[0].weights = (700.0, 400.0);
    expect(&malformed(bad), Table::FaceSlots, 0, "weights", Problem::OutOfOrder);

    // Asset StrId out of range.
    let mut bad = base.clone();
    bad.face_slots[0].asset = StrId(9_999);
    expect(&malformed(bad), Table::FaceSlots, 0, "asset", Problem::OutOfRange);

    // Italic slot before upright slot within one face table.
    let mut bad = base.clone();
    bad.faces = vec![primer_plan::FaceRow { slots: Rows::new(0, 2) }];
    bad.face_slots = vec![
        primer_plan::FaceSlotRow { weights: (400.0, 400.0), italic: true, asset: italic },
        primer_plan::FaceSlotRow { weights: (400.0, 400.0), italic: false, asset: reg },
    ];
    expect(&malformed(bad), Table::FaceSlots, 1, "italic", Problem::OutOfOrder);

    // Reversed weights within the same slant group.
    let mut bad = base.clone();
    bad.faces = vec![primer_plan::FaceRow { slots: Rows::new(0, 2) }];
    bad.face_slots = vec![
        primer_plan::FaceSlotRow { weights: (700.0, 700.0), italic: false, asset: bold },
        primer_plan::FaceSlotRow { weights: (400.0, 400.0), italic: false, asset: reg },
    ];
    expect(&malformed(bad), Table::FaceSlots, 1, "weights", Problem::OutOfOrder);

    // Overlapping or touching weight ranges within the same slant group.
    let mut bad = base.clone();
    bad.faces = vec![primer_plan::FaceRow { slots: Rows::new(0, 2) }];
    bad.face_slots = vec![
        primer_plan::FaceSlotRow { weights: (400.0, 500.0), italic: false, asset: reg },
        primer_plan::FaceSlotRow { weights: (500.0, 700.0), italic: false, asset: bold },
    ];
    expect(&malformed(bad), Table::FaceSlots, 1, "weights", Problem::OutOfOrder);

    // Duplicate weight within italic slant group.
    let mut bad = base.clone();
    bad.faces = vec![primer_plan::FaceRow { slots: Rows::new(0, 2) }];
    bad.face_slots = vec![
        primer_plan::FaceSlotRow { weights: (400.0, 400.0), italic: true, asset: italic },
        primer_plan::FaceSlotRow { weights: (400.0, 400.0), italic: true, asset: italic },
    ];
    expect(&malformed(bad), Table::FaceSlots, 1, "weights", Problem::OutOfOrder);

    // Separate face tables reset slant and weight ordering independently.
    let mut two_faces = base.clone();
    two_faces.faces = vec![
        primer_plan::FaceRow { slots: Rows::new(0, 1) },
        primer_plan::FaceRow { slots: Rows::new(1, 1) },
    ];
    two_faces.face_slots = vec![
        primer_plan::FaceSlotRow { weights: (700.0, 700.0), italic: true, asset: italic },
        primer_plan::FaceSlotRow { weights: (400.0, 400.0), italic: false, asset: reg },
    ];
    Plan::load(two_faces, &Provides::nothing()).expect("independent face tables reset slant/weight order");

    // Valid ValueKind::Face on site_targets loads cleanly.
    let (mut site_t, ..) = site_plan();
    let s = StrId(site_t.strings.len() as u32);
    site_t.strings.push("assets/brand.ttf".to_owned());
    site_t.faces = vec![primer_plan::FaceRow { slots: Rows::new(0, 1) }];
    site_t.face_slots = vec![primer_plan::FaceSlotRow { weights: (400.0, 400.0), italic: false, asset: s }];
    site_t.site_targets[0].kind = ValueKind::Face(0);
    Plan::load(site_t, &Provides::nothing()).expect("site_targets with ValueKind::Face loads");
}

#[test]
fn follows_round_trip_and_loader_checks() {
    use primer_plan::{FollowRef, MadeFollowPart};

    let mut b = Builder::new("app", "follows", 1);
    let page = b.component("Page");
    let holder = b.object(page, "holder");
    let file_target = b.object(page, "backdrop");
    let arm_obj = b.object(page, "arm_card");
    let region = b.region(
        page,
        RegionKind::Match,
        holder,
        |e| {
            e.number(0.0);
        },
        &[Arm::Created(arm_obj)],
    );
    b.seat(region, Seat { after: None, order: 0 });
    let arm = b.arm_of(region, 0).unwrap();
    let card = b.element(
        page,
        ElementAt::Arm(arm),
        &[
            MadeObject { kind: 1, parent: None, object: Some(arm_obj), constants: &[] },
            MadeObject { kind: 60007, parent: Some(0), object: None, constants: &[] },
        ],
    );
    b.follow(
        page,
        None,
        &[
            MadeFollowPart { kind: 31, constants: &[(55, EngineValue::Unsigned(1000))] },
            MadeFollowPart { kind: 60006, constants: &[(60040, EngineValue::Number(80.0))] },
        ],
        0,
        &[FollowRef::File(file_target)],
        FollowRef::Made { element: card, position: 1 },
    );
    b.route("home", page, Presentation::Push);
    let tables = b.finish();
    let plan = Plan::load(tables.clone(), &Provides::nothing()).expect("valid follow plan loads");
    let bytes = primer_plan::encode_plan(plan.tables()).expect("follow plan encodes");
    let decoded = Plan::load(primer_plan::decode_plan(&bytes).expect("follow plan decodes"), &Provides::nothing()).expect("decoded follow plan loads");
    assert_eq!(decoded.tables().follows, plan.tables().follows);
    assert!(plan.dump().contains("follow 0 component=c0"), "dump includes follow row: {}", plan.dump());

    // Invalid animation part index is rejected.
    let mut bad = tables.clone();
    bad.follows[0].animation = 2;
    expect(&malformed(bad), Table::Follows, 0, "animation", Problem::OutOfRange);

    // Invalid FollowRef::Made position is rejected.
    let mut bad = tables.clone();
    bad.follows[0].source = FollowRef::Made { element: card, position: 5 };
    expect(&malformed(bad), Table::Follows, 0, "source", Problem::OutOfRange);

    // Invalid FollowRef::File object id is rejected.
    let mut bad = tables;
    bad.follow_targets[0].target = FollowRef::File(ObjectId(99));
    expect(&malformed(bad), Table::FollowTargets, 0, "target", Problem::OutOfRange);
}

#[test]
fn children_region_and_arm_slot_round_trip_load_and_reject_invalid() {
    let mut b = Builder::new("app", "slot", 1);
    let text_ty = b.text();
    let bool_ty = b.boolean();

    // Card: wholly made, with a `children` region inside its column.
    let card = b.component("Card");
    let card_col = b.object(card, "col");
    b.element(
        card,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, constants: &[], object: Some(card_col) }],
    );
    b.children(card, card_col, Seat { after: None, order: 0 });
    b.children_when(card, card_col, Seat { after: None, order: 1 }, |e| {
        e.boolean(true);
    });

    // Slot fill component: wholly made, takes one text prop.
    let fill = b.component("Page$slot_0");
    b.value_prop(fill, "label", text_ty);
    let fill_text = b.object(fill, "t");
    let fill_el = b.element(
        fill,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 134, parent: None, constants: &[], object: Some(fill_text) }],
    );
    b.bind(fill, fill_text, "text", |e| {
        e.prop(0);
    });
    assert!(b.made_targets(fill, fill_text, "text", &[MadeTarget { element: fill_el, position: 0, property: 160, kind: ValueKind::Text }]));

    // Page: uses Card and attaches SlotFill(fill, [prop(0)]).
    let page = b.component("Page");
    b.value_prop(page, "title", text_ty);
    let holder = b.object(page, "holder");
    let use_reg = b.use_of(page, holder, Arm::Placed(card, &[]));
    b.seat(use_reg, Seat { after: None, order: 0 });
    let use_arm = b.arm_of(use_reg, 0).unwrap();
    let title_fill = |e: &mut primer_plan::Emitter| {
        e.prop(0);
    };
    b.arm_slot(use_arm, fill, &[primer_plan::ArmFill::Value(&title_fill)]);

    let route = b.route("home", page, Presentation::Push);
    b.fill_value(route, 0, |e| {
        e.text("Hello");
    });

    let base = b.finish();
    let bytes = primer_plan::encode_plan(&base).unwrap();
    assert_eq!(primer_plan::decode_plan(&bytes).unwrap(), base);
    let plan = Plan::load(base.clone(), &Provides::nothing()).expect("children + slot plan loads");
    assert_eq!(plan.tables().slot_props_of(use_arm).map(<[_]>::len), Some(1));
    assert!(base.dump().contains("kind=children"));
    assert!(base.dump().contains("slot=c1 slot_props=0+1"));

    // RegionKind::Children must have a seat.
    let mut bad = base.clone();
    bad.regions[0].seat = None;
    expect(&malformed(bad), Table::Regions, 0, "seat", Problem::WrongKind);

    // RegionKind::Children must have reset = true.
    let mut bad = base.clone();
    bad.regions[0].reset = false;
    expect(&malformed(bad), Table::Regions, 0, "reset", Problem::WrongKind);

    // RegionKind::Children cannot have arms.
    let mut bad = base.clone();
    bad.regions[0].arms = Rows::new(0, 1);
    expect(&malformed(bad), Table::Regions, 0, "arms", Problem::WrongCount);

    // ArmRow::slot prop count mismatch is rejected.
    let mut bad = base.clone();
    bad.arms[0].slot = Some(primer_plan::SlotFill { component: fill, props: Rows::empty() });
    expect(&malformed(bad), Table::Arms, 0, "slot", Problem::WrongCount);

    // Exponential slot nesting past MAX_INSTANCES is rejected at load time.
    let mut exp = Builder::new("app", "exp", 1);
    let dbl = exp.component("Double");
    let dbl_col = exp.object(dbl, "col");
    exp.element(
        dbl,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, constants: &[], object: Some(dbl_col) }],
    );
    exp.children(dbl, dbl_col, Seat { after: None, order: 0 });
    exp.children(dbl, dbl_col, Seat { after: None, order: 1 });
    let mut prev = exp.component("Leaf");
    exp.element(
        prev,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[MadeObject { kind: 409, parent: None, constants: &[], object: None }],
    );
    for level in 0..9 {
        let next = exp.component(&format!("Level{level}"));
        let r = exp.use_of(next, ObjectId(0), Arm::Placed(dbl, &[]));
        exp.seat(r, Seat { after: None, order: 0 });
        let a = exp.arm_of(r, 0).unwrap();
        exp.arm_slot(a, prev, &[]);
        prev = next;
    }
    let _ = exp.route("home", prev, Presentation::Push);
    let _ = bool_ty;
    let err = malformed(exp.finish());
    assert!(matches!(err.problem, Problem::TooLarge | Problem::TooDeep), "{err:?}");
}

#[test]
fn for_placed_arm_loads_and_checks_seat() {
    let mut b = Builder::new("app", "for_placed", 1);
    let text = b.text();
    let list_text = b.list(text);
    let number = b.number();

    let row = b.component("Row");
    b.value_prop(row, "label", text);
    let row_root = b.object(row, "root");
    b.element(
        row,
        ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
        &[
            MadeObject { kind: 1, parent: None, object: Some(row_root), constants: &[] },
            MadeObject { kind: 2, parent: Some(0), object: None, constants: &[(4, EngineValue::Number(10.0))] },
        ],
    );

    let screen = b.component("Screen");
    b.value_prop(screen, "items", list_text);
    b.value_prop(screen, "w", number);
    let holder = b.object(screen, "holder");
    let site_obj = b.object(screen, "");
    let for_region = b.for_each(
        screen,
        holder,
        text,
        |e| {
            e.prop(0);
        },
        |e| {
            e.param(0);
        },
        Arm::Placed(
            row,
            &[primer_plan::ArmFill::Value(&|e| {
                e.param(0);
            })],
        ),
    );
    b.seat(for_region, Seat { after: None, order: 0 });
    let arm = b.arm_of(for_region, 0).unwrap();
    b.site_constant(arm, 0, 1, 5, EngineValue::Number(24.0));
    let binding = b.bind(screen, site_obj, "width", |e| {
        e.prop(1);
    });
    b.site_targets(
        screen,
        site_obj,
        "width",
        &[primer_plan::SiteTarget { arm, root: 0, position: 1, property: 4, kind: ValueKind::Number }],
    );
    let _ = binding;

    let tables = b.finish();
    let bytes = primer_plan::encode_plan(&tables).unwrap();
    assert_eq!(primer_plan::decode_plan(&bytes).unwrap(), tables);
    let plan = Plan::load(tables.clone(), &Provides::nothing()).expect("placed for region loads");
    assert_eq!(plan.tables().regions[0].kind, RegionKind::For);
    assert_eq!(plan.tables().arms[0].route, ArmRoute::Created);
    assert_eq!(plan.tables().site_constants_of(arm).unwrap().len(), 1);
    assert_eq!(plan.tables().site_targets.len(), 1);

    // Missing seat on placed `for` is refused.
    let mut no_seat = tables.clone();
    no_seat.regions[0].seat = None;
    expect(&malformed(no_seat), Table::Regions, 0, "seat", Problem::WrongKind);

    // Seat on file-route `for` is refused.
    let mut file_with_seat = tables;
    file_with_seat.arms[0].route = ArmRoute::File;
    file_with_seat.arms[0].site = Rows::empty();
    file_with_seat.site_constants.clear();
    file_with_seat.site_targets.clear();
    expect(&malformed(file_with_seat), Table::Regions, 0, "seat", Problem::WrongKind);
}

#[test]
fn command_motions_round_trip_and_reject_malformed_references() {
    use primer_plan::{MadeMotionPart, MotionTarget};

    let mut b = Builder::new("app", "x", 1);
    let page = b.component("Page");
    let holder = b.object(page, "holder");
    let file_target = b.object(page, "backdrop");
    let arm_obj = b.object(page, "arm_card");
    let bool_ty = b.boolean();
    b.input(page, ObjectId(0), "nux.move 0", bool_ty, |e| {
        e.boolean(true);
    });
    let region = b.region(
        page,
        RegionKind::Match,
        holder,
        |e| {
            e.number(0.0);
        },
        &[Arm::Created(arm_obj)],
    );
    b.seat(region, Seat { after: None, order: 0 });
    let arm = b.arm_of(region, 0).unwrap();
    let card = b.element(
        page,
        ElementAt::Arm(arm),
        &[
            MadeObject { kind: 1, parent: None, object: Some(arm_obj), constants: &[] },
            MadeObject { kind: 60000, parent: Some(0), object: None, constants: &[] },
        ],
    );
    let ev_name = b.string("animationcue 1");
    b.motion(
        page,
        None,
        &[
            MadeMotionPart { kind: 128, constants: &[(4, EngineValue::Text(ev_name))] },
            MadeMotionPart { kind: 31, constants: &[(55, EngineValue::Unsigned(1000))] },
            MadeMotionPart { kind: 53, constants: &[] },
            MadeMotionPart { kind: 56, constants: &[] },
        ],
        2,
        &[
            MotionTarget::File(file_target),
            MotionTarget::Made { element: card, position: 1 },
            MotionTarget::Part(0),
        ],
        &[("nux.move 0", 3)],
        true,
    );
    b.route("home", page, Presentation::Push);
    let tables = b.finish();
    let plan = Plan::load(tables.clone(), &Provides::nothing()).expect("valid motion plan loads");
    let bytes = primer_plan::encode_plan(plan.tables()).expect("motion plan encodes");
    let decoded = Plan::load(primer_plan::decode_plan(&bytes).expect("motion plan decodes"), &Provides::nothing()).expect("decoded motion plan loads");
    assert_eq!(decoded.tables().motions, plan.tables().motions);
    assert_eq!(decoded.tables().motion_targets, plan.tables().motion_targets);
    assert_eq!(decoded.tables().motion_inputs, plan.tables().motion_inputs);
    assert!(plan.dump().contains("motion 0 component=c0"), "dump includes motion row: {}", plan.dump());

    // Invalid definition part index is rejected.
    let mut bad = tables.clone();
    bad.motions[0].definition = 4;
    expect(&malformed(bad), Table::Motions, 0, "definition", Problem::OutOfRange);

    // Invalid MotionTarget::Part index is rejected.
    let mut bad = tables.clone();
    bad.motion_targets[2].target = MotionTarget::Part(9);
    expect(&malformed(bad), Table::MotionTargets, 2, "target", Problem::OutOfRange);

    // Invalid MotionTarget::Made position is rejected.
    let mut bad = tables.clone();
    bad.motion_targets[1].target = MotionTarget::Made { element: card, position: 5 };
    expect(&malformed(bad), Table::MotionTargets, 1, "target", Problem::OutOfRange);

    // Oversized EngineValue::Bytes in motion_constants is counted against plan/value size limits.
    let mut bad_bytes = tables.clone();
    bad_bytes.motion_constants[0].value = EngineValue::Bytes(vec![0u8; (primer_plan::limits::MAX_VALUE_SIZE as usize).saturating_mul(64).saturating_add(64)]);
    expect(&malformed(bad_bytes), Table::MotionConstants, 0, "value", Problem::TooLarge);

    // Invalid motion_inputs part index is rejected.
    let mut bad = tables;
    bad.motion_inputs[0].part = 9;
    expect(&malformed(bad), Table::MotionInputs, 0, "part", Problem::OutOfRange);
}
