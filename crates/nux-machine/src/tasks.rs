//! Tasks (section 4, steps 7 and 8): what a record holds for each `tasks`
//! row, and one pass over them, made in each turn of `settle` (`step.rs`).
//!
//! A task is idle, armed, due or spent. It arms in the step its `when`
//! turns true, at that step's `now`, reading its key, if it has one, and
//! keeping the value; `when` false makes it idle again and it forgets what
//! it was waiting for. Its schedule says when it comes due: `after` a
//! length, that long after it armed; `after` a moment, at the moment its
//! body reads, read when it arms and again each pass while it reads `none`,
//! then kept; `every` a length, on each beat that long apart from its
//! arming, the next beat after a firing being the first strictly after that
//! firing, so beats missed in one stretch are one firing; `change`, at once.
//! All are inclusive: due at the moment itself. While `when` holds its key
//! is read in each pass; when it differs from the value kept, the task
//! starts again from `now` (a full length, the moment read again), and a
//! `change` task comes due again; the change itself fires nothing else.
//! A spent task starts again the same way.
//!
//! One exception to "from `now`": in an `arrive` whose given values changed
//! a slot its `when` or key reads, a task that arms or starts again in the
//! one look made right after they are laid (`step::arm_given`) is armed
//! from the latest moment one of those values changed, as the device that
//! saved it armed it (`given_moments`); no later than `now`, and no earlier
//! than its last firing. Its sends' causes are made from that moment, so
//! two copies armed from one tap name a send alike. Every arming later in
//! the step is from `now`.
//!
//! Coming due, it fires when its action can run now: one that does not need
//! the person's phone always can, and one that does can on a client where
//! `here` is true and something is presented or `clear` is true, the same
//! test run or owe makes (`step::verdict`, `Source::Task`). Then it runs
//! its action and is spent until `when` goes false or its key changes, or,
//! for `every`, waits for its next beat. One that cannot run is due: no
//! deadline, looked at again in every pass, fired in the first it can, and
//! idle once `when` goes false. A task fires at most once in a step and
//! never twice at the same moment; one fired in this step that goes idle
//! with `when` true again is armed again at the step's end (`arm_again`).
//!
//! A task marked her phone's (`TaskRow::phone`) reads in its `when` or key
//! what only the person's phone knows, which the server is never told. On
//! the server it is not looked at: a pass reads none of its bodies, leaves
//! one that is spent spent with its key while the server is told she is
//! `here`, and holds any other idle, forgetting its key, so it arms
//! nothing, is never due and keeps no record open. It runs once for each
//! time its `when` comes true on her phone: a spent one stays spent so that
//! the record coming back with its `when` still true does not run it
//! again, and goes idle once she is not here, since its `when` holds only
//! while she is (the checker's `task.here`), so that leaving and coming
//! back while the server holds the record runs it again, as it would on
//! her phone. On a client it is looked at
//! as every task is. Step 12 and loading do not know which side left the
//! record: an idle or spent one stays so there, its bodies read only for
//! its horizon, and one armed or due is looked at as a client looks at it.
//! A client leaves one idle only with its `when` false, and spent only with
//! its `when` true and its key unchanged, so on a client that reading is
//! the one it always was; the server leaves every one idle or spent, so its
//! record stays settled. The one place the mark is read is [`look`]
//! ([`Phone`]).
//!
//! A task that starts through an `on rest` entry of its own (`once`, its
//! row names it) is looked at in a record whose entry is that row, until it
//! has fired there, and in no other record. That is a fact of the record,
//! not of a step, so every copy answers alike: the copy that started it,
//! the server's record of a forwarded start, a copy a device joins, one
//! handed back and one loaded again. Any other time, in a record another
//! task or an event started or in its own once it has fired, it is held
//! as a task marked her phone's is on the server: a spent one stays spent,
//! any other is idle, and none of its bodies is read. So it runs at most
//! once in each copy of a record of its row, as any task does, and the row
//! counts its start once ever. The one place this is read is
//! [`look`] ([`Own`]), and it is asked first there, before the mark of her
//! phone is: a held task's bodies are read by no pass, on either side or
//! at step 12. The tasks [`arm_again`] reads fired in this step, which a
//! held task cannot have, so they are only ever tasks `look` did not hold.

use primer_plan::{ActionId, Code, DeriveId, EntryId, FactRef, Instr, On, Plan, Read, ReadId, RowId, Schedule, SlotId, TaskId, TaskRow, Value};

