//! One step: `step(plan, record, view, event) -> (record, view, effects)`.
//!
//! This holds the steps of `specs/experience-machine.md` section 4 that the
//! machine has today, in its order: step 1's check; step 2, taking in `now`
//! and what a `known` brings, working the derives out again and checking
//! exit; step 3, finding the action (an entry's `do`, a handler's, a route's
//! close action, or the `then` of the mutation a reply lands in); steps 4
//! and 5, running it as one transaction, after run or owe where it applies,
//! and applying its requests, sends among them; step 6,
//! checking exit again; steps 7 to 9, the tasks and what is owed (`settle`);
//! step 10, the ending rule; step 11, the view's props and bindings on a
//! client (`view`); step 12, asking for the next wake; and step 13, on a
//! client saying which saved slots changed (`save`), then `hand over` when
//! a client's copy has ended its Client Experience (`ends`) or the server
//! offers its record (`offers`).
//!
//! **Saved slots.** On a client, whenever a committed action writes a slot
//! the plan saves as the person goes, the value that slot held before its
//! first write in the step is kept (moved out of the transaction's rollback
//! list with no copy, and its comparison charged once, at the slot's first
//! committed write in the step). As the step leaves the record, whatever
//! ended it (other than `unstarted`), each one whose value differs is listed
//! in slot order with its new value in one `save`, after everything but
//! `hand over`. A slot untouched by the step or written back to the value it
//! already had is not listed and costs nothing. The server never saves.
//!
//! **Given values.** An `arrive` may carry saved slots' values as the
//! server has them, each with the moment it changed (`GivenValue`). They
//! never refuse the event and never fault the record: step 1 checks only
//! its items. Step 2 lays them on the record after the items (`lay_given`),
//! in order, each that fits (`given_kept`): the first value given for its
//! slot, a slot the plan saves, a value within what one value holds and of
//! its type, the event's size after the items and the values before it
//! inside `MAX_EVENT_SIZE`, and the slots it leaves inside `MAX_STATE_SIZE`.
//! One that does not fit is held, its slot keeping what it had; one equal
//! to the value held changes nothing. They come from outside, so each is
//! measured before it is type checked, and every walk over them is charged
//! to the step's one budget, kept or held. `lay_given` holds back
//! `GIVEN_RESERVE` (plus `Plan::given_moments_work` when the plan has
//! tasks) from the step's remaining budget for the rest of the step before
//! `given_kept` runs; when the budget given to `given_kept` runs out, it
//! lays the values already kept and holds every remaining one without
//! walking it. They are laid directly on state before any action runs, so a
//! copy does not save back what it was given. Once the derives
//! are worked out again over them, and before anything else in the step
//! runs, the tasks are looked at once with nothing allowed to run
//! (`arm_given`): a task whose `when` holds then and that arms or starts
//! again is armed from the latest moment among the given values that
//! changed and that its `when` or key reads, no later than `now` and no
//! earlier than its last firing (`given_moments`), so a timer counts from
//! the tap on the device that saved it. Every arming after that look is
//! from `now`, whatever caused it (an action changing a slot, a refresh, a
//! send into or a clear of a mutation, or a task going off and on again):
//! only an arming the given values alone caused is backdated, and a timer
//! counts from the change that last set it.
//!
//! **Copies and endings.** An `opened` (server only) marks the record open
//! and runs nothing; while it is open the deadlines of what is owed do not
//! count, and nothing is dropped for having no deadline: run or owe owes
//! it. When the server's step commits an action on a record it gave out and
//! has not heard opened, or an owed action's `else` runs because its
//! deadline came, the generation rises once, at the end of the step, so
//! every id the step made carries the generation it began with
//! (`raise_generation`).
//!
//! **The environment and each place.** An `environment` event carries the
//! session's whole environment, and a `place` event one presented
//! instance's whole place. Step 2 takes either into the view and marks each
//! field that differs from what the view held (a place's only for the
//! instance told); it runs no action, and step 11 works out again only the
//! bindings that read a marked field, in the same step. Both are the
//! client's: a step on a client returns the environment whatever happens to
//! the record, and a place for as long as its instance is presented; the
//! server has neither.
//!
//! **The view.** On a client the view handed in is settled against the
//! record first (`view::settle`), so every step returns a view that fits the
//! record it returns, even one whose event fails step 1; on the server the
//! view is empty in and out. A `scene` names an instance by its path (the
//! presented instance, then a region and key per step); one that names no
//! live instance fails step 1. It works out its handler's or engine event's
//! arguments over that instance's view and runs its component action over
//! the view's slots, or the root action behind its action prop as step 4
//! runs any action. The stack's changes reach the view at step 11: instances that
//! left are dropped, and one just presented is worked out there, in the step
//! that presents it. Step 11's `scene` effects come after everything the
//! actions asked for and just before step 12's `wake at`; a fault in step 12
//! drops them with the view, as a fault in step 11 itself does.
//! The step reads no clock, performs nothing and cannot panic. Every loop in
//! it is bounded by the plan or by a fixed limit, and charged to the step's
//! one budget, which it makes first and which everything in the step
//! shares, the tasks' and the owed action included.
//!
//! **Run or owe** ([`verdict`], the one place it is decided). An action that
//! does not need a client (its home is not `client`) runs. An entry's `do`
//! that does has a deadline worked out once as it comes up: its `within`
//! counted from `now`; with none it has no deadline. At or past its
//! deadline it does not run and its `else` does. A client host with `here`
//! true, and something presented or `clear` true, runs it; so does a client
//! for the `do` of an entry with no `within`, for which `begin` found
//! `here` and `clear` true (section 6) before the new record knew them.
//! Otherwise it is owed until its deadline, or dropped when it has none. A
//! task's action takes the same test with no deadline, and one that cannot
//! run leaves its task due (`tasks.rs`); a closed app catches up on each
//! missed wake at its own moment before it says she is here, so a task
//! comes due at its own moment. Presses and closes skip the test; so does a
//! reply's `then`, unless nothing is presented and its action presents (its
//! body holds a `go`, [`Plan::presents`]): then it runs or is dropped.
//! Where the documents are silent, decided here and in the model alike: an
//! `else` that needs a client goes through the same test with no deadline,
//! so it runs or is dropped (`run_else`); and a tripped owed action or
//! `else` ends the record in a fault as any tripped action does, ending
//! leaving nothing owed. An owed action leaves the list only in the commit
//! of its own action or its `else` (`run_settling`).
//!
//! Every bound [`Record::load`] puts on a record is kept by a step, so any
//! record a step returns loads again. Where a step could not stay inside one
//! (a stack past `MAX_PRESENTED`, slots past `MAX_STATE_SIZE`, sends past
//! `MAX_SENDS` or `MAX_SENDS_SIZE`, a counter with no room for another
//! step) it ends the record in a fault instead; a
//! `known` that would leave the record knowing more than `MAX_KNOWN_SIZE`
//! fails step 1 and changes nothing.
//!
//! An action's outcome is decided whole inside its transaction (see
//! `transaction`): its requests resolved and charged, the record's limits
//! checked, and step 6's exit check made over the new values. Applying a
//! [`Committed`] cannot fail, so an action either lands with every request
//! applied or lands nothing and requests nothing.
//!
//! **Replies.** A `reply` answers a send into a mutation that is out: its
//! value lands (the mutation's value, its failure cleared), or its failure
//! does (the value kept). The send leaves what is out, the derives are
//! worked out again, and a value runs the mutation's `then` once; a failure
//! runs nothing. Then a `queue` makes its
//! next waiting send, if nothing is out. A reply to a send no longer out (a
//! newer send let it go, or `none` was assigned) fails step 1 and changes
//! nothing; its call was still performed.
//!
//! Hosts deliver a record's events in the order they happened: an event
//! whose `now` is earlier than the record's last step fails step 1 (an
//! engineering choice, made the same way in the model). A `known` or a
//! `wake` is for a record that has started; a `wake` only for the moment
//! the record last asked for.
//!
//! **Reads.** A read's record holds facts: the latest answer and the
//! arguments it answers, the latest failure and the arguments it failed
//! for, the ask out and its arguments, and whether a refresh is owed. What
//! the read is (pending, current, failed) is never kept: it is worked out
//! wherever it is read, from those facts and its `when` and arguments as
//! they are (`ReadRecord::status`). Its `when` and arguments are worked out
//! in every pass over the derives, at the read's position among them, so a
//! derive, an exit, a `then`, an action body or the view reads every read
//! as the values it reads leave it, and no pass needs another after it.
//!
//! The facts change only here: a reply lands (`answer`: its answer or its
//! failure becomes the one for the arguments its ask was made with, and a
//! refresh owed is settled when those are the read's arguments now); a
//! host's `refreshed` lands its newer answers together (`refreshed`: each
//! for the arguments its read has now, the ask out dropped and a refresh
//! owed settled, before one working out of the derives); a
//! `refresh` or a mutation's `refreshes` owes the read a newer answer and
//! drops its ask out; and the look (`look`), once in a step, after the
//! values have settled (after steps 7 to 9) and before step 10, makes the
//! facts catch up with the values. It drops an ask out whose arguments are
//! no longer the read's, or whose read's `when` is false (its reply, when
//! it comes, fails step 1), and it asks for each read that is pending with
//! no ask out for its arguments: a call awaited like a send into a
//! mutation, its id from the counter. On the server a read of a `client`
//! source does not ask; a client asks. The look changes nothing a read is,
//! so nothing worked out before it is behind it. A read's `when` and
//! arguments that read the clock, directly or through a derive, give the
//! moment they next change by time alone in the pass's horizon; step 12's
//! wake includes it, and the `wake` at that moment is a step, whose look
//! asks.
//!
//! The next wake (step 12) is worked out by `record::schedule` from the
//! record as the step leaves it, the same function over the same fields that
//! loading a record uses, so a record a step returns asks, once loaded, for
//! the wake the step asked for.

use primer_plan::compact_map::{EncodedMap, EncodedSet};

use primer_plan::limits::{MAX_EVENT_SIZE, MAX_GENERATION, MAX_KNOWN_SIZE, MAX_OPEN_COUNTER, MAX_PRESENTED, MAX_STATE_SIZE, MAX_STEPS};
use primer_plan::{
    ActionId, ActionRow, EntryId, Frequency, Measure, MutationId, On, Place, Plan, PlanKind, PlanName, ReadId, RouteId, RouteSurface, RouterOp, RowId, SlotId, StackRouteId, Tables, TaskId,
    Value,
};

use crate::view::{
    Bindings, CarriedPlaced, Carry, Changed, Environment, Held, Reached, Root, Stored, StoredAt, View, carry, carry_found, find, follow,
    heard_component, heard_values, path_size, reach, settle, start,
};

use crate::effect::{Effect, Ending, NoteKind};
use crate::eval::{Budget, Env, TripKind};
use crate::event::{Event, EventKind, Failure, GivenValue, Heard, Instance, Moment, ReadAnswer, Reply, Side, WebReturnMode};
use crate::events::{assigned_read_for, exposed_experiment};
use crate::fault::FaultCode;
use crate::known::{FactKnown, Known, KnownFact, KnownItem, ResourceState, fact_holds, is_boolean};
use crate::record::{Cause, HeldExposure, OnStack, OwedAt, OwedEntry, OwedTask, Presented, Record, Sent, Shown, ends, offers, owed_deadline, owed_task_deadline, schedule};
use crate::router;
use crate::state::MutationRecord;
use crate::transaction::{Args, Committed, Ready, Transaction, admit, admit_reply, exit_holds, transact};
use crate::tasks::{self, TaskState};

/// What a step returns. The view and the effects are one result: a host
/// keeps the view and applies the `scene` effects together (`view`).
#[derive(Clone, Debug, PartialEq)]
pub struct StepResult {
    pub record: Record,
    pub view: View,
    pub effects: Vec<Effect>,
}

/// Run one event against a record. An event that fails step 1's check
/// returns the record exactly as it came, with no effects, and the view as
/// settled against it (on the server, empty).
pub fn step(plan: &Plan, record: Record, view: View, event: Event) -> StepResult {
    run(plan, record, view, event, false, false, &[], &[], None).0
}

/// Like [`step`], enforcing an optional [`crate::CapabilityGate`] across task
/// arming/firing, owed delivery settlement, and scene/action dispatch.
pub fn step_with_gate(
    plan: &Plan,
    record: Record,
    view: View,
    event: Event,
    gate: Option<&crate::CapabilityGate>,
) -> StepResult {
    run(plan, record, view, event, false, false, &[], &[], gate).0
}

/// Standalone local relaunch variant of [`step`]: resumes an already-presented
/// local checkpoint onto a freshly launched client host with zero mounted
/// views, emitting bottom-to-top `Effect::Present` + initial `Effect::Scene`
/// writes for surviving pages while stripping spurious `Pop`/`Scene` effects
/// for instances that were never mounted on the fresh host.
pub fn step_local_restore(plan: &Plan, record: Record, view: View, event: Event) -> StepResult {
    run(plan, record, view, event, true, false, &[], &[], None).0
}

/// Runs [`step`] (or [`step_local_restore`] when `restoring_local` is `true`)
/// while observing every committed state derivation, refresh, and task pass
/// during the step, returning `(StepResult, saw_unsatisfied_server_work)`:
/// - any active non-client read that is non-current or pending (including
///   transient refreshes even if a later task disables or restores the read),
/// - any read in `watch_active_reads` (e.g. conditional server-fact reads or
///   clock-argument reads) becoming active at any point during the step,
/// - any task in `watch_armed_tasks` (e.g. server-affecting `AfterMoment` or
///   restored tasks) entering `Armed` or `Due` at any point during the step.
pub fn step_observing_server_reads(
    plan: &Plan,
    record: Record,
    view: View,
    event: Event,
    restoring_local: bool,
    watch_active_reads: &[ReadId],
    watch_armed_tasks: &[TaskId],
) -> (StepResult, bool) {
    let (res, _, saw_non_current) =
        run(plan, record, view, event, restoring_local, true, watch_active_reads, watch_armed_tasks, None);
    (res, saw_non_current)
}

/// The fault step 11's work ends the record in for this event, if it trips,
/// for a model that has no view: the step as [`step`] runs it. A step whose
/// check refuses the event, or whose record ends before step 11, does not
/// reach it.
pub fn view_trips(plan: &Plan, record: Record, view: View, event: Event) -> Option<FaultCode> {
    run(plan, record, view, event, false, false, &[], &[], None).1
}

/// The step, the fault its step 11 tripped in, and whether any watched server
/// read or task became unsatisfied/armed during the step (when
/// `observe_server_reads` is enabled).
#[allow(clippy::too_many_arguments)]
fn run(
    plan: &Plan,
    record: Record,
    view: View,
    event: Event,
    restoring_local: bool,
    observe_server_reads: bool,
    watch_active_reads: &[ReadId],
    watch_armed_tasks: &[TaskId],
    gate: Option<&crate::CapabilityGate>,
) -> (StepResult, Option<FaultCode>, bool) {
    // The budget comes first; everything after charges it.
    let mut budget = Budget::for_limits(plan.limits());
    let client = event.side == Side::Client;
    // The server has no view and no environment: it steps over the default
    // view, whatever it is handed, and hands that back. A standalone local
    // restore starts from a freshly launched host with zero mounted views.
    let view = if !client {
        View::default()
    } else if restoring_local {
        View {
            instances: Vec::new(),
            left: Vec::new(),
            environment: view.environment,
            shared_surface: view.shared_surface,
        }
    } else {
        settle(plan, &record, view)
    };
    let Some(found) = check(plan, &record, &view, &event, &mut budget) else {
        let result = StepResult {
            record,
            view,
            effects: Vec::new(),
        };
        return (result, None, false);
    };
    let mut changed = Changed::new(plan.tables());
    changed.now = record.now != Some(event.now);
    let presented = if restoring_local { Vec::new() } else { record.stack() };
    let has_web_surface = plan.tables().has_web_surface();
    let mut stepping = Stepping {
        plan,
        t: plan.tables(),
        name: plan.name(),
        now: event.now,
        side: event.side,
        record,
        effects: Vec::new(),
        view,
        changed,
        stored: None,
        carried_placed: None,
        view_tripped: None,
        saved: EncodedMap::new(),
        arriving: matches!(event.kind, EventKind::Arrive { .. }),
        starting: matches!(event.kind, EventKind::Start { .. }),
        restoring_local,
        observe_server_reads,
        watch_active_reads,
        watch_armed_tasks,
        saw_non_current_server_read: false,
        haptics_emitted: 0,
        armed_from: Vec::new(),
        firing: None,
        told: 0,
        raise: false,
        before: Vec::new(),
        presented,
        has_web_surface,
        pending_web_open: false,
        step_writes: EncodedMap::new(),
        gate,
        gate_blocked_task: false,
    };
    stepping.before = if restoring_local {
        Vec::new()
    } else {
        stepping.router_entries()
    };
    let mut given = Vec::new();
    let (values, items, failure, answers) = match event.kind {
        EventKind::Start { fields, .. } => (fields, Vec::new(), None, Vec::new()),
        EventKind::Scene { values, .. } => (values, Vec::new(), None, Vec::new()),
        EventKind::Closed { .. }
        | EventKind::PresentationEnd { .. }
        | EventKind::WebSurfaceResume { .. }
        | EventKind::WebSurfaceCancel
        | EventKind::Wake
        | EventKind::Environment { .. }
        | EventKind::Place { .. }
        | EventKind::Carried { .. }
        | EventKind::Opened
        | EventKind::Navigate { .. } => {
            (Vec::new(), Vec::new(), None, Vec::new())
        }
        EventKind::Reply {
            reply: Reply::Value(fields),
            ..
        } => (fields, Vec::new(), None, Vec::new()),
        EventKind::Reply {
            reply: Reply::Failure(failure),
            ..
        } => (Vec::new(), Vec::new(), Some(failure), Vec::new()),
        EventKind::Known { items } => (Vec::new(), items, None, Vec::new()),
        EventKind::Arrive { items, given: values } => {
            given = values;
            (Vec::new(), items, None, Vec::new())
        }
        EventKind::Refreshed { answers } => (Vec::new(), Vec::new(), None, answers),
    };
    stepping.past_check(found, values, items, given, failure, answers, &mut budget);
    if restoring_local {
        // The freshly launched host began with zero mounted views: strip any
        // `Pop`/`Scene` effects targeting instances that were never presented
        // in this restore step (e.g., closed by an exit or replaced before draw).
        let presented_in_step: EncodedSet<Instance> = stepping
            .effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Present { instance, .. } => Some(*instance),
                _ => None,
            })
            .collect();
        stepping.effects.retain(|effect| match effect {
            Effect::Pop { instance } | Effect::Scene { instance, .. } => presented_in_step.contains(instance),
            _ => true,
        });
    }
    stepping.raise_generation();
    // Step 13: on a client, the saved slots this step changed, after
    // everything else but `hand over`. A start that did not happen saves
    // nothing: its one effect is its end.
    if stepping.record.ended != Some(Ending::Unstarted) {
        stepping.save();
    }
    // Then, after everything else: a lookup over the record as the step
    // leaves it, which does not change it. On a client `hand over` says
    // this copy has ended its Client Experience; on the server, that the
    // record is offered.
    let over = match event.side {
        Side::Client => ends(&stepping.record),
        Side::Server => offers(&stepping.record),
    };
    if over {
        stepping.effects.push(Effect::HandOver);
    }
    // An ended record has nothing presented, whatever ended it: a fault in
    // any part of the step included. The view is emptied, its environment
    // kept (`View::remade`).
    let view = if stepping.record.ended.is_none() {
        stepping.view
    } else {
        stepping.view.emptied()
    };
    let result = StepResult {
        record: stepping.record,
        view,
        effects: stepping.effects,
    };
    (result, stepping.view_tripped, stepping.saw_non_current_server_read)
}

