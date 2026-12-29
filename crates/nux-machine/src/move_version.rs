//! Live version moves for records (`F7`, BUILD-36).
//!
//! When a new published version of an Experience ships, a record that has not
//! ended and has no Client Experience open on any device (`can_move`) moves to
//! the new plan:
//!
//! - Root state slots are matched by name, never by position. Values are
//!   adapted recursively against the new slot's type (`adapt_value`): shape
//!   fields are matched by name (removed fields are cut into `set_aside`,
//!   newly added `option<T>` fields fill with `Value::None`, a newly added
//!   required field or incompatible type drops the slot to its starting value
//!   and records `SlotUnfit`), enum cases are matched by case name, and
//!   optionals/lists/maps adapt item-by-item.
//! - Tasks are matched by name, preserving `armed` and `fired` (`Spent` stays
//!   `Spent` across a move) and recomputing `due` and `wake` against the new
//!   plan's schedule. Removed non-idle or fired tasks are recorded as
//!   `TaskRemoved`.
//! - Owed actions are matched by entry identity and adapted to the new entry's
//!   parameters; an owed entry that no longer exists, no longer needs a client,
//!   or whose arguments no longer fit is recorded as `OwedDropped`.
//! - `id`, `counter`, `first_shown`, `known`, `sends`, and `held_exposures`
//!   carry across; `generation` increments by 1; `version` updates to the new
//!   plan's header version; `given` clears to `false`; derives recompute on
//!   the new plan.

use primer_plan::limits::{MAX_GENERATION, MAX_KNOWN_SIZE, MAX_OUT, MAX_SENDS, MAX_SENDS_SIZE, MAX_STATE_SIZE, MAX_VALUE_SIZE};
use primer_plan::{
    EntryId, ExternId, FactId, Measure, On, Plan, ReadId, ResourceId, RowId, Schedule, SlotId, Tables, TaskId, TypeId,
    TypeKind, Value,
};

use crate::eval::{Budget, Env};
use crate::event::Moment;
use crate::fault::Fault;
use crate::known::{FactKnown, Known, KnownFact, KnownItem, ResourceKnown, ResourceState, fact_holds, is_boolean};
use crate::record::{Cause, HeldExposure, Owed, OwedEntry, OwedTask, Record, Sent, send_size_with};
#[cfg(test)]
use crate::record::send_size;
use crate::state::{Held, MutationRecord, Out, ReadRecord, Waiting, build, starting_value};
use crate::tasks::{self, TaskRecord, TaskState, is_key, next_due};
use crate::time::earliest;
use crate::transaction::exit_holds;

/// Why a value was set aside when a record moved to a new published version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SetAsideKind {
    /// A root slot existed in the old plan and was removed in the new plan.
    SlotDeleted,
    /// A root slot still exists by name, but the person's value no longer fits
    /// its new type (e.g. a required shape field was added, an enum lost the
    /// held case, or the type changed incompatibly).
    SlotUnfit,
    /// A field of a shape (or key of a map) stored inside a kept slot was
    /// removed in the new plan and cut off while keeping the rest of the value.
    ShapeFieldCut,
    /// A task that was armed, due, spent, or had fired in the old plan was
    /// removed in the new plan.
    TaskRemoved,
    /// An owed action from the old plan could not carry onto the new plan.
    OwedDropped,
}

impl SetAsideKind {
    pub fn name(self) -> &'static str {
        match self {
            SetAsideKind::SlotDeleted => "slot_deleted",
            SetAsideKind::SlotUnfit => "slot_unfit",
            SetAsideKind::ShapeFieldCut => "shape_field_cut",
            SetAsideKind::TaskRemoved => "task_removed",
            SetAsideKind::OwedDropped => "owed_dropped",
        }
    }
}

/// One piece of data set aside during a version move so nothing is silently
/// lost and Nuxie can inspect or recover it on request.
#[derive(Clone, Debug, PartialEq)]
pub struct SetAsideEntry {
    pub kind: SetAsideKind,
    pub name: String,
    pub value: Value,
}

/// The result of moving a record from `old_plan` to `new_plan`.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveOutcome {
    pub record: Record,
    pub set_aside: Vec<SetAsideEntry>,
}

/// Whether `record` can move to a new published version right now: it has not
/// ended and no Client Experience is open on any device.
pub fn can_move(record: &Record) -> bool {
    record.ended().is_none() && !record.is_open()
}

/// Pre-publish heads-up check: returns every value that would be set aside if
/// `record` moved from `old_plan` to `new_plan`, without mutating anything.
/// Inspects any unended record (even if currently open on a client) so
/// pre-publish reports reflect every active person.
pub fn preview_move(old_plan: &Plan, new_plan: &Plan, record: &Record) -> Vec<SetAsideEntry> {
    if record.ended().is_some() || record.plan() != old_plan.name() || record.entry().is_none() {
        return Vec::new();
    }
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let mut set_aside = Vec::new();
    collect_slot_set_asides(old_plan, new_plan, record, &mut set_aside);
    collect_task_set_asides(old_t, new_t, record, &mut set_aside);
    collect_owed_set_asides(old_t, new_t, record, new_plan.limits().max_value_size, &mut set_aside);
    set_aside
}

/// Move `record` from `old_plan` to `new_plan` at `now`, returning a settled
/// moved record (whose [`Record::save`] always reloads cleanly via
/// [`Record::load`]) and every value set aside.
///
/// Refuses with `record.mismatch` if `!can_move(record)`, if `record` does not
/// belong to `old_plan`, or if bumping `generation` would exceed
/// `MAX_GENERATION`.
pub fn move_record(old_plan: &Plan, new_plan: &Plan, record: &Record, now: Moment) -> Result<MoveOutcome, Fault> {
    let mut outcome = move_record_unsettled(old_plan, new_plan, record, now)?;
    if outcome.record.entry().is_some() {
        let move_now = outcome.record.now().unwrap_or(now);
        let generation = outcome.record.generation();
        let settled = crate::step(
            new_plan,
            outcome.record,
            crate::View::default(),
            crate::Event {
                now: move_now,
                side: crate::Side::Server,
                plan: new_plan.name(),
                generation,
                kind: crate::EventKind::Arrive {
                    items: Vec::new(),
                    given: Vec::new(),
                },
            },
        );
        outcome.record = settled.record;
    }
    let _ = Record::load(new_plan, outcome.record.save())?;
    Ok(outcome)
}

/// Move `record` from `old_plan` to `new_plan` at `now` without yet running
/// the settling `Arrive` step on `new_plan`.
///
/// Hosts (such as `nux-server-host::host::move_version`) call this and
/// immediately step `EventKind::Arrive` at `moved.now()` so task firings and
/// endings produce outbound work and update counts/marks before saving.
pub fn move_record_unsettled(old_plan: &Plan, new_plan: &Plan, record: &Record, now: Moment) -> Result<MoveOutcome, Fault> {
    if !can_move(record) || record.plan() != old_plan.name() {
        return Err(Fault::mismatch());
    }
    let next_generation = record
        .generation()
        .checked_add(1)
        .filter(|generation| *generation <= MAX_GENERATION)
        .ok_or_else(Fault::mismatch)?;

    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let new_limits = new_plan.limits();
    let move_now = record.now().map_or(now, |prev| prev.max(now));

    let known = remap_known_with(old_t, new_t, record.known(), Some(move_now), new_limits.max_value_size)?;

    // Unstarted records carry no user-mutated slots, tasks, or owed work.
    let Some(old_entry) = record.entry() else {
        let mut budget = Budget::for_load_with_limits(new_limits);
        let unstarted_now = record.now().map(|prev| prev.max(now));
        let known_size = known.holds(new_t, unstarted_now, &mut budget).ok_or_else(Fault::mismatch)?;
        let mut moved = Record::built(
            new_plan,
            record.id(),
            known,
            known_size,
            &Held::default(),
            unstarted_now,
            true,
            &mut Budget::for_limits(new_limits),
        )?;
        moved.generation = next_generation;
        return Ok(MoveOutcome {
            record: moved,
            set_aside: Vec::new(),
        });
    };

    let mut set_aside = Vec::new();
    let mut budget = Budget::for_limits(new_limits);

    // 1. Entry identity
    let matched_entry = remap_entry(old_t, new_t, old_entry);
    let new_entry = match matched_entry {
        Some(entry) => entry,
        None => {
            if new_t.entries.is_empty() {
                return Err(Fault::mismatch());
            }
            EntryId(0)
        }
    };

    // 2. Root state slots (matched by name, recursive value adaptation)
    let new_slots = adapt_slots(old_plan, new_plan, record, &mut set_aside, &mut budget)?;

    // 3. Mutations (matched by name)
    let new_mutations = adapt_mutations(old_plan, new_plan, record);

    // 4. Reads (matched by name)
    let new_reads = adapt_reads(old_t, new_plan, record, move_now);

    // 5. Derives' fact stamps (matched by name)
    let new_stamps = adapt_stamps(old_t, new_t, record);

    // 6. Tasks (matched by name)
    let new_tasks = adapt_tasks(old_t, new_plan, record, &mut set_aside);

    // 7. Owed entry and owed tasks (matched by entry/task identity + adapted arguments)
    let new_owed = adapt_owed(
        old_t,
        new_t,
        record,
        matched_entry,
        Some(new_entry),
        Some(&new_tasks),
        new_limits.max_value_size,
        &mut set_aside,
    );

    // 8. Sends & held exposures (matched by extern/task/read name)
    let (new_sends, sends_size) = adapt_sends(old_t, new_plan, record);
    let (new_held_exposures, held_exposures_size) =
        adapt_held_exposures(old_t, new_plan, record, new_sends.len(), sends_size);

    // 9. Rebuild State and recompute derives on `new_plan`
    let env = Env {
        now: move_now,
        known: &known,
    };
    let mut load_budget = Budget::for_load_with_limits(new_limits);
    let known_size = known.holds(new_t, Some(move_now), &mut load_budget).ok_or_else(Fault::mismatch)?;
    let built = build(
        new_t,
        new_plan.name(),
        Some(new_slots),
        Some(new_mutations),
        Some(new_reads),
        &Held::default(),
        true,
        Some(env),
        new_stamps,
        &mut load_budget,
    );
    let mut state = load_budget.finish(built)?;
    // Stamp any fact derives that are true now and not open.
    let mut rework_budget = Budget::for_limits(new_limits);
    let reworked = state.rework(new_t, Some(env), true, &mut rework_budget);
    rework_budget.finish(reworked)?;
    // Drop retry state for any read whose evaluated arguments changed or whose
    // `when` turned false under the new plan.
    for (idx, read) in state.reads.iter_mut().enumerate() {
        let asking = state.asking.get(idx).and_then(|a| a.as_ref().map(|(v, _)| v));
        if read.has_retry_state() && read.retry_for.as_ref() != asking {
            read.clear_retry();
        }
    }

    // 10. Recompute `wake` against `new_plan`
    let mut exit_budget = Budget::for_limits(new_limits);
    let exited = exit_holds(new_t, &state, new_entry, Some(env), &mut exit_budget);
    let (_, exit_horizon) = exit_budget.finish(exited)?;
    let later = |m: Option<Moment>| m.filter(|m| *m > move_now);
    let mut wake = earliest(later(state.horizon), later(exit_horizon));
    for read in &state.reads {
        wake = earliest(wake, later(read.retry_at));
    }
    for deadline in new_owed.deadlines(new_t, Some(new_entry), false) {
        if let Some(deadline) = deadline {
            wake = earliest(wake, Some(deadline.max(move_now)));
        }
    }
    for (row, task) in new_t.tasks.iter().zip(&new_tasks) {
        if let TaskState::Armed { at, due } = task.state
            && let Some(due_at) = next_due(row, at, due, task.fired)
        {
            // A shortened wait already due at or before `move_now` schedules
            // an immediate wake at `move_now`.
            wake = earliest(wake, Some(due_at.max(move_now)));
        }
    }
    wake = earliest(wake, tasks::wake_of(move_now, None, &new_t.tasks, &new_tasks));

    // Preserve `unsaid` only when `new_entry` is `On::Rest(_)`, no route was
    // shown, and no task-caused sends exist (independent of `task.fired` so
    // scheduling history survives removing `within`).
    let unsaid = record.is_unsaid()
        && new_t
            .entries
            .get(new_entry.index())
            .is_some_and(|row| matches!(row.on, On::Rest(_)))
        && record.first_shown().is_none()
        && !new_sends.iter().any(|sent| sent.cause.is_some())
        && !new_held_exposures.iter().any(|held| held.cause.is_some());

    let moved = Record {
        version: new_t.header.version,
        id: record.id(),
        generation: next_generation,
        counter: record.counter(),
        entry: Some(new_entry),
        state,
        presented: Vec::new(),
        first_shown: record.first_shown(),
        ended: None,
        sends: new_sends,
        sends_size,
        held_exposures: new_held_exposures,
        held_exposures_size,
        now: Some(move_now),
        wake,
        known,
        known_size,
        tasks: new_tasks,
        owed: new_owed,
        open: false,
        given: false,
        unsaid,
        router: new_plan.router_slot(),
        web_wait: None,
    };

    Ok(MoveOutcome {
        record: moved,
        set_aside,
    })
}

/// Match an entry from `old_t` to `new_t` by its semantic identity (trigger
/// kind, name, and starting side), never by row index.
pub fn remap_entry(old_t: &Tables, new_t: &Tables, old_entry: EntryId) -> Option<EntryId> {
    remap_entry_inner(old_t, new_t, old_entry, false)
}

