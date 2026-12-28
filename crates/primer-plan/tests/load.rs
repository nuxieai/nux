//! Loading is checking: what a plan needs, and malformed plans refused with
//! the table, row and field named.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_plan::limits::{MAX_KNOWN_SIZE, MAX_PLAN_SIZE, MAX_READS, MAX_TASKS};
use primer_plan::{
    ActionId, Builder, Code, Emitter, FactRef, FieldRow, Home, Instr, LoadError, MACHINE_LEVEL, Malformed, Mode, Needs, Place, Plan,
    PreparedRow, Presentation, Problem, Provides, ReadId, SlotId, StrId, Table, Tables, TaskSchedule, TypeId, Value, WriteRow,
};

/// Two number slots, a derive over them, and an action that writes `a`.
fn small() -> (Builder, SlotId, SlotId) {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let a = b.slot("a", num, |e| {
        e.number(1.0);
    });
    let c = b.slot("c", num, |e| {
        e.number(2.0);
    });
    b.derive("sum", num, |e| {
        e.slot(a).slot(c).add();
    });
    b.action("set_a", &[("to", num)], &[a], |e| {
        e.param(0).store(a);
    });
    (b, a, c)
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
fn a_well_formed_plan_loads() {
    let (b, ..) = small();
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    assert_eq!(plan.tables().slots.len(), 2);
}

#[test]
fn a_plan_for_a_higher_machine_level_is_refused_with_needs() {
    let (mut b, ..) = small();
    b.level(MACHINE_LEVEL + 1);
    let err = Plan::load(b.finish(), &Provides::nothing()).unwrap_err();
    assert_eq!(err, LoadError::Needs(Needs::Level { plan: 2, machine: 1 }));
}

#[test]
fn needs_are_checked_before_anything_else() {
    // A newer plan may hold instructions this machine reads differently, so
    // its body is never looked at: the refusal is about what it needs.
    let (mut b, ..) = small();
    b.level(MACHINE_LEVEL + 1);
    let mut tables = b.finish();
    tables.code[0] = Instr::Number(f64::NAN);
    let err = Plan::load(tables, &Provides::nothing()).unwrap_err();
    assert!(matches!(err, LoadError::Needs(Needs::Level { .. })), "{err}");
}

#[test]
fn a_plan_naming_an_unknown_feature_is_refused_with_needs() {
    let (mut b, ..) = small();
    b.feature("haptics");
    let tables = b.finish();
    let err = Plan::load(tables.clone(), &Provides::new(["video"])).unwrap_err();
    assert_eq!(err, LoadError::Needs(Needs::Feature("haptics".into())));
    assert!(Plan::load(tables, &Provides::new(["video", "haptics"])).is_ok());
}

#[test]
fn an_out_of_range_slot_in_code_is_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    b.slot("a", num, |e| {
        e.number(0.0);
    });
    b.action("bad", &[], &[], |e| {
        e.slot(SlotId(9)).raw(Instr::SetLocal(0));
    });
    let mut tables = b.finish();
    tables.actions[0].body.locals = 1;
    let m = malformed(tables);
    expect(&m, Table::Actions, 0, "body", Some(0), Problem::OutOfRange);
    assert_eq!(m.to_string(), "actions row 0 field body at 0 is out of range");
}

#[test]
fn a_backward_jump_is_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let boolean = b.boolean();
    b.derive("d", boolean, |e| {
        e.boolean(true).raw(Instr::Jump(0));
    });
    expect(&malformed(b.finish()), Table::Derives, 0, "body", Some(1), Problem::BackwardJump);
}

#[test]
fn a_jump_out_of_its_body_is_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let boolean = b.boolean();
    b.derive("d", boolean, |e| {
        e.raw(Instr::Jump(7)).boolean(true);
    });
    expect(&malformed(b.finish()), Table::Derives, 0, "body", Some(0), Problem::JumpOutside);
}

#[test]
fn a_body_with_no_return_is_refused() {
    let (b, ..) = small();
    let mut tables = b.finish();
    // Slot `a` starts with [number 1, return]; take the return away.
    let start = tables.slots[0].start;
    tables.code[start.start as usize + 1] = Instr::Number(2.0);
    expect(&malformed(tables), Table::Slots, 0, "start", Some(1), Problem::NoReturn);
}

#[test]
fn an_empty_body_is_refused() {
    let (b, ..) = small();
    let mut tables = b.finish();
    tables.derives[0].body.len = 0;
    expect(&malformed(tables), Table::Derives, 0, "body", Some(0), Problem::NoReturn);
}

#[test]
fn a_derive_reading_a_later_derive_is_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let first = b.derive("first", num, |e| {
        e.number(1.0);
    });
    b.derive("second", num, |e| {
        e.derive(first);
    });
    let mut tables = b.finish();
    // Make the first read the second instead.
    let start = tables.derives[0].body.start as usize;
    tables.code[start] = Instr::Derive(primer_plan::DeriveId(1));
    expect(&malformed(tables), Table::Derives, 0, "body", Some(0), Problem::ReadsLaterDerive);
}

#[test]
fn a_derive_reading_itself_is_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    b.derive("loop", num, |e| {
        e.derive(primer_plan::DeriveId(0));
    });
    expect(&malformed(b.finish()), Table::Derives, 0, "body", Some(0), Problem::ReadsLaterDerive);
}

#[test]
fn a_non_finite_constant_is_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    b.slot("a", num, |e| {
        e.number(f64::INFINITY);
    });
    expect(&malformed(b.finish()), Table::Slots, 0, "start", Some(0), Problem::NotFinite);
}

#[test]
fn a_store_outside_the_declared_writes_is_refused() {
    let (mut b, a, c) = small();
    b.action("sneaky", &[], &[a], |e| {
        e.number(3.0).store(c);
    });
    expect(&malformed(b.finish()), Table::Actions, 1, "body", Some(1), Problem::StoreNotInWrites);
}

#[test]
fn a_derive_or_a_starting_value_that_stores_is_refused() {
    let (mut b, a, _) = small();
    let num = b.number();
    b.derive("stores", num, |e| {
        e.number(1.0).store(a).number(2.0);
    });
    expect(&malformed(b.finish()), Table::Derives, 1, "body", Some(1), Problem::StoreNotAllowed);

    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    b.slot("a", num, |e| {
        e.number(1.0).store(SlotId(0)).number(2.0);
    });
    expect(&malformed(b.finish()), Table::Slots, 0, "start", Some(1), Problem::StoreNotAllowed);
}

#[test]
fn a_starting_value_that_reads_state_is_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    b.slot("a", num, |e| {
        e.slot(SlotId(0));
    });
    expect(&malformed(b.finish()), Table::Slots, 0, "start", Some(0), Problem::ReadNotAllowed);
}

#[test]
fn a_write_listed_twice_is_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let a = b.slot("a", num, |e| {
        e.number(0.0);
    });
    b.action("twice", &[], &[a, a], |_| {});
    expect(&malformed(b.finish()), Table::Actions, 0, "writes", None, Problem::Duplicate);
}

#[test]
fn paths_meeting_with_different_stack_depths_are_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    b.derive("d", num, |e| {
        // if true then push 1 and 2, else push 1: the two paths meet with
        // two values and with one.
        let other = e.label();
        let end = e.label();
        e.boolean(true).jump_if_false(other);
        e.number(1.0).number(2.0).jump(end);
        e.place(other).number(1.0);
        e.place(end);
    });
    let m = malformed(b.finish());
    assert_eq!((m.table, m.row, m.field, m.problem), (Table::Derives, 0, "body", Problem::StackMismatch), "{m}");
}

#[test]
fn a_jump_into_a_region_is_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let list = b.list(num);
    b.derive("d", list, |e| {
        let item = e.local();
        let inside = e.label();
        e.number(1.0).list(1).boolean(true).jump_if_false(inside);
        e.map(item, |e| {
            e.place(inside).get_local(item);
        });
    });
    expect(&malformed(b.finish()), Table::Derives, 0, "body", Some(4), Problem::JumpIntoRegion);
}

#[test]
fn a_map_region_with_its_item_local_loads() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let list = b.list(num);
    b.derive("doubled", list, |e| {
        let item = e.local();
        e.number(1.0).number(2.0).list(2);
        e.map(item, |e| {
            e.get_local(item).number(2.0).multiply();
        });
    });
    assert!(Plan::load(b.finish(), &Provides::nothing()).is_ok());
}

#[test]
fn a_row_pointing_past_its_table_is_refused() {
    let (b, ..) = small();
    let mut tables = b.finish();
    tables.writes[0].slot = SlotId(40);
    let m = malformed(tables);
    assert_eq!((m.table, m.field, m.problem), (Table::Writes, "slot", Problem::OutOfRange), "{m}");
}

/// Run `test` on a thread with a 2 MiB stack, as on a phone's secondary
/// thread: a recursion over a deep value would overflow it and abort.
fn on_small_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

/// `some` around `some` around ... `none`, `depth` levels.
fn deep_some(depth: usize) -> Value {
    let mut value = Value::None;
    for _ in 0..depth {
        value = Value::some(value);
    }
    value
}

#[test]
fn a_deeply_nested_constant_is_refused_without_overflowing_the_stack() {
    on_small_stack(|| {
        let (mut b, ..) = small();
        b.constant(deep_some(100_000));
        let m = malformed(b.finish());
        expect(&m, Table::Data, 0, "value", None, Problem::TooLarge);
    });
}

#[test]
fn a_field_must_belong_to_a_shape_that_lists_it() {
    // `small` has one field, the parameter of `set_a`; `x` is row 1, and the
    // field pushed here row 2.
    // A field whose shape is a number type.
    let (mut b, ..) = small();
    let num = b.number();
    let name = b.string("loose");
    b.shape(&[("x", num)]);
    let mut tables = b.finish();
    tables.fields.push(FieldRow { shape: num, name, ty: num, label: None });
    expect(&malformed(tables), Table::Fields, 2, "shape", None, Problem::WrongKind);

    // A field naming a shape whose range does not hold it.
    let (mut b, ..) = small();
    let num = b.number();
    let name = b.string("stray");
    let point = b.shape(&[("x", num)]);
    let mut tables = b.finish();
    tables.fields.push(FieldRow { shape: point, name, ty: num, label: None });
    expect(&malformed(tables), Table::Fields, 2, "shape", None, Problem::NotOwned);
}

#[test]
fn an_enum_value_must_belong_to_an_enum_that_lists_it() {
    let (mut b, ..) = small();
    let num = b.number();
    b.enumeration(&["calm"]);
    let mut tables = b.finish();
    let name = tables.enum_values[0].name;
    tables.enum_values.push(primer_plan::EnumValueRow { of: num, name });
    expect(&malformed(tables), Table::EnumValues, 1, "of", None, Problem::WrongKind);

    let (mut b, ..) = small();
    let mood = b.enumeration(&["calm"]);
    let mut tables = b.finish();
    let name = tables.enum_values[0].name;
    tables.enum_values.push(primer_plan::EnumValueRow { of: mood, name });
    expect(&malformed(tables), Table::EnumValues, 1, "of", None, Problem::NotOwned);
}

/// Oracle: the words the enum's rows list. A value of an enum is one of
/// them as text, whatever order the rows are in; any other text, and a
/// value of another kind, is not.
#[test]
fn an_enum_value_is_one_of_its_words() {
    let (mut b, ..) = small();
    let mood = b.enumeration(&["calm", "busy"]);
    let other = b.enumeration(&["busy", "calm"]);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let t = plan.tables();
    for ty in [mood, other] {
        assert!(t.fits(&Value::text("calm"), ty));
        assert!(t.fits(&Value::text("busy"), ty));
        assert!(!t.fits(&Value::text("sleep"), ty));
        assert!(!t.fits(&Value::text("Calm"), ty));
        assert!(!t.fits(&Value::text(""), ty));
        assert!(!t.fits(&Value::number(0.0).unwrap(), ty));
    }
    assert_eq!(t.enum_words(mood), Some(vec!["calm", "busy"]));
    assert_eq!(t.enum_words(other), Some(vec!["busy", "calm"]));
}

/// An enum's words are distinct, whatever rows of the string pool they
/// name: the loader refuses the later row of a word listed twice, so two
/// enums of as many rows, one holding the other's every word, hold the
/// same words. Two enums may share a word.
#[test]
fn an_enum_that_lists_a_word_twice_is_refused() {
    let (mut b, ..) = small();
    b.enumeration(&["calm", "busy"]);
    b.enumeration(&["busy", "calm", "sleep"]);
    assert!(Plan::load(b.finish(), &Provides::nothing()).is_ok());

    // The builder names one string for a word written twice: rows 2 and 4.
    let (mut b, ..) = small();
    b.enumeration(&["calm", "busy"]);
    b.enumeration(&["calm", "busy", "calm"]);
    expect(&malformed(b.finish()), Table::EnumValues, 4, "name", None, Problem::Duplicate);

    // A hand-built plan names two strings of the same text: still one word.
    let (mut b, ..) = small();
    let mood = b.enumeration(&["calm", "busy"]);
    let mut t = b.finish();
    t.strings.push("calm".to_owned());
    t.enum_values[1].name = StrId(t.strings.len() as u32 - 1);
    assert_eq!(t.types[mood.0 as usize], primer_plan::TypeKind::Enum { values: primer_plan::Rows::new(0, 2) });
    expect(&malformed(t), Table::EnumValues, 1, "name", None, Problem::Duplicate);
}

/// An enum of `count` words, `w0` upward in that order, put in `t` by hand
/// (the builder looks each new string up among those before it, which for
/// this many is a long wait of its own); and the type of a list of it.
fn many_words(t: &mut Tables, count: u32) -> (TypeId, TypeId) {
    let ty = TypeId(t.types.len() as u32);
    let start = t.enum_values.len() as u32;
    for n in 0..count {
        t.enum_values.push(primer_plan::EnumValueRow { of: ty, name: StrId(t.strings.len() as u32) });
        t.strings.push(format!("w{n}"));
    }
    t.types.push(primer_plan::TypeKind::Enum { values: primer_plan::Rows::new(start, count) });
    t.types.push(primer_plan::TypeKind::List(ty));
    (ty, TypeId(ty.0 + 1))
}

/// Oracle: the count of comparisons. Facts that start as long lists of an
/// enum's last words, in an enum of 100,000 words: finding each value by
/// reading the enum's words in turn is ten billion comparisons here, and a
/// binary search of the words in text order, sorted once as the plan
/// loads, is a few million. The plan loads in moments, and its words read
/// back in text order: `w1` before `w10`, before `w2`.
#[test]
fn many_values_of_an_enum_of_many_words_load_in_linear_time() {
    const WORDS: u32 = 100_000;
    const EACH: u32 = 9_000;
    let mut t = Builder::new("app", "words", 1).finish();
    let (words, list) = many_words(&mut t, WORDS);
    for fact in 0..12 {
        let items = (WORDS - EACH..WORDS).map(|n| Value::text(format!("w{n}"))).collect();
        let name = StrId(t.strings.len() as u32);
        t.strings.push(format!("f{fact}"));
        let start = primer_plan::DataId(t.data.len() as u32);
        t.data.push(Value::List(items));
        t.facts.push(primer_plan::FactRow { name, ty: list, start, holder: false, call: None });
    }
    let started = std::time::Instant::now();
    let plan = Plan::load(t, &Provides::nothing()).unwrap();
    assert!(started.elapsed().as_secs() < 5, "loading took {:?}", started.elapsed());
    let t = plan.tables();
    assert!(t.fits(&Value::text("w0"), words));
    assert!(t.fits(&Value::text("w99999"), words));
    assert!(!t.fits(&Value::text("w100000"), words));
    let keys = t.map_keys(words).unwrap();
    assert_eq!(keys.len(), WORDS as usize);
    assert_eq!(keys[..7], ["w0", "w1", "w10", "w100", "w1000", "w10000", "w10001"]);
    assert_eq!(keys.last(), Some(&"w99999"));
}

#[test]
fn a_write_must_lie_inside_its_actions_writes() {
    let (b, a, _) = small();
    let mut tables = b.finish();
    tables.writes.push(WriteRow { action: ActionId(0), slot: a });
    expect(&malformed(tables), Table::Writes, 1, "action", None, Problem::NotOwned);
}

#[test]
fn a_plan_past_its_admitted_size_is_refused_before_anything_else_is_read() {
    // Each string passes the size rule; together they pass the plan's.
    let (b, ..) = small();
    let mut tables = b.finish();
    let big = "x".repeat(65_535);
    let count = (MAX_PLAN_SIZE / 65_536) as usize + 1;
    tables.strings.extend(std::iter::repeat_n(big, count));
    // A malformed row elsewhere is not reached: the size comes first.
    tables.writes[0].slot = SlotId(40);
    let m = malformed(tables);
    assert_eq!((m.table, m.field, m.problem), (Table::Strings, "size", Problem::TooLarge), "{m}");
}

#[test]
fn an_unsupported_feature_with_a_huge_name_is_refused_for_its_size_first() {
    // The name is not copied into the refusal: the plan's size is checked
    // before what it needs.
    let (mut b, ..) = small();
    let feature = b.feature(&"f".repeat(1 << 20));
    let tables = b.finish();
    let name = tables.features[feature.0 as usize].name;
    let m = malformed(tables);
    expect(&m, Table::Strings, name.0, "text", None, Problem::TooLarge);
}

#[test]
fn a_body_shared_by_many_actions_is_checked_once() {
    // A long body shared by every action: checked once per row, this is
    // tens of billions of instruction checks.
    let mut b = Builder::new("app", "exp", 1);
    let shared = b.body(|e| {
        e.boolean(true);
        for _ in 0..1_000_000 {
            e.not();
        }
        e.ret();
    });
    let first = b.action("act", &[], &[], |_| {});
    let mut tables = b.finish();
    let mut row = tables.actions[first.0 as usize].clone();
    row.body = shared;
    tables.actions = vec![row; 65_536];
    let started = std::time::Instant::now();
    let plan = Plan::load(tables, &Provides::nothing()).unwrap();
    assert_eq!(plan.tables().actions.len(), 65_536);
    assert!(started.elapsed().as_secs() < 20, "loading took {:?}", started.elapsed());
}

#[test]
fn bodies_that_overlap_without_being_the_same_are_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    b.derive("d", num, |e| {
        e.number(1.0).number(2.0).add();
    });
    let mut tables = b.finish();
    let body = tables.derives[0].body;
    // A second derive starting one instruction into the first's body.
    let mut second = tables.derives[0].clone();
    second.body = Code { start: body.start + 1, len: body.len - 1, ..body };
    tables.derives.push(second);
    expect(&malformed(tables), Table::Derives, 1, "body", None, Problem::Overlaps);

    // The same body for both is fine.
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    b.derive("d", num, |e| {
        e.number(1.0);
    });
    let mut tables = b.finish();
    let again = tables.derives[0].clone();
    tables.derives.push(again);
    assert!(Plan::load(tables, &Provides::nothing()).is_ok());
}

#[test]
fn an_actions_writes_must_be_in_slot_order() {
    let (b, a, c) = small();
    let mut tables = b.finish();
    // `set_a` writes `a`; make it write `c` then `a`.
    tables.writes[0].slot = c;
    tables.writes.push(WriteRow { action: ActionId(0), slot: a });
    tables.actions[0].writes.len = 2;
    expect(&malformed(tables), Table::Actions, 0, "writes", None, Problem::OutOfOrder);
}

#[test]
fn a_text_past_the_size_rule_is_refused() {
    // 65,535 bytes is a value of size 65,536: the largest there is.
    let (mut b, ..) = small();
    b.string(&"x".repeat(65_535));
    assert!(Plan::load(b.finish(), &Provides::nothing()).is_ok());

    let (mut b, ..) = small();
    let id = b.string(&"x".repeat(65_536));
    let m = malformed(b.finish());
    expect(&m, Table::Strings, id.0, "text", None, Problem::TooLarge);
}

#[test]
fn a_feature_named_by_many_rows_is_looked_up_once() {
    // One long name, provided, repeated in a million rows: compared per row
    // it is tens of billions of byte comparisons.
    let name = "f".repeat(65_535);
    let (mut b, ..) = small();
    b.feature(&name);
    let mut tables = b.finish();
    let row = tables.features[0].clone();
    tables.features = vec![row; 1_000_000];
    let started = std::time::Instant::now();
    assert!(Plan::load(tables, &Provides::new([name.clone(), "video".into()])).is_ok());
    assert!(started.elapsed().as_secs() < 20, "loading took {:?}", started.elapsed());
}