/// What a `scene` reaches, for a model that has no view: whether the step
/// refuses it, runs nothing in the root, runs a root action with these
/// arguments, or ends in a fault before any root action. Worked out as the
/// step does it (the view settled, step 1, `now` taken in and the derives
/// worked out again, the instance worked out if it is not yet, its handler's
/// arguments and component action), from copies, on a fresh budget.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    Refused,
    Nothing,
    Root { action: ActionId, args: Vec<Value> },
    Fault,
}

pub fn scene_reach(plan: &Plan, record: &Record, view: View, event: &Event) -> Reach {
    let t = plan.tables();
    let mut budget = Budget::for_limits(plan.limits());
    if event.side != Side::Client {
        return Reach::Refused;
    }
    let view = settle(plan, record, view);
    let (
        Some(Found::Scene {
            position,
            node,
            heard,
        }),
        EventKind::Scene { values, .. },
    ) = (check(plan, record, &view, event, &mut budget), &event.kind)
    else {
        return Reach::Refused;
    };
    let mut record = record.clone();
    record.now = Some(event.now);
    let known = record.known.clone();
    let env = Env {
        now: event.now,
        known: &known,
    };
    if record.state.rework(t, Some(env), true, &mut budget).is_err() {
        return Reach::Fault;
    }
    let Some(presented) = record.stack().get(position).copied() else {
        return Reach::Refused;
    };
    let root = Root {
        record: &record,
        now: event.now,
        query_mask: crate::eval::QueryMask::NONE,
    };
    let instance = view.instances.get(position);
    let place = instance.map(|view| view.place).unwrap_or_default();
    let top = match instance.and_then(|view| view.state.clone()) {
        Some(state) => state,
        None => match start(t, presented, &root, Some((&view.environment, &place)), &mut budget) {
            Ok(state) => state,
            Err(_) => return Reach::Fault,
        },
    };
    let held = Held {
        route: presented,
        top: &top,
        nested: instance.map_or(&[], |view| view.nested.as_slice()),
        environment: Some((&view.environment, &place)),
        settled_presentations: record.settled_presentations(),
    };
    match reach(plan, &held, node, heard, values, &mut budget) {
        Ok(Reached { root: Some((action, args)), .. }) => Reach::Root { action, args },
        Ok(_) => Reach::Nothing,
        Err(_) => Reach::Fault,
    }
}

/// Whether step 1 accepts `event` on `record` and `view` (using the same
/// validation, limits, and budget as [`step`]).
pub fn accepts(plan: &Plan, record: &Record, view: &View, event: &Event) -> bool {
    let view = if event.side == Side::Client {
        settle(plan, record, view.clone())
    } else {
        View::default()
    };
    check(plan, record, &view, event, &mut Budget::for_limits(plan.limits())).is_some()
}

/// Whether step 1 takes a `carried`, for a model that has no view: the
/// view settled, then step 1 as the step runs it, on a fresh budget.
pub fn carried_taken(plan: &Plan, record: &Record, view: View, event: &Event) -> bool {
    if event.side != Side::Client {
        return false;
    }
    let view = settle(plan, record, view);
    matches!(check(plan, record, &view, event, &mut Budget::for_limits(plan.limits())), Some(Found::Carried(_)))
}

/// The first step of a record whose start faulted before its action ran:
/// `begin` could not make the record, because its derives trip on what its
/// host knows (section 15's one fault path: the record ends with the fault
/// as its reason). The same as a `start` step whose derives trip when they
/// are worked out again: the start noted, the entry set, then the end in
/// the fault, its `ended` note and its `end`. `record` is what
/// `Record::unmade` gave, never handed out. The record and its effects:
/// `begin` is handed no view and hands none back, so a host's view, and the
/// environment in it, is never touched by a start (the stepping below
/// holds a default view only because a step has one, and it is dropped).
pub(crate) fn start_faulted(
    plan: &Plan,
    record: Record,
    entry: EntryId,
    side: Side,
    now: Moment,
    code: FaultCode,
) -> (Record, Vec<Effect>) {
    let mut stepping = Stepping::outside(plan, record, side, now);
    stepping.record.now = Some(now);
    stepping.note(NoteKind::Started);
    stepping.record.entry = Some(entry);
    stepping.end(Ending::Fault(code));
    (stepping.record, stepping.effects)
}

/// A record ended outside a step, in `code`, with that ending's effects, as
/// `end` ends one: for the server's record when it would take a client's
/// ending at `MAX_GENERATION` (`record::take_ending`). Its `now` is kept.
pub(crate) fn ended_outside(plan: &Plan, record: Record, code: FaultCode) -> (Record, Vec<Effect>) {
    let now = Record::clock_of(record.now);
    let mut stepping = Stepping::outside(plan, record, Side::Server, now);
    stepping.end(Ending::Fault(code));
    (stepping.record, stepping.effects)
}

/// What step 1 found an event to be for.
enum Found {
    Start { entry: EntryId, action: ActionId },
    /// The presented instance's position in the stack, the instance the
    /// path names under it (its place in the view's `nested`, `None` for the
    /// presented one), and the row heard.
    Scene {
        position: usize,
        node: Option<u32>,
        heard: Heard,
    },
    /// The closed instance's position in the stack.
    Closed { position: usize },
    /// In a plan with a router, the closed entry, whose row lets a swipe
    /// close it.
    Cut { instance: Instance },
    /// The mutation a reply lands in and its send's position among those
    /// out.
    Reply { mutation: usize, position: usize },
    /// The read whose ask out a reply answers, and whether a value it
    /// brings is of the read's answer type: one that is not lands as a
    /// failure with the code `shape`.
    Asked { read: usize, fits: bool },
    /// New values, and the size of what the record knows once they are in.
    Known { size: u32 },
    Wake,
    /// An `arrive`, the size of what the record knows once its items are
    /// in, and what its items carry of the event's `MAX_EVENT_SIZE`, where
    /// the given values laid in step 2 count on from (`given_kept`).
    Arrive { size: u32, carried: u32 },
    /// The client's new environment.
    Environment(Environment),
    /// A presented instance's new place, and the instance's position in the
    /// stack.
    Place { position: usize, place: crate::view::Place },
    /// The two uses a `carried` names and the state the one it came from
    /// starts again with ([`carry_found`]).
    Carried(Carry),
    Opened,
    /// A link's address the root hears: the action of its `on navigate`
    /// line, and the location the address matched.
    Navigate { action: ActionId, location: Value },
    /// A host's newer answers: for each, in the event's order, whether a
    /// value it brings is of its read's answer type, as for a reply to an
    /// ask (`Found::Asked`).
    Refreshed { fits: Vec<bool> },
    /// A stack route's presentation settled on screen: marks `e.presented = true`
    /// and runs `presentationend=` if declared.
    PresentationEnd { instance: Instance, action: Option<ActionId> },
    /// A hosted `surface="web"` session completed and returned updated
    /// persisted state and a target native stack route.
    WebSurfaceResume {
        new_router: Value,
        router_measure: Measure,
        updates: Vec<(SlotId, Value, Measure)>,
    },
    /// A hosted `surface="web"` session closed without finishing.
    WebSurfaceCancel,
}

/// Step 1: is this event for this record? It is when it names this plan and
/// the record's generation, the record has not ended, the event is not
/// earlier than the record's last step, and: a `start` is for a record that
/// has not started, names an entry, and carries the fields its action
/// takes; a `scene` or `closed` comes from a client and names a presented
/// instance (nothing is presented on the server, so one there changes
/// nothing), and in a plan with a router a `closed` names an entry whose
/// row lets a swipe close it (`router::closes`); a `scene`'s path is at most `MAX_VIEW_DEPTH` long, its keys
/// inside `MAX_EVENT_SIZE`, and names a live instance in the settled view
/// (`view::find`), the row it heard (a handler or an engine event) belongs
/// to that instance's component and its values are the ones the row
/// carries; a `reply` names a send into a mutation that is out or a
/// read's ask out, and carries the fields of its extern's or source's
/// answer type or a failure inside the size rule; a `known`, a `wake`, an `arrive` or an `environment` is for a record that
/// has started, a `known`'s or an `arrive`'s items each hold (`known_holds`), a `wake` is
/// at the moment the record asked for and an `environment` comes from a
/// client; a `place` comes from a client and names a presented instance, as
/// a `closed` does; an `opened` comes to the server for a record that has
/// started; a `navigate` comes from a client for a record that has
/// started, its address is taken (`address::takes`), and the root's `on
/// navigate` line has not been spent here: a line that may start only once
/// (or once in a span) and started this very record hears no address in
/// it; a `refreshed` is for a record that has started, and its answers
/// hold (`refreshed_holds`). Values are measured before they are type checked,
/// and everything is charged to the step's budget, a `navigate`'s match
/// among it.
fn check(plan: &Plan, record: &Record, view: &View, event: &Event, budget: &mut Budget) -> Option<Found> {
    let t = plan.tables();
    if event.plan != plan.name()
        || record.plan() != plan.name()
        || event.generation != record.generation
        || record.ended.is_some()
        || record.now.is_some_and(|now| event.now < now)
    {
        return None;
    }
    // Finding an instance walks the stack; `closed` may walk it again.
    let stack = record.stack();
    let depth = u32::try_from(stack.len()).unwrap_or(u32::MAX);
    budget.take_opt(depth.saturating_mul(2))?;
    let position = |instance: Instance| stack.iter().position(|p| p.instance == instance);
    let client = event.side == Side::Client;
    match &event.kind {
        EventKind::Start { entry, fields } => {
            if record.entry.is_some() {
                return None;
            }
            let row = t.entries.get(entry.index())?;
            admit(t, fields, t.params(row.action)?, budget).ok()?;
            // On the server step 2 opens what only her device knows: the
            // resources are walked, and each one's entry sized.
            if !client {
                budget.take_opt(u32::try_from(t.resources.len()).unwrap_or(u32::MAX).saturating_add(record.known_size))?;
            }
            Some(Found::Start {
                entry: *entry,
                action: row.action,
            })
        }
        EventKind::Scene {
            instance,
            path,
            heard,
            values,
        } => {
            if !client {
                return None;
            }
            let at = position(*instance)?;
            let presented = *stack.get(at)?;
            path_size(plan, path, budget)?;
            // The settled view has one entry per presented instance, in
            // order; one not yet worked out has nothing under it.
            let held = view.instances.get(at).filter(|held| held.instance == *instance)?;
            let (node, component) = find(t, held, presented, path, budget)?;
            if heard_component(t, *heard)? != component {
                return None;
            }
            let fields = heard_values(t, *heard)?;
            let measures = admit(t, values, fields, budget).ok()?;
            // The door: an entry the event brings in has an id the router
            // has given out.
            let router = record.router.and_then(|slot| record.state.slots.get(slot.index()));
            if !router::given_out(t, router, values, &measures, fields, budget).ok()? {
                return None;
            }
            Some(Found::Scene {
                position: at,
                node,
                heard: *heard,
            })
        }
        EventKind::Closed { instance } => {
            let at = position(*instance).filter(|_| client)?;
            match stack.get(at)?.shown {
                Shown::Route(_) => Some(Found::Closed { position: at }),
                // In a plan with a router, only an entry whose row lets a
                // swipe close it (`router::closes`); any other is refused.
                Shown::Entry(route) => router::closes(t, route).then_some(Found::Cut { instance: *instance }),
            }
        }
        EventKind::PresentationEnd { instance } => {
            let at = position(*instance).filter(|_| client)?;
            match stack.get(at)?.shown {
                Shown::Entry(route) => {
                    if record.is_presentation_settled(*instance) {
                        return None;
                    }
                    let action = t.stack_routes.get(route.index())?.presentationend;
                    Some(Found::PresentationEnd { instance: *instance, action })
                }
                Shown::Route(_) => None,
            }
        }
        EventKind::Reply { call, reply } => {
            let mutations = record.mutations();
            let reads = record.reads();
            let out: usize = mutations.iter().map(|record| record.out.len()).sum();
            budget.take_opt(u32::try_from(out.saturating_add(reads.len())).unwrap_or(u32::MAX))?;
            let sent = mutations.iter().enumerate().find_map(|(m, held)| {
                let position = held.out.iter().position(|out| out.id == *call)?;
                let ty = t.mutations.get(m)?.ty;
                Some((Found::Reply { mutation: m, position }, held.out.get(position)?.ext, ty))
            });
            let asked = || {
                let read = reads.iter().position(|held| held.out == Some(*call))?;
                let source = t.reads.get(read)?.source;
                let ty = t.read_answer(ReadId(u32::try_from(read).ok()?))?;
                Some((Found::Asked { read, fits: true }, source, ty))
            };
            let (found, ext, answer) = sent.or_else(asked)?;
            // A record with a send or an ask out stays where it was made,
            // and the server makes none through a `client` declaration: a
            // reply to one is not the server's to hear.
            if !client && t.externs.get(ext.index()).is_none_or(|row| row.place == Place::Client) {
                return None;
            }
            match (reply, &found) {
                // An answer to a read that states its own type, which the
                // one answering cannot know, is taken when it is not of that
                // type, and lands as a failure; its values must still be ones
                // an event may carry. A source that declares its type is
                // answered as it says, and a reply that is not is refused.
                (Reply::Value(parts), Found::Asked { read, .. }) => match admit_reply(t, parts, answer, budget) {
                    Ok(()) => Some(found),
                    Err(tripped) if tripped.kind == TripKind::BadArguments && t.reads.get(*read).is_some_and(|row| row.answer.is_some()) && carried(parts, budget)? => {
                        Some(Found::Asked { read: *read, fits: false })
                    }
                    Err(_) => None,
                },
                (Reply::Value(parts), _) => {
                    admit_reply(t, parts, answer, budget).ok()?;
                    Some(found)
                }
                (Reply::Failure(failure), _) => {
                    let measure = failure.measure()?;
                    budget.take_opt(measure.size)?;
                    Some(found)
                }
            }
        }
        EventKind::Known { items } => {
            record.entry?;
            items_carried(items, 0, budget)?;
            let size = known_holds(t, &record.known, record.known_size, event.now, items, budget)?;
            Some(Found::Known { size })
        }
        EventKind::Wake => {
            record.entry?;
            (record.wake == Some(event.now)).then_some(Found::Wake)
        }
        // Only the items are checked here. The given values never refuse
        // the event: step 2 lays those that fit with the items and holds
        // the rest (`given_kept`), so what the items carry is kept for it.
        EventKind::Arrive { items, .. } => {
            record.entry?;
            let carried = items_carried(items, 0, budget)?;
            // The items are checked against what the record knows once the
            // `arrive` has given every holder-owned row back to its start
            // (`Known::give_back_holders_own`), as step 2 leaves it before
            // it learns them, so the size it finds is the one it keeps. The
            // rows are walked to give them back, and each one's entry to size
            // it.
            let rows = t.facts.len().saturating_add(t.resources.len()).saturating_add(2);
            budget.take_opt(u32::try_from(rows).unwrap_or(u32::MAX).saturating_add(record.known_size))?;
            let (known, size) = record.known.given_back(t, event.side, record.known_size, plan.limits().max_value_size)?;
            let size = known_holds(t, &known, size, event.now, items, budget)?;
            Some(Found::Arrive { size, carried })
        }
        EventKind::Environment { environment } => {
            record.entry?;
            client.then_some(Found::Environment(environment.clone()))
        }
        EventKind::Place { instance, place } => Some(Found::Place {
            position: position(*instance).filter(|_| client)?,
            place: *place,
        }),
        EventKind::Carried {
            into,
            into_path,
            from,
            from_path,
        } => {
            if !client {
                return None;
            }
            carry_found(plan, &stack, view, record.settled_presentations(), (*into, into_path), (*from, from_path), budget).map(Found::Carried)
        }
        // Working choice 18 lives here: an `opened` does not ask that
        // anything is owed. The mark does not hang on what was owed: a
        // client that opened a copy of the current generation sets it even
        // when the task that was due when it took the copy is no longer due.
        // Only a stale generation drops it, by the check above.
        EventKind::Opened => {
            record.entry?;
            (!client).then_some(Found::Opened)
        }
        EventKind::Navigate { address } => {
            record.entry?;
            if !client {
                return None;
            }
            let navigate = t.router?.navigate?;
            let row = t.entries.get(navigate.index())?;
            if record.entry == Some(navigate) && row.frequency != Frequency::Always {
                return None;
            }
            let (location, work) = crate::address::matched_counted(t, address)?;
            budget.take_opt(work)?;
            Some(Found::Navigate {
                action: row.action,
                location,
            })
        }
        EventKind::Refreshed { answers } => {
            record.entry?;
            refreshed_holds(t, record, client, answers, budget).map(|fits| Found::Refreshed { fits })
        }
        EventKind::WebSurfaceResume {
            route,
            params,
            persisted_state,
            mode,
        } => {
            record.entry?;
            if !client {
                return None;
            }
            let router_slot = record.router?;
            let route_row = t.stack_routes.get(route.index())?;
            if route_row.surface != RouteSurface::Default {
                return None;
            }
            if params.len() != route_row.params.len as usize {
                return None;
            }
            let slots_len = t.slots.len();
            budget.take_opt(
                u32::try_from(params.len().saturating_add(persisted_state.len()).saturating_add(slots_len))
                    .unwrap_or(u32::MAX),
            )?;
            let max_val = budget.max_value_size();
            let mut carried: u32 = 0;
            for param in params {
                if !matches!(param, Value::Text(_)) {
                    return None;
                }
                let measure = param.measure_with(max_val)?;
                budget.take_opt(measure.size)?;
                carried = carried.saturating_add(measure.size);
                if carried > MAX_EVENT_SIZE {
                    return None;
                }
            }
            let mut seen = vec![false; slots_len];
            let mut slot_size = record.state.slot_size;
            let mut updates = Vec::with_capacity(persisted_state.len());
            for (slot, value) in persisted_state {
                let idx = slot.index();
                if *slot == router_slot {
                    return None;
                }
                let row = t.slots.get(idx)?;
                if !row.persist || core::mem::replace(seen.get_mut(idx)?, true) {
                    return None;
                }
                let measure = value.measure_with(max_val)?;
                budget.take_opt(measure.size)?;
                carried = carried.saturating_add(measure.size);
                if carried > MAX_EVENT_SIZE {
                    return None;
                }
                if !t.fits_with(value, row.ty, max_val) {
                    return None;
                }
                let old = record.state.slot_measures.get(idx).map_or(0, |m| m.size);
                slot_size = slot_size.saturating_sub(old).saturating_add(measure.size);
                updates.push((*slot, value.clone(), measure));
            }
            let current_router = record.state.slots.get(router_slot.index())?.clone();
            let op = match mode {
                WebReturnMode::Push => RouterOp::Push,
                WebReturnMode::Replace => RouterOp::Replace,
                WebReturnMode::Go => RouterOp::Go,
            };
            let place = router::location(*route, params.clone(), String::new());
            let new_router = router::change(op, current_router, Some(&place)).ok()?;
            let (entries, _) = router::parts(&new_router)?;
            if entries.len() > MAX_PRESENTED as usize {
                return None;
            }
            let router_measure = new_router.measure_with(max_val)?;
            budget.take_opt(router_measure.size)?;
            let old_router = record.state.slot_measures.get(router_slot.index()).map_or(0, |m| m.size);
            slot_size = slot_size.saturating_sub(old_router).saturating_add(router_measure.size);
            if slot_size > MAX_STATE_SIZE {
                return None;
            }
            Some(Found::WebSurfaceResume {
                new_router,
                router_measure,
                updates,
            })
        }
        EventKind::WebSurfaceCancel => {
            record.entry?;
            if !client {
                return None;
            }
            let wait = record.web_wait.as_ref()?;
            if wait.rollback_slots.len() > t.slots.len() {
                return None;
            }
            budget.take_opt(u32::try_from(wait.rollback_slots.len()).unwrap_or(u32::MAX))?;
            let mut projected_size = record.state.slot_size;
            let max_val = budget.max_value_size();
            for entry in &wait.rollback_slots {
                let idx = entry.slot.index();
                if idx >= t.slots.len() {
                    return None;
                }
                let before_m = entry.before.measure_with(max_val)?;
                let after_m = entry.after.measure_with(max_val)?;
                budget.take_opt(before_m.size)?;
                budget.take_opt(after_m.size)?;
                if record.state.slots.get(idx) == Some(&entry.after) && entry.before != entry.after {
                    let cur_size = record.state.slot_measures.get(idx).map_or(0, |m| m.size);
                    projected_size = projected_size
                        .saturating_sub(cur_size)
                        .saturating_add(before_m.size);
                }
            }
            if projected_size > MAX_STATE_SIZE {
                return None;
            }
            Some(Found::WebSurfaceCancel)
        }
    }
}

