//! Section 6: `begin` asks its questions in order and declines without
//! counting, one record of a program at a time; `noted` takes in a record's
//! notes; `goal` meets a window once, closes it at its close, asks to look
//! again at the right moment, gives each condition its own budget and
//! returns a fault, never part of a pass; counts load or are refused by
//! their table, every bound at its limit and one past, windows counted over
//! all entries; counts far past every limit are refused without being
//! copied; a new record starts with what its host knows; and on counts that
//! load, `begin`, `goal` and `noted` never panic and return counts that load
//! again as themselves.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};

use nux_machine::{
    Held, HeldAnswer, ReadRecord, FailureCode, Begun, Counts, Declined, Effect, Ending, EntryCounts, Event, EventKind, FaultCode, Known, KnownFact, KnownItem, Marks,
    Moment, NoteKind, Offered, Record, RecordId, SentId, Side, Taken, TaskState, Trigger, View, begin, begin_at_rest,
    load_plan, noted, rested, step, take_ending, unstarted,
};
use primer_plan::limits::MAX_STARTS;
use primer_plan::{
    Builder, Emitter, EntryId, FactId, Frequency, LoadError, On, Place, Plan, PlanName,
    Presentation, Problem, Provides, ReadId, RowId, Table, TaskId, TaskSchedule, Value,
};

/// Counts the bytes this thread allocates, so a test can say a call copied
/// nothing it was handed.
struct Counting;

thread_local! {
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: every call goes straight to `System`; the count is a plain
// thread-local cell with a const initializer, which allocates nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATED.try_with(|n| n.set(n.get().saturating_add(layout.size())));
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATED.try_with(|n| n.set(n.get().saturating_add(new_size)));
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// What `f` returns and the bytes it allocated on this thread.
fn allocating<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCATED.with(Cell::get);
    let out = f();
    (out, ALLOCATED.with(Cell::get).saturating_sub(before))
}

const DAY: i64 = 86_400_000;
const GO: EntryId = EntryId(0);
const QUIET: EntryId = EntryId(1);
const GREET: EntryId = EntryId(2);
const WEEKLY: EntryId = EntryId(3);
const VIP: FactId = FactId(0);

/// The plan the rules are tried on:
///
/// - e0 `on event "go"` on the client, `do open` (it presents) with no
///   `within`;
/// - e1 `on event "quiet"` on the server, `once`, `if vip`, `do quiet` (it
///   exits);
/// - e2 `on api`, on the server, `do greet(name: text)`;
/// - e3 `on becomes vip` on the client, `every 7d`, `do quiet`.
fn plan() -> Plan {
    let mut b = Builder::new("app", "begin", 1);
    let boolean = b.boolean();
    let text = b.text();
    let vip = b.fact("vip", boolean, Value::Bool(false));
    let _bought = b.fact("bought", boolean, Value::Bool(false));
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let quiet = b.action("quiet", &[], &[], |e| {
        e.exit();
    });
    let greet = b.action("greet", &[("name", text)], &[], |e| {
        e.exit();
    });
    let go = b.entry(open, &[]);
    b.entry_on_event(go, Place::Client, "go");
    let q = b.entry(quiet, &[]);
    b.entry_on_event(q, Place::Server, "quiet")
        .entry_frequency(q, Frequency::Once)
        .entry_if(q, |e| {
            e.fact(vip);
        });
    let g = b.entry(greet, &[]);
    b.entry_on(g, Place::Server, On::Api);
    let w = b.entry(quiet, &[]);
    b.entry_on(w, Place::Client, On::Becomes(vip))
        .entry_frequency(w, Frequency::Every(7 * DAY));
    load_plan(b.finish(), &Provides::nothing()).expect("the plan loads")
}

/// What the host knows at the start, `here` and `clear` true from 0.
fn known(plan: &Plan) -> Known {
    let mut k = Known::start(plan.tables()).unwrap();
    for fact in [KnownFact::Here, KnownFact::Clear] {
        k.learn(item(fact, true, 0));
    }
    k
}

fn item(fact: KnownFact, value: bool, at: i64) -> KnownItem {
    KnownItem::Fact {
        fact,
        value: Value::Bool(value),
        changed: Moment(at),
        became_true: value.then_some(Moment(at)),
    }
}

fn with(mut k: Known, fact: KnownFact, value: bool, at: i64) -> Known {
    k.learn(item(fact, value, at));
    k
}

fn event(name: &str) -> Trigger {
    Trigger::Event {
        name: name.to_owned(),
        fields: vec![],
    }
}

fn vip(value: bool) -> Trigger {
    Trigger::Fact { fact: VIP, value }
}

fn decided(
    plan: &Plan,
    counts: &Counts,
    known: &Known,
    entry: EntryId,
    trigger: &Trigger,
    side: Side,
    now: i64,
) -> Result<(), Declined> {
    begin(plan, counts, known, &Held::default(), entry, trigger, side, Moment(now), RecordId(0), None).map(|_| ())
}

/// The counts after a note that must change them.
fn note(plan: &Plan, counts: &Counts, entry: EntryId, kind: NoteKind, now: i64) -> Counts {
    noted(plan, counts, entry, kind, Moment(now)).unwrap_or_else(|| panic!("{kind:?} changed nothing"))
}

/// The counts after a start of `entry` at `now`, which must start, and
/// its `started` note, taken in as a host takes it: the start counted.
fn started(plan: &Plan, counts: &Counts, entry: EntryId, trigger: &Trigger, side: Side, now: i64) -> Counts {
    let opened = begin(plan, counts, &known(plan), &Held::default(), entry, trigger, side, Moment(now), RecordId(0), None)
        .unwrap_or_else(|why| panic!("{why:?}"))
        .counts;
    note(plan, &opened, entry, NoteKind::Started, now)
}

#[test]
fn begin_asks_in_section_6s_order() {
    let p = plan();
    let k = known(&p);
    let fresh = Counts::new(&p);
    // Counts for another plan, before anything else.
    let other = Counts {
        plan: PlanName(1),
        ..fresh.clone()
    };
    assert_eq!(decided(&p, &other, &k, GO, &vip(true), Side::Server, 0), Err(Declined::Counts));
    assert_eq!(decided(&p, &fresh, &k, EntryId(9), &event("go"), Side::Client, 0), Err(Declined::Counts));
    // Not its trigger, before the side.
    assert_eq!(decided(&p, &fresh, &k, GO, &event("quiet"), Side::Server, 0), Err(Declined::NotItsTrigger));
    assert_eq!(decided(&p, &fresh, &k, GO, &vip(true), Side::Client, 0), Err(Declined::NotItsTrigger));
    assert_eq!(decided(&p, &fresh, &k, WEEKLY, &vip(false), Side::Client, 0), Err(Declined::NotItsTrigger));
    // The side, before what is known.
    let later = with(k.clone(), KnownFact::Here, true, 50);
    assert_eq!(decided(&p, &fresh, &later, GO, &event("go"), Side::Server, 10), Err(Declined::OtherSide));
    // What is known holds at `now`, before the fields.
    assert_eq!(decided(&p, &fresh, &later, GREET, &Trigger::Api { fields: vec![] }, Side::Server, 10), Err(Declined::Known));
    // The fields, before the `if`.
    assert_eq!(decided(&p, &fresh, &k, GREET, &Trigger::Api { fields: vec![] }, Side::Server, 10), Err(Declined::Fields));
    let wrong = Trigger::Api {
        fields: vec![Value::Bool(true)],
    };
    assert_eq!(decided(&p, &fresh, &k, GREET, &wrong, Side::Server, 10), Err(Declined::Fields));
    let named = Trigger::Api {
        fields: vec![Value::text("ana")],
    };
    assert_eq!(decided(&p, &fresh, &k, GREET, &named, Side::Server, 10), Ok(()));
    // The `if`, before the frequency.
    let once = Counts {
        entries: {
            let mut e = fresh.entries.clone();
            e[1] = EntryCounts {
                starts: 1,
                last_start: Some(Moment(0)),
                ..EntryCounts::default()
            };
            e
        },
        now: Some(Moment(0)),
        ..fresh.clone()
    };
    assert_eq!(decided(&p, &once, &k, QUIET, &event("quiet"), Side::Server, 10), Err(Declined::If));
    let vip_known = with(k.clone(), KnownFact::Fact(VIP), true, 5);
    assert_eq!(decided(&p, &once, &vip_known, QUIET, &event("quiet"), Side::Server, 10), Err(Declined::Once));
    assert_eq!(decided(&p, &fresh, &vip_known, QUIET, &event("quiet"), Side::Server, 10), Ok(()));
    // The frequency, before an open record.
    let open = started(&p, &fresh, WEEKLY, &vip(true), Side::Client, 0);
    assert_eq!(decided(&p, &open, &k, WEEKLY, &vip(true), Side::Client, DAY), Err(Declined::TooSoon));
    assert_eq!(decided(&p, &open, &k, WEEKLY, &vip(true), Side::Client, 7 * DAY), Err(Declined::Open));
    // `here`, then `clear`, last of all but room.
    let away = with(with(k.clone(), KnownFact::Here, false, 1), KnownFact::Clear, false, 1);
    assert_eq!(decided(&p, &fresh, &away, GO, &event("go"), Side::Client, 10), Err(Declined::NotHere));
    let here = with(away, KnownFact::Here, true, 2);
    assert_eq!(decided(&p, &fresh, &here, GO, &event("go"), Side::Client, 10), Err(Declined::NotClear));
    assert_eq!(decided(&p, &fresh, &k, GO, &event("go"), Side::Client, 10), Ok(()));
}

#[test]
fn a_start_is_a_new_records_start_with_the_triggers_fields_and_is_counted() {
    let p = plan();
    let named = Trigger::Api {
        fields: vec![Value::text("ana")],
    };
    let begun = begin(&p, &Counts::new(&p), &known(&p), &Held::default(), GREET, &named, Side::Server, Moment(40), RecordId(0), None).unwrap();
    assert_eq!(begun.event.now, Moment(40));
    assert_eq!(begun.event.side, Side::Server);
    assert_eq!(begun.event.plan, p.name());
    assert_eq!(begun.event.generation, 0);
    assert_eq!(
        begun.event.kind,
        EventKind::Start {
            entry: GREET,
            fields: vec![Value::text("ana")],
        }
    );
    // `begin` opens the entry and counts nothing; the `started` note counts
    // the start.
    let e = &begun.counts.entries[2];
    assert_eq!((e.starts, e.last_start, e.first_shown, e.open, e.said), (0, None, None, true, false));
    assert_eq!(begun.counts.now, Some(Moment(40)));
    assert_eq!(Counts::load(&p, begun.counts.clone()), Ok(begun.counts.clone()));
    let counted = note(&p, &begun.counts, GREET, NoteKind::Started, 40);
    let e = &counted.entries[2];
    assert_eq!((e.starts, e.last_start, e.first_shown, e.open, e.said), (1, Some(Moment(40)), None, true, true));
    let w = started(&p, &Counts::new(&p), WEEKLY, &vip(true), Side::Client, 3);
    assert_eq!(Counts::load(&p, w.clone()), Ok(w));
}

#[test]
fn every_starts_again_at_exactly_its_period_and_saturates_at_the_end_of_time() {
    let p = plan();
    let k = known(&p);
    let first = started(&p, &Counts::new(&p), WEEKLY, &vip(true), Side::Client, 0);
    let ended = note(&p, &first, WEEKLY, NoteKind::Ended, 1);
    assert_eq!(decided(&p, &ended, &k, WEEKLY, &vip(true), Side::Client, 7 * DAY - 1), Err(Declined::TooSoon));
    assert_eq!(decided(&p, &ended, &k, WEEKLY, &vip(true), Side::Client, 7 * DAY), Ok(()));
    // A last start near the end: its period saturates at the last moment.
    let near = i64::MAX - DAY;
    let late = started(&p, &Counts::new(&p), WEEKLY, &vip(true), Side::Client, near);
    let late = note(&p, &late, WEEKLY, NoteKind::Ended, near);
    assert_eq!(decided(&p, &late, &k, WEEKLY, &vip(true), Side::Client, i64::MAX - 1), Err(Declined::TooSoon));
    assert_eq!(decided(&p, &late, &k, WEEKLY, &vip(true), Side::Client, i64::MAX), Ok(()));
}

#[test]
fn a_declined_begin_counts_nothing_and_an_ended_record_lets_the_next_start() {
    let p = plan();
    let k = known(&p);
    let first = started(&p, &Counts::new(&p), GO, &event("go"), Side::Client, 0);
    assert_eq!(decided(&p, &first, &k, GO, &event("go"), Side::Client, 5), Err(Declined::Open));
    let ended = note(&p, &first, GO, NoteKind::Ended, 6);
    assert!(!ended.entries[0].open);
    let second = started(&p, &ended, GO, &event("go"), Side::Client, 7);
    assert_eq!(second.entries[0].starts, 2);
}

