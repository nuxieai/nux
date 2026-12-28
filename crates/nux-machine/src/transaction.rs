//! An action run as one transaction.
//!
//! An action reads the slot and derive values from before it. Each store is
//! held, and each request is collected in the order written. At the end the
//! held stores are checked and land together, and every derive is recomputed
//! in row order. If any check trips, nothing lands and nothing is requested.
//! The entry's exit conditions are the step's to check (steps 2 and 6), with
//! [`exit_holds`], once the requests are applied.
//!
//! A send's arguments must fit its declaration's parameters, checked with
//! the stores: nothing lands otherwise.
//!
//! A send into a mutation, or `none` assigned to one, changes what the
//! derives and exit conditions read (`pending`, `failed`, the value). The
//! commit works out what the requests leave in each mutation, reads it, and
//! puts back what was there (`what_if`): the step applies the requests,
//! with their sends' ids, after the commit, and leaves the same.
//! A `refresh` changes what they read of its read the same way: a refresh
//! owed, so the read is pending; worked out, read, put back, and applied by
//! the step after the requests. Nothing else of a read changes in a
//! transaction: what a read is (pending, current, failed) is worked out
//! from its facts and its arguments in the one pass over the derives, so
//! the derives and the exit check read it as the action's values leave it.
//!
//! The budget is the first thing a transaction has, and everything after it
//! charges it: measuring and checking the arguments, the action, the commit
//! and the derives. A handler's arguments are worked out before, over the
//! view (`view::reach`), charged to the same step budget.
//!
//! **Nothing can fail after the commit.** Everything the step does with an
//! action's outcome is checked here, before any store lands: each request is
//! resolved into a [`Ready`] (a `go`'s route and presentation, a send's
//! declaration and place, a told send's exact size), the work of applying
//! it is charged, the record's limits on presented routes, sends and the
//! sends' size are checked against what it holds, and, unless the action
//! asked for `exit`, the entry's exit conditions are evaluated over the new
//! values (step 6). A trip in any of it lands nothing and requests nothing.
//! What the step then does with a [`Committed`] cannot fail: the counter's
//! room for every number a step takes was checked before the step ran
//! anything (`MAX_STEP_NUMBERS`), and a step's effects stay inside
//! `MAX_EFFECTS` because an action makes at most `MAX_REQUESTS` requests.

use primer_plan::limits::{MAX_EVENT_SIZE, MAX_OUT, MAX_PRESENTED, MAX_SENDS, MAX_SENDS_SIZE, MAX_STATE_SIZE};
use primer_plan::{
    ActionId, AnswerParts, EntryId, ExitId, ExternId, FieldRow, Measure, Mode, MutationId, Place, Plan, PlanName, Presentation,
    ReadId, RouteId, RowId, SlotId, Tables, TypeId, Value,
};

use crate::effect::Id;
use crate::effect::HapticPreset;
use crate::eval::{Budget, Env, Failed, Held, HeldStores, Request, Room, RunResult, Trip, TripKind, evaluate, trip};
use crate::event::{Moment, Side};
use crate::record::RecordId;
use crate::fault::{Body, Fault};
use crate::record::send_size_with;
use crate::state::{MutationRecord, ReadRecord, State, Total, Undo, end_of, recompute, restore};
use crate::time::earliest;

/// What an action did.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    /// The stores that landed, in the order they were made.
    pub writes: Vec<(SlotId, Value)>,
    /// The requests, in the order written.
    pub requests: Vec<Request>,
    /// Ephemeral client haptics committed by the action.
    pub haptics: Vec<(HapticPreset, f32)>,
}

