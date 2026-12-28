//! Tests that reach past the loader: the evaluator and the transaction run
//! on drafts that were never checked, and must still give a value, a trip or
//! a fault, never a panic.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use primer_plan::limits::MAX_EVAL_SIZE;
use primer_plan::{
    ActionId, Builder, Builtin, Code, DataId, DeriveId, Emitter, EnvField, ExternId, FieldId, Instr, Place, Plan, Provides, SlotId,
    StrId, Tables, TypeId, TypeKind, Value,
};

use crate::eval::{Budget, HeldStores, Reads, TripKind, evaluate};
use crate::state::start;
use crate::transaction::run;
use crate::{FaultCode, State, run_action};

/// xorshift64, seeded by hand so every run sees the same cases.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

const NUMBERS: [f64; 9] = [0.0, -0.0, 1.0, -1.0, 2.5, f64::MAX, f64::MIN, f64::NAN, f64::INFINITY];
const WHOLE: [i64; 6] = [0, 1, -1, 1_000, i64::MAX, i64::MIN];

/// Any instruction, with operands drawn mostly near the tables' sizes so
/// some resolve and some do not.
fn any_instr(rng: &mut Rng, len: u32) -> Instr {
    let small = |rng: &mut Rng, n: u64| rng.below(n) as u16;
    match rng.below(49) {
        0 => Instr::Number(rng.pick(&NUMBERS)),
        1 => Instr::Bool(rng.chance(50)),
        2 => Instr::Text(StrId(rng.below(8) as u32)),
        3 => Instr::None,
        4 => Instr::Duration(rng.pick(&WHOLE)),
        5 => Instr::Moment(rng.pick(&WHOLE)),
        6 => Instr::Const(DataId(rng.below(4) as u32)),
        7 => Instr::Text(StrId(rng.below(8) as u32)),
        8 => Instr::Some,
        9 => Instr::Record(small(rng, 4)),
        10 => Instr::List(small(rng, 4)),
        11 => Instr::Slot(SlotId(rng.below(4) as u32)),
        12 => Instr::Derive(DeriveId(rng.below(3) as u32)),
        13 => Instr::Param(small(rng, 3)),
        14 => Instr::Local(small(rng, 4)),
        15 => Instr::SetLocal(small(rng, 4)),
        16 => Instr::Field(small(rng, 3)),
        17 => Instr::Item,
        18 => Instr::Add,
        19 => Instr::Subtract,
        20 => Instr::Multiply,
        21 => Instr::Divide,
        22 => Instr::Remainder,
        23 => Instr::Negate,
        24 => Instr::Equal,
        25 => Instr::NotEqual,
        26 => Instr::Less,
        27 => Instr::LessOrEqual,
        28 => Instr::Greater,
        29 => Instr::GreaterOrEqual,
        30 => Instr::Not,
        31 => Instr::Concat,
        32 => Instr::Jump(rng.below(u64::from(len) + 2) as u32),
        33 => Instr::JumpIfFalse(rng.below(u64::from(len) + 2) as u32),
        34 => Instr::JumpIfNone(rng.below(u64::from(len) + 2) as u32),
        35 => Instr::Unwrap,
        36 | 37 => Instr::Return,
        38 => Instr::Map {
            item: small(rng, 4),
            len: rng.below(6) as u32,
        },
        39 => Instr::Filter {
            item: small(rng, 4),
            len: rng.below(6) as u32,
        },
        40 => Instr::EndRegion,
        41 => Instr::Call(small(rng, 4)),
        42 | 43 => Instr::StoreSlot(SlotId(rng.below(4) as u32)),
        44 | 45 => Instr::Send(ExternId(rng.below(3) as u32)),
        46 => Instr::Env(rng.pick(&EnvField::ALL)),
        47 => Instr::Valid(TypeId(rng.below(10) as u32)),
        48 => Instr::Problem(FieldId(rng.below(4) as u32)),
        _ => Instr::Number(1.0),
    }
}

/// Which body a shaped instruction is for, and so what it may read and
/// store: derive `row` reads derives before it; an action reads its
/// parameters and stores its declared writes.
#[derive(Clone)]
enum Owner {
    Derive(u32),
    Action { params: u16, writes: Vec<SlotId> },
}

/// An instruction that pops no more than `depth` and whose operands resolve
/// for `owner`, so a body made of these loads and the run itself is
/// exercised. Kinds are not tracked: operands of the wrong kind are the
/// evaluator's to trip on.
fn shaped_instr(rng: &mut Rng, depth: u32, owner: &Owner) -> Instr {
    loop {
        let instr = match rng.below(12) {
            0 => Instr::Number(rng.pick(&NUMBERS[..7])),
            1 => Instr::Text(StrId(rng.below(5) as u32)),
            2 => Instr::Const(DataId(rng.below(3) as u32)),
            3 => Instr::Slot(SlotId(rng.below(3) as u32)),
            4 => match owner {
                Owner::Derive(row) if *row > 0 => Instr::Derive(DeriveId(rng.below(u64::from(*row)) as u32)),
                Owner::Derive(_) => continue,
                Owner::Action { .. } => Instr::Derive(DeriveId(rng.below(2) as u32)),
            },
            5 => match owner {
                Owner::Action { params, .. } if *params > 0 => Instr::Param(rng.below(u64::from(*params)) as u16),
                _ => continue,
            },
            6 => match owner {
                Owner::Action { writes, .. } if !writes.is_empty() && rng.chance(30) => {
                    Instr::StoreSlot(rng.pick(writes))
                }
                _ => continue,
            },
            7 => Instr::Call(rng.below(2) as u16),
            8 => Instr::Text(StrId(rng.below(5) as u32)),
            _ => {
                let instr = any_instr(rng, 0);
                let safe = matches!(
                    instr,
                    Instr::Bool(_)
                        | Instr::None
                        | Instr::Duration(_)
                        | Instr::Moment(_)
                        | Instr::Some
                        | Instr::Record(_)
                        | Instr::List(_)
                        | Instr::Local(_)
                        | Instr::SetLocal(_)
                        | Instr::Field(_)
                        | Instr::Item
                        | Instr::Add
                        | Instr::Subtract
                        | Instr::Multiply
                        | Instr::Divide
                        | Instr::Remainder
                        | Instr::Negate
                        | Instr::Equal
                        | Instr::NotEqual
                        | Instr::Less
                        | Instr::LessOrEqual
                        | Instr::Greater
                        | Instr::GreaterOrEqual
                        | Instr::Not
                        | Instr::Concat
                        | Instr::Unwrap
                );
                if !safe {
                    continue;
                }
                instr
            }
        };
        match instr.stack_effect() {
            Some((pops, _)) if pops <= depth => return instr,
            _ => {}
        }
    }
}

/// A body of `shaped_instr`, sometimes with an identity map region, ending
/// with exactly one value and `return`.
fn shaped_body(rng: &mut Rng, owner: &Owner) -> (Vec<Instr>, u16) {
    let len = rng.below(10) as u32;
    let mut code = Vec::new();
    // An action often starts by storing its first parameter, which has its
    // first write's type, so some actions land.
    if let Owner::Action { params, writes } = owner {
        if *params > 0 && !writes.is_empty() && rng.chance(70) {
            code.extend([Instr::Param(0), Instr::StoreSlot(writes[0])]);
        }
    }
    let mut depth: u32 = 0;
    for _ in 0..len {
        if depth >= 1 && rng.chance(8) {
            code.extend([Instr::Map { item: 0, len: 2 }, Instr::Local(0), Instr::EndRegion]);
            continue;
        }
        let instr = shaped_instr(rng, depth, owner);
        let (pops, pushes) = instr.stack_effect().unwrap();
        depth = depth - pops + pushes;
        code.push(instr);
    }
    while depth > 1 {
        code.push(Instr::SetLocal(3));
        depth -= 1;
    }
    if depth == 0 {
        code.push(Instr::Number(0.0));
    }
    code.push(Instr::Return);
    (code, 4)
}

fn random_body(rng: &mut Rng) -> (Vec<Instr>, u16) {
    let len = rng.below(16) as u32;
    let code = (0..len).map(|_| any_instr(rng, len)).collect();
    (code, rng.below(5) as u16)
}

fn any_value(rng: &mut Rng, depth: u32) -> Value {
    match rng.below(if depth > 2 { 6 } else { 9 }) {
        0 => Value::number(rng.pick(&NUMBERS)).unwrap_or(Value::None),
        1 => Value::Bool(rng.chance(50)),
        2 => Value::text(["", "a", "That didn't go through"][rng.below(3) as usize]),
        3 => Value::None,
        4 => Value::Duration(rng.pick(&WHOLE)),
        5 => Value::Moment(rng.pick(&WHOLE)),
        6 => Value::some(any_value(rng, depth + 1)),
        7 => Value::List((0..rng.below(4)).map(|_| any_value(rng, depth + 1)).collect()),
        _ => Value::Record((0..rng.below(3)).map(|_| any_value(rng, depth + 1)).collect()),
    }
}

/// A draft with three slots, two derives and two actions, every body drawn
/// at random: shaped (likely to load) or anything at all.
fn random_tables(rng: &mut Rng) -> Tables {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let boolean = b.boolean();
    let list = b.list(num);
    let maybe = b.optional(num);
    b.text();
    b.duration();
    b.enumeration(&["annual", "monthly"]);
    b.constant(Value::number(2.0).unwrap());
    b.constant(Value::List(vec![Value::number(1.0).unwrap(), Value::number(2.0).unwrap()]));
    b.constant(Value::text("Hi"));
    let a = b.slot("a", num, |e| {
        e.number(1.0);
    });
    let flag = b.slot("flag", boolean, |e| {
        e.boolean(false);
    });
    let items = b.slot("items", list, |e| {
        e.number(1.0).number(2.0).list(2);
    });
    b.derive("d0", num, |e| {
        e.number(0.0);
    });
    b.derive("d1", maybe, |e| {
        e.none();
    });
    b.action("x", &[("n", num)], &[a, flag], |_| {});
    b.action("y", &[("items", list), ("on", boolean)], &[items], |_| {});
    // Told sends for the send instruction, one on each side; a drawn `send`
    // may also name one past the table.
    b.declare_told("pay", &[("amount", num)], Place::Client);
    b.declare_told("seen", &[("n", num)], Place::Server);

    let mut tables = b.finish();
    // Point bodies at fresh random ones appended to the code pool. A shaped
    // plan replaces every derive and action body with one likely to load;
    // any other plan replaces each body, starting values included, with
    // anything at all.
    let shaped = rng.chance(60);
    let place = |tables: &mut Tables, (code, locals): (Vec<Instr>, u16)| {
        let start = tables.code.len() as u32;
        let len = code.len() as u32;
        tables.code.extend(code);
        Code { start, len, locals }
    };
    if !shaped {
        for i in 0..tables.slots.len() {
            if rng.chance(30) {
                let body = random_body(rng);
                tables.slots[i].start = place(&mut tables, body);
            }
        }
    }
    for i in 0..tables.derives.len() {
        if shaped && rng.chance(70) {
            continue;
        }
        let body = if shaped { shaped_body(rng, &Owner::Derive(i as u32)) } else { random_body(rng) };
        tables.derives[i].body = place(&mut tables, body);
    }
    for i in 0..tables.actions.len() {
        let action = ActionId(i as u32);
        let owner = Owner::Action {
            params: tables.params(action).map_or(0, |p| p.len() as u16),
            writes: tables
                .writes_of(action)
                .map(|writes| writes.iter().map(|write| write.slot).collect())
                .unwrap_or_default(),
        };
        let body = if shaped { shaped_body(rng, &owner) } else { random_body(rng) };
        tables.actions[i].body = place(&mut tables, body);
    }
    tables
}

/// A value of type `ty` when the tables say what it is, else anything.
fn value_of_type(rng: &mut Rng, tables: &Tables, ty: TypeId) -> Value {
    match tables.type_kind(ty) {
        Some(TypeKind::Number) => Value::number(rng.pick(&NUMBERS[..7])).unwrap(),
        Some(TypeKind::Boolean) => Value::Bool(rng.chance(50)),
        Some(TypeKind::List(item)) => {
            let item = *item;
            Value::List((0..rng.below(4)).map(|_| value_of_type(rng, tables, item)).collect())
        }
        _ => any_value(rng, 0),
    }
}

/// Arguments for an action: usually ones that fit its parameters,
/// sometimes anything, sometimes one too many.
fn random_args(rng: &mut Rng, tables: &Tables, action: ActionId) -> Vec<Value> {
    let params = tables.params(action).unwrap_or_default();
    let mut args: Vec<Value> = params
        .iter()
        .map(|field| if rng.chance(85) { value_of_type(rng, tables, field.ty) } else { any_value(rng, 0) })
        .collect();
    if rng.chance(5) {
        args.push(any_value(rng, 0));
    }
    args
}

#[test]
fn random_plans_load_or_are_refused_and_run_without_panicking() {
    let mut loaded = 0;
    let mut ran = 0;
    for seed in 1..=400u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let tables = random_tables(&mut rng);

        // Through the loader: it loads or it is refused.
        if let Ok(plan) = Plan::load(tables.clone(), &Provides::nothing()) {
            loaded += 1;
            if let Ok(mut state) = State::new(&plan) {
                for action in 0..plan.tables().actions.len() as u32 {
                    let before = state.clone();
                    let args = random_args(&mut rng, plan.tables(), ActionId(action));
                    match run_action(&plan, &mut state, ActionId(action), args) {
                        Ok(_) => ran += 1,
                        Err(fault) => {
                            assert_eq!(fault.code, FaultCode::ActionCheck);
                            assert_eq!(state, before, "a fault changed the state (seed {seed})");
                        }
                    }
                }
            }
        }

        // Past the loader: every body evaluated directly gives a value or a
        // trip, and the transaction gives an outcome or a fault.
        let slots: Vec<Value> = (0..3).map(|_| any_value(&mut rng, 0)).collect();
        let derives: Vec<Value> = (0..2).map(|_| any_value(&mut rng, 0)).collect();
        let params: Vec<Value> = (0..2).map(|_| any_value(&mut rng, 0)).collect();
        let reads = Reads {
            slots: &slots,
            derives: &derives,
            params: &params,
            ..Reads::NOTHING
        };
        let codes: Vec<Code> = tables
            .slots
            .iter()
            .map(|s| s.start)
            .chain(tables.derives.iter().map(|d| d.body))
            .chain(tables.actions.iter().map(|a| a.body))
            .collect();
        for code in codes {
            let mut held = HeldStores::default();
            let _ = evaluate(&tables, code, &reads, Some(&mut held), &mut Budget::new());
            let _ = evaluate(&tables, code, &reads, None, &mut Budget::new());
        }
        if let Ok(mut state) = start(&tables, tables.name()) {
            for action in 0..3u32 {
                let before = state.clone();
                let args = random_args(&mut rng, &tables, ActionId(action));
                if run(&tables, tables.name(), &[], &mut state, ActionId(action), args).is_err() {
                    assert_eq!(state, before, "a fault changed the state (seed {seed})");
                }
            }
        }
    }
    // The shaped bodies are there so the run is exercised, not only the
    // loader's refusals.
    assert!(loaded > 20, "only {loaded} random plans loaded");
    assert!(ran > 10, "only {ran} random actions ran");
}

