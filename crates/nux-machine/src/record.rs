//! The record: one person's saved data for one program, and how a saved one
//! is checked against its plan when it is loaded.
//!
//! [`Saved`] is the record as plain data, the form a host writes and reads.
//! [`Record`] is one that has been checked against its plan, with its
//! derives worked out: derives are never saved, they are recomputed when a
//! record is loaded, at the `now` of its last step (`Record::clock`).
//!
//! **What loading promises.** A record that loads is safe to step. Loading
//! does not promise that some step could have left it. Safe to step means:
//!
//! - it fits its plan: every row and index it names exists, and every value
//!   fits its type;
//! - every bound in `primer_plan::limits` holds;
//! - no step on it panics or does unbounded work;
//! - what a step returns saves and loads again as itself, asking for the
//!   same wake;
//! - on the server no step presents or sends into a mutation of a `client`
//!   declaration.
//!
//! Loading cannot check the last one, since it does not know the side the
//! record is on: the step holds it, whatever the record says
//! (`transaction::prepare`). Whether to believe a record a client hands
//! over is the host's question, not loading's.
//!
//! Loading refuses more than this asks. The checks in the table were built
//! while loading tried to refuse every record no step could leave, and
//! they stay. A new check is added only when a record that loads could
//! break one of the promises above, never only because no step could have
//! left that record.
//!
//! **What a saved record holds.** It keeps nothing the plan or its other
//! fields determine: what is determined is looked up or worked out, so it
//! cannot disagree. A new field is added to this table, with its rule.
//!
//! | field                                  | kind                         | on loading                                                        |
//! | -------------------------------------- | ---------------------------- | ----------------------------------------------------------------- |
//! | `plan`, `version`                      | names the plan it runs on    | equal to the plan's                                               |
//! | `id`                                   | free                         | any                                                               |
//! | `generation`                           | free                         | at most `MAX_GENERATION`, and no id's above it                    |
//! | `counter`                              | free                         | inside its lifecycle's range, above every number held             |
//! | `entry`                                | free                         | none, or an entry row                                             |
//! | `slots`                                | free                         | one per slot row, each fits its type, inside `MAX_STATE_SIZE`     |
//! | `presented`: route, instance           | free                         | a route some `go` presents; instances rise, numbered              |
//! | `first_shown`                          | free                         | at or before `now`; set as its lifecycle says                     |
//! | `ended`                                | free                         | finished, exited, `action.check` or `record.full`, answered or failed; lifecycle; what its plan's kind and entry allow (`ending_holds`) |
//! | `sends`: id, row, arguments            | free                         | a told declaration some `send` writes, arguments that fit it; ids numbered |
//! | `sends`: cause                         | free                         | none, or a task of the plan, due at or after armed, and an index below `MAX_REQUESTS` |
//! | `held_exposures`: read, send, fields, cause | free                    | a read of the plan, a told declaration some `send` writes, arguments that fit it, cause as for `sends`; empty before start and after end; combined with `sends` inside `MAX_SENDS` and `MAX_SENDS_SIZE` |
//! | `mutations`: value, failure            | free                         | one per mutation row; the value fits its type; inside the size rule |
//! | `mutations`: out, waiting              | free                         | `mutations_hold`: externs sent into it, ids numbered, `MAX_OUT`   |
//! | `reads`: value, answers, failure, failed_for, out, out_for, refresh | free | `reads_hold`: one per read row, values fit the source, each argument with what it belongs to, ids numbered |
//! | `now`                                  | free                         | set when started; before, only when made for a `start`            |
//! | `known`                                | free                         | each item fits its row, moments at or before `now` (`Known::holds`) |
//! | `stamps`                               | free                         | only for derives marked as facts, at or before `now`; set for one true |
//! | `tasks`: state, armed at, due, fired, key | free                      | `task_holds`, the key measured inside `MAX_VALUE_SIZE`, and settled (`schedule`); none fired before a start |
//! | `tasks`: the moment it next comes due  | determined by the row, armed at, due and fired | worked out (`next_due`), not kept                   |
//! | `owed`: arguments, `from`              | free                         | `owed_holds`                                                      |
//! | `owed`: action, `else`, deadline       | determined by the entry and `from` | read from the row, worked out (`owed_deadline`), not kept   |
//! | `open`                                 | free                         | not on an ended record (`lifecycle_holds`)                        |
//! | `given`                                | free                         | only on a record started and not ended (`lifecycle_holds`)        |
//! | `unsaid`                               | free                         | only on a record of an `on rest` entry on which no task has fired (`unsaid_holds`) |
//! | derives, wake                          | determined by the rest       | worked out, not kept (`build`, `schedule`)                        |

use primer_plan::limits::{
    MAX_ADMISSION_WORK, MAX_COUNTER, MAX_GENERATION, MAX_OPEN_COUNTER, MAX_OUT, MAX_PRESENTED,
    MAX_REQUESTS, MAX_ROUTE_PARAMS, MAX_SENDS, MAX_SENDS_SIZE, MAX_STATE_SIZE, MAX_STEPS,
    MAX_VIEW_STEPS,
};
use primer_plan::{
    ActionId, DeriveId, EntryId, ExternId, LoadError, Malformed, Measure, Mode, MutationId, Plan, PlanKind, PlanName,
    Problem, Provides, ReadId, RouteId, RouteSurface, RowId, SlotId, StackRouteId, Table, Tables, TaskId, Value,
};

use crate::counts::{Counts, counts_hold, noted, opened, room_for_start};
use crate::effect::{Effect, Ending, Id, NoteKind, SentId};
use crate::eval::{Budget, Env, Failed, Room, RunResult, TripKind};
use crate::event::{Event, EventKind, FailureCode, Instance, Moment, Side};
use crate::fault::{Body, Fault, FaultCode};
use crate::known::Known;
use crate::state::{Held, MutationRecord, ReadRecord, State, build};
use crate::transaction::{admit, admit_reply, exit_holds};
use crate::tasks::{self, TaskRecord, TaskState, task_holds};
use crate::time::earliest;

/// A record's id, given by the host that made it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RecordId(pub u64);

/// One presented route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presented {
    pub route: RouteId,
    pub instance: Instance,
}

/// What an instance on the stack shows: a route of the plan's `routes`, or
/// an entry of the router's stack, by its route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Route(RouteId),
    Entry(StackRouteId),
}

/// One instance on the stack, as every question the step asks of the stack
/// reads it: from `presented` in a plan with routes, from the router slot's
/// value in a plan with a router.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnStack {
    pub shown: Shown,
    pub instance: Instance,
}

/// A told send not yet delivered: its id, its declaration (one with no
/// answer type), its arguments, and what caused it when a task's firing did.
#[derive(Clone, Debug, PartialEq)]
pub struct Sent {
    pub id: SentId,
    pub send: ExternId,
    pub fields: Vec<Value>,
    pub cause: Option<Cause>,
}

/// What caused a told send that the action a task's firing ran made, on
/// either side (working choice 22): the task, the moment the firing that
/// ran the action was armed (the `at` its state kept), `due`, the first
/// moment the firing may happen, which names it within that arming (for
/// `every`, the beat it is, `tasks::next_due` before it fired; for any
/// other schedule, which fires once an arming, the arming moment, or the
/// moment just after the task's last firing when it was armed again at
/// that firing's moment), and which told send of that action's run it is,
/// from 0. Each part is read from what every copy
/// still holds whether the task fired at once or waited as due, so it names
/// the send the same way on every copy of a record and on the server,
/// whatever `now` each fires it at, and a host makes each once; two beats
/// of one arming name theirs apart. A send any other action made has none: its
/// id names it with the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cause {
    pub task: TaskId,
    pub armed: Moment,
    pub due: Moment,
    pub index: u32,
}

/// What a record owes a client (section 4, run or owe): the entry's `do`
/// (at most one, owed by `start`) and any timed tasks with `within` that came
/// due while away (at most one per task). The action each runs and its `else`
/// are read from the plan's entry/task rows (`rows`), so they are not kept
/// twice. What else holds of them, `owed_holds` checks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Owed {
    pub entry: Option<OwedEntry>,
    pub tasks: Vec<OwedTask>,
}

/// The entry's `do`, owed since the `start`: its arguments and the moment
/// of the `start`, which its deadline is counted from (`owed_deadline`).
#[derive(Clone, Debug, PartialEq)]
pub struct OwedEntry {
    pub args: Vec<Value>,
    pub from: Moment,
}

/// A timed task's action, owed since `from` (when the task came due while
/// away), whose deadline is counted from `from + task.within`
/// (`owed_task_deadline`). `armed` and `due` preserve the firing identity
/// (working choice 22) so told sends made on deferred delivery carry the exact
/// same [`Cause`] as immediate delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwedTask {
    pub task: TaskId,
    pub from: Moment,
    pub armed: Moment,
    pub due: Moment,
}

/// The deadline of the entry's `do` owed since `from`: plus the entry's
/// `within`, saturating as every sum of moments does. The one place a
/// deadline is worked out: the step owing it, the schedule waking for it
/// and loading all ask this, so none recovers a moment by undoing a sum.
/// `None` for an entry with no `within` (with no deadline nothing is owed)
/// or a row the plan lacks, and `None` while a Client Experience is open
/// (`open`, the record's mark): then the deadline of what is owed does not
/// count.
pub(crate) fn owed_deadline(t: &Tables, entry: Option<EntryId>, from: Moment, open: bool) -> Option<Moment> {
    if open {
        return None;
    }
    let span = entry.and_then(|entry| t.entries.get(entry.index()))?.within;
    span.map(|ms| from.after(ms))
}

/// The deadline of a timed task's action owed since `from`: `from + task.within`.
/// `None` when the task has no `within`, is missing from the plan, or while a
/// Client Experience is open (`open`).
pub(crate) fn owed_task_deadline(t: &Tables, task: TaskId, from: Moment, open: bool) -> Option<Moment> {
    if open {
        return None;
    }
    let span = t.tasks.get(task.index())?.within;
    span.map(|ms| from.after(ms))
}

/// Where in what is owed: the entry's `do`, or one owed task by its `TaskId`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OwedAt {
    Entry,
    Task(TaskId),
}

impl Owed {
    pub fn is_empty(&self) -> bool {
        self.entry.is_none() && self.tasks.is_empty()
    }

    /// How many owed items are held (entry + tasks).
    pub fn len(&self) -> usize {
        usize::from(self.entry.is_some()).saturating_add(self.tasks.len())
    }

    /// Every item's deadline, in step 9's order (`owed_deadline` /
    /// `owed_task_deadline`); `None` for one a record that loads does not have,
    /// and for every item while the record is `open`.
    pub fn deadlines<'a>(
        &'a self,
        t: &'a Tables,
        entry: Option<EntryId>,
        open: bool,
    ) -> impl Iterator<Item = Option<Moment>> + 'a {
        self.items().map(move |at| self.deadline(t, entry, at, open))
    }

    /// Every item, in step 9's order: the entry's `do` first, then owed tasks.
    pub(crate) fn items(&self) -> impl Iterator<Item = OwedAt> + '_ {
        self.entry
            .iter()
            .map(|_| OwedAt::Entry)
            .chain(self.tasks.iter().map(|item| OwedAt::Task(item.task)))
    }

    /// Looks up the owed task item for `task`, if present.
    pub(crate) fn task(&self, task: TaskId) -> Option<&OwedTask> {
        self.tasks.iter().find(|item| item.task == task)
    }

    /// Inserts or updates the owed task for `item.task`, maintaining at most
    /// one entry per `TaskId`.
    pub(crate) fn upsert_task(&mut self, item: OwedTask) {
        if let Some(existing) = self.tasks.iter_mut().find(|held| held.task == item.task) {
            *existing = item;
        } else {
            self.tasks.push(item);
        }
    }

    /// The deadline of the item at `at`, none while the record is `open`.
    pub(crate) fn deadline(&self, t: &Tables, entry: Option<EntryId>, at: OwedAt, open: bool) -> Option<Moment> {
        match at {
            OwedAt::Entry => owed_deadline(t, entry, self.entry.as_ref()?.from, open),
            OwedAt::Task(task) => owed_task_deadline(t, task, self.task(task)?.from, open),
        }
    }

    /// The item at `at` leaves.
    pub(crate) fn remove(&mut self, at: OwedAt) {
        match at {
            OwedAt::Entry => self.entry = None,
            OwedAt::Task(task) => self.tasks.retain(|item| item.task != task),
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entry = None;
        self.tasks.clear();
    }
}

