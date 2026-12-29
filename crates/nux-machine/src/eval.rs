//! The evaluator: a bounded stack machine over the plan's instructions.
//!
//! It does not rely on the loader. Every operand, jump, region and index is
//! checked again as it runs, and every failed check is a [`Trip`].
//!
//! Every value it holds carries its [`Measure`], and every value it makes is
//! admitted by the one size rule, [`Measure::admitted`]. Beyond each value,
//! the total it holds at once is bounded by `MAX_EVAL_SIZE`, the writes a
//! transaction holds by `MAX_STATE_SIZE`, and the work of a whole transaction
//! by `MAX_STEPS`; regions nest at most `MAX_NESTING` deep. So no input can
//! exhaust memory, time or the call stack.
//!
//! Each value it holds also carries a mark: for a moment or a duration
//! worked out from `now`, what it is at every `now` (`time`). An evaluation
//! returns, with its value, the earliest moment one of its comparisons of a marked value with
//! a fixed one will change its answer: its horizon.

use primer_plan::limits::{
    ADMISSION_BYTES_PER_UNIT, MAX_EVAL_SIZE, MAX_EVENT_SIZE, MAX_KNOWN_SIZE, MAX_LOCALS, MAX_MUTATIONS, MAX_NESTING,
    MAX_OUT, MAX_VALUE_DEPTH, MAX_VALUE_SIZE, MAX_PLAN_SIZE, MAX_PRESENTED, MAX_REQUESTS, MAX_SENDS,
    MAX_SENDS_SIZE, MAX_STACK, MAX_STATE_SIZE, MAX_STEPS, MAX_TASKS, PlanLimits,
};
use primer_plan::{
    ActionId, Builtin, Code, DeriveId, ExternId, FactRef, Instr, Measure, MutationId, Number, ObjectId, ReadId, RouteId, RouterOp,
    RowId, SlotId, StrId, Tables, Value,
};

use crate::arith;
use crate::effect::{HapticPreset, MAX_HAPTICS_PER_STEP};
use crate::fault::{Body, Fault};
use crate::router;
use crate::event::{Instance, Moment};
use crate::known::{Known, ResourceKnown, ResourceState};
use crate::state::{MutationRecord, ReadRecord, ReadStatus};
use crate::time::{Cmp, Mark, TimeOp, earliest, flip_of, marks};
use crate::view::{Environment, Place};

/// A failed check, with the offset in its body of the instruction that made
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trip {
    pub at: u32,
    pub kind: TripKind,
}

/// What check failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TripKind {
    /// A pop with nothing on the stack of this body or region.
    StackUnderflow,
    /// A push past `MAX_STACK`.
    StackOverflow,
    /// An operand of the wrong kind.
    WrongKind {
        expected: &'static str,
        found: &'static str,
    },
    /// An `unwrap` of `none`.
    UnwrapNone,
    /// An index into a table, a pool, the parameters, the locals or a
    /// record's fields that is not there.
    BadIndex { table: &'static str },
    /// A local read before anything was set in it.
    LocalUnset,
    /// A jump that is not forward to an instruction in its body or region.
    BadJump,
    /// A region that is empty or runs past its body.
    BadRegion,
    /// A body or region that ran off its end, or ended with the other's end.
    BadEnd,
    /// A code range outside the code pool, or past the locals limit.
    BadCode,
    /// A number arriving from outside that is not finite.
    NotFinite,
    /// A value past the size rule.
    ValueLimit,
    /// The values one evaluation holds at once past `MAX_EVAL_SIZE`.
    MemoryLimit,
    /// A state, or a transaction's held writes, past `MAX_STATE_SIZE`.
    StateLimit,
    /// A transaction's work past `MAX_STEPS`.
    StepLimit,
    /// Regions nested past `MAX_NESTING`.
    NestingLimit,
    /// A store in a body that may not store.
    StoreNotAllowed,
    /// A store to a slot the action does not list in its writes.
    NotInWrites(SlotId),
    /// The same slot stored twice on the path taken.
    StoredTwice(SlotId),
    /// A value that does not fit the type of its slot or derive.
    DoesNotFit,
    /// Arguments that do not match the action's parameters.
    BadArguments,
    /// A request outside an action's body, or inside a region; a call of an
    /// action prop outside a component action, or a second one in it.
    RequestNotAllowed,
    /// A store to a component's own slot outside a component action, or past
    /// its slots.
    NotOwnSlot(u16),
    /// More than `MAX_REQUESTS` requests in one action.
    RequestLimit,
    /// A `go` that would present more than `MAX_PRESENTED` routes at once,
    /// or a store that would leave more than `MAX_PRESENTED` entries in the
    /// router's stack.
    PresentedLimit,
    /// A send into a mutation that would leave more than `MAX_OUT` sends
    /// into mutations out or waiting.
    CallLimit,
    /// A told send that would leave more than `MAX_SENDS` sends, or more
    /// than `MAX_SENDS_SIZE` of their arguments, on the record.
    SendLimit,
    /// A send's arguments that do not fit its declaration.
    RequestDoesNotFit,
    /// A read of `now` or of what is known in a body given none (a slot's
    /// starting value), or of the environment in a body that is not a
    /// binding's.
    KnownNotAllowed,
    /// A value worked out from `now` used where the machine cannot say when
    /// the result changes (provisional choice 6, `time::marks`).
    TimeMisused,
    /// A `for` past `MAX_ROWS` rows, a presented instance holding past
    /// `MAX_INSTANCES`, a path past `MAX_VIEW_DEPTH`, or a batch past
    /// `MAX_SCENE_WRITES` (or a step past `MAX_STEP_WRITES`) writes.
    ViewLimit,
    /// A presented instance's counter of ids for objects made by command
    /// has none left for the next object (`InstanceView::next_id`).
    IdsRanOut,
    /// A `for` key that cannot be compared exactly: not a number, boolean,
    /// text, enum value, duration or moment.
    KeyNotExact,
    /// Two items of a `for` with the same key.
    DuplicateKey,
    /// A `go`, a store that leaves the router with an entry it did not
    /// have, or a send of a `client` declaration (told or into a
    /// mutation), in a step on the server, which never presents and never
    /// sends where the person is (section 7). No record that loads reaches it; it holds
    /// whatever the record says.
    NeedsClient,
}

impl TripKind {
    /// What a person reading a test's output is told when a record ends on
    /// this trip: the text that follows "the Experience has ended on the
    /// fault `action.check`: ".
    /// The kinds a program and its data can reach each say what happened
    /// and, where one edit fixes it, that edit; the numbers in them are the
    /// limits' own. Every other kind is one the loader or the compiler
    /// keeps out of a plan, so its sentence says the plan is at fault, with
    /// the kind's name. A `match` with no catch-all arm: a new kind does
    /// not compile until it has a sentence.
    ///
    /// Text only, for diagnosis. Nothing in the step, the C layer, the wire
    /// or the Lean model reads it, and no fault code or row carries it. It
    /// allocates nothing: the sentence is written as it is displayed.
    pub fn sentence(&self) -> TripSentence<'_> {
        TripSentence(self)
    }
}

/// A trip's sentence, written as it is displayed ([`TripKind::sentence`]).
#[derive(Clone, Copy, Debug)]
pub struct TripSentence<'k>(&'k TripKind);

impl core::fmt::Display for TripSentence<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        #[inline(never)]
        fn fault_in_nux(f: &mut core::fmt::Formatter<'_>, kind: &str) -> core::fmt::Result {
            write!(f, "the machine stopped a plan the compiler should not have written (`{kind}`). This is a fault in Nux, not in your program.")
        }
        match self.0 {
            TripKind::DuplicateKey => f.write_str("a `for` gave two rows the same key; key each row by something no other row has"),
            TripKind::UnwrapNone => f.write_str("a value read as present was `none`; take it apart with `match` and read it in `case some(v)`"),
            TripKind::PresentedLimit => {
                write!(f, "more than {MAX_PRESENTED} pages would be presented at once; close one before presenting another")
            }
            TripKind::RequestLimit => write!(f, "one action made more than {MAX_REQUESTS} requests; make them across more than one action"),
            TripKind::CallLimit => {
                write!(f, "more than {MAX_OUT} sends into mutations would be out or waiting; send the next when one has answered")
            }
            TripKind::BadArguments => f.write_str(
                "an event arrived with values that do not fit what its action takes; send the values the action's parameters name",
            ),
            TripKind::NotFinite => f.write_str("a number arrived from outside that is not a finite number"),
            TripKind::ValueLimit => write!(f, "a value grew past {MAX_VALUE_DEPTH} levels deep or {MAX_VALUE_SIZE} units"),
            TripKind::MemoryLimit => f.write_str("one action held more at once than it may"),
            TripKind::StateLimit => f.write_str("the Experience's state grew past what a record holds"),
            TripKind::StepLimit => f.write_str("one action did more work than a step may"),
            TripKind::ViewLimit => f.write_str(
                "a view grew past its limits: the rows of a `for`, the components shown at once, or the writes of one step",
            ),
            TripKind::SendLimit => f.write_str("more sends would be waiting than a record holds"),
            TripKind::IdsRanOut => write!(
                f,
                "a shown component made more objects than its counter holds ({} ids); show it again, which starts a new counter",
                u64::MAX - 1
            ),
            // An answer is read inside a `some`, one unit and one level more
            // than the record it is (`Measure::admitted_inside_some`).
            TripKind::RequestDoesNotFit => write!(
                f,
                "an answer was larger than one may be ({} units or {} levels deep); answer less at once",
                MAX_VALUE_SIZE - 1,
                MAX_VALUE_DEPTH - 1
            ),
            TripKind::KeyNotExact => fault_in_nux(f, "KeyNotExact"),
            TripKind::StackUnderflow => fault_in_nux(f, "StackUnderflow"),
            TripKind::StackOverflow => fault_in_nux(f, "StackOverflow"),
            TripKind::WrongKind { .. } => fault_in_nux(f, "WrongKind"),
            TripKind::BadIndex { .. } => fault_in_nux(f, "BadIndex"),
            TripKind::LocalUnset => fault_in_nux(f, "LocalUnset"),
            TripKind::BadJump => fault_in_nux(f, "BadJump"),
            TripKind::BadRegion => fault_in_nux(f, "BadRegion"),
            TripKind::BadEnd => fault_in_nux(f, "BadEnd"),
            TripKind::BadCode => fault_in_nux(f, "BadCode"),
            TripKind::NestingLimit => fault_in_nux(f, "NestingLimit"),
            TripKind::StoreNotAllowed => fault_in_nux(f, "StoreNotAllowed"),
            TripKind::NotInWrites(_) => fault_in_nux(f, "NotInWrites"),
            TripKind::StoredTwice(_) => fault_in_nux(f, "StoredTwice"),
            TripKind::DoesNotFit => fault_in_nux(f, "DoesNotFit"),
            TripKind::RequestNotAllowed => fault_in_nux(f, "RequestNotAllowed"),
            TripKind::NotOwnSlot(_) => fault_in_nux(f, "NotOwnSlot"),
            TripKind::KnownNotAllowed => fault_in_nux(f, "KnownNotAllowed"),
            TripKind::TimeMisused => fault_in_nux(f, "TimeMisused"),
            TripKind::NeedsClient => fault_in_nux(f, "NeedsClient"),
        }
    }
}