/// Step 1 for a `refreshed`, past the envelope and the record's start:
/// each answer names a read of the plan, no read is named twice, on the
/// server the read's source is not `client` (the server asks none of
/// those), and its reply is one the read would take as the reply to its
/// ask (`Found::Asked`): a failure inside the size rule, or values of the
/// read's answer type, or, for a read that states its own type, values an
/// event may carry, which land as the `shape` failure. What the answers
/// carry, arguments and replies, is inside `MAX_EVENT_SIZE` in all. And
/// at least one answer is for the arguments its read has now, as the
/// record's last pass worked them out: an event that would land nothing is
/// refused. For each answer, in order, whether its values fit, or `None`.
fn refreshed_holds(t: &Tables, record: &Record, client: bool, answers: &[ReadAnswer], budget: &mut Budget) -> Option<Vec<bool>> {
    let reads = t.reads.len();
    budget.take_opt(u32::try_from(answers.len().saturating_add(reads)).unwrap_or(u32::MAX))?;
    let mut named = vec![false; reads];
    let mut carried: u32 = 0;
    let mut lands = false;
    let mut fits = Vec::with_capacity(answers.len());
    for answer in answers {
        let at = answer.read.index();
        if core::mem::replace(named.get_mut(at)?, true) {
            return None;
        }
        let row = t.reads.get(at)?;
        if !client && t.externs.get(row.source.index()).is_none_or(|source| source.place == Place::Client) {
            return None;
        }
        carried = carried.saturating_add(answer_size(answer, budget)?);
        if carried > MAX_EVENT_SIZE {
            return None;
        }
        let ty = t.read_answer(answer.read)?;
        let fit = match &answer.reply {
            Reply::Value(parts) => match admit_reply(t, parts, ty, budget) {
                Ok(()) => true,
                // A read that states its own type takes an answer that is
                // not of it, as the `shape` failure.
                Err(tripped) if tripped.kind == TripKind::BadArguments && row.answer.is_some() => false,
                Err(_) => return None,
            },
            Reply::Failure(_) => true,
        };
        fits.push(fit);
        // Comparing the answer's arguments with the read's walks both.
        let asking = record.state.asking.get(at).and_then(|asking| asking.as_ref());
        let size = asking.map_or(0, |(_, measure)| measure.size);
        budget.take_opt(size.saturating_mul(2).saturating_add(1))?;
        lands |= matches!(asking, Some((Value::Record(fields), _)) if *fields == answer.arguments);
    }
    lands.then_some(fits)
}

/// The size of what one `refreshed` answer carries: its arguments, and its
/// reply's values or its failure, each measured and charged. `None` for a
/// value past the size rule or a failure past what a program may read.
fn answer_size(answer: &ReadAnswer, budget: &mut Budget) -> Option<u32> {
    let parts: &[Value] = match &answer.reply {
        Reply::Value(parts) => parts,
        Reply::Failure(_) => &[],
    };
    let max_val = budget.max_value_size();
    let mut size: u32 = 0;
    for value in answer.arguments.iter().chain(parts) {
        let measure = value.measure_with(max_val)?;
        budget.take_opt(measure.size)?;
        size = size.saturating_add(measure.size);
    }
    if let Reply::Failure(failure) = &answer.reply {
        let measure = failure.measure()?;
        budget.take_opt(measure.size)?;
        size = size.saturating_add(measure.size);
    }
    Some(size)
}

/// Step 1 for a `known` or an `arrive`, once its items are measured inside
/// `MAX_EVENT_SIZE` (`items_carried`, which the caller runs first): each
/// item names a resource or fact of the plan, its value fits that row's
/// type (a resource is never handed in open), its moments go together
/// (`fact_holds`) and none is later than `now`; no two items give the same
/// thing; and what the record knows once they are in is inside
/// `MAX_KNOWN_SIZE`, from `known`, of size `size`, what the record knows
/// before the items are learned. That size, or `None`.
fn known_holds(t: &Tables, known: &Known, size: u32, now: Moment, items: &[KnownItem], budget: &mut Budget) -> Option<u32> {
    // Which rows the items name, to refuse two for the same one: here,
    // clear, then the facts, then the resources.
    let facts = t.facts.len();
    let mut named = vec![false; facts.saturating_add(t.resources.len()).saturating_add(2)];
    budget.take_opt(u32::try_from(named.len()).unwrap_or(u32::MAX))?;
    let max_val = budget.max_value_size();
    let mut size = size;
    for item in items {
        let (slot, old, new) = match item {
            KnownItem::Resource {
                resource,
                state,
                changed,
            } => {
                let row = t.resources.get(resource.index())?;
                let fits = match state {
                    ResourceState::Ready(value) => t.fits_with(value, row.ty, max_val),
                    ResourceState::Loading | ResourceState::Failed => true,
                    // A host never hands in `open`: only an `arrive` on the
                    // server leaves a resource so.
                    ResourceState::Open => false,
                };
                if !fits || *changed > now {
                    return None;
                }
                let old = Known::resource_size_with(known.resources.get(resource.index())?, max_val)?;
                let new = match state {
                    ResourceState::Ready(value) => value.measure_with(max_val)?.size.saturating_add(1),
                    ResourceState::Loading | ResourceState::Failed | ResourceState::Open => 1,
                };
                (facts.saturating_add(2).saturating_add(resource.index()), old, new)
            }
            KnownItem::Fact {
                fact,
                value,
                changed,
                became_true,
            } => {
                let (slot, fits, boolean) = match fact {
                    KnownFact::Here => (0, matches!(value, Value::Bool(_)), true),
                    KnownFact::Clear => (1, matches!(value, Value::Bool(_)), true),
                    KnownFact::Fact(id) => {
                        let row = t.facts.get(id.index())?;
                        (id.index().saturating_add(2), t.fits_with(value, row.ty, max_val), is_boolean(t, row.ty))
                    }
                };
                if !fits || *changed > now || !fact_holds(boolean, value, Some(*changed), *became_true) {
                    return None;
                }
                let old = Known::fact_size_with(known.fact(*fact)?, max_val)?;
                (slot, old, value.measure_with(max_val)?.size.saturating_add(1))
            }
        };
        // The old entry is walked to size it, the new one to fit it.
        budget.take_opt(old.saturating_add(new))?;
        let seen = named.get_mut(slot)?;
        if *seen {
            return None;
        }
        *seen = true;
        size = size.saturating_sub(old).saturating_add(new);
    }
    (size <= MAX_KNOWN_SIZE).then_some(size)
}

/// The items' values measured, each charged, added to `carried`, what the
/// event's other values carry: the total, or `None` past `MAX_EVENT_SIZE`
/// or when the budget runs out. The one count of an event's size for its
/// items, which `known_holds` and a join (`begin::join`) both make.
pub(crate) fn items_carried(items: &[KnownItem], carried: u32, budget: &mut Budget) -> Option<u32> {
    budget.take_opt(u32::try_from(items.len()).unwrap_or(u32::MAX))?;
    let max_val = budget.max_value_size();
    let mut carried = carried;
    for item in items {
        let size = match item {
            KnownItem::Resource {
                state: ResourceState::Ready(value),
                ..
            } => value.measure_with(max_val)?.size,
            KnownItem::Resource { .. } => 0,
            KnownItem::Fact { value, .. } => value.measure_with(max_val)?.size,
        };
        carried = carried.saturating_add(size);
        if carried > MAX_EVENT_SIZE {
            return None;
        }
        budget.take_opt(size)?;
    }
    Some(carried)
}

/// Whether a value given for `slot` could be laid on a copy of any record
/// of `plan`: its slot is one the plan saves, the value is within what one
/// value holds (`MAX_VALUE_SIZE`, `MAX_VALUE_DEPTH`) and of the slot's
/// type. A host asks it of a value before it keeps it to give, so it never
/// gives what no copy could take. The value comes from outside, so it is
/// measured first, a walk that stops at the size rule, and type checked
/// only once it is inside it, as the crate checks everything that arrives
/// (`primer_plan::limits`). Whether it is laid on a particular copy also
/// depends on what that copy holds and what its `arrive` carries besides
/// (`given_kept`), which only the device knows.
pub fn could_be_given(plan: &Plan, slot: SlotId, value: &Value) -> bool {
    let t = plan.tables();
    let max_val = plan.limits().max_value_size;
    t.slots
        .get(slot.index())
        .is_some_and(|row| row.saved && value.measure_with(max_val).is_some() && t.fits_with(value, row.ty, max_val))
}

/// Budget held back in an `arrive` step before `given_kept` runs, for the
/// rest of the step (`rework`, `exit_now`, `arm_given`, `settle`, `look`,
/// `flush_stack`, `next_wake`): the quarter of `MAX_STEPS` left after
/// measuring and type-checking up to `MAX_EVENT_SIZE` of given values
/// (`2 * MAX_EVENT_SIZE`) and comparing them against up to `MAX_STATE_SIZE`
/// of replaced slots. `lay_given` also adds `Plan::given_moments_work` when
/// the plan has tasks, so `given_moments` never runs out of budget either.
const GIVEN_RESERVE: u32 = MAX_STEPS - 2 * MAX_EVENT_SIZE - MAX_STATE_SIZE;

/// Step 2 for an `arrive`'s given values: the ones it lays, each with its
/// measure, in the order given. The values come from outside, so they are
/// held to the crate's rule for what arrives (`primer_plan::limits`), and none
/// of them refuses the event or faults the record: a value past a kept
/// limit (including the budget given to this call) is held, never refused
/// or faulted.
///
/// - Each value is looked at for one unit, kept or held.
/// - A slot is looked at once: the first value naming it decides, and each
///   later one is held unwalked. One naming no slot of the plan, or a slot
///   the plan does not save, is held unwalked.
/// - Otherwise it is measured first, a walk that stops at the size rule,
///   and charged that walk: its size, or `MAX_VALUE_SIZE + 1`, the most the
///   walk does, when it is past the rule and held.
/// - It is held when it would carry the event (`carried`, what the items
///   carry, and the values taken before it) past `MAX_EVENT_SIZE`, or the
///   slots once laid past `MAX_STATE_SIZE`.
/// - Only then is it charged again and type checked, and held when its
///   slot's type does not take it; a value kept is charged the value it
///   replaces, walked to compare them.
/// - When `budget` runs out at any charge, the loop stops immediately:
///   every value already kept is returned, and every remaining value is
///   held without being walked. If a `measure` walk already ran past what
///   remained in `budget`, the remainder is drained so the work is charged
///   up to the sub-budget's limit.
///
/// A value held leaves its slot as the record has it, and while budget
/// remains the others go on being looked at. The moment each changed is not
/// looked at here: one later than `now` is armed from `now`
/// (`given_moments`). What it keeps is allocated by the plan's slots, never
/// by the length it was handed.
pub(crate) fn given_kept(
    t: &Tables,
    state: &crate::state::State,
    given: Vec<GivenValue>,
    carried: u32,
    budget: &mut Budget,
) -> Vec<(GivenValue, Measure)> {
    let mut kept = Vec::with_capacity(given.len().min(t.slots.len()));
    let mut seen = vec![false; t.slots.len()];
    let mut carried = carried;
    let mut size = state.slot_size;
    let max_val = budget.max_value_size();
    for value in given {
        if !budget.take_steps(1) {
            break;
        }
        let index = value.slot.index();
        let (Some(row), Some(seen)) = (t.slots.get(index), seen.get_mut(index)) else {
            continue;
        };
        if core::mem::replace(seen, true) || !row.saved {
            continue;
        }
        let Some(measure) = value.value.measure_with(max_val) else {
            if !budget.take_steps(max_val.saturating_add(1)) {
                budget.drain();
                break;
            }
            continue;
        };
        if !budget.take_steps(measure.size) {
            budget.drain();
            break;
        }
        let old = state.slot_measures.get(index).map_or(0, |held| held.size);
        let event = carried.saturating_add(measure.size);
        let slots = size.saturating_sub(old).saturating_add(measure.size);
        if event > MAX_EVENT_SIZE || slots > MAX_STATE_SIZE {
            continue;
        }
        if !budget.take_steps(measure.size) {
            break;
        }
        if !t.fits_with(&value.value, row.ty, max_val) {
            continue;
        }
        if !budget.take_steps(old) {
            break;
        }
        carried = event;
        size = slots;
        kept.push((value, measure));
    }
    kept
}

/// Where an action came up from, for run or owe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// An entry's `do`, and whether the entry has a `within`.
    Start { within: bool },
    /// The owed list.
    Owed,
    /// An `else`.
    Else,
    /// A handler's action.
    Scene,
    /// A route's close action.
    Closed,
    /// The `then` of the mutation a reply lands in.
    Reply,
    /// A task's action.
    Task,
}

/// An action's deadline as run or owe sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeadlineIs {
    None,
    /// Later than `now`.
    Later,
    /// At or before `now`.
    Come,
}