use crate::eval::{Budget, Reads, RunResult, evaluate_body};
use crate::event::Moment;
use crate::fault::Body;
use crate::time::earliest;

/// Where a task is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TaskState {
    #[default]
    Idle,
    /// Armed at `at`, or started again there by its key; `due`, for `after`
    /// a moment, the moment once it has read as one. When it comes due is
    /// [`next_due`] of its row, these and its last firing, not kept.
    Armed { at: Moment, due: Option<Moment> },
    /// Came due, armed since `at`, and its action needs the person's phone,
    /// which could not run it: it fires in the first pass that can.
    Due { at: Moment },
    /// Fired, and waiting for its `when` to go false or its key to change.
    Spent,
}

impl TaskState {
    pub fn name(self) -> &'static str {
        match self {
            TaskState::Idle => "idle",
            TaskState::Armed { .. } => "armed",
            TaskState::Due { .. } => "due",
            TaskState::Spent => "spent",
        }
    }

    /// Whether it keeps a record open: armed or due.
    pub(crate) fn open(self) -> bool {
        matches!(self, TaskState::Armed { .. } | TaskState::Due { .. })
    }
}

/// A task as the record holds it: where it is, the moment it last fired, and
/// its key's last value while it is not idle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskRecord {
    pub state: TaskState,
    pub fired: Option<Moment>,
    pub key: Option<Value>,
}

/// The moment an armed task comes due: `after` a length, that long after
/// `at`; `after` a moment, the moment kept; `every` a length, the first beat
/// (`at` plus a whole number of lengths, at least one) strictly after its
/// last firing, or the first beat when it last fired before `at`; `change`,
/// `at`. Saturating, as every sum of moments is. The one place it is worked
/// out, by the pass, the wake and loading alike.
pub fn next_due(row: &TaskRow, at: Moment, due: Option<Moment>, fired: Option<Moment>) -> Option<Moment> {
    match row.schedule {
        Schedule::After(ms) => Some(at.after(ms)),
        Schedule::AfterMoment(_) => due,
        Schedule::Every(ms) => Some(beat(at, ms, fired)),
        Schedule::Change => Some(at),
    }
}

fn beat(at: Moment, ms: i64, fired: Option<Moment>) -> Moment {
    let ms = i128::from(ms.max(1));
    let at_wide = i128::from(at.0);
    let beats = match fired {
        Some(fired) if fired >= at => (i128::from(fired.0).saturating_sub(at_wide))
            .checked_div(ms)
            .unwrap_or(0)
            .saturating_add(1),
        _ => 1,
    };
    let wide = at_wide.saturating_add(beats.saturating_mul(ms));
    Moment(i64::try_from(wide).unwrap_or(i64::MAX))
}

/// Whether a key's value is one a key may hold: a string (an enum's value
/// among them, as its word), a number or a boolean.
pub(crate) fn is_key(value: &Value) -> bool {
    matches!(value, Value::Text(_) | Value::Number(_) | Value::Bool(_))
}

/// Whether a saved task is one a step could have left over its row, given
/// the record's last `now`: every moment at or before `now`; a key's value
/// exactly while it is not idle and its row has a key, of a kind a key
/// holds; a due moment only for `after` a moment; a spent task has fired
/// and is not `every`; an armed or due task, but `every`, last fired no
/// later than its arming; a due one has an action that needs a client. An
/// armed task that has come due would have fired or become due in the step
/// that left it, unless it already fired at that step's `now`, so such a
/// task must have fired at `now`. What its `when`, key and moment read is
/// checked over the loaded values (`record.rs`, `schedule`).
pub(crate) fn task_holds(row: &TaskRow, needs_client: bool, now: Option<Moment>, task: &TaskRecord) -> bool {
    let by_now = |m: Moment| now.is_some_and(|now| m <= now);
    if task.fired.is_some_and(|fired| !by_now(fired)) {
        return false;
    }
    let keyed = task.state != TaskState::Idle && row.key.is_some();
    if task.key.is_some() != keyed || task.key.as_ref().is_some_and(|key| !is_key(key)) {
        return false;
    }
    let every = matches!(row.schedule, Schedule::Every(_));
    let since = |at: Moment| every || task.fired.is_none_or(|fired| fired <= at);
    match task.state {
        TaskState::Idle => true,
        TaskState::Spent => task.fired.is_some() && !every,
        TaskState::Armed { at, due } => {
            let come = next_due(row, at, due, task.fired).is_some_and(|due| by_now(due));
            by_now(at)
                && (matches!(row.schedule, Schedule::AfterMoment(_)) || due.is_none())
                && since(at)
                && (!come || task.fired == now)
        }
        TaskState::Due { at } => by_now(at) && since(at) && needs_client && row.within.is_none(),
    }
}