/// A request an action makes, collected in the order written and applied
/// only after the action lands.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Present a route; with `replace`, in place of the top one.
    Go { route: RouteId, replace: bool },
    /// Leave the top route.
    Back,
    /// Close whatever is presented.
    Dismiss { reason: Option<String> },
    /// End the record.
    Exit,
    /// End a call's record with this value, its answer: a value of the
    /// entry's answer type, checked when the action lands.
    Answer { value: Value },
    /// Tell `send`, a declaration with no answer type, with these
    /// arguments: written to the record and delivered at the next report.
    Send { send: ExternId, fields: Vec<Value> },
    /// Send these arguments to an extern whose answer lands in `mutation`.
    SendInto {
        ext: ExternId,
        mutation: MutationId,
        arguments: Vec<Value>,
    },
    /// Assign `none` to a mutation.
    Clear { mutation: MutationId },
    /// Owe a read a newer answer: it is pending, and asks again with its
    /// arguments as they are when its `when` holds.
    Refresh { read: ReadId },
}

pub(crate) fn trip(pc: usize, kind: TripKind) -> Trip {
    Trip {
        at: u32::try_from(pc).unwrap_or(u32::MAX),
        kind,
    }
}

/// Zero-sized error marker for internal `nux-machine` operations whose
/// [`Fault`] or [`Trip`] is stored out-of-line on [`Budget`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Failed;

/// Compact result type for internal `nux-machine` helpers taking `&mut Budget`.
pub(crate) type RunResult<T> = Result<T, Failed>;

/// The work one transaction may still do. Shared by every body the
/// transaction runs. Also holds out-of-line fault storage so internal
/// helpers return `RunResult<T>` (0-byte error) instead of copying a
/// multi-word `Fault` or `Trip` across every `?`.
pub(crate) struct Budget {
    steps: u32,
    max_value_size: u32,
    error: Option<Fault>,
}

impl Budget {
    pub(crate) fn new() -> Budget {
        Self::for_limits(PlanLimits::mobile())
    }

    pub(crate) fn for_limits(limits: PlanLimits) -> Budget {
        Budget {
            steps: MAX_STEPS,
            max_value_size: limits.max_value_size,
            error: None,
        }
    }

    pub(crate) fn for_load() -> Budget {
        Self::for_load_with_limits(PlanLimits::mobile())
    }

    /// The budget for loading a saved record under `limits`: a transaction's,
    /// plus room to measure, type check and keep every slot, check every send,
    /// and sort the numbers it holds.
    pub(crate) fn for_load_with_limits(limits: PlanLimits) -> Budget {
        let max_val = limits.max_value_size;
        let max_reads = limits.max_reads;
        let numbers = MAX_PRESENTED
            .saturating_mul(2)
            .saturating_add(MAX_SENDS)
            .saturating_add(MAX_OUT)
            .saturating_add(max_reads);
        // Each mutation looked at, its value measured and fitted; each send
        // out or waiting looked at, a waiting one's arguments measured and
        // fitted.
        let mutations = MAX_MUTATIONS
            .saturating_mul(max_val.saturating_mul(2).saturating_add(1))
            .saturating_add(MAX_OUT.saturating_mul(max_val.saturating_mul(2).saturating_add(1)));
        // Each read looked at; its answer, the arguments it answers, the
        // arguments its failure is for and those of its ask out each
        // measured and fitted; its failure measured.
        let reads = max_reads.saturating_mul(max_val.saturating_mul(9).saturating_add(1));
        // What it knows is measured and fitted, and a fact never changed
        // compared with its start; each stamp checked; each derive
        // looked at again for its stamp; each task checked and its key
        // measured.
        let known = MAX_KNOWN_SIZE
            .saturating_mul(3)
            .saturating_add(MAX_PLAN_SIZE.saturating_mul(2))
            .saturating_add(MAX_TASKS.saturating_mul(max_val.saturating_add(1)));
        let checks = MAX_STATE_SIZE
            .saturating_mul(3)
            .saturating_add(known)
            .saturating_add(MAX_PRESENTED)
            .saturating_add(MAX_SENDS)
            .saturating_add(MAX_SENDS_SIZE.saturating_mul(2))
            .saturating_add(numbers.saturating_mul(u32::BITS))
            // The owed action looked at, and the entry's arguments measured
            // and fitted as a `start`'s are.
            .saturating_add(1)
            .saturating_add(MAX_EVENT_SIZE.saturating_mul(2))
            .saturating_add(mutations)
            .saturating_add(reads);
        Budget {
            steps: MAX_STEPS.saturating_add(checks),
            max_value_size: max_val,
            error: None,
        }
    }

    /// A budget of `steps`, for a part of a larger budget's work.
    #[cfg(test)]
    pub(crate) fn with(steps: u32) -> Budget {
        Self::with_limits(steps, PlanLimits::mobile())
    }

    /// A budget of `steps` enforcing `limits.max_value_size`.
    pub(crate) fn with_limits(steps: u32, limits: PlanLimits) -> Budget {
        Budget {
            steps,
            max_value_size: limits.max_value_size,
            error: None,
        }
    }

    /// A sub-budget of `steps` inheriting this budget's `max_value_size`.
    pub(crate) fn sub(&self, steps: u32) -> Budget {
        Budget {
            steps,
            max_value_size: self.max_value_size,
            error: None,
        }
    }

    /// The per-value size ceiling enforced under this budget.
    pub(crate) fn max_value_size(&self) -> u32 {
        self.max_value_size
    }

    /// The work it may still do.
    pub(crate) fn left(&self) -> u32 {
        self.steps
    }

    /// Spend whatever remains in this budget, used when a bounded walk ran
    /// past what was left and stopped.
    pub(crate) fn drain(&mut self) {
        self.steps = 0;
    }

    #[inline]
    pub(crate) fn take_steps(&mut self, units: u32) -> bool {
        match self.steps.checked_sub(units) {
            Some(left) => {
                self.steps = left;
                true
            }
            None => false,
        }
    }

    #[inline]
    pub(crate) fn take_opt(&mut self, units: u32) -> Option<()> {
        self.take_steps(units).then_some(())
    }

    pub(crate) fn spend(&mut self, units: u32, pc: usize) -> Result<(), Trip> {
        self.steps = self.steps.checked_sub(units).ok_or(trip(pc, TripKind::StepLimit))?;
        Ok(())
    }

    /// Work in proportion to a value's size: walking or copying it.
    pub(crate) fn spend_value(&mut self, measure: Measure, pc: usize) -> Result<(), Trip> {
        self.spend(measure.size, pc)
    }

    #[inline]
    pub(crate) fn spend_view(&mut self, units: u32) -> RunResult<()> {
        if self.take_steps(units) {
            Ok(())
        } else {
            Err(self.fail_view(TripKind::StepLimit))
        }
    }

    #[inline]
    pub(crate) fn spend_mismatch(&mut self, units: u32) -> RunResult<()> {
        if self.take_steps(units) {
            Ok(())
        } else {
            Err(self.fail_mismatch())
        }
    }

    #[inline]
    pub(crate) fn spend_body(&mut self, units: u32, body: Body) -> RunResult<()> {
        if self.take_steps(units) {
            Ok(())
        } else {
            Err(self.fail_body(body, 0, TripKind::StepLimit))
        }
    }

    #[inline]
    pub(crate) fn spend_body_at(&mut self, units: u32, pc: usize, body: Body) -> RunResult<()> {
        if self.take_steps(units) {
            Ok(())
        } else {
            Err(self.fail_body(body, pc, TripKind::StepLimit))
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn fail_mismatch(&mut self) -> Failed {
        self.error = Some(Fault::mismatch());
        Failed
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn fail_check(&mut self, body: Body, trip: Trip) -> Failed {
        self.error = Some(Fault::check(body, trip));
        Failed
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn fail_body(&mut self, body: Body, pc: usize, kind: TripKind) -> Failed {
        self.error = Some(Fault::check(body, trip(pc, kind)));
        Failed
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn fail_wrong(&mut self, body: Body, code: Code, expected: &'static str, found: &Value) -> Failed {
        self.fail_body(
            body,
            crate::state::end_of(code.len),
            TripKind::WrongKind {
                expected,
                found: found.kind(),
            },
        )
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn fail_view(&mut self, kind: TripKind) -> Failed {
        self.error = Some(Fault::check(Body::View, trip(0, kind)));
        Failed
    }

    #[inline]
    pub(crate) fn clear_error(&mut self) {
        self.error = None;
    }

    #[inline]
    pub(crate) fn need<T>(&mut self, opt: Option<T>) -> RunResult<T> {
        match opt {
            Some(v) => Ok(v),
            None => Err(self.fail_mismatch()),
        }
    }

    #[inline]
    pub(crate) fn finish<T>(&mut self, res: RunResult<T>) -> Result<T, Fault> {
        match res {
            Ok(v) => Ok(v),
            Err(Failed) => Err(self.take_fault()),
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn take_fault(&mut self) -> Fault {
        self.error.take().unwrap_or_else(Fault::mismatch)
    }
}

/// What a body read of what is known: whether any of it is open (a
/// resource [`ResourceState::Open`], or a derive that read one), and the
/// latest moment a row of it it read last changed. Worked out with each
/// derive and never saved; a derive marked as a fact is stamped by it
/// (`state::recompute`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    pub open: bool,
    pub latest: Option<Moment>,
}

impl Seen {
    /// What two reads together read.
    pub(crate) fn join(self, other: Seen) -> Seen {
        Seen {
            open: self.open || other.open,
            latest: self.latest.max(other.latest),
        }
    }

    /// A read of a row of what is known that last changed at `changed`.
    fn row(&mut self, changed: Option<Moment>) {
        self.latest = self.latest.max(changed);
    }
}

/// `now` and what is known, as a step has them.
#[derive(Clone, Copy)]
pub(crate) struct Env<'a> {
    pub now: Moment,
    pub known: &'a Known,
}

/// What a read of time or of what is known sees: the step's `now`, what is
/// known, and the moment each derive marked as a fact last became true, by
/// derive row.
#[derive(Clone, Copy)]
pub(crate) struct World<'a> {
    pub env: Env<'a>,
    pub stamps: &'a [Option<Moment>],
}

/// Optional query overrides for pure read-only view inspection (e.g., comparing
/// `settled` UI against synthetic `dispatched_idle` or unfailed views in
/// `nux test --explore`). Always [`QueryMask::NONE`] during normal execution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueryMask {
    pub clear_pending_mutation: Option<primer_plan::MutationId>,
    pub clear_pending_read: Option<ReadId>,
    pub clear_failed_mutation: Option<primer_plan::MutationId>,
    pub clear_failed_read: Option<ReadId>,
}

impl QueryMask {
    pub const NONE: Self = Self {
        clear_pending_mutation: None,
        clear_pending_read: None,
        clear_failed_mutation: None,
        clear_failed_read: None,
    };
}

/// What a body may read: the values from before the action, never the ones
/// it stores, each with its measure when the caller knows it (a derive's
/// with its mark), each mutation's place, and `now` with what is known
/// (`world`). A body given no
/// world, a slot's starting value, may read none of them.
pub(crate) struct Reads<'a> {
    pub slots: &'a [Value],
    pub slot_measures: &'a [Measure],
    pub derives: &'a [Value],
    pub derive_measures: &'a [Measure],
    pub derive_marks: &'a [Option<Mark>],
    /// What each derive read of what is known ([`Seen`]), by row: a read of
    /// a derive reads that too.
    pub derive_seen: &'a [Seen],
    pub params: &'a [Value],
    pub param_measures: &'a [Measure],
    /// Each mutation's place in the record, by row.
    pub mutations: &'a [MutationRecord],
    /// Each read's facts in the record, by row.
    pub reads: &'a [ReadRecord],
    /// Each read's arguments worked out so far in the pass, by row: what a
    /// read is (`ReadRecord::status`) is worked out from them. A read past
    /// them is not worked out yet, and reading what it is trips.
    pub asking: &'a [Option<(Value, Measure)>],
    /// What each read's `when` and arguments read of what is known
    /// ([`Seen`]), by row, as the pass worked them out: a read of what a
    /// read is reads that too. Empty outside working out the derives,
    /// where nothing is stamped.
    pub asking_seen: &'a [Seen],
    /// The derives and the reads, by row, that could not be worked out
    /// when the machine judges a condition at the start
    /// ([`crate::true_at_start`]): reading one, or what a read is, trips as
    /// reading one not worked out yet does. Empty everywhere else.
    pub derives_not_known: &'a [bool],
    pub reads_not_known: &'a [bool],
    /// A component's own slots and the last value of each of its props, for
    /// a component's code; empty for the root's.
    pub own: &'a [Value],
    pub props: &'a [Value],
    pub world: Option<World<'a>>,
    /// For a binding, the session's environment the view holds and the
    /// place of the presented instance the binding is under; `None` for
    /// every other body, which the loader keeps from reading either.
    pub environment: Option<(&'a Environment, &'a Place)>,
    /// Live router stack instances whose presentation has settled on screen
    /// (sorted ascending), powering `RouterOp::EntryPresented` (`e.presented`).
    pub settled_presentations: &'a [Instance],
    /// Optional pure inspection mask overriding `pending`/`failed`/`failure`
    /// queries without mutating record state or running tasks.
    pub query_mask: QueryMask,
}

impl Reads<'_> {
    pub(crate) const NOTHING: Reads<'static> = Reads {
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
        world: None,
        environment: None,
        settled_presentations: &[],
        query_mask: QueryMask::NONE,
    };
}

/// How many sends the record holds before a transaction, so its requests
/// are held inside `MAX_SENDS`, `MAX_SENDS_SIZE` and `MAX_OUT`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Room {
    pub sends: u32,
    pub sends_size: u32,
    /// The sends into mutations out or waiting their turn.
    pub out: u32,
}

