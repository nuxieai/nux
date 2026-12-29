//! Root state: the slots, the mutations, the asked reads' facts, and the
//! derives and the reads' arguments worked out from them.
//!
//! A state's total size (its slots and derives) is bounded by
//! `MAX_STATE_SIZE`. Past it is a fault, never a larger allocation.
//!
//! Beside each derive's value the state keeps whether it grows with time
//! (its mark), the moment each derive marked as a fact last became true (its
//! stamp), and the earliest moment a derive's comparison changes by time
//! alone (the horizon). The stamps are part of the record; they are here so
//! a transaction that trips puts them back with everything else.
//!
//! **Reads.** Each read's `when` and arguments are worked out in the same
//! pass as the derives, at the read's position among them
//! (`ReadRow::position`): the derives before it are what they read, and
//! the derives after it may read the read. What a read is (pending,
//! current, failed) is worked out wherever it is read, from its facts and
//! those arguments ([`ReadRecord::status`]); it is never kept, so no pass
//! reads it behind the values, and one pass is enough.

use primer_plan::limits::MAX_STATE_SIZE;
use primer_plan::{Code, DeriveId, ExternId, Measure, Mode, Plan, PlanName, ReadId, RowId, SlotId, Tables, Value};

use crate::effect::CallId;
use crate::event::{Failure, FailureCode};

use crate::eval::{Budget, Env, Reads, RunResult, Seen, Trip, TripKind, World, evaluate, evaluate_body, evaluate_body_and_spend};
use crate::event::{Instance, Moment};
use crate::fault::{Body, Fault};
use crate::time::{Mark, earliest};

/// The root slots and derive values of one plan.
///
/// This is the part of the record that holds state. Derives are never saved:
/// they are recomputed from the slots, and the externs the record awaits,
/// whenever a state is made. An ended record keeps no derives.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub(crate) plan: PlanName,
    pub(crate) slots: Vec<Value>,
    pub(crate) derives: Vec<Value>,
    /// The measure of each slot and derive value, so reads need not walk them.
    pub(crate) slot_measures: Vec<Measure>,
    pub(crate) derive_measures: Vec<Measure>,
    /// The total size of the slots, kept so a commit need not add it up.
    pub(crate) slot_size: u32,
    /// Whether each derive's value grows with time.
    pub(crate) derive_marks: Vec<Option<Mark>>,
    /// What each derive read of what is known: whether it is open, and the
    /// latest moment it read. Worked out with it, as the marks are.
    pub(crate) derive_seen: Vec<Seen>,
    /// One per derive row: the moment a derive marked as a fact last became
    /// true, if it has.
    pub(crate) stamps: Vec<Option<Moment>>,
    /// The earliest moment one of the derives' comparisons changes its
    /// answer by time alone.
    pub(crate) horizon: Option<Moment>,
    /// One per mutation row: what has landed in it and what is on its way.
    pub(crate) mutations: Vec<MutationRecord>,
    /// One per read row: its facts.
    pub(crate) reads: Vec<ReadRecord>,
    /// One per read row, worked out with the derives: its arguments and
    /// their measure while its `when` holds, `None` while it is false.
    /// Never saved; an ended record keeps none.
    pub(crate) asking: Vec<Option<(Value, Measure)>>,
    /// Live router stack instances whose presentation has settled on screen
    /// (sorted ascending, deduplicated, ephemeral — never persisted in
    /// [`crate::Saved`]). Powers `e.presented` and at-most-once
    /// `EventKind::PresentationEnd` dispatch.
    pub(crate) settled_presentations: Vec<Instance>,
}

/// One asked read's facts in the record, one per read row. They change
/// only as an ask goes out (the look), a reply lands, a host's newer
/// answer lands (`refreshed`), and a `refresh` or a mutation's
/// `refreshes` asks for a newer answer. Whether the read is
/// current, pending or failed is never kept: it is worked out from these
/// facts and the read's `when` and arguments as they are
/// ([`ReadRecord::status`]), so nothing reads it behind the values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadRecord {
    /// The latest answer, of the read's answer type: none before one
    /// lands. A failure keeps it, but for one with the code `shape`: the
    /// newest answer did not fit, so the read holds none
    /// ([`ReadRecord::landed`]).
    pub value: Option<Value>,
    /// The arguments the latest answer answers, a record of the source's
    /// parameters: there exactly when `value` is.
    pub answers: Option<Value>,
    /// Why the latest failure got no answer, until an answer lands.
    pub failure: Option<Failure>,
    /// The arguments the failure is for: there exactly when `failure` is.
    pub failed_for: Option<Value>,
    /// The ask out, until its reply lands, or the look drops it because
    /// the read's arguments moved on or its `when` turned false (its reply
    /// then fails step 1).
    pub out: Option<CallId>,
    /// The arguments of the ask out: there exactly when `out` is.
    pub out_for: Option<Value>,
    /// Whether a refresh is owed or out: set by a `refresh` and by a
    /// mutation's `refreshes`, cleared when a reply lands for the
    /// arguments the read has then.
    pub refresh: bool,
    /// Number of retries already scheduled/attempted for the current
    /// `(read_id, retry_for)` logical generation (`0` when no retry cycle
    /// is active; `1..=max_attempts` while a retry is scheduled or in flight).
    pub retry_attempts: u8,
    /// Scheduled virtual-clock deadline for the next retry attempt;
    /// mutually exclusive with `out` (`!(out.is_some() && retry_at.is_some())`).
    pub retry_at: Option<Moment>,
    /// Arguments of the active retry generation: `Some(args)` iff
    /// `retry_attempts > 0`.
    pub retry_for: Option<Value>,
}

/// What a read is, worked out from its facts and its arguments as they
/// are (`ReadRecord::status`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadStatus {
    /// Its `when` holds, and there is no answer or failure for its
    /// arguments, a refresh is owed or out, or a backoff retry cycle is
    /// active for those arguments.
    pub pending: bool,
    /// Its `when` holds, and the latest answer answers its arguments and
    /// no later failure is for them. A refresh leaves it so.
    pub current: bool,
    /// Its `when` holds, the latest failure is for its arguments with no
    /// answer for them since, and no refresh or retry cycle is active.
    pub failed: bool,
}

