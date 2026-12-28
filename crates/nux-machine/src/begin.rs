//! Starting a record and goals (section 6): `begin` decides whether a
//! trigger starts a record of an entry, and `goal` says which open goal
//! windows are met or have closed. Both are pure, the same code on either
//! side, read no clock but the `now` they are handed, and cannot panic.
//!
//! **Budgets.** What the host hands in is checked first, under budgets of
//! its own sized to what it can be: the counts by their structure
//! (`counts_hold`, bounded by the plan), what is known under a saved
//! record's loading budget, the fields as a `start`'s are. Then each piece
//! of the plan's code runs under its own fresh step budget, the `if` once
//! and each goal window's condition once, so how large valid counts are or
//! how many windows are open never leaves another condition short.
//! `load_plan` reads every `if` and every goal condition once with what a
//! new record knows, and refuses a plan whose code trips there. A condition
//! that trips anyway at run time (on other values) is a fault: `begin`
//! declines (`IfTrips`), and `goal` returns the fault and changes nothing,
//! never part of a pass.
//!
//! **`begin`, in section 6's order.** The counts load and name the entry.
//! The trigger is the entry's `on`, and this side is the one that starts
//! it. What the host hands in is measured before it is read: what it knows
//! (`Known::holds`, every moment at or before `now`), the answers it
//! already holds for reads (`Held::holds`) and the fields (the entry's
//! action takes them, as a `start` carries them). The `if` is true,
//! read with what this side knows and no record. The frequency allows it:
//! `once`, never started; `every d`, `now` at or past the last start plus
//! `d`. No record of any entry of the program is open (provisional choice
//! 4: one record of a program at a time), whichever entry started it. For
//! an entry whose `do` needs a client and has no `within`, `here` is true
//! and then `clear` is (the same "needs a client" as run or owe:
//! `actions.home` is client). Last, the counts have room for one more start
//! and for the entry's goal windows. Only then is there a `start`, with the
//! counts after it: the entry open, nothing counted, since a start is
//! counted when the host takes its `started` note (`noted`); otherwise the
//! reason, and no counts, so a declined trigger counts nothing.
//!
//! **At rest.** What a side knows changed with no record open: the host
//! asks [`begin_at_rest`], with its own task marks ([`Marks`]) beside the
//! counts, and it picks the side's `on rest` entry itself. The counts and
//! marks load, the side has such an entry, what is known holds; a join is
//! asked as for any start; no record is open. It makes a fresh record and
//! reads the `when` of every task that starts through an entry of this
//! side, with every slot at its starting value. A task rises when its
//! `when` holds and its mark is false. Among the risen, in task row order,
//! it starts through the first whose entry's limit allows a start
//! (`once`: that entry never started): a `start` with no fields of that
//! entry, the counts with it open, and the marks after. Every judged mark
//! is set to what was read, but a risen task of its own `once` entry that
//! did not start this record and whose entry still allows a start keeps
//! its mark false, so it starts its own record the next time. When none
//! rises it declines `Rest`; when some rose and no entry allows a start,
//! the first such entry's limit (`Once`); either way the host keeps the
//! marks `rested` gives, so a `when` that went false can rise again, and a
//! spent `once` task does not ask again until it has. A `when` that trips
//! declines `Unmade`. `begin` offered `Trigger::Rest` declines
//! `NotItsTrigger`: a start at rest is `begin_at_rest`'s.
//!
//! **A start is one call.** `begin` that starts something makes the record
//! the `start` is for, with what the host knows at `now` and the answers it
//! holds for reads, which the record starts with (`Record::make`),
//! and returns it with the counts after and the `start` event, all
//! together: no host holds counts that say a record started without the
//! record. When the record cannot be made because its derives trip on what
//! the host knows, that is the record's first fault (section 15: the record
//! ends with the fault as its reason), and `begin` returns the record
//! already ended in it, with that step's effects (`started`, `ended`,
//! `end`), and counts that saw it start and end: the start is counted here,
//! the one start `begin` counts itself, so a `once` entry is spent as for
//! any record that faults in its first step, and no record is left open to
//! block the program. The host persists the
//! record and the counts together, and delivers the `start` only to a
//! record that has not ended. A record that cannot be made at all (its
//! slots' starting values trip, which `load_plan` refuses) starts nothing
//! (`Unmade`).
//!
//! **Where the documents are silent, decided here (and in the model).**
//!
//! - A goal window is open at moments before its close (the moment it
//!   opened plus its window, `counts::closes`). At its close or later it has
//!   closed and its condition is not read, as "at or past the deadline"
//!   reads in run or owe.
//! - A window met is counted and stays until its close, when it is reported
//!   closed with whether it was counted; a counted window is never met
//!   again.
//! - A condition that trips, or gives other than a boolean, is a fault: an
//!   `if` that does declines (`IfTrips`); a goal's makes `goal` return
//!   `GoalFault::Trips` for the first such window, in order, with nothing
//!   changed, and no next moment (the host asks again when what is known
//!   changes).
//! - Counts or what is known that do not hold start nothing (`Counts`,
//!   `Known`) and make `goal` return that fault.
//!
//! **A join (section 6).** The host also tells `begin` what it was offered:
//! the server's record of this Experience as a copy, and whether this
//! client already ended that Client Experience ([`Offered`]). When the
//! copy's entry is this entry and this client has not ended it, a trigger
//! that passes the checks through the `if` joins: `Once`, `TooSoon` and
//! `Open` are not asked (the counts say this entry started, and that is the
//! record joined), `NotHere` and `NotClear` still are. The joined record is
//! the copy with the owed entry's values replaced by this trigger's fields,
//! its event an `arrive` at the copy's generation carrying the saved values
//! given beside the copy, and the counts as they were. A different entry, a
//! Client Experience this client ended, or no offer: today's answers.

