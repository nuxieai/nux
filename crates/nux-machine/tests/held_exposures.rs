//! Held experiment exposures (`nuxie/experiments::exposed`) waiting for their
//! `assigned(...)` read to answer: saved with [`Saved`], restored on
//! [`Record::load`], released when the answer lands, and dropped only if the
//! record ends before any answer.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{
    ASSIGNED, Cause, EXPERIMENTS, EXPOSED, Ending, Event, EventKind, FaultCode, Heard, HeldExposure, Id, Moment, ReadAnswer, Record,
    RecordId, Reply, Sent, Side, View, constant_arguments, exposed_name, step,
};
use primer_plan::limits::{MAX_OPEN_COUNTER, MAX_REQUESTS, MAX_SENDS, MAX_SENDS_SIZE, MAX_STEP_NUMBERS};
use primer_plan::{Builder, EntryId, ExternId, HandlerId, Place, Plan, Presentation, Provides, ReadId, TaskId, TaskSchedule, Value};

struct ExperimentPlan {
    plan: Plan,
    headline: ReadId,
    assigned: ExternId,
    exposed: ExternId,
    quit: HandlerId,
}

fn experiment_plan() -> ExperimentPlan {
    let mut b = Builder::new("app", "held-exposures", 1);
    let text = b.text();
    let boolean = b.boolean();
    let number = b.number();
    let maybe_text = b.optional(text);
    let maybe_number = b.optional(number);
    let variant = b.enumeration(&["calm", "sleep"]);
    let answer = b.optional(variant);

    let done = b.slot("done", boolean, |e| {
        e.boolean(false);
    });
    let assigned = b.declare_source(
        ASSIGNED,
        &[("name", text), ("split", maybe_text), ("holdout", maybe_number)],
        Place::Server,
        answer,
    );
    b.answered_by_library(assigned, EXPERIMENTS);
    let headline = b.read("headline", assigned, 3, |e| {
        e.text("headline").none().none();
    });
    let exposed = b.declare_told(EXPOSED, &[("name", text)], Place::Server);
    b.answered_by_library(exposed, EXPERIMENTS);

    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.text("headline").send(exposed, 1);
        e.go(route, false);
    });
    let quit = b.action("quit", &[], &[done], |e| {
        e.boolean(true).store(done);
    });
    let noop = b.action("noop", &[], &[], |_| {});
    let quit_handler = b.handler(main, "quit", &[], quit, &[]);
    b.entry(open, &[&|e| {
        e.slot(done);
    }]);
    b.task(
        "later",
        |e| {
            e.boolean(false);
        },
        TaskSchedule::After(86_400_000),
        noop,
    );

    let provides = Provides::nothing().performing([(ASSIGNED, Place::Server)]);
    let plan = Plan::load(b.finish(), &provides).unwrap();
    ExperimentPlan {
        plan,
        headline,
        assigned,
        exposed,
        quit: quit_handler,
    }
}

fn event(plan: &Plan, record: &Record, at: i64, kind: EventKind) -> Event {
    Event {
        now: Moment(at),
        side: Side::Client,
        plan: plan.name(),
        generation: record.generation(),
        kind,
    }
}

fn exposed_sends(plan: &Plan, record: &Record) -> Vec<String> {
    record
        .sends()
        .iter()
        .filter_map(|sent| exposed_name(plan.tables(), sent).map(str::to_owned))
        .collect()
}

fn answer_headline(exp: &ExperimentPlan, value: Value) -> ReadAnswer {
    ReadAnswer {
        read: exp.headline,
        arguments: constant_arguments(&exp.plan, exp.headline).unwrap(),
        reply: Reply::Value(vec![value]),
    }
}