/// A store held until the action ends.
#[derive(Clone, Debug)]
pub(crate) struct Held {
    pub at: u32,
    pub slot: SlotId,
    pub value: Value,
    pub measure: Measure,
}

/// A component action's held stores to its own slots and its call of an
/// action prop, if it makes one.
#[derive(Default)]
pub(crate) struct OwnStores {
    /// Each own slot stored, by position, with its value and measure.
    pub stores: Vec<(u16, Value, Measure)>,
    /// The action prop called, by position, with its arguments and their
    /// size.
    pub call: Option<(u16, Vec<Value>, Measure)>,
    /// The triggers fired, in order: at most `MAX_REQUESTS`.
    pub fires: Vec<(ObjectId, StrId)>,
    /// Ephemeral client haptics emitted by this component action, capped at `MAX_HAPTICS_PER_STEP`.
    pub haptics: Vec<(HapticPreset, f32)>,
    /// Whether each own slot has been stored.
    stored: Vec<bool>,
    size: u32,
}

impl OwnStores {
    /// The held stores of an action of a component with `slots` own slots,
    /// charged one step per slot.
    pub(crate) fn new(slots: usize, budget: &mut Budget) -> Result<OwnStores, Trip> {
        budget.spend(u32::try_from(slots).unwrap_or(u32::MAX), 0)?;
        Ok(OwnStores {
            stored: vec![false; slots],
            ..OwnStores::default()
        })
    }
}

/// The stores and requests of one transaction, and their total size. A
/// store is checked as it is made: its slot is found among the action's
/// declared writes by binary search and marked, so a slot stored twice is
/// caught in constant time. A request is checked as it is made too: there
/// are at most `MAX_REQUESTS`, the stack they would leave never holds more
/// than `MAX_PRESENTED`, and the sends they would leave stay
/// inside the record's limits. With no action (the default) every store and
/// request is refused.
#[derive(Default)]
pub(crate) struct HeldStores {
    pub stores: Vec<Held>,
    pub requests: Vec<Request>,
    /// Ephemeral client haptics emitted by this root action, capped at `MAX_HAPTICS_PER_STEP`.
    pub haptics: Vec<(HapticPreset, f32)>,
    /// The size of what each request carries, in order.
    pub carried: Vec<u32>,
    /// The size of the held stores and of the reasons the requests carry.
    size: u32,
    action: Option<ActionId>,
    /// Whether each of the action's declared writes has been stored.
    stored: Vec<bool>,
    /// How many routes would be presented once the requests so far apply.
    depth: u32,
    /// The sends the record would hold once they apply.
    room: Room,
}

impl HeldStores {
    /// The held stores of `action`, charged one step per declared write,
    /// with `depth` routes presented before it runs.
    pub(crate) fn new(
        t: &Tables,
        action: ActionId,
        depth: u32,
        room: Room,
        budget: &mut Budget,
    ) -> Result<HeldStores, Trip> {
        let declared = t.writes_of(action).map_or(0, <[_]>::len);
        budget.spend(u32::try_from(declared).unwrap_or(u32::MAX), 0)?;
        Ok(HeldStores {
            stores: Vec::new(),
            requests: Vec::new(),
            haptics: Vec::new(),
            carried: Vec::new(),
            size: 0,
            action: Some(action),
            stored: vec![false; declared],
            depth,
            room,
        })
    }

    /// Hold a request, with the size of what it carries.
    fn request(&mut self, request: Request, carried: u32) -> Result<(), TripKind> {
        if self.action.is_none() {
            return Err(TripKind::RequestNotAllowed);
        }
        if self.requests.len() >= MAX_REQUESTS as usize {
            return Err(TripKind::RequestLimit);
        }
        let depth = match request {
            Request::Go { replace: false, .. } => self.depth.saturating_add(1),
            Request::Go { replace: true, .. } => self.depth.max(1),
            Request::Back => self.depth.saturating_sub(1),
            Request::Dismiss { .. } => 0,
            Request::Exit
            | Request::Answer { .. }
            | Request::Send { .. }
            | Request::SendInto { .. }
            | Request::Clear { .. }
            | Request::Refresh { .. } => self.depth,
        };
        if depth > MAX_PRESENTED {
            return Err(TripKind::PresentedLimit);
        }
        let mut room = self.room;
        if let Request::Send { .. } = request {
            room.sends = room.sends.saturating_add(1);
            room.sends_size = room.sends_size.saturating_add(carried);
            if room.sends > MAX_SENDS || room.sends_size > MAX_SENDS_SIZE {
                return Err(TripKind::SendLimit);
            }
        }
        let size = self.size.saturating_add(carried);
        if size > MAX_STATE_SIZE {
            return Err(TripKind::StateLimit);
        }
        self.depth = depth;
        self.size = size;
        self.room = room;
        self.requests.push(request);
        self.carried.push(carried);
        Ok(())
    }
}

/// What one evaluation gave: its value, measured and marked, its horizon,
/// and what it read of what is known.
pub(crate) struct Evaluated {
    pub value: Value,
    pub measure: Measure,
    pub mark: Option<Mark>,
    pub horizon: Option<Moment>,
    pub seen: Seen,
}

/// Run one body to its `return`. A body given no store list may not store.
pub(crate) fn evaluate(
    t: &Tables,
    code: Code,
    reads: &Reads<'_>,
    stores: Option<&mut HeldStores>,
    budget: &mut Budget,
) -> Result<Evaluated, Trip> {
    run_body(t, code, reads, stores, None, budget)
}

/// Run a component action's body to its `return`, holding its stores to
/// the component's own slots and its call of an action prop.
pub(crate) fn evaluate_own(
    t: &Tables,
    code: Code,
    reads: &Reads<'_>,
    own: &mut OwnStores,
    budget: &mut Budget,
) -> Result<Evaluated, Trip> {
    run_body(t, code, reads, None, Some(own), budget)
}

/// Evaluate `code` over `reads`, recording any [`Trip`] out-of-line on
/// `budget` under `body`.
pub(crate) fn evaluate_body(
    t: &Tables,
    code: Code,
    reads: &Reads<'_>,
    body: Body,
    budget: &mut Budget,
) -> RunResult<Evaluated> {
    match run_body(t, code, reads, None, None, budget) {
        Ok(out) => Ok(out),
        Err(tripped) => Err(budget.fail_check(body, tripped)),
    }
}

/// Evaluate `code` over `reads` and charge the resulting value's size under
/// `body`.
pub(crate) fn evaluate_body_and_spend(
    t: &Tables,
    code: Code,
    reads: &Reads<'_>,
    body: Body,
    budget: &mut Budget,
) -> RunResult<Evaluated> {
    let out = evaluate_body(t, code, reads, body, budget)?;
    budget.spend_body_at(out.measure.size, crate::state::end_of(code.len), body)?;
    Ok(out)
}

fn run_body(
    t: &Tables,
    code: Code,
    reads: &Reads<'_>,
    stores: Option<&mut HeldStores>,
    own: Option<&mut OwnStores>,
    budget: &mut Budget,
) -> Result<Evaluated, Trip> {
    let Some(body) = t.body(code) else {
        return Err(trip(0, TripKind::BadCode));
    };
    if code.locals > MAX_LOCALS {
        return Err(trip(0, TripKind::BadCode));
    }
    // Each local it declares is charged before it is made.
    budget.spend(u32::from(code.locals), 0)?;
    let mut locals = Vec::new();
    locals.resize_with(code.locals as usize, || None);
    let mut machine = Machine {
        t,
        body,
        reads,
        stores,
        own,
        budget,
        stack: Vec::new(),
        locals,
        live: 0,
        horizon: None,
        seen: Seen::default(),
        trip: None,
    };
    let entry = match machine.block(0, body.len(), 0) {
        Ok(entry) => entry,
        Err(()) => return Err(machine.trip.unwrap_or_else(|| trip(0, TripKind::StepLimit))),
    };
    Ok(Evaluated {
        value: entry.value,
        measure: entry.measure,
        mark: entry.mark,
        horizon: machine.horizon,
        seen: machine.seen,
    })
}

/// A value the machine holds, with its measure and whether it grows with
/// time.
struct Entry {
    value: Value,
    measure: Measure,
    mark: Option<Mark>,
}

