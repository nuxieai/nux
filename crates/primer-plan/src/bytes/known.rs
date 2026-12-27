//! The rows of `known.rs`: resources, facts and tasks.

use super::{BytesError, R, ReadResult, TagTable, W, codes, read_code, read_id, read_rows, write_code, write_id, write_rows};
use crate::known::{FactCall, FactRow, ResourceRow, Schedule, TaskRow};

pub(super) fn write_resource(w: &mut W, row: &ResourceRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let ResourceRow {
        name,
        ty,
        from,
        host_sets,
        holder,
    } = row;
    write_id(w, *name);
    write_id(w, *ty);
    w.u8(codes::place(*from));
    w.flag(*host_sets);
    w.flag(*holder);
    Ok(())
}

pub(super) fn read_resource(r: &mut R<'_>) -> ReadResult<ResourceRow> {
    let name = read_id(r)?;
    let ty = read_id(r)?;
    let from = r.tag(TagTable::Place, codes::place_of)?;
    let host_sets = r.flag()?;
    let holder = r.flag()?;
    Ok(ResourceRow {
        name,
        ty,
        from,
        host_sets,
        holder,
    })
}

pub(super) fn write_fact(w: &mut W, row: &FactRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let FactRow { name, ty, start, holder, call } = row;
    write_id(w, *name);
    write_id(w, *ty);
    write_id(w, *start);
    w.flag(*holder);
    if let Some(call) = w.mark(*call) {
        let FactCall { library, function, params, arguments } = call;
        write_id(w, library);
        write_id(w, function);
        write_id(w, params);
        write_rows(w, arguments);
    }
    Ok(())
}

pub(super) fn read_fact(r: &mut R<'_>) -> ReadResult<FactRow> {
    let name = read_id(r)?;
    let ty = read_id(r)?;
    let start = read_id(r)?;
    let holder = r.flag()?;
    let call = r.optional(read_call)?;
    Ok(FactRow { name, ty, start, holder, call })
}

fn read_call(r: &mut R<'_>) -> ReadResult<FactCall> {
    let library = read_id(r)?;
    let function = read_id(r)?;
    let params = read_id(r)?;
    let arguments = read_rows(r)?;
    Ok(FactCall { library, function, params, arguments })
}

pub(super) fn write_task(w: &mut W, row: &TaskRow) -> Result<(), BytesError> {
    // A new field? Write it here and in the reader below, then see README.md in this folder.
    let TaskRow {
        name,
        when,
        key,
        schedule,
        action,
        phone,
        starts,
        waits,
        within,
        else_,
    } = row;
    write_id(w, *name);
    write_code(w, *when);
    if let Some(key) = w.mark(*key) {
        write_code(w, key);
    }
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match schedule {
        Schedule::After(ms) => {
            w.u8(codes::schedule::AFTER);
            w.i64(*ms);
        }
        Schedule::AfterMoment(moment) => {
            w.u8(codes::schedule::AFTER_MOMENT);
            write_code(w, *moment);
        }
        Schedule::Every(ms) => {
            w.u8(codes::schedule::EVERY);
            w.i64(*ms);
        }
        Schedule::Change => w.u8(codes::schedule::CHANGE),
    }
    write_id(w, *action);
    w.flag(*phone);
    if let Some(starts) = w.mark(*starts) {
        write_id(w, starts);
    }
    if let Some(waits) = w.mark(*waits) {
        write_code(w, waits);
    }
    if let Some(within) = w.mark(*within) {
        w.i64(within);
    }
    if let Some(else_) = w.mark(*else_) {
        write_id(w, else_);
    }
    Ok(())
}

pub(super) fn read_task(r: &mut R<'_>) -> ReadResult<TaskRow> {
    let name = read_id(r)?;
    let when = read_code(r)?;
    let key = r.optional(read_code)?;
    let schedule = match r.u8()? {
        codes::schedule::AFTER => Schedule::After(r.i64()?),
        codes::schedule::AFTER_MOMENT => Schedule::AfterMoment(read_code(r)?),
        codes::schedule::EVERY => Schedule::Every(r.i64()?),
        codes::schedule::CHANGE => Schedule::Change,
        found => return r.unknown(TagTable::Schedule, found),
    };
    let action = read_id(r)?;
    let phone = r.flag()?;
    let starts = r.optional(read_id)?;
    let waits = r.optional(read_code)?;
    let within = r.optional(R::i64)?;
    let else_ = r.optional(read_id)?;
    Ok(TaskRow {
        name,
        when,
        key,
        schedule,
        action,
        phone,
        starts,
        waits,
        within,
        else_,
    })
}