/// One record of a program at a time, whichever entry started it: while
/// e0's record is open every other entry declines, on either side, and
/// once it ends the next starts.
#[test]
fn an_open_record_of_one_entry_declines_every_other_entry() {
    let p = plan();
    let k = with(known(&p), KnownFact::Fact(VIP), true, 0);
    let named = Trigger::Api {
        fields: vec![Value::text("ana")],
    };
    let first = started(&p, &Counts::new(&p), GO, &event("go"), Side::Client, 0);
    assert_eq!(decided(&p, &first, &k, GREET, &named, Side::Server, 5), Err(Declined::Open));
    assert_eq!(decided(&p, &first, &k, QUIET, &event("quiet"), Side::Server, 5), Err(Declined::Open));
    assert_eq!(decided(&p, &first, &k, WEEKLY, &vip(true), Side::Client, 5), Err(Declined::Open));
    let ended = note(&p, &first, GO, NoteKind::Ended, 6);
    assert_eq!(decided(&p, &ended, &k, GREET, &named, Side::Server, 7), Ok(()));
}

#[test]
fn only_a_do_that_needs_a_client_with_no_within_waits_for_here_and_clear() {
    let p = plan();
    let away = with(with(known(&p), KnownFact::Here, false, 1), KnownFact::Clear, false, 1);
    // `quiet` exits: it needs no client.
    let vip_away = with(away.clone(), KnownFact::Fact(VIP), true, 1);
    assert_eq!(decided(&p, &Counts::new(&p), &vip_away, QUIET, &event("quiet"), Side::Server, 2), Ok(()));
    // `open` presents: with a `within` it starts while away.
    let mut b = Builder::new("app", "begin within", 1);
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let go = b.entry(open, &[]);
    b.entry_on_event(go, Place::Client, "go").entry_within(go, DAY);
    let within = load_plan(b.finish(), &Provides::nothing()).unwrap();
    let away = with(
        with(Known::start(within.tables()).unwrap(), KnownFact::Here, false, 1),
        KnownFact::Clear,
        false,
        1,
    );
    assert_eq!(decided(&within, &Counts::new(&within), &away, GO, &event("go"), Side::Client, 2), Ok(()));
}

/// The plan a join is tried on: e0 `on event "go"` on the client, `once`,
/// `if vip`, `do show(name: text)`, which presents, with no `within`; e1
/// `on event "other"` on the client, `do show(name)`.
fn joining() -> Plan {
    let mut b = Builder::new("app", "join", 1);
    let boolean = b.boolean();
    let text = b.text();
    let vip = b.fact("vip", boolean, Value::Bool(false));
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let show = b.action("show", &[("name", text)], &[], |e| {
        e.go(route, false);
    });
    let go = b.entry(show, &[]);
    b.entry_on_event(go, Place::Client, "go")
        .entry_frequency(go, Frequency::Once)
        .entry_if(go, |e| {
            e.fact(vip);
        });
    let other = b.entry(show, &[]);
    b.entry_on_event(other, Place::Client, "other");
    load_plan(b.finish(), &Provides::nothing()).expect("the plan loads")
}

fn named(name: &str, who: &str) -> Trigger {
    Trigger::Event {
        name: name.to_owned(),
        fields: vec![Value::text(who)],
    }
}

/// The server's record of e0, forwarded from another client's start with
/// `vip` known, given out as a copy; the counts after that start.
fn offered(p: &Plan, k: &Known, ended_here: bool) -> (Offered, Counts) {
    let (mut server, counts, _) =
        Record::forwarded(p, &Counts::new(p), RecordId(5), k, &Held::default(), GO, vec![Value::text("ana")], false, Moment(1)).unwrap();
    let copy = server.give(p).unwrap();
    // The server's record is open, so it is not marked, and the copy is open
    // as it is (working choice 24).
    assert!(!server.is_given() && copy.is_open());
    (Offered { record: copy, ended_here, given: Vec::new() }, counts)
}

/// Section 6's join: a trigger for the offered entry, past its `if`, joins
/// the copy; `once` and an open record are not asked, `here` and `clear`
/// are. A different entry, a Client Experience this client ended, or an
/// `if` that is false gives today's answer.
#[test]
fn a_trigger_for_the_offered_entry_joins_the_copy() {
    let p = joining();
    let k = with(known(&p), KnownFact::Fact(VIP), true, 0);
    let (out, counts) = offered(&p, &k, false);
    // A `once` entry that already started, with its record open: it joins.
    assert_eq!((counts.entries[0].starts, counts.entries[0].open), (1, true));
    let joined = begin(&p, &counts, &k, &Held::default(), GO, &named("go", "bo"), Side::Client, Moment(10), RecordId(6), Some(&out)).unwrap();
    assert!(joined.joined);
    // The `arrive` carries what this host holds of its own: `here` and
    // `clear`, true from 0 (`vip` is not holder-owned).
    assert_eq!(joined.event.kind, EventKind::Arrive {
        items: vec![item(KnownFact::Here, true, 0), item(KnownFact::Clear, true, 0)],
        given: Vec::new(),
    });
    assert_eq!(joined.event.generation, out.record.generation());
    assert_eq!(joined.counts, counts);
    assert!(joined.effects.is_empty());
    assert_eq!(joined.record.id(), out.record.id());
    assert_eq!(joined.record.owed().entry.as_ref().unwrap().args, vec![Value::text("bo")]);
    // The copy, and the record joined from it, load as they are.
    assert_eq!(Record::load(&p, out.record.save()).ok().as_ref(), Some(&out.record));
    assert_eq!(Record::load(&p, joined.record.save()).ok().as_ref(), Some(&joined.record));
    // Its `arrive` runs what is owed: she is here and nothing else shows.
    let arrived = step(&p, joined.record.clone(), View::default(), joined.event.clone());
    assert_eq!(arrived.record.presented().len(), 1);
    assert!(arrived.record.owed().is_empty());

    let decide = |entry, trigger: &Trigger, k: &Known, out: &Offered| {
        begin(&p, &counts, k, &Held::default(), entry, trigger, Side::Client, Moment(10), RecordId(6), Some(out)).map(|b| b.joined)
    };
    // A different entry: today's answer, an open record.
    assert_eq!(decide(EntryId(1), &named("other", "bo"), &k, &out), Err(Declined::Open));
    // Ended here: today's answer, `once`.
    let (ended, _) = offered(&p, &k, true);
    assert_eq!(decide(GO, &named("go", "bo"), &k, &ended), Err(Declined::Once));
    // No offer: the same.
    assert_eq!(
        begin(&p, &counts, &k, &Held::default(), GO, &named("go", "bo"), Side::Client, Moment(10), RecordId(6), None).map(|b| b.joined),
        Err(Declined::Once)
    );
    // An `if` false on this client.
    let not_vip = with(k.clone(), KnownFact::Fact(VIP), false, 5);
    assert_eq!(decide(GO, &named("go", "bo"), &not_vip, &out), Err(Declined::If));
    // Not here, then not clear: still asked.
    let away = with(k.clone(), KnownFact::Here, false, 5);
    assert_eq!(decide(GO, &named("go", "bo"), &away, &out), Err(Declined::NotHere));
    let busy = with(k.clone(), KnownFact::Clear, false, 5);
    assert_eq!(decide(GO, &named("go", "bo"), &busy, &out), Err(Declined::NotClear));
    // Fields the action does not take are refused before the join.
    assert_eq!(decide(GO, &event("go"), &k, &out), Err(Declined::Fields));
}

/// `vip and none!`: false while `vip` is, a trip once it is true.
fn trips_on_vip(vip: FactId) -> impl Fn(&mut Emitter) {
    move |e: &mut Emitter| {
        e.and(
            |e| {
                e.fact(vip);
            },
            |e| {
                e.none().unwrap();
            },
        );
    }
}

fn refused_at(result: Result<Plan, LoadError>) -> (Problem, Table, u32, &'static str) {
    match result {
        Err(LoadError::Malformed(m)) => (m.problem, m.table, m.row, m.field),
        other => panic!("not refused: {:?}", other.map(|p| p.name())),
    }
}

/// `load_plan` reads every `if` with what a new record knows: one that
/// trips there or gives other than a boolean refuses the plan. One that
/// trips only on other values loads, and `begin` declines when it does.
#[test]
fn an_if_that_trips_or_gives_no_boolean_declines() {
    let draft = |name: &str, write: &dyn Fn(&mut Emitter)| {
        let mut b = Builder::new("app", name, 1);
        let boolean = b.boolean();
        b.fact("vip", boolean, Value::Bool(false));
        let quiet = b.action("quiet", &[], &[], |e| {
            e.exit();
        });
        let entry = b.entry(quiet, &[]);
        b.entry_on_event(entry, Place::Client, "go").entry_if(entry, write);
        b.finish()
    };
    let trips = |e: &mut Emitter| {
        e.none().unwrap();
    };
    let number = |e: &mut Emitter| {
        e.number(1.0);
    };
    for (name, write) in [("trips", &trips as &dyn Fn(&mut Emitter)), ("a number", &number)] {
        assert_eq!(
            refused_at(load_plan(draft(name, write), &Provides::nothing())),
            (Problem::StartTrips, Table::Entries, 0, "if"),
            "{name}"
        );
        // Past the loader's proof, `begin` still declines.
        let p = Plan::load(draft(name, write), &Provides::nothing()).unwrap();
        let k = Known::start(p.tables()).unwrap();
        assert_eq!(decided(&p, &Counts::new(&p), &k, EntryId(0), &event("go"), Side::Client, 0), Err(Declined::IfTrips), "{name}");
    }
    let p = load_plan(draft("on vip", &trips_on_vip(VIP)), &Provides::nothing()).unwrap();
    let k = Known::start(p.tables()).unwrap();
    assert_eq!(decided(&p, &Counts::new(&p), &k, EntryId(0), &event("go"), Side::Client, 0), Err(Declined::If));
    let vip_known = with(k, KnownFact::Fact(VIP), true, 0);
    assert_eq!(decided(&p, &Counts::new(&p), &vip_known, EntryId(0), &event("go"), Side::Client, 0), Err(Declined::IfTrips));
}

#[test]
fn noted_takes_the_first_shown_and_the_end_of_an_open_record() {
    let p = plan();
    let fresh = Counts::new(&p);
    // Nothing is open: notes change nothing.
    for kind in [NoteKind::Started, NoteKind::Shown, NoteKind::Ended] {
        assert_eq!(noted(&p, &fresh, WEEKLY, kind, Moment(1)), None);
    }
    let open = started(&p, &fresh, WEEKLY, &vip(true), Side::Client, 0);
    // The start is counted once: a second `started` note changes nothing.
    assert_eq!(noted(&p, &open, WEEKLY, NoteKind::Started, Moment(1)), None);
    let shown = note(&p, &open, WEEKLY, NoteKind::Shown, 2);
    let e = &shown.entries[3];
    assert_eq!(e.first_shown, Some(Moment(2)));
    // A second `shown` changes nothing.
    assert_eq!(noted(&p, &shown, WEEKLY, NoteKind::Shown, Moment(3)), None);
    let ended = note(&p, &shown, WEEKLY, NoteKind::Ended, 4);
    assert!(!ended.entries[3].open);
    assert_eq!(ended.now, Some(Moment(4)));
    // Counts that do not load change nothing.
    let broken = Counts {
        plan: PlanName(3),
        ..open.clone()
    };
    assert_eq!(noted(&p, &broken, WEEKLY, NoteKind::Shown, Moment(2)), None);
}

/// Counts for `plan` with e3 changed by `change`.
fn weekly_counts(p: &Plan, change: impl FnOnce(&mut EntryCounts)) -> Counts {
    let mut counts = Counts::new(p);
    counts.now = Some(Moment(100));
    change(&mut counts.entries[3]);
    counts
}

fn started_at(at: i64) -> EntryCounts {
    EntryCounts {
        starts: 1,
        last_start: Some(Moment(at)),
        ..EntryCounts::default()
    }
}

#[test]
fn counts_that_break_their_table_are_refused() {
    let p = plan();
    let refused = |what: &str, counts: Counts| {
        assert!(Counts::load(&p, counts).is_err(), "{what}");
    };
    let loads = |what: &str, counts: Counts| {
        assert_eq!(Counts::load(&p, counts.clone()), Ok(counts), "{what}");
    };
    loads("new", Counts::new(&p));
    loads("started and ended", weekly_counts(&p, |e| *e = started_at(10)));
    refused("another plan", Counts {
        plan: PlanName(1),
        ..Counts::new(&p)
    });
    refused("too few entries", Counts {
        entries: vec![EntryCounts::default(); 3],
        ..Counts::new(&p)
    });
    // A record open whose `started` note is not taken yet: nothing counted.
    loads("open without a start", weekly_counts(&p, |e| e.open = true));
    refused("said without a record open", weekly_counts(&p, |e| {
        *e = started_at(10);
        e.said = true;
    }));
    refused("said without a start", weekly_counts(&p, |e| {
        e.open = true;
        e.said = true;
    }));
    // The marks are a host's own, beside the counts: one per task row.
    assert_eq!(Marks::load(&p, Marks { held: vec![false] }).map_err(|f| f.code), Err(FaultCode::RecordMismatch));
    assert_eq!(Marks::load(&p, Marks::new(&p)), Ok(Marks::new(&p)));
    refused("counted without a start: shown", weekly_counts(&p, |e| e.first_shown = Some(Moment(1))));
    refused("starts with no last start", weekly_counts(&p, |e| e.starts = 1));
    refused("a last start with no starts", weekly_counts(&p, |e| e.last_start = Some(Moment(1))));
    refused("a last start in the future", weekly_counts(&p, |e| *e = started_at(101)));
    refused("a first shown in the future", weekly_counts(&p, |e| {
        *e = started_at(10);
        e.first_shown = Some(Moment(101));
    }));
    refused("a start with no clock", Counts {
        now: None,
        ..weekly_counts(&p, |e| *e = started_at(10))
    });
    loads("a start at the clock", weekly_counts(&p, |e| *e = started_at(100)));
}