#[test]
fn an_honest_plan_near_the_size_limit_loads_within_its_work_budget() {
    // Code and rows together close to the limit: a three-million-instruction
    // body shared by over a million actions. Checking and naming it is real
    // work at every unit, and it must fit the loader's budget.
    let mut b = Builder::new("app", "exp", 1);
    let shared = b.body(|e| {
        e.boolean(true);
        for _ in 0..2_999_998 {
            e.not();
        }
        e.ret();
    });
    let first = b.action("act", &[], &[], |_| {});
    let mut tables = b.finish();
    let mut row = tables.actions[first.0 as usize].clone();
    row.body = shared;
    let used = 1 + tables.types.len() + tables.fields.len() + tables.code.len()
        + tables.strings.iter().map(|s| s.len() + 1).sum::<usize>();
    let actions = MAX_PLAN_SIZE as usize - used - 16;
    tables.actions = vec![row; actions];
    let plan = Plan::load(tables, &Provides::nothing()).unwrap();
    assert_eq!(plan.tables().actions.len(), actions);
}

/// A plan with one boolean slot `flag`, the actions `ping` (taking
/// nothing, storing `flag`) and `take` (taking a number), and the tasks made
/// by `tasks` from them.
fn with_flag(
    tasks: impl FnOnce(&mut Builder, SlotId, ActionId, ActionId),
) -> Tables {
    let mut b = Builder::new("app", "tasks", 1);
    let boolean = b.boolean();
    let num = b.number();
    let flag = b.slot("flag", boolean, |e| {
        e.boolean(false);
    });
    let ping = b.action("ping", &[], &[flag], |e| {
        e.boolean(true).store(flag);
    });
    let take = b.action("take", &[("x", num)], &[], |_| {});
    tasks(&mut b, flag, ping, take);
    b.finish()
}

/// The problem is in a body: at an instruction of it.
fn expect_in_body(m: &Malformed, table: Table, row: u32, field: &str, problem: Problem) {
    assert_eq!((m.table, m.row, m.field, m.problem), (table, row, field, problem), "{m}");
    assert!(m.at.is_some(), "{m}");
}

/// `with_flag`'s plan with a task `t`: armed while `flag` holds,
/// on `schedule`, running `action`.
fn with_task(schedule: TaskSchedule<'_>, action: impl FnOnce(ActionId, ActionId) -> ActionId) -> Tables {
    with_flag(|b, flag, ping, take| {
        b.task("t", |e| {
            e.slot(flag);
        }, schedule, action(ping, take));
    })
}

#[test]
fn a_task_of_each_schedule_loads() {
    let moment = |e: &mut Emitter| {
        e.moment(5).some();
    };
    for schedule in [TaskSchedule::After(1), TaskSchedule::AfterMoment(&moment), TaskSchedule::Every(1), TaskSchedule::Change] {
        let tables = with_task(schedule, |ping, _| ping);
        assert!(Plan::load(tables, &Provides::nothing()).is_ok());
    }
    let mut keyed = with_flag(|b, flag, ping, _| {
        let task = b.task("t", |e| {
            e.slot(flag);
        }, TaskSchedule::Change, ping);
        b.task_key(task, |e| {
            e.text("k");
        });
    });
    assert!(Plan::load(keyed.clone(), &Provides::nothing()).is_ok());
    // The key is a body like any condition: one that stores is refused.
    keyed.tasks[0].key = Some(keyed.actions[0].body);
    expect_in_body(&malformed(keyed), Table::Tasks, 0, "key", Problem::StoreNotAllowed);
}

#[test]
fn a_task_whose_length_is_not_above_zero_is_refused() {
    for ms in [0, -1] {
        let after = with_task(TaskSchedule::After(ms), |ping, _| ping);
        expect(&malformed(after), Table::Tasks, 0, "schedule", None, Problem::OutOfRange);
        let every = with_task(TaskSchedule::Every(ms), |ping, _| ping);
        expect(&malformed(every), Table::Tasks, 0, "schedule", None, Problem::OutOfRange);
    }
}

#[test]
fn a_task_whose_action_takes_values_or_does_not_exist_is_refused() {
    let taking = with_task(TaskSchedule::Change, |_, take| take);
    expect(&malformed(taking), Table::Tasks, 0, "action", None, Problem::WrongCount);
    let missing = with_task(TaskSchedule::Change, |_, _| ActionId(99));
    expect(&malformed(missing), Table::Tasks, 0, "action", None, Problem::OutOfRange);
}

#[test]
fn a_task_whose_name_is_not_a_string_is_refused() {
    let mut tables = with_task(TaskSchedule::Change, |ping, _| ping);
    tables.tasks[0].name = StrId(9_999);
    expect(&malformed(tables), Table::Tasks, 0, "name", None, Problem::OutOfRange);
}

#[test]
fn a_plan_past_the_task_limit_is_refused() {
    let at_limit = |count: u32| {
        with_flag(|b, flag, ping, _| {
            for i in 0..count {
                b.task(&format!("t{i}"), |e| {
                    e.slot(flag);
                }, TaskSchedule::After(10), ping);
            }
        })
    };
    assert!(Plan::load(at_limit(MAX_TASKS), &Provides::nothing()).is_ok());
    expect(&malformed(at_limit(MAX_TASKS + 1)), Table::Tasks, MAX_TASKS, "size", None, Problem::TooLarge);
}

#[test]
fn a_task_body_that_stores_or_requests_is_refused() {
    let mut stores = with_task(TaskSchedule::Change, |ping, _| ping);
    stores.tasks[0].when = stores.actions[0].body;
    expect_in_body(&malformed(stores), Table::Tasks, 0, "when", Problem::StoreNotAllowed);
    let requests = with_flag(|b, flag, ping, _| {
        let moment = |e: &mut Emitter| {
            e.exit().moment(5).some();
        };
        b.task("t", |e| {
            e.slot(flag);
        }, TaskSchedule::AfterMoment(&moment), ping);
    });
    expect_in_body(&malformed(requests), Table::Tasks, 0, "schedule", Problem::RequestNotAllowed);
}

/// A task marked her phone's loads with its mark, on any schedule and
/// whatever it reads: the mark is what the machine reads on the server.
#[test]
fn a_task_marked_her_phones_loads_with_its_mark() {
    let tables = with_flag(|b, flag, ping, _| {
        let task = b.task("t", |e| {
            e.slot(flag);
        }, TaskSchedule::After(10), ping);
        b.task_phone(task);
        b.task("u", |e| {
            e.slot(flag);
        }, TaskSchedule::Change, ping);
    });
    let plan = Plan::load(tables, &Provides::nothing()).unwrap();
    let marks: Vec<bool> = plan.tables().tasks.iter().map(|task| task.phone).collect();
    assert_eq!(marks, [true, false]);
}

/// `with_flag`'s plan with a task `t` armed while `here` and `flag` hold,
/// whose waiting condition is `waits`, given a boolean resource `owns`, a
/// `option<moment>` resource `seen`, a number fact `visits`, a derive `back` over
/// `since(seen)` and a derive `inside` over `here`.
fn with_waits(waits: impl FnOnce(&mut Emitter, [primer_plan::DeriveId; 2], primer_plan::ResourceId, primer_plan::ResourceId, primer_plan::FactId, SlotId)) -> Tables {
    with_flag(|b, flag, ping, _| {
        let boolean = b.boolean();
        let moment = b.moment();
        let optional = b.optional(moment);
        let duration = b.duration();
        let maybe = b.optional(duration);
        let num = b.number();
        let owns = b.resource("owns", boolean, Place::Server, false);
        let seen = b.resource("seen", optional, Place::Server, false);
        let visits = b.fact("visits", num, Value::number(0.0).unwrap());
        let back = b.derive("back", maybe, |e| {
            e.resource(seen).unwrap().since().some();
        });
        let inside = b.derive("inside", boolean, |e| {
            e.here_fact();
        });
        let task = b.task("t", |e| {
            e.and(|e| {
                e.here_fact();
            }, |e| {
                e.slot(flag);
            });
        }, TaskSchedule::Change, ping);
        b.task_waits(task, |e| waits(e, [back, inside], owns, seen, visits, flag));
    })
}

/// The loader checks a waiting condition as it checks a `when`, and no
/// more: that it reads no fact outside `since` is the compiler's rule, so
/// one that reads `here`, `clear`, a boolean or a moment resource as it
/// is, a number fact, a resource's status or a derive over `here` loads.
/// What a `when` may read beside state, `since` of `here`, of a moment a
/// resource holds and a derive that takes one, loads too.
#[test]
fn a_waiting_condition_loads_as_a_when_would() {
    let loads = [
        with_waits(|e, _, _, _, _, flag| {
            e.slot(flag);
        }),
        with_waits(|e, _, _, _, _, flag| {
            e.and(|e| {
                e.slot(flag);
            }, |e| {
                e.here_fact();
            });
        }),
        with_waits(|e, _, _, _, _, _| {
            e.clear_fact();
        }),
        with_waits(|e, _, owns, _, _, _| {
            e.resource(owns).unwrap();
        }),
        with_waits(|e, _, _, seen, _, _| {
            e.resource(seen).unwrap().none().not_equal();
        }),
        with_waits(|e, _, _, _, visits, _| {
            e.fact(visits).number(1.0).greater();
        }),
        with_waits(|e, [_, inside], _, _, _, _| {
            e.derive(inside);
        }),
        with_waits(|e, _, _, _, _, _| {
            e.since_fact(FactRef::AppOpen).unwrap().duration(300_000).less();
        }),
        with_waits(|e, _, _, seen, _, _| {
            e.resource(seen).unwrap().since().duration(7_200_000).less();
        }),
        with_waits(|e, [back, _], _, _, _, flag| {
            e.and(|e| {
                e.slot(flag);
            }, |e| {
                e.derive(back).unwrap().duration(259_200_000).greater_or_equal();
            });
        }),
    ];
    // A resource's state, read as it is.
    let state = with_flag(|b, _, ping, _| {
        let text = b.text();
        let three = b.enumeration(&["loading", "ready", "failed"]);
        let seen = b.resource("seen", text, Place::Server, false);
        let task = b.task("t", |e| {
            e.here_fact();
        }, TaskSchedule::Change, ping);
        b.task_waits(task, |e| {
            e.resource_state(seen, three).text("ready").equal();
        });
    });
    for tables in loads.into_iter().chain([state]) {
        let plan = Plan::load(tables, &Provides::nothing()).unwrap_or_else(|error| panic!("{error}"));
        assert!(plan.tables().tasks[0].waits.is_some());
    }
}

/// What a `when` may not hold, a waiting condition may not either: a store,
/// at the store, and a read of a parameter, which a condition has none of.
#[test]
fn a_waiting_condition_that_is_no_when_is_refused() {
    let mut stores = with_waits(|e, _, _, _, _, flag| {
        e.slot(flag);
    });
    stores.tasks[0].waits = Some(stores.actions[0].body);
    expect_in_body(&malformed(stores), Table::Tasks, 0, "waits", Problem::StoreNotAllowed);
    let param = with_waits(|e, _, _, _, _, _| {
        e.param(0);
    });
    expect_in_body(&malformed(param), Table::Tasks, 0, "waits", Problem::ReadNotAllowed);
}

/// The server reads the `if` of an entry it starts, and is never told what
/// a `client` resource holds: an `if` there that reads one is refused, at
/// the read. The same `if` on an entry a client starts, and a `server`
/// resource in the server's, load.
#[test]
fn the_if_of_an_entry_the_server_starts_reads_no_client_resource() {
    let plan = |starts: Place, from: Place| {
        let mut b = Builder::new("app", "entries", 1);
        let boolean = b.boolean();
        let owns = b.resource("owns", boolean, from, false);
        let ping = b.action("ping", &[], &[], |_| {});
        let entry = b.entry(ping, &[]);
        b.entry_on(entry, starts, primer_plan::On::Api).entry_if(entry, |e| {
            e.resource(owns).none().equal();
        });
        b.finish()
    };
    let refused = malformed(plan(Place::Server, Place::Client));
    expect_in_body(&refused, Table::Entries, 0, "if", Problem::ServerReadsClient);
    assert_eq!(refused.at, Some(0), "{refused}");
    for (starts, from) in [(Place::Client, Place::Client), (Place::Server, Place::Server)] {
        assert!(Plan::load(plan(starts, from), &Provides::nothing()).is_ok());
    }
}

#[test]
fn a_fact_start_that_does_not_fit_is_refused() {
    let mut b = Builder::new("app", "facts", 1);
    let boolean = b.boolean();
    b.fact("vip", boolean, Value::number(1.0).unwrap());
    expect(&malformed(b.finish()), Table::Facts, 0, "start", None, Problem::WrongKind);
}

#[test]
fn a_derive_marked_as_a_fact_must_be_a_boolean() {
    let (b, ..) = small();
    let mut tables = b.finish();
    tables.derives[0].fact = true;
    expect(&malformed(tables), Table::Derives, 0, "fact", None, Problem::WrongKind);
}

#[test]
fn a_starting_value_that_reads_the_clock_or_what_is_known_is_refused() {
    let mut b = Builder::new("app", "start", 1);
    let moment = b.moment();
    b.slot("when", moment, |e| {
        e.now();
    });
    expect_in_body(&malformed(b.finish()), Table::Slots, 0, "start", Problem::ReadNotAllowed);
    let mut b = Builder::new("app", "start", 1);
    let boolean = b.boolean();
    let vip = b.fact("vip", boolean, Value::Bool(false));
    b.slot("copy", boolean, |e| {
        e.fact(vip);
    });
    expect_in_body(&malformed(b.finish()), Table::Slots, 0, "start", Problem::ReadNotAllowed);
}

#[test]
fn a_resource_state_must_be_read_as_a_three_valued_enum() {
    let mut b = Builder::new("app", "state", 1);
    let text = b.text();
    let two = b.enumeration(&["loading", "ready"]);
    let seen = b.resource("seen", text, Place::Client, true);
    b.derive("state", two, |e| {
        e.resource_state(seen, two);
    });
    expect_in_body(&malformed(b.finish()), Table::Derives, 0, "body", Problem::WrongKind);
    let mut b = Builder::new("app", "state", 1);
    let text = b.text();
    let three = b.enumeration(&["loading", "ready", "failed"]);
    let seen = b.resource("seen", text, Place::Client, true);
    b.derive("state", three, |e| {
        e.resource_state(seen, three);
    });
    assert!(Plan::load(b.finish(), &Provides::nothing()).is_ok());
}

#[test]
fn since_of_a_derive_not_marked_as_a_fact_is_refused() {
    let mut b = Builder::new("app", "since", 1);
    let boolean = b.boolean();
    let duration = b.duration();
    let maybe = b.optional(duration);
    let plain = b.derive("plain", boolean, |e| {
        e.boolean(true);
    });
    b.derive("since", maybe, |e| {
        e.since_fact(FactRef::Derive(plain));
    });
    expect_in_body(&malformed(b.finish()), Table::Derives, 1, "body", Problem::WrongKind);
}

#[test]
fn a_plan_of_only_resources_past_the_known_size_is_refused() {
    // The total a new record knows is held to its limit with no facts too:
    // `here`, `clear`, and one for each resource.
    let tables = |count: usize| {
        let mut b = Builder::new("app", "resources", 1);
        let text = b.text();
        b.resource("r", text, Place::Client, true);
        let mut tables = b.finish();
        let row = tables.resources[0].clone();
        tables.resources.resize(count, row);
        tables
    };
    let limit = MAX_KNOWN_SIZE as usize - 2;
    assert!(Plan::load(tables(limit), &Provides::nothing()).is_ok());
    expect(&malformed(tables(limit + 1)), Table::Resources, limit as u32, "size", None, Problem::TooLarge);
}

/// Where a test body goes: a derive, an exit condition, a task's `when`,
/// a read's `when`, the one value a read asks its source with, or an
/// action. A read's two bodies are read again as time passes, as a derive
/// and a condition are, so the same rule holds in them.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place2 {
    Derive,
    Exit,
    Task,
    When,
    Arguments,
    Action,
}

const PLACES: [Place2; 6] = [Place2::Derive, Place2::Exit, Place2::Task, Place2::When, Place2::Arguments, Place2::Action];

/// A plan with `write`, which gives a boolean, as the body at `place`,
/// after a derive (row 0) that gives `now`.
fn timed(place: Place2, write: &dyn Fn(&mut Emitter, u16)) -> Tables {
    let mut b = Builder::new("app", "time", 1);
    let boolean = b.boolean();
    let moment = b.moment();
    b.derive("then", moment, |e| {
        e.now();
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let body = |e: &mut Emitter| {
        let local = e.local();
        write(e, local);
    };
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    match place {
        Place2::Derive => {
            b.derive("under_test", boolean, body);
        }
        Place2::Exit => {
            b.entry(open, &[&body]);
            return b.finish();
        }
        Place2::Task => {
            b.task("t", body, TaskSchedule::Change, open);
        }
        Place2::When => {
            let shape = answer(&mut b);
            let check = b.declare_source("check", &[("ok", boolean)], Place::Server, shape);
            let read = b.read("asked", check, 1, |e| {
                e.boolean(true);
            });
            b.read_when(read, body);
        }
        Place2::Arguments => {
            let shape = answer(&mut b);
            let check = b.declare_source("check", &[("ok", boolean)], Place::Server, shape);
            b.read("asked", check, 1, body);
        }
        Place2::Action => {
            b.action("under_test", &[], &[], |e| {
                body(e);
                // Take the boolean.
                let next = e.label();
                e.jump_if_false(next).place(next);
            });
        }
    }
    b.entry(open, &[]);
    b.finish()
}

/// The shape a source in these plans answers.
fn answer(b: &mut Builder) -> TypeId {
    let boolean = b.boolean();
    b.shape(&[("ok", boolean)])
}

fn time_problem(tables: Tables) -> Option<Problem> {
    match Plan::load(tables, &Provides::nothing().performing([("check", Place::Server)])) {
        Ok(_) => None,
        Err(LoadError::Malformed(m)) => {
            assert!(m.at.is_some(), "{m}");
            Some(m.problem)
        }
        Err(other) => panic!("{other:?}"),
    }
}

#[test]
fn time_the_machine_trips_on_is_refused_everywhere() {
    let cases: Vec<(&str, Box<dyn Fn(&mut Emitter, u16)>)> = vec![
        ("now compared with now", Box::new(|e, _| {
            e.now().now().less();
        })),
        ("now added to now", Box::new(|e, _| {
            e.now().now().add().moment(0).less();
        })),
        ("now taken from a fixed moment", Box::new(|e, _| {
            e.moment(5).now().subtract().duration(0).less();
        })),
        ("a duration from now multiplied", Box::new(|e, _| {
            e.moment(0).since().number(2.0).multiply().duration(0).less();
        })),
        ("a duration from now divided", Box::new(|e, _| {
            e.moment(0).since().number(2.0).divide().duration(0).less();
        })),
        ("a duration from now negated", Box::new(|e, _| {
            e.moment(0).since().negate().duration(0).less();
        })),
        ("since of now", Box::new(|e, _| {
            e.now().since().duration(0).less();
        })),
        ("a derive of now compared with now", Box::new(|e, _| {
            e.derive(primer_plan::DeriveId(0)).now().equal();
        })),
    ];
    for (name, write) in &cases {
        for place in PLACES {
            assert_eq!(time_problem(timed(place, &**write)), Some(Problem::TimeMisused), "{name} in {place:?}");
        }
    }
}

#[test]
fn time_put_where_its_change_is_lost_is_refused_where_a_horizon_is_needed() {
    let cases: Vec<(&str, Box<dyn Fn(&mut Emitter, u16)>)> = vec![
        ("now in a record, then its field", Box::new(|e, _| {
            e.now().record(1).field(0).moment(1_000).less();
        })),
        ("now in a list, then its item", Box::new(|e, _| {
            e.now().list(1).number(0.0).item().unwrap().moment(1_000).less();
        })),
        ("a region that gives now", Box::new(|e, local| {
            e.number(1.0).list(1).map(local, |e| {
                e.now();
            });
            e.number(0.0).item().unwrap().moment(1_000).less();
        })),
        ("now kept in a local, then in a record", Box::new(|e, local| {
            e.now().set_local(local).get_local(local).record(1).field(0).moment(1_000).less();
        })),
        ("a derive of now in a record", Box::new(|e, _| {
            e.derive(primer_plan::DeriveId(0)).record(1).field(0).moment(1_000).less();
        })),
        ("one path of two marked, then in a record", Box::new(|e, _| {
            e.if_else(
                |e| {
                    e.boolean(true);
                },
                |e| {
                    e.now();
                },
                |e| {
                    e.moment(5);
                },
            );
            e.record(1).field(0).moment(1_000).less();
        })),
    ];
    for (name, write) in &cases {
        for place in PLACES {
            let expected = (place != Place2::Action).then_some(Problem::TimeDropped);
            assert_eq!(time_problem(timed(place, &**write)), expected, "{name} in {place:?}");
        }
    }
}

/// A read hands its source the values it asks with as they are when it
/// asks, and is asked again as time passes: a reading of the clock handed
/// on as it is would keep the moment of one ask, so it is refused at the
/// read's arguments, as it is in a derive's record. Compared with a fixed
/// moment first, it loads: the machine wakes when the comparison turns.
#[test]
fn a_read_hands_its_source_no_reading_of_the_clock() {
    // A read asking `check` with one value of type `ty`, the value `handed`.
    let asking = |moment: bool, handed: &dyn Fn(&mut Emitter)| {
        let mut b = Builder::new("app", "time", 1);
        let ty = if moment { b.moment() } else { b.boolean() };
        let shape = answer(&mut b);
        let check = b.declare_source("check", &[("value", ty)], Place::Server, shape);
        b.read("asked", check, 1, handed);
        let main = b.component("Main");
        let route = b.route("main", main, Presentation::Push);
        let open = b.action("open", &[], &[], |e| {
            e.go(route, false);
        });
        b.entry(open, &[]);
        b.finish()
    };
    let Err(LoadError::Malformed(m)) = Plan::load(
        asking(true, &|e| {
            e.now();
        }),
        &Provides::nothing().performing([("check", Place::Server)]),
    ) else {
        panic!("a read handing `now` to its source loaded");
    };
    assert_eq!((m.table, m.row, m.field, m.problem), (Table::Reads, 0, "arguments", Problem::TimeDropped), "{m}");
    assert_eq!(time_problem(asking(false, &|e| {
        e.now().moment(1_000).greater_or_equal();
    })), None);
}

#[test]
fn time_in_the_shapes_the_machine_follows_loads() {
    let cases: Vec<(&str, Box<dyn Fn(&mut Emitter, u16)>)> = vec![
        ("now compared", Box::new(|e, _| {
            e.now().moment(1_000).less();
        })),
        ("a fixed duration added and taken", Box::new(|e, _| {
            e.duration(5).now().add().duration(3).subtract().moment(1_000).greater_or_equal();
        })),
        ("since of a fixed moment", Box::new(|e, _| {
            e.moment(0).since().duration(3).less_or_equal();
        })),
        ("now less a fixed moment", Box::new(|e, _| {
            e.now().moment(5).subtract().duration(3).not_equal();
        })),
        ("in and out of an optional", Box::new(|e, _| {
            e.now().some().unwrap().some().moment(1_000).some().equal();
        })),
        ("through a local", Box::new(|e, local| {
            e.now().set_local(local).get_local(local).moment(1_000).greater();
        })),
        ("through a derive", Box::new(|e, _| {
            e.derive(primer_plan::DeriveId(0)).moment(1_000).greater();
        })),
        ("or else", Box::new(|e, _| {
            e.or_else(
                |e| {
                    e.now().some();
                },
                |e| {
                    e.moment(0);
                },
            );
            e.moment(1_000).less();
        })),
    ];
    for (name, write) in &cases {
        for place in PLACES {
            assert_eq!(time_problem(timed(place, &**write)), None, "{name} in {place:?}");
        }
    }
    // An action may keep the moment as it is: in a record it sends.
    let mut b = Builder::new("app", "time", 1);
    let moment = b.moment();
    let note = b.declare_told("note", &[("at", moment)], Place::Server);
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
        e.now().send(note, 1);
    });
    b.entry(open, &[]);
    assert!(Plan::load(b.finish(), &Provides::nothing()).is_ok());
}