/// A request checked and resolved inside the transaction, holding everything
/// applying it needs, so applying it cannot fail.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ready {
    Go {
        route: RouteId,
        replace: bool,
        presentation: Presentation,
    },
    Back,
    Dismiss {
        reason: Option<String>,
    },
    Exit,
    /// End the call's record with this answer, checked against the
    /// entry's answer type, and the values it arrives as at its caller
    /// (`Tables::answer_parts`).
    Answer {
        value: Value,
        fields: Vec<Value>,
    },
    Send {
        send: ExternId,
        fields: Vec<Value>,
        /// Its exact size, as a saved record's sends are measured.
        size: u32,
    },
    SendInto {
        ext: ExternId,
        mutation: MutationId,
        mode: Mode,
        place: Place,
        arguments: Vec<Value>,
    },
    Clear {
        mutation: MutationId,
    },
    Refresh {
        read: ReadId,
    },
}

impl Ready {
    fn into_request(self) -> Request {
        match self {
            Ready::Go { route, replace, .. } => Request::Go { route, replace },
            Ready::Back => Request::Back,
            Ready::Dismiss { reason } => Request::Dismiss { reason },
            Ready::Exit => Request::Exit,
            Ready::Answer { value, .. } => Request::Answer { value },
            Ready::Send { send, fields, .. } => Request::Send { send, fields },
            Ready::SendInto {
                ext,
                mutation,
                arguments,
                ..
            } => Request::SendInto {
                ext,
                mutation,
                arguments,
            },
            Ready::Clear { mutation } => Request::Clear { mutation },
            Ready::Refresh { read } => Request::Refresh { read },
        }
    }
}

/// A transaction that landed: its stores, the pre-transaction values of any
/// saved slots written on a client (moved out of state with no copy, for
/// step 13's `save`, whose comparison is charged once at the slot's first
/// committed write in the step), its requests ready to apply in order, and
/// whether the record ends as exited once they have (the action asked for
/// `exit`, or an exit condition holds over the new values).
pub(crate) struct Committed {
    pub writes: Vec<(SlotId, Value)>,
    pub saved_before: Vec<(SlotId, Value)>,
    pub before_writes: Vec<(SlotId, Value, Measure)>,
    pub prev_settled: Vec<crate::event::Instance>,
    pub presented_pruned: bool,
    pub ready: Vec<Ready>,
    pub haptics: Vec<(HapticPreset, f32)>,
    pub exits: bool,
}

/// Where an action's arguments come from: given as values, such as the
/// fields of a `start`'s trigger, or what a handler worked out
/// (`view::reach`).
pub(crate) enum Args {
    Values(Vec<Value>),
}

/// One transaction to run.
pub(crate) struct Transaction<'a> {
    pub action: ActionId,
    pub args: Args,
    /// How many routes are presented when it runs.
    pub depth: u32,
    /// The sends the record holds.
    pub room: Room,
    /// The entry whose exit conditions are checked over the new values, if
    /// the record has one.
    pub entry: Option<EntryId>,
    /// `now` and what is known. With none (`run_action`), a read of either
    /// trips, and no derive is stamped.
    pub env: Option<Env<'a>>,
    /// The side the step runs on: on the server a `go`, or a send of a
    /// `client` declaration, trips (`prepare`).
    pub side: Side,
    /// In a plan with a router, the root slots other than the router's
    /// that can keep an entry (`Plan::kept_slots`), in slot order.
    pub kept: &'a [SlotId],
    /// On a client, the saved slots a committed action already wrote in
    /// this step, each with the value it held before that write. Their
    /// comparison for `save` is already paid for, so a later write to one
    /// is not charged for it again. `None` outside a step.
    pub saved: Option<&'a primer_plan::compact_map::EncodedMap<SlotId, Value>>,
}

/// Run an action as one transaction, with nothing presented and no exit
/// conditions to check. On a fault the state is unchanged.
pub fn run_action(plan: &Plan, state: &mut State, action: ActionId, args: Vec<Value>) -> Result<Outcome, Fault> {
    run_with_limits(plan.tables(), plan.name(), plan.kept_slots(), plan.limits(), state, action, args)
}

#[allow(dead_code)]
pub(crate) fn run(
    t: &Tables,
    name: PlanName,
    kept: &[SlotId],
    state: &mut State,
    action: ActionId,
    args: Vec<Value>,
) -> Result<Outcome, Fault> {
    run_with_limits(t, name, kept, primer_plan::limits::PlanLimits::mobile(), state, action, args)
}