/// What run or owe does with an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Run,
    /// Its `else` runs instead.
    RunElse,
    Owe,
    Drop,
}

/// Everything run or owe reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Situation {
    pub source: Source,
    pub deadline: DeadlineIs,
    pub needs_client: bool,
    /// Whether the action's body holds a `go`.
    pub presents: bool,
    pub side: Side,
    /// Whether anything is presented.
    pub presented: bool,
    /// Whether `here` is known true.
    pub here: bool,
    /// Whether `clear` is known true.
    pub clear: bool,
    /// Whether this step's event is `arrive`: the client has just taken
    /// the record.
    pub arriving: bool,
    /// Whether the record is open: a Client Experience is open.
    pub open: bool,
}

/// Run or owe (section 4), the one place it is decided, the same function as
/// the model's `verdict`. Presses and closes skip the test; a reply's `then`
/// does too, unless nothing is presented and its action presents. An entry's
/// `do` and an `else` that need a client, and everything owed, take it.
/// The test: at or past the deadline the `else` runs; a client host where
/// `here` is true and something is presented or `clear` is true runs it,
/// and so does a client for an entry with no `within`, for which `begin`
/// found `here` and `clear` true (section 6); otherwise it is owed with a
/// deadline and dropped without one, except while a Client Experience is
/// open: then what could be owed (an entry's `do`, or what is owed already)
/// is owed, since its deadline does not count. A task's action that needs a
/// client takes it too, with no deadline: dropped there means the task
/// stays due (`tasks.rs`). Late on arrival (working choice 10's second
/// half): what is owed whose deadline has come is dropped on a client's
/// `arrive`, and its `else`, the server's, does not run.
pub fn verdict(x: Situation) -> Verdict {
    let owable = matches!(x.source, Source::Start { .. } | Source::Owed);
    let test = |begun: bool| {
        if x.deadline == DeadlineIs::Come {
            if x.source == Source::Owed && x.side == Side::Client && x.arriving {
                Verdict::Drop
            } else {
                Verdict::RunElse
            }
        } else if x.side == Side::Client && (begun || (x.here && (x.presented || x.clear))) {
            Verdict::Run
        } else if x.deadline == DeadlineIs::Later || (x.open && owable) {
            Verdict::Owe
        } else {
            Verdict::Drop
        }
    };
    match x.source {
        Source::Scene | Source::Closed => Verdict::Run,
        Source::Reply if x.presents && !x.presented => test(false),
        Source::Reply => Verdict::Run,
        Source::Start { within } if x.needs_client => test(!within),
        Source::Else | Source::Task if x.needs_client => test(false),
        Source::Start { .. } | Source::Else | Source::Task => Verdict::Run,
        Source::Owed => test(false),
    }
}

/// A step under way, past step 1.
struct Stepping<'p, 'o> {
    plan: &'p Plan,
    t: &'p Tables,
    name: PlanName,
    now: Moment,
    side: Side,
    record: Record,
    effects: Vec<Effect>,
    /// The view, settled against the record as the step began.
    view: View,
    /// What changed in the root in this step, for step 11.
    changed: Changed,
    /// The instance a `scene` ran a component action on: the own slots it
    /// stored and the triggers it fired.
    stored: Option<Stored>,
    /// When `EventKind::Carried` moved a placed component in this step, the
    /// replaced placeholder state to drop and the source placing arm.
    carried_placed: Option<CarriedPlaced>,
    /// The fault step 11 tripped in, for [`view_trips`].
    view_tripped: Option<FaultCode>,
    /// On a client, each saved slot written by an action in this step with
    /// the value it held before its first write (recorded in `run_settling`),
    /// kept in slot order for `save`.
    saved: EncodedMap<SlotId, Value>,
    /// Whether this step's event is `arrive`.
    arriving: bool,
    /// Whether this step's event is a `start`: step 10 may end it
    /// `unstarted`.
    starting: bool,
    /// Whether this step is resuming a standalone local checkpoint onto a
    /// freshly launched host with zero mounted views.
    restoring_local: bool,
    /// When `true` ([`step_observing_server_reads`]), checks active server reads,
    /// watched reads, and watched armed tasks after every committed derivation,
    /// refresh, and task pass during the step.
    observe_server_reads: bool,
    /// Additional reads (conditional server-fact reads / clock-argument reads)
    /// whose activation at any point during the step sets
    /// `saw_non_current_server_read`.
    watch_active_reads: &'o [ReadId],
    /// Tasks whose entering `Armed` or `Due` at any point during the step sets
    /// `saw_non_current_server_read`.
    watch_armed_tasks: &'o [TaskId],
    /// Set to `true` if any active server read was non-current/pending, any
    /// watched read became active, or any watched task became armed/due while
    /// `observe_server_reads` is enabled.
    saw_non_current_server_read: bool,
    /// Number of ephemeral `Effect::Haptic` effects emitted in this step (capped at `MAX_HAPTICS_PER_STEP`).
    haptics_emitted: usize,
    /// For each task row, the latest moment among the values an `arrive`
    /// was given that changed a slot its `when` or key reads, which a task
    /// armed by `arm_given` is armed from (`given_moments`). Empty when no
    /// given value changed anything; `arm_given` takes it, and it is read
    /// nowhere else.
    armed_from: Vec<Option<Moment>>,
    /// The task whose firing runs the action now, the moment that firing
    /// was armed and what names the firing within that arming: what causes
    /// its told sends.
    firing: Option<(TaskId, Moment, Moment)>,
    /// How many told sends the action running now has made.
    told: u32,
    /// Whether the generation rises at the end of this step
    /// (`raise_generation`).
    raise: bool,
    /// In a plan with a router, its entries as the step began, or as they
    /// were last compared: what the end of the step compares the stack
    /// with (`emit_stack`).
    before: Vec<router::Entry>,
    /// The stack as the step began, which the view was settled against:
    /// what step 11 follows from (`view::follow`).
    presented: Vec<OnStack>,
    /// Cached `Tables::has_web_surface()` for the active plan so non-web plans
    /// skip native cross-surface handoff checks with zero allocations.
    has_web_surface: bool,
    /// Set when a native action initiates a cross-surface web handoff so
    /// [`Effect::OpenWebSurface`] is emitted only after task/read settlement
    /// completes with the final settled `persist` slot values.
    pending_web_open: bool,
    /// On a native client with web routes, the first pre-step value of each
    /// non-router slot written during this step, captured so `WebSurfaceCancel`
    /// rolls back every write from the full handoff step (including same-step
    /// settlement tasks).
    step_writes: EncodedMap<SlotId, Value>,
    /// Optional per-plan capability gate (used by test harnesses for `provide`).
    gate: Option<&'o crate::CapabilityGate>,
    /// Set to `true` when the final task pass saw at least one unsatisfied
    /// non-spent task whose `when` holds but was blocked by `gate`, keeping
    /// the record alive until a later `provide` grants its capabilities.
    gate_blocked_task: bool,
}

/// An entry's `do` come up, for run or owe: its arguments, the moment its
/// deadline is counted from (`owed_deadline` works the deadline out, none
/// when the entry has no `within`), and its `else`.
struct Due {
    action: ActionId,
    args: Vec<Value>,
    from: Moment,
    else_: Option<ActionId>,
}

/// What one turn of `settle` found, worked out while the record's tasks are
/// borrowed.
enum Turn {
    /// A task fired, armed at the first moment and come due at the
    /// second: its action runs.
    Task(TaskId, Moment, Moment),
    /// A timed task with `within` came due while away (or past its deadline):
    /// run-or-owe from `from`, carrying `(armed, due)` for send causes.
    OweTask {
        task: TaskId,
        from: Moment,
        armed: Moment,
        due: Moment,
    },
    /// The owed action here, to settle.
    Settle(OwedAt),
    Done,
    Fault(FaultCode),
}

impl<'p, 'o> Stepping<'p, 'o> {
    /// A stepping outside a step, for ending a record with its effects: no
    /// view and nothing changed.
    fn outside(plan: &'p Plan, record: Record, side: Side, now: Moment) -> Stepping<'p, 'static> {
        let mut stepping = Stepping {
            plan,
            t: plan.tables(),
            name: plan.name(),
            now,
            side,
            record,
            effects: Vec::new(),
            view: View::default(),
            changed: Changed::default(),
            stored: None,
            carried_placed: None,
            view_tripped: None,
            saved: EncodedMap::new(),
            arriving: false,
            starting: false,
            restoring_local: false,
            haptics_emitted: 0,
            armed_from: Vec::new(),
            firing: None,
            told: 0,
            raise: false,
            before: Vec::new(),
            presented: Vec::new(),
            has_web_surface: plan.tables().has_web_surface(),
            pending_web_open: false,
            step_writes: EncodedMap::new(),
            observe_server_reads: false,
            watch_active_reads: &[],
            watch_armed_tasks: &[],
            saw_non_current_server_read: false,
            gate: None,
            gate_blocked_task: false,
        };
        stepping.before = stepping.router_entries();
        stepping
    }

    /// The server commits an action, or releases a held exposure, on a
    /// record it gave out and has not heard opened (working choice 19): that
    /// copy is void. The generation rises at the end of the step, once however
    /// many actions commit (`raise_generation`); what is owed stays owed,
    /// under the new one. A step that commits no action and releases no held
    /// exposure does not raise it.
    fn acted(&mut self) {
        if self.side == Side::Server && self.record.given && !self.record.open {
            self.raise = true;
        }
    }

    /// Over by deadline: on the server, an owed action's deadline came and
    /// its `else` runs (or there is none to run) while the record is only
    /// owed. The generation rises at the end of the step whether or not the
    /// record was given out, and the item leaves what is owed, as it does.
    fn over_by_deadline(&mut self) {
        if self.side == Side::Server {
            self.raise = true;
        }
    }

    /// The end of a step that `acted` or `over_by_deadline` marked: the
    /// generation rises by one and `given` clears. Raised here, after
    /// everything else, so every id the step made carries the generation it
    /// began with. At `MAX_GENERATION` it cannot rise: a record that has not
    /// ended ends in `record.full`.
    fn raise_generation(&mut self) {
        if !self.raise {
            return;
        }
        self.raise = false;
        self.record.given = false;
        match self.record.generation.checked_add(1).filter(|generation| *generation <= MAX_GENERATION) {
            Some(generation) => self.record.generation = generation,
            None if self.record.ended.is_none() => self.end(Ending::Fault(FaultCode::RecordFull)),
            None => {}
        }
    }

    /// The router's entries now, bottom first; none in a plan with routes.
    fn router_entries(&self) -> Vec<router::Entry> {
        self.record
            .router
            .and_then(|slot| self.record.state.slots.get(slot.index()))
            .map(router::entries)
            .unwrap_or_default()
    }

    /// Extracts named path parameters `(name, value)` and optional query string
    /// for the top entry of `router_slot` when it points at `route`.
    fn top_web_route_location(&self, router_slot: SlotId, route: StackRouteId) -> (Vec<(String, String)>, String) {
        let Some(router_val) = self.record.state.slots.get(router_slot.index()) else {
            return (Vec::new(), String::new());
        };
        let Some((entries, _)) = router::parts(router_val) else {
            return (Vec::new(), String::new());
        };
        let Some(top_entry) = entries.last() else {
            return (Vec::new(), String::new());
        };
        let Some((_, _, raw_params, raw_query)) = router::entry(top_entry) else {
            return (Vec::new(), String::new());
        };
        let declared_names: Vec<String> = self
            .t
            .stack_routes
            .get(route.index())
            .map(|row| {
                row.params
                    .iter()
                    .filter_map(|id| self.t.path_params.get(id.index()))
                    .map(|param| self.t.string(param.name).unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let params = raw_params
            .iter()
            .enumerate()
            .filter_map(|(idx, val)| match val {
                Value::Text(text) => {
                    let name = declared_names
                        .get(idx)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| idx.to_string());
                    Some((name, text.clone()))
                }
                _ => None,
            })
            .collect();
        (params, raw_query.to_owned())
    }

    /// Collects all current author-marked `persist` root slots in slot order
    /// to carry across a native-to-web surface handoff.
    fn collect_persisted_state(&self) -> Vec<(SlotId, Value)> {
        let mut out = Vec::new();
        for (idx, row) in self.t.slots.iter().enumerate() {
            if !row.persist {
                continue;
            }
            let Ok(id) = u32::try_from(idx).map(SlotId) else {
                continue;
            };
            if Some(id) == self.record.router {
                continue;
            }
            if let Some(value) = self.record.state.slots.get(idx) {
                out.push((id, value.clone()));
            }
        }
        out
    }

    /// Whether this step runs on a native client with a router on a plan that
    /// declares at least one `surface="web"` route or `event web` entry.
    fn can_web_handoff(&self) -> bool {
        self.has_web_surface
            && self.side == Side::Client
            && self.record.router.is_some()
            && crate::begin::is_native_platform(&self.view.environment.platform)
    }

    /// Restores the pre-transaction values captured in `before_writes` in
    /// reverse order so any aborted or ignored native web handoff leaves state
    /// untouched.
    fn restore_before_writes(&mut self, before_writes: Vec<(SlotId, Value, Measure)>) {
        for (slot, old, old_measure) in before_writes.into_iter().rev() {
            self.record.state.set_slot(slot, old, old_measure);
        }
    }

    /// Restores `router_slot` to its pre-transaction value (preserving the
    /// advanced ID watermark) if it fits `MAX_STATE_SIZE`; returns `true` when
    /// `MAX_STATE_SIZE` was exceeded and the record was faulted.
    fn restore_held_router(
        &mut self,
        router_slot: SlotId,
        before_writes: Vec<(SlotId, Value, Measure)>,
        budget: &mut Budget,
    ) -> Result<(Vec<(SlotId, Value, Measure)>, bool), ()> {
        let Some(pos) = before_writes.iter().position(|(slot, _, _)| *slot == router_slot) else {
            return Ok((before_writes, false));
        };
        let Some((_, _, prev_measure)) = before_writes.get(pos) else {
            return Ok((before_writes, false));
        };
        let prev_measure = *prev_measure;
        let cur_router_size = self
            .record
            .state
            .slot_measures
            .get(router_slot.index())
            .map_or(0, |m| m.size);
        let held_slot_size = self
            .record
            .state
            .slot_size
            .saturating_sub(cur_router_size)
            .saturating_add(prev_measure.size);
        if held_slot_size > MAX_STATE_SIZE {
            self.restore_before_writes(before_writes);
            let _ = self.rework(budget);
            self.end(Ending::Fault(FaultCode::ActionCheck));
            return Err(());
        }
        let Some((_, prev_val, _)) = before_writes.get(pos) else {
            return Ok((before_writes, false));
        };
        let restored = self
            .record
            .state
            .slots
            .get(router_slot.index())
            .and_then(|curr| router::restore_with_watermark(prev_val, curr))
            .unwrap_or_else(|| prev_val.clone());
        self.record.state.set_slot(router_slot, restored, prev_measure);
        Ok((before_writes, true))
    }

    /// In a plan with a router, compare its stack as the step began (or as
    /// it was last compared) with the stack now, charged by both lengths: a
    /// budget that runs out is a tripped check. `true` when the record ended.
    fn flush_stack(&mut self, budget: &mut Budget) -> bool {
        if self.record.router.is_none() {
            return false;
        }
        let after = self.router_entries();
        let work = u32::try_from(self.before.len().saturating_add(after.len())).unwrap_or(u32::MAX);
        if !budget.take_steps(work) {
            self.end(Ending::Fault(FaultCode::ActionCheck));
            return true;
        }
        if self.can_web_handoff()
            && after.iter().any(|entry| {
                self.t
                    .stack_routes
                    .get(entry.route.index())
                    .is_some_and(|row| row.surface == RouteSurface::Web)
            })
        {
            self.end(Ending::Fault(FaultCode::ActionCheck));
            return true;
        }
        self.emit_stack(after);
        false
    }

    /// One `pop` for each entry that left, top first, then one `present`
    /// for each that came, bottom first, with its row's presentation and
    /// its route's row number as the route. The first time the stack is not
    /// empty, the `shown` note, and the record's first moment shown. At
    /// most `2 * MAX_PRESENTED` entries are compared.
    fn emit_stack(&mut self, after: Vec<router::Entry>) {
        let (left, came) = router::compare(self.t, &self.before, &after);
        for instance in left {
            self.record.state.remove_settled_presentation(instance);
            self.effects.push(Effect::Pop { instance });
        }
        let live: Vec<Instance> = after.iter().map(|entry| entry.instance).collect();
        if self.record.state.retain_settled_presentations(&live) {
            self.changed.presented = true;
        }
        for (entry, presentation) in came {
            self.effects.push(Effect::Present {
                route: RouteId(entry.route.0),
                instance: entry.instance,
                presentation,
            });
        }
        if !after.is_empty() && self.record.first_shown.is_none() {
            self.record.first_shown = Some(self.now);
            self.note(NoteKind::Shown);
        }
        self.before = after;
    }

    fn note(&mut self, kind: NoteKind) {
        let id = self.record.next_id();
        self.effects.push(Effect::Note { kind, id });
    }

    /// A `start` of `entry`: its `started` note. A start at rest (an `on
    /// rest` entry) keeps number 0 for that note and makes it when the
    /// first task's action runs (`say_started`).
    fn started(&mut self, entry: EntryId) {
        if self.t.entries.get(entry.index()).is_some_and(|row| matches!(row.on, On::Rest(_))) {
            let _ = self.record.next_id();
            self.record.unsaid = true;
        } else {
            self.note(NoteKind::Started);
        }
    }

    /// Before a task's action runs: the `started` note of a start at rest
    /// not yet made, under number 0, which the start kept for it, at the
    /// generation of the copy that makes it. A host hears it as it hears
    /// that copy's other notes, and the counts take it once whichever copy
    /// makes it (`said`). No other id has number 0 at a later generation,
    /// since the counter never goes back.
    fn say_started(&mut self) {
        if self.record.unsaid {
            self.record.unsaid = false;
            let id = crate::effect::Id {
                record: self.record.id,
                generation: self.record.generation,
                counter: 0,
            };
            self.effects.push(Effect::Note {
                kind: NoteKind::Started,
                id,
            });
        }
    }

    /// Rule 1 of step 10, for a `start` step that would end its record
    /// `finished` in an Experience plan: whether that step changed nothing.
    /// No send was told, no call was asked for, and every slot holds the
    /// value the record was made with, which is its starting value: a
    /// record that has not started loads only so
    /// (`state::at_starting_values`, the one comparison for both). With
    /// `exited`, the record ended by an `exit` the author wrote, which takes
    /// every page away: the router's slot is compared with its stack
    /// emptied, so the pages up when the `exit` ran are not something the
    /// start left behind. It is charged as it is without. `None` when the
    /// budget runs out.
    fn changed_nothing(&self, exited: bool, budget: &mut Budget) -> Option<bool> {
        if !self.record.sends.is_empty()
            || self
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::Call { .. } | Effect::Haptic { .. }))
        {
            return Some(false);
        }
        let router = self.record.router;
        let slots = self.record.state.slots();
        let emptied = router.filter(|_| exited).and_then(|slot| slots.get(slot.index())).map(crate::router::emptied);
        let held = slots.iter().zip(&self.record.state.slot_measures).enumerate().map(|(at, (value, measure))| {
            match (&emptied, router) {
                (Some(emptied), Some(slot)) if slot.index() == at => (emptied, measure),
                _ => (value, measure),
            }
        });
        crate::state::at_starting_values(self.t, router, held, budget)
    }