/// A route, a told declaration whose place is the client, and three
/// actions: one that presents, one that sends it and one that does neither,
/// each with the home `marks` gives it.
fn homed(marks: impl FnOnce(&mut Builder, [ActionId; 3])) -> Tables {
    let mut b = Builder::new("app", "homes", 1);
    let text = b.text();
    let haptic = b.declare_told("haptic", &[("style", text)], Place::Client);
    let component = b.component("Main");
    let route = b.route("main", component, Presentation::Push);
    let presents = b.action("presents", &[], &[], |e| {
        e.go(route, false);
    });
    let calls = b.action("calls", &[], &[], |e| {
        e.text("light").send(haptic, 1);
    });
    let neither = b.action("neither", &[], &[], |_| {});
    marks(&mut b, [presents, calls, neither]);
    b.finish()
}

fn performing_haptic() -> Provides {
    Provides::nothing().performing([("haptic", Place::Client)])
}

#[test]
fn an_action_that_presents_or_sends_to_a_client_declaration_must_have_the_client_home() {
    let [presents, calls, neither] = [0, 1, 2].map(ActionId);
    // As the compiler marks them, and `client` on one that needs neither.
    let marked = homed(|b, _| {
        b.home(neither, Home::Client);
    });
    let plan = Plan::load(marked, &performing_haptic()).unwrap();
    assert!(plan.tables().actions.iter().all(|row| row.home == Home::Client));
    for (action, home) in [(presents, Home::Either), (presents, Home::Server), (calls, Home::Either), (calls, Home::Server)] {
        let tables = homed(|b, _| {
            b.home(action, home);
        });
        match Plan::load(tables, &performing_haptic()) {
            Err(LoadError::Malformed(m)) => {
                expect_in_body(&m, Table::Actions, action.0, "body", Problem::HomeNeedsClient);
            }
            other => panic!("expected a malformed plan, got {other:?}"),
        }
    }
    // Any home loads for an action that needs no client.
    for home in [Home::Either, Home::Server] {
        let tables = homed(|b, _| {
            b.home(neither, home);
        });
        assert!(Plan::load(tables, &performing_haptic()).is_ok());
    }
}

/// `ask` sends `lookup`, a `server` declaration, into the mutation `found`,
/// whose `then` is `show`, which presents; `later` needs nothing.
fn asking(marks: impl FnOnce(&mut Builder, ActionId)) -> Tables {
    let mut b = Builder::new("app", "asking", 1);
    let text = b.text();
    let answer = b.shape(&[("key", text)]);
    let lookup = b.declare_answered("lookup", &[("key", text)], Place::Server, answer);
    let component = b.component("Result");
    let route = b.route("result", component, Presentation::Sheet);
    let show = b.action("show", &[], &[], |e| {
        e.go(route, false);
    });
    b.action("later", &[], &[], |_| {});
    let found = b.mutation("found", answer, Mode::Newest, Some(show));
    let ask = b.action("ask", &[], &[], |e| {
        e.text("k").send_into(lookup, found, 1);
    });
    marks(&mut b, ask);
    b.finish()
}

#[test]
fn a_send_that_can_be_made_away_from_a_client_may_not_have_a_then_that_needs_one() {
    let looking_up = || Provides::nothing().performing([("lookup", Place::Server)]);
    let ask = ActionId(2);
    // As the compiler marks it: a send whose answer's `then` presents is
    // made on the client.
    let plan = Plan::load(asking(|_, _| {}), &looking_up()).unwrap();
    assert_eq!(plan.tables().actions[2].home, Home::Client);
    for home in [Home::Either, Home::Server] {
        match Plan::load(asking(|b, ask| { b.home(ask, home); }), &looking_up()) {
            Err(LoadError::Malformed(m)) => {
                expect_in_body(&m, Table::Actions, ask.0, "body", Problem::AnswerNeedsClient);
            }
            other => panic!("expected a malformed plan, got {other:?}"),
        }
    }
}

#[test]
fn whether_an_action_presents_is_worked_out_at_load() {
    let plan = Plan::load(asking(|_, _| {}), &Provides::nothing().performing([("lookup", Place::Server)])).unwrap();
    // `show` presents; `later` does nothing; `ask` needs a client but does
    // not present.
    assert_eq!([0, 1, 2].map(|n| plan.presents(ActionId(n))), [true, false, false]);
    assert!(!plan.presents(ActionId(40)));
    let plan = Plan::load(homed(|_, _| {}), &performing_haptic()).unwrap();
    assert_eq!([0, 1, 2].map(|n| plan.presents(ActionId(n))), [true, false, false]);
}

#[test]
fn within_and_else_columns_are_checked() {
    let negative_entry = with_flag(|b, _, ping, _| {
        let entry = b.entry(ping, &[]);
        b.entry_within(entry, -5);
    });
    expect(&malformed(negative_entry), Table::Entries, 0, "within", None, Problem::OutOfRange);
    let missing_else = with_flag(|b, _, ping, _| {
        let entry = b.entry(ping, &[]);
        b.entry_else(entry, ActionId(40));
    });
    expect(&malformed(missing_else), Table::Entries, 0, "else", None, Problem::OutOfRange);
    let else_taking = with_flag(|b, _, ping, take| {
        let entry = b.entry(ping, &[]);
        b.entry_else(entry, take);
    });
    expect(&malformed(else_taking), Table::Entries, 0, "else", None, Problem::WrongCount);
    let fine_entry = with_flag(|b, _, ping, _| {
        let entry = b.entry(ping, &[]);
        b.entry_within(entry, 1_000).entry_else(entry, ping);
    });
    let plan = Plan::load(fine_entry, &Provides::nothing()).unwrap();
    assert_eq!((plan.tables().entries[0].within, plan.tables().entries[0].else_), (Some(1_000), Some(ActionId(0))));
}

#[test]
fn the_header_says_whether_the_program_needs_the_server() {
    for needs in [false, true] {
        let (mut b, ..) = small();
        b.needs_server(needs);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        assert_eq!(plan.tables().header.needs_server, needs);
    }
}

/// Four reads: two of a `server` source with no `when`, one of it with a
/// `when`, and one of a `client` source; `prepare` lists some of them.
fn preparing(prepare: impl FnOnce(&mut Builder, [ReadId; 4])) -> Tables {
    let mut b = Builder::new("app", "preparing", 1);
    let text = b.text();
    let boolean = b.boolean();
    let answer = b.shape(&[("ok", boolean)]);
    let check = b.declare_source("check", &[("code", text)], Place::Server, answer);
    let nearby = b.declare_source("nearby", &[("code", text)], Place::Client, answer);
    let first = b.read("first", check, 1, |e| {
        e.text("a");
    });
    let second = b.read("second", check, 1, |e| {
        e.text("b");
    });
    let waits = b.read("waits", check, 1, |e| {
        e.text("c");
    });
    b.read_when(waits, |e| {
        e.boolean(true);
    });
    let near = b.read("near", nearby, 1, |e| {
        e.text("d");
    });
    prepare(&mut b, [first, second, waits, near]);
    b.finish()
}

fn preparing_host() -> Provides {
    Provides::nothing().performing([("check", Place::Server), ("nearby", Place::Client)])
}

fn refused_preparing(tables: Tables) -> Malformed {
    match Plan::load(tables, &preparing_host()) {
        Err(LoadError::Malformed(m)) => m,
        other => panic!("expected a malformed plan, got {other:?}"),
    }
}

#[test]
fn a_read_with_no_when_of_a_server_source_may_be_prepared() {
    let tables = preparing(|b, [first, second, waits, near]| {
        b.prepare(first);
        b.prepare(second);
        // Any read may be transient.
        b.read_transient(waits).read_transient(near);
    });
    assert_eq!(tables.prepared, [PreparedRow { read: ReadId(0) }, PreparedRow { read: ReadId(1) }]);
    assert_eq!(tables.reads.iter().map(|read| read.transient).collect::<Vec<_>>(), [false, false, true, true]);
    assert!(Plan::load(tables, &preparing_host()).is_ok());
}

#[test]
fn a_prepared_row_names_a_read_that_can_be_made_ahead_of_time() {
    // A read past the table.
    let mut tables = preparing(|_, _| {});
    tables.prepared.push(PreparedRow { read: ReadId(4) });
    expect(&refused_preparing(tables), Table::Prepared, 0, "read", None, Problem::OutOfRange);
    // A read that asks only while its `when` holds.
    let tables = preparing(|b, [_, _, waits, _]| {
        b.prepare(waits);
    });
    expect(&refused_preparing(tables), Table::Prepared, 0, "read", None, Problem::WrongKind);
    // A read of a `client` source.
    let tables = preparing(|b, [_, _, _, near]| {
        b.prepare(near);
    });
    expect(&refused_preparing(tables), Table::Prepared, 0, "read", None, Problem::WrongKind);
}

#[test]
fn prepared_rows_are_strictly_ascending_by_read() {
    let tables = preparing(|b, [first, second, ..]| {
        b.prepare(second);
        b.prepare(first);
    });
    expect(&refused_preparing(tables), Table::Prepared, 1, "read", None, Problem::OutOfOrder);
    let tables = preparing(|b, [first, ..]| {
        b.prepare(first);
        b.prepare(first);
    });
    expect(&refused_preparing(tables), Table::Prepared, 1, "read", None, Problem::OutOfOrder);
}

#[test]
fn a_plan_prepares_at_most_max_reads_rows() {
    let mut tables = preparing(|_, _| {});
    let rows = usize::try_from(MAX_READS).unwrap() + 1;
    tables.prepared = vec![PreparedRow { read: ReadId(0) }; rows];
    expect(&refused_preparing(tables), Table::Prepared, MAX_READS, "size", None, Problem::TooLarge);
}

/// A slot saved as the person goes loads as itself, and the plan lists it
/// among its saved slots; a plan with none lists none.
#[test]
fn a_saved_slot_loads_and_is_listed() {
    let (b, ..) = small();
    let plain = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    assert!(plain.saved_slots().is_empty());
    let (mut b, a, c) = small();
    b.slot_saved(c);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    assert!(!plan.tables().slots[a.0 as usize].saved);
    assert!(plan.tables().slots[c.0 as usize].saved);
    assert_eq!(plan.saved_slots(), [c]);
}

/// What is saved as the person goes is a part of the record: a saved slot
/// that is not is refused at its row.
#[test]
fn a_saved_slot_outside_the_record_is_refused() {
    let (mut b, _, c) = small();
    b.slot_saved(c);
    let mut tables = b.finish();
    tables.slots[1].in_record = false;
    expect(&malformed(tables), Table::Slots, 1, "saved", None, Problem::SavedOutsideRecord);
}

/// What the author marked `persist` is saved as the person goes: a slot
/// marked so that is not saved is refused at its row, and one that is
/// loads, listed among the saved slots and the author's. Oracle: the
/// slots row in the plan format, `persist` implies `saved`.
#[test]
fn a_persist_slot_is_saved_and_one_that_is_not_is_refused() {
    let (mut b, a, c) = small();
    b.slot_persist(c);
    expect(&malformed(b.finish()), Table::Slots, 1, "persist", None, Problem::PersistNotSaved);
    let (mut b, a2, c2) = small();
    b.slot_saved(a2).slot_saved(c2).slot_persist(c2);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    assert!(!plan.tables().slots[a.0 as usize].persist);
    assert!(plan.tables().slots[c.0 as usize].persist);
    assert_eq!(plan.saved_slots(), [a2, c2]);
    assert_eq!(plan.persist_slots(), [c2]);
}

/// Only a client saves a slot as the person goes, so a server program
/// holds none.
#[test]
fn a_saved_slot_in_a_server_program_is_refused() {
    let program = |saved: bool| {
        let mut b = Builder::new("app", "exp", 1);
        b.server_program();
        let text = b.text();
        let email = b.slot("email", text, |e| {
            e.text("");
        });
        if saved {
            b.slot_saved(email);
        }
        let start = b.action("start", &[("email", text)], &[email], |e| {
            e.param(0).store(email);
        });
        b.answering("book_call", None, start);
        b.finish()
    };
    let server = Provides::nothing().on_server();
    assert!(Plan::load(program(false), &server).is_ok());
    match Plan::load(program(true), &server) {
        Err(LoadError::Malformed(m)) => expect(&m, Table::Slots, 0, "saved", None, Problem::NotOnServer),
        other => panic!("expected a malformed plan, got {other:?}"),
    }
}

mod router {
    //! A plan whose stack is a router slot: what it may hold, and each
    //! refusal.
    use super::{expect, expect_in_body, malformed};
    use primer_plan::limits::{MAX_DETENTS, MAX_PRESENTED, MAX_ROUTE_PARAMS};
    use primer_plan::{
        ActionId, Builder, ComponentId, Detent, Does, Home, Instr, LoadError, Number, Plan, Presentation, Problem, Provides,
        RouterOp, SlotId, StackRouteId, Table, Value,
    };

    #[allow(dead_code)]
    struct Built {
        b: Builder,
        nav: SlotId,
        home: StackRouteId,
        detail: StackRouteId,
        open: ActionId,
        close: ActionId,
    }

    /// A router with two routes: `home` at `/` and `detail` at
    /// `/detail/:id` shown as a sheet whose title is the entry's id.
    fn built() -> Built {
        let mut b = Builder::new("app", "exp", 1);
        let text = b.text();
        let nav = b.router("nav");
        let home_view = b.component("Home");
        let detail_view = b.component("Detail");
        let title = b.value_prop(detail_view, "title", text);
        let home = b.stack_route("home", "/", &[], home_view, Presentation::Push);
        let detail = b.stack_route("detail", "/detail/:id", &["id"], detail_view, Presentation::Sheet);
        b.detent(detail, Detent::Medium).detent(detail, Detent::Points(320.0));
        b.swipe_control(detail, "close");
        b.stack_fill_value(detail, title, |e| {
            e.param(0).entry_param(0);
        });
        b.action("start", &[], &[nav], |e| {
            e.change_router(nav, RouterOp::Push, |e| {
                e.path(home, 0);
            });
        });
        let open = b.action("open", &[("id", text)], &[nav], |e| {
            e.change_router(nav, RouterOp::Go, |e| {
                e.param(0).path(detail, 1);
            });
        });
        let close = b.action("close", &[], &[nav], |e| {
            e.change_router(nav, RouterOp::Back, |_| {});
        });
        Built {
            b,
            nav,
            home,
            detail,
            open,
            close,
        }
    }

    #[test]
    fn a_router_plan_loads_and_only_what_can_grow_the_stack_needs_a_client() {
        let Built { b, open, close, .. } = built();
        let tables = b.finish();
        assert_eq!(tables.actions[open.0 as usize].home, Home::Client);
        assert_eq!(tables.actions[close.0 as usize].home, Home::Either);
        let plan = Plan::load(tables, &Provides::nothing()).unwrap();
        assert!(plan.presents(open));
        assert!(!plan.presents(close));
        assert!(plan.router_slot().is_some());
    }

    /// An `empty` cannot grow the stack: an action holding only it needs no
    /// client and does not present, and may run away from one, as a `back`.
    #[test]
    fn an_action_holding_only_an_empty_needs_no_client() {
        let Built { mut b, nav, .. } = built();
        let empty = b.action("empty", &[], &[nav], |e| {
            e.change_router(nav, RouterOp::Empty, |_| {});
        });
        let tables = b.finish();
        assert_eq!(tables.actions[empty.0 as usize].home, Home::Either);
        let plan = Plan::load(tables, &Provides::nothing()).unwrap();
        assert!(!plan.presents(empty));

        let Built { mut b, nav, .. } = built();
        let empty = b.action("empty", &[], &[nav], |e| {
            e.change_router(nav, RouterOp::Empty, |_| {});
        });
        b.home(empty, Home::Either);
        Plan::load(b.finish(), &Provides::nothing()).unwrap();
    }

    #[test]
    fn a_push_in_an_action_that_may_run_away_is_refused_and_a_back_is_not() {
        let Built { mut b, close, .. } = built();
        b.home(close, Home::Either);
        Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let Built { mut b, open, .. } = built();
        b.home(open, Home::Either);
        let m = malformed(b.finish());
        expect(&m, Table::Actions, 1, "body", Some(3), Problem::HomeNeedsClient);
    }

    /// `built`'s router with a `notfound` row at `/notfound` and an `on
    /// navigate` line, entry 1, whose action `follow` takes a location
    /// and does `go`; `home`'s entry 0 starts it. The tables, the
    /// `notfound` row and the `on navigate` line.
    fn navigating() -> (primer_plan::Tables, StackRouteId, primer_plan::EntryId) {
        let Built { mut b, nav, home, .. } = built();
        let view = b.component("Missing");
        let notfound = b.stack_route("notfound", "/notfound", &[], view, Presentation::Push);
        let begin = b.action("begin", &[], &[nav], move |e| {
            e.change_router(nav, RouterOp::Push, |e| {
                e.path(home, 0);
            });
        });
        let location = b.location_type();
        let follow = b.action("follow", &[("to", location)], &[nav], move |e| {
            e.change_router(nav, RouterOp::Go, |e| {
                e.param(0);
            });
        });
        b.entry(begin, &[]);
        let hears = b.entry(follow, &[]);
        b.entry_on_event(hears, primer_plan::Place::Client, "navigate");
        b.router_notfound(notfound).router_navigate(hears);
        (b.finish(), notfound, hears)
    }