/// Match an entry from `old_t` to `new_t` only when the match is unambiguous
/// (rejecting duplicate trigger/action candidates). Used for cross-plan report
/// translation where picking an arbitrary entry could misattribute a note,
/// save, or start.
pub fn remap_entry_unambiguous(old_t: &Tables, new_t: &Tables, old_entry: EntryId) -> Option<EntryId> {
    remap_entry_inner(old_t, new_t, old_entry, true)
}

fn triggers_match(a_t: &Tables, a_row: &primer_plan::EntryRow, b_t: &Tables, b_row: &primer_plan::EntryRow) -> bool {
    if a_row.starts != b_row.starts {
        return false;
    }
    match (a_row.on, b_row.on) {
        (On::Event(a), On::Event(b)) => a_t.string(a).is_some() && a_t.string(a) == b_t.string(b),
        (On::Becomes(a), On::Becomes(b)) => fact_name(a_t, a).is_some() && fact_name(a_t, a) == fact_name(b_t, b),
        (On::BecomesNot(a), On::BecomesNot(b)) => {
            fact_name(a_t, a).is_some() && fact_name(a_t, a) == fact_name(b_t, b)
        }
        (On::Api, On::Api) => true,
        (On::Rest(None), On::Rest(None)) => true,
        (On::Rest(Some(a)), On::Rest(Some(b))) => task_name(a_t, a).is_some() && task_name(a_t, a) == task_name(b_t, b),
        _ => false,
    }
}

fn remap_entry_inner(old_t: &Tables, new_t: &Tables, old_entry: EntryId, require_unique: bool) -> Option<EntryId> {
    let old_row = old_t.entries.get(old_entry.index())?;
    let old_action = old_t
        .actions
        .get(old_row.action.index())
        .and_then(|action| old_t.string(action.name));

    // First prefer an entry with the same trigger AND the same action name.
    if let Some(old_action) = old_action {
        let mut by_action = new_t.entries.iter().enumerate().filter(|(_, new_row)| {
            let new_action = new_t
                .actions
                .get(new_row.action.index())
                .and_then(|action| new_t.string(action.name));
            triggers_match(old_t, old_row, new_t, new_row) && new_action == Some(old_action)
        });
        if let Some((idx, _)) = by_action.next() {
            if !require_unique {
                return u32::try_from(idx).ok().map(EntryId);
            }
            let old_same_action = old_t
                .entries
                .iter()
                .filter(|row| {
                    let act = old_t
                        .actions
                        .get(row.action.index())
                        .and_then(|action| old_t.string(action.name));
                    triggers_match(old_t, old_row, old_t, row) && act == Some(old_action)
                })
                .count();
            return if by_action.next().is_none() && old_same_action == 1 {
                u32::try_from(idx).ok().map(EntryId)
            } else {
                None
            };
        }
    }

    // Fall back to an entry with the same trigger (e.g. action renamed while
    // keeping the same trigger). When uniqueness is required, both source and
    // destination must have a single entry for that trigger so a removed
    // sibling entry cannot silently fold into a surviving entry.
    if require_unique {
        let old_same_trigger = old_t
            .entries
            .iter()
            .filter(|row| triggers_match(old_t, old_row, old_t, row))
            .count();
        if old_same_trigger != 1 {
            return None;
        }
    }
    let mut matches = new_t
        .entries
        .iter()
        .enumerate()
        .filter(|(_, new_row)| triggers_match(old_t, old_row, new_t, new_row));
    let (idx, _) = matches.next()?;
    if require_unique && matches.next().is_some() {
        return None;
    }
    u32::try_from(idx).ok().map(EntryId)
}

/// Adapt `old_known` from `old_t` to `new_t` by matching facts and resources
/// by name and carrying `here` and `clear`.
pub fn remap_known(old_t: &Tables, new_t: &Tables, old_known: &Known, now: Option<Moment>) -> Result<Known, Fault> {
    remap_known_with(old_t, new_t, old_known, now, MAX_VALUE_SIZE)
}

/// Like [`remap_known`], enforcing an explicit `max_value_size` cap (such as
/// `PlanLimits::workspace_tool().max_value_size`).
pub fn remap_known_with(
    old_t: &Tables,
    new_t: &Tables,
    old_known: &Known,
    now: Option<Moment>,
    max_value_size: u32,
) -> Result<Known, Fault> {
    let mut next = Known::start(new_t).ok_or_else(Fault::mismatch)?;
    let clamp = |m: Option<Moment>| match (m, now) {
        (Some(m), Some(cap)) => Some(m.min(cap)),
        (Some(m), None) => Some(m),
        (None, _) => None,
    };
    let clamp_fact = |fk: &FactKnown| -> FactKnown {
        let changed = clamp(fk.changed);
        let became_true = match (clamp(fk.became_true), changed) {
            (Some(bt), Some(ch)) => Some(bt.min(ch)),
            _ => None,
        };
        FactKnown {
            value: fk.value.clone(),
            changed,
            became_true,
        }
    };
    next.here = clamp_fact(&old_known.here);
    next.clear = clamp_fact(&old_known.clear);

    let mut total_size: u32 = 2u32
        .saturating_add(u32::try_from(new_t.facts.len()).unwrap_or(u32::MAX))
        .saturating_add(u32::try_from(new_t.resources.len()).unwrap_or(u32::MAX));
    for fact in &next.facts {
        total_size = total_size.saturating_add(fact.value.size_with(max_value_size).unwrap_or(1));
    }

    for (new_idx, new_row) in new_t.facts.iter().enumerate() {
        let Some(name) = new_t.string(new_row.name) else {
            continue;
        };
        let Some((old_idx, old_row)) = old_t
            .facts
            .iter()
            .enumerate()
            .find(|(_, row)| old_t.string(row.name) == Some(name))
        else {
            continue;
        };
        let Some(old_fact) = old_known.facts.get(old_idx) else {
            continue;
        };
        let mut ignored = Vec::new();
        let Some(adapted) = adapt_value(old_t, old_row.ty, new_t, new_row.ty, &old_fact.value, name, &mut ignored) else {
            continue;
        };
        let Some(measure) = adapted.measure_with(max_value_size) else {
            continue;
        };
        if !new_t.fits_with(&adapted, new_row.ty, max_value_size) {
            continue;
        }
        let changed = clamp(old_fact.changed);
        let became_true = match (clamp(old_fact.became_true), changed) {
            (Some(bt), Some(ch)) if is_boolean(new_t, new_row.ty) => Some(bt.min(ch)),
            _ => None,
        };
        if !fact_holds(is_boolean(new_t, new_row.ty), &adapted, changed, became_true) {
            continue;
        }
        if let Some(dst) = next.facts.get_mut(new_idx) {
            let old_size = dst.value.size_with(max_value_size).unwrap_or(1);
            let candidate = total_size.saturating_sub(old_size).saturating_add(measure.size);
            if candidate <= MAX_KNOWN_SIZE {
                total_size = candidate;
                *dst = FactKnown {
                    value: adapted,
                    changed,
                    became_true,
                };
            }
        }
    }

    for (new_idx, new_row) in new_t.resources.iter().enumerate() {
        let Some(name) = new_t.string(new_row.name) else {
            continue;
        };
        let Some((old_idx, old_row)) = old_t
            .resources
            .iter()
            .enumerate()
            .find(|(_, row)| old_t.string(row.name) == Some(name))
        else {
            continue;
        };
        let Some(old_res) = old_known.resources.get(old_idx) else {
            continue;
        };
        let changed = clamp(old_res.changed);
        let new_state = match &old_res.state {
            ResourceState::Loading => ResourceState::Loading,
            ResourceState::Failed => ResourceState::Failed,
            ResourceState::Open => ResourceState::Open,
            ResourceState::Ready(val) => {
                let mut ignored = Vec::new();
                let Some(adapted) = adapt_value(old_t, old_row.ty, new_t, new_row.ty, val, name, &mut ignored) else {
                    continue;
                };
                let Some(measure) = adapted.measure_with(max_value_size) else {
                    continue;
                };
                if !new_t.fits_with(&adapted, new_row.ty, max_value_size) {
                    continue;
                }
                let candidate = total_size.saturating_add(measure.size);
                if candidate > MAX_KNOWN_SIZE {
                    continue;
                }
                total_size = candidate;
                ResourceState::Ready(adapted)
            }
        };
        let new_changed = match new_state {
            ResourceState::Open => None,
            _ => changed,
        };
        if let Some(dst) = next.resources.get_mut(new_idx) {
            *dst = ResourceKnown {
                state: new_state,
                changed: new_changed,
            };
        }
    }

    Ok(next)
}

/// Recursively adapt a value from `old_ty` (in `old_t`) to `new_ty` (in
/// `new_t`), matching shape fields and enum cases by name.
///
/// - Removed shape fields are recorded in `cuts` as `SetAsideKind::ShapeFieldCut`.
/// - Newly added optional (`option<T>`) shape fields fill with `Value::None`.
/// - Newly added required shape fields, missing enum cases, or incompatible
///   types return `None` without modifying `cuts`.
pub(crate) fn adapt_value(
    old_t: &Tables,
    old_ty: TypeId,
    new_t: &Tables,
    new_ty: TypeId,
    val: &Value,
    path: &str,
    cuts: &mut Vec<SetAsideEntry>,
) -> Option<Value> {
    let mut remaining = MAX_STATE_SIZE;
    adapt_value_within(old_t, old_ty, new_t, new_ty, val, path, cuts, &mut remaining)
}

fn charge_value_size(remaining: &mut u32, cost: u32) -> Option<()> {
    *remaining = remaining.checked_sub(cost)?;
    Some(())
}