#[test]
fn each_bound_at_its_limit_and_one_past() {
    let p = plan();
    let k = known(&p);
    // Starts: at the limit it loads and has no room for another.
    let at_limit = weekly_counts(&p, |e| {
        *e = started_at(0);
        e.starts = MAX_STARTS;
    });
    assert!(Counts::load(&p, at_limit.clone()).is_ok());
    assert_eq!(decided(&p, &at_limit, &k, WEEKLY, &vip(true), Side::Client, 8 * DAY), Err(Declined::Full));
    let one_less = weekly_counts(&p, |e| {
        *e = started_at(0);
        e.starts = MAX_STARTS - 1;
    });
    let last = started(&p, &one_less, WEEKLY, &vip(true), Side::Client, 8 * DAY);
    assert_eq!(last.entries[3].starts, MAX_STARTS);
    assert!(Counts::load(&p, last).is_ok());
    let past = weekly_counts(&p, |e| {
        *e = started_at(0);
        e.starts = MAX_STARTS + 1;
    });
    assert!(Counts::load(&p, past).is_err());
}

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

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    fn moment(&mut self) -> Moment {
        match self.below(8) {
            0 => Moment(i64::MAX - self.below(3) as i64),
            1 => Moment(i64::MIN + self.below(3) as i64),
            _ => Moment(self.below(30) as i64 * DAY / 2),
        }
    }
}

/// Counts that mostly fit the table (each entry fresh, or started with
/// moments at or before the clock and windows of its own goals), then now
/// and then broken in one way.
fn any_counts(rng: &mut Rng, p: &Plan) -> Counts {
    let t = p.tables();
    let now = rng.moment();
    let by_now = |rng: &mut Rng| Moment(rng.moment().0.min(now.0));
    let mut counts = Counts {
        plan: p.name(),
        now: Some(now),
        entries: Vec::new(),
    };
    for _row in 0..t.entries.len() {
        if rng.chance(30) {
            counts.entries.push(EntryCounts::default());
            continue;
        }
        let shown = rng.chance(50);
        let open = shown || rng.chance(30);
        counts.entries.push(EntryCounts {
            starts: 1 + rng.below(3),
            last_start: Some(by_now(rng)),
            first_shown: if shown { Some(by_now(rng)) } else { None },
            open,
            said: open && rng.chance(70),
        });
    }
    if rng.chance(30) {
        let e = rng.below(counts.entries.len() as u64) as usize;
        match rng.below(7) {
            0 => counts.plan = PlanName(rng.next()),
            1 => counts.now = None,
            2 => counts.entries.push(EntryCounts::default()),
            3 => counts.entries[e].starts = MAX_STARTS + rng.below(2),
            4 => counts.entries[e].last_start = Some(Moment(now.0.saturating_add(1))),
            5 => counts.entries[e] = EntryCounts {
                said: true,
                ..EntryCounts::default()
            },
            _ => counts.entries[e].starts = 0,
        }
    }
    counts
}

fn any_known(rng: &mut Rng, p: &Plan) -> Known {
    let mut k = Known::start(p.tables()).unwrap();
    for _ in 0..rng.below(4) {
        let fact = match rng.below(4) {
            0 => KnownFact::Here,
            1 => KnownFact::Clear,
            _ => KnownFact::Fact(FactId(rng.below(2) as u32)),
        };
        let value = if rng.chance(10) { Value::text("x") } else { Value::Bool(rng.chance(50)) };
        k.learn(KnownItem::Fact {
            fact,
            value,
            changed: rng.moment(),
            became_true: if rng.chance(50) { Some(rng.moment()) } else { None },
        });
    }
    if rng.chance(5) {
        k.facts.pop();
    }
    k
}

fn any_trigger(rng: &mut Rng) -> Trigger {
    let fields = (0..rng.below(3))
        .map(|_| if rng.chance(50) { Value::text("ana") } else { Value::Bool(true) })
        .collect();
    match rng.below(3) {
        0 => Trigger::Event {
            name: ["go", "quiet", "", "nothing"][rng.below(4) as usize].to_owned(),
            fields,
        },
        1 => Trigger::Fact {
            fact: FactId(rng.below(3) as u32),
            value: rng.chance(50),
        },
        _ => Trigger::Api { fields },
    }
}

/// On counts that load, what `begin`, `goal` and `noted` return loads again
/// as itself; on any counts, known and trigger they return without
/// panicking, and counts that do not load come back unchanged. The same of
/// `Record::forwarded` (the record and counts it returns load, whatever the
/// step that settles it did), and of `begin` offered a copy of the record
/// it made (`Record::give`).
#[test]
fn begin_goal_and_noted_never_panic_and_keep_what_loading_promises() {
    let p = plan();
    let mut rng = Rng(0x5eed_0f_c0_47);
    let mut loading = 0;
    // `forwarded` answers, and joins of what it made.
    let (mut forwarded_ok, mut forwarded_refused, mut joined, mut not_joined) = (0, 0, 0, 0);
    for _ in 0..20_000 {
        let counts = any_counts(&mut rng, &p);
        let known = any_known(&mut rng, &p);
        let trigger = any_trigger(&mut rng);
        let entry = EntryId(rng.below(5) as u32);
        let side = if rng.chance(50) { Side::Client } else { Side::Server };
        let now = rng.moment();
        let kind = [NoteKind::Started, NoteKind::Shown, NoteKind::Ended][rng.below(3) as usize];
        let loads = Counts::load(&p, counts.clone()).is_ok();
        let (begun, note) = catch_unwind(AssertUnwindSafe(|| {
            (
                begin(&p, &counts, &known, &Held::default(), entry, &trigger, side, now, RecordId(0), None),
                noted(&p, &counts, entry, kind, now),
            )
        }))
        .unwrap_or_else(|_| panic!("panicked on {counts:?} {known:?} {trigger:?} {entry:?} {now:?}"));
        if !loads {
            assert_eq!(begun.map(|_| ()), Err(Declined::Counts), "{counts:?}");
            assert_eq!(note, None, "{counts:?}");
            continue;
        }
        loading += 1;
        if let Ok(begun) = begun {
            assert_eq!(Counts::load(&p, begun.counts.clone()), Ok(begun.counts.clone()), "begin on {counts:?}");
            // The record comes with the counts, and loads as itself.
            assert_eq!(Record::load(&p, begun.record.save()).as_ref(), Ok(&begun.record), "begin on {counts:?}");
            assert_eq!(begun.effects.is_empty(), begun.record.ended().is_none(), "begin on {counts:?}");
        }
        if let Some(note) = note {
            assert_eq!(Counts::load(&p, note.clone()), Ok(note.clone()), "noted on {counts:?}");
        }
        let fields = trigger.fields().to_vec();
        let forwarded = catch_unwind(AssertUnwindSafe(|| Record::forwarded(&p, &counts, RecordId(5), &known, &Held::default(), entry, fields, false, now)))
            .unwrap_or_else(|_| panic!("forwarded panicked on {counts:?} {known:?} {entry:?} {now:?}"));
        match forwarded {
            Ok((record, after, _)) => {
                forwarded_ok += 1;
                assert!(!counts.any_open(), "{counts:?}");
                assert_eq!(Counts::load(&p, after.clone()), Ok(after.clone()), "forwarded on {counts:?}");
                assert_eq!(Record::load(&p, record.save()).as_ref(), Ok(&record), "forwarded on {counts:?}");
                // A copy given out, and the server's record after, load.
                let mut server = record.clone();
                let copy = server.give(&p).unwrap();
                assert_eq!(Record::load(&p, copy.save()).as_ref(), Ok(&copy));
                assert_eq!(Record::load(&p, server.save()).as_ref(), Ok(&server));
                // A trigger for that entry on a client offered the copy.
                let trigger = match entry.0 {
                    0 => Trigger::Event {
                        name: "go".to_owned(),
                        fields: vec![],
                    },
                    _ => Trigger::Fact {
                        fact: FactId(0),
                        value: true,
                    },
                };
                let offered = Offered {
                    record: copy,
                    ended_here: rng.chance(30),
                    given: Vec::new(),
                };
                match begin(&p, &after, &known, &Held::default(), entry, &trigger, Side::Client, now, RecordId(6), Some(&offered)) {
                    Ok(begun) if begun.joined => {
                        joined += 1;
                        assert_eq!(Counts::load(&p, begun.counts.clone()), Ok(begun.counts.clone()));
                        assert_eq!(Record::load(&p, begun.record.save()).as_ref(), Ok(&begun.record));
                    }
                    _ => not_joined += 1,
                }
            }
            Err(_) => forwarded_refused += 1,
        }
    }
    assert!(loading > 500, "{loading}");
    assert!(forwarded_ok > 0 && forwarded_refused > 0, "forwarded: {forwarded_ok} ok, {forwarded_refused} refused");
    assert!(joined > 0 && not_joined > 0, "offered: {joined} joined, {not_joined} not");
}

/// Counts, what is known, fields and ids far past every limit are refused
/// after a look at their lengths: nothing handed in is copied.
#[test]
fn input_far_past_the_limits_is_refused_without_being_copied() {
    let p = plan();
    let k = known(&p);
    let huge = 1_000_000;
    let mut many_entries = Counts::new(&p);
    many_entries.entries.resize(huge, EntryCounts::default());
    const SMALL: usize = 64 * 1024;
    for (what, counts) in [("entries", &many_entries)] {
        let (begun, bytes) = allocating(|| begin(&p, counts, &k, &Held::default(), WEEKLY, &vip(true), Side::Client, Moment(DAY), RecordId(0), None));
        assert_eq!((begun.map(|_| ()), bytes < SMALL), (Err(Declined::Counts), true), "begin, {what}: {bytes}");
        for kind in [NoteKind::Started, NoteKind::Shown, NoteKind::Ended] {
            let (after, bytes) = allocating(|| noted(&p, counts, WEEKLY, kind, Moment(DAY)));
            assert_eq!((after, bytes < SMALL), (None, true), "noted {kind:?}, {what}: {bytes}");
        }
    }
    // What is known: far too many facts.
    let mut crowd = k.clone();
    let fact = crowd.facts[0].clone();
    crowd.facts.resize(huge, fact);
    let fresh = Counts::new(&p);
    let (begun, bytes) = allocating(|| begin(&p, &fresh, &crowd, &Held::default(), WEEKLY, &vip(true), Side::Client, Moment(DAY), RecordId(0), None));
    assert_eq!((begun.map(|_| ()), bytes < SMALL), (Err(Declined::Known), true), "{bytes}");
    let (made, bytes) = allocating(|| Record::make(&p, RecordId(0), &crowd, &Held::default(), Moment(DAY)).map(|_| ()));
    assert!(made.is_err() && bytes < SMALL, "{bytes}");
    // Fields: far too many for the entry's action, and a name far too long.
    let fields = Trigger::Api {
        fields: vec![Value::Bool(true); huge],
    };
    let (begun, bytes) = allocating(|| begin(&p, &fresh, &k, &Held::default(), GREET, &fields, Side::Server, Moment(DAY), RecordId(0), None));
    assert_eq!((begun.map(|_| ()), bytes < SMALL), (Err(Declined::Fields), true), "{bytes}");
    let long = event(&"g".repeat(huge));
    let (begun, bytes) = allocating(|| begin(&p, &fresh, &k, &Held::default(), GO, &long, Side::Client, Moment(DAY), RecordId(0), None));
    assert_eq!((begun.map(|_| ()), bytes < SMALL), (Err(Declined::NotItsTrigger), true), "{bytes}");
    // Ids for `delivered`: more than a record holds changes nothing.
    let record = Record::new(&p, RecordId(0)).unwrap();
    let ids = vec![
        SentId {
            record: RecordId(0),
            generation: 0,
            counter: 0,
        };
        huge
    ];
    let copy = record.clone();
    let (after, bytes) = allocating(|| copy.delivered(&ids));
    assert!(after == record && bytes < SMALL, "{bytes}");
}