pub(crate) fn run_with_limits(
    t: &Tables,
    name: PlanName,
    kept: &[SlotId],
    limits: primer_plan::limits::PlanLimits,
    state: &mut State,
    action: ActionId,
    args: Vec<Value>,
) -> Result<Outcome, Fault> {
    let mut budget = Budget::for_limits(limits);
    let transaction = Transaction {
        action,
        args: Args::Values(args),
        depth: 0,
        room: Room::default(),
        entry: None,
        env: None,
        side: Side::Client,
        kept,
        saved: None,
    };
    let committed = transact(t, name, state, transaction, &mut budget)?;
    Ok(Outcome {
        writes: committed.writes,
        requests: committed.ready.into_iter().map(Ready::into_request).collect(),
        haptics: committed.haptics,
    })
}

/// Values arriving from outside, against the fields they must fit: one per
/// field, their total inside `MAX_EVENT_SIZE`, each measured (a walk that
/// stops at the size rule), charged, and only then type checked. The work is
/// bounded by the budget however many there are.
pub(crate) fn admit(t: &Tables, values: &[Value], fields: &[FieldRow], budget: &mut Budget) -> Result<Vec<Measure>, Trip> {
    admit_types(t, values, fields.iter().map(|field| field.ty), budget)
}

/// [`admit`], against the types the values must fit, in order.
fn admit_types(t: &Tables, values: &[Value], types: impl ExactSizeIterator<Item = TypeId>, budget: &mut Budget) -> Result<Vec<Measure>, Trip> {
    let bad = || trip(0, TripKind::BadArguments);
    if values.len() != types.len() {
        return Err(bad());
    }
    let mut measures = Vec::with_capacity(values.len());
    let mut total: u32 = 0;
    let max_val = budget.max_value_size();
    for (value, ty) in values.iter().zip(types) {
        let measure = value.measure_with(max_val).ok_or_else(bad)?;
        total = total.saturating_add(measure.size);
        if total > MAX_EVENT_SIZE {
            return Err(bad());
        }
        // Once for measuring it, once for fitting it.
        budget.spend_value(measure, 0)?;
        budget.spend_value(measure, 0)?;
        if !t.fits_with(value, ty, max_val) {
            return Err(bad());
        }
        measures.push(measure);
    }
    Ok(measures)
}

/// A reply's values, the parts of an answer of type `answer`
/// ([`Tables::answer_parts`]): a shape's fields, or the one value of any
/// other type. Admitted as values arriving from outside (`admit`), then as
/// the value a mutation or a read holds them as, read inside a `some`,
/// inside the size rule in both size and depth, as `Record::load` checks,
/// so an answer admitted can always be read. A call's record's answer is
/// what its caller receives as this, so it is admitted by it too: when the
/// record ends (`prepare`) and when its saved ending loads.
pub(crate) fn admit_reply(t: &Tables, parts: &[Value], answer: TypeId, budget: &mut Budget) -> Result<(), Trip> {
    let bad = || trip(0, TripKind::BadArguments);
    let held = match t.answer_parts(answer).ok_or_else(bad)? {
        AnswerParts::Fields(fields) => Measure::holding(admit(t, parts, fields, budget)?),
        AnswerParts::One(ty) => admit_types(t, parts, core::iter::once(ty), budget)?.pop().ok_or_else(bad)?,
    };
    if held.admitted_inside_some_with(budget.max_value_size()) { Ok(()) } else { Err(bad()) }
}

/// The action's arguments and their measures, checked against its
/// parameters.
fn arguments(t: &Tables, action: ActionId, args: Args, budget: &mut Budget) -> RunResult<(Vec<Value>, Vec<Measure>)> {
    let params = t.params(action).unwrap_or_default();
    let Args::Values(args) = args;
    let measures = admit(t, &args, params, budget).map_err(|t| budget.fail_check(Body::Action(action), t))?;
    Ok((args, measures))
}