// One unit of work pays for at most one stack entry, local or value, of at
// most 128 bytes, twice over while its vector grows
// (`ADMISSION_BYTES_PER_UNIT`).
const _: () = assert!(
    core::mem::size_of::<Entry>() <= 128
        && core::mem::size_of::<Option<(Entry, u32)>>() <= 128
        && core::mem::size_of::<Value>() <= 128
        && 2 * 128 <= ADMISSION_BYTES_PER_UNIT as usize
);

enum Flow {
    Next,
    Goto(usize),
    Done(Entry),
}

type EvalResult<T> = Result<T, ()>;

struct Machine<'m, 'r> {
    t: &'m Tables,
    body: &'m [Instr],
    reads: &'m Reads<'r>,
    stores: Option<&'m mut HeldStores>,
    own: Option<&'m mut OwnStores>,
    budget: &'m mut Budget,
    stack: Vec<Entry>,
    /// Each local with what it is charged against `live` (0 for a region's
    /// item, which is charged as part of the list the region reads).
    locals: Vec<Option<(Entry, u32)>>,
    /// The total size of the values held at once.
    live: u32,
    /// The earliest moment a comparison made so far changes its answer by
    /// time alone.
    horizon: Option<Moment>,
    /// What it has read of what is known so far.
    seen: Seen,
    /// Out-of-line trip storage so internal evaluator helpers return
    /// `Result<T, ()>` rather than copying a 28-byte `Trip` across every `?`.
    trip: Option<Trip>,
}

/// A mutation's place, as a body reads it.
fn mutation_of<'r>(reads: &Reads<'r>, mutation: MutationId) -> Result<&'r MutationRecord, TripKind> {
    reads.mutations.get(mutation.index()).ok_or(TripKind::BadIndex { table: "mutations" })
}

/// A read's facts, as a body reads them. Every instruction that reads a
/// read comes here first, so one not known ([`Reads::reads_not_known`])
/// trips whatever is read of it.
fn read_of<'r>(reads: &Reads<'r>, read: ReadId) -> Result<&'r ReadRecord, TripKind> {
    if reads.reads_not_known.get(read.index()) == Some(&true) {
        return Err(TripKind::BadIndex { table: "reads" });
    }
    reads.reads.get(read.index()).ok_or(TripKind::BadIndex { table: "reads" })
}

/// A read's facts and its arguments as the pass worked them out, for what
/// it is (`ReadRecord::status`).
fn asked_of<'r>(reads: &Reads<'r>, read: ReadId) -> Result<(&'r ReadRecord, Option<&'r (Value, Measure)>), TripKind> {
    let record = read_of(reads, read)?;
    let asking = reads.asking.get(read.index()).ok_or(TripKind::BadIndex { table: "reads" })?;
    Ok((record, asking.as_ref()))
}

/// What a derive read of what is known, as a body reads the derive. Every
/// instruction that reads a derive, its value or its stamp, comes here
/// first, so one not known ([`Reads::derives_not_known`]) trips whatever is
/// read of it.
fn derive_of<'r>(reads: &Reads<'r>, derive: DeriveId) -> Result<Option<&'r Seen>, TripKind> {
    if reads.derives_not_known.get(derive.index()) == Some(&true) {
        return Err(TripKind::BadIndex { table: "derives" });
    }
    Ok(reads.derive_seen.get(derive.index()))
}

fn wrong(expected: &'static str, found: &Value) -> TripKind {
    TripKind::WrongKind {
        expected,
        found: found.kind(),
    }
}

/// The position an index number names in a list of `len`, if any.
fn position(index: Number, len: usize) -> Option<usize> {
    let n = index.get();
    if n >= 0.0 && n.fract() == 0.0 && n < len as f64 {
        Some(n as usize)
    } else {
        None
    }
}

/// Take the items out of a record or list. A `Value` cannot be moved apart,
/// because its `Drop` is the non-recursive one.
fn take_items(value: &mut Value) -> Option<Vec<Value>> {
    match value {
        Value::Record(items) | Value::List(items) => Some(core::mem::take(items)),
        _ => None,
    }
}

/// Take what a `some` holds.
fn take_inner(value: &mut Value) -> Option<Value> {
    match value {
        Value::Some(inner) => Some(core::mem::replace(&mut **inner, Value::None)),
        _ => None,
    }
}

impl Machine<'_, '_> {
    #[cold]
    #[inline(never)]
    fn fail<T>(&mut self, pc: usize, kind: TripKind) -> EvalResult<T> {
        self.trip = Some(trip(pc, kind));
        Err(())
    }

    #[cold]
    #[inline(never)]
    fn fail_wrong<T>(&mut self, pc: usize, expected: &'static str, found: &Value) -> EvalResult<T> {
        self.fail(pc, wrong(expected, found))
    }

    #[cold]
    #[inline(never)]
    fn fail_bad_index<T>(&mut self, pc: usize, table: &'static str) -> EvalResult<T> {
        self.fail(pc, TripKind::BadIndex { table })
    }

    #[inline(never)]
    fn spend(&mut self, units: u32, pc: usize) -> EvalResult<()> {
        if self.budget.take_steps(units) {
            Ok(())
        } else {
            self.fail(pc, TripKind::StepLimit)
        }
    }

    #[inline(never)]
    fn measure_and_spend(&mut self, value: &Value, pc: usize) -> EvalResult<Measure> {
        let Some(measure) = value.measure_with(self.budget.max_value_size()) else {
            return self.fail(pc, TripKind::ValueLimit);
        };
        self.spend(measure.size, pc)?;
        Ok(measure)
    }

    #[inline(never)]
    fn push_some_measured(&mut self, value: Value, pc: usize) -> EvalResult<()> {
        let measure = self.measure_and_spend(&value, pc)?;
        self.push(Value::some(value), Measure::holding([measure]), pc)
    }

    #[inline(never)]
    fn push_some_cloned(&mut self, value: &Value, pc: usize) -> EvalResult<()> {
        let measure = self.measure_and_spend(value, pc)?;
        self.push(Value::some(value.clone()), Measure::holding([measure]), pc)
    }

    #[inline(never)]
    fn push_opt_cloned(&mut self, value: Option<&Value>, pc: usize) -> EvalResult<()> {
        match value {
            Some(v) => self.push_some_cloned(v, pc),
            None => self.push_leaf(Value::None, pc),
        }
    }

    #[inline(never)]
    fn check_and_spend_text(&mut self, len: usize, pc: usize) -> EvalResult<Measure> {
        let measure = Measure::text(len);
        if !measure.admitted_with(self.budget.max_value_size()) {
            return self.fail(pc, TripKind::ValueLimit);
        }
        self.spend(measure.size, pc)?;
        Ok(measure)
    }

    #[inline(never)]
    fn pop_record(&mut self, pc: usize, floor: usize) -> EvalResult<(Vec<Value>, Measure)> {
        let entry = self.pop(pc, floor)?;
        let mut value = entry.value;
        let Value::Record(_) = value else {
            return self.fail_wrong(pc, "record", &value);
        };
        Ok((take_items(&mut value).unwrap_or_default(), entry.measure))
    }

    /// Run `lo..hi` (the body, or one pass of a region) until it ends.
    /// Recursion happens only for regions and is bounded by `MAX_NESTING`.
    fn block(&mut self, lo: usize, hi: usize, nesting: u32) -> EvalResult<Entry> {
        let floor = self.stack.len();
        let mut pc = lo;
        loop {
            if pc >= hi {
                return self.fail(pc, TripKind::BadEnd);
            }
            self.spend(1, pc)?;
            let Some(&instr) = self.body.get(pc) else {
                return self.fail(pc, TripKind::BadJump);
            };
            match self.exec(instr, pc, hi, nesting, floor)? {
                Flow::Next => pc = pc.saturating_add(1),
                Flow::Goto(target) => pc = target,
                Flow::Done(entry) => {
                    while self.stack.len() > floor {
                        self.pop(pc, floor)?;
                    }
                    return Ok(entry);
                }
            }
        }
    }

    /// A read of a resource as what is known holds it: open if it is open,
    /// and changed when it last changed.
    fn saw(&mut self, entry: &ResourceKnown) {
        self.seen.open |= entry.state == ResourceState::Open;
        self.seen.row(entry.changed);
    }

    /// Count `size` more units held at once.
    #[inline(never)]
    fn charge(&mut self, size: u32, pc: usize) -> EvalResult<()> {
        let live = self.live.saturating_add(size);
        if live > MAX_EVAL_SIZE {
            return self.fail(pc, TripKind::MemoryLimit);
        }
        self.live = live;
        Ok(())
    }

    fn release(&mut self, size: u32) {
        self.live = self.live.saturating_sub(size);
    }

    /// Push an unmarked value with its measure, after the one size rule
    /// admits it.
    fn push(&mut self, value: Value, measure: Measure, pc: usize) -> EvalResult<()> {
        self.push_marked(value, measure, None, pc)
    }

    #[inline(never)]
    fn push_marked(&mut self, value: Value, measure: Measure, mark: Option<Mark>, pc: usize) -> EvalResult<()> {
        if !measure.admitted_with(self.budget.max_value_size()) {
            return self.fail(pc, TripKind::ValueLimit);
        }
        if self.stack.len() >= MAX_STACK {
            return self.fail(pc, TripKind::StackOverflow);
        }
        self.charge(measure.size, pc)?;
        self.stack.push(Entry { value, measure, mark });
        Ok(())
    }

    /// The `now` a comparison's horizon counts from. A body with no world
    /// holds no marked value, so it never needs one.
    fn now(&self) -> Moment {
        self.reads.world.map_or(Moment(0), |world| world.env.now)
    }

    #[inline(never)]
    fn push_leaf(&mut self, value: Value, pc: usize) -> EvalResult<()> {
        self.push(value, Measure::LEAF, pc)
    }

    /// What a read is now, from its facts and its arguments as the pass
    /// worked them out. Comparing the arguments with the answer's and the
    /// failure's walks them twice, and is charged.
    #[inline(never)]
    fn status(&mut self, reads: &Reads<'_>, read: ReadId, pc: usize) -> EvalResult<ReadStatus> {
        let (record, asking) = match asked_of(reads, read) {
            Ok(v) => v,
            Err(kind) => return self.fail(pc, kind),
        };
        let size = asking.map_or(0, |(_, measure)| measure.size);
        self.spend(size.saturating_mul(2), pc)?;
        // What it is turns on its arguments, so what they read of what is
        // known is read too, their openness with it.
        if let Some(seen) = reads.asking_seen.get(read.index()) {
            self.seen = self.seen.join(*seen);
        }
        Ok(record.status(asking.map(|(value, _)| value)))
    }

    /// Push a copy of a value read from state, a parameter, a local or a
    /// constant. Copying costs work in proportion to its size.
    #[inline(never)]
    fn push_copy(&mut self, value: &Value, known: Option<Measure>, pc: usize) -> EvalResult<()> {
        let measure = match known {
            Some(measure) => measure,
            None => match value.measure_with(self.budget.max_value_size()) {
                Some(measure) => measure,
                None => return self.fail(pc, TripKind::ValueLimit),
            },
        };
        self.spend(measure.size, pc)?;
        self.push(value.clone(), measure, pc)
    }