#[test]
fn a_held_exposure_survives_save_and_load_and_releases_when_answered() {
    let exp = experiment_plan();
    let _ = exp.exposed;

    // Assigned variant ("sleep") after save and reload.
    let fresh = Record::new(&exp.plan, RecordId(1)).unwrap();
    let start = event(&exp.plan, &fresh, 1, EventKind::Start { entry: EntryId(0), fields: Vec::new() });
    let began = step(&exp.plan, fresh, View::default(), start);
    assert!(exposed_sends(&exp.plan, &began.record).is_empty(), "held while unanswered");

    let saved = began.record.save();
    let reloaded = Record::load(&exp.plan, saved).unwrap();
    assert!(exposed_sends(&exp.plan, &reloaded).is_empty(), "still held after reload");

    let refreshed = event(
        &exp.plan,
        &reloaded,
        2,
        EventKind::Refreshed {
            answers: vec![answer_headline(&exp, Value::some(Value::text("sleep")))],
        },
    );
    let answered = step(&exp.plan, reloaded, View::default(), refreshed);
    assert_eq!(exposed_sends(&exp.plan, &answered.record), vec!["headline".to_owned()]);

    // Holdout (`none`) after save and reload.
    let fresh = Record::new(&exp.plan, RecordId(2)).unwrap();
    let start = event(&exp.plan, &fresh, 1, EventKind::Start { entry: EntryId(0), fields: Vec::new() });
    let began = step(&exp.plan, fresh, View::default(), start);
    let reloaded = Record::load(&exp.plan, began.record.save()).unwrap();
    let refreshed = event(
        &exp.plan,
        &reloaded,
        2,
        EventKind::Refreshed {
            answers: vec![answer_headline(&exp, Value::None)],
        },
    );
    let answered = step(&exp.plan, reloaded, View::default(), refreshed);
    assert_eq!(exposed_sends(&exp.plan, &answered.record), vec!["headline".to_owned()]);
}

#[test]
fn a_record_that_ends_before_any_answer_drops_held_exposures() {
    let exp = experiment_plan();
    let fresh = Record::new(&exp.plan, RecordId(3)).unwrap();
    let start = event(&exp.plan, &fresh, 1, EventKind::Start { entry: EntryId(0), fields: Vec::new() });
    let began = step(&exp.plan, fresh, View::default(), start);
    let reloaded = Record::load(&exp.plan, began.record.save()).unwrap();

    let instance = reloaded.presented().first().expect("main presented").instance;
    let quit = event(
        &exp.plan,
        &reloaded,
        2,
        EventKind::Scene {
            instance,
            path: Vec::new(),
            heard: Heard::Handler(exp.quit),
            values: Vec::new(),
        },
    );
    let exited = step(&exp.plan, reloaded, View::default(), quit);
    assert_eq!(exited.record.ended(), Some(Ending::Exited));
    assert!(exposed_sends(&exp.plan, &exited.record).is_empty());

    let reloaded_ended = Record::load(&exp.plan, exited.record.save()).unwrap();
    let late = event(
        &exp.plan,
        &reloaded_ended,
        3,
        EventKind::Refreshed {
            answers: vec![answer_headline(&exp, Value::some(Value::text("calm")))],
        },
    );
    let after = step(&exp.plan, reloaded_ended, View::default(), late);
    assert!(exposed_sends(&exp.plan, &after.record).is_empty());
}

#[test]
fn bad_saved_held_exposures_are_refused_on_load() {
    let exp = experiment_plan();
    let fresh = Record::new(&exp.plan, RecordId(10)).unwrap();
    let start = event(&exp.plan, &fresh, 1, EventKind::Start { entry: EntryId(0), fields: Vec::new() });
    let base = step(&exp.plan, fresh, View::default(), start).record.save();
    assert_eq!(base.held_exposures.len(), 1);
    assert!(Record::load(&exp.plan, base.clone()).is_ok());

    // Read out of bounds.
    let mut bad_read = base.clone();
    bad_read.held_exposures[0].read = ReadId(99);
    assert_eq!(Record::load(&exp.plan, bad_read).unwrap_err().code, FaultCode::RecordMismatch);

    // Send out of bounds.
    let mut bad_send = base.clone();
    bad_send.held_exposures[0].send = ExternId(99);
    assert_eq!(Record::load(&exp.plan, bad_send).unwrap_err().code, FaultCode::RecordMismatch);

    // Send naming a source no `send` writes.
    let mut non_told_send = base.clone();
    non_told_send.held_exposures[0].send = exp.assigned;
    assert_eq!(Record::load(&exp.plan, non_told_send).unwrap_err().code, FaultCode::RecordMismatch);

    // Fields of the wrong type or arity.
    let mut wrong_type = base.clone();
    wrong_type.held_exposures[0].fields = vec![Value::Bool(true)];
    assert_eq!(Record::load(&exp.plan, wrong_type).unwrap_err().code, FaultCode::RecordMismatch);

    let mut wrong_arity = base.clone();
    wrong_arity.held_exposures[0].fields = Vec::new();
    assert_eq!(Record::load(&exp.plan, wrong_arity).unwrap_err().code, FaultCode::RecordMismatch);

    // Valid cause loads; bad task, due < armed, or index >= MAX_REQUESTS is refused.
    let valid_cause = Cause {
        task: TaskId(0),
        armed: Moment(1),
        due: Moment(10),
        index: 0,
    };
    let mut with_cause = base.clone();
    with_cause.held_exposures[0].cause = Some(valid_cause);
    assert!(Record::load(&exp.plan, with_cause).is_ok());

    for bad_cause in [
        Cause { task: TaskId(99), ..valid_cause },
        Cause { due: Moment(0), ..valid_cause },
        Cause { index: MAX_REQUESTS, ..valid_cause },
    ] {
        let mut s = base.clone();
        s.held_exposures[0].cause = Some(bad_cause);
        assert_eq!(Record::load(&exp.plan, s).unwrap_err().code, FaultCode::RecordMismatch);
    }

    // Unstarted record cannot carry held exposures.
    let mut unstarted = Record::new(&exp.plan, RecordId(11)).unwrap().save();
    unstarted.held_exposures.push(base.held_exposures[0].clone());
    assert_eq!(Record::load(&exp.plan, unstarted).unwrap_err().code, FaultCode::RecordMismatch);

    // Ended record cannot carry held exposures.
    let began = Record::load(&exp.plan, base.clone()).unwrap();
    let instance = began.presented().first().unwrap().instance;
    let quit = event(
        &exp.plan,
        &began,
        2,
        EventKind::Scene {
            instance,
            path: Vec::new(),
            heard: Heard::Handler(exp.quit),
            values: Vec::new(),
        },
    );
    let mut ended = step(&exp.plan, began, View::default(), quit).record.save();
    ended.held_exposures.push(base.held_exposures[0].clone());
    assert_eq!(Record::load(&exp.plan, ended).unwrap_err().code, FaultCode::RecordMismatch);
}

