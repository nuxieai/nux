//! Bad bytes: each case the form names decodes to its own error, never a
//! panic, and never allocates from a length it has not checked against the
//! bytes left. A good plan cut short at every length, and with one byte
//! changed at every place, decodes to an error or to tables that encode to
//! those same bytes, without a panic.
//!
//! Allocation is counted per thread by this binary's allocator, so the
//! tests running beside one another do not count each other's.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use primer_plan::bytes::{PLAN_MAGIC, PREFIX_LEN, TagTable};
use primer_plan::limits::{MAX_PLAN_SIZE, MAX_VALUE_DEPTH};
use primer_plan::{
    Builder, BytesError, Detent, FieldId, Format, Instr, LoadError, MIN_READ_PLAN_FORMAT_VERSION, Number, PLAN_FORMAT_VERSION, Place, Plan, Presentation, Problem,
    Provides, RouterOp, RuleKind, RuleRow, Table, Tables, TaskSchedule, Value, decode_plan, encode_plan,
};

thread_local! {
    static NOW: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

fn grew(by: usize) {
    let _ = NOW.try_with(|now| {
        let next = now.get().saturating_add(by);
        now.set(next);
        let _ = PEAK.try_with(|peak| peak.set(peak.get().max(next)));
    });
}

fn shrank(by: usize) {
    let _ = NOW.try_with(|now| now.set(now.get().saturating_sub(by)));
}

// SAFETY: every call goes straight to the system allocator; the counting
// only touches this thread's own cells, which allocate nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let at = unsafe { System.alloc(layout) };
        if !at.is_null() {
            grew(layout.size());
        }
        at
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        unsafe { System.dealloc(at, layout) };
        shrank(layout.size());
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let moved = unsafe { System.realloc(at, layout, size) };
        if !moved.is_null() {
            shrank(layout.size());
            grew(size);
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The most bytes `run` allocated at once on this thread, past what was
/// held before it, and what it gave.
fn peak_of<T>(run: impl FnOnce() -> T) -> (usize, T) {
    let base = NOW.with(Cell::get);
    PEAK.with(|peak| peak.set(base));
    let result = run();
    (PEAK.with(Cell::get).saturating_sub(base), result)
}

/// What decoding `bytes` may allocate: a row in memory is a few dozen
/// bytes for each byte it took, and a list doubles its room as it grows.
fn allowance(bytes: usize) -> usize {
    256 * bytes + 64 * 1024
}

/// Decodes under the allocation count: never more than the allowance.
fn decode_counted(bytes: &[u8], what: &str) -> Result<Tables, BytesError> {
    let (peak, result) = peak_of(|| decode_plan(bytes));
    assert!(peak <= allowance(bytes.len()), "{what}: {peak} bytes allocated for {} bytes", bytes.len());
    result
}

/// A plan with a router, routes, detents, a swipe's control, a task with a
/// waiting condition, an entry, pools of every kind and a few values nested in one another.
fn rich() -> Tables {
    let mut b = Builder::new("Stillwater", "Paywall", 7);
    let text = b.text();
    let boolean = b.boolean();
    let nav = b.router("nav");
    let flag = b.slot("flag", boolean, |e| {
        e.boolean(false);
    });
    let home = b.component("Home");
    let detail = b.component("Detail");
    let title = b.value_prop(detail, "title", text);
    let start = b.stack_route("home", "/", &[], home, Presentation::Push);
    let shown = b.stack_route("detail", "/detail/:id", &["id"], detail, Presentation::Sheet);
    b.detent(shown, Detent::Medium).detent(shown, Detent::Points(320.0));
    b.swipe_control(shown, "close");
    b.stack_fill_value(shown, title, |e| {
        e.param(0).entry_param(0);
    });
    let begin = b.action("begin", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(start, 0);
        });
    });
    let raise = b.action("raise", &[], &[flag], |e| {
        e.boolean(true).store(flag);
    });
    let after = b.task(
        "after",
        |e| {
            e.slot(flag);
        },
        TaskSchedule::After(250),
        raise,
    );
    b.task_waits(after, |e| {
        e.slot(flag);
    });
    let entry = b.entry(begin, &[]);
    b.entry_on_event(entry, Place::Client, "opened");
    let mut t = b.finish();
    t.rules = [RuleKind::Required, RuleKind::Format(Format::Url), RuleKind::Least(2.0), RuleKind::Most(-0.5)]
        .map(|kind| RuleRow { field: FieldId(0), kind })
        .to_vec();
    t.data.push(Value::Record(vec![
        Value::text("héllo"),
        Value::some(Value::List(vec![Value::Number(Number::new(1.5).expect("finite")), Value::Moment(9)])),
    ]));
    t
}