/// Whether one of the entry's exit conditions holds over the state's values,
/// charged to the step's budget. The first that holds ends the check. An
/// entry the plan does not have is a record that does not match it. Also the
/// earliest moment a condition looked at changes by time alone.
pub(crate) fn exit_holds(
    t: &Tables,
    state: &State,
    entry: EntryId,
    env: Option<Env<'_>>,
    budget: &mut Budget,
) -> RunResult<(bool, Option<Moment>)> {
    let (Some(row), Some(exits)) = (t.entries.get(entry.index()), t.exits_of(entry)) else {
        return Err(budget.fail_mismatch());
    };
    let reads = state.reads(env, &[], &[]);
    let reads = &reads;
    let mut horizon = None;
    for (offset, exit) in (0u32..).zip(exits) {
        let id = ExitId(row.exits.start.saturating_add(offset));
        let body = Body::Exit(id);
        budget.spend_body(1, body)?;
        let out = crate::eval::evaluate_body(t, exit.condition, reads, body, budget)?;
        horizon = earliest(horizon, out.horizon);
        match out.value {
            Value::Bool(true) => return Ok((true, horizon)),
            Value::Bool(false) => {}
            other => return Err(budget.fail_wrong(body, exit.condition, "boolean", &other)),
        }
    }
    Ok((false, horizon))
}

/// Resolve the requests in order, charging the work of applying each and
/// checking what applying them would leave against the record's limits,
/// starting from `depth` routes presented and the sends in `room`.
/// `carried` is the size of what each request carries. On the server a
/// `go`, or a send of a `client` declaration, told or into a mutation,
/// trips: the one place every effect a step asks for is decided, so the
/// server never presents and never sends where the person is, whatever the
/// record says (section 7). An `answer` is admitted as a reply of `answer`,
/// the answer type of the entry the record started from, is (`admit_reply`),
/// and an action answers once.
#[allow(clippy::too_many_arguments)]
fn prepare(
    t: &Tables,
    requests: Vec<Request>,
    carried: &[u32],
    mut depth: u32,
    room: Room,
    end: usize,
    side: Side,
    answer: Option<TypeId>,
    budget: &mut Budget,
) -> Result<Vec<Ready>, Trip> {
    let server = side == Side::Server;
    let mut answered = false;
    let Room {
        mut sends,
        mut sends_size,
        ..
    } = room;
    let does_not_fit = || trip(end, TripKind::RequestDoesNotFit);
    let mut ready = Vec::with_capacity(requests.len());
    for (offset, request) in requests.into_iter().enumerate() {
        // Applying it is a step, and checking it walks what it carries.
        let walk = carried.get(offset).copied().unwrap_or(0);
        budget.spend(walk.saturating_add(1), end)?;
        ready.push(match request {
            Request::Go { .. } if server => return Err(trip(end, TripKind::NeedsClient)),
            Request::Go { route, replace } => {
                let row = t
                    .routes
                    .get(route.index())
                    .ok_or(trip(end, TripKind::BadIndex { table: "routes" }))?;
                depth = if replace { depth.max(1) } else { depth.saturating_add(1) };
                if depth > MAX_PRESENTED {
                    return Err(trip(end, TripKind::PresentedLimit));
                }
                Ready::Go {
                    route,
                    replace,
                    presentation: row.presentation,
                }
            }
            Request::Back => {
                depth = depth.saturating_sub(1);
                Ready::Back
            }
            Request::Dismiss { reason } => {
                depth = 0;
                Ready::Dismiss { reason }
            }
            Request::Exit => Ready::Exit,
            Request::Answer { .. } if answered => return Err(trip(end, TripKind::RequestNotAllowed)),
            Request::Answer { value } => {
                // Admitted as the reply its caller receives: the values the
                // answer arrives as.
                let answer = answer.ok_or_else(does_not_fit)?;
                let fields = t.answer_parts(answer).and_then(|parts| parts.parts(value.clone())).ok_or_else(does_not_fit)?;
                admit_reply(t, &fields, answer, budget).map_err(|tripped| match tripped.kind {
                    TripKind::BadArguments => does_not_fit(),
                    kind => trip(end, kind),
                })?;
                answered = true;
                Ready::Answer { value, fields }
            }
            Request::Send { send, fields } => {
                let max_val = budget.max_value_size();
                let row = t
                    .externs
                    .get(send.index())
                    .filter(|row| row.answer.is_none() && t.fits_fields_with(&fields, row.params, max_val))
                    .ok_or_else(does_not_fit)?;
                if server && row.place == Place::Client {
                    return Err(trip(end, TripKind::NeedsClient));
                }
                if crate::events::is_empty_customer_unset(t, send, &fields) {
                    continue;
                }
                let size = send_size_with(&fields, max_val).ok_or_else(does_not_fit)?;
                // Measuring it again for the record's total.
                budget.spend(size, end)?;
                sends = sends.saturating_add(1);
                sends_size = sends_size.saturating_add(size);
                if sends > MAX_SENDS || sends_size > MAX_SENDS_SIZE {
                    return Err(trip(end, TripKind::SendLimit));
                }
                Ready::Send { send, fields, size }
            }
            Request::SendInto {
                ext,
                mutation,
                arguments,
            } => {
                let target = t
                    .mutation(mutation)
                    .ok_or(trip(end, TripKind::BadIndex { table: "mutations" }))?;
                let row = t
                    .externs
                    .get(ext.index())
                    .filter(|row| t.sent_answer(ext, mutation).is_some() && t.fits_fields_with(&arguments, row.params, budget.max_value_size()))
                    .ok_or_else(does_not_fit)?;
                if server && row.place == Place::Client {
                    return Err(trip(end, TripKind::NeedsClient));
                }
                Ready::SendInto {
                    ext,
                    mutation,
                    mode: target.mode,
                    place: row.place,
                    arguments,
                }
            }
            Request::Clear { mutation } => {
                if t.mutation(mutation).is_none() {
                    return Err(trip(end, TripKind::BadIndex { table: "mutations" }));
                }
                Ready::Clear { mutation }
            }
            // A `refresh` owes the read a newer answer; the step's look
            // asks, on the side that can.
            Request::Refresh { read } => {
                if t.read(read).is_none() {
                    return Err(trip(end, TripKind::BadIndex { table: "reads" }));
                }
                Ready::Refresh { read }
            }
        });
    }
    Ok(ready)
}