#[test]
fn held_exposures_share_sends_count_size_and_step_number_limits() {
    let exp = experiment_plan();
    let fresh = Record::new(&exp.plan, RecordId(20)).unwrap();
    let start = event(&exp.plan, &fresh, 1, EventKind::Start { entry: EntryId(0), fields: Vec::new() });
    let base = step(&exp.plan, fresh, View::default(), start).record.save();
    let entry = HeldExposure {
        read: exp.headline,
        send: exp.exposed,
        fields: vec![Value::text("headline")],
        cause: None,
    };

    // Combined count: 1 send + (MAX_SENDS - 1) held exposures == MAX_SENDS loads.
    let mut at_count = base.clone();
    let next_counter = at_count.counter;
    at_count.sends = vec![Sent {
        id: Id {
            record: RecordId(20),
            generation: 0,
            counter: next_counter,
        },
        send: exp.exposed,
        fields: vec![Value::text("headline")],
        cause: None,
    }];
    at_count.counter = next_counter + 1;
    at_count.held_exposures = vec![entry.clone(); MAX_SENDS as usize - 1];
    assert!(Record::load(&exp.plan, at_count.clone()).is_ok());

    // One more held exposure pushes combined count past MAX_SENDS -> refused.
    let mut past_count = at_count;
    past_count.held_exposures.push(entry.clone());
    assert_eq!(Record::load(&exp.plan, past_count).unwrap_err().code, FaultCode::RecordMismatch);

    // Combined size: inside MAX_SENDS_SIZE loads; past MAX_SENDS_SIZE is refused.
    let big_text = Value::Text("a".repeat(60_000));
    let fits_count = (MAX_SENDS_SIZE / 60_002) as usize;
    let mut within_size = base.clone();
    within_size.held_exposures = vec![
        HeldExposure {
            read: exp.headline,
            send: exp.exposed,
            fields: vec![big_text.clone()],
            cause: None,
        };
        fits_count
    ];
    assert!(Record::load(&exp.plan, within_size).is_ok());

    let mut past_size = base.clone();
    past_size.held_exposures = vec![
        HeldExposure {
            read: exp.headline,
            send: exp.exposed,
            fields: vec![big_text],
            cause: None,
        };
        fits_count + 1
    ];
    assert_eq!(Record::load(&exp.plan, past_size).unwrap_err().code, FaultCode::RecordMismatch);

    // Flushing MAX_SENDS held exposures at MAX_OPEN_COUNTER - MAX_STEP_NUMBERS
    // stays within MAX_OPEN_COUNTER and reloads cleanly.
    let mut at_counter_limit = base;
    at_counter_limit.held_exposures = vec![entry; MAX_SENDS as usize];
    at_counter_limit.counter = MAX_OPEN_COUNTER - MAX_STEP_NUMBERS;
    let loaded = Record::load(&exp.plan, at_counter_limit).unwrap();
    let refreshed = event(
        &exp.plan,
        &loaded,
        2,
        EventKind::Refreshed {
            answers: vec![answer_headline(&exp, Value::some(Value::text("sleep")))],
        },
    );
    let after = step(&exp.plan, loaded, View::default(), refreshed);
    assert_eq!(after.record.ended(), None);
    assert_eq!(after.record.sends().len(), MAX_SENDS as usize);
    assert!(after.record.held_exposures().is_empty());
    assert!(after.record.counter() <= MAX_OPEN_COUNTER);
    assert_eq!(Record::load(&exp.plan, after.record.save()), Ok(after.record));
}