    /// Push a value taken out of one being taken apart, measuring it.
    #[inline(never)]
    fn push_part(&mut self, value: Value, pc: usize) -> EvalResult<()> {
        let Some(measure) = value.measure_with(self.budget.max_value_size()) else {
            return self.fail(pc, TripKind::ValueLimit);
        };
        self.spend(measure.size, pc)?;
        self.push(value, measure, pc)
    }

    #[inline(never)]
    fn pop(&mut self, pc: usize, floor: usize) -> EvalResult<Entry> {
        if self.stack.len() <= floor {
            return self.fail(pc, TripKind::StackUnderflow);
        }
        let Some(entry) = self.stack.pop() else {
            return self.fail(pc, TripKind::StackUnderflow);
        };
        self.release(entry.measure.size);
        Ok(entry)
    }

    #[inline(never)]
    fn pop_value(&mut self, pc: usize, floor: usize) -> EvalResult<Value> {
        Ok(self.pop(pc, floor)?.value)
    }

    #[inline(never)]
    fn pop_many(&mut self, count: usize, pc: usize, floor: usize) -> EvalResult<Vec<Entry>> {
        let available = self.stack.len().saturating_sub(floor);
        if count > available {
            return self.fail(pc, TripKind::StackUnderflow);
        }
        let Some(from) = self.stack.len().checked_sub(count) else {
            return self.fail(pc, TripKind::StackUnderflow);
        };
        let entries = self.stack.split_off(from);
        for entry in &entries {
            self.release(entry.measure.size);
        }
        Ok(entries)
    }

    fn target(&mut self, target: u32, pc: usize, hi: usize) -> EvalResult<usize> {
        let target = target as usize;
        if target <= pc || target >= hi {
            return self.fail(pc, TripKind::BadJump);
        }
        Ok(target)
    }

    #[inline(never)]
    fn read(
        &mut self,
        values: &[Value],
        measures: &[Measure],
        index: usize,
        table: &'static str,
        pc: usize,
    ) -> EvalResult<()> {
        let Some(value) = values.get(index) else {
            return self.fail_bad_index(pc, table);
        };
        self.push_copy(value, measures.get(index).copied(), pc)
    }

    /// A binary operation: the value, then what `marks` says of its marks.
    #[inline(never)]
    fn binary(
        &mut self,
        pc: usize,
        floor: usize,
        time: TimeOp,
        op: fn(Value, Value) -> Result<Value, TripKind>,
    ) -> EvalResult<()> {
        let b = self.pop(pc, floor)?;
        let a = self.pop(pc, floor)?;
        // What `marks` says is worked out before the operands are taken, and
        // its trip comes after the operation's own.
        let mark = marks(time, (&a.value, a.mark), (&b.value, b.mark));
        let value = match op(a.value, b.value) {
            Ok(v) => v,
            Err(kind) => return self.fail(pc, kind),
        };
        let mark = match mark {
            Ok(m) => m,
            Err(kind) => return self.fail(pc, kind),
        };
        // The value is plain arithmetic's; its mark says what that is at
        // every `now`.
        self.push_marked(value, Measure::LEAF, mark, pc)
    }

    /// A comparison: an unmarked boolean, and when one operand is marked the
    /// moment its answer changes, kept in the horizon.
    #[inline(never)]
    fn compare(&mut self, pc: usize, floor: usize, cmp: Cmp) -> EvalResult<()> {
        let b = self.pop(pc, floor)?;
        let a = self.pop(pc, floor)?;
        // Comparing walks both.
        self.spend(a.measure.size.saturating_add(b.measure.size), pc)?;
        let answer = match cmp {
            Cmp::Eq => a.value == b.value,
            Cmp::Ne => a.value != b.value,
            Cmp::Lt | Cmp::Le | Cmp::Gt | Cmp::Ge => {
                let ord = match arith::compare(&a.value, &b.value) {
                    Ok(o) => o,
                    Err(kind) => return self.fail(pc, kind),
                };
                match cmp {
                    Cmp::Lt => ord.is_lt(),
                    Cmp::Le => ord.is_le(),
                    Cmp::Gt => ord.is_gt(),
                    Cmp::Ge => ord.is_ge(),
                    Cmp::Eq | Cmp::Ne => false,
                }
            }
        };
        if let Err(kind) = marks(TimeOp::Compare, (&a.value, a.mark), (&b.value, b.mark)) {
            return self.fail(pc, kind);
        }
        let flips = flip_of(cmp, self.now(), (&a.value, a.mark), (&b.value, b.mark));
        self.horizon = earliest(self.horizon, flips);
        self.push_leaf(Value::Bool(answer), pc)
    }