impl ReadRecord {
    /// Whether any retry state field is populated.
    pub fn has_retry_state(&self) -> bool {
        self.retry_attempts > 0 || self.retry_at.is_some() || self.retry_for.is_some()
    }

    /// Clear all retry state for this read (invalidating the current retry
    /// generation).
    pub(crate) fn clear_retry(&mut self) {
        self.retry_attempts = 0;
        self.retry_at = None;
        self.retry_for = None;
    }

    /// What it is for `asking`: its arguments as they are, `None` while
    /// its `when` is false (then it is none of the three).
    pub fn status(&self, asking: Option<&Value>) -> ReadStatus {
        let Some(arguments) = asking else {
            return ReadStatus::default();
        };
        let retrying = self.retry_attempts > 0 && self.retry_for.as_ref() == Some(arguments);
        let failed_for = self.failed_for.as_ref() == Some(arguments);
        let current = self.answers.as_ref() == Some(arguments) && !failed_for;
        ReadStatus {
            pending: self.refresh || retrying || (!current && !failed_for),
            current,
            failed: failed_for && !self.refresh && !retrying,
        }
    }

    /// A refresh: an answer newer than any kept is owed, so the ask out
    /// and any scheduled backoff retry are dropped (an in-flight reply
    /// fails step 1) and the look asks again immediately with a fresh retry
    /// budget.
    pub(crate) fn refreshed(&mut self) {
        self.refresh = true;
        self.out = None;
        self.out_for = None;
        self.clear_retry();
    }

    /// A reply lands for `asked`, the arguments its ask was made with: the
    /// one place that says what a read holds after a reply. An answer is
    /// the answer for them and clears the failure. A failure is the failure
    /// for them and keeps the answer, but for a failure with the code
    /// `shape`: the newest answer did not fit, so the answer and the
    /// arguments it answers go, and the read is its type's empty value.
    pub(crate) fn landed(&mut self, reply: Result<Value, Failure>, asked: Option<Value>) {
        match reply {
            Ok(value) => {
                self.value = Some(value);
                self.answers = asked;
                self.failure = None;
                self.failed_for = None;
            }
            Err(failure) => {
                if failure.code == FailureCode::Shape {
                    self.value = None;
                    self.answers = None;
                }
                self.failure = Some(failure);
                self.failed_for = asked;
            }
        }
    }

    /// The ask out dropped: its reply, when it comes, fails step 1.
    pub(crate) fn drop_out(&mut self) {
        self.out = None;
        self.out_for = None;
    }
}

/// The answers a host already holds for reads of the root as it starts a
/// record: what a record made for the start begins with
/// ([`Record::make`](crate::Record::make)). A host with none hands
/// [`Held::default`], and every read starts empty and is asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held {
    pub answers: Vec<HeldAnswer>,
}

/// One read's answer a host holds: the read, and the value it holds for
/// it.
#[derive(Clone, Debug, PartialEq)]
pub struct HeldAnswer {
    pub read: ReadId,
    pub value: Value,
}

impl Held {
    /// Whether this held-answer set is well formed for `t` under a fresh load
    /// budget (the exact rule [`crate::begin`] enforces via [`Held::holds`]).
    pub fn is_valid(&self, t: &Tables) -> bool {
        let mut budget = Budget::for_load();
        self.holds(t, &mut budget)
    }

    /// Whether it is well formed for the plan, as what a host knows must
    /// be: each read one the plan has, named once, and each value inside
    /// the size rule as a read's answer is read, inside a `some`
    /// ([`Measure::admitted_inside_some`]), as a saved record's answers
    /// load. Each value is measured and charged on `budget`, and so is
    /// finding each read named once. A value well formed but not of the
    /// read's answer type is not the host's mistake: it is that read's
    /// `shape` failure where the record is made (`build`).
    pub(crate) fn holds(&self, t: &Tables, budget: &mut Budget) -> bool {
        if self.answers.len() > t.reads.len() {
            return false;
        }
        let count = u32::try_from(self.answers.len()).unwrap_or(u32::MAX);
        if !budget.take_steps(count.saturating_add(u32::try_from(t.reads.len()).unwrap_or(u32::MAX))) {
            return false;
        }
        let mut named = vec![false; t.reads.len()];
        let max_val = budget.max_value_size();
        for answer in &self.answers {
            let Some(seen) = named.get_mut(answer.read.index()) else {
                return false;
            };
            if core::mem::replace(seen, true) {
                return false;
            }
            let Some(measure) = answer
                .value
                .measure_with(max_val)
                .filter(|measure| measure.admitted_inside_some_with(max_val))
            else {
                return false;
            };
            if !budget.take_steps(measure.size) {
                return false;
            }
        }
        true
    }
}

/// The held answers as the pass that works out a new record's reads lands
/// them ([`recompute_rows`]): each read's held value and its measure, by
/// read row, and the reads' facts the pass reads and lands them in.
struct Landing<'a> {
    held: Vec<Option<(&'a Value, Measure)>>,
    reads: &'a mut [ReadRecord],
}

impl<'a> Landing<'a> {
    /// The held answers of a record that holds `held` and `reads`, by read
    /// row. `None` when a value is past the size rule, which [`Held::holds`]
    /// refused already.
    fn new(t: &Tables, held: &'a Held, reads: &'a mut [ReadRecord], max_value_size: u32) -> Option<Landing<'a>> {
        let mut by_read = vec![None; t.reads.len()];
        for answer in &held.answers {
            let measure = answer.value.measure_with(max_value_size)?;
            *by_read.get_mut(answer.read.index())? = Some((&answer.value, measure));
        }
        Some(Landing { held: by_read, reads })
    }

    /// Read `id`'s held answer lands for `arguments`, the arguments the
    /// pass worked out for it as the record was made, through the one
    /// place that says what a read holds after an answer
    /// ([`ReadRecord::landed`]): what the held answer is for the read
    /// ([`held_verdict`]), the answer when it fits the read's answer type,
    /// else the `shape` failure, and the read is empty.
    /// Fitting walks the value and keeping it copies it and the
    /// arguments; each is charged.
    fn land(&mut self, t: &Tables, id: ReadId, arguments: &(Value, Measure), budget: &mut Budget) -> RunResult<()> {
        let (Some(Some((value, measure))), Some(record)) = (self.held.get(id.index()).copied(), self.reads.get_mut(id.index())) else {
            return Ok(());
        };
        let cost = measure.size.saturating_mul(2).saturating_add(arguments.1.size);
        budget.spend_body(cost, Body::Read(id))?;
        let verdict = if t
            .read_answer(id)
            .is_some_and(|ty| t.fits_with(value, ty, budget.max_value_size()))
        {
            Ok(value)
        } else {
            Err(Failure::shape())
        };
        record.landed(verdict.cloned(), Some(arguments.0.clone()));
        Ok(())
    }
}