/// The smallest plan's bytes with `code` and `data` as its pools.
fn with_pools(code: Vec<Instr>, data: Vec<Value>) -> Vec<u8> {
    let mut t = Builder::new("app", "x", 1).finish();
    t.code = code;
    t.data = data;
    encode_plan(&t).unwrap()
}

#[test]
fn fewer_bytes_than_the_prefix_are_cut_short() {
    let good = encode_plan(&rich()).unwrap();
    for length in 0..PREFIX_LEN {
        assert_eq!(decode_plan(&good[..length]), Err(BytesError::Truncated { needed: PREFIX_LEN, left: length }));
    }
}

#[test]
fn other_magic_or_another_version_is_refused_by_name() {
    let good = encode_plan(&rich()).unwrap();
    for at in 0..PLAN_MAGIC.len() {
        let mut bytes = good.clone();
        bytes[at] ^= 0x20;
        assert_eq!(decode_plan(&bytes), Err(BytesError::NotPlan));
    }
    let record = b"NUX\x01\x01\x00\x04";
    assert_eq!(decode_plan(record), Err(BytesError::NotPlan));
    // Versions outside Stage A's [MIN_READ_PLAN_FORMAT_VERSION..=PLAN_FORMAT_VERSION]
    // window are refused immediately.
    for version in [0, MIN_READ_PLAN_FORMAT_VERSION - 1, PLAN_FORMAT_VERSION + 1, u16::MAX] {
        let mut bytes = good.clone();
        bytes[4..PREFIX_LEN].copy_from_slice(&version.to_le_bytes());
        assert_eq!(decode_plan(&bytes), Err(BytesError::UnknownVersion { found: version, known: PLAN_FORMAT_VERSION }));
    }
}

/// A plan from before the Stage A dual-read window (`tests/previous/experience-view-arms.bin`)
/// is still refused by its version, while a genuine v33 fixture decodes cleanly during Stage A.
#[test]
fn a_plan_of_the_last_format_is_refused_by_its_version() {
    let kept = include_bytes!("previous/experience-view-arms.bin");
    let found = u16::from_le_bytes([kept[4], kept[5]]);
    assert!(found < MIN_READ_PLAN_FORMAT_VERSION, "tests/previous holds a pre-window plan");
    assert_eq!(decode_plan(kept), Err(BytesError::UnknownVersion { found, known: PLAN_FORMAT_VERSION }));

    // Stage A dual-read: genuine v33 plan decodes cleanly.
    let v33 = include_bytes!("previous/experience-view-arms-v33.bin");
    assert_eq!(u16::from_le_bytes([v33[4], v33[5]]), MIN_READ_PLAN_FORMAT_VERSION);
    let tables = decode_plan(v33).expect("Stage A dual-read decodes v33 fixture");
    assert!(!tables.uses_haptics());

    // A hostile v33 byte stream carrying v34-only `Instr::Haptic` (tag 78) is refused.
    let mut b = Builder::new("app", "haptic_v33_hostile", 1);
    let _act = b.action("tap", &[], &[], |e| {
        e.text("selection");
        e.haptic(false);
    });
    let mut forged = encode_plan(&b.finish()).unwrap();
    forged[4..PREFIX_LEN].copy_from_slice(&MIN_READ_PLAN_FORMAT_VERSION.to_le_bytes());
    assert_eq!(
        decode_plan(&forged),
        Err(BytesError::UnknownTag {
            table: primer_plan::bytes::TagTable::Instr,
            found: 78,
        })
    );
}