    /// Everything after step 1, in section 4's order.
    fn past_check(
        &mut self,
        found: Found,
        values: Vec<Value>,
        items: Vec<KnownItem>,
        given: Vec<GivenValue>,
        failure: Option<Failure>,
        answers: Vec<ReadAnswer>,
        budget: &mut Budget,
    ) {
        // Step 2: what the event brings is taken in, all at this one point,
        // before anything can end the step, so every way it ends from here
        // (the record full, a fault in any part, an exit, the end) keeps all
        // of it: `now`; what a `known` or an `arrive` brings, in place of
        // what the record knew (step 1 checked every item and the size it
        // leaves), an `arrive` first giving every holder-owned row back to
        // its start, so nothing another holder knew survives and what is
        // owed and what is due read what this holder knows, then laying the
        // values it was given on the record (`lay_given`); a new
        // environment, in place of the view's; and a presented instance's
        // new place, in place of the one it held; each field that differs
        // marked for step 11, a place's for that instance only. A place
        // stays with its instance: whatever ends the record takes it with
        // the instance, and the environment stays.
        self.record.now = Some(self.now);
        if let Found::Known { size } | Found::Arrive { size, .. } = found {
            if let Found::Arrive { .. } = found {
                self.give_back();
            }
            for item in items {
                self.mark_known(&item);
                self.record.known.learn(item);
            }
            self.record.known_size = size;
            if let Found::Arrive { carried, .. } = found {
                self.lay_given(given, carried, budget);
            }
        }
        // An `opened`: a Client Experience is open, and the copy the server
        // gave out is the one opened.
        if let Found::Opened = found {
            self.record.open = true;
            self.record.given = false;
        }
        if let Found::Environment(ref environment) = found {
            self.changed.env = environment.changed(&self.view.environment);
            self.view.environment = environment.clone();
        }
        // The settled view holds one entry per presented instance, in stack
        // order, so the position step 1 found is the instance's here too. A
        // place that changes only whether it is on top marks only whether
        // the platform's controls are placed ([`crate::Place::changed`]).
        if let Found::Place { position, place } = found
            && let Some(held) = self.view.instances.get_mut(position)
        {
            self.changed.place = Some((held.instance, place.changed(&held.place)));
            held.place = place;
        }
        if let Found::PresentationEnd { instance, .. } = found
            && self.record.state.mark_presentation_settled(instance)
        {
            self.changed.presented = true;
        }
        // A record that has not ended holds at most `MAX_OPEN_COUNTER`
        // (`Record::load`). A step takes at most `MAX_STEP_NUMBERS`; one with
        // less room than that ends in a fault, which takes at most the two
        // kept back, so its record still loads.
        let full = self.record.counter.saturating_add(self.plan.limits().max_step_numbers()) > MAX_OPEN_COUNTER;
        // A `start` begins the record whatever follows, so the record that
        // ends has an entry. On the server what only her device knows is
        // open from it (`Known::open_holders_own`), as the server's side of
        // an `arrive` leaves it, so a record made fresh holds it as one
        // `begin` makes there does, and the derives step 2 works out read
        // it open. Step 1 charged the walk; opening only shrinks an entry,
        // so what loaded stays inside the size rule.
        if let Found::Start { entry, .. } = found {
            if self.side == Side::Server
                && let Some((known, size)) = self.record.known.opened(self.t, self.record.known_size, self.plan.limits().max_value_size)
            {
                self.record.known = known;
                self.record.known_size = size;
            }
            self.started(entry);
            self.record.entry = Some(entry);
        }
        if full {
            return self.end(Ending::Fault(FaultCode::RecordFull));
        }
        // Step 2's last part: the derives are worked out again at `now`,
        // over what is known.
        if self.rework(budget) {
            return;
        }
        // Exit is checked before anything runs, so an exit that already
        // holds closes whatever is presented, the `closed` instance with
        // it, and the action does not run.
        if self.exit_now(budget) {
            return;
        }
        // An `arrive`'s given values arm the tasks they switch on, before
        // anything else runs.
        if self.arm_given(budget) {
            return;
        }
        // Steps 3 to 6 for the event's action.
        if self.event_action(found, values, failure, answers, budget) {
            return;
        }
        // Steps 7 to 9.
        if self.settle(budget) {
            return;
        }
        // The values have settled: the reads' facts catch up with them.
        if self.look(budget) {
            return;
        }
        // In a plan with a router, what its stack's change over the step
        // asks of the host, where a `go` would have asked it.
        if self.flush_stack(budget) {
            return;
        }
        // Step 10: the record does not end while anything is owed. A
        // call's record whose send waits for an answer and has none ends in
        // a fault, so the one waiting always has an outcome. The order with
        // "a task is waiting keeps it alive" (job G), which lands beside
        // this condition: "this start changed nothing" is judged first and
        // ends `unstarted` (rule 1 below, and `exited`); a waiting task is
        // asked only of a record that did start.
        if !self.record.shows()
            && self.record.web_wait.is_none()
            && !self.record.awaits()
            && !self.record.armed()
            && self.record.owed.is_empty()
            && !self.gate_blocked_task
        {
            let t = self.t;
            let waits_for_answer = self
                .record
                .entry
                .and_then(|entry| t.entries.get(entry.index()))
                .and_then(|row| row.answers)
                .is_some_and(|answers| answers.answer.is_some());
            if waits_for_answer {
                return self.end(Ending::Fault(FaultCode::ActionCheck));
            }
            // Rule 1: a start whose step changed nothing did not happen. Its
            // one effect is the ending: the `started` note and everything
            // else queued go. A call's record is never unstarted. An `exit`
            // in such a start ends it the same way (`exited`).
            if self.starting && self.t.header.kind == PlanKind::Experience {
                match self.changed_nothing(false, budget) {
                    Some(true) => {
                        self.effects.clear();
                        return self.end(Ending::Unstarted);
                    }
                    Some(false) => {}
                    None => return self.end(Ending::Fault(FaultCode::ActionCheck)),
                }
            }
            return self.end(Ending::Finished);
        }
        // On standalone local relaunch for non-router plans, emit bottom-to-top
        // `Present` effects for surviving pre-existing `record.presented` entries
        // before step 11 lowers their initial scene writes.
        if self.restoring_local && self.plan.router_slot().is_none() && self.record.ended.is_none() {
            let mut already: EncodedSet<Instance> = self
                .effects
                .iter()
                .filter_map(|effect| match effect {
                    Effect::Present { instance, .. } => Some(*instance),
                    _ => None,
                })
                .collect();
            let mut restored_presents = Vec::new();
            for entry in &self.record.presented {
                if already.insert(entry.instance)
                    && let Some(row) = self.t.routes.get(entry.route.index())
                {
                    restored_presents.push(Effect::Present {
                        route: entry.route,
                        instance: entry.instance,
                        presentation: row.presentation,
                    });
                }
            }
            if !restored_presents.is_empty() {
                self.effects.splice(0..0, restored_presents);
            }
        }
        // Step 11, on a client.
        let batches = if self.side == Side::Client {
            match self.view_step() {
                Some(batches) => batches,
                None => return,
            }
        } else {
            Vec::new()
        };
        // Step 12, its `wake at` after step 11's batches; a fault in it
        // drops them.
        let at = self.effects.len();
        self.next_wake(budget);
        if self.record.ended.is_none() {
            let at = at.min(self.effects.len());
            self.effects.splice(at..at, batches);
            // Emit deferred `OpenWebSurface` only after settlement, view, and
            // wake all succeed on a still-open record, populating the full-step
            // rollback delta and final settled `persist` slot values.
            if self.pending_web_open {
                self.pending_web_open = false;
                let step_writes = core::mem::take(&mut self.step_writes);
                let rollback_slots: Vec<crate::record::WebRollbackSlot> = step_writes
                    .into_iter()
                    .filter_map(|(slot, before)| {
                        let after = self.record.state.slots.get(slot.index())?;
                        (*after != before).then(|| crate::record::WebRollbackSlot {
                            slot,
                            before,
                            after: after.clone(),
                        })
                    })
                    .collect();
                let persisted_state = self.collect_persisted_state();
                if let Some(wait) = self.record.web_wait.as_mut() {
                    wait.rollback_slots = rollback_slots;
                    let route = wait.route;
                    let params = wait.params.clone();
                    let query = wait.query.clone();
                    self.effects.push(Effect::OpenWebSurface {
                        route,
                        params,
                        query,
                        persisted_state,
                    });
                }
            }
        }
    }

    /// Step 13's first part: one `save` listing, in slot order, each saved
    /// slot written by an action in this step whose final value differs from
    /// the value it held before its first write, with its new value and the
    /// record's generation. None when none differs, so none on the server.
    fn save(&mut self) {
        let state = &self.record.state;
        let slots: Vec<(SlotId, Value)> = core::mem::take(&mut self.saved)
            .into_iter()
            .filter_map(|(slot, was)| {
                let value = state.slots.get(slot.index())?;
                (*value != was).then(|| (slot, value.clone()))
            })
            .collect();
        if !slots.is_empty() {
            self.effects.push(Effect::Save {
                generation: self.record.generation,
                slots,
            });
        }
    }

    /// Step 2 for an `arrive`, before it learns its items: every
    /// holder-owned row back to its start on this side
    /// (`Known::give_back_holders_own`), each marked changed.
    fn give_back(&mut self) {
        let t = self.t;
        self.record.known.give_back_holders_own(t, self.side);
        let changed = &mut self.changed;
        changed.here = true;
        changed.clear = true;
        for (mark, row) in changed.facts.iter_mut().zip(&t.facts) {
            *mark |= row.holder;
        }
        for (mark, row) in changed.resources.iter_mut().zip(&t.resources) {
            *mark |= row.holder;
        }
    }

    /// Step 2 for an `arrive`, after it learns its items: each value it was
    /// given that fits with them laid on its slot, the rest held
    /// (`given_kept`, from `carried`, what the items carry), and marked
    /// changed for step 11. One equal to the value the slot holds changes
    /// nothing. `GIVEN_RESERVE` (plus `Plan::given_moments_work` when the
    /// plan has tasks) is held back from `budget` before `given_kept` runs,
    /// so given values never starve `given_moments` or the rest of the step
    /// and never fault the record: once their share of the budget runs out,
    /// the remaining values are held without being walked.
    fn lay_given(&mut self, given: Vec<GivenValue>, carried: u32, budget: &mut Budget) {
        if given.is_empty() {
            return;
        }
        let moments_work = if self.t.tasks.is_empty() { 0 } else { self.plan.given_moments_work() };
        let reserve = GIVEN_RESERVE.saturating_add(moments_work);
        let allowed = budget.left().saturating_sub(reserve);
        let mut sub = budget.sub(allowed);
        let kept = given_kept(self.t, &self.record.state, given, carried, &mut sub);
        let spent = allowed.saturating_sub(sub.left());
        let _ = budget.take_steps(spent);
        let mut laid: Vec<(SlotId, Moment)> = Vec::new();
        for (GivenValue { slot, value, changed }, measure) in kept {
            // `given_kept` charged this comparison.
            if self.record.state.slots.get(slot.index()).is_none_or(|held| *held == value) {
                continue;
            }
            self.record.state.set_slot(slot, value, measure);
            if let Some(mark) = self.changed.slots.get_mut(slot.index()) {
                *mark = true;
            }
            laid.push((slot, changed));
        }
        if laid.is_empty() || self.t.tasks.is_empty() {
            return;
        }
        // `reserve` held `moments_work` back in `budget` whenever any value
        // could be kept, so this always fits; it still never faults.
        if let Some(moments) = tasks::given_moments(self.plan, &laid, budget) {
            self.armed_from = moments;
        }
    }

    /// Step 2's end for an `arrive` whose given values changed a slot: the
    /// tasks are looked at once over the record as it stands right after
    /// the values are laid and the derives worked out again, before
    /// anything else in the step runs (no action, refresh, send or reply),
    /// as a pass of step 7 looks at them but with no action allowed to run.
    /// A task whose `when` holds then and that arms or starts again is
    /// armed from the moment the given values it reads changed
    /// (`armed_from`); one already past due is left due, and fires in the
    /// first pass of step 7 as it would have there. Then `armed_from` is
    /// emptied, so every arming later in the step is from `now`, whatever
    /// caused it: only an arming the given values alone caused is
    /// backdated. Charged as a turn of `settle` is. `true` when the record
    /// ended.
    fn arm_given(&mut self, budget: &mut Budget) -> bool {
        if self.armed_from.is_empty() {
            return false;
        }
        let from = core::mem::take(&mut self.armed_from);
        let task_count = self.t.tasks.len();
        if !budget.take_steps(u32::try_from(task_count).unwrap_or(u32::MAX)) {
            self.end(Ending::Fault(FaultCode::ActionCheck));
            return true;
        }
        let t = self.t;
        let now = self.now;
        let phone = match self.side {
            Side::Client => tasks::Phone::Looked,
            Side::Server => tasks::Phone::Held,
        };
        let record = &mut self.record;
        let own = tasks::Own { entry: record.entry };
        let env = Env {
            now,
            known: &record.known,
        };
        let reads = record.state.reads(Some(env), &[], &[]);
        let fired = vec![false; task_count];
        let none = |_: TaskId, _: ActionId| false;
        let no_owed_ready = |_: TaskId| false;
        let mut gate_blocked = false;
        let looked = tasks::pass(t, &reads, now, &fired, &none, false, &no_owed_ready, phone, own, self.gate, &mut gate_blocked, &from, &mut record.tasks, budget);
        match looked {
            Ok(_) => {
                self.note_server_reads();
                false
            }
            Err(_) => {
                self.end(Ending::Fault(budget.take_fault().code));
                true
            }
        }
    }

    /// What a `known` item names changed.
    fn mark_known(&mut self, item: &KnownItem) {
        let changed = &mut self.changed;
        match item {
            KnownItem::Resource { resource, .. } => {
                if let Some(mark) = changed.resources.get_mut(resource.index()) {
                    *mark = true;
                }
            }
            KnownItem::Fact { fact, .. } => match fact {
                KnownFact::Here => changed.here = true,
                KnownFact::Clear => changed.clear = true,
                KnownFact::Fact(id) => {
                    if let Some(mark) = changed.facts.get_mut(id.index()) {
                        *mark = true;
                    }
                }
            },
        }
    }

    /// Step 11: the view follows the stack, and each presented instance's
    /// props and bindings are worked out on the view's own budget. The
    /// batches, or `None` when it tripped and the record ended in the fault.
    fn view_step(&mut self) -> Option<Vec<Effect>> {
        // The step holds the emptied view while the work runs, so a fault
        // leaves it in the environment step 2 took in, with no instance and
        // so no place.
        let emptied = self.view.emptied();
        let mut view = follow(self.plan.tables(), &self.record, &self.presented, core::mem::replace(&mut self.view, emptied));
        let bindings = Bindings {
            plan: self.plan,
            root: Root {
                record: &self.record,
                now: self.now,
                query_mask: crate::eval::QueryMask::NONE,
            },
            changed: core::mem::take(&mut self.changed),
            stored: self.stored.take(),
            carried_placed: self.carried_placed.take(),
            environment: view.environment.clone(),
            admitting: false,
            reevaluate_own: false,
        };
        let mut budget = Budget::for_limits(self.plan.limits());
        match bindings.work_out(&mut view, &mut budget) {
            Ok(batches) => {
                self.view = view;
                Some(batches)
            }
            Err(fault) => {
                self.view_tripped = Some(fault.code);
                self.end(Ending::Fault(fault.code));
                None
            }
        }
    }