fn adapt_value_within(
    old_t: &Tables,
    old_ty: TypeId,
    new_t: &Tables,
    new_ty: TypeId,
    val: &Value,
    path: &str,
    cuts: &mut Vec<SetAsideEntry>,
    remaining: &mut u32,
) -> Option<Value> {
    let old_kind = old_t.type_kind(old_ty)?;
    let new_kind = new_t.type_kind(new_ty)?;

    match (old_kind, new_kind, val) {
        (TypeKind::Number, TypeKind::Number, Value::Number(_))
        | (TypeKind::Boolean, TypeKind::Boolean, Value::Bool(_))
        | (TypeKind::Duration, TypeKind::Duration, Value::Duration(_))
        | (TypeKind::Moment, TypeKind::Moment, Value::Moment(_)) => {
            charge_value_size(remaining, 1)?;
            Some(val.clone())
        }
        (TypeKind::Text, TypeKind::Text, Value::Text(s)) => {
            charge_value_size(remaining, 1u32.saturating_add(u32::try_from(s.len()).ok()?))?;
            Some(val.clone())
        }

        (TypeKind::Enum { .. }, TypeKind::Enum { .. }, Value::Text(word)) => {
            if !new_t.has_word(new_ty, word) {
                return None;
            }
            charge_value_size(remaining, 1u32.saturating_add(u32::try_from(word.len()).ok()?))?;
            Some(Value::Text(word.clone()))
        }

        (TypeKind::Optional(old_inner), TypeKind::Optional(new_inner), Value::None) => {
            let _ = (old_inner, new_inner);
            charge_value_size(remaining, 1)?;
            Some(Value::None)
        }
        (TypeKind::Optional(old_inner), TypeKind::Optional(new_inner), Value::Some(inner)) => {
            charge_value_size(remaining, 1)?;
            adapt_value_within(old_t, *old_inner, new_t, *new_inner, inner, path, cuts, remaining).map(Value::some)
        }
        // Widening T -> option<T>
        (_, TypeKind::Optional(new_inner), _) => {
            charge_value_size(remaining, 1)?;
            adapt_value_within(old_t, old_ty, new_t, *new_inner, val, path, cuts, remaining).map(Value::some)
        }
        // Narrowing option<T> -> T when present
        (TypeKind::Optional(old_inner), _, Value::Some(inner)) => {
            adapt_value_within(old_t, *old_inner, new_t, new_ty, inner, path, cuts, remaining)
        }
        (TypeKind::Optional(_), _, Value::None) => None,

        (TypeKind::List(old_item), TypeKind::List(new_item), Value::List(items)) => {
            charge_value_size(remaining, 1)?;
            let mut local_cuts = Vec::new();
            let mut adapted_items = Vec::with_capacity(items.len().min(*remaining as usize));
            for (idx, item) in items.iter().enumerate() {
                let item_path = format!("{path}[{idx}]");
                let adapted =
                    adapt_value_within(old_t, *old_item, new_t, *new_item, item, &item_path, &mut local_cuts, remaining)?;
                adapted_items.push(adapted);
            }
            cuts.extend(local_cuts);
            Some(Value::List(adapted_items))
        }

        (TypeKind::Shape { .. }, TypeKind::Shape { .. }, Value::Record(old_values)) => {
            let old_fields = old_t.fields_of(old_ty)?;
            let new_fields = new_t.fields_of(new_ty)?;
            if old_fields.len() != old_values.len() {
                return None;
            }
            charge_value_size(remaining, 1)?;
            let mut local_cuts = Vec::new();
            let mut adapted_values = Vec::with_capacity(new_fields.len().min(*remaining as usize));

            for new_field in new_fields {
                let field_name = new_t.string(new_field.name)?;
                let field_path = format!("{path}.{field_name}");
                let old_match = old_fields
                    .iter()
                    .enumerate()
                    .find(|(_, f)| old_t.string(f.name) == Some(field_name));
                match old_match {
                    Some((old_idx, old_field)) => {
                        let old_val = old_values.get(old_idx)?;
                        let adapted = adapt_value_within(
                            old_t,
                            old_field.ty,
                            new_t,
                            new_field.ty,
                            old_val,
                            &field_path,
                            &mut local_cuts,
                            remaining,
                        )?;
                        adapted_values.push(adapted);
                    }
                    None => {
                        if matches!(new_t.type_kind(new_field.ty), Some(TypeKind::Optional(_))) {
                            charge_value_size(remaining, 1)?;
                            adapted_values.push(Value::None);
                        } else {
                            return None;
                        }
                    }
                }
            }

            // Record every removed field of the old shape as ShapeFieldCut.
            for (old_idx, old_field) in old_fields.iter().enumerate() {
                let Some(old_field_name) = old_t.string(old_field.name) else {
                    continue;
                };
                let still_exists = new_fields
                    .iter()
                    .any(|f| new_t.string(f.name) == Some(old_field_name));
                if !still_exists
                    && let Some(old_val) = old_values.get(old_idx)
                {
                    local_cuts.push(SetAsideEntry {
                        kind: SetAsideKind::ShapeFieldCut,
                        name: format!("{path}.{old_field_name}"),
                        value: old_val.clone(),
                    });
                }
            }

            cuts.extend(local_cuts);
            Some(Value::Record(adapted_values))
        }

        (TypeKind::Map { key: old_k, value: old_v }, TypeKind::Map { key: new_k, value: new_v }, Value::Record(old_values)) => {
            let old_keys = old_t.map_keys(*old_k)?;
            let new_keys = new_t.map_keys(*new_k)?;
            if old_keys.len() != old_values.len() {
                return None;
            }
            charge_value_size(remaining, 1)?;
            let mut local_cuts = Vec::new();
            let mut adapted_values = Vec::with_capacity(new_keys.len().min(*remaining as usize));

            for new_key in &new_keys {
                let entry_path = format!("{path}.{new_key}");
                match old_keys.iter().position(|k| k == new_key) {
                    Some(old_idx) => {
                        let old_val = old_values.get(old_idx)?;
                        let adapted =
                            adapt_value_within(old_t, *old_v, new_t, *new_v, old_val, &entry_path, &mut local_cuts, remaining)?;
                        adapted_values.push(adapted);
                    }
                    None => {
                        if matches!(new_t.type_kind(*new_v), Some(TypeKind::Optional(_))) {
                            charge_value_size(remaining, 1)?;
                            adapted_values.push(Value::None);
                        } else {
                            return None;
                        }
                    }
                }
            }

            for (old_idx, old_key) in old_keys.iter().enumerate() {
                if !new_keys.iter().any(|k| k == old_key)
                    && let Some(old_val) = old_values.get(old_idx)
                {
                    local_cuts.push(SetAsideEntry {
                        kind: SetAsideKind::ShapeFieldCut,
                        name: format!("{path}.{old_key}"),
                        value: old_val.clone(),
                    });
                }
            }

            cuts.extend(local_cuts);
            Some(Value::Record(adapted_values))
        }

        (TypeKind::TaggedEnum { .. }, TypeKind::TaggedEnum { .. }, Value::Record(old_values)) => {
            let Some(Value::Text(tag)) = old_values.first() else {
                return None;
            };
            let (_, old_variant) = old_t.find_variant(old_ty, tag)?;
            let (_, new_variant) = new_t.find_variant(new_ty, tag)?;
            let old_fields = old_t.variant_fields_range(old_variant.fields)?;
            let new_fields = new_t.variant_fields_range(new_variant.fields)?;
            if old_fields.len().checked_add(1) != Some(old_values.len()) {
                return None;
            }
            let tag_units = 1u32.saturating_add(u32::try_from(tag.len()).ok()?);
            charge_value_size(remaining, 1u32.saturating_add(tag_units))?;
            let mut local_cuts = Vec::new();
            let mut adapted_values = Vec::with_capacity(new_fields.len().min(*remaining as usize).saturating_add(1));
            adapted_values.push(Value::Text(tag.clone()));

            for new_field in new_fields {
                let field_name = new_t.string(new_field.name)?;
                let field_path = format!("{path}.{tag}.{field_name}");
                let old_match = old_fields
                    .iter()
                    .enumerate()
                    .find(|(_, f)| old_t.string(f.name) == Some(field_name));
                match old_match {
                    Some((old_idx, old_field)) => {
                        let old_val = old_values.get(old_idx.checked_add(1)?)?;
                        let adapted = adapt_value_within(
                            old_t,
                            old_field.ty,
                            new_t,
                            new_field.ty,
                            old_val,
                            &field_path,
                            &mut local_cuts,
                            remaining,
                        )?;
                        adapted_values.push(adapted);
                    }
                    None => {
                        if matches!(new_t.type_kind(new_field.ty), Some(TypeKind::Optional(_))) {
                            charge_value_size(remaining, 1)?;
                            adapted_values.push(Value::None);
                        } else {
                            return None;
                        }
                    }
                }
            }

            // Record every removed field of the active variant as ShapeFieldCut.
            for (old_idx, old_field) in old_fields.iter().enumerate() {
                let Some(old_field_name) = old_t.string(old_field.name) else {
                    continue;
                };
                let still_exists = new_fields
                    .iter()
                    .any(|f| new_t.string(f.name) == Some(old_field_name));
                if !still_exists
                    && let Some(old_val) = old_values.get(old_idx.saturating_add(1))
                {
                    local_cuts.push(SetAsideEntry {
                        kind: SetAsideKind::ShapeFieldCut,
                        name: format!("{path}.{tag}.{old_field_name}"),
                        value: old_val.clone(),
                    });
                }
            }

            cuts.extend(local_cuts);
            Some(Value::Record(adapted_values))
        }

        _ => None,
    }
}

fn adapt_slots(
    old_plan: &Plan,
    new_plan: &Plan,
    record: &Record,
    set_aside: &mut Vec<SetAsideEntry>,
    budget: &mut Budget,
) -> Result<Vec<(Value, Measure)>, Fault> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let max_value_size = new_plan.limits().max_value_size;
    let old_router = old_plan.router_slot();
    let new_router = new_plan.router_slot();

    // First, find deleted old slots (ignoring internal router slot).
    for (old_idx, old_row) in old_t.slots.iter().enumerate() {
        if old_router.is_some_and(|slot| slot.index() == old_idx) {
            continue;
        }
        let Some(name) = old_t.string(old_row.name) else {
            continue;
        };
        let exists_in_new = new_t
            .slots
            .iter()
            .enumerate()
            .any(|(new_idx, row)| !new_router.is_some_and(|slot| slot.index() == new_idx) && new_t.string(row.name) == Some(name));
        if !exists_in_new
            && let Some(old_val) = record.state().slots().get(old_idx)
        {
            set_aside.push(SetAsideEntry {
                kind: SetAsideKind::SlotDeleted,
                name: name.to_owned(),
                value: old_val.clone(),
            });
        }
    }

    // Now build each slot of `new_t`, computing starting values as fallback.
    let mut starts: Vec<(Value, Measure)> = Vec::with_capacity(new_t.slots.len());
    for new_idx in 0..new_t.slots.len() {
        let res = starting_value(new_t, new_idx, budget);
        starts.push(budget.finish(res)?);
    }

    let mut total_size: u32 = starts.iter().fold(0u32, |acc, (_, m)| acc.saturating_add(m.size));
    let mut kept = starts;

    for (new_idx, new_row) in new_t.slots.iter().enumerate() {
        let Some(name) = new_t.string(new_row.name) else {
            continue;
        };
        // Router slot: keep its stack (preserving `next` id) only if both
        // plans have a router and the value is a valid empty router stack.
        if new_router.is_some_and(|slot| slot.index() == new_idx) {
            if let Some(old_slot) = old_router
                && let Some(old_val) = record.state().slots().get(old_slot.index())
                && new_t.fits_with(old_val, new_row.ty, max_value_size)
                && crate::router::holds(old_val)
                && crate::router::count(old_val) == 0
                && let Some(measure) = old_val.measure_with(max_value_size)
                && let Some(dst) = kept.get_mut(new_idx)
            {
                let candidate = total_size.saturating_sub(dst.1.size).saturating_add(measure.size);
                if candidate <= MAX_STATE_SIZE {
                    total_size = candidate;
                    *dst = (old_val.clone(), measure);
                }
            }
            continue;
        }

        let Some((old_idx, old_row)) = old_t.slots.iter().enumerate().find(|(idx, row)| {
            !old_router.is_some_and(|slot| slot.index() == *idx) && old_t.string(row.name) == Some(name)
        }) else {
            // Newly added slot: stays at its starting value.
            continue;
        };
        let Some(old_val) = record.state().slots().get(old_idx) else {
            continue;
        };

        let mut local_cuts = Vec::new();
        let adapted = adapt_value(old_t, old_row.ty, new_t, new_row.ty, old_val, name, &mut local_cuts)
            .filter(|val| new_t.fits_with(val, new_row.ty, max_value_size))
            .and_then(|val| val.measure_with(max_value_size).map(|m| (val, m)));

        let Some((new_val, measure)) = adapted else {
            set_aside.push(SetAsideEntry {
                kind: SetAsideKind::SlotUnfit,
                name: name.to_owned(),
                value: old_val.clone(),
            });
            continue;
        };

        let Some(dst) = kept.get_mut(new_idx) else {
            continue;
        };
        let candidate = total_size.saturating_sub(dst.1.size).saturating_add(measure.size);
        if candidate > MAX_STATE_SIZE {
            set_aside.push(SetAsideEntry {
                kind: SetAsideKind::SlotUnfit,
                name: name.to_owned(),
                value: old_val.clone(),
            });
            continue;
        }
        total_size = candidate;
        *dst = (new_val, measure);
        set_aside.extend(local_cuts);
    }

    // Ensure any kept-entry slots stay below the router's next id (`Record::load` invariant).
    if let Some(next_id) = new_router
        .and_then(|slot| kept.get(slot.index()))
        .and_then(|(val, _)| crate::router::next_of(val))
    {
        for slot in new_plan.kept_slots() {
            let idx = slot.index();
            let invalid = kept
                .get(idx)
                .zip(new_t.slots.get(idx))
                .is_some_and(|((val, _), row)| !new_t.largest_kept_with(val, row.ty, max_value_size).is_some_and(|largest| largest < next_id));
            if invalid {
                let res = starting_value(new_t, idx, budget);
                let start = budget.finish(res)?;
                if let Some(row) = new_t.slots.get(idx)
                    && let Some(name) = new_t.string(row.name)
                {
                    let prefix = format!("{name}.");
                    set_aside.retain(|entry| {
                        !(entry.kind == SetAsideKind::ShapeFieldCut
                            && (entry.name == name || entry.name.starts_with(&prefix)))
                    });
                    let original = old_t
                        .slots
                        .iter()
                        .enumerate()
                        .find(|(old_idx, old_row)| {
                            !old_router.is_some_and(|slot| slot.index() == *old_idx)
                                && old_t.string(old_row.name) == Some(name)
                        })
                        .and_then(|(old_idx, _)| record.state().slots().get(old_idx))
                        .cloned()
                        .or_else(|| kept.get(idx).map(|(val, _)| val.clone()));
                    if let Some(old_val) = original {
                        set_aside.push(SetAsideEntry {
                            kind: SetAsideKind::SlotUnfit,
                            name: name.to_owned(),
                            value: old_val,
                        });
                    }
                }
                if let Some(dst) = kept.get_mut(idx) {
                    *dst = start;
                }
            }
        }
    }

    Ok(kept)
}

fn collect_slot_set_asides(old_plan: &Plan, new_plan: &Plan, record: &Record, set_aside: &mut Vec<SetAsideEntry>) {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let max_value_size = new_plan.limits().max_value_size;
    let old_router = old_plan.router_slot();
    let new_router = new_plan.router_slot();

    // First, deleted old slots in `old_t.slots` order (matching `adapt_slots`).
    for (old_idx, old_row) in old_t.slots.iter().enumerate() {
        if old_router.is_some_and(|slot| slot.index() == old_idx) {
            continue;
        }
        let Some(name) = old_t.string(old_row.name) else {
            continue;
        };
        let exists_in_new = new_t.slots.iter().enumerate().any(|(new_idx, row)| {
            !new_router.is_some_and(|slot| slot.index() == new_idx) && new_t.string(row.name) == Some(name)
        });
        if !exists_in_new
            && let Some(old_val) = record.state().slots().get(old_idx)
        {
            set_aside.push(SetAsideEntry {
                kind: SetAsideKind::SlotDeleted,
                name: name.to_owned(),
                value: old_val.clone(),
            });
        }
    }

    // Second, kept slots in `new_t.slots` order (matching `adapt_slots`).
    for (new_idx, new_row) in new_t.slots.iter().enumerate() {
        if new_router.is_some_and(|slot| slot.index() == new_idx) {
            continue;
        }
        let Some(name) = new_t.string(new_row.name) else {
            continue;
        };
        let Some((old_idx, old_row)) = old_t.slots.iter().enumerate().find(|(idx, row)| {
            !old_router.is_some_and(|slot| slot.index() == *idx) && old_t.string(row.name) == Some(name)
        }) else {
            continue;
        };
        let Some(old_val) = record.state().slots().get(old_idx) else {
            continue;
        };
        let mut local_cuts = Vec::new();
        let fits = adapt_value(old_t, old_row.ty, new_t, new_row.ty, old_val, name, &mut local_cuts)
            .filter(|val| new_t.fits_with(val, new_row.ty, max_value_size))
            .and_then(|val| val.measure_with(max_value_size))
            .is_some();
        if fits {
            set_aside.extend(local_cuts);
        } else {
            set_aside.push(SetAsideEntry {
                kind: SetAsideKind::SlotUnfit,
                name: name.to_owned(),
                value: old_val.clone(),
            });
        }
    }
}