/// What a held answer `value` is for read `read`: the one rule by which an
/// answer a host holds becomes the read's, where a record is made
/// ([`Landing::land`]) and where the server's host answers an ask from it
/// (`nux-server-host`'s `Server::held_replies`). The answer when it fits
/// the read's answer type ([`Tables::read_answer`], the source's declared
/// type or the read's own), else the `shape` failure. Fitting walks the
/// value; the caller charges it. Whether the value is inside the size rule
/// is [`Held::holds`]'s, not this.
pub fn held_verdict<'v>(t: &Tables, read: ReadId, value: &'v Value) -> Result<&'v Value, Failure> {
    if t.read_answer(read).is_some_and(|ty| t.fits(value, ty)) { Ok(value) } else { Err(Failure::shape()) }
}

/// One mutation's place in the record, one per mutation row: the answer
/// that last landed, the failure of the latest send, and the sends on their
/// way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MutationRecord {
    /// The answer that last landed, a record of the mutation's type: none
    /// before one lands, and once `none` is assigned.
    pub value: Option<Value>,
    /// Why the latest send got no answer, until the next send, an answer or
    /// an assignment clears it.
    pub failure: Option<Failure>,
    /// The sends made and not yet answered, in the order made: at most one
    /// but for a `parallel` mutation.
    pub out: Vec<Out>,
    /// A `queue` mutation's sends waiting their turn, in order. Only while
    /// one is out.
    pub waiting: Vec<Waiting>,
}

/// A send into a mutation that has been made: its call's id and the extern
/// it calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Out {
    pub id: CallId,
    pub ext: primer_plan::ExternId,
}

/// A send into a `queue` mutation waiting its turn: the extern it calls and
/// its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub ext: primer_plan::ExternId,
    pub arguments: Vec<Value>,
}

/// What working out a change to a mutation replaced, by the mutation's
/// position: a transaction works out what its requests leave so its derives
/// and exit conditions read it, then puts back what was there; the step
/// applies the requests after the commit.
pub(crate) enum Undo {
    Value(usize, Option<Value>),
    Failure(usize, Option<Failure>),
    Out(usize, Vec<Out>),
    PushedOut(usize),
    PushedWaiting(usize),
    PoppedWaiting(usize, Waiting),
}

impl MutationRecord {
    /// Whether a send into it is out or waits its turn.
    pub fn pending(&self) -> bool {
        !self.out.is_empty() || !self.waiting.is_empty()
    }

    /// How many sends into it are out or waiting.
    pub(crate) fn held(&self) -> usize {
        self.out.len().saturating_add(self.waiting.len())
    }

    /// Whether a send into it now is made at once: always for `latest` and
    /// `parallel`, and only while not pending for single-flight (`drop`) and
    /// `queue`.
    pub(crate) fn makes_now(&self, mode: Mode) -> bool {
        match mode {
            Mode::Newest | Mode::Parallel => true,
            Mode::Drop | Mode::Queue => !self.pending(),
        }
    }

    /// Whether its next waiting send is made now: nothing is out and one
    /// waits.
    pub(crate) fn next_ready(&self) -> bool {
        self.out.is_empty() && !self.waiting.is_empty()
    }

    /// A send of `ext` into it, at position `at`. With `id` it is made under
    /// it (`makes_now`), `latest` (`Mode::Newest`) replacing a send out whose
    /// answer is then dropped when it comes; its arguments come back for its
    /// call. Without `id`, single-flight (`Mode::Drop`) ignores the repeat
    /// send cleanly as a no-op, while `queue` buffers it to wait its turn.
    /// Accepted sends clear any prior failure. With `undo`, what it replaced
    /// is kept there.
    pub(crate) fn send(
        &mut self,
        at: usize,
        mode: Mode,
        ext: ExternId,
        id: Option<CallId>,
        arguments: Vec<Value>,
        mut undo: Option<&mut Vec<Undo>>,
    ) -> Option<Vec<Value>> {
        if mode == Mode::Drop && id.is_none() {
            return None;
        }
        let failure = self.failure.take();
        keep(&mut undo, Undo::Failure(at, failure));
        match (mode, id) {
            (Mode::Newest, Some(id)) => {
                let before = core::mem::replace(&mut self.out, vec![Out { id, ext }]);
                keep(&mut undo, Undo::Out(at, before));
                Some(arguments)
            }
            (Mode::Drop | Mode::Queue | Mode::Parallel, Some(id)) => {
                self.out.push(Out { id, ext });
                keep(&mut undo, Undo::PushedOut(at));
                Some(arguments)
            }
            (_, None) => {
                self.waiting.push(Waiting { ext, arguments });
                keep(&mut undo, Undo::PushedWaiting(at));
                None
            }
        }
    }

    /// `none` assigned: its value and failure cleared and its sends out let
    /// go, their answers dropped when they come. Their calls are still
    /// performed. Sends waiting stay; `advance` makes the next.
    pub(crate) fn clear(&mut self, at: usize, mut undo: Option<&mut Vec<Undo>>) {
        let value = self.value.take();
        keep(&mut undo, Undo::Value(at, value));
        let failure = self.failure.take();
        keep(&mut undo, Undo::Failure(at, failure));
        let out = core::mem::take(&mut self.out);
        keep(&mut undo, Undo::Out(at, out));
    }