    /// A router with a `notfound` row and an `on navigate` line loads, its
    /// location the type the row names, which the `on navigate` action's one
    /// parameter has; each field naming what it may not is refused.
    #[test]
    fn a_notfound_row_and_a_navigate_line_load_and_each_wrong_one_is_refused() {
        let (tables, _, hears) = navigating();
        let plan = Plan::load(tables.clone(), &Provides::nothing()).unwrap();
        let t = plan.tables();
        let action = t.entries[hears.0 as usize].action;
        assert_eq!(t.location_type(), Some(t.params(action).unwrap()[0].ty));
        // `notfound` past the table, and a row whose path takes a
        // parameter.
        let mut past = tables.clone();
        past.router.as_mut().unwrap().notfound = Some(StackRouteId(99));
        expect(&malformed(past), Table::Router, 0, "notfound", None, Problem::OutOfRange);
        let mut takes = tables.clone();
        takes.router.as_mut().unwrap().notfound = Some(StackRouteId(1));
        expect(&malformed(takes), Table::Router, 0, "notfound", None, Problem::WrongKind);
        // `navigate` past the table, on no event, started by the server,
        // with an action taking nothing, and with one taking a text.
        let mut past = tables.clone();
        past.router.as_mut().unwrap().navigate = Some(primer_plan::EntryId(99));
        expect(&malformed(past), Table::Router, 0, "navigate", None, Problem::OutOfRange);
        let mut api = tables.clone();
        api.entries[hears.0 as usize].on = primer_plan::On::Api;
        expect(&malformed(api), Table::Router, 0, "navigate", None, Problem::WrongKind);
        let mut server = tables.clone();
        server.entries[hears.0 as usize].starts = primer_plan::Place::Server;
        server.entries[hears.0 as usize].entry_surface = primer_plan::EntrySurface::Server;
        // A deadline, so the entry is refused for the router's reason.
        server.entries[hears.0 as usize].within = Some(1000);
        expect(&malformed(server), Table::Router, 0, "navigate", None, Problem::WrongKind);
        let mut nothing = tables.clone();
        nothing.entries[hears.0 as usize].action = ActionId(0);
        expect(&malformed(nothing), Table::Router, 0, "navigate", None, Problem::WrongCount);
        let mut text = tables;
        text.entries[hears.0 as usize].action = ActionId(1);
        expect(&malformed(text), Table::Router, 0, "navigate", None, Problem::WrongKind);
    }

    /// A router whose row names a location type, with no `on navigate`
    /// line: `Home` has a prop of the location type, which its route fills
    /// with `path("detail", "7")` and its `go` handler hands to the root
    /// action `follow`, whose one parameter is a location and which does
    /// `go` with it. `start` pushes `home`. The tables and the location type.
    fn located() -> (primer_plan::Tables, primer_plan::TypeId) {
        let mut b = Builder::new("app", "exp", 1);
        let nav = b.router("nav");
        let location = b.location_type();
        let home_view = b.component("Home");
        let detail_view = b.component("Detail");
        let to = b.value_prop(home_view, "to", location);
        let home = b.stack_route("home", "/", &[], home_view, Presentation::Push);
        let detail = b.stack_route("detail", "/detail/:id", &["id"], detail_view, Presentation::Push);
        b.stack_fill_value(home, to, move |e| {
            e.text("7").path(detail, 1);
        });
        let start = b.action("start", &[], &[nav], move |e| {
            e.change_router(nav, RouterOp::Push, |e| {
                e.path(home, 0);
            });
        });
        let follow = b.action("follow", &[("to", location)], &[nav], move |e| {
            e.change_router(nav, RouterOp::Go, |e| {
                e.param(0);
            });
        });
        b.handler(home_view, "go", &[], follow, &[&|e| {
            e.prop(0);
        }]);
        b.entry(start, &[]);
        (b.finish(), location)
    }

    /// A location may be a prop and a parameter in a plan whose root hears
    /// no address: the type is the router row's, not the `on navigate`
    /// line's. Without the row's type the same code is refused.
    #[test]
    fn a_location_prop_and_parameter_load_with_no_navigate_line() {
        let (tables, location) = located();
        assert_eq!(tables.router.unwrap().location, Some(location));
        assert_eq!(tables.router.unwrap().navigate, None);
        let plan = Plan::load(tables.clone(), &Provides::nothing()).unwrap();
        assert_eq!(plan.tables().location_type(), Some(location));
        let mut unnamed = tables;
        unnamed.router.as_mut().unwrap().location = None;
        assert_eq!(malformed(unnamed).problem, Problem::RouterMisused);
    }

    /// The row's location type is a type row of a location's shape, a
    /// record of a number, a list of texts and a text: a type past the
    /// table, a text, the entries' type (which has an id besides) and a
    /// record of the same three fields in another order are refused.
    #[test]
    fn a_router_row_whose_location_type_is_not_a_location_is_refused() {
        let (tables, _) = located();
        let refused = |ty: primer_plan::TypeId, problem: Problem| {
            let mut wrong = tables.clone();
            wrong.router.as_mut().unwrap().location = Some(ty);
            expect(&malformed(wrong), Table::Router, 0, "location", None, problem);
        };
        refused(primer_plan::TypeId(9_999), Problem::OutOfRange);
        let text = tables.types.iter().position(|kind| *kind == primer_plan::TypeKind::Text).unwrap();
        refused(primer_plan::TypeId(u32::try_from(text).unwrap()), Problem::WrongKind);
        refused(tables.entry_type().unwrap(), Problem::WrongKind);
        let mut b = Builder::new("app", "exp", 1);
        b.router("nav");
        let number = b.number();
        let text = b.text();
        let texts = b.list(text);
        let turned = b.shape(&[("query", text), ("route", number), ("params", texts)]);
        let mut wrong = b.finish();
        wrong.router.as_mut().unwrap().location = Some(turned);
        expect(&malformed(wrong), Table::Router, 0, "location", None, Problem::WrongKind);
    }

    /// The `on navigate` line's action takes the location type the row
    /// names: in a plan that names none, and when it takes another type of
    /// the same shape, it is refused.
    #[test]
    fn the_navigate_line_takes_the_location_type_the_row_names() {
        let (tables, _, _) = navigating();
        let mut unnamed = tables;
        unnamed.router.as_mut().unwrap().location = None;
        expect(&malformed(unnamed), Table::Router, 0, "navigate", None, Problem::WrongKind);
        let Built { mut b, .. } = built();
        let number = b.number();
        let text = b.text();
        let texts = b.list(text);
        let twin = b.shape(&[("route", number), ("params", texts), ("query", text)]);
        b.location_type();
        let follow = b.action("follow", &[("to", twin)], &[], |_| {});
        let hears = b.entry(follow, &[]);
        b.entry_on_event(hears, primer_plan::Place::Client, "navigate");
        b.router_navigate(hears);
        expect(&malformed(b.finish()), Table::Router, 0, "navigate", None, Problem::WrongKind);
    }

    /// `query(entry, name)` reads an entry and gives a text; one whose name
    /// is no string, or that reads what is not an entry, is refused.
    #[test]
    fn query_reads_an_entry_by_a_name_and_anything_else_is_refused() {
        let Built { mut b, nav, .. } = built();
        let text = b.text();
        b.derive("code", text, move |e| {
            e.slot(nav).router_top().raw(Instr::Unwrap).router_query("code");
        });
        assert!(Plan::load(b.finish(), &Provides::nothing()).is_ok());
        let Built { mut b, .. } = built();
        let text = b.text();
        b.derive("code", text, |e| {
            e.text("not an entry").router_query("code");
        });
        let m = malformed(b.finish());
        expect(&m, Table::Derives, 0, "body", Some(1), Problem::RouterMisused);
        let Built { mut b, nav, .. } = built();
        let text = b.text();
        b.derive("code", text, move |e| {
            e.slot(nav).router_top().raw(Instr::Unwrap).raw(Instr::Router(RouterOp::Query(primer_plan::StrId(9_999))));
        });
        let m = malformed(b.finish());
        expect(&m, Table::Derives, 0, "body", Some(3), Problem::OutOfRange);
    }

    #[test]
    fn routes_beside_a_router_are_refused() {
        let Built { mut b, .. } = built();
        let other = b.component("Other");
        b.route("other", other, Presentation::Sheet);
        let m = malformed(b.finish());
        expect(&m, Table::Router, 0, "routes", None, Problem::BothRouteForms);
    }

    #[test]
    fn a_router_function_in_a_plan_with_no_router_is_refused() {
        let mut b = Builder::new("app", "exp", 1);
        let num = b.number();
        b.derive("d", num, |e| {
            e.number(0.0).raw(Instr::Router(RouterOp::Depth));
        });
        let m = malformed(b.finish());
        expect(&m, Table::Derives, 0, "body", Some(1), Problem::NoRouter);
    }

    #[test]
    fn go_back_and_dismiss_are_refused_in_a_router_plan() {
        for which in 0..2 {
            let Built { mut b, .. } = built();
            b.action("leave", &[], &[], |e| {
                if which == 0 {
                    e.back();
                } else {
                    e.dismiss_with(None);
                }
            });
            let m = malformed(b.finish());
            let at = if which == 0 { 0 } else { 1 };
            expect(&m, Table::Actions, 3, "body", Some(at), Problem::NotWithRouter);
        }
    }

    #[test]
    fn a_router_value_compared_joined_or_listed_is_refused_and_one_in_a_local_loads() {
        let cases: [(&str, fn(&mut primer_plan::Emitter, SlotId), u32); 4] = [
            ("compared", |e, nav| {
                e.slot(nav).slot(nav).equal();
            }, 2),
            ("joined", |e, nav| {
                e.text("a").slot(nav).concat();
            }, 2),
            ("listed", |e, nav| {
                e.slot(nav).list(1);
            }, 1),
            // A record may hold an entry; returned as a text, it is refused.
            ("depth", |e, nav| {
                e.slot(nav).router_depth().slot(nav).router_top().record(2);
            }, 5),
        ];
        for (what, write, at) in cases {
            let Built { mut b, nav, .. } = built();
            let ty = b.text();
            b.derive(what, ty, |e| write(e, nav));
            let m = malformed(b.finish());
            expect(&m, Table::Derives, 0, "body", Some(at), Problem::RouterMisused);
        }
        // A router in a local is a router: a function reads it, and it is
        // stored back.
        let Built { mut b, nav, home, .. } = built();
        b.action("keep", &[], &[nav], |e| {
            let local = e.local();
            e.slot(nav).set_local(local);
            e.get_local(local);
            e.path(home, 0).router_push().store(nav);
        });
        Plan::load(b.finish(), &Provides::nothing()).unwrap();
    }

    /// A component handed the router and an entry, as a value prop of each
    /// type, and an action prop that takes a router, filled with the root's
    /// `commit`, which stores it. The component keeps the router in an own
    /// slot and its entry's id in another; its handlers push on the router
    /// and hand the result back, hand back the one it kept, or keep the one
    /// it has now. What [`handing`] made, by position.
    struct Handing {
        b: Builder,
        nav: SlotId,
        detail: StackRouteId,
        commit: ActionId,
        page: ComponentId,
        /// The props: `nav`, `entry`, `commit`.
        props: [u16; 3],
        /// The own slots: `saved`, `seen`.
        own: [u16; 2],
    }

    fn handing() -> Handing {
        let mut b = Builder::new("app", "exp", 1);
        let text = b.text();
        let number = b.number();
        let nav = b.router("nav");
        let (router, entry) = b.router_types();
        let page = b.component("Page");
        let nav_prop = b.value_prop(page, "nav", router);
        let entry_prop = b.value_prop(page, "entry", entry);
        let commit_prop = b.action_prop(page, "commit", &[("value", router)]);
        let saved = b.own_slot(page, "saved", router, |e| {
            e.prop(nav_prop);
        });
        let seen = b.own_slot(page, "seen", number, |e| {
            e.prop(entry_prop).entry_id();
        });
        let home = b.stack_route("home", "/", &[], page, Presentation::Push);
        let detail = b.stack_route("detail", "/detail/:id", &["id"], page, Presentation::Sheet);
        let commit = b.action("commit", &[("value", router)], &[nav], |e| {
            e.param(0).store(nav);
        });
        for route in [home, detail] {
            b.stack_fill_value(route, nav_prop, |e| {
                e.slot(nav);
            });
            b.stack_fill_value(route, entry_prop, |e| {
                e.param(0);
            });
            b.stack_fill_action(route, commit_prop, commit, &[]);
        }
        let keep = b.component_action(page, "keep", &[], |e| {
            e.prop(nav_prop).store_own(saved);
        });
        let push = b.object(page, "push");
        b.on(page, push, "tap", &[], Does::Prop(commit_prop), &[&|e| {
            e.prop(nav_prop).text("a").path(detail, 1).router_push();
        }]);
        let restore = b.object(page, "restore");
        b.on(page, restore, "tap", &[], Does::Prop(commit_prop), &[&|e| {
            e.own(saved);
        }]);
        let kept = b.object(page, "keep");
        b.on(page, kept, "tap", &[], Does::Action(keep), &[]);
        let _ = text;
        Handing {
            b,
            nav,
            detail,
            commit,
            page,
            props: [nav_prop, entry_prop, commit_prop],
            own: [saved, seen],
        }
    }

    #[test]
    fn a_router_and_an_entry_handed_to_a_component_load_and_storing_a_handed_router_presents() {
        let Handing { mut b, nav, detail, commit, page, props: [nav_prop, entry_prop, commit_prop], own: [saved, _] } = handing();
        let (router, entry) = b.router_types();
        // A component action that takes a router and hands it on, and one
        // that pushes on its kept router and calls the action prop.
        b.component_action(page, "relay", &[("value", router)], |e| {
            e.param(0).call_prop(commit_prop, 1);
        });
        b.component_action(page, "again", &[], |e| {
            e.own(saved).text("b").path(detail, 1).router_push().call_prop(commit_prop, 1);
        });
        // Entries in a local, in a list and optional, read through each.
        let maybe = b.optional(entry);
        let entries = b.list(entry);
        b.own_slot(page, "last", maybe, |e| {
            e.prop(entry_prop).some();
        });
        b.own_slot(page, "both", entries, |e| {
            e.prop(entry_prop).prop(entry_prop).list(2);
        });
        let number = b.number();
        b.own_slot(page, "first", number, |e| {
            let missing = e.label();
            let end = e.label();
            let local = e.local();
            e.prop(entry_prop).set_local(local);
            e.get_local(local).list(1).number(0.0).item().jump_if_none(missing).entry_id().jump(end);
            e.place(missing).number(0.0);
            e.place(end);
        });
        // A derive of the router's type, stored back by an action.
        let next = b.derive("next", router, |e| {
            e.slot(nav).text("c").path(detail, 1).router_push();
        });
        let step = b.action("step", &[], &[nav], |e| {
            e.derive(next).store(nav);
        });
        let _ = nav_prop;
        let tables = b.finish();
        assert_eq!(tables.actions[commit.0 as usize].home, Home::Client);
        assert_eq!(tables.actions[step.0 as usize].home, Home::Client);
        let plan = Plan::load(tables, &Provides::nothing()).unwrap();
        assert!(plan.presents(commit));
        assert!(plan.presents(step));

        // Marked to run away from the phone, `commit` is refused as a push
        // would be.
        let Handing { mut b, commit, .. } = handing();
        b.home(commit, Home::Either);
        let m = malformed(b.finish());
        expect(&m, Table::Actions, commit.0, "body", Some(1), Problem::HomeNeedsClient);
    }

    /// What a body reads of a router, for
    /// [`a_body_that_stores_the_router_and_reads_a_handed_one_anywhere_is_refused_away_from_the_phone`].
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Reads {
        /// A parameter of the router's type.
        Param,
        /// A derive of the router's type.
        Derive,
        /// The router's own slot.
        Own,
    }