#[test]
fn a_good_plan_cut_at_every_length_is_cut_short() {
    let bytes = encode_plan(&rich()).unwrap();
    assert_eq!(decode_plan(&bytes), Ok(rich()));
    for length in 0..bytes.len() {
        match decode_counted(&bytes[..length], "cut") {
            Err(BytesError::Truncated { needed, left }) => assert!(needed > left, "at {length}: {needed} {left}"),
            other => panic!("cut at {length} of {}: {other:?}", bytes.len()),
        }
    }
}

/// A byte changed anywhere gives an error or tables; tables it gives
/// encode to exactly the changed bytes, since the form has one way to
/// write each thing.
#[test]
fn a_good_plan_with_any_byte_changed_never_panics() {
    let bytes = encode_plan(&rich()).unwrap();
    let mut decoded = 0;
    for at in 0..bytes.len() {
        for change in [0x01, 0x80, 0xff] {
            let mut bad = bytes.clone();
            bad[at] ^= change;
            if let Ok(tables) = decode_counted(&bad, "changed") {
                decoded += 1;
                let ver = u16::from_le_bytes([bad[4], bad[5]]);
                assert_eq!(primer_plan::encode_for_version(&tables, ver).as_ref(), Ok(&bad), "at {at} ^ {change:#x}");
            }
        }
    }
    assert!(decoded > 0, "some changes are still a plan's tables");
}

#[test]
fn a_length_past_the_bound_or_past_the_bytes_is_refused_before_room_is_made() {
    let good = encode_plan(&Builder::new("app", "x", 1).finish()).unwrap();
    // The first table's length follows the 18 bytes of the header's fields.
    let types = PREFIX_LEN + 18;
    let most = MAX_PLAN_SIZE;
    for (claim, expected) in [
        (u32::MAX, BytesError::TooLong { field: "types", length: u64::from(u32::MAX), most }),
        (most + 1, BytesError::TooLong { field: "types", length: u64::from(most) + 1, most }),
    ] {
        let mut bytes = good.clone();
        bytes[types..types + 4].copy_from_slice(&claim.to_le_bytes());
        assert_eq!(decode_counted(&bytes, "too long"), Err(expected));
    }
    let mut bytes = good.clone();
    bytes[types..types + 4].copy_from_slice(&most.to_le_bytes());
    assert!(matches!(decode_counted(&bytes, "past the bytes"), Err(BytesError::Truncated { .. })));

    // A value list claiming more items than bytes are left.
    let mut bytes = with_pools(Vec::new(), vec![Value::None]);
    bytes.pop();
    bytes.push(7);
    bytes.extend_from_slice(&60_000u32.to_le_bytes());
    assert!(matches!(decode_counted(&bytes, "list past the bytes"), Err(BytesError::Truncated { .. })));
}

