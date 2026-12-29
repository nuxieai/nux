//! The checked-in vectors in `tests/vectors/`: each decodes to the value
//! this file builds by hand, and that value encodes to the same bytes. The
//! SDKs and the server share them: an encoder in another language is right
//! when it makes these bytes for these values.
//!
//! With `NUXIE_WIRE_WRITE_VECTORS=1` the test prints every vector, made
//! again from the values here, as a line `vector <name> <hex>`, and writes
//! it into the folder it runs beside before checking as usual. Write them
//! again whenever `WIRE_VERSION` moves; `tests/vectors/README.md` has the
//! commands, which turn the printed lines into the files when the build
//! pool ran the test on another machine.

use std::path::PathBuf;

use nux_machine::{
    Cause, Counts, Ending, EntryCounts, FactKnown, Failure, FailureCode, FaultCode, Folded, FoldedAt, HeldExposure, Id, Instance, Item,
    Known, Marks, Moment, MutationRecord, Out, Owed, OwedEntry, OwedTask, Presented, ReadRecord, RecordId, ResourceKnown,
    ResourceState, Saved, Sent, Tally, TaskRecord, TaskState, Told, Track, Waiting,
};
use primer_plan::{EntryId, ExternId, Number, PlanName, ReadId, RouteId, TaskId, Value};
use nux_wire::{
    HEADER_LEN, RECORD_WIRE_VERSION_V7, RECORD_WIRE_VERSION_V8, RecordWireVersion, WireError,
    decode_counts, decode_known, decode_marks, decode_saved, decode_tally, decode_value,
    encode_counts, encode_known, encode_marks, encode_saved, encode_saved_version, encode_tally,
    encode_value,
};

/// What a vector holds.
enum Held {
    Record(Saved),
    Counts(Counts),
    Marks(Marks),
    Known(Known),
    Value(Value),
    Tally(Tally),
}

impl Held {
    fn encode(&self) -> Result<Vec<u8>, WireError> {
        match self {
            Held::Record(saved) => encode_saved(saved),
            Held::Counts(counts) => encode_counts(counts),
            Held::Marks(marks) => encode_marks(marks),
            Held::Known(known) => encode_known(known),
            Held::Value(value) => encode_value(value),
            Held::Tally(tally) => encode_tally(tally),
        }
    }

    /// Whether `bytes` decode to what is held.
    fn decodes_from(&self, bytes: &[u8]) -> Result<bool, WireError> {
        Ok(match self {
            Held::Record(saved) => decode_saved(bytes)? == *saved,
            Held::Counts(counts) => decode_counts(bytes)? == *counts,
            Held::Marks(marks) => decode_marks(bytes)? == *marks,
            Held::Known(known) => decode_known(bytes)? == *known,
            Held::Value(value) => decode_value(bytes)? == *value,
            Held::Tally(tally) => decode_tally(bytes)? == *tally,
        })
    }
}

const PLAN: PlanName = PlanName(0x0123_4567_89ab_cdef);
const RECORD: RecordId = RecordId(42);
const START: i64 = 1_767_225_600_000; // 2026-01-01T00:00:00Z

fn at(seconds: i64) -> Moment {
    Moment(START + seconds * 1000)
}

fn number(value: f64) -> Value {
    Value::number(value).unwrap_or(Value::None)
}

fn fact(value: Value) -> FactKnown {
    FactKnown {
        value,
        changed: None,
        became_true: None,
    }
}

/// What a new record knows: one resource loading, one fact at its start,
/// `here` and `clear` false and never changed.
fn known_new() -> Known {
    Known {
        resources: vec![ResourceKnown {
            state: ResourceState::Loading,
            changed: None,
        }],
        facts: vec![fact(Value::Bool(false))],
        here: fact(Value::Bool(false)),
        clear: fact(Value::Bool(false)),
    }
}