/// The earliest moment later than `now` among the armed tasks' due moments
/// and the given horizon (`record::schedule`'s, of a pass over the tasks).
/// A due task asks for no wake of its own.
pub(crate) fn wake_of(now: Moment, horizon: Option<Moment>, rows: &[TaskRow], tasks: &[TaskRecord]) -> Option<Moment> {
    let later = |m: Option<Moment>| m.filter(|m| *m > now);
    let mut wake = later(horizon);
    for (row, task) in rows.iter().zip(tasks) {
        if let TaskState::Armed { at, due } = task.state {
            wake = earliest(wake, later(next_due(row, at, due, task.fired)));
        }
    }
    wake
}

/// A body of a task, evaluated over the record's values.
fn evaluate_in(
    t: &primer_plan::Tables,
    code: Code,
    reads: &Reads,
    body: Body,
    budget: &mut Budget,
) -> RunResult<(Value, Option<Moment>)> {
    budget.spend_body(1, body)?;
    let out = evaluate_body(t, code, reads, body, budget)?;
    Ok((out.value, out.horizon))
}

/// A task's `when`: whether it holds, and the moment that changes by time
/// alone.
fn read_when(
    t: &primer_plan::Tables,
    reads: &Reads,
    task: TaskId,
    row: &TaskRow,
    budget: &mut Budget,
) -> RunResult<(bool, Option<Moment>)> {
    let body = Body::When(task);
    match evaluate_in(t, row.when, reads, body, budget)? {
        (Value::Bool(holds), horizon) => Ok((holds, horizon)),
        (other, _) => Err(budget.fail_wrong(body, row.when, "boolean", &other)),
    }
}

/// The side that judges a task at rest: its `on rest` entry's, none for a
/// task that starts nothing.
pub(crate) fn judged_on(t: &primer_plan::Tables, row: &TaskRow) -> Option<primer_plan::Place> {
    row.starts.and_then(|entry| t.entries.get(entry.index())).map(|entry| entry.starts)
}

/// The `on rest` entry of its own a task starts through (`once`), if its
/// row names it.
pub(crate) fn own_row(t: &primer_plan::Tables, task: TaskId, row: &TaskRow) -> Option<EntryId> {
    let entry = row.starts?;
    matches!(t.entries.get(entry.index())?.on, On::Rest(Some(named)) if named == task).then_some(entry)
}

/// Each task's `when` read at rest, on a record no step has run yet, for
/// `begin_at_rest` and `rested`: whether it holds, for each task whose `on
/// rest` entry is `place`'s, and `None` for every other. How a task arms or
/// fires is not touched. A trip is the fault it is.
pub(crate) fn judged_at_rest(
    t: &primer_plan::Tables,
    reads: &Reads,
    place: primer_plan::Place,
    budget: &mut Budget,
) -> RunResult<Vec<Option<bool>>> {
    let mut judged = Vec::with_capacity(t.tasks.len());
    for (index, row) in t.tasks.iter().enumerate() {
        let task = TaskId(u32::try_from(index).unwrap_or(u32::MAX));
        if judged_on(t, row) != Some(place) {
            judged.push(None);
            continue;
        }
        let (holds, _) = read_when(t, reads, task, row, budget)?;
        judged.push(Some(holds));
    }
    Ok(judged)
}

/// A task's key, if its row has one: its value, and the moment that changes
/// by time alone.
fn read_key(
    t: &primer_plan::Tables,
    reads: &Reads,
    task: TaskId,
    row: &TaskRow,
    budget: &mut Budget,
) -> RunResult<(Option<Value>, Option<Moment>)> {
    let Some(code) = row.key else {
        return Ok((None, None));
    };
    let body = Body::TaskKey(task);
    let (value, horizon) = evaluate_in(t, code, reads, body, budget)?;
    if is_key(&value) {
        Ok((Some(value), horizon))
    } else {
        Err(budget.fail_wrong(body, code, "key", &value))
    }
}