    /// Steps 3 and 4 for a `scene` on the instance `node` names under the
    /// presented instance at `position`: a presented instance is worked out
    /// first if it is not yet (an instance under one always is); its row's
    /// arguments, the component actions its call comes to and the root
    /// action it reaches are worked out (`view::reach`); the own slots each
    /// action stored land in the view, and the triggers they fired wait for
    /// step 11's batch; then the root action runs, skipping run or owe. A
    /// trip ends the record in a fault before anything lands. `true` when
    /// the record ended.
    fn scene(&mut self, position: usize, node: Option<u32>, heard: Heard, values: Vec<Value>, budget: &mut Budget) -> bool {
        let Some(presented) = self.record.stack().get(position).copied() else {
            return false;
        };
        let root = Root {
            record: &self.record,
            now: self.now,
            query_mask: crate::eval::QueryMask::NONE,
        };
        // The settled view has one entry per presented instance, in order.
        let index = self.view.instances.iter().position(|view| view.instance == presented.instance);
        let instance = index.and_then(|i| self.view.instances.get(i));
        let place = instance.map(|view| view.place).unwrap_or_default();
        let top = instance.and_then(|view| view.state.as_ref());
        let started = match (top, node) {
            (Some(_), _) => None,
            (None, None) => match start(self.t, presented, &root, Some((&self.view.environment, &place)), budget) {
                Ok(state) => Some(state),
                Err(fault) => {
                    self.end(Ending::Fault(fault.code));
                    return true;
                }
            },
            // Step 1 found it.
            (None, Some(_)) => return false,
        };
        let Some(top) = top.or(started.as_ref()) else {
            return false;
        };
        let held = Held {
            route: presented,
            top,
            nested: instance.map_or(&[], |view| view.nested.as_slice()),
            environment: Some((&self.view.environment, &place)),
            settled_presentations: self.record.settled_presentations(),
        };
        let reached = reach(self.plan, &held, node, heard, &values, budget);
        let Reached { ran, root } = match reached {
            Ok(reached) => reached,
            Err(fault) => {
                self.end(Ending::Fault(fault.code));
                return true;
            }
        };
        if let Some((action, _)) = root
            && self.gate.is_some_and(|g| !g.action_allowed(action))
        {
            return false;
        }
        // The view's commit: nothing from here on fails.
        let Some(view) = index.and_then(|i| self.view.instances.get_mut(i)) else {
            return false;
        };
        if let Some(started) = started {
            view.state = Some(started);
        }
        let mut at = Vec::with_capacity(ran.len());
        let mut comp_haptics = Vec::new();
        for ran in ran {
            let state = match ran.node {
                None => view.state.as_mut(),
                Some(i) => view.nested.get_mut(i as usize).map(|node| &mut node.state),
            };
            let mut slots = Vec::with_capacity(ran.stores.len());
            if let Some(state) = state {
                for (position, value) in ran.stores {
                    if let Some(slot) = state.slots.get_mut(position as usize) {
                        *slot = value;
                        slots.push(position);
                    }
                }
            }
            comp_haptics.extend(ran.haptics);
            at.push(StoredAt {
                node: ran.node,
                slots,
                fires: ran.fires,
            });
        }
        self.emit_haptics(comp_haptics);
        self.stored = Some(Stored {
            instance: presented.instance,
            at,
        });
        match root {
            Some((action, args)) => self.run(action, Args::Values(args), budget),
            None => false,
        }
    }

    fn note_server_reads(&mut self) {
        if !self.observe_server_reads || self.saw_non_current_server_read {
            return;
        }
        for (idx, row) in self.t.reads.iter().enumerate() {
            if self.t.externs.get(row.source.index()).is_some_and(|e| e.place == Place::Client) {
                continue;
            }
            if let Ok(id) = u32::try_from(idx) {
                let read = ReadId(id);
                if self.record.state.read_is_active(read)
                    && !self
                        .record
                        .state
                        .read_status(read)
                        .is_some_and(|st| st.current && !st.pending)
                {
                    self.saw_non_current_server_read = true;
                    return;
                }
            }
        }
        for &read in self.watch_active_reads {
            if self.record.state.read_is_active(read) {
                self.saw_non_current_server_read = true;
                return;
            }
        }
        for &task in self.watch_armed_tasks {
            if self
                .record
                .tasks
                .get(task.index())
                .is_some_and(|rec| matches!(rec.state, TaskState::Armed { .. } | TaskState::Due { .. }))
            {
                self.saw_non_current_server_read = true;
                return;
            }
        }
    }

    /// Work the derives, and the reads' `when`s and arguments with them,
    /// out again over the record as it is, at `now`, stamping the derives
    /// marked as facts. `true` when the record ended.
    fn rework(&mut self, budget: &mut Budget) -> bool {
        let env = Env {
            now: self.now,
            known: &self.record.known,
        };
        match self.record.state.rework(self.t, Some(env), true, budget) {
            Ok(()) => {
                self.note_server_reads();
                false
            }
            Err(_) => {
                self.end(Ending::Fault(budget.take_fault().code));
                true
            }
        }
    }

    /// Step 3 for a `closed` in a plan with a router, on an entry whose row
    /// lets a swipe close it: the router is stored with that entry and every
    /// entry over it removed, its next id kept (`router::closed_at`), and no
    /// action runs. The derives are worked out again over it and the exit
    /// conditions checked, as when a read's answer lands; the comparison at
    /// the end of the step tells the host one `pop` for each entry that
    /// left, top first. Step 1 charged the walk. `true` when the record
    /// ended.
    fn cut(&mut self, instance: Instance, budget: &mut Budget) -> bool {
        let Some(slot) = self.record.router else {
            return false;
        };
        self.record.state.change_router(slot, self.plan.limits().max_value_size, |value| router::closed_at(value, instance));
        if self.record.state.prune_settled_presentations(slot) {
            self.changed.presented = true;
        }
        if let Some(mark) = self.changed.slots.get_mut(slot.index()) {
            *mark = true;
        }
        if self.rework(budget) {
            return true;
        }
        self.exit_now(budget)
    }

    /// Steps 3 to 6 for the event's action. `true` when the record ended.
    fn event_action(&mut self, found: Found, values: Vec<Value>, failure: Option<Failure>, answers: Vec<ReadAnswer>, budget: &mut Budget) -> bool {
        match found {
            Found::Start { entry, action } => {
                let row = self.t.entries.get(entry.index());
                let within = row.and_then(|row| row.within);
                let due = Due {
                    action,
                    args: values,
                    from: self.now,
                    else_: row.and_then(|row| row.else_),
                };
                self.run_or_owe(due, Source::Start { within: within.is_some() }, budget)
            }
            // Presses and closes skip run or owe (`verdict`).
            Found::Scene { position, node, heard } => self.scene(position, node, heard, values, budget),
            Found::Closed { position } => {
                let close = self
                    .record
                    .presented
                    .get(position)
                    .and_then(|closed| self.t.routes.get(closed.route.index()))
                    .and_then(|route| route.close);
                // The instance and everything above it leave, top first.
                // Step 1 charged the walk.
                while self.record.presented.len() > position {
                    if let Some(top) = self.record.presented.pop() {
                        self.effects.push(Effect::Pop { instance: top.instance });
                    }
                }
                // Then the closed route's close action, which takes nothing.
                match close {
                    Some(action) => self.run(action, Args::Values(Vec::new()), budget),
                    None => false,
                }
            }
            Found::Cut { instance } => self.cut(instance, budget),
            Found::Reply { mutation, position } => self.reply(mutation, position, values, failure, budget),
            Found::Asked { read, fits } => self.answer(read, values, failure, fits, budget),
            Found::Refreshed { fits } => self.refreshed(answers, fits, budget),
            // An address the root hears runs its `on navigate` line's
            // action with the location, as a press runs a handler's: it
            // skips run or owe.
            Found::Navigate { action, location } => self.run(action, Args::Values(vec![location]), budget),
            Found::PresentationEnd { action, .. } => match action {
                Some(action) => self.run(action, Args::Values(Vec::new()), budget),
                None => false,
            },
            Found::WebSurfaceResume {
                new_router,
                router_measure,
                updates,
            } => {
                self.record.web_wait = None;
                for (slot, value, measure) in updates {
                    if let Some(old) = self.record.state.slots.get(slot.index()).cloned()
                        && old != value
                    {
                        if self.t.slots.get(slot.index()).is_some_and(|row| row.saved) {
                            let _ = self.saved.get_or_insert(slot, old);
                        }
                        self.record.state.set_slot(slot, value, measure);
                        if let Some(mark) = self.changed.slots.get_mut(slot.index()) {
                            *mark = true;
                        }
                    }
                }
                if self.rework(budget) {
                    return true;
                }
                if self.exit_now(budget) {
                    return true;
                }
                if let Some(router_slot) = self.record.router {
                    self.record.state.set_slot(router_slot, new_router, router_measure);
                    if self.record.state.prune_settled_presentations(router_slot) {
                        self.changed.presented = true;
                    }
                    if let Some(mark) = self.changed.slots.get_mut(router_slot.index()) {
                        *mark = true;
                    }
                }
                if self.rework(budget) {
                    return true;
                }
                self.exit_now(budget)
            }
            Found::WebSurfaceCancel => {
                if let Some(wait) = self.record.web_wait.take() {
                    for entry in wait.rollback_slots {
                        let idx = entry.slot.index();
                        let Some(current) = self.record.state.slots.get(idx).cloned() else {
                            continue;
                        };
                        if current == entry.after
                            && entry.before != entry.after
                            && let Some(measure) = entry.before.measure_with(budget.max_value_size())
                        {
                            if self.t.slots.get(idx).is_some_and(|row| row.saved) {
                                let _ = self.saved.get_or_insert(entry.slot, current);
                            }
                            self.record.state.set_slot(entry.slot, entry.before, measure);
                            if let Some(mark) = self.changed.slots.get_mut(idx) {
                                *mark = true;
                            }
                        }
                    }
                }
                if self.rework(budget) {
                    return true;
                }
                self.exit_now(budget)
            }
            Found::Known { .. }
            | Found::Wake
            | Found::Arrive { .. }
            | Found::Environment(_)
            | Found::Place { .. }
            | Found::Opened => false,
            // The view moves what it holds for the instance: no action
            // runs.
            Found::Carried(found) => {
                self.carried_placed = carry(self.plan.tables(), &mut self.view, found);
                false
            }
        }
    }

    /// Steps 3 to 6 for a reply: the send leaves what is out, its value or
    /// its failure lands, the derives are worked out again, and a value runs
    /// the mutation's `then`, which skips run or owe unless nothing is
    /// presented and it presents: then, with no deadline, it runs or is
    /// dropped, and dropped, exit is checked as when there is no `then`.
    /// Then a `queue` makes its next waiting send. `true` when the record
    /// ended.
    fn reply(
        &mut self,
        mutation: usize,
        position: usize,
        values: Vec<Value>,
        failure: Option<Failure>,
        budget: &mut Budget,
    ) -> bool {
        // In a call's record a failed call ends the record with its failure:
        // nothing after the call runs.
        let failure = match failure {
            Some(failure) if self.t.header.kind == PlanKind::Server => {
                self.end(Ending::Failed(failure));
                return true;
            }
            failure => failure,
        };
        let mutation_row = self.t.mutations.get(mutation);
        let then = mutation_row.and_then(|row| row.then);
        let then_takes_value = mutation_row.is_some_and(|row| row.then_takes_value);
        let else_action = mutation_row.and_then(|row| row.else_action);
        let else_takes_failure = mutation_row.is_some_and(|row| row.else_takes_failure);
        let landed = failure.is_none();
        // An answer owes each read the mutation refreshes a newer answer,
        // so the look asks again.
        if landed {
            let t = self.t;
            let id = MutationId(u32::try_from(mutation).unwrap_or(u32::MAX));
            let refreshes = t.refreshes_of(id).unwrap_or_default();
            if !budget.take_steps(u32::try_from(refreshes.len()).unwrap_or(u32::MAX)) {
                self.end(Ending::Fault(FaultCode::ActionCheck));
                return true;
            }
            for refresh in refreshes {
                self.refresh(refresh.read);
            }
        }
        let mut landed_value: Option<Value> = None;
        let mut landed_failure: Option<Failure> = None;
        if let Some(record) = self.record.state.mutations.get_mut(mutation) {
            if position < record.out.len() {
                record.out.remove(position);
            }
            match failure {
                None => {
                    // Step 1 admitted the values as the parts of the
                    // mutation's type.
                    let val = self.t.mutations.get(mutation).and_then(|row| self.t.answer_parts(row.ty)).and_then(|parts| parts.value(values));
                    landed_value = val.clone();
                    record.value = val;
                    record.failure = None;
                }
                Some(failure) => {
                    landed_failure = Some(failure.clone());
                    record.failure = Some(failure);
                }
            }
            self.changed.mutations = true;
        }
        if self.rework(budget) {
            return true;
        }
        let ended = if landed {
            match then {
                Some(action) => match verdict(self.situation(Source::Reply, action, None)) {
                    Verdict::Run => {
                        let args = if then_takes_value {
                            landed_value.into_iter().collect()
                        } else {
                            Vec::new()
                        };
                        self.run(action, Args::Values(args), budget)
                    }
                    _ => self.exit_now(budget),
                },
                None => self.exit_now(budget),
            }
        } else {
            match else_action {
                Some(action) => match verdict(self.situation(Source::Reply, action, None)) {
                    Verdict::Run => {
                        let args = if else_takes_failure {
                            let param_ty = self.t.params(action).and_then(|p| p.first()).map(|f| f.ty);
                            match (landed_failure.as_ref(), param_ty) {
                                (Some(f), Some(ty)) => f.value(self.t, ty).into_iter().collect(),
                                _ => Vec::new(),
                            }
                        } else {
                            Vec::new()
                        };
                        self.run(action, Args::Values(args), budget)
                    }
                    _ => self.exit_now(budget),
                },
                None => self.exit_now(budget),
            }
        };
        if ended {
            return true;
        }
        self.advance(mutation);
        false
    }

    /// A reply to a read's ask out: the ask leaves what is out, and what
    /// the read holds for the arguments the ask was made with is
    /// [`ReadRecord::landed`]'s to say. An answer that does not `fit` the
    /// read's answer type is a failure with the code `shape`. When those are
    /// the read's arguments now, as the step's opening pass worked them out,
    /// a refresh owed is settled. The derives are worked out again and exit
    /// is checked; nothing runs. `true` when the record ended.
    fn answer(&mut self, read: usize, values: Vec<Value>, failure: Option<Failure>, fits: bool, budget: &mut Budget) -> bool {
        let t = self.t;
        let reply = match failure {
            Some(failure) => Err(failure),
            None => u32::try_from(read)
                .ok()
                .filter(|_| fits)
                .and_then(|read| t.read_answer(ReadId(read)))
                .and_then(|ty| t.answer_parts(ty))
                .and_then(|parts| parts.value(values))
                .ok_or_else(Failure::shape),
        };
        let asking = self.record.state.asking.get(read).and_then(|asking| asking.as_ref());
        // Comparing the ask's arguments with the read's walks them both;
        // charge extra comparison work only when active retry state must be checked.
        let retry_policy = t.reads.get(read).and_then(|row| row.retry);
        let needs_retry_compare = reply.is_err()
            && retry_policy.is_some()
            && self
                .record
                .state
                .reads
                .get(read)
                .is_some_and(|rec| rec.retry_for.is_some());
        let size = asking.map_or(0, |(_, measure)| measure.size);
        let mult = if needs_retry_compare { 4 } else { 2 };
        if !budget.take_steps(size.saturating_mul(mult).saturating_add(1)) {
            self.end(Ending::Fault(FaultCode::ActionCheck));
            return true;
        }
        let asking = asking.map(|(value, _)| value);
        let now = self.now;
        let Some(record) = self.record.state.reads.get_mut(read) else {
            return false;
        };
        record.out = None;
        let asked = record.out_for.take();
        let same_asking = asked.is_some() && asked.as_ref() == asking;
        match reply {
            Ok(value) => {
                if same_asking {
                    record.refresh = false;
                }
                record.clear_retry();
                record.landed(Ok(value), asked);
            }
            Err(failure) => {
                let next_retry = retry_policy
                    .filter(|_| same_asking && failure.code.is_retryable())
                    .and_then(|policy| {
                        let prior_attempts = if record.retry_for.as_ref() == asked.as_ref() {
                            record.retry_attempts
                        } else {
                            0
                        };
                        if prior_attempts >= policy.max_attempts {
                            return None;
                        }
                        let attempt = prior_attempts.saturating_add(1);
                        let due = now.after(policy.delay_ms(attempt));
                        (due > now).then_some((attempt, due))
                    });
                if let Some((attempt, due)) = next_retry {
                    // Schedule backoff retry: preserve `refresh` and any retained
                    // value without exposing the intermediate failure.
                    record.retry_attempts = attempt;
                    record.retry_at = Some(due);
                    record.retry_for = asked;
                } else {
                    if same_asking {
                        record.refresh = false;
                    }
                    record.clear_retry();
                    record.landed(Err(failure), asked);
                }
            }
        }
        if let Ok(index) = u32::try_from(read) {
            self.flush_held_exposures(ReadId(index));
        }
        self.changed.reads = true;
        if self.rework(budget) {
            return true;
        }
        self.exit_now(budget)
    }

