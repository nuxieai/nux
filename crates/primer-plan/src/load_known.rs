//! The loader's checks of what a plan knows from outside and of its tasks:
//! the rows of `resources`, `facts` and `tasks`, and the `fact` mark on
//! derives. Every reference is in range; a fact's starting value fits its
//! type, and each argument of the call it answers fits its parameter; a
//! task's length is more than zero and its action takes nothing. What a
//! new record knows is measured here, so a plan that loads always
//! gives a record inside [`MAX_KNOWN_SIZE`]. Each loop charges the loader's
//! one work meter. The bodies of `when`, a key, a task's moment and its
//! waiting condition are checked with every other body, in `load.rs`.

use crate::ids::RowId;
use crate::known::{FactCall, Schedule};
use crate::limits::{MAX_KNOWN_SIZE, MAX_TASKS};
use crate::load::{LoadResult, Meter, Problem, Table};
use crate::tables::{Tables, TypeKind};
use crate::value::Value;

pub(crate) fn check_known_rows(t: &Tables, meter: &mut Meter) -> LoadResult<()> {
    let strings = t.strings.len();
    let types = t.types.len();

    for (row, derive) in t.derives.iter().enumerate() {
        meter.charge(1, Table::Derives, row)?;
        if derive.fact && !matches!(t.type_kind(derive.ty), Some(TypeKind::Boolean)) {
            return meter.fail(Table::Derives, row, "fact", Problem::WrongKind);
        }
    }
    for (row, resource) in t.resources.iter().enumerate() {
        meter.charge(1, Table::Resources, row)?;
        meter.need(resource.name.index() < strings, Table::Resources, row, "name")?;
        meter.need(resource.ty.index() < types, Table::Resources, row, "type")?;
    }
    // A new record knows `here`, `clear`, each resource loading and each
    // fact at its starting value.
    // The total is checked as each part is added, the resources first, so a
    // plan with no facts is held to it too.
    let mut known: u64 = 2u64.saturating_add(t.resources.len() as u64);
    if known > u64::from(MAX_KNOWN_SIZE) {
        let row = (MAX_KNOWN_SIZE as usize).saturating_sub(2);
        return meter.fail(Table::Resources, row, "size", Problem::TooLarge);
    }
    for (row, fact) in t.facts.iter().enumerate() {
        meter.charge(1, Table::Facts, row)?;
        meter.need(fact.name.index() < strings, Table::Facts, row, "name")?;
        meter.need(fact.ty.index() < types, Table::Facts, row, "type")?;
        let Some(start) = t.data.get(fact.start.index()) else {
            return meter.fail(Table::Facts, row, "start", Problem::OutOfRange);
        };
        // Measuring stops at the size limit, and every constant was
        // admitted by `check_size`, so this is bounded by the constant's
        // size; fitting walks no more than that.
        let size = start.measure().map_or(u32::MAX, |m| m.size);
        meter.charge((size as usize).saturating_mul(2), Table::Facts, row)?;
        if !t.fits(start, fact.ty) {
            return meter.fail(Table::Facts, row, "start", Problem::WrongKind);
        }
        known = known.saturating_add(1).saturating_add(u64::from(size));
        if known > u64::from(MAX_KNOWN_SIZE) {
            return meter.fail(Table::Facts, row, "start", Problem::TooLarge);
        }
        if let Some(call) = &fact.call {
            check_call(t, call, row, meter)?;
        }
    }
    if t.tasks.len() > MAX_TASKS as usize {
        return meter.fail(Table::Tasks, MAX_TASKS as usize, "size", Problem::TooLarge);
    }
    for (row, task) in t.tasks.iter().enumerate() {
        meter.charge(1, Table::Tasks, row)?;
        meter.need(task.name.index() < strings, Table::Tasks, row, "name")?;
        // A length is more than zero: `every` of none could never move on,
        // and an `after` of none is `change`.
        if let Schedule::After(ms) | Schedule::Every(ms) = task.schedule
            && ms <= 0
        {
            return meter.fail(Table::Tasks, row, "schedule", Problem::OutOfRange);
        }
        meter.need(task.action.index() < t.actions.len(), Table::Tasks, row, "action")?;
        // A task hands its action nothing.
        if t.params(task.action).is_none_or(|params| !params.is_empty()) {
            return meter.fail(Table::Tasks, row, "action", Problem::WrongCount);
        }
        if let Some(ms) = task.within {
            if ms <= 0 {
                return meter.fail(Table::Tasks, row, "within", Problem::OutOfRange);
            }
            if matches!(task.schedule, Schedule::Change)
                || task.phone
                || !t.actions.get(task.action.index()).is_some_and(crate::ActionRow::needs_client)
            {
                return meter.fail(Table::Tasks, row, "within", Problem::WrongKind);
            }
        }
        if let Some(else_) = task.else_ {
            if task.within.is_none() {
                return meter.fail(Table::Tasks, row, "else", Problem::NoDeadline);
            }
            meter.need(else_.index() < t.actions.len(), Table::Tasks, row, "else")?;
            if t.params(else_).is_none_or(|params| !params.is_empty()) {
                return meter.fail(Table::Tasks, row, "else", Problem::WrongCount);
            }
        }
    }
    Ok(())
}

/// The call a fact answers: its names are strings, its parameters a shape,
/// and its arguments a range of the data pool with one value for each
/// parameter, each of the parameter's type, where a parameter of type
/// `option<T>` is given a value of `T` or `none`.
fn check_call(t: &Tables, call: &FactCall, row: usize, meter: &mut Meter) -> LoadResult<()> {
    if call.library.index() >= t.strings.len() {
        return meter.fail(Table::Facts, row, "call.library", Problem::OutOfRange);
    }
    if call.function.index() >= t.strings.len() {
        return meter.fail(Table::Facts, row, "call.function", Problem::OutOfRange);
    }
    if call.params.index() >= t.types.len() {
        return meter.fail(Table::Facts, row, "call.params", Problem::OutOfRange);
    }
    let Some(params) = t.fields_of(call.params) else {
        return meter.fail(Table::Facts, row, "call.params", Problem::WrongKind);
    };
    let Some(arguments) = t.leading(call.arguments) else {
        return meter.fail(Table::Facts, row, "call.arguments", Problem::OutOfRange);
    };
    if arguments.len() != params.len() {
        return meter.fail(Table::Facts, row, "call.arguments", Problem::WrongCount);
    }
    for (argument, param) in arguments.iter().zip(params) {
        // Every constant was measured by `check_size`, so fitting walks no
        // more than its size.
        let size = argument.measure().map_or(u32::MAX, |m| m.size);
        meter.charge((size as usize).saturating_mul(2).saturating_add(1), Table::Facts, row)?;
        let fits = match (t.type_kind(param.ty), argument) {
            (Some(TypeKind::Optional(_)), Value::None) => true,
            (Some(TypeKind::Optional(inner)), argument) => t.fits(argument, *inner),
            (_, argument) => t.fits(argument, param.ty),
        };
        if !fits {
            return meter.fail(Table::Facts, row, "call.arguments", Problem::WrongKind);
        }
    }
    Ok(())
}