fn adapt_tasks(
    old_t: &Tables,
    new_plan: &Plan,
    record: &Record,
    set_aside: &mut Vec<SetAsideEntry>,
) -> Vec<TaskRecord> {
    let new_t = new_plan.tables();
    let max_value_size = new_plan.limits().max_value_size;
    collect_task_set_asides(old_t, new_t, record, set_aside);

    let mut out = Vec::with_capacity(new_t.tasks.len());
    for new_row in &new_t.tasks {
        let Some(name) = new_t.string(new_row.name) else {
            out.push(TaskRecord::default());
            continue;
        };
        let old_match = old_t
            .tasks
            .iter()
            .enumerate()
            .find(|(_, row)| old_t.string(row.name) == Some(name));
        let Some((old_idx, old_row)) = old_match else {
            out.push(TaskRecord::default());
            continue;
        };
        let Some(old_rec) = record.tasks().get(old_idx) else {
            out.push(TaskRecord::default());
            continue;
        };

        let every = matches!(new_row.schedule, Schedule::Every(_));
        let needs_client = new_t
            .actions
            .get(new_row.action.index())
            .is_some_and(primer_plan::ActionRow::needs_client);

        let new_state = match old_rec.state {
            TaskState::Idle => TaskState::Idle,
            TaskState::Spent => {
                if !every && old_rec.fired.is_some() {
                    TaskState::Spent
                } else if every {
                    // Converted from non-repeating spent task to `every`:
                    // re-evaluate fresh in the settle pass.
                    TaskState::Idle
                } else {
                    TaskState::Idle
                }
            }
            TaskState::Armed { at, due } => {
                let kept_due = match (old_row.schedule, new_row.schedule) {
                    (Schedule::AfterMoment(_), Schedule::AfterMoment(_)) => due,
                    _ => None,
                };
                if every || old_rec.fired.is_none_or(|fired| fired <= at) {
                    TaskState::Armed { at, due: kept_due }
                } else {
                    TaskState::Idle
                }
            }
            TaskState::Due { at } => {
                if !needs_client || new_row.within.is_some() {
                    // Action no longer needs a client, or gained `within`: mark
                    // armed from `at` so the next settle pass fires or owes it
                    // cleanly (a `within` task never sits in `Due`).
                    if every || old_rec.fired.is_none_or(|fired| fired <= at) {
                        TaskState::Armed { at, due: None }
                    } else {
                        TaskState::Idle
                    }
                } else if every || old_rec.fired.is_none_or(|fired| fired <= at) {
                    TaskState::Due { at }
                } else {
                    TaskState::Idle
                }
            }
        };

        let key = if new_state != TaskState::Idle && new_row.key.is_some() {
            old_rec
                .key
                .as_ref()
                .filter(|k| is_key(k) && k.measure_with(max_value_size).is_some_and(|m| m.size <= max_value_size))
                .cloned()
        } else {
            None
        };
        // If the new task has a key and the old task did not (or key was invalid),
        // reset to Idle so the settle pass evaluates the new key cleanly.
        let final_state = if new_state != TaskState::Idle && new_row.key.is_some() && key.is_none() {
            TaskState::Idle
        } else {
            new_state
        };
        let final_key = if final_state == TaskState::Idle { None } else { key };

        out.push(TaskRecord {
            state: final_state,
            fired: old_rec.fired,
            key: final_key,
        });
    }
    out
}