/// A plan whose start reads what the host knows: `do start` goes to Main
/// unless `owns`, and then ends.
fn reads_owns() -> Plan {
    let mut b = Builder::new("app", "reads owns", 1);
    let boolean = b.boolean();
    let owns = b.fact("owns", boolean, Value::Bool(false));
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let start = b.action("start", &[], &[], |e| {
        e.if_else(
            |e| {
                e.fact(owns);
            },
            |e| {
                e.exit();
            },
            |e| {
                e.go(route, false);
            },
        );
    });
    let entry = b.entry(start, &[]);
    b.entry_on_event(entry, Place::Client, "open");
    load_plan(b.finish(), &Provides::nothing()).expect("the plan loads")
}

/// A new record is made with what its host knows, so its start reads it
/// at once: one that already owns ends, one that does not presents. It
/// loads again as itself before and after its start, and what is known
/// past `now` is refused.
#[test]
fn a_new_record_starts_with_what_its_host_knows() {
    let p = reads_owns();
    let owns = FactId(0);
    let base = known(&p);
    for (owned, ends) in [(true, true), (false, false)] {
        let k = with(base.clone(), KnownFact::Fact(owns), owned, 3);
        let begun = begin(&p, &Counts::new(&p), &k, &Held::default(), EntryId(0), &event("open"), Side::Client, Moment(5), RecordId(7), None).unwrap();
        assert!(begun.effects.is_empty());
        let record = begun.record;
        assert_eq!(record, Record::make(&p, RecordId(7), &k, &Held::default(), Moment(5)).unwrap());
        assert_eq!((record.id(), record.now(), record.entry()), (RecordId(7), Some(Moment(5)), None));
        assert_eq!(record.known(), &k);
        let again = Record::load(&p, record.save()).unwrap();
        assert_eq!(again, record, "{owned}");
        let result = step(&p, record, View::default(), begun.event);
        let ended = result.effects.iter().any(|e| matches!(e, Effect::End { .. }));
        let presented = result.effects.iter().any(|e| matches!(e, Effect::Present { .. }));
        assert_eq!((ended, presented), (ends, !ends), "owns {owned}: {:?}", result.effects);
        let after = Record::load(&p, result.record.save()).unwrap();
        assert_eq!(after, result.record, "{owned}");
    }
    // What is known later than `now` is not what the host knew then.
    let ahead = with(base, KnownFact::Fact(owns), true, 9);
    assert!(Record::make(&p, RecordId(0), &ahead, &Held::default(), Moment(5)).is_err());
}

/// `once`, `do leave` (it exits), beside a derive `blocked = vip and none!`:
/// a record made knowing `vip` true cannot work its derives out. With
/// `slot_trips`, a slot whose starting value trips too.
fn trips_when_vip(slot_trips: bool) -> Result<Plan, LoadError> {
    let mut b = Builder::new("app", "trips when vip", 1);
    let boolean = b.boolean();
    let vip = b.fact("vip", boolean, Value::Bool(false));
    b.derive("blocked", boolean, trips_on_vip(vip));
    if slot_trips {
        b.slot("broken", boolean, |e| {
            e.none().unwrap();
        });
    }
    let leave = b.action("leave", &[], &[], |e| {
        e.exit();
    });
    let entry = b.entry(leave, &[]);
    b.entry_on_event(entry, Place::Client, "go").entry_frequency(entry, Frequency::Once);
    let draft = b.finish();
    if slot_trips { Plan::load(draft, &Provides::nothing()) } else { load_plan(draft, &Provides::nothing()) }
}

/// A start whose record cannot be made, because its derives trip on what
/// the host knows, comes back as one: counted, and a record already ended
/// in the fault with that step's effects, so the counts saw it start and
/// end and a `once` entry is spent. A start knowing `vip` false comes back
/// with a record that has not started, for the `start` to be delivered.
#[test]
fn a_start_whose_record_cannot_be_made_comes_back_ended_in_its_fault() {
    let p = trips_when_vip(false).unwrap();
    let k = known(&p);
    let fresh = Counts::new(&p);
    let vip_known = with(k.clone(), KnownFact::Fact(FactId(0)), true, 1);
    let begun = begin(&p, &fresh, &vip_known, &Held::default(), EntryId(0), &event("go"), Side::Client, Moment(2), RecordId(4), None).unwrap();
    let id = |counter| nux_machine::Id {
        record: RecordId(4),
        generation: 0,
        counter,
    };
    assert_eq!(
        begun.effects,
        vec![
            Effect::Note {
                kind: NoteKind::Started,
                id: id(0),
            },
            Effect::Note {
                kind: NoteKind::Ended,
                id: id(1),
            },
            Effect::End {
                reason: nux_machine::Ending::Fault(nux_machine::FaultCode::ActionCheck),
            },
        ]
    );
    let record = &begun.record;
    assert_eq!((record.id(), record.entry(), record.now()), (RecordId(4), Some(EntryId(0)), Some(Moment(2))));
    assert_eq!(record.ended(), Some(nux_machine::Ending::Fault(nux_machine::FaultCode::ActionCheck)));
    assert_eq!(Record::load(&p, record.save()).as_ref(), Ok(record));
    // The `start` changes nothing on a record that has ended.
    let after = step(&p, record.clone(), View::default(), begun.event.clone());
    assert!(after.effects.is_empty() && after.record == *record);
    let e = &begun.counts.entries[0];
    assert_eq!((e.starts, e.open), (1, false));
    assert_eq!(Counts::load(&p, begun.counts.clone()), Ok(begun.counts.clone()));
    assert_eq!(decided(&p, &begun.counts, &k, EntryId(0), &event("go"), Side::Client, 3), Err(Declined::Once));
    // Knowing `vip` false: a record that has not started.
    let begun = begin(&p, &fresh, &k, &Held::default(), EntryId(0), &event("go"), Side::Client, Moment(2), RecordId(4), None).unwrap();
    assert!(begun.effects.is_empty() && begun.record.entry().is_none() && begun.counts.entries[0].open);
    // A record that cannot be made at all starts nothing.
    let p = trips_when_vip(true).unwrap();
    assert_eq!(decided(&p, &Counts::new(&p), &known(&p), EntryId(0), &event("go"), Side::Client, 2), Err(Declined::Unmade));
}

// The two rules of starting (BUILD 28): a start that changed nothing did
// not happen, and a root task can start a record. Counting by the note.

/// A task of [`resting`]'s plan: when `vip`, on `schedule`, running `bump`
/// when `bumps` and `nothing` otherwise, judged at rest on `starts`.
#[derive(Clone, Copy)]
enum Sched {
    Change,
    After(i64),
}

/// The plan of the two rules: the host fact `vip` (false); the slot `n`
/// (0); `nothing`, which does nothing; `bump`, which adds one to `n`. Entry
/// 0, `once`, on the client's event "go", does `nothing`; entry 1, `once`,
/// on the client's event "bump", does `bump`; entry 2 is the client's `on
/// rest` row and entry 3 the server's, each doing `nothing`. One task for
/// each of `tasks`.
fn resting(tasks: &[(Sched, bool, Option<Place>)]) -> Plan {
    resting_marked(tasks, false)
}

/// [`resting`], each task marked her phone's when `phone`.
fn resting_marked(tasks: &[(Sched, bool, Option<Place>)], phone: bool) -> Plan {
    let mut b = Builder::new("app", "resting", 1);
    b.needs_server(true);
    let boolean = b.boolean();
    let number = b.number();
    b.fact("vip", boolean, Value::Bool(false));
    let n = b.slot("n", number, |e| {
        e.number(0.0);
    });
    let nothing = b.action("nothing", &[], &[], |_| {});
    let bump = b.action("bump", &[], &[n], |e| {
        e.slot(n).number(1.0).add().store(n);
    });
    let go = b.entry(nothing, &[]);
    b.entry_on_event(go, Place::Client, "go").entry_frequency(go, Frequency::Once);
    let bumps = b.entry(bump, &[]);
    b.entry_on_event(bumps, Place::Client, "bump").entry_frequency(bumps, Frequency::Once);
    let client = b.entry(nothing, &[]);
    b.entry_on(client, Place::Client, On::Rest(None));
    let server = b.entry(nothing, &[]);
    b.entry_on(server, Place::Server, On::Rest(None));
    for (i, (schedule, bumping, starts)) in tasks.iter().enumerate() {
        let schedule = match schedule {
            Sched::Change => TaskSchedule::Change,
            Sched::After(ms) => TaskSchedule::After(*ms),
        };
        let task = b.task(
            &format!("t{i}"),
            |e| {
                e.fact(VIP);
            },
            schedule,
            if *bumping { bump } else { nothing },
        );
        if let Some(place) = starts {
            b.task_starts(task, if *place == Place::Client { client } else { server });
        }
        if phone {
            b.task_phone(task);
        }
    }
    load_plan(b.finish(), &Provides::nothing()).unwrap()
}

const GO_ONCE: EntryId = EntryId(0);
const BUMP_ONCE: EntryId = EntryId(1);
const REST: EntryId = EntryId(2);
const REST_SERVER: EntryId = EntryId(3);

/// The notes among `effects`, by kind and number.
fn notes(effects: &[Effect]) -> Vec<(NoteKind, u64)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Note { kind, id } => Some((*kind, id.counter)),
            _ => None,
        })
        .collect()
}

/// The counts after a host takes in `effects`' notes for `entry`, and
/// drops a record that ended `unstarted`, as a host does.
fn host_takes(p: &Plan, counts: &Counts, entry: EntryId, record: &Record, effects: &[Effect], now: i64) -> Counts {
    let mut after = counts.clone();
    for (kind, _) in notes(effects) {
        after = noted(p, &after, entry, kind, Moment(now)).unwrap_or(after);
    }
    if record.ended() == Some(Ending::Unstarted) {
        after = unstarted(p, &after, entry).unwrap();
    }
    assert_eq!(Counts::load(p, after.clone()), Ok(after.clone()));
    after
}

/// A start of `entry` on `side` at `now`, its step run, and its effects
/// taken in as a host takes them: the counts after, the record, the
/// step's effects. `begin` itself counts nothing.
fn hosted(
    p: &Plan,
    counts: &Counts,
    known: &Known,
    entry: EntryId,
    trigger: &Trigger,
    side: Side,
    now: i64,
) -> Result<(Counts, Record, Vec<Effect>), Declined> {
    let begun = begin(p, counts, known, &Held::default(), entry, trigger, side, Moment(now), RecordId(1), None)?;
    assert!(begun.effects.is_empty());
    let (before, opened) = (&counts.entries[entry.index()], &begun.counts.entries[entry.index()]);
    assert_eq!((opened.starts, opened.last_start, opened.open, opened.said), (before.starts, before.last_start, true, false));
    let result = step(p, begun.record, View::default(), begun.event);
    let after = host_takes(p, &begun.counts, entry, &result.record, &result.effects, now);
    Ok((after, result.record, result.effects))
}

/// `begin_at_rest` with the host's marks: the entry it started through.
fn rested_decided(p: &Plan, counts: &Counts, marks: &Marks, known: &Known, side: Side, now: i64) -> Result<EntryId, Declined> {
    begin_at_rest(p, counts, marks, known, &Held::default(), side, Moment(now), RecordId(0), None).map(|(begun, _)| started_through(&begun))
}

/// The entry a start at rest's event starts.
fn started_through(begun: &Begun) -> EntryId {
    match begun.event.kind {
        EventKind::Start { entry, .. } => entry,
        ref other => panic!("not a start: {other:?}"),
    }
}

/// [`hosted`] for a start at rest, with the host's marks: the counts and
/// the marks after, the record, the step's effects.
fn hosted_at_rest(
    p: &Plan,
    counts: &Counts,
    marks: &Marks,
    known: &Known,
    entry: EntryId,
    side: Side,
    now: i64,
) -> Result<(Counts, Marks, Record, Vec<Effect>), Declined> {
    let (begun, marks) = begin_at_rest(p, counts, marks, known, &Held::default(), side, Moment(now), RecordId(1), None)?;
    assert!(begun.effects.is_empty());
    assert_eq!(started_through(&begun), entry);
    let (before, opened) = (&counts.entries[entry.index()], &begun.counts.entries[entry.index()]);
    assert_eq!((opened.starts, opened.last_start, opened.open, opened.said), (before.starts, before.last_start, true, false));
    let result = step(p, begun.record, View::default(), begun.event);
    let after = host_takes(p, &begun.counts, entry, &result.record, &result.effects, now);
    Ok((after, marks, result.record, result.effects))
}

fn trigger(name: &str) -> Trigger {
    Trigger::Event {
        name: name.to_owned(),
        fields: vec![],
    }
}