/// A record not started: no entry, no step run, every slot at its start.
fn not_started() -> Saved {
    Saved {
        plan: PLAN,
        version: 3,
        id: RECORD,
        generation: 0,
        counter: 1,
        entry: None,
        slots: vec![number(0.0), Value::text(""), Value::List(Vec::new())],
        presented: Vec::new(),
        first_shown: None,
        ended: None,
        sends: Vec::new(),
        mutations: vec![MutationRecord::default()],
        reads: vec![ReadRecord::default()],
        now: None,
        known: known_new(),
        stamps: vec![None],
        tasks: vec![TaskRecord::default()],
        owed: Owed::default(),
        open: false,
        given: false,
        unsaid: false,
        held_exposures: Vec::new(),
        web_wait: None,
    }
}

fn id(counter: u64) -> Id {
    Id {
        record: RECORD,
        generation: 1,
        counter,
    }
}

/// A record started from entry 0 with a component up (route 1, instance 4,
/// shown at 2 seconds), a told send waiting delivery (made by task 0's
/// firing), a send into mutation 0 out and another waiting its turn, a read
/// answered and asked again, task 0 armed, and the entry's `do` owed.
fn shown_and_sending() -> Saved {
    Saved {
        plan: PLAN,
        version: 3,
        id: RECORD,
        generation: 1,
        counter: 9,
        entry: Some(EntryId(0)),
        slots: vec![number(2.5), Value::text("Ada"), Value::List(vec![Value::text("a"), Value::text("b")])],
        presented: vec![Presented {
            route: RouteId(1),
            instance: Instance(4),
        }],
        first_shown: Some(at(2)),
        ended: None,
        sends: vec![Sent {
            id: id(6),
            send: ExternId(2),
            fields: vec![Value::text("welcome"), number(1.0)],
            cause: Some(Cause {
                task: TaskId(0),
                armed: at(1),
                due: at(61),
                index: 0,
            }),
        }],
        mutations: vec![MutationRecord {
            value: Some(Value::Record(vec![Value::Bool(true)])),
            failure: None,
            out: vec![Out {
                id: id(7),
                ext: ExternId(1),
            }],
            waiting: vec![Waiting {
                ext: ExternId(1),
                arguments: vec![Value::text("next")],
            }],
        }],
        reads: vec![ReadRecord {
            value: Some(Value::Record(vec![number(12.0)])),
            answers: Some(Value::Record(vec![Value::text("us")])),
            failure: None,
            failed_for: None,
            out: Some(id(8)),
            out_for: Some(Value::Record(vec![Value::text("us")])),
            refresh: true,
            retry_attempts: 0,
            retry_at: None,
            retry_for: None,
        }],
        now: Some(at(3)),
        known: Known {
            resources: vec![ResourceKnown {
                state: ResourceState::Ready(Value::Record(vec![Value::Bool(true)])),
                changed: Some(at(1)),
            }],
            facts: vec![FactKnown {
                value: Value::Bool(true),
                changed: Some(at(1)),
                became_true: Some(at(1)),
            }],
            here: FactKnown {
                value: Value::Bool(true),
                changed: Some(at(0)),
                became_true: Some(at(0)),
            },
            clear: fact(Value::Bool(false)),
        },
        stamps: vec![Some(at(1))],
        tasks: vec![TaskRecord {
            state: TaskState::Armed {
                at: at(1),
                due: None,
            },
            fired: None,
            key: Some(Value::text("ada")),
        }],
        owed: Owed {
            entry: Some(OwedEntry {
                args: vec![Value::text("push")],
                from: at(0),
            }),
            tasks: vec![OwedTask {
                task: TaskId(0),
                from: at(1),
                armed: at(1),
                due: at(1),
            }],
        },
        open: true,
        given: false,
        unsaid: false,
        held_exposures: vec![HeldExposure {
            read: ReadId(0),
            send: ExternId(2),
            fields: vec![Value::text("headline")],
            cause: None,
        }],
        web_wait: None,
    }
}