impl OwedEntry {
    /// The entry's `do` and its `else`, from the record's entry.
    pub fn rows(&self, t: &Tables, entry: Option<EntryId>) -> Option<(ActionId, Option<ActionId>)> {
        entry.and_then(|entry| t.entries.get(entry.index())).map(|row| (row.action, row.else_))
    }

    /// Its deadline as counted (`owed_deadline`), whether or not the
    /// record is open.
    pub fn deadline(&self, t: &Tables, entry: Option<EntryId>) -> Option<Moment> {
        owed_deadline(t, entry, self.from, false)
    }
}

impl OwedTask {
    /// The task's action and its `else`, from the plan's task row.
    pub fn rows(&self, t: &Tables) -> Option<(ActionId, Option<ActionId>)> {
        t.tasks.get(self.task.index()).map(|row| (row.action, row.else_))
    }

    /// Its deadline as counted (`owed_task_deadline`), whether or not the
    /// record is open.
    pub fn deadline(&self, t: &Tables) -> Option<Moment> {
        owed_task_deadline(t, self.task, self.from, false)
    }
}

/// A record as saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    /// The plan it runs on.
    pub plan: PlanName,
    /// The published version it was started on.
    pub version: u32,
    pub id: RecordId,
    /// Goes up each time the record changes hands. The host raises it.
    pub generation: u32,
    /// The next number for an id: a note's id or a route's instance.
    pub counter: u64,
    /// The entry that started it, once one has.
    pub entry: Option<EntryId>,
    /// The value of every root slot, in the plan's order.
    pub slots: Vec<Value>,
    /// The presented stack, bottom first.
    pub presented: Vec<Presented>,
    /// The moment it first showed something.
    pub first_shown: Option<Moment>,
    /// Whether it has ended, and why.
    pub ended: Option<Ending>,
    /// Its told sends not yet delivered, in the order they were written.
    pub sends: Vec<Sent>,
    /// One per mutation row: what landed in it, its failure, and its sends
    /// out or waiting.
    pub mutations: Vec<MutationRecord>,
    /// One per read row: its answer and its newest ask.
    pub reads: Vec<ReadRecord>,
    /// The `now` of its last step, once one has run. The moment it asks to
    /// be woken at is not saved: loading works it out from the rest, as the
    /// step did, so the two cannot disagree.
    pub now: Option<Moment>,
    /// What it knows.
    pub known: Known,
    /// One per derive row: the moment a derive marked as a fact last became
    /// true, if it has.
    pub stamps: Vec<Option<Moment>>,
    /// One per task row.
    pub tasks: Vec<TaskRecord>,
    /// What it owes a client.
    pub owed: Owed,
    /// A client opened a copy of it at this generation: a Client
    /// Experience is open (working choice 18).
    pub open: bool,
    /// The server has given a copy of it out at this generation and has
    /// not heard it opened (working choice 19).
    pub given: bool,
    /// It was started at rest and its `started` note is not made yet: the
    /// note comes with the first task's action that runs. Number 0 is kept
    /// for it.
    pub unsaid: bool,
    /// `exposed(...)` sends held while their `assigned(...)` read is
    /// unanswered, in the order they were written. Released into `sends` when
    /// that read's answer lands, and dropped if the record ends first.
    pub held_exposures: Vec<HeldExposure>,
    /// Pending cross-surface web handoff on a native client while a
    /// `surface="web"` route is open in Safari / Chrome Custom Tabs.
    pub web_wait: Option<WebSurfaceWait>,
}

/// An `exposed(name)` send waiting while its `assigned(name, ...)` read
/// has no answer yet. Stored in [`Saved`] so it survives save/reload and
/// kill/restore, released into `Record::sends` when that read's answer lands,
/// and dropped only if the record ends before any answer.
#[derive(Clone, Debug, PartialEq)]
pub struct HeldExposure {
    pub read: ReadId,
    pub send: ExternId,
    pub fields: Vec<Value>,
    pub cause: Option<Cause>,
}

/// One root slot modified during a native-to-web handoff action, kept so
/// [`EventKind::WebSurfaceCancel`] can revert transition-owned writes without
/// discarding intervening updates to other slots.
#[derive(Clone, Debug, PartialEq)]
pub struct WebRollbackSlot {
    pub slot: SlotId,
    pub before: Value,
    pub after: Value,
}

/// Pending cross-surface web handoff held on a native record while the
/// host displays a `surface="web"` route in Safari / Chrome Custom Tabs.
#[derive(Clone, Debug, PartialEq)]
pub struct WebSurfaceWait {
    pub route: StackRouteId,
    pub params: Vec<(String, String)>,
    pub query: String,
    pub rollback_slots: Vec<WebRollbackSlot>,
}

/// A record checked against its plan.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub(crate) version: u32,
    pub(crate) id: RecordId,
    pub(crate) generation: u32,
    pub(crate) counter: u64,
    pub(crate) entry: Option<EntryId>,
    pub(crate) state: State,
    pub(crate) presented: Vec<Presented>,
    pub(crate) first_shown: Option<Moment>,
    pub(crate) ended: Option<Ending>,
    pub(crate) sends: Vec<Sent>,
    /// The size of every send's fields, each counted as the record holding
    /// them would be, kept so a step need not add them up.
    pub(crate) sends_size: u32,
    /// `exposed(...)` sends held while their `assigned(...)` read is
    /// unanswered. Persisted in [`Saved::held_exposures`], released into
    /// [`Record::sends`] when that read's answer lands, and dropped only if
    /// the record ends before any answer.
    pub(crate) held_exposures: Vec<HeldExposure>,
    /// The size of every held exposure's fields, each counted as the record
    /// holding them would be, kept so a step need not add them up.
    pub(crate) held_exposures_size: u32,
    pub(crate) now: Option<Moment>,
    /// The moment it asks to be woken at: what `wake_of` gives over the rest
    /// of the record, by the step and by loading alike.
    pub(crate) wake: Option<Moment>,
    pub(crate) known: Known,
    /// The size of what it knows, kept so a `known` need not add it up.
    pub(crate) known_size: u32,
    pub(crate) tasks: Vec<TaskRecord>,
    pub(crate) owed: Owed,
    pub(crate) open: bool,
    pub(crate) given: bool,
    pub(crate) unsaid: bool,
    /// The router's slot, in a plan with a router: the stack is its value,
    /// and `presented` stays empty. Taken from the plan, never saved.
    pub(crate) router: Option<SlotId>,
    /// Live cross-surface wait state on a native client while a `surface="web"`
    /// session is open (not persisted in [`Saved`]).
    pub(crate) web_wait: Option<WebSurfaceWait>,
}

/// Load a plan as a host does: [`Plan::load`] checks its tables, and then
/// the start every new record of it has is worked out. That start comes from
/// the plan alone (its starting values, and its derives over them at the
/// moment 0 knowing only the facts' starting values), so it is part of
/// checking the plan: a plan this accepts makes a [`Record::new`] that
/// succeeds, whatever size or work limit its code would otherwise reach.
/// The start is worked out under the one budget `Record::new` has, so this
/// is bounded like it.
///
/// The code `begin` and `goal` run is read the same way: every entry's `if`
/// and every goal's condition once, with what a new record knows at the
/// moment 0, each under its own step budget as `begin` and `goal` give it.
/// One that trips there, or gives other than a boolean, refuses the plan
/// (`StartTrips`, at the row and field). The counts need nothing more: their
/// size and the work of checking them are bounded by the plan's entries and
/// `MAX_WINDOWS`, which the loader holds each entry's goals inside.
///
/// Step 11 must fit its budget for the largest stack the limits allow:
/// `MAX_PRESENTED` instances of the route costliest to present, each worked
/// out from nothing over the new record, as the step that presents it does.
/// So each route is presented once over that record, borrowed, on a
/// `MAX_PRESENTED`th of `MAX_VIEW_STEPS`; one that needs more is refused
/// (`Routes`, field `work`). What the work is over a later record depends on
/// its values; past this, a step that runs out ends in a fault.
///
/// A `for` whose keys repeat over that record is not refused. Every value
/// a new record has not been handed yet is its type's empty value, and
/// empty values are alike, so keys read from them repeat where the values
/// that arrive later would not. Whether keys repeat is a fact about the
/// values, so it is met when rows are shown: a step that shows two rows
/// with one key ends the Experience. Admission lays such rows out all the
/// same, so the route's whole work is counted (`Bindings::admitting` in
/// the view module).
///
/// All of it, past `Plan::load`, is charged to one budget,
/// `MAX_ADMISSION_WORK`: what the new record knows checked, each condition,
/// the record made and each route presented. Each part runs on its own
/// budget (a condition's and the record's a step's, a route's its share of
/// step 11), cut to what admission has left, and what it used is charged
/// after it. A part that runs out only because admission had too little
/// left refuses the plan (`TooMuchWork`, field `admission`, at that row).
/// Nothing is copied per row, and every unit of the work pays for at most
/// `ADMISSION_BYTES_PER_UNIT` bytes; [`admission_work`] gives the work,
/// admitted or refused.
pub fn load_plan(draft: Tables, provides: &Provides) -> Result<Plan, LoadError> {
    load_plan_with_limits(draft, provides, primer_plan::PlanLimits::mobile())
}

/// Loads and admits a plan enforcing explicit [`primer_plan::PlanLimits`].
pub fn load_plan_with_limits(
    draft: Tables,
    provides: &Provides,
    limits: primer_plan::PlanLimits,
) -> Result<Plan, LoadError> {
    let plan = Plan::load_with_limits(draft, provides, limits)?;
    admit_plan(&plan, MAX_ADMISSION_WORK)?;
    Ok(plan)
}

/// Why a part of admission did not pass: it ran out of what admission had
/// left, or it failed on its own (a trip, or a value of the wrong kind).
enum Part<E> {
    Admission,
    Failed(E),
}

/// Run `part` on a budget of `cap`, cut to what `admission` has left, and
/// charge what it used. `ran_out` says whether its failure is running out
/// of budget, which is admission's when the cap was cut.
fn within<T, E>(
    admission: &mut Budget,
    cap: u32,
    part: impl FnOnce(&mut Budget) -> Result<T, E>,
    ran_out: impl FnOnce(&E) -> bool,
) -> Result<T, Part<E>> {
    let left = admission.left();
    let cut = left < cap;
    let mut budget = admission.sub(left.min(cap));
    let out = part(&mut budget);
    let used = left.min(cap).saturating_sub(budget.left());
    // Never more than admission has left.
    if admission.spend(used, 0).is_err() {
        return Err(Part::Admission);
    }
    match out {
        Ok(value) => Ok(value),
        Err(error) if cut && ran_out(&error) => Err(Part::Admission),
        Err(error) => Err(Part::Failed(error)),
    }
}

/// Admit a loaded plan on a budget of `work` (the module note on
/// `load_plan`); the work it took.
pub(crate) fn admit_plan(plan: &Plan, work: u32) -> Result<u32, LoadError> {
    let mut admission = Budget::with_limits(work, plan.limits());
    admitting(plan, &mut admission)?;
    Ok(work.saturating_sub(admission.left()))
}

/// What admitting a loaded plan takes, as [`load_plan`] admits it after
/// [`Plan::load`]: the work it did, at most `MAX_ADMISSION_WORK`, and
/// whether the plan is admitted. The work is counted when it is refused too.
pub fn admission_work(plan: &Plan) -> (u32, Result<(), LoadError>) {
    let mut admission = Budget::with_limits(MAX_ADMISSION_WORK, plan.limits());
    let admitted = admitting(plan, &mut admission);
    (MAX_ADMISSION_WORK.saturating_sub(admission.left()), admitted)
}