    /// Whether an action stores a handed router is said of its whole body:
    /// it stores the router's slot, and reads a parameter or a derive of
    /// the router's type before the store or after it. Marked to run away
    /// from the phone, such a body is refused at the store, as a push
    /// would be. A body that stores the router from the router's own slot
    /// with an entry taken away, and one that reads a router it was
    /// handed and stores no router, load marked so, and do not present.
    #[test]
    fn a_body_that_stores_the_router_and_reads_a_handed_one_anywhere_is_refused_away_from_the_phone() {
        // (what it reads, whether after the store, whether it stores the router).
        let cases = [
            (Reads::Param, false, true),
            (Reads::Param, true, true),
            (Reads::Derive, false, true),
            (Reads::Derive, true, true),
            (Reads::Own, false, true),
            (Reads::Own, true, true),
            (Reads::Param, false, false),
            (Reads::Derive, false, false),
        ];
        for (reads, after, stores) in cases {
            let Handing { mut b, nav, .. } = handing();
            let (router, _) = b.router_types();
            let number = b.number();
            let count = b.slot("count", number, |e| {
                e.number(0.0);
            });
            let snapshot = b.derive("snapshot", router, |e| {
                e.slot(nav);
            });
            let params: &[(&str, primer_plan::TypeId)] = if reads == Reads::Param { &[("value", router)] } else { &[] };
            let writes = if stores { vec![nav, count] } else { vec![count] };
            let act = b.action("act", params, &writes, |e| {
                let read = |e: &mut primer_plan::Emitter<'_>| {
                    match reads {
                        Reads::Param => e.param(0),
                        Reads::Derive => e.derive(snapshot),
                        Reads::Own => e.slot(nav),
                    };
                    e.router_depth().store(count);
                };
                if !after {
                    read(e);
                }
                if stores {
                    e.slot(nav).router_back().store(nav);
                }
                if after {
                    read(e);
                }
            });
            b.home(act, Home::Either);
            let tables = b.finish();
            if stores && reads != Reads::Own {
                // The store of the router: after the read's three
                // instructions, or first.
                let at = if after { 2 } else { 5 };
                let m = malformed(tables);
                expect(&m, Table::Actions, act.0, "body", Some(at), Problem::HomeNeedsClient);
            } else {
                let plan = Plan::load(tables, &Provides::nothing()).unwrap_or_else(|e| panic!("{reads:?} {after} {stores}: {e:?}"));
                assert!(!plan.presents(act), "{reads:?} {after} {stores}");
            }
        }
    }

    #[test]
    fn a_router_or_an_entry_where_its_type_is_not_wanted_is_refused() {
        // The root's router stored from a number the action was handed.
        let Handing { mut b, nav, .. } = handing();
        let number = b.number();
        let bad = b.action("bad", &[("n", number)], &[nav], |e| {
            e.param(0).store(nav);
        });
        let m = malformed(b.finish());
        expect(&m, Table::Actions, bad.0, "body", Some(1), Problem::RouterMisused);

        // A router stored in an own slot of another type.
        let Handing { mut b, page, props: [nav_prop, ..], own: [_, seen], .. } = handing();
        b.component_action(page, "lose", &[], |e| {
            e.prop(nav_prop).store_own(seen);
        });
        let m = malformed(b.finish());
        expect(&m, Table::ComponentActions, 1, "body", Some(1), Problem::RouterMisused);

        // An entry handed to a told send, and to a source's arguments.
        let Handing { mut b, page, props: [_, entry_prop, _], .. } = handing();
        let (_, entry) = b.router_types();
        let told = b.declare_told("log", &[("at", entry)], primer_plan::Place::Client);
        b.component_action(page, "tell", &[], |e| {
            e.prop(entry_prop).send(told, 1);
        });
        // The send's arguments are a record that holds the entry, refused
        // at the send.
        let m = malformed(b.finish());
        expect(&m, Table::ComponentActions, 1, "body", Some(2), Problem::RouterMisused);

        let Handing { mut b, nav, .. } = handing();
        let (_, entry) = b.router_types();
        let maybe = b.optional(entry);
        let answer = b.shape(&[]);
        let source = b.declare_source("quote", &[("at", maybe)], primer_plan::Place::Server, answer);
        b.read("quote", source, 1, |e| {
            e.slot(nav).router_top();
        });
        let m = match Plan::load(b.finish(), &Provides::nothing().performing([("quote", primer_plan::Place::Server)])) {
            Err(LoadError::Malformed(m)) => m,
            other => panic!("expected a malformed plan, got {other:?}"),
        };
        // The source's arguments are a record that holds the entry,
        // refused where it is handed on.
        expect(&m, Table::Reads, 0, "arguments", Some(3), Problem::RouterMisused);

        // An entry joined into text, and two compared.
        for joined in [true, false] {
            let Handing { mut b, page, props: [_, entry_prop, _], .. } = handing();
            let text = b.text();
            b.own_slot(page, "label", text, |e| {
                if joined {
                    e.text("at").prop(entry_prop).concat();
                } else {
                    e.prop(entry_prop).prop(entry_prop).equal();
                }
            });
            let m = malformed(b.finish());
            expect(&m, Table::ComponentSlots, 2, "start", Some(2), Problem::RouterMisused);
        }

        // A router in a list.
        let Handing { mut b, page, props: [nav_prop, ..], .. } = handing();
        let (router, _) = b.router_types();
        let routers = b.list(router);
        b.own_slot(page, "many", routers, |e| {
            e.prop(nav_prop).list(1);
        });
        let m = malformed(b.finish());
        expect(&m, Table::ComponentSlots, 2, "start", Some(1), Problem::RouterMisused);

        // A saved slot holding an entry.
        let Handing { mut b, .. } = handing();
        let (_, entry) = b.router_types();
        let maybe = b.optional(entry);
        let kept = b.slot("kept", maybe, |e| {
            e.none();
        });
        b.slot_saved(kept);
        let m = malformed(b.finish());
        expect(&m, Table::Slots, kept.0, "saved", None, Problem::RouterMisused);
    }

    #[test]
    fn a_router_handed_in_from_outside_the_code_is_refused() {
        // An entry's `do` whose values an event hands in.
        let Handing { mut b, commit, .. } = handing();
        b.entry(commit, &[]);
        let m = malformed(b.finish());
        expect(&m, Table::Entries, 0, "action", None, Problem::RouterMisused);

        // A constant handed first, where the router is taken.
        let Built { mut b, nav, .. } = built();
        let (router, _) = b.router_types();
        let other = b.component("Other");
        let done = b.action_prop(other, "done", &[]);
        let route = b.stack_route("other", "/other", &[], other, Presentation::Push);
        let put = b.action("put", &[("value", router)], &[nav], |e| {
            e.param(0).store(nav);
        });
        let forged = Value::Record(vec![Value::List(Vec::new()), Value::Number(Number::saturate(1.0))]);
        b.stack_fill_action(route, done, put, &[forged]);
        let m = malformed(b.finish());
        expect(&m, Table::StackProps, 1, "leading", None, Problem::RouterMisused);
    }

    /// The code a function's body is written as where it is called: the
    /// router and an entry it is handed held in locals and read from there.
    /// A router a function gives back from a `push`, stored in the router's
    /// slot, presents as a `push` does; one read for its depth, in a
    /// derive, and an entry read for its id, in a component's state, load.
    #[test]
    fn a_router_and_an_entry_in_a_function_s_locals_load() {
        let Handing { mut b, nav, detail, page, props: [_, entry_prop, _], .. } = handing();
        let text = b.text();
        let boolean = b.boolean();
        let number = b.number();
        // `nav = opened(nav, id)`, `opened(n, id)` giving `push(n, path("detail", id))`.
        let more = b.action("more", &[("id", text)], &[nav], |e| {
            let n = e.local();
            let id = e.local();
            e.slot(nav).set_local(n).param(0).set_local(id);
            e.get_local(n).get_local(id).path(detail, 1).router_push().store(nav);
        });
        // `derive far = deeper(nav)`, `deeper(n)` giving `depth(n) > 1`.
        b.derive("far", boolean, |e| {
            let n = e.local();
            e.slot(nav).set_local(n).get_local(n).router_depth().number(1.0).greater();
        });
        // `state called = id_of(entry)`, `id_of(e)` giving `e.id`.
        b.own_slot(page, "called", number, |e| {
            let x = e.local();
            e.prop(entry_prop).set_local(x).get_local(x).entry_id();
        });
        let tables = b.finish();
        assert_eq!(tables.actions[more.0 as usize].home, Home::Client);
        let plan = Plan::load(tables, &Provides::nothing()).unwrap();
        assert!(plan.presents(more));
    }

    /// An entry as a shape's field. A row made with the entry in its field
    /// (`Instr::Record`) is kept in an own slot of the row's shape (`tag_of`
    /// of a shape), in a shape that holds the row and in a list of rows. An
    /// action reads the entry back through each (`Instr::Field`) where an
    /// entry is wanted, and two paths, one leaving a row with the entry and
    /// one with `none` there, are stored where the row is wanted (`join`,
    /// then `fits`). `none` and `[]` kept in a local, an item of `[]` and a
    /// constant `[]` stand where an entry or a list of entries is.
    #[test]
    fn an_entry_in_a_shape_s_field_loads_through_a_record_a_field_and_two_paths() {
        let Handing { mut b, page, props: [_, entry_prop, _], .. } = handing();
        let (_, entry) = b.router_types();
        let number = b.number();
        let maybe = b.optional(entry);
        let entries = b.list(entry);
        let row = b.shape(&[("e", maybe), ("n", number)]);
        let rows = b.list(row);
        let outer = b.shape(&[("row", row), ("all", rows)]);
        let kept = b.own_slot(page, "kept", row, |e| {
            e.prop(entry_prop).some().number(1.0).record(2);
        });
        let nested = b.own_slot(page, "nested", outer, |e| {
            e.prop(entry_prop).some().number(1.0).record(2);
            e.prop(entry_prop).some().number(2.0).record(2).list(1).record(2);
        });
        let back = b.own_slot(page, "back", maybe, |e| {
            e.none();
        });
        b.own_slot(page, "either", row, |e| {
            let other = e.label();
            let end = e.label();
            e.boolean(true).jump_if_false(other);
            e.prop(entry_prop).some().number(1.0).record(2).jump(end);
            e.place(other).none().number(2.0).record(2);
            e.place(end);
        });
        b.own_slot(page, "nothing", maybe, |e| {
            let x = e.local();
            e.none().set_local(x).get_local(x);
        });
        b.own_slot(page, "no list", entries, |e| {
            let x = e.local();
            e.list(0).set_local(x).get_local(x);
        });
        b.own_slot(page, "first of none", maybe, |e| {
            e.list(0).number(0.0).item();
        });
        b.own_slot(page, "constant list", entries, |e| {
            e.constant(Value::List(Vec::new()));
        });
        b.component_action(page, "read", &[], |e| {
            e.own(kept).field(0).store_own(back);
            e.own(nested).field(0).field(0).store_own(back);
            e.own(nested).field(1).number(0.0).item();
            let missing = e.label();
            let end = e.label();
            e.jump_if_none(missing).field(0).store_own(back).jump(end);
            e.place(missing);
            e.place(end);
            e.own(nested).field(0).store_own(kept);
        });
        Plan::load(b.finish(), &Provides::nothing()).unwrap();
    }

    /// A record whose fields disagree with the shape it is stored as is
    /// refused: a record with the entry's layout made of plain values in
    /// the entry's field, an entry in the field of a shape whose field
    /// only has the entry's layout, a field past the shape's last, and an
    /// entry read from a row's field and compared.
    #[test]
    fn a_record_whose_fields_disagree_with_its_shape_is_refused() {
        let shapes = |b: &mut Builder| {
            let (_, entry) = b.router_types();
            let number = b.number();
            let text = b.text();
            let texts = b.list(text);
            let maybe = b.optional(entry);
            let row = b.shape(&[("e", maybe), ("n", number)]);
            let lookalike = b.shape(&[("a", number), ("b", number), ("c", texts)]);
            let like = b.optional(lookalike);
            let plain = b.shape(&[("e", like), ("n", number)]);
            (row, plain)
        };
        let Handing { mut b, page, .. } = handing();
        let (row, _) = shapes(&mut b);
        b.own_slot(page, "forged", row, |e| {
            e.number(1.0).number(0.0).list(0).record(3).some().number(1.0).record(2);
        });
        expect_in_body(&malformed(b.finish()), Table::ComponentSlots, 2, "start", Problem::RouterMisused);

        let Handing { mut b, page, props: [_, entry_prop, _], .. } = handing();
        let (_, plain) = shapes(&mut b);
        b.own_slot(page, "plain", plain, |e| {
            e.prop(entry_prop).some().number(1.0).record(2);
        });
        expect_in_body(&malformed(b.finish()), Table::ComponentSlots, 2, "start", Problem::RouterMisused);

        let Handing { mut b, page, props: [_, entry_prop, _], .. } = handing();
        let (row, _) = shapes(&mut b);
        b.own_slot(page, "past", row, |e| {
            e.none().number(1.0).prop(entry_prop).record(3);
        });
        expect_in_body(&malformed(b.finish()), Table::ComponentSlots, 2, "start", Problem::RouterMisused);

        let Handing { mut b, page, props: [_, entry_prop, _], .. } = handing();
        let (row, _) = shapes(&mut b);
        let boolean = b.boolean();
        let kept = b.own_slot(page, "kept", row, |e| {
            e.prop(entry_prop).some().number(1.0).record(2);
        });
        let same = b.own_slot(page, "same", boolean, |e| {
            e.boolean(false);
        });
        b.component_action(page, "compare", &[], |e| {
            e.own(kept).field(0).own(kept).field(0).equal().store_own(same);
        });
        let m = malformed(b.finish());
        expect(&m, Table::ComponentActions, 1, "body", Some(4), Problem::RouterMisused);
    }

    /// What a row hands an action ahead of the prop's own values, fixed when
    /// the plan is made, holds nothing of the router's own: `none` for an
    /// entry and a row with `none` for its entry load, and the entry's
    /// layout made of plain values, or a row of the wrong width, is refused.
    #[test]
    fn a_fixed_value_handed_first_where_an_entry_is_taken_holds_none_of_the_router_s_own() {
        let forged = || Value::Record(vec![Value::Number(Number::saturate(1.0)), Value::Number(Number::saturate(0.0)), Value::List(Vec::new()), Value::text("")]);
        let one = || Value::Number(Number::saturate(1.0));
        let cases: [(bool, Value, bool); 6] = [
            (false, Value::None, true),
            (false, Value::some(forged()), false),
            (true, Value::Record(vec![Value::None, one()]), true),
            (true, Value::Record(vec![Value::some(forged()), one()]), false),
            (true, Value::Record(vec![Value::None]), false),
            (true, Value::Record(vec![Value::None, one(), one()]), false),
        ];
        for (as_row, value, loads) in cases {
            let Built { mut b, .. } = built();
            let (_, entry) = b.router_types();
            let number = b.number();
            let maybe = b.optional(entry);
            let row = b.shape(&[("e", maybe), ("n", number)]);
            let ty = if as_row { row } else { maybe };
            let kept = b.slot("kept", ty, |e| {
                if as_row {
                    e.none().number(0.0).record(2);
                } else {
                    e.none();
                }
            });
            let take = b.action("take", &[("x", ty)], &[kept], |e| {
                e.param(0).store(kept);
            });
            let other = b.component("Other");
            let done = b.action_prop(other, "done", &[]);
            let route = b.stack_route("other", "/other", &[], other, Presentation::Push);
            b.stack_fill_action(route, done, take, &[value.clone()]);
            if loads {
                Plan::load(b.finish(), &Provides::nothing()).unwrap_or_else(|error| panic!("{value:?}: {error:?}"));
            } else {
                // Refused as the router's own, or as a value of the wrong
                // kind where the loader's own check of a constant comes
                // first.
                let m = malformed(b.finish());
                assert_eq!((m.table, m.row, m.field, m.at), (Table::StackProps, 1, "leading", None), "{value:?}: {m}");
                assert!(matches!(m.problem, Problem::RouterMisused | Problem::WrongKind), "{value:?}: {m}");
            }
        }
    }

    /// An action prop that takes a router is called with a record of its
    /// arguments, each checked against what the prop takes even when none
    /// of them is the router's own: a constant with the router's layout,
    /// as an argument or as the whole record, is refused, and the router
    /// the component was handed is taken.
    #[test]
    fn a_constant_with_the_router_s_layout_handed_to_an_action_prop_is_refused() {
        let forged = || Value::Record(vec![Value::List(Vec::new()), Value::Number(Number::saturate(5.0))]);
        // As the one argument of the record the call is handed.
        let Handing { mut b, page, props: [_, _, commit_prop], .. } = handing();
        b.component_action(page, "forge", &[], |e| {
            e.constant(forged()).call_prop(commit_prop, 1);
        });
        let m = malformed(b.finish());
        expect(&m, Table::ComponentActions, 1, "body", Some(1), Problem::RouterMisused);

        // As the whole record, with no record made before the call.
        let Handing { mut b, page, props: [_, _, commit_prop], .. } = handing();
        b.component_action(page, "forge", &[], |e| {
            e.constant(Value::Record(vec![forged()])).raw(Instr::CallProp(commit_prop));
        });
        let m = malformed(b.finish());
        expect(&m, Table::ComponentActions, 1, "body", Some(1), Problem::RouterMisused);

        // The router the component was handed, in the same place, loads.
        let Handing { mut b, page, props: [nav_prop, _, commit_prop], .. } = handing();
        b.component_action(page, "hand", &[], |e| {
            e.prop(nav_prop).call_prop(commit_prop, 1);
        });
        Plan::load(b.finish(), &Provides::nothing()).unwrap();
    }

    #[test]
    fn an_entry_read_through_top_loads_and_a_router_returned_is_refused() {
        let Built { mut b, nav, .. } = built();
        let num = b.number();
        b.derive("top id", num, |e| {
            e.or_else(
                |e| {
                    e.slot(nav).router_top();
                },
                |e| {
                    e.number(0.0);
                },
            );
        });
        // `or_else` keeps the entry, not its id: refused as returned.
        let m = malformed(b.finish());
        assert_eq!(m.problem, Problem::RouterMisused, "{m}");

        let Built { mut b, nav, .. } = built();
        let num = b.number();
        b.derive("top id", num, |e| {
            let missing = e.label();
            let end = e.label();
            e.slot(nav).router_top().jump_if_none(missing).entry_id().jump(end);
            e.place(missing).number(0.0);
            e.place(end);
        });
        Plan::load(b.finish(), &Provides::nothing()).unwrap();
    }

    #[test]
    fn the_empty_stack_made_outside_the_routers_start_is_refused() {
        let Built { mut b, .. } = built();
        let num = b.number();
        b.slot("copy", num, |e| {
            e.raw(Instr::Router(RouterOp::New));
        });
        let m = malformed(b.finish());
        expect(&m, Table::Slots, 1, "start", Some(0), Problem::RouterMisused);
    }

    #[test]
    fn a_router_stored_in_another_slot_is_refused() {
        let Built { mut b, nav, .. } = built();
        let num = b.number();
        let other = b.slot("other", num, |e| {
            e.number(0.0);
        });
        b.action("copy", &[], &[other], |e| {
            e.slot(nav).store(other);
        });
        let m = malformed(b.finish());
        expect(&m, Table::Actions, 3, "body", Some(1), Problem::RouterMisused);
    }

    /// An entry is kept only where the type says an entry goes. Taken from
    /// `top`, or from `top` then unwrapped, it loads into a slot, a list, a
    /// record's field or a derive's answer of the entry's type, and into a
    /// local; into any other type it is refused at the instruction that
    /// would keep it. What a kept entry holds is checked where every value
    /// is, by the fit of a value to its type.
    #[test]
    fn an_entry_is_kept_only_where_the_type_says_an_entry_goes() {
        // The entry as `top` gives it (an optional entry), and after an
        // unwrap (an entry). Each leaves it on top after this many
        // instructions.
        let takes: [(&str, fn(&mut primer_plan::Emitter, SlotId), u32, bool); 2] = [
            ("top", |e, nav| {
                e.slot(nav).router_top();
            }, 2, true),
            ("unwrapped", |e, nav| {
                e.slot(nav).router_top().unwrap();
            }, 3, false),
        ];
        let loads = |tables, what: &str| {
            if let Err(why) = Plan::load(tables, &Provides::nothing()) {
                panic!("{what} loads: {why:?}");
            }
        };
        for (taken, take, at, optional) in takes {
            // The type of what is taken: the optional of the entry's type,
            // or the entry's type.
            let taken_ty = |b: &mut Builder| {
                let (_, entry) = b.router_types();
                if optional { b.optional(entry) } else { entry }
            };

            // Kept in a list, a record's field, or as a derive's answer:
            // typed as an entry it loads, typed as text it is refused.
            let kept: [(&str, fn(&mut primer_plan::Emitter)); 3] = [
                ("listed", |e| {
                    e.list(1);
                }),
                ("in a field", |e| {
                    e.number(1.0).record(2);
                }),
                ("returned", |_| {}),
            ];
            for (how, keep) in kept {
                let Built { mut b, nav, .. } = built();
                let item = taken_ty(&mut b);
                let ty = match how {
                    "listed" => b.list(item),
                    "in a field" => {
                        let num = b.number();
                        b.shape(&[("kept", item), ("n", num)])
                    }
                    _ => item,
                };
                b.derive(how, ty, |e| {
                    take(e, nav);
                    keep(e);
                });
                loads(b.finish(), &format!("{taken}, {how}, typed as an entry"));

                let Built { mut b, nav, .. } = built();
                let ty = b.text();
                b.derive(how, ty, |e| {
                    take(e, nav);
                    keep(e);
                });
                let m = malformed(b.finish());
                // A list and a record of it are made; what would keep them
                // is the derive's answer, after a list's one instruction or
                // a record's two.
                let at = match how {
                    "listed" => at + 1,
                    "in a field" => at + 2,
                    _ => at,
                };
                assert_eq!(m.problem, Problem::RouterMisused, "{taken}, {how}: {m}");
                expect(&m, Table::Derives, 0, "body", Some(at), Problem::RouterMisused);
            }

            // Stored in another slot: one of the optional entry, as `top`
            // gives it, or a list of entries, the unwrapped one listed.
            let Built { mut b, nav, .. } = built();
            let item = taken_ty(&mut b);
            let other = if optional {
                b.slot("other", item, |e| {
                    e.none();
                })
            } else {
                let ty = b.list(item);
                b.slot("other", ty, |e| {
                    e.list(0);
                })
            };
            b.action("copy", &[], &[other], |e| {
                take(e, nav);
                if !optional {
                    e.list(1);
                }
                e.store(other);
            });
            loads(b.finish(), &format!("{taken}, stored in a slot of its type"));

            let Built { mut b, nav, .. } = built();
            let num = b.number();
            let other = b.slot("other", num, |e| {
                e.number(0.0);
            });
            b.action("copy", &[], &[other], |e| {
                take(e, nav);
                e.store(other);
            });
            let m = malformed(b.finish());
            expect(&m, Table::Actions, 3, "body", Some(at), Problem::RouterMisused);

            // Kept in a local: it loads, as an inlined function's
            // parameter is written, and is refused where the local is then
            // read into a place of another type.
            let Built { mut b, nav, .. } = built();
            b.action("keep", &[], &[], |e| {
                let local = e.local();
                take(e, nav);
                e.set_local(local);
            });
            loads(b.finish(), &format!("{taken}, in a local"));

            let Built { mut b, nav, .. } = built();
            let num = b.number();
            let other = b.slot("other", num, |e| {
                e.number(0.0);
            });
            b.action("keep", &[], &[other], |e| {
                let local = e.local();
                take(e, nav);
                e.set_local(local).get_local(local).store(other);
            });
            let m = malformed(b.finish());
            expect(&m, Table::Actions, 3, "body", Some(at + 2), Problem::RouterMisused);
        }
    }

    /// A value fits the entries' type only when it is an entry a step of
    /// this plan could make: its id a whole number at least 1 and below
    /// `MAX_ENTRY_ID`, which no stack gives, its route a whole number that is a row, and as many
    /// parameters as that row takes, each a text. So it is wherever the
    /// entry is: alone, in an optional, in a list and in a shape's field.
    #[test]
    fn a_value_fits_the_entries_type_only_when_a_step_could_make_it() {
        use primer_plan::limits::MAX_ENTRY_ID;
        let Built { mut b, .. } = built();
        let (_, entry) = b.router_types();
        let optional = b.optional(entry);
        let list = b.list(entry);
        let num = b.number();
        let shape = b.shape(&[("kept", entry), ("n", num)]);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let t = plan.tables();
        assert_eq!(t.entry_type(), Some(entry));
        let n = |n: f64| Value::Number(Number::saturate(n));
        let made = |id: f64, route: f64, params: &[&str]| {
            Value::Record(vec![n(id), n(route), Value::List(params.iter().map(|p| Value::text(*p)).collect()), Value::text("")])
        };
        // `home` is row 0 and takes no parameter; `detail` is row 1 and
        // takes one.
        let good = [made(1.0, 0.0, &[]), made(2.0, 1.0, &["a"]), made(MAX_ENTRY_ID as f64 - 1.0, 1.0, &[""])];
        let bad = [
            ("a route that is no row", made(2.0, 2.0, &[])),
            ("a route that is not a whole number", made(2.0, 0.5, &[])),
            ("a route below zero", made(2.0, -1.0, &[])),
            ("too few parameters", made(2.0, 1.0, &[])),
            ("too many parameters", made(2.0, 0.0, &["a"])),
            ("a parameter that is not a text", Value::Record(vec![n(2.0), n(1.0), Value::List(vec![n(1.0)]), Value::text("")])),
            ("a query that is not a text", Value::Record(vec![n(2.0), n(0.0), Value::List(vec![]), n(1.0)])),
            ("an id of 0", made(0.0, 0.0, &[])),
            ("an id that is not a whole number", made(1.5, 0.0, &[])),
            ("an id of MAX_ENTRY_ID", made(MAX_ENTRY_ID as f64, 0.0, &[])),
            ("an id past the largest", made(MAX_ENTRY_ID as f64 * 2.0, 0.0, &[])),
            ("too few fields", Value::Record(vec![n(1.0), n(0.0), Value::List(vec![])])),
        ];
        let placed = |value: &Value| {
            [
                ("alone", value.clone(), entry),
                ("in an optional", Value::some(value.clone()), optional),
                ("in a list", Value::List(vec![made(1.0, 0.0, &[]), value.clone()]), list),
                ("in a shape's field", Value::Record(vec![value.clone(), n(1.0)]), shape),
            ]
        };
        for value in &good {
            for (place, value, ty) in placed(value) {
                assert!(t.fits(&value, ty), "{value:?} {place}");
            }
        }
        for (why, value) in &bad {
            for (place, value, ty) in placed(value) {
                assert!(!t.fits(&value, ty), "{why}, {place}");
            }
        }
        // A record of the same layout but of another shape is no entry.
        let lookalike = {
            let Built { mut b, .. } = built();
            let num = b.number();
            let text = b.text();
            let texts = b.list(text);
            let other = b.shape(&[("id", num), ("route", num), ("params", texts), ("query", text)]);
            (Plan::load(b.finish(), &Provides::nothing()).unwrap(), other)
        };
        assert!(lookalike.0.tables().fits(&made(0.0, 9.0, &[]), lookalike.1));
    }

    /// A router value anywhere but the router's slot is held to a stack's
    /// own rules and no more: its ids rise from above 0, each below that
    /// value's own next id, which is a whole number from 1 to
    /// `MAX_ENTRY_ID`. Its entries are not held to the router slot's next
    /// id, so what it keeps counts as 0 (`largest_kept`); an entry kept
    /// outside any router value counts as its id. A slot whose type holds a
    /// router is a kept slot, as one whose type holds an entry is.
    #[test]
    fn a_router_value_kept_outside_its_slot_is_held_to_a_stack_s_own_rules() {
        use primer_plan::limits::MAX_ENTRY_ID;
        use primer_plan::stack_holds;
        let Built { mut b, home, detail, .. } = built();
        let (router, entry) = b.router_types();
        let num = b.number();
        let maybe = b.optional(router);
        let routers = b.list(router);
        let holder = b.shape(&[("r", maybe), ("n", num)]);
        let maybe_entry = b.optional(entry);
        let other = b.slot("other", maybe, |e| {
            e.none();
        });
        let many = b.slot("many", routers, |e| {
            e.list(0);
        });
        let field = b.slot("field", holder, |e| {
            e.none().number(0.0).record(2);
        });
        let kept = b.slot("kept", maybe_entry, |e| {
            e.none();
        });
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        assert_eq!(plan.kept_slots(), [other, many, field, kept]);
        let t = plan.tables();
        let n = |n: f64| Value::Number(Number::saturate(n));
        let entry_of = |id: f64, route: StackRouteId, params: &[&str]| {
            Value::Record(vec![n(id), n(f64::from(route.0)), Value::List(params.iter().map(|p| Value::text(*p)).collect()), Value::text("")])
        };
        let stack = |ids: &[f64], next: f64| Value::Record(vec![Value::List(ids.iter().map(|id| entry_of(*id, home, &[])).collect()), n(next)]);
        let placed = |value: &Value| {
            [
                ("in an optional", Value::some(value.clone()), maybe),
                ("in a list", Value::List(vec![value.clone()]), routers),
                ("in a shape's field", Value::Record(vec![Value::some(value.clone()), n(1.0)]), holder),
            ]
        };
        // A `push` not stored: its new entry 2 is at the router slot's next
        // id, below its own.
        let pushed = Value::Record(vec![Value::List(vec![entry_of(1.0, home, &[]), entry_of(2.0, detail, &["a"])]), n(3.0)]);
        let honest = [pushed, stack(&[], 1.0), stack(&[1.0, 5.0], MAX_ENTRY_ID as f64)];
        for value in &honest {
            assert!(stack_holds(value), "{value:?}");
            for (place, value, ty) in placed(value) {
                assert!(t.fits(&value, ty), "{value:?} {place}");
                assert_eq!(t.largest_kept(&value, ty), Some(0), "{value:?} {place}");
            }
        }
        let hostile = [
            ("ids that do not rise", stack(&[2.0, 1.0], 3.0)),
            ("an id twice", stack(&[1.0, 1.0], 3.0)),
            ("an id at its own next id", stack(&[1.0, 3.0], 3.0)),
            ("an id past its own next id", stack(&[4.0], 3.0)),
            ("a next id of 0", stack(&[], 0.0)),
            ("a next id that is not whole", stack(&[], 1.5)),
            ("a next id past MAX_ENTRY_ID", stack(&[], MAX_ENTRY_ID as f64 * 2.0)),
        ];
        for (why, value) in &hostile {
            assert!(!stack_holds(value), "{why}");
            for (place, value, ty) in placed(value) {
                // Each still fits the router's type: the stack's own rules
                // are what refuse it.
                assert!(t.fits(&value, ty), "{why}, {place}");
                assert_eq!(t.largest_kept(&value, ty), None, "{why}, {place}");
            }
        }
        // An entry kept outside any router value counts as its id.
        assert_eq!(t.largest_kept(&Value::some(entry_of(5.0, home, &[])), maybe_entry), Some(5));
        assert_eq!(t.largest_kept(&Value::None, maybe_entry), Some(0));
    }

    /// No code of a plan keeps a router outside its slot: making an optional,
    /// a list or a record of it is refused, so a router value in a kept slot
    /// comes only from outside, and the load and the door hold it to a
    /// stack's rules.
    #[test]
    fn no_code_keeps_a_router_outside_its_slot() {
        type Wrap = fn(&mut primer_plan::Emitter);
        let wraps: [(&str, Wrap, u32); 3] = [
            ("an optional", |e| {
                e.some();
            }, 1),
            ("a list", |e| {
                e.list(1);
            }, 1),
            ("a record", |e| {
                e.number(1.0).record(2);
            }, 2),
        ];
        for (why, wrap, at) in wraps {
            let Built { mut b, nav, .. } = built();
            let num = b.number();
            let kept = b.slot("kept", num, |e| {
                e.number(0.0);
            });
            b.action("keep", &[], &[kept], move |e| {
                e.slot(nav);
                wrap(e);
                e.store(kept);
            });
            let m = malformed(b.finish());
            assert_eq!((m.table, m.row, m.field, m.at, m.problem), (Table::Actions, 3, "body", Some(at), Problem::RouterMisused), "{why}: {m}");
        }
    }

    /// What a host gives a record is never of a type that holds an entry or
    /// a router, through an optional, a list, a shape's field or a map's
    /// value: an entry's parameters (whose values an event hands in and an
    /// owed entry keeps), a resource, a fact, a source's answer (a read's
    /// held value), the answer type a read of a source with none states,
    /// and a saved slot, which a record is loaded with. So
    /// nothing a record holds besides its slots can keep an entry, and the
    /// load's id line looks at the slots only.
    #[test]
    fn nothing_a_host_gives_holds_an_entry_or_a_router() {
        use primer_plan::{Place, TypeKind};
        #[derive(Clone, Copy, Debug)]
        enum Given {
            Entry,
            Resource,
            Fact,
            Answer,
            Read,
            Saved,
        }
        for given in [Given::Entry, Given::Resource, Given::Fact, Given::Answer, Given::Read, Given::Saved] {
            for router_side in [false, true] {
                for in_map in [false, true] {
                    let Built { mut b, .. } = built();
                    let (router, entry) = b.router_types();
                    let inner = if router_side { router } else { entry };
                    let maybe = b.optional(inner);
                    let ty = if in_map {
                        let key = b.enumeration(&["a", "b"]);
                        b.ty(TypeKind::Map { key, value: maybe })
                    } else {
                        maybe
                    };
                    let mut provides = Provides::nothing();
                    let (table, row, field) = match given {
                        Given::Entry => {
                            let given = b.action("given", &[("value", ty)], &[], |_| {});
                            b.entry(given, &[]);
                            (Table::Entries, 0, "action")
                        }
                        Given::Resource => {
                            b.resource("held", ty, Place::Client, true);
                            (Table::Resources, 0, "type")
                        }
                        Given::Fact => {
                            b.fact("known", ty, Value::None);
                            (Table::Facts, 0, "type")
                        }
                        Given::Answer => {
                            let answer = b.shape(&[("value", ty)]);
                            b.declare_source("quote", &[], Place::Server, answer);
                            provides = provides.performing([("quote", Place::Server)]);
                            (Table::Externs, 0, "answer")
                        }
                        Given::Read => {
                            let source = b.declare_untyped_source("quote", &[], Place::Server);
                            let read = b.read("asked", source, 0, |_| {});
                            b.read_answer(read, ty);
                            provides = provides.performing([("quote", Place::Server)]);
                            (Table::Reads, 0, "answer")
                        }
                        Given::Saved => {
                            let slot = b.slot("kept", ty, move |e| {
                                if in_map {
                                    e.none().none().record(2);
                                } else {
                                    e.none();
                                }
                            });
                            b.slot_saved(slot);
                            (Table::Slots, slot.0, "saved")
                        }
                    };
                    let why = format!("{given:?}, router {router_side}, map {in_map}");
                    let m = match Plan::load(b.finish(), &provides) {
                        Err(LoadError::Malformed(m)) => m,
                        other => panic!("{why}: expected a malformed plan, got {other:?}"),
                    };
                    expect(&m, table, row, field, None, Problem::RouterMisused);
                }
            }
        }
        // A read's own answer type, the router's or an entry's type itself
        // and one held in an optional, a list or a shape's field.
        #[derive(Clone, Copy, Debug)]
        enum Held {
            Itself,
            Optional,
            List,
            Field,
        }
        for held in [Held::Itself, Held::Optional, Held::List, Held::Field] {
            for router_side in [false, true] {
                let Built { mut b, .. } = built();
                let (router, entry) = b.router_types();
                let inner = if router_side { router } else { entry };
                let ty = match held {
                    Held::Itself => inner,
                    Held::Optional => b.optional(inner),
                    Held::List => b.list(inner),
                    Held::Field => {
                        let num = b.number();
                        b.shape(&[("n", num), ("held", inner)])
                    }
                };
                let source = b.declare_untyped_source("quote", &[], Place::Server);
                let read = b.read("asked", source, 0, |_| {});
                b.read_answer(read, ty);
                let provides = Provides::nothing().performing([("quote", Place::Server)]);
                let why = format!("{held:?}, router {router_side}");
                let m = match Plan::load(b.finish(), &provides) {
                    Err(LoadError::Malformed(m)) => m,
                    other => panic!("{why}: expected a malformed plan, got {other:?}"),
                };
                expect(&m, Table::Reads, 0, "answer", None, Problem::RouterMisused);
            }
        }
    }

    #[test]
    fn a_saved_router_and_a_router_of_another_shape_are_refused() {
        let Built { mut b, nav, .. } = built();
        b.slot_saved(nav);
        let m = malformed(b.finish());
        expect(&m, Table::Router, 0, "slot", None, Problem::RouterSaved);

        let Built { b, .. } = built();
        let mut tables = b.finish();
        let num = tables.types.iter().position(|k| *k == primer_plan::TypeKind::Number).unwrap();
        tables.slots[0].ty = primer_plan::TypeId(num as u32);
        let m = malformed(tables);
        expect(&m, Table::Router, 0, "slot", None, Problem::WrongKind);
    }

    /// A row presented as `custom` loads, and keeps its presentation.
    #[test]
    fn a_row_presented_as_custom_loads() {
        let Built { mut b, .. } = built();
        let other = b.component("Other");
        let route = b.stack_route("other", "/other", &[], other, Presentation::Custom);
        let tables = b.finish();
        assert_eq!(tables.stack_routes[route.0 as usize].presentation, Presentation::Custom);
        Plan::load(tables, &Provides::nothing()).unwrap();
    }

    /// A row nested under an earlier one, saying which of its parameters
    /// fills each of the parent's, loads, and an action holding `open`
    /// needs a client and presents, as one holding `push` does; with its
    /// home said to be either, it is refused as `push` is.
    #[test]
    fn a_nested_row_loads_and_an_open_needs_a_client() {
        let Built { mut b, nav, detail, .. } = built();
        let review_view = b.component("Review");
        let review = b.stack_route("review", "/detail/:id/review/:part", &["part", "id"], review_view, Presentation::Push);
        b.stack_route_parent(review, detail, &[1]);
        let opens = b.action("opens", &[], &[nav], move |e| {
            e.change_router(nav, RouterOp::Open, |e| {
                e.text("intro").text("7").path(review, 2);
            });
        });
        let tables = b.finish();
        assert_eq!(tables.stack_routes[review.0 as usize].parent, Some(detail));
        assert_eq!(tables.stack_routes[review.0 as usize].fills, [1]);
        assert_eq!(tables.actions[opens.0 as usize].home, Home::Client);
        let plan = Plan::load(tables, &Provides::nothing()).unwrap();
        assert!(plan.presents(opens));

        let Built { mut b, nav, detail, .. } = built();
        let review_view = b.component("Review");
        let review = b.stack_route("review", "/detail/:id/review", &["id"], review_view, Presentation::Push);
        b.stack_route_parent(review, detail, &[0]);
        let opens = b.action("opens", &[], &[nav], move |e| {
            e.change_router(nav, RouterOp::Open, |e| {
                e.text("7").path(review, 1);
            });
        });
        b.home(opens, Home::Either);
        let m = malformed(b.finish());
        expect(&m, Table::Actions, opens.0, "body", Some(3), Problem::HomeNeedsClient);
    }

    /// A parent is an earlier row: one that is the row itself, a later row
    /// or no row at all is refused, so no chain loops.
    #[test]
    fn a_parent_that_is_not_an_earlier_row_is_refused() {
        for parent in [0, 1, 7] {
            let Built { mut b, detail, .. } = built();
            b.stack_route_parent(detail, StackRouteId(parent), &[]);
            if parent == 0 {
                // An earlier row with no parameters: it loads.
                Plan::load(b.finish(), &Provides::nothing()).unwrap();
                continue;
            }
            let m = malformed(b.finish());
            expect(&m, Table::StackRoutes, 1, "parent", None, Problem::ParentNotEarlier);
        }
        let Built { mut b, home, detail, .. } = built();
        b.stack_route_parent(home, detail, &[0]);
        let m = malformed(b.finish());
        expect(&m, Table::StackRoutes, 0, "parent", None, Problem::ParentNotEarlier);
    }

    /// A nested row names one of its own parameters for each of its
    /// parent's: `review` under `detail` at `/detail/:id` fills `id` with
    /// none, or with two, is refused, and so is one that names a position
    /// past its own parameters. One position among its own loads, whatever
    /// its parameters are called: the loader compares no names.
    #[test]
    fn a_nested_row_that_does_not_fill_each_parameter_of_its_parent_is_refused() {
        for (fills, problem) in [
            (&[][..], Some(Problem::ParentParamMissing)),
            (&[0, 1][..], Some(Problem::ParentParamMissing)),
            (&[2][..], Some(Problem::ParentParamMissing)),
            (&[1][..], None),
            (&[0][..], None),
        ] {
            let Built { mut b, detail, .. } = built();
            let review_view = b.component("Review");
            let review = b.stack_route("review", "/review/:other/:more", &["other", "more"], review_view, Presentation::Push);
            b.stack_route_parent(review, detail, fills);
            match problem {
                Some(problem) => {
                    let m = malformed(b.finish());
                    expect(&m, Table::StackRoutes, review.0, "fills", None, problem);
                }
                None => {
                    Plan::load(b.finish(), &Provides::nothing()).unwrap();
                }
            }
        }
    }

    /// A row nested under none says nothing of filling a parent: one that
    /// does is refused at its `fills`, and with them emptied it loads.
    #[test]
    fn fills_on_a_row_nested_under_none_are_refused() {
        let Built { b, detail, .. } = built();
        let mut tables = b.finish();
        tables.stack_routes[detail.0 as usize].fills = vec![0];
        let m = malformed(tables.clone());
        expect(&m, Table::StackRoutes, detail.0, "fills", None, Problem::FillsWithoutParent);
        tables.stack_routes[detail.0 as usize].fills.clear();
        Plan::load(tables, &Provides::nothing()).unwrap();
    }

    /// A chain, a row and every row it is nested under, holds at most as
    /// many rows as the stack may hold entries: a chain of exactly that
    /// many loads, and one row more is refused at that row.
    #[test]
    fn a_chain_longer_than_the_stack_can_hold_is_refused() {
        let chained = |rows: u32| {
            let Built { mut b, home, .. } = built();
            let page = b.component("Page");
            let mut parent = home;
            let mut last = home;
            for n in 1..rows {
                last = b.stack_route(&format!("level{n}"), &format!("/level/{n}"), &[], page, Presentation::Push);
                b.stack_route_parent(last, parent, &[]);
                parent = last;
            }
            (b, last)
        };
        let (b, _) = chained(MAX_PRESENTED);
        Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let (b, last) = chained(MAX_PRESENTED + 1);
        let m = malformed(b.finish());
        expect(&m, Table::StackRoutes, last.0, "parent", None, Problem::ChainTooLong);
    }

    #[test]
    fn a_fade_row_and_a_none_row_load() {
        let Built { mut b, .. } = built();
        let faded = b.component("Faded");
        let cut = b.component("Cut");
        b.stack_route("faded", "/faded", &[], faded, Presentation::Fade);
        b.stack_route("cut", "/cut", &[], cut, Presentation::None);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let presentations: Vec<Presentation> = plan.tables().stack_routes.iter().map(|row| row.presentation).collect();
        assert_eq!(presentations, [Presentation::Push, Presentation::Sheet, Presentation::Fade, Presentation::None]);
    }

    #[test]
    fn a_path_with_the_wrong_count_is_refused() {
        let Built { mut b, nav, detail, .. } = built();
        b.action("wrong", &[], &[nav], |e| {
            e.change_router(nav, RouterOp::Push, |e| {
                e.path(detail, 0);
            });
        });
        let m = malformed(b.finish());
        expect(&m, Table::Actions, 3, "body", Some(1), Problem::WrongCount);
    }

    #[test]
    fn a_rows_fill_reads_only_its_entry() {
        let Built { mut b, .. } = built();
        let text = b.text();
        let view = b.component("Two");
        let prop = b.value_prop(view, "x", text);
        let two = b.stack_route("two", "/two/:a/:b", &["a", "b"], view, Presentation::Cover);
        b.stack_fill_value(two, prop, |e| {
            e.param(1);
        });
        let m = malformed(b.finish());
        expect(&m, Table::StackProps, 1, "value", Some(0), Problem::ReadNotAllowed);
    }

    #[test]
    fn route_parameters_and_detents_are_bounded() {
        for (count, ok) in [(MAX_ROUTE_PARAMS, true), (MAX_ROUTE_PARAMS + 1, false)] {
            let Built { mut b, .. } = built();
            let view = b.component("Many");
            let names: Vec<String> = (0..count).map(|i| format!("p{i}")).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            b.stack_route("many", "/many", &names, view, Presentation::Push);
            match Plan::load(b.finish(), &Provides::nothing()) {
                Ok(_) => assert!(ok, "{count} parameters loaded"),
                Err(LoadError::Malformed(m)) => {
                    assert!(!ok, "{m}");
                    expect(&m, Table::StackRoutes, 2, "params", None, Problem::TooLarge);
                }
                Err(other) => panic!("{other:?}"),
            }
        }
        for (count, ok) in [(MAX_DETENTS, true), (MAX_DETENTS + 1, false)] {
            let Built { mut b, .. } = built();
            let view = b.component("Tall");
            let tall = b.stack_route("tall", "/tall", &[], view, Presentation::Sheet);
            for i in 0..count {
                b.detent(tall, Detent::Percent(f64::from(10 * (i + 1))));
            }
            match Plan::load(b.finish(), &Provides::nothing()) {
                Ok(_) => assert!(ok, "{count} detents loaded"),
                Err(LoadError::Malformed(m)) => {
                    assert!(!ok, "{m}");
                    expect(&m, Table::StackRoutes, 2, "detents", None, Problem::TooLarge);
                }
                Err(other) => panic!("{other:?}"),
            }
        }
        let Built { mut b, detail, .. } = built();
        b.detent(detail, Detent::Percent(120.0));
        let m = malformed(b.finish());
        expect(&m, Table::Detents, 2, "detent", None, Problem::OutOfRange);
    }

    #[test]
    fn a_server_program_holds_no_router() {
        let mut b = Builder::new("app", "exp", 1);
        b.server_program();
        b.router("nav");
        match Plan::load(b.finish(), &Provides::nothing().on_server()) {
            Err(LoadError::Malformed(m)) => expect(&m, Table::Router, 0, "kind", None, Problem::NotOnServer),
            other => panic!("{other:?}"),
        }
    }

    /// `tables`, which the loader ends at its work limit and does not load.
    fn past_the_work_limit(tables: primer_plan::Tables) {
        let m = malformed(tables);
        assert_eq!(m.problem, Problem::TooMuchWork, "{m}");
    }

    /// Many actions share one body that does nothing and one parameter
    /// shape of many fields: what each is checked for as the router's code
    /// is made from its parameters, a unit for each, and charged, so a plan
    /// of the actions and the fields does their product's work only within
    /// the loader's budget.
    #[test]
    fn many_actions_sharing_a_large_parameter_shape_are_charged_each_parameter() {
        let Built { mut b, .. } = built();
        let number = b.number();
        let names: Vec<String> = (0..4096).map(|at| format!("p{at}")).collect();
        let params: Vec<(&str, primer_plan::TypeId)> = names.iter().map(|name| (name.as_str(), number)).collect();
        let wide = b.action("wide", &params, &[], |_| {});
        let mut tables = b.finish();
        let row = tables.actions[wide.0 as usize].clone();
        tables.actions.extend(vec![row; 4096]);
        past_the_work_limit(tables);
    }

    /// Two paths that meet with many of the router's own on the stack, and
    /// a local each leaves different, again and again: the two states are
    /// joined in one pass over each, and charged their size, so the body
    /// ends at the loader's work limit.
    #[test]
    fn paths_meeting_again_and_again_with_a_deep_stack_are_charged_both_states() {
        let Built { mut b, .. } = built();
        let (_, entry) = b.router_types();
        b.action("meet", &[("e", entry)], &[], |e| {
            let changed = e.local();
            let held = e.local();
            let end = e.label();
            for _ in 0..240 {
                e.param(0);
            }
            for _ in 0..2_000 {
                e.param(0).set_local(changed);
                e.boolean(true).jump_if_false(end);
                e.number(0.0).set_local(changed);
                e.boolean(true).jump_if_false(end);
            }
            e.place(end);
            e.list(240).set_local(held);
        });
        past_the_work_limit(b.finish());
    }

    /// A record of many entries, kept in a local, stored again and again in
    /// a slot of a shape of as many fields, and two paths that meet again
    /// and again with it on the stack: each field of the shape, and of the
    /// two records joined, is found in one pass or by halving, so both
    /// bodies end at the loader's work limit.
    #[test]
    fn records_of_many_entries_stored_and_joined_again_and_again_end_at_the_work_limit() {
        for joined in [false, true] {
            let Built { mut b, .. } = built();
            let (_, entry) = b.router_types();
            let maybe = b.optional(entry);
            let names: Vec<String> = (0..250).map(|at| format!("f{at}")).collect();
            let fields: Vec<(&str, primer_plan::TypeId)> = names.iter().map(|name| (name.as_str(), maybe)).collect();
            let shape = b.shape(&fields);
            let kept = b.slot("kept", shape, |e| {
                for _ in 0..250 {
                    e.none();
                }
                e.record(250);
            });
            b.action("again", &[("e", entry)], &[kept], |e| {
                let record = e.local();
                let other = e.local();
                let taken = e.local();
                for _ in 0..250 {
                    e.param(0).some();
                }
                e.record(250).set_local(record);
                for _ in 0..2_000 {
                    if joined {
                        let meet = e.label();
                        e.get_local(record);
                        e.boolean(true).jump_if_false(meet);
                        e.set_local(other).get_local(record);
                        e.place(meet);
                        e.set_local(taken);
                    } else {
                        e.get_local(record).store(kept);
                    }
                }
            });
            past_the_work_limit(b.finish());
        }
    }
}

