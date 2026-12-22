//! Faults: what the Experience cannot continue from. One list of codes, each
//! with the stable text that goes out on the fault event.

use primer_plan::{
    ActionId, ArgumentId, ArmPropId, BindingId, ComponentActionId, DeriveId, EventArgumentId, ExitId, HandedId, InputId,
    LoadError, OwnSlotId, ReadId, RegionId, RoutePropId, SlotId, StackPropId, TaskId,
};

use crate::eval::Trip;

/// The fixed list of fault codes. `record.full` is a record whose counter
/// has no room left for another step: it ends rather than hand out a number
/// past `MAX_COUNTER`.
///
/// Provisional names, all in this one place (build plan, section 7, "For the
/// parent thread" 5). The machine itself raises the first five; the engine
/// and deadline codes are named here so the list is whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FaultCode {
    PlanUnreadable,
    PlanNeeds,
    RecordMismatch,
    RecordFull,
    ActionCheck,
    EngineFailed,
    EngineDeadline,
    FirstFrameDeadline,
}

impl FaultCode {
    pub const ALL: [FaultCode; 8] = [
        FaultCode::PlanUnreadable,
        FaultCode::PlanNeeds,
        FaultCode::RecordMismatch,
        FaultCode::RecordFull,
        FaultCode::ActionCheck,
        FaultCode::EngineFailed,
        FaultCode::EngineDeadline,
        FaultCode::FirstFrameDeadline,
    ];

    /// The stable text form.
    pub fn as_str(self) -> &'static str {
        match self {
            FaultCode::PlanUnreadable => "plan.unreadable",
            FaultCode::PlanNeeds => "plan.needs",
            FaultCode::RecordMismatch => "record.mismatch",
            FaultCode::RecordFull => "record.full",
            FaultCode::ActionCheck => "action.check",
            FaultCode::EngineFailed => "engine.failed",
            FaultCode::EngineDeadline => "engine.deadline",
            FaultCode::FirstFrameDeadline => "first_frame.deadline",
        }
    }

    /// The code for a plan that did not load.
    pub fn for_load(error: &LoadError) -> FaultCode {
        match error {
            LoadError::Needs(_) => FaultCode::PlanNeeds,
            LoadError::Malformed(_) => FaultCode::PlanUnreadable,
        }
    }
}

/// The code body a trip happened in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    SlotStart(SlotId),
    Derive(DeriveId),
    Action(ActionId),
    /// A handler's argument, worked out before its action runs.
    Argument(ArgumentId),
    /// An exit condition, checked after an action.
    Exit(ExitId),
    /// A task's `when`.
    When(TaskId),
    /// A task's key.
    TaskKey(TaskId),
    /// A task's moment, for `after` a moment.
    TaskMoment(TaskId),
    /// A read's `when` or its arguments, worked out when the machine looks
    /// at the reads.
    Read(ReadId),
    /// The value a route gives a prop.
    Prop(RoutePropId),
    /// The value a row of the router's stack gives a prop.
    StackProp(StackPropId),
    /// A component's own slot's starting value.
    OwnStart(OwnSlotId),
    /// A component's own action.
    ComponentAction(ComponentActionId),
    /// A binding.
    Binding(BindingId),
    /// A region's subject, or a `for`'s key of one item.
    Subject(RegionId),
    Key(RegionId),
    /// The value an arm gives a prop.
    ArmProp(ArmPropId),
    /// A value an arm's action fill hands ahead.
    Handed(HandedId),
    /// An animator or script input.
    Input(InputId),
    /// An engine event's argument.
    EventArgument(EventArgumentId),
    /// The view as a whole: past `MAX_VIEW_SIZE`, or past the view's budget.
    View,
}

/// A fault: its code, and for a tripped check the body and the trip, kept
/// for diagnosis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub code: FaultCode,
    pub body: Option<Body>,
    pub trip: Option<Trip>,
}

impl Fault {
    #[cold]
    #[inline(never)]
    pub(crate) fn check(body: Body, trip: Trip) -> Fault {
        Fault {
            code: FaultCode::ActionCheck,
            body: Some(body),
            trip: Some(trip),
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn mismatch() -> Fault {
        Fault {
            code: FaultCode::RecordMismatch,
            body: None,
            trip: None,
        }
    }
}