    /// The next waiting send is made under `id`, when nothing is out
    /// (`next_ready`): its extern and arguments, for its call. With `undo`
    /// the send is kept there whole and no arguments come back.
    pub(crate) fn advance(
        &mut self,
        at: usize,
        id: Option<CallId>,
        undo: Option<&mut Vec<Undo>>,
    ) -> Option<(ExternId, Vec<Value>)> {
        let id = id.filter(|_| self.next_ready())?;
        let next = self.waiting.remove(0);
        let ext = next.ext;
        self.out.push(Out { id, ext });
        match undo {
            Some(undo) => {
                undo.push(Undo::PoppedWaiting(at, next));
                Some((ext, Vec::new()))
            }
            None => Some((ext, next.arguments)),
        }
    }
}

fn keep(undo: &mut Option<&mut Vec<Undo>>, entry: Undo) {
    if let Some(undo) = undo.as_deref_mut() {
        undo.push(entry);
    }
}

/// Put back what working out the changes replaced, last first.
pub(crate) fn restore(mutations: &mut [MutationRecord], undo: Vec<Undo>) {
    for entry in undo.into_iter().rev() {
        let at = match &entry {
            Undo::Value(at, _)
            | Undo::Failure(at, _)
            | Undo::Out(at, _)
            | Undo::PushedOut(at)
            | Undo::PushedWaiting(at)
            | Undo::PoppedWaiting(at, _) => *at,
        };
        let Some(record) = mutations.get_mut(at) else {
            continue;
        };
        match entry {
            Undo::Value(_, value) => record.value = value,
            Undo::Failure(_, failure) => record.failure = failure,
            Undo::Out(_, out) => record.out = out,
            Undo::PushedOut(_) => {
                record.out.pop();
            }
            Undo::PushedWaiting(_) => {
                record.waiting.pop();
            }
            Undo::PoppedWaiting(_, waiting) => {
                record.out.pop();
                record.waiting.insert(0, waiting);
            }
        }
    }
}

impl State {
    /// State at the start: each slot's starting value, in row order, then
    /// every derive.
    pub fn new(plan: &Plan) -> Result<State, Fault> {
        start_with_limits(plan.tables(), plan.name(), plan.limits())
    }

    /// The plan this state belongs to.
    pub fn plan(&self) -> PlanName {
        self.plan
    }

    pub fn slot(&self, slot: SlotId) -> Option<&Value> {
        self.slots.get(slot.index())
    }

    pub fn derive(&self, derive: DeriveId) -> Option<&Value> {
        self.derives.get(derive.index())
    }

    /// The arguments read `read` is currently asking for while its `when`
    /// holds, as a record of its source's parameters, or `None` while `when`
    /// is false or the record has ended.
    pub fn read_asking(&self, read: ReadId) -> Option<&Value> {
        self.asking.get(read.index()).and_then(|entry| entry.as_ref()).map(|(value, _)| value)
    }

    /// The router's slot emptied, keeping its next id, as the end of a
    /// record leaves it, and the slots' size with it. The derives are not
    /// worked out again: an ended record keeps none.
    pub(crate) fn empty_router(&mut self, slot: SlotId) {
        self.change_router(slot, primer_plan::limits::MAX_VALUE_SIZE, crate::router::emptied);
    }

    /// The router's slot stored with what `change` gives of its value, and
    /// the slots' size with it. The derives are the caller's to work out
    /// again.
    pub(crate) fn change_router(&mut self, slot: SlotId, max_value_size: u32, change: impl FnOnce(&Value) -> Value) {
        if let Some(value) = self.slots.get(slot.index()) {
            let changed = change(value);
            if let Some(measure) = changed.measure_with(max_value_size) {
                self.set_slot(slot, changed, measure);
            }
        }
    }

    /// A slot stored with `value`, measured `measure` by the caller, and
    /// the slots' size with it. The derives are the caller's to work out
    /// again.
    pub(crate) fn set_slot(&mut self, slot: SlotId, value: Value, measure: Measure) {
        let index = slot.index();
        if let (Some(held), Some(kept)) = (self.slots.get_mut(index), self.slot_measures.get_mut(index)) {
            self.slot_size = self.slot_size.saturating_sub(kept.size).saturating_add(measure.size);
            *held = value;
            *kept = measure;
        }
    }

    pub fn slots(&self) -> &[Value] {
        &self.slots
    }

    pub fn derives(&self) -> &[Value] {
        &self.derives
    }

    /// The moment each derive marked as a fact last became true, by row.
    pub fn stamps(&self) -> &[Option<Moment>] {
        &self.stamps
    }

    /// Each mutation's place, by row.
    pub fn mutations(&self) -> &[MutationRecord] {
        &self.mutations
    }

    /// Each read's facts, by row.
    pub fn asked_reads(&self) -> &[ReadRecord] {
        &self.reads
    }

    /// What a read is now, worked out from its facts and its arguments as
    /// the last pass left them; `None` for a read the plan does not have,
    /// or in an ended record, which keeps no derives.
    pub fn read_status(&self, read: ReadId) -> Option<ReadStatus> {
        let asking = self.asking.get(read.index())?;
        Some(self.reads.get(read.index())?.status(asking.as_ref().map(|(value, _)| value)))
    }

    /// Whether `read`'s `when` held in the last pass (so its arguments were
    /// evaluated and the read is active).
    pub fn read_is_active(&self, read: ReadId) -> bool {
        self.asking.get(read.index()).is_some_and(Option::is_some)
    }

    /// Whether `instance`'s presentation has settled (`e.presented == true`).
    pub(crate) fn is_presentation_settled(&self, instance: Instance) -> bool {
        self.settled_presentations.binary_search(&instance).is_ok()
    }

    /// Mark `instance`'s presentation settled; returns `true` when newly
    /// inserted.
    pub(crate) fn mark_presentation_settled(&mut self, instance: Instance) -> bool {
        match self.settled_presentations.binary_search(&instance) {
            Ok(_) => false,
            Err(at) => {
                self.settled_presentations.insert(at, instance);
                true
            }
        }
    }