fn collect_task_set_asides(old_t: &Tables, new_t: &Tables, record: &Record, set_aside: &mut Vec<SetAsideEntry>) {
    for (old_idx, old_row) in old_t.tasks.iter().enumerate() {
        let Some(name) = old_t.string(old_row.name) else {
            continue;
        };
        let exists_in_new = new_t.tasks.iter().any(|row| new_t.string(row.name) == Some(name));
        if !exists_in_new
            && let Some(old_rec) = record.tasks().get(old_idx)
            && (old_rec.state != TaskState::Idle || old_rec.fired.is_some())
        {
            set_aside.push(SetAsideEntry {
                kind: SetAsideKind::TaskRemoved,
                name: name.to_owned(),
                value: Value::Text(old_rec.state.name().to_owned()),
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn adapt_owed(
    old_t: &Tables,
    new_t: &Tables,
    record: &Record,
    matched_entry: Option<EntryId>,
    new_entry: Option<EntryId>,
    new_tasks: Option<&[TaskRecord]>,
    max_value_size: u32,
    set_aside: &mut Vec<SetAsideEntry>,
) -> Owed {
    let entry = adapt_owed_entry(old_t, new_t, record, matched_entry, max_value_size, set_aside);
    let mut tasks: Vec<OwedTask> = Vec::new();
    for item in &record.owed().tasks {
        let Some(old_row) = old_t.tasks.get(item.task.index()) else {
            continue;
        };
        let task_name = old_t.string(old_row.name).unwrap_or("task");
        let matched = new_t.tasks.iter().enumerate().find_map(|(idx, new_row)| {
            if new_t.string(new_row.name) != Some(task_name) {
                return None;
            }
            let new_task_id = u32::try_from(idx).ok().map(TaskId)?;
            let new_needs_client = new_t
                .actions
                .get(new_row.action.index())
                .is_some_and(primer_plan::ActionRow::needs_client);
            if !new_needs_client || new_row.within.is_none() || new_row.phone {
                return None;
            }
            if let Some(own_entry) = crate::tasks::own_row(new_t, new_task_id, new_row)
                && new_entry != Some(own_entry)
            {
                return None;
            }
            if let Some(adapted_tasks) = new_tasks
                && !adapted_tasks
                    .get(new_task_id.index())
                    .and_then(|rec| rec.fired)
                    .is_some_and(|fired| fired >= item.from)
            {
                return None;
            }
            Some(new_task_id)
        });
        if let Some(new_task) = matched
            && !tasks.iter().any(|existing| existing.task == new_task)
        {
            tasks.push(OwedTask {
                task: new_task,
                from: item.from,
                armed: item.armed,
                due: item.due,
            });
        } else {
            set_aside.push(SetAsideEntry {
                kind: SetAsideKind::OwedDropped,
                name: task_name.to_owned(),
                value: Value::None,
            });
        }
    }
    Owed { entry, tasks }
}

fn adapt_owed_entry(
    old_t: &Tables,
    new_t: &Tables,
    record: &Record,
    matched_entry: Option<EntryId>,
    max_value_size: u32,
    set_aside: &mut Vec<SetAsideEntry>,
) -> Option<OwedEntry> {
    let owed_entry = record.owed().entry.as_ref()?;
    let old_entry = record.entry()?;
    let entry_label = entry_display_name(old_t, old_entry);
    let drop_owed = |set_aside: &mut Vec<SetAsideEntry>| {
        set_aside.push(SetAsideEntry {
            kind: SetAsideKind::OwedDropped,
            name: entry_label.clone(),
            value: Value::Record(owed_entry.args.clone()),
        });
        None
    };

    let Some(new_entry) = matched_entry else {
        return drop_owed(set_aside);
    };
    let (Some(old_row), Some(new_row)) = (old_t.entries.get(old_entry.index()), new_t.entries.get(new_entry.index())) else {
        return drop_owed(set_aside);
    };
    let new_needs_client = new_t
        .actions
        .get(new_row.action.index())
        .is_some_and(primer_plan::ActionRow::needs_client);
    if !new_needs_client || new_row.within.is_none() {
        return drop_owed(set_aside);
    }
    let (Some(old_action), Some(new_action)) = (
        old_t.actions.get(old_row.action.index()),
        new_t.actions.get(new_row.action.index()),
    ) else {
        return drop_owed(set_aside);
    };
    let mut local_cuts = Vec::new();
    let old_val = Value::Record(owed_entry.args.clone());
    let Some(Value::Record(ref adapted_args)) = adapt_value(
        old_t,
        old_action.params,
        new_t,
        new_action.params,
        &old_val,
        &entry_label,
        &mut local_cuts,
    ) else {
        return drop_owed(set_aside);
    };
    let adapted_args = adapted_args.clone();
    if !new_t.fits_fields_with(&adapted_args, new_action.params, max_value_size) {
        return drop_owed(set_aside);
    }
    set_aside.extend(local_cuts);
    Some(OwedEntry {
        args: adapted_args,
        from: owed_entry.from,
    })
}

fn collect_owed_set_asides(old_t: &Tables, new_t: &Tables, record: &Record, max_value_size: u32, set_aside: &mut Vec<SetAsideEntry>) {
    let matched_entry = record.entry().and_then(|entry| remap_entry(old_t, new_t, entry));
    let new_entry = matched_entry.or_else(|| (!new_t.entries.is_empty()).then_some(EntryId(0)));
    let _ = adapt_owed(old_t, new_t, record, matched_entry, new_entry, None, max_value_size, set_aside);
}

fn adapt_mutations(old_plan: &Plan, new_plan: &Plan, record: &Record) -> Vec<MutationRecord> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let max_value_size = new_plan.limits().max_value_size;
    let mut held_total: usize = 0;
    let mut out = Vec::with_capacity(new_t.mutations.len());

    for (new_idx, new_row) in new_t.mutations.iter().enumerate() {
        let mut rec = MutationRecord::default();
        let Some(name) = new_t.string(new_row.name) else {
            out.push(rec);
            continue;
        };
        let Some((old_idx, old_row)) = old_t
            .mutations
            .iter()
            .enumerate()
            .find(|(_, row)| old_t.string(row.name) == Some(name))
        else {
            out.push(rec);
            continue;
        };
        let Some(old_rec) = record.mutations().get(old_idx) else {
            out.push(rec);
            continue;
        };
        if let Some(old_val) = &old_rec.value {
            let mut ignored = Vec::new();
            if let Some(adapted) = adapt_value(old_t, old_row.ty, new_t, new_row.ty, old_val, name, &mut ignored)
                && adapted.measure_with(max_value_size).is_some_and(|m| m.admitted_inside_some_with(max_value_size))
                && new_t.fits_with(&adapted, new_row.ty, max_value_size)
            {
                rec.value = Some(adapted);
            }
        }
        if let Some(failure) = &old_rec.failure
            && failure.measure().is_some()
        {
            rec.failure = Some(failure.clone());
        }
        if let Ok(new_mut_idx) = u32::try_from(new_idx) {
            let new_mut = primer_plan::MutationId(new_mut_idx);
            let mut mapped_out = Vec::new();
            for item in &old_rec.out {
                if held_total >= MAX_OUT as usize {
                    break;
                }
                if let Some(new_ext) = find_extern(old_t, new_t, item.ext)
                    && new_plan.sends_into(new_ext, new_mut)
                {
                    mapped_out.push(Out {
                        id: item.id,
                        ext: new_ext,
                    });
                    held_total = held_total.saturating_add(1);
                }
            }
            let shape_ok = match new_row.mode {
                primer_plan::Mode::Parallel => true,
                primer_plan::Mode::Drop | primer_plan::Mode::Newest | primer_plan::Mode::Queue => {
                    mapped_out.len() <= 1
                }
            };
            if shape_ok {
                rec.out = mapped_out;
                if new_row.mode == primer_plan::Mode::Queue && !rec.out.is_empty() {
                    for wait in &old_rec.waiting {
                        if held_total >= MAX_OUT as usize {
                            break;
                        }
                        let Some(new_ext) = find_extern(old_t, new_t, wait.ext) else {
                            continue;
                        };
                        if !new_plan.sends_into(new_ext, new_mut) {
                            continue;
                        }
                        let (Some(old_ext_row), Some(new_ext_row)) =
                            (old_t.externs.get(wait.ext.index()), new_t.externs.get(new_ext.index()))
                        else {
                            continue;
                        };
                        let mut ignored = Vec::new();
                        if let Some(Value::Record(ref args)) = adapt_value(
                            old_t,
                            old_ext_row.params,
                            new_t,
                            new_ext_row.params,
                            &Value::Record(wait.arguments.clone()),
                            name,
                            &mut ignored,
                        ) && new_t.fits_fields_with(args, new_ext_row.params, max_value_size)
                            && send_size_with(args, max_value_size).is_some_and(|s| s <= max_value_size)
                        {
                            rec.waiting.push(Waiting {
                                ext: new_ext,
                                arguments: args.clone(),
                            });
                            held_total = held_total.saturating_add(1);
                        }
                    }
                }
            }
        }
        out.push(rec);
    }
    out
}

fn adapt_reads(old_t: &Tables, new_plan: &Plan, record: &Record, move_now: Moment) -> Vec<ReadRecord> {
    let new_t = new_plan.tables();
    let max_value_size = new_plan.limits().max_value_size;
    let mut out = Vec::with_capacity(new_t.reads.len());
    for (new_idx, new_row) in new_t.reads.iter().enumerate() {
        let mut rec = ReadRecord::default();
        let Ok(new_read_u32) = u32::try_from(new_idx) else {
            out.push(rec);
            continue;
        };
        let new_read_id = ReadId(new_read_u32);
        let Some(name) = new_t.string(new_row.name) else {
            out.push(rec);
            continue;
        };
        let Some((old_idx, old_row)) = old_t
            .reads
            .iter()
            .enumerate()
            .find(|(_, row)| old_t.string(row.name) == Some(name))
        else {
            out.push(rec);
            continue;
        };
        let Ok(old_read_u32) = u32::try_from(old_idx) else {
            out.push(rec);
            continue;
        };
        let old_read_id = ReadId(old_read_u32);
        let (Some(old_source), Some(new_source)) = (old_t.externs.get(old_row.source.index()), new_t.externs.get(new_row.source.index())) else {
            out.push(rec);
            continue;
        };
        if old_t.string(old_source.name) != new_t.string(new_source.name) {
            out.push(rec);
            continue;
        }
        let (Some(old_ans_ty), Some(new_ans_ty)) = (old_t.read_answer(old_read_id), new_t.read_answer(new_read_id)) else {
            out.push(rec);
            continue;
        };
        let Some(old_rec) = record.reads().get(old_idx) else {
            out.push(rec);
            continue;
        };
        if let (Some(old_val), Some(old_args)) = (&old_rec.value, &old_rec.answers) {
            let mut ignored = Vec::new();
            if let Some(new_val) = adapt_value(old_t, old_ans_ty, new_t, new_ans_ty, old_val, name, &mut ignored)
                && new_val.measure_with(max_value_size).is_some_and(|m| m.admitted_inside_some_with(max_value_size))
                && new_t.fits_with(&new_val, new_ans_ty, max_value_size)
                && let Some(new_args) =
                    adapt_value(old_t, old_source.params, new_t, new_source.params, old_args, name, &mut ignored)
                && new_args.measure_with(max_value_size).is_some()
                && matches!(&new_args, Value::Record(fields) if new_t.fits_fields_with(fields, new_source.params, max_value_size))
            {
                rec.value = Some(new_val);
                rec.answers = Some(new_args);
            }
        }
        if let (Some(failure), Some(old_args)) = (&old_rec.failure, &old_rec.failed_for)
            && failure.measure().is_some()
        {
            let mut ignored = Vec::new();
            if let Some(new_args) =
                adapt_value(old_t, old_source.params, new_t, new_source.params, old_args, name, &mut ignored)
                && new_args.measure_with(max_value_size).is_some()
                && matches!(&new_args, Value::Record(fields) if new_t.fits_fields_with(fields, new_source.params, max_value_size))
            {
                rec.failure = Some(failure.clone());
                rec.failed_for = Some(new_args);
            }
        }
        rec.refresh = old_rec.refresh;
        // Adapt retry state only when the new read keeps a retry policy, the
        // carried attempt count fits within the new `max_attempts`, and
        // `retry_for` adapts cleanly. Stale `retry_at <= move_now` is dropped
        // so the moved record remains settled and dispatches promptly.
        if let Some(new_policy) = new_row.retry
            && old_rec.retry_attempts > 0
            && old_rec.retry_attempts <= new_policy.max_attempts
            && let Some(old_retry_for) = &old_rec.retry_for
        {
            let mut ignored = Vec::new();
            if let Some(new_args) =
                adapt_value(old_t, old_source.params, new_t, new_source.params, old_retry_for, name, &mut ignored)
                && new_args.measure_with(max_value_size).is_some()
                && matches!(&new_args, Value::Record(fields) if new_t.fits_fields_with(fields, new_source.params, max_value_size))
            {
                rec.retry_attempts = old_rec.retry_attempts;
                rec.retry_for = Some(new_args);
                rec.retry_at = old_rec.retry_at.filter(|at| *at > move_now);
            }
        }
        out.push(rec);
    }
    out
}

fn adapt_stamps(old_t: &Tables, new_t: &Tables, record: &Record) -> Vec<Option<Moment>> {
    let mut stamps = Vec::with_capacity(new_t.derives.len());
    for new_row in &new_t.derives {
        if !new_row.fact {
            stamps.push(None);
            continue;
        }
        let Some(name) = new_t.string(new_row.name) else {
            stamps.push(None);
            continue;
        };
        let found = old_t
            .derives
            .iter()
            .enumerate()
            .find(|(_, row)| row.fact && old_t.string(row.name) == Some(name))
            .and_then(|(idx, _)| record.stamps().get(idx).copied().flatten());
        stamps.push(found);
    }
    stamps
}

/// Adapt a single [`KnownItem`] (such as `Said::Told`) from `old_t` to `new_t`,
/// matching facts and resources by name and adapting values recursively.
/// Returns `None` if the named fact or resource no longer exists in `new_t` or
/// its value no longer fits `new_t`.
pub fn adapt_known_item(old_t: &Tables, new_t: &Tables, item: &KnownItem) -> Option<KnownItem> {
    adapt_known_item_with(old_t, new_t, item, MAX_VALUE_SIZE)
}

/// Like [`adapt_known_item`], enforcing an explicit `max_value_size` cap (such
/// as `PlanLimits::workspace_tool().max_value_size`).
pub fn adapt_known_item_with(
    old_t: &Tables,
    new_t: &Tables,
    item: &KnownItem,
    max_value_size: u32,
) -> Option<KnownItem> {
    match item {
        KnownItem::Fact {
            fact: KnownFact::Here | KnownFact::Clear,
            ..
        } => Some(item.clone()),
        KnownItem::Fact {
            fact: KnownFact::Fact(old_fact),
            value,
            changed,
            became_true,
        } => {
            let old_row = old_t.facts.get(old_fact.index())?;
            let name = old_t.string(old_row.name)?;
            let (new_idx, new_row) = new_t
                .facts
                .iter()
                .enumerate()
                .find(|(_, row)| new_t.string(row.name) == Some(name))?;
            let new_fact = FactId(u32::try_from(new_idx).ok()?);
            let mut ignored = Vec::new();
            let mut budget = max_value_size;
            let adapted = adapt_value_within(old_t, old_row.ty, new_t, new_row.ty, value, name, &mut ignored, &mut budget)?;
            let _ = adapted.measure_with(max_value_size)?;
            if !new_t.fits_with(&adapted, new_row.ty, max_value_size) {
                return None;
            }
            let boolean = is_boolean(new_t, new_row.ty);
            let new_became_true = if boolean {
                became_true.map(|bt| bt.min(*changed))
            } else {
                None
            };
            if !fact_holds(boolean, &adapted, Some(*changed), new_became_true) {
                return None;
            }
            Some(KnownItem::Fact {
                fact: KnownFact::Fact(new_fact),
                value: adapted,
                changed: *changed,
                became_true: new_became_true,
            })
        }
        KnownItem::Resource {
            resource,
            state,
            changed,
        } => {
            let old_row = old_t.resources.get(resource.index())?;
            let name = old_t.string(old_row.name)?;
            let (new_idx, new_row) = new_t
                .resources
                .iter()
                .enumerate()
                .find(|(_, row)| new_t.string(row.name) == Some(name))?;
            let new_resource = ResourceId(u32::try_from(new_idx).ok()?);
            let new_state = match state {
                ResourceState::Loading => ResourceState::Loading,
                ResourceState::Failed => ResourceState::Failed,
                ResourceState::Open => ResourceState::Open,
                ResourceState::Ready(val) => {
                    let mut ignored = Vec::new();
                    let mut budget = max_value_size;
                    let adapted = adapt_value_within(old_t, old_row.ty, new_t, new_row.ty, val, name, &mut ignored, &mut budget)?;
                    let _ = adapted.measure_with(max_value_size)?;
                    if !new_t.fits_with(&adapted, new_row.ty, max_value_size) {
                        return None;
                    }
                    ResourceState::Ready(adapted)
                }
            };
            Some(KnownItem::Resource {
                resource: new_resource,
                state: new_state,
                changed: *changed,
            })
        }
    }
}

/// Adapt `Said::Saved` root slot writes from `old_plan` to `new_plan`, matching
/// slots by name (skipping internal router slots), preserving first-entry-wins
/// semantics per source slot, and keeping only values that `could_be_given` on
/// `new_plan`.
pub fn adapt_saved_slots(old_plan: &Plan, new_plan: &Plan, slots: &[(SlotId, Value)]) -> Vec<(SlotId, Value)> {
    let old_t = old_plan.tables();
    let new_t = new_plan.tables();
    let max_value_size = new_plan.limits().max_value_size;
    let old_router = old_plan.router_slot();
    let new_router = new_plan.router_slot();
    let mut seen = vec![false; old_t.slots.len()];
    let mut out = Vec::new();
    for (old_slot, val) in slots {
        let Some(slot_seen) = seen.get_mut(old_slot.index()) else {
            continue;
        };
        if core::mem::replace(slot_seen, true) || old_router == Some(*old_slot) {
            continue;
        }
        if !crate::could_be_given(old_plan, *old_slot, val) {
            continue;
        }
        let Some(old_row) = old_t.slots.get(old_slot.index()) else {
            continue;
        };
        let Some(name) = old_t.string(old_row.name) else {
            continue;
        };
        let Some((new_idx, new_row)) = new_t.slots.iter().enumerate().find(|(idx, row)| {
            new_router.map(SlotId::index) != Some(*idx) && new_t.string(row.name) == Some(name)
        }) else {
            continue;
        };
        let Ok(new_idx_u32) = u32::try_from(new_idx) else {
            continue;
        };
        let new_slot = SlotId(new_idx_u32);
        let mut ignored = Vec::new();
        let mut budget = max_value_size;
        let Some(adapted) = adapt_value_within(old_t, old_row.ty, new_t, new_row.ty, val, name, &mut ignored, &mut budget) else {
            continue;
        };
        if crate::could_be_given(new_plan, new_slot, &adapted) {
            out.push((new_slot, adapted));
        }
    }
    out
}

/// Adapt `Said::Start` argument fields from `old_entry`'s action parameters in
/// `old_t` to `new_entry`'s action parameters in `new_t`.
pub fn adapt_start_fields(
    old_t: &Tables,
    new_t: &Tables,
    old_entry: EntryId,
    new_entry: EntryId,
    fields: &[Value],
) -> Option<Vec<Value>> {
    let old_row = old_t.entries.get(old_entry.index())?;
    let new_row = new_t.entries.get(new_entry.index())?;
    let old_action = old_t.actions.get(old_row.action.index())?;
    let new_action = new_t.actions.get(new_row.action.index())?;
    let mut ignored = Vec::new();
    let mut budget = MAX_SENDS_SIZE.saturating_add(1);
    let Value::Record(ref adapted) = adapt_value_within(
        old_t,
        old_action.params,
        new_t,
        new_action.params,
        &Value::Record(fields.to_vec()),
        old_t.string(old_action.name).unwrap_or_default(),
        &mut ignored,
        &mut budget,
    )?
    else {
        return None;
    };
    let adapted = adapted.clone();
    if !new_t.fits_fields(&adapted, new_action.params) {
        return None;
    }
    Some(adapted)
}

/// Structural type equality between `old_ty` in `old_t` and `new_ty` in
/// `new_t` (bounded recursion depth) used to prefer an identical-signature
/// overload when multiple extern rows share `(name, place, source, by)`.
fn same_type_structure(old_t: &Tables, old_ty: TypeId, new_t: &Tables, new_ty: TypeId, depth: u8) -> bool {
    if depth >= 32 {
        return false;
    }
    let (Some(old_kind), Some(new_kind)) = (old_t.type_kind(old_ty), new_t.type_kind(new_ty)) else {
        return false;
    };
    match (old_kind, new_kind) {
        (TypeKind::Number, TypeKind::Number)
        | (TypeKind::Boolean, TypeKind::Boolean)
        | (TypeKind::Text, TypeKind::Text)
        | (TypeKind::Duration, TypeKind::Duration)
        | (TypeKind::Moment, TypeKind::Moment) => true,
        (TypeKind::Enum { .. }, TypeKind::Enum { .. }) => {
            old_t.enum_words(old_ty).is_some() && old_t.enum_words(old_ty) == new_t.enum_words(new_ty)
        }
        (TypeKind::Optional(a), TypeKind::Optional(b)) | (TypeKind::List(a), TypeKind::List(b)) => {
            same_type_structure(old_t, *a, new_t, *b, depth.saturating_add(1))
        }
        (TypeKind::Shape { .. }, TypeKind::Shape { .. }) => {
            let (Some(old_fields), Some(new_fields)) = (old_t.fields_of(old_ty), new_t.fields_of(new_ty)) else {
                return false;
            };
            if old_fields.len() != new_fields.len() {
                return false;
            }
            old_fields.iter().all(|of| {
                let Some(name) = old_t.string(of.name) else {
                    return false;
                };
                new_fields.iter().any(|nf| {
                    new_t.string(nf.name) == Some(name)
                        && same_type_structure(old_t, of.ty, new_t, nf.ty, depth.saturating_add(1))
                })
            })
        }
        (TypeKind::Map { key: ok, value: ov }, TypeKind::Map { key: nk, value: nv }) => {
            same_type_structure(old_t, *ok, new_t, *nk, depth.saturating_add(1))
                && same_type_structure(old_t, *ov, new_t, *nv, depth.saturating_add(1))
        }
        (TypeKind::TaggedEnum { .. }, TypeKind::TaggedEnum { .. }) => {
            let (Some(old_variants), Some(new_variants)) = (old_t.variants_of(old_ty), new_t.variants_of(new_ty)) else {
                return false;
            };
            if old_variants.len() != new_variants.len() {
                return false;
            }
            old_variants.iter().all(|ov| {
                let Some(vname) = old_t.string(ov.name) else {
                    return false;
                };
                let Some((_, nv)) = new_t.find_variant(new_ty, vname) else {
                    return false;
                };
                let (Some(of), Some(nf)) = (
                    old_t.variant_fields_range(ov.fields),
                    new_t.variant_fields_range(nv.fields),
                ) else {
                    return false;
                };
                if of.len() != nf.len() {
                    return false;
                }
                of.iter().all(|old_f| {
                    let Some(fname) = old_t.string(old_f.name) else {
                        return false;
                    };
                    nf.iter().any(|new_f| {
                        new_t.string(new_f.name) == Some(fname)
                            && same_type_structure(old_t, old_f.ty, new_t, new_f.ty, depth.saturating_add(1))
                    })
                })
            })
        }
        _ => false,
    }
}

/// Adapt a single told [`Sent`] from `old_t` to `new_plan`, matching its extern
/// by semantic identity (`name`, `place`, `source`, `by`) and selecting an
/// unambiguous compatible overload signature (preferring an identical parameter
/// shape, then lossless widening, then a unique compatible fallback), adapting
/// arguments, and strictly preserving `cause` task provenance.
pub fn adapt_sent(old_t: &Tables, new_plan: &Plan, sent: &Sent) -> Option<Sent> {
    let new_t = new_plan.tables();
    let old_row = old_t.externs.get(sent.send.index())?;
    let name = old_t.string(old_row.name)?;
    let cause = match sent.cause {
        Some(cause) => Some(remap_cause(old_t, new_t, cause)?),
        None => None,
    };

    let mut tier1: Vec<(ExternId, Vec<Value>)> = Vec::new();
    let mut tier2: Vec<(ExternId, Vec<Value>)> = Vec::new();
    let mut tier3: Vec<(ExternId, Vec<Value>)> = Vec::new();

    for (idx, new_row) in new_t.externs.iter().enumerate() {
        if new_t.string(new_row.name) != Some(name)
            || new_row.place != old_row.place
            || new_row.source != old_row.source
            || !same_answered_by(old_t, old_row.by, new_t, new_row.by)
        {
            continue;
        }
        let Ok(idx_u32) = u32::try_from(idx) else {
            continue;
        };
        let new_ext = ExternId(idx_u32);
        if !new_plan.writes_send(new_ext) {
            continue;
        }
        let mut cuts = Vec::new();
        let mut budget = MAX_SENDS_SIZE.saturating_add(1);
        let Some(Value::Record(ref fields)) = adapt_value_within(
            old_t,
            old_row.params,
            new_t,
            new_row.params,
            &Value::Record(sent.fields.clone()),
            name,
            &mut cuts,
            &mut budget,
        ) else {
            continue;
        };
        let fields = fields.clone();
        let max_value_size = new_plan.limits().max_value_size;
        if !new_t.fits_fields_with(&fields, new_row.params, max_value_size) {
            continue;
        }
        // Each field must fit `max_value_size` individually, while the aggregate
        // across all fields of a send is bounded by `MAX_SENDS_SIZE` (matching
        // `send_size_with` and the machine's send queue rules).
        if !fields
            .iter()
            .all(|field| field.measure_with(max_value_size).is_some_and(|m| m.size <= max_value_size))
        {
            continue;
        }
        if send_size_with(&fields, max_value_size).is_none_or(|size| size > MAX_SENDS_SIZE) {
            continue;
        }

        if same_type_structure(old_t, old_row.params, new_t, new_row.params, 0) {
            tier1.push((new_ext, fields));
        } else if cuts.is_empty() {
            tier2.push((new_ext, fields));
        } else {
            tier3.push((new_ext, fields));
        }
    }

    let chosen = if !tier1.is_empty() {
        (tier1.len() == 1).then(|| tier1.pop()).flatten()?
    } else if !tier2.is_empty() {
        (tier2.len() == 1).then(|| tier2.pop()).flatten()?
    } else if tier3.len() == 1 {
        tier3.pop()?
    } else {
        return None;
    };

    Some(Sent {
        id: sent.id,
        send: chosen.0,
        fields: chosen.1,
        cause,
    })
}

fn adapt_sends(old_t: &Tables, new_plan: &Plan, record: &Record) -> (Vec<Sent>, u32) {
    let max_value_size = new_plan.limits().max_value_size;
    let mut out = Vec::new();
    let mut total_size: u32 = 0;
    for sent in record.sends() {
        if out.len() >= MAX_SENDS as usize {
            break;
        }
        let Some(adapted) = adapt_sent(old_t, new_plan, sent) else {
            continue;
        };
        let Some(size) = send_size_with(&adapted.fields, max_value_size) else {
            continue;
        };
        let next_total = total_size.saturating_add(size);
        if next_total > MAX_SENDS_SIZE {
            continue;
        }
        total_size = next_total;
        out.push(adapted);
    }
    (out, total_size)
}

fn adapt_held_exposures(
    old_t: &Tables,
    new_plan: &Plan,
    record: &Record,
    sends_count: usize,
    sends_size: u32,
) -> (Vec<HeldExposure>, u32) {
    let new_t = new_plan.tables();
    let max_value_size = new_plan.limits().max_value_size;
    let mut out = Vec::new();
    let mut held_size: u32 = 0;
    for entry in record.held_exposures() {
        if sends_count.saturating_add(out.len()) >= MAX_SENDS as usize {
            break;
        }
        let Some(new_read) = find_read(old_t, new_t, entry.read) else {
            continue;
        };
        let Some(new_ext) = find_extern(old_t, new_t, entry.send) else {
            continue;
        };
        if !new_plan.writes_send(new_ext) {
            continue;
        }
        let (Some(old_row), Some(new_row)) = (old_t.externs.get(entry.send.index()), new_t.externs.get(new_ext.index())) else {
            continue;
        };
        let mut ignored = Vec::new();
        let Some(Value::Record(ref fields)) = adapt_value(
            old_t,
            old_row.params,
            new_t,
            new_row.params,
            &Value::Record(entry.fields.clone()),
            old_t.string(old_row.name).unwrap_or_default(),
            &mut ignored,
        ) else {
            continue;
        };
        let fields = fields.clone();
        if !new_t.fits_fields_with(&fields, new_row.params, max_value_size) {
            continue;
        }
        let Some(size) = send_size_with(&fields, max_value_size) else {
            continue;
        };
        if sends_size.saturating_add(held_size).saturating_add(size) > MAX_SENDS_SIZE {
            continue;
        }
        let cause = entry.cause.and_then(|cause| remap_cause(old_t, new_t, cause));
        held_size = held_size.saturating_add(size);
        out.push(HeldExposure {
            read: new_read,
            send: new_ext,
            fields,
            cause,
        });
    }
    (out, held_size)
}

fn remap_cause(old_t: &Tables, new_t: &Tables, cause: Cause) -> Option<Cause> {
    let name = task_name(old_t, cause.task)?;
    let idx = new_t
        .tasks
        .iter()
        .position(|row| new_t.string(row.name) == Some(name))?;
    let task = TaskId(u32::try_from(idx).ok()?);
    Some(Cause { task, ..cause })
}

fn same_answered_by(old_t: &Tables, old_by: primer_plan::AnsweredBy, new_t: &Tables, new_by: primer_plan::AnsweredBy) -> bool {
    match (old_by, new_by) {
        (primer_plan::AnsweredBy::App, primer_plan::AnsweredBy::App)
        | (primer_plan::AnsweredBy::Steps, primer_plan::AnsweredBy::Steps) => true,
        (primer_plan::AnsweredBy::Library(a), primer_plan::AnsweredBy::Library(b)) => {
            old_t.string(a).is_some() && old_t.string(a) == new_t.string(b)
        }
        (
            primer_plan::AnsweredBy::Function { tool: a_tool, function: a_fn },
            primer_plan::AnsweredBy::Function { tool: b_tool, function: b_fn },
        ) => {
            old_t.string(a_tool).is_some()
                && old_t.string(a_tool) == new_t.string(b_tool)
                && old_t.string(a_fn).is_some()
                && old_t.string(a_fn) == new_t.string(b_fn)
        }
        _ => false,
    }
}

fn find_extern(old_t: &Tables, new_t: &Tables, old_ext: ExternId) -> Option<ExternId> {
    let old_row = old_t.externs.get(old_ext.index())?;
    let name = old_t.string(old_row.name)?;
    let idx = new_t.externs.iter().position(|row| {
        new_t.string(row.name) == Some(name)
            && row.place == old_row.place
            && row.source == old_row.source
            && same_answered_by(old_t, old_row.by, new_t, row.by)
    })?;
    u32::try_from(idx).ok().map(ExternId)
}

fn find_read(old_t: &Tables, new_t: &Tables, old_read: ReadId) -> Option<ReadId> {
    let name = old_t.reads.get(old_read.index()).and_then(|row| old_t.string(row.name))?;
    let idx = new_t
        .reads
        .iter()
        .position(|row| new_t.string(row.name) == Some(name))?;
    u32::try_from(idx).ok().map(ReadId)
}

fn fact_name(t: &Tables, id: primer_plan::FactId) -> Option<&str> {
    t.facts.get(id.index()).and_then(|row| t.string(row.name))
}

fn task_name(t: &Tables, id: TaskId) -> Option<&str> {
    t.tasks.get(id.index()).and_then(|row| t.string(row.name))
}

fn entry_display_name(t: &Tables, entry: EntryId) -> String {
    let Some(row) = t.entries.get(entry.index()) else {
        return format!("entry:{}", entry.0);
    };
    match row.on {
        On::Event(ev) => t.string(ev).unwrap_or("event").to_owned(),
        On::Becomes(fact) => format!("becomes:{}", fact_name(t, fact).unwrap_or("fact")),
        On::BecomesNot(fact) => format!("becomes_not:{}", fact_name(t, fact).unwrap_or("fact")),
        On::Api => t
            .actions
            .get(row.action.index())
            .and_then(|action| t.string(action.name))
            .unwrap_or("api")
            .to_owned(),
        On::Rest(Some(task)) => task_name(t, task).unwrap_or("rest").to_owned(),
        On::Rest(None) => "rest".to_owned(),
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod tests {
    use primer_plan::{Builder, Number, Place, Provides, TaskSchedule};

    use super::*;
    use crate::{Event, EventKind, RecordId, Side, View, load_plan, step};

    fn load(tables: Tables) -> Plan {
        let provides = Provides::nothing().performing(
            tables
                .externs
                .iter()
                .map(|row| (tables.string(row.name).unwrap().to_owned(), row.place)),
        );
        load_plan(tables, &provides).unwrap()
    }

    #[test]
    fn can_move_requires_unended_and_closed_record() {
        let mut b = Builder::new("app", "exp", 1);
        let noop = b.action("noop", &[], &[], |_| {});
        let entry = b.entry(noop, &[]);
        b.entry_on_event(entry, Place::Server, "go");
        b.task("hold", |e| { e.boolean(true); }, TaskSchedule::After(10_000), noop);
        let plan_with_task = load(b.finish());

        let rec = Record::new(&plan_with_task, RecordId(1)).unwrap();
        assert!(can_move(&rec), "unstarted closed record can move");

        let started = step(
            &plan_with_task,
            rec,
            View::default(),
            Event {
                now: Moment(100),
                side: Side::Server,
                plan: plan_with_task.name(),
                generation: 0,
                kind: EventKind::Start { entry: EntryId(0), fields: Vec::new() },
            },
        )
        .record;
        assert!(can_move(&started), "started closed armed record can move");

        let mut open_saved = started.save();
        open_saved.open = true;
        let open_rec = Record::load(&plan_with_task, open_saved).unwrap();
        assert!(!can_move(&open_rec), "open record must not move");

        let mut b_end = Builder::new("app", "exp", 1);
        let noop2 = b_end.action("noop", &[], &[], |_| {});
        let entry2 = b_end.entry(noop2, &[]);
        b_end.entry_on_event(entry2, Place::Server, "go");
        let plan_ends = load(b_end.finish());
        let ended_rec = step(
            &plan_ends,
            Record::new(&plan_ends, RecordId(1)).unwrap(),
            View::default(),
            Event {
                now: Moment(100),
                side: Side::Server,
                plan: plan_ends.name(),
                generation: 0,
                kind: EventKind::Start { entry: EntryId(0), fields: Vec::new() },
            },
        )
        .record;
        assert!(ended_rec.ended().is_some());
        assert!(!can_move(&ended_rec), "ended record must not move");
    }

    #[test]
    fn move_record_adapts_shapes_enums_lists_maps_tasks_and_bumps_generation() {
        // v1:
        // - slot `profile`: shape { name: string, old_tag: string }
        // - slot `tier`: enum { Free, Pro, Legacy }
        // - slot `strict`: shape { a: string }
        // - slot `gone`: number
        // - task `keep_once` (once) + task `shortened` (after 10_000ms) + task `dropped` (after 5_000ms)
        let v1 = {
            let mut b = Builder::new("app", "exp", 1);
            let text = b.text();
            let number = b.number();
            let profile_ty = b.shape(&[("name", text), ("old_tag", text)]);
            let tier_ty = b.enumeration(&["Free", "Pro", "Legacy"]);
            let strict_ty = b.shape(&[("a", text)]);

            let s_profile = b.slot("profile", profile_ty, |e| {
                e.text("Init").text("old").record(2);
            });
            let s_tier = b.slot("tier", tier_ty, |e| {
                e.text("Free");
            });
            let s_strict = b.slot("strict", strict_ty, |e| {
                e.text("x").record(1);
            });
            let _s_gone = b.slot("gone", number, |e| {
                e.number(9.0);
            });

            let start = b.action("start", &[], &[s_profile, s_tier, s_strict], |e| {
                e.text("Maya").text("legacy_val").record(2).store(s_profile);
                e.text("Pro").store(s_tier);
                e.text("ok").record(1).store(s_strict);
            });
            let entry = b.entry(start, &[]);
            b.entry_on_event(entry, Place::Server, "go");

            let notify = b.declare_told("notify", &[("tag", text)], Place::Server);
            let fire_once = b.action("fire_once", &[], &[], |e| {
                e.text("once").send(notify, 1);
            });
            let fire_short = b.action("fire_short", &[], &[], |e| {
                e.text("short").send(notify, 1);
            });
            let fire_drop = b.action("fire_drop", &[], &[], |e| {
                e.text("drop").send(notify, 1);
            });
            b.task("keep_once", |e| { e.boolean(true); }, TaskSchedule::Change, fire_once);
            b.task("shortened", |e| { e.boolean(true); }, TaskSchedule::After(10_000), fire_short);
            b.task("dropped", |e| { e.boolean(true); }, TaskSchedule::After(5_000), fire_drop);
            load(b.finish())
        };

        // v2:
        // - slots reordered: `strict` (new required field `b: number` -> SlotUnfit!),
        //   `tier` (reordered enum { Pro, Free } -> Pro kept!),
        //   `profile` (removed `old_tag` -> ShapeFieldCut, added `nick: option<string>` -> None!)
        // - `gone` deleted -> SlotDeleted
        // - `shortened` wait reduced to 1_000ms, `keep_once` reordered, `dropped` removed -> TaskRemoved
        let v2 = {
            let mut b = Builder::new("app", "exp", 2);
            let text = b.text();
            let number = b.number();
            let opt_text = b.optional(text);
            let profile_ty = b.shape(&[("nick", opt_text), ("name", text)]);
            let tier_ty = b.enumeration(&["Pro", "Free"]);
            let strict_ty = b.shape(&[("a", text), ("b", number)]);

            let _s_strict = b.slot("strict", strict_ty, |e| {
                e.text("default_a").number(0.0).record(2);
            });
            let _s_tier = b.slot("tier", tier_ty, |e| {
                e.text("Free");
            });
            let _s_profile = b.slot("profile", profile_ty, |e| {
                e.none().text("Default").record(2);
            });

            let start = b.action("start", &[], &[], |_| {});
            let entry = b.entry(start, &[]);
            b.entry_on_event(entry, Place::Server, "go");

            let notify = b.declare_told("notify", &[("tag", text)], Place::Server);
            let fire_short = b.action("fire_short", &[], &[], |e| {
                e.text("short").send(notify, 1);
            });
            let fire_once = b.action("fire_once", &[], &[], |e| {
                e.text("once").send(notify, 1);
            });
            b.task("shortened", |e| { e.boolean(true); }, TaskSchedule::After(1_000), fire_short);
            b.task("keep_once", |e| { e.boolean(true); }, TaskSchedule::Change, fire_once);
            load(b.finish())
        };

        let rec = Record::new(&v1, RecordId(1)).unwrap();
        let ev = Event {
            now: Moment(100),
            side: Side::Server,
            plan: v1.name(),
            generation: 0,
            kind: EventKind::Start {
                entry: EntryId(0),
                fields: Vec::new(),
            },
        };
        let step_res = step(&v1, rec, View::default(), ev);
        let rec = step_res.record;
        assert_eq!(rec.version(), 1);
        assert_eq!(rec.generation(), 0);

        let preview = preview_move(&v1, &v2, &rec);
        let outcome = move_record(&v1, &v2, &rec, Moment(2_000)).unwrap();
        assert_eq!(outcome.set_aside, preview);

        // Verify all set-aside kinds recorded cleanly.
        assert!(outcome.set_aside.iter().any(|e| {
            e.kind == SetAsideKind::ShapeFieldCut
                && e.name == "profile.old_tag"
                && e.value == Value::text("legacy_val")
        }));
        assert!(outcome.set_aside.iter().any(|e| {
            e.kind == SetAsideKind::SlotDeleted
                && e.name == "gone"
                && e.value == Value::Number(Number::new(9.0).unwrap())
        }));
        assert!(outcome.set_aside.iter().any(|e| {
            e.kind == SetAsideKind::SlotUnfit && e.name == "strict"
        }));
        assert!(outcome.set_aside.iter().any(|e| {
            e.kind == SetAsideKind::TaskRemoved && e.name == "dropped"
        }));

        // Verify moved record fields, enum remap, version/generation bump, and task states.
        let moved = outcome.record;
        assert_eq!(moved.version(), 2);
        assert_eq!(moved.generation(), 1);
        assert!(!moved.is_given());
        assert_eq!(
            moved.state().slots()[0],
            Value::Record(vec![Value::text("default_a"), Value::Number(Number::new(0.0).unwrap())])
        );
        assert_eq!(moved.state().slots()[1], Value::text("Pro"), "Pro preserved across reordered enum");
        assert_eq!(moved.state().slots()[2], Value::Record(vec![Value::None, Value::text("Maya")]));

        // `shortened` (task 0 in v2) armed at 100 with new wait 1_000:
        // - moved at 500 (before due 1_100) -> stays Armed with wake 1_100 and reloads cleanly
        // - moved at 2_000 (past due 1_100) -> settles during move_record, firing `shortened`
        //   (leaving it Spent + emitting its send) and reloads cleanly!
        let moved_early = move_record(&v1, &v2, &rec, Moment(500)).unwrap().record;
        assert_eq!(moved_early.tasks()[0].state, TaskState::Armed { at: Moment(100), due: None });
        assert_eq!(moved_early.wake(), Some(Moment(1_100)));
        assert!(Record::load(&v2, moved_early.save()).is_ok(), "early move must reload cleanly");

        // Moving with clock behind `rec.now()` (e.g. Moment(50) < Moment(100)) clamps to 100 and reloads cleanly.
        let moved_backward = move_record(&v1, &v2, &rec, Moment(50)).unwrap().record;
        assert_eq!(moved_backward.now(), Some(Moment(100)));
        assert_eq!(moved_backward.wake(), Some(Moment(1_100)));
        assert!(Record::load(&v2, moved_backward.save()).is_ok(), "backward-clock move must reload cleanly");

        // At Moment(2_000), `shortened` fired during move_record, `keep_once`
        // stayed spent without re-firing, the record ended cleanly (all tasks
        // done with no view), and `moved` reloads cleanly.
        assert_eq!(moved.tasks()[0].fired, Some(Moment(2_000)));
        assert_eq!(moved.tasks()[1].fired, Some(Moment(100)));
        assert!(moved.sends().iter().any(|s| s.fields == vec![Value::text("short")]));
        assert_eq!(
            moved.sends().iter().filter(|s| s.fields == vec![Value::text("once")]).count(),
            1,
            "keep_once must not re-fire on move"
        );
        assert!(moved.ended().is_some());
        assert!(Record::load(&v2, moved.save()).is_ok(), "settled move must reload cleanly");
    }

    #[test]
    fn find_extern_matches_by_library_identity_when_client_externs_share_a_name() {
        let build_plan = |version: u32, swap_order: bool| -> Plan {
            let mut b = Builder::new("app", "lib_move", version);
            let s_ty = b.text();
            let bool_ty = b.boolean();
            let rec_ty = b.shape(&[("ok", bool_ty)]);
            let params = [("id", s_ty)];
            let (first_lib, second_lib) = if swap_order {
                ("acme/billing", "nux/store")
            } else {
                ("nux/store", "acme/billing")
            };
            let first = b.declare_answered("purchase", &params, Place::Client, rec_ty);
            b.answered_by_library(first, first_lib);
            let second = b.declare_answered("purchase", &params, Place::Client, rec_ty);
            b.answered_by_library(second, second_lib);
            let local = b.declare_answered("purchase", &params, Place::Client, rec_ty);
            b.answered_by(local, primer_plan::AnsweredBy::App);
            let finish = b.action("finish", &[], &[], |_| {});
            let entry = b.entry(finish, &[]);
            b.entry_on_event(entry, Place::Client, "start");
            let tables = b.finish();
            load_plan(tables, &Provides::nothing().performing([("purchase", Place::Client)])).unwrap()
        };

        let v1 = build_plan(1, false);
        let v2 = build_plan(2, true);
        let t1 = v1.tables();
        let t2 = v2.tables();

        // v1: [0]=nux/store, [1]=acme/billing, [2]=App
        // v2: [0]=acme/billing, [1]=nux/store, [2]=App
        assert_eq!(find_extern(t1, t2, ExternId(0)), Some(ExternId(1)));
        assert_eq!(find_extern(t1, t2, ExternId(1)), Some(ExternId(0)));
        assert_eq!(find_extern(t1, t2, ExternId(2)), Some(ExternId(2)));
    }

    #[test]
    fn remap_entry_unambiguous_rejects_ambiguous_trigger_matches() {
        let mut b1 = Builder::new("app", "ambig", 1);
        let a_old = b1.action("old_name", &[], &[], |_| {});
        let e1 = b1.entry(a_old, &[]);
        b1.entry_on_event(e1, Place::Client, "go");
        let v1 = load(b1.finish());

        // V2 has two entries for "go" and neither retains "old_name":
        // remap_entry_unambiguous rejects as None, while remap_entry keeps
        // its legacy first-match behavior for move_record_unsettled.
        let mut b2 = Builder::new("app", "ambig", 2);
        let a_first = b2.action("first", &[], &[], |_| {});
        let a_second = b2.action("second", &[], &[], |_| {});
        let e2a = b2.entry(a_first, &[]);
        b2.entry_on_event(e2a, Place::Client, "go");
        let e2b = b2.entry(a_second, &[]);
        b2.entry_on_event(e2b, Place::Client, "go");
        let v2 = load(b2.finish());

        assert_eq!(remap_entry_unambiguous(v1.tables(), v2.tables(), EntryId(0)), None);
        assert_eq!(remap_entry(v1.tables(), v2.tables(), EntryId(0)), Some(EntryId(0)));

        // Source-side ambiguity: V1 has two entries for "go" ("first" and "second")
        // and V2 removes "second", keeping only "first". "second" must NOT fold
        // into "first" when uniqueness is required!
        let mut b3 = Builder::new("app", "ambig", 3);
        let a_only = b3.action("first", &[], &[], |_| {});
        let e3 = b3.entry(a_only, &[]);
        b3.entry_on_event(e3, Place::Client, "go");
        let v3 = load(b3.finish());

        assert_eq!(remap_entry_unambiguous(v2.tables(), v3.tables(), EntryId(0)), Some(EntryId(0)));
        assert_eq!(remap_entry_unambiguous(v2.tables(), v3.tables(), EntryId(1)), None);
    }

    #[test]
    fn adapt_sent_selects_matching_overload_and_drops_removed_task_cause() {
        let mut b1 = Builder::new("app", "overload", 1);
        let t_str1 = b1.text();
        let t_num1 = b1.number();
        let props1 = b1.shape(&[("step", t_num1)]);
        let track_with_props_v1 = b1.declare_told("track", &[("name", t_str1), ("props", props1)], Place::Server);
        b1.answered_by_library(track_with_props_v1, "nuxie/person");
        let act1 = b1.action("run", &[], &[], |a| {
            a.text("viewed").number(1.0).record(1).send(track_with_props_v1, 2);
        });
        let e1 = b1.entry(act1, &[]);
        b1.entry_on_event(e1, Place::Client, "go");
        let noop1 = b1.action("noop", &[], &[], |_| {});
        let task1 = b1.task("remind", |e| { e.boolean(true); }, primer_plan::TaskSchedule::After(60_000), noop1);
        let v1 = load(b1.finish());

        // V2 declares bare `track(name)` FIRST (ExternId(0)) and overloaded
        // `track(name, props)` SECOND (ExternId(1)), and removes task "remind".
        let mut b2 = Builder::new("app", "overload", 2);
        let t_str2 = b2.text();
        let t_num2 = b2.number();
        let props2 = b2.shape(&[("step", t_num2)]);
        let bare_v2 = b2.declare_told("track", &[("name", t_str2)], Place::Server);
        b2.answered_by_library(bare_v2, "nuxie/person");
        let with_props_v2 = b2.declare_told("track", &[("name", t_str2), ("props", props2)], Place::Server);
        b2.answered_by_library(with_props_v2, "nuxie/person");
        let act2 = b2.action("run", &[], &[], |a| {
            a.text("bare").send(bare_v2, 1);
            a.text("viewed").number(1.0).record(1).send(with_props_v2, 2);
        });
        let e2 = b2.entry(act2, &[]);
        b2.entry_on_event(e2, Place::Client, "go");
        let v2 = load(b2.finish());

        // Must match ExternId(1) preserving `props`, NOT ExternId(0) bare `track`!
        let sent_no_cause = Sent {
            id: crate::Id { record: RecordId(1), generation: 0, counter: 1 },
            send: track_with_props_v1,
            fields: vec![
                Value::text("viewed"),
                Value::Record(vec![Value::Number(Number::new(3.0).unwrap())]),
            ],
            cause: None,
        };
        let adapted = adapt_sent(v1.tables(), &v2, &sent_no_cause).expect("must match overloaded track(name, props)");
        assert_eq!(adapted.send, with_props_v2);
        assert_eq!(adapted.fields.len(), 2);

        // Task-caused send whose originating task was removed in V2 must be
        // dropped (None) rather than stripped to cause: None!
        let sent_task_cause = Sent {
            cause: Some(Cause { task: task1, armed: Moment(1_000), due: Moment(61_000), index: 0 }),
            ..sent_no_cause
        };
        assert!(adapt_sent(v1.tables(), &v2, &sent_task_cause).is_none());
    }

    #[test]
    fn adapt_saved_slots_validates_against_originating_v1_plan() {
        let mut b1 = Builder::new("app", "orig", 1);
        let t_str1 = b1.text();
        let e_v1 = b1.enumeration(&["a"]);
        let s_unsaved = b1.slot("unsaved_in_v1", t_str1, |e| { e.text(""); });
        let s_enum1 = b1.slot("tier", e_v1, |e| { e.text("a"); });
        b1.slot_saved(s_enum1);
        let act1 = b1.action("run", &[], &[], |_| {});
        let e1 = b1.entry(act1, &[]);
        b1.entry_on_event(e1, Place::Client, "go");
        let v1 = load(b1.finish());

        // V2 marks `unsaved_in_v1` as saved and adds enum case "b" to `tier`.
        let mut b2 = Builder::new("app", "orig", 2);
        let t_str2 = b2.text();
        let e_v2 = b2.enumeration(&["a", "b"]);
        let s_saved2 = b2.slot("unsaved_in_v1", t_str2, |e| { e.text(""); });
        b2.slot_saved(s_saved2);
        let s_enum2 = b2.slot("tier", e_v2, |e| { e.text("a"); });
        b2.slot_saved(s_enum2);
        let act2 = b2.action("run", &[], &[], |_| {});
        let e2 = b2.entry(act2, &[]);
        b2.entry_on_event(e2, Place::Client, "go");
        let v2 = load(b2.finish());

        let adapted = adapt_saved_slots(
            &v1,
            &v2,
            &[
                (s_unsaved, Value::text("forged")),
                (s_enum1, Value::text("b")), // invalid enum word in V1
            ],
        );
        assert!(adapted.is_empty(), "unsaved V1 slot and invalid V1 enum case must both be rejected");
    }

    #[test]
    fn adapt_sent_preserves_multi_field_send_above_max_value_size_within_max_sends_size() {
        let mut b1 = Builder::new("app", "bigsend", 1);
        let t_str = b1.text();
        let ext1 = b1.declare_told("notify", &[("a", t_str), ("b", t_str)], Place::Server);
        let act1 = b1.action("run", &[], &[], |a| {
            a.text("a").text("b").send(ext1, 2);
        });
        let e1 = b1.entry(act1, &[]);
        b1.entry_on_event(e1, Place::Client, "go");
        let v1 = load(b1.finish());

        let mut b2 = Builder::new("app", "bigsend", 2);
        let t_str2 = b2.text();
        let ext2 = b2.declare_told("notify", &[("a", t_str2), ("b", t_str2)], Place::Server);
        let act2 = b2.action("run", &[], &[], |a| {
            a.text("a").text("b").send(ext2, 2);
        });
        let e2 = b2.entry(act2, &[]);
        b2.entry_on_event(e2, Place::Client, "go");
        let v2 = load(b2.finish());

        let half_max = (MAX_VALUE_SIZE as usize).saturating_sub(100);
        let sent = Sent {
            id: crate::Id { record: RecordId(1), generation: 0, counter: 1 },
            send: ext1,
            fields: vec![Value::text("a".repeat(half_max)), Value::text("b".repeat(half_max))],
            cause: None,
        };
        assert!(send_size(&sent.fields).unwrap() > MAX_VALUE_SIZE);
        assert!(send_size(&sent.fields).unwrap() <= MAX_SENDS_SIZE);
        let adapted = adapt_sent(v1.tables(), &v2, &sent).expect("multi-field send within MAX_SENDS_SIZE must adapt");
        assert_eq!(adapted.send, ext2);
    }

    #[test]
    fn adapt_saved_slots_bounds_widened_list_expansion() {
        let mut b1 = Builder::new("app", "widen", 1);
        let num1 = b1.number();
        let item1 = b1.shape(&[("x", num1)]);
        let list1 = b1.list(item1);
        let s1 = b1.slot("items", list1, |e| { e.list(0); });
        b1.slot_saved(s1);
        let act1 = b1.action("run", &[], &[], |_| {});
        let e1 = b1.entry(act1, &[]);
        b1.entry_on_event(e1, Place::Client, "go");
        let v1 = load(b1.finish());

        // V2 adds 10 optional fields per list item so widening exceeds MAX_VALUE_SIZE.
        let mut b2 = Builder::new("app", "widen", 2);
        let num2 = b2.number();
        let opt2 = b2.optional(num2);
        let item2 = b2.shape(&[
            ("x", num2),
            ("o0", opt2), ("o1", opt2), ("o2", opt2), ("o3", opt2), ("o4", opt2),
            ("o5", opt2), ("o6", opt2), ("o7", opt2), ("o8", opt2), ("o9", opt2),
        ]);
        let list2 = b2.list(item2);
        let s2 = b2.slot("items", list2, |e| { e.list(0); });
        b2.slot_saved(s2);
        let act2 = b2.action("run", &[], &[], |_| {});
        let e2 = b2.entry(act2, &[]);
        b2.entry_on_event(e2, Place::Client, "go");
        let v2 = load(b2.finish());

        let count = (MAX_VALUE_SIZE as usize / 6).max(500);
        let big_list = Value::List((0..count).map(|_| Value::Record(vec![Value::Number(Number::new(1.0).unwrap())])).collect());
        assert!(big_list.measure().unwrap().size <= MAX_VALUE_SIZE);
        let adapted = adapt_saved_slots(&v1, &v2, &[(s1, big_list)]);
        assert!(adapted.is_empty(), "widened list exceeding MAX_VALUE_SIZE must short-circuit and drop");
    }

    #[test]
    fn move_version_adapts_tagged_enum_variants_and_rejects_removed_active_variant() {
        // v1 declares three TaggedEnum slots:
        // - `active_ok`: live variant `creating(draft: string, legacy: number)` -> survives variant reorder,
        //   field reorder, added optional field `hint: option<string>`, removed `legacy` (SetAsideKind::ShapeFieldCut),
        //   AND deleted/changed inactive variant `old_unused`.
        // - `removed_active`: live variant `removed_live(code: number)` -> variant removed in v2 -> SlotUnfit!
        // - `bad_field`: live variant `running(seconds: number)` -> `seconds` changed to `string` -> SlotUnfit!
        let v1 = {
            let mut b = Builder::new("app", "tagged_enum_move", 1);
            let text = b.text();
            let num = b.number();
            let panel1 = b.tagged_enum(&[
                ("closed", &[]),
                ("creating", &[("draft", text), ("legacy", num)]),
                ("old_unused", &[("note", text)]),
            ]);
            let live_rm1 = b.tagged_enum(&[
                ("idle", &[]),
                ("removed_live", &[("code", num)]),
            ]);
            let live_bad1 = b.tagged_enum(&[
                ("idle", &[]),
                ("running", &[("seconds", num)]),
            ]);

            let s_ok = b.slot("active_ok", panel1, |e| {
                e.text("creating").text("Notes").number(7.0).record(3);
            });
            b.slot_saved(s_ok);
            let s_rm = b.slot("removed_active", live_rm1, |e| {
                e.text("removed_live").number(42.0).record(2);
            });
            b.slot_saved(s_rm);
            let s_bad = b.slot("bad_field", live_bad1, |e| {
                e.text("running").number(9.0).record(2);
            });
            b.slot_saved(s_bad);

            let start = b.action("start", &[], &[], |_| {});
            let entry = b.entry(start, &[]);
            b.entry_on_event(entry, Place::Server, "go");
            let notify = b.declare_told("notify", &[("tag", text)], Place::Server);
            let fire = b.action("fire", &[], &[], |e| {
                e.text("alive").send(notify, 1);
            });
            b.task("keep_alive", |e| { e.boolean(true); }, TaskSchedule::After(10_000), fire);
            load(b.finish())
        };

        let v2 = {
            let mut b = Builder::new("app", "tagged_enum_move", 2);
            let text = b.text();
            let opt_text = b.optional(text);
            // Variants reordered (`creating` first), `old_unused` removed, `searching` added,
            // `creating` adds `hint: option<string>` before `draft` and removes `legacy`.
            let panel2 = b.tagged_enum(&[
                ("creating", &[("hint", opt_text), ("draft", text)]),
                ("searching", &[("q", text)]),
                ("closed", &[]),
            ]);
            // `removed_live` removed in v2!
            let live_rm2 = b.tagged_enum(&[("idle", &[])]);
            // `running.seconds` changed incompatibly from number -> string!
            let live_bad2 = b.tagged_enum(&[
                ("idle", &[]),
                ("running", &[("seconds", text)]),
            ]);

            let s_ok = b.slot("active_ok", panel2, |e| {
                e.text("closed").record(1);
            });
            b.slot_saved(s_ok);
            let s_rm = b.slot("removed_active", live_rm2, |e| {
                e.text("idle").record(1);
            });
            b.slot_saved(s_rm);
            let s_bad = b.slot("bad_field", live_bad2, |e| {
                e.text("idle").record(1);
            });
            b.slot_saved(s_bad);

            let start = b.action("start", &[], &[], |_| {});
            let entry = b.entry(start, &[]);
            b.entry_on_event(entry, Place::Server, "go");
            let notify = b.declare_told("notify", &[("tag", text)], Place::Server);
            let fire = b.action("fire", &[], &[], |e| {
                e.text("alive").send(notify, 1);
            });
            b.task("keep_alive", |e| { e.boolean(true); }, TaskSchedule::After(10_000), fire);
            load(b.finish())
        };

        let rec = Record::new(&v1, RecordId(1)).unwrap();
        let ev = Event {
            now: Moment(100),
            side: Side::Server,
            plan: v1.name(),
            generation: 0,
            kind: EventKind::Start {
                entry: EntryId(0),
                fields: Vec::new(),
            },
        };
        let rec = step(&v1, rec, View::default(), ev).record;
        let preview = preview_move(&v1, &v2, &rec);
        let outcome = move_record(&v1, &v2, &rec, Moment(2_000)).unwrap();
        assert_eq!(outcome.set_aside, preview);

        // 1. Active `creating` adapted by name: `hint` defaulted to None, `draft` preserved,
        //    `legacy` recorded as ShapeFieldCut, deleted inactive `old_unused` ignored.
        assert_eq!(
            outcome.record.state().slots()[0],
            Value::Record(vec![Value::text("creating"), Value::None, Value::text("Notes")]),
            "active variant must adapt by variant & field names across reorder"
        );
        assert!(
            outcome.set_aside.iter().any(|e| {
                e.kind == SetAsideKind::ShapeFieldCut
                    && e.name == "active_ok.creating.legacy"
                    && e.value == Value::Number(Number::new(7.0).unwrap())
            }),
            "removed active variant field must be set aside as ShapeFieldCut: {:?}",
            outcome.set_aside
        );

        // 2. Removed active variant fails adaptation -> reset to v2 default & recorded as SlotUnfit.
        assert_eq!(
            outcome.record.state().slots()[1],
            Value::Record(vec![Value::text("idle")])
        );
        assert!(
            outcome.set_aside.iter().any(|e| e.kind == SetAsideKind::SlotUnfit && e.name == "removed_active"),
            "removed live variant must trip SlotUnfit: {:?}",
            outcome.set_aside
        );

        // 3. Incompatible active payload field fails adaptation -> reset to v2 default & recorded as SlotUnfit.
        assert_eq!(
            outcome.record.state().slots()[2],
            Value::Record(vec![Value::text("idle")])
        );
        assert!(
            outcome.set_aside.iter().any(|e| e.kind == SetAsideKind::SlotUnfit && e.name == "bad_field"),
            "incompatible active variant field must trip SlotUnfit: {:?}",
            outcome.set_aside
        );

        // 4. `adapt_saved_slots` matches: adapts `active_ok` cleanly and drops the two incompatible slots.
        let adapted = adapt_saved_slots(
            &v1,
            &v2,
            &[
                (SlotId(0), Value::Record(vec![Value::text("creating"), Value::text("Notes"), Value::Number(Number::new(7.0).unwrap())])),
                (SlotId(1), Value::Record(vec![Value::text("removed_live"), Value::Number(Number::new(42.0).unwrap())])),
                (SlotId(2), Value::Record(vec![Value::text("running"), Value::Number(Number::new(9.0).unwrap())])),
            ],
        );
        assert_eq!(
            adapted,
            vec![(SlotId(0), Value::Record(vec![Value::text("creating"), Value::None, Value::text("Notes")]))]
        );
    }
}