/// The record above, ended: nothing presented, sent, out or owed.
fn ended(ending: Ending) -> Saved {
    let mut saved = shown_and_sending();
    saved.ended = Some(ending);
    saved.counter = 11;
    saved.now = Some(at(9));
    saved.presented = Vec::new();
    saved.sends = Vec::new();
    saved.mutations = vec![MutationRecord::default()];
    saved.reads = vec![ReadRecord::default()];
    saved.tasks = vec![TaskRecord {
        state: TaskState::Spent,
        fired: Some(at(61)),
        key: None,
    }];
    saved.owed = Owed::default();
    saved.open = false;
    saved.held_exposures = Vec::new();
    saved
}

/// A device's tally: told 2 for `count("offer_shown")` through its item
/// 4, and 0 for `count("offer_closed", within=7d)` through 4, both at 5
/// seconds; a closing
/// tracked at 10 seconds and said as item 6, and one at 20 seconds waiting
/// to be said; and `offer_shown`, which no row counts with a span, folded:
/// one track said as item 5 and one waiting.
fn tally() -> Tally {
    let closed = |at| Track {
        name: "offer_closed".to_owned(),
        at,
        item: Item::Numbered(6),
    };
    Tally {
        told: vec![
            Told {
                event: "offer_shown".to_owned(),
                within: None,
                number: 2,
                through: 4,
                at: at(5),
            },
            Told {
                event: "offer_closed".to_owned(),
                within: Some(7 * 24 * 60 * 60 * 1000),
                number: 0,
                through: 4,
                at: at(5),
            },
        ],
        own: vec![
            closed(at(10)),
            Track {
                item: Item::Waiting(id(9)),
                ..closed(at(20))
            },
        ],
        folded: vec![Folded {
            name: "offer_shown".to_owned(),
            numbered: vec![FoldedAt { number: 5, tracks: 1 }],
            waiting: vec![id(8)],
        }],
    }
}

/// A started record whose read is waiting in exponential backoff after
/// transient failures (encoded at record wire version 8).
fn read_retrying() -> Saved {
    let mut saved = shown_and_sending();
    saved.reads = vec![ReadRecord {
        value: Some(Value::Record(vec![number(12.0)])),
        answers: Some(Value::Record(vec![Value::text("us")])),
        failure: None,
        failed_for: None,
        out: None,
        out_for: None,
        refresh: true,
        retry_attempts: 2,
        retry_at: Some(at(5)),
        retry_for: Some(Value::Record(vec![Value::text("us")])),
    }];
    saved
}

fn vectors() -> Vec<(&'static str, Held)> {
    vec![
        ("record-not-started", Held::Record(not_started())),
        ("record-shown-and-sending", Held::Record(shown_and_sending())),
        ("record-read-retrying", Held::Record(read_retrying())),
        ("record-ended-finished", Held::Record(ended(Ending::Finished))),
        ("record-ended-exited", Held::Record(ended(Ending::Exited))),
        ("record-ended-fault", Held::Record(ended(Ending::Fault(FaultCode::RecordFull)))),
        (
            "record-ended-answered",
            Held::Record(ended(Ending::Answered(vec![Value::text("ok"), number(3.0)]))),
        ),
        (
            "record-ended-failed",
            Held::Record(ended(Ending::Failed(Failure {
                code: FailureCode::Timeout,
                reason: "slow".to_owned(),
                message: "It took too long.".to_owned(),
            }))),
        ),
        ("record-ended-unstarted", Held::Record(ended(Ending::Unstarted))),
        (
            "counts-open-window",
            Held::Counts(Counts {
                plan: PLAN,
                now: Some(at(5)),
                entries: vec![
                    EntryCounts {
                        starts: 2,
                        last_start: Some(at(0)),
                        first_shown: Some(at(2)),
                        open: true,
                        said: true,
                    },
                    EntryCounts::default(),
                ],
            }),
        ),
        (
            "marks",
            Held::Marks(Marks {
                held: vec![true, false, true],
            }),
        ),
        ("known", Held::Known(shown_and_sending().known)),
        ("tally", Held::Tally(tally())),
        ("value-number", Held::Value(number(-2.5))),
        ("value-bool", Held::Value(Value::Bool(true))),
        ("value-text", Held::Value(Value::text("héllo"))),
        ("value-none", Held::Value(Value::None)),
        ("value-some", Held::Value(Value::some(number(1.0)))),
        (
            "value-record",
            Held::Value(Value::Record(vec![Value::text("Ada"), number(36.0), Value::Bool(false)])),
        ),
        (
            "value-list",
            Held::Value(Value::List(vec![Value::Moment(START), Value::Moment(START + 1)])),
        ),
        ("value-duration", Held::Value(Value::Duration(-1500))),
        ("value-moment", Held::Value(Value::Moment(START))),
    ]
}

