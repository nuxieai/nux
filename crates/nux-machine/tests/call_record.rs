//! A call's record: a record of the server program, started by `begin` for
//! the send its entry answers, with the record id the host makes from the
//! call's id. Its steps run in order on the machine as it is: each `let` a
//! send into a mutation whose `then` holds the steps after it. It ends with
//! an answer, with the first failure of a call it made, or done.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{
    Held, Counts, Effect, Ending, Event, EventKind, Failure, FailureCode, FaultCode, Id, Known, Moment, Record, RecordId,
    Reply, Saved, Side, StepResult, Trigger, View, begin, load_plan, step,
};
use primer_plan::limits::MAX_EFFECTS;
use primer_plan::{Builder, EntryId, ExternId, MutationId, Mode, Place, Plan, Provides, TypeId, Value};

fn text(s: &str) -> Value {
    Value::Text(s.to_owned())
}

/// The server, performing every extern these programs call.
fn server() -> Provides {
    let externs = ["create_contact", "post_message", "find_owner"].map(|name| (name, Place::Server));
    Provides::nothing().performing(externs).on_server()
}

/// `book_call(email): Contact`, by hand, as the compiler cuts it at each
/// `let`:
///
/// ```nux
/// send server book_call(email: string): Contact
///   let contact = create_contact(email=email, source="coach_offer")
///   post_message(channel="#sales", text=contact.id)
///   let owner = find_owner(id=contact.id)
///   contact
/// ```
///
/// Entry action `start` stores the email and sends `create_contact` into
/// `contact`; its `then`, `told`, tells `post_message` and sends
/// `find_owner` into `owner`; its `then`, `done`, answers the contact.
struct BookCall {
    plan: Plan,
    create: ExternId,
    post: ExternId,
    find: ExternId,
    contact: TypeId,
}

fn book_call() -> BookCall {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let text_ty = b.text();
    let contact = b.shape(&[("id", text_ty)]);
    let owner_ty = b.shape(&[("name", text_ty)]);
    let email = b.slot("email", text_ty, |e| {
        e.text("");
    });
    let create = b.declare_answered("create_contact", &[("email", text_ty), ("source", text_ty)], Place::Server, contact);
    let post = b.declare_told("post_message", &[("channel", text_ty), ("text", text_ty)], Place::Server);
    let find = b.declare_answered("find_owner", &[("id", text_ty)], Place::Server, owner_ty);
    let made = MutationId(0);
    let owner = MutationId(1);
    let done = b.action("done", &[], &[], |e| {
        e.mutation_value(made).unwrap().answer();
    });
    let told = b.action("told", &[], &[], |e| {
        e.text("#sales").mutation_value(made).unwrap().field(0).send(post, 2);
        e.mutation_value(made).unwrap().field(0).send_into(find, owner, 1);
    });
    b.mutation("contact", contact, Mode::Newest, Some(told));
    b.mutation("owner", owner_ty, Mode::Newest, Some(done));
    let start = b.action("start", &[("email", text_ty)], &[email], |e| {
        e.param(0).store(email);
        e.param(0).text("coach_offer").send_into(create, made, 2);
    });
    b.answering("book_call", Some(contact), start);
    BookCall {
        plan: load_plan(b.finish(), &server()).unwrap(),
        create,
        post,
        find,
        contact,
    }
}

/// A call's record, stepped on the server by hand.
struct Call<'p> {
    plan: &'p Plan,
    record: Record,
    now: i64,
}

impl<'p> Call<'p> {
    /// `begin` for the call whose id the host made `id` from, as a fresh
    /// call: no counts of other calls, what a server knows at the start.
    fn begin(plan: &'p Plan, id: u64, fields: Vec<Value>) -> (Call<'p>, Vec<Effect>) {
        let known = Known::start(plan.tables()).unwrap();
        let trigger = Trigger::Api { fields };
        let begun =
            begin(plan, &Counts::new(plan), &known, &Held::default(), EntryId(0), &trigger, Side::Server, Moment(0), RecordId(id), None).unwrap();
        assert!(begun.effects.is_empty());
        let mut call = Call {
            plan,
            record: begun.record,
            now: 0,
        };
        let effects = call.deliver_event(begun.event);
        (call, effects)
    }