use primer_plan::{Code, EntryId, EntrySurface, Frequency, On, Place, Plan, RowId, Tables, TaskId, TypeId, TypeKind, Value};

use crate::counts::{Counts, EntryCounts, Marks, counted, counts_hold, marks_hold, opened, room_for_start};
use crate::effect::Effect;
use crate::fault::FaultCode;
use crate::record::{Record, RecordId};
use crate::state::Held;
use crate::step::{items_carried, start_faulted};
use crate::tasks::{judged_at_rest, own_row};
use crate::eval::{Budget, Env, Reads, Trip, World, evaluate};
use crate::event::{Event, EventKind, GivenValue, Moment, Side};
use crate::known::{Known, ResourceState};
use crate::transaction::admit;

/// A trigger as it arrives: an event by name with its fields, a boolean
/// host fact with the value it has just changed to, or an API request with
/// its fields. The host offers a fact only when its value changed: one that
/// was already true does not become true again.
#[derive(Clone, Debug, PartialEq)]
pub enum Trigger {
    Event { name: String, fields: Vec<Value> },
    Fact { fact: primer_plan::FactId, value: bool },
    Api { fields: Vec<Value> },
    /// What this side knows changed with no record open: whether a task
    /// that starts through an `on rest` entry of this side has a `when`
    /// that rose. It carries no fields, and is [`begin_at_rest`]'s, which
    /// takes the host's marks and picks the entry.
    Rest,
}

impl Trigger {
    /// The event `name` as one entry row is offered it: the row's action's
    /// parameters, in order, each given the event's value at the same place
    /// in its declaration (`value_at`, asked with the place and the
    /// parameter's type), an optional one not given `none`. It stops at the
    /// first that is not optional and not given, so `begin` declines the
    /// start (`Declined::Fields`). An action takes the event's first values,
    /// as many as it has parameters, and an `entry`'s takes none, so each
    /// row hearing one event is given its own fields. Every host that starts
    /// on an event builds each row's trigger with this.
    pub fn heard(t: &Tables, entry: EntryId, name: &str, mut value_at: impl FnMut(usize, TypeId) -> Option<Value>) -> Trigger {
        let params = t.entries.get(entry.index()).and_then(|row| t.params(row.action)).unwrap_or_default();
        let mut fields = Vec::with_capacity(params.len());
        for (at, param) in params.iter().enumerate() {
            match value_at(at, param.ty) {
                Some(value) => fields.push(value),
                None if matches!(t.type_kind(param.ty), Some(TypeKind::Optional(_))) => fields.push(Value::None),
                None => break,
            }
        }
        Trigger::Event { name: name.to_owned(), fields }
    }