/// A task's moment, for `after` a moment that has none yet: the moment it is
/// due once it reads as one, and the horizon of reading it while it reads
/// `none`. Once it reads as one it is not read again, so it has no horizon:
/// the due moment itself is the wake. Any other schedule keeps `due`.
fn read_moment(
    t: &primer_plan::Tables,
    reads: &Reads,
    task: TaskId,
    row: &TaskRow,
    due: Option<Moment>,
    budget: &mut Budget,
) -> RunResult<(Option<Moment>, Option<Moment>)> {
    let (Schedule::AfterMoment(code), None) = (row.schedule, due) else {
        return Ok((due, None));
    };
    let body = Body::TaskMoment(task);
    let (value, horizon) = evaluate_in(t, code, reads, body, budget)?;
    match &value {
        Value::None => Ok((None, horizon)),
        Value::Some(inner) => match **inner {
            Value::Moment(at) => Ok((Some(Moment(at)), None)),
            _ => Err(budget.fail_wrong(body, code, "option<moment>", &value)),
        },
        _ => Err(budget.fail_wrong(body, code, "option<moment>", &value)),
    }
}

/// How a pass looks at the tasks marked her phone's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phone {
    /// On a client: as every task.
    Looked,
    /// On the server: none of its bodies read. One that is spent stays
    /// spent, its key kept, while the server is told she is `here`; any
    /// other, and a spent one once she is not, is held idle, its key
    /// forgotten.
    Held,
    /// Step 12 and loading, which do not know the side: one that is idle or
    /// spent stays so, its `when` (and, spent, its key) read only for its
    /// horizon; one armed or due is looked at as a client looks at it.
    Either,
}

/// The record a pass is over, for a task that starts through an `on rest`
/// entry of its own: the record's entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Own {
    pub entry: Option<EntryId>,
}

impl Own {
    /// Whether a task whose own row is `row` is looked at: in a record of
    /// that row, until it has fired there.
    fn looks(self, row: EntryId, held: &TaskRecord) -> bool {
        self.entry == Some(row) && held.fired.is_none()
    }
}

/// What a task does in a pass.
enum Look {
    /// It stays (or became idle, armed or due), giving this horizon.
    /// `again`: it fired earlier in this step and is idle with its `when`
    /// true.
    Keep { again: bool, horizon: Option<Moment> },
    /// It fires now: its action runs. `armed`: the moment the arming that
    /// fired was made; `due`: what names this firing within that arming
    /// (the beat, for `every`; the arming, otherwise). Together they name
    /// its told sends (`record::Cause`).
    Fires { armed: Moment, due: Moment },
    /// A timed task with `within` came due while its client action cannot run
    /// now (or past its `within` deadline): its firing is handed to run-or-owe
    /// with `from` as the deadline origin and `(armed, due)` as the firing
    /// identity for told sends (`record::Cause`).
    Owe { from: Moment, armed: Moment, due: Moment },
}