/// A body made only of these instructions, run with no loader.
fn run_raw(code: Vec<Instr>, locals: u16) -> Result<Value, TripKind> {
    let mut b = Builder::new("app", "exp", 1);
    let body = b.body(|e| {
        for instr in code {
            e.raw(instr);
        }
    });
    let tables = b.finish();
    evaluate(&tables, Code { locals, ..body }, &Reads::NOTHING, None, &mut Budget::new())
        .map(|out| out.value)
        .map_err(|trip| trip.kind)
}

#[test]
fn the_evaluator_checks_what_the_loader_would_have() {
    use Instr::*;
    assert_eq!(run_raw(vec![Number(1.0)], 0), Err(TripKind::BadEnd));
    assert_eq!(run_raw(vec![Add, Return], 0), Err(TripKind::StackUnderflow));
    assert_eq!(run_raw(vec![Number(f64::NAN), Return], 0), Err(TripKind::NotFinite));
    assert_eq!(run_raw(vec![Jump(0), Return], 0), Err(TripKind::BadJump));
    assert_eq!(run_raw(vec![Slot(SlotId(0)), Return], 0), Err(TripKind::BadIndex { table: "slots" }));
    assert_eq!(run_raw(vec![Local(0), Return], 1), Err(TripKind::LocalUnset));
    assert_eq!(run_raw(vec![Local(3), Return], 1), Err(TripKind::BadIndex { table: "locals" }));
    assert_eq!(run_raw(vec![Number(1.0), StoreSlot(SlotId(0)), None, Return], 0), Err(TripKind::StoreNotAllowed));
    assert_eq!(run_raw(vec![Number(1.0), EndRegion], 0), Err(TripKind::BadEnd));
    assert_eq!(
        run_raw(vec![Bool(true), Number(1.0), Add, Return], 0),
        Err(TripKind::WrongKind { expected: "number, duration or moment", found: "boolean" })
    );
    assert_eq!(run_raw(vec![Number(2.0), Number(3.0), Add, Return], 0), Ok(Value::number(5.0).unwrap()));
}

#[test]
fn the_stack_and_values_are_bounded() {
    use Instr::*;
    let mut deep = vec![Number(1.0); 300];
    deep.push(Return);
    assert_eq!(run_raw(deep, 0), Err(TripKind::StackOverflow));

    // A value nested past the depth limit.
    let mut nested = vec![None];
    nested.extend(std::iter::repeat_n(Some, 40));
    nested.push(Return);
    assert_eq!(run_raw(nested, 0), Err(TripKind::ValueLimit));

    // Text doubled until it is past the size limit.
    let mut b = Builder::new("app", "exp", 1);
    let text = b.string(&"x".repeat(1024));
    let mut code = vec![Text(text)];
    for _ in 0..8 {
        code.extend([SetLocal(0), Local(0), Local(0), Concat]);
    }
    code.push(Return);
    let body = b.body(|e| {
        for instr in code {
            e.raw(instr);
        }
    });
    let tables = b.finish();
    let result = evaluate(&tables, Code { locals: 1, ..body }, &Reads::NOTHING, Option::None, &mut Budget::new());
    assert_eq!(result.map(|out| out.value).map_err(|trip| trip.kind), Err(TripKind::ValueLimit));
}

/// `levels` maps, one inside the other, each over the list in local 0 and
/// each giving the length of the list its inner map made.
fn nest(e: &mut Emitter, levels: u32) {
    if levels == 0 {
        e.get_local(1);
        return;
    }
    e.get_local(0);
    e.map(1, |e| nest(e, levels - 1));
    e.call(Builtin::Length);
}

#[test]
fn nested_maps_are_bounded_in_steps() {
    // A list of 200 items mapped six deep is 200^6 passes, each value small.
    // The plan is well formed and loads; the step limit stops it.
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    b.derive("huge", num, |e| {
        let list = e.local();
        let item = e.local();
        assert_eq!((list, item), (0, 1));
        for _ in 0..200 {
            e.number(1.0);
        }
        e.list(200).set_local(list);
        nest(e, 6);
    });
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let fault = State::new(&plan).unwrap_err();
    assert_eq!(fault.trip.unwrap().kind, TripKind::StepLimit);
}

#[test]
fn the_commit_refuses_a_store_the_loader_would_have() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let a = b.slot("a", num, |e| {
        e.number(1.0);
    });
    let c = b.slot("c", num, |e| {
        e.number(2.0);
    });
    let sneaky = b.action("sneaky", &[], &[a], |e| {
        e.number(3.0).store(c);
    });
    let tables = b.finish();
    assert!(Plan::load(tables.clone(), &Provides::nothing()).is_err());

    let mut state = start(&tables, tables.name()).unwrap();
    let before = state.clone();
    let fault = run(&tables, tables.name(), &[], &mut state, sneaky, vec![]).unwrap_err();
    assert_eq!(fault.trip.unwrap().kind, TripKind::NotInWrites(c));
    assert_eq!(state, before);
}

#[test]
fn a_derive_reading_a_later_derive_trips_rather_than_reading_stale_values() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    b.derive("first", num, |e| {
        e.derive(DeriveId(1));
    });
    b.derive("second", num, |e| {
        e.number(2.0);
    });
    let tables = b.finish();
    let fault = start(&tables, tables.name()).unwrap_err();
    assert_eq!(fault.trip.unwrap().kind, TripKind::BadIndex { table: "derives" });
}

/// A body that pushes the text `text` into local 0, then runs `code`, run
/// with no loader.
fn run_with_text(text: &str, code: &[Instr]) -> Result<Value, TripKind> {
    let mut b = Builder::new("app", "exp", 1);
    let id = b.string(text);
    let body = b.body(|e| {
        e.raw(Instr::Text(id));
        for instr in code {
            e.raw(*instr);
        }
    });
    let tables = b.finish();
    evaluate(&tables, Code { locals: 1, ..body }, &Reads::NOTHING, Option::None, &mut Budget::new())
        .map(|out| out.value)
        .map_err(|trip| trip.kind)
}

#[test]
fn every_text_the_machine_makes_passes_the_one_size_rule() {
    use Instr::*;
    // A text of 65,535 bytes is a value of size 65,536, the largest there
    // is; one byte more is past it, whether pushed or made by `concat`.
    assert!(run_with_text(&"x".repeat(65_535), &[Return]).is_ok());
    assert_eq!(run_with_text(&"x".repeat(65_536), &[Return]), Err(TripKind::ValueLimit));
    let half = "x".repeat(32_768);
    assert_eq!(
        run_with_text(&half, &[SetLocal(0), Local(0), Local(0), Concat, Return]),
        Err(TripKind::ValueLimit)
    );
    let less = "x".repeat(32_767);
    assert!(run_with_text(&less, &[SetLocal(0), Local(0), Local(0), Concat, Return]).is_ok());
}

/// The text `number_text` makes is measured as `concat`'s is: the longest
/// a number makes (327 bytes, for `-5e-324`) joined to a text that leaves
/// room for it exactly is the largest value there is; one byte more is past
/// it, and the join trips, not the number's text.
#[test]
fn a_numbers_text_passes_the_one_size_rule() {
    use Instr::*;
    let call = Call(Builtin::NumberText.number());
    let longest = Number(-5e-324);
    let joined = run_with_text(&"x".repeat(65_535 - 327), &[longest, call, Concat, Return]);
    match &joined {
        Ok(Value::Text(text)) => {
            assert_eq!(text.len(), 65_535);
            assert!(text.ends_with(&format!("-0.{}5", "0".repeat(323))));
        }
        other => panic!("expected a text, found {other:?}"),
    }
    assert_eq!(
        run_with_text(&"x".repeat(65_535 - 326), &[longest, call, Concat, Return]),
        Err(TripKind::ValueLimit)
    );
    // On its own, the number's text is a value like any other text.
    let alone = run_with_text("", &[SetLocal(0), longest, call, Return]);
    assert_eq!(alone.map(|value| value.size()), Ok(Option::Some(328)));
    // Only a number is made text.
    assert!(matches!(run_with_text("3", &[call, Return]), Err(TripKind::WrongKind { .. })));
}

#[test]
fn the_values_one_evaluation_holds_at_once_are_bounded() {
    use Instr::*;
    // Each copy is inside the size rule; enough of them on the stack at
    // once are past the evaluation's total.
    let copies = MAX_EVAL_SIZE / 60_001 + 1;
    let mut code = vec![SetLocal(0)];
    code.extend(std::iter::repeat_n(Local(0), copies as usize));
    code.extend(std::iter::repeat_n(Equal, copies.saturating_sub(1) as usize));
    code.push(Return);
    assert_eq!(run_with_text(&"x".repeat(60_000), &code), Err(TripKind::MemoryLimit));
}

/// Admission at its budget and one short of it: a plan with an entry's
/// `if`, a goal, a slot, and two routes to a component with a prop and a
/// binding is admitted on exactly the work it takes, and refused on one unit
/// less, at its last route, for admission's work.
#[test]
fn admission_passes_at_its_budget_and_is_refused_one_unit_short() {
    use primer_plan::{LoadError, Presentation, Problem, Table};

    let mut b = Builder::new("app", "admit", 1);
    let num = b.number();
    let boolean = b.boolean();
    let vip = b.fact("vip", boolean, Value::Bool(false));
    let count = b.slot("count", num, |e| {
        e.number(3.0);
    });
    let card = b.component("Card");
    let total = b.value_prop(card, "total", num);
    let heading = b.object(card, "heading");
    b.bind(card, heading, "text", |e| {
        e.prop(0);
    });
    let first = b.route("first", card, Presentation::Push);
    let second = b.route("second", card, Presentation::Push);
    for route in [first, second] {
        b.fill_value(route, total, |e| {
            e.slot(count).number(1.0).add();
        });
    }
    let open = b.action("open", &[], &[], |e| {
        e.go(first, false);
    });
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go").entry_if(entry, |e| {
        e.fact(vip).not();
    });
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let work = crate::record::admit_plan(&plan, u32::MAX).unwrap();
    assert!(work > 0);
    assert_eq!(crate::record::admit_plan(&plan, work).unwrap(), work);
    match crate::record::admit_plan(&plan, work - 1) {
        Err(LoadError::Malformed(m)) => assert_eq!(
            (m.table, m.row, m.field, m.problem),
            (Table::Routes, 1, "admission", Problem::TooMuchWork),
            "{m}"
        ),
        other => panic!("expected a refusal, got {other:?}"),
    }
    // With nothing: refused at the first part, for admission's work.
    match crate::record::admit_plan(&plan, 0) {
        Err(LoadError::Malformed(m)) => assert_eq!(
            (m.table, m.row, m.field, m.problem),
            (Table::Header, 0, "admission", Problem::TooMuchWork),
            "{m}"
        ),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// `Top` with a `tap` handler and a `ping` engine event, each doing an own
/// action of `count` number parameters with `count` arguments, the first of
/// which unwraps `none`.
fn arguments_plan(count: u32) -> Plan {
    let mut b = Builder::new("app", "arguments", 1);
    let num = b.number();
    let top = b.component("Top");
    let names: Vec<String> = (0..count).map(|i| format!("p{i}")).collect();
    let params: Vec<(&str, TypeId)> = names.iter().map(|name| (name.as_str(), num)).collect();
    let take = b.component_action(top, "take", &params, |_| {});
    let button = b.object(top, "button");
    let trips = |e: &mut Emitter| {
        e.none().unwrap();
    };
    let one = |e: &mut Emitter| {
        e.number(1.0);
    };
    let mut bodies: Vec<&dyn Fn(&mut Emitter)> = vec![&trips];
    for _ in 1..count {
        bodies.push(&one);
    }
    b.on(top, button, "tap", &[], primer_plan::Does::Action(take), &bodies);
    b.engine_event(top, button, "ping", &[], primer_plan::Does::Action(take), &bodies);
    let screen = b.route("top", top, primer_plan::Presentation::Sheet);
    let start = b.action("start", &[], &[], |e| {
        e.go(screen, false);
    });
    b.entry(start, &[]);
    crate::load_plan(b.finish(), &Provides::nothing()).unwrap()
}

/// What a `scene` reaches when its first argument trips: the fault is that
/// argument's, and the work charged is the same at one argument and at
/// `MAX_ARGUMENTS`, for a handler and for an engine event.
#[test]
fn a_first_argument_that_trips_costs_the_same_whatever_follows_it() {
    use crate::{Body, Heard};
    use primer_plan::limits::MAX_ARGUMENTS;
    let state = crate::ComponentView {
        slots: vec![],
        props: vec![],
        item: None,
        written: vec![],
        inputs: vec![],
        showing: vec![],
        made: vec![],
        made_with: None,
        exit_defs: vec![],
        follow_defs: vec![],
        shared_defs: vec![],
        follow_motions: vec![],
        motion_defs: vec![],
        live_motions: vec![],
        carry_easing: None,
        carry_defs: None,
        fresh: false,
    };
    let heard = [
        (Heard::Handler(primer_plan::HandlerId(0)), Body::Argument(primer_plan::ArgumentId(0))),
        (Heard::Engine(primer_plan::EngineEventId(0)), Body::EventArgument(primer_plan::EventArgumentId(0))),
    ];
    for (heard, body) in heard {
        let used: Vec<u32> = [1, MAX_ARGUMENTS]
            .into_iter()
            .map(|count| {
                let plan = arguments_plan(count);
                let held = crate::view::Held {
                    route: crate::record::OnStack {
                        shown: crate::record::Shown::Route(primer_plan::RouteId(0)),
                        instance: crate::event::Instance(0),
                    },
                    top: &state,
                    nested: &[],
                    environment: None,
                    settled_presentations: &[],
                };
                let mut budget = Budget::new();
                let before = budget.left();
                let reached = crate::view::reach(&plan, &held, None, heard, &[], &mut budget);
                let fault = reached.err().unwrap();
                assert_eq!(fault.body, Some(body), "{count} {heard:?}");
                before - budget.left()
            })
            .collect();
        assert_eq!(used[0], used[1], "{heard:?}");
    }
}

/// An action that assigns `none` to a mutation holding a landed value and
/// a failure, run on every budget up to the one it needs: whichever charge
/// runs out, the transaction faults with the mutations as they were. One
/// of those budgets runs out right after the mutations are previewed.
#[test]
fn a_transaction_out_of_budget_after_its_preview_leaves_the_mutations() {
    use crate::eval::Room;
    use crate::transaction::{Args, Transaction, transact};
    use crate::{Failure, FailureCode, Side};

    let mut b = Builder::new("app", "forget", 1);
    let text = b.text();
    let user = b.shape(&[("name", text)]);
    let save = b.declare_answered("save", &[("name", text)], Place::Server, user);
    let saved = b.mutation("saved", user, primer_plan::Mode::Newest, None);
    let forget = b.action("forget", &[], &[], |e| {
        e.clear_mutation(saved);
    });
    let _ = save;
    b.entry(forget, &[]);
    let provides = Provides::nothing().performing([("save", Place::Server)]);
    let plan = Plan::load(b.finish(), &provides).unwrap();
    let t = plan.tables();

    let mut landed = start(t, t.name()).unwrap();
    landed.mutations[0].value = Some(Value::Record(vec![Value::text("Ada")]));
    landed.mutations[0].failure = Some(Failure {
        code: FailureCode::Refused,
        reason: "taken".into(),
        message: "That name is taken.".into(),
    });
    let mut faulted = 0;
    let mut committed = false;
    for steps in 0..100_000u32 {
        let mut state = landed.clone();
        let transaction = Transaction {
            action: forget,
            args: Args::Values(vec![]),
            depth: 0,
            room: Room::default(),
            entry: None,
            env: None,
            side: Side::Client,
            kept: &[],
            saved: None,
        };
        match transact(t, t.name(), &mut state, transaction, &mut Budget::with(steps)) {
            Err(_) => {
                assert_eq!(state, landed, "a fault changed the mutations on a budget of {steps}");
                faulted += 1;
            }
            Ok(_) => {
                // The preview is put back; the step applies the requests.
                assert_eq!(state.mutations, landed.mutations);
                committed = true;
                break;
            }
        }
    }
    assert!(committed && faulted > 0, "{faulted} {committed}");
}

/// On the server, a transaction that leaves the router with an entry it did
/// not have (a `push`, a `replace`, an `open` of a place not up) trips
/// "needs a client" and lands nothing, as a `go` does there;
/// one that only takes entries away (a `back` or an `empty`) commits. On a
/// client both commit.
#[test]
fn a_server_transaction_that_grows_the_router_trips_and_one_that_backs_does_not() {
    use crate::eval::Room;
    use crate::transaction::{Args, Transaction, transact};
    use crate::Side;
    use primer_plan::{Presentation, RouterOp};

    let mut b = Builder::new("app", "server_router", 1);
    let page = b.component("Page");
    let nav = b.router("nav");
    let home = b.stack_route("home", "/", &[], page, Presentation::Push);
    let push = b.action("push", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(home, 0);
        });
    });
    let back = b.action("back", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Back, |_| {});
    });
    let empty = b.action("empty", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Empty, |_| {});
    });
    let replace = b.action("replace", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Replace, |e| {
            e.path(home, 0);
        });
    });
    let open = b.action("open", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Open, |e| {
            e.path(home, 0);
        });
    });
    b.entry(push, &[]);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let t = plan.tables();
    let new = start(t, t.name()).unwrap();
    // A state whose stack holds one entry, as a client's push leaves it.
    let mut shown = new.clone();
    let pushed = transact(t, t.name(), &mut shown, transaction(push, Side::Client), &mut Budget::new());
    assert!(pushed.is_ok());

    fn transaction(action: ActionId, side: Side) -> Transaction<'static> {
        Transaction {
            action,
            args: Args::Values(vec![]),
            depth: 0,
            room: Room::default(),
            entry: None,
            env: None,
            side,
            kept: &[],
            saved: None,
        }
    }

    let mut state = new.clone();
    let Err(fault) = transact(t, t.name(), &mut state, transaction(push, Side::Server), &mut Budget::new()) else {
        panic!("a push committed on the server");
    };
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.map(|trip| trip.kind), Some(TripKind::NeedsClient));
    assert_eq!(state, new, "a tripped transaction lands nothing");

    // A replace takes the top away and brings a new entry: it trips too.
    let mut state = shown.clone();
    let Err(fault) = transact(t, t.name(), &mut state, transaction(replace, Side::Server), &mut Budget::new()) else {
        panic!("a replace committed on the server");
    };
    assert_eq!(fault.trip.map(|trip| trip.kind), Some(TripKind::NeedsClient));
    assert_eq!(state, shown, "a tripped transaction lands nothing");

    // An open that would bring a new entry trips; one of the place already
    // up is the same stack and commits.
    let mut state = new.clone();
    let Err(fault) = transact(t, t.name(), &mut state, transaction(open, Side::Server), &mut Budget::new()) else {
        panic!("an open committed on the server");
    };
    assert_eq!(fault.trip.map(|trip| trip.kind), Some(TripKind::NeedsClient));
    assert_eq!(state, new, "a tripped transaction lands nothing");
    let mut state = shown.clone();
    assert!(transact(t, t.name(), &mut state, transaction(open, Side::Server), &mut Budget::new()).is_ok());
    assert_eq!(state, shown);

    let mut state = shown.clone();
    assert!(transact(t, t.name(), &mut state, transaction(back, Side::Server), &mut Budget::new()).is_ok());
    assert_eq!(state.slots()[nav.0 as usize], Value::Record(vec![Value::List(vec![]), Value::number(2.0).unwrap()]));

    // An empty takes every entry away and keeps the next id: it commits.
    let mut state = shown.clone();
    assert!(transact(t, t.name(), &mut state, transaction(empty, Side::Server), &mut Budget::new()).is_ok());
    assert_eq!(state.slots()[nav.0 as usize], Value::Record(vec![Value::List(vec![]), Value::number(2.0).unwrap()]));
}