/// The id a send made inside a transaction stands under while what it
/// leaves is read: never one the step gives a send.
const STAND_IN: Id = Id {
    record: RecordId(0),
    generation: 0,
    counter: 0,
};

/// Whether a refresh was owed of a read before one previewed, by the
/// read's position, put back last first.
type ReadUndo = Vec<(usize, bool)>;

/// What the sends into mutations, the `none`s assigned and the refreshes
/// leave, applied in order to `mutations` and `reads`, `out` sends out or
/// waiting before them, so the derives and exit conditions read it; what
/// each replaced is kept in `undo` and `read_undo`. More than `MAX_OUT`
/// sends out or waiting trips; the caller puts everything back.
fn what_if(
    mutations: &mut [MutationRecord],
    reads: &mut [ReadRecord],
    ready: &[Ready],
    mut out: u32,
    end: usize,
    undo: &mut Vec<Undo>,
    read_undo: &mut ReadUndo,
) -> Result<(), Trip> {
    for request in ready {
        let (mutation, send) = match request {
            Ready::SendInto { mutation, ext, mode, .. } => (*mutation, Some((*ext, *mode))),
            Ready::Clear { mutation } => (*mutation, None),
            // A refresh owes the read a newer answer, as the step makes it
            // after the commit (`ReadRecord::refreshed`): `pending` reads
            // true and `failed` false; `current` stays what it was.
            Ready::Refresh { read } => {
                let at = read.index();
                let Some(record) = reads.get_mut(at) else {
                    return Err(trip(end, TripKind::BadIndex { table: "reads" }));
                };
                read_undo.push((at, core::mem::replace(&mut record.refresh, true)));
                continue;
            }
            _ => continue,
        };
        let at = mutation.index();
        let Some(record) = mutations.get_mut(at) else {
            return Err(trip(end, TripKind::BadIndex { table: "mutations" }));
        };
        let before = u32::try_from(record.held()).unwrap_or(u32::MAX);
        match send {
            Some((ext, mode)) => {
                let id = record.makes_now(mode).then_some(STAND_IN);
                record.send(at, mode, ext, id, Vec::new(), Some(undo));
            }
            None => {
                record.clear(at, Some(undo));
                let id = record.next_ready().then_some(STAND_IN);
                record.advance(at, id, Some(undo));
            }
        }
        let after = u32::try_from(record.held()).unwrap_or(u32::MAX);
        out = out.saturating_sub(before).saturating_add(after);
        if out > MAX_OUT {
            return Err(trip(end, TripKind::CallLimit));
        }
    }
    Ok(())
}