/// Step 7 for one task, given the tasks fired earlier in this step,
/// whether an action can run now (`runs`), how a task marked her phone's
/// is looked at (`phone`), and the moment a task armed in this step is
/// armed from when an `arrive`'s given values switched it on (`from`,
/// [`given_moments`]; otherwise `now`).
#[allow(clippy::too_many_arguments)]
fn look(
    t: &primer_plan::Tables,
    reads: &Reads,
    now: Moment,
    fired: &[bool],
    runs: &dyn Fn(TaskId, ActionId) -> bool,
    allow_owe: bool,
    owed_ready: &dyn Fn(TaskId) -> bool,
    phone: Phone,
    own: Own,
    gate: Option<&crate::CapabilityGate>,
    gate_blocked: &mut bool,
    from: Option<Moment>,
    task: TaskId,
    row: &TaskRow,
    held: &mut TaskRecord,
    budget: &mut Budget,
) -> RunResult<Look> {
    // A task of its own row runs only in a record of that row, once: any
    // other time it is held, before anything else here reads one of its
    // bodies, whatever side or pass this is.
    if let Some(entry) = own_row(t, task, row)
        && !own.looks(entry, held)
    {
        if held.state != TaskState::Spent {
            held.state = TaskState::Idle;
            held.key = None;
        }
        return Ok(Look::Keep { again: false, horizon: None });
    }
    // What the server is told of `here`. A marked task's `when` holds only
    // while she is here (the checker's `task.here`), so with `here` false
    // it is false, whatever the rest reads.
    let here = reads
        .world
        .is_some_and(|world| world.env.known.here.value == Value::Bool(true));
    match (phone, held.state) {
        (Phone::Held, TaskState::Spent) if row.phone && here => {
            return Ok(Look::Keep { again: false, horizon: None });
        }
        (Phone::Held, _) if row.phone => {
            held.state = TaskState::Idle;
            held.key = None;
            return Ok(Look::Keep { again: false, horizon: None });
        }
        (Phone::Either, TaskState::Idle) if row.phone => {
            let (_, horizon) = read_when(t, reads, task, row, budget)?;
            return Ok(Look::Keep { again: false, horizon });
        }
        (Phone::Either, TaskState::Spent) if row.phone => {
            let (_, when_horizon) = read_when(t, reads, task, row, budget)?;
            let (_, key_horizon) = read_key(t, reads, task, row, budget)?;
            return Ok(Look::Keep {
                again: false,
                horizon: earliest(when_horizon, key_horizon),
            });
        }
        _ => {}
    }
    if let Some(gate) = gate
        && !gate.task_can_arm(task)
    {
        let (holds, when_horizon) = read_when(t, reads, task, row, budget)?;
        if !holds {
            held.state = TaskState::Idle;
            held.key = None;
        } else if held.state != TaskState::Spent {
            *gate_blocked = true;
            held.state = TaskState::Idle;
            held.key = None;
        }
        return Ok(Look::Keep {
            again: false,
            horizon: when_horizon,
        });
    }
    let (holds, when_horizon) = read_when(t, reads, task, row, budget)?;
    if !holds {
        held.state = TaskState::Idle;
        held.key = None;
        return Ok(Look::Keep {
            again: false,
            horizon: when_horizon,
        });
    }
    let fired_here = fired.get(task.index()).copied().unwrap_or(false);
    if held.state == TaskState::Idle && fired_here {
        return Ok(Look::Keep {
            again: true,
            horizon: when_horizon,
        });
    }
    let (key, key_horizon) = read_key(t, reads, task, row, budget)?;
    let horizon = earliest(when_horizon, key_horizon);
    // Where it goes on from: armed since `at` with its kept moment, due
    // since `at`, or, idle or with a changed key, armed now.
    let kept = match held.state {
        TaskState::Idle => None,
        _ if held.key != key => None,
        TaskState::Spent => {
            return Ok(Look::Keep { again: false, horizon });
        }
        TaskState::Armed { at, due } => Some((at, due, false)),
        TaskState::Due { at } => Some((at, None, true)),
    };
    held.key = key;
    // Armed now, or, when values an `arrive` was given changed what its
    // `when` or key reads, from the latest moment one of them changed: no
    // later than `now`, and no earlier than its last firing, so an arming
    // never comes before a firing it follows.
    let armed = from.map_or(now, |at| at.min(now));
    let armed = held.fired.map_or(armed, |fired| armed.max(fired));
    let (at, due, waiting) = kept.unwrap_or((armed, None, false));
    let (due, moment_horizon) = if waiting {
        (None, None)
    } else {
        read_moment(t, reads, task, row, due, budget)?
    };
    let horizon = earliest(horizon, moment_horizon);
    let may = held.fired != Some(now) && !fired_here;
    let come = waiting || next_due(row, at, due, held.fired).is_some_and(|due| due <= now);
    if may && come && allow_owe && !owed_ready(task) {
        let due_at = next_due(row, at, due, held.fired).unwrap_or(now).min(now);
        let expired = row.within.is_some_and(|span| due_at.after(span) <= now);
        // Working choice 22 lives here: what names this firing in its
        // sends' causes, the first moment it may happen. A cause reads only
        // what every copy still holds in every state the firing passes
        // through, and a task due and waiting for a client keeps only its
        // arming and its last firing. For `every`, the beat: `next_due`
        // before the firing changes `fired`, which reads only those two,
        // armed or due alike. For any other schedule one arming fires once:
        // its arming moment, unless the task already fired at or after it
        // (armed again at the moment of a firing), and then the moment just
        // after that firing, since a task never fires twice at one moment.
        // Either way it is at or after the arming.
        let came = match row.schedule {
            Schedule::Every(_) => next_due(row, at, None, held.fired).unwrap_or(at),
            Schedule::After(_) | Schedule::AfterMoment(_) | Schedule::Change => match held.fired {
                Some(fired) if fired >= at => fired.after(1),
                _ => at,
            },
        };
        if runs(task, row.action) && !expired {
            held.state = match row.schedule {
                Schedule::Every(_) => TaskState::Armed { at, due: None },
                _ => TaskState::Spent,
            };
            held.fired = Some(now);
            return Ok(Look::Fires { armed: at, due: came });
        }
        if row.within.is_some() {
            held.state = match row.schedule {
                Schedule::Every(_) => TaskState::Armed { at, due: None },
                _ => TaskState::Spent,
            };
            held.fired = Some(now);
            return Ok(Look::Owe {
                from: due_at,
                armed: at,
                due: came,
            });
        }
    }
    held.state = if waiting || (may && come && row.within.is_none()) {
        TaskState::Due { at }
    } else {
        TaskState::Armed { at, due }
    };
    Ok(Look::Keep { again: false, horizon })
}