/// Admission on `admission`, which it spends (the module note on
/// `load_plan`).
fn admitting(plan: &Plan, admission: &mut Budget) -> Result<(), LoadError> {
    let refused = |table: Table, row: usize, field: &'static str, problem: Problem| {
        LoadError::Malformed(Malformed {
            table,
            row: u32::try_from(row).unwrap_or(u32::MAX),
            field,
            at: None,
            problem,
        })
    };
    let out_of_work = |table: Table, row: usize| refused(table, row, "admission", Problem::TooMuchWork);
    let t = plan.tables();
    // What a new record knows, made from the plan's starts, which the loader
    // holds inside `MAX_KNOWN_SIZE`, then checked on admission's budget.
    let known = Known::start(t).ok_or_else(|| refused(Table::Header, 0, "start", Problem::StartTrips))?;
    // Its check cannot tell running out from not holding, so a failure on a
    // cut budget is admission's.
    let known_size = match within(
        admission,
        Budget::for_load_with_limits(plan.limits()).left(),
        |budget| known.holds(t, None, budget).ok_or(()),
        |_| true,
    ) {
        Ok(size) => size,
        Err(Part::Admission) => return Err(out_of_work(Table::Header, 0)),
        Err(Part::Failed(())) => return Err(refused(Table::Header, 0, "start", Problem::StartTrips)),
    };
    let condition = |admission: &mut Budget, code: primer_plan::Code| {
        within(
            admission,
            MAX_STEPS,
            |budget| crate::begin::outside_within(t, code, &known, Moment(0), budget),
            |trip| trip.kind == TripKind::StepLimit,
        )
    };
    for (row, entry) in t.entries.iter().enumerate() {
        if let Some(code) = entry.if_ {
            match condition(admission, code) {
                Ok(Some(_)) => {}
                Ok(None) | Err(Part::Failed(_)) => return Err(refused(Table::Entries, row, "if", Problem::StartTrips)),
                Err(Part::Admission) => return Err(out_of_work(Table::Entries, row)),
            }
        }
    }
    let at = |fault: Fault| {
        let (table, row, field) = match fault.body {
            Some(Body::SlotStart(slot)) => (Table::Slots, slot.0, "start"),
            Some(Body::Derive(derive)) => (Table::Derives, derive.0, "body"),
            Some(Body::Prop(row)) => (Table::RouteProps, row.0, "value"),
            Some(Body::OwnStart(slot)) => (Table::ComponentSlots, slot.0, "start"),
            Some(Body::Binding(binding)) => (Table::Bindings, binding.0, "value"),
            Some(Body::Subject(region)) => (Table::Regions, region.0, "subject"),
            Some(Body::Key(region)) => (Table::Regions, region.0, "key"),
            Some(Body::ArmProp(row)) => (Table::ArmProps, row.0, "value"),
            Some(Body::Input(input)) => (Table::Inputs, input.0, "value"),
            // The start runs no other body, and what a new record knows
            // the loader has checked.
            _ => (Table::Header, 0, "start"),
        };
        LoadError::Malformed(Malformed {
            table,
            row,
            field,
            at: fault.trip.map(|trip| trip.at),
            problem: Problem::StartTrips,
        })
    };
    let ran_out = |fault: &Fault| fault.trip.as_ref().is_some_and(|trip| trip.kind == TripKind::StepLimit);
    let record = match within(
        admission,
        MAX_STEPS,
        |budget| Record::built(plan, RecordId(0), known, known_size, &Held::default(), None, true, budget),
        ran_out,
    ) {
        Ok(record) => record,
        Err(Part::Admission) => return Err(out_of_work(Table::Header, 0)),
        Err(Part::Failed(fault)) => return Err(at(fault)),
    };
    let share = MAX_VIEW_STEPS / MAX_PRESENTED;
    let routes = (0..t.routes.len()).map(|row| (Table::Routes, row, Shown::Route(RouteId(u32::try_from(row).unwrap_or(u32::MAX)))));
    // A row of the router's stack is sized the same way, its fills worked
    // out for an entry with no parameter text.
    let rows = (0..t.stack_routes.len())
        .map(|row| (Table::StackRoutes, row, Shown::Entry(StackRouteId(u32::try_from(row).unwrap_or(u32::MAX)))));
    for (table, row, shown) in routes.chain(rows) {
        match within(
            admission,
            share,
            |budget| crate::view::presenting_work(plan, &record, shown, true, budget),
            ran_out,
        ) {
            Ok(()) => {}
            Err(Part::Admission) => return Err(out_of_work(table, row)),
            Err(Part::Failed(fault)) if ran_out(&fault) => return Err(refused(table, row, "work", Problem::StartTrips)),
            Err(Part::Failed(fault)) => return Err(at(fault)),
        }
    }
    Ok(())
}

impl Record {
    /// A record that has not started: generation 0, every slot at its
    /// starting value, every resource loading, every fact at its starting
    /// value, every task idle, its derives worked out at its clock. For a
    /// plan from [`load_plan`] this never fails.
    pub fn new(plan: &Plan, id: RecordId) -> Result<Record, Fault> {
        // The loader checked every fact's start and that what a new record
        // knows is inside `MAX_KNOWN_SIZE`.
        let known = Known::start(plan.tables()).ok_or_else(Fault::mismatch)?;
        Record::made(plan, id, &known, &Held::default(), None, true)
    }

    /// A new record for a `start`, made at `now` knowing what its host
    /// knows, so the start's action reads it (a provisional choice: a new
    /// record is made with what its host knows). What is known is checked as
    /// a `known` event's values and a saved record's are, with every moment
    /// at or before `now`, before anything of it is copied; refused with
    /// `record.mismatch` otherwise. The record's clock is `now`, so its
    /// derives are worked out there and it loads again as itself. Its
    /// derives read what is known, so a fault in them is the same fault a
    /// step that took the same `known` would end in. A host starting a
    /// record does not call this itself: `begin` does, and hands back the
    /// record with the counts, so no host holds one without the other.
    ///
    /// It is the one owner of what a read holds at the start: each read
    /// starts empty but for one the host already holds an answer for
    /// (`held`), which starts answered for the arguments worked out as the
    /// record is made, or with the `shape` failure when the answer is not
    /// of the read's answer type (`state::build`). What is held is checked
    /// as what is known is ([`Held::holds`]), and refused with
    /// `record.mismatch` the same way. Nothing is said for it: no ask, no
    /// call id, no number.
    pub fn make(plan: &Plan, id: RecordId, known: &Known, held: &Held, now: Moment) -> Result<Record, Fault> {
        Record::made(plan, id, known, held, Some(now), true)
    }

    /// What `make` makes without working out the derives, for a start whose
    /// derives trip on what its host knows: only for the step module to end
    /// at once in that fault (`step::start_faulted`), which drops the
    /// derives, so no record without them is ever handed out open.
    pub(crate) fn unmade(plan: &Plan, id: RecordId, known: &Known, held: &Held, now: Moment) -> Result<Record, Fault> {
        Record::made(plan, id, known, held, Some(now), false)
    }

    /// The one place a record is made: with its derives worked out, or
    /// (`derives` false) without them.
    fn made(plan: &Plan, id: RecordId, known: &Known, held: &Held, now: Option<Moment>, derives: bool) -> Result<Record, Fault> {
        let t = plan.tables();
        let limits = plan.limits();
        // Checked as loading a record checks it, under loading's budget.
        let mut budget = Budget::for_load_with_limits(limits);
        let known_size = known.holds(t, now, &mut budget).ok_or_else(Fault::mismatch)?;
        if !held.holds(t, &mut budget) {
            return Err(Fault::mismatch());
        }
        Record::built(plan, id, known.clone(), known_size, held, now, derives, &mut Budget::for_limits(limits))
    }