    /// The fields it carries: the arguments of the entry's `do`.
    pub fn fields(&self) -> &[Value] {
        match self {
            Trigger::Event { fields, .. } | Trigger::Api { fields } => fields,
            Trigger::Fact { .. } | Trigger::Rest => &[],
        }
    }
}

/// Why `begin` started nothing, in the order it asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Declined {
    /// The counts (or, at rest, the marks) do not load against the plan,
    /// or name no such entry.
    Counts,
    /// The trigger is not the entry's `on`.
    NotItsTrigger,
    /// The other side starts this entry.
    OtherSide,
    /// What the host knows does not hold at `now`, or what it holds for
    /// reads is not well formed: a read the plan does not have, one read
    /// twice, or a value past the size rule ([`Held`]); or, for a join,
    /// what it holds of its own carries its `arrive` past `MAX_EVENT_SIZE`.
    /// The values given beside the copy ([`Offered::given`]) never decline
    /// it: the `arrive` holds those that do not fit.
    Known,
    /// The fields are not the ones the entry's action takes.
    Fields,
    /// The `if` is false.
    If,
    /// The `if` tripped, or gave other than a boolean.
    IfTrips,
    /// A `once` entry has started before; at rest, every task that rose
    /// starts through such an entry.
    Once,
    /// An `every` entry started too recently.
    TooSoon,
    /// A record of an entry of the program is open.
    Open,
    /// It needs a client and has no `within`, and `here` is not true.
    NotHere,
    /// It needs a client and has no `within`, and `clear` is not true.
    NotClear,
    /// The counts have no room for another start or its goal windows.
    Full,
    /// The record cannot be made at all: its slots' starting values trip,
    /// which `load_plan` refuses; or, at rest, a task's `when` trips on it.
    Unmade,
    /// At rest, no task that starts through an `on rest` entry of this
    /// side has a `when` that holds and did not when last judged. The host
    /// keeps the marks `rested` gives.
    Rest,
}

impl Declined {
    pub fn name(self) -> &'static str {
        match self {
            Declined::Counts => "counts",
            Declined::NotItsTrigger => "not_its_trigger",
            Declined::OtherSide => "other_side",
            Declined::Known => "known",
            Declined::Fields => "fields",
            Declined::If => "if",
            Declined::IfTrips => "if_trips",
            Declined::Once => "once",
            Declined::TooSoon => "too_soon",
            Declined::Open => "open",
            Declined::NotHere => "not_here",
            Declined::NotClear => "not_clear",
            Declined::Full => "full",
            Declined::Unmade => "unmade",
            Declined::Rest => "rest",
        }
    }
}

/// A start, all of it at once: the `start` event for the new record
/// (generation 0), the record it is for, the counts once it is counted, and
/// the effects of a start that faulted. With no effects the record has not
/// started and takes `event` next; with them it has already ended in its
/// fault, the counts saw it start and end, and `event` is not delivered.
/// A join (`joined`) is the offered copy with this trigger's fields owed,
/// its event an `arrive` at the copy's generation, the counts unchanged and
/// no effects.
#[derive(Clone, Debug, PartialEq)]
pub struct Begun {
    pub event: Event,
    pub record: Record,
    pub counts: Counts,
    pub effects: Vec<Effect>,
    pub joined: bool,
}

/// What a client's host was offered of this Experience (section 6's join):
/// a copy of the server's record, whether this client already ended that
/// Client Experience, and the saved values given beside the copy, each
/// with the moment it changed, which a join's `arrive` carries.
#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    pub record: Record,
    pub ended_here: bool,
    pub given: Vec<GivenValue>,
}

fn place(side: Side) -> Place {
    match side {
        Side::Client => Place::Client,
        Side::Server => Place::Server,
    }
}

/// Whether the trigger is `on`. Comparing an event's name costs its length.
fn is_on(t: &Tables, on: On, trigger: &Trigger, budget: &mut Budget) -> bool {
    match (on, trigger) {
        (On::Event(name), Trigger::Event { name: arrived, .. }) => {
            let Some(expected) = t.string(name) else {
                return false;
            };
            if expected.len() != arrived.len() {
                return false;
            }
            let cost = u32::try_from(expected.len()).unwrap_or(u32::MAX);
            budget.take_steps(cost) && expected == arrived
        }
        (On::Becomes(fact), Trigger::Fact { fact: arrived, value: true })
        | (On::BecomesNot(fact), Trigger::Fact { fact: arrived, value: false }) => fact == *arrived,
        (On::Api, Trigger::Api { .. }) => true,
        _ => false,
    }
}

