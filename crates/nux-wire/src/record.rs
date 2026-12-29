//! A record as saved ([`Saved`]) and everything in it, field by field in
//! the order the crate's doc gives.
//!
//! Each writer takes its type apart with no `..` and each reader builds it
//! with every field named, so a field another change adds fails to compile
//! here until it is given a place in the form (and the format version
//! moves).

use nux_machine::{
    Ending, Failure, HeldExposure, Instance, MutationRecord, Out, Owed, OwedEntry, OwedTask, Presented, ReadRecord, RecordId, Saved,
    TaskRecord, TaskState, WebRollbackSlot, WebSurfaceWait,
};
use primer_plan::bytes::value::{self, MOST_ITEMS};
use primer_plan::limits::{
    MAX_EVENT_SIZE, MAX_MUTATIONS, MAX_OUT, MAX_PLAN_SIZE, MAX_PRESENTED, MAX_READS, MAX_ROUTE_PARAMS, MAX_SENDS,
    MAX_SENDS_SIZE, MAX_STATE_SIZE, MAX_TASKS, MAX_VALUE_SIZE,
};
use primer_plan::{EntryId, ExternId, PlanName, ReadId, RouteId, SlotId, StackRouteId, TaskId};

use crate::codes::{self, ending, task_state};
use crate::known;
use crate::part::{
    ID_BYTES, SENT_BYTES, read_cause, read_failure, read_id, read_moment, read_moment_optional, read_sent, write_cause,
    write_failure, write_id, write_moment, write_moment_optional, write_sent,
};
use crate::{Reader, Table, WireError, Writer};

/// The fewest bytes each listed part takes, so a list's length is checked
/// against the bytes left before room is made for it.
pub(crate) const PRESENTED_BYTES: usize = 4 + 8;
pub(crate) const HELD_EXPOSURE_BYTES: usize = 4 + 4 + 4 + 1;
pub(crate) const MUTATION_BYTES: usize = 1 + 1 + 4 + 4;
pub(crate) const OUT_BYTES: usize = ID_BYTES + 4;
pub(crate) const WAITING_BYTES: usize = 4 + 4;
pub(crate) const READ_BYTES_V7: usize = 7;
pub(crate) const READ_BYTES_V8: usize = 10;
pub(crate) const STAMP_BYTES: usize = 1;
pub(crate) const TASK_BYTES: usize = 3;
pub(crate) const OWED_TASK_BYTES: usize = 4 + 8 + 8 + 8;
pub(crate) const WEB_PARAM_BYTES: usize = 8;
pub(crate) const WEB_ROLLBACK_BYTES: usize = 4 + 1 + 1;

pub(crate) fn write_saved(w: &mut Writer, saved: &Saved, wire_version: u16) -> Result<(), WireError> {
    let Saved {
        plan,
        version,
        id,
        generation,
        counter,
        entry,
        slots,
        presented,
        first_shown,
        ended,
        sends,
        mutations,
        reads,
        now,
        known,
        stamps,
        tasks,
        owed,
        open,
        given,
        unsaid,
        held_exposures,
        web_wait,
    } = saved;
    w.u64(plan.0);
    w.u32(*version);
    w.u64(id.0);
    w.u32(*generation);
    w.u64(*counter);
    if let Some(entry) = w.mark(entry.as_ref()) {
        w.u32(entry.0);
    }
    value::write_list(w, "slots", slots, MAX_STATE_SIZE)?;
    w.list("presented", presented, MAX_PRESENTED, |w, shown| {
        let Presented { route, instance } = shown;
        w.u32(route.0);
        w.u64(instance.0);
        Ok(())
    })?;
    write_moment_optional(w, *first_shown);
    if let Some(ended) = w.mark(ended.as_ref()) {
        write_ending(w, ended)?;
    }
    w.list("sends", sends, MAX_SENDS, write_sent)?;
    w.list("mutations", mutations, MAX_MUTATIONS, write_mutation)?;
    if wire_version == crate::RECORD_WIRE_VERSION_V8 {
        w.list("reads", reads, MAX_READS, write_read_v8)?;
    } else {
        w.list("reads", reads, MAX_READS, write_read_v7)?;
    }
    write_moment_optional(w, *now);
    known::write_known(w, known)?;
    w.list("stamps", stamps, MAX_PLAN_SIZE, |w, stamp| {
        write_moment_optional(w, *stamp);
        Ok(())
    })?;
    w.list("tasks", tasks, MAX_TASKS, write_task)?;
    let Owed { entry: owed_entry, tasks: owed_tasks } = owed;
    if let Some(owed_entry) = w.mark(owed_entry.as_ref()) {
        let OwedEntry { args, from } = owed_entry;
        value::write_list(w, "owed arguments", args, MAX_EVENT_SIZE)?;
        write_moment(w, *from);
    }
    w.list("owed tasks", owed_tasks, MAX_TASKS, |w, item| {
        let OwedTask { task, from, armed, due } = item;
        w.u32(task.0);
        write_moment(w, *from);
        write_moment(w, *armed);
        write_moment(w, *due);
        Ok(())
    })?;
    w.flag(*open);
    w.flag(*given);
    w.flag(*unsaid);
    w.list("held exposures", held_exposures, MAX_SENDS, write_held_exposure)?;
    if let Some(wait) = w.mark(web_wait.as_ref()) {
        write_web_wait(w, wait)?;
    }
    Ok(())
}