/// A flip of whether the host places the platform's controls is a change
/// of that one field of the environment, the last in [`EnvField::ALL`],
/// and no place's: so only the bindings that read it are worked out again.
///
/// Oracle: the fields' order in [`EnvField::ALL`].
#[test]
fn placing_the_platforms_controls_changes_one_field() {
    use crate::view::{Environment, Place as Shown};
    let placed = Environment { platform_controls: true, ..Environment::default() };
    let changed = placed.changed(&Environment::default());
    let at = EnvField::ALL.iter().position(|field| *field == EnvField::PlatformControls).unwrap();
    assert_eq!(at, EnvField::ALL.len() - 5);
    for (index, changed) in changed.iter().enumerate() {
        assert_eq!(*changed, index == at, "field {index}");
    }
    assert!(Shown::default().changed(&Shown::default()).iter().all(|changed| !changed));
}

#[test]
fn keyboard_inset_updates_keyboard_and_bottom_inset_fields() {
    use crate::view::{Environment, Place as Shown};
    use primer_plan::Number;
    let env = Environment::default();
    let resting = Shown {
        inset_bottom: Number::new(34.0).unwrap(),
        keyboard_inset_height: Number::ZERO,
        ..Shown::default()
    };
    assert_eq!(env.read(&resting, EnvField::KeyboardInsetHeight), Value::Number(Number::ZERO));
    assert_eq!(env.read(&resting, EnvField::BottomInset), Value::Number(Number::new(34.0).unwrap()));

    // Keyboard smaller than safe-area keeps bottom-inset at safe-area-inset-bottom.
    let partial = Shown {
        keyboard_inset_height: Number::new(20.0).unwrap(),
        ..resting
    };
    assert_eq!(env.read(&partial, EnvField::KeyboardInsetHeight), Value::Number(Number::new(20.0).unwrap()));
    assert_eq!(env.read(&partial, EnvField::BottomInset), Value::Number(Number::new(34.0).unwrap()));

    // Keyboard taller than safe-area overrides bottom-inset without double-counting.
    let raised = Shown {
        keyboard_inset_height: Number::new(336.0).unwrap(),
        ..resting
    };
    assert_eq!(env.read(&raised, EnvField::KeyboardInsetHeight), Value::Number(Number::new(336.0).unwrap()));
    assert_eq!(env.read(&raised, EnvField::BottomInset), Value::Number(Number::new(336.0).unwrap()));

    let diff = raised.changed(&resting);
    assert!(diff[EnvField::KeyboardInsetHeight.index()]);
    assert!(diff[EnvField::BottomInset.index()]);
    assert!(!diff[EnvField::InsetBottom.index()]);
}

/// A place that differs only in whether its presented instance is the top
/// of its native page is a change of that one field, whether the
/// platform's controls are placed, and of no inset and no size.
///
/// Oracle: the fields' order in [`EnvField::ALL`].
#[test]
fn a_place_off_the_top_changes_one_field() {
    use crate::view::Place as Shown;
    let covered = Shown { on_top: false, ..Shown::default() };
    let changed = covered.changed(&Shown::default());
    let at = EnvField::ALL.iter().position(|field| *field == EnvField::PlatformControls).unwrap();
    for (index, changed) in changed.iter().enumerate() {
        assert_eq!(*changed, index == at, "field {index}");
    }
}

/// A binding that reads whether the platform's controls are placed reads
/// true only under a place on top while the host places them: under a
/// presentation beneath the top of its page, or with the host placing
/// none, it reads false.
///
/// Oracle: the decision of 2026-12-01 (UNIV-7573): only the top
/// presentation of a native page has platform fields.
#[test]
fn the_platforms_controls_are_placed_only_over_the_top() {
    use crate::view::{Environment, Place as Shown};
    let placing = Environment { platform_controls: true, ..Environment::default() };
    let covered = Shown { on_top: false, ..Shown::default() };
    let read = |environment: &Environment, place: &Shown| environment.read(place, EnvField::PlatformControls);
    assert_eq!(read(&placing, &Shown::default()), Value::Bool(true));
    assert_eq!(read(&placing, &covered), Value::Bool(false));
    assert_eq!(read(&Environment::default(), &Shown::default()), Value::Bool(false));
    assert_eq!(read(&Environment::default(), &covered), Value::Bool(false));
}

/// `Page`, presented by `first` and again by `second`: its `field`'s
/// `opacity` is 0 while the platform's controls are placed over it and 1
/// otherwise, and its `title`'s `color` follows the scheme. A press on
/// `more` presents `second`, and one on `back` pops it.
fn placed_pages() -> Plan {
    use primer_plan::Presentation;
    let mut b = Builder::new("app", "placed", 1);
    let page = b.component("Page");
    let [field, title] = ["field", "title"].map(|name| b.object(page, name));
    b.bind(page, field, "opacity", |e| {
        e.if_else(
            |e| {
                e.env(EnvField::PlatformControls);
            },
            |e| {
                e.number(0.0);
            },
            |e| {
                e.number(1.0);
            },
        );
    });
    b.bind(page, title, "color", |e| {
        e.if_else(
            |e| {
                e.env(EnvField::Dark);
            },
            |e| {
                e.text("#eef3f1");
            },
            |e| {
                e.text("#16211d");
            },
        );
    });
    let first = b.route("first", page, Presentation::Push);
    let second = b.route("second", page, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(first, false);
    });
    let more = b.action("more", &[], &[], |e| {
        e.go(second, false);
    });
    let back = b.action("back", &[], &[], |e| {
        e.back();
    });
    b.handler(page, "more", &[], more, &[]);
    b.handler(page, "back", &[], back, &[]);
    b.entry(open, &[]);
    Plan::load(b.finish(), &Provides::nothing()).unwrap()
}

/// A pop of the presentation on top, with the host placing the platform's
/// controls: in the pop's step, each binding of the instance that left
/// that reads whether they are placed is written once, as not placed, and
/// nothing else of it is (its title's color, which reads only the scheme,
/// is not written again). Its place now says it is not on top, so the next
/// step, which writes the scheme's color on the page still shown, writes
/// nothing for it.
///
/// Oracle: the decision of 2026-12-01 (UNIV-7573), and the header's ROWS
/// INSIDE A PAGE: after a row leaves, nothing more is written to it but its
/// phase and its page's size.
#[test]
fn a_pop_takes_the_platforms_controls_off_the_instance_that_left_once() {
    use crate::view::{Environment, View};
    use crate::{Effect, Event, EventKind, Heard, Moment, Record, RecordId, Side, Write, step};
    use primer_plan::{EntryId, HandlerId};

    let plan = placed_pages();
    let t = plan.tables();
    let placing = Environment { platform_controls: true, ..Environment::default() };
    let mut record = Record::new(&plan, RecordId(1)).unwrap();
    let mut view = View { environment: placing.clone(), ..View::default() };
    let mut now = 1_000;
    let mut deliver = |record: &mut Record, view: &mut View, kind: EventKind| -> Vec<Effect> {
        let event = Event { now: Moment(now), side: Side::Client, plan: plan.name(), generation: record.generation(), kind };
        now += 1_000;
        let result = step(&plan, record.clone(), core::mem::take(view), event);
        *record = result.record;
        *view = result.view;
        result.effects
    };
    let press = |instance, handler| EventKind::Scene { instance, path: vec![], heard: Heard::Handler(HandlerId(handler)), values: vec![] };
    let scenes = |effects: &[Effect]| -> Vec<(crate::Instance, Vec<(String, Value)>)> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Scene { instance, writes } => Some((
                    *instance,
                    writes
                        .iter()
                        .filter_map(|write| match write {
                            Write::Set { key, value, .. } => Some((t.string(*key).unwrap().to_owned(), value.clone())),
                            _ => None,
                        })
                        .collect(),
                )),
                _ => None,
            })
            .collect()
    };
    deliver(&mut record, &mut view, EventKind::Start { entry: EntryId(0), fields: vec![] });
    let first = record.stack().last().unwrap().instance;
    deliver(&mut record, &mut view, press(first, 0));
    let second = record.stack().last().unwrap().instance;
    assert_ne!(first, second);

    let effects = deliver(&mut record, &mut view, press(second, 1));
    assert_eq!(record.stack().last().unwrap().instance, first, "back popped the second page: {effects:?}");
    assert_eq!(scenes(&effects), vec![(second, vec![("opacity".to_owned(), Value::number(1.0).unwrap())])]);
    let left = view.left.iter().find(|one| one.view.instance == second).expect("it left");
    assert!(!left.view.place.on_top, "it is on top no longer");

    let effects = deliver(&mut record, &mut view, EventKind::Environment { environment: Environment { dark: true, ..placing.clone() } });
    assert_eq!(scenes(&effects), vec![(first, vec![("color".to_owned(), Value::text("#eef3f1"))])], "nothing more for the page that left");
}

/// What [`crate::true_at_start`] says of each task's waiting condition in
/// a plan of one slot that starts `true`, a host fact, and three derives:
/// one of the slot, one reading `since`, and one of the first after it.
/// Only `true` is true: `false`, and a trip from the clock, a fact or
/// `since`, read in the condition or through a derive, are false; a derive
/// after one that cannot be worked out with no world is worked out as it
/// would be anywhere.
///
/// Oracle: the start written by hand: the slot starts `true`, and with no
/// world the clock, a fact and `since` cannot be read.
#[test]
fn a_condition_is_true_at_start_only_when_the_machine_gives_true() {
    use primer_plan::{Presentation, TaskSchedule};
    type Write = Box<dyn Fn(&mut Emitter)>;
    let mut b = Builder::new("app", "standing", 1);
    let boolean = b.boolean();
    let vip = b.fact("vip", boolean, Value::Bool(false));
    let flag = b.slot("flag", boolean, |e| {
        e.boolean(true);
    });
    let of_flag = b.derive("of_flag", boolean, move |e| {
        e.slot(flag);
    });
    let away = b.derive("away", boolean, |e| {
        e.moment(0).since().duration(1).greater_or_equal();
    });
    let after = b.derive("after", boolean, move |e| {
        e.derive(of_flag);
    });
    let top = b.component("Top");
    let screen = b.route("top", top, Presentation::Sheet);
    let start = b.action("start", &[], &[], move |e| {
        e.go(screen, false);
    });
    b.entry(start, &[]);
    let cases: Vec<(&str, bool, Write)> = vec![
        ("true", true, Box::new(move |e| {
            e.slot(flag);
        })),
        ("false", false, Box::new(move |e| {
            e.slot(flag).not();
        })),
        ("a derive known", true, Box::new(move |e| {
            e.derive(of_flag);
        })),
        ("since", false, Box::new(|e| {
            e.moment(0).since().duration(1).greater_or_equal();
        })),
        ("the clock", false, Box::new(|e| {
            e.now().moment(0).greater_or_equal();
        })),
        ("a fact", false, Box::new(move |e| {
            e.fact(vip);
        })),
        ("since through a derive", false, Box::new(move |e| {
            e.derive(away);
        })),
        ("a derive after one not known", true, Box::new(move |e| {
            e.derive(after);
        })),
        ("true or a trip", false, Box::new(move |e| {
            e.or(|e| { e.fact(vip); }, |e| { e.slot(flag); });
        })),
    ];
    let mut tasks = Vec::new();
    for (name, _, waits) in &cases {
        let task = b.task(name, |e| {
            e.boolean(true);
        }, TaskSchedule::Change, start);
        b.task_waits(task, |e| waits(e));
        tasks.push(task);
    }
    let mut tables = b.finish();
    primer_plan::save_what_conditions_read(&mut tables);
    let plan = crate::load_plan(tables, &Provides::nothing()).unwrap();
    for ((name, expected, _), task) in cases.iter().zip(tasks) {
        let waits = plan.tables().tasks[task.0 as usize].waits.unwrap();
        assert_eq!(crate::true_at_start(&plan, waits), *expected, "{name}");
    }
}