fn folder() -> PathBuf {
    PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR"))).join("tests/vectors")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn the_vectors_decode_to_their_values_and_encode_to_their_bytes() {
    let folder = folder();
    let write = std::env::var("NUXIE_WIRE_WRITE_VECTORS").as_deref() == Ok("1");
    // Every line before any check: a test the build pool runs elsewhere
    // may not write into the checkout, and the lines are what come back.
    if write {
        for (name, held) in vectors() {
            let encoded = held.encode().unwrap_or_else(|error| panic!("{name}: {error}"));
            println!("vector {name} {}", hex(&encoded));
            let _ = std::fs::write(folder.join(format!("{name}.bin")), &encoded);
        }
    }
    for (name, held) in vectors() {
        let path = folder.join(format!("{name}.bin"));
        let encoded = held.encode().unwrap_or_else(|error| panic!("{name}: {error}"));
        let kept = std::fs::read(&path).unwrap_or_else(|error| {
            panic!("{}: {error}; write the vectors with NUXIE_WIRE_WRITE_VECTORS=1", path.display())
        });
        assert_eq!(held.decodes_from(&kept), Ok(true), "{name}: the kept bytes decode to the value");
        assert!(kept == encoded, "{name}: the value encodes to the kept bytes\nkept    {}\nencoded {}", hex(&kept), hex(&encoded));
    }
}

/// Every file in the folder is a vector this test names, so none is left
/// behind when one is renamed.
#[test]
fn every_kept_vector_is_named_here() {
    let names: Vec<String> = vectors().into_iter().map(|(name, _)| format!("{name}.bin")).collect();
    let entries = std::fs::read_dir(folder()).unwrap_or_else(|error| panic!("{error}"));
    for entry in entries {
        let file = entry.unwrap_or_else(|error| panic!("{error}")).file_name();
        let file = file.to_string_lossy();
        if file.ends_with(".bin") {
            assert!(names.iter().any(|name| *name == file), "{file} is not a vector this test names");
        }
    }
}

fn body(value: &Value) -> Vec<u8> {
    let bytes = encode_value(value).unwrap_or_else(|error| panic!("{error}"));
    bytes.get(HEADER_LEN..).unwrap_or_default().to_vec()
}