/// A condition read with no record: `now` and what is known, no state, no
/// stamps, under a fresh step budget of its own. Its answer and the moment
/// it changes by time alone, or `None` when it trips or gives other than a
/// boolean.
pub(crate) fn outside(t: &Tables, code: Code, known: &Known, now: Moment) -> Option<(bool, Option<Moment>)> {
    outside_within(t, code, known, now, &mut Budget::new()).ok().flatten()
}

/// `outside` on a budget it is handed: the trip when it trips, `None` when
/// it gives other than a boolean.
pub(crate) fn outside_within(
    t: &Tables,
    code: Code,
    known: &Known,
    now: Moment,
    budget: &mut Budget,
) -> Result<Option<(bool, Option<Moment>)>, Trip> {
    let reads = Reads {
        slots: &[],
        slot_measures: &[],
        derives: &[],
        derive_measures: &[],
        derive_marks: &[],
        derive_seen: &[],
        params: &[],
        param_measures: &[],
        mutations: &[],
        reads: &[],
        asking: &[],
        asking_seen: &[],
        derives_not_known: &[],
        reads_not_known: &[],
        own: &[],
        props: &[],
        world: Some(World {
            env: Env { now, known },
            stamps: &[],
        }),
        environment: None,
        settled_presentations: &[],
        query_mask: crate::eval::QueryMask::NONE,
    };
    let out = evaluate(t, code, &reads, None, budget)?;
    Ok(match out.value {
        Value::Bool(answer) => Some((answer, out.horizon)),
        _ => None,
    })
}

/// What the host hands in for a start, checked before it is read: what it
/// knows holds at `now` (`Known::holds`) and what it holds for reads is
/// well formed (`Held::holds`), both on `budget`; otherwise `Known`. Then
/// what it knows as the record starts on `side`: on the server what only
/// her device knows is open from the record's start, as the server's side
/// of an `arrive` leaves it, whatever its host handed in; the rest is the
/// host's. The one path `begin` and `begin_at_rest` check it by before
/// either makes a record (`Record::make`).
fn handed(t: &Tables, known: &Known, held: &Held, side: Side, now: Moment, budget: &mut Budget) -> Result<Known, Declined> {
    if known.holds(t, Some(now), budget).is_none() || !held.holds(t, budget) {
        return Err(Declined::Known);
    }
    Ok(known.as_started_on(t, side))
}

/// Whether `platform` names a native mobile client (`"ios"` or `"android"`).
pub fn is_native_platform(platform: &str) -> bool {
    platform.eq_ignore_ascii_case("ios") || platform.eq_ignore_ascii_case("android")
}

/// Reads `device.platform` from `known` when the plan declares a `device`
/// resource whose ready record holds a text `platform` field.
fn known_platform<'a>(t: &Tables, known: &'a Known) -> Option<&'a str> {
    let (idx, row) = t
        .resources
        .iter()
        .enumerate()
        .find(|(_, r)| t.string(r.name) == Some("device"))?;
    let ResourceState::Ready(Value::Record(fields)) = &known.resources.get(idx)?.state else {
        return None;
    };
    let field_rows = t.fields_of(row.ty)?;
    let pos = field_rows
        .iter()
        .position(|f| t.string(f.name) == Some("platform"))?;
    match fields.get(pos) {
        Some(Value::Text(platform)) => Some(platform.as_str()),
        _ => None,
    }
}

/// Section 6's `begin` for one entry: a `start`, the record `id` it is for
/// and the counts after it, a join of what was offered (`out`), or why it
/// started nothing. The rest trigger is [`begin_at_rest`]'s: here it
/// declines `NotItsTrigger`. `held` is what the host already holds for
/// reads of the root, which the record starts with (`Record::make`); a
/// join makes no record and takes none.
#[allow(clippy::too_many_arguments)]
pub fn begin(
    plan: &Plan,
    counts: &Counts,
    known: &Known,
    held: &Held,
    entry: EntryId,
    trigger: &Trigger,
    side: Side,
    now: Moment,
    id: RecordId,
    out: Option<&Offered>,
) -> Result<Begun, Declined> {
    begin_on_platform(plan, counts, known, held, entry, trigger, side, now, id, out, None)
}