/// A value worked out from nothing is what the machine's own code makes
/// of it: dividing by zero is 0 and texts join, as they do as the
/// Experience runs. An `unwrap` of `none` trips, and so does a read of a
/// slot, which nothing holds.
#[test]
fn a_value_at_start_is_what_the_machine_makes_of_it() {
    let mut b = Builder::new("app", "worked", 1);
    let number = b.number();
    let text = b.text();
    let flag = b.slot("flag", number, |e| {
        e.number(1.0);
    });
    let halved = b.derive("halved", number, |e| {
        e.number(4.0).number(0.0).divide();
    });
    let joined = b.derive("joined", text, |e| {
        e.text("pale ").text("green").concat();
    });
    let missing = b.derive("missing", number, |e| {
        e.none().unwrap();
    });
    let read = b.derive("read", number, move |e| {
        e.slot(flag);
    });
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let body = |derive: DeriveId| plan.tables().derives[derive.0 as usize].body;
    assert_eq!(crate::value_at_start(&plan, body(halved)), Ok(Value::number(0.0).unwrap()));
    assert_eq!(crate::value_at_start(&plan, body(joined)), Ok(Value::text("pale green")));
    assert_eq!(crate::value_at_start(&plan, body(missing)).map_err(|trip| trip.kind), Err(TripKind::UnwrapNone));
    assert_eq!(crate::value_at_start(&plan, body(read)).map_err(|trip| trip.kind), Err(TripKind::BadIndex { table: "slots" }));
}

/// A plan of a number slot `step` that starts at 0, a host fact, a derive
/// `first` that cannot be worked out with no world (`since`, or the fact),
/// `done`, `step == 0`, and `after`, which reads `first` or `done`; with
/// `first` declared before `done` or after it. A task's waiting condition
/// for each of `done` and `after`.
fn judged_plan(fact: bool, first_before: bool) -> (Plan, primer_plan::TaskId, primer_plan::TaskId) {
    use primer_plan::{Presentation, TaskSchedule};
    let mut b = Builder::new("app", "judged", 1);
    let boolean = b.boolean();
    let number = b.number();
    let vip = b.fact("vip", boolean, Value::Bool(false));
    let step = b.slot("step", number, |e| {
        e.number(0.0);
    });
    let first_body = move |e: &mut Emitter| {
        if fact {
            e.fact(vip);
        } else {
            e.moment(0).since().duration(1).greater_or_equal();
        }
    };
    let (first, done) = if first_before {
        let first = b.derive("first", boolean, first_body);
        let done = b.derive("done", boolean, move |e| {
            e.slot(step).number(0.0).equal();
        });
        (first, done)
    } else {
        let done = b.derive("done", boolean, move |e| {
            e.slot(step).number(0.0).equal();
        });
        let first = b.derive("first", boolean, first_body);
        (first, done)
    };
    let after = b.derive("after", boolean, move |e| {
        e.or(
            |e| {
                e.derive(first);
            },
            |e| {
                e.derive(done);
            },
        );
    });
    let top = b.component("Top");
    let screen = b.route("top", top, Presentation::Sheet);
    let start = b.action("start", &[], &[], move |e| {
        e.go(screen, false);
    });
    b.entry(start, &[]);
    let mut task = |name: &str, derive: DeriveId| {
        let task = b.task(
            name,
            |e| {
                e.boolean(true);
            },
            TaskSchedule::Change,
            start,
        );
        b.task_waits(task, move |e| {
            e.derive(derive);
        });
        task
    };
    let on_done = task("on_done", done);
    let on_after = task("on_after", after);
    let mut tables = b.finish();
    primer_plan::save_what_conditions_read(&mut tables);
    (crate::load_plan(tables, &Provides::nothing()).unwrap(), on_done, on_after)
}

/// Each derive is judged on its own at the start: one that cannot be
/// worked out with no world, a clock derive or a fact derive, is not
/// known, and one that reads it trips and is not known too, while `done`
/// is worked out wherever the one that cannot be is declared.
///
/// Oracle: `step` starts at 0, so `done` is true; `after` reads `first`
/// before `done`, and `first` reads `since` or a fact.
#[test]
fn each_derive_is_judged_on_its_own_at_the_start() {
    for fact in [false, true] {
        for first_before in [true, false] {
            let (plan, on_done, on_after) = judged_plan(fact, first_before);
            let waits = |task: primer_plan::TaskId| plan.tables().tasks[task.0 as usize].waits.unwrap();
            assert!(crate::true_at_start(&plan, waits(on_done)), "done, fact {fact}, first before {first_before}");
            assert!(!crate::true_at_start(&plan, waits(on_after)), "after, fact {fact}, first before {first_before}");
        }
    }
}

/// A read whose arguments cannot be worked out with no world is not known
/// at the start, and so is a derive that reads a host fact: whatever a
/// condition reads of either, its value, whether it is pending, failed or
/// current, its failure, or `since` of the derive, trips, and the condition
/// is false. The same reads of a read whose arguments are known are worked
/// out.
///
/// Oracle: with no world a fact cannot be read; a read whose arguments are
/// known is owed from the start, so it is pending, and has no answer: its
/// value and failure are `none`, and it is neither failed nor current.
#[test]
fn whatever_a_condition_reads_of_what_is_not_known_trips_at_the_start() {
    use primer_plan::{FactRef, Presentation, TaskSchedule};
    type Write = Box<dyn Fn(&mut Emitter)>;
    let mut b = Builder::new("app", "not_known", 1);
    let boolean = b.boolean();
    let failure = b.failure_type();
    let vip = b.fact("vip", boolean, Value::Bool(false));
    let flag = b.slot("flag", boolean, |e| {
        e.boolean(true);
    });
    let answer = b.shape(&[("ok", boolean)]);
    let check = b.declare_source("check", &[("vip", boolean)], Place::Server, answer);
    let owed = b.read("owed", check, 1, move |e| {
        e.fact(vip);
    });
    let known = b.read("known", check, 1, move |e| {
        e.slot(flag);
    });
    let of_vip = b.derive_fact("of_vip", move |e| {
        e.fact(vip);
    });
    let top = b.component("Top");
    let screen = b.route("top", top, Presentation::Sheet);
    let start = b.action("start", &[], &[], move |e| {
        e.go(screen, false);
    });
    b.entry(start, &[]);
    let mut cases: Vec<(String, bool, Write)> = Vec::new();
    for (name, read) in [("owed", owed), ("known", known)] {
        let expected = name == "known";
        cases.push((format!("value of {name}"), expected, Box::new(move |e| {
            e.read_value(read).none().equal();
        })));
        cases.push((format!("pending of {name}"), expected, Box::new(move |e| {
            e.read_pending(read);
        })));
        cases.push((format!("failed of {name}"), expected, Box::new(move |e| {
            e.read_failed(read).not();
        })));
        cases.push((format!("current of {name}"), expected, Box::new(move |e| {
            e.read_current(read).not();
        })));
        cases.push((format!("failure of {name}"), expected, Box::new(move |e| {
            e.read_failure(read, failure).none().equal();
        })));
    }
    cases.push(("since of a derive not known".into(), false, Box::new(move |e| {
        e.since_fact(FactRef::Derive(of_vip)).none().equal();
    })));
    let mut tasks = Vec::new();
    for (name, _, waits) in &cases {
        let task = b.task(name, |e| {
            e.boolean(true);
        }, TaskSchedule::Change, start);
        b.task_waits(task, |e| waits(e));
        tasks.push(task);
    }
    let mut tables = b.finish();
    primer_plan::save_what_conditions_read(&mut tables);
    let plan = crate::load_plan(tables, &Provides::nothing().performing([("check", Place::Server)])).unwrap();
    for ((name, expected, _), task) in cases.iter().zip(tasks) {
        let waits = plan.tables().tasks[task.0 as usize].waits.unwrap();
        assert_eq!(crate::true_at_start(&plan, waits), *expected, "{name}");
    }
}

/// An ending and a copy carry each slot that is not saved at its starting
/// value (`reset_unsaved`), and only then is the result loaded. An entry is
/// never kept in a saved slot, so a hostile entry kept in one, which would
/// not load (an id the router has not given out, or a route that is no
/// row), is put back at its start before the load, and the copy loads.
/// This holds the order of the two: reset, then load.
#[test]
fn a_hostile_kept_entry_in_a_copy_is_reset_before_it_is_loaded() {
    use crate::event::{Event, EventKind, Moment, Side};
    use crate::record::{Record, RecordId, reset_unsaved};
    use crate::view::View;
    use primer_plan::{EntryId, Presentation, RouterOp};

    let mut b = Builder::new("app", "kept_copy", 1);
    let page = b.component("Page");
    let nav = b.router("nav");
    let (_, entry) = b.router_types();
    let maybe = b.optional(entry);
    let kept = b.slot("kept", maybe, |e| {
        e.none();
    });
    let home = b.stack_route("home", "/", &[], page, Presentation::Push);
    let start = b.action("start", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(home, 0);
        });
    });
    b.entry(start, &[]);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    assert_eq!(plan.kept_slots(), [kept]);
    let fresh = Record::new(&plan, RecordId(7)).unwrap();
    let event = Event {
        now: Moment(1_000),
        side: Side::Client,
        plan: plan.name(),
        generation: fresh.generation(),
        kind: EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        },
    };
    let started = crate::step(&plan, fresh, View::default(), event).record;
    assert_eq!(started.ended(), None);
    let number = |n: f64| Value::number(n).unwrap();
    // The stack holds entry 1; the next id is 2.
    let hostile = [
        Value::some(Value::Record(vec![number(2.0), number(0.0), Value::List(vec![]), Value::text("")])),
        Value::some(Value::Record(vec![number(1.0), number(9.0), Value::List(vec![]), Value::text("")])),
    ];
    for value in hostile {
        let mut record = started.clone();
        let measure = value.measure().unwrap();
        record.state.set_slot(kept, value.clone(), measure);
        assert!(Record::load(&plan, record.save()).is_err(), "{value:?} loads");
        let reset = reset_unsaved(&plan, record.clone()).unwrap();
        assert_eq!(reset.save().slots[kept.0 as usize], Value::None);
        let copy = record.give(&plan).unwrap();
        assert_eq!(copy.save().slots[kept.0 as usize], Value::None);
        assert_eq!(copy.save().slots[nav.0 as usize], started.save().slots[nav.0 as usize]);
    }
}

/// A commit that would store a router value no stack could be, outside the
/// router's slot, trips. No action can be handed one (the door refuses it)
/// and no load takes one, so the state is set by hand: `other` holds the
/// hostile value, and `copy` stores it in `again`. An honest value, a
/// `push` not stored whose new entry is at the router slot's next id,
/// commits.
#[test]
fn a_commit_that_would_keep_a_router_no_stack_could_be_trips() {
    use primer_plan::{Presentation, RouterOp};

    let mut b = Builder::new("app", "kept_router", 1);
    let page = b.component("Page");
    let nav = b.router("nav");
    let (router, _) = b.router_types();
    let maybe = b.optional(router);
    let other = b.slot("other", maybe, |e| {
        e.none();
    });
    let again = b.slot("again", maybe, |e| {
        e.none();
    });
    let home = b.stack_route("home", "/", &[], page, Presentation::Push);
    let start_action = b.action("start", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(home, 0);
        });
    });
    let copy = b.action("copy", &[], &[again], move |e| {
        e.slot(other).store(again);
    });
    b.entry(start_action, &[]);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    assert_eq!(plan.kept_slots(), [other, again]);
    let t = plan.tables();
    let mut started = start(t, t.name()).unwrap();
    assert!(run_action(&plan, &mut started, start_action, vec![]).is_ok());
    let number = |n: f64| Value::number(n).unwrap();
    let entry = |id: f64| Value::Record(vec![number(id), number(f64::from(home.0)), Value::List(vec![]), Value::text("")]);
    let stack = |ids: &[f64], next: f64| Value::Record(vec![Value::List(ids.iter().map(|id| entry(*id)).collect()), number(next)]);
    // The router slot's next id is 2.
    let hostile = [
        ("ids that do not rise", stack(&[2.0, 1.0], 3.0)),
        ("an id at its own next id", stack(&[1.0, 3.0], 3.0)),
        ("a next id of 0", stack(&[], 0.0)),
    ];
    for (why, value) in hostile {
        let mut state = started.clone();
        let value = Value::some(value);
        let measure = value.measure().unwrap();
        state.set_slot(other, value, measure);
        let before = state.clone();
        let Err(fault) = run_action(&plan, &mut state, copy, vec![]) else {
            panic!("{why}: committed");
        };
        assert_eq!(fault.trip.map(|trip| trip.kind), Some(TripKind::DoesNotFit), "{why}");
        assert_eq!(state, before, "{why}: a tripped commit lands nothing");
    }
    let mut state = started.clone();
    let honest = Value::some(stack(&[1.0, 2.0], 3.0));
    let measure = honest.measure().unwrap();
    state.set_slot(other, honest.clone(), measure);
    assert!(run_action(&plan, &mut state, copy, vec![]).is_ok());
    assert_eq!(state.slots()[again.0 as usize], honest);
}