#[test]
fn an_unknown_tag_is_refused_with_its_table() {
    // The kind is the header's last byte.
    let mut bytes = encode_plan(&Builder::new("app", "x", 1).finish()).unwrap();
    bytes[PREFIX_LEN + 17] = 9;
    assert_eq!(decode_plan(&bytes), Err(BytesError::UnknownTag { table: TagTable::PlanKind, found: 9 }));

    // The last instruction's tag is just before the data pool's length.
    // Tag 8 is retired.
    for found in [0, 8, 200, 255] {
        let mut bytes = with_pools(vec![Instr::Not], Vec::new());
        let at = bytes.len() - 5;
        bytes[at] = found;
        assert_eq!(decode_plan(&bytes), Err(BytesError::UnknownTag { table: TagTable::Instr, found }));
    }
    let mut bytes = with_pools(vec![Instr::Env(primer_plan::EnvField::Dark)], Vec::new());
    let at = bytes.len() - 5;
    bytes[at] = 0;
    assert_eq!(decode_plan(&bytes), Err(BytesError::UnknownTag { table: TagTable::EnvField, found: 0 }));
    // The first number past the last field (`EnvField::BottomInset` = 35).
    bytes[at] = 36;
    assert_eq!(decode_plan(&bytes), Err(BytesError::UnknownTag { table: TagTable::EnvField, found: 36 }));
    let mut bytes = with_pools(vec![Instr::Router(RouterOp::Push)], Vec::new());
    let at = bytes.len() - 5;
    bytes[at] = 0;
    assert_eq!(decode_plan(&bytes), Err(BytesError::UnknownTag { table: TagTable::RouterOp, found: 0 }));

    // A rule's kind and its format: the one byte where a plan with a rule
    // of the email form and one of the tel form differ is the format, and
    // the byte before it the kind.
    let with_format = |format| {
        let mut t = Builder::new("app", "x", 1).finish();
        t.rules = vec![RuleRow { field: FieldId(0), kind: RuleKind::Format(format) }];
        encode_plan(&t).unwrap()
    };
    let (email, tel) = (with_format(Format::Email), with_format(Format::Tel));
    let differ: Vec<usize> = (0..email.len()).filter(|&at| email[at] != tel[at]).collect();
    assert_eq!(differ.len(), 1);
    let format = differ[0];
    for found in [0, 4, 255] {
        let mut bytes = email.clone();
        bytes[format] = found;
        assert_eq!(decode_plan(&bytes), Err(BytesError::UnknownTag { table: TagTable::Format, found }));
    }
    for found in [0, 5, 255] {
        let mut bytes = email.clone();
        bytes[format - 1] = found;
        assert_eq!(decode_plan(&bytes), Err(BytesError::UnknownTag { table: TagTable::RuleKind, found }));
    }
    let mut bytes = with_pools(vec![Instr::Valid(primer_plan::TypeId(0)), Instr::Problem(FieldId(0))], Vec::new());
    assert_eq!(decode_plan(&bytes).map(|t| t.code), Ok(vec![Instr::Valid(primer_plan::TypeId(0)), Instr::Problem(FieldId(0))]));
    let at = bytes.len() - 9;
    bytes[at] = 79;
    assert_eq!(decode_plan(&bytes), Err(BytesError::UnknownTag { table: TagTable::Instr, found: 79 }));

    // A value's tag is the data pool's last byte. Tag 8 is retired.
    for found in [0, 8, 11, 255] {
        let mut bytes = with_pools(Vec::new(), vec![Value::None]);
        let at = bytes.len() - 1;
        bytes[at] = found;
        assert_eq!(decode_plan(&bytes), Err(BytesError::UnknownTag { table: TagTable::Value, found }));
    }
}

#[test]
fn a_value_too_deep_is_refused() {
    let nested = |depth: u32| {
        let mut bytes = with_pools(Vec::new(), vec![Value::None]);
        bytes.pop();
        for _ in 1..depth {
            bytes.push(5);
        }
        bytes.push(4);
        bytes
    };
    assert!(decode_plan(&nested(MAX_VALUE_DEPTH)).is_ok());
    for depth in [MAX_VALUE_DEPTH + 1, 100_000] {
        assert_eq!(decode_counted(&nested(depth), "deep"), Err(BytesError::TooDeep { most: MAX_VALUE_DEPTH }));
    }
}

#[test]
fn a_bad_flag_text_or_number_is_refused_and_bytes_after_the_end_are_left_over() {
    let good = encode_plan(&Builder::new("app", "x", 1).finish()).unwrap();

    let mut bytes = good.clone();
    bytes[PREFIX_LEN + 16] = 2;
    assert_eq!(decode_plan(&bytes), Err(BytesError::BadFlag { found: 2 }));

    // The last string's last byte comes before the code and data lengths.
    let mut bytes = good.clone();
    let at = bytes.len() - 9;
    bytes[at] = 0xff;
    assert_eq!(decode_plan(&bytes), Err(BytesError::BadText));

    let mut bytes = with_pools(Vec::new(), vec![Value::Number(Number::ZERO)]);
    let at = bytes.len() - 8;
    let bits = f64::NAN.to_bits();
    bytes[at..].copy_from_slice(&bits.to_le_bytes());
    assert_eq!(decode_plan(&bytes), Err(BytesError::BadNumber { bits }));

    let mut bytes = good;
    bytes.push(0);
    assert_eq!(decode_plan(&bytes), Err(BytesError::Trailing { left: 1 }));
}

/// A fact answering `count` of `nuxie/person`, given `arguments`, as bytes.
fn counting(arguments: &[Value]) -> Vec<u8> {
    let mut b = Builder::new("app", "x", 1);
    let number = b.number();
    let text = b.text();
    let duration = b.duration();
    let within = b.optional(duration);
    let fact = b.fact("count(\"opened\")", number, Value::number(0.0).unwrap());
    b.fact_call(fact, "nuxie/person", "count", &[("event", text), ("within", within)], arguments);
    encode_plan(&b.finish()).unwrap()
}