/// What one pass over the tasks found.
pub(crate) enum Pass {
    /// Task `task` fired, from the arming made at the first moment, named
    /// within it by the second: its action runs. The tasks after it were not
    /// looked at.
    Fires(TaskId, Moment, Moment),
    /// Timed task `task` with `within` came due while its action cannot run
    /// now (or past its deadline): hand off to run-or-owe starting at `from`,
    /// preserving `(armed, due)` as its firing identity for told sends.
    Owe {
        task: TaskId,
        from: Moment,
        armed: Moment,
        due: Moment,
    },
    /// Nothing fired: the tasks to arm again, in row order, and the horizon
    /// of the bodies looked at.
    Quiet { again: Vec<TaskId>, horizon: Option<Moment> },
}

/// One pass over the tasks in row order, leaving each as it finds it, until
/// one fires. `fired` marks, by row, the tasks fired earlier in this step;
/// `runs` says whether an action can run now; `phone`, how a task marked
/// her phone's is looked at; `own`, which start this is, for a task of its
/// own `on rest` row; `from`, by row, the moment a task armed in this step
/// is armed from when given values switched it on (empty: every one from
/// `now`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn pass(
    t: &primer_plan::Tables,
    reads: &Reads,
    now: Moment,
    fired: &[bool],
    runs: &dyn Fn(TaskId, ActionId) -> bool,
    allow_owe: bool,
    owed_ready: &dyn Fn(TaskId) -> bool,
    phone: Phone,
    own: Own,
    gate: Option<&crate::CapabilityGate>,
    gate_blocked: &mut bool,
    from: &[Option<Moment>],
    tasks: &mut [TaskRecord],
    budget: &mut Budget,
) -> RunResult<Pass> {
    let mut again = Vec::new();
    let mut horizon = None;
    for (index, (row, held)) in t.tasks.iter().zip(tasks.iter_mut()).enumerate() {
        let task = TaskId(u32::try_from(index).unwrap_or(u32::MAX));
        let given = from.get(index).copied().flatten();
        match look(t, reads, now, fired, runs, allow_owe, owed_ready, phone, own, gate, gate_blocked, given, task, row, held, budget)? {
            Look::Fires { armed, due } => return Ok(Pass::Fires(task, armed, due)),
            Look::Owe { from, armed, due } => return Ok(Pass::Owe { task, from, armed, due }),
            Look::Keep { again: arm, horizon: h } => {
                if arm {
                    again.push(task);
                }
                horizon = earliest(horizon, h);
            }
        }
    }
    Ok(Pass::Quiet { again, horizon })
}