    /// Remove `instance` from `settled_presentations` when it leaves the stack.
    pub(crate) fn remove_settled_presentation(&mut self, instance: Instance) {
        if let Ok(at) = self.settled_presentations.binary_search(&instance) {
            self.settled_presentations.remove(at);
        }
    }

    /// Keep only instances still present in `live`. Returns `true` if any
    /// previously settled instance was removed.
    pub(crate) fn retain_settled_presentations(&mut self, live: &[Instance]) -> bool {
        let before = self.settled_presentations.len();
        self.settled_presentations.retain(|inst| live.contains(inst));
        self.settled_presentations.len() != before
    }

    /// Prune `settled_presentations` against the live entries currently stored
    /// in `router_slot`. Returns `true` if any previously settled instance left
    /// the stack so reactive `Read::EntryPresented` dependents can invalidate.
    pub(crate) fn prune_settled_presentations(&mut self, router_slot: SlotId) -> bool {
        if self.settled_presentations.is_empty() {
            return false;
        }
        let live: Vec<Instance> = self
            .slots
            .get(router_slot.index())
            .map(|val| crate::router::entries(val).into_iter().map(|entry| entry.instance).collect())
            .unwrap_or_default();
        self.retain_settled_presentations(&live)
    }

    /// What a body reads over this state: its values with their measures
    /// and marks, its mutations, and with an `env` the world.
    pub(crate) fn reads<'a>(
        &'a self,
        env: Option<Env<'a>>,
        params: &'a [Value],
        param_measures: &'a [Measure],
    ) -> Reads<'a> {
        Reads {
            slots: &self.slots,
            slot_measures: &self.slot_measures,
            derives: &self.derives,
            derive_measures: &self.derive_measures,
            derive_marks: &self.derive_marks,
            derive_seen: &self.derive_seen,
            params,
            param_measures,
            mutations: &self.mutations,
            reads: &self.reads,
            asking: &self.asking,
            asking_seen: &[],
            derives_not_known: &[],
            reads_not_known: &[],
            own: &[],
            props: &[],
            world: env.map(|env| World {
                env,
                stamps: &self.stamps,
            }),
            environment: None,
            settled_presentations: &self.settled_presentations,
            query_mask: crate::eval::QueryMask::NONE,
        }
    }
}

/// The derives worked out once, with what `recompute` keeps beside them.
pub(crate) struct Derived {
    pub derives: Vec<Value>,
    pub measures: Vec<Measure>,
    pub marks: Vec<Option<Mark>>,
    pub seen: Vec<Seen>,
    pub stamps: Vec<Option<Moment>>,
    pub horizon: Option<Moment>,
    pub asking: Vec<Option<(Value, Measure)>>,
}

impl State {
    /// Put freshly worked out derives in place, giving back the old ones.
    pub(crate) fn swap_derived(&mut self, derived: Derived) -> Derived {
        Derived {
            derives: core::mem::replace(&mut self.derives, derived.derives),
            measures: core::mem::replace(&mut self.derive_measures, derived.measures),
            marks: core::mem::replace(&mut self.derive_marks, derived.marks),
            seen: core::mem::replace(&mut self.derive_seen, derived.seen),
            stamps: core::mem::replace(&mut self.stamps, derived.stamps),
            horizon: core::mem::replace(&mut self.horizon, derived.horizon),
            asking: core::mem::replace(&mut self.asking, derived.asking),
        }
    }

    /// An ended record keeps no derives: nothing reads them.
    pub(crate) fn drop_derives(&mut self) {
        self.derives.clear();
        self.derive_measures.clear();
        self.derive_marks.clear();
        self.derive_seen.clear();
        self.horizon = None;
        self.asking.clear();
    }

    /// Work every derive out again over the slots as they are.
    pub(crate) fn rework(
        &mut self,
        t: &Tables,
        env: Option<Env<'_>>,
        stamp: bool,
        budget: &mut Budget,
    ) -> RunResult<()> {
        let derived = recompute(t, self, Total(self.slot_size), env, stamp, budget)?;
        self.swap_derived(derived);
        Ok(())
    }

    /// Work every derive out again over the slots with an optional pure
    /// inspection [`crate::eval::QueryMask`].
    pub(crate) fn rework_with_mask(
        &mut self,
        t: &Tables,
        env: Option<Env<'_>>,
        stamp: bool,
        mask: crate::eval::QueryMask,
        budget: &mut Budget,
    ) -> RunResult<()> {
        let (derived, _) = recompute_rows_with_mask(
            t,
            self,
            Total(self.slot_size),
            env,
            stamp,
            false,
            None,
            mask,
            budget,
        )?;
        self.swap_derived(derived);
        Ok(())
    }
}

/// The offset of the last instruction of a body: where a check on the
/// body's value trips.
pub(crate) fn end_of(len: u32) -> usize {
    len.saturating_sub(1) as usize
}

/// The running total of a state's size, against `MAX_STATE_SIZE`.
pub(crate) struct Total(pub(crate) u32);

impl Total {
    pub(crate) fn add(&mut self, measure: Measure, body: Body, len: u32, budget: &mut Budget) -> RunResult<()> {
        let total = self.0.saturating_add(measure.size);
        if total > MAX_STATE_SIZE {
            return Err(budget.fail_body(body, end_of(len), TripKind::StateLimit));
        }
        self.0 = total;
        Ok(())
    }
}

/// A state at the start with no world: a read of `now` or of what is known
/// trips. A record's start (`Record::new`) gives one.
#[allow(dead_code)]
pub(crate) fn start(t: &Tables, name: PlanName) -> Result<State, Fault> {
    start_with_limits(t, name, primer_plan::limits::PlanLimits::mobile())
}

pub(crate) fn start_with_limits(t: &Tables, name: PlanName, limits: primer_plan::limits::PlanLimits) -> Result<State, Fault> {
    // The budget comes first; everything after charges it.
    let mut budget = Budget::for_limits(limits);
    let res = build(t, name, None, None, None, &Held::default(), true, None, vec![None; t.derives.len()], &mut budget);
    budget.finish(res)
}