    fn exec(&mut self, instr: Instr, pc: usize, hi: usize, nesting: u32, floor: usize) -> EvalResult<Flow> {
        let reads = self.reads;
        match instr {
            Instr::Number(n) => {
                let Some(n) = Number::new(n) else {
                    return self.fail(pc, TripKind::NotFinite);
                };
                self.push_leaf(Value::Number(n), pc)?;
            }
            Instr::Bool(b) => self.push_leaf(Value::Bool(b), pc)?,
            Instr::Text(id) => {
                let Some(text) = self.t.string(id) else {
                    return self.fail_bad_index(pc, "strings");
                };
                let measure = self.check_and_spend_text(text.len(), pc)?;
                self.push(Value::Text(text.to_owned()), measure, pc)?;
            }
            Instr::None => self.push_leaf(Value::None, pc)?,
            Instr::Duration(ms) => self.push_leaf(Value::Duration(ms), pc)?,
            Instr::Moment(ms) => self.push_leaf(Value::Moment(ms), pc)?,
            Instr::Const(id) => {
                let Some(value) = self.t.data.get(id.index()) else {
                    return self.fail_bad_index(pc, "data");
                };
                self.push_copy(value, None, pc)?;
            }
            Instr::Some => {
                let entry = self.pop(pc, floor)?;
                let measure = Measure::holding([entry.measure]);
                self.push_marked(Value::some(entry.value), measure, entry.mark, pc)?;
            }
            Instr::Record(count) | Instr::List(count) => {
                let entries = self.pop_many(count as usize, pc, floor)?;
                let measure = Measure::holding(entries.iter().map(|entry| entry.measure));
                let items = entries.into_iter().map(|entry| entry.value).collect();
                let value = if matches!(instr, Instr::Record(_)) {
                    Value::Record(items)
                } else {
                    Value::List(items)
                };
                self.push(value, measure, pc)?;
            }
            Instr::Slot(slot) => self.read(reads.slots, reads.slot_measures, slot.index(), "slots", pc)?,
            Instr::Derive(derive) => {
                let seen = match derive_of(reads, derive) {
                    Ok(v) => v,
                    Err(kind) => return self.fail(pc, kind),
                };
                self.read(reads.derives, reads.derive_measures, derive.index(), "derives", pc)?;
                // A derive's value keeps its mark, and what it read of what
                // is known is read too.
                if let Some(mark) = reads.derive_marks.get(derive.index()).copied().flatten() {
                    if let Some(top) = self.stack.last_mut() {
                        top.mark = Some(mark);
                    }
                }
                if let Some(seen) = seen {
                    self.seen = self.seen.join(*seen);
                }
            }
            Instr::Mutation(mutation) => {
                let rec = match mutation_of(reads, mutation) {
                    Ok(r) => r,
                    Err(kind) => return self.fail(pc, kind),
                };
                self.push_opt_cloned(rec.value.as_ref(), pc)?;
            }
            Instr::MutationPending(mutation) => {
                let pending = match mutation_of(reads, mutation) {
                    Ok(r) => {
                        if reads.query_mask.clear_pending_mutation == Some(mutation) {
                            false
                        } else {
                            r.pending()
                        }
                    }
                    Err(kind) => return self.fail(pc, kind),
                };
                self.push_leaf(Value::Bool(pending), pc)?;
            }
            Instr::MutationFailed(mutation) => {
                let failed = match mutation_of(reads, mutation) {
                    Ok(r) => {
                        if reads.query_mask.clear_failed_mutation == Some(mutation) {
                            false
                        } else {
                            r.failure.is_some()
                        }
                    }
                    Err(kind) => return self.fail(pc, kind),
                };
                self.push_leaf(Value::Bool(failed), pc)?;
            }
            Instr::MutationFailure { mutation, ty } => {
                let rec = match mutation_of(reads, mutation) {
                    Ok(r) => r,
                    Err(kind) => return self.fail(pc, kind),
                };
                if reads.query_mask.clear_failed_mutation == Some(mutation) {
                    self.push_leaf(Value::None, pc)?;
                } else {
                    match &rec.failure {
                        Some(failure) => {
                            let Some(value) = failure.value(self.t, ty) else {
                                return self.fail_bad_index(pc, "types");
                            };
                            self.push_some_measured(value, pc)?;
                        }
                        None => self.push_leaf(Value::None, pc)?,
                    }
                }
            }
            Instr::ReadValue(read) => {
                let rec = match read_of(reads, read) {
                    Ok(r) => r,
                    Err(kind) => return self.fail(pc, kind),
                };
                self.push_opt_cloned(rec.value.as_ref(), pc)?;
            }
            Instr::ReadPending(read) => {
                let pending = if reads.query_mask.clear_pending_read == Some(read) {
                    let _ = self.status(reads, read, pc)?;
                    false
                } else {
                    self.status(reads, read, pc)?.pending
                };
                self.push_leaf(Value::Bool(pending), pc)?;
            }
            Instr::ReadFailed(read) => {
                let failed = if reads.query_mask.clear_failed_read == Some(read) {
                    let _ = self.status(reads, read, pc)?;
                    false
                } else {
                    self.status(reads, read, pc)?.failed
                };
                self.push_leaf(Value::Bool(failed), pc)?;
            }
            Instr::ReadCurrent(read) => {
                let current = self.status(reads, read, pc)?.current;
                self.push_leaf(Value::Bool(current), pc)?;
            }
            Instr::ReadFailure { read, ty } => {
                let failed = self.status(reads, read, pc)?.failed;
                let rec = match read_of(reads, read) {
                    Ok(r) => r,
                    Err(kind) => return self.fail(pc, kind),
                };
                if reads.query_mask.clear_failed_read == Some(read) {
                    self.push_leaf(Value::None, pc)?;
                } else {
                    match (failed, &rec.failure) {
                        (true, Some(failure)) => {
                            let Some(value) = failure.value(self.t, ty) else {
                                return self.fail_bad_index(pc, "types");
                            };
                            self.push_some_measured(value, pc)?;
                        }
                        _ => self.push_leaf(Value::None, pc)?,
                    }
                }
            }
            Instr::Param(index) => {
                self.read(reads.params, reads.param_measures, index as usize, "params", pc)?;
            }
            Instr::Own(index) => self.read(reads.own, &[], index as usize, "component_slots", pc)?,
            Instr::Prop(index) => self.read(reads.props, &[], index as usize, "props", pc)?,
            Instr::StoreOwn(index) => {
                let entry = self.pop(pc, floor)?;
                let Some(own) = self.own.as_deref_mut() else {
                    return self.fail(pc, TripKind::StoreNotAllowed);
                };
                let Some(mark) = own.stored.get_mut(index as usize) else {
                    return self.fail(pc, TripKind::NotOwnSlot(index));
                };
                if *mark {
                    return self.fail(pc, TripKind::NotOwnSlot(index));
                }
                *mark = true;
                let size = own.size.saturating_add(entry.measure.size);
                if size > MAX_STATE_SIZE {
                    return self.fail(pc, TripKind::StateLimit);
                }
                own.size = size;
                own.stores.push((index, entry.value, entry.measure));
            }
            Instr::CallProp(index) => {
                let entry = self.pop(pc, floor)?;
                if nesting > 0 {
                    return self.fail(pc, TripKind::RequestNotAllowed);
                }
                self.spend(1, pc)?;
                if self.own.as_deref().is_none_or(|own| own.call.is_some()) {
                    return self.fail(pc, TripKind::RequestNotAllowed);
                }
                let mut value = entry.value;
                let Value::Record(_) = value else {
                    return self.fail_wrong(pc, "record", &value);
                };
                let Some(own) = self.own.as_deref_mut() else {
                    return self.fail(pc, TripKind::RequestNotAllowed);
                };
                let size = own.size.saturating_add(entry.measure.size);
                if size > MAX_STATE_SIZE {
                    return self.fail(pc, TripKind::StateLimit);
                }
                own.size = size;
                let arguments = take_items(&mut value).unwrap_or_default();
                own.call = Some((index, arguments, entry.measure));
            }
            Instr::Fire { object, trigger } => {
                if nesting > 0 {
                    return self.fail(pc, TripKind::RequestNotAllowed);
                }
                self.spend(1, pc)?;
                let Some(own) = self.own.as_deref_mut() else {
                    return self.fail(pc, TripKind::RequestNotAllowed);
                };
                if own.fires.len() >= MAX_REQUESTS as usize {
                    return self.fail(pc, TripKind::RequestLimit);
                }
                own.fires.push((object, trigger));
            }
            Instr::Haptic { has_intensity } => {
                if nesting > 0 {
                    return self.fail(pc, TripKind::RequestNotAllowed);
                }
                self.spend(1, pc)?;
                let raw_intensity = if has_intensity {
                    let value = self.pop_value(pc, floor)?;
                    let Value::Number(n) = value else {
                        return self.fail_wrong(pc, "number", &value);
                    };
                    n.get()
                } else {
                    1.0
                };
                let preset_val = self.pop_value(pc, floor)?;
                let Value::Text(ref preset_name) = preset_val else {
                    return self.fail_wrong(pc, "text", &preset_val);
                };
                let target = if let Some(own) = self.own.as_deref_mut() {
                    &mut own.haptics
                } else if let Some(stores) = self.stores.as_deref_mut() {
                    if stores.action.is_none() {
                        return self.fail(pc, TripKind::RequestNotAllowed);
                    }
                    &mut stores.haptics
                } else {
                    return self.fail(pc, TripKind::RequestNotAllowed);
                };
                if raw_intensity.is_finite() && raw_intensity > 0.0 {
                    let intensity = (raw_intensity as f32).clamp(0.0, 1.0);
                    if intensity > 0.0
                        && let Some(preset) = HapticPreset::parse(&preset_name)
                        && target.len() < MAX_HAPTICS_PER_STEP
                    {
                        target.push((preset, intensity));
                    }
                }
            }
            Instr::Local(index) => {
                let (value, measure, mark) = match self.locals.get(index as usize) {
                    Some(Some((entry, _))) => (entry.value.clone(), entry.measure, entry.mark),
                    Some(None) => return self.fail(pc, TripKind::LocalUnset),
                    None => return self.fail_bad_index(pc, "locals"),
                };
                self.spend(measure.size, pc)?;
                self.push_marked(value, measure, mark, pc)?;
            }
            Instr::SetLocal(index) => {
                let entry = self.pop(pc, floor)?;
                self.set_local(index, entry, true, pc)?;
            }
            Instr::Field(index) => {
                let (items, _) = self.pop_record(pc, floor)?;
                let Some(field) = items.into_iter().nth(index as usize) else {
                    return self.fail_bad_index(pc, "fields");
                };
                self.push_part(field, pc)?;
            }
            Instr::Item => {
                let index = self.pop_value(pc, floor)?;
                let mut list = self.pop_value(pc, floor)?;
                let Value::List(_) = list else {
                    return self.fail_wrong(pc, "list", &list);
                };
                let Value::Number(n) = index else {
                    return self.fail_wrong(pc, "number", &index);
                };
                let items = take_items(&mut list).unwrap_or_default();
                match position(n, items.len()).and_then(|i| items.into_iter().nth(i)) {
                    Some(item) => self.push_some_measured(item, pc)?,
                    None => self.push_leaf(Value::None, pc)?,
                }
            }
            // Judging walks the value once, and each field it holds looks
            // through the rules: as a comparison walks what it compares,
            // charged by the value's size, once more for each rule.
            Instr::Valid(shape) => {
                let entry = self.pop(pc, floor)?;
                let rules = u32::try_from(self.t.rules.len()).unwrap_or(u32::MAX);
                self.spend(entry.measure.size.saturating_mul(rules.saturating_add(1)), pc)?;
                let passes = primer_plan::rules::passes(self.t, shape, &entry.value);
                self.push_leaf(Value::Bool(passes), pc)?;
            }
            Instr::Problem(field) => {
                let entry = self.pop(pc, floor)?;
                let rules = u32::try_from(self.t.rules.len()).unwrap_or(u32::MAX);
                self.spend(entry.measure.size.saturating_add(rules), pc)?;
                match primer_plan::rules::broken(self.t, field, &entry.value) {
                    Some(broken) => {
                        let text = Measure::text(broken.word().len());
                        self.push(Value::some(Value::Text(broken.word().to_owned())), Measure::holding([text]), pc)?;
                    }
                    None => self.push_leaf(Value::None, pc)?,
                }
            }
            Instr::Add => self.binary(pc, floor, TimeOp::Add, arith::add)?,
            Instr::Subtract => self.binary(pc, floor, TimeOp::Subtract, arith::subtract)?,
            Instr::Multiply => self.binary(pc, floor, TimeOp::Other, arith::multiply)?,
            Instr::Divide => self.binary(pc, floor, TimeOp::Other, arith::divide_values)?,
            Instr::Remainder => self.binary(pc, floor, TimeOp::Other, arith::remainder_values)?,
            Instr::Negate => {
                let entry = self.pop(pc, floor)?;
                let value = match arith::negate(entry.value) {
                    Ok(v) => v,
                    Err(kind) => return self.fail(pc, kind),
                };
                if let Err(kind) = marks(TimeOp::Other, (&Value::None, entry.mark), (&Value::None, None)) {
                    return self.fail(pc, kind);
                }
                self.push_leaf(value, pc)?;
            }
            Instr::Equal => self.compare(pc, floor, Cmp::Eq)?,
            Instr::NotEqual => self.compare(pc, floor, Cmp::Ne)?,
            Instr::Less => self.compare(pc, floor, Cmp::Lt)?,
            Instr::LessOrEqual => self.compare(pc, floor, Cmp::Le)?,
            Instr::Greater => self.compare(pc, floor, Cmp::Gt)?,
            Instr::GreaterOrEqual => self.compare(pc, floor, Cmp::Ge)?,
            Instr::Not => match self.pop_value(pc, floor)? {
                Value::Bool(b) => self.push_leaf(Value::Bool(!b), pc)?,
                other => return self.fail_wrong(pc, "boolean", &other),
            },
            Instr::Concat => {
                let mut b = self.pop_value(pc, floor)?;
                let mut a = self.pop_value(pc, floor)?;
                match (&mut a, &mut b) {
                    (Value::Text(left), Value::Text(right)) => {
                        let measure = self.check_and_spend_text(left.len().saturating_add(right.len()), pc)?;
                        let mut text = core::mem::take(left);
                        text.push_str(right);
                        self.push(Value::Text(text), measure, pc)?;
                    }
                    (Value::Text(_), other) | (other, _) => return self.fail_wrong(pc, "text", other),
                }
            }
            Instr::Jump(target) => return Ok(Flow::Goto(self.target(target, pc, hi)?)),
            Instr::JumpIfFalse(target) => {
                let target = self.target(target, pc, hi)?;
                match self.pop_value(pc, floor)? {
                    Value::Bool(false) => return Ok(Flow::Goto(target)),
                    Value::Bool(true) => {}
                    other => return self.fail_wrong(pc, "boolean", &other),
                }
            }
            Instr::JumpIfNone(_) | Instr::Unwrap => {
                let jump = match instr {
                    Instr::JumpIfNone(target) => Some(self.target(target, pc, hi)?),
                    _ => None,
                };
                let entry = self.pop(pc, floor)?;
                let mut value = entry.value;
                match (&value, jump) {
                    (Value::None, Some(target)) => return Ok(Flow::Goto(target)),
                    (Value::None, None) => return self.fail(pc, TripKind::UnwrapNone),
                    (Value::Some(_), _) => {
                        let inner = take_inner(&mut value).unwrap_or(Value::None);
                        self.push_marked(inner, entry.measure.inside(), entry.mark, pc)?;
                    }
                    (other, _) => return self.fail_wrong(pc, "optional", other),
                }
            }
            Instr::Return | Instr::EndRegion => {
                let region = nesting > 0;
                if matches!(instr, Instr::Return) == region {
                    return self.fail(pc, TripKind::BadEnd);
                }
                return Ok(Flow::Done(self.pop(pc, floor)?));
            }
            Instr::Map { item, len } => return self.region(false, item, len, pc, hi, nesting, floor),
            Instr::Filter { item, len } => return self.region(true, item, len, pc, hi, nesting, floor),
            Instr::Call(number) => {
                let Some(builtin) = Builtin::from_number(number) else {
                    return self.fail_bad_index(pc, "functions");
                };
                match builtin {
                    Builtin::ParseDigits => {
                        let width = self.pop_value(pc, floor)?;
                        let text = self.pop_value(pc, floor)?;
                        match (&text, &width) {
                            (Value::Text(s), Value::Number(w)) => {
                                self.spend(u32::try_from(s.len()).unwrap_or(u32::MAX), pc)?;
                                match parse_digits(s, w.get()) {
                                    Some(n) => self.push(
                                        Value::some(Value::Number(n)),
                                        Measure::holding([Measure::LEAF]),
                                        pc,
                                    )?,
                                    None => self.push_leaf(Value::None, pc)?,
                                }
                            }
                            (Value::Text(_), other) => return self.fail_wrong(pc, "number", other),
                            (other, _) => return self.fail_wrong(pc, "text", other),
                        }
                    }
                    Builtin::ParseInt => {
                        let text = self.pop_value(pc, floor)?;
                        match &text {
                            Value::Text(s) => {
                                self.spend(u32::try_from(s.len()).unwrap_or(u32::MAX), pc)?;
                                match parse_int(s) {
                                    Some(n) => self.push(
                                        Value::some(Value::Number(n)),
                                        Measure::holding([Measure::LEAF]),
                                        pc,
                                    )?,
                                    None => self.push_leaf(Value::None, pc)?,
                                }
                            }
                            other => return self.fail_wrong(pc, "text", other),
                        }
                    }
                    Builtin::ParseNumber => {
                        let text = self.pop_value(pc, floor)?;
                        match &text {
                            Value::Text(s) => {
                                self.spend(u32::try_from(s.len()).unwrap_or(u32::MAX), pc)?;
                                match parse_number(s) {
                                    Some(n) => self.push(
                                        Value::some(Value::Number(n)),
                                        Measure::holding([Measure::LEAF]),
                                        pc,
                                    )?,
                                    None => self.push_leaf(Value::None, pc)?,
                                }
                            }
                            other => return self.fail_wrong(pc, "text", other),
                        }
                    }
                    Builtin::Append => {
                        let val = self.pop(pc, floor)?;
                        let list = self.pop(pc, floor)?;
                        let mut list_val = list.value;
                        let Value::List(_) = list_val else {
                            return self.fail_wrong(pc, "list", &list_val);
                        };
                        let mut items = take_items(&mut list_val).unwrap_or_default();
                        let work = u32::try_from(items.len()).unwrap_or(u32::MAX).saturating_add(1);
                        self.spend(work, pc)?;
                        // Exact Measure::holding over existing items plus `val`:
                        // list.measure = { size: 1 + sum(item.size), depth: 1 + max(item.depth) (or 1 if empty) }.
                        let measure = Measure {
                            size: list.measure.size.saturating_add(val.measure.size),
                            depth: list.measure.depth.max(val.measure.depth.saturating_add(1)),
                        };
                        if !measure.admitted_with(self.budget.max_value_size()) {
                            return self.fail(pc, TripKind::ValueLimit);
                        }
                        items.push(val.value);
                        self.push(Value::List(items), measure, pc)?;
                    }
                    Builtin::Length | Builtin::Abs | Builtin::NumberText => {
                        let argument = self.pop_value(pc, floor)?;
                        match (builtin, &argument) {
                            (Builtin::Length, Value::List(items)) => {
                                self.push_leaf(Value::Number(Number::saturate(items.len() as f64)), pc)?;
                            }
                            (Builtin::Abs, Value::Number(n)) => {
                                self.push_leaf(Value::Number(Number::saturate(n.get().abs())), pc)?;
                            }
                            // The number's text, made by the one rule and measured
                            // and paid for as `Concat`'s text is. The longest a
                            // number makes is a few hundred bytes.
                            (Builtin::NumberText, Value::Number(n)) => {
                                let text = n.text();
                                let measure = self.check_and_spend_text(text.len(), pc)?;
                                self.push(Value::Text(text), measure, pc)?;
                            }
                            (Builtin::Length, other) => return self.fail_wrong(pc, "list", other),
                            (Builtin::Abs | Builtin::NumberText, other) => return self.fail_wrong(pc, "number", other),
                            _ => unreachable!(),
                        }
                    }
                }
            }
            Instr::StoreSlot(slot) => {
                let entry = self.pop(pc, floor)?;
                let t = self.t;
                let Some(held) = self.stores.as_deref_mut() else {
                    return self.fail(pc, TripKind::StoreNotAllowed);
                };
                let position = held.action.and_then(|action| t.write_position(action, slot));
                let Some(mark) = position.and_then(|position| held.stored.get_mut(position)) else {
                    return self.fail(pc, TripKind::NotInWrites(slot));
                };
                // Caught when it happens, so the held list never grows past
                // the number of declared writes.
                if *mark {
                    return self.fail(pc, TripKind::StoredTwice(slot));
                }
                *mark = true;
                let size = held.size.saturating_add(entry.measure.size);
                if size > MAX_STATE_SIZE {
                    return self.fail(pc, TripKind::StateLimit);
                }
                held.size = size;
                held.stores.push(Held {
                    at: u32::try_from(pc).unwrap_or(u32::MAX),
                    slot,
                    value: entry.value,
                    measure: entry.measure,
                });
            }
            Instr::Go { route, replace } => {
                if route.index() >= self.t.routes.len() {
                    return self.fail_bad_index(pc, "routes");
                }
                self.request(Request::Go { route, replace }, 0, nesting, pc)?;
            }
            Instr::Back => self.request(Request::Back, 0, nesting, pc)?,
            Instr::Router(op) => self.router(op, pc, floor)?,
            Instr::Exit => self.request(Request::Exit, 0, nesting, pc)?,
            Instr::Answer => {
                let entry = self.pop(pc, floor)?;
                self.request(Request::Answer { value: entry.value }, entry.measure.size, nesting, pc)?;
            }
            Instr::Dismiss => {
                let entry = self.pop(pc, floor)?;
                let mut value = entry.value;
                let reason = match &mut value {
                    Value::None => None,
                    Value::Some(inner) => match &mut **inner {
                        Value::Text(text) => Some(core::mem::take(text)),
                        other => return self.fail_wrong(pc, "text", other),
                    },
                    other => return self.fail_wrong(pc, "optional", other),
                };
                self.request(Request::Dismiss { reason }, entry.measure.size, nesting, pc)?;
            }
            Instr::Send(send) => {
                let (fields, measure) = self.pop_record(pc, floor)?;
                if send.index() >= self.t.externs.len() {
                    return self.fail_bad_index(pc, "externs");
                }
                self.request(Request::Send { send, fields }, measure.size, nesting, pc)?;
            }
            Instr::SendInto { ext, mutation } => {
                let (arguments, measure) = self.pop_record(pc, floor)?;
                if ext.index() >= self.t.externs.len() {
                    return self.fail_bad_index(pc, "externs");
                }
                if mutation.index() >= self.t.mutations.len() {
                    return self.fail_bad_index(pc, "mutations");
                }
                let request = Request::SendInto {
                    ext,
                    mutation,
                    arguments,
                };
                self.request(request, measure.size, nesting, pc)?;
            }
            Instr::ClearMutation(mutation) => {
                if mutation.index() >= self.t.mutations.len() {
                    return self.fail_bad_index(pc, "mutations");
                }
                self.request(Request::Clear { mutation }, 0, nesting, pc)?;
            }
            Instr::Refresh(read) => {
                if read.index() >= self.t.reads.len() {
                    return self.fail_bad_index(pc, "reads");
                }
                self.request(Request::Refresh { read }, 0, nesting, pc)?;
            }
            Instr::Env(field) => {
                let Some((environment, place)) = reads.environment else {
                    return self.fail(pc, TripKind::KnownNotAllowed);
                };
                let value = environment.read(place, field);
                self.push_part(value, pc)?;
            }
            Instr::Now => {
                let Some(world) = reads.world else {
                    return self.fail(pc, TripKind::KnownNotAllowed);
                };
                let now = world.env.now;
                self.push_marked(Value::Moment(now.0), Measure::LEAF, Some(Mark::NOW), pc)?;
            }
            Instr::AppOpen | Instr::Clear => {
                let Some(world) = reads.world else {
                    return self.fail(pc, TripKind::KnownNotAllowed);
                };
                let known = world.env.known;
                let fact = if matches!(instr, Instr::AppOpen) { &known.here } else { &known.clear };
                self.seen.row(fact.changed);
                self.push_copy(&fact.value, None, pc)?;
            }
            Instr::Resource(resource) => {
                let Some(world) = reads.world else {
                    return self.fail(pc, TripKind::KnownNotAllowed);
                };
                let Some(entry) = world.env.known.resources.get(resource.index()) else {
                    return self.fail_bad_index(pc, "resources");
                };
                self.saw(entry);
                match &entry.state {
                    ResourceState::Ready(value) => self.push_some_cloned(value, pc)?,
                    ResourceState::Loading | ResourceState::Failed | ResourceState::Open => self.push_leaf(Value::None, pc)?,
                }
            }
            Instr::ResourceState { resource, ty } => {
                let Some(world) = reads.world else {
                    return self.fail(pc, TripKind::KnownNotAllowed);
                };
                if !self.t.holds_exactly(ty, &primer_plan::RESOURCE_STATES) {
                    return self.fail_bad_index(pc, "types");
                }
                let Some(entry) = world.env.known.resources.get(resource.index()) else {
                    return self.fail_bad_index(pc, "resources");
                };
                self.saw(entry);
                let word = entry.state.word();
                let measure = Measure::text(word.len());
                self.spend(measure.size, pc)?;
                self.push(Value::text(word), measure, pc)?;
            }
            Instr::Fact(fact) => {
                let Some(world) = reads.world else {
                    return self.fail(pc, TripKind::KnownNotAllowed);
                };
                let Some(entry) = world.env.known.facts.get(fact.index()) else {
                    return self.fail_bad_index(pc, "facts");
                };
                self.seen.row(entry.changed);
                self.push_copy(&entry.value, None, pc)?;
            }
            Instr::Since => {
                let Some(world) = reads.world else {
                    return self.fail(pc, TripKind::KnownNotAllowed);
                };
                let now = world.env.now;
                let entry = self.pop(pc, floor)?;
                if let Err(kind) = marks(TimeOp::Other, (&Value::None, entry.mark), (&Value::None, None)) {
                    return self.fail(pc, kind);
                }
                match entry.value {
                    Value::Moment(moment) => {
                        let since = Value::Duration(now.0.saturating_sub(moment));
                        self.push_marked(since, Measure::LEAF, Some(Mark::since(moment)), pc)?;
                    }
                    ref other => return self.fail_wrong(pc, "moment", other),
                }
            }
            Instr::SinceFact(of) => {
                let Some(world) = reads.world else {
                    return self.fail(pc, TripKind::KnownNotAllowed);
                };
                // A fact of what is known is a row read. A derive's stamp is
                // not, but what that derive read of what is known is read
                // too, its openness with it, as a read of its value reads it.
                let (became_true, changed) = match of {
                    FactRef::AppOpen => (world.env.known.here.became_true, world.env.known.here.changed),
                    FactRef::Clear => (world.env.known.clear.became_true, world.env.known.clear.changed),
                    FactRef::Host(fact) => {
                        let Some(known) = world.env.known.facts.get(fact.index()) else {
                            return self.fail_bad_index(pc, "facts");
                        };
                        (known.became_true, known.changed)
                    }
                    FactRef::Derive(derive) => {
                        let seen = match derive_of(reads, derive) {
                            Ok(v) => v,
                            Err(kind) => return self.fail(pc, kind),
                        };
                        let Some(&stamp) = world.stamps.get(derive.index()) else {
                            return self.fail_bad_index(pc, "derives");
                        };
                        if let Some(seen) = seen {
                            self.seen = self.seen.join(*seen);
                        }
                        (stamp, None)
                    }
                };
                self.seen.row(changed);
                match became_true {
                    None => self.push_marked(Value::None, Measure::LEAF, Some(Mark::NOW), pc)?,
                    Some(moment) => {
                        let since = Value::Duration(world.env.now.0.saturating_sub(moment.0));
                        let mark = Some(Mark::since(moment.0));
                        self.push_marked(Value::some(since), Measure::holding([Measure::LEAF]), mark, pc)?;
                    }
                }
            }
        }
        Ok(Flow::Next)
    }