#[test]
fn flushing_a_held_exposure_on_a_given_server_record_raises_generation() {
    let mut b = Builder::new("app", "held-exposures-server-given", 1);
    let text = b.text();
    let boolean = b.boolean();
    let number = b.number();
    let maybe_text = b.optional(text);
    let maybe_number = b.optional(number);
    let variant = b.enumeration(&["calm", "sleep"]);
    let answer = b.optional(variant);

    let done = b.slot("done", boolean, |e| {
        e.boolean(false);
    });
    let assigned = b.declare_source(
        ASSIGNED,
        &[("name", text), ("split", maybe_text), ("holdout", maybe_number)],
        Place::Server,
        answer,
    );
    b.answered_by_library(assigned, EXPERIMENTS);
    let headline = b.read("headline", assigned, 3, |e| {
        e.text("headline").none().none();
    });
    let exposed = b.declare_told(EXPOSED, &[("name", text)], Place::Server);
    b.answered_by_library(exposed, EXPERIMENTS);

    let open = b.action("open", &[], &[], |e| {
        e.text("headline").send(exposed, 1);
    });
    let noop = b.action("noop", &[], &[], |_| {});
    b.entry(open, &[&|e| {
        e.slot(done);
    }]);
    // Keep the record running after `headline` is answered.
    b.task(
        "later",
        |e| {
            e.slot(done).not();
        },
        TaskSchedule::After(86_400_000),
        noop,
    );
    let provides = Provides::nothing().performing([(ASSIGNED, Place::Server)]);
    let plan = Plan::load(b.finish(), &provides).unwrap();

    let fresh = Record::new(&plan, RecordId(30)).unwrap();
    let start = Event {
        now: Moment(1),
        side: Side::Server,
        plan: plan.name(),
        generation: fresh.generation(),
        kind: EventKind::Start { entry: EntryId(0), fields: Vec::new() },
    };
    let mut began = step(&plan, fresh, View::default(), start).record;
    let _copy = began.give(&plan).unwrap();
    assert!(began.is_given());
    assert!(!began.is_open());
    assert_eq!(began.generation(), 0);
    assert_eq!(began.held_exposures().len(), 1);

    let answer_sleep = ReadAnswer {
        read: headline,
        arguments: constant_arguments(&plan, headline).unwrap(),
        reply: Reply::Value(vec![Value::some(Value::text("sleep"))]),
    };

    // With a held exposure: releasing on the server raises generation and
    // clears `given`, while the released send keeps the pre-raise generation.
    let refreshed = Event {
        now: Moment(2),
        side: Side::Server,
        plan: plan.name(),
        generation: began.generation(),
        kind: EventKind::Refreshed { answers: vec![answer_sleep.clone()] },
    };
    let after = step(&plan, began.clone(), View::default(), refreshed);
    assert_eq!(after.record.ended(), None);
    assert_eq!(after.record.generation(), 1, "releasing a held exposure on a given server record voids the copy");
    assert!(!after.record.is_given());
    assert_eq!(after.record.sends().len(), 1);
    assert_eq!(after.record.sends()[0].id.generation, 0);
    assert!(after.record.held_exposures().is_empty());

    // Without any held exposure for that read: answering does not raise
    // generation or clear `given`.
    let mut without_held = began.save();
    without_held.held_exposures.clear();
    let loaded = Record::load(&plan, without_held).unwrap();
    let refreshed = Event {
        now: Moment(2),
        side: Side::Server,
        plan: plan.name(),
        generation: loaded.generation(),
        kind: EventKind::Refreshed { answers: vec![answer_sleep] },
    };
    let after = step(&plan, loaded, View::default(), refreshed);
    assert_eq!(after.record.ended(), None);
    assert_eq!(after.record.generation(), 0, "answering with no held exposure released does not void the copy");
    assert!(after.record.is_given());
}