/// Whether every slot holds its starting value: each starting value worked
/// out again, reading nothing, and compared with the value held, the
/// router's slot (`router`) by its entries alone (`router::same_stack`),
/// so the id its next new entry takes is not looked at. Charged as a
/// comparison is: one unit for each slot, then the sizes of both values.
/// `None` when the budget runs out or a starting value trips. Rule 1 of
/// step 10 asks it of a start, and loading asks it of a record that has
/// not started: the one comparison for both.
pub(crate) fn at_starting_values<'a>(
    t: &Tables,
    router: Option<SlotId>,
    held: impl IntoIterator<Item = (&'a Value, &'a Measure)>,
    budget: &mut Budget,
) -> Option<bool> {
    for (at, (row, (value, measure))) in t.slots.iter().zip(held).enumerate() {
        budget.take_opt(1)?;
        let out = evaluate(t, row.start, &Reads::NOTHING, None, budget).ok()?;
        budget.take_opt(out.measure.size.saturating_add(measure.size))?;
        let same = if router.is_some_and(|slot| slot.index() == at) {
            crate::router::same_stack(&out.value, value)
        } else {
            out.value == *value
        };
        if !same {
            return Some(false);
        }
    }
    Some(true)
}

/// Slot row `row`'s starting value and its measure: worked out reading
/// nothing, charged, and checked against its type, on `budget`.
pub(crate) fn starting_value(t: &Tables, row: usize, budget: &mut Budget) -> RunResult<(Value, Measure)> {
    let body = Body::SlotStart(SlotId(u32::try_from(row).unwrap_or(u32::MAX)));
    let slot = budget.need(t.slots.get(row))?;
    let out = evaluate_body_and_spend(t, slot.start, &Reads::NOTHING, body, budget)?;
    let (value, measure) = (out.value, out.measure);
    if !t.fits_with(&value, slot.ty, budget.max_value_size()) {
        return Err(budget.fail_body(body, end_of(slot.start.len), TripKind::DoesNotFit));
    }
    Ok((value, measure))
}

/// Read `read`'s arguments worked out from nothing, for a host that
/// answers the read before any record of the plan is made, as the server
/// answers a prepared read (`Tables::prepared`). The read's `arguments`
/// code is evaluated as a slot's starting value is: over no slots, derives,
/// reads, mutations, parameters or world, so no clock and nothing known
/// (`Reads::NOTHING`), on a fresh step's budget. Code that reads any of
/// those trips, and the answer is none. So it reads nothing of the device
/// and nothing that changes: only what the code itself writes, a literal
/// or a value made from literals. The values come in the order of the
/// source's parameters, as an ask carries them (`Effect::Call`). None for
/// a read the plan does not have, and for arguments that trip or are not
/// a record of the parameters. It does not read the read's `when`.
pub fn constant_arguments(plan: &Plan, read: ReadId) -> Option<Vec<Value>> {
    let t = plan.tables();
    let row = t.reads.get(read.index())?;
    let out = evaluate(t, row.arguments, &Reads::NOTHING, None, &mut Budget::for_limits(plan.limits())).ok()?;
    match &out.value {
        Value::Record(values) => Some(values.clone()),
        _ => None,
    }
}

/// A state from its slots, then every derive. With `saved`, every slot
/// takes its saved value, in row order, each already measured and checked
/// against its type by the caller. Without, every slot takes its starting
/// value, worked out and checked here. With `mutations`, each mutation
/// holds what it holds, checked by the caller; without, each is empty; and
/// the same for `reads`. With
/// `derives`, the derives are worked out, reading the mutations and `env`,
/// and `stamps` as they are; without, for a record that has ended, none
/// are.
///
/// `held` is what a host already holds for reads as a record is made for
/// a start, checked by the caller ([`Held::holds`]); every other caller
/// hands none. Each lands where the pass works out its read's arguments,
/// for those arguments ([`Landing::land`]), so the derives after the read
/// read it in the same pass. A read whose `when` is false there takes
/// none: an answer is kept only with the arguments it answers. Without
/// `derives` nothing lands.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build(
    t: &Tables,
    name: PlanName,
    saved: Option<Vec<(Value, Measure)>>,
    mutations: Option<Vec<MutationRecord>>,
    reads: Option<Vec<ReadRecord>>,
    held: &Held,
    derives: bool,
    env: Option<Env<'_>>,
    stamps: Vec<Option<Moment>>,
    budget: &mut Budget,
) -> RunResult<State> {
    let restoring = saved.is_some();
    let mut saved = saved.unwrap_or_default().into_iter();
    let mut total = Total(0);
    // Grown as each slot is charged, so a trip early allocates little.
    let mut slots = Vec::new();
    let mut slot_measures = Vec::new();
    for (row, slot) in t.slots.iter().enumerate() {
        let body = Body::SlotStart(SlotId(u32::try_from(row).unwrap_or(u32::MAX)));
        budget.spend_body(1, body)?;
        let (value, measure) = if restoring {
            budget.need(saved.next())?
        } else {
            starting_value(t, row, budget)?
        };
        total.add(measure, body, slot.start.len, budget)?;
        slots.push(value);
        slot_measures.push(measure);
    }
    let slot_size = total.0;
    let mut state = State {
        plan: name,
        slots,
        derives: Vec::new(),
        slot_measures,
        derive_measures: Vec::new(),
        slot_size,
        derive_marks: Vec::new(),
        derive_seen: Vec::new(),
        stamps,
        horizon: None,
        mutations: mutations.unwrap_or_else(|| vec![MutationRecord::default(); t.mutations.len()]),
        reads: reads.unwrap_or_else(|| vec![ReadRecord::default(); t.reads.len()]),
        asking: Vec::new(),
        settled_presentations: Vec::new(),
    };
    if derives && held.answers.is_empty() {
        state.rework(t, env, false, budget)?;
    } else if derives {
        let mut reads = core::mem::take(&mut state.reads);
        let landing = budget.need(Landing::new(t, held, &mut reads, budget.max_value_size()))?;
        let worked = recompute_rows(t, &state, Total(state.slot_size), env, false, false, Some(landing), budget);
        state.reads = reads;
        let (derived, _) = worked?;
        state.swap_derived(derived);
    }
    Ok(state)
}