pub(crate) fn read_saved(r: &mut Reader<'_>, wire_version: u16) -> Result<Saved, WireError> {
    let plan = PlanName(r.u64()?);
    let version = r.u32()?;
    let id = RecordId(r.u64()?);
    let generation = r.u32()?;
    let counter = r.u64()?;
    let entry = r.optional(|r| r.u32().map(EntryId))?;
    let slots = value::read_list(r, "slots", MAX_STATE_SIZE)?;
    let presented = r.list("presented", MAX_PRESENTED, PRESENTED_BYTES, |r| {
        let route = RouteId(r.u32()?);
        let instance = Instance(r.u64()?);
        Ok(Presented { route, instance })
    })?;
    let first_shown = read_moment_optional(r)?;
    let ended = r.optional(read_ending)?;
    let sends = r.list("sends", MAX_SENDS, SENT_BYTES, read_sent)?;
    let mutations = r.list("mutations", MAX_MUTATIONS, MUTATION_BYTES, read_mutation)?;
    let reads = if wire_version == crate::RECORD_WIRE_VERSION_V8 {
        r.list("reads", MAX_READS, READ_BYTES_V8, read_read_v8)?
    } else {
        r.list("reads", MAX_READS, READ_BYTES_V7, read_read_v7)?
    };
    let now = read_moment_optional(r)?;
    let known = known::read_known(r)?;
    let stamps = r.list("stamps", MAX_PLAN_SIZE, STAMP_BYTES, read_moment_optional)?;
    let tasks = r.list("tasks", MAX_TASKS, TASK_BYTES, read_task)?;
    let owed_entry = r.optional(|r| {
        let args = value::read_list(r, "owed arguments", MAX_EVENT_SIZE)?;
        let from = read_moment(r)?;
        Ok(OwedEntry { args, from })
    })?;
    let owed_tasks = r.list("owed tasks", MAX_TASKS, OWED_TASK_BYTES, |r| {
        let task = TaskId(r.u32()?);
        let from = read_moment(r)?;
        let armed = read_moment(r)?;
        let due = read_moment(r)?;
        Ok(OwedTask { task, from, armed, due })
    })?;
    let open = r.flag()?;
    let given = r.flag()?;
    let unsaid = r.flag()?;
    let held_exposures = r.list("held exposures", MAX_SENDS, HELD_EXPOSURE_BYTES, read_held_exposure)?;
    let web_wait = r.optional(read_web_wait)?;
    Ok(Saved {
        plan,
        version,
        id,
        generation,
        counter,
        entry,
        slots,
        presented,
        first_shown,
        ended,
        sends,
        mutations,
        reads,
        now,
        known,
        stamps,
        tasks,
        owed: Owed {
            entry: owed_entry,
            tasks: owed_tasks,
        },
        open,
        given,
        unsaid,
        held_exposures,
        web_wait,
    })
}