/// Rule 1: a start whose step changed nothing ends `unstarted`, its one
/// effect that ending, with no note. A host drops it: nothing is counted,
/// nothing is open, `once` is not spent, and the same trigger starts again
/// as if the first had not happened. A start that does something is
/// counted once, through its `started` note, and spends `once`.
#[test]
fn a_start_that_changes_nothing_is_not_counted_and_does_not_spend_once() {
    let p = resting(&[]);
    let k = Known::start(p.tables()).unwrap();
    let fresh = Counts::new(&p);
    let (after, record, effects) = hosted(&p, &fresh, &k, GO_ONCE, &trigger("go"), Side::Client, 10).unwrap();
    assert_eq!(effects, [Effect::End { reason: Ending::Unstarted }]);
    assert_eq!(record.ended(), Some(Ending::Unstarted));
    let e = &after.entries[GO_ONCE.index()];
    assert_eq!((e.starts, e.last_start, e.open, e.said), (0, None, false, false));
    assert!(!after.any_open());
    // The same trigger again: not declined `once`, and again nothing.
    let (again, _, effects) = hosted(&p, &after, &k, GO_ONCE, &trigger("go"), Side::Client, 20).unwrap();
    assert_eq!(effects, [Effect::End { reason: Ending::Unstarted }]);
    assert_eq!(again.entries[GO_ONCE.index()].starts, 0);
    // A start that writes a slot is counted once and spends `once`.
    let (after, record, effects) = hosted(&p, &fresh, &k, BUMP_ONCE, &trigger("bump"), Side::Client, 10).unwrap();
    assert_eq!(notes(&effects), [(NoteKind::Started, 0), (NoteKind::Ended, 1)]);
    assert_eq!(record.ended(), Some(Ending::Finished));
    let e = &after.entries[BUMP_ONCE.index()];
    assert_eq!((e.starts, e.last_start, e.open), (1, Some(Moment(10)), false));
    assert_eq!(decided(&p, &after, &k, BUMP_ONCE, &trigger("bump"), Side::Client, 20), Err(Declined::Once));
    // `unstarted` on counts with nothing open, or that do not load, is none.
    assert_eq!(unstarted(&p, &fresh, GO_ONCE), None);
    let broken = Counts {
        plan: PlanName(9),
        ..fresh.clone()
    };
    assert_eq!(unstarted(&p, &broken, GO_ONCE), None);
}

/// Rule 2: a root task whose `when` rises with no record starts one
/// through its side's `on rest` row. `begin_at_rest` sets the judged marks,
/// the host's own beside the counts; the task's `change` fires its action,
/// whose `started` note, number 0, the host counts. While the `when` holds
/// nothing rises again; `rested` stores the mark when it falls, and it
/// rises again after. `rested` changes marks, never counts.
#[test]
fn a_root_task_starts_a_record_when_its_when_rises_and_again_after_it_fell() {
    let p = resting(&[(Sched::Change, true, Some(Place::Client))]);
    let k = Known::start(p.tables()).unwrap();
    let fresh = Counts::new(&p);
    let none = Marks::new(&p);
    // `vip` false: nothing rises, and there is no mark to store.
    assert_eq!(rested_decided(&p, &fresh, &none, &k, Side::Client, 1), Err(Declined::Rest));
    assert_eq!(rested(&p, &fresh, &none, &k, &Held::default(), Side::Client, Moment(1)), None);
    // `vip` true: it rises.
    let on = with(k.clone(), KnownFact::Fact(VIP), true, 2);
    let (begun, marks) = begin_at_rest(&p, &fresh, &none, &on, &Held::default(), Side::Client, Moment(2), RecordId(1), None).unwrap();
    assert_eq!(marks.held, [true]);
    assert_eq!(Counts::load(&p, begun.counts.clone()), Ok(begun.counts.clone()));
    let (after, marks, record, effects) = hosted_at_rest(&p, &fresh, &none, &on, REST, Side::Client, 2).unwrap();
    assert_eq!(notes(&effects), [(NoteKind::Started, 0), (NoteKind::Ended, 1)]);
    assert_eq!(record.ended(), Some(Ending::Finished));
    let e = &after.entries[REST.index()];
    assert_eq!((e.starts, e.last_start, e.open, marks.held.clone()), (1, Some(Moment(2)), false, vec![true]));
    // Still true: nothing rises, nothing to store.
    assert_eq!(rested_decided(&p, &after, &marks, &on, Side::Client, 3), Err(Declined::Rest));
    assert_eq!(rested(&p, &after, &marks, &on, &Held::default(), Side::Client, Moment(3)), None);
    // The same counts with a new device's marks: the `when` already true
    // rises there.
    assert_eq!(rested_decided(&p, &after, &none, &on, Side::Client, 3), Ok(REST));
    // It falls: the mark is stored; it rises again and starts again.
    let off = with(on, KnownFact::Fact(VIP), false, 4);
    let marked = rested(&p, &after, &marks, &off, &Held::default(), Side::Client, Moment(4)).unwrap();
    assert_eq!(marked.held, [false]);
    assert_eq!(Marks::load(&p, marked.clone()), Ok(marked.clone()));
    let on = with(off, KnownFact::Fact(VIP), true, 5);
    let (again, ..) = hosted_at_rest(&p, &after, &marked, &on, REST, Side::Client, 5).unwrap();
    assert_eq!(again.entries[REST.index()].starts, 2);
    // The server judges no task of this plan, so nothing rises there; a
    // plan with no `on rest` row is not at rest's to start; and the rest
    // trigger through `begin`, an entry named and no marks, is not its
    // trigger.
    assert_eq!(rested_decided(&p, &after, &marked, &on, Side::Server, 5), Err(Declined::Rest));
    let events = plan();
    assert_eq!(rested_decided(&events, &Counts::new(&events), &Marks::new(&events), &known(&events), Side::Client, 5), Err(Declined::NotItsTrigger));
    assert_eq!(decided(&p, &after, &on, REST, &Trigger::Rest, Side::Client, 5), Err(Declined::NotItsTrigger));
    // Marks that do not load start nothing, and `rested` stores nothing.
    let short = Marks { held: vec![] };
    assert_eq!(rested_decided(&p, &after, &short, &on, Side::Client, 5), Err(Declined::Counts));
    assert_eq!(rested(&p, &after, &short, &k, &Held::default(), Side::Client, Moment(6)), None);
    // While a record is open: `begin_at_rest` declines `Open` before it
    // judges, and `rested` stores nothing.
    let (open, _) = begin_at_rest(&p, &after, &marked, &on, &Held::default(), Side::Client, Moment(5), RecordId(1), None).unwrap();
    let off = with(on, KnownFact::Fact(VIP), false, 6);
    assert_eq!(rested_decided(&p, &open.counts, &marks, &off, Side::Client, 6), Err(Declined::Open));
    assert_eq!(rested(&p, &open.counts, &marks, &off, &Held::default(), Side::Client, Moment(6)), None);
}

/// An `after` task armed at rest starts a record that is open and not yet
/// counted: no note, its `unsaid` mark set. When the task fires, the
/// `started` note comes first, number 0, and the host counts the start.
#[test]
fn an_after_task_armed_at_rest_is_counted_when_it_fires() {
    let p = resting(&[(Sched::After(100), true, Some(Place::Client))]);
    let k = Known::start(p.tables()).unwrap();
    let on = with(k, KnownFact::Fact(VIP), true, 2);
    let (after, _, record, effects) = hosted_at_rest(&p, &Counts::new(&p), &Marks::new(&p), &on, REST, Side::Client, 2).unwrap();
    assert_eq!(notes(&effects), []);
    assert!(record.ended().is_none() && record.save().unsaid);
    assert_eq!(Record::load(&p, record.save()).as_ref(), Ok(&record));
    let e = &after.entries[REST.index()];
    assert_eq!((e.starts, e.open, e.said), (0, true, false));
    let wake = Event {
        now: Moment(102),
        side: Side::Client,
        plan: p.name(),
        generation: record.generation(),
        kind: EventKind::Wake,
    };
    let fired = step(&p, record, View::default(), wake);
    assert_eq!(notes(&fired.effects), [(NoteKind::Started, 0), (NoteKind::Ended, 1)]);
    assert!(!fired.record.save().unsaid);
    let counted = host_takes(&p, &after, REST, &fired.record, &fired.effects, 102);
    let e = &counted.entries[REST.index()];
    assert_eq!((e.starts, e.last_start, e.open), (1, Some(Moment(102)), false));
}

/// A start at rest that a client forwards before its first task's action
/// ran (`unsaid`) is not counted when the server makes its record: the
/// counts mark the record open, so `begin` declines `Open`, and the record
/// carries `unsaid`. The `started` note the first task's action makes, on
/// whichever copy runs it, counts the start once; a second note changes
/// nothing. A forwarded start at rest whose note was made counts as any
/// forwarded start does, and `unsaid` on a start not at rest is refused.
#[test]
fn a_start_at_rest_forwarded_unsaid_is_counted_when_its_first_action_runs() {
    let p = resting(&[(Sched::After(100), true, Some(Place::Client))]);
    let k = Known::start(p.tables()).unwrap();
    let on = with(k, KnownFact::Fact(VIP), true, 2);
    let fresh = Counts::new(&p);
    // The client's copy: armed, not counted, `unsaid`.
    let (_, _, copy, _) = hosted_at_rest(&p, &fresh, &Marks::new(&p), &on, REST, Side::Client, 2).unwrap();
    assert!(copy.is_unsaid());
    // Forwarded while `unsaid`: open, nothing counted, the mark carried.
    let (server, counts, effects) = Record::forwarded(&p, &fresh, RecordId(1), &on, &Held::default(), REST, vec![], true, Moment(2)).unwrap();
    assert_eq!(notes(&effects), []);
    assert!(server.ended().is_none() && server.is_open() && server.is_unsaid());
    let e = &counts.entries[REST.index()];
    assert_eq!((e.starts, e.last_start, e.open, e.said), (0, None, true, false));
    assert_eq!(Counts::load(&p, counts.clone()), Ok(counts.clone()));
    assert_eq!(rested_decided(&p, &counts, &Marks::new(&p), &on, Side::Client, 3), Err(Declined::Open));
    // The task fires on the copy: its `started` note, number 0, counts the
    // start once, at the moment it fired.
    let wake = Event {
        now: Moment(102),
        side: Side::Client,
        plan: p.name(),
        generation: copy.generation(),
        kind: EventKind::Wake,
    };
    let fired = step(&p, copy.clone(), View::default(), wake.clone());
    assert_eq!(notes(&fired.effects)[0], (NoteKind::Started, 0));
    let counted = noted(&p, &counts, REST, NoteKind::Started, Moment(102)).unwrap();
    let e = &counted.entries[REST.index()];
    assert_eq!((e.starts, e.last_start, e.open, e.said), (1, Some(Moment(102)), true, true));
    // A second note changes nothing.
    assert_eq!(noted(&p, &counted, REST, NoteKind::Started, Moment(103)), None);
    // Handed back unrun, the server's record is of a later generation, and
    // the note its task makes carries that generation, so a host hears it
    // as it hears that record's other notes. Number 0 stays the note's.
    let Taken::Record(back) = take_ending(&p, &server, copy) else {
        panic!("the timer-only copy is not taken back");
    };
    assert!(back.generation() > 0 && back.is_unsaid());
    let wake = Event {
        side: Side::Server,
        generation: back.generation(),
        ..wake
    };
    let fired = step(&p, back.clone(), View::default(), wake);
    let made = fired.effects.iter().find_map(|effect| match effect {
        Effect::Note { kind: NoteKind::Started, id } => Some(*id),
        _ => None,
    });
    assert_eq!(made.map(|id| (id.record, id.generation, id.counter)), Some((back.id(), back.generation(), 0)));
    // Its note made before it was said: counted as it is forwarded.
    let (said, counts, _) = Record::forwarded(&p, &fresh, RecordId(1), &on, &Held::default(), REST, vec![], false, Moment(2)).unwrap();
    assert!(!said.is_unsaid());
    let e = &counts.entries[REST.index()];
    assert_eq!((e.starts, e.last_start, e.open, e.said), (1, Some(Moment(2)), true, true));
    // `unsaid` on a start that is not at rest.
    let refused = Record::forwarded(&p, &fresh, RecordId(1), &on, &Held::default(), BUMP_ONCE, vec![], true, Moment(2)).unwrap_err();
    assert_eq!(refused.code, FaultCode::RecordMismatch);
}

/// A `change` task whose action changes nothing leaves no record: the
/// start ends `unstarted` and is not counted. Its mark stays set, so it
/// does not start again until its `when` has been false.
#[test]
fn a_change_task_whose_action_changes_nothing_leaves_no_record_and_its_mark_set() {
    let p = resting(&[(Sched::Change, false, Some(Place::Client))]);
    let k = Known::start(p.tables()).unwrap();
    let on = with(k, KnownFact::Fact(VIP), true, 2);
    let (after, marks, record, effects) = hosted_at_rest(&p, &Counts::new(&p), &Marks::new(&p), &on, REST, Side::Client, 2).unwrap();
    assert_eq!(effects, [Effect::End { reason: Ending::Unstarted }]);
    assert_eq!(record.ended(), Some(Ending::Unstarted));
    let e = &after.entries[REST.index()];
    assert_eq!((e.starts, e.open, marks.held.clone()), (0, false, vec![true]));
    assert_eq!(rested_decided(&p, &after, &marks, &on, Side::Client, 3), Err(Declined::Rest));
}