    /// A host's newer answers, all in this one step: each answer whose
    /// arguments are its read's arguments now, as the step's opening pass
    /// worked them out, drops the read's ask out (its reply, when it comes,
    /// fails step 1), settles a refresh owed, and lands for those arguments
    /// through [`ReadRecord::landed`], as a reply to an ask lands (one whose
    /// values do not `fit` the read's answer type is the `shape` failure).
    /// An answer for arguments the read no longer has is skipped. Then the
    /// derives are worked out again once, so everything after reads every
    /// new answer together, and exit is checked; nothing runs. `true` when
    /// the record ended.
    fn refreshed(&mut self, answers: Vec<ReadAnswer>, fits: Vec<bool>, budget: &mut Budget) -> bool {
        let t = self.t;
        for (answer, fits) in answers.into_iter().zip(fits) {
            let at = answer.read.index();
            let asking = self.record.state.asking.get(at).and_then(|asking| asking.as_ref());
            // Comparing the answer's arguments with the read's walks both.
            let size = asking.map_or(0, |(_, measure)| measure.size);
            if !budget.take_steps(size.saturating_mul(2).saturating_add(1)) {
                self.end(Ending::Fault(FaultCode::ActionCheck));
                return true;
            }
            let arguments = Value::Record(answer.arguments);
            if asking.map(|(value, _)| value) != Some(&arguments) {
                continue;
            }
            let reply = match answer.reply {
                Reply::Failure(failure) => Err(failure),
                Reply::Value(values) => Some(values)
                    .filter(|_| fits)
                    .and_then(|values| t.read_answer(answer.read).and_then(|ty| t.answer_parts(ty)).and_then(|parts| parts.value(values)))
                    .ok_or_else(Failure::shape),
            };
            let Some(record) = self.record.state.reads.get_mut(at) else {
                continue;
            };
            record.drop_out();
            record.clear_retry();
            record.refresh = false;
            record.landed(reply, Some(arguments));
            self.flush_held_exposures(answer.read);
            self.changed.reads = true;
        }
        if self.rework(budget) {
            return true;
        }
        self.exit_now(budget)
    }

    /// A read owed a newer answer (`ReadRecord::refreshed`).
    fn refresh(&mut self, read: ReadId) {
        if let Some(record) = self.record.state.reads.get_mut(read.index()) {
            record.refreshed();
            self.changed.reads = true;
        }
        self.note_server_reads();
    }

    /// The look: each read's facts catch up with its `when` and arguments
    /// as the last pass worked them out. An ask out for arguments that are
    /// no longer the read's, or while its `when` is false, is dropped; a
    /// read that is pending with no ask out asks, a call awaited under a
    /// new id from the counter, on the side that can. It changes nothing a
    /// read is (`ReadRecord::status` reads no ask out), so nothing worked
    /// out before it is behind. Comparing and copying the arguments is
    /// charged. `true` when the record ended.
    fn look(&mut self, budget: &mut Budget) -> bool {
        let t = self.t;
        for (at, row) in t.reads.iter().enumerate() {
            let Some(asking) = self.record.state.asking.get(at).cloned() else {
                continue;
            };
            let size = asking.as_ref().map_or(0, |(_, measure)| measure.size);
            let has_retry_state = self
                .record
                .state
                .reads
                .get(at)
                .is_some_and(|rec| rec.has_retry_state());
            let mult = if has_retry_state { 6 } else { 4 };
            if !budget.take_steps(size.saturating_mul(mult).saturating_add(1)) {
                self.end(Ending::Fault(FaultCode::ActionCheck));
                return true;
            }
            let arguments = asking.map(|(value, _)| value);
            let Some(record) = self.record.state.reads.get_mut(at) else {
                continue;
            };
            if record.out.is_some() && record.out_for != arguments {
                record.drop_out();
                self.changed.reads = true;
            }
            if record.has_retry_state() && record.retry_for != arguments {
                record.clear_retry();
                self.changed.reads = true;
            }
            let Some(arguments) = arguments else {
                continue;
            };
            if let Some(retry_at) = record.retry_at {
                if self.now < retry_at {
                    continue;
                }
                // Backoff deadline reached: clear `retry_at` and allow the next
                // attempt to dispatch while preserving `retry_attempts` and `retry_for`.
                record.retry_at = None;
                self.changed.reads = true;
            }
            let place = t.externs.get(row.source.index()).map_or(Place::Client, |source| source.place);
            let asks = record.out.is_none()
                && record.status(Some(&arguments)).pending
                && (self.side == Side::Client || place == Place::Server);
            if !asks {
                continue;
            }
            let fields = match &arguments {
                Value::Record(fields) => fields.clone(),
                _ => Vec::new(),
            };
            let id = self.record.next_id();
            if let Some(record) = self.record.state.reads.get_mut(at) {
                record.out = Some(id);
                record.out_for = Some(arguments);
            }
            self.changed.reads = true;
            self.effects.push(Effect::Call {
                id,
                ext: row.source,
                place,
                arguments: fields,
                awaited: true,
            });
        }
        false
    }

    /// A `queue` mutation's next waiting send is made, when nothing is out.
    fn advance(&mut self, mutation: usize) {
        let ready = self.record.state.mutations.get(mutation).is_some_and(MutationRecord::next_ready);
        let id = ready.then(|| self.record.next_id());
        let made = self
            .record
            .state
            .mutations
            .get_mut(mutation)
            .and_then(|record| record.advance(mutation, id, None));
        if let (Some(id), Some((ext, arguments))) = (id, made) {
            let place = self.t.externs.get(ext.index()).map_or(primer_plan::Place::Client, |row| row.place);
            self.effects.push(Effect::Call {
                id,
                ext,
                place,
                arguments,
                awaited: true,
            });
            self.changed.mutations = true;
        }
    }

    fn needs_client(&self, action: ActionId) -> bool {
        self.t.actions.get(action.index()).is_some_and(ActionRow::needs_client)
    }

    /// What run or owe reads of this step for an action from `source`, with
    /// this deadline.
    fn situation(&self, source: Source, action: ActionId, deadline: Option<Moment>) -> Situation {
        let holds = |fact: &FactKnown| fact.value == Value::Bool(true);
        Situation {
            source,
            deadline: match deadline {
                None => DeadlineIs::None,
                Some(deadline) if deadline <= self.now => DeadlineIs::Come,
                Some(_) => DeadlineIs::Later,
            },
            needs_client: self.needs_client(action),
            presents: self.plan.presents(action),
            side: self.side,
            presented: self.record.shows(),
            here: holds(&self.record.known.here),
            clear: holds(&self.record.known.clear),
            arriving: self.arriving,
            open: self.record.open,
        }
    }

    /// What run or owe does with an owed action now: it runs, its `else`
    /// runs, or it stays owed. One whose entry the plan does not have (not
    /// a record that loads) is dropped.
    fn owed_verdict(&self, at: OwedAt) -> Verdict {
        let deadline = self.record.owed.deadline(self.t, self.record.entry, at, self.record.open);
        let Some((action, _)) = self.owed_rows(at) else {
            return Verdict::Drop;
        };
        let mut v = verdict(self.situation(Source::Owed, action, deadline));
        if v == Verdict::Run
            && let Some(gate) = self.gate
        {
            let allowed = match at {
                OwedAt::Entry => gate.action_allowed(action),
                OwedAt::Task(task) => gate.task_can_run(task) && gate.action_allowed(action),
            };
            if !allowed {
                v = Verdict::Owe;
            }
        }
        v
    }

    /// The action the owed item at `at` runs and its `else`.
    fn owed_rows(&self, at: OwedAt) -> Option<(ActionId, Option<ActionId>)> {
        match at {
            OwedAt::Entry => self.record.owed.entry.as_ref()?.rows(self.t, self.record.entry),
            OwedAt::Task(task) => self.record.owed.task(task)?.rows(self.t),
        }
    }

    /// Run or owe for a timed task with `within` that came due while away.
    /// `true` when the record ended.
    fn owe_task(&mut self, task: TaskId, from: Moment, armed: Moment, due: Moment, budget: &mut Budget) -> bool {
        let Some(row) = self.t.tasks.get(task.index()) else {
            return false;
        };
        let deadline = owed_task_deadline(self.t, task, from, self.record.open);
        let mut v = verdict(self.situation(Source::Start { within: true }, row.action, deadline));
        if v == Verdict::Run
            && self.gate.is_some_and(|g| !g.task_can_run(task) || !g.action_allowed(row.action))
        {
            v = Verdict::Owe;
        }
        match v {
            Verdict::Run => {
                self.say_started();
                self.firing = Some((task, armed, due));
                let ended = self.run(row.action, Args::Values(Vec::new()), budget);
                self.firing = None;
                ended
            }
            Verdict::RunElse => {
                self.over_by_deadline();
                self.firing = Some((task, armed, due));
                let ended = self.run_else(row.else_, None, budget);
                self.firing = None;
                ended
            }
            Verdict::Owe => {
                self.record.owed.upsert_task(OwedTask { task, from, armed, due });
                false
            }
            Verdict::Drop => false,
        }
    }

    /// Run or owe (section 4) for an action as it first comes up. `true`
    /// when the record ended.
    fn run_or_owe(&mut self, due: Due, source: Source, budget: &mut Budget) -> bool {
        let deadline = owed_deadline(self.t, self.record.entry, due.from, self.record.open);
        let mut v = verdict(self.situation(source, due.action, deadline));
        if v == Verdict::Run && self.gate.is_some_and(|g| !g.action_allowed(due.action)) {
            v = if deadline.is_some() { Verdict::Owe } else { Verdict::Drop };
        }
        match v {
            Verdict::Run => self.run(due.action, Args::Values(due.args), budget),
            Verdict::RunElse => self.run_else(due.else_, None, budget),
            // `owe` only with a deadline. The entry's is owed by the
            // `start`, before anything else.
            Verdict::Owe => {
                self.record.owed.entry = Some(OwedEntry {
                    args: due.args,
                    from: due.from,
                });
                false
            }
            // Dropped, never owed.
            Verdict::Drop => false,
        }
    }

    /// An `else`, run once its action's deadline has come. It is an
    /// ordinary action: one that needs a client goes through run or owe
    /// with no deadline, so it runs or is dropped. When it settles the owed
    /// action at `settling`, that leaves the list in the `else`'s commit, or
    /// at once when nothing runs. `true` when the record ended.
    fn run_else(&mut self, else_: Option<ActionId>, settling: Option<OwedAt>, budget: &mut Budget) -> bool {
        match else_ {
            Some(action)
                if verdict(self.situation(Source::Else, action, None)) == Verdict::Run
                    && self.gate.is_none_or(|g| g.action_allowed(action)) =>
            {
                self.say_started();
                self.run_settling(action, Args::Values(Vec::new()), settling, budget)
            }
            _ => {
                self.leave_owed(settling);
                false
            }
        }
    }

    /// The owed action at `at` leaves.
    fn leave_owed(&mut self, at: Option<OwedAt>) {
        if let Some(at) = at {
            self.record.owed.remove(at);
        }
    }

    /// Step 9 for the owed action at `at`, as its verdict says: its `else`
    /// runs, or it runs, and it leaves in the same commit. `true` when the
    /// record ended.
    fn settle_owed(&mut self, at: OwedAt, budget: &mut Budget) -> bool {
        match (self.owed_rows(at), self.owed_verdict(at)) {
            (Some((_, else_)), Verdict::RunElse) => {
                self.over_by_deadline();
                let firing = match at {
                    OwedAt::Entry => None,
                    OwedAt::Task(task) => self
                        .record
                        .owed
                        .task(task)
                        .map(|item| (task, item.armed, item.due)),
                };
                self.firing = firing;
                let ended = self.run_else(else_, Some(at), budget);
                self.firing = None;
                ended
            }
            (Some((action, _)), Verdict::Run) => {
                // Moved, not copied: if the action trips, the record ends and
                // owes nothing; if it lands, the item leaves in its commit.
                let (args, firing) = match at {
                    OwedAt::Entry => (
                        self.record
                            .owed
                            .entry
                            .as_mut()
                            .map(|entry| core::mem::take(&mut entry.args))
                            .unwrap_or_default(),
                        None,
                    ),
                    OwedAt::Task(task) => {
                        self.say_started();
                        let firing = self
                            .record
                            .owed
                            .task(task)
                            .map(|item| (task, item.armed, item.due));
                        (Vec::new(), firing)
                    }
                };
                self.firing = firing;
                let ended = self.run_settling(action, Args::Values(args), Some(at), budget);
                self.firing = None;
                ended
            }
            _ => {
                self.leave_owed(Some(at));
                false
            }
        }
    }

    /// Steps 2 and 6's exit check: when one of the entry's exit conditions
    /// holds over the record's values, end the record as exited; when one
    /// trips, end it in a fault. `true` when the record ended.
    fn exit_now(&mut self, budget: &mut Budget) -> bool {
        let Some(entry) = self.record.entry else {
            return false;
        };
        let env = Env {
            now: self.now,
            known: &self.record.known,
        };
        match exit_holds(self.t, &self.record.state, entry, Some(env), budget) {
            Ok((false, _)) => false,
            Ok((true, _)) => {
                self.exited(budget);
                true
            }
            Err(_) => {
                self.end(Ending::Fault(budget.take_fault().code));
                true
            }
        }
    }

    /// Steps 4, 5 and 6: run the action as one transaction, which also
    /// resolves its requests and makes step 6's exit check, then apply the
    /// requests in order. The record ends as exited if the action asked for
    /// `exit` or an exit condition holds over the new values. A tripped
    /// check lands nothing and requests nothing, and ends the record in a
    /// fault. `true` when the record ended.
    fn run(&mut self, action: ActionId, args: Args, budget: &mut Budget) -> bool {
        self.run_settling(action, args, None, budget)
    }

    /// `run`, for an action that settles the owed action at `settling`: it
    /// leaves the list as part of the commit, before the requests apply.
    fn run_settling(&mut self, action: ActionId, args: Args, settling: Option<OwedAt>, budget: &mut Budget) -> bool {
        if self.gate.is_some_and(|g| !g.action_allowed(action)) {
            self.leave_owed(settling);
            return false;
        }
        self.told = 0;
        let transaction = Transaction {
            action,
            args,
            depth: u32::try_from(self.record.depth()).unwrap_or(u32::MAX),
            room: self.record.room(),
            entry: self.record.entry,
            env: Some(Env {
                now: self.now,
                known: &self.record.known,
            }),
            side: self.side,
            kept: self.plan.kept_slots(),
            saved: Some(&self.saved),
        };
        let Committed {
            writes,
            saved_before,
            mut before_writes,
            prev_settled,
            presented_pruned,
            ready,
            haptics,
            exits,
        } = match transact(self.t, self.name, &mut self.record.state, transaction, budget) {
            Ok(committed) => {
                self.note_server_reads();
                committed
            }
            Err(fault) => {
                self.end(Ending::Fault(fault.code));
                return true;
            }
        };
        // On a native client (`ios` / `android`), resolve any cross-surface
        // router write before task and read settlement so the held native
        // router is settled consistently and no `surface="web"` route is ever
        // presented natively.
        let mut restored_held_router = false;
        if self.can_web_handoff()
            && let Some(router_slot) = self.record.router
        {
            let after = self.router_entries();
            let is_web = |route: primer_plan::StackRouteId| {
                self.t
                    .stack_routes
                    .get(route.index())
                    .is_some_and(|row| row.surface == RouteSurface::Web)
            };
            let any_web = after.iter().any(|entry| is_web(entry.route));
            let terminal = exits || ready.iter().any(|r| matches!(r, Ready::Answer { .. }));
            if any_web {
                if terminal {
                    // Restore the held native entries (preserving the advanced
                    // ID watermark) so terminal exit/answer paths never emit a
                    // native `Present` for a `surface="web"` route.
                    if let Some((_, prev_val, prev_measure)) =
                        before_writes.iter().find(|(slot, _, _)| *slot == router_slot)
                        && let Some(curr_router) = self.record.state.slots.get(router_slot.index())
                        && let Some(restored) = router::restore_with_watermark(prev_val, curr_router)
                    {
                        self.record.state.set_slot(router_slot, restored, *prev_measure);
                        self.record.state.settled_presentations = prev_settled.clone();
                    }
                } else {
                    let top_web = after.last().copied().filter(|entry| is_web(entry.route));
                    let Some(top) = top_web else {
                        // A `surface="web"` route beneath a `surface="default"` top
                        // cannot be mounted natively; abort before presenting.
                        self.restore_before_writes(before_writes);
                        self.record.state.settled_presentations = prev_settled;
                        let _ = self.rework(budget);
                        self.end(Ending::Fault(FaultCode::ActionCheck));
                        return true;
                    };
                    if self.record.web_wait.is_some() {
                        // Ignore duplicate handoff attempts while a web session is
                        // already active, retaining the original wait and rollback
                        // snapshot.
                        self.restore_before_writes(before_writes);
                        self.record.state.settled_presentations = prev_settled;
                        self.leave_owed(settling);
                        return self.rework(budget);
                    }
                    let route = top.route;
                    let (params, query) = self.top_web_route_location(router_slot, route);
                    let Ok((before_writes, _)) = self.restore_held_router(router_slot, before_writes, budget) else {
                        return true;
                    };
                    self.record.state.settled_presentations = prev_settled;
                    for (slot, old, _) in before_writes {
                        if slot != router_slot {
                            let _ = self.step_writes.get_or_insert(slot, old);
                        }
                    }
                    self.acted();
                    self.leave_owed(settling);
                    for (slot, old) in saved_before {
                        let _ = self.saved.get_or_insert(slot, old);
                    }
                    for (slot, _) in &writes {
                        if *slot != router_slot
                            && let Some(mark) = self.changed.slots.get_mut(slot.index())
                        {
                            *mark = true;
                        }
                    }
                    self.record.web_wait = Some(crate::record::WebSurfaceWait {
                        route,
                        params,
                        query,
                        rollback_slots: Vec::new(),
                    });
                    self.pending_web_open = true;
                    self.emit_haptics(haptics);
                    for request in ready {
                        self.apply(request);
                    }
                    if self.rework(budget) {
                        return true;
                    }
                    if self.exit_now(budget) {
                        return true;
                    }
                    return false;
                }
            } else if !terminal && self.record.web_wait.is_some() {
                // Keep the held native router intact while a web session is
                // active so same-step or in-flight tasks cannot silently replace
                // or pop the held native stack beneath the hosted web overlay.
                let Ok((kept, restored)) = self.restore_held_router(router_slot, before_writes, budget) else {
                    return true;
                };
                before_writes = kept;
                restored_held_router = restored;
                if restored {
                    self.record.state.settled_presentations = prev_settled;
                }
            }
        }
        if presented_pruned && !restored_held_router {
            self.changed.presented = true;
        }
        // The commit point: nothing from here on can fail. The owed action
        // this settles leaves the list; step 5 applies every request in
        // order, the ones written after an `exit` too.
        if self.can_web_handoff() && (self.record.web_wait.is_none() || self.pending_web_open) {
            let router_slot = self.record.router;
            for (slot, old, _) in before_writes {
                if Some(slot) != router_slot {
                    let _ = self.step_writes.get_or_insert(slot, old);
                }
            }
        }
        self.acted();
        self.leave_owed(settling);
        for (slot, old) in saved_before {
            let _ = self.saved.get_or_insert(slot, old);
        }
        for (slot, _) in &writes {
            if restored_held_router && Some(*slot) == self.record.router {
                continue;
            }
            if let Some(mark) = self.changed.slots.get_mut(slot.index()) {
                *mark = true;
            }
        }
        // An answer ends the record once the other requests have applied.
        self.emit_haptics(haptics);
        let mut answer = None;
        for request in ready {
            match request {
                Ready::Answer { fields, .. } => answer = Some(fields),
                request => self.apply(request),
            }
        }
        if let Some(fields) = answer {
            self.end(Ending::Answered(fields));
            return true;
        }
        if exits {
            self.exited(budget);
            return true;
        }
        if restored_held_router {
            if self.rework(budget) {
                return true;
            }
            if self.exit_now(budget) {
                return true;
            }
        }
        false
    }

