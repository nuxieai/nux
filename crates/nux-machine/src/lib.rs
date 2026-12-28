//! The Nux machine: runs a checked plan.
//!
//! It holds the evaluator over the plan's instructions, root state (slots
//! and derives), an action run as one transaction, the record, events,
//! effects, sends (told, and into mutations with their replies), what is
//! known, time, tasks, what is owed and handing the record over, a
//! record's copies and endings, and [`step`]; and
//! beside any record, one person's [`Counts`], [`begin`], which decides
//! whether a trigger starts a record, and [`goal`], which watches goal
//! windows (section 6); [`Tally`], what one host has counted of the
//! person's `track`s for the `count` facts it hands in; the view (`view`): components' own slots,
//! props and bindings, and the `scene` event and effect; and an opened
//! link's address, matched against the router's table ([`matched`],
//! [`takes`]) and handed to the root ([`navigate`]). Beside the step,
//! [`page`] says which native page an entry on the stack is in, and
//! [`swipe_would`] what a swipe a host lets a person make does.
//! See `specs/experience-machine.md` and `plans/nux-machine-build-plan.md`.
//!
//! The machine reads no clock, performs nothing and cannot panic: every
//! failed check is a [`Trip`], and a trip inside an action is a [`Fault`].
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

mod address;
mod arith;
mod begin;
mod counts;
mod effect;
mod eval;
mod event;
mod events;
mod fault;
mod known;
mod made;
mod move_version;
pub mod operation;
pub mod page;
mod record;
mod router;
mod state;
mod step;
mod swipe;
mod tally;
mod tasks;
mod time;
mod transaction;
mod view;

pub use address::{matched, navigate, readable, takes};
pub use begin::{
    Begun, Declined, Offered, Trigger, begin, begin_at_rest, begin_at_rest_with_gate,
    begin_on_platform, entry_facts_change, is_native_platform, rested, rested_with_gate,
};
pub use counts::{Counts, EntryCounts, Marks, noted, unstarted};
pub use effect::{
    CallId, CommandValue, DropExit, Effect, Ending, HapticPreset, Id, MAX_HAPTICS_PER_STEP, NoteId, NoteKind,
    ObjectRef, SentId, Write,
};
pub use eval::{QueryMask, Request, Trip, TripKind, TripSentence};
pub use event::{Event, EventKind, Failure, FailureCode, GivenValue, Heard, Instance, Key, Moment, ReadAnswer, Reply, Side, Step, WebReturnMode};
pub use events::{
    ASSIGNED, CUSTOMER_UPDATED, EXPERIMENTS, EXPOSED, HOLDOUT_VARIANT_ID, PlanExperiment, PlanExperimentVariant, Prop, SET, Tracked, UNSET,
    UNSET_CUSTOMER, UPDATE_CUSTOMER, assigned_read_for, customer_unset, customer_unset_names, customer_update, customer_written, exposed_name,
    moment_text, parse_moment_text, plan_experiments, prop_json, props_json, reserved, tracked_event,
};
pub use fault::{Body, Fault, FaultCode};
pub use known::{FactKnown, Known, KnownFact, KnownItem, ResourceKnown, ResourceState, holders_items, holders_own, news_of};
pub use move_version::{
    MoveOutcome, SetAsideEntry, SetAsideKind, adapt_known_item, adapt_known_item_with, adapt_saved_slots, adapt_sent,
    adapt_start_fields, can_move, move_record, move_record_unsettled, preview_move, remap_entry,
    remap_entry_unambiguous, remap_known, remap_known_with,
};
pub use operation::{
    OpValue, OperationFault, OperationHostCall, OperationMachine, OperationOutcome,
};
pub use record::{
    Cause, HeldExposure, OnStack, Owed, OwedEntry, OwedTask, Presented, Record, RecordId, Saved, Sent, Shown, Taken, WebRollbackSlot, WebSurfaceWait, admission_work, ends, load_plan,
    load_plan_with_limits, offers, reset_unsaved, take_ending,
};
pub use state::{Held, HeldAnswer, MutationRecord, Out, ReadRecord, ReadStatus, State, Waiting, constant_arguments, held_verdict, true_at_start, value_at_start};
pub use swipe::{Gesture, SwipeDoes, swipe_would};
pub use step::{
    DeadlineIs, Reach, Situation, Source, StepResult, Verdict, accepts, carried_taken,
    could_be_given, scene_reach, step, step_local_restore, step_observing_server_reads,
    step_with_gate, verdict, view_trips,
};
pub use made::{made_object_id, presentation_source_id};
pub use view::{
    CarryCurveKey, CarryDefKey, CarryDefs, CarryEasing, CarryTrack, CarryTrackKey, CarryValue, ComponentView, Environment, InstanceView, Left, LiveMotion, Nested, Place,
    RowItem, SilencedTransition, View, component_initial_slots_and_props, component_view, find_for_row, follow_component_view, for_region_rows, initial_view, initial_writes, nested_placement_props, nested_placement_props_compact, region_target_arm, route_prop_values, settle, settle_work, view_with_masked_queries,
};
pub use tally::{COUNT, Folded, FoldedAt, Item, PERSON, TRACK, Tally, Told, Track, count_of, plan_counts, raw_tracked_name, tracked_name};
pub use transaction::{Outcome, run_action};
pub use tasks::{TaskRecord, TaskState, next_due};

/// Optional per-plan capability filter enforced uniformly across at-rest
/// startup, in-experience task evaluation, owed delivery settlement, and
/// scene/action dispatch (used by test harnesses for `.test.pr` `provide`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilityGate {
    /// Whether each task (by `TaskId` index) may arm/evaluate under the active
    /// capability override. For `within` tasks missing only `ui`, `task_can_arm`
    /// is `true` while `task_can_run` is `false` so wall-clock timers still arm
    /// and owe delivery.
    pub task_can_arm: Vec<bool>,
    /// Whether each task (by `TaskId` index) has all capabilities satisfied to
    /// execute its action immediately.
    pub task_can_run: Vec<bool>,
    /// Whether each root action (by `ActionId` index) has all capabilities
    /// satisfied to execute.
    pub action_allowed: Vec<bool>,
}

impl CapabilityGate {
    #[inline]
    pub fn task_can_arm(&self, task: primer_plan::TaskId) -> bool {
        use primer_plan::RowId;
        self.task_can_arm.get(task.index()).copied().unwrap_or(true)
    }

    #[inline]
    pub fn task_can_run(&self, task: primer_plan::TaskId) -> bool {
        use primer_plan::RowId;
        self.task_can_run.get(task.index()).copied().unwrap_or(true)
    }

    #[inline]
    pub fn action_allowed(&self, action: primer_plan::ActionId) -> bool {
        use primer_plan::RowId;
        self.action_allowed.get(action.index()).copied().unwrap_or(true)
    }
}

#[cfg(test)]
mod tests;