/// For each task row, the latest moment among `laid` (the slots an
/// `arrive`'s given values changed, each with the moment it changed) whose
/// slot its `when` or key reads: directly, through a derive, or through a
/// read whose value or status it reads, which reads what that read's `when`
/// and arguments read, as [`primer_plan::slots_read`] follows them. `None` for
/// a task that reads none of them. The derives and reads are looked at once
/// each, in the order a pass over the derives works them out (each reads
/// only what comes before it), from the plan's lists of what each reads;
/// then each task's `when` and key, instruction by instruction. One unit
/// is charged for each row, each read listed and each instruction walked.
pub(crate) fn given_moments(plan: &Plan, laid: &[(SlotId, Moment)], budget: &mut Budget) -> Option<Vec<Option<Moment>>> {
    let t = plan.tables();
    let rows = t
        .slots
        .len()
        .saturating_add(t.derives.len())
        .saturating_add(t.reads.len())
        .saturating_add(t.tasks.len());
    budget.take_opt(u32::try_from(rows).unwrap_or(u32::MAX))?;
    let mut slots: Vec<Option<Moment>> = vec![None; t.slots.len()];
    for (slot, changed) in laid {
        if let Some(at) = slots.get_mut(slot.index()) {
            *at = latest(*at, Some(*changed));
        }
    }
    let mut derives: Vec<Option<Moment>> = vec![None; t.derives.len()];
    let mut asked: Vec<Option<Moment>> = vec![None; t.reads.len()];
    let of = |list: &[Read], slots: &[Option<Moment>], derives: &[Option<Moment>], asked: &[Option<Moment>]| {
        list.iter().fold(None, |at, read| {
            let read_at = match read {
                Read::Slot(slot) => slots.get(slot.index()).copied().flatten(),
                Read::Derive(derive) => derives.get(derive.index()).copied().flatten(),
                Read::Asked(read) => asked.get(read.index()).copied().flatten(),
                _ => None,
            };
            latest(at, read_at)
        })
    };
    // A read is worked out after the derives before its position; any read
    // placed past the last derive is worked out on the final (`index == len`)
    // iteration.
    let mut next_read = 0_usize;
    for index in 0..=t.derives.len() {
        while let Some(row) = t.reads.get(next_read)
            && (index == t.derives.len() || usize::try_from(row.position).unwrap_or(usize::MAX) <= index)
        {
            let list = plan.ask_reads(ReadId(u32::try_from(next_read).unwrap_or(u32::MAX)));
            budget.take_opt(u32::try_from(list.len()).unwrap_or(u32::MAX))?;
            let at = of(list, &slots, &derives, &asked);
            if let Some(held) = asked.get_mut(next_read) {
                *held = at;
            }
            next_read = next_read.saturating_add(1);
        }
        if index < t.derives.len() {
            let list = plan.derive_reads(DeriveId(u32::try_from(index).unwrap_or(u32::MAX)));
            budget.take_opt(u32::try_from(list.len()).unwrap_or(u32::MAX))?;
            let at = of(list, &slots, &derives, &asked);
            if let Some(held) = derives.get_mut(index) {
                *held = at;
            }
        }
    }
    let mut moments = Vec::with_capacity(t.tasks.len());
    for row in &t.tasks {
        let mut at = None;
        for code in core::iter::once(row.when).chain(row.key) {
            let body = t.body(code).unwrap_or(&[]);
            budget.take_opt(u32::try_from(body.len()).unwrap_or(u32::MAX))?;
            for instr in body {
                let read_at = match instr {
                    Instr::Slot(slot) => slots.get(slot.index()).copied().flatten(),
                    Instr::Derive(derive) | Instr::SinceFact(FactRef::Derive(derive)) => {
                        derives.get(derive.index()).copied().flatten()
                    }
                    Instr::ReadValue(read)
                    | Instr::ReadPending(read)
                    | Instr::ReadFailed(read)
                    | Instr::ReadCurrent(read)
                    | Instr::ReadFailure { read, .. } => asked.get(read.index()).copied().flatten(),
                    _ => None,
                };
                at = latest(at, read_at);
            }
        }
        moments.push(at);
    }
    Some(moments)
}

/// The later of two moments, either of which may be missing.
fn latest(a: Option<Moment>, b: Option<Moment>) -> Option<Moment> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

/// After the last pass: each task fired in this step that is idle with its
/// `when` true is armed again, as of `now`, its key and moment read as
/// arming reads them. `again` comes from [`look`], which never names a
/// task it held ([`Own`]).
pub(crate) fn arm_again(
    t: &primer_plan::Tables,
    reads: &Reads,
    now: Moment,
    again: &[TaskId],
    tasks: &mut [TaskRecord],
    budget: &mut Budget,
) -> RunResult<()> {
    for &task in again {
        let (Some(row), Some(held)) = (t.tasks.get(task.index()), tasks.get_mut(task.index())) else {
            continue;
        };
        let (key, _) = read_key(t, reads, task, row, budget)?;
        let (due, _) = read_moment(t, reads, task, row, None, budget)?;
        held.state = TaskState::Armed { at: now, due };
        held.key = key;
    }
    Ok(())
}