    fn event(&self, kind: EventKind) -> Event {
        Event {
            now: Moment(self.now),
            side: Side::Server,
            plan: self.plan.name(),
            generation: self.record.generation(),
            kind,
        }
    }

    /// Step, check the effects stay inside `MAX_EFFECTS` and the record
    /// saves and loads as it is, and keep it.
    fn deliver_event(&mut self, event: Event) -> Vec<Effect> {
        let StepResult { record, effects, view } = step(self.plan, self.record.clone(), View::default(), event);
        assert_eq!(view, View::default());
        assert!(effects.len() <= MAX_EFFECTS as usize);
        assert_eq!(Record::load(self.plan, record.save()).as_ref().ok(), Some(&record));
        self.record = record;
        self.now += 1;
        effects
    }

    fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
        let event = self.event(kind);
        self.deliver_event(event)
    }

    fn answer(&mut self, call: Id, fields: Vec<Value>) -> Vec<Effect> {
        self.deliver(EventKind::Reply {
            call,
            reply: Reply::Value(fields),
        })
    }

    fn fail(&mut self, call: Id, code: FailureCode) -> Vec<Effect> {
        self.deliver(EventKind::Reply {
            call,
            reply: Reply::Failure(failure(code)),
        })
    }
}

fn failure(code: FailureCode) -> Failure {
    Failure {
        code,
        reason: "down".to_owned(),
        message: "The service is down.".to_owned(),
    }
}

/// The calls a step made, in order: their id, extern and arguments.
fn calls(effects: &[Effect]) -> Vec<(Id, ExternId, Vec<Value>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Call { id, ext, arguments, .. } => Some((*id, *ext, arguments.clone())),
            _ => None,
        })
        .collect()
}

fn ended(effects: &[Effect]) -> Option<Ending> {
    effects.iter().find_map(|effect| match effect {
        Effect::End { reason } => Some(reason.clone()),
        _ => None,
    })
}

#[test]
fn steps_run_in_order_and_the_record_ends_with_the_answer() {
    let c = book_call();
    let (mut call, effects) = Call::begin(&c.plan, 7, vec![text("ana@example.com")]);
    // Only the first call is made; nothing after it has run.
    let made = calls(&effects);
    assert_eq!(made.len(), 1);
    assert_eq!((made[0].1, made[0].2.clone()), (c.create, vec![text("ana@example.com"), text("coach_offer")]));
    assert!(call.record.sends().is_empty());
    assert_eq!(ended(&effects), None);

    // The contact lands: sales is told, and the owner is looked up.
    let effects = call.answer(made[0].0, vec![text("c_1")]);
    let found = calls(&effects);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].1, found[0].2.clone()), (c.find, vec![text("c_1")]));
    assert_eq!(call.record.sends().len(), 1);
    assert_eq!(call.record.sends()[0].send, c.post);
    assert_eq!(call.record.sends()[0].fields, vec![text("#sales"), text("c_1")]);
    assert_eq!(ended(&effects), None);

    // The owner lands: the record answers with the contact.
    let effects = call.answer(found[0].0, vec![text("Bo")]);
    assert!(calls(&effects).is_empty());
    assert_eq!(ended(&effects), Some(Ending::Answered(vec![text("c_1")])));
    assert_eq!(call.record.ended(), Some(Ending::Answered(vec![text("c_1")])));
    // The told send is kept past the end, to be delivered once.
    assert_eq!(call.record.sends().len(), 1);
    let _ = c.contact;
}