/// A chain longer than the stack can hold, which the loader refuses, trips
/// `open` as a 33rd page presented trips its action; on a loaded plan, a
/// chain at the limit with one more page pushed over it in the same store
/// trips so too, and lands nothing.
#[test]
fn an_open_past_the_stack_limit_trips_as_a_present_past_it_does() {
    use primer_plan::limits::MAX_PRESENTED;
    use primer_plan::Presentation;

    let deep = |rows: u32| {
        let mut b = Builder::new("app", "deep", 1);
        let nav = b.router("nav");
        let page = b.component("Page");
        let mut above = b.stack_route("level0", "/", &[], page, Presentation::Push);
        for n in 1..rows {
            let row = b.stack_route(&format!("level{n}"), &format!("/level/{n}"), &[], page, Presentation::Push);
            b.stack_route_parent(row, above, &[]);
            above = row;
        }
        let deepest = above;
        let past = b.action("past", &[], &[nav], move |e| {
            e.router_value(nav).path(deepest, 0).router_open().path(deepest, 0).router_push().store(nav);
        });
        b.entry(past, &[]);
        (b.finish(), deepest, past)
    };
    let (tables, deepest, _) = deep(MAX_PRESENTED + 1);
    let place = crate::router::path(&tables, deepest, vec![]).unwrap();
    assert_eq!(crate::router::chain(&tables, &place), Err(TripKind::PresentedLimit));
    let (tables, deepest, past) = deep(MAX_PRESENTED);
    let place = crate::router::path(&tables, deepest, vec![]).unwrap();
    assert_eq!(crate::router::chain(&tables, &place).unwrap().len(), MAX_PRESENTED as usize);
    let plan = Plan::load(tables, &Provides::nothing()).unwrap();
    let t = plan.tables();
    let mut state = start(t, t.name()).unwrap();
    let before = state.clone();
    let Err(fault) = run_action(&plan, &mut state, past, vec![]) else {
        panic!("a 33rd page committed");
    };
    assert_eq!(fault.trip.map(|trip| trip.kind), Some(TripKind::PresentedLimit));
    assert_eq!(state, before, "a tripped action lands nothing");
}

/// Every trip's sentence, printed as a table (run with `--nocapture` to
/// read it): the kinds a program and its data can reach word for word,
/// with the numbers in them the limits' own, and every other kind the one
/// sentence that says the plan is at fault, naming the kind.
#[test]
fn every_trip_has_its_sentence_and_the_numbers_are_the_limits() {
    use primer_plan::limits::{MAX_OUT, MAX_PRESENTED, MAX_REQUESTS, MAX_VALUE_DEPTH, MAX_VALUE_SIZE};
    let reached = [
        (TripKind::DuplicateKey, "DuplicateKey", "a `for` gave two rows the same key; key each row by something no other row has".to_owned()),
        (TripKind::UnwrapNone, "UnwrapNone", "a value read as present was `none`; take it apart with `match` and read it in `case some(v)`".to_owned()),
        (
            TripKind::PresentedLimit,
            "PresentedLimit",
            format!("more than {MAX_PRESENTED} pages would be presented at once; close one before presenting another"),
        ),
        (
            TripKind::RequestLimit,
            "RequestLimit",
            format!("one action made more than {MAX_REQUESTS} requests; make them across more than one action"),
        ),
        (
            TripKind::CallLimit,
            "CallLimit",
            format!("more than {MAX_OUT} sends into mutations would be out or waiting; send the next when one has answered"),
        ),
        (
            TripKind::BadArguments,
            "BadArguments",
            "an event arrived with values that do not fit what its action takes; send the values the action's parameters name".to_owned(),
        ),
        (TripKind::NotFinite, "NotFinite", "a number arrived from outside that is not a finite number".to_owned()),
        (TripKind::ValueLimit, "ValueLimit", format!("a value grew past {MAX_VALUE_DEPTH} levels deep or {MAX_VALUE_SIZE} units")),
        (TripKind::MemoryLimit, "MemoryLimit", "one action held more at once than it may".to_owned()),
        (TripKind::StateLimit, "StateLimit", "the Experience's state grew past what a record holds".to_owned()),
        (TripKind::StepLimit, "StepLimit", "one action did more work than a step may".to_owned()),
        (
            TripKind::ViewLimit,
            "ViewLimit",
            "a view grew past its limits: the rows of a `for`, the components shown at once, or the writes of one step".to_owned(),
        ),
        (TripKind::SendLimit, "SendLimit", "more sends would be waiting than a record holds".to_owned()),
        // `ids_run_out_end_the_experience_and_write_nothing` (tests/created.rs).
        (
            TripKind::IdsRanOut,
            "IdsRanOut",
            format!("a shown component made more objects than its counter holds ({} ids); show it again, which starts a new counter", u64::MAX - 1),
        ),
        // The largest answer a reply admits: `a_call_s_answer_and_failure_are_admitted_as_a_reply_s_are`
        // (tests/calls.rs) reaches one past it with a well-typed call.
        (
            TripKind::RequestDoesNotFit,
            "RequestDoesNotFit",
            format!("an answer was larger than one may be ({} units or {} levels deep); answer less at once", MAX_VALUE_SIZE - 1, MAX_VALUE_DEPTH - 1),
        ),
    ];
    let kept_out = [
        // The checker refuses a `for` key of any other kind (`for.key_kind`).
        (TripKind::KeyNotExact, "KeyNotExact"),
        (TripKind::StackUnderflow, "StackUnderflow"),
        (TripKind::StackOverflow, "StackOverflow"),
        (TripKind::WrongKind { expected: "number", found: "text" }, "WrongKind"),
        (TripKind::BadIndex { table: "reads" }, "BadIndex"),
        (TripKind::LocalUnset, "LocalUnset"),
        (TripKind::BadJump, "BadJump"),
        (TripKind::BadRegion, "BadRegion"),
        (TripKind::BadEnd, "BadEnd"),
        (TripKind::BadCode, "BadCode"),
        (TripKind::NestingLimit, "NestingLimit"),
        (TripKind::StoreNotAllowed, "StoreNotAllowed"),
        (TripKind::NotInWrites(SlotId(3)), "NotInWrites"),
        (TripKind::StoredTwice(SlotId(3)), "StoredTwice"),
        (TripKind::DoesNotFit, "DoesNotFit"),
        (TripKind::RequestNotAllowed, "RequestNotAllowed"),
        (TripKind::NotOwnSlot(2), "NotOwnSlot"),
        (TripKind::KnownNotAllowed, "KnownNotAllowed"),
        (TripKind::TimeMisused, "TimeMisused"),
        (TripKind::NeedsClient, "NeedsClient"),
    ];
    println!("| Kind | Sentence |\n| --- | --- |");
    for (kind, name, sentence) in &reached {
        assert_eq!(kind.sentence().to_string(), *sentence, "{name}");
        println!("| `{name}` | {} |", kind.sentence());
    }
    for (kind, name) in &kept_out {
        let sentence = format!("the machine stopped a plan the compiler should not have written (`{name}`). This is a fault in Nux, not in your program.");
        assert_eq!(kind.sentence().to_string(), sentence, "{name}");
        println!("| `{name}` | {} |", kind.sentence());
    }
    assert_eq!(reached.len() + kept_out.len(), 35);
}

/// Admission and a step present a `for` alike but for one rule: two rows
/// with one key end the Experience when a step shows them, with the trip
/// the author is told, and admission lays them out instead (the
/// coordinator's ruling of 2026-11-28: a repeated key ends as any repeated
/// key does, with no refusal; the sentence is the one approved on
/// 2026-11-29).
#[test]
fn a_repeated_key_trips_when_shown_and_not_when_admitted() {
    let mut b = Builder::new("app", "repeated", 1);
    let number = b.number();
    let list = b.component("List");
    let row = b.component("Row");
    let rows = b.object(list, "rows");
    b.for_each(
        list,
        rows,
        number,
        |e| {
            e.number(1.0).number(1.0).list(2);
        },
        |e| {
            e.param(0);
        },
        primer_plan::Arm::Component(row, &[]),
    );
    b.route("list", list, primer_plan::Presentation::Sheet);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let record = crate::Record::new(&plan, crate::RecordId(0)).unwrap();
    let shown = crate::record::Shown::Route(primer_plan::RouteId(0));
    let Err(fault) = crate::view::presenting_work(&plan, &record, shown, false, &mut crate::eval::Budget::new()) else {
        panic!("two rows with one key were shown");
    };
    let kind = fault.trip.map(|trip| trip.kind);
    assert_eq!(kind, Some(TripKind::DuplicateKey));
    assert_eq!(
        TripKind::DuplicateKey.sentence().to_string(),
        "a `for` gave two rows the same key; key each row by something no other row has"
    );
    assert_eq!(fault.code, FaultCode::ActionCheck);
    crate::view::presenting_work(&plan, &record, shown, true, &mut crate::eval::Budget::new()).expect("admission lays the rows out");
}

/// Values given beside a copy come from outside: `given_kept` holds them to
/// the crate's rule for what arrives from outside (`primer_plan::limits`).
/// Every walk is charged to the step's budget, whether the value is kept or
/// held, in proportion to the work; a slot is looked at once per event, the
/// first value for it deciding and each later one held, the skip charged;
/// what it keeps is allocated by what the plan holds, never by the length it
/// was handed; and a budget that runs out keeps what fit and holds every
/// remaining value without walking it.
mod given_values {
    use primer_plan::limits::{MAX_STEPS, MAX_VALUE_SIZE};
    use primer_plan::{Builder, Plan, Provides, SlotId, Value};

    use crate::eval::Budget;
    use crate::state::start;
    use crate::{GivenValue, Moment};

    /// A plan with two saved slots: `n`, a number, and `l`, a list of
    /// numbers starting empty.
    fn plan() -> (Plan, SlotId, SlotId) {
        let mut b = Builder::new("app", "given", 1);
        let number = b.number();
        let list = b.list(number);
        let n = b.slot("n", number, |e| {
            e.number(0.0);
        });
        b.slot_saved(n);
        let l = b.slot("l", list, |e| {
            e.list(0);
        });
        b.slot_saved(l);
        let idle = b.action("idle", &[], &[], |_| {});
        b.entry(idle, &[]);
        (Plan::load(b.finish(), &Provides::nothing()).unwrap(), n, l)
    }

    fn given(slot: SlotId, value: Value) -> GivenValue {
        GivenValue { slot, value, changed: Moment(0) }
    }

    /// A list of `MAX_VALUE_SIZE` numbers: one past what one value holds.
    fn too_big() -> Value {
        Value::List(vec![Value::number(0.0).unwrap(); MAX_VALUE_SIZE as usize])
    }

    /// What `given_kept` keeps of `given` on `plan`'s start state, nothing
    /// else carried, on a budget of `steps`: each value kept, by slot; the
    /// work it charged; and the room it allocated for what it keeps.
    fn kept(plan: &Plan, given: Vec<GivenValue>, steps: u32) -> (Vec<(SlotId, Value)>, u32, usize) {
        let t = plan.tables();
        let state = start(t, t.name()).unwrap();
        let mut budget = Budget::with(steps);
        let kept = crate::step::given_kept(t, &state, given, 0, &mut budget);
        let capacity = kept.capacity();
        let kept = kept.into_iter().map(|(value, _)| (value.slot, value.value)).collect();
        (kept, steps - budget.left(), capacity)
    }

    /// A value past what one value holds is held, and the walk that found
    /// so is charged; the same slot named fifteen times more is walked once
    /// and each later value held for a small charge, so the work stays
    /// near one walk. Oracle: the budget's own count of what it was charged.
    #[test]
    fn a_value_held_for_its_size_is_charged_its_walk_once_per_slot() {
        let (plan, _, l) = plan();
        let (held, charged, _) = kept(&plan, vec![given(l, too_big()); 16], MAX_STEPS);
        assert_eq!(held, vec![], "past what one value holds, so held");
        assert!(charged >= MAX_VALUE_SIZE, "the walk is charged: {charged}");
        assert!(charged < 2 * MAX_VALUE_SIZE, "the slot is walked once: {charged}");
    }

    /// The first value given for a slot decides it: a value its slot's
    /// type does not take, then one it does, holds both; of two values it
    /// takes, the first is kept.
    #[test]
    fn the_first_value_given_for_a_slot_decides_it() {
        let (plan, n, _) = plan();
        let one = Value::number(1.0).unwrap();
        let two = Value::number(2.0).unwrap();
        let (kept_wrong_first, _, _) = kept(&plan, vec![given(n, Value::text("one")), given(n, one.clone())], MAX_STEPS);
        assert_eq!(kept_wrong_first, vec![]);
        let (kept_two, _, _) = kept(&plan, vec![given(n, one.clone()), given(n, two)], MAX_STEPS);
        assert_eq!(kept_two, vec![(n, one)]);
    }

    /// Ten thousand values for a plan of two slots: what is kept is
    /// allocated by the plan's slots, never by the length handed in.
    #[test]
    fn what_is_kept_is_allocated_by_the_plans_slots() {
        let (plan, n, _) = plan();
        let many = vec![given(n, Value::number(1.0).unwrap()); 10_000];
        let (kept, _, capacity) = kept(&plan, many, MAX_STEPS);
        assert_eq!(kept.len(), 1);
        assert!(capacity <= plan.tables().slots.len(), "room for {capacity}");
    }

    /// A budget that runs out while the values are looked at keeps what
    /// already fit and holds the rest without walking it, never failing.
    /// Oracle: Levi's limits rule (2026-11-29; 2026-12-05) and `Budget::left`.
    #[test]
    fn a_budget_that_runs_out_on_given_values_holds_the_rest() {
        let (plan, n, l) = plan();
        let nowhere = vec![given(SlotId(99), Value::number(1.0).unwrap()); 10];
        let (held, charged, _) = kept(&plan, nowhere, 3);
        assert_eq!(held, vec![]);
        assert_eq!(charged, 3, "stops after spending the 3 units");

        // One number costs 1 (look) + 1 (measure) + 1 (type check) + 1 (old) = 4.
        // With budget 4, `n` is kept and `l` after it is held without walking.
        let one = Value::number(1.0).unwrap();
        let two_items = vec![given(n, one.clone()), given(l, Value::List(vec![]))];
        let (partial, charged, _) = kept(&plan, two_items, 4);
        assert_eq!(partial, vec![(n, one)]);
        assert_eq!(charged, 4);
    }