fn write_web_wait(w: &mut Writer, wait: &WebSurfaceWait) -> Result<(), WireError> {
    let WebSurfaceWait {
        route,
        params,
        query,
        rollback_slots,
    } = wait;
    w.u32(route.0);
    w.list("web wait params", params, MAX_ROUTE_PARAMS, |w, (k, v)| {
        w.text("web wait param name", k, MAX_VALUE_SIZE)?;
        w.text("web wait param value", v, MAX_VALUE_SIZE)?;
        Ok(())
    })?;
    w.text("web wait query", query, MAX_VALUE_SIZE)?;
    w.list("web wait rollback", rollback_slots, MAX_STATE_SIZE, |w, entry| {
        let WebRollbackSlot { slot, before, after } = entry;
        w.u32(slot.0);
        value::write(w, before)?;
        value::write(w, after)?;
        Ok(())
    })?;
    Ok(())
}

fn read_web_wait(r: &mut Reader<'_>) -> Result<WebSurfaceWait, WireError> {
    let route = StackRouteId(r.u32()?);
    let params = r.list("web wait params", MAX_ROUTE_PARAMS, WEB_PARAM_BYTES, |r| {
        let name = r.text("web wait param name", MAX_VALUE_SIZE)?;
        let value = r.text("web wait param value", MAX_VALUE_SIZE)?;
        Ok((name, value))
    })?;
    let query = r.text("web wait query", MAX_VALUE_SIZE)?;
    let rollback_slots = r.list("web wait rollback", MAX_STATE_SIZE, WEB_ROLLBACK_BYTES, |r| {
        let slot = SlotId(r.u32()?);
        let before = value::read(r)?;
        let after = value::read(r)?;
        Ok(WebRollbackSlot { slot, before, after })
    })?;
    Ok(WebSurfaceWait {
        route,
        params,
        query,
        rollback_slots,
    })
}

fn write_held_exposure(w: &mut Writer, held: &HeldExposure) -> Result<(), WireError> {
    let HeldExposure {
        read,
        send,
        fields,
        cause,
    } = held;
    w.u32(read.0);
    w.u32(send.0);
    value::write_list(w, "held exposure arguments", fields, MAX_SENDS_SIZE)?;
    if let Some(cause) = w.mark(cause.as_ref()) {
        write_cause(w, cause);
    }
    Ok(())
}

fn read_held_exposure(r: &mut Reader<'_>) -> Result<HeldExposure, WireError> {
    let read = ReadId(r.u32()?);
    let send = ExternId(r.u32()?);
    let fields = value::read_list(r, "held exposure arguments", MAX_SENDS_SIZE)?;
    let cause = r.optional(read_cause)?;
    Ok(HeldExposure {
        read,
        send,
        fields,
        cause,
    })
}

fn write_failure_optional(w: &mut Writer, failure: Option<&Failure>) -> Result<(), WireError> {
    match w.mark(failure) {
        Some(failure) => write_failure(w, failure),
        None => Ok(()),
    }
}

/// An ending: its number, then what its case carries.
fn write_ending(w: &mut Writer, case: &Ending) -> Result<(), WireError> {
    w.u8(codes::ending(case));
    match case {
        Ending::Finished | Ending::Exited | Ending::Unstarted => Ok(()),
        Ending::Fault(code) => {
            w.u8(codes::fault_code(*code));
            Ok(())
        }
        Ending::Answered(fields) => value::write_list(w, "answer fields", fields, MOST_ITEMS),
        Ending::Failed(failure) => write_failure(w, failure),
    }
}

fn read_ending(r: &mut Reader<'_>) -> Result<Ending, WireError> {
    Ok(match r.u8()? {
        ending::FINISHED => Ending::Finished,
        ending::EXITED => Ending::Exited,
        ending::FAULT => {
            let found = r.u8()?;
            Ending::Fault(codes::fault_code_of(found).ok_or(WireError::UnknownTag {
                table: Table::FaultCode,
                found,
            })?)
        }
        ending::ANSWERED => Ending::Answered(value::read_list(r, "answer fields", MOST_ITEMS)?),
        ending::FAILED => Ending::Failed(read_failure(r)?),
        ending::UNSTARTED => Ending::Unstarted,
        found => {
            return Err(WireError::UnknownTag {
                table: Table::Ending,
                found,
            });
        }
    })
}

/// A mutation's place: its value, its failure, its sends out, its sends
/// waiting.
fn write_mutation(w: &mut Writer, mutation: &MutationRecord) -> Result<(), WireError> {
    let MutationRecord {
        value,
        failure,
        out,
        waiting,
    } = mutation;
    value::write_optional(w, value.as_ref())?;
    write_failure_optional(w, failure.as_ref())?;
    w.list("sends out", out, MAX_OUT, |w, each| {
        let Out { id, ext } = each;
        write_id(w, id);
        w.u32(ext.0);
        Ok(())
    })?;
    w.list("sends waiting", waiting, MAX_OUT, |w, each| {
        let nux_machine::Waiting { ext, arguments } = each;
        w.u32(ext.0);
        value::write_list(w, "waiting arguments", arguments, MOST_ITEMS)
    })
}