#[test]
fn a_call_with_no_answer_does_not_wait() {
    // `notify(text)`: tell sales, then answer at once.
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let text_ty = b.text();
    let ok = b.shape(&[("text", text_ty)]);
    let post = b.declare_told("post_message", &[("text", text_ty)], Place::Server);
    let start = b.action("start", &[("text", text_ty)], &[], |e| {
        e.param(0).send(post, 1);
        e.param(0).record(1).answer();
    });
    b.answering("notify", Some(ok), start);
    let plan = load_plan(b.finish(), &server()).unwrap();
    let (call, effects) = Call::begin(&plan, 1, vec![text("hi")]);
    assert_eq!(call.record.sends().len(), 1);
    assert_eq!(ended(&effects), Some(Ending::Answered(vec![text("hi")])));
}

#[test]
fn if_and_else_choose_the_step() {
    // `grade(vip: boolean): Grade`: `if vip` answers "gold", `else` "plain".
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let boolean = b.boolean();
    let text_ty = b.text();
    let grade = b.shape(&[("name", text_ty)]);
    let start = b.action("start", &[("vip", boolean)], &[], |e| {
        let otherwise = e.label();
        let after = e.label();
        e.param(0).jump_if_false(otherwise);
        e.text("gold").record(1).answer();
        e.jump(after);
        e.place(otherwise);
        e.text("plain").record(1).answer();
        e.place(after);
    });
    b.answering("grade", Some(grade), start);
    let plan = load_plan(b.finish(), &server()).unwrap();
    let (_, effects) = Call::begin(&plan, 1, vec![Value::Bool(true)]);
    assert_eq!(ended(&effects), Some(Ending::Answered(vec![text("gold")])));
    let (_, effects) = Call::begin(&plan, 2, vec![Value::Bool(false)]);
    assert_eq!(ended(&effects), Some(Ending::Answered(vec![text("plain")])));
}

#[test]
fn a_failure_ends_the_record_with_it_and_nothing_after_it_runs() {
    let c = book_call();
    let (mut call, effects) = Call::begin(&c.plan, 7, vec![text("ana@example.com")]);
    let made = calls(&effects);
    let effects = call.fail(made[0].0, FailureCode::Refused);
    // Sales is not told, nothing is looked up, and the call fails with
    // the step's failure.
    assert!(calls(&effects).is_empty());
    assert!(call.record.sends().is_empty());
    assert_eq!(ended(&effects), Some(Ending::Failed(failure(FailureCode::Refused))));
    assert_eq!(call.record.ended(), Some(Ending::Failed(failure(FailureCode::Refused))));
}

#[test]
fn a_failure_in_a_told_send_s_steps_ends_its_record_too() {
    // `log_call(email)`, no answer type: `let x = create_contact(...)`,
    // then tell sales. Nobody waits for it; a failure still ends it there.
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let text_ty = b.text();
    let contact = b.shape(&[("id", text_ty)]);
    let create = b.declare_answered("create_contact", &[("email", text_ty)], Place::Server, contact);
    let post = b.declare_told("post_message", &[("text", text_ty)], Place::Server);
    let made = MutationId(0);
    let told = b.action("told", &[], &[], |e| {
        e.mutation_value(made).unwrap().field(0).send(post, 1);
    });
    b.mutation("contact", contact, Mode::Newest, Some(told));
    let start = b.action("start", &[("email", text_ty)], &[], |e| {
        e.param(0).send_into(create, made, 1);
    });
    b.answering("log_call", None, start);
    let plan = load_plan(b.finish(), &server()).unwrap();

    let (mut call, effects) = Call::begin(&plan, 3, vec![text("ana@example.com")]);
    let effects = call.fail(calls(&effects)[0].0, FailureCode::Timeout);
    assert!(call.record.sends().is_empty());
    assert_eq!(ended(&effects), Some(Ending::Failed(failure(FailureCode::Timeout))));

    // And done, it finishes.
    let (mut call, effects) = Call::begin(&plan, 4, vec![text("bo@example.com")]);
    let effects = call.answer(calls(&effects)[0].0, vec![text("c_2")]);
    assert_eq!(call.record.sends().len(), 1);
    assert_eq!(ended(&effects), Some(Ending::Finished));
}