/// Each side judges only the tasks that start on it; a task that starts
/// on neither is never judged.
#[test]
fn a_side_judges_only_its_own_starting_tasks() {
    let p = resting(&[(Sched::Change, true, Some(Place::Server)), (Sched::Change, true, None)]);
    let k = Known::start(p.tables()).unwrap();
    let fresh = Counts::new(&p);
    let none = Marks::new(&p);
    let on = with(k, KnownFact::Fact(VIP), true, 2);
    assert_eq!(rested_decided(&p, &fresh, &none, &on, Side::Client, 2), Err(Declined::Rest));
    assert_eq!(rested(&p, &fresh, &none, &on, &Held::default(), Side::Client, Moment(2)), None);
    let (after, marks, _, _) = hosted_at_rest(&p, &fresh, &none, &on, REST_SERVER, Side::Server, 2).unwrap();
    assert_eq!((after.entries[REST_SERVER.index()].starts, marks.held.clone()), (1, vec![true, false]));
}

/// A start is counted once whichever way its notes reach the counts: a
/// second `started` note for the open record, a late one for a record
/// that has ended, and the device's own note heard after the server
/// counted its forwarded start each change nothing. A start that faulted
/// as its record was made comes back counted, and its notes, taken in
/// again, change nothing.
#[test]
fn a_start_is_counted_once_on_every_path_its_notes_take() {
    let p = plan();
    // A `shown` note before the start is counted changes nothing.
    let opened = begin(&p, &Counts::new(&p), &known(&p), &Held::default(), WEEKLY, &vip(true), Side::Client, Moment(0), RecordId(0), None)
        .unwrap()
        .counts;
    assert_eq!(noted(&p, &opened, WEEKLY, NoteKind::Shown, Moment(0)), None);
    // A second note for the open record.
    let open = started(&p, &Counts::new(&p), WEEKLY, &vip(true), Side::Client, 0);
    assert_eq!(open.entries[WEEKLY.index()].starts, 1);
    assert_eq!(noted(&p, &open, WEEKLY, NoteKind::Started, Moment(1)), None);
    // A late note from a copy the counts have moved on from.
    let ended = note(&p, &open, WEEKLY, NoteKind::Ended, 2);
    assert_eq!(noted(&p, &ended, WEEKLY, NoteKind::Started, Moment(3)), None);
    // A forwarded start, then the device's own `started` note.
    let p = joining();
    let k = with(known(&p), KnownFact::Fact(VIP), true, 0);
    let (_, forwarded, _) =
        Record::forwarded(&p, &Counts::new(&p), RecordId(5), &k, &Held::default(), GO, vec![Value::text("ana")], false, Moment(1)).unwrap();
    let e = &forwarded.entries[GO.index()];
    assert_eq!((e.starts, e.open, e.said), (1, true, true));
    assert_eq!(noted(&p, &forwarded, GO, NoteKind::Started, Moment(2)), None);
    // A start whose record could not be made: counted by `begin`, and its
    // notes taken in again change nothing.
    let p = trips_when_vip(false).unwrap();
    let vip_known = with(known(&p), KnownFact::Fact(FactId(0)), true, 1);
    let begun = begin(&p, &Counts::new(&p), &vip_known, &Held::default(), EntryId(0), &event("go"), Side::Client, Moment(2), RecordId(4), None).unwrap();
    assert_eq!(begun.counts.entries[0].starts, 1);
    for (kind, _) in notes(&begun.effects) {
        assert_eq!(noted(&p, &begun.counts, EntryId(0), kind, Moment(2)), None);
    }
}

/// A task marked her phone's starts a record on a client, as any task
/// that starts there does.
#[test]
fn a_phone_task_starts_a_record_on_a_client() {
    let p = resting_marked(&[(Sched::Change, true, Some(Place::Client))], true);
    let on = with(Known::start(p.tables()).unwrap(), KnownFact::Fact(VIP), true, 2);
    let (after, marks, record, _) = hosted_at_rest(&p, &Counts::new(&p), &Marks::new(&p), &on, REST, Side::Client, 2).unwrap();
    assert_eq!(record.ended(), Some(Ending::Finished));
    assert_eq!((after.entries[REST.index()].starts, marks.held.clone()), (1, vec![true]));
}

/// What an [`owning`] task's or entry's action does.
#[derive(Clone, Copy)]
enum Does {
    Bump,
    Exit,
    BumpThenExit,
    Show,
}

/// A plan whose root tasks read the fact `vip` and start on the client,
/// each written `(schedule, does, once)`: a task with `once` starts
/// through an `on rest` row of its own, `frequency: once`, the others
/// through the side's shared row. Entry 0 is that shared row; entries 1
/// to 3 are `on event "leave"` (`once`, it exits), `"spend"` (`once`, it
/// writes `n`, then exits) and `"stay"` (it writes `n` and shows a
/// screen); each `once`
/// task's own row follows, in task order ([`OWN`]).
fn owning(tasks: &[(Sched, Does, bool)]) -> Plan {
    owning_marked(tasks, false)
}