mod swipe_controls {
    //! The controls a swipe presses (`swipe_controls`, `swipe_sides`): what
    //! a row may hold, and each refusal.
    use super::{expect, malformed};
    use primer_plan::{
        Arm, BindingId, Builder, ComponentId, DISABLED_KEY, Does, HandlerId, ObjectId, Plan, PressDisabled, Presentation, Problem,
        Provides, RegionId, RegionKind, Rows, StrId, SwipeControlId, SwipeDisabled, SwipeSideRow, Table, Tables,
    };

    /// What [`built`] made, by row.
    #[allow(dead_code)]
    struct Built {
        t: Tables,
        home: ComponentId,
        detail: ComponentId,
        close: ObjectId,
        other: ObjectId,
        /// The `if` above `close`, of `Detail`; an `if` of `Home`; a use of
        /// `Detail`.
        shown: RegionId,
        home_if: RegionId,
        used: RegionId,
        /// `close`'s `tap`, and a `drag` on it.
        tap: HandlerId,
        drag: HandlerId,
        /// `Detail`'s bindings: `close`'s `disabled`, `close`'s `opacity`,
        /// `other`'s `disabled`.
        disabled: BindingId,
        opacity: BindingId,
        other_disabled: BindingId,
    }

    /// A router whose sheet `detail` shows `Detail`, with two controls: row
    /// 0, `close`, on the first side of an `if` and disabled by its
    /// binding; row 1, `other`, never disabled, on no side.
    fn built() -> Built {
        let mut b = Builder::new("app", "exp", 1);
        let nav = b.router("nav");
        let home = b.component("Home");
        let detail = b.component("Detail");
        let home_root = ObjectId(0);
        let home_panel = b.object(home, "panel");
        let home_if = b.region(home, RegionKind::If, home_root, |e| {
            e.boolean(true);
        }, &[Arm::Object(home_panel)]);
        let close = b.object(detail, "close");
        let other = b.object(detail, "other");
        let noop = b.component_action(detail, "noop", &[], |_| {});
        let tap = b.on(detail, close, "tap", &[], Does::Action(noop), &[]);
        let drag = b.on(detail, close, "drag", &[], Does::Action(noop), &[]);
        let other_tap = b.on(detail, other, "tap", &[], Does::Action(noop), &[]);
        // Held by the root: an object an arm shows sits beneath that arm,
        // so it holds neither its own region nor a use.
        let detail_root = ObjectId(0);
        let shown = b.region(detail, RegionKind::If, detail_root, |e| {
            e.boolean(true);
        }, &[Arm::Object(close), Arm::Object(other)]);
        let used = b.use_of(detail, detail_root, Arm::Component(home, &[]));
        b.bind(detail, close, DISABLED_KEY, |e| {
            e.boolean(false);
        });
        b.bind(detail, close, "opacity", |e| {
            e.number(1.0);
        });
        b.bind(detail, other, DISABLED_KEY, |e| {
            e.boolean(false);
        });
        b.stack_route("home", "/", &[], home, Presentation::Push);
        let sheet = b.stack_route("detail", "/detail", &[], detail, Presentation::Sheet);
        b.swipe_control(sheet, "close");
        b.swipe_press(detail, "close", close, tap, &[(shown, 0)], PressDisabled::Bound);
        b.swipe_press(detail, "other", other, other_tap, &[], PressDisabled::Never);
        b.action("start", &[], &[nav], |e| {
            e.change_router(nav, primer_plan::RouterOp::Push, |e| {
                e.path(primer_plan::StackRouteId(0), 0);
            });
        });
        let t = b.finish();
        let binding = |object: ObjectId, key: &str| {
            let at = t.bindings.iter().position(|row| row.component == detail && row.object == object && t.string(row.key) == Some(key)).unwrap();
            BindingId(u32::try_from(at).unwrap())
        };
        let (disabled, opacity, other_disabled) = (binding(close, DISABLED_KEY), binding(close, "opacity"), binding(other, DISABLED_KEY));
        Built { t, home, detail, close, other, shown, home_if, used, tap, drag, disabled, opacity, other_disabled }
    }