/// A few values' bytes, written out by hand from the form in the crate's
/// doc, independent of the encoder.
#[test]
fn values_are_written_as_the_form_says() {
    assert_eq!(
        encode_value(&number(1.0)),
        Ok(vec![0x50, 0x52, 0x4d, 0x57, 0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0, 0xf0, 0x3f])
    );
    assert_eq!(body(&Value::Bool(false)), [0x02, 0x00]);
    assert_eq!(body(&Value::text("hi")), [0x03, 2, 0, 0, 0, b'h', b'i']);
    assert_eq!(body(&Value::None), [0x04]);
    assert_eq!(body(&Value::some(Value::None)), [0x05, 0x04]);
    assert_eq!(body(&Value::Record(vec![Value::None])), [0x06, 1, 0, 0, 0, 0x04]);
    assert_eq!(body(&Value::List(Vec::new())), [0x07, 0, 0, 0, 0]);
    assert_eq!(body(&Value::Duration(-1)), [0x09, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    assert_eq!(body(&Value::Moment(256)), [0x0a, 0, 1, 0, 0, 0, 0, 0, 0]);
}

/// A tally's bytes, written out by hand from the form in the crate's doc:
/// told once, one track waiting with its id, nothing folded.
#[test]
fn a_tally_is_written_as_the_form_says() {
    let tally = Tally {
        told: vec![Told {
            event: "a".to_owned(),
            within: Some(1),
            number: 2,
            through: 3,
            at: Moment(1),
        }],
        own: vec![Track {
            name: "a".to_owned(),
            at: Moment(256),
            item: Item::Waiting(Id {
                record: RecordId(1),
                generation: 2,
                counter: 3,
            }),
        }],
        folded: Vec::new(),
    };
    let mut expected = vec![0x50, 0x52, 0x4d, 0x57, 0x06, 0x07, 0x00];
    expected.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0, b'a', 1, 1, 0, 0, 0, 0, 0, 0, 0]);
    expected.extend_from_slice(&[2, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    expected.extend_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0, b'a', 0, 1, 0, 0, 0, 0, 0, 0, 2]);
    expected.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0]);
    expected.extend_from_slice(&[0, 0, 0, 0]);
    assert_eq!(encode_tally(&tally), Ok(expected.clone()));
    assert_eq!(decode_tally(&expected), Ok(tally));
}

/// A number is written by its bits: `-0.0` stays `-0.0` (which equality
/// alone would not show, since `-0.0 == 0.0`), and the largest, the
/// smallest and the smallest above zero come back exactly.
#[test]
fn numbers_are_written_by_their_bits() {
    for value in [-0.0, 0.0, f64::MAX, f64::MIN, f64::MIN_POSITIVE, 5e-324, -5e-324] {
        let Some(held) = Number::new(value) else {
            panic!("{value} is finite");
        };
        let bytes = body(&Value::Number(held));
        let mut expected = vec![0x01];
        expected.extend_from_slice(&value.to_bits().to_le_bytes());
        assert_eq!(bytes, expected, "{value:e}");
        let back = decode_value(&encode_value(&Value::Number(held)).unwrap_or_default());
        let Ok(Value::Number(back)) = back else {
            panic!("{value:e}: {back:?}");
        };
        assert_eq!(back.get().to_bits(), value.to_bits(), "{value:e}");
    }
}

/// A saved record encoded at wire version 3 (before `held_exposures` was added)
/// is refused cleanly with `UnknownVersion`.
#[test]
fn a_v3_saved_record_is_refused_with_unknown_version() {
    let saved = not_started();
    let v4 = encode_saved(&saved).unwrap_or_default();
    assert_eq!(v4.get(v4.len() - 5..), Some(&[0u8, 0, 0, 0, 0][..]));
    let mut v3 = v4[..v4.len() - 5].to_vec();
    v3[5] = 3;
    v3[6] = 0;
    assert_eq!(
        decode_saved(&v3),
        Err(WireError::UnknownVersion {
            found: 3,
            known: RECORD_WIRE_VERSION_V8,
        })
    );
}