    /// Hold a request. Only an action's body may make one, outside any
    /// region; applying it later is one or two effects, paid for here.
    /// One of the router's functions (`router.rs`): it pops its router,
    /// place or entry and pushes what it gives. Each walks what it pops,
    /// charged by its size: `go`'s walk down the stack and every copy of
    /// the entries included.
    #[inline(never)]
    fn router(&mut self, op: RouterOp, pc: usize, floor: usize) -> EvalResult<()> {
        let value = match op {
            RouterOp::New => router::empty(),
            RouterOp::Path { route, count } => {
                let params = self.pop_many(count as usize, pc, floor)?;
                let size = params.iter().fold(0_u32, |size, entry| size.saturating_add(entry.measure.size));
                self.spend(size, pc)?;
                match router::path(self.t, route, params.into_iter().map(|entry| entry.value).collect()) {
                    Ok(v) => v,
                    Err(kind) => return self.fail(pc, kind),
                }
            }
            RouterOp::Push | RouterOp::Replace | RouterOp::Go => {
                let place = self.pop(pc, floor)?;
                let stack = self.pop(pc, floor)?;
                self.spend(stack.measure.size.saturating_add(place.measure.size), pc)?;
                match router::change(op, stack.value, Some(&place.value)) {
                    Ok(v) => v,
                    Err(kind) => return self.fail(pc, kind),
                }
            }
            RouterOp::Open => {
                let place = self.pop(pc, floor)?;
                let stack = self.pop(pc, floor)?;
                self.spend(stack.measure.size.saturating_add(place.measure.size), pc)?;
                let chain = match router::chain(self.t, &place.value) {
                    Ok(c) => c,
                    Err(kind) => return self.fail(pc, kind),
                };
                self.spend(u32::try_from(chain.len()).unwrap_or(u32::MAX), pc)?;
                let (shared, measure) = match router::open_measure(&stack.value, &place.value, &chain, self.budget.max_value_size()) {
                    Ok(v) => v,
                    Err(kind) => return self.fail(pc, kind),
                };
                self.spend(measure.size, pc)?;
                let opened = match router::open(stack.value, &place.value, chain, shared) {
                    Ok(v) => v,
                    Err(kind) => return self.fail(pc, kind),
                };
                return self.push(opened, measure, pc);
            }
            RouterOp::Back | RouterOp::Empty => {
                let stack = self.pop(pc, floor)?;
                self.spend(stack.measure.size, pc)?;
                match router::change(op, stack.value, None) {
                    Ok(v) => v,
                    Err(kind) => return self.fail(pc, kind),
                }
            }
            RouterOp::Top | RouterOp::Depth => {
                let stack = self.pop(pc, floor)?;
                self.spend(stack.measure.size, pc)?;
                let res = match op {
                    RouterOp::Top => router::top(&stack.value),
                    _ => router::depth(&stack.value),
                };
                match res {
                    Ok(v) => v,
                    Err(kind) => return self.fail(pc, kind),
                }
            }
            RouterOp::EntryId | RouterOp::EntryRoute | RouterOp::EntryParam(_) => {
                let entry = self.pop(pc, floor)?;
                self.spend(entry.measure.size, pc)?;
                match router::read(self.t, op, &entry.value) {
                    Ok(v) => v,
                    Err(kind) => return self.fail(pc, kind),
                }
            }
            RouterOp::EntryPresented => {
                let entry = self.pop(pc, floor)?;
                self.spend(entry.measure.size, pc)?;
                match router::entry_presented(&entry.value, self.reads.settled_presentations) {
                    Ok(v) => v,
                    Err(kind) => return self.fail(pc, kind),
                }
            }
            // Charged by the bytes it reads: the entry, its query among
            // them, and the name, each once. Decoding reads the query once
            // more and the name once more for each value compared.
            RouterOp::Query(name) => {
                let entry = self.pop(pc, floor)?;
                let name = self.t.string(name).map_or(0, str::len);
                let read = u32::try_from(name).unwrap_or(u32::MAX).saturating_mul(2);
                self.spend(entry.measure.size.saturating_mul(2).saturating_add(read), pc)?;
                match router::read(self.t, op, &entry.value) {
                    Ok(v) => v,
                    Err(kind) => return self.fail(pc, kind),
                }
            }
        };
        self.push_part(value, pc)
    }