#[test]
fn the_same_call_finds_the_same_record_and_the_same_ids() {
    let c = book_call();
    let (first, a) = Call::begin(&c.plan, 7, vec![text("ana@example.com")]);
    let (second, b) = Call::begin(&c.plan, 7, vec![text("ana@example.com")]);
    assert_eq!(first.record, second.record);
    assert_eq!(a, b);
    let (other, c_effects) = Call::begin(&c.plan, 8, vec![text("ana@example.com")]);
    assert_ne!(calls(&a)[0].0, calls(&c_effects)[0].0);
    let _ = other;
}

#[test]
fn the_same_start_or_reply_delivered_twice_changes_nothing() {
    let c = book_call();
    let (mut call, effects) = Call::begin(&c.plan, 7, vec![text("ana@example.com")]);
    let made = calls(&effects)[0].0;

    // The start again: the record has started, so it is refused.
    let before = call.record.clone();
    let again = call.deliver(EventKind::Start {
        entry: EntryId(0),
        fields: vec![text("ana@example.com")],
    });
    assert!(again.is_empty());
    assert_eq!(call.record, before);

    // The reply, then the same reply again: the call is no longer out.
    let effects = call.answer(made, vec![text("c_1")]);
    assert_eq!(calls(&effects).len(), 1);
    let before = call.record.clone();
    let again = call.answer(made, vec![text("c_1")]);
    assert!(again.is_empty());
    assert_eq!(call.record.save(), before.save());
    assert_eq!(call.record.sends().len(), 1);

    // A reply to an ended record changes nothing either.
    let found = calls(&effects)[0].0;
    call.answer(found, vec![text("Bo")]);
    let done = call.record.clone();
    assert!(call.answer(found, vec![text("Bo")]).is_empty());
    assert!(call.fail(found, FailureCode::Error).is_empty());
    assert_eq!(call.record.save(), done.save());
}

#[test]
fn a_record_saved_between_two_calls_and_loaded_again_makes_the_next_and_repeats_none() {
    let c = book_call();
    let (mut call, effects) = Call::begin(&c.plan, 7, vec![text("ana@example.com")]);
    let made = calls(&effects)[0].0;
    let effects = call.answer(made, vec![text("c_1")]);
    let found = calls(&effects)[0].0;

    // The server stops here and starts again from what it saved.
    let saved: Saved = call.record.save();
    let mut again = Call {
        plan: &c.plan,
        record: Record::load(&c.plan, saved).unwrap(),
        now: call.now,
    };
    // The first call is not out any more: its reply again does nothing.
    assert!(again.answer(made, vec![text("c_1")]).is_empty());
    // The second lands and the record answers; nothing is called again.
    let effects = again.answer(found, vec![text("Bo")]);
    assert!(calls(&effects).is_empty());
    assert_eq!(again.record.sends().len(), 1);
    assert_eq!(ended(&effects), Some(Ending::Answered(vec![text("c_1")])));
}

#[test]
fn a_record_with_no_component_no_stack_and_no_waits_saves_and_loads_at_every_point() {
    let c = book_call();
    let (mut call, effects) = Call::begin(&c.plan, 7, vec![text("ana@example.com")]);
    assert!(call.record.presented().is_empty());
    // `deliver` loads every record it keeps; once more, explicitly, at the
    // end, with the answer it ended with.
    let effects = call.answer(calls(&effects)[0].0, vec![text("c_1")]);
    call.answer(calls(&effects)[0].0, vec![text("Bo")]);
    let loaded = Record::load(&c.plan, call.record.save()).unwrap();
    assert_eq!(loaded.ended(), Some(Ending::Answered(vec![text("c_1")])));
}

#[test]
fn a_call_s_record_finishes_under_the_version_it_started_on() {
    let c = book_call();
    let (call, _) = Call::begin(&c.plan, 7, vec![text("ana@example.com")]);
    let mut saved = call.record.save();
    assert_eq!(saved.version, 1);
    saved.version = 2;
    assert_eq!(Record::load(&c.plan, saved).unwrap_err().code, FaultCode::RecordMismatch);
}