/// What the loader says of the plan in `bytes`, which decode.
fn loaded(bytes: &[u8]) -> Result<Plan, LoadError> {
    Plan::load(decode_plan(bytes).unwrap(), &Provides::nothing())
}

fn refused_call(bytes: &[u8], problem: Problem, what: &str) {
    match loaded(bytes) {
        Err(LoadError::Malformed(m)) => {
            assert_eq!((m.table, m.row, m.field, m.problem), (Table::Facts, 0, "call.arguments", problem), "{what}: {m}");
        }
        other => panic!("{what}: expected a malformed call, got {other:?}"),
    }
}

/// A call's arguments are values of the data pool, which decode whatever
/// they hold: the loader refuses an argument that does not fit its
/// parameter, and arguments that are not one for each parameter. The bytes
/// of the event's name changed to a number decode, and do not load.
#[test]
fn a_calls_argument_that_does_not_fit_decodes_and_is_refused_by_the_loader() {
    let good = counting(&[Value::text("opened"), Value::None]);
    assert!(loaded(&good).is_ok());
    assert!(loaded(&counting(&[Value::text("opened"), Value::Duration(7 * 86_400_000)])).is_ok());

    // The data pool ends with the arguments: the text `opened`, then `none`.
    let mut name = vec![3];
    name.extend_from_slice(&6u32.to_le_bytes());
    name.extend_from_slice(b"opened");
    name.push(4);
    assert!(good.ends_with(&name), "the arguments end the bytes");
    let mut bytes = good[..good.len() - name.len()].to_vec();
    bytes.push(1);
    bytes.extend_from_slice(&1.0f64.to_bits().to_le_bytes());
    bytes.push(4);
    refused_call(&bytes, Problem::WrongKind, "a number for the event's name");

    for (arguments, problem, what) in [
        (vec![Value::text("opened"), Value::some(Value::Duration(1))], Problem::WrongKind, "a span held in `some`"),
        (vec![Value::text("opened"), Value::text("7d")], Problem::WrongKind, "a text for the span"),
        (vec![Value::text("opened")], Problem::WrongCount, "one argument for two parameters"),
        (vec![Value::text("opened"), Value::None, Value::None], Problem::WrongCount, "three arguments for two parameters"),
    ] {
        refused_call(&counting(&arguments), problem, what);
    }
}

/// A task's waiting condition is an optional: its mark is refused when it
/// is neither `0` nor `1`, and a mark of `1` must be followed by a body.
/// The mark is the first byte where a plan whose task has none and the
/// same plan whose task has one differ.
#[test]
fn a_task_s_waiting_condition_is_an_optional_and_its_mark_is_checked() {
    let plan = |waits: bool| {
        let mut b = Builder::new("app", "x", 1);
        let boolean = b.boolean();
        let flag = b.slot("flag", boolean, |e| {
            e.boolean(false);
        });
        let ping = b.action("ping", &[], &[], |_| {});
        let task = b.task("t", |e| {
            e.slot(flag);
        }, TaskSchedule::Change, ping);
        if waits {
            b.task_waits(task, |e| {
                e.slot(flag);
            });
        }
        b.finish()
    };
    let standing = encode_plan(&plan(false)).unwrap();
    let waiting = encode_plan(&plan(true)).unwrap();
    let mark = standing.iter().zip(&waiting).position(|(a, b)| a != b).unwrap();
    assert_eq!((standing[mark], waiting[mark]), (0, 1));
    assert_eq!(decode_plan(&waiting).unwrap().tasks[0].waits, plan(true).tasks[0].waits);
    assert_eq!(decode_plan(&standing).unwrap().tasks[0].waits, None);
    let mut bytes = standing.clone();
    bytes[mark] = 2;
    assert_eq!(decode_plan(&bytes), Err(BytesError::BadFlag { found: 2 }));
    // A mark of `1` with no body after it reads what follows as the body,
    // and the plan no longer comes out whole.
    let mut bytes = standing;
    bytes[mark] = 1;
    assert!(decode_plan(&bytes).is_err());
}