    /// An `exit` the author wrote ends the record. In the step that takes a
    /// `start` of an Experience plan, by an event or at rest, a start that
    /// changed nothing ([`Stepping::changed_nothing`]) did not happen, an
    /// `exit` in it too: it ends `unstarted`, its one effect that ending, as
    /// step 10's rule 1 ends one. The `exit` takes every page away, so in
    /// a plan with a router its stack is compared emptied and is left so, its next id
    /// kept: the record ends as one that never showed, with no first
    /// moment shown, and its stack empty as loading asks of every ended
    /// record (`lifecycle_holds`). The host never heard what it
    /// presented, so nothing is popped or dismissed. A fault is still a
    /// fault. An `exit` after something changed is a counted start that
    /// exited.
    fn emit_haptics(&mut self, haptics: Vec<(crate::effect::HapticPreset, f32)>) {
        if self.side != Side::Client {
            return;
        }
        for (preset, intensity) in haptics {
            if self.haptics_emitted >= crate::effect::MAX_HAPTICS_PER_STEP {
                break;
            }
            self.haptics_emitted = self.haptics_emitted.saturating_add(1);
            self.effects.push(Effect::Haptic { preset, intensity });
        }
    }

    fn exited(&mut self, budget: &mut Budget) {
        if self.starting && self.t.header.kind == PlanKind::Experience {
            match self.changed_nothing(true, budget) {
                Some(true) => {
                    self.effects.clear();
                    self.record.presented.clear();
                    if let Some(slot) = self.record.router {
                        self.record.state.empty_router(slot);
                        self.before.clear();
                    }
                    return self.end(Ending::Unstarted);
                }
                Some(false) => {}
                None => return self.end(Ending::Fault(FaultCode::ActionCheck)),
            }
        }
        self.end(Ending::Exited)
    }

    /// Steps 7 to 9: passes over the tasks, each firing one task or, when
    /// it fires none, followed by settling the owed action (step 9), until a
    /// pass fires none and nothing owed can be settled. A task fired in this
    /// step does not fire again, so at most as many turns fire as there are
    /// tasks; settling removes the owed action, and a task owes nothing. So
    /// the tasks, plus what is owed now, plus one turns are enough. Every
    /// pass, and every look at what is owed, is charged to the step's
    /// budget. `true` when the record ended.
    fn settle(&mut self, budget: &mut Budget) -> bool {
        let task_count = self.t.tasks.len();
        let turns = task_count
            .saturating_mul(2)
            .saturating_add(self.record.owed.len())
            .saturating_add(1);
        let mut fired_tasks = vec![false; task_count];
        for _ in 0..turns {
            // A budget that runs out is a tripped check.
            let cost = u32::try_from(task_count.saturating_add(self.record.owed.len())).unwrap_or(u32::MAX);
            if !budget.take_steps(cost) {
                self.end(Ending::Fault(FaultCode::ActionCheck));
                return true;
            }
            // Step 9's choice: the first owed action run or owe does not
            // leave owed, in `Owed::items()` order (`Entry` first, then
            // `Task`s). Any task that currently has a ready `OwedTask` is held
            // out of `tasks::pass` until Step 9 settles that obligation so an
            // `every` beat cannot overwrite its own expired obligation or
            // double-fire alongside its deferred delivery, while all other
            // tasks still run in Step 7 and `Owed::items()` ordering is
            // preserved.
            let settles = self.record.owed.items().find(|at| self.owed_verdict(*at) != Verdict::Owe);
            let mut ready_owed_tasks = vec![false; task_count];
            for item in &self.record.owed.tasks {
                if self.owed_verdict(OwedAt::Task(item.task)) != Verdict::Owe
                    && let Some(flag) = ready_owed_tasks.get_mut(item.task.index())
                {
                    *flag = true;
                }
            }
            let owed_ready = |task: TaskId| ready_owed_tasks.get(task.index()).copied().unwrap_or(false);
            // Whether a task's action can run now: run or owe's test, with no
            // deadline, which reads nothing a pass changes.
            let base = self.situation(Source::Task, ActionId(0), None);
            let plan = self.plan;
            let t = self.t;
            let gate = self.gate;
            let runs = move |task: TaskId, action: ActionId| {
                if let Some(gate) = gate {
                    if !gate.task_can_run(task) || !gate.action_allowed(action) {
                        return false;
                    }
                    // When an active `provide` override explicitly satisfies a
                    // non-UI task (e.g. `provide device` without `ui`), let it
                    // run even while `app.open` (`here`) is false.
                    if !plan.presents(action) {
                        return true;
                    }
                }
                verdict(Situation {
                    needs_client: t.actions.get(action.index()).is_some_and(ActionRow::needs_client),
                    presents: plan.presents(action),
                    ..base
                }) == Verdict::Run
            };
            let now = self.now;
            let record = &mut self.record;
            let env = Env {
                now,
                known: &record.known,
            };
            let reads = record.state.reads(Some(env), &[], &[]);
            // On the server a task marked her phone's is never armed.
            let phone = match self.side {
                Side::Client => tasks::Phone::Looked,
                Side::Server => tasks::Phone::Held,
            };
            // A task of its own `on rest` row runs only in a record of it.
            let own = tasks::Own { entry: record.entry };
            // Every arming here is from `now`: only `arm_given`'s look may
            // arm from a given value's moment.
            let mut gate_blocked = false;
            let turn = match tasks::pass(t, &reads, now, &fired_tasks, &runs, true, &owed_ready, phone, own, gate, &mut gate_blocked, &[], &mut record.tasks, budget) {
                Err(_) => Turn::Fault(budget.take_fault().code),
                Ok(tasks::Pass::Fires(task, armed, due)) => Turn::Task(task, armed, due),
                Ok(tasks::Pass::Owe { task, from, armed, due }) => Turn::OweTask { task, from, armed, due },
                // Step 9.
                Ok(tasks::Pass::Quiet { again, .. }) => match settles {
                    Some(at) => Turn::Settle(at),
                    None => match tasks::arm_again(t, &reads, now, &again, &mut record.tasks, budget) {
                        Ok(()) => Turn::Done,
                        Err(_) => Turn::Fault(budget.take_fault().code),
                    },
                },
            };
            self.gate_blocked_task = gate_blocked;
            self.note_server_reads();
            match turn {
                Turn::Fault(code) => {
                    self.end(Ending::Fault(code));
                    return true;
                }
                Turn::Task(task, armed, due) => {
                    if self.observe_server_reads && self.watch_armed_tasks.contains(&task) {
                        self.saw_non_current_server_read = true;
                    }
                    if let Some(seen) = fired_tasks.get_mut(task.index()) {
                        *seen = true;
                    }
                    let Some(row) = t.tasks.get(task.index()) else {
                        continue;
                    };
                    self.say_started();
                    self.firing = Some((task, armed, due));
                    let ended = self.run(row.action, Args::Values(Vec::new()), budget);
                    self.firing = None;
                    if ended {
                        return true;
                    }
                }
                Turn::OweTask { task, from, armed, due } => {
                    if self.observe_server_reads && self.watch_armed_tasks.contains(&task) {
                        self.saw_non_current_server_read = true;
                    }
                    if let Some(seen) = fired_tasks.get_mut(task.index()) {
                        *seen = true;
                    }
                    if self.owe_task(task, from, armed, due, budget) {
                        return true;
                    }
                }
                Turn::Settle(at) => {
                    if let OwedAt::Task(task) = at
                        && self.owed_verdict(at) == Verdict::Run
                        && self
                            .t
                            .tasks
                            .get(task.index())
                            .is_some_and(|row| matches!(row.schedule, primer_plan::Schedule::Every(_)))
                    {
                        if let Some(seen) = fired_tasks.get_mut(task.index()) {
                            *seen = true;
                        }
                        if let Some(held) = self.record.tasks.get_mut(task.index()) {
                            held.fired = Some(self.now);
                        }
                    }
                    if self.settle_owed(at, budget) {
                        return true;
                    }
                }
                Turn::Done => return false,
            }
        }
        // Not reached: the turns are enough (see above).
        self.end(Ending::Fault(FaultCode::ActionCheck));
        true
    }

    /// Step 12: the wake `schedule` works out from the record as the step
    /// leaves it, charged to the step's budget; kept in the record, and
    /// asked for. A budget that runs out is a tripped check.
    fn next_wake(&mut self, budget: &mut Budget) {
        let Some(entry) = self.record.entry else {
            return;
        };
        let env = Env {
            now: self.now,
            known: &self.record.known,
        };
        let record = &self.record;
        match schedule(self.t, &record.state, entry, env, &record.tasks, &record.owed, record.open, budget) {
            Ok(worked) => {
                self.record.wake = worked.wake;
                self.effects.push(Effect::WakeAt { at: worked.wake });
            }
            Err(_) => self.end(Ending::Fault(budget.take_fault().code)),
        }
    }

    /// Step 5 for one request, already resolved and checked against the
    /// record's limits by the transaction. The counter has room for every
    /// number it takes (checked before the step ran anything).
    fn apply(&mut self, request: Ready) {
        match request {
            Ready::Go {
                route,
                replace,
                presentation,
            } => {
                if replace {
                    if let Some(top) = self.record.presented.pop() {
                        self.effects.push(Effect::Pop { instance: top.instance });
                    }
                }
                let instance = Instance(self.record.next_number());
                self.record.presented.push(Presented { route, instance });
                self.record.first_shown.get_or_insert(self.now);
                self.effects.push(Effect::Present {
                    route,
                    instance,
                    presentation,
                });
                self.note(NoteKind::Shown);
            }
            Ready::Back => {
                if let Some(top) = self.record.presented.pop() {
                    self.effects.push(Effect::Pop { instance: top.instance });
                }
            }
            Ready::Dismiss { reason } => {
                self.record.presented.clear();
                self.effects.push(Effect::Dismiss { reason });
            }
            // An answer ends the record, after the others (`run_settling`).
            Ready::Exit | Ready::Answer { .. } => {}
            Ready::Send { send, fields, size } => {
                // A told send the action a task's firing ran made names the
                // task, the arming, the firing within it (worked out in
                // `tasks::look`, working choice 22), and its place in the
                // run.
                let cause = self.firing.map(|(task, armed, due)| Cause {
                    task,
                    armed,
                    due,
                    index: self.told,
                });
                self.told = self.told.saturating_add(1);
                if let Some(experiment) = exposed_experiment(self.t, send, &fields)
                    && let Some(read) = assigned_read_for(self.plan, experiment)
                    && self
                        .record
                        .state
                        .reads
                        .get(read.index())
                        .is_some_and(|record| record.value.is_none())
                {
                    self.record.held_exposures_size = self.record.held_exposures_size.saturating_add(size);
                    self.record
                        .held_exposures
                        .push(HeldExposure { read, send, fields, cause });
                } else {
                    let id = self.record.next_id();
                    if self.side == Side::Client
                        && self.t.externs.get(send.index()).is_some_and(|row| row.place == Place::Client)
                    {
                        self.effects.push(Effect::Call {
                            id,
                            ext: send,
                            place: Place::Client,
                            arguments: fields.clone(),
                            awaited: false,
                        });
                    }
                    self.record.sends_size = self.record.sends_size.saturating_add(size);
                    self.record.sends.push(Sent { id, send, fields, cause });
                }
            }
            Ready::SendInto {
                ext,
                mutation,
                mode,
                place,
                arguments,
            } => {
                let at = mutation.index();
                let now = self.record.state.mutations.get(at).is_some_and(|record| record.makes_now(mode));
                let id = now.then(|| self.record.next_id());
                let made = self
                    .record
                    .state
                    .mutations
                    .get_mut(at)
                    .and_then(|record| record.send(at, mode, ext, id, arguments, None));
                if let (Some(id), Some(arguments)) = (id, made) {
                    self.effects.push(Effect::Call {
                        id,
                        ext,
                        place,
                        arguments,
                        awaited: true,
                    });
                }
                if now || mode != primer_plan::Mode::Drop {
                    self.changed.mutations = true;
                }
            }
            Ready::Clear { mutation } => {
                let at = mutation.index();
                if let Some(record) = self.record.state.mutations.get_mut(at) {
                    record.clear(at, None);
                }
                self.changed.mutations = true;
                self.advance(at);
            }
            Ready::Refresh { read } => self.refresh(read),
        }
    }

    /// End the record: close whatever is presented, note it, and say why.
    /// Its sends into mutations that are out or waiting, and its reads' asks
    /// out, are let go, so a
    /// late reply changes nothing (step 1), and so is everything owed, and
    /// its derives: nothing reads an ended record's derives. Every task is
    /// idle, keeping the moment it last fired, its key dropped, and no wake
    /// is asked for. Neither mark stays: an ended
    /// record has no Client Experience open and none given out. Its
    /// stamps and what it knows stay, as its told sends do until they are
    /// delivered.
    fn end(&mut self, reason: Ending) {
        if matches!(reason, Ending::Fault(_)) {
            self.effects.retain(|effect| !matches!(effect, Effect::Haptic { .. }));
        }
        if !self.record.presented.is_empty() {
            self.record.presented.clear();
            self.effects.push(Effect::Dismiss { reason: None });
        }
        // In a plan with a router: what the step changed first, then one
        // `dismiss` for a stack not empty, which the end empties.
        if let Some(slot) = self.record.router {
            let after = self.router_entries();
            self.emit_stack(after);
            if self.record.shows() {
                self.record.state.empty_router(slot);
                self.before.clear();
                self.effects.push(Effect::Dismiss { reason: None });
            }
        }
        // An unstarted record makes no note: its number is kept, as
        // every ended record has taken one for its `ended` note.
        if reason == Ending::Unstarted {
            let _ = self.record.next_id();
        } else {
            self.note(NoteKind::Ended);
        }
        self.effects.push(Effect::End { reason: reason.clone() });
        self.record.ended = Some(reason);
        self.record.state.settled_presentations.clear();
        // Its sends into mutations are let go too, and every read's ask
        // out; what landed stays.
        for record in &mut self.record.state.mutations {
            record.out.clear();
            record.waiting.clear();
        }
        for record in &mut self.record.state.reads {
            record.drop_out();
            record.clear_retry();
        }
        self.record.owed.clear();
        self.record.held_exposures.clear();
        self.record.held_exposures_size = 0;
        self.record.state.drop_derives();
        for task in &mut self.record.tasks {
            task.state = TaskState::Idle;
            task.key = None;
        }
        self.record.wake = None;
        self.record.open = false;
        self.record.given = false;
        self.record.web_wait = None;
        self.pending_web_open = false;
    }

    /// Release any `exposed(name)` sends held for `read` now that a valid
    /// answer has landed on a still-running record. Releasing on a server
    /// record that was given out and has not been heard opened voids that copy
    /// (`acted`), so the phone's copy cannot tell the same exposure again.
    fn flush_held_exposures(&mut self, read: ReadId) {
        if self.record.ended.is_some()
            || self
                .record
                .state
                .reads
                .get(read.index())
                .is_none_or(|record| record.value.is_none())
        {
            return;
        }
        let mut remaining = Vec::with_capacity(self.record.held_exposures.len());
        let held = core::mem::take(&mut self.record.held_exposures);
        let mut released = false;
        for entry in held {
            if entry.read == read {
                released = true;
                let size = crate::record::send_size_with(&entry.fields, self.plan.limits().max_value_size).unwrap_or(0);
                let id = self.record.next_id();
                self.record.held_exposures_size = self.record.held_exposures_size.saturating_sub(size);
                self.record.sends_size = self.record.sends_size.saturating_add(size);
                self.record.sends.push(Sent {
                    id,
                    send: entry.send,
                    fields: entry.fields,
                    cause: entry.cause,
                });
            } else {
                remaining.push(entry);
            }
        }
        self.record.held_exposures = remaining;
        if released {
            self.acted();
        }
    }
}

/// Whether a reply's values are ones an event may carry, whatever type they
/// are of: each measured (a walk that stops at the size rule) and charged,
/// their total inside `MAX_EVENT_SIZE`. `None` when the budget runs out.
fn carried(values: &[Value], budget: &mut Budget) -> Option<bool> {
    let max_val = budget.max_value_size();
    let mut total: u32 = 0;
    for value in values {
        let Some(measure) = value.measure_with(max_val) else { return Some(false) };
        budget.take_opt(measure.size)?;
        total = total.saturating_add(measure.size);
        if total > MAX_EVENT_SIZE {
            return Some(false);
        }
    }
    Some(true)
}