#[test]
fn staged_v7_v8_dual_read_writer_gate_and_hostile_wire_checks() {
    // 1. Default V8 writer writes header v7 when all reads have zero retry state,
    //    and header v8 when any read carries active retry state.
    let plain = shown_and_sending();
    let plain_v8_default = encode_saved(&plain).expect("encodes plain");
    let plain_v7 = encode_saved_version(&plain, RecordWireVersion::V7).expect("V7 encodes plain");
    assert_eq!(plain_v8_default, plain_v7);
    assert_eq!(u16::from_le_bytes([plain_v7[5], plain_v7[6]]), RECORD_WIRE_VERSION_V7);
    assert_eq!(decode_saved(&plain_v7), Ok(plain.clone()));

    let retrying = read_retrying();
    let retrying_v8 = encode_saved_version(&retrying, RecordWireVersion::V8).expect("V8 encodes retrying");
    assert_eq!(u16::from_le_bytes([retrying_v8[5], retrying_v8[6]]), RECORD_WIRE_VERSION_V8);
    assert_eq!(decode_saved(&retrying_v8), Ok(retrying.clone()));

    // In-flight retry attempt (out=Some, retry_attempts=1, retry_at=None, retry_for=Some) also round-trips on v8.
    let mut inflight_retry = shown_and_sending();
    inflight_retry.reads[0].retry_attempts = 1;
    inflight_retry.reads[0].retry_at = None;
    inflight_retry.reads[0].retry_for = Some(Value::Record(vec![Value::text("us")]));
    let inflight_bytes = encode_saved(&inflight_retry).expect("encodes inflight retry");
    assert_eq!(u16::from_le_bytes([inflight_bytes[5], inflight_bytes[6]]), RECORD_WIRE_VERSION_V8);
    assert_eq!(decode_saved(&inflight_bytes), Ok(inflight_retry));

    // 2. Stage 1 V7 writer MUST refuse any active retry state (attempts, retry_at, or retry_for)
    //    so retry state is never silently dropped.
    assert_eq!(
        encode_saved_version(&retrying, RecordWireVersion::V7),
        Err(WireError::UnsupportedRetryState { version: RECORD_WIRE_VERSION_V7 })
    );
    for mutate in [
        (|r: &mut ReadRecord| r.retry_attempts = 1) as fn(&mut ReadRecord),
        |r| r.retry_at = Some(at(5)),
        |r| r.retry_for = Some(Value::Record(vec![Value::text("us")])),
    ] {
        let mut s = not_started();
        mutate(&mut s.reads[0]);
        assert_eq!(
            encode_saved_version(&s, RecordWireVersion::V7),
            Err(WireError::UnsupportedRetryState { version: RECORD_WIRE_VERSION_V7 })
        );
    }

    // 3. Hostile version checks: v6 and v9 rejected for Kind::Record; v8 rejected for non-Record kinds.
    for bad_ver in [0u16, 6, 9, u16::MAX] {
        let mut bad = plain_v7.clone();
        bad[5..7].copy_from_slice(&bad_ver.to_le_bytes());
        assert_eq!(
            decode_saved(&bad),
            Err(WireError::UnknownVersion {
                found: bad_ver,
                known: RECORD_WIRE_VERSION_V8,
            })
        );
    }
    let mut val_v8 = encode_value(&Value::Bool(true)).expect("encodes value");
    val_v8[5..7].copy_from_slice(&RECORD_WIRE_VERSION_V8.to_le_bytes());
    assert_eq!(
        decode_value(&val_v8),
        Err(WireError::UnknownVersion {
            found: RECORD_WIRE_VERSION_V8,
            known: nux_wire::WIRE_VERSION,
        })
    );

    // 4. Trailing bytes on a v7 record are rejected fail-closed.
    let mut trailing_v7 = plain_v7.clone();
    trailing_v7.push(0x00);
    assert_eq!(decode_saved(&trailing_v7), Err(WireError::Trailing { left: 1 }));

    // 5. Truncated v8 record (including inside the retry fields) fails closed.
    let mut minimal_v8 = not_started();
    minimal_v8.reads[0].retry_attempts = 1;
    minimal_v8.reads[0].retry_at = Some(at(5));
    minimal_v8.reads[0].retry_for = Some(Value::Record(vec![Value::text("us")]));
    let minimal_v8_bytes = encode_saved(&minimal_v8).expect("encodes minimal v8");
    for cut in 0..minimal_v8_bytes.len() {
        assert!(
            decode_saved(&minimal_v8_bytes[..cut]).is_err(),
            "truncated v8 record at {cut}/{} must fail",
            minimal_v8_bytes.len()
        );
    }

    // 6. Header v8 wrapping a v7 body (missing retry fields) fails closed.
    let mut v7_with_v8_header = plain_v7;
    v7_with_v8_header[5..7].copy_from_slice(&RECORD_WIRE_VERSION_V8.to_le_bytes());
    assert!(decode_saved(&v7_with_v8_header).is_err());
}