fn read_mutation(r: &mut Reader<'_>) -> Result<MutationRecord, WireError> {
    let value = value::read_optional(r)?;
    let failure = r.optional(read_failure)?;
    let out = r.list("sends out", MAX_OUT, OUT_BYTES, |r| {
        let id = read_id(r)?;
        let ext = ExternId(r.u32()?);
        Ok(Out { id, ext })
    })?;
    let waiting = r.list("sends waiting", MAX_OUT, WAITING_BYTES, |r| {
        let ext = ExternId(r.u32()?);
        let arguments = value::read_list(r, "waiting arguments", MOST_ITEMS)?;
        Ok(nux_machine::Waiting { ext, arguments })
    })?;
    Ok(MutationRecord {
        value,
        failure,
        out,
        waiting,
    })
}

/// A read's place in v7: its answer and what it answers, its failure and what
/// it failed for, its ask out and what that was made with, and whether a
/// refresh is owed. Refuses active retry state so it is never silently dropped.
fn write_read_v7(w: &mut Writer, read: &ReadRecord) -> Result<(), WireError> {
    let ReadRecord {
        value,
        answers,
        failure,
        failed_for,
        out,
        out_for,
        refresh,
        retry_attempts,
        retry_at,
        retry_for,
    } = read;
    if *retry_attempts > 0 || retry_at.is_some() || retry_for.is_some() {
        return Err(WireError::UnsupportedRetryState {
            version: crate::RECORD_WIRE_VERSION_V7,
        });
    }
    value::write_optional(w, value.as_ref())?;
    value::write_optional(w, answers.as_ref())?;
    write_failure_optional(w, failure.as_ref())?;
    value::write_optional(w, failed_for.as_ref())?;
    if let Some(out) = w.mark(out.as_ref()) {
        write_id(w, out);
    }
    value::write_optional(w, out_for.as_ref())?;
    w.flag(*refresh);
    Ok(())
}

/// A read's place in v8: all v7 fields followed by `retry_attempts` (`u8`),
/// `retry_at` (optional `Moment`), and `retry_for` (optional `Value`).
fn write_read_v8(w: &mut Writer, read: &ReadRecord) -> Result<(), WireError> {
    let ReadRecord {
        value,
        answers,
        failure,
        failed_for,
        out,
        out_for,
        refresh,
        retry_attempts,
        retry_at,
        retry_for,
    } = read;
    value::write_optional(w, value.as_ref())?;
    value::write_optional(w, answers.as_ref())?;
    write_failure_optional(w, failure.as_ref())?;
    value::write_optional(w, failed_for.as_ref())?;
    if let Some(out) = w.mark(out.as_ref()) {
        write_id(w, out);
    }
    value::write_optional(w, out_for.as_ref())?;
    w.flag(*refresh);
    w.u8(*retry_attempts);
    write_moment_optional(w, *retry_at);
    value::write_optional(w, retry_for.as_ref())?;
    Ok(())
}

fn read_read_v7(r: &mut Reader<'_>) -> Result<ReadRecord, WireError> {
    let value = value::read_optional(r)?;
    let answers = value::read_optional(r)?;
    let failure = r.optional(read_failure)?;
    let failed_for = value::read_optional(r)?;
    let out = r.optional(read_id)?;
    let out_for = value::read_optional(r)?;
    let refresh = r.flag()?;
    Ok(ReadRecord {
        value,
        answers,
        failure,
        failed_for,
        out,
        out_for,
        refresh,
        retry_attempts: 0,
        retry_at: None,
        retry_for: None,
    })
}

fn read_read_v8(r: &mut Reader<'_>) -> Result<ReadRecord, WireError> {
    let value = value::read_optional(r)?;
    let answers = value::read_optional(r)?;
    let failure = r.optional(read_failure)?;
    let failed_for = value::read_optional(r)?;
    let out = r.optional(read_id)?;
    let out_for = value::read_optional(r)?;
    let refresh = r.flag()?;
    let retry_attempts = r.u8()?;
    let retry_at = read_moment_optional(r)?;
    let retry_for = value::read_optional(r)?;
    Ok(ReadRecord {
        value,
        answers,
        failure,
        failed_for,
        out,
        out_for,
        refresh,
        retry_attempts,
        retry_at,
        retry_for,
    })
}

