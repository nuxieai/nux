//! The loader's checks of the declarations of sends and sources, their
//! answer types, mutations and reads. Every reference is in range. Each loop
//! charges the loader's one work meter.
//!
//! How a declaration is sent is checked where the send is, as its body is
//! checked: a told send (`Instr::Send`) names one with no answer type, and a
//! send into a mutation (`Instr::SendInto`) one whose answer type is the
//! mutation's, or a source with none. A read names a source; a told send
//! never does, and a send into a mutation does only in a server program,
//! which has no reads. A read's answer type is its source's or its own,
//! exactly one of the two.
//!
//! A `prepared` row names a read that can be made ahead of time: one with
//! no `when` that asks a `server` source. Which reads are listed is the
//! compiler's rule; the loader does not look at a listed read's arguments.

use crate::ids::{ReadId, RowId};
use crate::limits::{MAX_MUTATIONS, PlanLimits};
use crate::load::{LoadError, LoadResult, Meter, Needs, Problem, Provides, Table, malformed, sort_work};
use crate::tables::{AnsweredBy, FunctionTarget, Mode, Place, PlanKind, Tables, TypeKind};

/// Every source, and every declaration with an answer type, that the plan
/// names is one the host performs, where it runs. A told one is not looked up: it is written
/// to the record and delivered at the next report. Each distinct name and
/// place is looked up once, however many rows repeat it.
pub(crate) fn check_needed_externs(t: &Tables, provides: &Provides, meter: &mut Meter) -> Result<(), LoadError> {
    let refuse = |row: usize, problem: Problem| LoadError::Malformed(malformed(Table::Externs, row, "name", problem));
    if t.externs.is_empty() {
        return Ok(());
    }
    meter.charge_load(t.strings.len().saturating_mul(2), Table::Externs, 0)?;
    // One mark per string and place.
    let mut looked_up = vec![[false; 2]; t.strings.len()];
    for (row, ext) in t.externs.iter().enumerate() {
        meter.charge_load(1, Table::Externs, row)?;
        // A told send is delivered, not performed; a source is always asked.
        if ext.answer.is_none() && !ext.source {
            continue;
        }
        let place = match ext.place {
            Place::Client => 0,
            Place::Server => 1,
        };
        let (Some(name), Some(seen)) = (
            t.string(ext.name),
            looked_up.get_mut(ext.name.index()).and_then(|marks| marks.get_mut(place)),
        ) else {
            return Err(refuse(row, Problem::OutOfRange));
        };
        if *seen {
            continue;
        }
        *seen = true;
        let compared = name.len().saturating_add(1).saturating_mul(provides.externs.len().max(1));
        meter.charge_load(compared, Table::Externs, row)?;
        if !provides.performs(name, ext.place) {
            return Err(LoadError::Needs(Needs::Extern {
                name: name.to_owned(),
                place: ext.place,
            }));
        }
    }
    Ok(())
}

/// In a server program, a row is answered by steps exactly when an entry
/// answers its name: a row whose name an entry answers and that is not
/// answered by steps is refused (`NotSteps`), and so is a row answered by
/// steps that no entry answers (`StepsUnanswered`). A send with steps that
/// no other send's steps call has no row in the program, so the rule is
/// about the rows there are. An Experience plan has no entry that answers a
/// send to compare with. Compared by text: the entries' names and the
/// rows' names are sorted together, an entry before the rows of its name,
/// the sort charged the longest name's length per comparison, as
/// `check_answered_once` charges, and each row's comparison its name's.
fn check_steps_rows(t: &Tables, meter: &mut Meter) -> LoadResult<()> {
    if t.header.kind != PlanKind::Server {
        return Ok(());
    }
    // An entry's name with no row, a row's with its row.
    let mut names: Vec<(&str, Option<usize>)> = Vec::new();
    for (row, entry) in t.entries.iter().enumerate() {
        meter.charge(1, Table::Entries, row)?;
        if let Some(name) = entry.answers.and_then(|answers| t.string(answers.send)) {
            names.push((name, None));
        }
    }
    for (row, ext) in t.externs.iter().enumerate() {
        meter.charge(1, Table::Externs, row)?;
        if let Some(name) = t.string(ext.name) {
            names.push((name, Some(row)));
        }
    }
    let longest = names.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
    meter.charge(sort_work(names.len()).saturating_mul(longest.saturating_add(1)), Table::Externs, 0)?;
    crate::compact_sort::sort_unstable(&mut names);
    let mut answered: Option<&str> = None;
    for (name, row) in names {
        let Some(row) = row else {
            answered = Some(name);
            continue;
        };
        meter.charge(name.len().saturating_add(1), Table::Externs, row)?;
        let steps = t.externs.get(row).is_some_and(|ext| ext.by == AnsweredBy::Steps);
        match (answered == Some(name), steps) {
            (true, false) => return meter.fail(Table::Externs, row, "by", Problem::NotSteps),
            (false, true) => return meter.fail(Table::Externs, row, "by", Problem::StepsUnanswered),
            _ => {}
        }
    }
    Ok(())
}