/// Like [`begin`], with an optional client `platform` (`"ios"`, `"android"`,
/// `"web"`, or `""`) so native mobile hosts decline `event web` entries
/// (`EntrySurface::Web`) with [`Declined::OtherSide`].
#[allow(clippy::too_many_arguments)]
pub fn begin_on_platform(
    plan: &Plan,
    counts: &Counts,
    known: &Known,
    held: &Held,
    entry: EntryId,
    trigger: &Trigger,
    side: Side,
    now: Moment,
    id: RecordId,
    out: Option<&Offered>,
    platform: Option<&str>,
) -> Result<Begun, Declined> {
    let t = plan.tables();
    if !counts_hold(plan, counts) {
        return Err(Declined::Counts);
    }
    let (Some(row), Some(kept)) = (t.entries.get(entry.index()), counts.entries.get(entry.index())) else {
        return Err(Declined::Counts);
    };
    // What the host hands in, under the budget a saved record's loading has
    // for what it knows and a `start`'s fields.
    let mut budget = Budget::for_load_with_limits(plan.limits());
    if !is_on(t, row.on, trigger, &mut budget) {
        return Err(Declined::NotItsTrigger);
    }
    if row.starts != place(side) {
        return Err(Declined::OtherSide);
    }
    if row.entry_surface == EntrySurface::Web {
        let detected = platform.filter(|p| !p.is_empty()).or_else(|| known_platform(t, known));
        if side == Side::Client && detected.is_some_and(is_native_platform) {
            return Err(Declined::OtherSide);
        }
    }
    let known = &handed(t, known, held, side, now, &mut budget)?;
    let params = t.params(row.action).ok_or(Declined::Fields)?;
    admit(t, trigger.fields(), params, &mut budget).map_err(|_| Declined::Fields)?;
    // Working choice 6: a join reads the `if` too, with what this client
    // knows. Moving the join above this line is the one change that would
    // let a join skip it.
    if let Some(code) = row.if_ {
        match outside(t, code, known, now) {
            Some((true, _)) => {}
            Some((false, _)) => return Err(Declined::If),
            None => return Err(Declined::IfTrips),
        }
    }
    let needs_client = t.actions.get(row.action.index()).is_some_and(primer_plan::ActionRow::needs_client);
    if let Some(offered) = out.filter(|offered| {
        offered.record.plan() == plan.name() && offered.record.entry() == Some(entry) && !offered.ended_here
    }) {
        return join(plan, counts, known, row, needs_client, trigger, side, now, offered);
    }
    limit(row.frequency, kept, now)?;
    if counts.any_open() {
        return Err(Declined::Open);
    }
    here_and_clear(known, needs_client, row.within.is_some())?;
    // The same bounds loading checks: no other record is open, so no other
    // entry keeps room for `after shown` windows.
    if !room_for_start(kept) {
        return Err(Declined::Full);
    }
    let event = Event {
        now,
        side,
        plan: plan.name(),
        generation: 0,
        kind: EventKind::Start {
            entry,
            fields: trigger.fields().to_vec(),
        },
    };
    let after = opened(counts, entry, now);
    match Record::make(plan, id, known, held, now) {
        Ok(record) => Ok(Begun {
            event,
            record,
            counts: after,
            effects: Vec::new(),
            joined: false,
        }),
        // What is known and held was checked above as `make` checks it, so
        // the only fault left is a trip working the record out.
        Err(fault) if fault.code == FaultCode::ActionCheck => {
            let shell = Record::unmade(plan, id, known, held, now).map_err(|_| Declined::Unmade)?;
            let (record, effects) = start_faulted(plan, shell, entry, side, now, fault.code);
            // The one start `begin` counts itself: its `started` and
            // `ended` notes are among these effects, taken in here.
            let mut after = counted(plan, &after, entry, now).ok_or(Declined::Full)?;
            if let Some(e) = after.entries.get_mut(entry.index()) {
                e.open = false;
                e.said = false;
            }
            Ok(Begun {
                event,
                record,
                counts: after,
                effects,
                joined: false,
            })
        }
        Err(_) => Err(Declined::Unmade),
    }
}