/// Every derive, in row order, over the state's slots, adding to the slots'
/// `total`, and each read's `when` and arguments at its position among
/// them. A derive reads only derives before it, which are already
/// computed (a read of any other trips), the reads worked out before it,
/// the mutations, and with `env` the world; a read's `when` and arguments
/// read the same, before its position. With `stamp`, a derive marked as a
/// fact is stamped: an open one (it read an open resource or an open
/// derive) has no stamp, whatever its value; one that is now true and was
/// not true in `state` became true at `now`; one true in `state` too that
/// was open there and has no stamp became true at the latest moment of what
/// it read (its moment kept on the device that read it), or at `now` when
/// it read nothing that changed; any other true one with no stamp became
/// true at `now`. The derives after it read that stamp. Without, the stamps
/// are read as they are (loading a record, and a record never stepped).
pub(crate) fn recompute(
    t: &Tables,
    state: &State,
    total: Total,
    env: Option<Env<'_>>,
    stamp: bool,
    budget: &mut Budget,
) -> RunResult<Derived> {
    recompute_rows(t, state, total, env, stamp, false, None, budget).map(|(derived, _)| derived)
}

/// The derives and reads [`recompute_rows`] could not work out, by row,
/// when it judges: each is read as not known ([`Reads::derives_not_known`]).
#[derive(Default)]
struct NotKnown {
    derives: Vec<bool>,
    reads: Vec<bool>,
}

/// [`recompute`], and with `judging` each derive and read that faults left
/// not known in its place ([`NotKnown`]), with what it holds there never
/// read, and every other one worked out: one that reads a not-known one
/// trips, and is not known too. Without `judging` a fault is the pass's.
/// With `landing`, a new record's held answers: the pass reads the reads'
/// facts from it in place of the state's, and each held answer lands
/// there as soon as its read's arguments are worked out.
#[allow(clippy::too_many_arguments)]
fn recompute_rows(
    t: &Tables,
    state: &State,
    total: Total,
    env: Option<Env<'_>>,
    stamp: bool,
    judging: bool,
    landing: Option<Landing<'_>>,
    budget: &mut Budget,
) -> RunResult<(Derived, NotKnown)> {
    recompute_rows_with_mask(
        t,
        state,
        total,
        env,
        stamp,
        judging,
        landing,
        crate::eval::QueryMask::NONE,
        budget,
    )
}

#[allow(clippy::too_many_arguments)]
fn recompute_rows_with_mask(
    t: &Tables,
    state: &State,
    mut total: Total,
    env: Option<Env<'_>>,
    stamp: bool,
    judging: bool,
    mut landing: Option<Landing<'_>>,
    query_mask: crate::eval::QueryMask,
    budget: &mut Budget,
) -> RunResult<(Derived, NotKnown)> {
    // The stamps are one per derive row (checked when a record loads).
    budget.spend_body(
        u32::try_from(state.stamps.len()).unwrap_or(u32::MAX),
        Body::Derive(DeriveId(0)),
    )?;
    let mut stamps = state.stamps.clone();
    // Grown as each derive is charged, so a trip early allocates little.
    let mut derives: Vec<Value> = Vec::new();
    let mut measures: Vec<Measure> = Vec::new();
    let mut marks: Vec<Option<Mark>> = Vec::new();
    let mut seen: Vec<Seen> = Vec::new();
    let mut asking: Vec<Option<(Value, Measure)>> = Vec::new();
    let mut asking_seen: Vec<Seen> = Vec::new();
    let mut not_known = NotKnown::default();
    let mut horizon = None;
    for row in 0..=t.derives.len() {
        // The reads worked out before this derive, in row order: their
        // positions never fall (checked when the plan loads).
        while let Some(read) = t.reads.get(asking.len()).filter(|read| read.position as usize <= row) {
            let id = ReadId(u32::try_from(asking.len()).unwrap_or(u32::MAX));
            let reads = Reads {
                slots: &state.slots,
                slot_measures: &state.slot_measures,
                derives: &derives,
                derive_measures: &measures,
                derive_marks: &marks,
                derive_seen: &seen,
                mutations: &state.mutations,
                reads: landing.as_ref().map_or(state.reads.as_slice(), |landing| &*landing.reads),
                asking: &asking,
                asking_seen: &asking_seen,
                derives_not_known: &not_known.derives,
                reads_not_known: &not_known.reads,
                world: env.map(|env| World { env, stamps: &stamps }),
                settled_presentations: &state.settled_presentations,
                query_mask,
                ..Reads::NOTHING
            };
            let (worked, worked_seen, read_seen, unknown) = match arguments(t, id, read, &reads, budget) {
                Ok((worked, worked_seen, read_seen)) => (worked, worked_seen, read_seen, false),
                Err(_) if judging => {
                    budget.clear_error();
                    (None, None, Seen::default(), true)
                }
                Err(failed) => return Err(failed),
            };
            if let (Some(landing), Some(arguments)) = (landing.as_mut(), worked.as_ref()) {
                landing.land(t, id, arguments, budget)?;
            }
            horizon = earliest(horizon, worked_seen);
            asking.push(worked);
            asking_seen.push(read_seen);
            not_known.reads.push(unknown);
        }
        let Some(derive) = t.derives.get(row) else {
            break;
        };
        let body = Body::Derive(DeriveId(u32::try_from(row).unwrap_or(u32::MAX)));
        let worked = budget.spend_body(1, body).and_then(|()| {
            let reads = Reads {
                slots: &state.slots,
                slot_measures: &state.slot_measures,
                derives: &derives,
                derive_measures: &measures,
                derive_marks: &marks,
                derive_seen: &seen,
                mutations: &state.mutations,
                reads: landing.as_ref().map_or(state.reads.as_slice(), |landing| &*landing.reads),
                asking: &asking,
                asking_seen: &asking_seen,
                derives_not_known: &not_known.derives,
                reads_not_known: &not_known.reads,
                world: env.map(|env| World { env, stamps: &stamps }),
                settled_presentations: &state.settled_presentations,
                query_mask,
                ..Reads::NOTHING
            };
            let out = evaluate_body_and_spend(t, derive.body, &reads, body, budget)?;
            if !t.fits_with(&out.value, derive.ty, budget.max_value_size()) {
                return Err(budget.fail_body(body, end_of(derive.body.len), TripKind::DoesNotFit));
            }
            total.add(out.measure, body, derive.body.len, budget)?;
            Ok(out)
        });
        let out = match worked {
            Ok(out) => out,
            Err(_) if judging => {
                budget.clear_error();
                // Not known: what it holds in its place is never read.
                derives.push(Value::None);
                measures.push(Measure::LEAF);
                marks.push(None);
                seen.push(Seen::default());
                not_known.derives.push(true);
                continue;
            }
            Err(failed) => return Err(failed),
        };
        if let (true, true, Some(env)) = (stamp, derive.fact, env) {
            let is_true = out.value == Value::Bool(true);
            let was_true = state.derives.get(row) == Some(&Value::Bool(true));
            let was_open = state.derive_seen.get(row).is_some_and(|seen| seen.open);
            if let Some(kept) = stamps.get_mut(row) {
                if out.seen.open {
                    *kept = None;
                } else if is_true && was_true && was_open && kept.is_none() {
                    *kept = Some(out.seen.latest.unwrap_or(env.now));
                } else if is_true && (!was_true || kept.is_none()) {
                    *kept = Some(env.now);
                }
            }
        }
        horizon = earliest(horizon, out.horizon);
        derives.push(out.value);
        measures.push(out.measure);
        marks.push(out.mark);
        seen.push(out.seen);
        not_known.derives.push(false);
    }
    let derived = Derived {
        derives,
        measures,
        marks,
        seen,
        stamps,
        horizon,
        asking,
    };
    Ok((derived, not_known))
}