/// [`owning`], each task marked her phone's when `phone`.
fn owning_marked(tasks: &[(Sched, Does, bool)], phone: bool) -> Plan {
    let mut b = Builder::new("app", "owning", 1);
    let boolean = b.boolean();
    let number = b.number();
    b.fact("vip", boolean, Value::Bool(false));
    let n = b.slot("n", number, |e| {
        e.number(0.0);
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let nothing = b.action("nothing", &[], &[], |_| {});
    let does = |b: &mut Builder, does: Does| {
        let name = match does {
            Does::Bump => "bump",
            Does::Exit => "leave",
            Does::BumpThenExit => "spend",
            Does::Show => "show",
        };
        b.action(name, &[], &[n], move |e| match does {
            Does::Bump => {
                e.slot(n).number(1.0).add().store(n);
            }
            Does::Exit => {
                e.exit();
            }
            Does::BumpThenExit => {
                e.slot(n).number(1.0).add().store(n);
                e.exit();
            }
            Does::Show => {
                e.slot(n).number(1.0).add().store(n);
                e.go(route, false);
            }
        })
    };
    let shared = b.entry(nothing, &[]);
    b.entry_on(shared, Place::Client, On::Rest(None));
    for (name, action, frequency) in [("leave", Does::Exit, Frequency::Once), ("spend", Does::BumpThenExit, Frequency::Once), ("stay", Does::Show, Frequency::Always)] {
        let action = does(&mut b, action);
        let entry = b.entry(action, &[]);
        b.entry_on_event(entry, Place::Client, name).entry_frequency(entry, frequency);
    }
    for (i, (schedule, action, once)) in tasks.iter().enumerate() {
        let schedule = match schedule {
            Sched::Change => TaskSchedule::Change,
            Sched::After(ms) => TaskSchedule::After(*ms),
        };
        let action = does(&mut b, *action);
        let task = b.task(
            &format!("t{i}"),
            |e| {
                e.fact(VIP);
            },
            schedule,
            action,
        );
        if phone {
            b.task_phone(task);
        }
        if *once {
            let own = b.entry(nothing, &[]);
            b.entry_on(own, Place::Client, On::Rest(Some(task))).entry_frequency(own, Frequency::Once);
            b.task_starts(task, own);
        } else {
            b.task_starts(task, shared);
        }
    }
    load_plan(b.finish(), &Provides::nothing()).unwrap()
}

const SHARED: EntryId = EntryId(0);
const LEAVE: EntryId = EntryId(1);
const SPEND: EntryId = EntryId(2);
const STAY: EntryId = EntryId(3);
/// The first `once` task's own row in an [`owning`] plan.
const OWN: EntryId = EntryId(4);

/// The slot `n` of an [`owning`] plan.
fn n_of(record: &Record) -> Option<f64> {
    match record.slot(primer_plan::SlotId(0)) {
        Some(Value::Number(n)) => Some(n.get()),
        _ => None,
    }
}

/// A step of `record` on the client at `now` that learns `vip`.
fn learn_vip(p: &Plan, record: Record, value: bool, now: i64) -> Record {
    let event = Event {
        now: Moment(now),
        side: Side::Client,
        plan: p.name(),
        generation: record.generation(),
        kind: EventKind::Known {
            items: vec![item(KnownFact::Fact(VIP), value, now)],
        },
    };
    step(p, record, View::default(), event).record
}

/// A task written `change(once(...))` starts through its own row, once
/// ever: after its `when` falls and rises again it is declined `once`, and
/// `rested` sets its mark so it does not ask again until its `when` falls.
/// Its action runs only as that start: not again in its own record when
/// its `when` falls and rises there, and not in a record an event started.
#[test]
fn a_once_task_starts_once_ever_and_runs_only_as_that_start() {
    let p = owning(&[(Sched::Change, Does::Show, true)]);
    let k = known(&p);
    let none = Marks::new(&p);
    let on = with(k.clone(), KnownFact::Fact(VIP), true, 2);
    let (after, marks, record, effects) = hosted_at_rest(&p, &Counts::new(&p), &none, &on, OWN, Side::Client, 2).unwrap();
    assert_eq!(notes(&effects), [(NoteKind::Started, 0), (NoteKind::Shown, 2)]);
    assert!(record.ended().is_none() && record.shows());
    assert_eq!((after.entries[OWN.index()].starts, after.entries[SHARED.index()].starts, marks.held.clone()), (1, 0, vec![true]));
    // In its own record its `when` falls and rises: it does not run again.
    assert_eq!(n_of(&record), Some(1.0));
    let record = learn_vip(&p, learn_vip(&p, record, false, 3), true, 4);
    assert_eq!(n_of(&record), Some(1.0));
    // Back at rest, its `when` falls and rises: declined `once`, and its
    // mark is set so it does not ask again while `when` holds.
    let ended = noted(&p, &after, OWN, NoteKind::Ended, Moment(5)).unwrap();
    let off = with(on.clone(), KnownFact::Fact(VIP), false, 6);
    let marked = rested(&p, &ended, &marks, &off, &Held::default(), Side::Client, Moment(6)).unwrap();
    assert_eq!(marked.held, [false]);
    let on = with(off, KnownFact::Fact(VIP), true, 7);
    assert_eq!(rested_decided(&p, &ended, &marked, &on, Side::Client, 7), Err(Declined::Once));
    let spent = rested(&p, &ended, &marked, &on, &Held::default(), Side::Client, Moment(7)).unwrap();
    assert_eq!(spent.held, [true]);
    assert_eq!(rested_decided(&p, &ended, &spent, &on, Side::Client, 8), Err(Declined::Rest));
    // A record an event started, with `vip` true: the task does not run.
    let (_, stay, _) = hosted(&p, &ended, &on, STAY, &trigger("stay"), Side::Client, 9).unwrap();
    assert_eq!(n_of(&stay), Some(1.0));
    let stay = learn_vip(&p, learn_vip(&p, stay, false, 10), true, 11);
    assert_eq!(n_of(&stay), Some(1.0));
}

/// Working choice (a): a bare task written before a `once` task, both
/// rising in one judging, give two records one after the other. The first
/// starts through the shared row and runs only the bare task; the `once`
/// task keeps its mark false, so the next judging starts its own record,
/// in which the bare task, its `when` still true, runs again as every
/// risen task with no `once` does in any record.
/// Written the other way round, the `once` task's row is picked first,
/// and the bare task runs in that record as every risen task with no
/// `once` does: one record, both actions, and nothing left to start.
#[test]
fn a_once_task_and_a_bare_task_rising_together() {
    // The bare task first: two records, in written order.
    let p = owning(&[(Sched::Change, Does::Bump, false), (Sched::Change, Does::Bump, true)]);
    let on = with(Known::start(p.tables()).unwrap(), KnownFact::Fact(VIP), true, 2);
    let (after, marks, record, _) = hosted_at_rest(&p, &Counts::new(&p), &Marks::new(&p), &on, SHARED, Side::Client, 2).unwrap();
    assert_eq!((record.ended(), n_of(&record)), (Some(Ending::Finished), Some(1.0)));
    assert_eq!(marks.held, [true, false]);
    let (after, marks, record, _) = hosted_at_rest(&p, &after, &marks, &on, OWN, Side::Client, 3).unwrap();
    assert_eq!((record.ended(), n_of(&record)), (Some(Ending::Finished), Some(2.0)));
    assert_eq!(marks.held, [true, true]);
    assert_eq!((after.entries[SHARED.index()].starts, after.entries[OWN.index()].starts), (1, 1));
    assert_eq!(rested_decided(&p, &after, &marks, &on, Side::Client, 4), Err(Declined::Rest));
    // The `once` task first: one record through its row, both run.
    let p = owning(&[(Sched::Change, Does::Bump, true), (Sched::Change, Does::Bump, false)]);
    let on = with(Known::start(p.tables()).unwrap(), KnownFact::Fact(VIP), true, 2);
    let (after, marks, record, _) = hosted_at_rest(&p, &Counts::new(&p), &Marks::new(&p), &on, OWN, Side::Client, 2).unwrap();
    assert_eq!((record.ended(), n_of(&record)), (Some(Ending::Finished), Some(2.0)));
    assert_eq!(marks.held, [true, true]);
    assert_eq!((after.entries[SHARED.index()].starts, after.entries[OWN.index()].starts), (0, 1));
    assert_eq!(rested_decided(&p, &after, &marks, &on, Side::Client, 3), Err(Declined::Rest));
}

/// Step 10's order: "this start changed nothing" is judged before
/// anything that would keep a record alive. She already has Pro: a task
/// `done when pro` (here `vip`) whose `change` only exits rises at
/// rest beside a task that could wait; she gets no record and no notes,
/// and the start is not counted.
#[test]
fn a_start_at_rest_that_only_exits_leaves_no_record_beside_a_waiting_task() {
    let p = owning(&[(Sched::Change, Does::Exit, false), (Sched::After(100), Does::Bump, false)]);
    let on = with(Known::start(p.tables()).unwrap(), KnownFact::Fact(VIP), true, 2);
    let (after, marks, record, effects) = hosted_at_rest(&p, &Counts::new(&p), &Marks::new(&p), &on, SHARED, Side::Client, 2).unwrap();
    assert_eq!(effects, [Effect::End { reason: Ending::Unstarted }]);
    assert_eq!(record.ended(), Some(Ending::Unstarted));
    let e = &after.entries[SHARED.index()];
    assert_eq!((e.starts, e.open, marks.held.clone()), (0, false, vec![true, true]));
}

/// An `exit` in a start: one that only exits changed nothing, so the
/// start ends `unstarted`, with no note, is not counted and spends no
/// `once`; one that writes a slot first is a start, counted once, that
/// exited, and its `once` is spent.
#[test]
fn an_exit_in_a_start_ends_unstarted_only_when_nothing_changed() {
    let p = owning(&[]);
    let k = Known::start(p.tables()).unwrap();
    let fresh = Counts::new(&p);
    let (after, record, effects) = hosted(&p, &fresh, &k, LEAVE, &trigger("leave"), Side::Client, 1).unwrap();
    assert_eq!((effects, record.ended()), (vec![Effect::End { reason: Ending::Unstarted }], Some(Ending::Unstarted)));
    assert_eq!(after.entries[LEAVE.index()].starts, 0);
    assert_eq!(decided(&p, &after, &k, LEAVE, &trigger("leave"), Side::Client, 2), Ok(()));
    let (after, record, effects) = hosted(&p, &fresh, &k, SPEND, &trigger("spend"), Side::Client, 1).unwrap();
    assert_eq!(notes(&effects), [(NoteKind::Started, 0), (NoteKind::Ended, 1)]);
    assert_eq!(record.ended(), Some(Ending::Exited));
    assert_eq!(after.entries[SPEND.index()].starts, 1);
    assert_eq!(decided(&p, &after, &k, SPEND, &trigger("spend"), Side::Client, 2), Err(Declined::Once));
}

/// A task of its own `on rest` row that has fired is held: none of its
/// bodies is read again, wherever its record is looked at. Here it is
/// marked her phone's, which step 12 looks at apart (`Phone::Either`),
/// and its key unwraps the slot `tag`. After it fired, a later task's
/// action makes `tag` none, so its key would trip if read: the record
/// goes on, unfaulted, and loads again.
#[test]
fn a_fired_once_task_is_held_and_its_key_is_not_read_again() {
    let mut b = Builder::new("app", "held", 1);
    let boolean = b.boolean();
    let number = b.number();
    let maybe = b.optional(number);
    b.fact("vip", boolean, Value::Bool(false));
    let tag = b.slot("tag", maybe, |e| {
        e.number(1.0).some();
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let show = b.action("show", &[], &[], move |e| {
        e.go(route, false);
    });
    let clear = b.action("clear", &[], &[tag], move |e| {
        e.none().store(tag);
    });
    let once = b.task(
        "once",
        |e| {
            e.fact(VIP);
        },
        TaskSchedule::Change,
        show,
    );
    b.task_key(once, move |e| {
        e.slot(tag).unwrap();
    });
    b.task_phone(once);
    b.task(
        "later",
        |e| {
            e.fact(VIP);
        },
        TaskSchedule::After(100),
        clear,
    );
    let nothing = b.action("nothing", &[], &[], |_| {});
    let own = b.entry(nothing, &[]);
    b.entry_on(own, Place::Client, On::Rest(Some(once))).entry_frequency(own, Frequency::Once);
    b.task_starts(once, own);
    let p = load_plan(b.finish(), &Provides::nothing()).unwrap();
    let on = with(known(&p), KnownFact::Fact(VIP), true, 2);
    let (_, _, record, _) = hosted_at_rest(&p, &Counts::new(&p), &Marks::new(&p), &on, own, Side::Client, 2).unwrap();
    assert!(record.ended().is_none() && record.shows());
    assert!(record.task(primer_plan::TaskId(0)).unwrap().fired.is_some());
    let wake = Event {
        now: Moment(102),
        side: Side::Client,
        plan: p.name(),
        generation: record.generation(),
        kind: EventKind::Wake,
    };
    let cleared = step(&p, record, View::default(), wake).record;
    assert_eq!(cleared.ended(), None);
    assert_eq!(cleared.slot(primer_plan::SlotId(0)), Some(&Value::None));
    assert_eq!(Record::load(&p, cleared.save()).as_ref(), Ok(&cleared));
}

/// Codex round 3's case: a task of its own `on rest` row is looked at in a
/// record whose entry is that row until it has fired there, in every copy.
/// Her phone starts `change(once(show))` at rest and shows the screen; its
/// start, forwarded with its note made, gives the server a record whose
/// task the server arms at the start's moment, due for a client since
/// `show` needs one (marked her phone's, the server holds it idle instead).
/// Her iPad, at rest, joins that record: its `arrive` runs `show` once and
/// shows the screen, with no second `started` note, and the start stays
/// counted once. Fired, the task is held on each copy, and every copy loads
/// as it is.
#[test]
fn a_forwarded_once_start_runs_on_the_device_that_joins_it() {
    for phone in [false, true] {
        let p = owning_marked(&[(Sched::Change, Does::Show, true)], phone);
        let on = with(known(&p), KnownFact::Fact(VIP), true, 2);
        let none = Marks::new(&p);
        let (_, _, her_phone, effects) = hosted_at_rest(&p, &Counts::new(&p), &none, &on, OWN, Side::Client, 2).unwrap();
        assert_eq!(notes(&effects), [(NoteKind::Started, 0), (NoteKind::Shown, 2)]);
        assert!(!her_phone.is_unsaid() && her_phone.shows());
        // Forwarded: counted once; the task due for a client, armed at 2, or
        // held idle when marked her phone's.
        let (mut server, counts, effects) =
            Record::forwarded(&p, &Counts::new(&p), RecordId(1), &on, &Held::default(), OWN, vec![], false, Moment(2)).unwrap();
        assert_eq!(notes(&effects), []);
        let e = &counts.entries[OWN.index()];
        assert_eq!((e.starts, e.open), (1, true));
        assert_eq!(server.ended(), None);
        let waits = if phone { TaskState::Idle } else { TaskState::Due { at: Moment(2) } };
        assert_eq!(server.task(TaskId(0)).map(|task| task.state), Some(waits));
        assert_eq!(Record::load(&p, server.save()).as_ref(), Ok(&server));
        // Her iPad joins at rest and shows the screen.
        let out = Offered {
            record: server.give(&p).unwrap(),
            ended_here: false,
            given: Vec::new(),
        };
        let (joined, marks) = begin_at_rest(&p, &counts, &none, &on, &Held::default(), Side::Client, Moment(10), RecordId(2), Some(&out)).unwrap();
        assert!(joined.joined);
        assert_eq!((&joined.counts, &marks), (&counts, &none));
        let arrived = step(&p, joined.record, View::default(), joined.event);
        assert!(arrived.record.ended().is_none() && arrived.record.shows());
        assert_eq!(n_of(&arrived.record), Some(1.0));
        assert!(notes(&arrived.effects).iter().all(|(kind, _)| *kind != NoteKind::Started));
        let after = host_takes(&p, &counts, OWN, &arrived.record, &arrived.effects, 10);
        assert_eq!(after.entries[OWN.index()].starts, 1);
        assert_eq!(Record::load(&p, arrived.record.save()).as_ref(), Ok(&arrived.record));
        // Fired, it is held on each copy: its `when` falls and rises, and
        // nothing runs again.
        let ipad = learn_vip(&p, learn_vip(&p, arrived.record, false, 11), true, 12);
        assert_eq!(n_of(&ipad), Some(1.0));
        let her_phone = learn_vip(&p, learn_vip(&p, her_phone, false, 11), true, 12);
        assert_eq!(n_of(&her_phone), Some(1.0));
    }
}

/// A `once` task that arms an `after` at rest: her phone forwards the start
/// before the task fired (`unsaid`). The server's record arms it at the
/// start's moment, as her phone's copy did, so whichever copy runs it runs
/// it once, at the same moment, and its `started` note, the same note on
/// every copy, counts the start once: her iPad, which joined the server's
/// record and was loaded again before it came due; her phone's own copy;
/// and the server's record her phone handed back unrun, which keeps it due
/// for a copy, since `show` needs her phone, and a device that joins runs.
#[test]
fn an_unsaid_once_start_runs_once_on_whichever_copy_fires_it() {
    let p = owning(&[(Sched::After(100), Does::Show, true)]);
    let on = with(known(&p), KnownFact::Fact(VIP), true, 2);
    let none = Marks::new(&p);
    let (_, _, phone, _) = hosted_at_rest(&p, &Counts::new(&p), &none, &on, OWN, Side::Client, 2).unwrap();
    assert!(phone.is_unsaid() && phone.ended().is_none());
    let (mut server, counts, _) = Record::forwarded(&p, &Counts::new(&p), RecordId(1), &on, &Held::default(), OWN, vec![], true, Moment(2)).unwrap();
    assert_eq!(counts.entries[OWN.index()].starts, 0);
    assert_eq!(server.task(TaskId(0)), phone.task(TaskId(0)));
    assert_eq!(Record::load(&p, server.save()).as_ref(), Ok(&server));
    let wake = |record: &Record, side: Side, now: i64| Event {
        now: Moment(now),
        side,
        plan: p.name(),
        generation: record.generation(),
        kind: EventKind::Wake,
    };
    // Her iPad joins, is loaded again, and runs it when it comes due.
    let out = Offered {
        record: server.give(&p).unwrap(),
        ended_here: false,
        given: Vec::new(),
    };
    let (joined, _) = begin_at_rest(&p, &counts, &none, &on, &Held::default(), Side::Client, Moment(10), RecordId(2), Some(&out)).unwrap();
    let ipad = step(&p, joined.record, View::default(), joined.event).record;
    assert!(ipad.ended().is_none());
    assert_eq!(n_of(&ipad), Some(0.0));
    let ipad = Record::load(&p, ipad.save()).unwrap();
    let fired = step(&p, ipad.clone(), View::default(), wake(&ipad, Side::Client, 102));
    assert_eq!((n_of(&fired.record), fired.record.shows()), (Some(1.0), true));
    assert_eq!(notes(&fired.effects)[0], (NoteKind::Started, 0));
    let counted = host_takes(&p, &counts, OWN, &fired.record, &fired.effects, 102);
    assert_eq!(counted.entries[OWN.index()].starts, 1);
    // Her phone's copy runs it at the same moment: the same note, counted
    // no more.
    let on_phone = step(&p, phone.clone(), View::default(), wake(&phone, Side::Client, 102));
    assert_eq!(n_of(&on_phone.record), Some(1.0));
    assert_eq!(host_takes(&p, &counted, OWN, &on_phone.record, &on_phone.effects, 102).entries[OWN.index()].starts, 1);
    // Handed back unrun: due on the server, run by the device that joins.
    let Taken::Record(back) = take_ending(&p, &server, phone) else {
        panic!("the timer-only copy is not taken back");
    };
    let mut due = step(&p, back.clone(), View::default(), wake(&back, Side::Server, 102)).record;
    assert_eq!(due.task(TaskId(0)).map(|task| task.state), Some(TaskState::Due { at: Moment(2) }));
    assert_eq!(n_of(&due), Some(0.0));
    let out = Offered {
        record: due.give(&p).unwrap(),
        ended_here: false,
        given: Vec::new(),
    };
    let (joined, _) = begin_at_rest(&p, &counts, &none, &on, &Held::default(), Side::Client, Moment(103), RecordId(2), Some(&out)).unwrap();
    let ran = step(&p, joined.record, View::default(), joined.event).record;
    assert_eq!((n_of(&ran), ran.shows()), (Some(1.0), true));
}

/// A task of its own `on rest` row on the server: started at rest there,
/// its record loaded again before it comes due, it runs once, its start is
/// counted once, and after its `when` falls and rises it is declined `once`.
#[test]
fn a_once_task_started_at_rest_on_the_server_runs_once() {
    let mut b = Builder::new("app", "server once", 1);
    b.needs_server(true);
    let boolean = b.boolean();
    let number = b.number();
    b.fact("vip", boolean, Value::Bool(false));
    let n = b.slot("n", number, |e| {
        e.number(0.0);
    });
    let nothing = b.action("nothing", &[], &[], |_| {});
    let bump = b.action("bump", &[], &[n], move |e| {
        e.slot(n).number(1.0).add().store(n);
    });
    let task = b.task(
        "t0",
        |e| {
            e.fact(VIP);
        },
        TaskSchedule::After(100),
        bump,
    );
    let own = b.entry(nothing, &[]);
    b.entry_on(own, Place::Server, On::Rest(Some(task))).entry_frequency(own, Frequency::Once);
    b.task_starts(task, own);
    let p = load_plan(b.finish(), &Provides::nothing()).unwrap();
    let on = with(known(&p), KnownFact::Fact(VIP), true, 2);
    let (counts, marks, record, _) = hosted_at_rest(&p, &Counts::new(&p), &Marks::new(&p), &on, own, Side::Server, 2).unwrap();
    assert!(record.is_unsaid() && record.ended().is_none());
    let record = Record::load(&p, record.save()).unwrap();
    let wake = Event {
        now: Moment(102),
        side: Side::Server,
        plan: p.name(),
        generation: record.generation(),
        kind: EventKind::Wake,
    };
    let fired = step(&p, record, View::default(), wake);
    assert_eq!(n_of(&fired.record), Some(1.0));
    assert_eq!(fired.record.ended(), Some(Ending::Finished));
    let counted = host_takes(&p, &counts, own, &fired.record, &fired.effects, 102);
    assert_eq!((counted.entries[own.index()].starts, counted.entries[own.index()].open), (1, false));
    let off = with(on, KnownFact::Fact(VIP), false, 200);
    let marked = rested(&p, &counted, &marks, &off, &Held::default(), Side::Server, Moment(200)).unwrap();
    let on = with(off, KnownFact::Fact(VIP), true, 201);
    assert_eq!(rested_decided(&p, &counted, &marked, &on, Side::Server, 201), Err(Declined::Once));
}

// Held answers: a start made with the answers its host already holds for
// reads of the root (`Held`), which the record starts with.

/// A client source `variant(name) -> text`, asked by the read `headline`
/// with the slot `name` ("headline") while the slot `on` holds (`on` starts
/// as `asking`). The slot `seen` (`option<string>`, none) takes what `headline`
/// holds. Entry 0, on the client's event "open", does `look`: `seen =
/// headline`, then goes to Main. Entry 1, on "rename", does `rename`:
/// `name = "other"`, then the same. With `rest`, entry 2 is the client's
/// `on rest` row, started by a root task when `current(headline)`; both do
/// `peek`, `seen = headline` alone.
fn reads_headline(asking: bool, rest: bool) -> (Plan, ReadId) {
    let mut b = Builder::new("app", "reads headline", 1);
    let boolean = b.boolean();
    let text = b.text();
    let maybe_text = b.optional(text);
    let name = b.slot("name", text, |e| {
        e.text("headline");
    });
    let on = b.slot("on", boolean, |e| {
        e.boolean(asking);
    });
    let seen = b.slot("seen", maybe_text, |e| {
        e.none();
    });
    let variant = b.declare_source("variant", &[("name", text)], Place::Client, text);
    let headline = b.read("headline", variant, 1, |e| {
        e.slot(name);
    });
    b.read_when(headline, |e| {
        e.slot(on);
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let look = b.action("look", &[], &[seen], |e| {
        e.read_value(headline).store(seen).go(route, false);
    });
    let rename = b.action("rename", &[], &[name, seen], |e| {
        e.text("other").store(name).read_value(headline).store(seen).go(route, false);
    });
    let open = b.entry(look, &[]);
    b.entry_on_event(open, Place::Client, "open");
    let renamed = b.entry(rename, &[]);
    b.entry_on_event(renamed, Place::Client, "rename");
    if rest {
        // At rest a start presents nothing: `peek` only reads.
        let peek = b.action("peek", &[], &[seen], |e| {
            e.read_value(headline).store(seen);
        });
        let resting = b.entry(peek, &[]);
        b.entry_on(resting, Place::Client, On::Rest(None));
        let task = b.task(
            "held",
            |e| {
                e.read_current(headline);
            },
            TaskSchedule::Change,
            peek,
        );
        b.task_starts(task, resting);
    }
    let provides = Provides::nothing().performing([("variant", Place::Client)]);
    (load_plan(b.finish(), &provides).expect("the plan loads"), headline)
}

fn holding(read: ReadId, value: Value) -> Held {
    Held { answers: vec![HeldAnswer { read, value }] }
}

/// The asks among `effects`.
fn asks_in(effects: &[Effect]) -> usize {
    effects.iter().filter(|effect| matches!(effect, Effect::Call { awaited: true, .. })).count()
}

/// A start of `entry` on the event `name` holding `held`, stepped through
/// its start: the record it leaves and the start's effects. The record
/// `begin` makes, and the one its start leaves, load as themselves.
fn started_holding(p: &Plan, held: &Held, entry: EntryId, name: &str) -> (Record, Vec<Effect>) {
    let begun = begin(p, &Counts::new(p), &known(p), held, entry, &event(name), Side::Client, Moment(5), RecordId(3), None).unwrap();
    assert_eq!(Record::load(p, begun.record.save()).as_ref(), Ok(&begun.record));
    let result = step(p, begun.record, View::default(), begun.event);
    assert_eq!(Record::load(p, result.record.save()).as_ref(), Ok(&result.record));
    (result.record, result.effects)
}

/// What `seen` holds.
fn seen(record: &Record) -> Value {
    record.state().slots()[2].clone()
}

/// The start's action reads the answer its host held: the read is current,
/// not pending, and nothing is asked. With none held it reads the empty
/// value, is pending, and the look asks.
#[test]
fn a_start_reads_the_answer_its_host_holds_and_asks_nothing_for_it() {
    let (p, headline) = reads_headline(true, false);
    let held = holding(headline, Value::text("sleep"));
    let (record, effects) = started_holding(&p, &held, EntryId(0), "open");
    assert_eq!(seen(&record), Value::some(Value::text("sleep")));
    assert_eq!(asks_in(&effects), 0, "{effects:?}");
    let status = record.state().read_status(headline).unwrap();
    assert!(status.current && !status.pending && !status.failed, "{status:?}");
    let read = &record.reads()[0];
    assert_eq!((read.value.clone(), read.answers.clone()), (Some(Value::text("sleep")), Some(Value::Record(vec![Value::text("headline")]))));
    // The record a start with held answers makes loads as itself.
    let made = Record::make(&p, RecordId(3), &known(&p), &held, Moment(5)).unwrap();
    assert_eq!(Record::load(&p, made.save()).as_ref(), Ok(&made));
    // Nothing held: the empty value, pending, asked.
    let (record, effects) = started_holding(&p, &Held::default(), EntryId(0), "open");
    assert_eq!(seen(&record), Value::None);
    assert_eq!(asks_in(&effects), 1, "{effects:?}");
    assert!(record.state().read_status(headline).unwrap().pending);
}

/// A held answer that does not fit the read's answer type leaves the read
/// empty with a `shape` failure, and the look does not ask for it.
#[test]
fn a_held_answer_that_does_not_fit_leaves_the_read_failed_and_unasked() {
    let (p, headline) = reads_headline(true, false);
    let held = holding(headline, Value::number(3.0).unwrap());
    let (record, effects) = started_holding(&p, &held, EntryId(0), "open");
    assert_eq!(seen(&record), Value::None);
    assert_eq!(asks_in(&effects), 0, "{effects:?}");
    let read = &record.reads()[0];
    assert_eq!(read.value, None);
    assert_eq!(read.failure.as_ref().map(|failure| failure.code), Some(FailureCode::Shape));
    assert!(record.state().read_status(headline).unwrap().failed);
}

/// A read whose `when` is false takes no held answer.
#[test]
fn a_read_whose_when_is_false_takes_no_held_answer() {
    let (p, headline) = reads_headline(false, false);
    let held = holding(headline, Value::text("sleep"));
    let (record, effects) = started_holding(&p, &held, EntryId(0), "open");
    assert_eq!(seen(&record), Value::None);
    assert_eq!(asks_in(&effects), 0, "{effects:?}");
    assert_eq!(record.reads()[0], ReadRecord::default());
}

/// The same read held twice, or a read the plan does not have, declines
/// the start as what the host knows not holding, and makes no record.
#[test]
fn a_held_list_that_names_a_read_twice_or_none_is_declined() {
    let (p, headline) = reads_headline(true, false);
    let twice = Held { answers: vec![HeldAnswer { read: headline, value: Value::text("a") }, HeldAnswer { read: headline, value: Value::text("b") }] };
    let past = holding(ReadId(1), Value::text("a"));
    for held in [twice, past] {
        let declined = begin(&p, &Counts::new(&p), &known(&p), &held, EntryId(0), &event("open"), Side::Client, Moment(5), RecordId(3), None).err();
        assert_eq!(declined, Some(Declined::Known), "{held:?}");
        assert!(Record::make(&p, RecordId(3), &known(&p), &held, Moment(5)).is_err());
    }
}

/// A held read whose arguments the start's action changes is asked by the
/// look, for its new arguments; the action read the held answer first.
#[test]
fn a_held_read_whose_arguments_the_start_changes_is_asked() {
    let (p, headline) = reads_headline(true, false);
    let held = holding(headline, Value::text("sleep"));
    let (record, effects) = started_holding(&p, &held, EntryId(1), "rename");
    let asked: Vec<Vec<Value>> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Call { arguments, awaited: true, .. } => Some(arguments.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(asked, vec![vec![Value::text("other")]], "{effects:?}");
    assert_eq!(seen(&record), Value::some(Value::text("sleep")));
    assert!(record.state().read_status(headline).unwrap().pending);
}

/// A start at rest takes the held answers too: a root task whose `when`
/// is `current(headline)` rises at rest only on a record made with the
/// answer held, and the start's action reads it. `rested` judges with the
/// held answers as `begin_at_rest` does.
#[test]
fn a_start_at_rest_takes_the_held_answers() {
    let (p, headline) = reads_headline(true, true);
    let k = known(&p);
    let fresh = Counts::new(&p);
    let none = Marks::new(&p);
    let held = holding(headline, Value::text("sleep"));
    assert_eq!(rested_decided(&p, &fresh, &none, &k, Side::Client, 5), Err(Declined::Rest));
    let (begun, marks) = begin_at_rest(&p, &fresh, &none, &k, &held, Side::Client, Moment(5), RecordId(3), None).unwrap();
    assert_eq!(marks.held, [true]);
    assert_eq!(started_through(&begun), EntryId(2));
    assert_eq!(Record::load(&p, begun.record.save()).as_ref(), Ok(&begun.record));
    let result = step(&p, begun.record, View::default(), begun.event);
    assert_eq!(seen(&result.record), Value::some(Value::text("sleep")));
    assert_eq!(asks_in(&result.effects), 0, "{:?}", result.effects);
    // With the answer held the `when` still holds: no mark to store.
    // Without it the `when` is false, and the mark is stored.
    assert_eq!(rested(&p, &fresh, &marks, &k, &held, Side::Client, Moment(6)), None);
    assert_eq!(rested(&p, &fresh, &marks, &k, &Held::default(), Side::Client, Moment(6)).map(|marks| marks.held), Some(vec![false]));
}

/// The load table's row for a record that has not started takes what a
/// held answer leaves, an answer or a `shape` failure with its arguments,
/// and still refuses an ask out or a refresh owed; a started record holding
/// a held answer loads too.
#[test]
fn a_record_that_has_not_started_loads_with_what_a_held_answer_leaves() {
    let (p, headline) = reads_headline(true, false);
    for value in [Value::text("sleep"), Value::number(3.0).unwrap()] {
        let made = Record::make(&p, RecordId(3), &known(&p), &holding(headline, value), Moment(5)).unwrap();
        assert_eq!(made.entry(), None);
        assert_eq!(Record::load(&p, made.save()).as_ref(), Ok(&made));
        let mut owed = made.save();
        owed.reads[0].refresh = true;
        assert!(Record::load(&p, owed).is_err());
        let mut out = made.save();
        out.reads[0].out = Some(nux_machine::Id { record: RecordId(3), generation: 0, counter: 1 });
        out.reads[0].out_for = Some(Value::Record(vec![Value::text("headline")]));
        assert!(Record::load(&p, out).is_err());
    }
    let (started, _) = started_holding(&p, &holding(headline, Value::text("sleep")), EntryId(0), "open");
    assert!(started.entry().is_some());
    assert_eq!(started.reads()[0].value, Some(Value::text("sleep")));
    assert_eq!(Record::load(&p, started.save()).as_ref(), Ok(&started));
}