/// Whether an entry's frequency allows a start, by its counts at `now`:
/// `once`, never started; `every d`, `now` at or past the last start plus
/// `d`.
fn limit(frequency: Frequency, held: &EntryCounts, now: Moment) -> Result<(), Declined> {
    match frequency {
        Frequency::Always => Ok(()),
        Frequency::Once if held.starts != 0 => Err(Declined::Once),
        Frequency::Once => Ok(()),
        Frequency::Every(ms) if held.last_start.is_some_and(|last| now < last.after(ms)) => Err(Declined::TooSoon),
        Frequency::Every(_) => Ok(()),
    }
}

/// Whether `entry` is an `on rest` entry `side` starts.
fn rests_on(t: &Tables, entry: EntryId, side: Side) -> bool {
    t.entries
        .get(entry.index())
        .is_some_and(|row| matches!(row.on, On::Rest(_)) && row.starts == place(side))
}

/// Section 6's `begin` at rest, with the host's own task marks: what is
/// known changed on `side` with no record open, and the side's `on rest`
/// entry is picked here ([`pick`]). A `start` of the picked entry, its
/// record and the counts after it, with the marks the host keeps; a join
/// of what was offered, with the marks as they were; otherwise why it
/// started nothing, and on `Rest`, `Once` or `TooSoon` the host keeps what
/// [`rested`] gives. `held` is as for [`begin`]: the record a start at rest
/// makes starts with it, and its tasks' `when`s are judged on it.
#[allow(clippy::too_many_arguments)]
pub fn begin_at_rest(
    plan: &Plan,
    counts: &Counts,
    marks: &Marks,
    known: &Known,
    held: &Held,
    side: Side,
    now: Moment,
    id: RecordId,
    out: Option<&Offered>,
) -> Result<(Begun, Marks), Declined> {
    begin_at_rest_with_gate(plan, counts, marks, known, held, side, now, id, out, None)
}

/// Like [`begin_at_rest`], filtering candidate tasks through an optional
/// [`crate::CapabilityGate`] so unavailable tasks neither start nor advance
/// their host marks while eligible sibling tasks still start cleanly.
#[allow(clippy::too_many_arguments)]
pub fn begin_at_rest_with_gate(
    plan: &Plan,
    counts: &Counts,
    marks: &Marks,
    known: &Known,
    held: &Held,
    side: Side,
    now: Moment,
    id: RecordId,
    out: Option<&Offered>,
    gate: Option<&crate::CapabilityGate>,
) -> Result<(Begun, Marks), Declined> {
    let t = plan.tables();
    if !counts_hold(plan, counts) || !marks_hold(plan, marks) {
        return Err(Declined::Counts);
    }
    if !t.entries.iter().enumerate().any(|(row, _)| rests_on(t, EntryId(u32::try_from(row).unwrap_or(u32::MAX)), side)) {
        return Err(Declined::NotItsTrigger);
    }
    let known = &handed(t, known, held, side, now, &mut Budget::for_load_with_limits(plan.limits()))?;
    // A join of the side's record at rest, whichever of its `on rest`
    // entries started it.
    if let Some((row, offered)) = out
        .filter(|offered| offered.record.plan() == plan.name() && !offered.ended_here)
        .and_then(|offered| {
            let entry = offered.record.entry().filter(|entry| rests_on(t, *entry, side))?;
            Some((t.entries.get(entry.index())?, offered))
        })
    {
        let needs_client = t.actions.get(row.action.index()).is_some_and(primer_plan::ActionRow::needs_client);
        let begun = join(plan, counts, known, row, needs_client, &Trigger::Rest, side, now, offered)?;
        return Ok((begun, marks.clone()));
    }
    if counts.any_open() {
        return Err(Declined::Open);
    }
    let record = Record::make(plan, id, known, held, now).map_err(|_| Declined::Unmade)?;
    let judged = judged(plan, &record, side, now).ok_or(Declined::Unmade)?;
    let (picked, after) = pick(t, counts, marks, &judged, now, gate);
    let entry = picked?;
    let (Some(_row), Some(kept)) = (t.entries.get(entry.index()), counts.entries.get(entry.index())) else {
        return Err(Declined::Counts);
    };
    if !room_for_start(kept) {
        return Err(Declined::Full);
    }
    let event = Event {
        now,
        side,
        plan: plan.name(),
        generation: 0,
        kind: EventKind::Start { entry, fields: Vec::new() },
    };
    let begun = Begun {
        event,
        record,
        counts: opened(counts, entry, now),
        effects: Vec::new(),
        joined: false,
    };
    Ok((begun, after))
}