    /// A record made from what is known, already checked (`known_size` its
    /// size), and what is held for its reads, already checked, its start
    /// worked out on `budget`, a step's.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn built(
        plan: &Plan,
        id: RecordId,
        known: Known,
        known_size: u32,
        held: &Held,
        now: Option<Moment>,
        derives: bool,
        budget: &mut Budget,
    ) -> Result<Record, Fault> {
        let t = plan.tables();
        // The start's starting values and derives are worked out under one
        // step's budget, as a step works out what it leaves: loading works
        // out the same again, so it does no more than a step paid for
        // (`Budget::for_load`).
        let env = Env {
            now: Record::clock_of(now),
            known: &known,
        };
        let state = build(t, plan.name(), None, None, None, held, derives, Some(env), vec![None; t.derives.len()], budget);
        let state = budget.finish(state)?;
        Ok(Record {
            version: t.header.version,
            id,
            generation: 0,
            counter: 0,
            entry: None,
            state,
            presented: Vec::new(),
            first_shown: None,
            ended: None,
            sends: Vec::new(),
            sends_size: 0,
            held_exposures: Vec::new(),
            held_exposures_size: 0,
            now,
            wake: None,
            known,
            known_size,
            tasks: vec![TaskRecord::default(); t.tasks.len()],
            owed: Owed::default(),
            open: false,
            given: false,
            unsaid: false,
            router: plan.router_slot(),
            web_wait: None,
        })
    }

    /// The `now` a record's derives are worked out at: its last step's, or,
    /// for a record no step has run, the moment 0. The one place this is
    /// decided; nothing in a record that has not started reads it but its
    /// derives, and the first step works them out again at its own `now`.
    pub(crate) fn clock_of(now: Option<Moment>) -> Moment {
        now.unwrap_or(Moment(0))
    }

    /// Check a saved record against its plan. It is refused with
    /// `record.mismatch`, never repaired, when it is for another plan or
    /// version, its slots differ from the plan's `slots` in number or type,
    /// it is past the record's size, its stack is deeper than
    /// `MAX_PRESENTED` or names a route no `go` presents, a send is not
    /// one a step could have written (see `sends_fit` and `numbers_hold`), an owed action is not one a step could have owed (see
    /// `owed_holds`), its generation is past `MAX_GENERATION`, or its
    /// lifecycle is not one a step can leave (see `lifecycle_holds`), or it
    /// has not started and a slot does not hold its starting value (no step
    /// changes a slot of a record that has not started;
    /// `state::at_starting_values`). Then the derives of a record that has not ended
    /// are worked out, which can fault like any derive.
    ///
    /// Everything that comes from the saved record is measured and bounded
    /// before it is type checked or kept, and the budget comes first.
    pub fn load(plan: &Plan, saved: Saved) -> Result<Record, Fault> {
        let mut budget = Budget::for_load_with_limits(plan.limits());
        Self::load_inner(plan, saved, &mut budget).map_err(|Failed| budget.take_fault())
    }

    fn load_inner(plan: &Plan, saved: Saved, budget: &mut Budget) -> RunResult<Record> {
        let t = plan.tables();
        // In a plan with a router, what is presented is its slot's stack;
        // the value is checked with the slots below.
        let router = plan.router_slot();
        let shows = match router {
            Some(slot) => saved.slots.get(slot.index()).is_some_and(|value| crate::router::count(value) > 0),
            None => !saved.presented.is_empty(),
        };
        if saved.plan != plan.name()
            || saved.version != t.header.version
            || saved.slots.len() != t.slots.len()
            || saved.presented.len() > MAX_PRESENTED as usize
            || saved.sends.len().saturating_add(saved.held_exposures.len()) > MAX_SENDS as usize
            || saved.mutations.len() != t.mutations.len()
            || saved.reads.len() != t.reads.len()
            || saved.stamps.len() != t.derives.len()
            || saved.tasks.len() != t.tasks.len()
            || saved.generation > MAX_GENERATION
            || (router.is_some() && !saved.presented.is_empty())
            || !lifecycle_holds(&saved, shows, router.is_some())
            || !unsaid_holds(t, &saved)
            || !clock_holds(&saved)
        {
            return Err(budget.fail_mismatch());
        }
        if !ending_holds(t, &saved, budget) {
            return Err(budget.fail_mismatch());
        }

        // What it knows, its stamps, when it first showed and its tasks,
        // each against its row and the record's last `now`.
        let known_size = saved.known.holds(t, saved.now, budget).ok_or_else(|| budget.fail_mismatch())?;
        budget.spend_mismatch(u32::try_from(saved.stamps.len()).unwrap_or(u32::MAX))?;
        let by_now = |m: Moment| saved.now.is_some_and(|now| m <= now);
        for (stamp, row) in saved.stamps.iter().zip(&t.derives) {
            if stamp.is_some_and(|m| !row.fact || !by_now(m)) {
                return Err(budget.fail_mismatch());
            }
        }
        // A step sets `first_shown` to its own `now`, once.
        if saved.first_shown.is_some_and(|m| !by_now(m)) {
            return Err(budget.fail_mismatch());
        }
        let max_val = budget.max_value_size();
        // Each task, its key measured and charged before it is looked at.
        budget.spend_mismatch(u32::try_from(saved.tasks.len()).unwrap_or(u32::MAX))?;
        for (task, row) in saved.tasks.iter().zip(&t.tasks) {
            if let Some(key) = &task.key {
                let measure = budget.need(key.measure_with(max_val))?;
                budget.spend_mismatch(measure.size)?;
            }
            let needs_client = t.actions.get(row.action.index()).is_some_and(primer_plan::ActionRow::needs_client);
            if !task_holds(row, needs_client, saved.now, task) {
                return Err(budget.fail_mismatch());
            }
        }

        if let Some(entry) = saved.entry {
            if entry.index() >= t.entries.len() {
                return Err(budget.fail_mismatch());
            }
        }
        // Every route exists, and instances go up the stack. Number 0 is the
        // `started` note, and each instance's `shown` note is the number
        // after it, so every instance is at least 1 and two below the
        // counter: each is distinct and none is made again.
        budget.spend_mismatch(u32::try_from(saved.presented.len()).unwrap_or(u32::MAX))?;
        let mut below: Option<Instance> = None;
        for presented in &saved.presented {
            let ordered = below.is_none_or(|below| below < presented.instance);
            let numbered = presented.instance.0 >= 1 && presented.instance.0.saturating_add(1) < saved.counter;
            if !plan.goes_to(presented.route) || !ordered || !numbered {
                return Err(budget.fail_mismatch());
            }
            below = Some(presented.instance);
        }

        // Each send and held exposure, then every number they hold.
        let sends_size = sends_fit(plan, &saved.sends, budget).ok_or_else(|| budget.fail_mismatch())?;
        let held_exposures_size =
            held_exposures_fit(plan, &saved.held_exposures, sends_size, budget).ok_or_else(|| budget.fail_mismatch())?;
        if !mutations_hold(plan, &saved.mutations, budget)
            || !reads_hold(t, &saved.reads, budget)
            || !numbers_hold(&saved, budget)
            || !owed_holds(t, &saved, budget)
            || !web_wait_holds(t, router, &saved, budget)
        {
            return Err(budget.fail_mismatch());
        }

        // The slots: each measured (a walk that stops at the size rule),
        // their total inside the state's size, charged, then type checked.
        let mut kept: Vec<(Value, Measure)> = Vec::with_capacity(saved.slots.len());
        let mut total: u32 = 0;
        for (value, row) in saved.slots.into_iter().zip(&t.slots) {
            let measure = budget.need(value.measure_with(max_val))?;
            total = total.saturating_add(measure.size);
            if total > MAX_STATE_SIZE {
                return Err(budget.fail_mismatch());
            }
            budget.spend_mismatch(measure.size)?;
            budget.spend_mismatch(measure.size)?;
            if !t.fits_with(&value, row.ty, max_val) {
                return Err(budget.fail_mismatch());
            }
            // The router's stack is one a step could have left. Its size
            // was charged above; checking it walks it once more.
            if router.is_some_and(|slot| slot.index() == kept.len()) {
                budget.spend_mismatch(measure.size)?;
                if !crate::router::holds(&value) {
                    return Err(budget.fail_mismatch());
                }
            }
            kept.push((value, measure));
        }
        // The record is whole: every entry kept in a slot other than the
        // router's, outside a router value, has an id the router has given
        // out, below its next id, and every router value kept there is a
        // stack. Each such slot is walked once more, charged by its size.
        // Nothing else the record holds can keep either: the plan loader
        // refuses an entry's action that takes one, a resource, a fact or a
        // declaration's answer whose type holds one, and a saved slot that
        // holds one.
        if let Some(next) = router
            .and_then(|slot| kept.get(slot.index()))
            .and_then(|(value, _)| crate::router::next_of(value))
        {
            for slot in plan.kept_slots() {
                let (Some((value, measure)), Some(row)) = (kept.get(slot.index()), t.slots.get(slot.index())) else {
                    return Err(budget.fail_mismatch());
                };
                budget.spend_mismatch(measure.size)?;
                if !t.largest_kept_with(value, row.ty, max_val).is_some_and(|largest| largest < next) {
                    return Err(budget.fail_mismatch());
                }
            }
            if let Some(wait) = saved.web_wait.as_ref() {
                for entry in &wait.rollback_slots {
                    if !plan.kept_slots().contains(&entry.slot) {
                        continue;
                    }
                    let Some(row) = t.slots.get(entry.slot.index()) else {
                        return Err(budget.fail_mismatch());
                    };
                    let before_m = budget.need(entry.before.measure_with(max_val))?;
                    let after_m = budget.need(entry.after.measure_with(max_val))?;
                    budget.spend_mismatch(before_m.size.saturating_add(after_m.size))?;
                    if !t.largest_kept_with(&entry.before, row.ty, max_val).is_some_and(|largest| largest < next)
                        || !t.largest_kept_with(&entry.after, row.ty, max_val).is_some_and(|largest| largest < next)
                    {
                        return Err(budget.fail_mismatch());
                    }
                }
            }
        }
        // A record that has not started holds the values it was made with,
        // its slots' starting values: no step changes a slot of one.
        if saved.entry.is_none() {
            let held = kept.iter().map(|(value, measure)| (value, measure));
            if crate::state::at_starting_values(t, router, held, budget) != Some(true) {
                return Err(budget.fail_mismatch());
            }
        }
        let env = Env {
            now: Record::clock_of(saved.now),
            known: &saved.known,
        };
        let derives = saved.ended.is_none();
        let state = build(
            t,
            plan.name(),
            Some(kept),
            Some(saved.mutations),
            Some(saved.reads),
            &Held::default(),
            derives,
            Some(env),
            saved.stamps,
            budget,
        )?;
        // Every step stamps a derive marked as a fact that it finds true,
        // unless it is open (it read an open resource or an open derive),
        // which it never stamps; a record no step has run on, made with a
        // clock or not, has none.
        if saved.ended.is_none() && saved.entry.is_some() {
            budget.spend_mismatch(u32::try_from(t.derives.len()).unwrap_or(u32::MAX))?;
            let stamped_wrong = t.derives.iter().zip(&state.derives).zip(&state.stamps).zip(&state.derive_seen).any(
                |(((row, value), stamp), seen)| {
                    row.fact && if seen.open { stamp.is_some() } else { *value == Value::Bool(true) && stamp.is_none() }
                },
            );
            if stamped_wrong {
                return Err(budget.fail_mismatch());
            }
        }
        let wake = match (saved.entry, saved.now, saved.ended.is_none()) {
            (Some(entry), Some(now), true) => {
                let env = Env {
                    now,
                    known: &saved.known,
                };
                // What a step works out at its end it worked out under its
                // own budget, at most a fresh step's.
                let worked = schedule(
                    t,
                    &state,
                    entry,
                    env,
                    &saved.tasks,
                    &saved.owed,
                    saved.open,
                    &mut Budget::for_limits(plan.limits()),
                )
                .map_err(|_| budget.fail_mismatch())?;
                if !worked.settled {
                    return Err(budget.fail_mismatch());
                }
                worked.wake
            }
            _ => None,
        };
        Ok(Record {
            version: saved.version,
            id: saved.id,
            generation: saved.generation,
            counter: saved.counter,
            entry: saved.entry,
            state,
            presented: saved.presented,
            first_shown: saved.first_shown,
            ended: saved.ended,
            sends: saved.sends,
            sends_size,
            held_exposures: saved.held_exposures,
            held_exposures_size,
            now: saved.now,
            wake,
            known: saved.known,
            known_size,
            tasks: saved.tasks,
            owed: saved.owed,
            open: saved.open,
            given: saved.given,
            unsaid: saved.unsaid,
            router: plan.router_slot(),
            web_wait: saved.web_wait,
        })
    }

    /// Pending cross-surface web handoff state while this native record waits
    /// for a hosted `surface="web"` session to complete or cancel.
    pub fn web_surface_waiting(&self) -> Option<&WebSurfaceWait> {
        self.web_wait.as_ref()
    }

    /// The record as plain data. Its derives are left out.
    pub fn save(&self) -> Saved {
        Saved {
            plan: self.state.plan(),
            version: self.version,
            id: self.id,
            generation: self.generation,
            counter: self.counter,
            entry: self.entry,
            slots: self.state.slots().to_vec(),
            presented: self.presented.clone(),
            first_shown: self.first_shown,
            ended: self.ended.clone(),
            sends: self.sends.clone(),
            mutations: self.state.mutations.clone(),
            reads: self.state.reads.clone(),
            now: self.now,
            known: self.known.clone(),
            stamps: self.state.stamps.clone(),
            tasks: self.tasks.clone(),
            owed: self.owed.clone(),
            open: self.open,
            given: self.given,
            unsaid: self.unsaid,
            held_exposures: self.held_exposures.clone(),
            web_wait: self.web_wait.clone(),
        }
    }

    /// The server gives a copy of its record to a client: it marks that it
    /// has given the record out at this generation and not heard it opened
    /// (`given`), and returns the copy, the same record with `given` cleared,
    /// the generation kept, `open` as this record has it, and each slot that
    /// is not saved as she goes at its starting value (`reset_unsaved`),
    /// even when a server action changed it. A saved slot is given as it
    /// stands. A record that has not started or has ended is not marked: it
    /// has nothing to give out. An open record is not marked either: it has
    /// been heard opened.
    ///
    /// The copy is refused with the fault `reset_unsaved` gives, and then
    /// this record is not marked: no copy went out.
    ///
    /// Working choice 24 lives here: a copy of an open record is open. Its
    /// owed deadlines stay stopped, so it loads as the server's record does,
    /// and a client's `arrive` does not drop a `do` whose deadline passed
    /// while the record was open.
    pub fn give(&mut self, plan: &Plan) -> Result<Record, Fault> {
        let mut copy = self.clone();
        copy.given = false;
        let copy = reset_unsaved(plan, copy)?;
        if self.entry.is_some() && self.ended.is_none() && !self.open {
            self.given = true;
        }
        Ok(copy)
    }

    /// The server's record of a start a client made and forwarded, with the
    /// counts after it and the effects of the step that settles it. The
    /// start is counted through the client's `started` note it stands for,
    /// taken into the counts as a host takes it (`noted`), so a host that
    /// hears that note again finds it taken. A start at rest whose note the
    /// client has not made (`unsaid`, the copy's mark when it said the
    /// start) is not counted here: the counts mark its record open, the
    /// record carries `unsaid`, and the start is counted when the copy that
    /// runs the first task's action makes the note (`say_started`), once.
    /// The record has the entry set,
    /// its `do` owed with `fields` from `now`, is `open`, and numbers from
    /// after the client's `started` note. Then the server runs on it, at
    /// `now`, the step an `opened` runs (`step::step`, from step 6 on), and
    /// this returns what that step returns: what the start arms is armed, a
    /// task that needs no client and is due at once fires (its sends carry
    /// their cause), an exit that holds ends the record with its effects,
    /// and the `do` stays owed, since the record is open. The step's notes
    /// are taken into the counts as a host takes them (`noted`). It makes no
    /// `started` note of its own.
    ///
    /// It refuses, with `record.mismatch`, what `begin` would refuse about
    /// the counts, the entry and the fields: counts that do not load, that
    /// say a record is open (one Experience is open at a time on the
    /// server's counts too, as `begin` declines `Open`), or that have no
    /// room for the start, an entry the plan lacks or a client does not
    /// start, fields its action does not take, `unsaid` on a start that is
    /// not at rest, what is known that does not hold at `now`, and held
    /// answers that are not well formed for the plan (`Held::holds`).
    ///
    /// `held` is the answers the server's host holds for reads of the root,
    /// as for any start (`begin`): each read it names starts answered, or
    /// with the `shape` failure when the answer is not of the read's type,
    /// and is not asked ([`Record::make`]). A host that holds none hands
    /// [`Held::default`]. It does
    /// not read the frequency rule or the entry's `if`: the client's
    /// `begin` read them. The fields are measured and the
    /// counts checked under loading's budget, as `Record::load` charges its
    /// work. A start whose derives trip on what is known is refused with
    /// that fault.
    ///
    /// Working choice 12, amended, lives here: a forwarded start is settled
    /// by one step.
    #[allow(clippy::too_many_arguments)]
    pub fn forwarded(
        plan: &Plan,
        counts: &Counts,
        id: RecordId,
        known: &Known,
        held: &Held,
        entry: EntryId,
        fields: Vec<Value>,
        unsaid: bool,
        now: Moment,
    ) -> Result<(Record, Counts, Vec<Effect>), Fault> {
        let t = plan.tables();
        let mismatch = Fault::mismatch;
        if !counts_hold(plan, counts) {
            return Err(mismatch());
        }
        let (Some(row), Some(entry_counts)) = (t.entries.get(entry.index()), counts.entries.get(entry.index())) else {
            return Err(mismatch());
        };
        if row.starts != primer_plan::Place::Client || (unsaid && !matches!(row.on, primer_plan::On::Rest(_))) {
            return Err(mismatch());
        }
        // One Experience is open at a time on the server's counts too: as
        // `begin` declines `Open`, and then its room check.
        if counts.any_open() || !room_for_start(entry_counts) {
            return Err(mismatch());
        }
        let mut budget = Budget::for_load();
        let params = t.params(row.action).ok_or_else(mismatch)?;
        admit(t, &fields, params, &mut budget).map_err(|_| mismatch())?;
        // What the host hands in is measured and refused before anything
        // copies it, as `begin` refuses it.
        if known.holds(t, Some(now), &mut budget).is_none() {
            return Err(mismatch());
        }
        // The server's record: what only her device knows is open from its
        // start, as the server's side of an `arrive` leaves it, and each
        // read its host holds an answer for answered from the start
        // (`Record::make`), as every start on the server is.
        let mut record = Record::make(plan, id, &known.as_started_on(t, Side::Server), held, now)?;
        record.entry = Some(entry);
        // Number 0 is the `started` note the client's start made, or keeps
        // for the first task's action (`unsaid`).
        record.counter = 1;
        record.unsaid = unsaid;
        record.owed.entry = Some(OwedEntry { args: fields, from: now });
        record.open = true;
        let event = Event {
            now,
            side: Side::Server,
            plan: plan.name(),
            generation: record.generation,
            kind: EventKind::Opened,
        };
        let settled = crate::step::step(plan, record, crate::view::View::default(), event);
        // The client's `started` note, number 0, when it made it, then the
        // step's, which hold that note when this step's task makes it.
        let opened = opened(counts, entry, now);
        let mut after = if unsaid {
            opened
        } else {
            noted(plan, &opened, entry, NoteKind::Started, now).unwrap_or(opened)
        };
        let notes = settled.effects.iter().filter_map(|effect| match effect {
            Effect::Note { kind, .. } => Some(*kind),
            _ => None,
        });
        for kind in notes {
            after = noted(plan, &after, entry, kind, now).unwrap_or(after);
        }
        Ok((settled.record, after, settled.effects))
    }

    pub fn plan(&self) -> PlanName {
        self.state.plan()
    }

    /// Whether a Client Experience is open: a client said it opened a copy
    /// at this generation.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the server has given a copy of this record out at this
    /// generation and not heard it opened.
    pub fn is_given(&self) -> bool {
        self.given
    }

    /// Whether this is a start at rest whose `started` note no task's
    /// action has made yet.
    pub fn is_unsaid(&self) -> bool {
        self.unsaid
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn id(&self) -> RecordId {
        self.id
    }

    pub fn generation(&self) -> u32 {
        self.generation
    }

    pub fn counter(&self) -> u64 {
        self.counter
    }

    pub fn entry(&self) -> Option<EntryId> {
        self.entry
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// Whether `instance`'s presentation has settled (`e.presented == true`).
    pub fn is_presentation_settled(&self, instance: Instance) -> bool {
        self.state.is_presentation_settled(instance)
    }

    /// Live stack instances whose presentations have settled (sorted ascending).
    pub fn settled_presentations(&self) -> &[Instance] {
        &self.state.settled_presentations
    }

    /// Restore ephemeral presentation-settled marks for surviving live stack
    /// instances (e.g. during hot-reload `Adopt`), filtering to instances
    /// currently present on [`Record::stack`], and recomputing derives so
    /// presentation-dependent root derives reflect the restored marks before
    /// view/component reconciliation consumes them.
    pub fn restore_settled_presentations(&mut self, plan: &Plan, instances: &[Instance]) -> Result<(), Fault> {
        let live: Vec<Instance> = self.stack().into_iter().map(|on| on.instance).collect();
        let before = core::mem::take(&mut self.state.settled_presentations);
        for &inst in instances {
            if live.contains(&inst) {
                self.state.mark_presentation_settled(inst);
            }
        }
        if self.ended.is_none() && self.state.settled_presentations != before {
            let env = Env {
                now: Record::clock_of(self.now),
                known: &self.known,
            };
            let mut budget = Budget::for_load_with_limits(plan.limits());
            self.state
                .rework(plan.tables(), Some(env), false, &mut budget)
                .map_err(|Failed| budget.take_fault())?;
        }
        Ok(())
    }

    pub fn slot(&self, slot: SlotId) -> Option<&Value> {
        self.state.slot(slot)
    }

    pub fn derive(&self, derive: DeriveId) -> Option<&Value> {
        self.state.derive(derive)
    }

    /// The presented stack, bottom first. Empty in a plan with a router,
    /// whose stack is [`Record::stack`].
    pub fn presented(&self) -> &[Presented] {
        &self.presented
    }

    /// The stack, bottom first: what `presented` holds, or in a plan with a
    /// router the router slot's entries, each by its id.
    pub fn stack(&self) -> Vec<OnStack> {
        match self.router {
            Some(slot) => self
                .state
                .slots
                .get(slot.index())
                .map(crate::router::entries)
                .unwrap_or_default()
                .into_iter()
                .map(|entry| OnStack {
                    shown: Shown::Entry(entry.route),
                    instance: entry.instance,
                })
                .collect(),
            None => self
                .presented
                .iter()
                .map(|presented| OnStack {
                    shown: Shown::Route(presented.route),
                    instance: presented.instance,
                })
                .collect(),
        }
    }

    /// The plan-declared URL address (path with substituted parameters and
    /// optional `?query`) of router entry `instance`, or `None` for plans
    /// without a router or when `instance` is not on the router stack.
    pub fn entry_address(&self, t: &Tables, instance: Instance) -> Option<String> {
        let slot = self.router?;
        let router_val = self.state.slots.get(slot.index())?;
        let found = crate::router::find(router_val, instance)?;
        let (_, route, params, query) = crate::router::entry(found)?;
        crate::address::format_entry_address(t, route, params, query)
    }

    /// Whether anything is presented: `presented`, or the router's stack.
    pub fn shows(&self) -> bool {
        match self.router {
            Some(slot) => self.state.slots.get(slot.index()).is_some_and(|value| crate::router::count(value) > 0),
            None => !self.presented.is_empty(),
        }
    }

    /// How many instances the stack holds.
    pub(crate) fn depth(&self) -> usize {
        match self.router {
            Some(slot) => self.state.slots.get(slot.index()).map_or(0, crate::router::count),
            None => self.presented.len(),
        }
    }

    pub fn first_shown(&self) -> Option<Moment> {
        self.first_shown
    }

    pub fn ended(&self) -> Option<Ending> {
        self.ended.clone()
    }

    /// Each mutation's place, by row.
    pub fn mutations(&self) -> &[MutationRecord] {
        &self.state.mutations
    }

    /// Each read's place, by row.
    pub fn reads(&self) -> &[ReadRecord] {
        &self.state.reads
    }

    /// Whether it awaits anything: a send into a mutation out or waiting,
    /// or a read's ask out.
    pub(crate) fn awaits(&self) -> bool {
        awaits(&self.state.mutations, &self.state.reads)
    }

    /// The told sends not yet delivered, in the order they were written.
    pub fn sends(&self) -> &[Sent] {
        &self.sends
    }

    /// The `exposed(...)` sends waiting for their `assigned(...)` read to answer.
    pub fn held_exposures(&self) -> &[HeldExposure] {
        &self.held_exposures
    }

    /// The `now` of its last step.
    pub fn now(&self) -> Option<Moment> {
        self.now
    }

    /// The moment it last asked to be woken at.
    pub fn wake(&self) -> Option<Moment> {
        self.wake
    }

    pub fn known(&self) -> &Known {
        &self.known
    }

    /// The moment each derive marked as a fact last became true, by row.
    pub fn stamps(&self) -> &[Option<Moment>] {
        &self.state.stamps
    }

    /// Every task, by row.
    pub fn tasks(&self) -> &[TaskRecord] {
        &self.tasks
    }

    pub fn task(&self, task: TaskId) -> Option<&TaskRecord> {
        self.tasks.get(task.index())
    }

    /// What it owes a client.
    pub fn owed(&self) -> &Owed {
        &self.owed
    }

    /// Whether a task is armed or due.
    pub(crate) fn armed(&self) -> bool {
        self.tasks.iter().any(|task| task.state.open())
    }

    /// Whether a task is due: come, and waiting for a client that can run
    /// its action.
    pub(crate) fn task_due(&self) -> bool {
        self.tasks.iter().any(|task| matches!(task.state, TaskState::Due { .. }))
    }

    /// The host delivered these sends: they leave the record. This is not an
    /// event and not a step; ids that name no send here change nothing, and
    /// a list of more than `MAX_SENDS` ids, more than a record holds, is
    /// refused whole and changes nothing, so the work is bounded whatever
    /// the host hands in. The sends are in counter order, so each id is
    /// found by binary search.
    pub fn delivered(mut self, ids: &[SentId]) -> Record {
        if ids.len() > MAX_SENDS as usize {
            return self;
        }
        let mut gone = vec![false; self.sends.len()];
        for id in ids {
            if let Ok(position) = self.sends.binary_search_by(|sent| sent.id.counter.cmp(&id.counter)) {
                let same = self.sends.get(position).is_some_and(|sent| sent.id == *id);
                if let (true, Some(mark)) = (same, gone.get_mut(position)) {
                    *mark = true;
                }
            }
        }
        let mut marks = gone.into_iter();
        let mut removed: u32 = 0;
        self.sends.retain(|sent| {
            let leave = marks.next().unwrap_or(false);
            if leave {
                removed = removed.saturating_add(
                    send_size_with(&sent.fields, primer_plan::limits::WORKSPACE_TOOL_MAX_VALUE_SIZE).unwrap_or(0),
                );
            }
            !leave
        });
        self.sends_size = self.sends_size.saturating_sub(removed);
        self
    }

    /// Replaces the record's active stack with a single entry presenting `shown`,
    /// keeping root slots, known resources, and derives intact so interactive
    /// canvas previews can launch any route component directly in place.
    ///
    /// Recomputes derives, stamps any newly-true fact derives, and reconciles
    /// task arming/disarming at `now` (never earlier than the record's clock)
    /// so route-dependent tasks settle cleanly without backdating newly armed
    /// timers.
    pub fn with_preview_route(&self, plan: &Plan, shown: Shown, now: Moment) -> Result<Self, Fault> {
        let entry = self.entry.ok_or_else(Fault::mismatch)?;
        if self.ended.is_some() {
            return Err(Fault::mismatch());
        }
        let t = plan.tables();
        let limits = plan.limits();
        let max_val = limits.max_value_size;
        let mut record = self.clone();
        match (record.router, shown) {
            (Some(slot), Shown::Entry(route)) => {
                let row = t.stack_routes.get(route.index()).ok_or_else(Fault::mismatch)?;
                let params = vec![Value::Text(String::new()); row.params.len as usize];
                let next_id = record
                    .state
                    .slots()
                    .get(slot.index())
                    .and_then(|value| crate::router::parts(value).map(|(_, next)| next))
                    .unwrap_or(1);
                let place = crate::router::location(route, params, String::new());
                let empty = Value::Record(vec![
                    Value::List(Vec::new()),
                    Value::Number(primer_plan::Number::saturate(next_id as f64)),
                ]);
                let next_router =
                    crate::router::change(primer_plan::RouterOp::Push, empty, Some(&place))
                        .map_err(|_| Fault::mismatch())?;
                if !crate::router::holds(&next_router) {
                    return Err(Fault::mismatch());
                }
                let measure = next_router
                    .measure_with(max_val)
                    .ok_or_else(Fault::mismatch)?;
                record.state.set_slot(slot, next_router, measure);
                let mut total: u32 = 0;
                for value in record.state.slots() {
                    let m = value.measure_with(max_val).ok_or_else(Fault::mismatch)?;
                    total = total.saturating_add(m.size);
                    if total > MAX_STATE_SIZE {
                        return Err(Fault::mismatch());
                    }
                }
                record.counter = record.counter.max(2);
                if record.counter > MAX_OPEN_COUNTER {
                    return Err(Fault::mismatch());
                }
            }
            (None, Shown::Route(route)) => {
                if !plan.goes_to(route) {
                    return Err(Fault::mismatch());
                }
                let id = record.counter.max(1);
                let next_counter = id.saturating_add(2);
                if next_counter > MAX_OPEN_COUNTER {
                    return Err(Fault::mismatch());
                }
                record.counter = next_counter;
                record.presented = vec![Presented {
                    route,
                    instance: Instance(id),
                }];
            }
            _ => return Err(Fault::mismatch()),
        }
        let effective_now = record.now.map_or(now, |prev| prev.max(now));
        if record.first_shown.is_none() {
            record.first_shown = Some(effective_now);
        }
        record.now = Some(effective_now);
        record.unsaid = false;
        record.web_wait = None;
        record.ended = None;
        record.open = true;
        record.given = false;
        record.state.settled_presentations.clear();
        let env = Env {
            now: effective_now,
            known: &record.known,
        };
        let mut budget = Budget::for_limits(limits);
        let res = record.state.rework(t, Some(env), true, &mut budget);
        budget.finish(res)?;
        let reads = record.state.reads(Some(env), &[], &[]);
        let tasks_fired = vec![false; record.tasks.len()];
        let own = tasks::Own { entry: Some(entry) };
        let never_fire = |_: TaskId, _: ActionId| false;
        let no_owed_ready = |_: TaskId| false;
        let mut gate_blocked = false;
        let pass = tasks::pass(
            t,
            &reads,
            env.now,
            &tasks_fired,
            &never_fire,
            false,
            &no_owed_ready,
            tasks::Phone::Either,
            own,
            None,
            &mut gate_blocked,
            &[],
            &mut record.tasks,
            &mut budget,
        );
        let _ = budget.finish(pass)?;
        let worked = schedule(
            t,
            &record.state,
            entry,
            env,
            &record.tasks,
            &record.owed,
            record.open,
            &mut Budget::for_limits(limits),
        );
        record.wake = budget.finish(worked)?.wake;
        Ok(record)
    }

    /// How many sends the record holds, for a transaction's limits.
    pub(crate) fn room(&self) -> Room {
        Room {
            sends: u32::try_from(self.sends.len().saturating_add(self.held_exposures.len())).unwrap_or(u32::MAX),
            sends_size: self.sends_size.saturating_add(self.held_exposures_size),
            out: u32::try_from(self.state.mutations.iter().map(MutationRecord::held).sum::<usize>()).unwrap_or(u32::MAX),
        }
    }

    /// The next number from the counter. A step checks first that it has
    /// room for every number it takes (`MAX_STEP_NUMBERS`).
    pub(crate) fn next_number(&mut self) -> u64 {
        let number = self.counter;
        self.counter = number.saturating_add(1);
        number
    }

    /// The next id: the record's id, its generation and the next number.
    pub(crate) fn next_id(&mut self) -> Id {
        Id {
            record: self.id,
            generation: self.generation,
            counter: self.next_number(),
        }
    }
}

/// Whether a record with these mutations and reads awaits a reply or a
/// scheduled read retry backoff deadline.
fn awaits(mutations: &[MutationRecord], reads: &[ReadRecord]) -> bool {
    mutations.iter().any(MutationRecord::pending)
        || reads.iter().any(|read| read.out.is_some() || read.retry_at.is_some())
}

/// The size a send's fields count for: as the record holding them would
/// measure. `None` past the size rule.
#[allow(dead_code)]
pub(crate) fn send_size(fields: &[Value]) -> Option<u32> {
    send_size_with(fields, primer_plan::limits::MAX_VALUE_SIZE)
}

/// Like [`send_size`], enforcing an explicit per-field `max_value_size` cap.
pub(crate) fn send_size_with(fields: &[Value], max_value_size: u32) -> Option<u32> {
    let mut size: u32 = 1;
    for field in fields {
        size = size.saturating_add(field.measure_with(max_value_size)?.size);
    }
    Some(size)
}

/// Every send names a told declaration some `send` writes and carries
/// arguments that fit it, measured before they are type checked, their
/// total inside `MAX_SENDS_SIZE`. The total, as the record keeps it.
/// Shared validation of one told send / held exposure entry's declaration,
/// cause, field sizes, running `total`, and parameter fit. Returns the entry's
/// own size (`1 + sum(field sizes)`) or `None` on mismatch/budget exhaustion.
fn send_entry_fit(
    plan: &Plan,
    send: ExternId,
    cause: Option<Cause>,
    fields: &[Value],
    total: &mut u32,
    budget: &mut Budget,
) -> Option<u32> {
    let t = plan.tables();
    if !budget.take_steps(1) {
        return None;
    }
    let row = t.externs.get(send.index()).filter(|_| plan.writes_send(send))?;
    // A cause names a task of the plan, a firing named no earlier than
    // its arming, and a send inside what one action's run makes.
    if cause.is_some_and(|c| c.task.index() >= t.tasks.len() || c.due < c.armed || c.index >= MAX_REQUESTS) {
        return None;
    }
    let max_val = budget.max_value_size();
    let mut size: u32 = 1;
    for field in fields {
        let measure = field.measure_with(max_val)?;
        size = size.saturating_add(measure.size);
        *total = total.saturating_add(measure.size);
        if *total > MAX_SENDS_SIZE || !budget.take_steps(measure.size) {
            return None;
        }
    }
    *total = total.saturating_add(1);
    if *total > MAX_SENDS_SIZE || !budget.take_steps(size) || !t.fits_fields_with(fields, row.params, max_val) {
        return None;
    }
    Some(size)
}

fn sends_fit(plan: &Plan, sends: &[Sent], budget: &mut Budget) -> Option<u32> {
    let mut total: u32 = 0;
    for sent in sends {
        send_entry_fit(plan, sent.send, sent.cause, &sent.fields, &mut total, budget)?;
    }
    Some(total)
}

fn held_exposures_fit(
    plan: &Plan,
    held: &[HeldExposure],
    sends_size: u32,
    budget: &mut Budget,
) -> Option<u32> {
    let t = plan.tables();
    let mut total = sends_size;
    let mut held_size: u32 = 0;
    for entry in held {
        t.reads.get(entry.read.index())?;
        let size = send_entry_fit(plan, entry.send, entry.cause, &entry.fields, &mut total, budget)?;
        held_size = held_size.saturating_add(size);
    }
    Some(held_size)
}

fn mutations_hold(plan: &Plan, mutations: &[MutationRecord], budget: &mut Budget) -> bool {
    let t = plan.tables();
    if !budget.take_steps(u32::try_from(mutations.len()).unwrap_or(u32::MAX)) {
        return false;
    }
    let max_val = budget.max_value_size();
    let mut held: usize = 0;
    for (at, (record, row)) in mutations.iter().zip(&t.mutations).enumerate() {
        let mutation = MutationId(u32::try_from(at).unwrap_or(u32::MAX));
        held = held.saturating_add(record.held());
        if held > MAX_OUT as usize || !budget.take_steps(u32::try_from(record.held()).unwrap_or(u32::MAX)) {
            return false;
        }
        if let Some(value) = &record.value {
            let Some(measure) = value
                .measure_with(max_val)
                .filter(|measure| measure.admitted_inside_some_with(max_val))
            else {
                return false;
            };
            if !budget.take_steps(measure.size) || !budget.take_steps(measure.size) || !t.fits_with(value, row.ty, max_val) {
                return false;
            }
        }
        if record.failure.as_ref().is_some_and(|failure| failure.measure().is_none()) {
            return false;
        }
        let shape = match row.mode {
            Mode::Parallel => record.waiting.is_empty(),
            Mode::Drop | Mode::Newest => record.out.len() <= 1 && record.waiting.is_empty(),
            Mode::Queue => record.out.len() <= 1 && (record.waiting.is_empty() || !record.out.is_empty()),
        };
        let sent = record.out.iter().map(|out| out.ext).chain(record.waiting.iter().map(|waiting| waiting.ext));
        if !shape || sent.into_iter().any(|ext| !plan.sends_into(ext, mutation)) {
            return false;
        }
        for waiting in &record.waiting {
            let mut size: u32 = 1;
            for argument in &waiting.arguments {
                let Some(measure) = argument.measure_with(max_val) else {
                    return false;
                };
                size = size.saturating_add(measure.size);
                if !budget.take_steps(measure.size) {
                    return false;
                }
            }
            if !budget.take_steps(size) {
                return false;
            }
            let fits = t.externs.get(waiting.ext.index()).is_some_and(|ext| t.fits_fields_with(&waiting.arguments, ext.params, max_val));
            if size > max_val || !fits {
                return false;
            }
        }
    }
    true
}

fn reads_hold(t: &Tables, reads: &[ReadRecord], budget: &mut Budget) -> bool {
    if !budget.take_steps(u32::try_from(reads.len()).unwrap_or(u32::MAX)) {
        return false;
    }
    let max_val = budget.max_value_size();
    for (at, record) in reads.iter().enumerate() {
        let read = ReadId(u32::try_from(at).unwrap_or(u32::MAX));
        let (Some(row), Some(source), Some(answer)) = (t.reads.get(at), t.read_source(read), t.read_answer(read)) else {
            return false;
        };
        let together = record.value.is_some() == record.answers.is_some()
            && record.failure.is_some() == record.failed_for.is_some()
            && record.out.is_some() == record.out_for.is_some();
        if !together {
            return false;
        }
        // Invariant: never overlap an in-flight call with a scheduled retry deadline.
        if record.out.is_some() && record.retry_at.is_some() {
            return false;
        }
        if record.has_retry_state() {
            let Some(policy) = row.retry else {
                return false;
            };
            if record.retry_attempts == 0
                || record.retry_attempts > policy.max_attempts
                || record.retry_for.is_none()
            {
                return false;
            }
        }
        if let Some(value) = &record.value {
            let Some(measure) = value
                .measure_with(max_val)
                .filter(|measure| measure.admitted_inside_some_with(max_val))
            else {
                return false;
            };
            if !budget.take_steps(measure.size) || !budget.take_steps(measure.size) || !t.fits_with(value, answer, max_val) {
                return false;
            }
        }
        for arguments in [&record.answers, &record.failed_for, &record.out_for, &record.retry_for]
            .into_iter()
            .flatten()
        {
            let Some(measure) = arguments.measure_with(max_val) else {
                return false;
            };
            if !budget.take_steps(measure.size) || !budget.take_steps(measure.size) {
                return false;
            }
            let fits = match arguments {
                Value::Record(fields) => t.fits_fields_with(fields, source.params, max_val),
                _ => false,
            };
            if !fits {
                return false;
            }
        }
        if let Some(failure) = &record.failure {
            let Some(measure) = failure.measure() else {
                return false;
            };
            if !budget.take_steps(measure.size) {
                return false;
            }
        }
    }
    true
}

fn numbers_hold(saved: &Saved, budget: &mut Budget) -> bool {
    let below = if saved.ended.is_some() {
        saved.counter.saturating_sub(1)
    } else {
        saved.counter
    };
    let outs = saved.mutations.iter().flat_map(|record| record.out.iter().map(|out| out.id));
    let asks = saved.reads.iter().filter_map(|record| record.out);
    let ids = saved.sends.iter().map(|sent| sent.id).chain(outs).chain(asks);
    let out_count: usize =
        saved.mutations.iter().map(|record| record.out.len()).sum::<usize>().saturating_add(saved.reads.len());
    let mut numbers: Vec<u64> = Vec::with_capacity(
        saved
            .presented
            .len()
            .saturating_mul(2)
            .saturating_add(saved.sends.len())
            .saturating_add(out_count),
    );
    for presented in &saved.presented {
        numbers.push(presented.instance.0);
        numbers.push(presented.instance.0.saturating_add(1));
    }
    for id in ids {
        if id.record != saved.id || id.generation > saved.generation {
            return false;
        }
        numbers.push(id.counter);
    }
    let bits = usize::BITS.saturating_sub(numbers.len().leading_zeros()) as usize;
    if !budget.take_steps(u32::try_from(numbers.len().saturating_mul(bits.saturating_add(1))).unwrap_or(u32::MAX)) {
        return false;
    }
    let increasing = |counters: &[u64]| counters.windows(2).all(|pair| pair.first() < pair.get(1));
    let sends: Vec<u64> = saved.sends.iter().map(|sent| sent.id.counter).collect();
    if !increasing(&sends) {
        return false;
    }
    for record in &saved.mutations {
        let out: Vec<u64> = record.out.iter().map(|out| out.id.counter).collect();
        if !increasing(&out) {
            return false;
        }
    }
    if numbers.iter().any(|n| *n < 1 || *n >= below) {
        return false;
    }
    primer_plan::compact_sort::sort_unstable(&mut numbers);
    increasing(&numbers)
}

fn owed_holds(t: &Tables, saved: &Saved, budget: &mut Budget) -> bool {
    let owed = &saved.owed;
    if owed.is_empty() {
        return true;
    }
    let Some(now) = saved.now else {
        return false;
    };
    let open = saved.open;
    let needs_client =
        |action: ActionId| open || t.actions.get(action.index()).is_some_and(primer_plan::ActionRow::needs_client);
    let later = |deadline: Option<Moment>| open || deadline.is_some_and(|deadline| deadline > now);
    if let Some(item) = &owed.entry {
        if !budget.take_steps(1) {
            return false;
        }
        let Some(row) = saved.entry.and_then(|entry| t.entries.get(entry.index())) else {
            return false;
        };
        if !later(item.deadline(t, saved.entry)) || item.from > now || !needs_client(row.action) {
            return false;
        }
        let Some(params) = t.params(row.action) else {
            return false;
        };
        if admit(t, &item.args, params, budget).is_err() {
            return false;
        }
    }
    if owed.tasks.len() > t.tasks.len() {
        return false;
    }
    let mut seen_tasks = vec![false; t.tasks.len()];
    for item in &owed.tasks {
        if !budget.take_steps(1) {
            return false;
        }
        let Some(row) = t.tasks.get(item.task.index()) else {
            return false;
        };
        let Some(task_rec) = saved.tasks.get(item.task.index()) else {
            return false;
        };
        let Some(seen) = seen_tasks.get_mut(item.task.index()) else {
            return false;
        };
        if *seen {
            return false;
        }
        *seen = true;
        if let Some(own_entry) = crate::tasks::own_row(t, item.task, row)
            && saved.entry != Some(own_entry)
        {
            return false;
        }
        if row.within.is_none()
            || row.phone
            || !later(item.deadline(t))
            || item.from > now
            || item.armed > item.due
            || item.due > now
            || !needs_client(row.action)
            || !task_rec
                .fired
                .is_some_and(|fired| fired >= item.from && fired >= item.due && fired <= now)
        {
            return false;
        }
    }
    true
}

/// Whether a read of a record that has not started holds only what it can
/// be made with: nothing, or what a held answer leaves
/// ([`crate::Held`]): an answer with its arguments, or a `shape` failure
/// with its arguments. No ask is out and no refresh is owed.
fn as_made(read: &ReadRecord) -> bool {
    let left = match (&read.value, &read.failure) {
        (None, None) => read.answers.is_none() && read.failed_for.is_none(),
        (Some(_), None) => read.answers.is_some() && read.failed_for.is_none(),
        (None, Some(failure)) => failure.code == FailureCode::Shape && read.answers.is_none() && read.failed_for.is_some(),
        (Some(_), Some(_)) => false,
    };
    left && read.out.is_none() && read.out_for.is_none() && !read.refresh && !read.has_retry_state()
}

/// Whether a saved record's lifecycle fields go together: a state some run of
/// steps leaves a record in. Every other combination is refused.
///
/// | entry | ended | stack     | first shown | out   | open  | counter                 | the record                      |
/// | ----- | ----- | --------- | ----------- | ----- | ----- | ----------------------- | ------------------------------- |
/// | none  | no    | empty     | none        | none  | none  | 0, and no sends         | has not started                 |
/// | set   | no    | not empty | set         | any   | any   | 3 to `MAX_OPEN_COUNTER` | is showing something            |
/// | set   | no    | empty     | none        | some  | any   | 2 to `MAX_OPEN_COUNTER` | awaits a reply, never showed    |
/// | set   | no    | empty     | set         | some  | any   | 4 to `MAX_OPEN_COUNTER` | awaits a reply, showed before   |
/// | set   | no    | empty     | none        | none  | some  | 1 to `MAX_OPEN_COUNTER` | waits, never showed             |
/// | set   | no    | empty     | set         | none  | some  | 3 to `MAX_OPEN_COUNTER` | waits, showed before            |
/// | set   | yes   | empty     | none        | none  | none  | 2 to `MAX_COUNTER`      | ended before it showed          |
/// | set   | yes   | empty     | set         | none  | none  | 4 to `MAX_COUNTER`      | ended after it showed           |
///
/// (The columns: entry, ended, stack, first shown, out, open, counter;
/// out is a send into a mutation out or waiting or a read's ask out, open is a task armed or due, or anything owed, so "waits" below covers a record
/// that owes something.) An ended record's tasks are all idle, not only unarmed: ending
/// leaves every task idle, keeping the moment it last fired. The counter's
/// least values: a `started` note, then for
/// something shown an instance and a `shown` note, for a send its id, then
/// an `ended` note. A record that has not ended keeps `END_NUMBERS` back so
/// it can always end.
///
/// Refused: anything else with no entry (a record that has not started has
/// shown, presented, numbered, called, sent, armed, owed and ended
/// nothing, and each of its reads is empty or holds only what a held
/// answer leaves, [`as_made`]), and one with no entry holding a task that
/// fired; a record that
/// has ended with anything presented, any send out, anything owed or any
/// task not idle (ending drops them, and leaves every task idle; its
/// derives and wake are not saved, and loading keeps none); a stack with no
/// first moment shown; and a started record that has not ended with
/// nothing presented, no send out, no task armed or due and nothing owed,
/// which always ends in the same step (step 10).
///
/// The marks: `open` is refused on a record that has ended, and `given` on
/// one that has not started or has ended. Neither hangs on what is owed
/// (working choice 18): a record open with nothing owed loads as the table
/// says.
fn web_wait_holds(
    t: &Tables,
    router: Option<SlotId>,
    saved: &Saved,
    budget: &mut Budget,
) -> bool {
    let Some(wait) = saved.web_wait.as_ref() else {
        return true;
    };
    if router.is_none() || saved.entry.is_none() || saved.ended.is_some() {
        return false;
    }
    let Some(route_row) = t.stack_routes.get(wait.route.index()) else {
        return false;
    };
    if route_row.surface != RouteSurface::Web {
        return false;
    }
    let max_val = budget.max_value_size();
    if wait.params.len() > MAX_ROUTE_PARAMS as usize
        || wait.query.len() > max_val as usize
        || wait.rollback_slots.len() > t.slots.len()
    {
        return false;
    }
    if !budget.take_steps(u32::try_from(wait.query.len().saturating_add(1)).unwrap_or(u32::MAX)) {
        return false;
    }
    for (name, value) in &wait.params {
        if name.len() > max_val as usize || value.len() > max_val as usize {
            return false;
        }
        let cost = u32::try_from(name.len().saturating_add(value.len()).saturating_add(1)).unwrap_or(u32::MAX);
        if !budget.take_steps(cost) {
            return false;
        }
    }
    let mut seen_slots = vec![false; t.slots.len()];
    let mut rollback_total: u32 = 0;
    for entry in &wait.rollback_slots {
        if router == Some(entry.slot) {
            return false;
        }
        let Some(row) = t.slots.get(entry.slot.index()) else {
            return false;
        };
        let Some(flag) = seen_slots.get_mut(entry.slot.index()) else {
            return false;
        };
        if *flag {
            return false;
        }
        *flag = true;
        let Some(before_m) = entry.before.measure_with(max_val) else {
            return false;
        };
        let Some(after_m) = entry.after.measure_with(max_val) else {
            return false;
        };
        rollback_total = rollback_total
            .saturating_add(before_m.size)
            .saturating_add(after_m.size);
        if rollback_total > MAX_STATE_SIZE.saturating_mul(2)
            || !budget.take_steps(before_m.size.saturating_add(after_m.size).saturating_add(1))
            || !t.fits_with(&entry.before, row.ty, max_val)
            || !t.fits_with(&entry.after, row.ty, max_val)
        {
            return false;
        }
    }
    true
}

fn lifecycle_holds(saved: &Saved, shows: bool, router: bool) -> bool {
    let ended = saved.ended.is_some();
    let waiting_web = saved.web_wait.is_some();
    if (saved.open && ended)
        || (saved.given && (ended || saved.entry.is_none()))
        || (waiting_web && (ended || saved.entry.is_none() || !router))
    {
        return false;
    }
    // Showing took two numbers, an instance and its `shown` note; in a plan
    // with a router one, the note: an entry's id is the router's, not the
    // counter's.
    let unshown = u64::from(router);
    let awaits = awaits(&saved.mutations, &saved.reads);
    let armed = saved.tasks.iter().any(|task| task.state.open()) || !saved.owed.is_empty() || waiting_web;
    let idle = saved.tasks.iter().all(|task| task.state == TaskState::Idle);
    let counter = saved.counter;
    // A step ends a record that loaded as finished, exited, answered or
    // failed, or in a tripped check or a full record; the other codes are
    // the host's. Which of them its plan allows is `ending_holds`.
    let ending = matches!(
        saved.ended,
        None | Some(
            Ending::Finished
                | Ending::Exited
                | Ending::Answered(_)
                | Ending::Failed(_)
                | Ending::Unstarted
                | Ending::Fault(FaultCode::ActionCheck | FaultCode::RecordFull)
        )
    );
    ending
        && match (saved.entry.is_some(), saved.ended.is_some(), shows, saved.first_shown.is_some(), awaits, armed) {
        (false, false, false, false, false, false) => {
            counter == 0
                && saved.sends.is_empty()
                && saved.held_exposures.is_empty()
                && saved.tasks.iter().all(|task| task.fired.is_none())
                && saved.mutations.iter().all(|record| *record == MutationRecord::default())
                && saved.reads.iter().all(as_made)
        }
        (true, false, true, true, _, _) => (3 - unshown..=MAX_OPEN_COUNTER).contains(&counter),
        (true, false, false, false, true, _) => (2..=MAX_OPEN_COUNTER).contains(&counter),
        (true, false, false, true, true, _) => (4 - unshown..=MAX_OPEN_COUNTER).contains(&counter),
        (true, false, false, false, false, true) => (1..=MAX_OPEN_COUNTER).contains(&counter),
        (true, false, false, true, false, true) => (3 - unshown..=MAX_OPEN_COUNTER).contains(&counter),
        (true, true, false, false, false, false) => {
            idle && saved.held_exposures.is_empty()
                && saved.reads.iter().all(|read| !read.has_retry_state())
                && (2..=MAX_COUNTER).contains(&counter)
        }
        (true, true, false, true, false, false) => {
            idle && saved.held_exposures.is_empty()
                && saved.reads.iter().all(|read| !read.has_retry_state())
                && (4 - unshown..=MAX_COUNTER).contains(&counter)
        }
        _ => false,
    }
}

/// Whether a saved record's `unsaid` goes with the rest: set only on a
/// record whose entry is an `on rest` row and on which no task action has run
/// yet (`say_started` clears it as soon as a task's action or executing `else`
/// runs). A task with `within` may fire into an owed obligation or expire
/// without an executing `else` while `started` remains unsaid (and a later
/// version move may remove `within` while preserving scheduling history), so
/// `unsaid` is independent of `task.fired` and requires only that no route has
/// been shown and no task-caused send has been made (an `on rest` entry's own
/// `do` may still emit non-task sends with `cause: None`).
fn unsaid_holds(t: &Tables, saved: &Saved) -> bool {
    if !saved.unsaid {
        return true;
    }
    let on_rest = saved
        .entry
        .and_then(|entry| t.entries.get(entry.index()))
        .is_some_and(|row| matches!(row.on, primer_plan::On::Rest(_)));
    on_rest
        && saved.first_shown.is_none()
        && !saved.sends.iter().any(|sent| sent.cause.is_some())
        && !saved.held_exposures.iter().any(|held| held.cause.is_some())
}

/// Whether a saved record's ending is one a step of its plan could leave:
/// `exited` and `unstarted` only in an Experience plan, which alone has
/// exits and starts no call; `finished`
/// only when its entry has no answer type; `answered` only in a server
/// program whose entry has one, its fields admitted as a reply of that type
/// is (`admit_reply`), since that is what its caller receives; `failed` only
/// in a server program, its failure admitted as a failed reply is
/// (`Failure::measure`). Each is charged before it is measured, and
/// measured before it is type checked.
fn ending_holds(t: &Tables, saved: &Saved, budget: &mut Budget) -> bool {
    let server = t.header.kind == PlanKind::Server;
    let answer = saved
        .entry
        .and_then(|entry| t.entries.get(entry.index()))
        .and_then(|row| row.answers)
        .and_then(|answers| answers.answer);
    match &saved.ended {
        None | Some(Ending::Fault(_)) => true,
        Some(Ending::Exited | Ending::Unstarted) => !server,
        Some(Ending::Finished) => answer.is_none(),
        // Admitted as the reply its caller receives, and the failure as a
        // failed reply is.
        Some(Ending::Answered(fields)) => match answer.filter(|_| server) {
            Some(answer) => admit_reply(t, fields, answer, budget).is_ok(),
            None => false,
        },
        Some(Ending::Failed(failure)) => match failure.measure().filter(|_| server) {
            Some(measure) => budget.take_steps(measure.size),
            None => false,
        },
    }
}

/// Whether a saved record's clock goes together with the rest: a record a
/// step has run on (a `start` is its first) has a `now`; one that has not
/// started has one when it was made for a `start` (`Record::make`), the
/// moment what its host knew was checked against.
fn clock_holds(saved: &Saved) -> bool {
    saved.entry.is_none() || saved.now.is_some()
}

/// Step 12's wake, worked out from a record that has started and is open,
/// as a step leaves it or as it loads: the one place it is decided, so a
/// record a step returns asks, once loaded, for the wake that step asked
/// for. Everything it reads is in the saved record or worked out from it:
/// the derives' horizon, the exit conditions' (checked over the record's
/// values), the reads' `when`s and arguments' (in the derives' pass, so in
/// `state.horizon`), a pass over the tasks with none fired, the armed
/// tasks' due moments, and the owed action's deadline.
///
/// `settled` says the record is one a step could have left. A step ends
/// with an exit check over its last values (`exit_now` or the last
/// transaction's) and a pass over the tasks that fires nothing, then arms
/// again the tasks it fired whose `when` holds. So none of the entry's
/// exit conditions holds, and a pass over the tasks with none fired fires
/// nothing and changes no task (`task_holds` keeps the rest). Step 9 then
/// found nothing owed to settle: the deadline is later than `now`
/// (`owed_holds`), and whether this host could present is the side's to
/// say, which a saved record does not hold. Loading refuses a record that
/// is not settled. While the record is `open` the deadline of what is owed
/// asks for no wake.
#[allow(clippy::too_many_arguments)]
pub(crate) fn schedule(
    t: &Tables,
    state: &State,
    entry: EntryId,
    env: Env<'_>,
    tasks: &[TaskRecord],
    owed: &Owed,
    open: bool,
    budget: &mut Budget,
) -> RunResult<Schedule> {
    let (exits, exit_horizon) = exit_holds(t, state, entry, Some(env), budget)?;
    let reads = state.reads(Some(env), &[], &[]);
    // The tasks, as the step's last pass left them: one that came due with
    // an action that can run anywhere ran, and one that needs a client is
    // due or fired, which a saved record cannot tell apart from here. Nor
    // can it tell which side left it: a task marked her phone's that is
    // idle or spent stays so, as the server leaves it (`tasks::Phone::Either`).
    let mut tasks_after = tasks.to_vec();
    let tasks_fired = vec![false; tasks.len()];
    // A task of its own `on rest` row is looked at as every pass looks at
    // it: in a record of that row, until it has fired (`tasks::Own`).
    let own = tasks::Own { entry: Some(entry) };
    let anywhere = |_: TaskId, action: ActionId| !t.actions.get(action.index()).is_some_and(primer_plan::ActionRow::needs_client);
    let no_owed_ready = |_: TaskId| false;
    let mut gate_blocked = false;
    let (tasks_quiet, task_horizon) = match tasks::pass(
        t,
        &reads,
        env.now,
        &tasks_fired,
        &anywhere,
        true,
        &no_owed_ready,
        tasks::Phone::Either,
        own,
        None,
        &mut gate_blocked,
        &[],
        &mut tasks_after,
        budget,
    )? {
        tasks::Pass::Quiet { again, horizon } => (again.is_empty() && tasks_after == tasks, horizon),
        tasks::Pass::Fires(..) | tasks::Pass::Owe { .. } => (false, None),
    };
    let later = |m: Option<Moment>| m.filter(|m| *m > env.now);
    let mut wake = earliest(later(state.horizon), later(exit_horizon));
    let mut reads_quiet = true;
    for read in &state.reads {
        if let Some(retry_at) = read.retry_at {
            if retry_at <= env.now {
                reads_quiet = false;
            } else {
                wake = earliest(wake, Some(retry_at));
            }
        }
    }
    for deadline in owed.deadlines(t, Some(entry), open) {
        wake = earliest(wake, later(deadline));
    }
    Ok(Schedule {
        wake: earliest(wake, tasks::wake_of(env.now, task_horizon, &t.tasks, tasks)),
        settled: !exits && tasks_quiet && reads_quiet,
    })
}

/// The client half of step 13 (section 7): whether a client's copy has
/// ended its Client Experience, so its ending is said. Not ended, nothing
/// presented, nothing owed and no task due for a client, and nothing
/// awaited (a send into a mutation out or waiting, or a read's ask out): a
/// send out keeps the Client Experience open, since its answer comes back
/// where it was made.
pub fn ends(record: &Record) -> bool {
    record.ended.is_none()
        && !record.shows()
        && record.web_wait.is_none()
        && record.owed.is_empty()
        && !record.task_due()
        && !record.awaits()
}

/// The server half of step 13 (section 7): whether the server offers its
/// record to the person's clients. Not ended, and something owed or a task
/// due for a client. The server keeps its record whatever it offers.
pub fn offers(record: &Record) -> bool {
    record.ended.is_none() && (!record.owed.is_empty() || record.task_due())
}

/// What the server does with a client's ending (`take_ending`).
#[derive(Clone, Debug, PartialEq)]
pub enum Taken {
    /// It is the first ending for this Client Experience: the server's
    /// record becomes this one, its generation raised and no mark set.
    Record(Record),
    /// It is not for the open Client Experience, or is not an ending: the
    /// server's record stays as it is.
    Dropped,
    /// It would be taken, but the generation is at `MAX_GENERATION`: the
    /// server's record ends in `record.full`, with that ending's effects.
    Full { record: Record, effects: Vec<Effect> },
}

/// A record as an ending or a copy carries it: each slot that is not saved
/// as she goes takes its starting value, and every other part stays. Both
/// the server taking an ending (`take_ending`) and a copy given out
/// (`Record::give`) come through here.
///
/// The router's slot is the exception. It is the machine's own, never
/// saved and never reset: it keeps its stack and its next id, so an
/// instance id is never used twice on the stack.
///
/// A record that has started and not ended has its derives worked out
/// again at its own last `now`. A derive marked as a fact that turns true
/// here is stamped at that `now`, and one that turns false keeps its old
/// stamp, as a step does. Working choice: the moment is the record's last
/// `now`, so this reads no clock.
///
/// Working choice: what has landed in a mutation and what a read was
/// answered are carried as they are. They are not slots. So are the
/// tasks, the counter and the rest. This is the one place to change if
/// they are not to be.
///
/// The result is loaded again (`Record::load`), so it is refused with
/// `record.mismatch` when it is not a record a step could leave: for
/// example when a task's condition or an exit reads a slot reset here and
/// now gives another answer. A starting value or a derive that trips is
/// refused with that fault. Applied twice it changes nothing more.
pub fn reset_unsaved(plan: &Plan, mut record: Record) -> Result<Record, Fault> {
    let t = plan.tables();
    let router = plan.router_slot();
    let mut budget = Budget::for_limits(plan.limits());
    for (index, row) in t.slots.iter().enumerate() {
        let slot = SlotId(u32::try_from(index).unwrap_or(u32::MAX));
        if row.saved || router == Some(slot) {
            continue;
        }
        let res = crate::state::starting_value(t, index, &mut budget);
        let (value, measure) = budget.finish(res)?;
        record.state.set_slot(slot, value, measure);
    }
    if let Some(wait) = record.web_wait.as_mut() {
        wait.rollback_slots
            .retain(|entry| t.slots.get(entry.slot.index()).is_some_and(|row| row.saved));
    }
    if record.entry.is_some() && record.ended.is_none() {
        let env = Env {
            now: Record::clock_of(record.now),
            known: &record.known,
        };
        let res = record.state.rework(t, Some(env), true, &mut budget);
        budget.finish(res)?;
    }
    Record::load(plan, record.save())
}

/// The server takes a client's ending (section 7's ending, working choice
/// 9): taken when the copy is for this plan and record at the server's
/// generation, the server's record is open and has not ended, and the copy,
/// with each slot that is not saved as she goes at its starting value
/// (`reset_unsaved`), loads (it is loaded again there, on loading's
/// budget) with nothing presented, nothing owed, no task due for a client
/// and nothing awaited. The result is that record, its generation raised
/// by one, with neither mark. Anything else is dropped whole. It decides
/// nothing about sends: a client says its sends ahead of its ending, and
/// whether the server makes them is its host's. Pure: the server's record
/// is not changed here.
pub fn take_ending(plan: &Plan, server: &Record, copy: Record) -> Taken {
    let name = plan.name();
    let current = copy.plan() == name
        && server.plan() == name
        && copy.id == server.id
        && copy.generation == server.generation
        && server.open
        && server.ended.is_none();
    if !current {
        return Taken::Dropped;
    }
    let Ok(mut taken) = reset_unsaved(plan, copy) else {
        return Taken::Dropped;
    };
    if taken.shows() || taken.web_wait.is_some() || !taken.owed.is_empty() || taken.task_due() || taken.awaits() {
        return Taken::Dropped;
    }
    match taken.generation.checked_add(1).filter(|generation| *generation <= MAX_GENERATION) {
        Some(generation) => {
            taken.generation = generation;
            taken.open = false;
            taken.given = false;
            Taken::Record(taken)
        }
        None => {
            let (record, effects) = crate::step::ended_outside(plan, server.clone(), FaultCode::RecordFull);
            Taken::Full { record, effects }
        }
    }
}

/// What `schedule` works out.
pub(crate) struct Schedule {
    pub(crate) wake: Option<Moment>,
    pub(crate) settled: bool,
}