    #[test]
    fn a_plans_swipe_controls_load_with_their_sides_and_binding() {
        let Built { t, disabled, shown, tap, .. } = built();
        assert_eq!(t.swipe_controls.len(), 2);
        assert_eq!(t.swipe_controls[0].disabled, SwipeDisabled::Bound(disabled), "the builder finds the `disabled` binding");
        assert_eq!(t.swipe_controls[0].handler, tap);
        assert_eq!(t.swipe_sides, [SwipeSideRow { control: SwipeControlId(0), region: shown, arm: 0 }]);
        let plan = Plan::load(t, &Provides::nothing()).unwrap();
        assert!(plan.dump().contains("swipe_control 0 "), "{}", plan.dump());
        assert!(plan.dump().contains("swipe_side 0 control=x0 "), "{}", plan.dump());
    }

    /// Each reference of a row of `swipe_controls` that names no row.
    #[test]
    fn a_control_naming_what_does_not_exist_is_refused() {
        let cases: [(&str, fn(&mut Tables)); 6] = [
            ("component", |t| t.swipe_controls[0].component = ComponentId(99)),
            ("id", |t| t.swipe_controls[0].id = StrId(9_999)),
            ("object", |t| t.swipe_controls[0].object = ObjectId(99)),
            ("handler", |t| t.swipe_controls[0].handler = HandlerId(99)),
            ("sides", |t| t.swipe_controls[0].sides = Rows::new(5, 1)),
            ("disabled", |t| t.swipe_controls[0].disabled = SwipeDisabled::Bound(BindingId(999))),
        ];
        for (field, break_it) in cases {
            let Built { mut t, .. } = built();
            break_it(&mut t);
            expect(&malformed(t), Table::SwipeControls, 0, field, None, Problem::OutOfRange);
        }
    }

    /// A press is the control's `tap`: a handler of another event, or of
    /// another object, is refused.
    #[test]
    fn a_control_whose_handler_is_not_its_tap_is_refused() {
        let Built { mut t, drag, .. } = built();
        t.swipe_controls[0].handler = drag;
        expect(&malformed(t), Table::SwipeControls, 0, "handler", None, Problem::WrongKind);
        let Built { mut t, tap, .. } = built();
        t.swipe_controls[1].handler = tap;
        expect(&malformed(t), Table::SwipeControls, 1, "handler", None, Problem::WrongKind);
    }

    #[test]
    fn a_control_whose_sides_are_anothers_is_refused() {
        let Built { mut t, .. } = built();
        t.swipe_sides[0].control = SwipeControlId(1);
        expect(&malformed(t), Table::SwipeControls, 0, "sides", None, Problem::NotOwned);
    }

    /// The binding a control's `disabled` reads is its own object's
    /// `disabled`.
    #[test]
    fn a_control_disabled_by_another_binding_is_refused() {
        let Built { mut t, other_disabled, .. } = built();
        t.swipe_controls[0].disabled = SwipeDisabled::Bound(other_disabled);
        expect(&malformed(t), Table::SwipeControls, 0, "disabled", None, Problem::NotOwned);
        let Built { mut t, opacity, .. } = built();
        t.swipe_controls[0].disabled = SwipeDisabled::Bound(opacity);
        expect(&malformed(t), Table::SwipeControls, 0, "disabled", None, Problem::WrongKind);
    }

    /// One row a pair of a component and an id: the rule reads that row.
    #[test]
    fn two_rows_for_one_pair_are_refused() {
        let Built { mut t, .. } = built();
        t.swipe_controls[1].id = t.swipe_controls[0].id;
        expect(&malformed(t), Table::SwipeControls, 1, "id", None, Problem::Duplicate);
    }

    /// Each reference of a row of `swipe_sides` that names no row, or a
    /// row it may not name.
    #[test]
    fn a_side_naming_what_does_not_exist_or_is_not_its_own_is_refused() {
        // A side outside every control's range.
        let Built { mut t, shown, .. } = built();
        t.swipe_sides.push(SwipeSideRow { control: SwipeControlId(99), region: shown, arm: 0 });
        expect(&malformed(t), Table::SwipeSides, 1, "control", None, Problem::OutOfRange);
        let Built { mut t, shown, .. } = built();
        t.swipe_sides.push(SwipeSideRow { control: SwipeControlId(0), region: shown, arm: 0 });
        expect(&malformed(t), Table::SwipeSides, 1, "control", None, Problem::NotOwned);
        let Built { mut t, .. } = built();
        t.swipe_sides[0].region = RegionId(99);
        expect(&malformed(t), Table::SwipeSides, 0, "region", None, Problem::OutOfRange);
        let Built { mut t, home_if, .. } = built();
        t.swipe_sides[0].region = home_if;
        expect(&malformed(t), Table::SwipeSides, 0, "region", None, Problem::NotOwned);
        let Built { mut t, used, .. } = built();
        t.swipe_sides[0].region = used;
        expect(&malformed(t), Table::SwipeSides, 0, "region", None, Problem::WrongKind);
        let Built { mut t, .. } = built();
        t.swipe_sides[0].arm = 2;
        expect(&malformed(t), Table::SwipeSides, 0, "arm", None, Problem::OutOfRange);
    }

    /// The table belongs to a router: a plan with `routes` holds no row.
    #[test]
    fn a_control_in_a_plan_with_no_router_is_refused() {
        let mut b = Builder::new("app", "exp", 1);
        let page = b.component("Page");
        let close = b.object(page, "close");
        let noop = b.component_action(page, "noop", &[], |_| {});
        let tap = b.on(page, close, "tap", &[], Does::Action(noop), &[]);
        b.route("page", page, Presentation::Sheet);
        b.swipe_press(page, "close", close, tap, &[], PressDisabled::Never);
        expect(&malformed(b.finish()), Table::SwipeControls, 0, "router", None, Problem::NoRouter);
    }
}

mod islands {
    //! The `input`s a phone host draws as the platform's own field
    //! (`islands`): what a row may hold, and each refusal.
    use super::{expect, malformed};
    use primer_plan::{Builder, ComponentId, IslandRow, ObjectId, Plan, Presentation, Problem, Provides, Table, Tables};

    /// A page with two fields: `name`, a text field of at most 5
    /// characters, and `secret`, a password with no `maxlength` (16383).
    fn built() -> (Tables, ComponentId, ObjectId, ObjectId) {
        let mut b = Builder::new("app", "exp", 1);
        let page = b.component("Page");
        let name = b.object(page, "name");
        let secret = b.object(page, "secret");
        b.island(page, name, 0, 5);
        b.island(page, secret, 2, 16383);
        b.route("page", page, Presentation::Push);
        (b.finish(), page, name, secret)
    }

    #[test]
    fn a_plans_islands_load_and_dump_a_line_each() {
        let (t, page, name, secret) = built();
        assert_eq!(
            t.islands,
            [
                IslandRow { component: page, object: name, control_kind: 0, appearance: 0, input_kind: 0, maxlength: 5, autofocus: false, autocomplete: 0, return_key: 0 },
                IslandRow { component: page, object: secret, control_kind: 0, appearance: 0, input_kind: 2, maxlength: 16383, autofocus: false, autocomplete: 0, return_key: 0 },
            ]
        );
        let plan = Plan::load(t, &Provides::nothing()).unwrap();
        let dump = plan.dump();
        assert!(dump.contains(&format!("island 0 component=c{} object=o{} control_kind=0 appearance=0 input_kind=0 maxlength=5\n", page.0, name.0)), "{dump}");
        assert!(dump.contains(&format!("island 1 component=c{} object=o{} control_kind=0 appearance=0 input_kind=2 maxlength=16383\n", page.0, secret.0)), "{dump}");
    }

    /// Each field of a row past what it may hold: a component or object
    /// the plan has not, control kind past 4, appearance past 1, input kind
    /// past `number` (6), no characters on an input, and non-zero input_kind
    /// or maxlength on a non-input control.
    #[test]
    fn an_island_naming_what_does_not_exist_is_refused() {
        let cases: [(&str, fn(&mut Tables)); 8] = [
            ("component", |t| t.islands[0].component = ComponentId(99)),
            ("object", |t| t.islands[0].object = ObjectId(99)),
            ("control_kind", |t| t.islands[0].control_kind = 5),
            ("appearance", |t| t.islands[0].appearance = 2),
            ("input_kind", |t| t.islands[0].input_kind = 7),
            ("maxlength", |t| t.islands[0].maxlength = 0),
            ("input_kind", |t| {
                t.islands[0].control_kind = IslandRow::CONTROL_TOGGLE;
                t.islands[0].input_kind = 1;
                t.islands[0].maxlength = 0;
            }),
            ("maxlength", |t| {
                t.islands[0].control_kind = IslandRow::CONTROL_SLIDER;
                t.islands[0].input_kind = 0;
                t.islands[0].maxlength = 5;
            }),
        ];
        for (field, break_it) in cases {
            let (mut t, ..) = built();
            break_it(&mut t);
            expect(&malformed(t), Table::Islands, 0, field, None, Problem::OutOfRange);
        }
    }

    /// One row an object: a host places one field over a box.
    #[test]
    fn two_rows_for_one_object_are_refused() {
        let (mut t, _, name, _) = built();
        t.islands[1].object = name;
        expect(&malformed(t), Table::Islands, 1, "object", None, Problem::Duplicate);
    }
}

/// The `rules` table: each rule names a field that exists and fits its
/// type; a number is finite, and a whole number of at least 1 for a text
/// or a list; one rule of each kind on a field, its least not above its
/// most; `valid` names a shape with a rule it reads, `problem` a field with
/// a rule.
mod rules {
    use super::{expect, malformed};
    use primer_plan::{Builder, Emitter, FieldId, Format, Plan, Problem, Provides, RuleKind, RuleRow, Table, Tables, TypeId};

    /// A shape `s` of a number, a boolean, a text, an optional number, a
    /// list of texts and an inner shape of one text, with these rules on
    /// `s`; and a derive `v` running `body`, handed `s` and the inner shape.
    fn with_rules(rules: &[(&str, RuleKind)], body: impl FnOnce(&mut Emitter, TypeId, TypeId)) -> Tables {
        let mut b = Builder::new("app", "rules", 1);
        let num = b.number();
        let boolean = b.boolean();
        let text = b.text();
        let maybe = b.optional(num);
        let list = b.list(text);
        let inner = b.shape(&[("line", text)]);
        let s = b.shape(&[("n", num), ("b", boolean), ("t", text), ("o", maybe), ("l", list), ("inner", inner)]);
        for (name, kind) in rules {
            b.rule(s, name, *kind);
        }
        b.derive("v", boolean, |e| body(e, s, inner));
        b.finish()
    }

    fn loads(tables: Tables) {
        Plan::load(tables, &Provides::nothing()).unwrap_or_else(|why| panic!("{why}"));
    }

    fn just_rules(rules: &[(&str, RuleKind)]) -> Tables {
        with_rules(rules, |e, _, _| {
            e.boolean(true);
        })
    }

    #[test]
    fn rules_that_fit_load() {
        loads(just_rules(&[
            ("n", RuleKind::Least(-0.0)),
            ("n", RuleKind::Most(0.5)),
            ("t", RuleKind::Required),
            ("t", RuleKind::Format(Format::Tel)),
            ("t", RuleKind::Least(1.0)),
            ("t", RuleKind::Most(1.0)),
            ("o", RuleKind::Required),
            ("o", RuleKind::Least(-3.0)),
            ("l", RuleKind::Required),
            ("l", RuleKind::Most(2.0)),
        ]));
    }