    #[inline(never)]
    fn request(&mut self, request: Request, carried: u32, nesting: u32, pc: usize) -> EvalResult<()> {
        if nesting > 0 {
            return self.fail(pc, TripKind::RequestNotAllowed);
        }
        self.spend(1, pc)?;
        let Some(held) = self.stores.as_deref_mut() else {
            return self.fail(pc, TripKind::RequestNotAllowed);
        };
        if let Err(kind) = held.request(request, carried) {
            return self.fail(pc, kind);
        }
        Ok(())
    }

    /// Put a value in a local, releasing what it held. `charged` is whether
    /// the value counts against `live` on its own.
    #[inline(never)]
    fn set_local(&mut self, index: u16, entry: Entry, charged: bool, pc: usize) -> EvalResult<()> {
        let cost = if charged { entry.measure.size } else { 0 };
        let previous = match self.locals.get_mut(index as usize) {
            Some(local) => local.take().map_or(0, |(_, cost)| cost),
            None => return self.fail_bad_index(pc, "locals"),
        };
        self.release(previous);
        self.charge(cost, pc)?;
        if let Some(local) = self.locals.get_mut(index as usize) {
            *local = Some((entry, cost));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn region(
        &mut self,
        filter: bool,
        item: u16,
        len: u32,
        pc: usize,
        hi: usize,
        nesting: u32,
        floor: usize,
    ) -> EvalResult<Flow> {
        let Some(lo) = pc.checked_add(1) else {
            return self.fail(pc, TripKind::BadRegion);
        };
        let Some(end) = lo.checked_add(len as usize).filter(|end| len > 0 && *end < hi) else {
            return self.fail(pc, TripKind::BadRegion);
        };
        let inner = nesting.saturating_add(1);
        if inner > MAX_NESTING {
            return self.fail(pc, TripKind::NestingLimit);
        }
        if item as usize >= self.locals.len() {
            return self.fail_bad_index(pc, "locals");
        }
        let source = self.pop(pc, floor)?;
        let mut list = source.value;
        let Value::List(_) = list else {
            return self.fail_wrong(pc, "list", &list);
        };
        // The list being read stays charged while the region runs, and so
        // do the values it has made so far.
        self.charge(source.measure.size, pc)?;
        let items = take_items(&mut list).unwrap_or_default();
        let mut out = Vec::new();
        // The measure of the list being made, kept as `Measure::holding`
        // would give it.
        let mut size: u32 = 1;
        let mut depth: u32 = 0;
        let mut held: u32 = 0;
        let mut result: EvalResult<()> = Ok(());
        for value in items {
            match self.pass(filter, item, value, lo, end, inner, pc) {
                Ok(None) => {}
                Ok(Some(entry)) => {
                    size = size.saturating_add(entry.measure.size);
                    depth = depth.max(entry.measure.depth);
                    let made = Measure {
                        size,
                        depth: depth.saturating_add(1),
                    };
                    if !made.admitted_with(self.budget.max_value_size()) {
                        result = self.fail(pc, TripKind::ValueLimit);
                        break;
                    }
                    if self.charge(entry.measure.size, pc).is_err() {
                        result = Err(());
                        break;
                    }
                    held = held.saturating_add(entry.measure.size);
                    out.push(entry.value);
                }
                Err(()) => {
                    result = Err(());
                    break;
                }
            }
        }
        // The item belongs to the region: it is gone once the region ends.
        if let Some(local) = self.locals.get_mut(item as usize) {
            let cost = local.take().map_or(0, |(_, cost)| cost);
            self.release(cost);
        }
        self.release(held);
        self.release(source.measure.size);
        result?;
        let measure = Measure {
            size,
            depth: depth.saturating_add(1),
        };
        self.push(Value::List(out), measure, pc)?;
        Ok(Flow::Goto(end))
    }

    /// One pass of a region over one item: what it adds to the list being
    /// made, if anything.
    #[allow(clippy::too_many_arguments)]
    fn pass(
        &mut self,
        filter: bool,
        item: u16,
        value: Value,
        lo: usize,
        end: usize,
        inner: u32,
        pc: usize,
    ) -> EvalResult<Option<Entry>> {
        let Some(measure) = value.measure_with(self.budget.max_value_size()) else {
            return self.fail(pc, TripKind::ValueLimit);
        };
        self.spend(measure.size, pc)?;
        let kept = filter.then(|| value.clone());
        self.set_local(
            item,
            Entry {
                value,
                measure,
                mark: None,
            },
            false,
            pc,
        )?;
        let entry = self.block(lo, end, inner)?;
        match kept {
            None => Ok(Some(entry)),
            Some(kept) => match entry.value {
                Value::Bool(true) => Ok(Some(Entry {
                    value: kept,
                    measure,
                    mark: None,
                })),
                Value::Bool(false) => Ok(None),
                ref other => self.fail_wrong(pc, "boolean", other),
            },
        }
    }
}

/// `parse_digits(text, width) -> option<number>`: exact `width` (integer in
/// `1..=15`) ASCII digits parsed as a non-negative integer.
pub fn parse_digits(text: &str, width: f64) -> Option<Number> {
    if !width.is_finite() || !(1.0..=15.0).contains(&width) || width.fract() != 0.0 {
        return None;
    }
    let w = width as usize;
    if text.len() != w || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut acc: u64 = 0;
    for b in text.bytes() {
        acc = acc * 10 + u64::from(b - b'0');
    }
    Number::new(acc as f64)
}

/// `parse_int(text) -> option<number>`: optional leading `-` + 1+ ASCII digits
/// within IEEE-754 safe integer bounds (`-9007199254740991..=9007199254740991`),
/// normalizing `"-0"` to `0`.
pub fn parse_int(text: &str) -> Option<Number> {
    const MAX_SAFE_INT: u64 = 9_007_199_254_740_991;
    let (neg, rest) = match text.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, text),
    };
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut acc: u64 = 0;
    for b in rest.bytes() {
        acc = acc.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
        if acc > MAX_SAFE_INT {
            return None;
        }
    }
    let val = if acc == 0 {
        0.0
    } else if neg {
        -(acc as f64)
    } else {
        acc as f64
    };
    Number::new(val)
}

/// `parse_number(text) -> option<number>`: optional leading `-` + strict ASCII
/// decimal (`-?[0-9]+(\.[0-9]+)?`) parsed as finite IEEE-754 double,
/// normalizing `"-0"` / `"-0.0"` to `0`.
pub fn parse_number(text: &str) -> Option<Number> {
    let rest = text.strip_prefix('-').unwrap_or(text);
    match rest.split_once('.') {
        None => {
            if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
        }
        Some((int_part, frac_part)) => {
            if int_part.is_empty()
                || frac_part.is_empty()
                || !int_part.bytes().all(|b| b.is_ascii_digit())
                || !frac_part.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
        }
    }
    let parsed: f64 = text.parse().ok()?;
    if !parsed.is_finite() {
        return None;
    }
    let val = if parsed == 0.0 { 0.0 } else { parsed };
    Number::new(val)
}
