//! The plan as the Nux machine reads it: typed tables in memory, the
//! instruction list, a builder for tests, a loader that checks everything
//! before a plan is used, and a stable text dump.
//!
//! See `specs/experience-plan-format.md` for the tables and
//! `plans/nux-machine-build-plan.md` for what this crate holds in its first
//! slice. A plan is built in memory, or read from bytes into tables, and is
//! checked by [`Plan::load`], which is the only way to get a [`Plan`].
//!
//! [`bytes`] writes a plan's tables as bytes and reads them back as a
//! draft, which [`Plan::load`] checks as it checks any other.
//!
//! [`property`] is the one conversion of a language value into an
//! engine property's value, which the compiler and a host's driver share.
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

mod builder;
pub mod bytes;
pub mod capabilities;
pub mod compact_map;
#[doc(hidden)]
pub mod compact_sort;
mod dump;
pub mod field;
mod flow;
mod ids;
mod instr;
mod known;
pub mod limits;
mod load;
mod load_element;
mod load_externs;
mod load_flow;
mod load_known;
mod load_router;
mod load_rules;
mod load_time;
mod load_view;
pub mod operations;
pub mod property;
pub mod recording;
pub mod rules;
mod scene;
mod screen_assets;
pub mod step_inputs;
mod tables;
pub mod take;
mod value;