/// Wave B1: `WIRE_VERSION` MUST stay `7`, and persisted `TypeKind::TaggedEnum`
/// values (encoded as hybrid `Value::Record([Value::Text(tag), payload...])`)
/// round-trip losslessly over wire v7 and validate fail-closed against `Tables::fits`.
#[test]
fn wire_version_stays_7_and_round_trips_tagged_enum_state() {
    assert_eq!(nux_wire::WIRE_VERSION, 7, "Wave B1 MUST keep WIRE_VERSION at 7");

    let mut b = primer_plan::Builder::new("app", "tagged_wire", 1);
    let text = b.text();
    let num = b.number();
    let panel = b.tagged_enum(&[
        ("closed", &[]),
        ("creating", &[("draft", text), ("count", num)]),
    ]);
    let slot = b.slot("panel", panel, |e| {
        e.text("closed").record(1);
    });
    b.slot_saved(slot);
    let plan = primer_plan::Plan::load(b.finish(), &primer_plan::Provides::nothing()).unwrap();
    let t = plan.tables();

    let live_val = Value::Record(vec![
        Value::text("creating"),
        Value::text("Notes"),
        number(3.0),
    ]);
    assert!(t.fits(&live_val, panel), "valid tagged enum record must fit Tables::fits");

    // Round-trip inside a full Saved checkpoint on wire v7.
    let mut saved = not_started();
    saved.slots = vec![live_val.clone()];
    let bytes = encode_saved(&saved).expect("wire v7 encodes Saved with TaggedEnum record");
    assert_eq!(bytes[5], 7, "header wire version byte must remain 7");
    let decoded = decode_saved(&bytes).expect("wire v7 decodes Saved with TaggedEnum record");
    assert_eq!(decoded, saved);
    assert!(t.fits(&decoded.slots[0], panel));

    // Fail-closed `Tables::fits` rejections for forged/corrupted tagged enum records.
    for bad in [
        Value::Record(vec![]),
        Value::Record(vec![number(0.0)]),
        Value::Record(vec![Value::text("unknown_variant")]),
        Value::Record(vec![Value::text("closed"), Value::text("extra")]),
        Value::Record(vec![Value::text("creating"), Value::text("Notes")]),
        Value::Record(vec![Value::text("creating"), number(1.0), number(3.0)]),
        Value::text("closed"),
        Value::None,
    ] {
        assert!(!t.fits(&bad, panel), "invalid tagged enum value {bad:?} must fail Tables::fits");
    }

    // With a router present, `Tables::largest_kept` must also fail closed (`None`)
    // on non-record and malformed tagged-enum values (matching Lean `largestKept`).
    let mut br = primer_plan::Builder::new("app", "tagged_router_kept", 1);
    let _router = br.router("nav");
    let home_comp = br.component("Home");
    br.stack_route("home", "/", &[], home_comp, primer_plan::Presentation::Cover);
    let text_r = br.text();
    let panel_r = br.tagged_enum(&[("closed", &[]), ("creating", &[("draft", text_r)])]);
    let _slot_r = br.slot("panel", panel_r, |e| {
        e.text("closed").record(1);
    });
    let plan_r = primer_plan::Plan::load(br.finish(), &primer_plan::Provides::nothing()).unwrap();
    let tr = plan_r.tables();
    assert_eq!(tr.largest_kept(&Value::Record(vec![Value::text("closed")]), panel_r), Some(0));
    for bad in [
        Value::None,
        Value::text("closed"),
        Value::Record(vec![]),
        Value::Record(vec![Value::text("ghost")]),
        Value::Record(vec![Value::text("creating")]),
    ] {
        assert_eq!(
            tr.largest_kept(&bad, panel_r),
            None,
            "malformed/non-record tagged enum {bad:?} must fail closed in largest_kept"
        );
    }
}