/// A task: its state's number and what the state carries, the moment it
/// last fired, and its key's last value.
fn write_task(w: &mut Writer, task: &TaskRecord) -> Result<(), WireError> {
    let TaskRecord { state, fired, key } = task;
    w.u8(codes::task_state(*state));
    match state {
        TaskState::Idle | TaskState::Spent => {}
        TaskState::Armed { at, due } => {
            write_moment(w, *at);
            write_moment_optional(w, *due);
        }
        TaskState::Due { at } => write_moment(w, *at),
    }
    write_moment_optional(w, *fired);
    value::write_optional(w, key.as_ref())
}

fn read_task(r: &mut Reader<'_>) -> Result<TaskRecord, WireError> {
    let state = match r.u8()? {
        task_state::IDLE => TaskState::Idle,
        task_state::ARMED => {
            let at = read_moment(r)?;
            let due = read_moment_optional(r)?;
            TaskState::Armed { at, due }
        }
        task_state::DUE => TaskState::Due { at: read_moment(r)? },
        task_state::SPENT => TaskState::Spent,
        found => {
            return Err(WireError::UnknownTag {
                table: Table::TaskState,
                found,
            });
        }
    };
    let fired = read_moment_optional(r)?;
    let key = value::read_optional(r)?;
    Ok(TaskRecord { state, fired, key })
}

#[cfg(test)]
mod tests {
    use nux_machine::{Id, Sent};

    use super::*;
    use crate::Kind;

    fn bytes(write: impl FnOnce(&mut Writer) -> Result<(), WireError>) -> usize {
        let mut w = crate::writer(Kind::Value);
        assert_eq!(write(&mut w), Ok(()));
        w.finish().len().saturating_sub(crate::HEADER_LEN)
    }

    /// The fewest bytes each listed part takes is what its emptiest form
    /// writes, so a length check against them never refuses a real list.
    #[test]
    fn the_fewest_bytes_are_the_emptiest_forms() {
        let id = Id {
            record: RecordId(0),
            generation: 0,
            counter: 0,
        };
        assert_eq!(
            bytes(|w| {
                write_id(w, &id);
                Ok(())
            }),
            ID_BYTES
        );
        let presented = Presented {
            route: RouteId(0),
            instance: Instance(0),
        };
        assert_eq!(
            bytes(|w| w.list("presented", &[presented], 1, |w, p| {
                w.u32(p.route.0);
                w.u64(p.instance.0);
                Ok(())
            })),
            4 + PRESENTED_BYTES
        );
        let sent = Sent {
            id,
            send: ExternId(0),
            fields: Vec::new(),
            cause: None,
        };
        assert_eq!(bytes(|w| write_sent(w, &sent)), SENT_BYTES);
        let held_exposure = HeldExposure {
            read: ReadId(0),
            send: ExternId(0),
            fields: Vec::new(),
            cause: None,
        };
        assert_eq!(bytes(|w| write_held_exposure(w, &held_exposure)), HELD_EXPOSURE_BYTES);
        assert_eq!(bytes(|w| write_mutation(w, &MutationRecord::default())), MUTATION_BYTES);
        assert_eq!(bytes(|w| write_read_v7(w, &ReadRecord::default())), READ_BYTES_V7);
        assert_eq!(bytes(|w| write_read_v8(w, &ReadRecord::default())), READ_BYTES_V8);
        assert_eq!(bytes(|w| write_task(w, &TaskRecord::default())), TASK_BYTES);
        assert_eq!(
            bytes(|w| {
                write_moment_optional(w, None);
                Ok(())
            }),
            STAMP_BYTES
        );
        let out = Out { id, ext: ExternId(0) };
        let waiting = nux_machine::Waiting {
            ext: ExternId(0),
            arguments: Vec::new(),
        };
        let mutation = MutationRecord {
            out: vec![out],
            waiting: vec![waiting],
            ..MutationRecord::default()
        };
        assert_eq!(bytes(|w| write_mutation(w, &mutation)), MUTATION_BYTES + OUT_BYTES + WAITING_BYTES);
    }
}