/// Whether `ty` is a shape type, and how many fields it has.
fn shape_len(t: &Tables, ty: crate::ids::TypeId) -> Option<u32> {
    match t.type_kind(ty)? {
        TypeKind::Shape { fields, .. } => Some(fields.len),
        _ => None,
    }
}

/// The rows of `externs`, `mutations`, `refreshes`, `reads` and `prepared`. A
/// declaration's parameters are a shape, and so is the answer type of one
/// that is not a source; a source's answer type may be any type, or none.
/// Who answers it is steps only on a `server` row, and a
/// library by a path in range and not empty; in a server program, steps
/// exactly when an entry answers its name (`check_steps_rows`). A
/// mutation's type is a shape, or in a server program, where a step asks a
/// source into one, any type; its `then` takes nothing, and
/// a `parallel` mutation has none; its refreshes are its own rows, naming
/// reads in strictly ascending order. A read names a source, and its answer
/// type is the source's or its own, never both and never neither. Its bodies
/// are checked with every other body (`load::bodies`). A `prepared` row
/// names a read with no `when` that asks a `server` source, strictly
/// ascending by read, at most one for each read.
pub(crate) fn check_extern_rows(t: &Tables, meter: &mut Meter, limits: PlanLimits) -> LoadResult<()> {
    let strings = t.strings.len();
    let types = t.types.len();

    for (row, ext) in t.externs.iter().enumerate() {
        meter.charge(1, Table::Externs, row)?;
        meter.need(ext.name.index() < strings, Table::Externs, row, "name")?;
        meter.need(ext.params.index() < types, Table::Externs, row, "params")?;
        if shape_len(t, ext.params).is_none() {
            return meter.fail(Table::Externs, row, "params", Problem::WrongKind);
        }
        if let Some(answer) = ext.answer {
            meter.need(answer.index() < types, Table::Externs, row, "answer")?;
            if !ext.source && shape_len(t, answer).is_none() {
                return meter.fail(Table::Externs, row, "answer", Problem::WrongKind);
            }
        }
        match ext.by {
            AnsweredBy::App => {}
            AnsweredBy::Steps if ext.place != Place::Server => {
                return meter.fail(Table::Externs, row, "by", Problem::StepsNotOnServer);
            }
            AnsweredBy::Steps => {}
            AnsweredBy::Library(path) => match t.string(path) {
                None => return meter.fail(Table::Externs, row, "by", Problem::OutOfRange),
                Some("") => return meter.fail(Table::Externs, row, "by", Problem::EmptyPath),
                Some(_) => {}
            },
            AnsweredBy::Function { .. } if ext.place != Place::Server => {
                return meter.fail(Table::Externs, row, "by", Problem::FunctionNotOnServer);
            }
            AnsweredBy::Function { tool, function } => {
                let Some(tool_str) = t.string(tool) else {
                    return meter.fail(Table::Externs, row, "by", Problem::OutOfRange);
                };
                let Some(fn_str) = t.string(function) else {
                    return meter.fail(Table::Externs, row, "by", Problem::OutOfRange);
                };
                meter.charge(
                    tool_str.len().saturating_add(fn_str.len()).saturating_add(1),
                    Table::Externs,
                    row,
                )?;
                if !FunctionTarget::is_valid_tool_handle(tool_str)
                    || !FunctionTarget::is_valid_function_name(fn_str)
                {
                    return meter.fail(Table::Externs, row, "by", Problem::InvalidFunctionTarget);
                }
            }
        }
    }
    check_steps_rows(t, meter)?;
    if t.reads.len() > limits.max_reads as usize {
        return meter.fail(Table::Reads, limits.max_reads as usize, "size", Problem::TooLarge);
    }
    let mut before = 0u32;
    for (row, read) in t.reads.iter().enumerate() {
        meter.charge(1, Table::Reads, row)?;
        meter.need(read.name.index() < strings, Table::Reads, row, "name")?;
        let declared = match t.externs.get(read.source.index()) {
            Some(ext) if ext.source => ext.answer,
            Some(_) => return meter.fail(Table::Reads, row, "source", Problem::WrongKind),
            None => return meter.fail(Table::Reads, row, "source", Problem::OutOfRange),
        };
        match (declared, read.answer) {
            (Some(_), None) => {}
            (None, Some(own)) => meter.need(own.index() < types, Table::Reads, row, "answer")?,
            (Some(_), Some(_)) | (None, None) => return meter.fail(Table::Reads, row, "answer", Problem::ReadAnswer),
        }
        // Worked out in row order in each pass over the derives.
        meter.need(read.position as usize <= t.derives.len(), Table::Reads, row, "position")?;
        if read.position < before {
            return meter.fail(Table::Reads, row, "position", Problem::OutOfOrder);
        }
        before = read.position;
        if let Some(retry) = read.retry
            && !retry.is_valid()
        {
            return meter.fail(Table::Reads, row, "retry", Problem::OutOfRange);
        }
    }
    if t.prepared.len() > limits.max_reads as usize {
        return meter.fail(Table::Prepared, limits.max_reads as usize, "size", Problem::TooLarge);
    }
    let mut last: Option<ReadId> = None;
    for (row, prepared) in t.prepared.iter().enumerate() {
        meter.charge(1, Table::Prepared, row)?;
        let Some(read) = t.reads.get(prepared.read.index()) else {
            return meter.fail(Table::Prepared, row, "read", Problem::OutOfRange);
        };
        // Made ahead of time, so asked always and by the server.
        let server = t.externs.get(read.source.index()).is_some_and(|ext| ext.place == Place::Server);
        if read.when.is_some() || !server {
            return meter.fail(Table::Prepared, row, "read", Problem::WrongKind);
        }
        if last.is_some_and(|last| prepared.read <= last) {
            return meter.fail(Table::Prepared, row, "read", Problem::OutOfOrder);
        }
        last = Some(prepared.read);
    }
    if t.mutations.len() > MAX_MUTATIONS as usize {
        return meter.fail(Table::Mutations, MAX_MUTATIONS as usize, "size", Problem::TooLarge);
    }
    for (row, mutation) in t.mutations.iter().enumerate() {
        meter.charge(1, Table::Mutations, row)?;
        meter.need(mutation.name.index() < strings, Table::Mutations, row, "name")?;
        meter.need(mutation.ty.index() < types, Table::Mutations, row, "type")?;
        if t.header.kind != PlanKind::Server && shape_len(t, mutation.ty).is_none() {
            return meter.fail(Table::Mutations, row, "type", Problem::WrongKind);
        }
        if let Some(then) = mutation.then {
            meter.need(then.index() < t.actions.len(), Table::Mutations, row, "then")?;
            if mutation.mode == Mode::Parallel {
                return meter.fail(Table::Mutations, row, "then", Problem::ParallelThen);
            }
            let Some(params) = t.params(then) else {
                return meter.fail(Table::Mutations, row, "then", Problem::WrongCount);
            };
            if mutation.then_takes_value {
                if params.len() != 1 {
                    return meter.fail(Table::Mutations, row, "then", Problem::WrongCount);
                }
                if params.first().is_none_or(|p| p.ty != mutation.ty) {
                    return meter.fail(Table::Mutations, row, "then", Problem::WrongKind);
                }
            } else if !params.is_empty() {
                return meter.fail(Table::Mutations, row, "then", Problem::WrongCount);
            }
        } else if mutation.then_takes_value {
            return meter.fail(Table::Mutations, row, "then_takes_value", Problem::WrongKind);
        }
        if let Some(else_action) = mutation.else_action {
            meter.need(else_action.index() < t.actions.len(), Table::Mutations, row, "else")?;
            if mutation.mode == Mode::Parallel {
                return meter.fail(Table::Mutations, row, "else", Problem::ParallelThen);
            }
            let Some(params) = t.params(else_action) else {
                return meter.fail(Table::Mutations, row, "else", Problem::WrongCount);
            };
            if mutation.else_takes_failure {
                if params.len() != 1 {
                    return meter.fail(Table::Mutations, row, "else", Problem::WrongCount);
                }
                if params.first().is_none_or(|p| !t.is_failure(p.ty)) {
                    return meter.fail(Table::Mutations, row, "else", Problem::WrongKind);
                }
            } else if !params.is_empty() {
                return meter.fail(Table::Mutations, row, "else", Problem::WrongCount);
            }
        } else if mutation.else_takes_failure {
            return meter.fail(Table::Mutations, row, "else_takes_failure", Problem::WrongKind);
        }
        meter.need(mutation.refreshes.within(t.refreshes.len()), Table::Mutations, row, "refreshes")?;
        let mut last: Option<ReadId> = None;
        for refresh in mutation.refreshes.iter() {
            meter.charge(1, Table::Mutations, row)?;
            let Some(refreshed) = t.refreshes.get(refresh.index()) else {
                return meter.fail(Table::Mutations, row, "refreshes", Problem::OutOfRange);
            };
            if refreshed.mutation.index() != row {
                return meter.fail(Table::Mutations, row, "refreshes", Problem::NotOwned);
            }
            meter.need(refreshed.read.index() < t.reads.len(), Table::Refreshes, refresh.index(), "read")?;
            if last.is_some_and(|last| refreshed.read <= last) {
                return meter.fail(Table::Mutations, row, "refreshes", Problem::OutOfOrder);
            }
            last = Some(refreshed.read);
        }
    }
    // Every refresh row is some mutation's own.
    for (row, refresh) in t.refreshes.iter().enumerate() {
        meter.charge(1, Table::Refreshes, row)?;
        let owned = t
            .mutations
            .get(refresh.mutation.index())
            .is_some_and(|mutation| {
                let start = mutation.refreshes.start as usize;
                row >= start && mutation.refreshes.end().is_some_and(|end| row < end as usize)
            });
        if !owned {
            return meter.fail(Table::Refreshes, row, "mutation", Problem::NotOwned);
        }
    }
    Ok(())
}