#[test]
fn steps_that_finish_without_answering_a_send_that_waits_fault() {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let text_ty = b.text();
    let ok = b.shape(&[("text", text_ty)]);
    let start = b.action("start", &[], &[], |_| {});
    b.answering("ping", Some(ok), start);
    let plan = load_plan(b.finish(), &server()).unwrap();
    let (call, effects) = Call::begin(&plan, 1, vec![]);
    assert_eq!(ended(&effects), Some(Ending::Fault(FaultCode::ActionCheck)));
    assert_eq!(call.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
}

#[test]
fn an_answer_that_does_not_fit_the_answer_type_faults() {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let text_ty = b.text();
    let ok = b.shape(&[("text", text_ty)]);
    let start = b.action("start", &[], &[], |e| {
        e.number(1.0).record(1).answer();
    });
    b.answering("ping", Some(ok), start);
    let plan = load_plan(b.finish(), &server()).unwrap();
    let (_, effects) = Call::begin(&plan, 1, vec![]);
    assert_eq!(ended(&effects), Some(Ending::Fault(FaultCode::ActionCheck)));
}

#[test]
fn a_saved_ending_names_only_what_a_step_of_its_plan_could_leave() {
    let c = book_call();
    let (mut call, effects) = Call::begin(&c.plan, 7, vec![text("ana@example.com")]);
    let effects = call.answer(calls(&effects)[0].0, vec![text("c_1")]);
    call.answer(calls(&effects)[0].0, vec![text("Bo")]);
    let saved = call.record.save();
    let refused = |ended: Ending| {
        let mut saved = saved.clone();
        saved.ended = Some(ended);
        Record::load(&c.plan, saved).map(|_| ()).unwrap_err().code
    };
    // An answer of another shape.
    assert_eq!(refused(Ending::Answered(vec![Value::Bool(true)])), FaultCode::RecordMismatch);
    assert_eq!(refused(Ending::Answered(vec![])), FaultCode::RecordMismatch);
    // A server program never exits, and its answered send never finishes.
    assert_eq!(refused(Ending::Exited), FaultCode::RecordMismatch);
    assert_eq!(refused(Ending::Finished), FaultCode::RecordMismatch);
    // A failure loads.
    let mut failed = saved.clone();
    failed.ended = Some(Ending::Failed(failure(FailureCode::Offline)));
    Record::load(&c.plan, failed).unwrap();
}

#[test]
fn a_person_s_record_never_holds_an_answer_or_a_failure_as_its_ending() {
    let mut b = Builder::new("app", "exp", 1);
    let number = b.number();
    let n = b.slot("n", number, |e| {
        e.number(0.0);
    });
    let start = b.action("start", &[], &[n], |e| {
        e.number(1.0).store(n);
    });
    b.entry(start, &[]);
    let plan = load_plan(b.finish(), &Provides::nothing()).unwrap();
    let mut record = Record::new(&plan, RecordId(1)).unwrap();
    let StepResult { record: ended_record, .. } = step(
        &plan,
        record.clone(),
        View::default(),
        Event {
            now: Moment(0),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start {
                entry: EntryId(0),
                fields: vec![],
            },
        },
    );
    assert_eq!(ended_record.ended(), Some(Ending::Finished));
    record = ended_record;
    for ending in [Ending::Answered(vec![]), Ending::Failed(failure(FailureCode::Offline))] {
        let mut saved = record.save();
        saved.ended = Some(ending);
        assert_eq!(Record::load(&plan, saved).unwrap_err().code, FaultCode::RecordMismatch);
    }
}

/// A call's record whose steps change nothing is not `unstarted`: it
/// finishes, so its caller has an outcome.
#[test]
fn a_call_whose_steps_change_nothing_finishes() {
    let mut b = Builder::new("app", "exp", 1);
    b.server_program();
    let nothing = b.action("nothing", &[], &[], |_| {});
    b.answering("ping", None, nothing);
    let plan = load_plan(b.finish(), &server()).unwrap();
    let (call, effects) = Call::begin(&plan, 1, vec![]);
    assert_eq!(call.record.ended(), Some(Ending::Finished));
    assert_eq!(effects.last(), Some(&Effect::End { reason: Ending::Finished }));
}