    #[test]
    fn a_rule_whose_field_does_not_exist_is_refused() {
        let mut t = just_rules(&[]);
        t.rules.push(RuleRow { field: FieldId(99), kind: RuleKind::Required });
        expect(&malformed(t), Table::Rules, 0, "field", None, Problem::OutOfRange);
    }

    #[test]
    fn a_kind_that_does_not_fit_its_field_is_refused() {
        let misfits = [
            ("n", RuleKind::Required),
            ("b", RuleKind::Required),
            ("inner", RuleKind::Required),
            ("n", RuleKind::Format(Format::Email)),
            ("o", RuleKind::Format(Format::Url)),
            ("l", RuleKind::Format(Format::Tel)),
            ("b", RuleKind::Least(1.0)),
            ("inner", RuleKind::Most(1.0)),
        ];
        for (name, kind) in misfits {
            expect(&malformed(just_rules(&[(name, kind)])), Table::Rules, 0, "kind", None, Problem::RuleMisfit);
        }
    }

    #[test]
    fn a_number_that_is_not_finite_is_refused() {
        for (name, kind) in [("n", RuleKind::Least(f64::NAN)), ("n", RuleKind::Most(f64::INFINITY)), ("t", RuleKind::Least(f64::NEG_INFINITY))] {
            expect(&malformed(just_rules(&[(name, kind)])), Table::Rules, 0, "number", None, Problem::NotFinite);
        }
    }

    #[test]
    fn a_length_or_count_that_is_not_a_whole_number_of_at_least_one_is_refused() {
        for (name, kind) in [("t", RuleKind::Least(0.0)), ("t", RuleKind::Most(1.5)), ("l", RuleKind::Most(-1.0))] {
            expect(&malformed(just_rules(&[(name, kind)])), Table::Rules, 0, "number", None, Problem::NotACount);
        }
    }

    #[test]
    fn a_least_above_its_most_is_refused_in_either_order() {
        let t = just_rules(&[("t", RuleKind::Least(3.0)), ("t", RuleKind::Most(2.0))]);
        expect(&malformed(t), Table::Rules, 1, "number", None, Problem::LeastAboveMost);
        let t = just_rules(&[("n", RuleKind::Most(2.0)), ("t", RuleKind::Required), ("n", RuleKind::Least(3.0))]);
        expect(&malformed(t), Table::Rules, 2, "number", None, Problem::LeastAboveMost);
        loads(just_rules(&[("t", RuleKind::Least(2.0)), ("t", RuleKind::Most(2.0))]));
    }

    #[test]
    fn two_rules_of_one_kind_on_one_field_are_refused() {
        let twice = [
            ("t", RuleKind::Required, RuleKind::Required),
            ("t", RuleKind::Format(Format::Email), RuleKind::Format(Format::Url)),
            ("n", RuleKind::Least(1.0), RuleKind::Least(2.0)),
            ("n", RuleKind::Most(1.0), RuleKind::Most(1.0)),
        ];
        for (name, first, second) in twice {
            let t = just_rules(&[(name, first), ("o", RuleKind::Required), (name, second)]);
            expect(&malformed(t), Table::Rules, 2, "kind", None, Problem::RuleTwice);
        }
    }

    #[test]
    fn valid_of_what_is_not_a_shape_or_has_no_rule_it_reads_is_refused() {
        let t = with_rules(&[("t", RuleKind::Required)], |e, _, _| {
            e.number(1.0).valid(TypeId(0));
        });
        expect(&malformed(t), Table::Derives, 0, "body", Some(1), Problem::WrongKind);
        let t = with_rules(&[("t", RuleKind::Required)], |e, _, _| {
            e.number(1.0).valid(TypeId(99));
        });
        expect(&malformed(t), Table::Derives, 0, "body", Some(1), Problem::OutOfRange);
        // The inner shape reads no field with a rule.
        let t = with_rules(&[("t", RuleKind::Required)], |e, _, inner| {
            e.number(1.0).valid(inner);
        });
        expect(&malformed(t), Table::Derives, 0, "body", Some(1), Problem::NoRule);
        let t = with_rules(&[], |e, s, _| {
            e.number(1.0).valid(s);
        });
        expect(&malformed(t), Table::Derives, 0, "body", Some(1), Problem::NoRule);
    }

    #[test]
    fn valid_of_a_shape_whose_only_rule_is_inward_loads() {
        let mut t = with_rules(&[], |e, s, _| {
            e.number(1.0).valid(s);
        });
        let line = t.fields.iter().position(|f| t.string(f.name) == Some("line")).unwrap();
        t.rules.push(RuleRow { field: FieldId(line as u32), kind: RuleKind::Required });
        loads(t);
    }

    #[test]
    fn problem_of_a_field_with_no_rule_is_refused() {
        let mut b = Builder::new("app", "rules", 1);
        let text = b.text();
        let maybe = b.optional(text);
        let s = b.shape(&[("a", text), ("b", text)]);
        b.rule(s, "a", RuleKind::Required);
        let (a, other) = (b.field_of(s, "a"), b.field_of(s, "b"));
        b.derive("ok", maybe, |e| {
            e.text("").problem(a);
        });
        b.derive("no_rule", maybe, |e| {
            e.text("").problem(other);
        });
        expect(&malformed(b.finish()), Table::Derives, 1, "body", Some(1), Problem::NoRule);
        let mut b = Builder::new("app", "rules", 1);
        let text = b.text();
        let maybe = b.optional(text);
        b.derive("none", maybe, |e| {
            e.text("").problem(FieldId(99));
        });
        expect(&malformed(b.finish()), Table::Derives, 0, "body", Some(1), Problem::OutOfRange);
    }

    #[test]
    fn malformed_entry_wait_reads_and_motion_triggers_are_refused() {
        use primer_plan::{EntryId, EntryWaitReadRow, MotionPartRow, MotionRow, MotionTriggerRow, ObjectId, ReadId, Rows};

        // Out-of-range wait_reads span on an entry is refused.
        let mut b = Builder::new("app", "wait", 1);
        let action = b.action("go", &[], &[], |_| {});
        b.entry(action, &[]);
        let mut t = b.finish();
        t.entries[0].wait_reads = Rows::new(0, 1);
        expect(&malformed(t), Table::Entries, 0, "wait_reads", None, Problem::OutOfRange);

        // Orphan entry_wait_reads row (not owned by any entry) is refused.
        let mut b = Builder::new("app", "wait_orphan", 1);
        let action = b.action("go", &[], &[], |_| {});
        b.entry(action, &[]);
        let mut t = b.finish();
        t.entry_wait_reads.push(EntryWaitReadRow { entry: EntryId(0), read: ReadId(0) });
        expect(&malformed(t), Table::EntryWaitReads, 0, "entry", None, Problem::NotOwned);

        // Duplicate (object, trigger) in motion_triggers is refused with Problem::Duplicate.
        let mut b = Builder::new("app", "dup_trig", 1);
        let comp = b.component("C");
        let trig_name = b.string("go");
        let mut t = b.finish();
        t.motions.push(MotionRow {
            component: comp,
            arm: None,
            parts: Rows::new(0, 1),
            definition: 0,
            targets: Rows::empty(),
            inputs: Rows::empty(),
            triggers: Rows::new(0, 2),
            has_events: false,
        });
        t.motion_parts.push(MotionPartRow { kind: 53, constants: Rows::empty() });
        t.motion_triggers.push(MotionTriggerRow { object: ObjectId(0), trigger: trig_name, part: 0 });
        t.motion_triggers.push(MotionTriggerRow { object: ObjectId(0), trigger: trig_name, part: 0 });
        expect(&malformed(t), Table::MotionTriggers, 1, "trigger", None, Problem::Duplicate);

        // Out-of-range part in motion_triggers is refused.
        let mut b = Builder::new("app", "oor_trig", 1);
        let comp = b.component("C");
        let trig_name = b.string("go");
        let mut t = b.finish();
        t.motions.push(MotionRow {
            component: comp,
            arm: None,
            parts: Rows::new(0, 1),
            definition: 0,
            targets: Rows::empty(),
            inputs: Rows::empty(),
            triggers: Rows::new(0, 1),
            has_events: false,
        });
        t.motion_parts.push(MotionPartRow { kind: 53, constants: Rows::empty() });
        t.motion_triggers.push(MotionTriggerRow { object: ObjectId(0), trigger: trig_name, part: 5 });
        expect(&malformed(t), Table::MotionTriggers, 0, "part", None, Problem::OutOfRange);
    }

    #[test]
    fn instr_haptic_validation_rules() {
        use primer_plan::{Home, ObjectId, TypeKind};

        // Allowed in root Home::Client action (with and without intensity) and child ComponentAction.
        let mut b = Builder::new("app", "haptic_ok", 1);
        let _root_act = b.action("tap", &[], &[], |e| {
            e.text("selection");
            e.haptic(false);
            e.text("medium");
            e.number(0.8);
            e.haptic(true);
        });
        let comp = b.component("Card");
        let _comp_act = b.component_action(comp, "press", &[], |e| {
            e.text("light");
            e.haptic(false);
        });
        let plan = Plan::load(b.finish(), &Provides::nothing()).expect("client and component haptics load");
        let dump = plan.tables().dump();
        assert!(dump.contains("haptic intensity"), "{dump}");
        assert!(dump.contains("\n      haptic\n") || dump.contains("haptic"), "{dump}");

        // Refused in root Home::Either action -> HomeNeedsClient.
        let mut b_either = Builder::new("app", "haptic_either", 1);
        let bad = b_either.action("bad", &[], &[], |e| {
            e.text("selection");
            e.haptic(false);
        });
        b_either.home(bad, Home::Either);
        expect(&malformed(b_either.finish()), Table::Actions, 0, "body", Some(1), Problem::HomeNeedsClient);

        // Refused in PlanKind::Server action:
        // - With Home::Client (inferred by Builder::action), the action header fails NotOnServer.
        // - With Home::Either, the body fails HomeNeedsClient (haptic always requires a client).
        let mut b_srv = Builder::new("app", "haptic_srv", 1);
        b_srv.server_program();
        let _bad_srv = b_srv.action("bad", &[], &[], |e| {
            e.text("selection");
            e.haptic(false);
        });
        let err = match Plan::load(b_srv.finish(), &Provides::nothing().on_server()) {
            Err(primer_plan::LoadError::Malformed(m)) => m,
            other => panic!("expected Malformed for server haptic, got {other:?}"),
        };
        expect(&err, Table::Actions, 0, "home", None, Problem::NotOnServer);

        let mut b_srv_either = Builder::new("app", "haptic_srv_either", 1);
        b_srv_either.server_program();
        let bad_srv_either = b_srv_either.action("bad", &[], &[], |e| {
            e.text("selection");
            e.haptic(false);
        });
        b_srv_either.home(bad_srv_either, Home::Either);
        let err_either = match Plan::load(b_srv_either.finish(), &Provides::nothing().on_server()) {
            Err(primer_plan::LoadError::Malformed(m)) => m,
            other => panic!("expected Malformed for server haptic Home::Either, got {other:?}"),
        };
        expect(&err_either, Table::Actions, 0, "body", Some(1), Problem::HomeNeedsClient);

        // Refused in a derive -> RequestNotAllowed.
        let mut b_der = Builder::new("app", "haptic_der", 1);
        let ty_bool = b_der.ty(TypeKind::Boolean);
        b_der.derive("bad", ty_bool, |e| {
            e.text("selection");
            e.haptic(false);
            e.boolean(true);
        });
        expect(&malformed(b_der.finish()), Table::Derives, 0, "body", Some(1), Problem::RequestNotAllowed);

        // Refused in a binding -> RequestNotAllowed.
        let mut b_bind = Builder::new("app", "haptic_bind", 1);
        let comp = b_bind.component("C");
        b_bind.bind(comp, ObjectId(0), "text", |e| {
            e.text("selection");
            e.haptic(false);
            e.text("ok");
        });
        expect(&malformed(b_bind.finish()), Table::Bindings, 0, "value", Some(1), Problem::RequestNotAllowed);
    }

    #[test]
    fn task_within_and_else_validation_rules() {
        use super::{Presentation, TaskSchedule};
        // Valid timed task with within + else loads and dumps within= / else=.
        let mut b = Builder::new("app", "task_within_ok", 1);
        let comp = b.component("Offer");
        let offer = b.route("offer", comp, Presentation::Push);
        let show = b.action("show_offer", &[], &[], |e| {
            e.go(offer, false);
        });
        let fallback = b.action("give_up", &[], &[], |e| {
            e.exit();
        });
        let task = b.task("evening_offer", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show);
        b.task_within(task, 5_000).task_else(task, fallback);
        let plan = Plan::load(b.finish(), &Provides::nothing()).expect("valid task within/else loads");
        let dump = plan.tables().dump();
        assert!(dump.contains("within=5000"), "{dump}");
        assert!(dump.contains("else=a1"), "{dump}");

        // within <= 0 refused with OutOfRange.
        let mut b_zero = Builder::new("app", "task_within_zero", 1);
        let c = b_zero.component("Offer");
        let r = b_zero.route("offer", c, Presentation::Push);
        let show = b_zero.action("show", &[], &[], |e| { e.go(r, false); });
        let t = b_zero.task("t", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show);
        b_zero.task_within(t, 0);
        expect(&malformed(b_zero.finish()), Table::Tasks, 0, "within", None, Problem::OutOfRange);

        // within on Schedule::Change refused with WrongKind.
        let mut b_chg = Builder::new("app", "task_within_chg", 1);
        let c = b_chg.component("Offer");
        let r = b_chg.route("offer", c, Presentation::Push);
        let show = b_chg.action("show", &[], &[], |e| { e.go(r, false); });
        let t = b_chg.task("t", |e| { e.boolean(true); }, TaskSchedule::Change, show);
        b_chg.task_within(t, 1_000);
        expect(&malformed(b_chg.finish()), Table::Tasks, 0, "within", None, Problem::WrongKind);

        // within on a phone-only task refused with WrongKind.
        let mut b_phone = Builder::new("app", "task_within_phone", 1);
        let c = b_phone.component("Offer");
        let r = b_phone.route("offer", c, Presentation::Push);
        let show = b_phone.action("show", &[], &[], |e| { e.go(r, false); });
        let t = b_phone.task("t", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show);
        b_phone.task_phone(t).task_within(t, 1_000);
        expect(&malformed(b_phone.finish()), Table::Tasks, 0, "within", None, Problem::WrongKind);

        // within on an action that does not need a client refused with WrongKind.
        let mut b_srv = Builder::new("app", "task_within_srv", 1);
        let noop = b_srv.action("noop", &[], &[], |_| {});
        let t = b_srv.task("t", |e| { e.boolean(true); }, TaskSchedule::After(1_000), noop);
        b_srv.task_within(t, 1_000);
        expect(&malformed(b_srv.finish()), Table::Tasks, 0, "within", None, Problem::WrongKind);

        // else without within refused with NoDeadline.
        let mut b_no_within = Builder::new("app", "task_else_no_within", 1);
        let c = b_no_within.component("Offer");
        let r = b_no_within.route("offer", c, Presentation::Push);
        let show = b_no_within.action("show", &[], &[], |e| { e.go(r, false); });
        let fallback = b_no_within.action("fallback", &[], &[], |_| {});
        let t = b_no_within.task("t", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show);
        b_no_within.task_else(t, fallback);
        expect(&malformed(b_no_within.finish()), Table::Tasks, 0, "else", None, Problem::NoDeadline);

        // else taking parameters refused with WrongCount.
        let mut b_params = Builder::new("app", "task_else_params", 1);
        let num = b_params.number();
        let c = b_params.component("Offer");
        let r = b_params.route("offer", c, Presentation::Push);
        let show = b_params.action("show", &[], &[], |e| { e.go(r, false); });
        let bad_else = b_params.action("bad_else", &[("x", num)], &[], |_| {});
        let t = b_params.task("t", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show);
        b_params.task_within(t, 1_000).task_else(t, bad_else);
        expect(&malformed(b_params.finish()), Table::Tasks, 0, "else", None, Problem::WrongCount);
    }

    #[test]
    fn entry_presented_loads_tracks_reads_dumps_and_refuses_non_entry() {
        use primer_plan::{Builder, DeriveId, Plan, Presentation, Problem, Provides, Read, RouterOp, StackPropId, Table, TaskSchedule};

        let mut b = Builder::new("app", "epresented", 1);
        let nav = b.router("nav");
        let bool_ty = b.boolean();
        let page = b.component("Page");
        b.value_prop(page, "presented", bool_ty);
        let home = b.stack_route("home", "/", &[], page, Presentation::Cover);
        b.stack_fill_value(home, 0, |e| {
            e.param(0).entry_presented();
        });
        let top_settled = b.derive("top_settled", bool_ty, |e| {
            let missing = e.label();
            let done = e.label();
            e.slot(nav)
                .router_top()
                .jump_if_none(missing)
                .entry_presented()
                .jump(done)
                .place(missing)
                .boolean(false)
                .place(done);
        });
        let start = b.action("start", &[], &[nav], |e| {
            e.change_router(nav, RouterOp::Push, |e| {
                e.path(home, 0);
            });
        });
        b.entry(start, &[]);
        let tables = b.finish();
        assert!(tables.dump().contains("entry_presented"), "dump must name entry_presented");
        let plan = Plan::load(tables, &Provides::nothing()).expect("EntryPresented plan loads");
        assert!(plan.stack_prop_reads(StackPropId(0)).contains(&Read::EntryPresented));
        assert!(plan.derive_reads(top_settled).contains(&Read::EntryPresented));
        assert_eq!(top_settled, DeriveId(0));

        // Refused when operand is not a `Tag::Entry`.
        let mut bad = Builder::new("app", "epresented_bad", 1);
        let _nav = bad.router("nav");
        let bool_ty = bad.boolean();
        bad.derive("bad", bool_ty, |e| {
            e.number(1.0).entry_presented();
        });
        expect(&malformed(bad.finish()), Table::Derives, 0, "body", Some(1), Problem::RouterMisused);

        // Refused in a fact derive (direct and transitive via non-fact derive).
        let mut fact_direct = Builder::new("app", "epresented_fact", 1);
        let nav = fact_direct.router("nav");
        fact_direct.derive_fact("f", |e| {
            let missing = e.label();
            let done = e.label();
            e.slot(nav)
                .router_top()
                .jump_if_none(missing)
                .entry_presented()
                .jump(done)
                .place(missing)
                .boolean(false)
                .place(done);
        });
        expect(&malformed(fact_direct.finish()), Table::Derives, 0, "body", None, Problem::ReadNotAllowed);

        let mut fact_trans = Builder::new("app", "epresented_fact_trans", 1);
        let nav = fact_trans.router("nav");
        let bool_ty = fact_trans.boolean();
        let d = fact_trans.derive("d", bool_ty, |e| {
            let missing = e.label();
            let done = e.label();
            e.slot(nav)
                .router_top()
                .jump_if_none(missing)
                .entry_presented()
                .jump(done)
                .place(missing)
                .boolean(false)
                .place(done);
        });
        fact_trans.derive_fact("f", |e| {
            e.derive(d);
        });
        expect(&malformed(fact_trans.finish()), Table::Derives, 1, "body", None, Problem::ReadNotAllowed);

        // Refused in a task `when` condition (transitive via derive) and in an entry `exit` condition.
        let mut task_trans = Builder::new("app", "epresented_task", 1);
        let nav = task_trans.router("nav");
        let bool_ty = task_trans.boolean();
        let d = task_trans.derive("d", bool_ty, |e| {
            let missing = e.label();
            let done = e.label();
            e.slot(nav)
                .router_top()
                .jump_if_none(missing)
                .entry_presented()
                .jump(done)
                .place(missing)
                .boolean(false)
                .place(done);
        });
        let noop = task_trans.action("noop", &[], &[], |_| {});
        task_trans.task("t", |e| { e.derive(d); }, TaskSchedule::Change, noop);
        expect(&malformed(task_trans.finish()), Table::Tasks, 0, "when", None, Problem::ReadNotAllowed);

        let mut exit_direct = Builder::new("app", "epresented_exit", 1);
        let nav = exit_direct.router("nav");
        let noop = exit_direct.action("noop", &[], &[], |_| {});
        exit_direct.entry(noop, &[&|e| {
            let missing = e.label();
            let done = e.label();
            e.slot(nav)
                .router_top()
                .jump_if_none(missing)
                .entry_presented()
                .jump(done)
                .place(missing)
                .boolean(false)
                .place(done);
        }]);
        expect(&malformed(exit_direct.finish()), Table::Exits, 0, "condition", None, Problem::ReadNotAllowed);
    }
}