    /// Sixty saved text slots given sixty texts of the largest size
    /// (`MAX_VALUE_SIZE` = 65,536 units: 65,535 bytes plus 1).
    ///
    /// Hand-worked sizes and charges (`state.slot_size` starts at 60, each
    /// slot `""` measuring 1, `carried` = 0):
    /// - Each kept value fits `MAX_EVENT_SIZE` (1,048,576) and `MAX_STATE_SIZE`
    ///   (1,048,576) and charges 1 (look) + 65,536 (measure) + 65,536 (type
    ///   check) + 1 (old slot compare) = 131,074.
    /// - Fifteen kept (`s0..s14`): `event` = 15 * 65,536 = 983,040 <= 1,048,576,
    ///   `slots` = 60 + 15 * 65,535 = 983,085 <= 1,048,576. Charge = 1,966,110.
    /// - `s15` would leave `slots` = 1,048,620 > 1,048,576, so `s15` and every
    ///   later 65,536-unit text are held, each charging 1 + 65,536 = 65,537.
    /// - On `MAX_STEPS` (4,194,304): 2,228,194 units remain after `s0..s14`;
    ///   33 held values (`s15..s47`) spend 2,162,721, leaving 65,473; `s48`
    ///   spends 1 then exhausts the remaining 65,472 on its measure and stops,
    ///   leaving `s49..s59` unwalked.
    /// - On a tight budget of 1,000,000: 7 values (`s0..s6`) are kept for
    ///   7 * 131,074 = 917,518, leaving 82,482; `s7` spends 1 + 65,536 = 65,537
    ///   (leaving 16,945), cannot pay 65,536 to type check, and stops. Appending
    ///   100 more values (both over-size and small valid ones) after the budget
    ///   is spent adds zero to the budget count and keeps the exact same seven.
    ///
    /// Oracle: Levi's limits rule (2026-11-29) and his 2026-12-05 ruling
    /// (values past a kept limit are held, never faulted), and `Budget::left`.
    #[test]
    fn sixty_max_size_values_stop_at_the_budget_and_cost_no_walk_after() {
        let mut b = Builder::new("app", "given-sixty", 1);
        let text = b.text();
        let slots: Vec<SlotId> = (0..60)
            .map(|i| {
                let slot = b.slot(&format!("s{i}"), text, |e| {
                    e.text("");
                });
                b.slot_saved(slot);
                slot
            })
            .collect();
        let tail = b.slot("tail", text, |e| {
            e.text("");
        });
        b.slot_saved(tail);
        let idle = b.action("idle", &[], &[], |_| {});
        b.entry(idle, &[]);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let max_text = Value::text("x".repeat(MAX_VALUE_SIZE as usize - 1));
        assert_eq!(max_text.size(), Some(MAX_VALUE_SIZE));
        let sixty: Vec<GivenValue> = slots.iter().map(|slot| given(*slot, max_text.clone())).collect();

        let (kept_full, charged_full, _) = kept(&plan, sixty.clone(), MAX_STEPS);
        let expected_15: Vec<(SlotId, Value)> = slots[..15].iter().map(|slot| (*slot, max_text.clone())).collect();
        assert_eq!(kept_full, expected_15, "first 15 laid, rest held without failing");
        assert_eq!(charged_full, MAX_STEPS, "budget spent to 0 when s48 exhausts it");

        let mut with_tail = sixty.clone();
        with_tail.push(given(tail, Value::text("ok")));
        with_tail.extend((0..100).map(|_| given(slots[59], too_big())));
        let (kept_more, charged_more, _) = kept(&plan, with_tail, MAX_STEPS);
        assert_eq!(kept_more, expected_15, "tail after budget adds nothing kept");
        assert_eq!(charged_more, charged_full, "tail after budget costs no walk");

        let (kept_tight, charged_tight, _) = kept(&plan, sixty, 1_000_000);
        let expected_7: Vec<(SlotId, Value)> = slots[..7].iter().map(|slot| (*slot, max_text.clone())).collect();
        assert_eq!(kept_tight, expected_7, "7 values fit in 1,000,000 units");
        assert_eq!(charged_tight, 7 * 131_074 + 65_537, "exact work through s7's measure");

        let mut tight_tail: Vec<GivenValue> = slots[..8].iter().map(|slot| given(*slot, max_text.clone())).collect();
        tight_tail.push(given(tail, Value::text("ok")));
        tight_tail.extend((0..100).map(|_| given(slots[59], too_big())));
        let (kept_tight_more, charged_tight_more, _) = kept(&plan, tight_tail, 1_000_000);
        assert_eq!(kept_tight_more, expected_7, "small valid value after budget is held");
        assert_eq!(charged_tight_more, charged_tight, "values after budget cost zero additional work");
    }

    /// `Plan::given_moments_work` equals the exact work `tasks::given_moments`
    /// charges on a plan with slots, derives, reads, and keyed tasks, so
    /// holding it back in `lay_given` guarantees `given_moments` never runs
    /// out of budget.
    #[test]
    fn given_moments_work_matches_what_given_moments_charges() {
        let mut b = Builder::new("app", "moments-work", 1);
        let boolean = b.boolean();
        let text = b.text();
        let flag = b.slot("flag", boolean, |e| {
            e.boolean(false);
        });
        b.slot_saved(flag);
        let label = b.slot("label", text, |e| {
            e.text("a");
        });
        b.slot_saved(label);
        let check = b.declare_source("check", &[("name", text)], primer_plan::Place::Client, text);
        let read = b.read("read", check, 1, |e| {
            e.slot(label);
        });
        let derived = b.derive("derived", boolean, |e| {
            e.slot(flag);
        });
        let idle = b.action("idle", &[], &[], |_| {});
        b.entry(idle, &[]);
        let task = b.task(
            "watch",
            |e| {
                e.and(
                    |e| {
                        e.derive(derived);
                    },
                    |e| {
                        e.read_pending(read);
                    },
                );
            },
            primer_plan::TaskSchedule::After(1_000),
            idle,
        );
        b.task_key(task, |e| {
            e.slot(label);
        });
        let provides = Provides::nothing().performing([("check", primer_plan::Place::Client)]);
        let plan = Plan::load(b.finish(), &provides).unwrap();
        let expected = plan.given_moments_work();
        assert!(expected > 0);
        let mut budget = Budget::with(expected);
        let moments = crate::tasks::given_moments(&plan, &[(flag, Moment(10))], &mut budget).unwrap();
        assert_eq!(moments, vec![Some(Moment(10))]);
        assert_eq!(budget.left(), 0, "precomputed work equals exact charge");
    }

    /// Two `transact` calls writing the same saved slot on a client: when the
    /// second call receives the step's `saved` map already holding that slot,
    /// it skips the `old_size + 1` comparison charge and spends exactly
    /// `old_size + 1` less than the same call given `saved: None`.
    /// Oracle: `Budget::left`.
    #[test]
    fn a_saved_slot_already_written_in_the_step_is_not_charged_its_old_value_again() {
        use primer_plan::RowId;

        use crate::eval::Room;
        use crate::event::Side;
        use crate::transaction::{Args, Transaction, transact};

        let init = "a".repeat(100);
        let first_val = "b".repeat(100);
        let second_val = "c".repeat(100);

        let mut b = Builder::new("app", "saved-once", 1);
        let text = b.text();
        let slot = b.slot("s", text, |e| {
            e.text(&init);
        });
        b.slot_saved(slot);
        let write_first = b.action("write_first", &[], &[slot], |e| {
            e.text(&first_val).store(slot);
        });
        let write_second = b.action("write_second", &[], &[slot], |e| {
            e.text(&second_val).store(slot);
        });
        let idle = b.action("idle", &[], &[], |_| {});
        b.entry(idle, &[]);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let t = plan.tables();

        let mut state = start(t, t.name()).unwrap();
        let mut saved: primer_plan::compact_map::EncodedMap<SlotId, Value> =
            primer_plan::compact_map::EncodedMap::new();

        let mut first_budget = Budget::new();
        let committed = transact(
            t,
            t.name(),
            &mut state,
            Transaction {
                action: write_first,
                args: Args::Values(vec![]),
                depth: 0,
                room: Room::default(),
                entry: None,
                env: None,
                side: Side::Client,
                kept: &[],
                saved: Some(&saved),
            },
            &mut first_budget,
        )
        .unwrap();
        for (id, old) in committed.saved_before {
            let _ = saved.get_or_insert(id, old);
        }
        assert_eq!(saved.get(&slot), Some(&Value::text(init)));

        let old_size = state.slot_measures[slot.index()].size;
        assert_eq!(old_size, 101);

        let mut state_with_map = state.clone();
        let mut budget_with_map = Budget::new();
        transact(
            t,
            t.name(),
            &mut state_with_map,
            Transaction {
                action: write_second,
                args: Args::Values(vec![]),
                depth: 0,
                room: Room::default(),
                entry: None,
                env: None,
                side: Side::Client,
                kept: &[],
                saved: Some(&saved),
            },
            &mut budget_with_map,
        )
        .unwrap();
        let spent_with_map = MAX_STEPS - budget_with_map.left();

        let mut state_without_map = state;
        let mut budget_without_map = Budget::new();
        transact(
            t,
            t.name(),
            &mut state_without_map,
            Transaction {
                action: write_second,
                args: Args::Values(vec![]),
                depth: 0,
                room: Room::default(),
                entry: None,
                env: None,
                side: Side::Client,
                kept: &[],
                saved: None,
            },
            &mut budget_without_map,
        )
        .unwrap();
        let spent_without_map = MAX_STEPS - budget_without_map.left();

        assert_eq!(state_with_map.slots[slot.index()], Value::text(second_val));
        assert_eq!(
            spent_without_map - spent_with_map,
            old_size + 1,
            "second write with slot in saved map skips old_size + 1 ({spent_without_map} vs {spent_with_map})"
        );
    }
}

/// A hand-built plan with Stillwater's `PlanCard` (a nested-only component
/// with `:checked` style bindings and an `if on` dot arm) and `Paywall` (with
/// `headline`, `plans`, `selected`, `busy`, `failed`, a `for` mounting
/// `PlanCard` rows, and an `if failed` error arm).
fn stillwater_preview_plan() -> (Plan, primer_plan::ComponentId, primer_plan::ComponentId, primer_plan::RegionId, primer_plan::RegionId) {
    use primer_plan::{Arm, ArmFill, Does, Presentation, RegionKind};

    let mut b = Builder::new("app", "stillwater-preview", 1);
    let text = b.text();
    let boolean = b.boolean();
    let plan_ty = b.enumeration(&["annual", "monthly", "annual_offer"]);
    let product = b.shape(&[("price", text)]);
    let choice = b.shape(&[("plan", plan_ty), ("name", text), ("product", product)]);
    let choices = b.list(choice);

    let mint = |e: &mut Emitter| {
        e.if_else(
            |e| {
                e.env(EnvField::Dark);
            },
            |e| {
                e.text("#9fcdb9");
            },
            |e| {
                e.text("#2f7d63");
            },
        );
    };
    let edge = |e: &mut Emitter| {
        e.if_else(
            |e| {
                e.env(EnvField::Dark);
            },
            |e| {
                e.text("#232c30");
            },
            |e| {
                e.text("#dde4e1");
            },
        );
    };
    let alarm = |e: &mut Emitter| {
        e.if_else(
            |e| {
                e.env(EnvField::Dark);
            },
            |e| {
                e.text("#f0a28e");
            },
            |e| {
                e.text("#b4472e");
            },
        );
    };

    // PlanCard: never presented by a route, only used inside Paywall.
    let card = b.component("PlanCard");
    let c_name = b.value_prop(card, "name", text);
    let c_price = b.value_prop(card, "price", text);
    let c_on = b.value_prop(card, "on", boolean);
    let c_press = b.action_prop(card, "press", &[]);
    let card_root = b.object(card, "card");
    let radio = b.object(card, "radio");
    let dot = b.object(card, "dot");
    let name_o = b.object(card, "name");
    let price_o = b.object(card, "price");
    b.bind(card, card_root, "border-width", |e| {
        e.if_else(
            |e| {
                e.prop(c_on);
            },
            |e| {
                e.number(2.0);
            },
            |e| {
                e.number(1.0);
            },
        );
    });
    b.bind(card, card_root, "border-color", |e| {
        e.if_else(
            |e| {
                e.prop(c_on);
            },
            mint,
            edge,
        );
    });
    b.bind(card, card_root, "checked", |e| {
        e.prop(c_on);
    });
    b.bind(card, dot, "background-color", mint);
    b.bind(card, name_o, "text", |e| {
        e.prop(c_name);
    });
    b.bind(card, price_o, "text", |e| {
        e.prop(c_price);
    });
    b.on(card, card_root, "tap", &[], Does::Prop(c_press), &[]);
    let dot_region = b.region(card, RegionKind::If, radio, |e| {
        e.prop(c_on);
    }, &[Arm::Object(dot)]);

    // Paywall: presented by a route, uses PlanCard in a `for`, has `if failed`.
    let paywall = b.component("Paywall");
    let p_headline = b.value_prop(paywall, "headline", text);
    let p_plans = b.value_prop(paywall, "plans", choices);
    let p_selected = b.value_prop(paywall, "selected", plan_ty);
    let p_busy = b.value_prop(paywall, "busy", boolean);
    let p_failed = b.value_prop(paywall, "failed", boolean);
    let p_select = b.action_prop(paywall, "select", &[("0", plan_ty)]);
    let p_buy = b.action_prop(paywall, "buy", &[]);
    let p_restore = b.action_prop(paywall, "restore", &[]);
    let p_close = b.action_prop(paywall, "close", &[]);
    let details_open = b.own_slot(paywall, "details_open", boolean, |e| {
        e.boolean(false);
    });
    let title_o = b.object(paywall, "title");
    let list_o = b.object(paywall, "list");
    let buy_o = b.object(paywall, "buy");
    let error_box = b.object(paywall, "error_box");
    let error_o = b.object(paywall, "error");
    let terms_box = b.object(paywall, "terms_box");
    let terms_o = b.object(paywall, "terms");
    b.bind(paywall, title_o, "text", |e| {
        e.prop(p_headline);
    });
    b.bind(paywall, buy_o, "disabled", |e| {
        e.prop(p_busy);
    });
    b.bind(paywall, error_o, "color", alarm);
    b.bind(paywall, terms_o, "color", edge);
    b.for_each(
        paywall,
        list_o,
        choice,
        |e| {
            e.prop(p_plans);
        },
        |e| {
            e.param(0).field(0);
        },
        Arm::Component(card, &[
            ArmFill::Value(&|e| {
                e.param(0).field(1);
            }),
            ArmFill::Value(&|e| {
                e.param(0).field(2).field(0);
            }),
            ArmFill::Value(&|e| {
                e.prop(p_selected).param(0).field(0).equal();
            }),
            ArmFill::Action(Does::Prop(p_select), &[&|e| {
                e.param(0).field(0);
            }]),
        ]),
    );
    let error_region = b.region(paywall, RegionKind::If, error_box, |e| {
        e.prop(p_failed);
    }, &[Arm::Object(error_o)]);
    b.region(paywall, RegionKind::If, terms_box, |e| {
        e.own(details_open);
    }, &[Arm::Object(terms_o)]);

    let route = b.route("paywall", paywall, Presentation::Sheet);
    let noop_select = b.action("select", &[("plan", plan_ty)], &[], |_| {});
    let noop = b.action("noop", &[], &[], |_| {});
    b.fill_value(route, p_headline, |e| {
        e.text("");
    });
    b.fill_value(route, p_plans, |e| {
        e.list(0);
    });
    b.fill_value(route, p_selected, |e| {
        e.text("annual");
    });
    b.fill_value(route, p_busy, |e| {
        e.boolean(false);
    });
    b.fill_value(route, p_failed, |e| {
        e.boolean(false);
    });
    b.fill_action(route, p_select, noop_select, &[]);
    b.fill_action(route, p_buy, noop, &[]);
    b.fill_action(route, p_restore, noop, &[]);
    b.fill_action(route, p_close, noop, &[]);
    let start = b.action("start", &[], &[], |e| {
        e.go(route, false);
    });
    b.entry(start, &[]);

    let plan = crate::load_plan(b.finish(), &Provides::nothing()).unwrap();
    (plan, card, paywall, dot_region, error_region)
}

fn find_set<'a>(plan: &Plan, writes: &'a [crate::Write], key_name: &str) -> Option<&'a Value> {
    let t = plan.tables();
    writes.iter().find_map(|write| match write {
        crate::Write::Set { at, key, value, .. } if at.is_empty() && t.string(*key) == Some(key_name) => Some(value),
        _ => None,
    })
}