/// Every task that starts through an `on rest` entry of `side`, its `when`
/// read on a record made with what this side knows at `now`, with every
/// slot at its starting value: whether it holds, and `None` for every
/// other task. `None` when a `when` trips.
fn judged(plan: &Plan, record: &Record, side: Side, now: Moment) -> Option<Vec<Option<bool>>> {
    let env = Env {
        now,
        known: &record.known,
    };
    let reads = record.state.reads(Some(env), &[], &[]);
    judged_at_rest(plan.tables(), &reads, place(side), &mut Budget::for_limits(plan.limits())).ok()
}

/// The entry a judging at rest starts through, and the marks after it.
/// Among the tasks that rose (`when` holds, mark false), in task row
/// order, the first whose entry's limit allows a start
/// ([`limit`]); none rose, `Rest`; some rose and no entry allows one, the
/// first such entry's reason. Every judged mark is set to what was read,
/// but a risen task of its own `once` entry that is not the one picked and
/// whose entry still allows a start keeps its mark false, so it starts its
/// own record the next time the host is at rest.
///
/// Working choice (a) lives here, and only here: a `once` task and another
/// task rising together give one record after the other, in task row
/// order. Changing it changes this function, never the plan format.
fn pick(
    t: &Tables,
    counts: &Counts,
    marks: &Marks,
    judged: &[Option<bool>],
    now: Moment,
    gate: Option<&crate::CapabilityGate>,
) -> (Result<EntryId, Declined>, Marks) {
    let allows = |entry: EntryId| match (t.entries.get(entry.index()), counts.entries.get(entry.index())) {
        (Some(row), Some(held)) => limit(row.frequency, held, now),
        _ => Err(Declined::Counts),
    };
    let gate_allows = |index: usize| {
        gate.is_none_or(|g| {
            let task = TaskId(u32::try_from(index).unwrap_or(u32::MAX));
            g.task_can_arm(task)
        })
    };
    let risen = |index: usize| {
        gate_allows(index)
            && judged.get(index).copied().flatten() == Some(true)
            && !marks.held.get(index).copied().unwrap_or(true)
    };
    let mut picked: Result<EntryId, Declined> = Err(Declined::Rest);
    let mut why = None;
    for (index, row) in t.tasks.iter().enumerate() {
        let Some(entry) = row.starts.filter(|_| risen(index)) else {
            continue;
        };
        match allows(entry) {
            Ok(()) => {
                picked = Ok(entry);
                break;
            }
            Err(reason) => {
                why.get_or_insert(reason);
            }
        }
    }
    if let (Err(_), Some(reason)) = (&picked, why) {
        picked = Err(reason);
    }
    let mut after = marks.clone();
    for (index, (mark, holds)) in after.held.iter_mut().zip(judged).enumerate() {
        let Some(holds) = *holds else {
            continue;
        };
        if !gate_allows(index) {
            continue;
        }
        let task = TaskId(u32::try_from(index).unwrap_or(u32::MAX));
        let waits = risen(index)
            && t.tasks
                .get(index)
                .and_then(|row| own_row(t, task, row))
                .is_some_and(|own| picked.as_ref().ok() != Some(&own) && allows(own).is_ok());
        *mark = holds && !waits;
    }
    (picked, after)
}

/// The host's marks after the tasks that start through an `on rest` entry
/// of `side` were judged at rest and started nothing (`begin_at_rest`
/// declined `Rest`, `Once` or `TooSoon`): each judged mark set to what its
/// `when` read, so one that went false can rise again. The counts are
/// read, not changed. `None` when nothing changed, the counts or the marks
/// do not load, the counts say a record is open, what is known does not
/// hold at `now`, what is held is not well formed, the record cannot be
/// made, or a `when` trips. `held` is what the host handed the
/// `begin_at_rest` that declined, so the marks are what that judging read.
pub fn rested(plan: &Plan, counts: &Counts, marks: &Marks, known: &Known, held: &Held, side: Side, now: Moment) -> Option<Marks> {
    rested_with_gate(plan, counts, marks, known, held, side, now, None)
}