/// Whether `condition`, a body of `plan`, is `true` at the start: every
/// slot at its starting value, nothing sent into a mutation and nothing
/// asked (so a read whose `when` holds is owed), and each derive and read
/// worked out in row order with no world. One that cannot be (it reads the
/// clock or what is known, or trips) is not known, and one that reads a
/// not-known one trips and is not known too; every other one is worked
/// out, wherever it is declared. The condition runs with no world too, so
/// a read of the clock, `here`, `clear`, a fact, a resource, `since`, or a
/// derive or read not known trips. Everything is charged to one step's
/// budget. Only `true` is true: a trip of any kind, or any other value, is
/// false.
///
/// This is the only way anything outside the machine judges a condition at
/// the start: the compiler asks it whether a task is standing. It is also
/// the only reader of what is not known: every step's body reads none.
pub fn true_at_start(plan: &Plan, condition: Code) -> bool {
    let t = plan.tables();
    let mut budget = Budget::for_limits(plan.limits());
    let Ok(mut state) = build(t, plan.name(), None, None, None, &Held::default(), false, None, vec![None; t.derives.len()], &mut budget) else {
        return false;
    };
    let Ok((derived, not_known)) = recompute_rows(t, &state, Total(state.slot_size), None, false, true, None, &mut budget) else {
        return false;
    };
    state.swap_derived(derived);
    let reads = Reads {
        derives_not_known: &not_known.derives,
        reads_not_known: &not_known.reads,
        ..state.reads(None, &[], &[])
    };
    evaluate(t, condition, &reads, None, &mut budget).is_ok_and(|out| out.value == Value::Bool(true))
}

/// What `code` gives worked out from nothing, as [`constant_arguments`]
/// works a read's arguments out: over no slots, derives, reads, mutations,
/// parameters or world, so no clock and nothing known
/// (`Reads::NOTHING`), on a fresh step's budget. So it is what a value
/// built only from what the code itself writes means as the Experience
/// runs: the machine's own arithmetic, calls and texts. Code that reads
/// anything else trips, as does code that trips as it runs (an `unwrap` of
/// `none`, a value past the size rule, more work than a step may do).
///
/// The compiler asks it for each frame value of a `keyframes` block, which
/// its checker lets read nothing that changes.
pub fn value_at_start(plan: &Plan, code: Code) -> Result<Value, Trip> {
    evaluate(plan.tables(), code, &Reads::NOTHING, None, &mut Budget::for_limits(plan.limits())).map(|out| out.value)
}

/// One read's `when` and, while it holds, its arguments, over `reads`: the
/// arguments with their measure, `None` while the `when` is false, the
/// earliest moment either changes by time alone, and what the two read of
/// what is known. The arguments are a record
/// that fits the source's parameters, inside the size rule; anything else,
/// or a `when` that gives other than a boolean, trips. Keeping the
/// arguments walks them, and is charged.
fn arguments(
    t: &Tables,
    id: ReadId,
    read: &primer_plan::ReadRow,
    reads: &Reads<'_>,
    budget: &mut Budget,
) -> RunResult<(Option<(Value, Measure)>, Option<Moment>, Seen)> {
    let body = Body::Read(id);
    budget.spend_body(1, body)?;
    let mut horizon = None;
    let mut seen = Seen::default();
    if let Some(when) = read.when {
        let out = evaluate_body(t, when, reads, body, budget)?;
        horizon = out.horizon;
        seen = out.seen;
        match out.value {
            Value::Bool(true) => {}
            Value::Bool(false) => return Ok((None, horizon, seen)),
            other => return Err(budget.fail_wrong(body, when, "boolean", &other)),
        }
    }
    let out = evaluate_body_and_spend(t, read.arguments, reads, body, budget)?;
    horizon = earliest(horizon, out.horizon);
    let seen = seen.join(out.seen);
    let end = end_of(read.arguments.len);
    let max_val = budget.max_value_size();
    let fits = match &out.value {
        Value::Record(fields) => t.read_source(id).is_some_and(|source| t.fits_fields_with(fields, source.params, max_val)),
        _ => false,
    };
    if !fits || out.measure.size > max_val {
        return Err(budget.fail_body(body, end, TripKind::DoesNotFit));
    }
    Ok((Some((out.value, out.measure)), horizon, seen))
}