pub use bytes::{BytesError, PLAN_FORMAT_VERSION, decode_plan, encode_plan};
pub use capabilities::RequiredCapability;
pub use builder::{Arm, ArmFill, Builder, Emitter, ExitObject, FaceSlot, Label, MadeFollowPart, MadeMotionPart, MadeObject, MadeTarget, PressDisabled, SceneNames, SiteTarget, TaskSchedule, save_what_conditions_read, slots_read};
pub use dump::{PlanName, write_text, write_value};
pub use flow::{
    AnchorRow, Answers, ArgumentRow, ArmPropFill, ArmPropRow, ArmRow, BindingRow, ComponentActionRow, ComponentRow, ComponentSystemBars, Does,
    EngineEventRow, EntryRow, EntrySurface, EntryWaitReadRow, EventArgumentRow, ExitRow, FaceRow, FaceSlotRow, Fill, Frequency, HandedRow, HandlerRow, HomeBarAppearance, InputRow, On, OverlayPlacement, OverlayRow,
    OwnSlotRow, PlanGoal, ResolvedHomeBar, ResolvedStatusBar, ResolvedSystemBars, RootColorScheme, StatusBarAppearance, is_valid_anchor_name, prefers_light_ink_on_argb,
    Detent, DetentRow, PathParamRow, Presentation, PropRow, PropType, RegionKind, RegionRow, RoutePropRow, RouteRow, RouteSurface, Router,
    IslandRow, ObjectArmRow, Shows, SlotFill, StackPropRow,
    ArmRoute, BindingTargetRow, ConstantRow, ElementAt, ElementObjectRow, ElementRow, EngineValue, ExitAnimationRow, ExitObjectRow, ExitTargetRow, Seat, SiteConstantRow, SiteTargetRow, StackRouteRow, Swipe, SwipeControlRow, SwipeDisabled, SwipeMode, SwipeSideRow, When, BLUR_EVENT, DISABLED_KEY, DISMISS_EVENT, FOCUS_KEY, TAP_EVENT, KEYFRAME_HAPTIC_DURATION_MS_KEY, KEYFRAME_HAPTIC_INTENSITY_KEY, KEYFRAME_HAPTIC_TYPE_KEY, LAYOUT_CSS_STYLE_HAPTIC_PREPARE_KEY, FollowPartRow, FollowRef, FollowRow, FollowTargetRow, MotionInputRow, MotionPartRow, MotionRow, MotionTarget, MotionTargetRow, MotionTriggerRow,
};
pub use ids::{
    ActionId, AnchorId, ArgumentId, ArmId, ArmPropId, BindingId, ComponentActionId, ComponentId, DataId, DeriveId, EngineEventId,
    EntryId, EntryWaitReadId, EnumValueId, EventArgumentId, ExitId, ExternId, FaceSlotId, FactId, FeatureId, FieldId, HandedId, HandlerId, InputId,
    MutationId, ObjectId, OverlayId, OwnSlotId, PathParamId, PreparedId, PropId, ReadId, RefreshId, RegionId, ResourceId, RouteId,
    RoutePropId, RowId, Rows, SlotId, StackPropId, StackRouteId, StrId, SwipeControlId, SwipeSideId, TaskId, TypeId, VariantFieldId, VariantId, WriteId, DetentId,
    ConstantId, ElementId, ElementObjectId, ExitAnimationId, ExitConstantId, ExitObjectId, ExitTargetId, SiteConstantId, FollowConstantId, FollowId, FollowPartId, FollowTargetId, MotionConstantId, MotionId, MotionInputId, MotionPartId, MotionTargetId, MotionTriggerId,
};
pub use instr::{Builtin, Code, EnvField, Instr, RouterOp, TextStyle};
pub use known::{FactCall, FactRef, FactRow, ResourceRow, Schedule, TaskRow};
pub use limits::{AdmissionBudget, PlanLimits};
pub use operations::{
    CompiledOperations, FORBIDDEN_OPERATION_KEYS, MAX_OPERATION_ALLOCATED_BYTES,
    MAX_OPERATION_ARRAY_LITERAL_ITEMS, MAX_OPERATION_CAPABILITIES, MAX_OPERATION_COLLECTION_ITEMS,
    MAX_OPERATION_DEPTH, MAX_OPERATION_DESCRIPTION_BYTES, MAX_OPERATION_HOST_CALLS,
    MAX_OPERATION_INSTRUCTIONS, MAX_OPERATION_IR_BYTES, MAX_OPERATION_NAME_BYTES,
    MAX_OPERATION_OUTPUT_BYTES, MAX_OPERATION_SCHEMA_BYTES, MAX_OPERATION_SCHEMA_ENUM_VALUES,
    MAX_OPERATION_SCHEMA_NODES, MAX_OPERATION_STEPS, MAX_OPERATION_VALUE_NODES,
    MAX_OPERATIONS_PER_BUNDLE, OPERATIONS_FORMAT, OperationBinOp, OperationCallKind,
    OperationDescriptor, OperationExpr, OperationLimits, OperationLogicOp, OperationMode,
    OperationProgram, OperationSortDir, OperationStep, is_forbidden_operation_key,
    is_valid_operation_name, is_valid_operation_path,
};
pub use load::{LoadError, MACHINE_LEVEL, Malformed, Needs, Plan, Problem, Provides, Read, SlotCarrierKind, Table};
pub use load_view::{ArmAt, check_animated};
pub use scene::{
    ComponentTransition, DEFAULT_PRESENTATION_CURVE, DEFAULT_PRESENTATION_DURATION_MS, FlightSizeMode, Hearing,
    PresentationTiming, SceneAsset, SharedElementKey, SharedElementRow, SharedElementTarget, TimingCurve, TimingHalf,
};
pub use screen_assets::EntryServerDependencies;
pub use tables::{
    ActionRow, AnswerParts, AnsweredBy, DeriveRow, EnumValueRow, ExternRow, FAILURE_CODES, FeatureRow, FieldRow, Format, FunctionTarget, Goal, Header, Home, MAX_FUNCTION_TARGET_SEGMENT_BYTES, Mode,
    MutationRow, Place, PlanKind, PreparedRow, RESOURCE_STATES, ReadRetry, ReadRow, RefreshRow, RuleKind, RuleRow, SlotRow, Start, Tables, TypeKind, VariantFieldRow, VariantRow, WriteRow,
    stack_holds, text_order,
};
pub use value::{Measure, Number, Plain, Value};