#[test]
fn component_view_plan_card_checked_vs_unchecked_writes_checked_look() {
    use crate::{Environment, Place as ViewPlace, Write, component_view};
    let (plan, card, _, dot_region, _) = stillwater_preview_plan();

    let (checked_state, _, checked_writes) = component_view(
        &plan,
        card,
        &[
            (0, Value::text("Yearly")),
            (1, Value::text("$59.99")),
            (2, Value::Bool(true)),
        ],
        &[],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap();
    let (unchecked_state, _, unchecked_writes) = component_view(
        &plan,
        card,
        &[
            (0, Value::text("Yearly")),
            (1, Value::text("$59.99")),
            (2, Value::Bool(false)),
        ],
        &[],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap();

    assert_ne!(checked_writes, unchecked_writes);
    assert_eq!(find_set(&plan, &checked_writes, "border-width"), Some(&Value::number(2.0).unwrap()));
    assert_eq!(find_set(&plan, &unchecked_writes, "border-width"), Some(&Value::number(1.0).unwrap()));
    assert_eq!(find_set(&plan, &checked_writes, "border-color"), Some(&Value::text("#2f7d63")));
    assert_eq!(find_set(&plan, &unchecked_writes, "border-color"), Some(&Value::text("#dde4e1")));
    assert_eq!(find_set(&plan, &checked_writes, "checked"), Some(&Value::Bool(true)));
    assert_eq!(find_set(&plan, &unchecked_writes, "checked"), Some(&Value::Bool(false)));
    assert!(checked_writes.contains(&Write::Show { at: vec![], region: dot_region, arm: 0 }));
    assert!(!unchecked_writes.contains(&Write::Show { at: vec![], region: dot_region, arm: 0 }));
    assert_eq!(find_set(&plan, &checked_writes, "background-color"), Some(&Value::text("#2f7d63")));
    assert_eq!(find_set(&plan, &unchecked_writes, "background-color"), None);
    assert_eq!(
        checked_state.props,
        vec![Value::text("Yearly"), Value::text("$59.99"), Value::Bool(true), Value::None]
    );
    assert_eq!(
        unchecked_state.props,
        vec![Value::text("Yearly"), Value::text("$59.99"), Value::Bool(false), Value::None]
    );
}

#[test]
fn component_view_plan_card_with_no_props_gives_writes_without_fault() {
    use crate::{Environment, Place as ViewPlace, component_view};
    let (plan, card, _, _, _) = stillwater_preview_plan();

    let (state, nested, writes) = component_view(&plan, card, &[], &[], Environment::default(), ViewPlace::default()).unwrap();
    assert!(!writes.is_empty());
    assert!(nested.is_empty());
    assert_eq!(state.props, vec![Value::text(""), Value::text(""), Value::Bool(false), Value::None]);
    assert_eq!(find_set(&plan, &writes, "border-width"), Some(&Value::number(1.0).unwrap()));
    assert_eq!(find_set(&plan, &writes, "checked"), Some(&Value::Bool(false)));
}

#[test]
fn component_view_paywall_failed_shows_error_arm_and_mounts_nested_plan_cards() {
    use crate::{Environment, Place as ViewPlace, Write, component_view};
    let (plan, _, paywall, _, error_region) = stillwater_preview_plan();

    let plans = Value::List(vec![
        Value::Record(vec![
            Value::text("annual"),
            Value::text("Yearly"),
            Value::Record(vec![Value::text("$59.99")]),
        ]),
        Value::Record(vec![
            Value::text("monthly"),
            Value::text("Monthly"),
            Value::Record(vec![Value::text("$9.99")]),
        ]),
    ]);

    let (_, nested_failed, failed_writes) = component_view(
        &plan,
        paywall,
        &[
            (0, Value::text("Go Pro")),
            (1, plans.clone()),
            (2, Value::text("annual")),
            (4, Value::Bool(true)),
        ],
        &[],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap();
    let (_, _, ok_writes) = component_view(
        &plan,
        paywall,
        &[
            (0, Value::text("Go Pro")),
            (1, plans),
            (2, Value::text("annual")),
            (4, Value::Bool(false)),
        ],
        &[],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap();

    assert!(failed_writes.contains(&Write::Show { at: vec![], region: error_region, arm: 0 }));
    assert!(!ok_writes.contains(&Write::Show { at: vec![], region: error_region, arm: 0 }));
    assert_eq!(find_set(&plan, &failed_writes, "color"), Some(&Value::text("#b4472e")));
    assert_eq!(find_set(&plan, &ok_writes, "color"), None);
    assert_eq!(nested_failed.len(), 2);
    assert_eq!(nested_failed[0].state.props[2], Value::Bool(true));
    assert_eq!(nested_failed[1].state.props[2], Value::Bool(false));

    // Omitting every prop on Paywall defaults its enum and list cleanly.
    let (at_rest, rest_nested, rest_writes) = component_view(&plan, paywall, &[], &[], Environment::default(), ViewPlace::default()).unwrap();
    assert!(!rest_writes.is_empty());
    assert!(rest_nested.is_empty());
    assert_eq!(at_rest.props[2], Value::text("annual"));
    assert_eq!(at_rest.props[4], Value::Bool(false));
}

#[test]
fn component_view_refuses_wrong_kind_out_of_range_and_bad_component_with_fault() {
    use crate::{Environment, Place as ViewPlace, component_view};
    let (plan, card, paywall, _, _) = stillwater_preview_plan();

    // Wrong kind for boolean prop `on`.
    let fault = component_view(&plan, card, &[(2, Value::text("yes"))], &[], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::DoesNotFit);

    // Wrong kind for string prop `name`.
    let fault = component_view(&plan, card, &[(0, Value::Bool(true))], &[], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::DoesNotFit);

    // Non-none value for action prop `press`.
    let fault = component_view(&plan, card, &[(3, Value::Bool(true))], &[], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::DoesNotFit);

    // Invalid enum word for Paywall's `selected`.
    let fault = component_view(&plan, paywall, &[(2, Value::text("weekly"))], &[], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::DoesNotFit);

    // Position past the component's props (PlanCard has 4 props: 0..4).
    let fault = component_view(&plan, card, &[(4, Value::Bool(true))], &[], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::BadIndex { table: "props" });

    let fault = component_view(&plan, card, &[(u32::MAX, Value::Bool(true))], &[], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::BadIndex { table: "props" });

    // Unknown component id.
    let fault = component_view(&plan, primer_plan::ComponentId(99), &[], &[], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::RecordMismatch);

    // Value nested past MAX_VALUE_DEPTH trips ValueLimit without panicking.
    let mut deep = Value::None;
    for _ in 0..40 {
        deep = Value::some(deep);
    }
    let fault = component_view(&plan, card, &[(0, deep)], &[], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::ValueLimit);
}

#[test]
fn component_view_defaults_all_prop_types_and_reads_environment_and_place() {
    use crate::{Environment, Place as ViewPlace, component_view};
    use primer_plan::Number;

    let mut b = Builder::new("app", "all-types", 1);
    let num = b.number();
    let boolean = b.boolean();
    let text = b.text();
    let duration = b.duration();
    let moment = b.moment();
    let tier = b.enumeration(&["free", "pro"]);
    let maybe = b.optional(num);
    let list = b.list(text);
    let shape = b.shape(&[("count", num), ("label", text), ("tier", tier)]);
    let map = b.ty(TypeKind::Map { key: tier, value: num });

    let comp = b.component("All");
    b.value_prop(comp, "n", num);
    b.value_prop(comp, "b", boolean);
    b.value_prop(comp, "t", text);
    b.value_prop(comp, "d", duration);
    b.value_prop(comp, "m", moment);
    b.value_prop(comp, "e", tier);
    b.value_prop(comp, "o", maybe);
    b.value_prop(comp, "l", list);
    b.value_prop(comp, "s", shape);
    b.value_prop(comp, "k", map);
    b.action_prop(comp, "a", &[]);
    let root = b.object(comp, "root");
    b.bind(comp, root, "dark", |e| {
        e.env(EnvField::Dark);
    });
    b.bind(comp, root, "inset", |e| {
        e.env(EnvField::InsetTop);
    });
    let plan = crate::load_plan(b.finish(), &Provides::nothing()).unwrap();

    let env = Environment {
        dark: true,
        ..Environment::default()
    };
    let place = ViewPlace {
        inset_top: Number::new(47.0).unwrap(),
        ..ViewPlace::default()
    };
    let (state, _, writes) = component_view(&plan, comp, &[], &[], env, place).unwrap();
    assert_eq!(
        state.props,
        vec![
            Value::Number(Number::ZERO),
            Value::Bool(false),
            Value::text(""),
            Value::Duration(0),
            Value::Moment(0),
            Value::text("free"),
            Value::None,
            Value::List(vec![]),
            Value::Record(vec![Value::Number(Number::ZERO), Value::text(""), Value::text("free")]),
            Value::Record(vec![Value::Number(Number::ZERO), Value::Number(Number::ZERO)]),
            Value::None,
        ]
    );
    assert_eq!(find_set(&plan, &writes, "dark"), Some(&Value::Bool(true)));
    assert_eq!(find_set(&plan, &writes, "inset"), Some(&Value::number(47.0).unwrap()));
}

#[test]
fn component_view_empty_value_bounds_work_on_nested_large_maps_and_shapes() {
    use crate::view::{empty_value_peak_work, reset_empty_value_peak_work};
    use crate::{Environment, Place as ViewPlace, component_view};
    use primer_plan::limits::{MAX_VALUE_DEPTH, MAX_VALUE_SIZE};
    use primer_plan::{EnumValueRow, Rows};

    let bound = (MAX_VALUE_DEPTH as usize) + 2;

    // 1. Nested maps keyed by a 2,500-case enum (32 levels deep) on an unused component.
    {
        let mut b = Builder::new("app", "nested-maps", 1);
        let num = b.number();
        let names: Vec<String> = (0..2_500).map(|i| format!("k{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let big_enum = b.enumeration(&refs);
        let mut ty = num;
        for _ in 0..MAX_VALUE_DEPTH {
            ty = b.ty(TypeKind::Map { key: big_enum, value: ty });
        }
        let unused = b.component("Unused");
        b.value_prop(unused, "deep", ty);
        let plan = crate::load_plan(b.finish(), &Provides::nothing()).unwrap();

        reset_empty_value_peak_work();
        let fault = component_view(&plan, unused, &[], &[], Environment::default(), ViewPlace::default()).unwrap_err();
        let peak = empty_value_peak_work();
        assert_eq!(fault.code, FaultCode::ActionCheck);
        assert_eq!(fault.trip.unwrap().kind, TripKind::ValueLimit);
        assert!(peak <= bound, "nested maps queued {peak} work frames (bound {bound})");
    }

    // 2. Codex's case: 32 nested maps keyed by an enum larger than MAX_VALUE_SIZE
    //    (70,000 cases) on an unused component's omitted prop.
    {
        let mut b = Builder::new("app", "oversized-enum-maps", 1);
        let num = b.number();
        let big_enum = b.enumeration(&["k0"]);
        let mut ty = num;
        for _ in 0..MAX_VALUE_DEPTH {
            ty = b.ty(TypeKind::Map { key: big_enum, value: ty });
        }
        let unused = b.component("Unused");
        b.value_prop(unused, "deep", ty);
        let mut tables = b.finish();
        let total = (MAX_VALUE_SIZE as usize) + 4_464;
        let start = tables.enum_values.len() as u32 - 1;
        for i in 1..total {
            let str_id = StrId(tables.strings.len() as u32);
            tables.strings.push(format!("k{i}"));
            tables.enum_values.push(EnumValueRow { of: big_enum, name: str_id });
        }
        tables.types[big_enum.0 as usize] = TypeKind::Enum {
            values: Rows::new(start, total as u32),
        };
        let plan = crate::load_plan(tables, &Provides::nothing()).unwrap();

        reset_empty_value_peak_work();
        let fault = component_view(&plan, unused, &[], &[], Environment::default(), ViewPlace::default()).unwrap_err();
        let peak = empty_value_peak_work();
        assert_eq!(fault.code, FaultCode::ActionCheck);
        assert_eq!(fault.trip.unwrap().kind, TripKind::ValueLimit);
        assert!(peak <= bound, "oversized-enum maps queued {peak} work frames (bound {bound})");
    }

    // 3. Nested shapes with 1,000 fields per level (32 levels deep) on an unused component.
    {
        let mut b = Builder::new("app", "nested-shapes", 1);
        let num = b.number();
        let field_names: Vec<String> = (0..1_000).map(|i| format!("f{i}")).collect();
        let mut ty = num;
        for _ in 0..MAX_VALUE_DEPTH {
            let fields: Vec<(&str, TypeId)> = field_names.iter().map(|name| (name.as_str(), ty)).collect();
            ty = b.shape(&fields);
        }
        let unused = b.component("Unused");
        b.value_prop(unused, "deep", ty);
        let plan = crate::load_plan(b.finish(), &Provides::nothing()).unwrap();

        reset_empty_value_peak_work();
        let fault = component_view(&plan, unused, &[], &[], Environment::default(), ViewPlace::default()).unwrap_err();
        let peak = empty_value_peak_work();
        assert_eq!(fault.code, FaultCode::ActionCheck);
        assert_eq!(fault.trip.unwrap().kind, TripKind::ValueLimit);
        assert!(peak <= bound, "nested shapes queued {peak} work frames (bound {bound})");
    }
}

#[test]
fn component_view_paywall_own_state_shows_terms_arm() {
    use crate::{Environment, Place as ViewPlace, Write, component_view};
    use primer_plan::RowId;
    let (plan, _, paywall, _, error_region) = stillwater_preview_plan();
    let terms_region = plan.tables().components[paywall.index()].regions.nth(2).unwrap();

    let (open_state, _, open_writes) = component_view(
        &plan,
        paywall,
        &[],
        &[(0, Value::Bool(true))],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap();
    let (default_state, _, default_writes) = component_view(
        &plan,
        paywall,
        &[],
        &[],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap();
    let (closed_state, _, closed_writes) = component_view(
        &plan,
        paywall,
        &[],
        &[(0, Value::Bool(false))],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap();

    assert_eq!(open_state.slots, vec![Value::Bool(true)]);
    assert_eq!(default_state.slots, vec![Value::Bool(false)]);
    assert_eq!(closed_state.slots, vec![Value::Bool(false)]);
    assert!(open_writes.contains(&Write::Show { at: vec![], region: terms_region, arm: 0 }));
    assert!(!default_writes.contains(&Write::Show { at: vec![], region: terms_region, arm: 0 }));
    assert!(!open_writes.contains(&Write::Show { at: vec![], region: error_region, arm: 0 }));
    assert_eq!(find_set(&plan, &open_writes, "color"), Some(&Value::text("#dde4e1")));
    assert_eq!(find_set(&plan, &default_writes, "color"), None);
    assert_ne!(open_writes, default_writes);
    assert_eq!(closed_writes, default_writes);
    assert_eq!(closed_state, default_state);
}

#[test]
fn component_view_without_own_values_matches_initial_view() {
    use crate::{Environment, Place as ViewPlace, Shown, component_view, initial_view, initial_writes};
    let (plan, _, paywall, _, _) = stillwater_preview_plan();
    let env = Environment::default();
    let place = ViewPlace::default();

    let (view_state, view_nested, view_writes) = component_view(&plan, paywall, &[], &[], env.clone(), place).unwrap();
    let (init_state, init_nested, init_writes) = initial_view(&plan, Shown::Route(primer_plan::RouteId(0)), env.clone(), place).unwrap();
    let writes_only = initial_writes(&plan, Shown::Route(primer_plan::RouteId(0)), env, place).unwrap();

    assert_eq!(view_state, init_state);
    assert_eq!(view_nested, init_nested);
    assert_eq!(view_writes, init_writes);
    assert_eq!(view_writes, writes_only);
}

#[test]
fn component_view_own_state_drives_derived_bindings_inputs_and_child_props() {
    use crate::{Environment, Place as ViewPlace, Write, component_view};
    use primer_plan::{Arm, ArmFill};

    let mut b = Builder::new("app", "own-derived", 1);
    let text = b.text();
    let boolean = b.boolean();

    let badge = b.component("Badge");
    let b_label = b.value_prop(badge, "label", text);
    let b_local = b.own_slot(badge, "local_flag", boolean, |e| {
        e.boolean(false);
    });
    let badge_root = b.object(badge, "root");
    b.bind(badge, badge_root, "badge_label", |e| {
        e.prop(b_label);
    });
    b.bind(badge, badge_root, "badge_local", |e| {
        e.own(b_local);
    });

    let panel = b.component("Panel");
    let p_prefix = b.value_prop(panel, "prefix", text);
    let p_expanded = b.own_slot(panel, "expanded", boolean, |e| {
        e.boolean(false);
    });
    let p_banner = b.own_slot(panel, "banner", text, |e| {
        e.prop(p_prefix);
    });
    b.component_action(panel, "flip", &[], |e| {
        e.own(p_expanded).not().store_own(p_expanded);
    });
    let panel_root = b.object(panel, "root");
    let badge_slot = b.object(panel, "badge");
    b.bind(panel, panel_root, "summary", |e| {
        e.if_else(
            |e| {
                e.own(p_expanded);
            },
            |e| {
                e.text("open");
            },
            |e| {
                e.text("closed");
            },
        );
    });
    b.bind(panel, panel_root, "banner", |e| {
        e.own(p_banner);
    });
    b.input(panel, panel_root, "active", boolean, |e| {
        e.own(p_expanded);
    });
    b.use_of(
        panel,
        badge_slot,
        Arm::Component(
            badge,
            &[ArmFill::Value(&|e| {
                e.if_else(
                    |e| {
                        e.own(p_expanded);
                    },
                    |e| {
                        e.text("yes");
                    },
                    |e| {
                        e.text("no");
                    },
                );
            })],
        ),
    );
    let plan = crate::load_plan(b.finish(), &Provides::nothing()).unwrap();

    let (open_state, open_nested, open_writes) = component_view(
        &plan,
        panel,
        &[(0, Value::text("hello"))],
        &[(0, Value::Bool(true))],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap();
    assert_eq!(open_state.slots, vec![Value::Bool(true), Value::text("hello")]);
    assert_eq!(find_set(&plan, &open_writes, "summary"), Some(&Value::text("open")));
    assert_eq!(find_set(&plan, &open_writes, "banner"), Some(&Value::text("hello")));
    assert!(open_writes.iter().any(|write| matches!(
        write,
        Write::Input { at, value, .. } if at.is_empty() && *value == Value::Bool(true)
    )));
    assert_eq!(open_nested.len(), 1);
    assert_eq!(open_nested[0].state.props, vec![Value::text("yes")]);
    assert_eq!(open_nested[0].state.slots, vec![Value::Bool(false)]);

    let (default_state, default_nested, default_writes) = component_view(
        &plan,
        panel,
        &[(0, Value::text("hello"))],
        &[],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap();
    assert_eq!(default_state.slots, vec![Value::Bool(false), Value::text("hello")]);
    assert_eq!(find_set(&plan, &default_writes, "summary"), Some(&Value::text("closed")));
    assert_eq!(find_set(&plan, &default_writes, "banner"), Some(&Value::text("hello")));
    assert!(default_writes.iter().any(|write| matches!(
        write,
        Write::Input { at, value, .. } if at.is_empty() && *value == Value::Bool(false)
    )));
    assert_eq!(default_nested.len(), 1);
    assert_eq!(default_nested[0].state.props, vec![Value::text("no")]);
    assert_eq!(default_nested[0].state.slots, vec![Value::Bool(false)]);

    // Later entry for the same slot wins, matching props.
    let (dup_state, _, dup_writes) = component_view(
        &plan,
        panel,
        &[(0, Value::text("hello"))],
        &[(0, Value::Bool(true)), (0, Value::Bool(false))],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap();
    assert_eq!(dup_state, default_state);
    assert_eq!(dup_writes, default_writes);
}

#[test]
fn component_view_refuses_wrong_kind_and_out_of_range_own_state_with_fault() {
    use crate::{Environment, Place as ViewPlace, component_view};
    let (plan, card, paywall, _, _) = stillwater_preview_plan();

    // Wrong kind for boolean own slot `details_open`.
    let fault = component_view(&plan, paywall, &[], &[(0, Value::text("yes"))], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::DoesNotFit);

    let fault = component_view(
        &plan,
        paywall,
        &[],
        &[(0, Value::number(1.0).unwrap())],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::DoesNotFit);

    // Position past the component's own state table (Paywall has 1 slot: 0).
    let fault = component_view(&plan, paywall, &[], &[(1, Value::Bool(true))], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::BadIndex { table: "component_slots" });

    let fault = component_view(
        &plan,
        paywall,
        &[],
        &[(u32::MAX, Value::Bool(true))],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::BadIndex { table: "component_slots" });

    // Component with no own slots refuses position 0.
    let fault = component_view(&plan, card, &[], &[(0, Value::Bool(true))], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::BadIndex { table: "component_slots" });

    // Invalid enum word for an enum own slot.
    let mut b = Builder::new("app", "enum-own", 1);
    let tab = b.enumeration(&["overview", "details"]);
    let comp = b.component("Tabs");
    b.own_slot(comp, "tab", tab, |e| {
        e.text("overview");
    });
    let enum_plan = crate::load_plan(b.finish(), &Provides::nothing()).unwrap();
    let fault = component_view(
        &enum_plan,
        comp,
        &[],
        &[(0, Value::text("settings"))],
        Environment::default(),
        ViewPlace::default(),
    )
    .unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::DoesNotFit);

    // Value nested past MAX_VALUE_DEPTH trips ValueLimit without panicking.
    let mut deep = Value::None;
    for _ in 0..40 {
        deep = Value::some(deep);
    }
    let fault = component_view(&plan, paywall, &[], &[(0, deep)], Environment::default(), ViewPlace::default()).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.trip.unwrap().kind, TripKind::ValueLimit);
}

#[test]
fn haptic_starting_action_counts_as_work_and_silent_is_unstarted() {
    use crate::{Effect, Ending, Event, EventKind, HapticPreset, MAX_HAPTICS_PER_STEP, Moment, Record, RecordId, Side, View, step};

    // 1. Non-silent haptic-only starting action counts as work -> emits Effect::Haptic + Finished, zero sends.
    let mut b = Builder::new("app", "haptic_start", 1);
    let act = b.action("buzz", &[], &[], |e| {
        e.text("selection");
        e.haptic(false);
    });
    let entry = b.entry(act, &[]);
    let plan = crate::load_plan(b.finish(), &Provides::nothing()).unwrap();
    let rec = Record::new(&plan, RecordId(1)).unwrap();
    let res = step(
        &plan,
        rec,
        View::default(),
        Event {
            plan: plan.name(),
            generation: 0,
            now: Moment(100),
            side: Side::Client,
            kind: EventKind::Start { entry, fields: vec![] },
        },
    );
    assert_eq!(res.record.ended(), Some(Ending::Finished));
    assert!(res.record.sends().is_empty(), "haptic must never write to record.sends");
    assert!(
        res.effects.contains(&Effect::Haptic {
            preset: HapticPreset::Selection,
            intensity: 1.0,
        }),
        "expected Effect::Haptic, got {:?}",
        res.effects
    );

    // 2. Silent (intensity 0.0) and unknown runtime preset emit no Effect::Haptic -> Unstarted.
    let mut b_silent = Builder::new("app", "haptic_silent", 1);
    let act_s = b_silent.action("silent", &[], &[], |e| {
        e.text("selection");
        e.number(0.0);
        e.haptic(true);
        e.text("not_a_preset");
        e.haptic(false);
    });
    let entry_s = b_silent.entry(act_s, &[]);
    let plan_s = crate::load_plan(b_silent.finish(), &Provides::nothing()).unwrap();
    let rec_s = Record::new(&plan_s, RecordId(2)).unwrap();
    let res_s = step(
        &plan_s,
        rec_s,
        View::default(),
        Event {
            plan: plan_s.name(),
            generation: 0,
            now: Moment(100),
            side: Side::Client,
            kind: EventKind::Start { entry: entry_s, fields: vec![] },
        },
    );
    assert_eq!(res_s.record.ended(), Some(Ending::Unstarted));
    assert!(!res_s.effects.iter().any(|e| matches!(e, Effect::Haptic { .. })));

    // 3. Clamping (>1.0 -> 1.0, <0 -> silent) and MAX_HAPTICS_PER_STEP = 16 cap without faulting.
    let mut b_cap = Builder::new("app", "haptic_cap", 1);
    let act_c = b_cap.action("many", &[], &[], |e| {
        e.text("light");
        e.number(1.8);
        e.haptic(true);
        e.text("heavy");
        e.number(-0.5);
        e.haptic(true);
        for _ in 0..20 {
            e.text("medium");
            e.number(0.4);
            e.haptic(true);
        }
    });
    let entry_c = b_cap.entry(act_c, &[]);
    let plan_c = crate::load_plan(b_cap.finish(), &Provides::nothing()).unwrap();
    let rec_c = Record::new(&plan_c, RecordId(3)).unwrap();
    let res_c = step(
        &plan_c,
        rec_c,
        View::default(),
        Event {
            plan: plan_c.name(),
            generation: 0,
            now: Moment(100),
            side: Side::Client,
            kind: EventKind::Start { entry: entry_c, fields: vec![] },
        },
    );
    assert_eq!(res_c.record.ended(), Some(Ending::Finished));
    let emitted: Vec<(HapticPreset, f32)> = res_c
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Haptic { preset, intensity } => Some((*preset, *intensity)),
            _ => None,
        })
        .collect();
    assert_eq!(emitted.len(), MAX_HAPTICS_PER_STEP);
    assert_eq!(emitted[0], (HapticPreset::Light, 1.0));
    assert_eq!(emitted[1], (HapticPreset::Medium, 0.4));
}

#[test]
fn haptic_component_action_and_root_prop_chain_emit_in_order() {
    use crate::{Effect, Event, EventKind, HapticPreset, Heard, Instance, Moment, Record, RecordId, Side, View, step};
    use primer_plan::{Does, ObjectId, Presentation, TAP_EVENT};

    let mut b = Builder::new("app", "haptic_comp", 1);
    let root_buy = b.action("buy", &[], &[], |e| {
        e.text("medium");
        e.number(0.85);
        e.haptic(true);
    });
    let comp = b.component("Card");
    let buy_prop = b.action_prop(comp, "buy", &[]);
    let pick = b.component_action(comp, "pick", &[], |e| {
        e.text("selection");
        e.haptic(false);
        e.call_prop(buy_prop, 0);
    });
    let tap_handler = b.on(comp, ObjectId(0), TAP_EVENT, &[], Does::Action(pick), &[]);
    let route = b.route("card", comp, Presentation::Push);
    b.fill_action(route, buy_prop, root_buy, &[]);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(open, &[]);
    let plan = crate::load_plan(b.finish(), &Provides::nothing()).unwrap();
    let rec = Record::new(&plan, RecordId(1)).unwrap();
    let opened = step(
        &plan,
        rec,
        View::default(),
        Event {
            plan: plan.name(),
            generation: 0,
            now: Moment(0),
            side: Side::Client,
            kind: EventKind::Start { entry, fields: vec![] },
        },
    );
    let tapped = step(
        &plan,
        opened.record,
        opened.view,
        Event {
            plan: plan.name(),
            generation: 0,
            now: Moment(10),
            side: Side::Client,
            kind: EventKind::Scene {
                instance: Instance(1),
                path: vec![],
                heard: Heard::Handler(tap_handler),
                values: vec![],
            },
        },
    );
    let emitted: Vec<(HapticPreset, f32)> = tapped
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Haptic { preset, intensity } => Some((*preset, *intensity)),
            _ => None,
        })
        .collect();
    assert_eq!(
        emitted,
        vec![(HapticPreset::Selection, 1.0), (HapticPreset::Medium, 0.85)]
    );
}

#[test]
fn component_haptic_stripped_when_chained_root_action_faults() {
    use crate::{Effect, Ending, Event, EventKind, Heard, Instance, Moment, Record, RecordId, Side, View, step};
    use primer_plan::{Does, ObjectId, Presentation, TAP_EVENT};

    let mut b = Builder::new("app", "haptic_comp_fault", 1);
    let num_ty = b.number();
    let slot = b.slot("x", num_ty, |e| {
        e.number(0.0);
    });
    let root_boom = b.action("boom", &[], &[slot], |e| {
        // Storing a string into a number slot trips ActionCheck and faults the root action
        // after the component action queued a haptic.
        e.text("wrong-type");
        e.store(slot);
    });
    let comp = b.component("Card");
    let boom_prop = b.action_prop(comp, "boom", &[]);
    let pick = b.component_action(comp, "pick", &[], |e| {
        e.text("selection");
        e.haptic(false);
        e.call_prop(boom_prop, 0);
    });
    let tap_handler = b.on(comp, ObjectId(0), TAP_EVENT, &[], Does::Action(pick), &[]);
    let route = b.route("card", comp, Presentation::Push);
    b.fill_action(route, boom_prop, root_boom, &[]);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(open, &[]);
    let plan = crate::load_plan(b.finish(), &Provides::nothing()).unwrap();
    let rec = Record::new(&plan, RecordId(1)).unwrap();
    let opened = step(
        &plan,
        rec,
        View::default(),
        Event {
            plan: plan.name(),
            generation: 0,
            now: Moment(0),
            side: Side::Client,
            kind: EventKind::Start { entry, fields: vec![] },
        },
    );
    let tapped = step(
        &plan,
        opened.record,
        opened.view,
        Event {
            plan: plan.name(),
            generation: 0,
            now: Moment(10),
            side: Side::Client,
            kind: EventKind::Scene {
                instance: Instance(1),
                path: vec![],
                heard: Heard::Handler(tap_handler),
                values: vec![],
            },
        },
    );
    assert!(
        matches!(tapped.record.ended, Some(Ending::Fault(_))),
        "expected faulting root action to end record with Fault, got {:?}",
        tapped.record.ended
    );
    let emitted: Vec<&Effect> = tapped
        .effects
        .iter()
        .filter(|e| matches!(e, Effect::Haptic { .. }))
        .collect();
    assert!(
        emitted.is_empty(),
        "faulted step must strip previously queued component haptics, got {emitted:?}"
    );
}