/// Like [`rested`], preserving marks for tasks currently blocked by `gate`.
#[allow(clippy::too_many_arguments)]
pub fn rested_with_gate(
    plan: &Plan,
    counts: &Counts,
    marks: &Marks,
    known: &Known,
    held: &Held,
    side: Side,
    now: Moment,
    gate: Option<&crate::CapabilityGate>,
) -> Option<Marks> {
    let t = plan.tables();
    if !counts_hold(plan, counts) || !marks_hold(plan, marks) || counts.any_open() {
        return None;
    }
    known.holds(t, Some(now), &mut Budget::for_load_with_limits(plan.limits()))?;
    let record = Record::make(plan, RecordId(0), known, held, now).ok()?;
    let judged = judged(plan, &record, side, now)?;
    let mut after = marks.clone();
    for (index, (mark, holds)) in after.held.iter_mut().zip(judged).enumerate() {
        let Some(holds) = holds else {
            continue;
        };
        let task = TaskId(u32::try_from(index).unwrap_or(u32::MAX));
        if gate.is_some_and(|g| !g.task_can_arm(task)) {
            continue;
        }
        *mark = holds;
    }
    (after != *marks).then_some(after)
}

/// For an entry whose `do` needs a client and has no `within`: `here` is
/// true and then `clear` is.
fn here_and_clear(known: &Known, needs_client: bool, within: bool) -> Result<(), Declined> {
    if needs_client && !within {
        if known.here.value != Value::Bool(true) {
            return Err(Declined::NotHere);
        }
        if known.clear.value != Value::Bool(true) {
            return Err(Declined::NotClear);
        }
    }
    Ok(())
}

/// A join: the offered copy, its owed entry's values this trigger's fields,
/// its event an `arrive` at the copy's generation carrying what this host
/// holds of its own (`holders_items` over `known`) and the values given
/// beside the copy (`Offered::given`), the counts unchanged.
/// `here` and `clear` are asked as for a start. The event's items are
/// measured before anything takes them (`step::items_carried`), and items
/// past `MAX_EVENT_SIZE` decline the join `Known`, as the `arrive`'s step 1
/// would refuse them. The values given never decline it: the `arrive` lays
/// those that fit and holds the rest (`step::given_kept`). The copy's `do` is
/// owed only while nothing has run it on the server's record; a copy that
/// owes no entry still joins, with nothing of the trigger's to hold.
#[allow(clippy::too_many_arguments)]
fn join(
    plan: &Plan,
    counts: &Counts,
    known: &Known,
    row: &primer_plan::EntryRow,
    needs_client: bool,
    trigger: &Trigger,
    side: Side,
    now: Moment,
    offered: &Offered,
) -> Result<Begun, Declined> {
    here_and_clear(known, needs_client, row.within.is_some())?;
    let items = crate::known::holders_items(plan.tables(), known);
    let mut budget = Budget::for_limits(plan.limits());
    items_carried(&items, 0, &mut budget).ok_or(Declined::Known)?;
    let mut record = offered.record.clone();
    if let Some(owed) = record.owed.entry.as_mut() {
        owed.args = trigger.fields().to_vec();
    }
    let event = Event {
        now,
        side,
        plan: plan.name(),
        generation: record.generation(),
        kind: EventKind::Arrive {
            items,
            given: offered.given.clone(),
        },
    };
    Ok(Begun {
        event,
        record,
        counts: counts.clone(),
        effects: Vec::new(),
        joined: true,
    })
}

/// The next moment an entry fact this side is responsible for can change by
/// time alone (section 6's second alarm). In this slice every entry's `on`
/// names a fact the host hands in, and the host works out when a fact over
/// history next changes (section 4, "Worked out from history"), so the
/// machine works out none and this is `None`. What would feed it: an `on
/// becomes` over a fact the machine works out from `now` and a stored
/// moment (`away >= 30d`), whose comparison gives the moment it flips, as a
/// derive's horizon does.
pub fn entry_facts_change(_plan: &Plan, _known: &Known, _side: Side, _now: Moment) -> Option<Moment> {
    None
}