/// Put back what the refreshes worked out replaced, last first.
fn restore_reads(reads: &mut [ReadRecord], undo: ReadUndo) {
    for (at, refresh) in undo.into_iter().rev() {
        if let Some(record) = reads.get_mut(at) {
            record.refresh = refresh;
        }
    }
}

/// Run one transaction against `state`, charging `budget`. On a fault the
/// state is unchanged.
pub(crate) fn transact(
    t: &Tables,
    name: PlanName,
    state: &mut State,
    transaction: Transaction,
    budget: &mut Budget,
) -> Result<Committed, Fault> {
    transact_inner(t, name, state, transaction, budget).map_err(|Failed| budget.take_fault())
}

fn transact_inner(
    t: &Tables,
    name: PlanName,
    state: &mut State,
    transaction: Transaction,
    budget: &mut Budget,
) -> RunResult<Committed> {
    if state.plan != name
        || state.slots.len() != t.slots.len()
        || state.derives.len() != t.derives.len()
        || state.slot_measures.len() != t.slots.len()
        || state.derive_measures.len() != t.derives.len()
        || state.derive_marks.len() != t.derives.len()
        || state.derive_seen.len() != t.derives.len()
        || state.stamps.len() != t.derives.len()
        || state.mutations.len() != t.mutations.len()
        || state.reads.len() != t.reads.len()
    {
        return Err(budget.fail_mismatch());
    }
    let Transaction {
        action,
        args,
        depth,
        room,
        entry,
        env,
        side,
        kept,
        saved: saved_in_step,
    } = transaction;
    let body = Body::Action(action);
    let Some(row) = t.actions.get(action.index()) else {
        return Err(budget.fail_body(body, 0, TripKind::BadIndex { table: "actions" }));
    };

    let (args, param_measures) = arguments(t, action, args, budget)?;
    let router = t.router.and_then(|router| state.slots.get(router.slot.index()));
    let params = t.params(action).unwrap_or_default();
    if !crate::router::given_out(t, router, &args, &param_measures, params, budget)
        .map_err(|t| budget.fail_check(body, t))?
    {
        return Err(budget.fail_body(body, 0, TripKind::BadArguments));
    }

    let mut held = HeldStores::new(t, action, depth, room, budget).map_err(|t| budget.fail_check(body, t))?;
    {
        let reads = state.reads(env, &args, &param_measures);
        evaluate(t, row.body, &reads, Some(&mut held), budget).map_err(|t| budget.fail_check(body, t))?;
    }

    let max_val = budget.max_value_size();
    let mut writes = Vec::with_capacity(held.stores.len());
    for Held { at, slot, value, measure } in &mut held.stores {
        let at = *at as usize;
        budget.spend_body_at(measure.size, at, body)?;
        let fits = t.slots.get(slot.index()).is_some_and(|row| t.fits_with(value, row.ty, max_val));
        if !fits || slot.index() >= state.slots.len() {
            return Err(budget.fail_body(body, at, TripKind::DoesNotFit));
        }
        let first = saved_in_step.is_none_or(|saved| !saved.contains_key(slot));
        if first && side == Side::Client && t.slots.get(slot.index()).is_some_and(|row| row.saved) {
            let old_size = state.slot_measures.get(slot.index()).map_or(0, |held| held.size);
            budget.spend_body_at(old_size.saturating_add(1), at, body)?;
        }
        if t.router.is_some_and(|router| router.slot == *slot) {
            let Some(current) = state.slots.get(slot.index()) else {
                return Err(budget.fail_body(body, at, TripKind::DoesNotFit));
            };
            let work = crate::router::count(current).saturating_add(crate::router::count(value));
            budget.spend_body_at(u32::try_from(work).unwrap_or(u32::MAX), at, body)?;
            *value = crate::router::settle(current, core::mem::replace(value, Value::None))
                .map_err(|kind| budget.fail_body(body, at, kind))?;
            if crate::router::count(value) > MAX_PRESENTED as usize {
                return Err(budget.fail_body(body, at, TripKind::PresentedLimit));
            }
            budget.spend_body_at(measure.size, at, body)?;
            if !crate::router::holds(value) {
                return Err(budget.fail_body(body, at, TripKind::DoesNotFit));
            }
            let grew = state.slots.get(slot.index()).is_some_and(|before| crate::router::grew(before, value));
            if side == Side::Server && grew {
                return Err(budget.fail_body(body, at, TripKind::NeedsClient));
            }
        }
        writes.push((*slot, value.clone()));
    }
    if let Some(router) = t.router.map(|router| router.slot) {
        let stored = writes.iter().position(|(slot, _)| *slot == router);
        let next = stored
            .and_then(|at| writes.get(at))
            .map(|(_, value)| value)
            .or_else(|| state.slots.get(router.index()))
            .and_then(crate::router::next_of);
        let mut given = next;
        let mut raised_at = 0;
        for Held { at, slot, value, measure } in &held.stores {
            if kept.binary_search(slot).is_ok() {
                let at = *at as usize;
                budget.spend_body_at(measure.size, at, body)?;
                let ty = t.slots.get(slot.index()).map(|row| row.ty);
                match (ty.and_then(|ty| t.largest_kept_with(value, ty, max_val)), given) {
                    (Some(largest), Some(next)) => {
                        if largest >= next {
                            given = Some(largest.saturating_add(1));
                            raised_at = at;
                        }
                    }
                    _ => return Err(budget.fail_body(body, at, TripKind::DoesNotFit)),
                }
            }
        }
        if let (Some(next), Some(given)) = (next, given) {
            if given > next {
                match stored {
                    Some(at) => {
                        if let Some((_, value)) = writes.get_mut(at) {
                            crate::router::move_next(value, given);
                        }
                        if let Some(held) = held.stores.iter_mut().find(|held| held.slot == router) {
                            crate::router::move_next(&mut held.value, given);
                        }
                    }
                    None => {
                        let (Some(current), Some(measure)) =
                            (state.slots.get(router.index()), state.slot_measures.get(router.index()))
                        else {
                            return Err(budget.fail_body(body, raised_at, TripKind::DoesNotFit));
                        };
                        let mut value = current.clone();
                        crate::router::move_next(&mut value, given);
                        budget.spend_body_at(measure.size, raised_at, body)?;
                        writes.push((router, value.clone()));
                        held.stores.push(Held {
                            at: u32::try_from(raised_at).unwrap_or(u32::MAX),
                            slot: router,
                            value,
                            measure: *measure,
                        });
                    }
                }
            }
        }
    }
    let end = end_of(row.body.len);
    let requests = core::mem::take(&mut held.requests);
    let haptics = core::mem::take(&mut held.haptics);
    let carried = core::mem::take(&mut held.carried);
    if side == Side::Server && !haptics.is_empty() {
        return Err(budget.fail_body(body, end, TripKind::NeedsClient));
    }
    let answer = entry
        .and_then(|entry| t.entries.get(entry.index()))
        .and_then(|row| row.answers)
        .and_then(|answers| answers.answer);
    let ready = prepare(t, requests, &carried, depth, room, end, side, answer, budget)
        .map_err(|t| budget.fail_check(body, t))?;
    let mut undo = Vec::new();
    let mut read_undo = Vec::new();
    if let Err(tripped) = what_if(
        &mut state.mutations,
        &mut state.reads,
        &ready,
        room.out,
        end,
        &mut undo,
        &mut read_undo,
    ) {
        restore(&mut state.mutations, undo);
        restore_reads(&mut state.reads, read_undo);
        return Err(budget.fail_check(body, tripped));
    }
    let mut previous: Vec<(usize, Value, Measure)> = Vec::with_capacity(held.stores.len());
    let mut slot_size = state.slot_size;
    for Held { slot, value, measure, .. } in held.stores {
        let index = slot.index();
        if let (Some(target), Some(target_measure)) = (state.slots.get_mut(index), state.slot_measures.get_mut(index)) {
            let old = core::mem::replace(target, value);
            let old_measure = core::mem::replace(target_measure, measure);
            slot_size = slot_size.saturating_sub(old_measure.size).saturating_add(measure.size);
            previous.push((index, old, old_measure));
        }
    }
    let prev_settled = state.settled_presentations.clone();
    let presented_pruned = t
        .router
        .is_some_and(|router| state.prune_settled_presentations(router.slot));
    let result = if slot_size > MAX_STATE_SIZE {
        Err(budget.fail_body(body, end_of(row.body.len), TripKind::StateLimit))
    } else {
        recompute(t, state, Total(slot_size), env, env.is_some(), budget)
    };
    let asked_exit = ready.iter().any(|request| matches!(request, Ready::Exit));
    let result = result.and_then(|derived| {
        let old = state.swap_derived(derived);
        let holds = match entry {
            Some(entry) if !asked_exit => exit_holds(t, state, entry, env, budget),
            _ => Ok((false, None)),
        };
        if holds.is_err() {
            state.swap_derived(old);
        }
        holds
    });
    restore(&mut state.mutations, undo);
    restore_reads(&mut state.reads, read_undo);
    match result {
        Ok((holds, _)) => {
            state.slot_size = slot_size;
            let (saved_before, before_writes) = if side == Side::Client && t.has_web_surface() {
                let mut saved_before = Vec::new();
                let mut before_writes = Vec::with_capacity(previous.len());
                for (index, old, old_measure) in previous {
                    let slot = SlotId(u32::try_from(index).unwrap_or(u32::MAX));
                    if t.slots.get(index).is_some_and(|row| row.saved) {
                        saved_before.push((slot, old.clone()));
                    }
                    before_writes.push((slot, old, old_measure));
                }
                (saved_before, before_writes)
            } else if side == Side::Client {
                let saved_before = previous
                    .into_iter()
                    .filter_map(|(index, old, _)| {
                        t.slots
                            .get(index)
                            .filter(|row| row.saved)
                            .map(|_| (SlotId(u32::try_from(index).unwrap_or(u32::MAX)), old))
                    })
                    .collect();
                (saved_before, Vec::new())
            } else {
                (Vec::new(), Vec::new())
            };
            Ok(Committed {
                writes,
                saved_before,
                before_writes,
                prev_settled,
                presented_pruned,
                ready,
                haptics,
                exits: asked_exit || holds,
            })
        }
        Err(failed) => {
            state.settled_presentations = prev_settled;
            for (index, old, old_measure) in previous.into_iter().rev() {
                if let (Some(target), Some(target_measure)) =
                    (state.slots.get_mut(index), state.slot_measures.get_mut(index))
                {
                    *target = old;
                    *target_measure = old_measure;
                }
            }
            Err(failed)
        }
    }
}
