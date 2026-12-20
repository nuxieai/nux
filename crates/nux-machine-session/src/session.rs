//! One session: a plan and its views, opened from the bytes a server
//! wrote ([`Session::open`]), the record of the Experience that is
//! running, the view, the person's counts, and the rows of the last call.
//! What is known lives in the record: each start makes the record knowing
//! what the host has said of the world, at the start's `now`
//! ([`crate::world`]). A session plays a client host, the way the
//! harness's client does: it offers an event to `begin`, delivers events
//! through `step`, keeps the view each step returns, and takes each step's
//! notes into the counts. It never reads a clock: every call is handed its
//! `now`, and a driver round steps at the last `now` it was handed
//! ([`Session::set_now`]).
//!
//! Its `scene` writes are engine operations on the compiled records, held
//! for each presented instance and applied in the engine's step by the
//! driver of the native page the instance is drawn in ([`Session::round`]),
//! never rows. A tap reaches the machine only as the engine's report in
//! such a round.
//!
//! Which native page an entry is drawn in is [`nux_machine::page`]'s to
//! say, and the session asks it ([`native_page`], [`page_entries`]): a
//! native page is its bottom entry, which a host presents, and the rows
//! drawn inside it over that entry. A row has no place of its own: the
//! insets and size told for its page's bottom entry are every row's. Which
//! presentation is the top of its page, the one the platform's controls
//! are placed over, is the session's to say ([`Session::on_top`]); it tells
//! the machine both in each instance's place ([`Session::tell_places`]).
//! A row is mounted in its page's round after the host first writes its
//! phase, never before ([`Session::waiting`]). A row popped from a page
//! still shown stays mounted ([`Leaving`]) until the host says it has left.
//! Which step a row plays, a cut, the plain fade or a named step between it
//! and another row, is chosen as the host writes the phase that starts it,
//! the person's Reduce Motion among what chooses ([`Session::row_step`]).
//!
//! Whether the person is in the app is the host's to say
//! ([`Delivery::presence`]). While she is away nothing runs unless the host
//! wakes the record; when she comes back the session first catches up on
//! the wakes the record asked for meanwhile, each at its own moment, with
//! her still away ([`Session::catch_up`]), then tells the record she is
//! here.
//!
//! Catching up is the session's alone, for every client host: which moment
//! is due next, each taken at its own moment and in the record's order, at
//! most [`CATCH_UP_LIMIT`] at a time, and whether the record still asks for
//! a moment at the instant it is taken. A host that draws pages between
//! moments steps them up to each moment the catch-up names ([`Due`]), then
//! hands it back ([`Delivery::take`]); the session reads the record again
//! and wakes it, or passes the moment over ([`Taken`]).
//!
//! The client's environment is held in one place, the view
//! ([`Delivery::environment`]). The session makes a view once, empty and in
//! the default environment, when it is made; every view after that is one
//! the machine made from the one held (a step's, or the last Journey's
//! settled against a new record), so the environment carries over every
//! step, every record that ends and every record that begins.

use core::fmt::Write as _;
use core::mem;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use nux_client_host::device_resource::DEVICE;
use nux_client_host::{BeforeStart, Device, DiskError, LetGo, OnDisk, Track};
use nux_conversation::bytes::{self as conversation, BytesError as ConversationError};
use nux_conversation::{Asked, CallArrival, CopyGiven, CopyHeld, ItemNumber, Said};
use nux_machine::{
    CallId, Counts, Declined, Effect, Ending, Environment, Event, EventKind, Failure, FailureCode, FaultCode, Gesture, Heard,
    Instance, InstanceView, Key, Known, KnownFact, KnownItem, Marks, Moment, Nested, OnStack, Place, Record, RecordId, Reply, ResourceState, Side, Step, SwipeDoes, Trigger,
    View, WebReturnMode, begin_on_platform, carried_taken, holders_items, load_plan_with_limits, moment_text, noted, page, settle, step, step_local_restore, unstarted,
};
use primer_plan::limits::{MAX_KNOWN_SIZE, PlanLimits};
use primer_plan::{
    BytesError, ComponentId, ComponentTransition, Detent, EntryId, FlightSizeMode, HandlerId, LoadError, Number, On, Plain, Plan, PresentationTiming, Provides, ReadId, RegionId, RegionKind, ResourceId, RowId, SceneAsset, Shows, Swipe, SwipeMode, TAP_EVENT, Tables, TimingCurve, TimingHalf, TypeId, TypeKind, Value, decode_plan, field as plan_field,
    property::{look as plan_look, words},
};
use nux_scene_driver::{
    DrawnField, Fields, Half, IslandState, LocatedIsland, Operation, Phase, PressReport, PressTarget, Report, ResolvedCarryPair, ResolvedFlightPair, ResolvedSharedPairs, SceneTarget, Segment, SelectDisplayKey, Stacked, SurfaceFlightCopy, SwipeDirection, SwipeReport, SwipeTarget, Uncarried,
    find_handler, live_control_state, platform_control_at, resolve_surface_shared_pairs, row_key, select_menu_css_id_at, select_menu_for_press, sync_dynamic_select_displays,
    surface_begin_flights_operations, surface_carried_path_root, surface_drop_flight_records_operations, surface_drop_operations_excluding_views, surface_end_flights_operations, surface_field_heard,
    surface_opacity_operations, surface_opacity_operations_excluding_views, surface_operations, surface_presentation_progress_operations, surface_press_heard, surface_report_heard, surface_row_operations_with_roots, surface_row_root, surface_row_root_box_and_style_ids,
    surface_row_root_opacities, surface_script_event_heard, surface_shared_elements, surface_sleep_operations, surface_slide_heard, surface_step_flights_operations, surface_swipe_heard, surface_transition_drag_operations, surface_video_events_armed, surface_video_heard,
    VIDEO_TYPE_KEY, VideoEvent,
};

use crate::adopt::{AdoptRefused, ElementKey, IdRemap};
use crate::engine_path::{NuxMachineBytes, NuxMachineScenePathSegment, NuxMachineSceneObject, NuxMachineSceneRowKey};
use crate::rows::{Held, Row, carry};
use crate::world::{Clock, World, decode_persisted_state_json, decode_resource_json, is_host_settable_resource, keep_this_launch, time_of_day};

/// The number of the first record a session makes. Each record after one
/// that has ended takes the next number, as the harness does.
const FIRST_RECORD: u64 = 1;

/// The most moments one catch-up names ([`Session::catch_up`]); what is
/// still due after them waits for the next. When the person comes back,
/// what is still due then is judged as she comes back. The harness's
/// client stops at the same count.
pub const CATCH_UP_LIMIT: usize = 1_000;

/// Minimum interval (in milliseconds) between delivered `timeupdate` video
/// events per `(instance, video)` (~4 Hz, UNIV-8051).
pub const VIDEO_TIMEUPDATE_MIN_INTERVAL_MS: i64 = 250;

/// One catch-up of a client: the moments the open record asks to be woken
/// at, at or before the moment it was begun for, named one at a time
/// ([`CatchUp::next`]), each read from the record as it is named, so each
/// is the record's own next moment and they come in its order. It names at
/// most [`CATCH_UP_LIMIT`].
#[derive(Debug)]
pub struct CatchUp {
    upto: Moment,
    left: usize,
}

impl CatchUp {
    /// The next moment due: the one the open record asks to be woken at
    /// now, if it is at or before the moment the catch-up was begun for,
    /// and fewer than [`CATCH_UP_LIMIT`] have been named. None once nothing
    /// more is due, or at the limit.
    pub fn next(&mut self, session: &Session) -> Option<Due> {
        let at = session.asked().filter(|at| *at <= self.upto)?;
        self.left = self.left.checked_sub(1)?;
        Some(Due { at })
    }
}

/// A moment a catch-up named ([`CatchUp::next`]). Only the session makes
/// one, and the one way to use it is to hand it back ([`Delivery::take`]),
/// which reads the record again: it names a moment, never a wake to force.
#[derive(Debug, PartialEq, Eq)]
pub struct Due {
    at: Moment,
}

impl Due {
    /// The moment, which a host steps its pages up to before it hands the
    /// moment back.
    pub fn at(&self) -> i64 {
        self.at.0
    }
}

/// What [`Delivery::take`] did with a moment a catch-up named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// The record still asked for that moment: it was woken at it.
    Woken,
    /// The record no longer asked for it when it was handed back (a step
    /// between ran what was due, it ended, or its copy was let go): nothing
    /// was delivered.
    PassedOver,
}

/// Why a call did not run, or how it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Declined(&'static str),
    Ended,
    Faulted,
    NoRecord,
    UnknownEvent,
    UnknownInstance,
    UnknownCall,
    UnknownSlot,
    ValueNotCarried,
    /// The instance's component has no view, so no artboard.
    NoArtboard,
    /// No `input` of the presentation has this field.
    NotAnIsland,
    ControlDoesNotFit,
    /// The instance is drawn inside the native page beneath it, whose
    /// bottom entry stands for it ([`Session::native_page`]).
    InScene,
    /// The reply's fields are not the fields of the declaration's answer
    /// type, or its failure's code is not one the machine knows.
    ReplyDoesNotFit,
    /// The bytes handed in are not what the server answers in the form a
    /// device and the server share (`nux_conversation::bytes`), or not of
    /// this plan.
    BytesRefused,
    /// A standalone session (opened with [`Session::open_standalone`]) does
    /// not connect to the Nuxie cloud service and therefore refused a server
    /// extern invocation or cloud-sync call atomically.
    ServerUnavailable,
    /// The plan declares no `resource` of this name.
    UnknownResource,
    /// The resource is runtime-owned (`"device"`, `next HH:MM`), not a
    /// host-settable client resource, or the supplied value / JSON does not
    /// fit its declared type or size limits.
    ResourceDoesNotFit,
}

/// The top-level kind of a declared plan resource's value type (matching
/// `NUX_MACHINE_VALUE_*`), with `optional` reported alongside on
/// [`ResourceInfo`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceValueKind {
    Boolean,
    Number,
    Text,
    Enum,
    None,
    Duration,
    Moment,
    Shape,
    List,
}

/// Metadata for one `resource` row declared in a session's plan
/// ([`Session::resource_count`], [`Session::resource_info`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceInfo<'a> {
    pub name: &'a str,
    pub value_kind: ResourceValueKind,
    pub optional: bool,
    pub place: primer_plan::Place,
    pub host_settable: bool,
}

fn resource_type_kind(t: &Tables, mut ty: TypeId) -> (ResourceValueKind, bool) {
    let mut optional = false;
    for _ in 0..32u8 {
        match t.type_kind(ty) {
            Some(TypeKind::Optional(inner)) => {
                optional = true;
                ty = *inner;
            }
            Some(TypeKind::Boolean) => return (ResourceValueKind::Boolean, optional),
            Some(TypeKind::Number) => return (ResourceValueKind::Number, optional),
            Some(TypeKind::Text) => return (ResourceValueKind::Text, optional),
            Some(TypeKind::Enum { .. }) => return (ResourceValueKind::Enum, optional),
            Some(TypeKind::Duration) => return (ResourceValueKind::Duration, optional),
            Some(TypeKind::Moment) => return (ResourceValueKind::Moment, optional),
            Some(TypeKind::Shape { .. } | TypeKind::Map { .. }) => return (ResourceValueKind::Shape, optional),
            Some(TypeKind::List(_)) => return (ResourceValueKind::List, optional),
            None => return (ResourceValueKind::None, optional),
        }
    }
    (ResourceValueKind::None, optional)
}

/// Why a start was declined: a reason `begin` gave, or a start whose step
/// changed nothing, which ended `unstarted`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Begin(Declined),
    Unstarted,
}

impl Reason {
    /// Whether something is wrong: the author's file, the host's call or
    /// the counts. A quiet reason says only that the start did not happen.
    /// The one place a reason is given its group: a reason `begin` gains
    /// does not compile until it has one.
    pub const fn wrong(self) -> bool {
        match self {
            Reason::Begin(why) => match why {
                Declined::NotItsTrigger
                | Declined::OtherSide
                | Declined::If
                | Declined::Once
                | Declined::TooSoon
                | Declined::Open
                | Declined::NotHere
                | Declined::NotClear
                | Declined::Rest => false,
                Declined::Fields | Declined::IfTrips | Declined::Counts | Declined::Unmade | Declined::Known | Declined::Full => true,
            },
            Reason::Unstarted => false,
        }
    }

    /// Which of two reasons a start reports, `self` from a row tried before
    /// `then`: a wrong reason over a quiet one, so a broken row is not
    /// hidden behind a quiet one; otherwise the later.
    pub const fn reported(self, then: Reason) -> Reason {
        if self.wrong() && !then.wrong() { self } else { then }
    }

    /// Its text, as the start's `out_declined` gives it.
    pub fn text(self) -> &'static str {
        match self {
            Reason::Begin(why) => why.name(),
            Reason::Unstarted => Ending::Unstarted.as_str(),
        }
    }
}

/// Why the bytes a session was to open were refused ([`Session::open`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// The plan's bytes are not a plan.
    Plan(BytesError),
    /// The plan does not load, or is not admitted, on a phone's host.
    Load(LoadError),
    /// The plan holds no starting value for one of its facts, so a device
    /// cannot know its starting world (`Known::start`). The loader refuses
    /// such a plan, so a plan it admitted never meets this.
    NoStartingWorld,
    /// An app-profile [`OpenedPlan::open_app`] handle cannot open a cloud-synced session.
    AppProfileRequiresStandalone,
}

impl core::fmt::Display for Refused {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Refused::Plan(error) => write!(f, "the plan's bytes were refused: {error}"),
            Refused::Load(error) => write!(f, "the plan was not loaded: {error}"),
            Refused::NoStartingWorld => write!(f, "the plan holds no starting value for one of its facts"),
            Refused::AppProfileRequiresStandalone => write!(f, "app-profile plans require standalone mode"),
        }
    }
}

impl std::error::Error for Refused {}

/// A fault of the host's own, which it reports
/// ([`Delivery::host_fault`]): one of the machine's fault codes that only a
/// host can see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostFault {
    /// The first frame of what the record presents did not come.
    FirstFrameDeadline,
    /// The host's engine deadline expired while driving a frame or round.
    EngineDeadline,
}

impl HostFault {
    /// The fault code the record ends in.
    pub fn code(self) -> FaultCode {
        match self {
            HostFault::FirstFrameDeadline => FaultCode::FirstFrameDeadline,
            HostFault::EngineDeadline => FaultCode::EngineDeadline,
        }
    }
}

/// What a reply to a send into a mutation gives: the fields of the
/// declaration's answer type, each as a slot is read out, or a failure.
#[derive(Clone, Debug, PartialEq)]
pub enum Given<'a> {
    Fields(Vec<SlotValue<'a>>),
    Failure {
        code: FailureCode,
        reason: &'a str,
        message: &'a str,
    },
}

/// The value `given` is as a value of type `ty`: the one decoder for a
/// field of a reply, a whole answer that is not a shape, and an event's
/// value. The slot is the plain value it holds, taken as `ty` by the plan's
/// one rule ([`Tables::taken_as`]), the rule a test's answer is taken by
/// too: `none` fits an optional alone, and any other value fits an
/// optional of its type. A slot carries no list and no shape, so a value
/// of those types is never given.
fn value_of(t: &Tables, ty: TypeId, given: SlotValue<'_>) -> Result<Value, Status> {
    let plain = match given {
        SlotValue::Bool(value) => Plain::Bool(value),
        SlotValue::Number(value) => Plain::Number(Number::new(value).ok_or(Status::ReplyDoesNotFit)?),
        SlotValue::Text(value) => Plain::Text(value.to_owned()),
        SlotValue::Enum(name) => Plain::Case(name.to_owned()),
        SlotValue::None => Plain::None,
    };
    t.taken_as(ty, &plain).ok_or(Status::ReplyDoesNotFit)
}

/// A root slot's value as a session reads it out. An optional reads as the
/// value it holds, or as `None`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SlotValue<'a> {
    Bool(bool),
    Number(f64),
    Text(&'a str),
    Enum(&'a str),
    /// An optional that holds nothing.
    None,
}

/// One session, as the C interface holds it and as a Rust host or a test
/// drives it: [`Session::delivery`] begins each call that delivers
/// something, and [`Session::rows`] reads what it gave.
fn collect_event_starts(plan: &Plan) -> std::sync::Arc<[EntryId]> {
    plan.tables()
        .entries
        .iter()
        .enumerate()
        .filter_map(|(entry_idx, entry)| match entry.on {
            On::Event(_) => u32::try_from(entry_idx).ok().map(EntryId),
            On::Becomes(_) | On::BecomesNot(_) | On::Api | On::Rest(_) => None,
        })
        .collect()
}

fn start_event_for(plan: &Plan, entry_id: EntryId) -> Option<primer_plan::Start<'_>> {
    let t = plan.tables();
    let entry = t.entries.get(entry_id.index())?;
    match entry.on {
        On::Event(name) => Some(primer_plan::Start {
            place: entry.starts,
            event: t.string(name).unwrap_or_default(),
        }),
        On::Becomes(_) | On::BecomesNot(_) | On::Api | On::Rest(_) => None,
    }
}

/// An immutable decoded & validated plan that can be shared across multiple
/// [`Session`] instances (`Session::open_plan` / `Session::open_plan_standalone`)
/// without re-decoding `plan.bin`.
#[derive(Clone, Debug)]
pub struct OpenedPlan {
    plan: std::sync::Arc<Plan>,
    event_starts: std::sync::Arc<[EntryId]>,
    app_profile: bool,
}

impl OpenedPlan {
    /// Decode and validate a client Experience plan once.
    pub fn open(plan: &[u8]) -> Result<Self, Refused> {
        Self::open_with_limits(plan, PlanLimits::experience(), false)
    }

    /// Decode and validate an app-profile plan once using [`PlanLimits::app`].
    pub fn open_app(plan: &[u8]) -> Result<Self, Refused> {
        Self::open_with_limits(plan, PlanLimits::app(), true)
    }

    fn open_with_limits(plan: &[u8], limits: PlanLimits, app_profile: bool) -> Result<Self, Refused> {
        let tables = decode_plan(plan).map_err(Refused::Plan)?;
        let provides = Provides::nothing()
            .performing(tables.externs.iter().map(|row| (tables.string(row.name).unwrap_or_default().to_owned(), row.place)));
        let plan = load_plan_with_limits(tables, &provides, limits).map_err(Refused::Load)?;
        let event_starts = collect_event_starts(&plan);
        Ok(Self {
            plan: std::sync::Arc::new(plan),
            event_starts,
            app_profile,
        })
    }

    /// The plan's numeric name (`PlanName.0`).
    pub fn name(&self) -> u64 {
        self.plan.name().0
    }

    /// The immutable validated [`Plan`].
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// How many event start entries this plan declares (aligned with
    /// `Tables::starts()`), in O(1).
    pub fn start_count(&self) -> usize {
        self.event_starts.len()
    }

    /// The [`EntryId`] of the `start_index`-th event start entry (`None` when
    /// `start_index` is out of range), in O(1).
    pub fn start_entry_id(&self, start_index: usize) -> Option<EntryId> {
        self.event_starts.get(start_index).copied()
    }

    /// The `index`-th event start entry (`None` when `index` is out of range),
    /// in O(1).
    pub fn start_event(&self, index: usize) -> Option<primer_plan::Start<'_>> {
        let entry_id = self.start_entry_id(index)?;
        start_event_for(&self.plan, entry_id)
    }

    /// Returns whether the `start_index`-th event start entry may depend on
    /// server answers (`None` when `start_index` is out of range).
    pub fn start_entry_requires_server_answers(&self, start_index: usize) -> Option<bool> {
        let entry_id = self.start_entry_id(start_index)?;
        Some(self.plan.entry_requires_server_answers(entry_id))
    }
}

pub struct Session {
    pub(crate) plan: std::sync::Arc<Plan>,
    /// Pre-indexed `On::Event(_)` entry ids (shared with [`OpenedPlan`]) for
    /// O(1) indexed start enumeration.
    event_starts: std::sync::Arc<[EntryId]>,
    /// Whether a live server `Answer` has been delivered via [`Delivery::answer`]
    /// for the session's current plan (reset on [`Session::replace_plan`]).
    server_answer_received: bool,
    /// The device the session runs on (`nux_client_host::Device`), the one
    /// place each of these is held: the copy of the record the Journey
    /// runs, once one has started; its view, and in it the client's
    /// environment and each presented instance's place; the counts and the
    /// task marks (it offers no rest trigger yet, so they stay as a new
    /// device's, every mark false); what it knows; and what it has still to
    /// say to the server, with everything else that outlives the app's
    /// process ([`Session::disk`]).
    pub(crate) device: Device,
    rows: Vec<Row>,
    /// Set when the session met what it cannot carry.
    pub(crate) ended: Option<FaultCode>,
    /// The last `now` a call handed in: the moment a driver round steps at.
    pub(crate) now: Moment,
    /// Each presented instance's operations not yet applied.
    pub(crate) held: Held,
    /// Static `SceneAsset::Picture` paths declared in `plan.assets()`, indexed
    /// once on open for O(1) exclusion when recording runtime image addresses.
    pub(crate) static_pictures: HashSet<String>,
    /// Static `SceneAsset::Video` paths declared in `plan.assets()`, indexed
    /// once on open for O(1) exclusion when recording runtime video addresses.
    pub(crate) static_videos: HashSet<String>,
    /// Live command-created `Video` object ids (`kind == VIDEO_TYPE_KEY`),
    /// scoped per `Instance` (`instance.0`) across steps so `Write::SetId(206)`
    /// distinguishes video assets from image assets across rounds without
    /// cross-instance id collisions.
    created_video_ids: BTreeMap<u64, BTreeSet<u64>>,
    /// Distinct non-empty runtime image asset names referenced by command
    /// `Image.assetId` or `Video.posterAssetId` writes that are not static
    /// `SceneAsset::Picture` entries, in deterministic first-seen order (UNIV-8019).
    runtime_images: Vec<String>,
    runtime_image_set: HashSet<String>,
    /// Distinct non-empty runtime video asset names referenced by command
    /// `Video.assetId` writes that are not static `SceneAsset::Video` entries,
    /// in deterministic first-seen order (UNIV-8051).
    runtime_videos: Vec<String>,
    runtime_video_set: HashSet<String>,
    /// Last delivered `timeupdate` timestamp (ms) per `(instance, target_kind, id)`,
    /// enforcing [`VIDEO_TIMEUPDATE_MIN_INTERVAL_MS`] throttling (~4 Hz).
    video_timeupdate_at: BTreeMap<(u64, u8, u64), i64>,
    /// What each text field shows beside what the machine last wrote.
    pub(crate) fields: Fields,
    /// Each island of what is shown, with its engine path, as [`Fields`]
    /// left them at the end of the last call that stepped or reported
    /// ([`Session::hold_islands`]): held for a host to borrow until the
    /// next such call, and never read to skip any work.
    islands: Vec<HeldIsland>,
    /// Engine-drawn `input` fields (`appearance="custom"`), top presentation only.
    drawn_fields: Vec<HeldDrawnField>,
    /// Currently open engine-drawn `select` dropdown menus by logical coordinates
    /// so closing after a step never writes to dropped/stale created ids.
    open_selects: Vec<OpenSelect>,
    /// Last synced trigger display text for `select` elements holding `for`-generated
    /// `option` children: `(instance, key) -> (last_machine_written, last_shown)`.
    select_displays: BTreeMap<(u64, SelectDisplayKey), (String, String)>,
    /// How many Journeys this session has started: each start that makes a
    /// record begins the next.
    pub(crate) journey: u64,
    /// What the host has said of the world: whether the person is in the
    /// app ([`Delivery::presence`]), whether anything else is in the way
    /// ([`Delivery::clear`]), the device's connection
    /// ([`Delivery::online`]), her clock ([`Delivery::clock`]) and what the
    /// server holds for the reads ([`Session::hold`]).
    pub(crate) world: World,
    /// The values the last start was handed and did not deliver, each on a
    /// line of its own with why: for the host to log.
    dropped: String,
    /// Why the last start was declined, beside its text
    /// ([`Session::declined`]); none once a call delivers something.
    declined: Option<Reason>,
    /// Each row that has left the stack from a native page still shown, by
    /// its instance, until the page's round after the host says it has
    /// left ([`Leaving`]): drawn over the rows it left above, so none of
    /// them is the top of the page until it is removed.
    leaving: BTreeMap<u64, Leaving>,
    /// Rows removed from each native page during its last engine step, by
    /// the page's bottom instance: kept across the step's rounds and until
    /// the page's next step begins (`Session::round` with `first == true`),
    /// so reports in later rounds of the same step and deferred swipes
    /// ([`Delivery::scene_swipe`]) from a row removed in that step are
    /// passed over instead of faulting the session.
    removed: BTreeMap<u64, BTreeSet<u64>>,
    /// The half of its step each row's machine said had ended, by its
    /// instance, since the host last wrote its phase.
    halves: BTreeMap<u64, Half>,
    /// Each row presented inside a native page whose phase the host has not
    /// yet written, by its instance. What is held for it (its mount, its
    /// size and place, and every write the machine made for it since) is
    /// kept, in order, and no round applies it; the first phase write
    /// releases it ([`Session::write_phase`]), so the page's next round
    /// mounts the row and applies its phase together. It is not drawn, has
    /// no islands and owes no round until then.
    waiting: BTreeSet<u64>,
    /// Empty-surface in-scene rows presented over a page's bottom entry whose
    /// initial command writes have not yet been applied in any round. Cleared
    /// once applied in [`Session::apply_page`]; popped rows still in this set
    /// were never mounted and are forgotten without emitting teardown drops.
    surface_unmounted: BTreeSet<u64>,
    /// Parentless definition `Create` + `SetId` operations allocated by each
    /// unmounted empty-surface in-scene row (tagged with their original causal
    /// sequence number, highest created def ID, and created def ID set).
    /// Discarded when the allocating row mounts normally, flushed before any
    /// later non-waiting/leaving row on the same page that references them or
    /// advances the engine's ID mark past them, and salvaged onto the native
    /// page's bottom row if the row is popped before mounting.
    surface_unmounted_defs: BTreeMap<u64, Vec<PendingSurfaceDef>>,
    /// Parentless definition `Create` + `SetId` batches orphaned when an
    /// unmounted in-scene row is popped before mounting, keyed by the native
    /// page's bottom instance. Flushed in original causal order whenever a
    /// later non-waiting/leaving row on that page references them or advances
    /// the engine's monotonic ID mark past them, so popping a later waiting row
    /// never advances the artboard's ID mark past an earlier still-waiting row.
    surface_orphaned_defs: BTreeMap<u64, Vec<PendingSurfaceDef>>,
    /// Empty-surface waiting rows whose command batches were already pre-flushed
    /// onto the shared artboard to preserve the engine's strictly ascending ID
    /// mark when a later row/operation on the same page ran first, mapped to the
    /// exact `InstanceView` snapshot that was actually emitted onto the artboard
    /// at the last flush. Updated ONLY when the row's held commands are drained
    /// into `scheduled` in [`Session::apply_page`], so if subsequent un-flushed
    /// steps mutate `self.held[row]` (e.g., swapping a conditional root `X -> Y`)
    /// and the row is popped while still waiting, [`Session::leave`] tears down
    /// the actually-emitted `X` instead of uncreated `Y`.
    surface_pre_flushed: BTreeMap<u64, InstanceView>,
    /// Subset of `surface_pre_flushed` waiting rows that were put to sleep by
    /// [`Session::apply_page`] because the machine still considered them awake
    /// (not covered by a higher row). Woken when `write_phase` releases them
    /// (unless covered before then).
    surface_pre_slept: BTreeSet<u64>,
    /// Per-row ID-allocation bounds (`Create`, `Play`, `PlayFollow`) and
    /// referenced definition IDs across currently held empty-surface operations
    /// so [`Session::apply_page`] preserves strict monotonic ID ordering and
    /// definition availability across waiting and orphaned rows on the same page.
    surface_held_refs: BTreeMap<u64, SurfaceHeldMeta>,
    /// Monotonic sequence counter for empty-surface operations held across rows
    /// of a shared artboard so [`Session::apply_page`] replays cross-row
    /// commands (such as forward and back `MoveId` carries) in exact causal
    /// order before leaving-row teardown.
    pub(crate) surface_seq: u64,
    /// Per-instance sequence numbers matching `self.held[instance]` on empty
    /// surfaces.
    pub(crate) surface_held_seq: BTreeMap<u64, Vec<u64>>,
    /// Empty-surface `presentation="move"` rows whose entering forward carry
    /// (`Delivery::row_begun`) actually transferred a living instance into the
    /// row. Only rows in this set may back-carry on exit so popping before
    /// entering `row_begun` never overwrites the lower row with an untouched
    /// placeholder.
    surface_carried_in: BTreeSet<u64>,
    /// Per-instance `(other_row_id, lower_path, upper_path)` transfers that
    /// actually carried into an entering row, so reverse exit only carries an
    /// instance back to its original lower identity even if dynamic keys change.
    surface_carried_paths: BTreeMap<u64, Vec<(u64, Vec<nux_machine::Step>, Vec<nux_machine::Step>)>>,
    /// Active timed empty-surface `fade` / `custom` transitions keyed by the
    /// transitioning row's instance id. Driven directly from `Session::now`
    /// in [`Session::apply_page`].
    surface_fades: BTreeMap<u64, SurfaceFade>,
    /// Active Wake-Beneath Lazy-Commit interactive back/dismiss gesture on an
    /// in-scene `"custom"` or `"fade"` route (spec §5.3). Zero `Record` mutation
    /// occurs until the spring settles to commit (`p = 0.0`).
    interactive_back: Option<InteractiveBack>,
    /// Native platform interactive transition fence (UIKit interactive pop /
    /// sheet drag, Android predictive back) sharing the unified FIFO external
    /// event queue (`UNIV-5611`).
    native_interactive: Option<Presentation>,
    /// Completed `InteractiveBack` commits queued during `apply_page` to run
    /// at the end of `round` without reentrancy.
    pending_interactive_commits: Vec<PendingInteractiveCommit>,
    /// Rows whose exit transition already settled interactively to `0.0`: when
    /// `leave` sees an instance in this set, it marks `Leaving.left = true` so
    /// no second exit animation replays.
    already_settled_exits: BTreeSet<u64>,
    /// FIFO queue of external events (`CallArrival`, `Wake`, programmatic
    /// deliveries) held while `interactive_back` or `native_interactive` is
    /// active (`UNIV-5611`), flushed in order once the gesture settles.
    queued_external: VecDeque<QueuedExternalEvent>,
    /// Internal reentrancy flag allowing commit/drain deliveries to bypass the
    /// interactive queue fence.
    bypass_interactive_fence: bool,
    /// Last applied `(mode_bits, travel.to_bits())` emitted via
    /// `PROP_TRANSITION_DRAG_MODE`/`TRAVEL` per live in-scene route instance so
    /// unchanged frames emit zero redundant drag-config ops.
    last_transition_drag: BTreeMap<u64, (u32, u32)>,
    /// Entering `custom` or `fade` instances whose transition just landed in
    /// this round and should deliver `EventKind::PresentationEnd` if their
    /// route defines `presentationend=`.
    pending_presentation_ends: Vec<Instance>,
    /// Per-page next monotonic command ID high-water mark for command-created
    /// `LiveFlight` records on empty surfaces, synchronized with
    /// `nux-machine`'s shared `InstanceView::next_id` sequence on each native
    /// page so `IdMark` stays strictly monotonic across push/pop/push cycles.
    pub(crate) surface_flight_next_ids: BTreeMap<u64, u64>,
    /// `LiveFlight` record IDs kept alive across an interrupted `Phase::Idle`
    /// (keyed by native page bottom instance id) so the immediately following
    /// reverse `BeginFlights` can snapshot `live_end()` with zero snap before
    /// dropping the superseded records.
    surface_interrupted_flight_records: BTreeMap<u64, Vec<u64>>,
    /// Live applied per-copy flight controls (`fade`, `root_opacity`, `corners`)
    /// stashed alongside `surface_interrupted_flight_records` (keyed by
    /// `page -> element_id`) so reverse/redirected flights seed smoothly from
    /// the exact interrupted values instead of snapping to resting endpoints.
    surface_interrupted_flight_states: BTreeMap<u64, BTreeMap<u64, InterruptedSurfaceFlight>>,
    /// One-shot empty-surface post-transition operations (restoring rest
    /// opacity, landing flights, and sleeping a covered underlying row on
    /// `Phase::Idle` or interrupted cleanup), keyed by native page bottom
    /// instance id.
    surface_pending_ops: BTreeMap<u64, Vec<Operation>>,
    /// Where each row shown inside a native page arrived, by its instance
    /// ([`Arrival`]).
    arrived: BTreeMap<u64, Arrival>,
    /// The step each row's last entering or exiting phase write chose, by
    /// its instance, beside whether the row had left: what it plays from
    /// that write until its next one, whatever the environment says
    /// meanwhile ([`Session::write_phase`]).
    steps: BTreeMap<u64, (bool, Played)>,
    /// The rows whose step the host has said began since their last
    /// entering or exiting phase write ([`Delivery::row_begun`]): the one
    /// place that says whether a step was begun, so a step carries once.
    begun: BTreeSet<u64>,
    /// Per-native-page bijection between `nux_machine`'s contiguous view IDs
    /// and the engine's actual live object IDs after [`Session::adopt`].
    pub(crate) id_remaps: BTreeMap<u64, IdRemap>,
    /// Active per-presentation keyframes scrub / hold state (Goal 2 Ask A2).
    pub(crate) keyframes_holds: BTreeMap<u64, crate::scrub::KeyframesHold>,
    /// Bounded cache of scrub-resume definition IDs per native page (UNIV-8388).
    pub(crate) scrub_defs: BTreeMap<u64, BTreeMap<crate::scrub::ScrubDefKey, u64>>,
    /// Currently hovered target per native page bottom instance (Goal 2 Ask A9).
    pub(crate) hovered: BTreeMap<u64, crate::input::HoveredTarget>,
    /// Tracked `(offset_x, offset_y)` per `(page_bottom, scroll_constraint_engine_id)` (Goal 2 Ask A9).
    pub(crate) scroll_offsets: BTreeMap<(u64, u64), (f32, f32)>,
    /// Attached secondary displays (e.g. Duo fold peer) sharing this running session (Goal 2 Ask A3a).
    pub(crate) peers: BTreeMap<crate::peer::DisplayId, crate::peer::PeerDisplay>,
    /// Monotonic counter for allocating [`crate::peer::DisplayId`]s (`>= 1`).
    pub(crate) next_peer_display_id: u64,
    /// When `true` ([`Session::open_standalone`]), runs purely locally with
    /// zero server outbox recording and rejects `Place::Server` externs and
    /// cloud-sync deliveries with [`Status::ServerUnavailable`].
    standalone: bool,
    /// Last non-fatal refusal returned during a driver [`Session::round`]
    /// (`Status::ServerUnavailable`), read and cleared by
    /// [`Session::take_last_round_refusal`] so C/native hosts can observe
    /// driver-round refusals without poisoning the player.
    last_round_refusal: Option<Status>,
}

/// One parentless definition batch allocated by a still-unmounted empty-surface
/// in-scene row, kept separately so it can be flushed in causal order if the
/// allocating row is popped before mounting.
struct PendingSurfaceDef {
    seq: u64,
    min_def_id: u64,
    max_def_id: u64,
    def_ids: BTreeSet<u64>,
    op: Operation,
}

/// Live applied per-copy controls captured when an empty-surface move flight
/// is interrupted mid-flight so the reverse/redirected flight resumes smoothly.
#[derive(Clone, Copy, Debug)]
struct InterruptedSurfaceFlight {
    fade: f32,
    root_opacity: f32,
    corners: Option<[f32; 4]>,
}

/// Active native `InPlaceFlight` move metadata attached to an empty-surface
/// `presentation="custom"` [`SurfaceFade`].
struct SurfaceMoveSpec {
    other_id: u64,
    other_comp: ComponentId,
    pairs: Vec<ResolvedFlightPair>,
    /// Carried `transferable` component pairs that actually transferred when
    /// `Delivery::row_begun` ran for this step.
    carried: Vec<ResolvedCarryPair>,
    /// True while a `presentation="custom"` step with carried pairs is still
    /// waiting for `Delivery::row_begun` to deliver `EventKind::Carried`.
    /// Mount rounds keep the arriving row hidden without launching flights;
    /// `begun()` clears this flag and starts the flight clock so the next
    /// round launches `BeginFlights` right after `Write::MoveId`.
    waiting_for_carry: bool,
    active_copies: Vec<SurfaceFlightCopy>,
    /// Whether `root_opacity.0` was captured from an interrupted mid-flight
    /// state and must stay pinned while `root_opacity.1` refreshes dynamically.
    from_root_opacity_pinned: bool,
}

/// Timing driver for an active [`SurfaceFade`] or [`InteractiveBack`]:
/// automatic timed playback, interactive finger-driven scrub
/// (`presentation_scrub`), or analytical 3-regime damped spring settle
/// (`presentation_release`).
#[derive(Clone, Copy, Debug)]
enum PresentationClock {
    Timed {
        started_at: Moment,
        duration_ms: u32,
    },
    Interactive {
        progress: f32,
    },
    SpringSettling {
        target: f32,
        x0: f64,
        v0: f64,
        omega0: f64,
        zeta: f64,
        started_at: Moment,
        rest_ms: u64,
        commit: bool,
    },
}

impl PresentationClock {
    /// Evaluate `(value, velocity)` at `now`.
    fn eval_at(&self, now: Moment, curve: TimingCurve) -> (f32, f32) {
        match *self {
            PresentationClock::Timed { started_at, duration_ms } => {
                let elapsed_ms = now.0.saturating_sub(started_at.0).max(0) as u64;
                (eval_timing_half(elapsed_ms, duration_ms, curve), 0.0)
            }
            PresentationClock::Interactive { progress } => (progress, 0.0),
            PresentationClock::SpringSettling {
                target,
                x0,
                v0,
                omega0,
                zeta,
                started_at,
                rest_ms,
                ..
            } => {
                let elapsed_ms = now.0.saturating_sub(started_at.0).max(0) as u64;
                if rest_ms == 0 || elapsed_ms >= rest_ms {
                    return (target, 0.0);
                }
                let t = (elapsed_ms as f64) / 1000.0;
                let (x, v) = spring_eval_ivp(omega0, zeta, x0, v0, t);
                ((f64::from(target) + x) as f32, v as f32)
            }
        }
    }

    fn is_done(&self, now: Moment) -> bool {
        match *self {
            PresentationClock::Timed { started_at, duration_ms } => {
                let elapsed_ms = now.0.saturating_sub(started_at.0).max(0) as u64;
                elapsed_ms >= u64::from(duration_ms)
            }
            PresentationClock::Interactive { .. } => false,
            PresentationClock::SpringSettling { started_at, rest_ms, .. } => {
                let elapsed_ms = now.0.saturating_sub(started_at.0).max(0) as u64;
                elapsed_ms >= rest_ms
            }
        }
    }

    fn is_committed(&self) -> bool {
        match *self {
            PresentationClock::Timed { .. } => true,
            PresentationClock::Interactive { .. } => false,
            PresentationClock::SpringSettling { commit, .. } => commit,
        }
    }
}

/// Action to dispatch once a Wake-Beneath `InteractiveBack` settles to commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InteractiveAction {
    Close { instance: Instance },
    Press { instance: Instance, handler: HandlerId },
}

/// Active Wake-Beneath Lazy-Commit interactive back/dismiss presentation
/// (`progress = 1.0` resting on top -> `progress = 0.0` fully dismissed).
struct InteractiveBack {
    page: u64,
    top_id: u64,
    top_comp: ComponentId,
    under_id: u64,
    under_comp: ComponentId,
    reduce_motion: bool,
    /// True when the `swipe=` control's action does NOT pop `top` (e.g., opens
    /// a confirmation dialog): rubberbands softly without waking `under` or
    /// fading `top` away, and dispatches `action` on release commit.
    presses_only: bool,
    action: InteractiveAction,
    timing: TimingHalf,
    clock: PresentationClock,
    pairs: Vec<ResolvedFlightPair>,
    carried: Vec<ResolvedCarryPair>,
    active_copies: Vec<SurfaceFlightCopy>,
    from_root_opacity_pinned: bool,
    woke_under: bool,
    dirty: bool,
    last_now: Option<Moment>,
    last_progress: f32,
}

/// Settled interactive commit handed from `apply_page` to `round`'s post-apply
/// phase so `Record` mutation never re-enters an engine `apply` callback.
struct PendingInteractiveCommit {
    top_id: u64,
    under_id: u64,
    action: InteractiveAction,
    carried: Vec<ResolvedCarryPair>,
}

/// External event held in FIFO order while an interactive gesture is active.
struct QueuedExternalEvent {
    kind: EventKind,
    side: Side,
    now: Moment,
}

/// Active timed or interactive opacity fade (and optional native `InPlaceFlight`
/// move) for an in-scene row on a zero-`.riv` empty command-built surface
/// (`presentation="fade"` or `presentation="custom"`, including the plain fade
/// played under Reduce Motion).
struct SurfaceFade {
    page: u64,
    component: ComponentId,
    half: Half,
    /// Captured `environment.reduce_motion` at transition start so mid-flight
    /// toggles leave the running transition undisturbed.
    reduce_motion: bool,
    /// Underlying row kept awake while an entering row fades in so it remains
    /// visible beneath the fading row until `Phase::Idle`.
    under: Option<(u64, ComponentId)>,
    move_spec: Option<SurfaceMoveSpec>,
    from_factor: f32,
    to_factor: f32,
    last_factor: f32,
    last_eased: f32,
    timing: TimingHalf,
    clock: PresentationClock,
    dirty: bool,
    last_now: Option<Moment>,
    completed: bool,
}

const SPRING_REST_TOLERANCE: f64 = 1e-3;
const SPRING_CRITICAL_REST: f64 = 9.233_413_476_451_586;
const SPRING_CRITICAL_EPS: f64 = 1e-4;
const SPRING_MAX_SETTLE_S: f64 = 10.0;
const MAX_RELEASE_VELOCITY: f64 = 25.0;
const SPRING_DEFAULT_SETTLE_STIFFNESS: f64 = 300.0;
const SPRING_DEFAULT_SETTLE_DAMPING: f64 = 30.0;
const SPRING_DEFAULT_SETTLE_MASS: f64 = 1.0;

/// Resolve `(omega0, zeta)` for velocity-injected spring settling from a route's
/// [`TimingCurve`]. CSS `CubicBezier` routes fall back to the default lightly
/// damped settle spring (`k = 300, c = 30, m = 1`) so finger velocity is always
/// preserved on release (spec §5.1).
fn spring_params_from_curve(curve: TimingCurve) -> (f64, f64) {
    match curve {
        TimingCurve::SpringPhysics { stiffness, damping, mass } => {
            let k = f64::from(stiffness).max(1e-6);
            let m = f64::from(mass).max(1e-6);
            let c = f64::from(damping).max(0.0);
            let w = (k / m).sqrt();
            let z = c / (2.0 * (k * m).sqrt());
            (w, z)
        }
        TimingCurve::SpringBounce { duration_ms, bounce } => {
            let dur = (f64::from(duration_ms) / 1000.0).max(1e-4);
            let b = f64::from(bounce).clamp(-0.999, 0.999);
            let z = if b >= 0.0 {
                (1.0 - b).clamp(1e-3, 1e3)
            } else {
                (1.0 / (1.0 + b)).clamp(1e-3, 1e3)
            };
            let w = oscillator_rest(1.0, z) / dur;
            (w, z)
        }
        TimingCurve::CubicBezier(_) => {
            let k = SPRING_DEFAULT_SETTLE_STIFFNESS;
            let m = SPRING_DEFAULT_SETTLE_MASS;
            let c = SPRING_DEFAULT_SETTLE_DAMPING;
            ((k / m).sqrt(), c / (2.0 * (k * m).sqrt()))
        }
    }
}

/// Analytical 3-regime damped harmonic oscillator IVP solver matching
/// `nux-engine/src/motion.rs::spring_eval_ivp` bit-for-bit.
fn spring_eval_ivp(omega0: f64, zeta: f64, x0: f64, v0: f64, t: f64) -> (f64, f64) {
    if !t.is_finite() || t <= 0.0 || !omega0.is_finite() || omega0 <= 0.0 {
        return (x0, v0);
    }
    let z = if zeta.is_finite() && zeta >= 0.0 { zeta } else { 1.0 };
    if z < 1.0 - SPRING_CRITICAL_EPS {
        let wd = omega0 * (1.0 - z * z).sqrt();
        let a = x0;
        let b = (v0 + z * omega0 * x0) / wd;
        let decay = (-z * omega0 * t).exp();
        let (sin_wt, cos_wt) = (wd * t).sin_cos();
        let x = decay * (a * cos_wt + b * sin_wt);
        let v = decay * ((b * wd - z * omega0 * a) * cos_wt - (a * wd + z * omega0 * b) * sin_wt);
        (x, v)
    } else if z > 1.0 + SPRING_CRITICAL_EPS {
        let s = (z * z - 1.0).sqrt();
        let r1 = omega0 / (z + s);
        let gap = 2.0 * omega0 * s;
        let r2 = r1 + gap;
        let e1 = (-r1 * t).exp();
        let em = (-gap * t).exp_m1();
        let k = (r1 * x0 + v0) / gap;
        let x = e1 * (x0 - k * em);
        let v = e1 * (v0 + r2 * k * em);
        (x, v)
    } else {
        let a = x0;
        let b = v0 + omega0 * x0;
        let decay = (-omega0 * t).exp();
        let x = decay * (a + b * t);
        let v = decay * (v0 - omega0 * b * t);
        (x, v)
    }
}

/// Conservative rest time in seconds for an IVP damped harmonic oscillator to
/// satisfy `|x(tau)| < 1e-3` and `|v(tau)| < 1e-3` for all `tau >= t`, bounded
/// by [`SPRING_MAX_SETTLE_S`] (matching `nux-engine/src/motion.rs::spring_ivp_rest_time`).
fn spring_ivp_rest_time(omega0: f64, zeta: f64, x0: f64, v0: f64) -> f64 {
    if x0.abs() < SPRING_REST_TOLERANCE && v0.abs() < SPRING_REST_TOLERANCE {
        return 0.0;
    }
    if !omega0.is_finite() || omega0 <= 0.0 || !zeta.is_finite() || zeta <= 0.0 {
        return SPRING_MAX_SETTLE_S;
    }
    let tol = SPRING_REST_TOLERANCE;
    if zeta < 1.0 - SPRING_CRITICAL_EPS {
        let wd = omega0 * (1.0 - zeta * zeta).sqrt();
        let a = x0;
        let b = (v0 + zeta * omega0 * x0) / wd;
        let env_x = a.hypot(b);
        let env_v = (b * wd - zeta * omega0 * a).hypot(a * wd + zeta * omega0 * b);
        let m = env_x.max(env_v);
        if m <= tol {
            return 0.0;
        }
        ((m / tol).ln() / (zeta * omega0)).clamp(0.0, SPRING_MAX_SETTLE_S)
    } else if zeta > 1.0 + SPRING_CRITICAL_EPS {
        let s = (zeta * zeta - 1.0).sqrt();
        let r1 = omega0 / (zeta + s);
        let gap = 2.0 * omega0 * s;
        let r2 = r1 + gap;
        let c2 = -(r1 * x0 + v0) / gap;
        let c1 = x0 - c2;
        let env_at = |t: f64| -> f64 {
            let e1 = (-r1 * t).exp();
            let e2 = (-r2 * t).exp();
            let bx = c1.abs() * e1 + c2.abs() * e2;
            let bv = (r1 * c1.abs()) * e1 + (r2 * c2.abs()) * e2;
            bx.max(bv)
        };
        if env_at(0.0) <= tol {
            return 0.0;
        }
        let m = (c1.abs() + c2.abs()).max(r1 * c1.abs() + r2 * c2.abs());
        let mut hi = ((m / tol).ln() / r1).clamp(0.0, SPRING_MAX_SETTLE_S);
        let mut lo = 0.0;
        for _ in 0..32 {
            let mid = 0.5 * (lo + hi);
            if env_at(mid) <= tol {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    } else {
        let a = x0;
        let b = v0 + omega0 * x0;
        let env_at = |t: f64| -> f64 {
            let decay = (-omega0 * t).exp();
            let bx = decay * (a.abs() + b.abs() * t);
            let bv = decay * (v0.abs() + (omega0 * b).abs() * t);
            bx.max(bv)
        };
        if env_at(0.0) <= tol {
            return 0.0;
        }
        let mut hi = 1.0 / omega0;
        while hi < SPRING_MAX_SETTLE_S && env_at(hi) > tol {
            hi = (hi * 2.0).min(SPRING_MAX_SETTLE_S);
        }
        let mut lo = 0.0;
        for _ in 0..32 {
            let mid = 0.5 * (lo + hi);
            if env_at(mid) <= tol {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    }
}

fn oscillator_remaining(w: f64, z: f64, t: f64) -> f64 {
    if !t.is_finite() || t <= 0.0 || !w.is_finite() || w <= 0.0 {
        return 1.0;
    }
    let z = if z.is_finite() && z >= 0.0 { z } else { 1.0 };
    if z < 1.0 - SPRING_CRITICAL_EPS {
        let wd = w * (1.0 - z * z).sqrt();
        let decay = (-z * w * t).exp();
        let (sin_wt, cos_wt) = (wd * t).sin_cos();
        decay * (cos_wt + (z * w / wd) * sin_wt)
    } else if z > 1.0 + SPRING_CRITICAL_EPS {
        let s = (z * z - 1.0).sqrt();
        let r1 = w / (z + s);
        let gap = 2.0 * w * s;
        let e1 = (-r1 * t).exp();
        let em = (-gap * t).exp_m1();
        let k = r1 / gap;
        e1 * (1.0 - k * em)
    } else {
        (-w * t).exp() * (1.0 + w * t)
    }
}

fn oscillator_rest(w: f64, z: f64) -> f64 {
    if !(w > 0.0 && z > 0.0) || !w.is_finite() || !z.is_finite() {
        return f64::INFINITY;
    }
    let below = 1.0 - z * z;
    if z < 1.0 && below > 0.0 {
        let reach = 1.0 / below.sqrt();
        SPRING_CRITICAL_REST.min((reach / SPRING_REST_TOLERANCE).ln()) / (z * w)
    } else if z > 1.0 && -below > 0.0 {
        let s = (-below).sqrt();
        let a = w / (z + s);
        let gap = 2.0 * w * s;
        let reach = (a + gap) / gap;
        let mut t = SPRING_CRITICAL_REST.min((reach / SPRING_REST_TOLERANCE).ln()) / a;
        for _ in 0..64 {
            let slope = a * (a + gap) / gap * (-a * t).exp() * (-gap * t).exp_m1();
            if !(slope < 0.0) {
                break;
            }
            let step = (oscillator_remaining(w, z, t) - SPRING_REST_TOLERANCE) / slope;
            t -= step;
            if step.abs() <= t * 1e-15 {
                break;
            }
        }
        t
    } else {
        SPRING_CRITICAL_REST / w
    }
}

/// Evaluate a [`TimingHalf`] curve at `elapsed_ms` (unclamped on springs so
/// underdamped curves overshoot naturally past `1.0`), matching
/// `nux-engine/src/motion.rs::spring_evaluate` and
/// `nux-machine/src/view.rs::timing_progress` bit-for-bit.
fn eval_timing_half(elapsed_ms: u64, duration_ms: u32, curve: TimingCurve) -> f32 {
    if duration_ms == 0 || elapsed_ms >= u64::from(duration_ms) {
        return 1.0;
    }
    if elapsed_ms == 0 {
        return 0.0;
    }
    let factor = (elapsed_ms as f64) / (duration_ms as f64);
    match curve {
        TimingCurve::CubicBezier(c) => cubic_bezier_ease(c, (factor as f32).clamp(0.0, 1.0)),
        TimingCurve::SpringBounce { bounce, .. } => {
            let b = f64::from(bounce).clamp(-0.999, 0.999);
            let z = if b >= 0.0 { (1.0 - b).clamp(1e-3, 1e3) } else { (1.0 / (1.0 + b)).clamp(1e-3, 1e3) };
            let rest = oscillator_rest(1.0, z);
            let end_val = 1.0 - oscillator_remaining(1.0, z, rest);
            let val = 1.0 - oscillator_remaining(1.0, z, factor * rest);
            if end_val.abs() > 1e-12 { (val / end_val) as f32 } else { factor as f32 }
        }
        TimingCurve::SpringPhysics { stiffness, damping, mass } => {
            let k = f64::from(stiffness).max(1e-6);
            let m = f64::from(mass).max(1e-6);
            let c = f64::from(damping).max(0.0);
            let w = (k / m).sqrt();
            let z = c / (2.0 * (k * m).sqrt());
            let t = (elapsed_ms as f64) / 1000.0;
            if t >= oscillator_rest(w, z) {
                return 1.0;
            }
            (1.0 - oscillator_remaining(w, z, t)) as f32
        }
    }
}

impl SurfaceFade {
    fn eased_at(&self, now: Moment) -> f32 {
        self.clock.eval_at(now, self.timing.curve).0
    }

    fn factor_at(&self, now: Moment) -> f32 {
        let eased = self.eased_at(now);
        (self.from_factor + (self.to_factor - self.from_factor) * eased).clamp(0.0, 1.0)
    }

    fn is_done(&self, now: Moment) -> bool {
        self.clock.is_done(now)
    }

    fn is_committed(&self) -> bool {
        self.clock.is_committed()
    }
}

/// Sample a standard CSS `cubic-bezier(x1, y1, x2, y2)` easing curve at `t` in
/// `[0.0, 1.0]` using monotone bisection (`0 <= x1, x2 <= 1`).
fn cubic_bezier_ease(curve: [f32; 4], t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let [x1, y1, x2, y2] = curve;
    let eval = |p1: f32, p2: f32, u: f32| -> f32 {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * p1 + 3.0 * inv * u * u * p2 + u * u * u
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = 0.5 * (lo + hi);
        if eval(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    eval(y1, y2, 0.5 * (lo + hi))
}

fn should_queue_behind_interactive(kind: &EventKind) -> bool {
    !matches!(
        kind,
        EventKind::Environment { .. }
            | EventKind::Place { .. }
            | EventKind::Carried { .. }
            | EventKind::PresentationEnd { .. }
    )
}

fn locale_is_rtl(locale: &str) -> bool {
    let lang = locale
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(lang.as_str(), "ar" | "he" | "iw" | "fa" | "ur" | "ps" | "yi" | "dv")
}

/// Locate the index of the nested component node matching `path` (from route
/// root down to leaf step) inside `nested`.
fn find_nested_by_path(nested: &[Nested], path: &[nux_machine::Step]) -> Option<usize> {
    let mut parent: Option<u32> = None;
    let mut current: Option<usize> = None;
    for step in path {
        let idx = nested.iter().position(|n| n.parent == parent && &n.step == step)?;
        parent = Some(u32::try_from(idx).ok()?);
        current = Some(idx);
    }
    current
}

/// Summary of engine ID allocations (`Create.id`, `Play.motion`,
/// `PlayFollow.motion`) and referenced definition IDs inside a row's currently
/// held empty-surface operations.
#[derive(Default)]
struct SurfaceHeldMeta {
    min_alloc: Option<u64>,
    max_alloc: u64,
    has_move: bool,
    refs: BTreeSet<u64>,
}

impl SurfaceHeldMeta {
    fn record_alloc(&mut self, id: u64) {
        self.min_alloc = Some(self.min_alloc.map_or(id, |cur| cur.min(id)));
        self.max_alloc = self.max_alloc.max(id);
    }
}

/// Logical coordinates of an open engine-drawn `select` dropdown menu.
#[derive(Clone, Debug, PartialEq)]
struct OpenSelect {
    instance: u64,
    machine_path: Vec<Step>,
    engine_path: Vec<Step>,
    select_object: primer_plan::ObjectId,
}

/// Where a row came to its native page, read from the stack of the step
/// that presented it: the row that was on top of the page as the step
/// began, none when the page arrived in the same step, and whether the row
/// is the top of the page the step left. A row that arrived beneath
/// another in one step is mounted asleep and plays nothing.
#[derive(Clone, Copy, Debug)]
struct Arrival {
    over: Option<Instance>,
    top: bool,
}

/// How a row left its native page, read from the stack of the step that
/// popped it.
#[derive(Clone, Copy, Debug)]
enum Exit {
    /// It was the page's top row and the only one to leave, and none
    /// arrived: it leaves back to `to`, the row on top now.
    Back(Instance),
    /// It was the top of several rows of the page that left at once: it
    /// plays the plain fade over the row on top now.
    Several,
    /// It was beneath the top, or a row arrived in its place: that row's
    /// step plays, and this one plays nothing.
    Under,
}

/// The step a row plays, as [`Session::write_phase`] chose it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Played {
    /// Nothing: it comes and goes at once.
    Cut,
    /// The plain fade, step 1 of its machine.
    Fade,
    /// Its step over `beneath`, the component of the row `other`: forward
    /// as it arrives over `other`, back as it leaves to show `other`.
    Move { other: Instance, beneath: ComponentId, back: bool },
    /// With Reduce Motion on, the plain fade of a step over `beneath` that
    /// carries a living instance between this row and `other`: the step is
    /// begun and ended at once, so the instance is carried, and then the
    /// row fades.
    Carry { other: Instance, beneath: ComponentId, back: bool },
}

/// Entering and exiting durations (in milliseconds) for a presentation row step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentationDurations {
    pub entering_ms: u32,
    pub exiting_ms: u32,
}

/// The step a row of a native page plays, as a host reads it to play it
/// ([`Session::row_step`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowStep {
    /// Nothing: its calls are one batch with no wait.
    Cut,
    /// The plain fade, each half lasting as long as its `PresentationTiming` says.
    Fade(PresentationDurations),
    /// A custom shared-element transition between this row and `other`.
    Move { other: u64, length_ms: u32 },
    /// With Reduce Motion on, a plain fade of a step that still carries a
    /// living `transferable` instance between this row and `other`.
    FadeCarrying { halves: PresentationDurations, other: u64 },
}

/// A row drawn inside a native page that has left the stack while the
/// page is still shown: the page's one hold for rows that have left. It
/// stays mounted, and what was held for it when it left is applied in the
/// page's next round, so its artboard has what its fields and its size
/// say, the engine drawing its inputs' text among it; after that nothing
/// more is written to it but its phase and its page's size, so it can play
/// its leaving. It has no islands, and a person's act in one of its fields
/// is dropped. The host says when it has left ([`Session::left`]), and the
/// page's next round removes it, its fields with it. When the page goes, it
/// goes with the page.
struct Leaving {
    /// The page's bottom entry.
    page: u64,
    /// The entries of its page beneath it as it left, still shown: it is
    /// drawn over each until it is removed, so none is the top of the page
    /// meanwhile ([`Session::on_top`]).
    beneath: Vec<Instance>,
    /// The component it shows.
    component: ComponentId,
    /// How its route presented it, read from the stack as it left: a
    /// `none` row holds no phase ([`Session::write_phase`]).
    presented: primer_plan::Presentation,
    /// Per-route `presentation-timing=` captured when this row left, if any.
    timing: Option<PresentationTiming>,
    /// How it left: what a `custom` row plays as it goes.
    exit: Exit,
    /// What is held for it and not yet applied: what was held when it
    /// left, then its phase and size writes.
    held: Vec<Operation>,
    /// Sequence numbers matching `held` on empty surfaces.
    held_seq: Vec<u64>,
    /// Engine ID allocation bounds and referenced definition IDs among `held`
    /// on empty surfaces, used by [`Session::apply_page`] to flush any earlier
    /// waiting sibling or orphaned parentless defs first.
    held_refs: SurfaceHeldMeta,
    /// Empty-surface last `InstanceView` snapshot captured when this row left
    /// (and refreshed if a `presentation="move"` carry moves a transferable
    /// subtree out of it before removal), lowered into teardown ops when `left`
    /// becomes true.
    last_view: Option<InstanceView>,
    /// When an entering empty-surface fade is interrupted mid-entrance by a
    /// pop, stores its current eased opacity factor so the subsequent
    /// `Phase::Exiting` fades monotonically from that level down to `0.0`
    /// without freezing or flashing to `1.0`.
    interrupted_factor: Option<f32>,
    /// Whether the host has said it has left.
    left: bool,
}

/// Where a row of a native page is ([`Session::row_at`]): the page's
/// bottom entry, the component of a row that has left, and how its route
/// presents it, which is its style: `none`, `fade` or `move`. A component
/// carries a fade when any `fade` or `move` row presents it, so a `none`
/// row of that component cuts all the same.
struct RowAt {
    page: Instance,
    left: Option<ComponentId>,
    presented: primer_plan::Presentation,
    timing: Option<PresentationTiming>,
}

/// One presentation, by its identity: one instance, presented by one
/// Journey of its session. A record numbers its instances from the start
/// and never reuses a number, and each start that makes a record begins
/// the next Journey, so within a session no two presentations share both.
/// What is shown is read by it ([`Session::presented`]), and a driver stands
/// for one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presentation {
    /// The Journey that presented it: the session's count of Journeys
    /// started, when it was presented.
    pub journey: u64,
    /// The instance, as the record numbers it.
    pub instance: u64,
}

/// One presentation of what is shown, as a host reads it to show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown<'a> {
    /// Its identity, which no other presentation of the session has.
    pub presentation: Presentation,
    /// The name of its route.
    pub route: &'a str,
    /// How its route is presented.
    pub presented_as: primer_plan::Presentation,
}

/// What a swipe down on a presentation does, as its row of the stack says:
/// not said, nothing, or a press of the control with this id. A
/// presentation of a plan with `routes` has its swipe not said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeDown<'a> {
    Unsaid,
    None,
    Control(&'a str),
}

/// The stack of `record`, bottom first: the instances it presents, from
/// its presented stack in a plan with `routes` and from its router's value
/// in a plan with a router. Empty with no record.
pub(crate) fn on_stack(record: Option<&Record>) -> Vec<OnStack> {
    record.map(Record::stack).unwrap_or_default()
}

/// The bottom entry of the native page `instance` is drawn in, on `stack`
/// (bottom first), as [`page::bottom`] says: itself for a native page's
/// own entry, and none when it is not on `stack`.
pub(crate) fn native_page(t: &Tables, stack: &[OnStack], instance: Instance) -> Option<Instance> {
    let at = stack.iter().position(|one| one.instance == instance)?;
    stack.get(page::bottom(t, stack, at)?).map(|one| one.instance)
}

/// Overlay z-index for an in-page row drawn over its native page's bottom
/// entry on a shared empty command-built surface, or `None` for the bottom
/// entry itself. Uses a page-relative positive offset clamped to `1..=16_777_215`
/// (`(1 << 24) - 1`) so it never overflows `u32` and stays lossless in `f32`/`i32`.
pub(crate) fn overlay_row_z(t: &Tables, stack: &[OnStack], instance: Instance) -> Option<u32> {
    let bottom = native_page(t, stack, instance)?;
    if bottom == instance {
        return None;
    }
    Some(instance.0.saturating_sub(bottom.0).clamp(1, (1 << 24) - 1) as u32)
}

/// Collect engine-space root `LayoutComponent` and `LayoutCssStyle` IDs for an
/// empty-surface overlay row `instance` from `view`, mapped through `id_remaps`.
pub(crate) fn overlay_root_ids_in_engine_space(
    plan: &Plan,
    stack: &[OnStack],
    view: &View,
    id_remaps: &BTreeMap<u64, IdRemap>,
    instance: Instance,
) -> (Vec<u64>, Vec<u64>) {
    let t = plan.tables();
    let Some(comp) = stack
        .iter()
        .find(|one| one.instance == instance)
        .and_then(|one| Stacked::component(one, t))
    else {
        return (Vec::new(), Vec::new());
    };
    let iv = view
        .instances
        .iter()
        .find(|one| one.instance == instance)
        .or_else(|| view.left.iter().find(|left| left.presented.instance == instance).map(|left| &left.view));
    let Some(iv) = iv else {
        return (Vec::new(), Vec::new());
    };
    let (mut boxes, mut styles) = surface_row_root_box_and_style_ids(plan, comp, iv);
    if !id_remaps.is_empty() {
        let bottom = native_page(t, stack, instance).map_or(instance.0, |b| b.0);
        if let Some(remap) = id_remaps.get(&bottom) {
            for id in &mut boxes {
                *id = remap.to_engine(*id);
            }
            for id in &mut styles {
                *id = remap.to_engine(*id);
            }
        }
    }
    (boxes, styles)
}

/// Whether `held`, what is held for an instance, mounts its row of the
/// page ([`starting`]): the session's one word on whether a round has
/// mounted the row yet.
fn mounts(held: &[Operation]) -> bool {
    held.iter().any(|operation| matches!(operation, Operation::MountFrom { .. }))
}

/// The entries of the native page whose bottom entry is `bottom`, on
/// `stack`, bottom first, as [`page::top`] says: none when `bottom` is not
/// on `stack`.
pub(crate) fn page_entries(t: &Tables, stack: &[OnStack], bottom: Instance) -> Vec<Instance> {
    let Some(at) = stack.iter().position(|one| one.instance == bottom) else {
        return Vec::new();
    };
    let top = page::top(t, stack, at).unwrap_or(at);
    stack.get(at..=top).unwrap_or_default().iter().map(|one| one.instance).collect()
}

/// The name of the route an instance on the stack shows and how that route
/// is presented: from the plan's routes, or from its router's own table.
fn route_of(t: &Tables, shown: nux_machine::Shown) -> Option<(&str, primer_plan::Presentation)> {
    match shown {
        nux_machine::Shown::Route(route) => t.routes.get(route.index()).and_then(|row| Some((t.string(row.name)?, row.presentation))),
        nux_machine::Shown::Entry(route) => t.stack_routes.get(route.index()).and_then(|row| Some((t.string(row.name)?, row.presentation))),
    }
}

fn route_timing(t: &Tables, shown: nux_machine::Shown) -> Option<PresentationTiming> {
    match shown {
        nux_machine::Shown::Route(_) => None,
        nux_machine::Shown::Entry(route) => t.stack_routes.get(route.index()).and_then(|row| row.timing),
    }
}

/// Typed optional payload carried by an outbound `<scene3d>` script event
/// (`event_core_type == 63101`) in a driver round.
#[derive(Clone, Debug, PartialEq)]
pub enum ReportedScriptPayload<'a> {
    None,
    Number(f64),
    Bool(bool),
    Text(&'a str),
}

/// One report of a driver round, as the session hears it: the local id of
/// the listener's target when a listener raised it, the event's name when
/// it has one in UTF-8, the hosts its path leads through, from the page to
/// the artboard the listener is in, the presentation's row of the page
/// first, the field's whole text when the listener is on a text field, and
/// any outbound `<scene3d>` script event payload.
#[derive(Clone, Debug, PartialEq)]
pub struct Reported<'a> {
    pub listener_target: Option<usize>,
    pub created_id: Option<u64>,
    pub event: Option<&'a str>,
    pub path: Vec<Segment>,
    pub text: Option<&'a str>,
    pub script_event: Option<ReportedScriptPayload<'a>>,
}

impl<'a> Reported<'a> {
    /// A committed swipe reported by the engine's `DragSource` on `target`
    /// (loaded local id or command-created object id) along `path`, heard as
    /// the matching `swiperight=` or `swipeleft=` handler in [`Session::round`].
    pub fn swipe(target: SwipeTarget, direction: SwipeDirection, path: Vec<Segment>) -> Self {
        match target {
            SwipeTarget::Loaded(local_id) => Self {
                listener_target: Some(local_id as usize),
                created_id: None,
                event: Some(direction.event()),
                path,
                text: None,
                script_event: None,
            },
            SwipeTarget::Created(id) => Self {
                listener_target: None,
                created_id: Some(id),
                event: Some(direction.event()),
                path,
                text: None,
                script_event: None,
            },
        }
    }

    /// A tap reported by the engine on a pressable element (`target`: a loaded
    /// box's local id or a command-created object's id) along `path`, heard as
    /// the element's `press=` handler in [`Session::round`].
    pub fn press(target: PressTarget, path: Vec<Segment>) -> Self {
        match target {
            PressTarget::Loaded(local_id) => Self {
                listener_target: Some(local_id as usize),
                created_id: None,
                event: Some(TAP_EVENT),
                path,
                text: None,
                script_event: None,
            },
            PressTarget::Created(id) => Self {
                listener_target: None,
                created_id: Some(id),
                event: Some(TAP_EVENT),
                path,
                text: None,
                script_event: None,
            },
        }
    }
}

/// One island of a presentation as the session holds it, so a host can
/// borrow its engine path: the path's segments and, beside them in path
/// order, the row keys of the lists it passes, each key's bytes its own.
pub struct HeldIsland {
    pub presentation: Presentation,
    segments: Vec<NuxMachineScenePathSegment>,
    /// Each row key's bytes, held only so `rows` may point into them;
    /// neither is changed once made.
    _keys: Vec<Vec<u8>>,
    rows: Vec<NuxMachineSceneRowKey>,
    /// The box's loaded local id or command-created id in the artboard the
    /// path leads to.
    pub r#box: SceneTarget,
    pub field: SceneTarget,
    pub placeholder: Option<SceneTarget>,
    pub kind: u8,
    pub control_kind: u8,
    pub autofocus: bool,
    pub autocomplete: u8,
    pub return_key: u8,
    pub state: IslandState,
}

impl HeldIsland {
    /// `located` island of `presentation`, its path held as the engine's
    /// segments and row keys, together with its live evaluated [`IslandState`].
    fn of(presentation: Presentation, located: LocatedIsland) -> Option<HeldIsland> {
        let island = located.island;
        let segments = island.path.iter().map(NuxMachineScenePathSegment::of).collect::<Option<Vec<_>>>()?;
        let (at, keys): (Vec<NuxMachineScenePathSegment>, Vec<Vec<u8>>) =
            island.path.into_iter().zip(&segments).filter_map(|(segment, at)| Some((*at, segment.key?))).unzip();
        let rows = at
            .iter()
            .zip(&keys)
            .map(|(at, key)| NuxMachineSceneRowKey { artboard_global_id: at.artboard_global_id, host_local_id: at.local_id, key: NuxMachineBytes::of(key) })
            .collect();
        Some(HeldIsland {
            presentation,
            segments,
            _keys: keys,
            rows,
            r#box: island.r#box,
            field: island.field,
            placeholder: island.placeholder,
            kind: island.kind,
            control_kind: island.control_kind,
            autofocus: island.autofocus,
            autocomplete: island.autocomplete,
            return_key: island.return_key,
            state: located.state,
        })
    }

    /// The object `target` in the artboard the island's path leads to,
    /// borrowing the path and row keys the session holds.
    pub fn object(&self, target: SceneTarget) -> NuxMachineSceneObject {
        let (local_id, created_id, object_kind) = match target {
            SceneTarget::Loaded(local_id) => (usize::try_from(local_id).unwrap_or(usize::MAX), 0, 0),
            SceneTarget::Created(id) => (0, id, 2),
        };
        NuxMachineSceneObject {
            struct_size: u32::try_from(size_of::<NuxMachineSceneObject>()).unwrap_or(u32::MAX),
            local_id,
            path: if self.segments.is_empty() { core::ptr::null() } else { self.segments.as_ptr() },
            path_len: self.segments.len(),
            row_keys: if self.rows.is_empty() { core::ptr::null() } else { self.rows.as_ptr() },
            row_key_count: self.rows.len(),
            created_id,
            object_kind,
        }
    }
}

/// One engine-drawn `input` (`appearance="custom"`) of a presentation as the
/// session holds it (top presentation only, matching [`HeldIsland`]).
pub struct HeldDrawnField {
    pub presentation: Presentation,
    segments: Vec<NuxMachineScenePathSegment>,
    _keys: Vec<Vec<u8>>,
    rows: Vec<NuxMachineSceneRowKey>,
    pub r#box: SceneTarget,
    pub field: SceneTarget,
    pub placeholder: Option<SceneTarget>,
    pub kind: u8,
    pub autofocus: bool,
    pub autocomplete: u8,
    pub return_key: u8,
}

impl HeldDrawnField {
    fn of(presentation: Presentation, drawn: DrawnField) -> Option<HeldDrawnField> {
        let segments = drawn.path.iter().map(NuxMachineScenePathSegment::of).collect::<Option<Vec<_>>>()?;
        let (at, keys): (Vec<NuxMachineScenePathSegment>, Vec<Vec<u8>>) =
            drawn.path.into_iter().zip(&segments).filter_map(|(segment, at)| Some((*at, segment.key?))).unzip();
        let rows = at
            .iter()
            .zip(&keys)
            .map(|(at, key)| NuxMachineSceneRowKey { artboard_global_id: at.artboard_global_id, host_local_id: at.local_id, key: NuxMachineBytes::of(key) })
            .collect();
        Some(HeldDrawnField {
            presentation,
            segments,
            _keys: keys,
            rows,
            r#box: drawn.r#box,
            field: drawn.field,
            placeholder: drawn.placeholder,
            kind: drawn.kind,
            autofocus: drawn.autofocus,
            autocomplete: drawn.autocomplete,
            return_key: drawn.return_key,
        })
    }

    pub fn object(&self, target: SceneTarget) -> NuxMachineSceneObject {
        let (local_id, created_id, object_kind) = match target {
            SceneTarget::Loaded(local_id) => (usize::try_from(local_id).unwrap_or(usize::MAX), 0, 0),
            SceneTarget::Created(id) => (0, id, 2),
        };
        NuxMachineSceneObject {
            struct_size: u32::try_from(size_of::<NuxMachineSceneObject>()).unwrap_or(u32::MAX),
            local_id,
            path: if self.segments.is_empty() { core::ptr::null() } else { self.segments.as_ptr() },
            path_len: self.segments.len(),
            row_keys: if self.rows.is_empty() { core::ptr::null() } else { self.rows.as_ptr() },
            row_key_count: self.rows.len(),
            created_id,
            object_kind,
        }
    }
}

/// What a person's act in a platform control over an island reports through
/// the door ([`Delivery::control`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control<'a> {
    Change(&'a str),
    Submit,
    Press,
    Toggle(bool),
    Slide(f64),
    Select(&'a str),
}

/// What one report came to ([`Session::heard_report`]).
enum Came {
    /// Heard and stepped.
    Stepped,
    /// No handler hears it: passed over.
    Unheard,
    /// The instance is no longer presented.
    Gone,
}

impl Session {
    /// Open the plan written as `plan`, and hold it with no record, in a world
    /// the host has said nothing of yet ([`World::new`]). The plan is loaded as
    /// Open a cloud-synced session on `plan` as a phone's host loads it: it
    /// performs every extern the plan names and provides no named feature, and
    /// the plan must be a client's, admitted ([`nux_machine::load_plan`]).
    /// Returns the session and the plan's name, or why the bytes were refused.
    pub fn open(plan: &[u8]) -> Result<(Session, u64), Refused> {
        Self::open_with_mode(plan, false, PlanLimits::experience())
    }

    /// Open a standalone session on `plan` with no Nuxie cloud service: runs
    /// the state machine and local persistence (`Counts`, `Marks`, `Known`,
    /// `persist` slots) with zero server outbox recording, retires dispatched
    /// client sends locally, and refuses `server` externs or cloud-sync calls
    /// with [`Status::ServerUnavailable`].
    pub fn open_standalone(plan: &[u8]) -> Result<(Session, u64), Refused> {
        Self::open_with_mode(plan, true, PlanLimits::experience())
    }

    /// Open a standalone session on a `profile = "app"` plan using raised
    /// structural limits ([`PlanLimits::app`]).
    pub fn open_standalone_app(plan: &[u8]) -> Result<(Session, u64), Refused> {
        Self::open_with_mode(plan, true, PlanLimits::app())
    }

    /// Open a cloud-synced session reusing an already-decoded [`OpenedPlan`].
    pub fn open_plan(plan: &OpenedPlan) -> Result<(Session, u64), Refused> {
        if plan.app_profile {
            return Err(Refused::AppProfileRequiresStandalone);
        }
        Self::from_arc_plan(std::sync::Arc::clone(&plan.plan), std::sync::Arc::clone(&plan.event_starts), false)
    }

    /// Open a standalone session reusing an already-decoded [`OpenedPlan`].
    pub fn open_plan_standalone(plan: &OpenedPlan) -> Result<(Session, u64), Refused> {
        Self::from_arc_plan(std::sync::Arc::clone(&plan.plan), std::sync::Arc::clone(&plan.event_starts), true)
    }

    /// Returns the original global asset ordinals (`0..self.assets().len()`)
    /// required by `route` (including routes reachable via `Presentation::in_scene()`
    /// transitions), or `None` when `route` is not declared by this plan.
    ///
    /// When a plan declares multiple routes sharing the same name, unions the
    /// asset dependencies of every matching route component conservatively.
    pub fn scene_screen_assets(&self, route: &str) -> Option<Vec<usize>> {
        let components = self.plan.route_components(route);
        if components.is_empty() {
            return None;
        }
        Some(self.plan.scene_screen_assets_for_components(&components, true))
    }

    /// How many event start entries this session's plan declares (aligned with
    /// `Tables::starts()`), in O(1).
    pub fn start_count(&self) -> usize {
        self.event_starts.len()
    }

    /// The [`EntryId`] of the `start_index`-th event start entry (`None` when
    /// `start_index` is out of range), in O(1).
    pub fn start_entry_id(&self, start_index: usize) -> Option<EntryId> {
        self.event_starts.get(start_index).copied()
    }

    /// The `index`-th event start entry (`None` when `index` is out of range),
    /// in O(1).
    pub fn start_event(&self, index: usize) -> Option<primer_plan::Start<'_>> {
        let entry_id = self.start_entry_id(index)?;
        start_event_for(&self.plan, entry_id)
    }

    /// Returns whether the `start_index`-th event start entry may depend on
    /// server answers (`None` when `start_index` is out of range).
    pub fn start_entry_requires_server_answers(&self, start_index: usize) -> Option<bool> {
        let entry_id = self.start_entry_id(start_index)?;
        Some(self.plan.entry_requires_server_answers(entry_id))
    }

    /// Returns whether every server answer / server read required to start the
    /// `start_index`-th event start entry is currently satisfied by the
    /// session's loaded server answer and `Held` read answers (`None` when
    /// `start_index` is out of range).
    ///
    /// - Always normalizes and validates the session's exact effective `Held`
    ///   set (`Session::held()` / `Held::is_valid`, matching `nux_machine::begin`)
    ///   first, returning `Some(false)` for malformed held answers even on
    ///   client-only entries.
    /// - Client-ready entries (`!requires_server_answers`) with a valid held set
    ///   return `Some(true)`.
    /// - Entries with malformed metadata or non-read server dependencies
    ///   (such as `Place::Server` starts, `count(...)` facts, server resources,
    ///   or server externs) require a live [`Delivery::answer`] for the current
    ///   plan (`server_answer_received`).
    /// - For zero-parameter entries, dry-runs `nux-machine`'s real startup path
    ///   (`Record::make` + `step`, or `step_local_restore` when joining an open
    ///   restored standalone checkpoint) against a throwaway copy so genuine
    ///   initialization faults, branch-sensitive writes, task schedules (such as
    ///   `after(next 18:00, ...)`), per-step task semantics, and active server
    ///   read status match actual `start()` with zero static drift. For
    ///   parameterized entries, validates `Record::make` and conservatively
    ///   checks startup read invalidation.
    pub fn start_entry_server_reads_ready(&self, start_index: usize) -> Option<bool> {
        let entry_id = self.start_entry_id(start_index)?;
        let t = self.plan.tables();
        let entry_row = t.entries.get(entry_id.index())?;

        // Match `Session::held()` exactly (including `world.held` deduplication),
        // borrowing `device.held()` with zero clones when `world.held` is empty.
        let merged;
        let held = if self.world.held.answers.is_empty() {
            self.device.held()
        } else {
            merged = self.held();
            &merged
        };
        if !held.is_valid(t) {
            return Some(false);
        }

        let (clock_dependent_resources, future_time_of_day_resources) =
            self.world.clock_resource_masks(&self.plan);
        let deps = self.plan.entry_server_dependencies_with_clock_resources(
            entry_id,
            &clock_dependent_resources,
            &future_time_of_day_resources,
        );
        if !deps.requires_server_answers {
            return Some(true);
        }
        if deps.malformed {
            return Some(false);
        }
        if deps.has_non_read_server_dependency && !self.server_answer_received {
            return Some(false);
        }
        if deps.server_reads.is_empty()
            && deps.conditional_reads_with_non_read_deps.is_empty()
            && !deps.has_server_mutation
        {
            return Some(true);
        }

        let Some(params) = t.params(entry_row.action) else {
            return Some(false);
        };
        let entry_side = match entry_row.starts {
            primer_plan::Place::Client => Side::Client,
            primer_plan::Place::Server => Side::Server,
        };
        let probe_now = self.world.probe_now(self.now);
        let has_pending_server_mutation = |rec: &Record| -> bool {
            rec.mutations().iter().any(|m| {
                m.out
                    .iter()
                    .map(|o| o.ext)
                    .chain(m.waiting.iter().map(|w| w.ext))
                    .any(|ext| {
                        t.externs
                            .get(ext.index())
                            .is_none_or(|row| row.place != primer_plan::Place::Client)
                    })
            })
        };
        let mut watch_active_reads: Vec<ReadId> = deps.clock_arg_reads.clone();
        if !self.server_answer_received {
            for &read_id in &deps.conditional_reads_with_non_read_deps {
                if !watch_active_reads.contains(&read_id) {
                    watch_active_reads.push(read_id);
                }
            }
        }

        // Standalone restored checkpoint path: `Session::start_with_trigger`
        // joins an open `disk.given` record via `Arrive` + abandoned-call
        // settlement instead of creating a fresh record. Dry-run that exact
        // join path and fail closed if any server call, queued server mutation,
        // mid-step non-current/pending server read, active watched read, fault,
        // server extern, clock-dependent startup action, or armed/due
        // server-affecting task (including rearmed keyed Change tasks) exists.
        if self.standalone
            && self.device.alive.copy.is_none()
            && let Some(saved) = self.device.disk.given.as_ref()
            && let Ok(saved_record) = Record::load(&self.plan, saved.clone())
            && saved_record.ended().is_none()
            && saved_record.plan() == self.plan.name()
            && saved_record.entry() == Some(entry_id)
            && self.device.disk.ended != Some((saved_record.id(), saved_record.generation()))
        {
            if (saved_record.owed().entry.is_some() && !params.is_empty())
                || deps.has_clock_dependent_startup_action
            {
                return Some(false);
            }
            let mut restored_watch_tasks: Vec<primer_plan::TaskId> = Vec::new();
            for (idx, &affects_server) in deps.server_affecting_tasks.iter().enumerate() {
                if affects_server {
                    let Ok(id) = u32::try_from(idx) else {
                        return Some(false);
                    };
                    restored_watch_tasks.push(primer_plan::TaskId(id));
                }
            }
            let arrive_now = Moment(probe_now.0.max(saved_record.now().map_or(0, |m| m.0)));
            let Some(known) = self.world.known(&self.plan, arrive_now) else {
                return Some(false);
            };
            let mut items = nux_machine::holders_items(t, &known);
            self.merge_host_resource_items(&mut items, arrive_now);
            let abandoned = pending_calls(&saved_record);
            let generation = saved_record.generation();
            let view = View {
                instances: Vec::new(),
                left: Vec::new(),
                environment: self.device.alive.view.environment.clone(),
                shared_surface: self.device.alive.view.shared_surface,
            };
            let arrive_event = Event {
                now: arrive_now,
                side: Side::Client,
                plan: self.plan.name(),
                generation,
                kind: EventKind::Arrive { items, given: Vec::new() },
            };
            let (mut res, mut saw_non_current) = nux_machine::step_observing_server_reads(
                &self.plan,
                saved_record,
                view,
                arrive_event,
                true,
                &watch_active_reads,
                &restored_watch_tasks,
            );
            if saw_non_current
                || res
                    .effects
                    .iter()
                    .any(|e| matches!(e, Effect::End { reason: Ending::Fault(_), .. } | Effect::Call { place: primer_plan::Place::Server, .. }))
                || has_pending_server_mutation(&res.record)
                || step_invokes_server_extern(&self.plan, &res.effects, &res.record)
            {
                return Some(false);
            }
            for call in abandoned {
                if res.record.ended().is_some() {
                    break;
                }
                let reply_event = Event {
                    now: arrive_now,
                    side: Side::Client,
                    plan: self.plan.name(),
                    generation: res.record.generation(),
                    kind: EventKind::Reply {
                        call,
                        reply: Reply::Failure(Failure {
                            code: FailureCode::Error,
                            reason: "interrupted".to_owned(),
                            message: "Standalone session relaunched before the pending call completed.".to_owned(),
                        }),
                    },
                };
                let (next_res, next_non_current) = nux_machine::step_observing_server_reads(
                    &self.plan,
                    res.record,
                    res.view,
                    reply_event,
                    false,
                    &watch_active_reads,
                    &restored_watch_tasks,
                );
                res = next_res;
                saw_non_current |= next_non_current;
                if saw_non_current
                    || res
                        .effects
                        .iter()
                        .any(|e| matches!(e, Effect::End { reason: Ending::Fault(_), .. } | Effect::Call { place: primer_plan::Place::Server, .. }))
                    || has_pending_server_mutation(&res.record)
                    || step_invokes_server_extern(&self.plan, &res.effects, &res.record)
                {
                    return Some(false);
                }
            }
            if restored_watch_tasks.iter().any(|task| {
                res.record
                    .tasks()
                    .get(task.index())
                    .is_some_and(|rec| matches!(rec.state, nux_machine::TaskState::Armed { .. } | nux_machine::TaskState::Due { .. }))
            }) {
                return Some(false);
            }
            for &read_id in &deps.server_reads {
                if res.record.state().read_is_active(read_id)
                    && !res
                        .record
                        .state()
                        .read_status(read_id)
                        .is_some_and(|st| st.current && !st.pending)
                {
                    return Some(false);
                }
            }
            for &read_id in &watch_active_reads {
                if res.record.state().read_is_active(read_id) {
                    return Some(false);
                }
            }
            return Some(true);
        }

        if deps.has_clock_dependent_startup_action {
            return Some(false);
        }
        let Some(known) = self.world.known(&self.plan, probe_now) else {
            return Some(false);
        };
        let started_known = known.as_started_on(t, entry_side);
        let Ok(record) = Record::make(&self.plan, RecordId(FIRST_RECORD), &started_known, held, probe_now) else {
            return Some(false);
        };
        let make_active: Vec<bool> = (0..t.reads.len())
            .map(|idx| u32::try_from(idx).is_ok_and(|id| record.state().read_is_active(ReadId(id))))
            .collect();
        let make_current_clean: Vec<bool> = (0..t.reads.len())
            .map(|idx| {
                u32::try_from(idx)
                    .ok()
                    .and_then(|id| record.state().read_status(ReadId(id)))
                    .is_some_and(|st| st.current && !st.pending)
            })
            .collect();

        // Parameterized entries cannot be dry-run without event field values;
        // validate `Record::make` and conservatively check static startup read
        // invalidation (separating guard vs argument invalidation so provably
        // inactive conditional reads are not rejected for unrelated argument writes).
        if !params.is_empty() {
            if deps.has_server_mutation || !deps.watch_after_moment_tasks.is_empty() {
                return Some(false);
            }
            if self.standalone && deps.has_non_read_server_dependency {
                return Some(false);
            }
            let is_param_inactive = |read_id: ReadId| -> bool {
                t.read(read_id).is_some_and(|row| row.when.is_some())
                    && !make_active.get(read_id.index()).copied().unwrap_or(true)
                    && !self.plan.read_when_may_change_at_start(read_id, &deps)
            };
            for &read_id in &watch_active_reads {
                if !is_param_inactive(read_id) {
                    return Some(false);
                }
            }
            for &read_id in &deps.server_reads {
                if is_param_inactive(read_id) {
                    continue;
                }
                if !make_current_clean.get(read_id.index()).copied().unwrap_or(false)
                    || self
                        .plan
                        .read_arguments_or_refresh_may_invalidate_at_start(read_id, &deps)
                {
                    return Some(false);
                }
            }
            return Some(true);
        }

        // Every server read that was active at `Record::make` MUST land current
        // and non-pending, and no watched conditional server-fact or
        // clock-argument read may be active at `Record::make` (even if a startup
        // action later disables its `when` guard).
        for &read_id in &watch_active_reads {
            if make_active.get(read_id.index()).copied().unwrap_or(true) {
                return Some(false);
            }
        }
        for &read_id in &deps.server_reads {
            if make_active.get(read_id.index()).copied().unwrap_or(false)
                && !make_current_clean.get(read_id.index()).copied().unwrap_or(false)
            {
                return Some(false);
            }
        }

        // Zero-parameter fresh start: dry-run the real `nux_machine::step` on
        // the throwaway `Record` + `View`, observing active server reads,
        // watched conditional/clock-arg reads, and non-future server-affecting
        // `AfterMoment` tasks across every committed derivation, refresh, and
        // task pass so transient invalidations/disarms match real `start()`.
        let view = View {
            instances: Vec::new(),
            left: Vec::new(),
            environment: self.device.alive.view.environment.clone(),
            shared_surface: self.device.alive.view.shared_surface,
        };
        let start_event = Event {
            now: probe_now,
            side: entry_side,
            plan: self.plan.name(),
            generation: 0,
            kind: EventKind::Start {
                entry: entry_id,
                fields: Vec::new(),
            },
        };
        let (res, saw_non_current) = nux_machine::step_observing_server_reads(
            &self.plan,
            record,
            view,
            start_event,
            false,
            &watch_active_reads,
            &deps.watch_after_moment_tasks,
        );

        if saw_non_current
            || has_pending_server_mutation(&res.record)
            || res.effects.iter().any(|effect| {
                matches!(
                    effect,
                    Effect::End { reason: Ending::Fault(_), .. }
                        | Effect::Call { place: primer_plan::Place::Server, .. }
                )
            })
        {
            return Some(false);
        }
        if self.standalone && step_invokes_server_extern(&self.plan, &res.effects, &res.record) {
            return Some(false);
        }
        if deps.watch_after_moment_tasks.iter().any(|task| {
            res.record
                .tasks()
                .get(task.index())
                .is_some_and(|rec| matches!(rec.state, nux_machine::TaskState::Armed { .. } | nux_machine::TaskState::Due { .. }))
        }) {
            return Some(false);
        }
        for &read_id in &watch_active_reads {
            if res.record.state().read_is_active(read_id) {
                return Some(false);
            }
        }
        for &read_id in &deps.server_reads {
            if res.record.state().read_is_active(read_id)
                && !res
                    .record
                    .state()
                    .read_status(read_id)
                    .is_some_and(|st| st.current && !st.pending)
            {
                return Some(false);
            }
        }
        Some(true)
    }

    /// Replaces the session's active [`Plan`] and rebuilds its pre-indexed
    /// event start table atomically, returning the previous `Arc<Plan>`.
    pub(crate) fn replace_plan(&mut self, plan: Plan) -> std::sync::Arc<Plan> {
        self.event_starts = collect_event_starts(&plan);
        self.server_answer_received = false;
        core::mem::replace(&mut self.plan, std::sync::Arc::new(plan))
    }

    /// Whether this session was opened in standalone mode
    /// ([`Session::open_standalone`]).
    pub fn is_standalone(&self) -> bool {
        self.standalone
    }

    /// Reads and clears the last non-fatal refusal encountered during a driver
    /// [`Session::round`] (such as [`Status::ServerUnavailable`] on a
    /// standalone session), if any occurred since the last call.
    pub fn take_last_round_refusal(&mut self) -> Option<Status> {
        self.last_round_refusal.take()
    }

    fn has_server_externs(&self) -> bool {
        self.plan
            .tables()
            .externs
            .iter()
            .any(|row| row.place == primer_plan::Place::Server)
    }

    /// Clamps `now` monotonically against the live record's last step time in
    /// standalone mode so a backward device clock jump after relaunch never
    /// causes subsequent inputs or replies to be silently dropped by `check`.
    fn standalone_now(&self, now: Moment) -> Moment {
        if !self.standalone {
            return now;
        }
        self.device
            .alive
            .copy
            .as_ref()
            .and_then(Record::now)
            .map_or(now, |last| Moment(now.0.max(last.0)))
    }

    /// Dry-runs all machine steps of [`Delivery::environment`] on cloned
    /// `(record, view)` state so a refusal on the second (`device` resource)
    /// step leaves `view.environment`, `world`, `rows`, and queued scene writes
    /// completely unchanged.
    fn preflight_standalone_environment(
        &self,
        environment: &Environment,
        changed: bool,
        now: Moment,
    ) -> Result<(), Status> {
        if !self.standalone || !self.has_server_externs() || !self.record_open() {
            return Ok(());
        }
        let Some(mut rec) = self.device.alive.copy.clone() else {
            return Ok(());
        };
        let mut view = self.device.alive.view.clone();
        let env_event = Event {
            now,
            side: Side::Client,
            plan: self.plan.name(),
            generation: rec.generation(),
            kind: EventKind::Environment { environment: environment.clone() },
        };
        let stepped = step(&self.plan, rec, view, env_event);
        if step_invokes_server_extern(&self.plan, &stepped.effects, &stepped.record) {
            return Err(Status::ServerUnavailable);
        }
        rec = stepped.record;
        view = stepped.view;
        if changed
            && rec.ended().is_none()
            && let Some(item) = self.world.device_with(
                &self.plan,
                now,
                environment.reduce_motion,
                environment.platform.clone(),
                environment.supports_haptics,
            )
        {
            let mut told = self.world.answers(&self.plan, rec.known(), now);
            told.push(item);
            let known_event = Event {
                now,
                side: Side::Client,
                plan: self.plan.name(),
                generation: rec.generation(),
                kind: EventKind::Known { items: told },
            };
            let stepped = step(&self.plan, rec, view, known_event);
            if step_invokes_server_extern(&self.plan, &stepped.effects, &stepped.record) {
                return Err(Status::ServerUnavailable);
            }
        }
        Ok(())
    }

    /// Dry-runs one wake step (`answer(wake)` + `Wake`) on cloned `(rec, view)`,
    /// advancing them if neither step invokes a `Place::Server` extern.
    fn preflight_standalone_wake_step(
        &self,
        rec: &mut Record,
        view: &mut View,
        wake: Moment,
    ) -> Result<(), Status> {
        let wake_now = rec.now().map_or(wake, |last| Moment(wake.0.max(last.0)));
        let answers = self.world.answers(&self.plan, rec.known(), wake_now);
        if !answers.is_empty() {
            let known_event = Event {
                now: wake_now,
                side: Side::Client,
                plan: self.plan.name(),
                generation: rec.generation(),
                kind: EventKind::Known { items: answers },
            };
            let stepped = step(&self.plan, rec.clone(), view.clone(), known_event);
            if step_invokes_server_extern(&self.plan, &stepped.effects, &stepped.record) {
                return Err(Status::ServerUnavailable);
            }
            *rec = stepped.record;
            *view = stepped.view;
        }
        if rec.ended().is_none() && rec.wake() == Some(wake) {
            let wake_event = Event {
                now: wake_now,
                side: Side::Client,
                plan: self.plan.name(),
                generation: rec.generation(),
                kind: EventKind::Wake,
            };
            let stepped = step(&self.plan, rec.clone(), view.clone(), wake_event);
            if step_invokes_server_extern(&self.plan, &stepped.effects, &stepped.record) {
                return Err(Status::ServerUnavailable);
            }
            *rec = stepped.record;
            *view = stepped.view;
        }
        Ok(())
    }

    /// Dry-runs a single standalone wake (`answer(at)` + `Wake`) on cloned
    /// `(record, view)` state so a `ServerUnavailable` refusal on either step
    /// leaves persisted `device.known()`, `now`, and state completely unchanged.
    fn preflight_standalone_wake(&self, at: Moment) -> Result<(), Status> {
        if !self.standalone || !self.has_server_externs() || !self.record_open() {
            return Ok(());
        }
        let Some(mut rec) = self.device.alive.copy.clone() else {
            return Ok(());
        };
        let mut view = self.device.alive.view.clone();
        self.preflight_standalone_wake_step(&mut rec, &mut view, at)
    }

    /// Dry-runs all catch-up wakes and the `here` fact delivery of
    /// [`Delivery::presence`] on cloned `(record, view)` state so a server
    /// extern refusal on any wake or on the return step commits zero partial
    /// catch-up writes or lifecycle mutations.
    fn preflight_standalone_presence(&self, here: bool, now: Moment) -> Result<(), Status> {
        if !self.standalone || !self.has_server_externs() || !self.record_open() {
            return Ok(());
        }
        let Some(mut rec) = self.device.alive.copy.clone() else {
            return Ok(());
        };
        let mut view = self.device.alive.view.clone();
        if here {
            let mut left = CATCH_UP_LIMIT;
            while left > 0 {
                let Some(wake) = rec.wake().filter(|at| *at <= now && rec.ended().is_none()) else {
                    break;
                };
                left -= 1;
                self.preflight_standalone_wake_step(&mut rec, &mut view, wake)?;
            }
        }
        if rec.ended().is_none() {
            let step_now = rec.now().map_or(now, |last| Moment(now.0.max(last.0)));
            let mut told = self.world.answers(&self.plan, rec.known(), step_now);
            let became_true = if here {
                Some(step_now)
            } else {
                rec.known().here.became_true.filter(|at| *at <= step_now)
            };
            told.push(KnownItem::Fact {
                fact: KnownFact::Here,
                value: Value::Bool(here),
                changed: step_now,
                became_true,
            });
            let known_event = Event {
                now: step_now,
                side: Side::Client,
                plan: self.plan.name(),
                generation: rec.generation(),
                kind: EventKind::Known { items: told },
            };
            let stepped = step(&self.plan, rec, view, known_event);
            if step_invokes_server_extern(&self.plan, &stepped.effects, &stepped.record) {
                return Err(Status::ServerUnavailable);
            }
        }
        Ok(())
    }

    /// Runs `body`, rolling back `world` lifecycle scalars (`here`, `clear`,
    /// `online`), `device`, `now`, and any rows added during `body` on
    /// [`Status::ServerUnavailable`] when running a standalone session whose
    /// plan declares any `Place::Server` extern. Zero-cost for cloud sessions
    /// and client-only standalone plans.
    fn with_standalone_server_rollback<R>(
        &mut self,
        body: impl FnOnce(&mut Self) -> Result<R, Status>,
    ) -> Result<R, Status> {
        if !self.standalone || !self.has_server_externs() {
            return body(self);
        }
        let prev_here = self.world.here;
        let prev_clear = self.world.clear;
        let prev_online = self.world.online;
        let prev_device = self.device.clone();
        let prev_now = self.now;
        let prev_rows_len = self.rows.len();
        let result = body(self);
        if result.as_ref().err() == Some(&Status::ServerUnavailable) {
            self.world.here = prev_here;
            self.world.clear = prev_clear;
            self.world.online = prev_online;
            self.device = prev_device;
            self.now = prev_now;
            self.rows.truncate(prev_rows_len);
        }
        result
    }

    fn open_with_mode(plan: &[u8], standalone: bool, limits: PlanLimits) -> Result<(Session, u64), Refused> {
        let opened = OpenedPlan::open_with_limits(plan, limits, standalone)?;
        Self::from_arc_plan(opened.plan, opened.event_starts, standalone)
    }

    fn from_arc_plan(plan: std::sync::Arc<Plan>, event_starts: std::sync::Arc<[EntryId]>, standalone: bool) -> Result<(Session, u64), Refused> {
        let name = plan.name().0;
        let known = Known::start(plan.tables()).ok_or(Refused::NoStartingWorld)?;
        let mut device = Device::new(known, Counts::new(&plan), Marks::new(&plan));
        // A session is opened by an app that is running: its app is open.
        device.set_open(true);
        device.alive.view.shared_surface = true;
        let static_pictures: HashSet<String> = plan
            .assets()
            .iter()
            .filter_map(|asset| match asset {
                SceneAsset::Picture { path, .. } => Some(path.clone()),
                _ => None,
            })
            .collect();
        let static_videos: HashSet<String> = plan
            .assets()
            .iter()
            .filter_map(|asset| match asset {
                SceneAsset::Video { path, .. } => Some(path.clone()),
                _ => None,
            })
            .collect();
        let session = Session {
            plan,
            event_starts,
            server_answer_received: false,
            device,
            rows: Vec::new(),
            ended: None,
            now: Moment(0),
            held: Held::new(),
            static_pictures,
            static_videos,
            created_video_ids: BTreeMap::new(),
            runtime_images: Vec::new(),
            runtime_image_set: HashSet::new(),
            runtime_videos: Vec::new(),
            runtime_video_set: HashSet::new(),
            video_timeupdate_at: BTreeMap::new(),
            fields: Fields::new(),
            islands: Vec::new(),
            drawn_fields: Vec::new(),
            open_selects: Vec::new(),
            select_displays: BTreeMap::new(),
            journey: 0,
            world: World::new(),
            dropped: String::new(),
            declined: None,
            leaving: BTreeMap::new(),
            removed: BTreeMap::new(),
            halves: BTreeMap::new(),
            waiting: BTreeSet::new(),
            surface_unmounted: BTreeSet::new(),
            surface_unmounted_defs: BTreeMap::new(),
            surface_orphaned_defs: BTreeMap::new(),
            surface_pre_flushed: BTreeMap::new(),
            surface_pre_slept: BTreeSet::new(),
            surface_held_refs: BTreeMap::new(),
            surface_seq: 0,
            surface_held_seq: BTreeMap::new(),
            surface_carried_in: BTreeSet::new(),
            surface_carried_paths: BTreeMap::new(),
            surface_fades: BTreeMap::new(),
            interactive_back: None,
            native_interactive: None,
            pending_interactive_commits: Vec::new(),
            already_settled_exits: BTreeSet::new(),
            queued_external: VecDeque::new(),
            bypass_interactive_fence: false,
            last_transition_drag: BTreeMap::new(),
            pending_presentation_ends: Vec::new(),
            surface_flight_next_ids: BTreeMap::new(),
            surface_interrupted_flight_records: BTreeMap::new(),
            surface_interrupted_flight_states: BTreeMap::new(),
            surface_pending_ops: BTreeMap::new(),
            arrived: BTreeMap::new(),
            steps: BTreeMap::new(),
            begun: BTreeSet::new(),
            id_remaps: BTreeMap::new(),
            keyframes_holds: BTreeMap::new(),
            scrub_defs: BTreeMap::new(),
            hovered: BTreeMap::new(),
            scroll_offsets: BTreeMap::new(),
            peers: BTreeMap::new(),
            next_peer_display_id: 1,
            standalone,
            last_round_refusal: None,
        };
        Ok((session, name))
    }

    /// Keep the record (state, props, the stack, tasks), pair each live
    /// instance's elements to the new plan's by `pairs`, and answer the
    /// writes that bring every live tree to the new plan: `Set` for changed
    /// constants, `Create`/`Drop`/`Move` for changed elements, keeping the
    /// ids of paired elements.
    ///
    /// The returned writes use live engine object IDs, and the corresponding
    /// engine operations are also queued for each native page's next
    /// [`Session::round`]. If the new plan is incompatible or `pairs` is
    /// malformed, returns `Err(AdoptRefused)` and leaves `self` completely
    /// untouched on the previous plan.
    pub fn adopt(
        &mut self,
        plan: Plan,
        pairs: &[(ElementKey, ElementKey)],
    ) -> Result<Vec<nux_machine::Write>, AdoptRefused> {
        if self.interactive_back.is_some() || self.native_interactive.is_some() {
            let _ = self.presentation_force_settle_interactive();
        }
        crate::adopt::adopt_session(self, plan, pairs)
    }

    /// Resolve a machine object id (from [`Session::row_view`] / [`Session::device`])
    /// to its live engine object id on `presentation`'s surface after [`Session::adopt`].
    pub fn live_object_id(&self, presentation: Presentation, machine_id: u64) -> u64 {
        if self.id_remaps.is_empty() || presentation.journey != self.journey {
            return machine_id;
        }
        self.to_engine_id(presentation.instance, machine_id)
    }

    /// List compiled engine timelines on `presentation` matching `query`
    /// (Goal 2 Ask A2).
    ///
    /// Returned live motion IDs, definition IDs, and target object IDs are
    /// translated through `IdRemap` when the page has been adopted via
    /// [`Session::adopt`].
    pub fn timelines_for(
        &self,
        presentation: Presentation,
        query: &crate::scrub::TimelineQuery<'_>,
    ) -> Result<Vec<crate::scrub::MotionTimelineInfo>, crate::scrub::ScrubError> {
        crate::scrub::timelines_for(self, presentation, query)
    }

    /// Seek matching `keyframes` timeline(s) on `presentation` to `time_secs`
    /// (Goal 2 Ask A2).
    ///
    /// When `paused` is `true`, stops any running live motion on the matched
    /// timeline(s) and emits exact evaluated `Write::SetId` writes holding the
    /// target element(s) (or whole artboard) at `time_secs`. When `paused` is
    /// `false`, emits the `time_secs` pose and starts playback from `time_secs`.
    /// All returned writes use live engine IDs (`IdRemap`-translated) and are
    /// queued for the page's next [`Session::round`].
    pub fn seek_keyframes(
        &mut self,
        presentation: Presentation,
        query: &crate::scrub::TimelineQuery<'_>,
        time_secs: f32,
        paused: bool,
    ) -> Result<Vec<nux_machine::Write>, crate::scrub::ScrubError> {
        crate::scrub::seek_keyframes(self, presentation, query, time_secs, paused)
    }

    /// Resume playback from the currently held scrub timestamp (or `0.0` if
    /// not currently held) for timelines matching `query` on `presentation`.
    pub fn resume_keyframes(
        &mut self,
        presentation: Presentation,
        query: &crate::scrub::TimelineQuery<'_>,
    ) -> Result<Vec<nux_machine::Write>, crate::scrub::ScrubError> {
        crate::scrub::resume_keyframes(self, presentation, query)
    }

    /// Release any active keyframes seek/hold on `presentation`, ending any
    /// scrub-resume playback motions and restarting paused live motions.
    pub fn release_keyframes_hold(
        &mut self,
        presentation: Presentation,
    ) -> Result<Vec<nux_machine::Write>, crate::scrub::ScrubError> {
        crate::scrub::release_keyframes_hold(self, presentation)
    }

    /// Current active keyframes hold state on `presentation`, if any.
    pub fn keyframes_hold(&self, presentation: Presentation) -> Option<crate::scrub::KeyframesHoldInfo> {
        if !self.current(presentation) {
            return None;
        }
        self.keyframes_holds.get(&presentation.instance).map(crate::scrub::KeyframesHold::info)
    }

    /// The currently hovered target on `page`, if any (Goal 2 Ask A9).
    pub fn hovered(&self, page: Presentation) -> Option<&crate::input::HoveredTarget> {
        if !self.current(page) {
            return None;
        }
        let bottom = self.page_bottom_for(page.instance);
        self.hovered.get(&bottom)
    }

    /// The current tracked scroll offset `(offset_x, offset_y)` for `target`
    /// (or its nearest enclosing `scroll` container) on `page` (Goal 2 Ask A9).
    pub fn scroll_offset(&self, page: Presentation, target: SceneTarget) -> Option<(f32, f32)> {
        crate::input::scroll_offset_of(self, page, target)
    }

    /// Attach a secondary peer display (e.g. a Duo's other display) sharing
    /// this running session at its own screen size, safe area, and optional
    /// [`crate::HingeBand`] (Goal 2 Ask A3a).
    ///
    /// Never duplicates program state or re-runs startup effects; if pages are
    /// already presented, immediately projects their live state onto the peer
    /// display and queues initial engine operations for [`Session::peer_round`].
    pub fn attach_peer_display(&mut self, config: crate::peer::PeerDisplayConfig) -> Result<crate::peer::DisplayId, crate::peer::PeerError> {
        crate::peer::attach_peer_display(self, config)
    }

    /// Update an attached peer display's viewport configuration (size, safe
    /// area, or hinge band) and re-project all live pages on that display.
    pub fn update_peer_display(
        &mut self,
        display: crate::peer::DisplayId,
        config: crate::peer::PeerDisplayConfig,
    ) -> Result<(), crate::peer::PeerError> {
        crate::peer::update_peer_display(self, display, config)
    }

    /// Override the [`Place`] (e.g. a sheet's computed frame and safe area)
    /// for one presented page/row on `display` and re-project it.
    pub fn set_peer_page_place(
        &mut self,
        display: crate::peer::DisplayId,
        presentation: Presentation,
        place: Place,
    ) -> Result<(), crate::peer::PeerError> {
        crate::peer::set_peer_page_place(self, display, presentation, place)
    }

    /// Clear any per-page [`Place`] override on `display`, reverting to
    /// `config.place`.
    pub fn clear_peer_page_place(
        &mut self,
        display: crate::peer::DisplayId,
        presentation: Presentation,
    ) -> Result<(), crate::peer::PeerError> {
        crate::peer::clear_peer_page_place(self, display, presentation)
    }

    /// Detach a peer display, discarding its mirror state while leaving the
    /// primary session completely untouched. Returns `true` if it was attached.
    pub fn detach_peer_display(&mut self, display: crate::peer::DisplayId) -> bool {
        self.peers.remove(&display).is_some()
    }

    /// Currently attached peer display IDs.
    pub fn peer_displays(&self) -> Vec<crate::peer::DisplayId> {
        self.peers.keys().copied().collect()
    }

    /// The viewport configuration for an attached peer display, if attached.
    pub fn peer_display_config(&self, display: crate::peer::DisplayId) -> Option<&crate::peer::PeerDisplayConfig> {
        self.peers.get(&display).map(|p| &p.config)
    }

    /// The shadow [`View`] currently projected onto `display`, if attached.
    pub fn peer_view(&self, display: crate::peer::DisplayId) -> Option<&View> {
        self.peers.get(&display).map(|p| &p.view)
    }

    /// The effective [`Place`] at which `presentation` is laid out on `display`.
    pub fn peer_place(&self, display: crate::peer::DisplayId, presentation: Presentation) -> Option<Place> {
        if !self.current(presentation) {
            return None;
        }
        let peer = self.peers.get(&display)?;
        let bottom = self.page_bottom_for(presentation.instance);
        let on_top = self
            .device
            .alive
            .view
            .of(Instance(presentation.instance))
            .map_or(true, |iv| iv.place.on_top);
        Some(peer.effective_place(presentation.instance, bottom, on_top))
    }

    /// One driver round for `presentation`'s native page on peer `display`:
    /// drains queued engine operations for `display`, routes any engine
    /// `reports` from `display` into the shared session, and drains any
    /// resulting operations for `display`.
    pub fn peer_round(
        &mut self,
        display: crate::peer::DisplayId,
        presentation: Presentation,
        focused: bool,
        reports: &[Reported<'_>],
        apply: &mut dyn FnMut(&Operation) -> bool,
    ) -> Result<(), Status> {
        crate::peer::peer_round(self, display, presentation, focused, reports, apply)
    }

    /// Currently hovered target on peer `display` for `page`, if any.
    pub fn peer_hovered(&self, display: crate::peer::DisplayId, page: Presentation) -> Option<&crate::input::HoveredTarget> {
        if !self.current(page) {
            return None;
        }
        let bottom = self.page_bottom_for(page.instance);
        self.peers.get(&display)?.hovered.get(&bottom)
    }

    /// Current tracked scroll offset `(offset_x, offset_y)` on peer `display`
    /// for `target` (or its nearest enclosing `scroll` container) on `page`.
    pub fn peer_scroll_offset(
        &self,
        display: crate::peer::DisplayId,
        page: Presentation,
        target: SceneTarget,
    ) -> Option<(f32, f32)> {
        crate::peer::peer_scroll_offset(self, display, page, target)
    }

    pub(crate) fn rebuild_peers_after_adopt(&mut self, old_plan: &Plan) {
        crate::peer::rebuild_all_peers_after_adopt(self, old_plan);
    }

    pub(crate) fn mirror_seek_keyframes_to_peers(
        &mut self,
        presentation: Presentation,
        query: &crate::scrub::TimelineQuery<'_>,
        time_secs: f32,
        paused: bool,
    ) {
        crate::peer::mirror_seek_keyframes_to_peers(self, presentation, query, time_secs, paused);
    }

    pub(crate) fn mirror_release_keyframes_to_peers(&mut self, presentation: Presentation) {
        crate::peer::mirror_release_keyframes_to_peers(self, presentation);
    }

    pub(crate) fn has_active_transitions(&self) -> bool {
        !self.leaving.is_empty()
            || !self.surface_fades.is_empty()
            || self.interactive_back.is_some()
            || !self.surface_pre_flushed.is_empty()
            || !self.surface_interrupted_flight_records.is_empty()
    }

    pub(crate) fn record_surface_held_refs(&mut self, instance: u64, writes: &[nux_machine::Write]) {
        let meta = self.surface_held_refs.entry(instance).or_default();
        for write in writes {
            match write {
                nux_machine::Write::Create { id, .. } => {
                    meta.record_alloc(*id);
                }
                nux_machine::Write::Play { motion, definition, .. }
                | nux_machine::Write::PlayFollow { motion, definition, .. } => {
                    meta.record_alloc(*motion);
                    meta.refs.insert(*definition);
                }
                nux_machine::Write::Drop { exit: Some(exit), .. } => {
                    meta.refs.insert(exit.definition);
                }
                nux_machine::Write::MoveId { .. } => {
                    meta.has_move = true;
                }
                nux_machine::Write::SetId { value: nux_machine::CommandValue::Id(id), .. } => {
                    meta.refs.insert(*id);
                }
                _ => {}
            }
        }
    }

    pub(crate) fn remap_steps(&mut self, map_component: impl Fn(ComponentId) -> Option<ComponentId>) {
        for (_, played) in self.steps.values_mut() {
            match played {
                Played::Move { beneath, .. } | Played::Carry { beneath, .. } => {
                    if let Some(new_comp) = map_component(*beneath) {
                        *beneath = new_comp;
                    } else {
                        *played = Played::Cut;
                    }
                }
                Played::Cut | Played::Fade => {}
            }
        }
    }

    pub(crate) fn page_bottom_for(&self, instance: u64) -> u64 {
        if let Some(one) = self.leaving.get(&instance) {
            return one.page;
        }
        let stack = on_stack(self.device.alive.copy.as_ref());
        native_page(self.plan.tables(), &stack, Instance(instance))
            .map_or(instance, |bottom| bottom.0)
    }

    pub(crate) fn to_engine_id(&self, instance: u64, machine_id: u64) -> u64 {
        if self.id_remaps.is_empty() {
            return machine_id;
        }
        let bottom = self.page_bottom_for(instance);
        self.id_remaps.get(&bottom).map_or(machine_id, |r| r.to_engine(machine_id))
    }

    pub(crate) fn to_machine_id(&self, instance: u64, engine_id: u64) -> u64 {
        if self.id_remaps.is_empty() {
            return engine_id;
        }
        let bottom = self.page_bottom_for(instance);
        self.id_remaps.get(&bottom).map_or(engine_id, |r| r.to_machine(engine_id))
    }

    pub(crate) fn is_leaving(&self, instance: u64) -> bool {
        self.leaving.contains_key(&instance)
    }

    pub(crate) fn fail_engine(&mut self) {
        self.fail(FaultCode::EngineFailed);
    }

    pub(crate) fn surface_active_rows_pub(&self, page: u64) -> Vec<Instance> {
        self.surface_active_rows(page)
    }

    pub(crate) fn row_left_page_pub(&self, page: u64, row: u64) -> bool {
        self.row_left_page(page, row)
    }

    pub(crate) fn of_page_pub(&self, page: u64, instance: Instance) -> bool {
        self.of_page(page, instance)
    }

    pub(crate) fn scene_report_pub(&mut self, kind: EventKind, text: Option<&str>, now: Moment) -> Result<(), Status> {
        self.scene_report(kind, text, now)
    }

    pub(crate) fn after_delivery_pub(&mut self) -> Result<(), Status> {
        self.after_delivery()
    }

    pub(crate) fn clear_rows_pub(&mut self) {
        self.rows.clear();
    }

    /// Allocate `count` contiguous monotonic command IDs on native page `bottom`,
    /// strictly above `surface_page_next_id(bottom)` and any remapped engine IDs,
    /// advancing `surface_flight_next_ids` and every `InstanceView::next_id` on `bottom`.
    pub(crate) fn alloc_surface_ids(&mut self, bottom: u64, count: u64) -> Option<u64> {
        let mut base = self.surface_page_next_id(bottom);
        if let Some(remap) = self.id_remaps.get(&bottom) {
            let max_e = remap.max_engine_id();
            if max_e > 0 {
                base = base.max(max_e.saturating_add(1));
            }
            let max_m = remap.max_machine_id();
            if max_m > 0 {
                base = base.max(max_m.saturating_add(1));
            }
        }
        let next = base.checked_add(count)?;
        self.surface_flight_next_ids.insert(bottom, next);
        let stack = on_stack(self.device.alive.copy.as_ref());
        let page_live = page_entries(self.plan.tables(), &stack, Instance(bottom));
        for iv in &mut self.device.alive.view.instances {
            if page_live.contains(&iv.instance) {
                iv.next_id = iv.next_id.max(next);
            }
        }
        for left in &mut self.device.alive.view.left {
            if left.page_bottom == Some(Instance(bottom)) || left.presented.instance == Instance(bottom) {
                left.view.next_id = left.view.next_id.max(next);
            }
        }
        Some(base)
    }

    /// Lower engine-space `writes` for presented instance `inst_id` and queue
    /// them into `self.held` (recording `surface_held_refs` and `surface_held_seq`
    /// on empty surfaces).
    pub(crate) fn queue_instance_writes(&mut self, inst_id: u64, writes: &[nux_machine::Write]) -> Result<(), ()> {
        if writes.is_empty() {
            return Ok(());
        }
        let stack = on_stack(self.device.alive.copy.as_ref());
        let overlay_z = overlay_row_z(self.plan.tables(), &stack, Instance(inst_id));
        let (existing_boxes, existing_styles) = if overlay_z.is_some() {
            overlay_root_ids_in_engine_space(
                &self.plan,
                &stack,
                &self.device.alive.view,
                &self.id_remaps,
                Instance(inst_id),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        let ops = surface_row_operations_with_roots(writes, overlay_z, &existing_boxes, &existing_styles).map_err(|_| ())?;
        self.record_surface_held_refs(inst_id, writes);
        let count = ops.len();
        self.held.entry(inst_id).or_default().extend(ops);
        let seqs = self.surface_held_seq.entry(inst_id).or_default();
        for _ in 0..count {
            self.surface_seq = self.surface_seq.saturating_add(1);
            seqs.push(self.surface_seq);
        }
        Ok(())
    }

    fn translate_writes_for_instance(&self, instance: u64, writes: &[nux_machine::Write]) -> Vec<nux_machine::Write> {
        if self.id_remaps.is_empty() {
            return writes.to_vec();
        }
        let bottom = self.page_bottom_for(instance);
        self.id_remaps
            .get(&bottom)
            .map_or_else(|| writes.to_vec(), |r| r.translate_writes_to_engine(writes))
    }

    fn translate_ops_for_page(&self, bottom: u64, ops: Vec<Operation>) -> Vec<Operation> {
        if self.id_remaps.is_empty() {
            return ops;
        }
        match self.id_remaps.get(&bottom) {
            Some(r) => r.translate_operations_to_engine(ops),
            None => ops,
        }
    }

    pub(crate) fn record_media_from_writes(&mut self, instance: u64, writes: &[nux_machine::Write]) {
        {
            let entry = self.created_video_ids.entry(instance).or_default();
            for write in writes {
                match write {
                    nux_machine::Write::Create { id, kind, .. } if *kind == VIDEO_TYPE_KEY => {
                        entry.insert(*id);
                    }
                    nux_machine::Write::Drop { id, .. } => {
                        if entry.remove(id) {
                            self.video_timeupdate_at.remove(&(instance, 2, *id));
                        }
                    }
                    _ => {}
                }
            }
            if entry.is_empty() {
                self.created_video_ids.remove(&instance);
            }
        }
        let empty_videos = BTreeSet::new();
        let instance_videos = self.created_video_ids.get(&instance).unwrap_or(&empty_videos);
        for name in nux_scene_driver::referenced_image_assets_with_videos(writes, instance_videos) {
            if !self.runtime_image_set.contains(name) && !self.static_pictures.contains(name) {
                self.runtime_image_set.insert(name.to_owned());
                self.runtime_images.push(name.to_owned());
            }
        }
        for name in nux_scene_driver::referenced_video_assets(writes, instance_videos) {
            if !self.runtime_video_set.contains(name) && !self.static_videos.contains(name) {
                self.runtime_video_set.insert(name.to_owned());
                self.runtime_videos.push(name.to_owned());
            }
        }
    }

    /// The plan the session runs.
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// What the host holds for the plan's reads in place of a server, for
    /// a host that hears no answer from one (the editor's preview), handed
    /// to each record the session starts from now on as it starts, for
    /// each read the device holds no answer for (`Session::held`). A
    /// record already started keeps what it was handed.
    pub fn hold(&mut self, held: nux_machine::Held) {
        self.world.held = held;
    }

    /// What a record the session starts begins with: the held answers the
    /// device last heard from the server (`Device::held`, kept from
    /// [`Delivery::answer`]), then, for each read they hold no answer for,
    /// what the host handed in ([`Session::hold`]). The device's win: they
    /// are the server's own word and the newest, and the host's stand in
    /// only where no server has answered. A phone hands in none and the
    /// editor's preview hears no answer, so today only one of the two
    /// feeds a start.
    fn held(&self) -> nux_machine::Held {
        let mut answers = self.device.held().answers.clone();
        for answer in &self.world.held.answers {
            if !answers.iter().any(|heard| heard.read == answer.read) {
                answers.push(answer.clone());
            }
        }
        nux_machine::Held { answers }
    }

    /// The task marks the session keeps as its own, beside the counts.
    pub fn marks(&self) -> &Marks {
        self.device.marks()
    }

    /// Why the last start was declined, until the next call that delivers
    /// something; none when it was not declined.
    pub fn declined(&self) -> Option<Reason> {
        self.declined
    }

    /// The start is declined for `reason`: kept beside its text.
    fn decline(&mut self, reason: Reason) -> Status {
        self.declined = Some(reason);
        Status::Declined(reason.text())
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Begin a call that delivers something: the rows of the last call go,
    /// and a session a fault ended takes nothing more. This is the only way
    /// to a [`Delivery`], so no call can deliver without clearing the rows
    /// first, and the C interface begins it before it reads any argument
    /// the call was handed.
    pub fn delivery(&mut self) -> Result<Delivery<'_>, Status> {
        self.rows.clear();
        self.dropped.clear();
        self.declined = None;
        match self.ended {
            Some(_) => Err(Status::Ended),
            None => Ok(Delivery::new(self)),
        }
    }

    /// One step of the record, on this client, with the view the last step
    /// left: the one delivery path. The step is handed the view and hands
    /// back the one that replaces it, made by the machine from it, so its
    /// environment carries over; the default view `mem::take` leaves while
    /// the step runs is never read (a panic poisons the session).
    fn deliver(&mut self, kind: EventKind, now: Moment) -> Result<(), Status> {
        self.deliver_on_side(kind, Side::Client, now)
    }

    /// One step of the record on `side` (`Client` or `Server`), followed by
    /// notifying places of any changed facts.
    fn deliver_on_side(&mut self, kind: EventKind, side: Side, now: Moment) -> Result<(), Status> {
        self.deliver_on_side_inner(kind, side, now, false)
    }

    fn deliver_on_side_inner(&mut self, kind: EventKind, side: Side, now: Moment, restoring_local: bool) -> Result<(), Status> {
        let now = self.standalone_now(now);
        if self.is_interactive_fenced()
            && !self.bypass_interactive_fence
            && !restoring_local
            && should_queue_behind_interactive(&kind)
        {
            self.queued_external.push_back(QueuedExternalEvent { kind, side, now });
            return Ok(());
        }
        self.stepped_on_side_inner(kind, side, now, restoring_local)?;
        self.tell_places(now)
    }

    /// [`Session::deliver`] but for the places it tells after. What the
    /// step leaves the device to say is owed ([`Session::said`]), with the
    /// start it took when it is a start's step.
    fn stepped(&mut self, kind: EventKind, now: Moment) -> Result<(), Status> {
        self.stepped_on_side_inner(kind, Side::Client, now, false)
    }

    fn stepped_on_side_inner(&mut self, kind: EventKind, side: Side, now: Moment, restoring_local: bool) -> Result<(), Status> {
        let now = self.standalone_now(now);
        let started_before = self.device.alive.copy.as_ref().is_some_and(|copy| copy.entry().is_some());
        let start = match &kind {
            EventKind::Start { entry, fields } => Some((*entry, fields.clone())),
            _ => None,
        };
        let (before, effects) = self.step_copy(kind, side, now, restoring_local)?;
        // The start it took, when this step started the copy's entry.
        let start = start.and_then(|(entry, fields)| {
            let copy = self.device.alive.copy.as_ref()?;
            (!started_before && copy.entry() == Some(entry)).then(|| Said::Start {
                entry,
                fields,
                unsaid: copy.is_unsaid(),
                at: now,
                id: copy.id(),
            })
        });
        self.said(&effects, start, now);
        self.finish(&before, &effects, now, true)
    }

    /// One step of the copy, on `side`, with the view the last step
    /// left, and nothing after it: the stack as the step began, and its
    /// effects. In standalone mode, refuses any step that invokes a
    /// `Place::Server` extern atomically before mutating `self.device`.
    fn step_copy(&mut self, kind: EventKind, side: Side, now: Moment, restoring_local: bool) -> Result<(Vec<OnStack>, Vec<Effect>), Status> {
        let prev_now = self.now;
        let record = self.device.alive.copy.take().ok_or(Status::NoRecord)?;
        let before = if restoring_local { Vec::new() } else { record.stack() };
        let guard_server = self.standalone && self.has_server_externs();
        let prev_state = guard_server.then(|| (record.clone(), self.device.alive.view.clone()));
        let event = Event {
            now,
            side,
            plan: self.plan.name(),
            generation: record.generation(),
            kind,
        };
        let view = mem::take(&mut self.device.alive.view);
        let result = if restoring_local {
            step_local_restore(&self.plan, record, view, event)
        } else {
            step(&self.plan, record, view, event)
        };
        if self.standalone && step_invokes_server_extern(&self.plan, &result.effects, &result.record) {
            if let Some((prev_record, prev_view)) = prev_state {
                self.device.alive.copy = Some(prev_record);
                self.device.alive.view = prev_view;
            } else {
                self.device.alive.copy = Some(result.record);
                self.device.alive.view = result.view;
            }
            self.now = prev_now;
            return Err(Status::ServerUnavailable);
        }
        self.now = now;
        self.device.alive.copy = Some(result.record);
        self.device.alive.view = result.view;
        Ok((before, result.effects))
    }

    /// What a step of the copy leaves the device to say, owed in order
    /// (`Device::after_step`): the start it took (`start`), its saves and
    /// its notes, its told sends, which leave the copy, and its ending. A
    /// start that did nothing says nothing ([`Session::unstarted`]). Each
    /// send into a mutation made at the server is one the device sent
    /// (`Alive::sent`): the host makes it, and asks about it by its name
    /// ([`Session::call_asks`]).
    ///
    /// In standalone mode, records nothing in the server outbox and retires
    /// dispatched client sends locally via [`Device::after_step_standalone`].
    fn said(&mut self, effects: &[Effect], start: Option<Said>, now: Moment) {
        if self.device.alive.copy.as_ref().and_then(Record::ended) == Some(Ending::Unstarted) {
            return;
        }
        if self.standalone {
            let _ = self.device.after_step_standalone();
            return;
        }
        let t = self.plan.tables();
        for effect in effects {
            if let Effect::Call {
                id,
                ext,
                place: primer_plan::Place::Server,
                arguments,
                awaited: true,
            } = effect
                && let Some(row) = t.externs.get(ext.index())
                && !matches!(row.by, primer_plan::AnsweredBy::Library(_))
                && (row.answer.is_some() || row.source)
            {
                if !self.device.alive.sent.contains(id) {
                    self.device.alive.sent.push(*id);
                }
                if row.source {
                    if let Some(existing) = self.device.alive.read_arrivals.iter_mut().find(|one| one.call == *id) {
                        *existing = CallArrival {
                            call: *id,
                            send: *ext,
                            arguments: arguments.clone(),
                        };
                    } else {
                        self.device.alive.read_arrivals.push(CallArrival {
                            call: *id,
                            send: *ext,
                            arguments: arguments.clone(),
                        });
                    }
                } else if let Some(existing) = self.device.disk.call_arrivals.iter_mut().find(|one| one.call == *id) {
                    // Preserve a persisted pre-kill arrival when replay calls
                    // the same extern under the same call id; if replay chose
                    // a different extern, reconcile so `call_arrival` matches
                    // the live mutation's target extern.
                    if existing.send != *ext {
                        *existing = CallArrival {
                            call: *id,
                            send: *ext,
                            arguments: arguments.clone(),
                        };
                    }
                } else {
                    self.device.disk.call_arrivals.push(CallArrival {
                        call: *id,
                        send: *ext,
                        arguments: arguments.clone(),
                    });
                }
            }
        }
        let _owed = self.device.after_step(effects, start, now);
    }

    /// Each `next HH:MM` resource among `items`, as the device worked it
    /// out, owed to the server (`Said::Told`): a later one of the same
    /// resource replaces one still unsaid (`Outbox::owe`). No-op on standalone.
    fn owe_next_times(&mut self, items: &[KnownItem]) {
        if self.standalone {
            return;
        }
        let t = self.plan.tables();
        for item in items {
            if let KnownItem::Resource { resource, .. } = item
                && t.resources.get(resource.index()).and_then(|row| t.string(row.name)).and_then(time_of_day).is_some()
            {
                self.device.disk.outbox.owe(Said::Told(item.clone()), false);
            }
        }
    }

    /// Everything held for the presentations of the Journey that is
    /// going: each presented instance's held writes, the rows leaving a
    /// page, their halves, phases, arrivals and steps, the uses a step
    /// emptied, and the fields.
    fn forget_journey(&mut self) {
        self.held.clear();
        self.leaving.clear();
        self.removed.clear();
        self.halves.clear();
        self.waiting.clear();
        self.surface_unmounted.clear();
        self.surface_unmounted_defs.clear();
        self.surface_orphaned_defs.clear();
        self.surface_pre_flushed.clear();
        self.surface_pre_slept.clear();
        self.surface_held_refs.clear();
        self.surface_held_seq.clear();
        self.surface_carried_in.clear();
        self.surface_carried_paths.clear();
        self.surface_fades.clear();
        self.interactive_back = None;
        self.native_interactive = None;
        self.pending_interactive_commits.clear();
        self.already_settled_exits.clear();
        self.queued_external.clear();
        self.bypass_interactive_fence = false;
        self.last_transition_drag.clear();
        self.pending_presentation_ends.clear();
        self.surface_flight_next_ids.clear();
        self.surface_interrupted_flight_records.clear();
        self.surface_interrupted_flight_states.clear();
        self.surface_pending_ops.clear();
        self.arrived.clear();
        self.steps.clear();
        self.begun.clear();
        self.created_video_ids.clear();
        self.video_timeupdate_at.clear();
        self.id_remaps.clear();
        self.keyframes_holds.clear();
        self.scrub_defs.clear();
        self.hovered.clear();
        self.scroll_offsets.clear();
        self.last_round_refusal = None;
        let shared = self.is_empty_surface();
        let env = self.device.alive.view.environment.clone();
        for peer in self.peers.values_mut() {
            peer.clear_journey(shared, env.clone());
        }
        self.fields = Fields::new();
    }

    /// Each presented instance whose place in the view differs from what
    /// the session says is told it, as a `place` event (the one way a place
    /// reaches the machine): a row drawn inside a native page takes the
    /// insets and size told for the page's bottom entry, and every
    /// instance whether it is the top of its page ([`Session::on_top`]). A
    /// row just presented is told in the step that presented it, before its
    /// first round, and every row in the step of each later place of its
    /// bottom entry. A row not yet mounted ([`Session::unmounted`]) keeps
    /// what its place says of the top until it is: the round that mounts
    /// it tells it, and tells the row beneath it that it is covered. An
    /// instance already in its place is told nothing.
    fn tell_places(&mut self, now: Moment) -> Result<(), Status> {
        let stack = on_stack(self.device.alive.copy.as_ref());
        let t = self.plan.tables();
        let place_of = |instance: Instance| self.device.alive.view.instances.iter().find(|one| one.instance == instance).map(|one| one.place);
        let owed: Vec<(Instance, Place)> = stack
            .iter()
            .filter_map(|one| {
                let held = place_of(one.instance)?;
                let page = match native_page(t, &stack, one.instance).filter(|bottom| *bottom != one.instance) {
                    Some(bottom) => place_of(bottom)?,
                    None => held,
                };
                let on_top = if self.unmounted(one.instance) { held.on_top } else { self.on_top(one.instance) };
                let told = Place { on_top, ..page };
                (held != told).then_some((one.instance, told))
            })
            .collect();
        for (instance, place) in owed {
            if !self.record_open() || !self.current(Presentation { journey: self.journey, instance: instance.0 }) {
                break;
            }
            self.stepped(EventKind::Place { instance, place }, now)?;
        }
        Ok(())
    }

    /// Whether `instance` is the top of its native page, the one
    /// presentation of the page the platform's controls are placed over:
    /// the last entry of its page on the stack that a round of the page has
    /// mounted ([`Session::unmounted`]), with no row that has left the page
    /// drawn over it and not yet removed ([`Leaving::beneath`]). A row
    /// covers nothing until the round that mounts it, and a row that has
    /// left is never on top, nor is an instance not presented.
    fn on_top(&self, instance: Instance) -> bool {
        let stack = on_stack(self.device.alive.copy.as_ref());
        let t = self.plan.tables();
        let Some(bottom) = native_page(t, &stack, instance) else {
            return false;
        };
        let top = page_entries(t, &stack, bottom).into_iter().rev().find(|one| !self.unmounted(*one));
        top == Some(instance) && !self.leaving.values().any(|one| one.page == bottom.0 && one.beneath.contains(&instance))
    }

    /// Whether `instance` is a row drawn over its native page's own entry
    /// that no round of the page has mounted yet: one waiting for its first
    /// phase write ([`Session::waiting`]), or one whose mount is still held
    /// for the page's next round ([`mounts`]), as after that write released
    /// it. A native page's own entry is the platform's to present, and
    /// never counts as one.
    fn unmounted(&self, instance: Instance) -> bool {
        if self.waiting.contains(&instance.0) || self.surface_unmounted.contains(&instance.0) {
            return true;
        }
        let stack = on_stack(self.device.alive.copy.as_ref());
        native_page(self.plan.tables(), &stack, instance).is_some_and(|bottom| bottom != instance)
            && self.held.get(&instance.0).is_some_and(|held| mounts(held))
    }

    /// Each `next HH:MM` resource worked out again at `now`, learned and
    /// owed by the device and handed to the open record in one `known` at
    /// `now` if any changed ([`Session::tell`]).
    fn answer(&mut self, now: Moment) -> Result<(), Status> {
        self.tell(Vec::new(), now)
    }

    /// Each `next HH:MM` resource worked out again for `now` whose answer
    /// changed ([`World::answers`]: against the open record's, or with none
    /// open the device's), then `items`: the device learns each, and owes
    /// the server each `next HH:MM` it worked out, copy or no copy (18:00
    /// is the time on her clock, read through the host's [`Clock`]). Then
    /// the open record is told them in one `known` at `now`. Nothing more
    /// when there is nothing to tell or no record is open: the device keeps
    /// what it learned for a copy that arrives later ([`Session::copy`]).
    fn tell(&mut self, items: Vec<KnownItem>, now: Moment) -> Result<(), Status> {
        let now = self.standalone_now(now);
        let open = self.record_open();
        let known = match self.device.alive.copy.as_ref().filter(|_| open) {
            Some(record) => record.known(),
            None => self.device.known(),
        };
        let mut told = self.world.answers(&self.plan, known, now);
        self.owe_next_times(&told);
        told.extend(items);
        if told.is_empty() || !open {
            for item in &told {
                self.device.known_mut().learn(item.clone());
            }
            return Ok(());
        }
        if self.standalone {
            self.deliver(EventKind::Known { items: told.clone() }, now)?;
            for item in &told {
                self.device.known_mut().learn(item.clone());
            }
            return Ok(());
        }
        for item in &told {
            self.device.known_mut().learn(item.clone());
        }
        self.deliver(EventKind::Known { items: told }, now)
    }

    /// The device brought to the world as the host has it, at `now`: each
    /// of [`World::items`] whose value the device does not hold is learned
    /// then. These are what the host never said (`here` and `clear` are
    /// true until it says otherwise) and each `next HH:MM` worked out
    /// again; what it said the device learned as it said it
    /// ([`Session::tell`]). A copy that arrives is given what the device
    /// holds ([`Session::copy`]). What it learned, for the copy to owe the
    /// server each `next HH:MM` among them once it stays, as a start does.
    fn know_world(&mut self, now: Moment) -> Vec<KnownItem> {
        let known = self.device.known();
        let items: Vec<KnownItem> = self.world.items(&self.plan, now).into_iter().filter(|item| !holds_value(known, item)).collect();
        for item in &items {
            self.device.known_mut().learn(item.clone());
        }
        items
    }

    /// Whether the device holds `fact` (`here` or `clear`) as `value`,
    /// learned in this launch: a session just opened, or just restored,
    /// holds neither until its host says them or a start or a copy learns
    /// them ([`Session::restore`]).
    fn device_holds(&self, fact: KnownFact, value: bool) -> bool {
        holds_value(self.device.known(), &KnownItem::Fact { fact, value: Value::Bool(value), changed: Moment(0), became_true: None })
    }

    /// The open record told that `fact` is now `value`, at `now`
    /// ([`Session::tell`]). A fact that becomes true became true then; one
    /// that becomes false keeps when it last became true: in the open
    /// record's knowledge, or with none open the device's.
    fn tell_fact(&mut self, fact: KnownFact, value: bool, now: Moment) -> Result<(), Status> {
        let now = self.standalone_now(now);
        let known = match self.device.alive.copy.as_ref().filter(|_| self.record_open()) {
            Some(record) => record.known(),
            None => self.device.known(),
        };
        let was = match fact {
            KnownFact::Here => &known.here,
            KnownFact::Clear => &known.clear,
            KnownFact::Fact(_) => return Ok(()),
        };
        let became_true = if value { Some(now) } else { was.became_true.filter(|at| *at <= now) };
        let item = KnownItem::Fact { fact, value: Value::Bool(value), changed: now, became_true };
        self.tell(vec![item], now)
    }

    /// The wake the record asked for at `at`: the `next HH:MM` resources
    /// answered again for `at` first, then the wake at `at`, if the record
    /// still asks for it (the answers may have run what was due, or ended
    /// it).
    fn wake_at(&mut self, at: Moment) -> Result<Taken, Status> {
        let at = self.standalone_now(at);
        self.preflight_standalone_wake(at)?;
        self.now = at;
        self.answer(at)?;
        if self.asked() == Some(at) {
            self.deliver(EventKind::Wake, at)?;
            return Ok(Taken::Woken);
        }
        Ok(Taken::PassedOver)
    }

    /// The moment the open record asks to be woken at: none with no record
    /// open (none started, it ended, or a fault ended the session).
    fn asked(&self) -> Option<Moment> {
        self.device.alive.copy.as_ref().filter(|_| self.record_open()).and_then(Record::wake)
    }

    /// Begin a catch-up of every moment the open record asks to be woken
    /// at, at or before `upto` ([`CatchUp`]). A host that hands in an input
    /// at `now` catches up to just before it, and one whose clock moved on
    /// to `now` with nothing to hand in catches up to `now`.
    pub fn catch_up(&self, upto: i64) -> CatchUp {
        CatchUp { upto: Moment(upto), left: CATCH_UP_LIMIT }
    }

    /// The moment the open record asks to be woken at, if any: none once it
    /// has ended or its copy was let go.
    pub fn wake_asked(&self) -> Option<i64> {
        self.asked().map(|at| at.0)
    }

    /// The moment `due` named, taken: if the record still asks for it, it
    /// is woken at it ([`Self::wake_at`]), and otherwise it is passed over.
    fn take_due(&mut self, due: Due) -> Result<Taken, Status> {
        if self.asked() != Some(due.at) {
            return Ok(Taken::PassedOver);
        }
        self.wake_at(due.at)
    }

    /// After a start's step: a record it ended `unstarted` did not start.
    /// The device holds again what it held before (`Device::drop_unstarted`:
    /// its copy, the view and the copy the server last gave it) and says
    /// nothing of it, and the session its `journey` number; it gives the
    /// host no rows, takes it into the counts (`unstarted`), and says the
    /// start was declined, `unstarted`.
    fn unstarted(&mut self, entry: primer_plan::EntryId, before: (BeforeStart, u64)) -> Result<(), Status> {
        let (device, journey) = before;
        if self.device.drop_unstarted(device).is_none() {
            return Ok(());
        }
        self.journey = journey;
        self.rows.clear();
        self.forget_journey();
        if let Some(after) = unstarted(&self.plan, &self.device.disk.counts, entry) {
            self.device.disk.counts = after;
        }
        Err(self.decline(Reason::Unstarted))
    }

    /// The one place that chooses what a session replays when the person
    /// comes back (the machine spec's section 5, the hosts table, "Clock").
    /// While the record is open and asks for a wake at or before `now`,
    /// that wake is delivered at its own moment ([`Self::wake_at`], the
    /// `next HH:MM` resources answered for it first), in time order, with
    /// the person still away: the record has known `here` false since the
    /// host said she left. So what a replayed step arms counts from that
    /// step's moment, an action that needs her phone waits for her, and one
    /// that only writes state runs when it was due. After
    /// [`CATCH_UP_LIMIT`] wakes it stops; what is still due is judged as she
    /// comes back. It is the one catch-up ([`Session::catch_up`]), with no
    /// pages to step between moments: her app is closed.
    fn caught_up_while_away(&mut self, now: Moment) -> Result<(), Status> {
        let mut catching = self.catch_up(now.0);
        while let Some(due) = catching.next(self) {
            self.take_due(due)?;
        }
        Ok(())
    }

    /// A step's effects: its notes into the counts (unless `begin` counted
    /// them), then its rows, after the rows already there, and its scene
    /// writes held. `before` is the stack as the step began. Effects the
    /// session cannot carry end it.
    fn finish(&mut self, before: &[OnStack], effects: &[Effect], now: Moment, notes: bool) -> Result<(), Status> {
        if notes && let Some(entry) = self.device.alive.copy.as_ref().and_then(Record::entry) {
            for effect in effects {
                if let Effect::Note { kind, .. } = effect
                    && let Some(after) = noted(&self.plan, &self.device.disk.counts, entry, *kind, now)
                {
                    self.device.disk.counts = after;
                }
            }
        }
        let presented = on_stack(self.device.alive.copy.as_ref());
        let presented = &presented[..];
        // A newly presented instance's artboard starts as the machine takes
        // it to, before its first writes ([`starting`]): mounted as its row
        // of the page, and sized there when the place of its native page's
        // bottom entry gives a size. A row over the bottom entry waits for
        // its first phase write ([`Session::waiting`]), and where it
        // arrived is kept for its step ([`Arrival`]).
        for effect in effects {
            if let Effect::Present { instance, .. } = effect
                && let Some(bottom) = native_page(self.plan.tables(), presented, *instance)
            {
                if bottom != *instance {
                    self.waiting.insert(instance.0);
                    self.surface_unmounted.insert(instance.0);
                    let t = self.plan.tables();
                    let over = page_entries(t, before, bottom).last().copied();
                    let top = page_entries(t, presented, bottom).last() == Some(instance);
                    self.arrived.insert(instance.0, Arrival { over, top });
                }
            }
        }
        for effect in effects {
            if let Effect::Scene { instance, writes } = effect
                && let Some(comp) = presented
                    .iter()
                    .find(|one| one.instance == *instance)
                    .and_then(|one| Stacked::component(one, self.plan.tables()))
            {
                self.fields.surface_written(&self.plan, &self.device.alive.view, comp, *instance, writes);
            }
        }
        let remapped_effects: Vec<Effect>;
        let effects = if self.id_remaps.is_empty() {
            effects
        } else {
            remapped_effects = effects
                .iter()
                .map(|effect| match effect {
                    Effect::Scene { instance, writes } => Effect::Scene {
                        instance: *instance,
                        writes: self.translate_writes_for_instance(instance.0, writes),
                    },
                    other => other.clone(),
                })
                .collect();
            remapped_effects.as_slice()
        };
        // A `scene` effect for an instance that left in this step (the
        // machine takes the platform's controls off one that was on top) is
        // carried with the stack it left, and held for it as any write.
        // Record any runtime `image <string>` addresses written by this step
        // before carrying the writes into engine command batches so hosts can
        // register placeholders and fetch bytes prior to applying commands.
        for effect in effects {
            if let Effect::Scene { instance, writes } = effect {
                self.record_media_from_writes(instance.0, writes);
            }
        }
        let surface_order = (
            &mut self.surface_seq,
            &mut self.surface_held_seq,
            &self.device.alive.view,
            &self.id_remaps,
        );
        let carried = carry(&self.plan, surface_order, &mut self.held, before, presented, effects);
        for effect in effects {
                let Effect::Scene { instance, writes } = effect else { continue };
                let meta = self.surface_held_refs.entry(instance.0).or_default();
                let mut def_ids: BTreeSet<u64> = BTreeSet::new();
                let mut min_def_id: Option<u64> = None;
                let mut max_def_id: u64 = 0;
                for write in writes {
                    match write {
                        nux_machine::Write::Create { id, parent, .. } => {
                            meta.record_alloc(*id);
                            if parent.is_none() {
                                def_ids.insert(*id);
                                min_def_id = Some(min_def_id.map_or(*id, |cur| cur.min(*id)));
                                max_def_id = max_def_id.max(*id);
                            }
                        }
                        nux_machine::Write::Play { motion, definition, .. } | nux_machine::Write::PlayFollow { motion, definition, .. } => {
                            meta.record_alloc(*motion);
                            meta.refs.insert(*definition);
                        }
                        nux_machine::Write::Drop { exit: Some(exit), .. } => {
                            meta.refs.insert(exit.definition);
                        }
                        nux_machine::Write::MoveId { .. } => {
                            meta.has_move = true;
                        }
                        nux_machine::Write::SetId { value: nux_machine::CommandValue::Id(id), .. } => {
                            meta.refs.insert(*id);
                        }
                        _ => {}
                    }
                }
                if self.surface_unmounted.contains(&instance.0) && !def_ids.is_empty() {
                    let def_writes: Vec<nux_machine::Write> = writes
                        .iter()
                        .filter(|w| match w {
                            nux_machine::Write::Create { id, parent: None, .. }
                            | nux_machine::Write::SetId { id, .. } => def_ids.contains(id),
                            _ => false,
                        })
                        .cloned()
                        .collect();
                    if let Ok(ops) = surface_operations(&def_writes)
                        && !ops.is_empty()
                    {
                        let row_seq = self
                            .surface_held_seq
                            .get(&instance.0)
                            .and_then(|s| s.last().copied())
                            .unwrap_or(self.surface_seq);
                        let min_def_id = min_def_id.unwrap_or(max_def_id);
                        let entry = self.surface_unmounted_defs.entry(instance.0).or_default();
                        for op in ops {
                            entry.push(PendingSurfaceDef {
                                seq: row_seq,
                                min_def_id,
                                max_def_id,
                                def_ids: def_ids.clone(),
                                op,
                            });
                        }
                    }
                }
            }
        // A row popped from a native page still shown leaves
        // ([`Self::leave`]), with what is held for it, that write among it.
        // What is held for any other instance no longer presented goes with
        // it, and so does a row that left a page that has gone.
        for effect in effects {
            if let Effect::Pop { instance } = effect {
                self.leave(before, presented, *instance);
            }
        }
        self.held.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance));
        self.surface_held_seq.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance));
        self.leaving.retain(|_, one| presented.iter().any(|p| p.instance.0 == one.page));
        self.removed.retain(|page, _| presented.iter().any(|p| p.instance.0 == *page));
        self.halves.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance) || self.leaving.contains_key(instance));
        self.steps.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance) || self.leaving.contains_key(instance));
        self.begun.retain(|instance| self.steps.contains_key(instance));
        self.waiting.retain(|instance| presented.iter().any(|p| p.instance.0 == *instance));
        self.surface_unmounted.retain(|instance| presented.iter().any(|p| p.instance.0 == *instance));
        self.surface_unmounted_defs.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance));
        self.surface_orphaned_defs.retain(|page, _| presented.iter().any(|p| p.instance.0 == *page));
        self.surface_pre_flushed.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance));
        self.surface_pre_slept.retain(|instance| presented.iter().any(|p| p.instance.0 == *instance));
        self.surface_held_refs.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance));
        self.surface_carried_in.retain(|instance| presented.iter().any(|p| p.instance.0 == *instance) || self.leaving.contains_key(instance));
        self.surface_carried_paths.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance) || self.leaving.contains_key(instance));
        self.surface_fades.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance) || self.leaving.contains_key(instance));
        self.created_video_ids.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance) || self.leaving.contains_key(instance));
        self.video_timeupdate_at.retain(|(instance, _, _), _| presented.iter().any(|p| p.instance.0 == *instance) || self.leaving.contains_key(instance));
        self.surface_flight_next_ids.retain(|page, _| presented.iter().any(|p| p.instance.0 == *page));
        self.surface_interrupted_flight_records.retain(|page, _| presented.iter().any(|p| p.instance.0 == *page));
        self.surface_interrupted_flight_states.retain(|page, _| presented.iter().any(|p| p.instance.0 == *page));
        self.surface_pending_ops.retain(|page, _| presented.iter().any(|p| p.instance.0 == *page));
        self.id_remaps.retain(|page, _| presented.iter().any(|p| p.instance.0 == *page));
        self.keyframes_holds.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance));
        self.scrub_defs.retain(|page, _| presented.iter().any(|p| p.instance.0 == *page));
        self.hovered.retain(|page, h| {
            presented.iter().any(|p| p.instance.0 == *page)
                && presented.iter().any(|p| p.instance.0 == h.instance)
        });
        self.scroll_offsets.retain(|(page, _), _| presented.iter().any(|p| p.instance.0 == *page));
        self.open_selects.retain(|entry| presented.iter().any(|p| p.instance.0 == entry.instance));
        self.select_displays.retain(|(inst, _), _| presented.iter().any(|p| p.instance.0 == *inst));
        self.arrived.retain(|instance, _| presented.iter().any(|p| p.instance.0 == *instance));
        self.fields.retain(|instance| presented.iter().any(|p| p.instance == instance) || self.leaving.contains_key(&instance.0));
        match carried {
            Ok(rows) => {
                if let Err(code) = self.checkpoint_standalone_copy() {
                    self.rows.extend(rows);
                    self.fail(code);
                    return Err(Status::Faulted);
                }
                self.rows.extend(rows);
                crate::peer::sync_all_peers(self);
                Ok(())
            }
            Err((rows, _why)) => {
                self.rows.extend(rows);
                self.fail(FaultCode::EngineFailed);
                Err(Status::Faulted)
            }
        }
    }

    /// Persist the current open standalone record snapshot into `disk.given`
    /// (resetting only non-persisted ephemeral slots while preserving `persist`
    /// slots, cleared `owed`, and the live presentation stack) so kill/relaunch
    /// resumes cleanly without replaying entry startup writes over saved state.
    ///
    /// Returns `Err(FaultCode)` if `Record::give` rejects the live state (for
    /// example when resetting an ephemeral slot pushes the checkpoint over
    /// `MAX_STATE_SIZE`), so the caller faults cleanly instead of persisting
    /// open `counts` with a missing or stale checkpoint.
    fn checkpoint_standalone_copy(&mut self) -> Result<(), FaultCode> {
        if !self.standalone {
            return Ok(());
        }
        match self.device.alive.copy.as_ref() {
            Some(copy) if copy.ended().is_none() && self.ended.is_none() => {
                let given = copy.clone().give(&self.plan).map_err(|fault| fault.code)?;
                self.device.disk.given = Some(given.save());
                Ok(())
            }
            _ => {
                self.device.disk.given = None;
                Ok(())
            }
        }
    }

    /// `instance`, popped in a step whose stack began as `before` and is
    /// now `presented`: a row drawn inside a native page that is still shown
    /// leaves ([`Leaving`]), with everything held for it, in order, for the
    /// page's next round. It is still mounted, and stays so until the host
    /// says it has left, so what was written for it before it left (a row
    /// of a list inside it, a field's value, its page's new size) lands in
    /// its artboard, and the artboard has the fields [`Fields`] already
    /// holds for it. How it left is kept for its step ([`Exit`]), and the
    /// entries of its page beneath it that are still shown, which it is
    /// drawn over until it is removed ([`Leaving::beneath`]). A native
    /// page's own
    /// entry, a row whose page went in the same step, and a row never
    /// mounted (one still waiting for its first phase write among them) go
    /// with what is held for them, and are forgotten.
    fn leave(&mut self, before: &[OnStack], presented: &[OnStack], instance: Instance) {
        let t = self.plan.tables();
        let Some(bottom) = native_page(t, before, instance) else {
            return;
        };
        if bottom == instance || !presented.iter().any(|one| one.instance == bottom) {
            return;
        }
        let Some(entry) = before.iter().find(|one| one.instance == instance) else {
            return;
        };
        let (Some(component), Some((_, presented_as))) = (Stacked::component(entry, t), route_of(t, entry.shown)) else {
            return;
        };
        let timing = route_timing(t, entry.shown);
        let held = self.held.remove(&instance.0).unwrap_or_default();
        let held_seq = self.surface_held_seq.remove(&instance.0).unwrap_or_default();
        let held_refs = self.surface_held_refs.remove(&instance.0).unwrap_or_default();
        let unmounted_defs = self.surface_unmounted_defs.remove(&instance.0).unwrap_or_default();
        let pre_flushed_view = self.surface_pre_flushed.remove(&instance.0);
        self.surface_pre_slept.remove(&instance.0);
        if mounts(&held) || (self.surface_unmounted.remove(&instance.0) && !self.surface_carried_in.contains(&instance.0)) {
            if let Some(emitted_view) = pre_flushed_view {
                // Scope exclusions strictly to surviving rows on THIS native
                // page `bottom` (live stack rows of `bottom`, other leaving
                // rows on `bottom`, and other rows of `bottom` in `view.left`
                // entering `self.leaving` in the same multi-pop step) so
                // independent native pages' command IDs never collide.
                let page_live = page_entries(t, presented, bottom);
                let surviving = page_live
                    .iter()
                    .filter(|&&row| row != instance)
                    .filter_map(|&row| self.device.alive.view.of(row))
                    .chain(
                        self.leaving
                            .iter()
                            .filter(|&(&id, one)| id != instance.0 && one.page == bottom.0)
                            .filter_map(|(_, one)| one.last_view.as_ref()),
                    )
                    .chain(
                        self.device
                            .alive
                            .view
                            .left
                            .iter()
                            .filter(|left| {
                                left.view.instance != instance
                                    && left.page_bottom == Some(bottom)
                                    && !self.leaving.contains_key(&left.view.instance.0)
                                    && (!self.surface_unmounted.contains(&left.view.instance.0)
                                        || self.surface_carried_in.contains(&left.view.instance.0))
                            })
                            .map(|left| &left.view),
                    );
                if let Ok(teardown) = surface_drop_operations_excluding_views(
                    &self.plan,
                    component,
                    &emitted_view,
                    surviving,
                ) && !teardown.is_empty()
                {
                    let teardown = self.translate_ops_for_page(bottom.0, teardown);
                    // This waiting row's earlier commands were pre-flushed onto
                    // the shared artboard to preserve monotonic IDs; tear down
                    // ONLY the actually-emitted snapshot (never un-flushed
                    // `self.held` edits such as a conditional root swap `X -> Y`)
                    // on the bottom row without requiring `Session::left`.
                    let bottom_ops = self.held.entry(bottom.0).or_default();
                    let bottom_seqs = self.surface_held_seq.entry(bottom.0).or_default();
                    for op in teardown {
                        self.surface_seq = self.surface_seq.saturating_add(1);
                        bottom_ops.push(op);
                        bottom_seqs.push(self.surface_seq);
                    }
                }
            }
            if !unmounted_defs.is_empty() {
                self.surface_orphaned_defs.entry(bottom.0).or_default().extend(unmounted_defs);
            }
            return;
        }
        let last_view = self
            .device
            .alive
            .view
            .left
            .iter()
            .find(|one| one.view.instance == instance)
            .map(|one| one.view.clone());
        let was = page_entries(t, before, bottom);
        let after = page_entries(t, presented, bottom);
        let exit = match (was.last(), after.last()) {
            (Some(top), Some(to)) if *top == instance && was.contains(to) => {
                if was.iter().filter(|one| !after.contains(one)).count() == 1 { Exit::Back(*to) } else { Exit::Several }
            }
            _ => Exit::Under,
        };
        let beneath = was.iter().take_while(|one| **one != instance).filter(|one| after.contains(one)).copied().collect();
        let interrupted_factor = if matches!(exit, Exit::Back(_) | Exit::Several)
            && let Some(fade) = self.surface_fades.get_mut(&instance.0)
            && fade.half == Half::Entered
            && !fade.completed
        {
            let cur = if fade.last_now.is_some() { fade.last_factor } else { fade.factor_at(self.now) };
            fade.last_factor = cur;
            fade.completed = true;
            self.halves.insert(instance.0, Half::Entered);
            Some(cur)
        } else {
            None
        };
        let already_settled = self.already_settled_exits.remove(&instance.0);
        if already_settled {
            self.halves.insert(instance.0, Half::Exited);
        }
        self.leaving.insert(
            instance.0,
            Leaving { page: bottom.0, beneath, component, presented: presented_as, timing, exit, held, held_seq, held_refs, last_view, interrupted_factor, left: already_settled },
        );
    }

    /// Whether `instance` is a row drawn inside the native page beneath it.
    fn in_scene(&self, instance: Instance) -> bool {
        let stack = on_stack(self.device.alive.copy.as_ref());
        native_page(self.plan.tables(), &stack, instance).is_some_and(|bottom| bottom != instance)
    }

    /// The one fault path: the rows end with a dismissal and an end in
    /// `code`, and the session takes no delivery after. `engine.failed`
    /// for what the session cannot carry; a host's own code for a fault
    /// the host reports ([`Delivery::host_fault`]).
    fn fail(&mut self, code: FaultCode) {
        self.rows.push(Row::Dismiss { reason: None });
        self.rows.push(Row::End {
            reason: Ending::Fault(code),
        });
        self.ended = Some(code);
        self.held.clear();
        self.leaving.clear();
        self.removed.clear();
        self.halves.clear();
        self.waiting.clear();
        self.surface_unmounted.clear();
        self.surface_unmounted_defs.clear();
        self.surface_orphaned_defs.clear();
        self.surface_pre_flushed.clear();
        self.surface_pre_slept.clear();
        self.surface_held_refs.clear();
        self.surface_held_seq.clear();
        self.surface_carried_in.clear();
        self.surface_carried_paths.clear();
        self.surface_fades.clear();
        self.interactive_back = None;
        self.native_interactive = None;
        self.pending_interactive_commits.clear();
        self.already_settled_exits.clear();
        self.queued_external.clear();
        self.bypass_interactive_fence = false;
        self.last_transition_drag.clear();
        self.pending_presentation_ends.clear();
        self.surface_flight_next_ids.clear();
        self.surface_interrupted_flight_records.clear();
        self.surface_interrupted_flight_states.clear();
        self.surface_pending_ops.clear();
        self.arrived.clear();
        self.steps.clear();
        self.begun.clear();
        self.created_video_ids.clear();
        self.video_timeupdate_at.clear();
        self.id_remaps.clear();
        self.keyframes_holds.clear();
        self.scrub_defs.clear();
        self.hovered.clear();
        self.scroll_offsets.clear();
        self.last_round_refusal = None;
        if self.standalone {
            // Keep persisted standalone `counts` and `given` consistent on any
            // fault (engine error, host fault, or checkpoint overflow) so a
            // relaunch is never stuck with an open entry and no checkpoint.
            if let Some(entry) = self.device.alive.copy.as_ref().and_then(Record::entry)
                && let Some(closed) = noted(
                    &self.plan,
                    &self.device.disk.counts,
                    entry,
                    nux_machine::NoteKind::Ended,
                    self.now,
                )
            {
                self.device.disk.counts = closed;
            } else {
                for (index, row) in self.device.disk.counts.entries.iter().enumerate() {
                    if row.open
                        && let Ok(idx) = u32::try_from(index)
                        && let Some(closed) = noted(
                            &self.plan,
                            &self.device.disk.counts,
                            EntryId(idx),
                            nux_machine::NoteKind::Ended,
                            self.now,
                        )
                    {
                        self.device.disk.counts = closed;
                        break;
                    }
                }
            }
            self.device.disk.given = None;
        }
        let shared = self.is_empty_surface();
        let env = self.device.alive.view.environment.clone();
        for peer in self.peers.values_mut() {
            peer.clear_journey(shared, env.clone());
        }
        self.fields = Fields::new();
        self.islands.clear();
        self.drawn_fields.clear();
        self.open_selects.clear();
        self.select_displays.clear();
    }

    /// The compiled records. Always empty because Experiences run directly on
    /// an empty command-built surface (`File::new_empty_surface` /
    /// `nux_file_new_empty`) with no `.riv` scene file.
    pub fn records(&self) -> &[u8] {
        &[]
    }

    /// Whether this build runs on an empty command-built surface with host
    /// asset registration (always `true`).
    pub fn is_empty_surface(&self) -> bool {
        true
    }

    /// The artboard index (`0`, the default `"main"` artboard on an empty
    /// command-built surface) for the native page whose bottom entry is
    /// `presentation`. [`Status::InScene`] for a row drawn inside the page
    /// beneath it.
    pub fn artboard(&self, presentation: Presentation) -> Result<u32, Status> {
        if !self.current(presentation) {
            return Err(Status::UnknownInstance);
        }
        if self.in_scene(Instance(presentation.instance)) {
            return Err(Status::InScene);
        }
        let presented = on_stack(self.device.alive.copy.as_ref());
        let instance = Instance(presentation.instance);
        let exists = presented
            .iter()
            .find(|one| one.instance() == instance)
            .and_then(|one| one.component(self.plan.tables()))
            .is_some();
        if exists { Ok(0) } else { Err(Status::UnknownInstance) }
    }

    /// The color, 0xAARRGGBB, the host clears the surface of the
    /// presentation `presentation` to before it draws: its component's
    /// canvas.
    pub fn canvas(&self, presentation: Presentation) -> Result<u32, Status> {
        if !self.current(presentation) {
            return Err(Status::UnknownInstance);
        }
        let tables = self.plan.tables();
        on_stack(self.device.alive.copy.as_ref())
            .iter()
            .find(|one| one.instance() == Instance(presentation.instance))
            .and_then(|one| one.component(tables))
            .and_then(|component| tables.components.get(component.index()))
            .map(|row| row.canvas)
            .ok_or(Status::UnknownInstance)
    }

    /// The scene's assets, each at its position among them: what the host
    /// registers before drawing.
    pub fn assets(&self) -> &[SceneAsset] {
        self.plan.assets()
    }

    /// Distinct non-empty runtime image asset addresses referenced by
    /// command-route `image <string>` bindings (not listed in [`Self::assets`]),
    /// in deterministic first-seen order. Hosts register placeholders for unseen
    /// addresses before applying pending command batches and update them in place
    /// via `register_image` when bytes arrive (UNIV-8019).
    pub fn runtime_image_assets(&self) -> &[String] {
        &self.runtime_images
    }

    /// Distinct non-empty runtime video asset addresses referenced by
    /// command-route `video <string>` bindings (not listed in [`Self::assets`]),
    /// in deterministic first-seen order (UNIV-8051).
    pub fn runtime_video_assets(&self) -> &[String] {
        &self.runtime_videos
    }

    /// Bitmask of `VIDEO_EVENT_*` handlers currently armed on `video` on the
    /// native page whose bottom entry is `page`. Returns `0` when the video is
    /// no longer live or binds no playback events; hosts only arm/poll
    /// `timeupdate` when `(flags & VIDEO_EVENT_TIMEUPDATE) != 0`.
    pub fn video_events_armed(&self, page: Presentation, video: SceneTarget, path: &[Segment]) -> Result<u32, Status> {
        if self.ended.is_some() {
            return Err(Status::Ended);
        }
        if page.journey == self.journey && self.leaving.contains_key(&page.instance) {
            return Ok(0);
        }
        if !self.current(page) {
            return Err(Status::UnknownInstance);
        }
        if !path.is_empty() {
            return Ok(0);
        }
        let presented = on_stack(self.device.alive.copy.as_ref());
        for instance in self.surface_active_rows(page.instance) {
            let Some(comp) = presented
                .iter()
                .find(|one| one.instance() == instance)
                .and_then(|one| one.component(self.plan.tables()))
            else {
                continue;
            };
            let mapped_video = match video {
                SceneTarget::Loaded(local_id) => SceneTarget::Loaded(local_id),
                SceneTarget::Created(id) => SceneTarget::Created(self.to_machine_id(instance.0, id)),
            };
            if let Ok(flags) = surface_video_events_armed(&self.plan, &self.device.alive.view, comp, instance, mapped_video, path)
                && flags != 0
            {
                return Ok(flags);
            }
        }
        Ok(0)
    }

    /// The moment the events of later driver rounds are stepped at.
    pub fn set_now(&mut self, now: i64) {
        self.now = self.standalone_now(Moment(now));
    }

    /// The native page a driver for `presentation` stands for: no fault has
    /// ended the session, the record presents it, drawn in an artboard, and
    /// it is its page's bottom entry ([`Session::artboard`]).
    pub fn driver_for(&self, presentation: Presentation) -> Result<Presentation, Status> {
        if self.ended.is_some() {
            return Err(Status::Ended);
        }
        self.artboard(presentation).map(|_| presentation)
    }

    /// Whether the session holds scene writes for the native page whose
    /// bottom entry is `presentation` that no round has applied yet: for
    /// any row of it, or any row that has left it (what was held when it
    /// left, a phase or a size, or the removal the host released), or a use
    /// of a row of it that a step left empty, once the engine has given it
    /// an instance again ([`Emptied`]). The
    /// next round of its driver applies them, and
    /// only its player's step runs that round. A write lands here from any
    /// delivery, a round of another page's driver included. A row waiting
    /// for its first phase write owes nothing: what is held for it waits
    /// with it ([`Session::waiting`]), so a host is never asked to step for
    /// a row it has not yet started.
    /// [`Status::InScene`] for a row drawn inside the page beneath it.
    pub fn holds_writes(&self, presentation: Presentation) -> Result<bool, Status> {
        if self.ended.is_some() {
            return Err(Status::Ended);
        }
        if !self.current(presentation) {
            return Err(Status::UnknownInstance);
        }
        let bottom = Instance(presentation.instance);
        if self.in_scene(bottom) {
            return Err(Status::InScene);
        }
        let stack = on_stack(self.device.alive.copy.as_ref());
        let rows_of = page_entries(self.plan.tables(), &stack, bottom);
        let rows = rows_of.iter().any(|row| {
            !self.waiting.contains(&row.0)
                && (self.held.get(&row.0).is_some_and(|operations| !operations.is_empty()) || self.surface_pre_slept.contains(&row.0))
        });
        let left = self.leaving.values().any(|one| one.page == bottom.0 && (one.left || !one.held.is_empty()));
        let surface_fades = self.surface_pending_ops.get(&bottom.0).is_some_and(|ops| !ops.is_empty())
            || !self.pending_interactive_commits.is_empty()
            || self.interactive_back.as_ref().is_some_and(|back| {
                back.page == bottom.0
                    && !back.presses_only
                    && (back.dirty || (!matches!(back.clock, PresentationClock::Interactive { .. }) && back.last_now != Some(self.now)))
            })
            || self.surface_fades.iter().any(|(row, fade)| {
                fade.page == bottom.0
                    && !self.waiting.contains(row)
                    && !fade.completed
                    && (fade.dirty || (!matches!(fade.clock, PresentationClock::Interactive { .. }) && fade.last_now != Some(self.now)))
            });
        Ok(rows || left || surface_fades)
    }

    /// Where the row `presentation` is: shown, or left from a page still
    /// shown. [`Status::Ended`] once a fault has ended the session, and
    /// [`Status::UnknownInstance`] for any other.
    fn row_at(&self, presentation: Presentation) -> Result<RowAt, Status> {
        if self.ended.is_some() {
            return Err(Status::Ended);
        }
        if presentation.journey != self.journey {
            return Err(Status::UnknownInstance);
        }
        if let Some(one) = self.leaving.get(&presentation.instance) {
            return Ok(RowAt { page: Instance(one.page), left: Some(one.component), presented: one.presented, timing: one.timing });
        }
        let stack = self.stack();
        let t = self.plan.tables();
        let instance = Instance(presentation.instance);
        let page = native_page(t, &stack, instance).ok_or(Status::UnknownInstance)?;
        let entry = stack.iter().find(|one| one.instance == instance).ok_or(Status::UnknownInstance)?;
        let (_, presented) = route_of(t, entry.shown).ok_or(Status::UnknownInstance)?;
        let timing = route_timing(t, entry.shown);
        Ok(RowAt { page, left: None, presented, timing })
    }

    /// The component's transition metadata for `presentation` at `at`.
    fn component_transition(&self, presentation: Presentation, at: &RowAt) -> Option<&ComponentTransition> {
        let comp = match at.left {
            Some(component_id) => component_id,
            None => self.component_of(Instance(presentation.instance))?,
        };
        self.plan.transition(comp)
    }

    /// Effective presentation timing for `presentation` at `at`: prefers the
    /// route's own `StackRouteRow.timing`, falling back to `ComponentTransition`.
    fn presentation_timing(&self, presentation: Presentation, at: &RowAt) -> Option<PresentationTiming> {
        if !matches!(at.presented, primer_plan::Presentation::Fade | primer_plan::Presentation::Custom) {
            return None;
        }
        at.timing.or_else(|| self.component_transition(presentation, at).map(|t| t.timing))
    }

    /// Resolve dynamic `shared-element=` flight and carry pairs live between
    /// `lower_id` (`lower_comp`) and `upper_id` (`upper_comp`).
    fn resolve_shared_between(
        &self,
        lower_id: Instance,
        lower_comp: ComponentId,
        upper_id: Instance,
        upper_comp: ComponentId,
    ) -> ResolvedSharedPairs {
        let lower_iv = self
            .device
            .alive
            .view
            .of(lower_id)
            .or_else(|| self.leaving.get(&lower_id.0).and_then(|one| one.last_view.as_ref()));
        let upper_iv = self
            .device
            .alive
            .view
            .of(upper_id)
            .or_else(|| self.leaving.get(&upper_id.0).and_then(|one| one.last_view.as_ref()));
        let (Some(lower_iv), Some(upper_iv)) = (lower_iv, upper_iv) else {
            return ResolvedSharedPairs::default();
        };
        let lower_els = surface_shared_elements(&self.plan, lower_comp, lower_iv);
        let upper_els = surface_shared_elements(&self.plan, upper_comp, upper_iv);
        resolve_surface_shared_pairs(&lower_els, &upper_els)
    }

    /// The native page the row `presentation` is drawn in, by the
    /// presentation of its bottom entry: itself for a native page's own
    /// entry. A row that has left answers the page it left.
    pub fn native_page(&self, presentation: Presentation) -> Result<Presentation, Status> {
        let at = self.row_at(presentation)?;
        Ok(Presentation { journey: presentation.journey, instance: at.page.0 })
    }

    /// The key the row `presentation` is mounted by in the page's list
    /// ([`row_key`]), for a row shown or one that has left.
    pub fn row_key(&self, presentation: Presentation) -> Result<[u8; 9], Status> {
        self.row_at(presentation)?;
        row_key(Instance(presentation.instance)).map_err(|_| Status::UnknownInstance)
    }

    /// Legacy page-list accessor; command-built surfaces have no `.riv` page list.
    pub fn page_list(&self) -> Result<&'static str, Status> {
        Err(Status::NoArtboard)
    }

    /// Hold `phase` for the row `presentation`, shown or left, for its
    /// page's next round, with the step it plays; what it said had ended is
    /// cleared. An entering or an exiting write chooses that step
    /// ([`Session::chosen`]), and it holds until the row's next such write,
    /// so the environment changing mid-step changes nothing in flight; an
    /// idle write ends the step chosen. The first phase write for a row
    /// releases what waited for it, its mount first ([`Session::waiting`]),
    /// so that round mounts it and applies its phase together. Whether a
    /// phase was held: none for a row that plays a cut, which comes and goes
    /// at once (its first write still releases its mount), and none for a
    /// native page's own entry, which the platform presents.
    pub fn write_phase(&mut self, presentation: Presentation, phase: Phase) -> Result<bool, Status> {
        let at = self.row_at(presentation)?;
        self.halves.remove(&presentation.instance);
        if at.left.is_none() && at.page.0 == presentation.instance {
            return Ok(false);
        }
        self.waiting.remove(&presentation.instance);
        if self.leaving.get(&presentation.instance).is_some_and(|one| one.left) {
            return Ok(false);
        }
        let played = match phase {
            Phase::Idle => self.played(presentation, &at),
            Phase::Entering | Phase::Exiting => {
                let chosen = self.chosen(presentation, &at);
                self.steps.insert(presentation.instance, (at.left.is_some(), chosen));
                self.begun.remove(&presentation.instance);
                chosen
            }
        };
        if played == Played::Cut {
            self.finish_surface_fade(presentation.instance, true, false, true);
            self.end_interrupted_surface_flights(at.page.0);
            return Ok(false);
        }
        if phase == Phase::Idle {
            let keep_flights = at.left.is_some();
            let restore_opacity = at.left.is_none();
            let had_fade = self.finish_surface_fade(presentation.instance, restore_opacity, keep_flights, true);
            return Ok(had_fade);
        }
        let Some(component) = at.left.or_else(|| self.component_of(Instance(presentation.instance))) else {
            self.finish_surface_fade(presentation.instance, at.left.is_none(), false, true);
            self.end_interrupted_surface_flights(at.page.0);
            return Ok(false);
        };
        let timing = self.presentation_timing(presentation, &at);
        let active_half = timing.map(|t| if phase == Phase::Entering { t.enter } else { t.exit });
        let Some(active_half) = active_half.filter(|h| h.duration_ms > 0) else {
            self.finish_surface_fade(presentation.instance, at.left.is_none(), false, true);
            self.end_interrupted_surface_flights(at.page.0);
            return Ok(false);
        };
        let duration_ms = active_half.duration_ms;
        let (move_pairs, move_carried) = match played {
            Played::Move { other, beneath, back } => {
                let mut resolved = self.resolve_shared_between(other, beneath, Instance(presentation.instance), component);
                if back {
                    resolved.carried.retain(|pair| {
                        self.surface_carried_paths.get(&presentation.instance).is_some_and(|entries| {
                            entries.iter().any(|(orig_other, orig_lower, orig_upper)| {
                                *orig_other == other.0 && *orig_lower == pair.lower_path && *orig_upper == pair.upper_path
                            })
                        })
                    });
                }
                (resolved.flights, resolved.carried)
            }
            Played::Fade | Played::Carry { .. } | Played::Cut => (Vec::new(), Vec::new()),
        };
        let half = if phase == Phase::Entering { Half::Entered } else { Half::Exited };
        let (from_factor, to_factor) = if phase == Phase::Entering {
            (0.0, 1.0)
        } else {
            let prev = self
                .leaving
                .get_mut(&presentation.instance)
                .and_then(|one| one.interrupted_factor.take())
                .or_else(|| {
                    self.surface_fades
                        .get(&presentation.instance)
                        .map(|f| if f.last_now.is_some() { f.last_factor } else { f.factor_at(self.now) })
                })
                .unwrap_or(1.0);
            (prev, 0.0)
        };
        let under = if phase == Phase::Entering {
            self.arrived
                .get(&presentation.instance)
                .and_then(|arrival| arrival.over)
                .filter(|other| self.of_page(at.page.0, *other))
                .and_then(|other| self.component_of(other).map(|comp| (other.0, comp)))
        } else {
            None
        };
        let move_spec = match played {
            Played::Move { other, beneath, .. }
                if self.of_page(at.page.0, other)
                    && !self.waiting.contains(&other.0)
                    && (!move_pairs.is_empty() || !move_carried.is_empty()) =>
            {
                Some(SurfaceMoveSpec {
                    other_id: other.0,
                    other_comp: beneath,
                    pairs: move_pairs,
                    carried: Vec::new(),
                    waiting_for_carry: !move_carried.is_empty(),
                    active_copies: Vec::new(),
                    from_root_opacity_pinned: false,
                })
            }
            _ => None,
        };
        let keep_flights = move_spec.is_some();
        self.finish_surface_fade(presentation.instance, false, keep_flights, true);
        if !keep_flights {
            self.end_interrupted_surface_flights(at.page.0);
        }
        self.surface_fades.insert(
            presentation.instance,
            SurfaceFade {
                page: at.page.0,
                component,
                half,
                reduce_motion: self.device.alive.view.environment.reduce_motion,
                under,
                move_spec,
                from_factor,
                to_factor,
                last_factor: from_factor,
                last_eased: 0.0,
                timing: active_half,
                clock: PresentationClock::Timed { started_at: self.now, duration_ms },
                dirty: true,
                last_now: None,
                completed: false,
            },
        );
        Ok(true)
    }

    /// The step the row `presentation` at `at` plays: the one its last
    /// entering or exiting write chose, while it is where it was then
    /// (shown, or left), and otherwise the one such a write would choose
    /// now ([`Session::chosen`]).
    fn played(&self, presentation: Presentation, at: &RowAt) -> Played {
        match self.steps.get(&presentation.instance) {
            Some((left, played)) if *left == at.left.is_some() => *played,
            _ => self.chosen(presentation, at),
        }
    }

    /// The step the row `presentation` at `at` plays, chosen now, by its
    /// style:
    /// - a native page's own entry, and a `none` row, cut, and so does a
    ///   first entry that says `move`, which has no page beneath and
    ///   arrives as a cover;
    /// - a `fade` row plays the plain fade;
    /// - a row that arrived beneath another in one step, and one that left
    ///   beneath the top or as another arrived in its place, cuts, whatever
    ///   its style: the other row's step plays;
    /// - a `move` row arriving plays its step over the row that was on top
    ///   of its page, and leaving, its step back to the row on top now
    ///   ([`Arrival`], [`Exit`]). It plays the plain fade with Reduce Motion
    ///   on, when its page arrived with it, when the two share no `id` that
    ///   flies (their step's number is the plain fade's), and as the top of
    ///   several rows that leave at once, whatever the row it returns to
    ///   shows. With Reduce Motion on, a step that carries a living
    ///   instance is still begun and ended, at once, before the fade
    ///   ([`Played::Carry`]).
    ///
    /// A row whose component carries no plain fade cuts.
    fn chosen(&self, presentation: Presentation, at: &RowAt) -> Played {
        let instance = Instance(presentation.instance);
        if at.left.is_none() && at.page == instance {
            return Played::Cut;
        }
        let Some(timing) = self.presentation_timing(presentation, at) else {
            return Played::Cut;
        };
        let reduce_motion = self.device.alive.view.environment.reduce_motion;
        let fade = if timing.enter.duration_ms > 0 || timing.exit.duration_ms > 0 {
            Played::Fade
        } else {
            Played::Cut
        };
        if !matches!(at.presented, primer_plan::Presentation::Fade | primer_plan::Presentation::Custom) {
            return Played::Cut;
        }
        // Where the row stands in its step comes before its style: a row
        // beneath the top of its step plays nothing, a `fade` one too.
        let (other, back) = match (at.left, self.leaving.get(&instance.0)) {
            (Some(_), Some(one)) => match one.exit {
                Exit::Under => return Played::Cut,
                Exit::Several => return fade,
                Exit::Back(to) => (Some(to), true),
            },
            _ => match self.arrived.get(&instance.0) {
                Some(arrival) if !arrival.top => return Played::Cut,
                Some(arrival) => (arrival.over, false),
                None => (None, false),
            },
        };
        if at.presented == primer_plan::Presentation::Fade {
            return fade;
        }
        let Some(other) = other.filter(|other| self.of_page(at.page.0, *other)) else {
            return fade;
        };
        let (Some(upper_comp), Some(beneath_comp)) = (at.left.or_else(|| self.component_of(instance)), self.component_of(other)) else {
            return fade;
        };
        let mut resolved = self.resolve_shared_between(other, beneath_comp, instance, upper_comp);
        if back {
            resolved.carried.retain(|pair| {
                self.surface_carried_paths.get(&instance.0).is_some_and(|entries| {
                    entries.iter().any(|(orig_other, orig_lower, orig_upper)| {
                        *orig_other == other.0 && *orig_lower == pair.lower_path && *orig_upper == pair.upper_path
                    })
                })
            });
        }
        if resolved.flights.is_empty() && resolved.carried.is_empty() {
            return fade;
        }
        if reduce_motion {
            if resolved.carried.is_empty() || fade == Played::Cut {
                fade
            } else {
                Played::Carry { other, beneath: beneath_comp, back }
            }
        } else {
            Played::Move { other, beneath: beneath_comp, back }
        }
    }

    /// The component the row `instance` shows: shown, or left from a page
    /// still shown.
    fn component_of(&self, instance: Instance) -> Option<ComponentId> {
        if let Some(one) = self.leaving.get(&instance.0) {
            return Some(one.component);
        }
        let stack = on_stack(self.device.alive.copy.as_ref());
        stack.iter().find(|one| one.instance == instance).and_then(|one| Stacked::component(one, self.plan.tables()))
    }

    /// The component and live (or leaving-snapshot) `InstanceView` for `presentation`,
    /// used by empty-surface hosts to locate command-created shared elements on both
    /// entering and leaving rows during `presentation="move"`.
    pub fn row_view(&self, presentation: Presentation) -> Option<(ComponentId, &nux_machine::InstanceView)> {
        if self.ended.is_some() || presentation.journey != self.journey {
            return None;
        }
        if let Some(one) = self.leaving.get(&presentation.instance) {
            return one.last_view.as_ref().map(|view| (one.component, view));
        }
        let instance = Instance(presentation.instance);
        let comp = self.component_of(instance)?;
        let view = self.device.alive.view.of(instance)?;
        Some((comp, view))
    }

    /// The step the row `presentation` plays ([`Session::played`]): a cut;
    /// the plain fade, with its halves' lengths; or a named step, with the
    /// other row, the step's name for the engine and how long it lasts.
    /// Read after the write that starts the step, it is the step that
    /// write chose; before, the one it would choose now.
    pub fn row_step(&self, presentation: Presentation) -> Result<RowStep, Status> {
        let at = self.row_at(presentation)?;
        let played = self.played(presentation, &at);
        if played == Played::Cut {
            return Ok(RowStep::Cut);
        }
        let Some(timing) = self.presentation_timing(presentation, &at) else {
            return Ok(RowStep::Cut);
        };
        let halves = PresentationDurations {
            entering_ms: timing.enter.duration_ms,
            exiting_ms: timing.exit.duration_ms,
        };
        Ok(match played {
            Played::Cut => RowStep::Cut,
            Played::Fade => RowStep::Fade(halves),
            Played::Carry { other, .. } => RowStep::FadeCarrying { halves, other: other.0 },
            Played::Move { other, back, .. } => RowStep::Move {
                other: other.0,
                length_ms: if back { timing.exit.duration_ms } else { timing.enter.duration_ms },
            },
        })
    }

    /// The half of its step the row `presentation`'s machine said had
    /// ended since its phase was last written, if one has.
    pub fn half(&self, presentation: Presentation) -> Result<Option<Half>, Status> {
        self.row_at(presentation)?;
        Ok(self.halves.get(&presentation.instance).copied())
    }

    /// The host says the row `presentation`, which left the stack, has
    /// left the page: its page's next round removes it.
    /// [`Status::UnknownInstance`] for a row that has not left the stack,
    /// and for one popped before it was mounted, which is forgotten.
    pub fn left(&mut self, presentation: Presentation) -> Result<(), Status> {
        let at = self.row_at(presentation)?;
        self.finish_surface_fade(presentation.instance, false, false, true);
        self.end_interrupted_surface_flights(at.page.0);
        let one = self.leaving.get_mut(&presentation.instance).ok_or(Status::UnknownInstance)?;
        one.left = true;
        Ok(())
    }

    /// Whether an interactive presentation gesture (`interactive_back` or
    /// `native_interactive`) currently fences external machine deliveries
    /// (`UNIV-5611`).
    fn is_interactive_fenced(&self) -> bool {
        self.interactive_back.is_some() || self.native_interactive.is_some()
    }

    /// Return the presentation currently being scrubbed or spring-settled by an
    /// active Wake-Beneath [`InteractiveBack`], if any.
    pub fn interactive_back_active(&self) -> Option<Presentation> {
        self.interactive_back.as_ref().map(|b| Presentation {
            journey: self.journey,
            instance: b.top_id,
        })
    }

    /// Pure, read-only probe checking whether pressing `(instance, handler)`
    /// removes `top` from the stack while keeping `under` alive on the stack
    /// (zero mutation, zero effects run).
    fn probe_press_pops_to(&self, instance: Instance, handler: HandlerId, top: Instance, under: Instance) -> bool {
        let Some(record) = self.device.alive.copy.as_ref().filter(|r| r.ended().is_none()).cloned() else {
            return false;
        };
        let event = Event {
            now: self.now,
            side: Side::Client,
            plan: self.plan.name(),
            generation: record.generation(),
            kind: EventKind::Scene {
                instance,
                path: Vec::new(),
                heard: Heard::Handler(handler),
                values: Vec::new(),
            },
        };
        let result = step(&self.plan, record, self.device.alive.view.clone(), event);
        if result.record.ended().is_some() {
            return false;
        }
        let after = result.record.stack();
        !after.iter().any(|s| s.instance == top) && after.iter().any(|s| s.instance == under)
    }

    /// Begin (or re-catch mid-settle) a Wake-Beneath Lazy-Commit interactive
    /// back/dismiss gesture on an in-scene `"custom"` or `"fade"` route
    /// (spec §5.3).
    ///
    /// Returns `Ok(true)` when the gesture is admitted and active, or
    /// `Ok(false)` when `swipe_would` reports `Stays` or the row is not an
    /// interactive top in-scene route. Zero `Record` state is mutated here.
    pub fn presentation_begin_interactive(&mut self, presentation: Presentation, gesture: Gesture) -> Result<bool, Status> {
        let at = self.row_at(presentation)?;
        if at.left.is_some() {
            return Ok(false);
        }
        // Mid-settle re-catch or idempotent re-begin on the same presentation.
        if let Some(back) = self.interactive_back.as_mut() {
            if back.top_id == presentation.instance {
                let (cur_p, _) = back.clock.eval_at(self.now, back.timing.curve);
                back.clock = PresentationClock::Interactive { progress: cur_p };
                back.dirty = true;
                return Ok(true);
            }
            return Ok(false);
        }
        if !matches!(at.presented, primer_plan::Presentation::Custom | primer_plan::Presentation::Fade) {
            return Ok(false);
        }
        let stack = self.stack();
        let Some(index) = stack.iter().position(|on| on.instance.0 == presentation.instance) else {
            return Ok(false);
        };
        if index == 0 || index.saturating_add(1) != stack.len() {
            return Ok(false);
        }
        let under_entry = stack[index - 1];
        let t = self.plan.tables();
        if native_page(t, &stack, under_entry.instance) != Some(at.page) {
            return Ok(false);
        }
        let Some(top_comp) = self.component_of(Instance(presentation.instance)) else {
            return Ok(false);
        };
        let Some(under_comp) = self.component_of(under_entry.instance) else {
            return Ok(false);
        };
        let Some(does) = self.swipe_would(index, gesture) else {
            return Ok(false);
        };
        let (action, would_pop) = match does {
            SwipeDoes::Stays => return Ok(false),
            SwipeDoes::Closes { instance } => (InteractiveAction::Close { instance }, true),
            SwipeDoes::Presses { instance, handler } => {
                let pops = self.probe_press_pops_to(instance, handler, Instance(presentation.instance), under_entry.instance);
                (InteractiveAction::Press { instance, handler }, pops)
            }
        };
        let is_custom = at.presented == primer_plan::Presentation::Custom;
        let reduce_motion = self.device.alive.view.environment.reduce_motion;
        let initial_progress = self
            .surface_fades
            .get(&presentation.instance)
            .map(|f| if f.last_now.is_some() { f.last_factor } else { f.factor_at(self.now) })
            .unwrap_or(1.0);
        if self.surface_fades.contains_key(&presentation.instance) {
            let keep_flights = would_pop && is_custom && !reduce_motion;
            self.finish_surface_fade(presentation.instance, false, keep_flights, false);
        }
        let (pairs, carried) = if would_pop && is_custom && !reduce_motion {
            let mut resolved = self.resolve_shared_between(under_entry.instance, under_comp, Instance(presentation.instance), top_comp);
            resolved.carried.retain(|pair| {
                self.surface_carried_paths.get(&presentation.instance).is_some_and(|entries| {
                    entries.iter().any(|(orig_other, orig_lower, orig_upper)| {
                        *orig_other == under_entry.instance.0
                            && *orig_lower == pair.lower_path
                            && *orig_upper == pair.upper_path
                    })
                })
            });
            (resolved.flights, resolved.carried)
        } else {
            (Vec::new(), Vec::new())
        };
        let timing = self
            .presentation_timing(presentation, &at)
            .map(|pt| pt.exit)
            .unwrap_or_else(|| PresentationTiming::default_timing().exit);
        self.interactive_back = Some(InteractiveBack {
            page: at.page.0,
            top_id: presentation.instance,
            top_comp,
            under_id: under_entry.instance.0,
            under_comp,
            reduce_motion,
            presses_only: !would_pop,
            action,
            timing,
            clock: PresentationClock::Interactive { progress: initial_progress },
            pairs,
            carried,
            active_copies: Vec::new(),
            from_root_opacity_pinned: false,
            woke_under: false,
            dirty: true,
            last_now: None,
            last_progress: initial_progress,
        });
        Ok(true)
    }

    /// Drive an active interactive presentation (Wake-Beneath `InteractiveBack`
    /// or an active `SurfaceFade`) at finger progress `progress`
    /// (`1.0` resting on top -> `0.0` dismissed for `InteractiveBack`, or
    /// `0.0 -> 1.0` for an entering `SurfaceFade`).
    pub fn presentation_scrub(&mut self, presentation: Presentation, progress: f32) -> Result<(), Status> {
        self.row_at(presentation)?;
        if !progress.is_finite() {
            return Err(Status::ReplyDoesNotFit);
        }
        if let Some(back) = self.interactive_back.as_mut()
            && back.top_id == presentation.instance
        {
            back.clock = PresentationClock::Interactive { progress };
            back.dirty = true;
            return Ok(());
        }
        if let Some(fade) = self.surface_fades.get_mut(&presentation.instance)
            && !fade.completed
        {
            fade.clock = PresentationClock::Interactive { progress };
            fade.dirty = true;
        }
        Ok(())
    }

    /// Release an interactively scrubbed presentation, settling smoothly via
    /// the analytical 3-regime velocity-injected damped spring (`spec §5.1`).
    ///
    /// For Wake-Beneath `InteractiveBack`, `commit = true` settles toward `0.0`
    /// (dismissed) and `commit = false` settles back to `1.0` (cancelled);
    /// `velocity` is in presentation progress units/sec (negative toward `0.0`).
    /// For an entering `SurfaceFade`, `commit = true` settles toward `1.0` and
    /// `commit = false` settles back to `0.0`.
    pub fn presentation_release(&mut self, presentation: Presentation, commit: bool, velocity: f32) -> Result<(), Status> {
        self.row_at(presentation)?;
        if !velocity.is_finite() {
            return Err(Status::ReplyDoesNotFit);
        }
        if self.interactive_back.as_ref().is_some_and(|b| b.top_id == presentation.instance) {
            let presses_only = self.interactive_back.as_ref().is_some_and(|b| b.presses_only);
            if presses_only {
                let Some(back) = self.interactive_back.take() else {
                    return Ok(());
                };
                if commit {
                    self.dispatch_interactive_action(back.action, false)?;
                }
                self.drain_queued_external()?;
                return Ok(());
            }
            if let Some(back) = self.interactive_back.as_mut() {
                let (cur_p, cur_v) = back.clock.eval_at(self.now, back.timing.curve);
                let target = if commit { 0.0_f32 } else { 1.0_f32 };
                let x0 = f64::from(cur_p) - f64::from(target);
                let raw_v = if matches!(back.clock, PresentationClock::SpringSettling { .. }) && velocity == 0.0 {
                    f64::from(cur_v)
                } else {
                    f64::from(velocity)
                };
                let v0 = raw_v.clamp(-MAX_RELEASE_VELOCITY, MAX_RELEASE_VELOCITY);
                let (omega0, zeta) = spring_params_from_curve(back.timing.curve);
                let rest_ms = if back.reduce_motion {
                    0
                } else {
                    let rest_s = spring_ivp_rest_time(omega0, zeta, x0, v0);
                    (rest_s * 1000.0).ceil().max(0.0) as u64
                };
                back.clock = PresentationClock::SpringSettling {
                    target,
                    x0,
                    v0,
                    omega0,
                    zeta,
                    started_at: self.now,
                    rest_ms,
                    commit,
                };
                back.dirty = true;
            }
            return Ok(());
        }
        if let Some(fade) = self.surface_fades.get_mut(&presentation.instance)
            && !fade.completed
        {
            let (cur_p, cur_v) = fade.clock.eval_at(self.now, fade.timing.curve);
            let target = if commit { 1.0_f32 } else { 0.0_f32 };
            let x0 = f64::from(cur_p) - f64::from(target);
            let raw_v = if matches!(fade.clock, PresentationClock::SpringSettling { .. }) && velocity == 0.0 {
                f64::from(cur_v)
            } else {
                f64::from(velocity)
            };
            let v0 = raw_v.clamp(-MAX_RELEASE_VELOCITY, MAX_RELEASE_VELOCITY);
            let (omega0, zeta) = spring_params_from_curve(fade.timing.curve);
            let rest_ms = if fade.reduce_motion {
                0
            } else {
                let rest_s = spring_ivp_rest_time(omega0, zeta, x0, v0);
                (rest_s * 1000.0).ceil().max(0.0) as u64
            };
            fade.clock = PresentationClock::SpringSettling {
                target,
                x0,
                v0,
                omega0,
                zeta,
                started_at: self.now,
                rest_ms,
                commit,
            };
            fade.dirty = true;
        }
        Ok(())
    }

    /// Begin a native platform interactive transition fence (UIKit interactive
    /// pop/sheet or Android predictive back) so external events queue FIFO
    /// behind it (`UNIV-5611`).
    pub fn presentation_begin_native_interactive(&mut self, presentation: Presentation) -> Result<(), Status> {
        self.row_at(presentation)?;
        self.native_interactive = Some(presentation);
        Ok(())
    }

    /// End the native platform interactive transition fence and flush any
    /// queued external events in FIFO order.
    pub fn presentation_end_native_interactive(&mut self, presentation: Presentation) -> Result<(), Status> {
        if self.ended.is_some() {
            return Err(Status::Ended);
        }
        if self.native_interactive == Some(presentation) {
            self.native_interactive = None;
            self.drain_queued_external()?;
        }
        Ok(())
    }

    /// Force-settle any active interactive presentation (app backgrounding,
    /// `Adopt` hot-reload, or host teardown, spec §5.3.6):
    /// - If in `SettlingCommit`, commits immediately (`already_settled = true`).
    /// - If in `Scrubbing` or `SettlingCancel`, cancels immediately, restores
    ///   `top` opacity/progress, and re-sleeps `under`.
    /// - Clears any `native_interactive` fence and flushes queued external events.
    pub fn presentation_force_settle_interactive(&mut self) -> Result<(), Status> {
        self.native_interactive = None;
        if let Some(back) = self.interactive_back.take() {
            let should_commit = matches!(back.clock, PresentationClock::SpringSettling { commit: true, .. });
            if back.presses_only {
                if should_commit {
                    self.dispatch_interactive_action(back.action, false)?;
                }
            } else if should_commit {
                self.queue_interactive_end_flights(&back);
                self.execute_interactive_commit(PendingInteractiveCommit {
                    top_id: back.top_id,
                    under_id: back.under_id,
                    action: back.action,
                    carried: back.carried,
                })?;
                self.flush_already_settled_leaving(back.page, back.top_id);
            } else {
                self.queue_interactive_cancel_ops(&back);
            }
        }
        self.drain_queued_external()
    }

    fn queue_interactive_end_flights(&mut self, back: &InteractiveBack) {
        let mut record_ids = self.surface_interrupted_flight_records.remove(&back.page).unwrap_or_default();
        self.surface_interrupted_flight_states.remove(&back.page);
        record_ids.extend(back.active_copies.iter().map(|c| c.record_id));
        if !record_ids.is_empty()
            && let Ok(end_ops) = surface_end_flights_operations(&record_ids)
        {
            self.surface_pending_ops.entry(back.page).or_default().extend(end_ops);
        }
    }

    fn queue_interactive_cancel_ops(&mut self, back: &InteractiveBack) {
        self.queue_interactive_end_flights(back);
        let mut ops = Vec::new();
        if let Some(iv) = self.device.alive.view.of(Instance(back.top_id)) {
            if let Ok(restored) = surface_opacity_operations(&self.plan, back.top_comp, iv, 1.0) {
                ops.extend(self.translate_ops_for_page(back.page, restored));
            }
            let settled_progress = surface_presentation_progress_operations(&self.plan, back.top_comp, iv, 1.0);
            if !settled_progress.is_empty() {
                ops.extend(self.translate_ops_for_page(back.page, settled_progress));
            }
        }
        let sleep_under = if back.woke_under
            && let Some(under_iv) = self.device.alive.view.of(Instance(back.under_id))
            && under_iv.asleep
            && let Ok(sleeps) = surface_sleep_operations(&self.plan, back.under_comp, under_iv, true)
        {
            ops.extend(self.translate_ops_for_page(back.page, sleeps));
            Some((back.under_id, back.under_comp))
        } else {
            None
        };
        if !ops.is_empty() {
            self.surface_pending_ops.entry(back.page).or_default().extend(ops);
        }
        crate::peer::mirror_presentation_end_to_peers(
            self,
            back.page,
            back.top_id,
            back.top_comp,
            true,
            sleep_under,
        );
    }

    fn dispatch_interactive_action(&mut self, action: InteractiveAction, already_settled_top: bool) -> Result<(), Status> {
        let kind = match action {
            InteractiveAction::Close { instance } => EventKind::Closed { instance },
            InteractiveAction::Press { instance, handler } => EventKind::Scene {
                instance,
                path: Vec::new(),
                heard: Heard::Handler(handler),
                values: Vec::new(),
            },
        };
        if already_settled_top {
            let top = match action {
                InteractiveAction::Close { instance } | InteractiveAction::Press { instance, .. } => instance.0,
            };
            self.already_settled_exits.insert(top);
        }
        let prev_bypass = self.bypass_interactive_fence;
        self.bypass_interactive_fence = true;
        let res = self.deliver(kind, self.now);
        self.bypass_interactive_fence = prev_bypass;
        res
    }

    fn execute_interactive_commit(&mut self, commit: PendingInteractiveCommit) -> Result<(), Status> {
        if self.ended.is_some() || !self.record_open() {
            return Ok(());
        }
        self.already_settled_exits.insert(commit.top_id);
        let prev_bypass = self.bypass_interactive_fence;
        self.bypass_interactive_fence = true;
        let kind = match commit.action {
            InteractiveAction::Close { instance } => EventKind::Closed { instance },
            InteractiveAction::Press { instance, handler } => EventKind::Scene {
                instance,
                path: Vec::new(),
                heard: Heard::Handler(handler),
                values: Vec::new(),
            },
        };
        let res = self.deliver(kind, self.now);
        self.bypass_interactive_fence = prev_bypass;
        res?;
        // If `top` carried any `transferable` component, transfer it cleanly
        // back into `under` via `EventKind::Carried` before `top`'s subtree is
        // dropped by `apply_page` / `flush_already_settled_leaving`.
        if !commit.carried.is_empty()
            && self.leaving.contains_key(&commit.top_id)
            && self.device.alive.view.of(Instance(commit.under_id)).is_some()
        {
            let row = Instance(commit.top_id);
            let other = Instance(commit.under_id);
            for pair in commit.carried {
                if !self.record_open() {
                    break;
                }
                let (from, from_path) = (row, pair.upper_path.clone());
                let (into, into_path) = (other, pair.lower_path.clone());
                if !self.carry_taken((from, &from_path), (into, &into_path)) {
                    continue;
                }
                self.fields.carried((from, &from_path), (into, &into_path));
                let prev_bypass = self.bypass_interactive_fence;
                self.bypass_interactive_fence = true;
                let carried_res = self.deliver(Self::carried_event((from, &from_path), (into, &into_path)), self.now);
                self.bypass_interactive_fence = prev_bypass;
                carried_res?;
                if let Some(entries) = self.surface_carried_paths.get_mut(&row.0) {
                    entries.retain(|(orig_other, orig_lower, orig_upper)| {
                        !(*orig_other == other.0 && *orig_lower == pair.lower_path && *orig_upper == pair.upper_path)
                    });
                    if entries.is_empty() {
                        self.surface_carried_paths.remove(&row.0);
                        self.surface_carried_in.remove(&row.0);
                    }
                } else {
                    self.surface_carried_in.remove(&row.0);
                }
                if let Some(leaving) = self.leaving.get_mut(&from.0)
                    && let Some(updated) = self.device.alive.view.left.iter().find(|one| one.view.instance == from)
                {
                    leaving.last_view = Some(updated.view.clone());
                }
            }
        }
        Ok(())
    }

    /// Immediately tear down an `already_settled` leaving row into
    /// `surface_pending_ops` (used by `presentation_force_settle_interactive`
    /// so `self.leaving` is empty before `Session::adopt` or backgrounding).
    fn flush_already_settled_leaving(&mut self, bottom: u64, instance: u64) {
        if !self.leaving.get(&instance).is_some_and(|one| one.left) {
            return;
        }
        let Some(mut one) = self.leaving.remove(&instance) else {
            return;
        };
        let component = one.component;
        let last_view = one.last_view.take();
        self.removed.entry(bottom).or_default().insert(instance);
        self.halves.remove(&instance);
        self.steps.remove(&instance);
        self.created_video_ids.remove(&instance);
        self.video_timeupdate_at.retain(|(inst, _, _), _| *inst != instance);
        self.begun.remove(&instance);
        self.surface_carried_in.remove(&instance);
        self.surface_carried_paths.remove(&instance);
        self.last_transition_drag.remove(&instance);
        self.fields.retain(|f| f.0 != instance);
        if let Some(view) = last_view.as_ref() {
            let stack = on_stack(self.device.alive.copy.as_ref());
            let page_live = page_entries(self.plan.tables(), &stack, Instance(bottom));
            let surviving = page_live
                .iter()
                .filter_map(|&row| self.device.alive.view.of(row))
                .chain(
                    self.leaving
                        .values()
                        .filter(|other| other.page == bottom)
                        .filter_map(|other| other.last_view.as_ref()),
                );
            if let Ok(teardown) = surface_drop_operations_excluding_views(&self.plan, component, view, surviving) {
                let translated = self.translate_ops_for_page(bottom, teardown);
                self.surface_pending_ops.entry(bottom).or_default().extend(translated);
            }
        }
    }

    fn deliver_pending_interactive_commits(&mut self) -> Result<bool, Status> {
        let commits = mem::take(&mut self.pending_interactive_commits);
        if commits.is_empty() {
            return Ok(false);
        }
        for commit in commits {
            self.execute_interactive_commit(commit)?;
        }
        self.drain_queued_external()?;
        Ok(true)
    }

    fn drain_queued_external(&mut self) -> Result<(), Status> {
        if self.is_interactive_fenced() || self.queued_external.is_empty() {
            return Ok(());
        }
        let queued = mem::take(&mut self.queued_external);
        let prev_bypass = self.bypass_interactive_fence;
        self.bypass_interactive_fence = true;
        let mut result = Ok(());
        for ev in queued {
            if self.ended.is_some() {
                break;
            }
            if matches!(ev.kind, EventKind::Wake)
                && self.record_open()
                && self.device.alive.copy.as_ref().and_then(Record::wake) == Some(ev.now)
            {
                if let Err(err) = self.wake_at(ev.now) {
                    result = Err(err);
                    break;
                }
            } else if let Err(err) = self.deliver_on_side_inner(ev.kind, ev.side, ev.now, false) {
                result = Err(err);
                break;
            }
        }
        self.bypass_interactive_fence = prev_bypass;
        result
    }

    /// Land and drop any native empty-surface `LiveFlight` records that were
    /// Clear any stashed interrupted flight records and states on `page`.
    fn end_interrupted_surface_flights(&mut self, page: u64) {
        self.surface_interrupted_flight_states.remove(&page);
        let Some(stashed) = self.surface_interrupted_flight_records.remove(&page) else {
            return;
        };
        if !stashed.is_empty()
            && let Ok(ops) = surface_end_flights_operations(&stashed)
        {
            self.surface_pending_ops.entry(page).or_default().extend(ops);
        }
    }

    /// Current shared monotonic command ID high-water mark for native page
    /// `bottom` across `nux-machine`'s `InstanceView::next_id`, any leaving
    /// row snapshots, any held/orphaned allocations, and previously allocated
    /// `LiveFlight` records on `bottom`.
    fn surface_page_next_id(&self, bottom: u64) -> u64 {
        let stack = on_stack(self.device.alive.copy.as_ref());
        let page_live = page_entries(self.plan.tables(), &stack, Instance(bottom));
        let mut next = self.surface_flight_next_ids.get(&bottom).copied().unwrap_or(1).max(1);
        for row in &page_live {
            if let Some(iv) = self.device.alive.view.of(*row) {
                next = next.max(iv.next_id);
            }
            if let Some(meta) = self.surface_held_refs.get(&row.0)
                && meta.max_alloc > 0
            {
                next = next.max(meta.max_alloc.saturating_add(1));
            }
        }
        for left in &self.device.alive.view.left {
            if left.page_bottom == Some(Instance(bottom)) || left.presented.instance == Instance(bottom) {
                next = next.max(left.view.next_id);
            }
        }
        for one in self.leaving.values().filter(|one| one.page == bottom) {
            if let Some(iv) = one.last_view.as_ref() {
                next = next.max(iv.next_id);
            }
            if one.held_refs.max_alloc > 0 {
                next = next.max(one.held_refs.max_alloc.saturating_add(1));
            }
        }
        if let Some(defs) = self.surface_orphaned_defs.get(&bottom) {
            for def in defs {
                if def.max_def_id > 0 {
                    next = next.max(def.max_def_id.saturating_add(1));
                }
            }
        }
        next
    }

    /// Allocate the next monotonic command ID on native page `bottom` from the
    /// shared `InstanceView::next_id` sequence and advance every live/left
    /// `InstanceView` on `bottom` so future `nux-machine` `Create`/`Play`
    /// commands stay strictly above `IdMark`.
    fn surface_alloc_flight_id(&mut self, bottom: u64) -> Option<u64> {
        let id = self.surface_page_next_id(bottom);
        let next = id.checked_add(1)?;
        self.surface_flight_next_ids.insert(bottom, next);
        let stack = on_stack(self.device.alive.copy.as_ref());
        let page_live = page_entries(self.plan.tables(), &stack, Instance(bottom));
        for iv in &mut self.device.alive.view.instances {
            if page_live.contains(&iv.instance) {
                iv.next_id = iv.next_id.max(next);
            }
        }
        for left in &mut self.device.alive.view.left {
            if left.page_bottom == Some(Instance(bottom)) || left.presented.instance == Instance(bottom) {
                left.view.next_id = left.view.next_id.max(next);
            }
        }
        Some(id)
    }

    /// Clear any active empty-surface fade on `instance`, optionally restoring
    /// the row's rest opacity (`1.0`) when it remains presented, landing or
    /// deferring any active native `InPlaceFlight` records, and putting its
    /// kept-awake underlying row back to sleep if it is still covered.
    fn finish_surface_fade(&mut self, instance: u64, restore_opacity: bool, keep_flights: bool, sleep_under: bool) -> bool {
        let Some(prev) = self.surface_fades.remove(&instance) else {
            return false;
        };
        let mut ops = Vec::new();
        let active_copies: Vec<SurfaceFlightCopy> = prev
            .move_spec
            .as_ref()
            .map(|spec| spec.active_copies.clone())
            .unwrap_or_default();
        let active_record_ids: Vec<u64> = active_copies.iter().map(|copy| copy.record_id).collect();
        if !active_record_ids.is_empty() {
            if keep_flights {
                self.surface_interrupted_flight_records.entry(prev.page).or_default().extend(active_record_ids);
                let p_clamped = prev.last_eased.clamp(0.0, 1.0);
                let p_raw = prev.last_eased;
                let states = self.surface_interrupted_flight_states.entry(prev.page).or_default();
                for copy in &active_copies {
                    let live_fade = copy.fade.0 + (copy.fade.1 - copy.fade.0) * p_clamped;
                    let live_root_opacity = copy.root_opacity.0 + (copy.root_opacity.1 - copy.root_opacity.0) * p_clamped;
                    let live_corners = copy.corners.map(|[a, b]| {
                        [
                            (a[0] + (b[0] - a[0]) * p_raw).max(0.0),
                            (a[1] + (b[1] - a[1]) * p_raw).max(0.0),
                            (a[2] + (b[2] - a[2]) * p_raw).max(0.0),
                            (a[3] + (b[3] - a[3]) * p_raw).max(0.0),
                        ]
                    });
                    states.insert(
                        copy.element_id,
                        InterruptedSurfaceFlight {
                            fade: live_fade,
                            root_opacity: live_root_opacity,
                            corners: live_corners,
                        },
                    );
                }
            } else {
                self.surface_interrupted_flight_states.remove(&prev.page);
                let mut all_ids = self.surface_interrupted_flight_records.remove(&prev.page).unwrap_or_default();
                all_ids.extend(active_record_ids);
                if let Ok(end_ops) = surface_end_flights_operations(&all_ids) {
                    ops.extend(end_ops);
                }
            }
        } else if !keep_flights {
            self.end_interrupted_surface_flights(prev.page);
        }
        if restore_opacity
            && let Some(iv) = self.device.alive.view.of(Instance(instance))
        {
            if let Ok(restored) = surface_opacity_operations(&self.plan, prev.component, iv, 1.0) {
                ops.extend(self.translate_ops_for_page(prev.page, restored));
            }
            let settled_progress = surface_presentation_progress_operations(&self.plan, prev.component, iv, 1.0);
            if !settled_progress.is_empty() {
                ops.extend(self.translate_ops_for_page(prev.page, settled_progress));
            }
        }
        let slept_under = if sleep_under
            && let Some((under_id, under_comp)) = prev.under
            && !self.surface_fades.values().any(|f| f.under.is_some_and(|(id, _)| id == under_id))
            && let Some(under_iv) = self.device.alive.view.of(Instance(under_id))
            && under_iv.asleep
            && let Ok(sleeps) = surface_sleep_operations(&self.plan, under_comp, under_iv, true)
        {
            ops.extend(self.translate_ops_for_page(prev.page, sleeps));
            Some((under_id, under_comp))
        } else {
            None
        };
        if !ops.is_empty() {
            self.surface_pending_ops.entry(prev.page).or_default().extend(ops);
        }
        crate::peer::mirror_presentation_end_to_peers(
            self,
            prev.page,
            instance,
            prev.component,
            restore_opacity,
            slept_under,
        );
        true
    }

    /// The `carried` event for an instance carried from the use `from`
    /// names to the use `into` names.
    fn carried_event(from: (Instance, &[Step]), into: (Instance, &[Step])) -> EventKind {
        EventKind::Carried { into: into.0, into_path: into.1.to_vec(), from: from.0, from_path: from.1.to_vec() }
    }

    /// Whether the open record's machine takes a `carried` from the use
    /// `from` names to the use `into` names, at the session's moment.
    fn carry_taken(&self, from: (Instance, &[Step]), into: (Instance, &[Step])) -> bool {
        let Some(record) = self.device.alive.copy.as_ref() else { return false };
        let event = Event { now: self.now, side: Side::Client, plan: self.plan.name(), generation: record.generation(), kind: Self::carried_event(from, into) };
        carried_taken(&self.plan, record, self.device.alive.view.clone(), &event)
    }

    /// The host says the step the row `presentation` plays began. For each
    /// pair of uses the step carries a living instance between, the machine is
    /// told (`carried`), forward from the row beneath into this one and back
    /// from this one into the row it shows again, and the fields the instance
    /// holds go with it. A step that carries nothing, a cut or a plain fade,
    /// and a second call for one step, do nothing.
    fn begun(&mut self, presentation: Presentation, now: Moment) -> Result<(), Status> {
        let at = self.row_at(presentation)?;
        let (other, beneath, back) = match self.played(presentation, &at) {
            Played::Move { other, beneath, back } | Played::Carry { other, beneath, back } => (other, beneath, back),
            Played::Cut | Played::Fade => return Ok(()),
        };
        if !self.steps.contains_key(&presentation.instance) || !self.begun.insert(presentation.instance) {
            return Ok(());
        }
        let Some(upper_comp) = at.left.or_else(|| self.component_of(Instance(presentation.instance))) else {
            return Ok(());
        };
        let mut pairs = self
            .resolve_shared_between(other, beneath, Instance(presentation.instance), upper_comp)
            .carried;
        if back {
            pairs.retain(|pair| {
                self.surface_carried_paths.get(&presentation.instance).is_some_and(|entries| {
                    entries.iter().any(|(orig_other, orig_lower, orig_upper)| {
                        *orig_other == other.0 && *orig_lower == pair.lower_path && *orig_upper == pair.upper_path
                    })
                })
            });
        }
        self.now = now;
        let row = Instance(presentation.instance);
        let mut taken_carried = Vec::new();
        for pair in pairs {
            if !self.record_open() {
                break;
            }
            let ((from, from_path), (into, into_path)) = if back {
                ((row, pair.upper_path.clone()), (other, pair.lower_path.clone()))
            } else {
                ((other, pair.lower_path.clone()), (row, pair.upper_path.clone()))
            };
            if !self.carry_taken((from, &from_path), (into, &into_path)) {
                continue;
            }
            self.fields.carried((from, &from_path), (into, &into_path));
            // Capture `from`'s pre-delivery actually-emitted carried subtree
            // BEFORE `self.deliver` runs so:
            // - Stripping `surface_pre_flushed[from]` removes only the carried
            //   subtree (preserving any enclosing component and siblings) even
            //   if `into`'s props swapped a conditional arm (`Y -> X`).
            // - Restoring `surface_pre_flushed[into]` splices the actual
            //   emitted subtree (`X`) at the exact full `into_path`.
            let pre_delivery_sub: Vec<Nested> = if (self.surface_pre_flushed.contains_key(&from.0) || self.surface_pre_flushed.contains_key(&into.0))
                && let Some(into_leaf_step) = into_path.last()
                && let Some(from_emitted) = self
                    .surface_pre_flushed
                    .get(&from.0)
                    .or_else(|| self.leaving.get(&from.0).and_then(|l| l.last_view.as_ref()))
                    .or_else(|| self.device.alive.view.of(from))
                    .or_else(|| self.device.alive.view.left.iter().find(|o| o.view.instance == from).map(|o| &o.view))
                && let Some(from_root_idx) = find_nested_by_path(&from_emitted.nested, &from_path)
            {
                let mut src_to_sub: Vec<Option<u32>> = vec![None; from_emitted.nested.len()];
                let mut sub: Vec<Nested> = Vec::new();
                for (idx, node) in from_emitted.nested.iter().enumerate() {
                    let (new_parent, step) = if idx == from_root_idx {
                        (Some(None), into_leaf_step.clone())
                    } else if let Some(p) = node.parent {
                        (src_to_sub.get(p as usize).copied().flatten().map(Some), node.step.clone())
                    } else {
                        (None, node.step.clone())
                    };
                    if let Some(parent) = new_parent
                        && let Ok(sub_idx) = u32::try_from(sub.len())
                    {
                        src_to_sub[idx] = Some(sub_idx);
                        sub.push(Nested { parent, step, state: node.state.clone() });
                    }
                }
                sub
            } else {
                Vec::new()
            };
            self.deliver(Self::carried_event((from, &from_path), (into, &into_path)), now)?;
            if back {
                if let Some(entries) = self.surface_carried_paths.get_mut(&row.0) {
                    entries.retain(|(orig_other, orig_lower, orig_upper)| {
                        !(*orig_other == other.0 && *orig_lower == pair.lower_path && *orig_upper == pair.upper_path)
                    });
                    if entries.is_empty() {
                        self.surface_carried_paths.remove(&row.0);
                        self.surface_carried_in.remove(&row.0);
                    }
                } else {
                    self.surface_carried_in.remove(&row.0);
                }
            } else {
                self.surface_carried_in.insert(row.0);
                let entries = self.surface_carried_paths.entry(row.0).or_default();
                let entry = (other.0, pair.lower_path.clone(), pair.upper_path.clone());
                if !entries.contains(&entry) {
                    entries.push(entry);
                }
            }
            taken_carried.push(pair);
            // Refresh the leaving row's empty-surface view snapshot after a
            // back-carry moved its transferable subtree into `into`.
            if let Some(leaving) = self.leaving.get_mut(&from.0)
                && let Some(updated) = self.device.alive.view.left.iter().find(|one| one.view.instance == from)
            {
                leaving.last_view = Some(updated.view.clone());
            }
            // Strip any carried-out bases/motions (both pre-delivery emitted
            // handles from `pre_delivery_sub` and post-delivery handles on
            // `into`) from a pre-flushed waiting source row's snapshot now that
            // `into` owns or replaced them on the artboard.
            if self.surface_pre_flushed.contains_key(&from.0) {
                let mut moved_bases: BTreeSet<u64> = BTreeSet::new();
                let mut moved_motions: BTreeSet<u64> = BTreeSet::new();
                let mut record_moved = |st: &nux_machine::ComponentView| {
                    if let Some(base) = st.made_with {
                        moved_bases.insert(base);
                    }
                    for base in st.made.iter().flatten() {
                        moved_bases.insert(*base);
                    }
                    for &(motion, _) in st.follow_motions.iter().flatten() {
                        moved_motions.insert(motion);
                    }
                    for lm in st.live_motions.iter().flatten() {
                        moved_motions.insert(lm.motion);
                    }
                    if let Some(ce) = &st.carry_easing
                        && ce.motion != 0
                    {
                        moved_motions.insert(ce.motion);
                    }
                };
                for node in &pre_delivery_sub {
                    record_moved(&node.state);
                }
                if let Some(into_view) = self.device.alive.view.of(into) {
                    if let Some(st) = into_view.state.as_ref() {
                        record_moved(st);
                    }
                    for nested in &into_view.nested {
                        record_moved(&nested.state);
                    }
                }
                if let Some(snapshot) = self.surface_pre_flushed.get_mut(&from.0) {
                    let strip_state = |st: &mut nux_machine::ComponentView| {
                        if st.made_with.is_some_and(|b| moved_bases.contains(&b)) {
                            st.made_with = None;
                        }
                        for slot in &mut st.made {
                            if slot.is_some_and(|b| moved_bases.contains(&b)) {
                                *slot = None;
                            }
                        }
                        for fm in &mut st.follow_motions {
                            if fm.is_some_and(|(m, _)| moved_motions.contains(&m)) {
                                *fm = None;
                            }
                        }
                        for lm in &mut st.live_motions {
                            if lm.as_ref().is_some_and(|m| moved_motions.contains(&m.motion)) {
                                *lm = None;
                            }
                        }
                        if st.carry_easing.as_ref().is_some_and(|ce| moved_motions.contains(&ce.motion)) {
                            st.carry_easing = None;
                        }
                    };
                    if let Some(st) = snapshot.state.as_mut() {
                        strip_state(st);
                    }
                    for nested in &mut snapshot.nested {
                        strip_state(&mut nested.state);
                    }
                }
            }
            // Symmetrically restore `from`'s pre-delivery actually-emitted
            // subtree into a pre-flushed waiting destination row's snapshot
            // (e.g., after a reverse carry back from a leaving `move` row),
            // so popping `into` before releasing tears down the actually
            // emitted roots/motions rather than any un-flushed replacement arm
            // queued in `self.held[into]`.
            if !pre_delivery_sub.is_empty()
                && !into_path.is_empty()
                && let Some(snapshot) = self.surface_pre_flushed.get_mut(&into.0)
            {
                let into_parent_idx = if into_path.len() > 1 {
                    match find_nested_by_path(&snapshot.nested, &into_path[..into_path.len() - 1]) {
                        Some(idx) => Some(idx),
                        None => continue,
                    }
                } else {
                    None
                };
                let into_target_idx = find_nested_by_path(&snapshot.nested, &into_path);
                let mut drop_mask: Vec<bool> = vec![false; snapshot.nested.len()];
                let mut old_to_kept: Vec<Option<u32>> = vec![None; snapshot.nested.len()];
                let mut kept: Vec<Nested> = Vec::with_capacity(snapshot.nested.len().saturating_add(pre_delivery_sub.len()));
                for (idx, node) in mem::take(&mut snapshot.nested).into_iter().enumerate() {
                    let is_dropped = Some(idx) == into_target_idx
                        || node.parent.is_some_and(|p| drop_mask.get(p as usize).copied().unwrap_or(false));
                    drop_mask[idx] = is_dropped;
                    if !is_dropped {
                        let parent = node.parent.and_then(|p| old_to_kept.get(p as usize).copied().flatten());
                        if let Ok(kept_idx) = u32::try_from(kept.len()) {
                            old_to_kept[idx] = Some(kept_idx);
                            kept.push(Nested { parent, step: node.step, state: node.state });
                        }
                    }
                }
                let root_parent = into_parent_idx.and_then(|p| old_to_kept.get(p).copied().flatten());
                if let Ok(base) = u32::try_from(kept.len()) {
                    for mut node in pre_delivery_sub {
                        node.parent = match node.parent {
                            None => root_parent,
                            Some(p) => base.checked_add(p),
                        };
                        kept.push(node);
                    }
                }
                snapshot.nested = kept;
            }
        }
        if let Some(fade) = self.surface_fades.get_mut(&presentation.instance)
            && let Some(spec) = fade.move_spec.as_mut()
            && spec.waiting_for_carry
        {
            spec.waiting_for_carry = false;
            spec.carried = taken_carried;
            fade.dirty = true;
            fade.last_now = None;
            if let PresentationClock::Timed { started_at, .. } = &mut fade.clock {
                *started_at = now;
            }
        }
        Ok(())
    }

    /// What is shown: the record's presented stack, bottom first. Empty
    /// before the first start, once the record has ended (it presents
    /// nothing then), and once a fault has ended the session.
    fn stack(&self) -> Vec<OnStack> {
        match self.ended {
            None => on_stack(self.device.alive.copy.as_ref()),
            Some(_) => Vec::new(),
        }
    }

    /// How many presentations are shown.
    pub fn presented_count(&self) -> usize {
        self.stack().len()
    }

    /// The presentation at `index` of what is shown, bottom first: its
    /// identity, its route's name and how it is presented, read from the
    /// route's row of the plan, or in a plan with a router from the row of
    /// its table. None past the top.
    pub fn presented(&self, index: usize) -> Option<Shown<'_>> {
        let presented = *self.stack().get(index)?;
        let (route, presented_as) = route_of(self.plan.tables(), presented.shown)?;
        Some(Shown {
            presentation: Presentation {
                journey: self.journey,
                instance: presented.instance.0,
            },
            route,
            presented_as,
        })
    }

    /// The plan-declared URL address (substituted path pattern plus optional
    /// `?query`) of the presentation at `index` for router-backed plans, or
    /// `None` for plans without a router or when `index` is out of range.
    pub fn presented_address(&self, index: usize) -> Option<String> {
        let presented = *self.stack().get(index)?;
        let record = self.device.alive.copy.as_ref()?;
        record.entry_address(self.plan.tables(), presented.instance)
    }

    /// The heights the presentation at `index` of what is shown may rest
    /// at, in the order its row of the stack writes them. None past the
    /// top; none written, and none in a plan with `routes`, is empty.
    pub fn presented_detents(&self, index: usize) -> Option<Vec<Detent>> {
        let presented = *self.stack().get(index)?;
        let t = self.plan.tables();
        match presented.shown {
            nux_machine::Shown::Route(_) => Some(Vec::new()),
            nux_machine::Shown::Entry(route) => {
                let row = t.stack_routes.get(route.index())?;
                row.detents.iter().map(|detent| t.detents.get(detent.index()).map(|one| one.detent)).collect()
            }
        }
    }

    /// What a swipe down on the presentation at `index` of what is shown
    /// does, as its row of the stack says. None past the top.
    pub fn presented_swipe(&self, index: usize) -> Option<SwipeDown<'_>> {
        let presented = *self.stack().get(index)?;
        let t = self.plan.tables();
        match presented.shown {
            nux_machine::Shown::Route(_) => Some(SwipeDown::Unsaid),
            nux_machine::Shown::Entry(route) => match t.stack_routes.get(route.index())?.swipe {
                Swipe::Unsaid => Some(SwipeDown::Unsaid),
                Swipe::None => Some(SwipeDown::None),
                Swipe::Control { id: control, .. } => t.string(control).map(SwipeDown::Control),
            },
        }
    }

    /// Whether the record presents `presentation` now: the Journey that
    /// presented it is the current one, its instance is on the stack, and
    /// no fault has ended the session. A presentation ends when its
    /// instance is popped or dismissed, when its Journey ends, when another
    /// start replaces its Journey, and when a fault ends the session; once
    /// ended it is never current again.
    pub(crate) fn current(&self, presentation: Presentation) -> bool {
        presentation.journey == self.journey && self.stack().iter().any(|presented| presented.instance.0 == presentation.instance)
    }

    /// One driver round of the engine's step for the native page whose
    /// bottom entry is `page`: what is held for each row of the page is
    /// applied, bottom first, then what is held for the rows that have left
    /// it ([`Session::apply_page`]); each report is heard from the row it
    /// came from and stepped at the session's moment, and what those steps
    /// wrote for the page is applied, each operation through `apply`, in
    /// order. Then each presentation whose place the round changed (a row
    /// it mounted is now the top, or one it removed was drawn over the row
    /// beneath) is told it ([`Session::tell_places`]), and what that writes
    /// is applied in the same round. Their other effects follow the rows already there; the round
    /// that opens a step (`first`) clears the rows first, so after the step
    /// the rows are the step's own.
    ///
    /// A round of a page that has ended does nothing: no write, no step,
    /// and the rows are left as they are, since they may be another page's.
    /// A report no row of the plan hears (from a listener the plan has no
    /// handler for with that event, or an event a machine fired with no
    /// listener that no `engine_events` row of its component names) is
    /// passed over, and so is one from a row that has left, the row this
    /// round removes among them. An event fired with no listener that a
    /// row names, such as a layer's at the end of its animation, is heard
    /// as that row ([`heard`]). The end of a half of a row's step
    /// ([`half_done`]) is recorded for that row ([`Session::half`]). The
    /// round fails when a write cannot be carried or `apply` refuses one,
    /// and when a report comes from a row that is not of this page (the
    /// session then takes its one fault path), and when the record ends in
    /// a fault, whose rows the machine wrote.
    pub fn round(&mut self, page: Presentation, first: bool, reports: &[Reported<'_>], apply: &mut dyn FnMut(&Operation) -> bool) -> Result<(), Status> {
        let result = self.round_inner(page, first, reports, apply);
        if result == Err(Status::ServerUnavailable) {
            self.last_round_refusal = Some(Status::ServerUnavailable);
        }
        result
    }

    fn round_inner(&mut self, page: Presentation, first: bool, reports: &[Reported<'_>], apply: &mut dyn FnMut(&Operation) -> bool) -> Result<(), Status> {
        if !self.current(page) {
            return Ok(());
        }
        if first {
            self.rows.clear();
            self.removed.remove(&page.instance);
        }
        // What this round mounted or removed may change which presentation
        // is the top of its page: each is told in this round
        // ([`Session::tell_places`]), so what that writes lands in its
        // last application below, with the mount or the removal.
        let mut saw_server_unavailable = false;
        let rounded = match self.rounded(page, reports, apply) {
            Ok(()) => Ok(()),
            Err(Status::ServerUnavailable) => {
                saw_server_unavailable = true;
                Ok(())
            }
            Err(other) => Err(other),
        }
        .and_then(|()| self.deliver_pending_interactive_commits().map(|_| ()))
        .and_then(|()| self.drain_queued_external())
        .and_then(|()| self.deliver_pending_presentation_ends())
        .and_then(|()| self.tell_places(self.now));
        // A round is no [`Delivery`]: only a round applies what is held,
        // through its driver. Its reports are deliveries all the same, so
        // it leaves what every delivery leaves ([`Session::after_delivery`])
        // and then applies this page's write-backs at once.
        let after = self.after_delivery();
        rounded.and(after)?;
        if self.current(page) {
            self.apply_page(page.instance, apply)?;
            self.page_applied(page.instance);
            if !self.pending_interactive_commits.is_empty()
                || !self.pending_presentation_ends.is_empty()
                || (!self.is_interactive_fenced() && !self.queued_external.is_empty())
            {
                let _ = self.deliver_pending_interactive_commits()?;
                self.drain_queued_external()?;
                self.deliver_pending_presentation_ends()?;
                self.tell_places(self.now)?;
                self.after_delivery()?;
                if self.current(page) {
                    self.apply_page(page.instance, apply)?;
                    self.page_applied(page.instance);
                }
            }
        }
        if saw_server_unavailable {
            return Err(Status::ServerUnavailable);
        }
        Ok(())
    }

    /// Deliver `EventKind::PresentationEnd` for any entering `custom` or `fade`
    /// presentation that landed during this round, when its route is still live
    /// and declares `presentationend=`.
    fn deliver_pending_presentation_ends(&mut self) -> Result<(), Status> {
        let pending = mem::take(&mut self.pending_presentation_ends);
        for instance in pending {
            if self.ended.is_some() || !self.record_open() {
                break;
            }
            let has_presentationend = {
                let stack = on_stack(self.device.alive.copy.as_ref());
                stack.iter().find(|on| on.instance == instance).is_some_and(|on| match on.shown {
                    nux_machine::Shown::Entry(route) => self.plan.tables().stack_routes.get(route.index()).is_some_and(|r| r.presentationend.is_some()),
                    nux_machine::Shown::Route(_) => false,
                })
            };
            if has_presentationend {
                self.scene_report(EventKind::PresentationEnd { instance }, None, self.now)?;
            }
        }
        Ok(())
    }

    /// [`Session::round`] but for what follows every delivery and the
    /// write-backs applied after it.
    fn rounded(&mut self, page: Presentation, reports: &[Reported<'_>], apply: &mut dyn FnMut(&Operation) -> bool) -> Result<(), Status> {
        // Any row the host said had left is removed here and recorded in
        // `self.removed` for the rest of this step (and for deferred swipes
        // delivered right after it). A report from one is passed over, as from
        // any row that has left.
        let mut saw_server_unavailable = false;
        self.apply_page(page.instance, apply)?;
        for report in reports {
            // An earlier report closed the page.
            if !self.current(page) {
                return if saw_server_unavailable {
                    Err(Status::ServerUnavailable)
                } else {
                    Ok(())
                };
            }
            match self.deliver_one_report(page, report) {
                Ok(()) => {}
                Err(Status::ServerUnavailable) => {
                    // Standalone step refused a server extern atomically; skip
                    // only this report so trailing valid reports still run.
                    saw_server_unavailable = true;
                }
                Err(other) => return Err(other),
            }
        }
        self.apply_page(page.instance, apply)?;
        // The reports were made before what was held landed, so the
        // fields take what was written as theirs only now.
        self.page_applied(page.instance);
        if saw_server_unavailable {
            return Err(Status::ServerUnavailable);
        }
        Ok(())
    }

    fn deliver_one_report(&mut self, page: Presentation, report: &Reported<'_>) -> Result<(), Status> {
        // Keep both `top` and peeking `under` inert to stray engine pointer
        // reports while a Wake-Beneath interactive presentation gesture is active.
        if self
            .interactive_back
            .as_ref()
            .is_some_and(|back| back.page == page.instance && !back.presses_only)
        {
            return Ok(());
        }
        let Some(event) = report.event else {
            return Ok(());
        };
        if !report.path.is_empty() {
            self.fail(FaultCode::EngineFailed);
            return Err(Status::Faulted);
        }
        if let Some(payload) = &report.script_event {
            let value = match payload {
                ReportedScriptPayload::None => None,
                ReportedScriptPayload::Number(n) => Number::new(*n).map(Value::Number),
                ReportedScriptPayload::Bool(b) => Some(Value::Bool(*b)),
                ReportedScriptPayload::Text(s) => Some(Value::text(*s)),
            };
            let target = if let Some(created_id) = report.created_id {
                Some(SceneTarget::Created(created_id))
            } else if let Some(local_id) = report.listener_target
                && let Ok(local_u32) = u32::try_from(local_id)
            {
                Some(SceneTarget::Loaded(local_u32))
            } else {
                None
            };
            if let Some(target) = target {
                for instance in self.surface_active_rows(page.instance) {
                    if matches!(
                        self.heard_script_event(
                            instance.0,
                            target,
                            event,
                            value.clone(),
                            self.now,
                        )?,
                        Came::Stepped
                    ) {
                        break;
                    }
                }
            }
            return Ok(());
        }
        if let Some(created_id) = report.created_id {
            for instance in self.surface_active_rows(page.instance) {
                let came = if event == TAP_EVENT {
                    self.heard_press(instance.0, PressTarget::Created(created_id), &report.path, self.now)?
                } else if let Some(direction) = SwipeDirection::from_event(event) {
                    self.heard_swipe(instance.0, SwipeTarget::Created(created_id), direction, &report.path, self.now)?
                } else {
                    self.heard_field(instance.0, SceneTarget::Created(created_id), event, &report.path, report.text, self.now)?
                };
                if matches!(came, Came::Stepped) {
                    break;
                }
            }
        } else if report.listener_target.is_none() {
            for instance in self.surface_active_rows(page.instance) {
                let report = Report { listener_target: None, event, path: &report.path, text: report.text };
                if matches!(self.heard_report(instance.0, &report, self.now)?, Came::Stepped) {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Whether `instance` was removed from `page` during its last engine step.
    fn removed_from_page(&self, page: u64, instance: u64) -> bool {
        self.removed.get(&page).is_some_and(|rows| rows.contains(&instance))
    }

    /// Whether `instance` is leaving `page` or was removed from `page` during
    /// its last engine step: reports and deferred swipes from it are passed
    /// over instead of faulting the session.
    fn row_left_page(&self, page: u64, instance: u64) -> bool {
        self.leaving.get(&instance).is_some_and(|one| one.page == page) || self.removed_from_page(page, instance)
    }

    /// Active mounted awake rows of the empty-surface native page whose bottom
    /// entry is `bottom`, top-to-bottom, skipping any row that has left, was
    /// removed, has not yet had its initial commands applied, or is asleep
    /// under a covering row above it.
    fn surface_active_rows(&self, bottom: u64) -> Vec<Instance> {
        let stack = on_stack(self.device.alive.copy.as_ref());
        page_entries(self.plan.tables(), &stack, Instance(bottom))
            .into_iter()
            .rev()
            .filter(|row| {
                !self.row_left_page(bottom, row.0)
                    && !self.unmounted(*row)
                    && !self.device.alive.view.of(*row).is_some_and(|view| view.asleep)
            })
            .collect()
    }

    /// Whether `instance` is a row of the native page whose bottom entry is
    /// `bottom`: shown in it, or left from it.
    fn of_page(&self, bottom: u64, instance: Instance) -> bool {
        let stack = on_stack(self.device.alive.copy.as_ref());
        page_entries(self.plan.tables(), &stack, Instance(bottom)).contains(&instance) || self.leaving.get(&instance.0).is_some_and(|one| one.page == bottom)
    }

    /// Apply what is held for each row of the native page whose bottom
    /// entry is `bottom`, bottom first, but a row waiting for its first
    /// phase write ([`Session::waiting`]), then for each row that has left it:
    /// what is held for it ([`Leaving`]), and the removal of its row once
    /// the host has said it has left, after which it is forgotten. The one
    /// fault path when
    /// `apply` refuses an operation.
    fn apply_page(&mut self, bottom: u64, apply: &mut dyn FnMut(&Operation) -> bool) -> Result<(), Status> {
        let stack = on_stack(self.device.alive.copy.as_ref());
        {
            let mut scheduled: Vec<(u64, Operation)> = Vec::new();
            let mut max_scheduled_alloc: u64 = 0;
            let mut scheduled_refs: BTreeSet<u64> = BTreeSet::new();
            let mut waiting_rows: Vec<(u64, Option<ComponentId>)> = Vec::new();
            let mut pre_flushed_now: Vec<(u64, ComponentId)> = Vec::new();
            let mut wake_now: Vec<(u64, ComponentId)> = Vec::new();
            let component_for = |row: Instance| -> Option<ComponentId> {
                stack
                    .iter()
                    .find(|one| one.instance == row)
                    .and_then(|one| Stacked::component(one, self.plan.tables()))
            };
            for row in page_entries(self.plan.tables(), &stack, Instance(bottom)) {
                if !self.waiting.contains(&row.0) {
                    let ops = self.held.remove(&row.0).unwrap_or_default();
                    let seqs = self.surface_held_seq.remove(&row.0).unwrap_or_default();
                    let meta = self.surface_held_refs.remove(&row.0).unwrap_or_default();
                    max_scheduled_alloc = max_scheduled_alloc.max(meta.max_alloc);
                    scheduled_refs.extend(meta.refs);
                    for (idx, op) in ops.into_iter().enumerate() {
                        let seq = seqs.get(idx).copied().unwrap_or(u64::MAX);
                        scheduled.push((seq, op));
                    }
                    self.surface_unmounted.remove(&row.0);
                    self.surface_unmounted_defs.remove(&row.0);
                    self.surface_pre_flushed.remove(&row.0);
                    if self.surface_pre_slept.remove(&row.0)
                        && let Some(comp) = component_for(row)
                    {
                        wake_now.push((row.0, comp));
                    }
                } else {
                    waiting_rows.push((row.0, component_for(row)));
                }
            }
            let leaving_rows: Vec<u64> = self.leaving.iter().filter(|(_, one)| one.page == bottom).map(|(instance, _)| *instance).collect();
            for instance in &leaving_rows {
                let Some(one) = self.leaving.get_mut(instance) else {
                    continue;
                };
                let ops = mem::take(&mut one.held);
                let seqs = mem::take(&mut one.held_seq);
                let meta = mem::take(&mut one.held_refs);
                max_scheduled_alloc = max_scheduled_alloc.max(meta.max_alloc);
                scheduled_refs.extend(meta.refs);
                for (idx, op) in ops.into_iter().enumerate() {
                    let seq = seqs.get(idx).copied().unwrap_or(u64::MAX);
                    scheduled.push((seq, op));
                }
            }
            // Fixed-point flush of:
            // 1. Any still-waiting sibling row on this page whose held commands
            //    contain an ID allocation (`Create`, `Play`, `PlayFollow`)
            //    below `max_scheduled_alloc` or parentless definitions
            //    referenced by `scheduled_refs`: draining its entire held queue
            //    now (kept asleep while waiting) guarantees strictly ascending
            //    engine IDs and zero duplicate Creates when the row later
            //    releases via `write_phase` or pops.
            // 2. Any popped-before-mount orphaned parentless definitions on
            //    this page below `max_scheduled_alloc` or referenced by
            //    `scheduled_refs`.
            let has_first_paint_flight = self.surface_fades.iter().any(|(row_id, fade)| {
                fade.page == bottom
                    && !self.waiting.contains(row_id)
                    && !fade.completed
                    && fade.last_now.is_none()
                    && fade.move_spec.as_ref().is_some_and(|spec| {
                        !spec.waiting_for_carry && (!spec.pairs.is_empty() || !spec.carried.is_empty())
                    })
                    && !self.leaving.get(row_id).is_some_and(|one| one.left)
            }) || self.interactive_back.as_ref().is_some_and(|back| {
                back.page == bottom
                    && !back.presses_only
                    && back.last_now.is_none()
                    && (!back.pairs.is_empty() || !back.carried.is_empty())
            });
            if has_first_paint_flight {
                max_scheduled_alloc = max_scheduled_alloc.max(self.surface_page_next_id(bottom));
            }
            let any_leaving_teardown = leaving_rows.iter().any(|id| self.leaving.get(id).is_some_and(|one| one.left));
            if !scheduled.is_empty() || any_leaving_teardown || has_first_paint_flight {
                let mut flushed_waiting: BTreeSet<u64> = BTreeSet::new();
                loop {
                    let mut changed = false;
                    for &(w_row, comp) in &waiting_rows {
                        if flushed_waiting.contains(&w_row) {
                            continue;
                        }
                        let meta = self.surface_held_refs.get(&w_row);
                        let alloc_below = meta
                            .and_then(|m| m.min_alloc)
                            .is_some_and(|min| min < max_scheduled_alloc);
                        let rescue_move = any_leaving_teardown && meta.is_some_and(|m| m.has_move);
                        let defs_needed = self
                            .surface_unmounted_defs
                            .get(&w_row)
                            .is_some_and(|defs| {
                                defs.iter()
                                    .any(|d| d.min_def_id < max_scheduled_alloc || d.def_ids.iter().any(|id| scheduled_refs.contains(id)))
                            });
                        if alloc_below || rescue_move || defs_needed {
                            let ops = self.held.remove(&w_row).unwrap_or_default();
                            let seqs = self.surface_held_seq.remove(&w_row).unwrap_or_default();
                            let meta = self.surface_held_refs.remove(&w_row).unwrap_or_default();
                            self.surface_unmounted_defs.remove(&w_row);
                            max_scheduled_alloc = max_scheduled_alloc.max(meta.max_alloc);
                            scheduled_refs.extend(meta.refs);
                            for (idx, op) in ops.into_iter().enumerate() {
                                let seq = seqs.get(idx).copied().unwrap_or(u64::MAX);
                                scheduled.push((seq, op));
                            }
                            flushed_waiting.insert(w_row);
                            if let Some(emitted) = self.device.alive.view.of(Instance(w_row)).cloned() {
                                self.surface_pre_flushed.insert(w_row, emitted);
                            }
                            if let Some(comp) = comp {
                                pre_flushed_now.push((w_row, comp));
                            }
                            changed = true;
                        }
                    }
                    let remove_orphaned = if let Some(defs) = self.surface_orphaned_defs.get_mut(&bottom) {
                        let mut kept = Vec::new();
                        for def in mem::take(defs) {
                            let needed = def.min_def_id < max_scheduled_alloc || def.def_ids.iter().any(|id| scheduled_refs.contains(id));
                            if needed {
                                max_scheduled_alloc = max_scheduled_alloc.max(def.max_def_id);
                                scheduled.push((def.seq, def.op));
                                changed = true;
                            } else {
                                kept.push(def);
                            }
                        }
                        *defs = kept;
                        defs.is_empty()
                    } else {
                        false
                    };
                    if remove_orphaned {
                        self.surface_orphaned_defs.remove(&bottom);
                    }
                    if !changed {
                        break;
                    }
                }
            }
            // Replay all cross-row operations on this shared surface in exact
            // causal order before pre-sleep/wake adjustments and leaving-row
            // teardown so a leaving row's older forward `MoveId` never executes
            // after the returning row's back-carry `MoveId`.
            scheduled.sort_by_key(|(seq, _)| *seq);
            for (w_row, comp) in pre_flushed_now {
                if let Some(iv) = self.device.alive.view.of(Instance(w_row))
                    && !iv.asleep
                    && let Ok(sleeps) = surface_sleep_operations(&self.plan, comp, iv, true)
                {
                    for op in self.translate_ops_for_page(bottom, sleeps) {
                        scheduled.push((u64::MAX, op));
                    }
                    self.surface_pre_slept.insert(w_row);
                }
            }
            for (row_id, comp) in wake_now {
                if let Some(iv) = self.device.alive.view.of(Instance(row_id))
                    && !iv.asleep
                    && let Ok(wakes) = surface_sleep_operations(&self.plan, comp, iv, false)
                {
                    for op in self.translate_ops_for_page(bottom, wakes) {
                        scheduled.push((u64::MAX, op));
                    }
                }
            }
            for (_, operation) in &scheduled {
                if !apply(operation) {
                    self.fail(FaultCode::EngineFailed);
                    return Err(Status::Faulted);
                }
            }
            if let Some(pending_ops) = self.surface_pending_ops.remove(&bottom) {
                for operation in &pending_ops {
                    if !apply(operation) {
                        self.fail(FaultCode::EngineFailed);
                        return Err(Status::Faulted);
                    }
                }
            }
            let scheduled_nonempty = !scheduled.is_empty();
            let fade_rows: Vec<u64> = self
                .surface_fades
                .iter()
                .filter(|(row_id, fade)| {
                    fade.page == bottom
                        && !self.waiting.contains(row_id)
                        && !fade.completed
                        && (fade.dirty || fade.last_now != Some(self.now) || scheduled_nonempty)
                        && !self.leaving.get(row_id).is_some_and(|one| one.left)
                })
                .map(|(row_id, _)| *row_id)
                .collect();
            let mut row_root_opacities_cache: BTreeMap<u64, BTreeMap<u64, f32>> = BTreeMap::new();
            for row_id in fade_rows {
                let (first_paint, factor, eased, pres_progress, done, committed, component, half, under, move_info) = {
                    let Some(fade) = self.surface_fades.get_mut(&row_id) else {
                        continue;
                    };
                    let waiting_for_carry = fade.move_spec.as_ref().is_some_and(|spec| spec.waiting_for_carry);
                    let first_paint = fade.last_now.is_none();
                    let (eased, factor, done) = if waiting_for_carry {
                        (0.0, fade.from_factor, false)
                    } else {
                        (fade.eased_at(self.now), fade.factor_at(self.now), fade.is_done(self.now))
                    };
                    let pres_progress = if fade.reduce_motion {
                        fade.to_factor
                    } else {
                        fade.from_factor + (fade.to_factor - fade.from_factor) * eased
                    };
                    let committed = fade.is_committed();
                    fade.last_now = Some(self.now);
                    fade.dirty = false;
                    fade.last_factor = factor;
                    fade.last_eased = eased;
                    if done {
                        fade.completed = true;
                    }
                    let move_info = fade.move_spec.as_mut().map(|spec| {
                        let pairs = if first_paint && !waiting_for_carry { spec.pairs.clone() } else { Vec::new() };
                        let carried = if first_paint && !waiting_for_carry { spec.carried.clone() } else { Vec::new() };
                        let active_copies = if first_paint || waiting_for_carry {
                            Vec::new()
                        } else {
                            std::mem::take(&mut spec.active_copies)
                        };
                        (spec.other_id, spec.other_comp, pairs, carried, waiting_for_carry, active_copies, spec.from_root_opacity_pinned)
                    });
                    (first_paint, factor, eased, pres_progress, done, committed, fade.component, fade.half, fade.under, move_info)
                };
                if first_paint
                    && half == Half::Entered
                    && let Some((under_id, under_comp)) = under
                    && let Some(under_iv) = self.device.alive.view.of(Instance(under_id))
                    && let Ok(wakes) = surface_sleep_operations(&self.plan, under_comp, under_iv, false)
                {
                    for operation in &self.translate_ops_for_page(bottom, wakes) {
                        if !apply(operation) {
                            self.fail(FaultCode::EngineFailed);
                            return Err(Status::Faulted);
                        }
                    }
                }
                if first_paint
                    && half == Half::Exited
                    && let Some((other_id, other_comp, _, _, _, _, _)) = move_info.as_ref()
                    && let Some(other_iv) = self.device.alive.view.of(Instance(*other_id))
                    && let Ok(wakes) = surface_sleep_operations(&self.plan, *other_comp, other_iv, false)
                {
                    for operation in &self.translate_ops_for_page(bottom, wakes) {
                        if !apply(operation) {
                            self.fail(FaultCode::EngineFailed);
                            return Err(Status::Faulted);
                        }
                    }
                }
                let row_iv_for_ops = match half {
                    Half::Entered => self.device.alive.view.of(Instance(row_id)),
                    Half::Exited => self
                        .leaving
                        .get(&row_id)
                        .and_then(|one| one.last_view.as_ref())
                        .or_else(|| self.device.alive.view.of(Instance(row_id))),
                };
                let opacity_ops = match half {
                    Half::Entered => row_iv_for_ops
                        .and_then(|iv| surface_opacity_operations(&self.plan, component, iv, factor).ok()),
                    Half::Exited => row_iv_for_ops.and_then(|iv| {
                        let page_live = page_entries(self.plan.tables(), &stack, Instance(bottom));
                        let surviving = page_live
                            .iter()
                            .filter_map(|&row| self.device.alive.view.of(row))
                            .chain(
                                self.leaving
                                    .iter()
                                    .filter(|(other_id, other)| **other_id != row_id && other.page == bottom)
                                    .filter_map(|(_, other)| other.last_view.as_ref()),
                            );
                        surface_opacity_operations_excluding_views(&self.plan, component, iv, surviving, factor).ok()
                    }),
                };
                if let Some(ops) = opacity_ops {
                    for operation in &self.translate_ops_for_page(bottom, ops) {
                        if !apply(operation) {
                            self.fail(FaultCode::EngineFailed);
                            return Err(Status::Faulted);
                        }
                    }
                }
                if let Some(iv) = row_iv_for_ops {
                    let progress_ops = surface_presentation_progress_operations(&self.plan, component, iv, pres_progress);
                    if !progress_ops.is_empty() {
                        for operation in &self.translate_ops_for_page(bottom, progress_ops) {
                            if !apply(operation) {
                                self.fail(FaultCode::EngineFailed);
                                return Err(Status::Faulted);
                            }
                        }
                    }
                }
                let peer_wake = if first_paint && half == Half::Entered {
                    under
                } else if first_paint && half == Half::Exited {
                    move_info.as_ref().map(|(other_id, other_comp, ..)| (*other_id, *other_comp))
                } else {
                    None
                };
                crate::peer::mirror_presentation_frame_to_peers(
                    self,
                    bottom,
                    row_id,
                    component,
                    factor,
                    pres_progress,
                    peer_wake,
                );
                if let Some((other_id, other_comp, pairs, carried, waiting_for_carry, mut existing_copies, from_root_opacity_pinned)) = move_info {
                    if waiting_for_carry {
                        // Mount round before `row_begun` delivers `EventKind::Carried`:
                        // keep interrupted flight records intact and defer `BeginFlights`.
                    } else if first_paint {
                        let interrupted_states = self.surface_interrupted_flight_states.remove(&bottom);
                        let row_iv = match half {
                            Half::Entered => self.device.alive.view.of(Instance(row_id)),
                            Half::Exited => self
                                .leaving
                                .get(&row_id)
                                .and_then(|one| one.last_view.as_ref())
                                .or_else(|| self.device.alive.view.of(Instance(row_id))),
                        };
                        let other_iv = self
                            .device
                            .alive
                            .view
                            .of(Instance(other_id))
                            .or_else(|| self.leaving.get(&other_id).and_then(|one| one.last_view.as_ref()));
                        let row_root = row_iv.and_then(|iv| surface_row_root(&self.plan, component, iv));
                        let other_root = other_iv.and_then(|iv| surface_row_root(&self.plan, other_comp, iv));
                        // Re-resolve non-carried flight pairs against the CURRENT live
                        // views immediately before takeoff so a conditional element
                        // dropped between `write_phase` and a deferred carry-ready round
                        // is never passed to `BeginFlights`.
                        let live_pairs = self
                            .resolve_shared_between(Instance(other_id), other_comp, Instance(row_id), component)
                            .flights;
                        let pairs = if pairs.is_empty() { pairs } else { live_pairs };
                        let carried_resolved: Vec<(Option<u64>, Option<u64>)> = carried
                            .iter()
                            .map(|pair| {
                                let beneath_el = other_iv.and_then(|iv| surface_carried_path_root(&self.plan, other_comp, iv, &pair.lower_path));
                                let upper_el = row_iv.and_then(|iv| surface_carried_path_root(&self.plan, component, iv, &pair.upper_path));
                                (beneath_el, upper_el)
                            })
                            .collect();
                        let mut copies = Vec::new();
                        let mut seeded_from_interrupted = false;
                        let mut key_counter: u32 = 0;
                        let mut seed_controls = |element_id: u64,
                                                 default_fade: (f32, f32),
                                                 default_root_opacity: (f32, f32),
                                                 default_corners: Option<[[f32; 4]; 2]>| {
                            if let Some(prev) = interrupted_states.as_ref().and_then(|map| map.get(&element_id)) {
                                seeded_from_interrupted = true;
                                let seeded_fade = (prev.fade, default_fade.1);
                                let seeded_root = (prev.root_opacity, default_root_opacity.1);
                                let seeded_corners = match (default_corners, prev.corners) {
                                    (Some([_, target]), Some(live)) => Some([live, target]),
                                    (other, _) => other,
                                };
                                (seeded_fade, seeded_root, seeded_corners)
                            } else {
                                (default_fade, default_root_opacity, default_corners)
                            }
                        };
                        for pair in &pairs {
                            let beneath_el = pair.lower_box_id;
                            let upper_el = pair.upper_box_id;
                            let upper_paints_opaque = pair.upper_paints_opaque;
                            if beneath_el == upper_el {
                                continue;
                            }
                            let Some(lower_rec_id) = self.surface_alloc_flight_id(bottom) else {
                                self.fail(FaultCode::EngineFailed);
                                return Err(Status::Faulted);
                            };
                            let Some(upper_rec_id) = self.surface_alloc_flight_id(bottom) else {
                                self.fail(FaultCode::EngineFailed);
                                return Err(Status::Faulted);
                            };
                            key_counter = key_counter.saturating_add(1);
                            let lower_key = key_counter;
                            key_counter = key_counter.saturating_add(1);
                            let upper_key = key_counter;
                            // Lower/beneath copy FIRST, upper copy SECOND so
                            // `sort_flights_by_record_order` paints the upper
                            // row's copy on top in both directions.
                            match half {
                                Half::Entered => {
                                    let from_root = other_root.filter(|&(r, _)| r != beneath_el);
                                    let to_root = row_root.filter(|&(r, _)| r != upper_el);
                                    let default_root_opacity = (
                                        from_root.map_or(1.0, |(_, a)| a),
                                        to_root.map_or(1.0, |(_, a)| a),
                                    );
                                    let (lower_fade, lower_root_opacity, lower_corners) = seed_controls(
                                        beneath_el,
                                        if pair.holds { (1.0, 1.0) } else { (1.0, 0.0) },
                                        default_root_opacity,
                                        pair.outline,
                                    );
                                    let (upper_fade, upper_root_opacity, upper_corners) = seed_controls(
                                        upper_el,
                                        (0.0, 1.0),
                                        default_root_opacity,
                                        pair.outline,
                                    );
                                    copies.push(SurfaceFlightCopy {
                                        record_id: lower_rec_id,
                                        key: lower_key,
                                        size_mode: pair.lower_size_mode,
                                        element_id: beneath_el,
                                        from_id: beneath_el,
                                        to_id: upper_el,
                                        anchor_id: upper_el,
                                        from_row_root: from_root.map(|(r, _)| r),
                                        to_row_root: to_root.map(|(r, _)| r),
                                        fade: lower_fade,
                                        root_opacity: lower_root_opacity,
                                        held_under_upper_fade: (pair.holds && upper_paints_opaque).then_some(upper_fade),
                                        corners: lower_corners,
                                    });
                                    copies.push(SurfaceFlightCopy {
                                        record_id: upper_rec_id,
                                        key: upper_key,
                                        size_mode: pair.upper_size_mode,
                                        element_id: upper_el,
                                        from_id: beneath_el,
                                        to_id: upper_el,
                                        anchor_id: upper_el,
                                        from_row_root: from_root.map(|(r, _)| r),
                                        to_row_root: to_root.map(|(r, _)| r),
                                        fade: upper_fade,
                                        root_opacity: upper_root_opacity,
                                        held_under_upper_fade: None,
                                        corners: upper_corners,
                                    });
                                }
                                Half::Exited => {
                                    let from_root = row_root.filter(|&(r, _)| r != upper_el);
                                    let to_root = other_root.filter(|&(r, _)| r != beneath_el);
                                    let default_root_opacity = (
                                        from_root.map_or(1.0, |(_, a)| a),
                                        to_root.map_or(1.0, |(_, a)| a),
                                    );
                                    let back_outline = pair.outline.map(|[beneath_r, upper_r]| [upper_r, beneath_r]);
                                    let (lower_fade, lower_root_opacity, lower_corners) = seed_controls(
                                        beneath_el,
                                        if pair.holds { (1.0, 1.0) } else { (0.0, 1.0) },
                                        default_root_opacity,
                                        back_outline,
                                    );
                                    let (upper_fade, upper_root_opacity, upper_corners) = seed_controls(
                                        upper_el,
                                        (1.0, 0.0),
                                        default_root_opacity,
                                        back_outline,
                                    );
                                    copies.push(SurfaceFlightCopy {
                                        record_id: lower_rec_id,
                                        key: lower_key,
                                        size_mode: pair.lower_size_mode,
                                        element_id: beneath_el,
                                        from_id: upper_el,
                                        to_id: beneath_el,
                                        anchor_id: upper_el,
                                        from_row_root: from_root.map(|(r, _)| r),
                                        to_row_root: to_root.map(|(r, _)| r),
                                        fade: lower_fade,
                                        root_opacity: lower_root_opacity,
                                        held_under_upper_fade: (pair.holds && upper_paints_opaque).then_some(upper_fade),
                                        corners: lower_corners,
                                    });
                                    copies.push(SurfaceFlightCopy {
                                        record_id: upper_rec_id,
                                        key: upper_key,
                                        size_mode: pair.upper_size_mode,
                                        element_id: upper_el,
                                        from_id: upper_el,
                                        to_id: beneath_el,
                                        anchor_id: upper_el,
                                        from_row_root: from_root.map(|(r, _)| r),
                                        to_row_root: to_root.map(|(r, _)| r),
                                        fade: upper_fade,
                                        root_opacity: upper_root_opacity,
                                        held_under_upper_fade: None,
                                        corners: upper_corners,
                                    });
                                }
                            }
                        }
                        for (beneath_el, upper_el) in carried_resolved {
                            match half {
                                Half::Entered => match (beneath_el, upper_el) {
                                    (Some(beneath_el), Some(upper_el)) if beneath_el != upper_el => {
                                        let Some(lower_rec_id) = self.surface_alloc_flight_id(bottom) else {
                                            self.fail(FaultCode::EngineFailed);
                                            return Err(Status::Faulted);
                                        };
                                        let Some(upper_rec_id) = self.surface_alloc_flight_id(bottom) else {
                                            self.fail(FaultCode::EngineFailed);
                                            return Err(Status::Faulted);
                                        };
                                        key_counter = key_counter.saturating_add(1);
                                        let lower_key = key_counter;
                                        key_counter = key_counter.saturating_add(1);
                                        let upper_key = key_counter;
                                        let from_root = other_root.filter(|&(r, _)| r != beneath_el);
                                        let to_root = row_root.filter(|&(r, _)| r != upper_el);
                                        let default_root_opacity = (
                                            from_root.map_or(1.0, |(_, a)| a),
                                            to_root.map_or(1.0, |(_, a)| a),
                                        );
                                        let (upper_fade, upper_root_opacity, upper_corners) = seed_controls(
                                            upper_el,
                                            (1.0, 1.0),
                                            default_root_opacity,
                                            None,
                                        );
                                        // Hide the fresh placeholder left behind in the departing row (`fade = (0, 0)`)
                                        // while flying the single carried living instance in `Layout` mode at full opacity.
                                        copies.push(SurfaceFlightCopy {
                                            record_id: lower_rec_id,
                                            key: lower_key,
                                            size_mode: FlightSizeMode::Scale,
                                            element_id: beneath_el,
                                            from_id: beneath_el,
                                            to_id: upper_el,
                                            anchor_id: upper_el,
                                            from_row_root: from_root.map(|(r, _)| r),
                                            to_row_root: to_root.map(|(r, _)| r),
                                            fade: (0.0, 0.0),
                                            root_opacity: default_root_opacity,
                                            held_under_upper_fade: None,
                                            corners: None,
                                        });
                                        copies.push(SurfaceFlightCopy {
                                            record_id: upper_rec_id,
                                            key: upper_key,
                                            size_mode: FlightSizeMode::Layout,
                                            element_id: upper_el,
                                            from_id: beneath_el,
                                            to_id: upper_el,
                                            anchor_id: upper_el,
                                            from_row_root: from_root.map(|(r, _)| r),
                                            to_row_root: to_root.map(|(r, _)| r),
                                            fade: upper_fade,
                                            root_opacity: upper_root_opacity,
                                            held_under_upper_fade: None,
                                            corners: upper_corners,
                                        });
                                    }
                                    (_, Some(upper_el)) => {
                                        let Some(upper_rec_id) = self.surface_alloc_flight_id(bottom) else {
                                            self.fail(FaultCode::EngineFailed);
                                            return Err(Status::Faulted);
                                        };
                                        key_counter = key_counter.saturating_add(1);
                                        let upper_key = key_counter;
                                        let from_root = other_root.filter(|&(r, _)| r != upper_el);
                                        let to_root = row_root.filter(|&(r, _)| r != upper_el);
                                        let default_root_opacity = (
                                            from_root.map_or(1.0, |(_, a)| a),
                                            to_root.map_or(1.0, |(_, a)| a),
                                        );
                                        let (upper_fade, upper_root_opacity, upper_corners) = seed_controls(
                                            upper_el,
                                            (1.0, 1.0),
                                            default_root_opacity,
                                            None,
                                        );
                                        copies.push(SurfaceFlightCopy {
                                            record_id: upper_rec_id,
                                            key: upper_key,
                                            size_mode: FlightSizeMode::Layout,
                                            element_id: upper_el,
                                            from_id: upper_el,
                                            to_id: upper_el,
                                            anchor_id: upper_el,
                                            from_row_root: from_root.map(|(r, _)| r),
                                            to_row_root: to_root.map(|(r, _)| r),
                                            fade: upper_fade,
                                            root_opacity: upper_root_opacity,
                                            held_under_upper_fade: None,
                                            corners: upper_corners,
                                        });
                                    }
                                    _ => {}
                                },
                                Half::Exited => match (beneath_el, upper_el) {
                                    (Some(beneath_el), Some(upper_el)) if upper_el != beneath_el => {
                                        let Some(lower_rec_id) = self.surface_alloc_flight_id(bottom) else {
                                            self.fail(FaultCode::EngineFailed);
                                            return Err(Status::Faulted);
                                        };
                                        let Some(upper_rec_id) = self.surface_alloc_flight_id(bottom) else {
                                            self.fail(FaultCode::EngineFailed);
                                            return Err(Status::Faulted);
                                        };
                                        key_counter = key_counter.saturating_add(1);
                                        let lower_key = key_counter;
                                        key_counter = key_counter.saturating_add(1);
                                        let upper_key = key_counter;
                                        let from_root = row_root.filter(|&(r, _)| r != upper_el);
                                        let to_root = other_root.filter(|&(r, _)| r != beneath_el);
                                        let default_root_opacity = (
                                            from_root.map_or(1.0, |(_, a)| a),
                                            to_root.map_or(1.0, |(_, a)| a),
                                        );
                                        let (lower_fade, lower_root_opacity, lower_corners) = seed_controls(
                                            beneath_el,
                                            (1.0, 1.0),
                                            default_root_opacity,
                                            None,
                                        );
                                        copies.push(SurfaceFlightCopy {
                                            record_id: lower_rec_id,
                                            key: lower_key,
                                            size_mode: FlightSizeMode::Layout,
                                            element_id: beneath_el,
                                            from_id: upper_el,
                                            to_id: beneath_el,
                                            anchor_id: upper_el,
                                            from_row_root: from_root.map(|(r, _)| r),
                                            to_row_root: to_root.map(|(r, _)| r),
                                            fade: lower_fade,
                                            root_opacity: lower_root_opacity,
                                            held_under_upper_fade: None,
                                            corners: lower_corners,
                                        });
                                        copies.push(SurfaceFlightCopy {
                                            record_id: upper_rec_id,
                                            key: upper_key,
                                            size_mode: FlightSizeMode::Scale,
                                            element_id: upper_el,
                                            from_id: upper_el,
                                            to_id: beneath_el,
                                            anchor_id: upper_el,
                                            from_row_root: from_root.map(|(r, _)| r),
                                            to_row_root: to_root.map(|(r, _)| r),
                                            fade: (0.0, 0.0),
                                            root_opacity: default_root_opacity,
                                            held_under_upper_fade: None,
                                            corners: None,
                                        });
                                    }
                                    (Some(beneath_el), _) => {
                                        // Leaving row in `view.left` vacated its slot without instantiating
                                        // a duplicate placeholder: fly the carried instance from its engine
                                        // pre-`Move` (or interrupted live) rect back to its resting rect.
                                        let Some(lower_rec_id) = self.surface_alloc_flight_id(bottom) else {
                                            self.fail(FaultCode::EngineFailed);
                                            return Err(Status::Faulted);
                                        };
                                        key_counter = key_counter.saturating_add(1);
                                        let lower_key = key_counter;
                                        let from_root = row_root.filter(|&(r, _)| r != beneath_el);
                                        let to_root = other_root.filter(|&(r, _)| r != beneath_el);
                                        let default_root_opacity = (
                                            from_root.map_or(1.0, |(_, a)| a),
                                            to_root.map_or(1.0, |(_, a)| a),
                                        );
                                        let (lower_fade, lower_root_opacity, lower_corners) = seed_controls(
                                            beneath_el,
                                            (1.0, 1.0),
                                            default_root_opacity,
                                            None,
                                        );
                                        copies.push(SurfaceFlightCopy {
                                            record_id: lower_rec_id,
                                            key: lower_key,
                                            size_mode: FlightSizeMode::Layout,
                                            element_id: beneath_el,
                                            from_id: beneath_el,
                                            to_id: beneath_el,
                                            anchor_id: beneath_el,
                                            from_row_root: from_root.map(|(r, _)| r),
                                            to_row_root: to_root.map(|(r, _)| r),
                                            fade: lower_fade,
                                            root_opacity: lower_root_opacity,
                                            held_under_upper_fade: None,
                                            corners: lower_corners,
                                        });
                                    }
                                    _ => {}
                                },
                            }
                        }
                        if !copies.is_empty() {
                            if let Ok(begin_ops) = surface_begin_flights_operations(&copies) {
                                let begin_ops = self.translate_ops_for_page(bottom, begin_ops);
                                for operation in &begin_ops {
                                    if !apply(operation) {
                                        self.fail(FaultCode::EngineFailed);
                                        return Err(Status::Faulted);
                                    }
                                }
                            }
                            if let Some(stashed) = self.surface_interrupted_flight_records.remove(&bottom)
                                && !stashed.is_empty()
                                && let Ok(drop_ops) = surface_drop_flight_records_operations(&stashed)
                            {
                                for operation in &drop_ops {
                                    if !apply(operation) {
                                        self.fail(FaultCode::EngineFailed);
                                        return Err(Status::Faulted);
                                    }
                                }
                            }
                            if eased > 0.0
                                && let Ok(step_ops) = surface_step_flights_operations(&copies, eased)
                            {
                                for operation in &step_ops {
                                    if !apply(operation) {
                                        self.fail(FaultCode::EngineFailed);
                                        return Err(Status::Faulted);
                                    }
                                }
                            }
                            if let Some(fade) = self.surface_fades.get_mut(&row_id)
                                && let Some(spec) = fade.move_spec.as_mut()
                            {
                                spec.active_copies = copies;
                                spec.from_root_opacity_pinned = seeded_from_interrupted;
                            }
                        } else if let Some(stashed) = self.surface_interrupted_flight_records.remove(&bottom)
                            && let Ok(end_ops) = surface_end_flights_operations(&stashed)
                        {
                            for operation in &end_ops {
                                if !apply(operation) {
                                    self.fail(FaultCode::EngineFailed);
                                    return Err(Status::Faulted);
                                }
                            }
                        }
                    } else if !existing_copies.is_empty() {
                        // Collect each row's live top-level root opacities by
                        // command ID at most once per frame and reuse across
                        // all copies so multi-pair transitions stay O(pairs)
                        // instead of re-traversing the row view per copy.
                        let need_from = !from_root_opacity_pinned && existing_copies.iter().any(|c| c.from_row_root.is_some());
                        let need_to = existing_copies.iter().any(|c| c.to_row_root.is_some());
                        let row_view = match half {
                            Half::Entered => self.device.alive.view.of(Instance(row_id)),
                            Half::Exited => self
                                .leaving
                                .get(&row_id)
                                .and_then(|one| one.last_view.as_ref())
                                .or_else(|| self.device.alive.view.of(Instance(row_id))),
                        };
                        let other_view = self
                            .device
                            .alive
                            .view
                            .of(Instance(other_id))
                            .or_else(|| self.leaving.get(&other_id).and_then(|one| one.last_view.as_ref()));
                        let ((from_id, from_comp, from_view), (to_id, to_comp, to_view)) = match half {
                            Half::Entered => ((other_id, other_comp, other_view), (row_id, component, row_view)),
                            Half::Exited => ((row_id, component, row_view), (other_id, other_comp, other_view)),
                        };
                        if need_from
                            && let Some(iv) = from_view
                        {
                            row_root_opacities_cache
                                .entry(from_id)
                                .or_insert_with(|| surface_row_root_opacities(&self.plan, from_comp, iv));
                        }
                        if need_to
                            && let Some(iv) = to_view
                        {
                            row_root_opacities_cache
                                .entry(to_id)
                                .or_insert_with(|| surface_row_root_opacities(&self.plan, to_comp, iv));
                        }
                        let from_opacities = need_from.then(|| row_root_opacities_cache.get(&from_id)).flatten();
                        let to_opacities = need_to.then(|| row_root_opacities_cache.get(&to_id)).flatten();
                        for copy in &mut existing_copies {
                            if let Some(map) = from_opacities
                                && let Some(from_root_id) = copy.from_row_root
                                && let Some(&a) = map.get(&from_root_id)
                            {
                                copy.root_opacity.0 = a;
                            }
                            if let Some(map) = to_opacities
                                && let Some(to_root_id) = copy.to_row_root
                                && let Some(&a) = map.get(&to_root_id)
                            {
                                copy.root_opacity.1 = a;
                            }
                        }
                        let step_ops = surface_step_flights_operations(&existing_copies, eased);
                        if let Some(fade) = self.surface_fades.get_mut(&row_id)
                            && let Some(spec) = fade.move_spec.as_mut()
                        {
                            spec.active_copies = existing_copies;
                        }
                        if let Ok(step_ops) = step_ops {
                            for operation in &step_ops {
                                if !apply(operation) {
                                    self.fail(FaultCode::EngineFailed);
                                    return Err(Status::Faulted);
                                }
                            }
                        }
                    }
                }
                if done {
                    if committed {
                        self.halves.insert(row_id, half);
                        if half == Half::Entered {
                            self.pending_presentation_ends.push(Instance(row_id));
                        }
                    } else {
                        self.finish_surface_fade(row_id, false, false, false);
                        if let Some(pending_ops) = self.surface_pending_ops.remove(&bottom) {
                            for operation in &pending_ops {
                                if !apply(operation) {
                                    self.fail(FaultCode::EngineFailed);
                                    return Err(Status::Faulted);
                                }
                            }
                        }
                    }
                }
            }
            // Drive active Wake-Beneath Lazy-Commit `InteractiveBack` on `bottom` (spec §5.3).
            let should_drive_interactive = self.interactive_back.as_ref().is_some_and(|back| {
                back.page == bottom
                    && !back.presses_only
                    && (back.dirty || back.last_now != Some(self.now) || scheduled_nonempty)
            });
            if should_drive_interactive {
                let (
                    first_paint,
                    p,
                    flight_progress,
                    pres_progress,
                    done,
                    committed,
                    top_id,
                    top_comp,
                    under_id,
                    under_comp,
                    pairs,
                    carried,
                    mut existing_copies,
                    from_root_opacity_pinned,
                ) = {
                    let back = self.interactive_back.as_mut().expect("checked interactive_back");
                    let first_paint = back.last_now.is_none();
                    let (p, _) = back.clock.eval_at(self.now, back.timing.curve);
                    let done = back.clock.is_done(self.now);
                    let committed = back.clock.is_committed();
                    let flight_progress = 1.0 - p;
                    let pres_progress = if back.reduce_motion {
                        if done && committed { 0.0 } else { 1.0 }
                    } else {
                        p
                    };
                    back.last_now = Some(self.now);
                    back.dirty = false;
                    back.last_progress = p;
                    let pairs = if first_paint { back.pairs.clone() } else { Vec::new() };
                    let carried = if first_paint { back.carried.clone() } else { Vec::new() };
                    let existing_copies = if first_paint {
                        Vec::new()
                    } else {
                        mem::take(&mut back.active_copies)
                    };
                    (
                        first_paint,
                        p,
                        flight_progress,
                        pres_progress,
                        done,
                        committed,
                        back.top_id,
                        back.top_comp,
                        back.under_id,
                        back.under_comp,
                        pairs,
                        carried,
                        existing_copies,
                        back.from_root_opacity_pinned,
                    )
                };
                if first_paint
                    && let Some(under_iv) = self.device.alive.view.of(Instance(under_id))
                    && let Ok(wakes) = surface_sleep_operations(&self.plan, under_comp, under_iv, false)
                {
                    for operation in &self.translate_ops_for_page(bottom, wakes) {
                        if !apply(operation) {
                            self.fail(FaultCode::EngineFailed);
                            return Err(Status::Faulted);
                        }
                    }
                    if let Some(back) = self.interactive_back.as_mut() {
                        back.woke_under = true;
                    }
                }
                let opacity_clamped = p.clamp(0.0, 1.0);
                if let Some(top_iv) = self.device.alive.view.of(Instance(top_id)) {
                    if let Ok(ops) = surface_opacity_operations(&self.plan, top_comp, top_iv, opacity_clamped) {
                        for operation in &self.translate_ops_for_page(bottom, ops) {
                            if !apply(operation) {
                                self.fail(FaultCode::EngineFailed);
                                return Err(Status::Faulted);
                            }
                        }
                    }
                    let progress_ops = surface_presentation_progress_operations(&self.plan, top_comp, top_iv, pres_progress);
                    if !progress_ops.is_empty() {
                        for operation in &self.translate_ops_for_page(bottom, progress_ops) {
                            if !apply(operation) {
                                self.fail(FaultCode::EngineFailed);
                                return Err(Status::Faulted);
                            }
                        }
                    }
                }
                crate::peer::mirror_presentation_frame_to_peers(
                    self,
                    bottom,
                    top_id,
                    top_comp,
                    opacity_clamped,
                    pres_progress,
                    first_paint.then_some((under_id, under_comp)),
                );
                if first_paint {
                    let interrupted_states = self.surface_interrupted_flight_states.remove(&bottom);
                    let top_iv = self.device.alive.view.of(Instance(top_id));
                    let under_iv = self.device.alive.view.of(Instance(under_id));
                    let top_root = top_iv.and_then(|iv| surface_row_root(&self.plan, top_comp, iv));
                    let under_root = under_iv.and_then(|iv| surface_row_root(&self.plan, under_comp, iv));
                    let carried_resolved: Vec<(Option<u64>, Option<u64>)> = carried
                        .iter()
                        .map(|pair| {
                            let beneath_el = under_iv.and_then(|iv| surface_carried_path_root(&self.plan, under_comp, iv, &pair.lower_path));
                            let upper_el = top_iv.and_then(|iv| surface_carried_path_root(&self.plan, top_comp, iv, &pair.upper_path));
                            (beneath_el, upper_el)
                        })
                        .collect();
                    let mut copies = Vec::new();
                    let mut seeded_from_interrupted = false;
                    let mut key_counter: u32 = 0;
                    let mut seed_controls = |element_id: u64,
                                             default_fade: (f32, f32),
                                             default_root_opacity: (f32, f32),
                                             default_corners: Option<[[f32; 4]; 2]>| {
                        if let Some(prev) = interrupted_states.as_ref().and_then(|map| map.get(&element_id)) {
                            seeded_from_interrupted = true;
                            let seeded_fade = (prev.fade, default_fade.1);
                            let seeded_root = (prev.root_opacity, default_root_opacity.1);
                            let seeded_corners = match (default_corners, prev.corners) {
                                (Some([_, target]), Some(live)) => Some([live, target]),
                                (other, _) => other,
                            };
                            (seeded_fade, seeded_root, seeded_corners)
                        } else {
                            (default_fade, default_root_opacity, default_corners)
                        }
                    };
                    for pair in &pairs {
                        let beneath_el = pair.lower_box_id;
                        let upper_el = pair.upper_box_id;
                        let upper_paints_opaque = pair.upper_paints_opaque;
                        if beneath_el == upper_el {
                            continue;
                        }
                        let Some(lower_rec_id) = self.surface_alloc_flight_id(bottom) else {
                            self.fail(FaultCode::EngineFailed);
                            return Err(Status::Faulted);
                        };
                        let Some(upper_rec_id) = self.surface_alloc_flight_id(bottom) else {
                            self.fail(FaultCode::EngineFailed);
                            return Err(Status::Faulted);
                        };
                        key_counter = key_counter.saturating_add(1);
                        let lower_key = key_counter;
                        key_counter = key_counter.saturating_add(1);
                        let upper_key = key_counter;
                        let from_root = top_root.filter(|&(r, _)| r != upper_el);
                        let to_root = under_root.filter(|&(r, _)| r != beneath_el);
                        let default_root_opacity = (
                            from_root.map_or(1.0, |(_, a)| a),
                            to_root.map_or(1.0, |(_, a)| a),
                        );
                        let back_outline = pair.outline.map(|[beneath_r, upper_r]| [upper_r, beneath_r]);
                        let (lower_fade, lower_root_opacity, lower_corners) = seed_controls(
                            beneath_el,
                            if pair.holds { (1.0, 1.0) } else { (0.0, 1.0) },
                            default_root_opacity,
                            back_outline,
                        );
                        let (upper_fade, upper_root_opacity, upper_corners) = seed_controls(
                            upper_el,
                            (1.0, 0.0),
                            default_root_opacity,
                            back_outline,
                        );
                        copies.push(SurfaceFlightCopy {
                            record_id: lower_rec_id,
                            key: lower_key,
                            size_mode: pair.lower_size_mode,
                            element_id: beneath_el,
                            from_id: upper_el,
                            to_id: beneath_el,
                            anchor_id: upper_el,
                            from_row_root: from_root.map(|(r, _)| r),
                            to_row_root: to_root.map(|(r, _)| r),
                            fade: lower_fade,
                            root_opacity: lower_root_opacity,
                            held_under_upper_fade: (pair.holds && upper_paints_opaque).then_some(upper_fade),
                            corners: lower_corners,
                        });
                        copies.push(SurfaceFlightCopy {
                            record_id: upper_rec_id,
                            key: upper_key,
                            size_mode: pair.upper_size_mode,
                            element_id: upper_el,
                            from_id: upper_el,
                            to_id: beneath_el,
                            anchor_id: upper_el,
                            from_row_root: from_root.map(|(r, _)| r),
                            to_row_root: to_root.map(|(r, _)| r),
                            fade: upper_fade,
                            root_opacity: upper_root_opacity,
                            held_under_upper_fade: None,
                            corners: upper_corners,
                        });
                    }
                    // For any carried `transferable` component still living in `top`,
                    // fly its living root (`upper_el`) visually toward `under`'s slot
                    // (`beneath_el`) while hiding `under`'s placeholder without
                    // mutating `Record` or relocating the component in `View`.
                    for (beneath_el, upper_el) in carried_resolved {
                        if let (Some(beneath_el), Some(upper_el)) = (beneath_el, upper_el)
                            && upper_el != beneath_el
                        {
                            let Some(lower_rec_id) = self.surface_alloc_flight_id(bottom) else {
                                self.fail(FaultCode::EngineFailed);
                                return Err(Status::Faulted);
                            };
                            let Some(upper_rec_id) = self.surface_alloc_flight_id(bottom) else {
                                self.fail(FaultCode::EngineFailed);
                                return Err(Status::Faulted);
                            };
                            key_counter = key_counter.saturating_add(1);
                            let lower_key = key_counter;
                            key_counter = key_counter.saturating_add(1);
                            let upper_key = key_counter;
                            let from_root = top_root.filter(|&(r, _)| r != upper_el);
                            let to_root = under_root.filter(|&(r, _)| r != beneath_el);
                            let default_root_opacity = (
                                from_root.map_or(1.0, |(_, a)| a),
                                to_root.map_or(1.0, |(_, a)| a),
                            );
                            let (upper_fade, upper_root_opacity, upper_corners) = seed_controls(
                                upper_el,
                                (1.0, 1.0),
                                default_root_opacity,
                                None,
                            );
                            copies.push(SurfaceFlightCopy {
                                record_id: lower_rec_id,
                                key: lower_key,
                                size_mode: FlightSizeMode::Scale,
                                element_id: beneath_el,
                                from_id: upper_el,
                                to_id: beneath_el,
                                anchor_id: upper_el,
                                from_row_root: from_root.map(|(r, _)| r),
                                to_row_root: to_root.map(|(r, _)| r),
                                fade: (0.0, 0.0),
                                root_opacity: default_root_opacity,
                                held_under_upper_fade: None,
                                corners: None,
                            });
                            copies.push(SurfaceFlightCopy {
                                record_id: upper_rec_id,
                                key: upper_key,
                                size_mode: FlightSizeMode::Layout,
                                element_id: upper_el,
                                from_id: upper_el,
                                to_id: beneath_el,
                                anchor_id: upper_el,
                                from_row_root: from_root.map(|(r, _)| r),
                                to_row_root: to_root.map(|(r, _)| r),
                                fade: upper_fade,
                                root_opacity: upper_root_opacity,
                                held_under_upper_fade: None,
                                corners: upper_corners,
                            });
                        }
                    }
                    if !copies.is_empty() {
                        if let Ok(begin_ops) = surface_begin_flights_operations(&copies) {
                            let begin_ops = self.translate_ops_for_page(bottom, begin_ops);
                            for operation in &begin_ops {
                                if !apply(operation) {
                                    self.fail(FaultCode::EngineFailed);
                                    return Err(Status::Faulted);
                                }
                            }
                        }
                        if let Some(stashed) = self.surface_interrupted_flight_records.remove(&bottom)
                            && !stashed.is_empty()
                            && let Ok(drop_ops) = surface_drop_flight_records_operations(&stashed)
                        {
                            for operation in &drop_ops {
                                if !apply(operation) {
                                    self.fail(FaultCode::EngineFailed);
                                    return Err(Status::Faulted);
                                }
                            }
                        }
                        if flight_progress.abs() > 1e-6
                            && let Ok(step_ops) = surface_step_flights_operations(&copies, flight_progress)
                        {
                            for operation in &step_ops {
                                if !apply(operation) {
                                    self.fail(FaultCode::EngineFailed);
                                    return Err(Status::Faulted);
                                }
                            }
                        }
                        if let Some(back) = self.interactive_back.as_mut() {
                            back.active_copies = copies;
                            back.from_root_opacity_pinned = seeded_from_interrupted;
                        }
                    } else if let Some(stashed) = self.surface_interrupted_flight_records.remove(&bottom)
                        && let Ok(end_ops) = surface_end_flights_operations(&stashed)
                    {
                        for operation in &end_ops {
                            if !apply(operation) {
                                self.fail(FaultCode::EngineFailed);
                                return Err(Status::Faulted);
                            }
                        }
                    }
                } else if !existing_copies.is_empty() {
                    let need_from = !from_root_opacity_pinned && existing_copies.iter().any(|c| c.from_row_root.is_some());
                    let need_to = existing_copies.iter().any(|c| c.to_row_root.is_some());
                    if need_from
                        && let Some(iv) = self.device.alive.view.of(Instance(top_id))
                    {
                        row_root_opacities_cache
                            .entry(top_id)
                            .or_insert_with(|| surface_row_root_opacities(&self.plan, top_comp, iv));
                    }
                    if need_to
                        && let Some(iv) = self.device.alive.view.of(Instance(under_id))
                    {
                        row_root_opacities_cache
                            .entry(under_id)
                            .or_insert_with(|| surface_row_root_opacities(&self.plan, under_comp, iv));
                    }
                    let from_opacities = need_from.then(|| row_root_opacities_cache.get(&top_id)).flatten();
                    let to_opacities = need_to.then(|| row_root_opacities_cache.get(&under_id)).flatten();
                    for copy in &mut existing_copies {
                        if let Some(map) = from_opacities
                            && let Some(from_root_id) = copy.from_row_root
                            && let Some(&a) = map.get(&from_root_id)
                        {
                            copy.root_opacity.0 = a;
                        }
                        if let Some(map) = to_opacities
                            && let Some(to_root_id) = copy.to_row_root
                            && let Some(&a) = map.get(&to_root_id)
                        {
                            copy.root_opacity.1 = a;
                        }
                    }
                    let step_ops = surface_step_flights_operations(&existing_copies, flight_progress);
                    if let Some(back) = self.interactive_back.as_mut() {
                        back.active_copies = existing_copies;
                    }
                    if let Ok(step_ops) = step_ops {
                        for operation in &step_ops {
                            if !apply(operation) {
                                self.fail(FaultCode::EngineFailed);
                                return Err(Status::Faulted);
                            }
                        }
                    }
                }
                if done {
                    if let Some(back) = self.interactive_back.take() {
                        if committed {
                            self.queue_interactive_end_flights(&back);
                            if let Some(pending_ops) = self.surface_pending_ops.remove(&bottom) {
                                for operation in &pending_ops {
                                    if !apply(operation) {
                                        self.fail(FaultCode::EngineFailed);
                                        return Err(Status::Faulted);
                                    }
                                }
                            }
                            self.pending_interactive_commits.push(PendingInteractiveCommit {
                                top_id: back.top_id,
                                under_id: back.under_id,
                                action: back.action,
                                carried: back.carried,
                            });
                        } else {
                            self.queue_interactive_cancel_ops(&back);
                            if let Some(pending_ops) = self.surface_pending_ops.remove(&bottom) {
                                for operation in &pending_ops {
                                    if !apply(operation) {
                                        self.fail(FaultCode::EngineFailed);
                                        return Err(Status::Faulted);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            for instance in leaving_rows {
                if !self.leaving.get(&instance).is_some_and(|one| one.left) {
                    continue;
                }
                self.finish_surface_fade(instance, false, false, true);
                self.end_interrupted_surface_flights(bottom);
                if let Some(pending_ops) = self.surface_pending_ops.remove(&bottom) {
                    for operation in &pending_ops {
                        if !apply(operation) {
                            self.fail(FaultCode::EngineFailed);
                            return Err(Status::Faulted);
                        }
                    }
                }
                let Some(mut one) = self.leaving.remove(&instance) else {
                    continue;
                };
                let component = one.component;
                let last_view = one.last_view.take();
                self.removed.entry(bottom).or_default().insert(instance);
                self.halves.remove(&instance);
                self.steps.remove(&instance);
                self.created_video_ids.remove(&instance);
                self.video_timeupdate_at.retain(|(inst, _, _), _| *inst != instance);
                self.begun.remove(&instance);
                self.surface_carried_in.remove(&instance);
                self.surface_carried_paths.remove(&instance);
                self.fields.retain(|one| one.0 != instance);
                if let Some(view) = last_view.as_ref() {
                    // Scope exclusions strictly to live rows of THIS native
                    // page `bottom` (current stack rows of `bottom` plus any
                    // still-remaining `self.leaving` rows on `bottom`). Do NOT
                    // exclude stale `surface_pre_flushed` snapshots: a waiting
                    // row's actual current ownership is already reflected in
                    // `view.instances` on `bottom`, and other native pages
                    // allocate command IDs independently.
                    let page_live = page_entries(self.plan.tables(), &stack, Instance(bottom));
                    let surviving = page_live
                        .iter()
                        .filter_map(|&row| self.device.alive.view.of(row))
                        .chain(
                            self.leaving
                                .values()
                                .filter(|other| other.page == bottom)
                                .filter_map(|other| other.last_view.as_ref()),
                        );
                    if let Ok(teardown) = surface_drop_operations_excluding_views(
                        &self.plan,
                        component,
                        view,
                        surviving,
                    ) {
                        for operation in &self.translate_ops_for_page(bottom, teardown) {
                            if !apply(operation) {
                                self.fail(FaultCode::EngineFailed);
                                return Err(Status::Faulted);
                            }
                        }
                    }
                }
            }
            if let Some(pending_ops) = self.surface_pending_ops.remove(&bottom) {
                for operation in &pending_ops {
                    if !apply(operation) {
                        self.fail(FaultCode::EngineFailed);
                        return Err(Status::Faulted);
                    }
                }
            }
            // Synchronize `PROP_TRANSITION_DRAG_MODE` (62051) and
            // `PROP_TRANSITION_DRAG_TRAVEL` (62052) on live in-scene rows of
            // `bottom` so `nux-engine`'s pointer arbiter handles interactive
            // pop/dismiss gestures on enabled `"custom"`/`"fade"` routes.
            let rtl_bit: u32 = if locale_is_rtl(&self.device.alive.view.environment.locale) { 0x100 } else { 0 };
            let t = self.plan.tables();
            let live_page_rows = page_entries(t, &stack, Instance(bottom));
            let top_index = stack.len().checked_sub(1);
            let mut drag_ops_to_apply: Vec<Operation> = Vec::new();
            for row in &live_page_rows {
                if row.0 == bottom || self.waiting.contains(&row.0) {
                    continue;
                }
                let Some(idx) = stack.iter().position(|on| on.instance == *row) else {
                    continue;
                };
                let Some(on) = stack.get(idx) else {
                    continue;
                };
                let Some(comp) = Stacked::component(on, t) else {
                    continue;
                };
                let desired_mode: u32 = if Some(idx) == top_index && idx > 0 {
                    match on.shown {
                        nux_machine::Shown::Entry(route) => match t.stack_routes.get(route.index()) {
                            Some(sr)
                                if matches!(sr.presentation, primer_plan::Presentation::Custom | primer_plan::Presentation::Fade) =>
                            {
                                match sr.swipe {
                                    Swipe::Control { mode, .. } => {
                                        let gesture = match mode {
                                            SwipeMode::Down => Gesture::Down,
                                            SwipeMode::ContentLeft | SwipeMode::EdgeLeft => Gesture::Back,
                                        };
                                        let enabled = !matches!(
                                            self.swipe_would(idx, gesture),
                                            None | Some(SwipeDoes::Stays)
                                        );
                                        if enabled {
                                            match mode {
                                                SwipeMode::ContentLeft => 1 | rtl_bit,
                                                SwipeMode::EdgeLeft => 2 | rtl_bit,
                                                SwipeMode::Down => 3,
                                            }
                                        } else {
                                            0
                                        }
                                    }
                                    Swipe::None | Swipe::Unsaid => 0,
                                }
                            }
                            _ => 0,
                        },
                        nux_machine::Shown::Route(_) => 0,
                    }
                } else {
                    0
                };
                let travel: f32 = 0.0;
                let key = (desired_mode, travel.to_bits());
                let prev = self.last_transition_drag.get(&row.0).copied().unwrap_or((0, 0.0_f32.to_bits()));
                if prev != key
                    && let Some(iv) = self.device.alive.view.of(*row)
                {
                    let ops = surface_transition_drag_operations(&self.plan, comp, iv, desired_mode, travel);
                    if !ops.is_empty() {
                        drag_ops_to_apply.extend(self.translate_ops_for_page(bottom, ops));
                        self.last_transition_drag.insert(row.0, key);
                    }
                }
            }
            for operation in &drag_ops_to_apply {
                if !apply(operation) {
                    self.fail(FaultCode::EngineFailed);
                    return Err(Status::Faulted);
                }
            }
            Ok(())
        }
    }

    /// The fields of each row of the native page whose bottom entry is
    /// `bottom` take what was written to them as theirs ([`Fields::applied`]),
    /// but a waiting row's, whose writes no round has applied.
    fn page_applied(&mut self, bottom: u64) {
        let stack = on_stack(self.device.alive.copy.as_ref());
        for row in page_entries(self.plan.tables(), &stack, Instance(bottom)) {
            if !self.waiting.contains(&row.0) {
                self.fields.applied(row);
            }
        }
    }

    /// What every delivery leaves, a [`Delivery`]'s ([`Delivery::run`]) or
    /// a round's reports' ([`Session::round`]): each field shown whose
    /// baseline is not its value has that value held for its driver
    /// ([`Self::hold_settled`]), so a host asking whether a round is owed
    /// hears yes; then the islands are held again ([`Self::hold_islands`]).
    /// The baseline each report moves is [`Self::report`]'s, which decides
    /// whether the report steps. Nothing once a fault has ended the
    /// session but the islands let go. A write or island the records
    /// cannot carry takes the one fault path, and this gives that fault.
    fn after_delivery(&mut self) -> Result<(), Status> {
        // A send this live copy no longer has out is forgotten from both
        // `alive.sent` and `disk.call_arrivals`. Persisted arrivals restored
        // from disk after a kill are not in `alive.sent` and stay until
        // settled through `asked` or `reply`.
        let out: Vec<CallId> = self
            .device
            .alive
            .copy
            .iter()
            .flat_map(|copy| {
                copy.mutations()
                    .iter()
                    .flat_map(|held| held.out.iter().map(|out| out.id))
                    .chain(copy.reads().iter().filter_map(|held| held.out))
            })
            .collect();
        let dropped: Vec<CallId> = self.device.alive.sent.iter().copied().filter(|id| !out.contains(id)).collect();
        self.device.alive.sent.retain(|id| out.contains(id));
        if !dropped.is_empty() {
            self.device.disk.call_arrivals.retain(|arrival| !dropped.contains(&arrival.call));
        }
        self.device.alive.read_arrivals.retain(|arrival| out.contains(&arrival.call));
        if self.ended.is_none() {
            let shown: Vec<u64> = on_stack(self.device.alive.copy.as_ref()).iter().map(|one| one.instance.0).collect();
            for instance in shown {
                self.hold_settled(instance)?;
                self.hold_select_displays(instance)?;
            }
        }
        self.hold_islands()
    }

    /// Synchronize engine-drawn trigger labels for any live `select` in `instance`
    /// that holds `for`-generated `option` children.
    fn hold_select_displays(&mut self, instance: u64) -> Result<(), Status> {
        let presented = on_stack(self.device.alive.copy.as_ref());
        let Some(root_comp) = presented
            .iter()
            .find(|one| one.instance == Instance(instance))
            .and_then(|one| Stacked::component(one, self.plan.tables()))
        else {
            return Ok(());
        };
        let writes = sync_dynamic_select_displays(&self.plan, &self.device.alive.view, root_comp, Instance(instance), &mut self.select_displays);
        if writes.is_empty() {
            return Ok(());
        }
        let writes = self.translate_writes_for_instance(instance, &writes);
        if self.queue_instance_writes(instance, &writes).is_err() {
            self.fail(FaultCode::EngineFailed);
            return Err(Status::Faulted);
        }
        Ok(())
    }

    /// Hold, for `instance`'s driver, the value of each of its fields
    /// whose baseline is not its value and has no write still to apply
    /// ([`Fields::settled`]). A write the records cannot carry takes the
    /// one fault path.
    fn hold_settled(&mut self, instance: u64) -> Result<(), Status> {
        let back = self.fields.settled(Instance(instance));
        if back.is_empty() {
            return Ok(());
        }
        let back = self.translate_writes_for_instance(instance, &back);
        match surface_operations(&back) {
            Ok(operations) => {
                let count = operations.len();
                self.held.entry(instance).or_default().extend(operations);
                let seqs = self.surface_held_seq.entry(instance).or_default();
                for _ in 0..count {
                    self.surface_seq = self.surface_seq.saturating_add(1);
                    seqs.push(self.surface_seq);
                }
            }
            Err(_) => {
                self.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
        }
        Ok(())
    }

    /// One report from the presented `instance`: the engine's, from a
    /// round, or a host's from its platform field, through the door
    /// ([`Delivery::control`]). Heard and stepped at `now`. A report no
    /// handler hears is passed over; one the records cannot carry takes the
    /// one fault path.
    fn heard_report(&mut self, instance: u64, report: &Report<'_>, now: Moment) -> Result<Came, Status> {
        let presented = on_stack(self.device.alive.copy.as_ref());
        let Some(root_component) = presented.iter().find(|one| one.instance == Instance(instance)).and_then(|one| Stacked::component(one, self.plan.tables())) else {
            return Ok(Came::Gone);
        };
        let kind = match surface_report_heard(&self.plan, &self.device.alive.view, root_component, Instance(instance), report) {
            Ok(kind) => kind,
            Err(Uncarried::NoHandler { .. } | Uncarried::NoEngineEvent { .. }) => return Ok(Came::Unheard),
            Err(_) => {
                self.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
        };
        self.scene_report(kind, report.text, now)?;
        Ok(Came::Stepped)
    }

    /// One press reported by the engine on a pressable element of `instance`,
    /// routed through [`surface_press_heard`] and stepped at `now`. A press on
    /// an element with no tap handler or a created object that is no longer
    /// live is passed over; a path the records cannot carry takes the one
    /// fault path.
    fn heard_press(&mut self, instance: u64, target: PressTarget, path: &[Segment], now: Moment) -> Result<Came, Status> {
        let target = match target {
            PressTarget::Loaded(local_id) => PressTarget::Loaded(local_id),
            PressTarget::Created(id) => PressTarget::Created(self.to_machine_id(instance, id)),
        };
        let presented = on_stack(self.device.alive.copy.as_ref());
        // Engine-drawn `select` trigger tap: toggle its dropdown menu display
        // between `DISPLAY_FLEX` and `DISPLAY_NONE` without needing a machine step.
        if let PressTarget::Created(created_id) = target {
            let root_comp = presented
                .iter()
                .find(|one| one.instance() == Instance(instance))
                .and_then(|one| one.component(self.plan.tables()));
            if let Some(root_comp) = root_comp
                && let Some((engine_path, machine_path, select_object, menu_css_id, disabled)) =
                    select_menu_for_press(&self.plan, &self.device.alive.view, root_comp, Instance(instance), path, created_id)
            {
                if disabled {
                    return Ok(Came::Unheard);
                }
                let opened = if let Some(pos) = self
                    .open_selects
                    .iter()
                    .position(|e| e.instance == instance && e.machine_path == machine_path && e.select_object == select_object)
                {
                    self.open_selects.remove(pos);
                    false
                } else {
                    self.open_selects.push(OpenSelect {
                        instance,
                        machine_path,
                        engine_path: engine_path.clone(),
                        select_object,
                    });
                    true
                };
                let display = if opened { plan_look::DISPLAY_FLEX } else { plan_look::DISPLAY_NONE };
                let bottom = self.page_bottom_for(instance);
                let engine_menu_id = self
                    .id_remaps
                    .get(&bottom)
                    .map_or(menu_css_id, |r| match r.translate_target_to_engine(SceneTarget::Created(menu_css_id)) {
                        SceneTarget::Created(id) => id,
                        SceneTarget::Loaded(_) => menu_css_id,
                    });
                let write = nux_machine::Write::SetId {
                    at: engine_path,
                    id: engine_menu_id,
                    property: 61000, // LayoutCssStyleBase::displayPropertyKey
                    value: nux_machine::CommandValue::Unsigned(display),
                };
                if self.queue_instance_writes(instance, &[write]).is_err() {
                    self.fail(FaultCode::EngineFailed);
                    return Err(Status::Faulted);
                }
                return Ok(Came::Stepped);
            }
        }
        let report = PressReport { target, path };
        let Some(component) = presented
            .iter()
            .find(|one| one.instance() == Instance(instance))
            .and_then(|one| one.component(self.plan.tables()))
        else {
            return Ok(Came::Gone);
        };
        let kind = match surface_press_heard(&self.plan, &self.device.alive.view, component, Instance(instance), &report) {
            Ok(kind) => kind,
            Err(Uncarried::NoHandler { .. }) => return Ok(Came::Unheard),
            Err(_) => {
                self.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
        };
        self.scene_report(kind, None, now)?;
        // Close any still-live open engine-drawn `select` menus on this instance
        // after the press steps (e.g. tapping an `option` row or another button).
        // Entries whose `select` was dropped/hidden are silently skipped.
        let mut remaining = Vec::with_capacity(self.open_selects.len());
        let mut to_close = Vec::new();
        for entry in self.open_selects.drain(..) {
            if entry.instance == instance {
                to_close.push(entry);
            } else {
                remaining.push(entry);
            }
        }
        self.open_selects = remaining;
        if !to_close.is_empty() && self.ended.is_none() {
            let post_presented = on_stack(self.device.alive.copy.as_ref());
            if let Some(root_comp) = post_presented
                .iter()
                .find(|one| one.instance() == Instance(instance))
                .and_then(|one| one.component(self.plan.tables()))
            {
                let bottom = self.page_bottom_for(instance);
                let mut close_writes = Vec::with_capacity(to_close.len());
                for entry in to_close {
                    let Some(menu_css_id) = select_menu_css_id_at(
                        &self.plan,
                        &self.device.alive.view,
                        root_comp,
                        Instance(instance),
                        &entry.machine_path,
                        entry.select_object,
                    ) else {
                        continue;
                    };
                    let engine_menu_id = self
                        .id_remaps
                        .get(&bottom)
                        .map_or(menu_css_id, |r| match r.translate_target_to_engine(SceneTarget::Created(menu_css_id)) {
                            SceneTarget::Created(id) => id,
                            SceneTarget::Loaded(_) => menu_css_id,
                        });
                    close_writes.push(nux_machine::Write::SetId {
                        at: entry.engine_path,
                        id: engine_menu_id,
                        property: 61000, // LayoutCssStyleBase::displayPropertyKey
                        value: nux_machine::CommandValue::Unsigned(plan_look::DISPLAY_NONE),
                    });
                }
                if !close_writes.is_empty() {
                    let _ = self.queue_instance_writes(instance, &close_writes);
                }
            }
        }
        Ok(Came::Stepped)
    }

    /// One slider drag reported by the engine on a `slider` element (`normalized`
    /// in `0.0..=1.0`), routed through [`surface_slide_heard`].
    fn heard_slide(&mut self, instance: u64, target: PressTarget, path: &[Segment], normalized: f64, now: Moment) -> Result<Came, Status> {
        let target = match target {
            PressTarget::Loaded(local_id) => PressTarget::Loaded(local_id),
            PressTarget::Created(id) => PressTarget::Created(self.to_machine_id(instance, id)),
        };
        let presented = on_stack(self.device.alive.copy.as_ref());
        let report = PressReport { target, path };
        let Some(component) = presented
            .iter()
            .find(|one| one.instance() == Instance(instance))
            .and_then(|one| one.component(self.plan.tables()))
        else {
            return Ok(Came::Gone);
        };
        let kind = match surface_slide_heard(&self.plan, &self.device.alive.view, component, Instance(instance), &report, normalized) {
            Ok(kind) => kind,
            Err(Uncarried::NoHandler { .. }) => return Ok(Came::Unheard),
            Err(_) => {
                self.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
        };
        self.scene_report(kind, None, now)?;
        Ok(Came::Stepped)
    }

    /// One committed swipe reported by the engine on a CSS `DragSource` of
    /// `instance`, routed through [`surface_swipe_heard`] and stepped at `now`.
    fn heard_swipe(&mut self, instance: u64, target: SwipeTarget, direction: SwipeDirection, path: &[Segment], now: Moment) -> Result<Came, Status> {
        let target = match target {
            SwipeTarget::Loaded(local_id) => SwipeTarget::Loaded(local_id),
            SwipeTarget::Created(id) => SwipeTarget::Created(self.to_machine_id(instance, id)),
        };
        let presented = on_stack(self.device.alive.copy.as_ref());
        let report = SwipeReport { target, direction, path };
        let Some(component) = presented
            .iter()
            .find(|one| one.instance() == Instance(instance))
            .and_then(|one| one.component(self.plan.tables()))
        else {
            return Ok(Came::Gone);
        };
        let kind = match surface_swipe_heard(&self.plan, &self.device.alive.view, component, Instance(instance), &report) {
            Ok(kind) => kind,
            Err(Uncarried::NoHandler { .. }) => return Ok(Came::Unheard),
            Err(_) => {
                self.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
        };
        self.scene_report(kind, None, now)?;
        Ok(Came::Stepped)
    }

    /// One field report (`change` or `submit`) on an `input` element of
    /// `instance`, routed through [`surface_field_heard`] and stepped at
    /// `now`. A report with no matching handler or a dropped created field is
    /// passed over; a path or payload the records cannot carry faults the
    /// session.
    fn heard_field(&mut self, instance: u64, field: SceneTarget, event: &str, path: &[Segment], text: Option<&str>, now: Moment) -> Result<Came, Status> {
        let field = match field {
            SceneTarget::Loaded(local_id) => SceneTarget::Loaded(local_id),
            SceneTarget::Created(id) => SceneTarget::Created(self.to_machine_id(instance, id)),
        };
        let presented = on_stack(self.device.alive.copy.as_ref());
        let Some(comp) = presented
            .iter()
            .find(|one| one.instance() == Instance(instance))
            .and_then(|one| one.component(self.plan.tables()))
        else {
            return Ok(Came::Gone);
        };
        let kind = match surface_field_heard(&self.plan, &self.device.alive.view, comp, Instance(instance), field, event, path, text) {
            Ok(kind) => kind,
            Err(Uncarried::NoHandler { .. }) => return Ok(Came::Unheard),
            Err(_) => {
                self.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
        };
        self.scene_report(kind, text, now)?;
        Ok(Came::Stepped)
    }

    /// One playback event (`ended`, `pause`, `playing`, `timeupdate`, or
    /// `durationchange`) reported by a host for a `Video` occurrence on
    /// `instance`. Unarmed events are dropped without stepping; `timeupdate`
    /// is throttled to at least [`VIDEO_TIMEUPDATE_MIN_INTERVAL_MS`] (~4 Hz)
    /// per `(instance, video)`.
    fn heard_video(&mut self, instance: u64, video: SceneTarget, event: VideoEvent, path: &[Segment], now: Moment) -> Result<Came, Status> {
        let machine_video = match video {
            SceneTarget::Loaded(local_id) => SceneTarget::Loaded(local_id),
            SceneTarget::Created(id) => SceneTarget::Created(self.to_machine_id(instance, id)),
        };
        let presented = on_stack(self.device.alive.copy.as_ref());
        let Some(comp) = presented
            .iter()
            .find(|one| one.instance() == Instance(instance))
            .and_then(|one| one.component(self.plan.tables()))
        else {
            return Ok(Came::Gone);
        };
        let kind = match surface_video_heard(&self.plan, &self.device.alive.view, comp, Instance(instance), machine_video, event, path) {
            Ok(kind) => kind,
            Err(Uncarried::NoHandler { .. }) => return Ok(Came::Unheard),
            Err(_) => {
                self.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
        };
        if matches!(event, VideoEvent::TimeUpdate(_)) {
            let throttle_key = match video {
                SceneTarget::Loaded(local_id) => (instance, 1u8, u64::from(local_id)),
                SceneTarget::Created(created_id) => (instance, 2u8, created_id),
            };
            if let Some(&prev) = self.video_timeupdate_at.get(&throttle_key)
                && now.0 >= prev
                && now.0.saturating_sub(prev) < VIDEO_TIMEUPDATE_MIN_INTERVAL_MS
            {
                return Ok(Came::Stepped);
            }
            self.video_timeupdate_at.insert(throttle_key, now.0);
        }
        self.scene_report(kind, None, now)?;
        Ok(Came::Stepped)
    }

    /// One outbound script event emitted by a live command-created `<scene3d>`
    /// on `instance`, routed through [`surface_script_event_heard`] into the
    /// Primer machine. Unarmed events and stale targets return `Ok(Came::Unheard)`
    /// or `Ok(Came::Gone)`.
    fn heard_script_event(
        &mut self,
        instance: u64,
        target: SceneTarget,
        event: &str,
        payload: Option<Value>,
        now: Moment,
    ) -> Result<Came, Status> {
        let SceneTarget::Created(created_id) = target else {
            return Ok(Came::Unheard);
        };
        if !self.is_empty_surface() {
            return Ok(Came::Unheard);
        }
        let machine_id = self.to_machine_id(instance, created_id);
        let presented = on_stack(self.device.alive.copy.as_ref());
        let Some(comp) = presented
            .iter()
            .find(|one| one.instance() == Instance(instance))
            .and_then(|one| one.component(self.plan.tables()))
        else {
            return Ok(Came::Gone);
        };
        let kind = match surface_script_event_heard(
            &self.plan,
            &self.device.alive.view,
            comp,
            Instance(instance),
            machine_id,
            event,
            payload,
        ) {
            Ok(kind) => kind,
            Err(Uncarried::NoHandler { .. }) => return Ok(Came::Unheard),
            Err(_) => {
                self.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
        };
        self.scene_report(kind, None, now)?;
        Ok(Came::Stepped)
    }

    /// Hold each island of what is shown, from [`Fields`] as the last call
    /// left them, in the order of the stack, then of each instance's
    /// fields: made again at the end of every call that steps or reports,
    /// so a host's borrow of an island's path lasts until the next such
    /// call. Only the top of each native page has islands: an instance
    /// whose place says it is on top, as the session last told it
    /// ([`Session::tell_places`]). A row that has left has none. An island
    /// the records cannot place takes the one fault path.
    pub(crate) fn hold_islands(&mut self) -> Result<(), Status> {
        self.islands.clear();
        self.drawn_fields.clear();
        if self.ended.is_some() {
            return Ok(());
        }
        let presented = on_stack(self.device.alive.copy.as_ref());
        // A row no round has mounted has no island yet; it is told whether
        // it is on top in the round that mounts it.
        let on_top = |instance: Instance| self.device.alive.view.instances.iter().find(|one| one.instance == instance).is_some_and(|one| one.place.on_top);
        let shown: Vec<Instance> =
            presented.iter().map(|one| one.instance).filter(|instance| !self.unmounted(*instance) && on_top(*instance)).collect();
        for instance in shown {
            let presentation = Presentation { journey: self.journey, instance: instance.0 };
            let bottom = self.page_bottom_for(instance.0);
            let remap = self.id_remaps.get(&bottom);
            let Some(comp) = presented
                .iter()
                .find(|one| one.instance == instance)
                .and_then(|one| Stacked::component(one, self.plan.tables()))
            else {
                continue;
            };
            let islands = self.fields.surface_located_islands(&self.plan, &self.device.alive.view, comp, instance);
            let drawn_fields = self.fields.surface_drawn_fields(&self.plan, &self.device.alive.view, comp, instance);
            let held = islands.ok().and_then(|islands| {
                islands
                    .into_iter()
                    .map(|mut located| {
                        if let Some(r) = remap {
                            located.island.r#box = r.translate_target_to_engine(located.island.r#box);
                            located.island.field = r.translate_target_to_engine(located.island.field);
                            located.island.placeholder = located.island.placeholder.map(|p| r.translate_target_to_engine(p));
                        }
                        HeldIsland::of(presentation, located)
                    })
                    .collect::<Option<Vec<_>>>()
            });
            match held {
                Some(held) => self.islands.extend(held),
                None => {
                    self.fail(FaultCode::EngineFailed);
                    return Err(Status::Faulted);
                }
            }
            let held_drawn = drawn_fields.ok().and_then(|fields| {
                fields
                    .into_iter()
                    .map(|mut f| {
                        if let Some(r) = remap {
                            f.r#box = r.translate_target_to_engine(f.r#box);
                            f.field = r.translate_target_to_engine(f.field);
                            f.placeholder = f.placeholder.map(|p| r.translate_target_to_engine(p));
                        }
                        HeldDrawnField::of(presentation, f)
                    })
                    .collect::<Option<Vec<_>>>()
            });
            match held_drawn {
                Some(held_drawn) => self.drawn_fields.extend(held_drawn),
                None => {
                    self.fail(FaultCode::EngineFailed);
                    return Err(Status::Faulted);
                }
            }
        }
        Ok(())
    }

    /// The engine-drawn `input` fields (`appearance="custom"`) of
    /// `presentation` (top presentation only, matching [`Self::islands`]).
    pub fn drawn_fields(&self, presentation: Presentation) -> Result<impl Iterator<Item = &HeldDrawnField>, Status> {
        if self.ended.is_some() {
            return Err(Status::Ended);
        }
        if !self.current(presentation) && !(presentation.journey == self.journey && self.leaving.contains_key(&presentation.instance)) {
            return Err(Status::UnknownInstance);
        }
        Ok(self.drawn_fields.iter().filter(move |field| field.presentation == presentation))
    }

    /// The islands of `presentation`, in the order [`Session::hold_islands`]
    /// holds them: none for a presentation beneath the top of its native
    /// page, and none for a row leaving a page still shown.
    /// [`Status::Ended`] once a fault has ended the session, and
    /// [`Status::UnknownInstance`] when it is neither shown nor leaving.
    pub fn islands(&self, presentation: Presentation) -> Result<impl Iterator<Item = &HeldIsland>, Status> {
        if self.ended.is_some() {
            return Err(Status::Ended);
        }
        if !self.current(presentation) && !(presentation.journey == self.journey && self.leaving.contains_key(&presentation.instance)) {
            return Err(Status::UnknownInstance);
        }
        Ok(self.islands.iter().filter(move |island| island.presentation == presentation))
    }

    /// A scene event the engine or a host's platform field reported, or a
    /// swipe's press of a control ([`Session::swipe`]), stepped at `now`:
    /// the one path each takes. With the text the field shows when it is a
    /// `change` (`shown`, before the cut to its `maxlength`). An edit that
    /// leaves what the field keeps as it was is none, and nothing is
    /// stepped ([`Fields::heard`]): this is the one place a report moves a
    /// field's baseline, and the write-backs and islands that follow are
    /// [`Self::after_delivery`]'s. The step fails when the record ends in
    /// a fault, whose rows the machine wrote.
    fn scene_report(&mut self, kind: EventKind, shown: Option<&str>, now: Moment) -> Result<(), Status> {
        if !self.fields.heard(self.plan.tables(), &kind, shown) {
            return Ok(());
        }
        self.deliver(kind, now)?;
        if let Some(Ending::Fault(_)) = self.device.alive.copy.as_ref().and_then(Record::ended) {
            return Err(Status::Faulted);
        }
        Ok(())
    }

    /// What `gesture` on the presentation at `index` of what is shown
    /// would do now: the machine's one rule ([`nux_machine::swipe_would`])
    /// on the stack and the view. Reads only. None past the top.
    pub fn swipe_would(&self, index: usize, gesture: Gesture) -> Option<SwipeDoes> {
        nux_machine::swipe_would(self.plan.tables(), &self.stack(), &self.device.alive.view, index, gesture)
    }

    /// `gesture` on the presentation at `index` of what is shown, at
    /// `now`: the answer is worked out again here and delivered, a press as
    /// a tap a round reports is ([`Session::report`]), a close as
    /// [`Delivery::closed`]. Either replaces the rows with that step's
    /// effects. On [`SwipeDoes::Stays`] nothing is delivered and the rows
    /// are as they were. What the swipe did, or None past the top.
    pub fn swipe(&mut self, index: usize, gesture: Gesture, now: i64) -> Option<Result<SwipeDoes, Status>> {
        let does = self.swipe_would(index, gesture)?;
        // A press or a close is a delivery, and leaves what every delivery
        // does ([`Session::after_delivery`]).
        let delivered = match does {
            SwipeDoes::Stays => Ok(()),
            SwipeDoes::Presses { instance, handler } => self.delivery().and_then(|delivery| delivery.press(instance, handler, now)),
            SwipeDoes::Closes { instance } => self.delivery().and_then(|delivery| delivery.closed(instance.0, now)),
        };
        Some(delivered.map(|()| does))
    }

    /// Swipe down on the active sheet beneath the top of the stack, walking
    /// past in-page `fade`/`none`/`move` rows and pushed pages over the sheet,
    /// matching `Harness::swipe`.
    pub fn swipe_sheet(&mut self, now: i64) -> Option<Result<SwipeDoes, Status>> {
        let stack = self.stack();
        let top = stack.len().checked_sub(1)?;
        let t = self.plan.tables();
        let mut at = page::bottom(t, &stack, top);
        let mut sheet = None;
        while let Some(index) = at {
            match stack.get(index).and_then(|on| route_of(t, on.shown)).map(|(_, presentation)| presentation) {
                Some(primer_plan::Presentation::Sheet) => {
                    sheet = Some(index);
                    break;
                }
                Some(primer_plan::Presentation::Push) if index > 0 => at = page::bottom(t, &stack, index.saturating_sub(1)),
                _ => break,
            }
        }
        let sheet = sheet?;
        self.swipe(sheet, Gesture::Down, now)
    }

    /// Edge swipe back on the top native page (resolving past any in-page
    /// `fade`/`none`/`move` rows via `page::bottom`), matching `Harness::swipe_back`.
    pub fn swipe_back(&mut self, now: i64) -> Option<Result<SwipeDoes, Status>> {
        let stack = self.stack();
        let top = stack.len().checked_sub(1)?;
        let index = page::bottom(self.plan.tables(), &stack, top)?;
        self.swipe(index, Gesture::Back, now)
    }

    /// Platform back action on the top native page: pops a pushed page with an
    /// entry beneath it (`swipe_back`), dismisses a sheet according to its
    /// authored `swipe=` (`swipe_sheet`), and stays on the first pushed page or
    /// cover, matching `Harness::back`.
    pub fn back(&mut self, now: i64) -> Option<Result<SwipeDoes, Status>> {
        let stack = self.stack();
        let top = stack.len().checked_sub(1)?;
        let t = self.plan.tables();
        let index = page::bottom(t, &stack, top)?;
        let (_, presentation) = route_of(t, stack.get(index)?.shown)?;
        match presentation {
            primer_plan::Presentation::Push if index > 0 => self.swipe_back(now),
            primer_plan::Presentation::Sheet => self.swipe_sheet(now),
            _ => Some(Ok(SwipeDoes::Stays)),
        }
    }

    /// Whether `call` is still awaiting a reply on the currently open record
    /// (as either an active mutation send or a pending source read).
    pub fn is_call_pending(&self, call: CallId) -> bool {
        let Some(record) = self.device.alive.copy.as_ref() else {
            return false;
        };
        record.mutations().iter().any(|held| held.out.iter().any(|out| out.id == call))
            || record.reads().iter().any(|held| held.out == Some(call))
    }

    /// Whether `address` would be taken ([`nux_machine::takes`]): the root
    /// hears `navigate`, and the address matches a route's path or the
    /// table has a `notfound` row. It depends on the plan alone, never on
    /// the record. Reads only.
    pub fn navigate_would(&self, address: &str) -> bool {
        nux_machine::takes(self.plan.tables(), address)
    }

    /// `address` opened at `now`. Taken when a record is open and
    /// [`Session::navigate_would`] says so: then the `navigate` event is
    /// delivered, as one step, and the rows are replaced with its effects,
    /// whatever the author's code then does. Not taken, nothing is
    /// delivered and the rows are as they were. Whether it was taken.
    pub fn navigate(&mut self, address: &str, now: i64) -> Result<bool, Status> {
        if !self.record_open() || !self.navigate_would(address) {
            return Ok(false);
        }
        self.delivery()?.navigate(address, now).map(|()| true)
    }

    /// Merges any host-supplied `resource client` items not already carried in
    /// `items` (such as non-holder client moment resources used in `after`
    /// schedules) so checkpoint joins, standalone resumes, and cloud copy
    /// arrivals apply host resources consistently.
    fn merge_host_resource_items(&self, items: &mut Vec<KnownItem>, now: Moment) {
        for host_item in self.world.host_resource_items(&self.plan, now) {
            let already = matches!(&host_item, KnownItem::Resource { resource, .. } if items.iter().any(|existing| matches!(existing, KnownItem::Resource { resource: r, .. } if r == resource)));
            if !already {
                items.push(host_item);
            }
        }
    }

    /// Whether `known` fits within `MAX_KNOWN_SIZE` (matching `Known::holds`),
    /// reserving minimal headroom for any still-loading runtime-owned `device`
    /// or `next HH:MM` rows so host resources cannot starve `online` / `clock`.
    fn known_fits_within_limit(t: &Tables, known: &Known) -> bool {
        let mut total: u32 = 2;
        for (res, row) in known.resources.iter().zip(&t.resources) {
            let size: u32 = match &res.state {
                ResourceState::Ready(v) => match v.measure() {
                    Some(m) => 1u32.saturating_add(m.size),
                    None => return false,
                },
                ResourceState::Loading | ResourceState::Failed | ResourceState::Open => {
                    match t.string(row.name) {
                        Some(name) if name == DEVICE => 128,
                        Some(name) if time_of_day(name).is_some() => 2,
                        _ => 1,
                    }
                }
            };
            total = total.saturating_add(size);
            if total > MAX_KNOWN_SIZE {
                return false;
            }
        }
        for fact in &known.facts {
            let Some(m) = fact.value.measure() else {
                return false;
            };
            total = total.saturating_add(1u32.saturating_add(m.size));
            if total > MAX_KNOWN_SIZE {
                return false;
            }
        }
        true
    }

    /// Whether a record is open: started, not ended, and no fault has
    /// ended the session.
    pub fn record_open(&self) -> bool {
        self.ended.is_none() && self.device.alive.copy.as_ref().is_some_and(|record| record.ended().is_none())
    }

    /// Whether the open native record is currently waiting for a hosted
    /// `surface="web"` session to complete or cancel.
    pub fn is_waiting_web_surface(&self) -> bool {
        self.ended.is_none()
            && self
                .device
                .alive
                .copy
                .as_ref()
                .is_some_and(|record| record.ended().is_none() && record.web_surface_waiting().is_some())
    }

    /// The entry surface (`Client`, `Server`, or `Web`) of the `start_index`-th
    /// event entry in the session's plan (aligned with `tables().starts()`).
    pub fn start_entry_surface(&self, start_index: usize) -> Option<primer_plan::EntrySurface> {
        let entry_id = self.start_entry_id(start_index)?;
        self.plan.tables().entries.get(entry_id.index()).map(|entry| entry.entry_surface)
    }

    /// How many `resource` rows the session's plan declares.
    pub fn resource_count(&self) -> usize {
        self.plan.tables().resources.len()
    }

    /// Metadata for the `resource` row at `index` in the session's plan.
    pub fn resource_info(&self, index: usize) -> Option<ResourceInfo<'_>> {
        let t = self.plan.tables();
        let row = t.resources.get(index)?;
        let name = t.string(row.name)?;
        let (value_kind, optional) = resource_type_kind(t, row.ty);
        Some(ResourceInfo {
            name,
            value_kind,
            optional,
            place: row.from,
            host_settable: is_host_settable_resource(t, row),
        })
    }

    /// The route on top and its instance, or none.
    pub fn top_route(&self) -> Option<(&str, u64)> {
        if self.ended.is_some() {
            return None;
        }
        let top = *on_stack(self.device.alive.copy.as_ref()).last()?;
        let (name, _) = route_of(self.plan.tables(), top.shown)?;
        Some((name, top.instance.0))
    }

    /// The plan route or stack-route id on top of the stack, or `(None, None)`
    /// when nothing is presented or the session ended.
    pub fn top_route_ids(&self) -> (Option<primer_plan::RouteId>, Option<primer_plan::StackRouteId>) {
        if self.ended.is_some() {
            return (None, None);
        }
        let Some(top) = on_stack(self.device.alive.copy.as_ref()).last().copied() else {
            return (None, None);
        };
        match top.shown {
            nux_machine::Shown::Route(route) => (Some(route), None),
            nux_machine::Shown::Entry(entry) => (None, Some(entry)),
        }
    }

    /// The root slot named `name`.
    pub fn slot(&self, name: &str) -> Result<SlotValue<'_>, Status> {
        let t = self.plan.tables();
        let at = t.slots.iter().position(|row| t.string(row.name) == Some(name)).ok_or(Status::UnknownSlot)?;
        let record = self.device.alive.copy.as_ref().ok_or(Status::NoRecord)?;
        let mut value = record.state().slots().get(at).ok_or(Status::UnknownSlot)?;
        // The slot's type, read down through each optional its value is
        // held in: a text is an enum's value when the type is an enum.
        let mut ty = t.slots.get(at).ok_or(Status::UnknownSlot)?.ty;
        while let Value::Some(held) = value {
            value = held;
            if let Some(TypeKind::Optional(inner)) = t.type_kind(ty) {
                ty = *inner;
            }
        }
        match value {
            Value::None => Ok(SlotValue::None),
            Value::Bool(value) => Ok(SlotValue::Bool(*value)),
            Value::Number(value) => Ok(SlotValue::Number(value.get())),
            Value::Text(word) if matches!(t.type_kind(ty), Some(TypeKind::Enum { .. })) => Ok(SlotValue::Enum(word)),
            Value::Text(value) => Ok(SlotValue::Text(value)),
            _ => Err(Status::ValueNotCarried),
        }
    }
}

pub use gate::Delivery;

/// The one way into a session for a delivery: its session is a field of
/// this module alone, so every way of delivering goes through
/// [`Delivery::run`], and nothing delivers without what follows it.
mod gate {
    use super::{Session, Status};

    /// A call that delivers something to the machine, begun by
    /// [`Session::delivery`], which has already cleared the last call's
    /// rows. Each way of delivering takes it by value: one call, one
    /// delivery.
    pub struct Delivery<'a> {
        session: &'a mut Session,
    }

    impl<'a> Delivery<'a> {
        pub(super) fn new(session: &'a mut Session) -> Delivery<'a> {
            Delivery { session }
        }

        /// The delivery `body` makes, then what every delivery leaves
        /// ([`Session::after_delivery`]), whatever `body` gave: its result,
        /// or the fault after it when `body` succeeded, from this same call,
        /// and the session to read what the delivery left.
        pub(super) fn run<R>(self, body: impl FnOnce(&mut Session) -> Result<R, Status>) -> (Result<R, Status>, &'a Session) {
            let session = self.session;
            let delivered = body(session);
            let after = session.after_delivery();
            let result = match (delivered, after) {
                (Ok(value), Ok(())) => Ok(value),
                (Ok(_), Err(fault)) => Err(fault),
                (Err(refused), _) => Err(refused),
            };
            (result, session)
        }
    }
}

impl<'a> Delivery<'a> {
    /// `event` seen at `now`, with no values: [`Delivery::start_with`].
    pub fn start(self, event: &str, now: i64) -> Result<(), Status> {
        self.start_with(event, &[], now).0
    }

    /// `event` seen at `now`, with `values`, each by the name the event's
    /// line gives it: each entry on it, in row order, is offered to `begin`
    /// with what the host has said of the world ([`World::known`]) and the
    /// values its action takes; the first
    /// that starts makes the record and its `start` is delivered.
    ///
    /// The root's `on` line for the event says which value is which: the
    /// action takes the event's first values, as many as it has
    /// parameters, each as its parameter's type. A value the event does not
    /// declare, one given twice, or one that does not fit its parameter's
    /// type (or is of no kind a value has, `None`) is not delivered, and
    /// the others are; an optional value not
    /// given is none, and an action that misses a value it needs does not
    /// start (`fields`). The second part is what was not delivered, a line
    /// for each with why, held until the next call that delivers.
    pub fn start_with(self, event: &str, values: &[(&str, Option<SlotValue<'_>>)], now: i64) -> (Result<(), Status>, &'a str) {
        let (result, s) = self.run(|s| s.start_on(event, values, now));
        (result, s.dropped.as_str())
    }

    /// `event` seen at `now`, carrying pre-typed plan values in declaration
    /// order (as compiled into a recording take), on [`primer_plan::Place::Client`].
    pub fn start_with_values(self, event: &str, fields: &[Value], now: i64) -> Result<(), Status> {
        self.start_with_values_on_side(event, primer_plan::Place::Client, fields, now)
    }

    /// `event` seen at `now` on `side` (`Client` or `Server`), carrying
    /// pre-typed plan values in declaration order.
    pub fn start_with_values_on_side(self, event: &str, side: primer_plan::Place, fields: &[Value], now: i64) -> Result<(), Status> {
        let side = match side {
            primer_plan::Place::Client => Side::Client,
            primer_plan::Place::Server => Side::Server,
        };
        self.run(|s| s.start_on_values(event, side, fields, now)).0
    }

    /// Delivers a server-offered record to the client at `now`, running any
    /// owed client-side actions under `Side::Client`.
    pub fn arrive(self, now: i64) -> Result<(), Status> {
        self.run(|s| {
            let now = Moment(now);
            let items = s.world.items(&s.plan, now);
            s.deliver(EventKind::Arrive { items, given: Vec::new() }, now)
        })
        .0
    }

    /// Teaches the session host-answered fact or resource values at `now`,
    /// remembering them in [`World`] for future starts and delivering them to
    /// an open record if one is running.
    pub fn learn(self, items: Vec<KnownItem>, now: i64) -> Result<(), Status> {
        self.run(|s| {
            let now = Moment(now);
            s.now = now;
            for item in &items {
                s.world.set_override(item.clone());
            }
            s.tell(items, now)
        })
        .0
    }

    /// Replies to an outgoing call with already-typed plan [`Value`] parts.
    pub fn reply_values(self, call: CallId, values: Vec<Value>, now: i64) -> Result<(), Status> {
        self.run(|s| {
            let record = s.device.alive.copy.as_ref().ok_or(Status::NoRecord)?;
            let sent = record.mutations().iter().any(|held| held.out.iter().any(|out| out.id == call));
            let asked = record.reads().iter().any(|held| held.out == Some(call));
            if !sent && !asked {
                return Err(Status::UnknownCall);
            }
            s.deliver(EventKind::Reply { call, reply: Reply::Value(values) }, Moment(now))
        })
        .0
    }

    /// Delivers newer host-supplied read answers (`EventKind::Refreshed`) to
    /// the open record at `now`, filtering to reads currently asking matching
    /// arguments. Returns `Ok(false)` when no record is open or no answer
    /// matches a currently asking read.
    pub fn refresh_reads(self, answers: Vec<nux_machine::ReadAnswer>, now: i64) -> Result<bool, Status> {
        self.run(|s| {
            if answers.is_empty() || !s.record_open() {
                return Ok(false);
            }
            let Some(record) = s.device.alive.copy.as_ref() else {
                return Ok(false);
            };
            let matching: Vec<nux_machine::ReadAnswer> = answers
                .into_iter()
                .filter(|answer| {
                    matches!(
                        record.state().read_asking(answer.read),
                        Some(Value::Record(fields)) if *fields == answer.arguments
                    )
                })
                .collect();
            if matching.is_empty() {
                return Ok(false);
            }
            s.deliver(EventKind::Refreshed { answers: matching }, Moment(now))?;
            Ok(true)
        })
        .0
    }

    /// Replies to an outgoing call with an untyped [`Plain`] written answer
    /// (such as a take's `reply` to an untyped source resource), decoding it
    /// against the waiting send or read's answer type via `Tables::reply_taken_as`.
    pub fn reply_written(self, call: CallId, written: &Plain, now: i64) -> Result<(), Status> {
        self.run(|s| {
            let t = s.plan.tables();
            let record = s.device.alive.copy.as_ref().ok_or(Status::NoRecord)?;
            let send_answer = record
                .mutations()
                .iter()
                .flat_map(|held| &held.out)
                .find(|out| out.id == call)
                .map(|out| t.externs.get(out.ext.index()).and_then(|ext| ext.answer));
            let reply = if let Some(answer_ty) = send_answer {
                let Some(ty) = answer_ty else {
                    return Err(Status::ReplyDoesNotFit);
                };
                let values = t.reply_taken_as(ty, written).ok_or(Status::ReplyDoesNotFit)?;
                Reply::Value(values)
            } else if let Some(read_idx) = record.reads().iter().position(|held| held.out == Some(call)) {
                let read_id = primer_plan::ReadId(u32::try_from(read_idx).map_err(|_| Status::UnknownCall)?);
                match t.read_answer(read_id).and_then(|ty| t.reply_taken_as(ty, written)) {
                    Some(values) => Reply::Value(values),
                    None => Reply::Failure(Failure::shape()),
                }
            } else {
                return Err(Status::UnknownCall);
            };
            s.deliver(EventKind::Reply { call, reply }, Moment(now))
        })
        .0
    }
}

impl Session {
    /// The trigger one row hearing `event` is offered for a start with
    /// `values`: its action's fields, built as every host builds them
    /// (`Trigger::heard`), each value found by the name the `on` line's
    /// event gives the place. What is not delivered is written to
    /// `dropped`.
    fn heard(&mut self, event: &str, values: &[(&str, Option<SlotValue<'_>>)], entry: primer_plan::EntryId) -> Trigger {
        let t = self.plan.tables();
        let names: &[String] = self.plan.hearings().iter().find(|hearing| hearing.event == event).map_or(&[], |hearing| hearing.values.as_slice());
        let action = t.entries.get(entry.index()).map(|row| row.action);
        let params = action.and_then(|action| t.params(action)).unwrap_or(&[]);
        let mut dropped = Vec::new();
        for (at, &(name, given)) in values.iter().enumerate() {
            let declared = names.iter().position(|known| known.as_str() == name);
            if values.iter().take(at).any(|&(before, _)| before == name) {
                dropped.push(format!("{name}: given twice"));
            } else if declared.is_none() {
                dropped.push(format!("{name}: `{event}` has no value of that name"));
            } else if let Some(param) = declared.and_then(|at| params.get(at)) {
                if given.is_none_or(|given| value_of(t, param.ty, given).is_err()) {
                    dropped.push(format!("{name}: does not fit its type"));
                }
            }
        }
        let trigger = Trigger::heard(t, entry, event, |at, ty| {
            let name = names.get(at)?;
            let given = values.iter().find(|&&(given, _)| given == name.as_str()).and_then(|&(_, value)| value)?;
            value_of(t, ty, given).ok()
        });
        for line in dropped {
            if !self.dropped.lines().any(|held| held == line) {
                self.dropped.push_str(&line);
                self.dropped.push('\n');
            }
        }
        trigger
    }

    fn start_on(&mut self, event: &str, values: &[(&str, Option<SlotValue<'_>>)], now: i64) -> Result<(), Status> {
        self.start_with_trigger(event, Side::Client, now, |s, entry| s.heard(event, values, entry))
    }

    fn start_on_values(&mut self, event: &str, side: Side, fields: &[Value], now: i64) -> Result<(), Status> {
        self.start_with_trigger(event, side, now, |s, entry| {
            Trigger::heard(s.plan.tables(), entry, event, |at, _| fields.get(at).cloned())
        })
    }

    /// Settles any in-flight client calls preserved in a restored standalone
    /// checkpoint as interrupted so dead pre-kill callbacks never block queued
    /// mutations or live reads.
    fn settle_abandoned_standalone_calls(&mut self, calls: Vec<CallId>, side: Side, now: Moment) -> Result<(), Status> {
        for call in calls {
            if self.ended.is_some() || !self.record_open() {
                break;
            }
            if !self.is_call_pending(call) {
                continue;
            }
            self.deliver_on_side(
                EventKind::Reply {
                    call,
                    reply: Reply::Failure(Failure {
                        code: FailureCode::Error,
                        reason: "interrupted".to_owned(),
                        message: "Standalone session relaunched before the pending call completed.".to_owned(),
                    }),
                },
                side,
                now,
            )?;
        }
        Ok(())
    }

    fn start_with_trigger(&mut self, event: &str, side: Side, now: i64, mut make_trigger: impl FnMut(&mut Self, primer_plan::EntryId) -> Trigger) -> Result<(), Status> {
        let s = self;
        let now = Moment(now);
        let t = s.plan.tables();
        let entries: Vec<primer_plan::EntryId> = t
            .entries
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row.on, On::Event(name) if t.string(name) == Some(event)))
            .filter_map(|(at, _)| u32::try_from(at).ok().map(primer_plan::EntryId))
            .collect();
        if entries.is_empty() {
            return Err(Status::UnknownEvent);
        }
        // On standalone relaunch, offer the persisted `Record::give` checkpoint
        // from `disk.given` so `begin` joins the open local Experience cleanly
        // with all `persist` slots preserved (up to `MAX_STATE_SIZE`). Clamp
        // `now` monotonically against the checkpoint's last step time so a
        // backward device clock jump never causes `check` to reject `Arrive`
        // and leave the restored page unpresented.
        let offered = if s.standalone && s.device.alive.copy.is_none() {
            s.device.disk.given.as_ref().and_then(|saved| {
                let record = Record::load(&s.plan, saved.clone()).ok()?;
                if record.ended().is_some() {
                    return None;
                }
                let ended_here = s.device.disk.ended == Some((record.id(), record.generation()));
                Some(nux_machine::Offered { record, ended_here, given: Vec::new() })
            })
        } else {
            None
        };
        let now = if let Some(saved_now) = offered.as_ref().and_then(|o| o.record.now()) {
            Moment(now.0.max(saved_now.0))
        } else {
            now
        };
        let Some(known) = s.world.known(&s.plan, now) else {
            return Err(s.decline(Reason::Begin(Declined::Known)));
        };
        // The name the device gives the record a start makes: the next after
        // the latest it knows of (`Device::start_id`).
        let id = s.device.start_id(RecordId(FIRST_RECORD));
        s.now = now;
        // The reason reported (`Reason::reported`): a row whose reason is
        // wrong over a quiet one, otherwise the last tried.
        let mut declined: Option<Reason> = None;
        // What the server holds for the reads as the record starts.
        let held = s.held();
        let guard_server = s.standalone && s.has_server_externs();
        let platform = (!s.world.platform.is_empty()).then(|| s.world.platform.clone());
        for entry in entries {
            let trigger = make_trigger(s, entry);
            match begin_on_platform(&s.plan, &s.device.disk.counts, &known, &held, entry, &trigger, side, now, id, offered.as_ref(), platform.as_deref()) {
                Err(why) => {
                    let why = Reason::Begin(why);
                    declined = Some(declined.map_or(why, |before| before.reported(why)));
                }
                Ok(begun) => {
                    if s.standalone && step_invokes_server_extern(&s.plan, &begun.effects, &begun.record) {
                        return Err(Status::ServerUnavailable);
                    }
                    let rollback_start = guard_server.then(|| (s.device.clone(), s.journey, s.now));
                    // What the session held before, should the start's step
                    // end it `unstarted` (`Session::unstarted`).
                    let before = (s.device.before_start(), s.journey);
                    // The record and the counts together, as `begin` gave
                    // them: a start that faulted has its notes counted.
                    s.device.disk.counts = begun.counts;
                    // The device knows what the record starts knowing.
                    *s.device.known_mut() = known;
                    // The last Journey's view, settled against the new
                    // record, which presents nothing yet: its instances go
                    // and the client's environment stays, so the opening
                    // step, and the first frame it presents, are drawn in
                    // it. On a standalone join restoring an already-presented
                    // checkpoint, leave `view.instances` empty so
                    // `step_local_restore` emits full `Present` + initial
                    // `Scene` writes for the freshly launched host.
                    let prev_view = mem::take(&mut s.device.alive.view);
                    let view = if s.standalone && begun.joined {
                        View {
                            instances: Vec::new(),
                            left: Vec::new(),
                            environment: prev_view.environment,
                            shared_surface: prev_view.shared_surface,
                        }
                    } else {
                        settle(&s.plan, &begun.record, prev_view)
                    };
                    // Snapshot any in-flight client calls preserved in the
                    // restored standalone checkpoint before `Arrive` runs so
                    // calls whose callbacks died with the previous process are
                    // settled as interrupted without disturbing any new calls
                    // started during relaunch.
                    let abandoned_standalone_calls = if s.standalone && begun.joined {
                        pending_calls(&begun.record)
                    } else {
                        Vec::new()
                    };
                    s.device.start(begun.record, begun.joined && !s.standalone, view.environment.clone());
                    s.device.alive.view = view;
                    // A new Journey: every presentation of the last one has
                    // ended, and nothing held for it is the new one's.
                    s.journey = s.journey.saturating_add(1);
                    s.forget_journey();
                    if !begun.effects.is_empty() {
                        // A start that ended in its fault at once is still
                        // said, then its notes and its ending: the counts
                        // `begin` gave already hold its notes, and it made
                        // its `started` note at once, so it is not `unsaid`.
                        let start = match &begun.event.kind {
                            EventKind::Start { entry, fields } => Some(Said::Start { entry: *entry, fields: fields.clone(), unsaid: false, at: now, id }),
                            _ => None,
                        };
                        s.said(&begun.effects, start, now);
                        return s.finish(&[], &begun.effects, now, false);
                    }
                    let restoring_local = s.standalone && begun.joined;
                    let mut event_kind = begun.event.kind;
                    if let EventKind::Arrive { ref mut items, .. } = event_kind {
                        s.merge_host_resource_items(items, now);
                    }
                    let delivered = s
                        .deliver_on_side_inner(event_kind, side, now, restoring_local)
                        .and_then(|()| s.settle_abandoned_standalone_calls(abandoned_standalone_calls, side, now));
                    if let Err(Status::ServerUnavailable) = delivered {
                        if let Some((prev_device, prev_journey, prev_now)) = rollback_start {
                            s.device = prev_device;
                            s.journey = prev_journey;
                            s.now = prev_now;
                            s.rows.clear();
                            s.forget_journey();
                        }
                        return Err(Status::ServerUnavailable);
                    }
                    delivered?;
                    s.unstarted(entry, before)?;
                    // The `next HH:MM` resources the record started knowing,
                    // as the device worked them out, owed after the start.
                    let items = s.world.items(&s.plan, now);
                    s.owe_next_times(&items);
                    return Ok(());
                }
            }
        }
        Err(s.decline(declined.unwrap_or(Reason::Begin(Declined::NotItsTrigger))))
    }
}

impl Delivery<'_> {
    /// Resumes an open standalone checkpoint previously restored via
    /// [`Session::restore`] without requiring the original start event or its
    /// arguments. Returns `Ok(true)` when an open checkpoint was resumed
    /// (emitting `Row::Present` / scene writes and settling any abandoned
    /// in-flight client calls as interrupted), or `Ok(false)` when no open
    /// standalone checkpoint is pending or the session already holds a live
    /// copy.
    pub fn resume(self, now: i64) -> Result<bool, Status> {
        self.run(|s| {
            if !s.standalone || s.device.alive.copy.is_some() {
                return Ok(false);
            }
            let Some(saved) = s.device.disk.given.clone() else {
                return Ok(false);
            };
            let Ok(record) = Record::load(&s.plan, saved) else {
                return Ok(false);
            };
            if record.ended().is_some() {
                return Ok(false);
            }
            let now = record.now().map_or(Moment(now), |last| Moment(now.max(last.0)));
            let Some(known) = s.world.known(&s.plan, now) else {
                return Err(s.decline(Reason::Begin(Declined::Known)));
            };
            let mut items = holders_items(s.plan.tables(), &known);
            s.merge_host_resource_items(&mut items, now);
            let rollback = s.has_server_externs().then(|| (s.device.clone(), s.journey, s.now));
            *s.device.known_mut() = known;
            let prev_view = mem::take(&mut s.device.alive.view);
            let view = View {
                instances: Vec::new(),
                left: Vec::new(),
                environment: prev_view.environment,
                shared_surface: prev_view.shared_surface,
            };
            let abandoned = pending_calls(&record);
            s.device.start(record, false, view.environment.clone());
            s.device.alive.view = view;
            s.journey = s.journey.saturating_add(1);
            s.forget_journey();
            let arrive = EventKind::Arrive { items, given: Vec::new() };
            let delivered = s
                .deliver_on_side_inner(arrive, Side::Client, now, true)
                .and_then(|()| s.settle_abandoned_standalone_calls(abandoned, Side::Client, now));
            if let Err(Status::ServerUnavailable) = delivered {
                if let Some((prev_device, prev_journey, prev_now)) = rollback {
                    s.device = prev_device;
                    s.journey = prev_journey;
                    s.now = prev_now;
                    s.rows.clear();
                    s.forget_journey();
                }
                return Err(Status::ServerUnavailable);
            }
            delivered?;
            Ok(true)
        })
        .0
    }

    /// The person closed the presented instance `instance`.
    pub fn closed(self, instance: u64, now: i64) -> Result<(), Status> {
        self.run(|s| {
            let record = s.device.alive.copy.as_ref().ok_or(Status::NoRecord)?;
            if !record.stack().iter().any(|p| p.instance.0 == instance) {
                return Err(Status::UnknownInstance);
            }
            s.deliver(
                EventKind::Closed {
                    instance: Instance(instance),
                },
                Moment(now),
            )
        })
        .0
    }

    /// An address the root hears, opened at `now`: the `navigate` event.
    fn navigate(self, address: &str, now: i64) -> Result<(), Status> {
        let kind = EventKind::Navigate {
            address: address.to_owned(),
        };
        self.run(|s| s.deliver(kind, Moment(now))).0
    }

    /// Resumes from a completed hosted `surface="web"` session onto target
    /// default-surface route `route` with positional text `params`, optional
    /// JSON object `state_json` for updated `persist` slots, and router stack
    /// `mode`.
    pub fn web_surface_resume_json(
        self,
        route: &str,
        params: &[&str],
        state_json: &str,
        mode: WebReturnMode,
        now: i64,
    ) -> Result<(), Status> {
        self.run(|s| {
            let record = s.device.alive.copy.as_ref().ok_or(Status::NoRecord)?;
            let t = s.plan.tables();
            let Some((route_idx, route_row)) = t
                .stack_routes
                .iter()
                .enumerate()
                .find(|(_, row)| t.string(row.name) == Some(route))
            else {
                return Err(Status::ValueNotCarried);
            };
            if route_row.surface != primer_plan::RouteSurface::Default
                || params.len() != route_row.params.len as usize
            {
                return Err(Status::ValueNotCarried);
            }
            let Ok(route_id) = u32::try_from(route_idx).map(primer_plan::StackRouteId) else {
                return Err(Status::ValueNotCarried);
            };
            let persisted_state =
                decode_persisted_state_json(t, state_json).ok_or(Status::ValueNotCarried)?;
            let param_values = params.iter().map(|p| Value::Text((*p).to_owned())).collect();
            let kind = EventKind::WebSurfaceResume {
                route: route_id,
                params: param_values,
                persisted_state,
                mode,
            };
            let preflight = nux_machine::Event {
                now: Moment(now),
                side: nux_machine::Side::Client,
                plan: s.plan.name(),
                generation: record.generation(),
                kind: kind.clone(),
            };
            if !nux_machine::accepts(&s.plan, record, &s.device.alive.view, &preflight) {
                return Err(Status::ValueNotCarried);
            }
            s.deliver(kind, Moment(now))
        })
        .0
    }

    /// Cancels a pending hosted `surface="web"` handoff, rolling back slots
    /// modified by the transition step and leaving the held native route
    /// mounted.
    pub fn web_surface_cancel(self, now: i64) -> Result<(), Status> {
        self.run(|s| {
            let record = s.device.alive.copy.as_ref().ok_or(Status::NoRecord)?;
            if record.web_surface_waiting().is_none() {
                return Err(Status::ValueNotCarried);
            }
            let preflight = nux_machine::Event {
                now: Moment(now),
                side: nux_machine::Side::Client,
                plan: s.plan.name(),
                generation: record.generation(),
                kind: EventKind::WebSurfaceCancel,
            };
            if !nux_machine::accepts(&s.plan, record, &s.device.alive.view, &preflight) {
                return Err(Status::ValueNotCarried);
            }
            s.deliver(EventKind::WebSurfaceCancel, Moment(now))
        })
        .0
    }

    /// A swipe's press of a control: `handler` of the presented instance
    /// `instance`, heard as the tap a round reports on it is.
    fn press(self, instance: Instance, handler: primer_plan::HandlerId, now: i64) -> Result<(), Status> {
        let kind = EventKind::Scene {
            instance,
            path: Vec::new(),
            heard: Heard::Handler(handler),
            values: Vec::new(),
        };
        self.run(|s| s.scene_report(kind, None, Moment(now))).0
    }

    /// A person's edit or Return in the platform's field over the island
    /// whose field is `field`, in the artboard `path` leads to from the
    /// artboard `presentation` is drawn in, at `now`: heard as the
    /// engine's own report from that field is ([`Session::heard_report`]).
    /// What it writes is held for the presentation's driver, whose next
    /// round applies it, and so is the field's own value written back
    /// when the change left the field apart from it
    /// ([`Session::after_delivery`]).
    /// A presentation still shown but beneath the top of its page is heard
    /// as any is: a platform field taken away as a row arrived over it
    /// commits its marked text as it goes, and that edit lands in its
    /// state. A row leaving a page takes no act: it has no islands, and an
    /// act in one of its fields is dropped, as the engine's own report from
    /// it is ([`Session::round`]).
    /// [`Status::UnknownInstance`] when the presentation is not shown, and
    /// [`Status::NotAnIsland`] when no `input` of it has that field.
    pub fn control(self, presentation: Presentation, path: &[Segment], field: SceneTarget, control: Control<'_>, now: i64) -> Result<(), Status> {
        self.run(|s| {
            if presentation.journey == s.journey && s.leaving.contains_key(&presentation.instance) {
                return Ok(());
            }
            if !s.current(presentation) {
                return Err(Status::UnknownInstance);
            }
            let instance = Instance(presentation.instance);
            if s.unmounted(instance) {
                return Err(Status::NotAnIsland);
            }
            let machine_field = match field {
                SceneTarget::Loaded(local_id) => SceneTarget::Loaded(local_id),
                SceneTarget::Created(id) => SceneTarget::Created(s.to_machine_id(presentation.instance, id)),
            };
            let presented = on_stack(s.device.alive.copy.as_ref());
            let Some(root_comp) = presented
                .iter()
                .find(|one| one.instance == instance)
                .and_then(|one| Stacked::component(one, s.plan.tables()))
            else {
                return Err(Status::UnknownInstance);
            };
            let Ok((machine_path, comp, object, row)) =
                platform_control_at(&s.plan, &s.device.alive.view, root_comp, instance, path, machine_field)
            else {
                return Err(Status::NotAnIsland);
            };
            let control_kind = row.control_kind;
            // Non-input controls are active only on the top mounted presentation;
            // `input` fields on a still-shown covered presentation remain accepted
            // so blur-committed IME marked text lands when a row/sheet arrives over it.
            if control_kind != primer_plan::IslandRow::CONTROL_INPUT {
                let view_on_top = s
                    .device
                    .alive
                    .view
                    .instances
                    .iter()
                    .find(|one| one.instance == instance)
                    .is_some_and(|one| one.place.on_top);
                if !s.on_top(instance) || !view_on_top {
                    return Err(Status::NotAnIsland);
                }
            }
            match (control_kind, control) {
                (primer_plan::IslandRow::CONTROL_INPUT, Control::Change(text)) => {
                    if !s.fields.holds(instance, &machine_path, object) {
                        return Err(Status::NotAnIsland);
                    }
                    s.heard_field(presentation.instance, field, words::CHANGE, path, Some(text), Moment(now)).map(|_| ())
                }
                (primer_plan::IslandRow::CONTROL_INPUT, Control::Submit) => {
                    if !s.fields.holds(instance, &machine_path, object) {
                        return Err(Status::NotAnIsland);
                    }
                    s.heard_field(presentation.instance, field, words::SUBMIT, path, None, Moment(now)).map(|_| ())
                }
                (primer_plan::IslandRow::CONTROL_BUTTON, Control::Press) => {
                    if let Some(state) = live_control_state(&s.plan, &s.device.alive.view, root_comp, instance, &machine_path, object)
                        && state.disabled
                    {
                        return Ok(());
                    }
                    let Some(handler) = find_handler(s.plan.tables(), comp, object, TAP_EVENT) else {
                        return Ok(());
                    };
                    let kind = EventKind::Scene { instance, path: machine_path, heard: Heard::Handler(handler), values: Vec::new() };
                    s.scene_report(kind, None, Moment(now))
                }
                (primer_plan::IslandRow::CONTROL_TOGGLE, Control::Toggle(new_val)) => {
                    if let Some(state) = live_control_state(&s.plan, &s.device.alive.view, root_comp, instance, &machine_path, object)
                        && state.disabled
                    {
                        return Ok(());
                    }
                    let Some(handler) = find_handler(s.plan.tables(), comp, object, words::CHANGE) else {
                        return Ok(());
                    };
                    let kind = EventKind::Scene { instance, path: machine_path, heard: Heard::Handler(handler), values: vec![Value::Bool(new_val)] };
                    s.scene_report(kind, None, Moment(now))
                }
                (primer_plan::IslandRow::CONTROL_SLIDER, Control::Slide(raw)) => {
                    if !raw.is_finite() {
                        return Err(Status::ControlDoesNotFit);
                    }
                    let Some(state) = live_control_state(&s.plan, &s.device.alive.view, root_comp, instance, &machine_path, object) else {
                        return Err(Status::NotAnIsland);
                    };
                    if state.disabled {
                        return Ok(());
                    }
                    let snapped = plan_field::snap_slider(raw, state.slider_min, state.slider_max, state.slider_step);
                    let Some(num) = Number::new(snapped) else {
                        return Err(Status::ControlDoesNotFit);
                    };
                    let Some(handler) = find_handler(s.plan.tables(), comp, object, words::CHANGE) else {
                        return Ok(());
                    };
                    let kind = EventKind::Scene { instance, path: machine_path, heard: Heard::Handler(handler), values: vec![Value::Number(num)] };
                    s.scene_report(kind, None, Moment(now))
                }
                (primer_plan::IslandRow::CONTROL_SELECT, Control::Select(val)) => {
                    let Some(state) = live_control_state(&s.plan, &s.device.alive.view, root_comp, instance, &machine_path, object) else {
                        return Err(Status::NotAnIsland);
                    };
                    if state.disabled || !state.options.iter().any(|opt| opt.value == val && !opt.disabled) {
                        return Ok(());
                    }
                    let Some(handler) = find_handler(s.plan.tables(), comp, object, words::CHANGE) else {
                        return Ok(());
                    };
                    let kind = EventKind::Scene { instance, path: machine_path, heard: Heard::Handler(handler), values: vec![Value::text(val.to_owned())] };
                    s.scene_report(kind, None, Moment(now))
                }
                _ => Err(Status::ControlDoesNotFit),
            }
        })
        .0
    }

    /// One committed swipe from the engine's `DragSource` on the native page
    /// whose bottom entry is `page`, targeting `target` (loaded local id or
    /// command-created object id) along `path` in `direction`, at `now`. Routes
    /// through the same path and handler lookup as [`Reported::swipe`] in
    /// [`Session::round`]: the first segment on the page's list names the row
    /// instance (or `page.instance` when the path has no page-list segment), a
    /// row leaving or removed in the page's last step is passed over with
    /// `Ok(())`, an unarmed direction or stale created id is passed over with
    /// `Ok(())`, and any scene writes the swipe's action produces are held for
    /// the page's next round.
    pub fn scene_swipe(self, page: Presentation, target: SwipeTarget, direction: SwipeDirection, path: &[Segment], now: i64) -> Result<(), Status> {
        self.run(|s| {
            if page.journey == s.journey && s.leaving.contains_key(&page.instance) {
                return Ok(());
            }
            if !s.current(page) {
                return Err(Status::UnknownInstance);
            }
            if !path.is_empty() {
                s.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
            for instance in s.surface_active_rows(page.instance) {
                if matches!(s.heard_swipe(instance.0, target, direction, path, Moment(now))?, Came::Stepped) {
                    break;
                }
            }
            Ok(())
        })
        .0
    }

    /// One slider drag reported by the engine (`normalized` in `0.0..=1.0`) on
    /// `page`, targeting `target` along `path` at `now`.
    pub fn scene_slide(self, page: Presentation, target: PressTarget, path: &[Segment], normalized: f64, now: i64) -> Result<(), Status> {
        self.run(|s| {
            if !normalized.is_finite() {
                return Err(Status::ControlDoesNotFit);
            }
            if page.journey == s.journey && s.leaving.contains_key(&page.instance) {
                return Ok(());
            }
            if !s.current(page) {
                return Err(Status::UnknownInstance);
            }
            if !path.is_empty() {
                s.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
            for instance in s.surface_active_rows(page.instance) {
                if matches!(s.heard_slide(instance.0, target, path, normalized, Moment(now))?, Came::Stepped) {
                    break;
                }
            }
            Ok(())
        })
        .0
    }

    pub fn scene_press(self, page: Presentation, target: PressTarget, path: &[Segment], now: i64) -> Result<(), Status> {
        self.run(|s| {
            if page.journey == s.journey && s.leaving.contains_key(&page.instance) {
                return Ok(());
            }
            if !s.current(page) {
                return Err(Status::UnknownInstance);
            }
            if !path.is_empty() {
                s.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
            for instance in s.surface_active_rows(page.instance) {
                if matches!(s.heard_press(instance.0, target, path, Moment(now))?, Came::Stepped) {
                    break;
                }
            }
            Ok(())
        })
        .0
    }

    /// One wheel (scroll delta) input delivered to the native page whose
    /// bottom entry is `page`, targeting `target` along `path` with scroll
    /// delta `(delta_x, delta_y)` at `now` (Goal 2 Ask A9).
    ///
    /// On empty command-built surfaces, resolves `target` (or its nearest
    /// enclosing live `scroll` container) to a `ScrollConstraint`, respects its
    /// scroll axis, updates the tracked scroll offset, queues `Write::SetId`
    /// writes for the page's next round (translated through `IdRemap`), and
    /// dispatches any `"wheel"` handler if declared. Returns `Ok(true)` if the
    /// wheel scrolled a container or stepped a handler, `Ok(false)` otherwise.
    pub fn scene_wheel(
        self,
        page: Presentation,
        target: SceneTarget,
        delta_x: f32,
        delta_y: f32,
        path: &[Segment],
        now: i64,
    ) -> Result<bool, Status> {
        self.run(|s| crate::input::deliver_scene_wheel(s, page, target, delta_x, delta_y, path, now))
            .0
    }

    /// One hover (pointer over without press, or `None` when the pointer leaves
    /// the page) delivered to the native page whose bottom entry is `page`,
    /// along `path` at `now` (Goal 2 Ask A9).
    ///
    /// Tracks the hovered target per page ([`Session::hovered`]), translates
    /// created IDs through `IdRemap`, and dispatches any `"hoverleave"` /
    /// `"pointerleave"` / `"hoverenter"` / `"pointerenter"` / `"hover"`
    /// handlers if declared. Returns `Ok(true)` if hover state changed or a
    /// hover handler stepped, `Ok(false)` otherwise.
    pub fn scene_hover(
        self,
        page: Presentation,
        target: Option<PressTarget>,
        path: &[Segment],
        now: i64,
    ) -> Result<bool, Status> {
        self.run(|s| crate::input::deliver_scene_hover(s, page, target, path, now))
            .0
    }

    /// One tap reported on peer `display` targeting `target` on `page` at `now`,
    /// resolved against `display`'s view and delivered into the single shared
    /// session (Goal 2 Ask A3a).
    pub fn peer_scene_press(
        self,
        display: crate::peer::DisplayId,
        page: Presentation,
        target: PressTarget,
        path: &[Segment],
        now: i64,
    ) -> Result<(), Status> {
        self.run(|s| crate::peer::deliver_peer_press(s, display, page, target, path, now))
            .0
    }

    /// One slider drag reported on peer `display` (`normalized` in `0.0..=1.0`)
    /// targeting `target` on `page` at `now`, resolved against `display`'s view
    /// and delivered into the single shared session.
    pub fn peer_scene_slide(
        self,
        display: crate::peer::DisplayId,
        page: Presentation,
        target: PressTarget,
        path: &[Segment],
        normalized: f64,
        now: i64,
    ) -> Result<(), Status> {
        self.run(|s| crate::peer::deliver_peer_slide(s, display, page, target, path, normalized, now))
            .0
    }

    /// One committed swipe reported on peer `display` targeting `target` on
    /// `page` in `direction` at `now`, delivered into the single shared session.
    pub fn peer_scene_swipe(
        self,
        display: crate::peer::DisplayId,
        page: Presentation,
        target: SwipeTarget,
        direction: SwipeDirection,
        path: &[Segment],
        now: i64,
    ) -> Result<(), Status> {
        self.run(|s| crate::peer::deliver_peer_swipe(s, display, page, target, direction, path, now))
            .0
    }

    /// One field edit or Return reported by the engine on peer `display` on
    /// `page`, delivered into the single shared session.
    pub fn peer_scene_field_press(
        self,
        display: crate::peer::DisplayId,
        page: Presentation,
        field: SceneTarget,
        control: Control<'_>,
        path: &[Segment],
        now: i64,
    ) -> Result<(), Status> {
        self.run(|s| crate::peer::deliver_peer_field(s, display, page, field, control, path, now))
            .0
    }

    /// One outbound script event emitted by a `<scene3d>` on peer `display` on
    /// `page`, delivered into the single shared session.
    pub fn peer_scene_script_event(
        self,
        display: crate::peer::DisplayId,
        page: Presentation,
        target: SceneTarget,
        event: &str,
        payload: Option<Value>,
        now: i64,
    ) -> Result<(), Status> {
        self.run(|s| crate::peer::deliver_peer_script_event(s, display, page, target, event, payload, now))
            .0
    }

    /// One platform text-field edit or Return over an island on peer `display`,
    /// delivered into the single shared session.
    pub fn peer_control(
        self,
        display: crate::peer::DisplayId,
        presentation: Presentation,
        path: &[Segment],
        field: SceneTarget,
        control: Control<'_>,
        now: i64,
    ) -> Result<(), Status> {
        self.run(|s| crate::peer::deliver_peer_control(s, display, presentation, path, field, control, now))
            .0
    }

    /// One wheel (scroll delta) delivered to peer `display` on `page`.
    pub fn peer_scene_wheel(
        self,
        display: crate::peer::DisplayId,
        page: Presentation,
        target: SceneTarget,
        delta_x: f32,
        delta_y: f32,
        path: &[Segment],
        now: i64,
    ) -> Result<bool, Status> {
        self.run(|s| crate::peer::deliver_peer_wheel(s, display, page, target, delta_x, delta_y, path, now))
            .0
    }

    /// One hover (pointer over without press, or `None` on exit) delivered to
    /// peer `display` on `page`.
    pub fn peer_scene_hover(
        self,
        display: crate::peer::DisplayId,
        page: Presentation,
        target: Option<PressTarget>,
        path: &[Segment],
        now: i64,
    ) -> Result<bool, Status> {
        self.run(|s| crate::peer::deliver_peer_hover(s, display, page, target, path, now))
            .0
    }

    /// One field edit or Return reported by the engine on a pressable
    /// `TextInput` (`PressKind::Change` or `PressKind::Submit`) on the native
    /// page whose bottom entry is `page`, targeting `field` (loaded local id
    /// or command-created id) along `path`, at `now`.
    pub fn scene_field_press(self, page: Presentation, field: SceneTarget, control: Control<'_>, path: &[Segment], now: i64) -> Result<(), Status> {
        self.run(|s| {
            if page.journey == s.journey && s.leaving.contains_key(&page.instance) {
                return Ok(());
            }
            if !s.current(page) {
                return Err(Status::UnknownInstance);
            }
            if !path.is_empty() {
                s.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
            let (event, text) = match control {
                Control::Change(text) => (words::CHANGE, Some(text)),
                Control::Submit => (words::SUBMIT, None),
                _ => return Err(Status::ControlDoesNotFit),
            };
            for instance in s.surface_active_rows(page.instance) {
                if matches!(s.heard_field(instance.0, field, event, path, text, Moment(now))?, Came::Stepped) {
                    break;
                }
            }
            Ok(())
        })
        .0
    }

    /// One playback event (`ended`, `pause`, `playing`, `timeupdate`, or
    /// `durationchange`) reported by a host for a `Video` occurrence on the
    /// native page whose bottom entry is `page`, targeting `video` (loaded
    /// local id or command-created id) along `path`, at `now`. Unarmed events
    /// and stale targets are passed over with `Ok(())`; `timeupdate` is
    /// throttled to ~4 Hz ([`VIDEO_TIMEUPDATE_MIN_INTERVAL_MS`]).
    pub fn scene_video_event(self, page: Presentation, video: SceneTarget, event: VideoEvent, path: &[Segment], now: i64) -> Result<(), Status> {
        self.run(|s| {
            if page.journey == s.journey && s.leaving.contains_key(&page.instance) {
                return Ok(());
            }
            if !s.current(page) {
                return Err(Status::UnknownInstance);
            }
            if !path.is_empty() {
                s.fail(FaultCode::EngineFailed);
                return Err(Status::Faulted);
            }
            for instance in s.surface_active_rows(page.instance) {
                if matches!(s.heard_video(instance.0, video, event, path, Moment(now))?, Came::Stepped) {
                    break;
                }
            }
            Ok(())
        })
        .0
    }

    /// One outbound script event emitted by a command-created `<scene3d>` on
    /// the native page whose bottom entry is `page`, targeting `target` at
    /// `now`. Unarmed events and stale targets are passed over with `Ok(())`.
    pub fn scene_script_event(
        self,
        page: Presentation,
        target: SceneTarget,
        event: &str,
        payload: Option<Value>,
        now: i64,
    ) -> Result<(), Status> {
        self.run(|s| {
            if page.journey == s.journey && s.leaving.contains_key(&page.instance) {
                return Ok(());
            }
            if !s.current(page) {
                return Err(Status::UnknownInstance);
            }
            if !s.is_empty_surface() {
                return Ok(());
            }
            for instance in s.surface_active_rows(page.instance) {
                if matches!(
                    s.heard_script_event(instance.0, target, event, payload.clone(), Moment(now))?,
                    Came::Stepped
                ) {
                    break;
                }
            }
            Ok(())
        })
        .0
    }

    /// The host cannot go on with the open record, for its own reason
    /// `fault`: the one fault path, ended in the fault's code. Nothing is
    /// stepped. `Status::NoRecord`, changing nothing, when no record is
    /// open.
    pub fn host_fault(self, fault: HostFault) -> Result<(), Status> {
        self.run(|s| {
            if !s.record_open() {
                return Err(Status::NoRecord);
            }
            s.fail(fault.code());
            Ok(())
        })
        .0
    }

    /// The reply to the send `call` into a mutation, or to the ask `call`
    /// a read made of its source, which must be out. Also accepts a reply
    /// (such as `offline`) for a server send restored from disk after a kill,
    /// forgetting it from disk.
    pub fn reply(self, call: CallId, given: Given<'_>, now: i64) -> Result<(), Status> {
        self.run(|s| {
            let t = s.plan.tables();
            if let Some(record) = s.device.alive.copy.as_ref() {
                // The type the answer arrives as: the mutation's for a send,
                // the read's (`Tables::read_answer`) for an ask, and whether the
                // read states it itself.
                let sent = record.mutations().iter().enumerate().find_map(|(m, held)| {
                    held.out.iter().any(|out| out.id == call).then(|| t.mutations.get(m).map(|row| (row.ty, false))).flatten()
                });
                let asked = || {
                    let read = primer_plan::ReadId(u32::try_from(record.reads().iter().position(|held| held.out == Some(call))?).ok()?);
                    Some((t.read_answer(read)?, t.read(read)?.answer.is_some()))
                };
                if let Some((answer, stated)) = sent.or_else(asked) {
                    let reply = match given {
                        Given::Failure { code, reason, message } => Reply::Failure(Failure {
                            code,
                            reason: reason.to_owned(),
                            message: message.to_owned(),
                        }),
                        Given::Fields(given) => {
                            let types = t.answer_parts(answer).ok_or(Status::UnknownCall)?.types();
                            let values = if types.len() == given.len() {
                                types.iter().zip(given).map(|(ty, given)| value_of(t, *ty, given)).collect::<Result<Vec<_>, _>>()
                            } else {
                                Err(Status::ReplyDoesNotFit)
                            };
                            match values {
                                Ok(values) => Reply::Value(values),
                                // An answer a read that states its own type cannot
                                // hold as that type is the read's failure with the
                                // code `shape`: the one answering cannot know it.
                                // What the read holds after it is the machine's to
                                // say, as for a misfit it judges itself.
                                Err(Status::ReplyDoesNotFit) if stated => Reply::Failure(Failure::shape()),
                                Err(status) => return Err(status),
                            }
                        }
                    };
                    s.deliver(EventKind::Reply { call, reply }, Moment(now))?;
                    if !s.has_out(call) {
                        s.device.disk.call_arrivals.retain(|one| one.call != call);
                        s.device.alive.read_arrivals.retain(|one| one.call != call);
                    }
                    return Ok(());
                }
            }
            if s.device.alive.copy.is_none() && s.device.disk.call_arrivals.is_empty() {
                return Err(Status::NoRecord);
            }
            if s.device.alive.sent.contains(&call) {
                return Err(Status::UnknownCall);
            }
            let Some(index) = s.device.disk.call_arrivals.iter().position(|one| one.call == call) else {
                return Err(Status::UnknownCall);
            };
            if let Given::Fields(given) = given {
                let send = s.device.disk.call_arrivals.get(index).ok_or(Status::UnknownCall)?.send;
                let answer = t
                    .externs
                    .get(send.index())
                    .and_then(|row| row.answer)
                    .or_else(|| {
                        t.reads
                            .iter()
                            .enumerate()
                            .find(|(_, r)| r.source == send)
                            .and_then(|(idx, _)| u32::try_from(idx).ok().and_then(|i| t.read_answer(primer_plan::ReadId(i))))
                    })
                    .ok_or(Status::UnknownCall)?;
                let types = t.answer_parts(answer).ok_or(Status::UnknownCall)?.types();
                if types.len() != given.len() {
                    return Err(Status::ReplyDoesNotFit);
                }
                for (ty, value) in types.iter().zip(given) {
                    value_of(t, *ty, value)?;
                }
            }
            s.device.disk.call_arrivals.remove(index);
            Ok(())
        })
        .0
    }

    /// The moment the record asked for has come: the `next HH:MM`
    /// resources answered again for it, then the wake
    /// ([`Session::wake_at`]). A wake for a moment the record did not ask
    /// for goes to it as it is, and the machine turns it away.
    pub fn wake(self, now: i64) -> Result<(), Status> {
        self.run(|s| {
            let Some(record) = s.device.alive.copy.as_ref() else {
                return Err(Status::NoRecord);
            };
            let now = Moment(now);
            if s.is_interactive_fenced() {
                let now = s.standalone_now(now);
                s.queued_external.push_back(QueuedExternalEvent { kind: EventKind::Wake, side: Side::Client, now });
                return Ok(());
            }
            if s.record_open() && record.wake() == Some(now) {
                return s.wake_at(now).map(|_| ());
            }
            s.deliver(EventKind::Wake, now)
        })
        .0
    }

    /// The moment a catch-up named handed back ([`CatchUp::next`]), after
    /// the host stepped its pages up to it: the session reads the record
    /// again, and wakes it at that moment if it still asks for it (the
    /// `next HH:MM` resources answered for it first, as for
    /// [`Delivery::wake`]), or passes the moment over if a step between ran
    /// what was due, the record ended, or its copy was let go. A moment
    /// passed over is no refusal.
    pub fn take(self, due: Due) -> Result<Taken, Status> {
        self.run(|s| s.take_due(due)).0
    }

    /// The person is in the app (`here`) or has left it, at `now`. The same
    /// as the host last said does nothing once the device holds it; a
    /// launch's first word does, so she has been here since then (the
    /// session holds her here until told otherwise, and a session just
    /// opened or restored has not learned it). Leaving gives an open record a
    /// `known` of `here` false at `now`. Coming back first catches up on the
    /// wakes the record asked for while she was away, each at its own
    /// moment ([`Session::catch_up`]), then gives it a `known` of `here`
    /// true at `now`. Each `known` carries the `next HH:MM` resources
    /// answered again for its moment. With no record open the session keeps
    /// what it was told, and the next start knows it.
    ///
    /// It is the app opening and closing on the device, in the order of a
    /// launch and a close (`LAUNCH`, `CLOSE`, in `nux-client-host`).
    /// Leaving, the app closes at `now` (`Device::closes`), the record
    /// steps her leaving, and then the device owes the word that it closed
    /// and when (`Outbox::owe_closed`). Coming back, the catch-up runs with
    /// the app still closed, then the app opens (`Device::opens`), the
    /// device owes the word that it is open and she is here, and the record
    /// steps her return. A host that has a connection asks whether the
    /// copy is current before it says she came back
    /// ([`Session::ask_if_current`]), and says what is unsaid after
    /// ([`Session::say`]).
    pub fn presence(self, here: bool, now: i64) -> Result<(), Status> {
        self.run(|s| {
            if s.world.here == here && s.device_holds(KnownFact::Here, here) {
                return Ok(());
            }
            if !here && (s.interactive_back.is_some() || s.native_interactive.is_some()) {
                s.presentation_force_settle_interactive()?;
            }
            let now = s.standalone_now(Moment(now));
            s.preflight_standalone_presence(here, now)?;
            if here && s.record_open() {
                s.caught_up_while_away(now)?;
            }
            s.with_standalone_server_rollback(|s| {
                s.world.here = here;
                s.now = now;
                if !here {
                    s.device.closes(now);
                    s.tell_fact(KnownFact::Here, false, now)?;
                    if !s.standalone {
                        s.device.disk.outbox.owe_closed(now);
                    }
                    return Ok(());
                }
                s.device.opens();
                if !s.standalone {
                    s.device.disk.outbox.owe(Said::Word { open: Some(true), here: Some(true), clear: None, closed: None }, false);
                }
                s.tell_fact(KnownFact::Here, true, now)
            })
        })
        .0
    }

    /// Whether anything else is in the way on the device (`clear` false
    /// while another Experience's page is showing), at `now`. The same as
    /// the host last said does nothing once the device holds it, as for
    /// [`Session::presence`]. An open record is given a `known`
    /// of `clear` at `now`, with the `next HH:MM` resources answered again
    /// for that moment. With no record open the session keeps the value,
    /// and the next start knows it. True until the host says otherwise.
    /// The device owes the server the app's word that says it.
    pub fn clear(self, clear: bool, now: i64) -> Result<(), Status> {
        self.run(|s| {
            if s.world.clear == clear && s.device_holds(KnownFact::Clear, clear) {
                return Ok(());
            }
            s.with_standalone_server_rollback(|s| {
                s.world.clear = clear;
                let now = Moment(now);
                s.now = now;
                // The app's word on itself carries it (`Said::Word`).
                if !s.standalone {
                    s.device.disk.outbox.owe(Said::Word { open: None, here: None, clear: Some(clear), closed: None }, false);
                }
                s.tell_fact(KnownFact::Clear, clear, now)
            })
        })
        .0
    }

    /// Whether the device has a connection, at `now`: the `device`
    /// resource's `onLine`, alongside the `prefersReducedMotion` last said
    /// through [`Delivery::environment`]. The same as the host last said does
    /// nothing. An open record of a plan that reads `device` is given a
    /// `known` of it at `now`, with the `next HH:MM` resources answered again
    /// for that moment. With no record open the session keeps the value, and
    /// the next start knows it. Until the host says, a record holds `device`
    /// as the plan starts it.
    pub fn online(self, online: bool, now: i64) -> Result<(), Status> {
        self.run(|s| {
            if s.world.online == Some(online) {
                return Ok(());
            }
            s.with_standalone_server_rollback(|s| {
                s.world.online = Some(online);
                let now = Moment(now);
                s.now = now;
                let Some(item) = s.world.device(&s.plan, now) else {
                    return Ok(());
                };
                s.tell(vec![item], now)
            })
        })
        .0
    }

    /// Sets a host-supplied `resource client` named `name` to scalar `value` at
    /// `now` (pre-start or reactively while a record is open). Refuses
    /// runtime-owned `"device"` and `next HH:MM` resources, non-client /
    /// non-host-set resources, and type mismatches with
    /// [`Status::ResourceDoesNotFit`], and unknown names with
    /// [`Status::UnknownResource`].
    pub fn set_resource(self, name: &str, value: SlotValue<'_>, now: i64) -> Result<(), Status> {
        self.set_resource_decoded(
            name,
            |t, ty| {
                let plain = match value {
                    SlotValue::Bool(v) => Plain::Bool(v),
                    SlotValue::Number(v) => Plain::Number(Number::new(v)?),
                    SlotValue::Text(v) => Plain::Text(v.to_owned()),
                    SlotValue::Enum(v) => Plain::Case(v.to_owned()),
                    SlotValue::None => Plain::None,
                };
                t.taken_as(ty, &plain)
            },
            now,
        )
    }

    /// Sets a host-supplied `resource client` named `name` from a UTF-8 JSON
    /// payload at `now` (supporting all Primer types: scalars, enums,
    /// optionals, durations, moments, lists, shapes, and enum-keyed maps).
    /// Same validation and reactive semantics as [`Delivery::set_resource`].
    pub fn set_resource_json(self, name: &str, json: &str, now: i64) -> Result<(), Status> {
        self.set_resource_decoded(name, |t, ty| decode_resource_json(t, ty, json), now)
    }

    fn set_resource_decoded(
        self,
        name: &str,
        decode: impl FnOnce(&Tables, TypeId) -> Option<Value>,
        now: i64,
    ) -> Result<(), Status> {
        self.run(|s| {
            if name == DEVICE || time_of_day(name).is_some() {
                return Err(Status::ResourceDoesNotFit);
            }
            let t = s.plan.tables();
            let Some((at, row)) = t.resources.iter().enumerate().find(|(_, row)| t.string(row.name) == Some(name)) else {
                return Err(Status::UnknownResource);
            };
            if !is_host_settable_resource(t, row) {
                return Err(Status::ResourceDoesNotFit);
            }
            let val = decode(t, row.ty).ok_or(Status::ResourceDoesNotFit)?;
            if !val.measure().is_some_and(|m| m.admitted_inside_some()) || !t.fits(&val, row.ty) {
                return Err(Status::ResourceDoesNotFit);
            }
            let resource = ResourceId(u32::try_from(at).map_err(|_| Status::ResourceDoesNotFit)?);
            let record_matches = match s.device.alive.copy.as_ref().filter(|_| s.record_open()) {
                Some(rec) => rec.known().resources.get(at).is_some_and(|held| held.state == ResourceState::Ready(val.clone())),
                None => true,
            };
            if s.world.host_resources.get(name) == Some(&val) && record_matches {
                return Ok(());
            }
            // Validate prospective aggregate `MAX_KNOWN_SIZE` budget on both
            // world/device knowledge and any open record before mutating state
            // so `set_resource*` fails atomically with `ResourceDoesNotFit`
            // rather than causing a later `Declined(Known)` or silently
            // dropped live update.
            let check_now = s
                .device
                .alive
                .copy
                .as_ref()
                .filter(|_| s.record_open())
                .and_then(|rec| rec.now())
                .map_or_else(|| s.standalone_now(Moment(now)), |last| Moment(now.max(last.0)));
            let prospective_item = KnownItem::Resource {
                resource,
                state: ResourceState::Ready(val.clone()),
                changed: check_now,
            };
            if let Some(mut world_known) = s.world.known(&s.plan, check_now) {
                world_known.learn(prospective_item.clone());
                if !Session::known_fits_within_limit(t, &world_known) {
                    return Err(Status::ResourceDoesNotFit);
                }
            }
            let mut device_known = s.device.known().clone();
            device_known.learn(prospective_item.clone());
            if !Session::known_fits_within_limit(t, &device_known) {
                return Err(Status::ResourceDoesNotFit);
            }
            if let Some(rec) = s.device.alive.copy.as_ref().filter(|_| s.record_open()) {
                let mut rec_known = rec.known().clone();
                rec_known.learn(prospective_item);
                if !Session::known_fits_within_limit(t, &rec_known) {
                    return Err(Status::ResourceDoesNotFit);
                }
            }
            let prev = s.world.host_resources.get(name).cloned();
            let result = s.with_standalone_server_rollback(|s| {
                s.world.host_resources.insert(name.to_owned(), val.clone());
                let now = check_now;
                s.now = now;
                let item = KnownItem::Resource {
                    resource,
                    state: ResourceState::Ready(val),
                    changed: now,
                };
                s.tell(vec![item], now)
            });
            if result == Err(Status::ServerUnavailable) {
                match prev {
                    Some(old) => {
                        s.world.host_resources.insert(name.to_owned(), old);
                    }
                    None => {
                        s.world.host_resources.remove(name);
                    }
                }
            }
            result
        })
        .0
    }

    /// The person's clock is now `clock`, at `now`: the one the host hands
    /// in before the first start, and again when her time zone changes.
    /// An open record is given each `next HH:MM` resource worked out again
    /// on the new clock at `now`, in one `known`, if any changed: 18:00 is
    /// the clock she is looking at. With no record open the session keeps
    /// the clock, and the next start reads it.
    pub fn clock(self, clock: Box<dyn Clock>, now: i64) -> Result<(), Status> {
        self.run(|s| {
            let guard = s.standalone && s.has_server_externs();
            let prev_clock = if guard {
                s.world.clock.replace(clock)
            } else {
                s.world.clock = Some(clock);
                None
            };
            let result = s.with_standalone_server_rollback(|s| {
                let now = Moment(now);
                s.now = now;
                s.tell(Vec::new(), now)
            });
            if guard && result == Err(Status::ServerUnavailable) {
                s.world.clock = prev_clock;
            }
            result
        })
        .0
    }

    /// The presented instance `instance` is now shown in `place`, at `now`:
    /// delivered to the record as a `place` event, through the one delivery
    /// path, as a close is, so the step writes only what reads a field that
    /// changed under that instance, held for its driver. A place that
    /// changes the size available to it sizes its row of the page to it,
    /// held after the step's writes ([`sized`]), and so does every row
    /// drawn inside its native page. Turned away as a close is: no record
    /// yet, or an instance the record does not present (one already closed,
    /// or any once the record has ended); and [`Status::InScene`] for a row
    /// drawn inside the page beneath it, which takes its page's size. The
    /// host tells the insets and the size; whether the instance is the top
    /// of its page is the session's, and it says so in the place it
    /// delivers ([`Session::on_top`]).
    pub fn place(self, instance: u64, place: Place, now: i64) -> Result<(), Status> {
        self.run(|s| {
            let record = s.device.alive.copy.as_ref().ok_or(Status::NoRecord)?;
            if !record.stack().iter().any(|p| p.instance.0 == instance) {
                return Err(Status::UnknownInstance);
            }
            let instance = Instance(instance);
            if s.in_scene(instance) {
                return Err(Status::InScene);
            }
            let place = Place { on_top: s.on_top(instance), ..place };
            s.deliver(EventKind::Place { instance, place }, Moment(now))
        })
        .0
    }

    /// The host says the step the row `presentation` plays began, at
    /// `now`: its `nux_player_step_begin_between` accepted it. Each living
    /// instance the step carries is carried in the view too
    /// ([`Session::begun`]).
    pub fn row_begun(self, presentation: Presentation, now: i64) -> Result<(), Status> {
        self.run(|s| s.begun(presentation, Moment(now))).0
    }

    /// The client's environment is now `environment`, at `now`. A record
    /// that is open takes it as an `environment` event, through the one
    /// delivery path, as it takes a close or a wake: the step writes only
    /// what reads a field that changed, and its writes are held for the
    /// drivers. With no record open (before the first start, or once one
    /// has ended), which the machine would turn away, the view the session
    /// holds takes it, so the next start's opening step is drawn in it.
    ///
    /// When `environment.reduce_motion` changed, the session keeps it in
    /// the world too, and once the connection has been said
    /// ([`Delivery::online`]), updates the `device` resource through the
    /// same `known` path after delivering the `environment` event.
    pub fn environment(self, environment: Environment, now: i64) -> Result<(), Status> {
        self.run(|s| {
            let reduce_motion = environment.reduce_motion;
            let platform = environment.platform.clone();
            let supports_haptics = environment.supports_haptics;
            let changed = s.world.reduce_motion != reduce_motion
                || s.world.platform != platform
                || s.world.supports_haptics != supports_haptics;
            let now = s.standalone_now(Moment(now));
            s.preflight_standalone_environment(&environment, changed, now)?;
            if s.record_open() {
                s.deliver(EventKind::Environment { environment }, now)?;
            } else {
                s.now = now;
                s.device.alive.view.environment = environment;
            }
            let prev_world = (s.standalone && s.has_server_externs() && changed)
                .then(|| (s.world.reduce_motion, s.world.platform.clone(), s.world.supports_haptics));
            let result = s.with_standalone_server_rollback(|s| {
                s.world.reduce_motion = reduce_motion;
                s.world.platform = platform;
                s.world.supports_haptics = supports_haptics;
                if changed
                    && let Some(item) = s.world.device(&s.plan, now)
                {
                    s.tell(vec![item], now)?;
                }
                Ok(())
            });
            if result == Err(Status::ServerUnavailable)
                && let Some((prev_rm, prev_plat, prev_haptics)) = prev_world
            {
                s.world.reduce_motion = prev_rm;
                s.world.platform = prev_plat;
                s.world.supports_haptics = prev_haptics;
            }
            result
        })
        .0
    }
}

/// Why a session did not take what a device kept on disk
/// ([`Session::restore`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Restore {
    /// The device holds something already (a copy, a Journey started, or
    /// something to say), which the bytes would replace: a host restores a
    /// session it has just opened, before anything else.
    NotNew,
    /// The bytes are not what a device of this plan keeps
    /// (`OnDisk::load`, in `nux-client-host`).
    Disk(DiskError),
    /// A cloud-synced snapshot containing server replication state (`outbox`,
    /// `call_arrivals`, `heard_of`, or `told`) cannot be restored into a
    /// standalone session.
    CloudSnapshotInStandalone,
    /// A standalone snapshot's persisted `given` checkpoint failed to load or
    /// disagreed with the saved open entry counts.
    InvalidStandaloneCheckpoint,
}

impl core::fmt::Display for Restore {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Restore::NotNew => write!(f, "the session holds something already"),
            Restore::Disk(error) => write!(f, "the bytes kept on disk were refused: {error}"),
            Restore::CloudSnapshotInStandalone => {
                write!(f, "a cloud-synced disk snapshot cannot be restored into a standalone session")
            }
            Restore::InvalidStandaloneCheckpoint => {
                write!(f, "the standalone checkpoint on disk is unloadable or inconsistent with saved counts")
            }
        }
    }
}

impl std::error::Error for Restore {}

/// Current prop and own-slot values of a live drawn component instance
/// (`UNIV-8251`).
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnComponentValues<'a> {
    pub component: ComponentId,
    pub props: &'a [Value],
    pub own: &'a [Value],
}

/// One live drawn `for` row under a presented instance, with its enclosing
/// nested parent (`None` for the presented root), nested instance index,
/// region, row component, 0-based drawn order within `(parent, region)`, and
/// evaluated `key=` value (`plans/nux-element-identity-plan.md`, section 5.5).
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnForRow<'a> {
    pub parent: Option<u32>,
    pub nested_index: u32,
    pub region: RegionId,
    pub component: ComponentId,
    pub row_index: u32,
    pub key: &'a Value,
}

/// What the server answered about a send by its name, as the session took
/// it ([`Delivery::asked`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskedAbout {
    /// It settled: its kept reply was delivered to the copy.
    Replied,
    /// It is still out: nothing was delivered, and the copy waits for it.
    Waits,
    /// It never arrived, or the device asked before it did: nothing was
    /// delivered, and the host replies to it as to a call made with no
    /// connection, with the failure `offline` ([`Delivery::reply`]).
    Offline,
}

/// The device and the server (`nux-client-host`, `nux-conversation`): what
/// the device keeps on disk, what it has to say and asks, and the server's
/// answers. The host carries the bytes; the session holds the rules.
impl Session {
    /// The client's environment as the session last took it.
    pub fn environment(&self) -> Environment {
        self.device.alive.view.environment.clone()
    }

    /// Client-side `ReadId`s that `entry` waits on before evaluating its
    /// `if` guard and entry action (`EntryRow.wait_reads`).
    pub fn entry_client_reads(&self, entry: EntryId) -> Vec<ReadId> {
        self.plan.entry_client_reads(entry)
    }

    /// The device the session runs on: its copy, what it has still to say,
    /// and everything else it holds.
    pub fn device(&self) -> &Device {
        &self.device
    }

    /// Resolves the [`ComponentId`] drawn by `nested[index]`, handling
    /// component uses, `for` rows, and forwarded `<children>` slot fills.
    fn nested_component(&self, nested: &[Nested], index: usize) -> Option<ComponentId> {
        let t = self.plan.tables();
        let node = nested.get(index)?;
        let region = t.regions.get(node.step.region.index())?;
        if region.kind == RegionKind::Children {
            // Walk up enclosing parents to locate the slot-providing arm
            // matching this `<children>` fill (supporting forwarded slots).
            let mut depth: usize = 0;
            let mut cur = node.parent;
            for _ in 0..=32 {
                let parent_idx = usize::try_from(cur?).ok()?;
                let parent = nested.get(parent_idx)?;
                let parent_region = t.regions.get(parent.step.region.index())?;
                if parent_region.kind == RegionKind::Children {
                    depth = depth.saturating_add(1);
                    cur = parent.parent;
                    continue;
                }
                let arm_pos = match parent.step.key {
                    Key::Arm(arm) => arm,
                    Key::Row(_) => 0,
                };
                let arm_id = t.arm_at(parent.step.region, arm_pos)?;
                if let Some(fill) = t.arms.get(arm_id.index()).and_then(|row| row.slot) {
                    if depth == 0 {
                        return Some(fill.component);
                    }
                    depth = depth.saturating_sub(1);
                }
                cur = parent.parent;
            }
            return None;
        }
        let arm_pos = match node.step.key {
            Key::Arm(arm) => arm,
            Key::Row(_) => 0,
        };
        let arm_id = t.arm_at(node.step.region, arm_pos)?;
        match t.arms.get(arm_id.index())?.shows {
            Shows::Component { component, .. } => Some(component),
            Shows::Object(_) => None,
        }
    }

    /// Current prop and own-slot values of the live presented instance
    /// `presentation` (`UNIV-8251`).
    pub fn presentation_values(&self, presentation: Presentation) -> Option<DrawnComponentValues<'_>> {
        if !self.current(presentation) {
            return None;
        }
        let instance = Instance(presentation.instance);
        let stack = self.stack();
        let entry = stack.iter().find(|one| one.instance == instance)?;
        let component = entry.component(self.plan.tables())?;
        let view = self.device.alive.view.of(instance)?;
        let state = view.state.as_ref()?;
        Some(DrawnComponentValues {
            component,
            props: &state.props,
            own: &state.slots,
        })
    }

    /// Current prop and own-slot values of the nested instance at
    /// `nested_index` under `presentation` (`UNIV-8251`).
    pub fn nested_values(&self, presentation: Presentation, nested_index: usize) -> Option<DrawnComponentValues<'_>> {
        if !self.current(presentation) {
            return None;
        }
        let view = self.device.alive.view.of(Instance(presentation.instance))?;
        let node = view.nested.get(nested_index)?;
        let component = self.nested_component(&view.nested, nested_index)?;
        Some(DrawnComponentValues {
            component,
            props: &node.state.props,
            own: &node.state.slots,
        })
    }

    /// Current prop and own-slot values of the topmost live drawn instance of
    /// `component` in the active run: checking presented instances from the top
    /// of the stack down, then their nested instances in tree order (`UNIV-8251`).
    pub fn drawn_values(&self, component: ComponentId) -> Option<DrawnComponentValues<'_>> {
        let t = self.plan.tables();
        let stack = self.stack();
        for entry in stack.iter().rev() {
            if entry.component(t) == Some(component)
                && let Some(view) = self.device.alive.view.of(entry.instance)
                && let Some(state) = view.state.as_ref()
            {
                return Some(DrawnComponentValues {
                    component,
                    props: &state.props,
                    own: &state.slots,
                });
            }
        }
        for entry in stack.iter().rev() {
            let Some(view) = self.device.alive.view.of(entry.instance) else {
                continue;
            };
            for (idx, node) in view.nested.iter().enumerate() {
                if self.nested_component(&view.nested, idx) == Some(component) {
                    return Some(DrawnComponentValues {
                        component,
                        props: &node.state.props,
                        own: &node.state.slots,
                    });
                }
            }
        }
        None
    }

    /// Every live drawn `for` row under `presentation`, in drawn order, with
    /// its 0-based `row_index` within `(parent, region)` and its evaluated
    /// `key=` [`Value`] (`plans/nux-element-identity-plan.md`, section 5.5).
    pub fn drawn_for_rows(&self, presentation: Presentation) -> Vec<DrawnForRow<'_>> {
        if !self.current(presentation) {
            return Vec::new();
        }
        let Some(view) = self.device.alive.view.of(Instance(presentation.instance)) else {
            return Vec::new();
        };
        let mut counts: BTreeMap<(Option<u32>, RegionId), u32> = BTreeMap::new();
        let mut out = Vec::new();
        for (idx, node) in view.nested.iter().enumerate() {
            let Key::Row(key) = &node.step.key else {
                continue;
            };
            let Some(component) = self.nested_component(&view.nested, idx) else {
                continue;
            };
            let Ok(nested_index) = u32::try_from(idx) else {
                continue;
            };
            let counter = counts.entry((node.parent, node.step.region)).or_insert(0);
            let row_index = *counter;
            *counter = row_index.saturating_add(1);
            out.push(DrawnForRow {
                parent: node.parent,
                nested_index,
                region: node.step.region,
                component,
                row_index,
                key,
            });
        }
        out
    }

    /// The evaluated `key=` [`Value`] of the drawn `for` row at `nested_index`
    /// under `presentation`, or `None` if not a live `for` row.
    pub fn for_row_key(&self, presentation: Presentation, nested_index: usize) -> Option<&Value> {
        if !self.current(presentation) {
            return None;
        }
        let view = self.device.alive.view.of(Instance(presentation.instance))?;
        match &view.nested.get(nested_index)?.step.key {
            Key::Row(key) => Some(key),
            Key::Arm(_) => None,
        }
    }

    /// What outlives the app's process, as the bytes a host keeps where a
    /// kill does not reach them, written again after every call
    /// (`OnDisk::encode`): what the device has still to say and has said
    /// unanswered, its counts and task marks, what it knows, and what it
    /// last heard from the server and last did. Its copy is not among it.
    pub fn disk(&self) -> Result<Vec<u8>, DiskError> {
        self.device.disk.encode(&self.plan)
    }

    /// After a kill, the bytes the device kept ([`Session::disk`]), taken
    /// into a session just opened: what it had still to say and said
    /// unanswered, its counts and marks, what it knew, and what it last
    /// heard and did. The copy it was running is not kept: the phone has
    /// thrown it away. It says what it had not said ([`Session::say`]) and
    /// asks ([`Session::ask_if_current`]), and the server's record decides
    /// what happens next. What a launch's host says of her and of the
    /// device (`here`, `clear`, the connection, each next time) is this
    /// launch's, not the last one's: the device keeps what this launch's
    /// host has said already, and the words it owes for it, and holds the
    /// rest as the plan starts it until the host says it, so she has been
    /// here since this launch said so. [`Restore::NotNew`] when the device
    /// holds a copy, has started a Journey, has said anything, or has
    /// anything to say but this launch's words and next times.
    pub fn restore(&mut self, bytes: &[u8]) -> Result<(), Restore> {
        let outbox = &self.device.disk.outbox;
        let launch_only = outbox.unsaid().iter().all(|said| matches!(said, Said::Word { .. } | Said::Told(_)));
        if self.journey != 0
            || self.device.alive.copy.is_some()
            || !launch_only
            || !outbox.unanswered().is_empty()
            || !self.device.disk.call_arrivals.is_empty()
        {
            return Err(Restore::NotNew);
        }
        let kept = OnDisk::load(&self.plan, bytes).map_err(Restore::Disk)?;
        if self.standalone {
            if !kept.outbox.unsaid().is_empty()
                || !kept.outbox.unanswered().is_empty()
                || kept.outbox.numbered() != ItemNumber(0)
                || !kept.call_arrivals.is_empty()
                || kept.heard_of.is_some()
                || kept.told.is_some()
            {
                return Err(Restore::CloudSnapshotInStandalone);
            }
            let open_entries: Vec<usize> = kept
                .counts
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, row)| row.open.then_some(i))
                .collect();
            match kept.given.as_ref() {
                Some(saved) => {
                    let record = Record::load(&self.plan, saved.clone())
                        .map_err(|_| Restore::InvalidStandaloneCheckpoint)?;
                    if record.ended().is_some() {
                        if !open_entries.is_empty() {
                            return Err(Restore::InvalidStandaloneCheckpoint);
                        }
                    } else {
                        let Some(entry) = record.entry() else {
                            return Err(Restore::InvalidStandaloneCheckpoint);
                        };
                        if open_entries != [entry.index()] {
                            return Err(Restore::InvalidStandaloneCheckpoint);
                        }
                    }
                }
                None => {
                    if !open_entries.is_empty() {
                        return Err(Restore::InvalidStandaloneCheckpoint);
                    }
                }
            }
        }
        let launch = mem::replace(&mut self.device.disk, kept);
        keep_this_launch(self.plan.tables(), self.device.known_mut(), launch.known().clone());
        if !self.standalone {
            for said in launch.outbox.unsaid() {
                self.device.disk.outbox.owe(said.clone(), false);
            }
        }
        Ok(())
    }

    /// It says everything it has still to say, in order: each item takes
    /// the next number as it is said (`Outbox::number`), and is kept with
    /// it until the server's answer passes that number
    /// ([`Delivery::taken`]). The host posts each of [`Session::reports`].
    /// No-op on standalone sessions.
    pub fn say(&mut self) {
        if self.standalone {
            return;
        }
        while let Some(said) = self.device.disk.outbox.next_to_say() {
            self.device.disk.outbox.number(&said);
        }
    }

    /// It has reached the server: it owes first whether its app is open
    /// (`Device::asked`), ahead of everything it has still to say. From an
    /// open app that is hearing from her; a closed app's says it closed,
    /// and when. An open app's word also says whether she is here and
    /// whether anything is in the way, as the host has them: both true
    /// until the host says otherwise ([`Session::presence`],
    /// [`Session::clear`]), which a server that has not heard them holds
    /// false. No-op on standalone sessions.
    pub fn reached(&mut self) {
        if self.standalone {
            return;
        }
        let open = self.device.is_open();
        self.device.asked(open);
        if open {
            let word = Said::Word { open: None, here: Some(self.world.here), clear: Some(self.world.clear), closed: None };
            self.device.disk.outbox.owe(word, true);
        }
    }

    /// What it has said that the server's answer has not yet passed, each
    /// with its number, oldest first: the reports a host posts, again after
    /// a post that failed or a kill, since the server takes each number
    /// once.
    pub fn reports(&self) -> &[(ItemNumber, Said)] {
        self.device.disk.outbox.unanswered()
    }

    /// The report at `index` of [`Session::reports`], as the bytes the
    /// device and the server share (`bytes::encode_report`): none past the
    /// last.
    pub fn report(&self, index: usize) -> Option<Result<Vec<u8>, ConversationError>> {
        let (number, said) = self.reports().get(index)?;
        Some(conversation::encode_report(&self.plan, *number, said))
    }

    /// The report at `index` of [`Session::reports`] as a standalone `Said`
    /// payload (`bytes::encode_said`, kind 1) beside its item number and
    /// `Said` variant tag (`1..=8`), for `apps/nuxie-device` `POST /v1/sync`:
    /// none past the last.
    pub fn report_said(&self, index: usize) -> Option<Result<(ItemNumber, u32, Vec<u8>), ConversationError>> {
        let (number, said) = self.reports().get(index)?;
        let kind = said_kind_tag(said);
        Some(conversation::encode_said(&self.plan, said).map(|bytes| (*number, kind, bytes)))
    }

    /// The copy of the record this session currently holds (`CopyHeld`), or
    /// `None` when no live copy is held: for `POST /v1/sync`'s `have` list.
    pub fn held_copy(&self) -> Option<CopyHeld> {
        self.device.alive.copy.as_ref().map(CopyHeld::of)
    }

    /// The tracks this device queues as events of hers, read from what it
    /// has said unanswered and has still to say, in the order it made them
    /// (`Outbox::tracks`): each a `track` it told with no task behind it,
    /// under a name Nuxie does not keep. Read only: the report still carries
    /// every one, and reading changes nothing. The same after a restore,
    /// and as each is said; one leaves when the server's answer takes it.
    pub fn tracks(&self) -> Vec<Track> {
        self.device.disk.outbox.tracks(self.plan.tables())
    }

    /// How many tracks that is, counted without writing any track's
    /// properties (`Outbox::track_count`).
    pub fn track_count(&self) -> usize {
        self.device.disk.outbox.track_count(self.plan.tables())
    }

    /// Track `index` of those, oldest first; none past the last. Only this
    /// one's properties are written (`Outbox::track`).
    pub fn track(&self, index: usize) -> Option<Track> {
        self.device.disk.outbox.track(self.plan.tables(), index)
    }

    /// What it asks the server before it runs anything, as bytes
    /// (`bytes::encode_ask_if_current`): whether the copy it holds, or none,
    /// is current. None while a start it made is still unsaid
    /// (`Device::asks_first`): that copy was made here, and the server
    /// decides once it hears the start.
    pub fn ask_if_current(&self) -> Option<Vec<u8>> {
        if self.standalone {
            return None;
        }
        let held = self.device.alive.copy.as_ref().map(CopyHeld::of);
        self.device.asks_first().then(|| conversation::encode_ask_if_current(held.as_ref()))
    }

    fn apply_taken_through(&mut self, taken: ItemNumber) {
        let endings: Vec<(RecordId, u32)> = self
            .device
            .disk
            .outbox
            .unanswered()
            .iter()
            .filter(|(number, _)| *number <= taken)
            .filter_map(|(_, said)| match said {
                Said::Ending(copy) => Some((copy.id(), copy.generation())),
                _ => None,
            })
            .collect();
        self.device.disk.outbox.answered(nux_conversation::ItemTaken { taken });
        for (id, generation) in endings {
            if self.device.lets_go(LetGo::EndingHeard { id, generation }) {
                self.forget_journey();
            }
        }
    }

    /// Each server call this device made and still has pending (mutation sends
    /// on its live copy or restored from disk after a kill, plus live
    /// `source server` reads), oldest first: the calls it posts or asks the
    /// server about as its app opens or as it gets a connection with the app
    /// open.
    pub fn call_asks(&self) -> Vec<CallId> {
        self.device
            .disk
            .call_arrivals
            .iter()
            .map(|arrival| arrival.call)
            .filter(|id| !self.device.alive.sent.contains(id) || self.has_out(*id))
            .chain(
                self.device
                    .alive
                    .read_arrivals
                    .iter()
                    .map(|arrival| arrival.call)
                    .filter(|id| self.has_out(*id)),
            )
            .collect()
    }

    /// The send at `index` of [`Session::call_asks`] and the bytes that ask
    /// the server about it (`bytes::encode_ask_about_call`): none past the
    /// last.
    pub fn call_ask(&self, index: usize) -> Option<(CallId, Vec<u8>)> {
        let call = *self.call_asks().get(index)?;
        Some((call, conversation::encode_ask_about_call(&call)))
    }

    fn find_call_arrival(&self, call: CallId) -> Option<&CallArrival> {
        self.device
            .disk
            .call_arrivals
            .iter()
            .find(|one| one.call == call)
            .or_else(|| self.device.alive.read_arrivals.iter().find(|one| one.call == call))
    }

    /// The bytes that tell the server a send into a mutation or live
    /// `source server` read arrived (`bytes::encode_call_arrival`), for a
    /// server-placed call this device made and still has pending (on its live
    /// copy, or restored from disk after a kill), by its `call` id.
    /// [`Status::NoRecord`] with no copy and no pending call arrivals,
    /// [`Status::UnknownCall`] when no such server call is pending, and
    /// [`Status::BytesRefused`] if the arrival does not encode.
    pub fn call_arrival(&self, call: CallId) -> Result<Vec<u8>, Status> {
        if self.device.alive.copy.is_none()
            && self.device.disk.call_arrivals.is_empty()
            && self.device.alive.read_arrivals.is_empty()
        {
            return Err(Status::NoRecord);
        }
        let Some(arrival) = self.find_call_arrival(call) else {
            return Err(Status::UnknownCall);
        };
        if self.device.alive.sent.contains(&call) && !self.has_out(call) {
            return Err(Status::UnknownCall);
        }
        if let Some(ext) = self.out_ext(call)
            && ext != arrival.send
        {
            return Err(Status::UnknownCall);
        }
        conversation::encode_call_arrival(&self.plan, arrival).map_err(|_| Status::BytesRefused)
    }

    /// The extern's name and JSON arguments object for a pending server-placed
    /// send into a mutation or live `source server` read (`call`), matching
    /// `apps/nuxie-device` `POST /v1/call`'s `send` and `arguments` fields
    /// (`outbox::value_of`).
    pub fn call_arrival_json(&self, call: CallId) -> Result<(String, String), Status> {
        if self.device.alive.copy.is_none()
            && self.device.disk.call_arrivals.is_empty()
            && self.device.alive.read_arrivals.is_empty()
        {
            return Err(Status::NoRecord);
        }
        let Some(arrival) = self.find_call_arrival(call) else {
            return Err(Status::UnknownCall);
        };
        if self.device.alive.sent.contains(&call) && !self.has_out(call) {
            return Err(Status::UnknownCall);
        }
        if let Some(ext) = self.out_ext(call)
            && ext != arrival.send
        {
            return Err(Status::UnknownCall);
        }
        let t = self.plan.tables();
        let Some(row) = t.externs.get(arrival.send.index()) else {
            return Err(Status::BytesRefused);
        };
        let Some(send_name) = t.string(row.name) else {
            return Err(Status::BytesRefused);
        };
        let Some(parameters) = t.fields_of(row.params) else {
            return Err(Status::BytesRefused);
        };
        if parameters.len() != arrival.arguments.len() {
            return Err(Status::BytesRefused);
        }
        let mut json = String::new();
        json.push('{');
        for (at, (field, value)) in parameters.iter().zip(&arrival.arguments).enumerate() {
            if at > 0 {
                json.push(',');
            }
            let Some(name) = t.string(field.name) else {
                return Err(Status::BytesRefused);
            };
            write_json_str(&mut json, name);
            json.push(':');
            write_plan_value_json(&mut json, t, field.ty, value)?;
        }
        json.push('}');
        Ok((send_name.to_owned(), json))
    }

    /// Whether the copy has the send into a mutation or read ask `call` out.
    fn has_out(&self, call: CallId) -> bool {
        self.out_ext(call).is_some()
    }

    /// The extern of the send into a mutation or read ask `call` that the copy
    /// has out.
    fn out_ext(&self, call: CallId) -> Option<primer_plan::ExternId> {
        let copy = self.device.alive.copy.as_ref()?;
        let t = self.plan.tables();
        copy.mutations()
            .iter()
            .find_map(|held| held.out.iter().find(|out| out.id == call).map(|out| out.ext))
            .or_else(|| {
                copy.reads()
                    .iter()
                    .enumerate()
                    .find(|(_, held)| held.out == Some(call))
                    .and_then(|(idx, _)| t.reads.get(idx).map(|row| row.source))
            })
    }
}

impl Delivery<'_> {
    /// The server's answer to what the device said, as bytes
    /// (`bytes::decode_taken`): the last number it has taken from this
    /// device, so it forgets every report at or below it
    /// (`Outbox::answered`). An ending among them was heard: the device
    /// remembers that Client Experience as the one it last ended, and lets
    /// its copy of that record and generation go (`LetGo::EndingHeard`),
    /// whose record the server runs from here; nothing is presented then.
    /// [`Status::BytesRefused`] for bytes that are not that answer.
    pub fn taken(self, bytes: &[u8]) -> Result<(), Status> {
        self.run(|s| {
            if s.standalone {
                return Err(Status::ServerUnavailable);
            }
            let taken = conversation::decode_taken(bytes).map_err(|_| Status::BytesRefused)?;
            s.apply_taken_through(taken.taken);
            Ok(())
        })
        .0
    }

    /// Forgets every report at or below `taken` (`Outbox::answered`), letting
    /// go of any `Said::Ending` copy among them: the numeric equivalent of
    /// [`Delivery::taken`] for `apps/nuxie-device` `POST /v1/sync`.
    pub fn taken_through(self, taken: u64) -> Result<(), Status> {
        let taken = ItemNumber(taken);
        self.run(|s| {
            if s.standalone {
                return Err(Status::ServerUnavailable);
            }
            s.apply_taken_through(taken);
            Ok(())
        })
        .0
    }

    /// The server's answer to what the device asked before it ran
    /// anything ([`Session::ask_if_current`]), as bytes
    /// (`bytes::decode_answer`). First it keeps the latest record she has
    /// (`Device::hears_of`, the answer's `has`), so a start it makes names
    /// the record after it; then a copy that is not current is let go
    /// (`Device::answer`): nothing runs on it, nothing is said from it but
    /// the tracks it made, and nothing is presented. The device keeps the
    /// answer's held answers in place of the ones it held, and each start
    /// the session makes from here begins with them (`Session::held`).
    /// A host hands this in before it says she came back
    /// ([`Delivery::presence`]).
    /// [`Status::BytesRefused`] for bytes that are not that answer.
    pub fn answer(self, bytes: &[u8]) -> Result<(), Status> {
        self.run(|s| {
            if s.standalone {
                return Err(Status::ServerUnavailable);
            }
            let answer = conversation::decode_answer(bytes).map_err(|_| Status::BytesRefused)?;
            s.device.hears_of(answer.has);
            let environment = s.device.alive.view.environment.clone();
            if s.device.answer(s.plan.tables(), answer, environment) {
                s.forget_journey();
            }
            s.server_answer_received = true;
            Ok(())
        })
        .0
    }

    /// The server's answer about the send into a mutation `call`, which
    /// the device asked about by its name ([`Session::call_asks`]), as
    /// bytes (`bytes::decode_asked`), at `now`. A settled send's reply is
    /// delivered to the copy, as a reply is ([`Delivery::reply`]); one still
    /// out delivers nothing; one that never arrived delivers nothing and is
    /// the host's to reply to, `offline` ([`AskedAbout`]).
    /// [`Status::NoRecord`] with no copy, [`Status::UnknownCall`] when the
    /// copy has no such send out, and [`Status::BytesRefused`] for bytes
    /// that are not that answer.
    pub fn asked(self, call: CallId, bytes: &[u8], now: i64) -> Result<AskedAbout, Status> {
        self.run(|s| {
            if s.standalone {
                return Err(Status::ServerUnavailable);
            }
            let asked = conversation::decode_asked(bytes).map_err(|_| Status::BytesRefused)?;
            if s.has_out(call) {
                return match asked {
                    Asked::Reply(reply) => {
                        s.deliver(EventKind::Reply { call, reply }, Moment(now))?;
                        if !s.has_out(call) {
                            s.device.disk.call_arrivals.retain(|one| one.call != call);
                            s.device.alive.read_arrivals.retain(|one| one.call != call);
                        }
                        Ok(AskedAbout::Replied)
                    }
                    Asked::Wait => Ok(AskedAbout::Waits),
                    Asked::Offline => Ok(AskedAbout::Offline),
                };
            }
            if s.device.alive.copy.is_none() && s.device.disk.call_arrivals.is_empty() {
                return Err(Status::NoRecord);
            }
            if s.device.alive.sent.contains(&call) {
                return Err(Status::UnknownCall);
            }
            let Some(index) = s.device.disk.call_arrivals.iter().position(|one| one.call == call) else {
                return Err(Status::UnknownCall);
            };
            match asked {
                Asked::Reply(_) => {
                    s.device.disk.call_arrivals.remove(index);
                    Ok(AskedAbout::Replied)
                }
                Asked::Wait => Ok(AskedAbout::Waits),
                Asked::Offline => Ok(AskedAbout::Offline),
            }
        })
        .0
    }

    /// The copy the server gives the device that takes one, or none, as
    /// bytes (`bytes::decode_copy`), at `now`. It is taken only when the
    /// device takes it (`Device::takes`: no copy held, not one it ended,
    /// not too late to open); then a new Journey begins: the device holds
    /// it and it steps its `arrive` with what the device holds of its own
    /// and the values the server gave beside the copy (`Device::arrive`).
    /// A copy nothing ran on as it arrived is let go
    /// and nothing is said of it (`Device::keeps`); one that stays says it
    /// opened, first, then what its step left to say.
    /// [`Status::BytesRefused`] for bytes that are not a copy of this
    /// plan's record.
    pub fn copy(self, bytes: &[u8], now: i64) -> Result<(), Status> {
        self.run(|s| {
            if s.standalone {
                return Err(Status::ServerUnavailable);
            }
            let given = conversation::decode_copy(&s.plan, bytes).map_err(|_| Status::BytesRefused)?;
            let now = Moment(now);
            let Some(CopyGiven { record: copy, given }) = given.filter(|copy| s.device.takes(s.plan.tables(), &copy.record, now)) else {
                return Ok(());
            };
            let opened = Said::Opened { id: copy.id(), generation: copy.generation() };
            // The device knows the world as the host has it, never said or
            // said with no record open, before the copy is given it.
            let learned = s.know_world(now);
            let mut items = holders_items(s.plan.tables(), s.device.known());
            s.merge_host_resource_items(&mut items, now);
            let environment = s.device.alive.view.environment.clone();
            s.journey = s.journey.saturating_add(1);
            s.forget_journey();
            let (event, arrival) = s.device.arrive(&s.plan, copy, items, given, environment, now);
            let (before, effects) = s.step_copy(event.kind, event.side, now, false)?;
            if !s.device.keeps(arrival, now) {
                s.forget_journey();
                return Ok(());
            }
            s.said(&effects, None, now);
            // Adopt any persisted pre-kill call already carried in this copy's
            // `out` (with the same extern) so live-copy settlement and let-go
            // track and clean it up cleanly; drop any persisted arrival whose
            // call id is already owned by this copy for a different extern so
            // `call_asks` never lists an unpostable call.
            if let Some(copy) = s.device.alive.copy.as_ref() {
                for held in copy.mutations() {
                    for out in &held.out {
                        if let Some(index) = s.device.disk.call_arrivals.iter().position(|one| one.call == out.id) {
                            if s.device.disk.call_arrivals.get(index).is_some_and(|one| one.send == out.ext) {
                                if !s.device.alive.sent.contains(&out.id) {
                                    s.device.alive.sent.push(out.id);
                                }
                            } else {
                                s.device.disk.call_arrivals.remove(index);
                                s.device.alive.sent.retain(|id| *id != out.id);
                            }
                        }
                    }
                }
            }
            s.device.disk.outbox.owe(opened, true);
            s.owe_next_times(&learned);
            s.finish(&before, &effects, now, true)?;
            s.tell_places(now)
        })
        .0
    }
}

fn pending_calls(record: &Record) -> Vec<CallId> {
    let mut calls = Vec::new();
    for held in record.mutations() {
        for out in &held.out {
            calls.push(out.id);
        }
    }
    for held in record.reads() {
        if let Some(call) = held.out {
            calls.push(call);
        }
    }
    calls
}

/// Whether a step's effects or resulting record invoke or enqueue any
/// `Place::Server` extern (awaited calls, queued/in-flight mutations, live
/// server source reads, unawaited told sends, or held experiment exposures).
pub(crate) fn step_invokes_server_extern(plan: &Plan, effects: &[Effect], copy: &Record) -> bool {
    let t = plan.tables();
    let is_server = |ext: primer_plan::ExternId| {
        t.externs
            .get(ext.index())
            .is_some_and(|row| row.place == primer_plan::Place::Server)
    };
    if effects.iter().any(|effect| match effect {
        Effect::Call { place: primer_plan::Place::Server, .. } => true,
        Effect::Call { ext, .. } => is_server(*ext),
        _ => false,
    }) {
        return true;
    }
    if copy.sends().iter().any(|sent| is_server(sent.send)) {
        return true;
    }
    if copy.held_exposures().iter().any(|held| is_server(held.send)) {
        return true;
    }
    if copy.mutations().iter().any(|held| {
        held.out.iter().any(|out| is_server(out.ext))
            || held.waiting.iter().any(|wait| is_server(wait.ext))
    }) {
        return true;
    }
    if copy.reads().iter().enumerate().any(|(idx, held)| {
        held.out.is_some()
            && t.reads.get(idx).is_some_and(|row| is_server(row.source))
    }) {
        return true;
    }
    false
}

/// Whether `known` holds `item`'s value (a fact's value, a resource's
/// state), whenever it learned it.
fn holds_value(known: &Known, item: &KnownItem) -> bool {
    match item {
        KnownItem::Fact { fact, value, .. } => {
            let held = match fact {
                KnownFact::Here => Some(&known.here),
                KnownFact::Clear => Some(&known.clear),
                KnownFact::Fact(id) => known.facts.get(id.index()),
            };
            held.is_some_and(|held| held.changed.is_some() && held.value == *value)
        }
        KnownItem::Resource { resource, state, .. } => known.resources.get(resource.index()).is_some_and(|held| held.changed.is_some() && held.state == *state),
    }
}

/// The `Said` variant tag written by `nux_conversation::bytes::encode_said`.
fn said_kind_tag(said: &Said) -> u32 {
    match said {
        Said::Word { .. } => 1,
        Said::Told(_) => 2,
        Said::Start { .. } => 3,
        Said::Opened { .. } => 4,
        Said::Saved { .. } => 5,
        Said::Note { .. } => 6,
        Said::Send { .. } => 7,
        Said::Ending(_) => 8,
    }
}

/// Largest exact whole number in IEEE 754 `f64` (2^53).
const EXACT_JSON_WHOLE: f64 = 9_007_199_254_740_992.0;

fn write_json_str(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Serializes one `primer_plan::Value` against its declared `TypeId` as JSON
/// accepted by `apps/nuxie-device/src/outbox.rs::value_of`.
fn write_plan_value_json(out: &mut String, t: &Tables, ty: TypeId, value: &Value) -> Result<(), Status> {
    let Some(kind) = t.type_kind(ty) else {
        return Err(Status::BytesRefused);
    };
    match (kind, value) {
        (TypeKind::Optional(_), Value::None) => {
            out.push_str("null");
            Ok(())
        }
        (TypeKind::Optional(inner), Value::Some(held)) => write_plan_value_json(out, t, *inner, held),
        (TypeKind::Number, Value::Number(number)) => {
            let v = number.get();
            if !v.is_finite() {
                return Err(Status::BytesRefused);
            }
            if v == 0.0 {
                out.push('0');
            } else if v.fract() == 0.0 && v.abs() <= EXACT_JSON_WHOLE {
                #[allow(clippy::cast_possible_truncation)]
                let whole = v as i64;
                let _ = write!(out, "{whole}");
            } else {
                let _ = write!(out, "{v}");
            }
            Ok(())
        }
        (TypeKind::Boolean, Value::Bool(yes)) => {
            out.push_str(if *yes { "true" } else { "false" });
            Ok(())
        }
        (TypeKind::Text | TypeKind::Enum { .. }, Value::Text(text)) => {
            write_json_str(out, text);
            Ok(())
        }
        (TypeKind::Duration, Value::Duration(millis)) => {
            let _ = write!(out, "{millis}");
            Ok(())
        }
        (TypeKind::Moment, Value::Moment(millis)) => {
            let Some(text) = moment_text(*millis) else {
                return Err(Status::BytesRefused);
            };
            write_json_str(out, &text);
            Ok(())
        }
        (TypeKind::Shape { .. }, Value::Record(items)) => {
            let Some(fields) = t.fields_of(ty) else {
                return Err(Status::BytesRefused);
            };
            if fields.len() != items.len() {
                return Err(Status::BytesRefused);
            }
            out.push('{');
            for (at, (field, item)) in fields.iter().zip(items).enumerate() {
                if at > 0 {
                    out.push(',');
                }
                let Some(name) = t.string(field.name) else {
                    return Err(Status::BytesRefused);
                };
                write_json_str(out, name);
                out.push(':');
                write_plan_value_json(out, t, field.ty, item)?;
            }
            out.push('}');
            Ok(())
        }
        (TypeKind::Map { key, value: of }, Value::Record(items)) => {
            let Some(names) = t.map_keys(*key) else {
                return Err(Status::BytesRefused);
            };
            if names.len() != items.len() {
                return Err(Status::BytesRefused);
            }
            out.push('{');
            for (at, (name, item)) in names.iter().zip(items).enumerate() {
                if at > 0 {
                    out.push(',');
                }
                write_json_str(out, name);
                out.push(':');
                write_plan_value_json(out, t, *of, item)?;
            }
            out.push('}');
            Ok(())
        }
        (TypeKind::List(item_ty), Value::List(items)) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                write_plan_value_json(out, t, *item_ty, item)?;
            }
            out.push(']');
            Ok(())
        }
        _ => Err(Status::BytesRefused),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::arithmetic_side_effects)]

    use super::*;

    use primer_compile::Header;
    use primer_folder::{Compiled, Folder, compile};

    const HEADER: Header<'static> = Header { app: "app", experience: "form", version: 1 };

    /// A session opened from the bytes `files` build to.
    fn opened(files: &[(&str, &str)]) -> Session {
        let Compiled::Built(built) = compile(&Folder { root: "main", header: HEADER, files, assets: &[], drawings: &[] }) else {
            panic!("the files did not build");
        };
        Session::open(&built.plan).unwrap().0
    }

    /// A session opened from `files` along with `SceneNames` for locating created element IDs.
    fn opened_with_names(files: &[(&str, &str)]) -> (Session, primer_plan::SceneNames) {
        let (plan, names, _) = primer_compile::compile_with_scene(files, "main", &HEADER)
            .unwrap_or_else(|refused| panic!("{refused:#?}"));
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("plan encodes");
        let (session, _) = Session::open(&plan_bytes).expect("session opens");
        (session, names)
    }

    /// Resolve a created object ID by component name and authored `id=` on `pres`.
    fn created_id_by_name(session: &Session, names: &primer_plan::SceneNames, pres: Presentation, comp_name: &str, id: &str) -> u64 {
        let t = session.plan.tables();
        let comp = t
            .components
            .iter()
            .enumerate()
            .find_map(|(i, c)| (t.string(c.name) == Some(comp_name)).then(|| ComponentId(u32::try_from(i).unwrap())))
            .unwrap_or_else(|| panic!("component `{comp_name}` not found"));
        let obj = names.object(comp, id).unwrap_or_else(|| panic!("object `{id}` not found in `{comp_name}`"));
        let (el, pos) = session.plan.made_object(comp, obj).expect("made_object");
        let before = session.plan.instance_place(el).expect("instance_place");
        let base = session
            .device()
            .alive
            .view
            .of(Instance(pres.instance))
            .and_then(|v| v.state.as_ref())
            .and_then(|s| s.made_with)
            .expect("made_with");
        base + before + u64::from(pos)
    }

    /// A start that sends into a mutation at the server.
    const SENDS: [(&str, &str); 1] = [(
        "main.pr",
        "\
routes nav
  main \"/\"

event client started()

shape Receipt
  id: string

send server make_receipt(plan: string): Receipt

component App
  state got = false
  mutation saved: Receipt  then kept

  on started
    begin

  action begin
    send saved = make_receipt(plan=\"yearly\")
    nav = push(nav, path(\"main\"))

  action kept
    if saved != none
      got = true

  view
    for e in stack(nav) key=e.id
      Main  presentation=\"sheet\" swipe=none

component Main
  view
    text \"Hello\"
",
    )];

    /// The device keeps each send it made at the server while its copy
    /// has it out, and forgets it once settled: what it holds is what it
    /// asks about. The oracle is the harness's phone, which forgets a send
    /// its copy no longer has out (`ask_again`, in `nux-machine-harness`).
    #[test]
    fn a_send_settled_is_forgotten() {
        let mut session = opened(&SENDS);
        session.delivery().unwrap().start("started", 1_000).unwrap();
        let call = session.call_asks()[0];
        assert_eq!(session.device().alive.sent, vec![call]);
        let reply = conversation::encode_asked(&Asked::Reply(Reply::Value(vec![Value::text("r1")]))).unwrap();
        assert_eq!(session.delivery().unwrap().asked(call, &reply, 2_000), Ok(AskedAbout::Replied));
        assert_eq!(session.device().alive.sent, Vec::new());
    }

    /// The session keeps the arrival bytes for each server-placed send while
    /// its copy has it out, decodable against its plan, and forgets them once
    /// the call settles.
    #[test]
    fn a_send_arrival_decodes_until_settled() {
        let mut session = opened(&SENDS);
        let missing = CallId { record: RecordId(1), generation: 0, counter: 1 };
        assert_eq!(session.call_arrival(missing), Err(Status::NoRecord));
        session.delivery().unwrap().start("started", 1_000).unwrap();
        let call = session.call_asks()[0];
        let wire = session.call_arrival(call).unwrap();
        let decoded = conversation::decode_call_arrival(session.plan(), &wire).unwrap();
        let t = session.plan().tables();
        let ext_name = t.externs.get(decoded.send.index()).and_then(|row| t.string(row.name));
        assert_eq!(decoded.call, call);
        assert_eq!(ext_name, Some("make_receipt"));
        assert_eq!(decoded.arguments, vec![Value::text("yearly")]);

        let reply = conversation::encode_asked(&Asked::Reply(Reply::Value(vec![Value::text("r1")]))).unwrap();
        assert_eq!(session.delivery().unwrap().asked(call, &reply, 2_000), Ok(AskedAbout::Replied));
        assert_eq!(session.call_arrival(call), Err(Status::UnknownCall));
    }

    /// A server-placed send whose arrival was not posted before a kill
    /// survives `disk` -> `restore`, survives launch deliveries (`presence`,
    /// `online`), stays persisted on `Asked::Wait`, and is removed once
    /// settled via `Asked::Reply`.
    #[test]
    fn a_send_arrival_survives_kill_and_restore_until_settled() {
        let mut before = opened(&SENDS);
        before.delivery().unwrap().start("started", 1_000).unwrap();
        let call = before.call_asks()[0];
        let expected_wire = before.call_arrival(call).unwrap();
        let kept = before.disk().unwrap();
        drop(before);

        let mut after = opened(&SENDS);
        after.restore(&kept).unwrap();
        assert!(matches!(after.restore(&kept), Err(Restore::NotNew)));
        // Launch deliveries without a copy must not wipe persisted arrivals.
        after.delivery().unwrap().presence(true, 2_000).unwrap();
        after.delivery().unwrap().online(true, 2_000).unwrap();

        assert_eq!(after.call_asks(), vec![call]);
        assert_eq!(after.call_arrival(call), Ok(expected_wire.clone()));
        let missing = CallId { counter: call.counter + 99, ..call };
        assert_eq!(after.call_arrival(missing), Err(Status::UnknownCall));

        // Server answers Wait: the call remains persisted across a second kill.
        let wait = conversation::encode_asked(&Asked::Wait).unwrap();
        assert_eq!(after.delivery().unwrap().asked(call, &wait, 3_000), Ok(AskedAbout::Waits));
        assert_eq!(after.call_asks(), vec![call]);
        let kept_waiting = after.disk().unwrap();
        drop(after);

        let mut third = opened(&SENDS);
        third.restore(&kept_waiting).unwrap();
        assert_eq!(third.call_asks(), vec![call]);
        assert_eq!(third.call_arrival(call), Ok(expected_wire));

        // Server answers Reply: the persisted call is settled and removed.
        let reply = conversation::encode_asked(&Asked::Reply(Reply::Value(vec![Value::text("r1")]))).unwrap();
        assert_eq!(third.delivery().unwrap().asked(call, &reply, 4_000), Ok(AskedAbout::Replied));
        assert_eq!(third.call_asks(), Vec::new());
        assert_eq!(third.call_arrival(call), Err(Status::NoRecord));

        let kept_done = third.disk().unwrap();
        let mut fourth = opened(&SENDS);
        fourth.restore(&kept_done).unwrap();
        assert_eq!(fourth.call_asks(), Vec::new());
        assert_eq!(fourth.call_arrival(call), Err(Status::NoRecord));
    }

    /// A persisted pre-kill call arrival survives a new copy starting on the
    /// next launch (with a distinct record id) and clears cleanly when the
    /// host delivers an offline reply after `Asked::Offline`.
    #[test]
    fn a_restored_send_arrival_clears_on_offline_reply_and_survives_new_start() {
        let mut before = opened(&SENDS);
        before.delivery().unwrap().start("started", 1_000).unwrap();
        let first_call = before.call_asks()[0];
        let first_wire = before.call_arrival(first_call).unwrap();
        let kept = before.disk().unwrap();
        drop(before);

        let mut after = opened(&SENDS);
        after.restore(&kept).unwrap();
        // A server-offered copy of the same (record, generation) during launch
        // (step 8 of LAUNCH, before step 9 asks about calls out) must not wipe
        // the restored pre-kill call arrival.
        let same_gen_copy = Record::new(after.plan(), first_call.record).unwrap();
        let copy_bytes = conversation::encode_copy(
            after.plan(),
            Some(&CopyGiven { record: same_gen_copy, given: Vec::new() }),
        )
        .unwrap();
        after.delivery().unwrap().copy(&copy_bytes, 1_500).unwrap();
        assert_eq!(after.call_asks(), vec![first_call]);
        assert_eq!(after.call_arrival(first_call), Ok(first_wire.clone()));

        let offline = conversation::encode_asked(&Asked::Offline).unwrap();
        assert_eq!(after.delivery().unwrap().asked(first_call, &offline, 2_000), Ok(AskedAbout::Offline));
        // Still persisted until the host replies offline.
        assert_eq!(after.call_asks(), vec![first_call]);
        assert_eq!(after.call_arrival(first_call), Ok(first_wire));

        let bad_fields = Given::Fields(vec![SlotValue::Bool(true)]);
        assert_eq!(after.delivery().unwrap().reply(first_call, bad_fields, 2_500), Err(Status::ReplyDoesNotFit));
        assert_eq!(after.call_asks(), vec![first_call]);

        let failure = Given::Failure {
            code: FailureCode::Offline,
            reason: "",
            message: "",
        };
        assert_eq!(after.delivery().unwrap().reply(first_call, failure, 3_000), Ok(()));
        assert_eq!(after.call_asks(), Vec::new());
        assert_eq!(after.call_arrival(first_call), Err(Status::NoRecord));

        let kept_done = after.disk().unwrap();
        let mut third = opened(&SENDS);
        third.restore(&kept_done).unwrap();
        assert_eq!(third.call_asks(), Vec::new());
    }

    /// After restore, a server-offered copy of the same record and generation
    /// with its entry still owed (`Record::forwarded` -> `Delivery::copy`)
    /// replays the entry action and reuses the call id under updated
    /// launch-time knowledge. The original persisted arrival must be preserved
    /// rather than overwritten by the replayed arguments.
    #[test]
    fn a_replayed_entry_preserves_the_persisted_call_arrival() {
        const DYNAMIC_SENDS: [(&str, &str); 1] = [(
            "main.pr",
            "\
use device from \"nux/app\"

routes nav
  main \"/\"

event client started()

shape Receipt
  id: string

send server make_receipt(plan: string): Receipt

component App
  state got = false
  mutation saved: Receipt  then kept

  on started
    begin

  action begin
    if device.onLine
      send saved = make_receipt(plan=\"online\")
    else
      send saved = make_receipt(plan=\"offline\")
    nav = push(nav, path(\"main\"))

  action kept
    if saved != none
      got = true

  view
    for e in stack(nav) key=e.id
      Main  presentation=\"sheet\" swipe=none

component Main
  view
    text \"Hello\"
",
        )];

        // Launch 1 (offline): makes CallId(1, 0, 1) with plan="offline".
        let mut before = opened(&DYNAMIC_SENDS);
        before.delivery().unwrap().online(false, 500).unwrap();
        before.delivery().unwrap().start("started", 1_000).unwrap();
        let call = before.call_asks()[0];
        let original_wire = before.call_arrival(call).unwrap();
        let original_decoded = conversation::decode_call_arrival(before.plan(), &original_wire).unwrap();
        assert_eq!(original_decoded.arguments, vec![Value::text("offline")]);
        let kept = before.disk().unwrap();
        drop(before);

        // Launch 2 (now online): restore, then receive the forwarded copy with
        // the entry action still owed so `arrive` replays `begin` under
        // `device.onLine == true` and reuses `call`.
        let mut after = opened(&DYNAMIC_SENDS);
        after.restore(&kept).unwrap();
        after.delivery().unwrap().online(true, 2_000).unwrap();

        let plan = after.plan().clone();
        let known = Known::start(plan.tables()).unwrap();
        let (forwarded, _, _) = Record::forwarded(
            &plan,
            &Counts::new(&plan),
            call.record,
            &known,
            &nux_machine::Held::default(),
            primer_plan::EntryId(0),
            Vec::new(),
            false,
            Moment(1_000),
        )
        .unwrap();
        let copy_bytes = conversation::encode_copy(
            &plan,
            Some(&CopyGiven { record: forwarded, given: Vec::new() }),
        )
        .unwrap();
        after.delivery().unwrap().copy(&copy_bytes, 2_500).unwrap();

        // The replayed copy is live and has `call` out, yet `call_arrival`
        // preserves the original pre-kill arguments ("offline").
        assert!(after.record_open());
        assert_eq!(after.call_asks(), vec![call]);
        let after_wire = after.call_arrival(call).unwrap();
        assert_eq!(after_wire, original_wire);
        let after_decoded = conversation::decode_call_arrival(&plan, &after_wire).unwrap();
        assert_eq!(after_decoded.arguments, vec![Value::text("offline")]);

        // Settling via `asked` delivers the reply to the live copy and clears
        // the persisted arrival from disk.
        let reply = conversation::encode_asked(&Asked::Reply(Reply::Value(vec![Value::text("r1")]))).unwrap();
        assert_eq!(after.delivery().unwrap().asked(call, &reply, 3_000), Ok(AskedAbout::Replied));
        assert_eq!(after.call_asks(), Vec::new());
        assert_eq!(after.call_arrival(call), Err(Status::UnknownCall));
        assert!(after.device().disk.call_arrivals.is_empty());
    }

    /// When a replayed entry after restore selects a different extern under
    /// the reused call id, `call_arrival` reconciles to the live mutation's
    /// target extern rather than serving the mismatched pre-kill extern.
    #[test]
    fn a_replayed_entry_reconciles_a_different_extern_on_same_call_id() {
        const TWO_EXTERN_SENDS: [(&str, &str); 1] = [(
            "main.pr",
            "\
use device from \"nux/app\"

routes nav
  main \"/\"

event client started()

shape Receipt
  id: string

shape Coupon
  code: string

send server make_receipt(plan: string): Receipt
send server make_coupon(tier: string): Coupon

component App
  state got_coupon = false
  mutation receipt: Receipt
  mutation coupon: Coupon  then got

  on started
    begin

  action begin
    if device.onLine
      send coupon = make_coupon(tier=\"pro\")
    else
      send receipt = make_receipt(plan=\"offline\")
    nav = push(nav, path(\"main\"))

  action got
    if coupon != none
      got_coupon = true

  view
    for e in stack(nav) key=e.id
      Main  presentation=\"sheet\" swipe=none

component Main
  view
    text \"Hello\"
",
        )];

        // Launch 1 (offline): sends `make_receipt` as CallId(1, 0, 1).
        let mut before = opened(&TWO_EXTERN_SENDS);
        before.delivery().unwrap().online(false, 500).unwrap();
        before.delivery().unwrap().start("started", 1_000).unwrap();
        let call = before.call_asks()[0];
        let before_decoded = conversation::decode_call_arrival(before.plan(), &before.call_arrival(call).unwrap()).unwrap();
        let t = before.plan().tables();
        assert_eq!(t.externs.get(before_decoded.send.index()).and_then(|row| t.string(row.name)), Some("make_receipt"));
        let kept = before.disk().unwrap();
        drop(before);

        // Launch 2 (online): replayed entry sends `make_coupon` under the same
        // call id; the persisted arrival reconciles to `make_coupon`.
        let mut after = opened(&TWO_EXTERN_SENDS);
        after.restore(&kept).unwrap();
        after.delivery().unwrap().online(true, 2_000).unwrap();
        let plan = after.plan().clone();
        let known = Known::start(plan.tables()).unwrap();
        let (forwarded, _, _) = Record::forwarded(
            &plan,
            &Counts::new(&plan),
            call.record,
            &known,
            &nux_machine::Held::default(),
            primer_plan::EntryId(0),
            Vec::new(),
            false,
            Moment(1_000),
        )
        .unwrap();
        let copy_bytes = conversation::encode_copy(
            &plan,
            Some(&CopyGiven { record: forwarded, given: Vec::new() }),
        )
        .unwrap();
        after.delivery().unwrap().copy(&copy_bytes, 2_500).unwrap();

        let after_decoded = conversation::decode_call_arrival(&plan, &after.call_arrival(call).unwrap()).unwrap();
        let t = plan.tables();
        assert_eq!(t.externs.get(after_decoded.send.index()).and_then(|row| t.string(row.name)), Some("make_coupon"));
        assert_eq!(after_decoded.arguments, vec![Value::text("pro")]);

        let reply = conversation::encode_asked(&Asked::Reply(Reply::Value(vec![Value::text("WELCOME")]))).unwrap();
        assert_eq!(after.delivery().unwrap().asked(call, &reply, 3_000), Ok(AskedAbout::Replied));
        assert_eq!(after.call_asks(), Vec::new());
        assert!(after.device().disk.call_arrivals.is_empty());
    }

    /// When a copy arriving after restore already holds the persisted call in
    /// its mutation's `out` without re-emitting a call effect, settling that
    /// live call via `reply` (or `asked`) removes the persisted arrival from
    /// disk and `call_asks`.
    #[test]
    fn a_kept_copy_carrying_a_restored_call_clears_it_on_live_reply() {
        const COPY_WITH_TASK: [(&str, &str); 1] = [(
            "main.pr",
            "\
use device from \"nux/app\"

routes nav
  main \"/\"

event client started()

shape Receipt
  id: string

send server make_receipt(plan: string): Receipt

component App
  state armed = false
  state pinged = false
  mutation saved: Receipt

  on started
    begin

  task ping  when armed and here and device.onLine
    change(mark_pinged)

  action begin
    armed = true
    send saved = make_receipt(plan=\"yearly\")
    nav = push(nav, path(\"main\"))

  action mark_pinged
    pinged = true

  view
    for e in stack(nav) key=e.id
      Main  presentation=\"sheet\" swipe=none

component Main
  view
    text \"Hello\"
",
        )];

        // Launch 1 offline: `begin` sends `make_receipt` and arms `ping`,
        // which does not fire yet while `device.onLine == false`.
        let mut before = opened(&COPY_WITH_TASK);
        before.delivery().unwrap().online(false, 500).unwrap();
        before.delivery().unwrap().start("started", 1_000).unwrap();
        let call = before.call_asks()[0];
        let copy_with_out = before.device().alive.copy.clone().expect("live copy with out call");
        let kept = before.disk().unwrap();
        drop(before);

        // Launch 2 online: restore disk, then take the copy that already
        // carries `call` in `mutations[0].out`. `ping` fires on `arrive` so
        // `Device::keeps` keeps the copy without re-emitting `Effect::Call`.
        let mut after = opened(&COPY_WITH_TASK);
        after.restore(&kept).unwrap();
        after.delivery().unwrap().online(true, 2_000).unwrap();
        let copy_bytes = conversation::encode_copy(
            after.plan(),
            Some(&CopyGiven { record: copy_with_out, given: Vec::new() }),
        )
        .unwrap();
        after.delivery().unwrap().copy(&copy_bytes, 2_500).unwrap();
        assert!(after.record_open());
        assert_eq!(after.device().alive.sent, vec![call]);
        assert_eq!(after.call_asks(), vec![call]);

        // Settle the live call offline via `reply`: both `alive.sent` and
        // `disk.call_arrivals` must clear.
        let offline = Given::Failure {
            code: FailureCode::Offline,
            reason: "",
            message: "",
        };
        assert_eq!(after.delivery().unwrap().reply(call, offline, 3_000), Ok(()));
        assert_eq!(after.device().alive.sent, Vec::new());
        assert_eq!(after.call_asks(), Vec::new());
        assert!(after.device().disk.call_arrivals.is_empty());
        assert_eq!(after.call_arrival(call), Err(Status::UnknownCall));
    }

    /// When a kept copy arriving after restore already carries the restored
    /// call id for a different extern (emitting no new `Effect::Call`), copy
    /// adoption drops the mismatched pre-kill arrival so `call_asks` never
    /// lists an unpostable call.
    #[test]
    fn a_kept_copy_with_different_extern_drops_mismatched_restored_arrival() {
        const TWO_EXTERN_COPY: [(&str, &str); 1] = [(
            "main.pr",
            "\
use device from \"nux/app\"

routes nav
  main \"/\"

event client started()

shape Receipt
  id: string

shape Coupon
  code: string

send server make_receipt(plan: string): Receipt
send server make_coupon(tier: string): Coupon

component App
  state armed = false
  state pinged = false
  mutation receipt: Receipt
  mutation coupon: Coupon

  on started
    begin

  task ping  when armed and here and device.prefersReducedMotion
    change(mark_pinged)

  action begin
    armed = true
    if device.onLine
      send coupon = make_coupon(tier=\"pro\")
    else
      send receipt = make_receipt(plan=\"offline\")
    nav = push(nav, path(\"main\"))

  action mark_pinged
    pinged = true

  view
    for e in stack(nav) key=e.id
      Main  presentation=\"sheet\" swipe=none

component Main
  view
    text \"Hello\"
",
        )];

        // Launch 1 offline: persists CallId(1, 0, 1) for `make_receipt`.
        let mut before = opened(&TWO_EXTERN_COPY);
        before.delivery().unwrap().online(false, 500).unwrap();
        before.delivery().unwrap().start("started", 1_000).unwrap();
        let call = before.call_asks()[0];
        let kept = before.disk().unwrap();
        drop(before);

        // Another copy carrying the same CallId(1, 0, 1) already out for
        // `make_coupon` (different extern), with `ping` not yet fired because
        // `prefersReducedMotion` is false.
        let mut other_side = opened(&TWO_EXTERN_COPY);
        other_side.delivery().unwrap().online(true, 500).unwrap();
        other_side.delivery().unwrap().start("started", 1_000).unwrap();
        let copy_with_coupon = other_side.device().alive.copy.clone().expect("live copy with coupon out");
        drop(other_side);

        // Launch 2 with `prefersReducedMotion == true`: restore disk, then take
        // `copy_with_coupon`. `ping` fires on `arrive` so `Device::keeps` keeps
        // the copy without re-emitting `Effect::Call`. Copy adoption drops the
        // mismatched `make_receipt` arrival so `call_asks` never lists an
        // unpostable call.
        let mut after = opened(&TWO_EXTERN_COPY);
        after.restore(&kept).unwrap();
        after.delivery().unwrap().online(true, 1_500).unwrap();
        after.delivery().unwrap().environment(Environment { reduce_motion: true, ..Environment::default() }, 1_500).unwrap();
        let copy_bytes = conversation::encode_copy(
            after.plan(),
            Some(&CopyGiven { record: copy_with_coupon, given: Vec::new() }),
        )
        .unwrap();
        after.delivery().unwrap().copy(&copy_bytes, 2_000).unwrap();
        assert!(after.record_open());
        assert_eq!(after.call_asks(), Vec::new());
        assert!(after.device().disk.call_arrivals.is_empty());
        assert_eq!(after.call_arrival(call), Err(Status::UnknownCall));
    }

    /// A root whose page has one field, `name`.
    const FORM: [(&str, &str); 1] = [(
        "main.pr",
        "\
routes nav
  home \"/\"

event client opened()

component Form
  state name = \"\"

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action rename(text: string)
    name = text

  view
    for e in stack(nav) key=e.id
      Home(name=name, rename=rename)

component Home
  props
    name: string
    rename: action(string)

  view
    column
      input id=\"name\" value=name change=rename label=\"Name\"
",
    )];

    /// A launch after a kill: what the device kept says she was here since
    /// the last launch's start, and this launch's host says she is here
    /// again. She has been here since this launch said so, and the device
    /// owes the server that word. The oracle is the harness's device, which
    /// learns `here` at the moment its app launches again (`DeviceKnown`'s
    /// launch, in `nux-machine-harness`), and the header's host order (step
    /// 2: say she is here).
    #[test]
    fn a_launch_after_a_kill_has_her_here_from_its_own_word() {
        let mut before = opened(&FORM);
        before.delivery().unwrap().start("opened", 1_000).unwrap();
        assert_eq!(before.device().known().here.became_true, Some(Moment(1_000)));
        let kept = before.disk().unwrap();

        let mut after = opened(&FORM);
        after.restore(&kept).unwrap();
        after.delivery().unwrap().presence(true, 9_000).unwrap();
        assert_eq!(after.device().known().here.became_true, Some(Moment(9_000)));
        let word = Said::Word { open: Some(true), here: Some(true), clear: None, closed: None };
        assert!(after.device().disk.outbox.unsaid().contains(&word), "{:?}", after.device().disk.outbox.unsaid());
        // Said again, it does nothing.
        after.say();
        after.delivery().unwrap().presence(true, 9_500).unwrap();
        assert_eq!(after.device().known().here.became_true, Some(Moment(9_000)));
        assert!(after.device().disk.outbox.unsaid().is_empty());
    }

    /// Three moments a hundred milliseconds apart: each step arms the next,
    /// and the third ends the Experience.
    const TICKS: [(&str, &str); 1] = [(
        "main.pr",
        "\
routes nav
  home \"/\"

event client opened()

component Ticks
  state stage = 0

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  task one  when stage == 0
    after(100ms, to_one)

  task two  when stage == 1
    after(100ms, to_two)

  task three  when stage == 2
    after(100ms, finish)

  action to_one
    stage = 1

  action to_two
    stage = 2

  action finish
    nav = empty(nav)
    exit

  view
    for e in stack(nav) key=e.id
      Home(stage=stage)

component Home
  props
    stage: number

  view
    text `Stage ${stage}`
",
    )];

    /// A host holds a moment a catch-up named while something else reaches
    /// the record at that moment first, as a host's page step can. The
    /// oracle is the plan: started at 1000, the record asks for 1100, then
    /// 1200 once `to_one` has run, then 1300 once `to_two` has, and `finish`
    /// ends it. A moment it no longer asks for is passed over, and the
    /// next one is named and taken; after the record has ended, a moment
    /// is passed over, never refused, and nothing more is due.
    #[test]
    fn a_moment_the_record_no_longer_asks_for_is_passed_over() {
        let mut session = opened(&TICKS);
        session.delivery().unwrap().start("opened", 1_000).unwrap();
        assert_eq!(session.wake_asked(), Some(1_100));
        let mut catching = session.catch_up(10_000);
        let stale = catching.next(&session).expect("1100 is due");
        assert_eq!(stale.at(), 1_100);
        session.delivery().unwrap().wake(1_100).unwrap();
        assert_eq!(session.wake_asked(), Some(1_200), "to_one ran at 1100");
        assert_eq!(session.delivery().unwrap().take(stale), Ok(Taken::PassedOver));
        let next = catching.next(&session).expect("1200 is due");
        assert_eq!(next.at(), 1_200);
        assert_eq!(session.delivery().unwrap().take(next), Ok(Taken::Woken));
        assert_eq!(session.wake_asked(), Some(1_300), "to_two ran at 1200");

        let last = catching.next(&session).expect("1300 is due");
        session.delivery().unwrap().wake(1_300).unwrap();
        assert!(!session.record_open(), "finish ended the record");
        assert_eq!(session.delivery().unwrap().take(last), Ok(Taken::PassedOver));
        assert_eq!(session.wake_asked(), None);
        assert_eq!(catching.next(&session), None, "an ended record asks for no moment");
    }

    /// A catch-up names each moment the record asks for as the last one
    /// is taken. The oracle is the plan: 1100 and 1200 are at or before
    /// 1250 and 1300 is not, so a catch-up to 1250 takes the two in order
    /// and leaves 1300 asked for.
    #[test]
    fn a_catch_up_names_each_moment_in_the_records_order() {
        let mut session = opened(&TICKS);
        session.delivery().unwrap().start("opened", 1_000).unwrap();
        let mut catching = session.catch_up(1_250);
        let mut taken = Vec::new();
        while let Some(due) = catching.next(&session) {
            taken.push(due.at());
            assert_eq!(session.delivery().unwrap().take(due), Ok(Taken::Woken));
        }
        assert_eq!(taken, vec![1_100, 1_200], "each at its own moment, in order, up to 1250");
        assert_eq!(session.wake_asked(), Some(1_300), "1300 waits for a later catch-up");
    }

    const CALM_VIEW: [(&str, &str); 1] = [(
        "main.pr",
        "\
use device from \"nux/app\"

routes nav
  home \"/\"

event client opened()

component App
  derive calm = device.prefersReducedMotion

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home(calm=calm)

component Home
  props
    calm: boolean

  view
    column
      text (calm ? \"Still\" : \"Moving\") id=\"status\"
",
    )];

    /// The `nux/app` library's `Device` shape has exactly the two fields
    /// `device_resource` fills (`onLine` and `prefersReducedMotion`), and
    /// `device_resource::value` accepts it.
    #[test]
    fn library_device_shape_matches_device_resource() {
        let session = opened(&CALM_VIEW);
        let t = session.plan.tables();
        let row = t
            .resources
            .iter()
            .find(|row| t.string(row.name) == Some(nux_client_host::device_resource::DEVICE))
            .expect("a row for `device`");
        let fields: Vec<&str> = t.fields_of(row.ty).expect("Device is a shape").iter().map(|field| t.string(field.name).unwrap()).collect();
        assert_eq!(
            fields,
            [
                nux_client_host::device_resource::ON_LINE,
                nux_client_host::device_resource::REDUCED_MOTION,
                nux_client_host::device_resource::PLATFORM,
            ]
        );
        let built = nux_client_host::device_resource::value(
            t,
            row.ty,
            nux_client_host::device_resource::DeviceSays {
                online: true,
                reduce_motion: true,
                platform: "ios".into(),
                supports_haptics: true,
            },
        );
        assert_eq!(
            built,
            Some(primer_plan::Value::Record(vec![
                primer_plan::Value::Bool(true),
                primer_plan::Value::Bool(true),
                primer_plan::Value::text("ios"),
            ]))
        );
    }

    /// `device.prefersReducedMotion` follows `environment.reduce_motion`,
    /// both when told before the start and when toggled while the record is
    /// open.
    #[test]
    fn reduce_motion_updates_device_before_start_and_while_open() {
        let calm = |session: &Session| {
            session.device().alive.copy.as_ref().expect("open record").state().derives()[0].clone()
        };

        let mut before = opened(&CALM_VIEW);
        before.delivery().unwrap().online(true, 100).unwrap();
        before.delivery().unwrap().environment(Environment { reduce_motion: true, ..Environment::default() }, 200).unwrap();
        before.delivery().unwrap().start("opened", 300).unwrap();
        assert_eq!(calm(&before), primer_plan::Value::Bool(true));

        let mut live = opened(&CALM_VIEW);
        live.delivery().unwrap().online(true, 100).unwrap();
        live.delivery().unwrap().start("opened", 200).unwrap();
        assert_eq!(calm(&live), primer_plan::Value::Bool(false));
        live.delivery().unwrap().environment(Environment { reduce_motion: true, ..Environment::default() }, 300).unwrap();
        assert_eq!(calm(&live), primer_plan::Value::Bool(true));
        live.delivery().unwrap().environment(Environment { reduce_motion: false, ..Environment::default() }, 400).unwrap();
        assert_eq!(calm(&live), primer_plan::Value::Bool(false));
    }

    /// A swipe report passed into [`Session::round`] via [`Reported::swipe`]
    /// runs the swiped box's `swiperight=` action once, and an unarmed
    /// direction is passed over.
    #[test]
    fn swipe_report_in_round_runs_swipe_action() {
        const SWIPE_VIEW: [(&str, &str); 1] = [(
            "main.pr",
            "\
routes nav
  offer \"/\"

event client opened()

component App
  on opened
    open

  state accepted = 0

  action open
    nav = push(nav, path(\"offer\"))

  action accept
    accepted = accepted + 1

  view
    for e in stack(nav) key=e.id
      Offer(count=accepted, accept=accept)

component Offer
  props
    count: number
    accept: action

  view
    column
      text `${count}`
      box id=\"card\" swiperight=accept
        text \"Offer\"
",
        )];
        let (mut session, names) = opened_with_names(&SWIPE_VIEW);
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let offer = session.presented(session.presented_count() - 1).unwrap().presentation;
        let page = session.native_page(offer).unwrap();
        session.round(page, true, &[], &mut |_| true).unwrap();
        let card_box = created_id_by_name(&session, &names, offer, "Offer", "card");
        let slot = {
            let t = session.plan.tables();
            t.slots.iter().position(|s| t.string(s.name) == Some("accepted")).expect("accepted slot")
        };
        let accepted = |session: &Session| {
            session.device().alive.copy.as_ref().expect("open record").state().slots()[slot].clone()
        };
        assert_eq!(accepted(&session), primer_plan::Value::Number(Number::new(0.0).unwrap()));
        // Unarmed direction (left) is passed over cleanly.
        let card_target = SwipeTarget::Created(card_box);
        session.round(page, true, &[Reported::swipe(card_target, SwipeDirection::Left, Vec::new())], &mut |_| true).unwrap();
        assert_eq!(accepted(&session), primer_plan::Value::Number(Number::new(0.0).unwrap()));
        // Armed direction (right) runs `accept` once.
        session.round(page, false, &[Reported::swipe(card_target, SwipeDirection::Right, Vec::new())], &mut |_| true).unwrap();
        assert_eq!(accepted(&session), primer_plan::Value::Number(Number::new(1.0).unwrap()));

        // `Delivery::scene_swipe` (the C API path) runs `accept` again and holds writes for the page.
        session.delivery().unwrap().scene_swipe(page, card_target, SwipeDirection::Right, &[], 300).unwrap();
        assert_eq!(accepted(&session), primer_plan::Value::Number(Number::new(2.0).unwrap()));
        assert!(session.holds_writes(page).unwrap(), "swipe state change holds writes for the page's next round");
    }

    /// A swipe from a row that left in the same step (`left` called before the
    /// step's round, which removes the row in `apply_page`, then the step's
    /// swipe is delivered via `Delivery::scene_swipe`) is passed over with
    /// `Ok(())`, runs no action, and leaves the session alive (UNIV-8156).
    #[test]
    fn swipe_on_row_removed_in_same_step_is_passed_over_with_ok() {
        const POP_SWIPE_VIEW: [(&str, &str); 1] = [(
            "main.pr",
            "\
routes nav
  base \"/\"
  card \"/card\"

event client opened()

component App
  on opened
    open

  state accepted = 0
  state armed = false

  task auto_pop  when armed
    after(500ms, pop_card)

  action open
    nav = push(push(nav, path(\"base\")), path(\"card\"))
    armed = true

  action pop_card
    armed = false
    nav = back(nav)

  action accept
    accepted = accepted + 1

  view
    for e in stack(nav) key=e.id
      if e.name == \"base\"
        Base(count=accepted)  presentation=\"cover\"
      if e.name == \"card\"
        Card(accept=accept)  presentation=\"fade\"

component Base
  props
    count: number

  view
    column
      text `${count}`

component Card
  props
    accept: action

  view
    box id=\"card\" swiperight=accept
      text \"Card\"
",
        )];
        let (mut session, names) = opened_with_names(&POP_SWIPE_VIEW);
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        assert_eq!(session.presented_count(), 2);
        let base = session.presented(0).unwrap().presentation;
        let card = session.presented(1).unwrap().presentation;
        let page = session.native_page(card).unwrap();
        assert_eq!(page, base, "card is an in-page row on base's page");

        // Mount card on the page so popping it puts it into `leaving`.
        session.write_phase(card, Phase::Entering).unwrap();
        session.round(page, true, &[], &mut |_| true).unwrap();

        let card_box = created_id_by_name(&session, &names, card, "Card", "card");
        let slot = {
            let t = session.plan.tables();
            t.slots.iter().position(|s| t.string(s.name) == Some("accepted")).expect("accepted slot")
        };
        let accepted = |session: &Session| {
            session.device().alive.copy.as_ref().expect("open record").state().slots()[slot].clone()
        };

        // Pop `card` into `leaving`, then the host marks it left.
        let due = session.device().alive.copy.as_ref().expect("open record").wake().expect("auto_pop wake due").0;
        session.delivery().unwrap().wake(due).unwrap();
        assert_eq!(session.presented_count(), 1, "card popped from stack");
        session.left(card).unwrap();

        // The next step's round removes `card` in `apply_page`, then the host
        // forwards a swipe that the engine committed on `card` in that step.
        session.round(page, true, &[], &mut |_| true).unwrap();
        assert_eq!(
            session.delivery().unwrap().scene_swipe(page, SwipeTarget::Created(card_box), SwipeDirection::Right, &[], due),
            Ok(()),
            "a swipe from a row removed in the same step must be passed over with Ok"
        );
        assert!(session.record_open(), "session must stay alive after a swipe on a row removed in the same step");
        assert_eq!(accepted(&session), primer_plan::Value::Number(Number::new(0.0).unwrap()), "no action runs for the removed row");
    }

    /// A press report passed into [`Session::round`] via [`Reported::press`]
    /// and delivered via [`Delivery::scene_press`] runs the element's `press=`
    /// action and holds writes for the page's next round; an unknown loaded id
    /// or a stale created id is passed over with `Ok(())`.
    #[test]
    fn press_report_routes_in_round_and_scene_press() {
        const PRESS_VIEW: [(&str, &str); 1] = [(
            "main.pr",
            "\
routes nav
  offer \"/\"

event client opened()

component App
  on opened
    open

  state tapped = 0

  action open
    nav = push(nav, path(\"offer\"))

  action bump
    tapped = tapped + 1

  view
    for e in stack(nav) key=e.id
      Offer(count=tapped, bump=bump)  presentation=\"cover\"

component Offer
  props
    count: number
    bump: action

  view
    column
      text `${count}`
      button id=\"go\" press=bump
        text \"Go\"
",
        )];
        let (mut session, names) = opened_with_names(&PRESS_VIEW);
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let page = session.presented(0).unwrap().presentation;
        session.round(page, true, &[], &mut |_| true).unwrap();
        let go_box = created_id_by_name(&session, &names, page, "Offer", "go");
        let slot = {
            let t = session.plan.tables();
            t.slots.iter().position(|s| t.string(s.name) == Some("tapped")).expect("tapped slot")
        };
        let tapped = |session: &Session| {
            session.device().alive.copy.as_ref().expect("open record").state().slots()[slot].clone()
        };

        // Unknown created id is passed over cleanly.
        session.round(page, true, &[Reported::press(PressTarget::Created(go_box + 999), Vec::new())], &mut |_| true).unwrap();
        assert_eq!(tapped(&session), primer_plan::Value::Number(Number::new(0.0).unwrap()));

        // `Reported::press` in `Session::round` runs `bump`.
        session.round(page, false, &[Reported::press(PressTarget::Created(go_box), Vec::new())], &mut |_| true).unwrap();
        assert_eq!(tapped(&session), primer_plan::Value::Number(Number::new(1.0).unwrap()));

        // `Delivery::scene_press` runs `bump` again and holds writes for the page.
        session.delivery().unwrap().scene_press(page, PressTarget::Created(go_box), &[], 300).unwrap();
        assert_eq!(tapped(&session), primer_plan::Value::Number(Number::new(2.0).unwrap()));
        assert!(session.holds_writes(page).unwrap(), "press state change holds writes for the page's next round");

        // `Delivery::scene_press` on a stale created id is passed over with `Ok(())`.
        session.delivery().unwrap().scene_press(page, PressTarget::Created(go_box + 42), &[], 350).unwrap();
        assert!(session.record_open(), "stale created press leaves session alive");
        assert_eq!(tapped(&session), primer_plan::Value::Number(Number::new(2.0).unwrap()));
    }

    /// A press from a row that left in the same step (`left` called before the
    /// step's round, which removes the row in `apply_page`, then the step's
    /// press is delivered via `Delivery::scene_press`) is passed over with
    /// `Ok(())`, runs no action, and leaves the session alive.
    #[test]
    fn press_on_row_removed_in_same_step_is_passed_over_with_ok() {
        const POP_PRESS_VIEW: [(&str, &str); 1] = [(
            "main.pr",
            "\
routes nav
  base \"/\"
  card \"/card\"

event client opened()

component App
  on opened
    open

  state tapped = 0
  state armed = false

  task auto_pop  when armed
    after(500ms, pop_card)

  action open
    nav = push(push(nav, path(\"base\")), path(\"card\"))
    armed = true

  action pop_card
    armed = false
    nav = back(nav)

  action bump
    tapped = tapped + 1

  view
    for e in stack(nav) key=e.id
      if e.name == \"base\"
        Base(count=tapped)  presentation=\"cover\"
      if e.name == \"card\"
        Card(bump=bump)  presentation=\"fade\"

component Base
  props
    count: number

  view
    column
      text `${count}`

component Card
  props
    bump: action

  view
    button id=\"go\" press=bump
      text \"Card\"
",
        )];
        let (mut session, names) = opened_with_names(&POP_PRESS_VIEW);
        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let base = session.presented(0).unwrap().presentation;
        let card = session.presented(1).unwrap().presentation;
        let page = session.native_page(card).unwrap();
        assert_eq!(page, base);

        session.write_phase(card, Phase::Entering).unwrap();
        session.round(page, true, &[], &mut |_| true).unwrap();

        let go_box = created_id_by_name(&session, &names, card, "Card", "go");
        let slot = {
            let t = session.plan.tables();
            t.slots.iter().position(|s| t.string(s.name) == Some("tapped")).expect("tapped slot")
        };
        let tapped = |session: &Session| {
            session.device().alive.copy.as_ref().expect("open record").state().slots()[slot].clone()
        };

        let due = session.device().alive.copy.as_ref().expect("open record").wake().expect("auto_pop wake due").0;
        session.delivery().unwrap().wake(due).unwrap();
        assert_eq!(session.presented_count(), 1);
        session.left(card).unwrap();

        session.round(page, true, &[], &mut |_| true).unwrap();
        assert_eq!(
            session.delivery().unwrap().scene_press(page, PressTarget::Created(go_box), &[], due),
            Ok(()),
            "a press from a row removed in the same step must be passed over with Ok"
        );
        assert!(session.record_open(), "session must stay alive after a press on a row removed in the same step");
        assert_eq!(tapped(&session), primer_plan::Value::Number(Number::new(0.0).unwrap()), "no action runs for the removed row");
    }

    #[test]
    fn empty_surface_session_lowers_commands_and_routes_presses() {
        const EMPTY_SURFACE_VIEW: [(&str, &str); 1] = [(
            "main.pr",
            "\
routes nav
  home \"/\"

event client opened()

component App
  state taps = 0

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action bump
    taps = taps + 1

  view
    for e in stack(nav) key=e.id
      Home(bump=bump)

component Home
  props
    bump: action

  view
    column
      button id=\"go\" press=bump
        text \"Go\"
",
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(&EMPTY_SURFACE_VIEW, "main", &primer_compile::Header { app: "app", experience: "empty", version: 1 })
            .unwrap_or_else(|refused| panic!("{refused:#?}"));
        assert!(scene.file.is_empty(), "Stage 8a product compile emits zero .riv bytes");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("plan encodes");
        let (mut session, _) = Session::open(&plan_bytes).expect("empty-surface session opens");
        assert!(session.is_empty_surface());
        assert!(session.records().is_empty());

        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let home = session.presented(0).unwrap().presentation;
        assert_eq!(session.artboard(home), Ok(0));

        // Initial round applies root-path `Operation::Commands` with zero `.riv` MountFrom/Set ops.
        let mut applied = Vec::new();
        session.round(home, true, &[], &mut |op| {
            applied.push(op.clone());
            true
        }).unwrap();
        assert_eq!(applied.len(), 1);
        assert!(matches!(&applied[0], Operation::Commands { path, buffer } if path.is_empty() && !buffer.is_empty()));

        // Find the created id of `go` inside Home's live `made_with` content and dispatch a press on empty path `[]`.
        let t = session.plan.tables();
        let home_comp = t.stack_routes[0].component;
        let go_obj = names.object(home_comp, "go").expect("go object");
        let (element, pos) = session.plan.made_object(home_comp, go_obj).expect("go is command-made");
        let before = session.plan.instance_place(element).expect("go instance place");
        let inst_view = session.device().alive.view.of(Instance(home.instance)).expect("home view");
        let base = inst_view.state.as_ref().and_then(|s| s.made_with).expect("made_with base");
        let go_created_id = base + before + u64::from(pos);

        let slot = t.slots.iter().position(|s| t.string(s.name) == Some("taps")).expect("taps slot");
        let taps = |s: &Session| s.device().alive.copy.as_ref().unwrap().state().slots()[slot].clone();
        assert_eq!(taps(&session), primer_plan::Value::Number(Number::new(0.0).unwrap()));

        // 1. Press via `Delivery::scene_press` with empty path `[]`.
        session.delivery().unwrap().scene_press(home, PressTarget::Created(go_created_id), &[], 300).unwrap();
        assert_eq!(taps(&session), primer_plan::Value::Number(Number::new(1.0).unwrap()));

        // 2. Press via `Session::round` `Reported::press` with empty path `[]`.
        session.round(home, false, &[Reported::press(PressTarget::Created(go_created_id), Vec::new())], &mut |_| true).unwrap();
        assert_eq!(taps(&session), primer_plan::Value::Number(Number::new(2.0).unwrap()));
    }

    #[test]
    fn empty_surface_multi_row_lifecycle_input_and_teardown() {
        const LIFECYCLE_VIEW: [(&str, &str); 1] = [(
            "main.pr",
            "\
routes nav
  home \"/\"
  detail \"/detail\"

event client opened()

component App
  state detail_taps = 0
  state submits = 0

  on opened
    open_home

  action open_home
    nav = push(nav, path(\"home\"))

  action open_detail
    nav = push(nav, path(\"detail\"))

  action bump_detail
    detail_taps = detail_taps + 1

  action note_submit
    submits = submits + 1

  action close_detail
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(go=open_detail) presentation=\"cover\"
      if e.name == \"detail\"
        Detail(bump=bump_detail, on_submit=note_submit, go_back=close_detail) presentation=\"fade\"

component Home
  props
    go: action

  view
    column
      button id=\"go\" press=go
        text \"Go\"

component Detail
  props
    bump: action
    on_submit: action
    go_back: action

  state typed = \"\"
  state submitted = \"\"

  action rename(text: string)
    typed = text

  action done
    submitted = typed
    on_submit

  view
    column
      input id=\"name\" value=typed change=rename submit=done maxlength=4 placeholder=\"Name\" label=\"Name\" height=44
      text typed id=\"shown\"
      text submitted id=\"sub_text\"
      button id=\"bump\" press=bump
        text \"Bump\"
      button id=\"back\" press=go_back
        text \"Back\"
",
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(&LIFECYCLE_VIEW, "main", &primer_compile::Header { app: "app", experience: "empty-multi", version: 1 })
            .unwrap_or_else(|refused| panic!("{refused:#?}"));
        // Stage 8b-1 (UNIV-7604): `presentation="fade"` also emits zero `.riv`
        // scene bytes and opens directly on an empty surface (`records = []`).
        assert!(scene.file.is_empty());
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("plan encodes");
        let (mut session, _) = Session::open(&plan_bytes).expect("open empty-surface session");
        assert!(session.is_empty_surface());

        session.delivery().unwrap().online(true, 100).unwrap();
        session.delivery().unwrap().start("opened", 200).unwrap();
        let home = session.presented(0).unwrap().presentation;
        session.round(home, true, &[], &mut |_| true).unwrap();

        let created_id_of = |session: &Session, pres: Presentation, comp: ComponentId, id_name: &str| -> u64 {
            let obj = names.object(comp, id_name).expect("object");
            let (element, pos) = session.plan.made_object(comp, obj).expect("command-made");
            let before = session.plan.instance_place(element).expect("instance place");
            let inst_view = session.device().alive.view.of(Instance(pres.instance)).expect("inst view");
            let base = inst_view.state.as_ref().and_then(|s| s.made_with).expect("made_with");
            base + before + u64::from(pos)
        };

        let home_comp = session.plan.tables().stack_routes[0].component;
        let detail_comp = session.plan.tables().stack_routes[1].component;
        let go_id = created_id_of(&session, home, home_comp, "go");

        // Push Detail in-scene over Home.
        session.delivery().unwrap().scene_press(home, PressTarget::Created(go_id), &[], 300).unwrap();
        assert_eq!(session.presented_count(), 2);
        let detail = session.presented(1).unwrap().presentation;
        assert_eq!(session.native_page(detail), Ok(home));

        // P1 #2 + UNIV-8345: `write_phase` starts a real timed fade (`Ok(true)`)
        // on empty surfaces when Reduce Motion is off, releasing Detail's held commands.
        assert_eq!(session.write_phase(detail, Phase::Entering), Ok(true));
        assert!(
            matches!(session.row_step(detail), Ok(RowStep::Fade(PresentationDurations { entering_ms, exiting_ms })) if entering_ms > 0 && exiting_ms > 0),
            "empty-surface fade must report non-zero FadeHalves: {:?}",
            session.row_step(detail)
        );
        let mut mounted_ops = Vec::new();
        session.round(home, true, &[], &mut |op| {
            mounted_ops.push(op.clone());
            true
        }).unwrap();
        assert!(!mounted_ops.is_empty(), "Detail's command writes applied once phase released waiting");
        assert_eq!(session.write_phase(detail, Phase::Idle), Ok(true));

        // P1 #3: Tap upper row `Detail` routes through `home` page to `detail`, NOT hardcoded bottom `home`.
        let bump_id = created_id_of(&session, detail, detail_comp, "bump");
        session.delivery().unwrap().scene_press(home, PressTarget::Created(bump_id), &[], 400).unwrap();
        let taps_slot = session.plan.tables().slots.iter().position(|s| session.plan.tables().string(s.name) == Some("detail_taps")).expect("detail_taps");
        let submits_slot = session.plan.tables().slots.iter().position(|s| session.plan.tables().string(s.name) == Some("submits")).expect("submits");
        let slot_val = |s: &Session, slot: usize| s.device().alive.copy.as_ref().unwrap().state().slots()[slot].clone();
        assert_eq!(slot_val(&session, taps_slot), primer_plan::Value::Number(Number::new(1.0).unwrap()));

        // P1 #4: Detail's `<input>` island is exposed with empty path, accepts `control` & `scene_field_press`,
        // clamps maxlength=4, and queues write-back operations via `surface_operations`.
        let field_target = {
            let islands: Vec<_> = session.islands(detail).expect("detail islands").collect();
            assert_eq!(islands.len(), 1, "Detail exposes its command-created input island");
            assert_eq!(islands[0].object(islands[0].field).path_len, 0);
            assert!(matches!(islands[0].field, SceneTarget::Created(_)));
            islands[0].field
        };

        session.delivery().unwrap().scene_field_press(home, field_target, Control::Change("abcdef"), &[], 450).unwrap();
        // Over-long text ("abcdef" -> "abcd") produces a clamped value + write-back held for `home` page.
        let detail_state = session.device().alive.view.of(Instance(detail.instance)).and_then(|v| v.state.as_ref()).expect("detail state");
        assert!(detail_state.slots.contains(&primer_plan::Value::text("abcd")), "typed clamped to 4 chars: {:?}", detail_state.slots);
        assert!(session.holds_writes(home).unwrap(), "maxlength clamp queues write-back op");
        session.round(home, true, &[], &mut |_| true).unwrap();

        session.delivery().unwrap().control(detail, &[], field_target, Control::Submit, 500).unwrap();
        assert_eq!(slot_val(&session, submits_slot), primer_plan::Value::Number(Number::new(1.0).unwrap()));
        let detail_state = session.device().alive.view.of(Instance(detail.instance)).and_then(|v| v.state.as_ref()).expect("detail state");
        assert_eq!(detail_state.slots.iter().filter(|v| **v == primer_plan::Value::text("abcd")).count(), 2, "submitted matches clamped text: {:?}", detail_state.slots);

        // P1 #5: Popping Detail and calling `left` emits a teardown `Operation::Commands` dropping Detail's roots.
        let back_id = created_id_of(&session, detail, detail_comp, "back");
        session.delivery().unwrap().scene_press(home, PressTarget::Created(back_id), &[], 600).unwrap();
        assert_eq!(session.presented_count(), 1);
        assert_eq!(session.write_phase(detail, Phase::Exiting), Ok(true));
        session.left(detail).unwrap();
        let mut teardown_ops = Vec::new();
        session.round(home, true, &[], &mut |op| {
            teardown_ops.push(op.clone());
            true
        }).unwrap();
        assert!(
            teardown_ops.iter().any(|op| matches!(op, Operation::Commands { path, buffer } if path.is_empty() && !buffer.is_empty())),
            "leaving empty-surface row must emit teardown command buffer: {teardown_ops:?}"
        );
        // After removal, stale presses on the removed row's created id are safely passed over.
        assert_eq!(session.delivery().unwrap().scene_press(home, PressTarget::Created(bump_id), &[], 700), Ok(()));
        assert_eq!(slot_val(&session, taps_slot), primer_plan::Value::Number(Number::new(1.0).unwrap()));
    }

    /// `Session` reports the live prop and own-slot values of both presented
    /// and nested components (UNIV-8251), plus each drawn `for` row's evaluated
    /// `key=` value across reorders (`plans/nux-element-identity-plan.md` §5.5).
    #[test]
    fn drawn_values_and_for_row_keys_report_live_run_state_and_reorder() {
        const SRC: &[(&str, &str)] = &[(
            "main.pr",
            "shape Plan
  id: string
  label: string

routes nav
  paywall \"/paywall\"

event client opened()

component Main
  on opened
    start
  action start
    nav = push(nav, path(\"paywall\"))
  view
    for e in stack(nav) key=e.id
      Paywall(
        headline=\"Ten quiet minutes\",
        first_plans=[Plan(id=\"yearly\", label=\"Yearly\"), Plan(id=\"monthly\", label=\"Monthly\")],
        flipped_plans=[Plan(id=\"monthly\", label=\"Monthly\"), Plan(id=\"yearly\", label=\"Yearly\")]
      )

component Paywall
  props
    headline: string
    first_plans: Plan[]
    flipped_plans: Plan[]
  state reversed = false
  action flip
    reversed = not reversed
  view
    column
      text headline id=\"title\"
      button id=\"flip\" press=flip
        text \"Flip\"
      for p in (reversed ? flipped_plans : first_plans) key=p.id
        Card(label=p.label)

component Card
  props
    label: string
  state count = 0
  action inc
    count = count + 1
  view
    button id=\"card_btn\" press=inc
      text label
",
        )];
        let (_, names, _) = primer_compile::compile_with_scene(
            SRC,
            "main",
            &primer_compile::Header { app: "app", experience: "drawn-values", version: 1 },
        )
        .expect("compile");
        let mut session = opened(SRC);
        session.delivery().unwrap().start("opened", 100).unwrap();
        assert_eq!(session.presented_count(), 1);
        let pres = session.presented(0).unwrap().presentation;

        let paywall_comp = session.plan.tables().stack_routes[0].component;
        let card_comp = session
            .plan
            .tables()
            .components
            .iter()
            .enumerate()
            .find_map(|(i, c)| (session.plan.tables().string(c.name) == Some("Card")).then_some(ComponentId(i as u32)))
            .expect("Card component");

        // Presented Paywall reports the exact headline, 2-plan lists, and own state `reversed=false`.
        let pv = session.presentation_values(pres).expect("presentation_values");
        assert_eq!(pv.component, paywall_comp);
        assert_eq!(pv.props[0], Value::text("Ten quiet minutes"));
        assert!(matches!(&pv.props[1], Value::List(items) if items.len() == 2));
        assert_eq!(pv.own, &[Value::Bool(false)]);
        assert_eq!(session.drawn_values(paywall_comp), Some(pv));

        // Nested Card reports the first drawn row's live props and own state.
        let cv = session.drawn_values(card_comp).expect("Card drawn_values");
        assert_eq!(cv.component, card_comp);
        assert_eq!(cv.props, &[Value::text("Yearly")]);
        assert_eq!(cv.own, &[Value::Number(Number::new(0.0).unwrap())]);

        // `drawn_for_rows` reports both rows in drawn order with their evaluated `key=` values.
        let rows = session.drawn_for_rows(pres);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].component, card_comp);
        assert_eq!(rows[0].row_index, 0);
        assert_eq!(rows[0].key, &Value::text("yearly"));
        assert_eq!(rows[1].component, card_comp);
        assert_eq!(rows[1].row_index, 1);
        assert_eq!(rows[1].key, &Value::text("monthly"));
        assert_eq!(session.for_row_key(pres, rows[0].nested_index as usize), Some(&Value::text("yearly")));
        assert_eq!(session.for_row_key(pres, rows[1].nested_index as usize), Some(&Value::text("monthly")));
        assert_eq!(
            session.nested_values(pres, rows[1].nested_index as usize).map(|v| v.props.to_vec()),
            Some(vec![Value::text("Monthly")])
        );

        // Press `flip`: own state updates to `reversed=true` and `drawn_for_rows`
        // reports the reordered keys `["monthly", "yearly"]`.
        session.round(pres, true, &[], &mut |_| true).unwrap();
        let press_path: Vec<Segment> = Vec::new();
        let flip_obj = names.object(paywall_comp, "flip").expect("flip object");
        let (flip_el, flip_pos) = session.plan.made_object(paywall_comp, flip_obj).expect("flip made");
        let flip_before = session.plan.instance_place(flip_el).expect("flip before");
        let base = session
            .device()
            .alive
            .view
            .of(Instance(pres.instance))
            .and_then(|v| v.state.as_ref())
            .and_then(|s| s.made_with)
            .expect("made_with");
        let flip_id = base + flip_before + u64::from(flip_pos);
        session
            .delivery()
            .unwrap()
            .scene_press(pres, PressTarget::Created(flip_id), &press_path, 200)
            .unwrap();

        let pv_after = session.presentation_values(pres).expect("presentation_values after flip");
        assert_eq!(pv_after.own, &[Value::Bool(true)], "own state reflects live flip");
        let rows_after = session.drawn_for_rows(pres);
        assert_eq!(rows_after.len(), 2);
        assert_eq!((rows_after[0].row_index, rows_after[0].key), (0, &Value::text("monthly")));
        assert_eq!((rows_after[1].row_index, rows_after[1].key), (1, &Value::text("yearly")));
    }

    /// When two routes on the same stack draw the same component (`/detail/old`
    /// covered by `/detail/new`), `drawn_values` returns the topmost row's
    /// live props rather than the buried bottom row (`UNIV-8316`).
    #[test]
    fn drawn_values_returns_top_stacked_instance_when_same_component_is_pushed_twice() {
        const SRC: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  detail "/detail/:id"

event client opened()

component Main
  on opened
    start
  action start
    nav = push(push(nav, path("detail", "old")), path("detail", "new"))
  view
    for e in stack(nav) key=e.id
      if e.name == "detail"
        Detail(label=e.params.id)

component Detail
  props
    label: string
  view
    column
      text label id="label"
"##,
        )];
        let mut session = opened(SRC);
        session.delivery().unwrap().start("opened", 100).unwrap();
        assert_eq!(session.presented_count(), 2);
        let old_pres = session.presented(0).unwrap().presentation;
        let new_pres = session.presented(1).unwrap().presentation;
        let detail_comp = session.plan.tables().stack_routes[0].component;

        assert_eq!(
            session.presentation_values(old_pres).map(|v| v.props.to_vec()),
            Some(vec![Value::text("old")])
        );
        assert_eq!(
            session.presentation_values(new_pres).map(|v| v.props.to_vec()),
            Some(vec![Value::text("new")])
        );
        assert_eq!(
            session.drawn_values(detail_comp).map(|v| v.props.to_vec()),
            Some(vec![Value::text("new")]),
            "drawn_values must report the topmost Detail instance, not the buried one"
        );
    }

    /// P1 #2 + P1 #3 on a zero-`.riv` empty surface:
    /// - `surface_active_rows` skips covered sleeping rows (`InstanceView.asleep`)
    ///   so delayed presses targeting a covered row never run its handler.
    /// - `Session::round` routes `OwnedPlayerEvent` command-motion completions
    ///   (`created_id == None`, `listener_target == None`, `#m <def_base> animationend`)
    ///   to the owning nested placed child on the active row.
    #[test]
    fn empty_surface_sleeping_row_ignores_press_and_routes_motion_end() {
        const SLEEP_AND_MOTION_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  home "/"
  detail "/detail"

event client opened()

keyframes pop
  0% opacity=0.2
  100% opacity=1

component Main
  state home_taps = 0
  state anim_ends = 0
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action tap_home
    home_taps = home_taps + 1
  action open_detail
    nav = push(nav, path("detail"))
  action on_anim_end
    anim_ends = anim_ends + 1
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(bump=tap_home, go_detail=open_detail) presentation="cover"
      if e.name == "detail"
        Detail(on_end=on_anim_end) presentation="none"

component Badge
  props
    on_end: action
  view
    box id="badge_box" width=100 height=40 background-color="#336699" animation="pop 200ms linear" animationend=on_end
      text "Pop"

component Home
  props
    bump: action
    go_detail: action
  view
    column id="home_root"
      button id="home_bump" press=bump
        text "Bump"
      button id="open_detail" press=go_detail
        text "Open"

component Detail
  props
    on_end: action
  view
    column id="detail_root"
      Badge(on_end=on_end)
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            SLEEP_AND_MOTION_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "empty-sleep-motion", version: 1 },
        )
        .unwrap_or_else(|refused| panic!("{refused:#?}"));
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("plan encodes");
        let (mut session, _) = Session::open(&plan_bytes).expect("session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;
        session.round(home, true, &[], &mut |_| true).unwrap();

        let comp_id = |name: &str| -> ComponentId {
            plan.tables()
                .components
                .iter()
                .enumerate()
                .find_map(|(i, c)| (plan.tables().string(c.name) == Some(name)).then(|| ComponentId(u32::try_from(i).unwrap())))
                .expect(name)
        };
        let created_id_of = |s: &Session, pres: Presentation, comp: ComponentId, elem: &str| -> u64 {
            let obj = names.object(comp, elem).expect("object id");
            let base = s.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
            let elem_id = s
                .plan
                .instance_content(comp)
                .iter()
                .copied()
                .find(|&el| s.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(obj)))
                .expect("element id");
            base + s.plan.instance_place(elem_id).expect("place")
        };
        let slot_idx = |name: &str| -> usize {
            plan.tables().slots.iter().position(|s| plan.tables().string(s.name) == Some(name)).expect(name)
        };
        let slot_val = |s: &Session, slot: usize| s.device().alive.copy.as_ref().unwrap().state().slots()[slot].clone();
        let home_taps = slot_idx("home_taps");
        let anim_ends = slot_idx("anim_ends");

        let home_comp = comp_id("Home");
        let home_bump_id = created_id_of(&session, home, home_comp, "home_bump");
        let open_detail_id = created_id_of(&session, home, home_comp, "open_detail");

        // Push Detail (presentation="cover" -> covers Home, setting Home.asleep = true).
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_detail_id), &[], 200).unwrap();
        assert_eq!(session.presented_count(), 2);
        let detail = session.presented(1).unwrap().presentation;
        assert_eq!(session.write_phase(detail, Phase::Entering), Ok(false));
        session.round(home, true, &[], &mut |_| true).unwrap();
        assert!(
            session.device().alive.view.of(Instance(home.instance)).unwrap().asleep,
            "Home must be marked asleep once covered by Detail"
        );

        // P1 #2: Delayed press targeting covered sleeping Home's button must be ignored!
        session.delivery().unwrap().scene_press(home, PressTarget::Created(home_bump_id), &[], 300).unwrap();
        assert_eq!(
            slot_val(&session, home_taps),
            primer_plan::Value::Number(Number::new(0.0).unwrap()),
            "covered sleeping row must ignore delayed scene_press"
        );
        let delayed = Reported::press(PressTarget::Created(home_bump_id), Vec::new());
        session.round(home, true, &[delayed], &mut |_| true).unwrap();
        assert_eq!(
            slot_val(&session, home_taps),
            primer_plan::Value::Number(Number::new(0.0).unwrap()),
            "covered sleeping row must ignore delayed Reported::press"
        );

        // P1 #3: Command-motion completion (`created_id: None`, `#m <def_base> <orig>`)
        // from Detail's placed child `Badge` routes cleanly through `Session::round`!
        let detail_view = session.device().alive.view.of(Instance(detail.instance)).expect("detail view");
        let def_base = detail_view
            .nested
            .iter()
            .flat_map(|n| n.state.live_motions.iter().flatten())
            .map(|lm| lm.def_base)
            .next()
            .expect("Badge must have a live motion with def_base");
        let badge_comp = comp_id("Badge");
        let orig_event = session
            .plan
            .tables()
            .engine_events
            .iter()
            .find(|row| row.component == badge_comp)
            .and_then(|row| session.plan.tables().string(row.event))
            .expect("Badge animationend engine event")
            .to_owned();
        let prefixed = format!("#m {def_base} {orig_event}");
        let motion_report = Reported {
            listener_target: None,
            created_id: None,
            event: Some(&prefixed),
            path: Vec::new(),
            text: None,
            script_event: None,
        };
        session.round(home, true, &[motion_report], &mut |_| true).unwrap();
        assert_eq!(
            slot_val(&session, anim_ends),
            primer_plan::Value::Number(Number::new(1.0).unwrap()),
            "empty-surface rounded() must route `#m <def_base>` command-motion completion to Badge"
        );
    }

    /// P1 #1: `presentation="move"` with a `transferable` component chooses
    /// `RowStep::FadeCarrying` and carries modified state across forward and
    /// back navigation on a zero-`.riv` empty surface without `PageAddress`.
    #[test]
    fn empty_surface_move_carry_preserves_transferable_state() {
        const MOVE_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  plans "/"
  checkout "/checkout"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("plans"))
  action next
    nav = push(nav, path("checkout"))
  action go_back
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=next) presentation="cover"
      if e.name == "checkout"
        Checkout(back=go_back) presentation="custom"

component Progress transferable
  state taps = 0
  action tap
    taps = taps + 1
  view
    button id="progress_tap" press=tap height=48 background-color="#C05020"
      text `${taps} taps` id="progress_count" color="#FFFFFF" font-size=16

component Plans
  props
    next: action
  view
    column width=390 height=844
      Progress id="progress" shared-element="progress" width=140
      button id="next_btn" press=next width=200 height=48
        text "Next"

component Checkout
  props
    back: action
  view
    column width=390 height=844
      Progress id="progress" shared-element="progress" width=240
      button id="back_btn" press=back width=200 height=48
        text "Back"
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            MOVE_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "empty-move-carry", version: 1 },
        )
        .unwrap_or_else(|refused| panic!("{refused:#?}"));
        assert!(scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes for presentation=\"move\"");
        assert!(
            plan.tables().shared_elements.iter().any(|r| r.transferable.is_some()),
            "compiled scene must record transferable shared elements: {:?}",
            plan.tables().shared_elements
        );
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("plan encodes");
        let (mut session, _) = Session::open(&plan_bytes).expect("session opens");
        session.delivery().unwrap().start("started", 100).unwrap();
        let plans = session.presented(0).unwrap().presentation;
        session.round(plans, true, &[], &mut |_| true).unwrap();

        let comp_id = |name: &str| -> ComponentId {
            plan.tables()
                .components
                .iter()
                .enumerate()
                .find_map(|(i, c)| (plan.tables().string(c.name) == Some(name)).then(|| ComponentId(u32::try_from(i).unwrap())))
                .expect(name)
        };
        let plans_comp = comp_id("Plans");
        let progress_comp = comp_id("Progress");

        // Tap Progress inside Plans: taps 0 -> 1.
        let progress_tap_obj = names.object(progress_comp, "progress_tap").expect("progress_tap");
        let progress_elem = plan
            .instance_content(progress_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(progress_tap_obj)))
            .expect("progress_tap elem");
        let plans_view = session.device().alive.view.of(Instance(plans.instance)).unwrap();
        let progress_base = plans_view.nested[0].state.made_with.unwrap();
        let progress_tap_id = progress_base + plan.instance_place(progress_elem).unwrap();
        session.delivery().unwrap().scene_press(plans, PressTarget::Created(progress_tap_id), &[], 150).unwrap();
        session.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(
            session.device().alive.view.of(Instance(plans.instance)).unwrap().nested[0].state.slots[0],
            primer_plan::Value::Number(Number::new(1.0).unwrap()),
            "Progress taps incremented to 1 on Plans"
        );

        // Push Checkout (presentation="move").
        let next_obj = names.object(plans_comp, "next_btn").expect("next_btn");
        let next_elem = plan
            .instance_content(plans_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(next_obj)))
            .expect("next_btn elem");
        let next_id = session.device().alive.view.of(Instance(plans.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap()
            + plan.instance_place(next_elem).unwrap();
        session.delivery().unwrap().scene_press(plans, PressTarget::Created(next_id), &[], 200).unwrap();
        let checkout = session.presented(1).unwrap().presentation;
        assert_eq!(session.write_phase(checkout, Phase::Entering), Ok(true));
        assert!(
            matches!(session.row_step(checkout), Ok(RowStep::Move { length_ms, .. }) if length_ms > 0),
            "row_step on empty surface must report non-zero Move step, got: {:?}",
            session.row_step(checkout)
        );
        session.round(plans, true, &[], &mut |_| true).unwrap();
        session.delivery().unwrap().row_begun(checkout, 250).unwrap();
        session.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(
            session.device().alive.view.of(Instance(checkout.instance)).unwrap().nested[0].state.slots[0],
            primer_plan::Value::Number(Number::new(1.0).unwrap()),
            "Progress taps must be carried to Checkout (1, not 0)"
        );
    }

    /// Round 2 P2 #2 (UNIV-8281): `start_with_trigger` steps on `Side::Server`
    /// when starting a server event, so client-only actions (pushing a page)
    /// are owed under server run-or-owe rules rather than executed on the
    /// server, and only present once the client receives it via `arrive`.
    #[test]
    fn server_start_steps_on_server_side_and_owes_client_presentation() {
        let mut session = opened(&[(
            "main.pr",
            r#"routes nav
  promo "/promo"

event server promoted(next_tier: string)

component App
  state tier = ""

  on promoted
    start

  task show_when_here  when here and tier != ""
    change(open_promo)

  action start(next_tier: string)
    tier = next_tier

  action open_promo
    nav = push(nav, path("promo"))

  view
    for e in stack(nav) key=e.id
      Promo(tier=tier)  presentation="cover"

component Promo
  props
    tier: string
  view
    text tier
"#,
        )]);
        session
            .delivery()
            .unwrap()
            .start_with_values_on_side("promoted", primer_plan::Place::Server, &[primer_plan::Value::text("gold")], 1_000)
            .expect("server event starts");
        assert_eq!(
            session.presented_count(),
            0,
            "server-side start must owe client-only page push rather than presenting on Side::Server"
        );
        assert!(
            session.rows().iter().any(|row| matches!(row, Row::HandOver)),
            "server-side start with owed client work offers HandOver: {:?}",
            session.rows()
        );
        // Once the client receives the offered record via `arrive`, the owed push runs.
        session.delivery().unwrap().arrive(1_000).expect("client arrives");
        assert_eq!(session.presented_count(), 1, "client arrival executes owed page push");
    }

    #[test]
    fn runtime_image_string_surfaces_runtime_image_assets_and_command_writes() {
        let source = r#"
routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state mine: string = ""
  action load_first
    mine = "https://cdn.nuxie.io/gen/sticker-1.png"
  action load_second
    mine = "https://cdn.nuxie.io/gen/sticker-2.png"
  action clear_pic
    mine = ""
  view
    column
      image mine id="pic" width=200 height=200 fit="cover"
      button id="b1" press=load_first
        text "First"
      button id="b2" press=load_second
        text "Second"
      button id="b3" press=clear_pic
        text "Clear"
"#;
        let (plan, names, scene) = primer_compile::compile_with_scene(
            &[("main.pr", source)],
            "main",
            &primer_compile::Header { app: "app", experience: "runtime-image", version: 1 },
        )
        .unwrap_or_else(|refused| panic!("{refused:#?}"));
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("plan encodes");
        let (mut session, _) = Session::open(&plan_bytes).expect("open");
        assert!(session.assets().iter().all(|a| !matches!(a, SceneAsset::Picture { .. })));
        assert!(session.runtime_image_assets().is_empty());

        session.delivery().unwrap().online(true, 50).unwrap();
        session.delivery().unwrap().start("started", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;
        // Initial empty string clears the image and records zero runtime image URLs.
        assert!(session.runtime_image_assets().is_empty());
        let mut initial_ops = Vec::new();
        session.round(home, true, &[], &mut |op| {
            initial_ops.push(op.clone());
            true
        }).unwrap();
        assert!(initial_ops.iter().any(|op| matches!(op, Operation::Commands { buffer, .. } if !buffer.is_empty())));

        let home_comp = session.plan.tables().stack_routes[0].component;
        let created_id_of = |s: &Session, pres: Presentation, comp: ComponentId, id_name: &str| -> u64 {
            let obj = names.object(comp, id_name).expect("object");
            let (element, pos) = s.plan.made_object(comp, obj).expect("command-made");
            let before = s.plan.instance_place(element).expect("instance place");
            let inst_view = s.device().alive.view.of(Instance(pres.instance)).expect("inst view");
            let base = inst_view.state.as_ref().and_then(|st| st.made_with).expect("made_with");
            base + before + u64::from(pos)
        };

        let b1 = created_id_of(&session, home, home_comp, "b1");
        let b2 = created_id_of(&session, home, home_comp, "b2");
        let b3 = created_id_of(&session, home, home_comp, "b3");

        // Pressing b1 sets mine to sticker-1.png: surfaced immediately before round().
        session.delivery().unwrap().scene_press(home, PressTarget::Created(b1), &[], 200).unwrap();
        assert_eq!(session.runtime_image_assets(), &["https://cdn.nuxie.io/gen/sticker-1.png".to_owned()]);
        let mut ops1 = Vec::new();
        session.round(home, true, &[], &mut |op| {
            ops1.push(op.clone());
            true
        }).unwrap();
        assert!(ops1.iter().any(|op| matches!(op, Operation::Commands { buffer, .. } if !buffer.is_empty())));

        // Pressing b2 sets mine to sticker-2.png: appended in discovery order.
        session.delivery().unwrap().scene_press(home, PressTarget::Created(b2), &[], 300).unwrap();
        assert_eq!(
            session.runtime_image_assets(),
            &[
                "https://cdn.nuxie.io/gen/sticker-1.png".to_owned(),
                "https://cdn.nuxie.io/gen/sticker-2.png".to_owned(),
            ]
        );
        session.round(home, true, &[], &mut |_| true).unwrap();

        // Pressing b3 clears mine to "" and pressing b1 again does not duplicate sticker-1.png.
        session.delivery().unwrap().scene_press(home, PressTarget::Created(b3), &[], 400).unwrap();
        session.round(home, true, &[], &mut |_| true).unwrap();
        session.delivery().unwrap().scene_press(home, PressTarget::Created(b1), &[], 500).unwrap();
        assert_eq!(
            session.runtime_image_assets(),
            &[
                "https://cdn.nuxie.io/gen/sticker-1.png".to_owned(),
                "https://cdn.nuxie.io/gen/sticker-2.png".to_owned(),
            ]
        );

        // When a static `SceneAsset::Picture` already covers the same address,
        // `Session::open` indexes it in `static_pictures` and excludes it from
        // `runtime_image_assets()` in O(1).
        let mut tables_with_static = plan.tables().clone();
        tables_with_static.assets.push(SceneAsset::Picture {
            path: "https://cdn.nuxie.io/gen/sticker-1.png".to_owned(),
            width: 0,
            height: 0,
        });
        let plan_with_static_bytes = primer_plan::encode_plan(&tables_with_static).expect("plan encode");
        let (mut session2, _) = Session::open(&plan_with_static_bytes).expect("open with static");
        session2.delivery().unwrap().online(true, 50).unwrap();
        session2.delivery().unwrap().start("started", 100).unwrap();
        let home2 = session2.presented(0).unwrap().presentation;
        session2.round(home2, true, &[], &mut |_| true).unwrap();
        let b1_2 = created_id_of(&session2, home2, home_comp, "b1");
        let b2_2 = created_id_of(&session2, home2, home_comp, "b2");
        session2.delivery().unwrap().scene_press(home2, PressTarget::Created(b1_2), &[], 200).unwrap();
        assert!(session2.runtime_image_assets().is_empty(), "static picture must be excluded from runtime_image_assets");
        session2.delivery().unwrap().scene_press(home2, PressTarget::Created(b2_2), &[], 300).unwrap();
        assert_eq!(
            session2.runtime_image_assets(),
            &["https://cdn.nuxie.io/gen/sticker-2.png".to_owned()]
        );
    }

    /// Parse `(tag, first_ref_id, second_ref_id)` records from encoded `NXCB`
    /// `Operation::Commands` buffers for causal-order assertions.
    fn decode_command_tags_and_refs(ops: &[Operation]) -> Vec<(u16, u64, u64)> {
        let mut out = Vec::new();
        for op in ops {
            let Operation::Commands { buffer, .. } = op else { continue };
            assert!(buffer.len() >= 24 && &buffer[0..4] == b"NXCB", "valid NXCB header");
            let mut at = 24usize;
            while at + 8 <= buffer.len() {
                let tag = u16::from_le_bytes([buffer[at], buffer[at + 1]]);
                let len = u32::from_le_bytes([buffer[at + 4], buffer[at + 5], buffer[at + 6], buffer[at + 7]]) as usize;
                assert!(len >= 8 && at + len <= buffer.len(), "valid NXCB record len");
                let body = &buffer[at + 8..at + len];
                let (first_id, second_id) = match tag {
                    // TAG_CREATE: [id: u64, kind: u16, 0u16, parent: Reference, after: Reference]
                    1 if body.len() >= 8 => (u64::from_le_bytes(body[0..8].try_into().unwrap()), 0),
                    // TAG_DROP (3) / TAG_MOVE (4): [ref1: Reference(kind: u32, id: u64), ref2: Reference, ...]
                    3 | 4 if body.len() >= 12 => {
                        let a = u64::from_le_bytes(body[4..12].try_into().unwrap());
                        let b = if body.len() >= 24 {
                            u64::from_le_bytes(body[16..24].try_into().unwrap())
                        } else {
                            0
                        };
                        (a, b)
                    }
                    // TAG_PLAY (5): [motion: u64, definition: Reference(kind: u32, id: u64), ...]
                    5 if body.len() >= 20 => (
                        u64::from_le_bytes(body[0..8].try_into().unwrap()),
                        u64::from_le_bytes(body[12..20].try_into().unwrap()),
                    ),
                    // TAG_END (6): [motion: u64]
                    6 if body.len() >= 8 => (u64::from_le_bytes(body[0..8].try_into().unwrap()), 0),
                    // TAG_PLAY_FOLLOW (7): [motion: u64, source: Reference, definition: Reference, ...]
                    7 if body.len() >= 32 => (
                        u64::from_le_bytes(body[0..8].try_into().unwrap()),
                        u64::from_le_bytes(body[24..32].try_into().unwrap()),
                    ),
                    // TAG_SLEEP (12): [asleep: u32, count: u32, ref0: Reference(kind: u32, id: u64), ...]
                    12 if body.len() >= 20 => (
                        u64::from(u32::from_le_bytes(body[0..4].try_into().unwrap())),
                        u64::from_le_bytes(body[12..20].try_into().unwrap()),
                    ),
                    _ => (0, 0),
                };
                out.push((tag, first_id, second_id));
                at += len;
            }
        }
        out
    }

    /// UNIV-8305 r4 P1 #1 + r5 P2 #2 & P2 #3:
    /// - Parentless definitions (`shared_defs`, `motion_defs`) created by an
    ///   in-scene row on a shared empty surface are emitted on the native
    ///   page's mounted bottom row (`Home`) and stored ONLY on `Home` (zero
    ///   duplication onto in-scene rows, preserving `MAX_VIEW_SIZE`).
    /// - Popping an unmounted `Detail` before its first mount round preserves
    ///   `Home`'s `Create` writes so re-pushing and mounting `Detail` applies
    ///   `Create(def_base)` before `Detail`'s `Play`.
    /// - Pushing TWO concurrently pending in-scene rows (`DetailA`, `DetailB`)
    ///   before either mounts reuses the exact same single parentless def IDs
    ///   with zero duplicate `Create`s!
    #[test]
    fn empty_surface_pop_before_mount_and_concurrent_pending_rows_share_bottom_defs() {
        const POP_BEFORE_MOUNT_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  home "/"
  detail "/detail"

event client opened()

keyframes pulse
  0% opacity=0.4
  100% opacity=1

component Main
  state auto_close = false
  on opened
    begin
  task pop_timer when auto_close
    after(10ms, do_pop)
  action begin
    nav = push(nav, path("home"))
  action do_push_auto
    auto_close = true
    nav = push(nav, path("detail"))
  action do_push_two
    nav = push(push(nav, path("detail")), path("detail"))
  action do_push
    nav = push(nav, path("detail"))
  action do_pop
    auto_close = false
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(push_auto=do_push_auto, push_two=do_push_two, push_detail=do_push) presentation="cover"
      if e.name == "detail"
        Detail(go_back=do_pop) presentation="none"

component Home
  props
    push_auto: action
    push_two: action
    push_detail: action
  view
    column width=390 height=844 background-color="#FFFFFF"
      button id="open_auto_btn" press=push_auto width=160 height=48 background-color="#2563EB"
        text "Open Auto" font-size=16 color="#FFFFFF"
      button id="open_two_btn" press=push_two width=160 height=48 background-color="#2563EB"
        text "Open Two" font-size=16 color="#FFFFFF"
      button id="open_btn" press=push_detail width=160 height=48 background-color="#2563EB"
        text "Open" font-size=16 color="#FFFFFF"

component Detail
  props
    go_back: action
  state active = false
  view
    column width=390 height=844 background-color="#F8FAFC"
      box width=120 height=48 background-color=(active ? "#22C55E" : "#3B82F6") transition="background-color 200ms ease-out" animation="pulse 300ms linear"
      button id="back_btn" press=go_back width=160 height=48 background-color="#DC2626"
        text "Back" font-size=16 color="#FFFFFF"
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            POP_BEFORE_MOUNT_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "pop-before-mount", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{r:#?}"));
        let (mut session, _) = Session::open(
            &primer_plan::encode_plan(plan.tables()).unwrap(),
        )
        .expect("empty-surface session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;
        session.round(home, true, &[], &mut |_| true).unwrap();
        let home_state = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap();
        assert!(home_state.motion_defs.is_empty() && home_state.shared_defs.is_empty());

        let comp_id = |name: &str| -> ComponentId {
            plan.tables()
                .components
                .iter()
                .enumerate()
                .find_map(|(i, c)| (plan.tables().string(c.name) == Some(name)).then(|| ComponentId(u32::try_from(i).unwrap())))
                .expect(name)
        };
        let home_comp = comp_id("Home");
        let detail_comp = comp_id("Detail");
        let created_id_of = |session: &Session, pres: Presentation, comp: ComponentId, obj_name: &str| -> u64 {
            let obj = names.object(comp, obj_name).expect(obj_name);
            let elem = plan
                .instance_content(comp)
                .iter()
                .copied()
                .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(obj)))
                .expect(obj_name);
            session.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap()
                + plan.instance_place(elem).unwrap()
        };
        let open_auto_id = created_id_of(&session, home, home_comp, "open_auto_btn");
        let open_two_id = created_id_of(&session, home, home_comp, "open_two_btn");
        let open_id = created_id_of(&session, home, home_comp, "open_btn");

        // 1. Push Detail1 (unmounted!) and immediately pop Detail1 via timer wake before write_phase/round.
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_auto_id), &[], 110).unwrap();
        assert_eq!(session.presented_count(), 2);
        let detail1 = session.presented(1).unwrap().presentation;
        let detail1_state = session.device().alive.view.of(Instance(detail1.instance)).unwrap().state.as_ref().unwrap();
        assert!(
            detail1_state.motion_defs.is_empty() && detail1_state.shared_defs.is_empty(),
            "in-scene row must not duplicate parentless defs onto its own ComponentView"
        );
        let home_state = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap();
        let def_base = home_state.motion_defs[0].1;
        let shared_def_id = home_state.shared_defs[0].1;

        let wake_at = session.wake_asked().expect("pop_timer wake");
        session.delivery().unwrap().wake(wake_at).unwrap();
        assert_eq!(session.presented_count(), 1);

        // 2. Push Detail2 and mount it: Home's retained Create writes for `def_base` and
        // `shared_def_id` MUST execute BEFORE Detail2's Play (TAG_CREATE = 1, TAG_PLAY = 5).
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_id), &[], 130).unwrap();
        let detail2 = session.presented(1).unwrap().presentation;
        let detail2_live_base = session.device().alive.view.of(Instance(detail2.instance)).unwrap().state.as_ref().unwrap().live_motions[0]
            .as_ref()
            .unwrap()
            .def_base;
        assert_eq!(detail2_live_base, def_base, "Detail2 reuses the single bottom-row motion def");
        assert_eq!(session.write_phase(detail2, Phase::Entering), Ok(false));
        let mut applied_mount = Vec::new();
        session
            .round(home, true, &[], &mut |op| {
                applied_mount.push(op.clone());
                true
            })
            .unwrap();
        let cmds = decode_command_tags_and_refs(&applied_mount);
        let create_motion = cmds.iter().position(|&(tag, id, _)| tag == 1 && id == def_base).expect("Create for motion def_base");
        let create_shared = cmds.iter().position(|&(tag, id, _)| tag == 1 && id == shared_def_id).expect("Create for shared_def");
        let play_pos = cmds.iter().position(|&(tag, _, _)| tag == 5).expect("Play for Detail2 motion");
        assert!(
            create_motion < play_pos && create_shared < play_pos,
            "bottom-row def Creates ({create_motion}, {create_shared}) must precede Detail2 Play ({play_pos})"
        );
        // Settle must accept the shared-surface view with zero size growth or dropped rows.
        let settled = settle(&plan, session.device().alive.copy.as_ref().unwrap(), session.device().alive.view.clone());
        assert_eq!(settled, session.device().alive.view, "shared-surface view settles cleanly");

        // 3. Pop Detail2, then push TWO concurrently pending rows (`DetailA`, `DetailB`) in one step
        // before either mounts: zero duplicate parentless defs created!
        let back_id = created_id_of(&session, detail2, detail_comp, "back_btn");
        session.delivery().unwrap().scene_press(home, PressTarget::Created(back_id), &[], 140).unwrap();
        session.left(detail2).unwrap();
        session.round(home, true, &[], &mut |_| true).unwrap();

        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_two_id), &[], 150).unwrap();
        assert_eq!(session.presented_count(), 3);
        let detail_a = session.presented(1).unwrap().presentation;
        let detail_b = session.presented(2).unwrap().presentation;
        let home_state = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap();
        assert_eq!(home_state.shared_defs.len(), 1, "concurrent pending rows share 1 shared_def");
        assert_eq!(home_state.motion_defs.len(), 1, "concurrent pending rows share 1 non-event motion_def");
        for pres in [detail_a, detail_b] {
            let st = session.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap();
            assert!(st.shared_defs.is_empty() && st.motion_defs.is_empty(), "in-scene row keeps empty def caches");
            assert_eq!(st.live_motions[0].as_ref().unwrap().def_base, def_base, "both pending rows reference bottom def_base");
        }
        let settled_two = settle(&plan, session.device().alive.copy.as_ref().unwrap(), session.device().alive.view.clone());
        assert_eq!(settled_two, session.device().alive.view, "two concurrent in-scene rows settle cleanly");
    }

    /// UNIV-8305 r6/r7 P1: With `Home` mounted on a zero-`.riv` empty surface,
    /// queueing two identical animated in-scene `Detail` rows and calling
    /// `write_phase` ONLY for `Detail #2` before `Detail #1` must pre-flush
    /// `Detail #1` (keeping it asleep) strictly BEFORE `Detail #2` so:
    /// - Engine ID allocations (`Create`, `Play`, `PlayFollow`) stay strictly
    ///   ascending across ALL rounds with zero duplicate `Create`s;
    /// - Subsequently calling `write_phase(Detail #1)` and rounding `Home`
    ///   emits ZERO duplicate or out-of-order `Create`s and lets `Detail #1`
    ///   wake and respond after `Detail #2` pops;
    /// - Popping a pre-flushed still-waiting `Detail #1` without ever calling
    ///   `write_phase(Detail #1)` tears down its pre-flushed root cleanly with
    ///   zero duplicate `Create`s.
    #[test]
    fn empty_surface_out_of_order_write_phase_flushes_waiting_sibling_parentless_defs() {
        const TWO_WAITING_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  home "/"
  detail "/detail"

event client opened()

keyframes pulse
  0% opacity=0.4
  100% opacity=1

component Main
  state pop_waiting = false
  on opened
    begin
  task pop_timer when pop_waiting
    after(10ms, finish_pop_waiting)
  action begin
    nav = push(nav, path("home"))
  action do_push_two
    nav = push(push(nav, path("detail")), path("detail"))
  action do_pop
    nav = back(nav)
  action do_pop_and_arm
    pop_waiting = true
    nav = back(nav)
  action finish_pop_waiting
    pop_waiting = false
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(push_two=do_push_two) presentation="cover"
      if e.name == "detail"
        Detail(go_back=do_pop, go_back_arm=do_pop_and_arm) presentation="none"

component Home
  props
    push_two: action
  view
    column width=390 height=844 background-color="#FFFFFF"
      button id="open_two_btn" press=push_two width=160 height=48 background-color="#2563EB"
        text "Open Two" font-size=16 color="#FFFFFF"

component Detail
  props
    go_back: action
    go_back_arm: action
  state active = false
  view
    column width=390 height=844 background-color="#F8FAFC"
      box width=120 height=48 background-color=(active ? "#22C55E" : "#3B82F6") transition="background-color 200ms ease-out" animation="pulse 300ms linear"
      button id="back_btn" press=go_back width=160 height=48 background-color="#DC2626"
        text "Back" font-size=16 color="#FFFFFF"
      button id="back_arm_btn" press=go_back_arm width=160 height=48 background-color="#7C3AED"
        text "Back Arm" font-size=16 color="#FFFFFF"
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            TWO_WAITING_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "out-of-order-write-phase", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{r:#?}"));
        let (mut session, _) = Session::open(
            &primer_plan::encode_plan(plan.tables()).unwrap(),
        )
        .expect("empty-surface session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;

        // Track the simulated runtime IdMark across EVERY round on Home:
        // every Create (1), Play (5), and PlayFollow (7) must strictly advance mark.
        let mut mark: u64 = 0;
        let mut created_set: BTreeSet<u64> = BTreeSet::new();
        let apply_checked = |session: &mut Session, mark: &mut u64, created_set: &mut BTreeSet<u64>| -> Vec<(u16, u64, u64)> {
            let mut ops = Vec::new();
            session
                .round(home, true, &[], &mut |op| {
                    ops.push(op.clone());
                    true
                })
                .expect("round succeeds");
            let cmds = decode_command_tags_and_refs(&ops);
            for &(tag, first_id, second_id) in &cmds {
                if matches!(tag, 1 | 5 | 7) {
                    assert!(
                        first_id > *mark,
                        "engine ID mark violation: tag={tag} id={first_id} <= mark={} in {cmds:?}",
                        *mark
                    );
                    *mark = first_id;
                    if tag == 1 {
                        assert!(created_set.insert(first_id), "duplicate Create id={first_id}");
                    } else {
                        assert!(created_set.contains(&second_id), "Play/PlayFollow references uncreated def {second_id}");
                    }
                }
            }
            cmds
        };

        apply_checked(&mut session, &mut mark, &mut created_set);

        let comp_id = |name: &str| -> ComponentId {
            plan.tables()
                .components
                .iter()
                .enumerate()
                .find_map(|(i, c)| (plan.tables().string(c.name) == Some(name)).then(|| ComponentId(u32::try_from(i).unwrap())))
                .expect(name)
        };
        let home_comp = comp_id("Home");
        let detail_comp = comp_id("Detail");
        let created_id_of = |session: &Session, pres: Presentation, comp: ComponentId, obj_name: &str| -> u64 {
            let obj = names.object(comp, obj_name).expect(obj_name);
            let elem = plan
                .instance_content(comp)
                .iter()
                .copied()
                .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(obj)))
                .expect(obj_name);
            session.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap()
                + plan.instance_place(elem).unwrap()
        };
        let open_two_id = created_id_of(&session, home, home_comp, "open_two_btn");

        // --- Subcase A (r7 P1): Release Detail #2 first, THEN release Detail #1 ---
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_two_id), &[], 110).unwrap();
        assert_eq!(session.presented_count(), 3);
        let detail1 = session.presented(1).unwrap().presentation;
        let detail2 = session.presented(2).unwrap().presentation;
        let home_state = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap();
        let def_base = home_state.motion_defs[0].1;
        let shared_def_id = home_state.shared_defs[0].1;

        assert_eq!(session.write_phase(detail2, Phase::Entering), Ok(false));
        let cmds_d2 = apply_checked(&mut session, &mut mark, &mut created_set);
        assert!(created_set.contains(&shared_def_id) && created_set.contains(&def_base));
        assert!(cmds_d2.iter().any(|&(tag, _, _)| tag == 5), "Detail #2 Play runs cleanly");

        // Now release Detail #1 via `write_phase(detail1)` and round Home:
        // ZERO duplicate Creates and ZERO out-of-order IDs below mark!
        assert_eq!(session.write_phase(detail1, Phase::Entering), Ok(false));
        let cmds_d1 = apply_checked(&mut session, &mut mark, &mut created_set);
        assert!(
            cmds_d1.iter().all(|&(tag, _, _)| tag != 1),
            "releasing already-pre-flushed Detail #1 must emit zero duplicate Creates: {cmds_d1:?}"
        );

        // Pop Detail #2 -> Detail #1 wakes cleanly and responds to back_btn.
        let back2_id = created_id_of(&session, detail2, detail_comp, "back_btn");
        session.delivery().unwrap().scene_press(home, PressTarget::Created(back2_id), &[], 120).unwrap();
        session.left(detail2).unwrap();
        let wake_d1_cmds = apply_checked(&mut session, &mut mark, &mut created_set);
        assert!(
            wake_d1_cmds.iter().any(|&(tag, asleep, _)| tag == 12 && asleep == 0),
            "popping Detail #2 wakes pre-flushed Detail #1: {wake_d1_cmds:?}"
        );
        let back1_id = created_id_of(&session, detail1, detail_comp, "back_btn");
        session.delivery().unwrap().scene_press(home, PressTarget::Created(back1_id), &[], 130).unwrap();
        session.left(detail1).unwrap();
        apply_checked(&mut session, &mut mark, &mut created_set);
        assert_eq!(session.presented_count(), 1, "back to Home cleanly");

        // --- Subcase B: Release Detail #2 first, pop Detail #2, then pop still-waiting Detail #1 ---
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_two_id), &[], 200).unwrap();
        assert_eq!(session.presented_count(), 3);
        let detail3 = session.presented(1).unwrap().presentation;
        let detail4 = session.presented(2).unwrap().presentation;
        let detail3_root = session.device().alive.view.of(Instance(detail3.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();

        assert_eq!(session.write_phase(detail4, Phase::Entering), Ok(false));
        apply_checked(&mut session, &mut mark, &mut created_set);
        let back4_arm_id = created_id_of(&session, detail4, detail_comp, "back_arm_btn");
        session.delivery().unwrap().scene_press(home, PressTarget::Created(back4_arm_id), &[], 210).unwrap();
        session.left(detail4).unwrap();
        apply_checked(&mut session, &mut mark, &mut created_set);
        assert_eq!(session.presented_count(), 2, "Detail #4 popped, Detail #3 still waiting");

        // Pop still-waiting Detail #3 via timer wake without calling write_phase(detail3):
        // emits teardown Drop for Detail #3's pre-flushed root and zero duplicate Creates!
        let wake_at = session.wake_asked().expect("pop_timer wake");
        session.delivery().unwrap().wake(wake_at).unwrap();
        assert_eq!(session.presented_count(), 1, "still-waiting Detail #3 popped");
        let teardown_cmds = apply_checked(&mut session, &mut mark, &mut created_set);
        assert!(
            teardown_cmds.iter().any(|&(tag, id, _)| tag == 3 && id == detail3_root),
            "popping pre-flushed still-waiting Detail #3 must tear down its root {detail3_root}: {teardown_cmds:?}"
        );
        assert!(
            session.surface_orphaned_defs.get(&home.instance).is_none_or(Vec::is_empty),
            "no orphaned defs left behind"
        );
    }

    /// UNIV-8305 r7 P2 #1: `Play` / `PlayFollow` `motion` IDs advance the
    /// engine's monotonic ID mark alongside `Create`. When a rootless animated
    /// row remounts with ZERO `Create`s — emitting ONLY `Play(motion=M, def=D0)`
    /// where `M` exceeds an earlier popped-before-mount row's orphaned
    /// definition `D1` — `apply_page` must flush `Create(D1)` BEFORE `Play(M)`
    /// so engine ID allocations stay strictly ascending and a later row reusing
    /// `D1` never hits `IdNotAboveMark`.
    #[test]
    fn empty_surface_play_motion_allocation_flushes_earlier_orphaned_def() {
        use primer_plan::{Builder, Does, ElementAt, MadeMotionPart, MadeObject, MotionTarget, ObjectId, Place, Presentation as RoutePres, Provides, Seat, TaskSchedule};

        let mut b = Builder::new("app", "play-mark-flush", 1);
        let bool_ty = b.boolean();
        let s_pop_flag = b.slot("pop_flag", bool_ty, |e| {
            e.boolean(false);
        });
        let home_c = b.component("Home");
        let p_push_rootless = b.action_prop(home_c, "push_rootless", &[]);
        let p_push_detail = b.action_prop(home_c, "push_detail", &[]);
        let home_root = b.object(home_c, "home_root");
        let btn_rootless = b.object(home_c, "btn_rootless");
        let btn_detail = b.object(home_c, "btn_detail");
        b.element(
            home_c,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[
                MadeObject { kind: 409, parent: None, object: Some(home_root), constants: &[] },
                MadeObject { kind: 409, parent: Some(0), object: Some(btn_rootless), constants: &[] },
                MadeObject { kind: 409, parent: Some(0), object: Some(btn_detail), constants: &[] },
            ],
        );

        // Rootless animated component: ZERO elements, 1 motion (no targets).
        // First mount creates its motion_def; subsequent mounts emit ONLY `Play(motion=M, def=cached)`.
        let rootless_c = b.component("Rootless");
        b.motion(
            rootless_c,
            None,
            &[MadeMotionPart { kind: 53, constants: &[] }],
            0,
            &[],
            &[],
            false,
        );

        let detail_c = b.component("Detail");
        let detail_root = b.object(detail_c, "detail_root");
        let detail_el = b.element(
            detail_c,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[MadeObject { kind: 409, parent: None, object: Some(detail_root), constants: &[] }],
        );
        b.motion(
            detail_c,
            None,
            &[MadeMotionPart { kind: 53, constants: &[] }],
            0,
            &[MotionTarget::Made { element: detail_el, position: 0 }],
            &[],
            false,
        );

        let r_home = b.route("home", home_c, RoutePres::Cover);
        let r_rootless = b.route("rootless", rootless_c, RoutePres::None);
        let r_detail = b.route("detail", detail_c, RoutePres::None);

        let open = b.action("open", &[], &[], |e| {
            e.go(r_home, false);
        });
        let a_pop_flag = b.action("a_pop_flag", &[], &[s_pop_flag], |e| {
            e.boolean(false).store(s_pop_flag);
            e.back();
        });
        let a_push_detail_auto = b.action("a_push_detail_auto", &[], &[s_pop_flag], |e| {
            e.boolean(true).store(s_pop_flag);
            e.go(r_detail, false);
        });
        let a_push_rootless_auto = b.action("a_push_rootless_auto", &[], &[s_pop_flag], |e| {
            e.boolean(true).store(s_pop_flag);
            e.go(r_rootless, false);
        });
        b.fill_action(r_home, p_push_detail, a_push_detail_auto, &[]);
        b.fill_action(r_home, p_push_rootless, a_push_rootless_auto, &[]);
        b.on(home_c, btn_rootless, TAP_EVENT, &[], Does::Prop(p_push_rootless), &[]);
        b.on(home_c, btn_detail, TAP_EVENT, &[], Does::Prop(p_push_detail), &[]);
        b.task(
            "auto_pop",
            |e| {
                e.slot(s_pop_flag);
            },
            TaskSchedule::After(10),
            a_pop_flag,
        );

        let entry = b.entry(open, &[]);
        b.entry_on_event(entry, Place::Client, "opened");
        let tables = b.finish();
        let plan_bytes = primer_plan::encode_plan(&tables).expect("plan encodes");
        let plan = nux_machine::load_plan(tables, &Provides::nothing()).expect("plan loads");
        let (mut session, _) = Session::open(&plan_bytes).expect("session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;

        let mut mark: u64 = 0;
        let mut created_set: BTreeSet<u64> = BTreeSet::new();
        let apply_checked = |session: &mut Session, mark: &mut u64, created_set: &mut BTreeSet<u64>| -> Vec<(u16, u64, u64)> {
            let mut ops = Vec::new();
            session
                .round(home, true, &[], &mut |op| {
                    ops.push(op.clone());
                    true
                })
                .expect("round succeeds");
            let cmds = decode_command_tags_and_refs(&ops);
            for &(tag, first_id, second_id) in &cmds {
                if matches!(tag, 1 | 5 | 7) {
                    assert!(first_id > *mark, "engine ID mark violation: tag={tag} id={first_id} <= mark={} in {cmds:?}", *mark);
                    *mark = first_id;
                    if tag == 1 {
                        assert!(created_set.insert(first_id), "duplicate Create id={first_id}");
                    } else {
                        assert!(created_set.contains(&second_id), "Play references uncreated def {second_id}");
                    }
                }
            }
            cmds
        };

        apply_checked(&mut session, &mut mark, &mut created_set);
        let home_base = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
        let btn_rootless_id = home_base + 1;
        let btn_detail_id = home_base + 2;

        // 1. Push & mount Rootless #1 so Rootless's motion_def is created on Home, then pop via wake.
        session.delivery().unwrap().scene_press(home, PressTarget::Created(btn_rootless_id), &[], 110).unwrap();
        let rootless1 = session.presented(1).unwrap().presentation;
        assert_eq!(session.write_phase(rootless1, Phase::Entering), Ok(false));
        apply_checked(&mut session, &mut mark, &mut created_set);
        let wake1 = session.wake_asked().expect("pop rootless1 wake");
        session.delivery().unwrap().wake(wake1).unwrap();
        session.left(rootless1).unwrap();
        apply_checked(&mut session, &mut mark, &mut created_set);
        assert_eq!(session.presented_count(), 1);

        // 2. Push Detail #1 (UNMOUNTED!) -> allocates Detail's motion_def D1 -> pop before mount!
        session.delivery().unwrap().scene_press(home, PressTarget::Created(btn_detail_id), &[], 150).unwrap();
        let home_state = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap();
        let detail_def_base = home_state.motion_defs.iter().map(|&(_, base)| base).max().expect("Detail motion_def");
        let wake2 = session.wake_asked().expect("pop detail1 wake");
        session.delivery().unwrap().wake(wake2).unwrap();
        assert_eq!(session.presented_count(), 1);
        assert!(!created_set.contains(&detail_def_base), "Detail def {detail_def_base} is parked orphaned");

        // 3. Push & mount Rootless #2: Rootless #2 has ZERO elements (ZERO Creates!) and
        //    emits ONLY `Play(motion=M, def=rootless_def)` with `M > detail_def_base`.
        //    `apply_page` must flush orphaned `Create(detail_def_base)` BEFORE `Play(M)`!
        session.delivery().unwrap().scene_press(home, PressTarget::Created(btn_rootless_id), &[], 200).unwrap();
        let rootless2 = session.presented(1).unwrap().presentation;
        assert_eq!(session.write_phase(rootless2, Phase::Entering), Ok(false));
        let cmds = apply_checked(&mut session, &mut mark, &mut created_set);
        let create_pos = cmds
            .iter()
            .position(|&(tag, id, _)| tag == 1 && id == detail_def_base)
            .expect("orphaned Detail def must flush before Rootless #2 Play");
        let play_pos = cmds
            .iter()
            .position(|&(tag, motion, _)| tag == 5 && motion > detail_def_base)
            .expect("Rootless #2 Play with motion > detail_def_base");
        assert!(create_pos < play_pos, "Create({detail_def_base}) at {create_pos} must precede Play at {play_pos}");
        let wake3 = session.wake_asked().expect("pop rootless2 wake");
        session.delivery().unwrap().wake(wake3).unwrap();
        session.left(rootless2).unwrap();
        apply_checked(&mut session, &mut mark, &mut created_set);

        // 4. Push & mount Detail #2: reuses already-created `detail_def_base` with zero IdNotAboveMark!
        session.delivery().unwrap().scene_press(home, PressTarget::Created(btn_detail_id), &[], 250).unwrap();
        let detail2 = session.presented(1).unwrap().presentation;
        assert_eq!(session.write_phase(detail2, Phase::Entering), Ok(false));
        let detail2_cmds = apply_checked(&mut session, &mut mark, &mut created_set);
        assert!(
            detail2_cmds.iter().any(|&(tag, _, def)| tag == 5 && def == detail_def_base),
            "Detail #2 plays using already-flushed def {detail_def_base}: {detail2_cmds:?}"
        );
    }

    /// UNIV-8305 r8 P1 #1: When a waiting row (`Detail #1`) is pre-flushed with
    /// conditional root `X`, and a subsequent un-flushed step swaps `X -> Y` in
    /// `self.held[Detail #1]` before `Detail #1` is popped while still waiting,
    /// `Session::leave` must tear down the actually-emitted `X` (`Drop(X)`)
    /// rather than uncreated `Y` (`Drop(Y)` -> `NoSuchObject` fault and leaked `X`).
    #[test]
    fn empty_surface_preflushed_waiting_row_swapping_conditional_root_drops_emitted_root() {
        const SWAP_ROOT_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  home "/"
  detail "/detail"

event client opened()

component Main
  state use_alt = false
  state swap_and_pop = false
  on opened
    begin
  task swap_timer when swap_and_pop
    after(10ms, do_swap)
  task pop_timer when use_alt
    after(10ms, do_pop_waiting)
  action begin
    nav = push(nav, path("home"))
  action do_push_two
    nav = push(push(nav, path("detail")), path("detail"))
  action do_pop_d2_and_arm
    swap_and_pop = true
    nav = back(nav)
  action do_swap
    swap_and_pop = false
    use_alt = true
  action do_pop_waiting
    use_alt = false
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(push_two=do_push_two) presentation="cover"
      if e.name == "detail"
        Detail(alt=use_alt, go_back=do_pop_d2_and_arm) presentation="none"

component Home
  props
    push_two: action
  view
    column width=390 height=844 background-color="#FFFFFF"
      button id="open_two_btn" press=push_two width=160 height=48 background-color="#2563EB"
        text "Open Two" font-size=16 color="#FFFFFF"

component Detail
  props
    alt: boolean
    go_back: action
  view
    if alt
      column width=390 height=844 background-color="#DCFCE7"
        text "Root Y" font-size=16 color="#166534"
    else
      column width=390 height=844 background-color="#F8FAFC"
        button id="back_btn" press=go_back width=160 height=48 background-color="#DC2626"
          text "Back" font-size=16 color="#FFFFFF"
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            SWAP_ROOT_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "preflush-swap-root", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{r:#?}"));
        let (mut session, _) = Session::open(
            &primer_plan::encode_plan(plan.tables()).unwrap(),
        )
        .expect("session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;

        let mut live_ids: BTreeSet<u64> = BTreeSet::new();
        let apply_tracking = |session: &mut Session, live_ids: &mut BTreeSet<u64>| -> Vec<(u16, u64, u64)> {
            let mut ops = Vec::new();
            session
                .round(home, true, &[], &mut |op| {
                    ops.push(op.clone());
                    true
                })
                .expect("round succeeds");
            let cmds = decode_command_tags_and_refs(&ops);
            for &(tag, id, _) in &cmds {
                if tag == 1 {
                    assert!(live_ids.insert(id), "duplicate Create id={id}");
                } else if tag == 3 {
                    assert!(live_ids.remove(&id), "Drop({id}) targeted uncreated/already-dropped object! cmds={cmds:?}");
                }
            }
            cmds
        };
        apply_tracking(&mut session, &mut live_ids);

        let comp_id = |name: &str| -> ComponentId {
            plan.tables()
                .components
                .iter()
                .enumerate()
                .find_map(|(i, c)| (plan.tables().string(c.name) == Some(name)).then(|| ComponentId(u32::try_from(i).unwrap())))
                .expect(name)
        };
        let home_comp = comp_id("Home");
        let detail_comp = comp_id("Detail");
        let open_obj = names.object(home_comp, "open_two_btn").expect("open_two_btn");
        let open_el = plan
            .instance_content(home_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(open_obj)))
            .expect("open_el");
        let open_two_id = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap()
            + plan.instance_place(open_el).unwrap();

        // 1. Push two Details (both with conditional root X = arm 1), release ONLY Detail #2 ->
        //    Detail #1 is pre-flushed with Create(root_x) live on the artboard.
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_two_id), &[], 110).unwrap();
        let detail1 = session.presented(1).unwrap().presentation;
        let detail2 = session.presented(2).unwrap().presentation;
        let root_x = session.device().alive.view.of(Instance(detail1.instance)).unwrap().state.as_ref().unwrap().made[0].expect("Detail #1 root X");
        let d2_root_x = session.device().alive.view.of(Instance(detail2.instance)).unwrap().state.as_ref().unwrap().made[0].expect("Detail #2 root X");
        assert_eq!(session.write_phase(detail2, Phase::Entering), Ok(false));
        apply_tracking(&mut session, &mut live_ids);
        assert!(live_ids.contains(&root_x), "Detail #1 root X ({root_x}) was pre-flushed onto the artboard");

        // 2. Find Detail #2's back_btn inside arm 1 (`else`) and press it -> pops Detail #2 and arms swap_timer.
        let back_obj = names.object(detail_comp, "back_btn").expect("back_btn");
        let detail_region = &plan.tables().regions_of(detail_comp).unwrap()[0];
        let else_arm = detail_region.arms.nth(1).expect("else arm");
        let back_el = plan
            .arm_content(else_arm)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(back_obj)))
            .expect("back_el");
        let back2_id = d2_root_x + plan.element_place(back_el).unwrap().1;
        session.delivery().unwrap().scene_press(home, PressTarget::Created(back2_id), &[], 120).unwrap();
        session.left(detail2).unwrap();
        apply_tracking(&mut session, &mut live_ids);
        assert_eq!(session.presented_count(), 2, "Detail #2 popped, Detail #1 still waiting");

        // 3. Fire swap_timer (swaps still-waiting Detail #1 from root X -> root Y in `self.held[Detail #1]`,
        //    WITHOUT flushing Detail #1!), then fire pop_timer to pop still-waiting Detail #1!
        let wake_swap = session.wake_asked().expect("swap_timer wake");
        session.delivery().unwrap().wake(wake_swap).unwrap();
        let root_y = session.device().alive.view.of(Instance(detail1.instance)).unwrap().state.as_ref().unwrap().made[0].expect("Detail #1 root Y");
        assert_ne!(root_x, root_y, "un-flushed swap replaced root X ({root_x}) with uncreated root Y ({root_y})");
        assert!(!live_ids.contains(&root_y), "root Y was never flushed onto the artboard");

        let wake_pop = session.wake_asked().expect("pop_timer wake");
        session.delivery().unwrap().wake(wake_pop).unwrap();
        assert_eq!(session.presented_count(), 1, "still-waiting Detail #1 popped");

        // 4. Round Home: MUST emit Drop(root_x) and NEVER Drop(root_y) or Create(root_y)!
        let teardown_cmds = apply_tracking(&mut session, &mut live_ids);
        assert!(
            teardown_cmds.iter().any(|&(tag, id, _)| tag == 3 && id == root_x),
            "teardown must drop actually-emitted root X ({root_x}): {teardown_cmds:?}"
        );
        assert!(
            teardown_cmds.iter().all(|&(tag, id, _)| !(tag == 3 && id == root_y)),
            "teardown must never drop uncreated root Y ({root_y}): {teardown_cmds:?}"
        );
        assert!(!live_ids.contains(&root_x), "root X was cleanly dropped (zero leak)");
    }

    /// UNIV-8305 r8 P1 #2: `surface_sleep_operations` must sleep ONLY top-level
    /// (`ObjectId(0)`) surface roots (matching `made::sleep_roots` 1-to-1),
    /// never descendant `if`-arm boxes or non-zero-holder elements. When
    /// `Detail #1` is pre-slept while waiting, covered by `Detail #2`, released
    /// via `write_phase` while covered, and then revealed when `Detail #2` pops,
    /// the machine wakes the exact same surface root(s) that pre-sleep slept,
    /// leaving zero descendant boxes stuck asleep.
    #[test]
    fn empty_surface_preslept_waiting_row_covered_released_and_revealed_sleeps_only_surface_roots() {
        const PRESLEEP_DESCENDANTS_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  home "/"
  detail "/detail"

event client opened()

component Main
  state home_extra = false
  state step_flag = 0
  on opened
    begin
  task bump_home when step_flag == 1
    after(10ms, do_bump_home)
  task push_d2 when step_flag == 2 and here
    after(10ms, do_push_d2)
  action begin
    nav = push(nav, path("home"))
  action do_push_d1
    step_flag = 1
    nav = push(nav, path("detail"))
  action do_bump_home
    step_flag = 2
    home_extra = true
  action do_push_d2
    step_flag = 0
    nav = push(nav, path("detail"))
  action do_pop
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(show_extra=home_extra, push_d1=do_push_d1) presentation="cover"
      if e.name == "detail"
        Detail(go_back=do_pop) presentation="none"

component Home
  props
    show_extra: boolean
    push_d1: action
  view
    column width=390 height=844 background-color="#FFFFFF"
      button id="open_btn" press=push_d1 width=160 height=48 background-color="#2563EB"
        text "Open" font-size=16 color="#FFFFFF"
      if show_extra
        box width=40 height=40 background-color="#16A34A"

component Detail
  props
    go_back: action
  state outer_show = true
  state inner_show = true
  view
    column width=390 height=844 background-color="#F8FAFC"
      if outer_show
        column width=200 height=120 background-color="#E2E8F0"
          if inner_show
            box width=80 height=40 background-color="#3B82F6"
      button id="back_btn" press=go_back width=160 height=48 background-color="#DC2626"
        text "Back" font-size=16 color="#FFFFFF"
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            PRESLEEP_DESCENDANTS_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "presleep-surface-roots", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{r:#?}"));
        let (mut session, _) = Session::open(
            &primer_plan::encode_plan(plan.tables()).unwrap(),
        )
        .expect("session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;
        session.round(home, true, &[], &mut |_| true).unwrap();

        let comp_id = |name: &str| -> ComponentId {
            plan.tables()
                .components
                .iter()
                .enumerate()
                .find_map(|(i, c)| (plan.tables().string(c.name) == Some(name)).then(|| ComponentId(u32::try_from(i).unwrap())))
                .expect(name)
        };
        let home_comp = comp_id("Home");
        let detail_comp = comp_id("Detail");
        let created_id_of = |session: &Session, pres: Presentation, comp: ComponentId, obj_name: &str| -> u64 {
            let obj = names.object(comp, obj_name).expect(obj_name);
            let elem = plan
                .instance_content(comp)
                .iter()
                .copied()
                .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(obj)))
                .expect(obj_name);
            session.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap()
                + plan.instance_place(elem).unwrap()
        };

        // 1. Push Detail #1 (waiting, NOT covered -> `iv.asleep == false`).
        let open_id = created_id_of(&session, home, home_comp, "open_btn");
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_id), &[], 110).unwrap();
        let detail1 = session.presented(1).unwrap().presentation;
        let d1_state = session.device().alive.view.of(Instance(detail1.instance)).unwrap().state.as_ref().unwrap();
        let d1_surface_root = d1_state.made_with.expect("Detail #1 root");
        let d1_nested_if_ids: Vec<u64> = d1_state.made.iter().flatten().copied().collect();
        assert_eq!(d1_nested_if_ids.len(), 2, "Detail #1 has both outer_show and inner_show nested if-arm bases");

        // 2. Fire bump_home: Home allocates a new box (`show_extra = true`) above Detail #1's IDs ->
        //    rounding Home pre-flushes AND pre-sleeps Detail #1!
        let wake_bump = session.wake_asked().expect("bump_home wake");
        session.delivery().unwrap().wake(wake_bump).unwrap();
        let mut presleep_ops = Vec::new();
        session
            .round(home, true, &[], &mut |op| {
                presleep_ops.push(op.clone());
                true
            })
            .unwrap();
        let home_root = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().made_with.expect("Home root");
        let presleep_targets: Vec<u64> = decode_command_tags_and_refs(&presleep_ops)
            .into_iter()
            .filter_map(|(tag, asleep, target)| (tag == 12 && asleep == 1 && target != home_root).then_some(target))
            .collect();
        assert_eq!(
            presleep_targets,
            vec![d1_surface_root],
            "pre-sleep must target ONLY Detail #1's ObjectId(0) surface root, never nested if-arm descendants ({d1_nested_if_ids:?})"
        );

        // 3. Push Detail #2 on top (covering Detail #1), release BOTH Detail #1 (while covered) and Detail #2,
        //    round Home, then pop Detail #2 -> machine wakes Detail #1's exact same surface root!
        let wake_d2 = session.wake_asked().expect("push_d2 wake");
        session.delivery().unwrap().wake(wake_d2).unwrap();
        let detail2 = session.presented(2).unwrap().presentation;
        assert_eq!(session.write_phase(detail1, Phase::Entering), Ok(false));
        assert_eq!(session.write_phase(detail2, Phase::Entering), Ok(false));
        session.round(home, true, &[], &mut |_| true).unwrap();

        let back2_id = created_id_of(&session, detail2, detail_comp, "back_btn");
        session.delivery().unwrap().scene_press(home, PressTarget::Created(back2_id), &[], 200).unwrap();
        session.left(detail2).unwrap();
        let mut wake_ops = Vec::new();
        session
            .round(home, true, &[], &mut |op| {
                wake_ops.push(op.clone());
                true
            })
            .unwrap();
        let woken_targets: Vec<u64> = decode_command_tags_and_refs(&wake_ops)
            .into_iter()
            .filter_map(|(tag, asleep, target)| (tag == 12 && asleep == 0).then_some(target))
            .collect();
        assert_eq!(
            woken_targets,
            vec![d1_surface_root],
            "revealing Detail #1 wakes the exact same surface root that pre-sleep slept"
        );
    }

    /// UNIV-8305 r9 P1: When a pre-flushed waiting row (`Detail1`) contains a
    /// transferable root `P`, `Detail2` (`presentation="move"`) mounts and
    /// carries `P` via `row_begun`, and BOTH `Detail1` and `Detail2` are popped
    /// together (with `Detail2` marked `left`), `Detail1`'s pre-flushed snapshot
    /// teardown must exclude `P` (owned by leaving `Detail2`) so `Drop(P)` is
    /// emitted EXACTLY ONCE (by `Detail2`), never double-dropped!
    #[test]
    fn empty_surface_preflushed_row_and_move_row_popped_together_drop_carried_root_once() {
        const CARRIED_POP_BOTH_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  home "/"
  d1 "/d1"
  d2 "/d2"

event client opened()

component Main
  state home_extra = false
  state stage = 0
  on opened
    begin
  task bump_home when stage == 1
    after(10ms, do_bump_home)
  task push_d2 when stage == 2 and here
    after(10ms, do_push_d2)
  task pop_both when stage == 3
    after(50ms, do_pop_both)
  action begin
    nav = push(nav, path("home"))
  action do_push_d1
    stage = 1
    nav = push(nav, path("d1"))
  action do_bump_home
    stage = 2
    home_extra = true
  action do_push_d2
    stage = 3
    nav = push(nav, path("d2"))
  action do_pop_both
    stage = 0
    nav = back(back(nav))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(show_extra=home_extra, push_d1=do_push_d1) presentation="cover"
      if e.name == "d1"
        Detail1() presentation="none"
      if e.name == "d2"
        Detail2() presentation="custom"

component Hero transferable
  view
    column width=120 height=48 background-color="#2563EB"
      text "Hero" font-size=16 color="#FFFFFF"

component Home
  props
    show_extra: boolean
    push_d1: action
  view
    column width=390 height=844 background-color="#FFFFFF"
      button id="open_btn" press=push_d1 width=160 height=48 background-color="#2563EB"
        text "Open" font-size=16 color="#FFFFFF"
      if show_extra
        box width=40 height=40 background-color="#16A34A"

component Detail1
  view
    Hero id="hero" shared-element="hero"

component Detail2
  view
    Hero id="hero" shared-element="hero"
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            CARRIED_POP_BOTH_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "preflush-carry-pop-both", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{r:#?}"));
        let (mut session, _) = Session::open(
            &primer_plan::encode_plan(plan.tables()).unwrap(),
        )
        .expect("session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;

        let mut live_ids: BTreeSet<u64> = BTreeSet::new();
        let mut drop_counts: BTreeMap<u64, usize> = BTreeMap::new();
        let apply_tracking = |session: &mut Session, live_ids: &mut BTreeSet<u64>, drop_counts: &mut BTreeMap<u64, usize>| -> Vec<(u16, u64, u64)> {
            let mut ops = Vec::new();
            session
                .round(home, true, &[], &mut |op| {
                    ops.push(op.clone());
                    true
                })
                .expect("round succeeds");
            let cmds = decode_command_tags_and_refs(&ops);
            for &(tag, id, _) in &cmds {
                if tag == 1 {
                    assert!(live_ids.insert(id), "duplicate Create id={id}");
                } else if tag == 3 {
                    *drop_counts.entry(id).or_default() += 1;
                    assert!(live_ids.remove(&id), "double/invalid Drop({id})! cmds={cmds:?}");
                }
            }
            cmds
        };
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);

        let home_comp = plan
            .tables()
            .components
            .iter()
            .enumerate()
            .find_map(|(i, c)| (plan.tables().string(c.name) == Some("Home")).then(|| ComponentId(u32::try_from(i).unwrap())))
            .expect("Home");
        let open_obj = names.object(home_comp, "open_btn").expect("open_btn");
        let open_el = plan
            .instance_content(home_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(open_obj)))
            .expect("open_el");
        let open_id = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap()
            + plan.instance_place(open_el).unwrap();

        // 1. Push waiting Detail1 containing transferable Hero root P, then bump Home so Detail1 pre-flushes.
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_id), &[], 110).unwrap();
        let detail1 = session.presented(1).unwrap().presentation;
        let hero_p = session.device().alive.view.of(Instance(detail1.instance)).unwrap().nested[0]
            .state
            .made_with
            .expect("Hero P root");
        let wake_bump = session.wake_asked().expect("bump_home wake");
        session.delivery().unwrap().wake(wake_bump).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        assert!(live_ids.contains(&hero_p), "Hero P ({hero_p}) pre-flushed onto artboard");
        assert!(session.surface_pre_flushed.contains_key(&detail1.instance), "Detail1 snapshot recorded");

        // 2. Push & mount presentation="move" Detail2, then deliver row_begun so Hero P carries into Detail2.
        let wake_d2 = session.wake_asked().expect("push_d2 wake");
        session.delivery().unwrap().wake(wake_d2).unwrap();
        let detail2 = session.presented(2).unwrap().presentation;
        assert_eq!(session.write_phase(detail2, Phase::Entering), Ok(true));
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        session.delivery().unwrap().row_begun(detail2, 150).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        assert_eq!(
            session.device().alive.view.of(Instance(detail2.instance)).unwrap().nested[0].state.made_with,
            Some(hero_p),
            "Hero P ({hero_p}) is now owned by Detail2"
        );

        // 3. Pop BOTH Detail2 and still-waiting Detail1 in the SAME step, mark Detail2 left, and round Home:
        //    Detail1's pre-flushed snapshot must exclude Hero P (owned by leaving Detail2) so Drop(P) runs ONCE!
        let wake_pop_both = session.wake_asked().expect("pop_both wake");
        session.delivery().unwrap().wake(wake_pop_both).unwrap();
        assert_eq!(session.presented_count(), 1, "both Detail2 and Detail1 popped");
        session.left(detail2).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        assert_eq!(
            drop_counts.get(&hero_p).copied().unwrap_or(0),
            1,
            "carried Hero P ({hero_p}) must be dropped EXACTLY ONCE (never double-dropped): {drop_counts:?}"
        );
    }

    /// UNIV-8305 r10 P1: When a pre-flushed waiting row (`Detail1`) has its
    /// transferable root `P` carried into `Detail2` (`presentation="move"`),
    /// and `Detail2` is then replaced by a non-move row (`Detail3`) and leaves
    /// while `Detail1` STILL waits:
    /// - Leaving `Detail2` MUST emit `Drop(P)` (NOT suppressed by `Detail1`'s
    ///   stale `surface_pre_flushed` snapshot!), so `P` is never leaked when
    ///   `Detail1` later releases via `write_phase` (or pops while waiting).
    /// - And if `Detail1` is instead popped while still waiting after `Detail2`
    ///   dropped `P`, `Detail1` must NOT double-drop `P`!
    #[test]
    fn empty_surface_replaced_move_row_drops_carried_root_even_while_preflushed_source_waits() {
        const REPLACE_MOVE_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  home "/"
  d1 "/d1"
  d2 "/d2"
  d3 "/d3"

event client opened()

component Main
  state home_extra = false
  state stage = 0
  on opened
    begin
  task bump_home when stage == 1
    after(10ms, do_bump_home)
  task push_d2 when stage == 2 and here
    after(10ms, do_push_d2)
  task replace_d2 when stage == 3 and here
    after(50ms, do_replace_d2)
  action begin
    nav = push(nav, path("home"))
  action do_push_d1
    stage = 1
    nav = push(nav, path("d1"))
  action do_bump_home
    stage = 2
    home_extra = true
  action do_push_d2
    stage = 3
    nav = push(nav, path("d2"))
  action do_replace_d2
    stage = 0
    nav = replace(nav, path("d3"))
  action do_pop
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(show_extra=home_extra, push_d1=do_push_d1) presentation="cover"
      if e.name == "d1"
        Detail1() presentation="none"
      if e.name == "d2"
        Detail2() presentation="custom"
      if e.name == "d3"
        Detail3(go_back=do_pop) presentation="none"

component Hero transferable
  view
    column width=120 height=48 background-color="#2563EB"
      text "Hero" font-size=16 color="#FFFFFF"

component Home
  props
    show_extra: boolean
    push_d1: action
  view
    column width=390 height=844 background-color="#FFFFFF"
      button id="open_btn" press=push_d1 width=160 height=48 background-color="#2563EB"
        text "Open" font-size=16 color="#FFFFFF"
      if show_extra
        box width=40 height=40 background-color="#16A34A"

component Detail1
  view
    Hero id="hero" shared-element="hero"

component Detail2
  view
    Hero id="hero" shared-element="hero"

component Detail3
  props
    go_back: action
  view
    column width=390 height=844 background-color="#F8FAFC"
      button id="back_btn" press=go_back width=160 height=48 background-color="#DC2626"
        text "Back" font-size=16 color="#FFFFFF"
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            REPLACE_MOVE_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "replace-move-preflush", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{r:#?}"));
        let (mut session, _) = Session::open(
            &primer_plan::encode_plan(plan.tables()).unwrap(),
        )
        .expect("session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;

        let mut live_ids: BTreeSet<u64> = BTreeSet::new();
        let mut drop_counts: BTreeMap<u64, usize> = BTreeMap::new();
        let apply_tracking = |session: &mut Session, live_ids: &mut BTreeSet<u64>, drop_counts: &mut BTreeMap<u64, usize>| {
            let mut ops = Vec::new();
            session
                .round(home, true, &[], &mut |op| {
                    ops.push(op.clone());
                    true
                })
                .expect("round succeeds");
            let cmds = decode_command_tags_and_refs(&ops);
            for &(tag, id, _) in &cmds {
                if tag == 1 {
                    assert!(live_ids.insert(id), "duplicate Create id={id}");
                } else if tag == 3 {
                    *drop_counts.entry(id).or_default() += 1;
                    assert!(live_ids.remove(&id), "double/invalid Drop({id})! cmds={cmds:?}");
                }
            }
        };
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);

        let home_comp = plan
            .tables()
            .components
            .iter()
            .enumerate()
            .find_map(|(i, c)| (plan.tables().string(c.name) == Some("Home")).then(|| ComponentId(u32::try_from(i).unwrap())))
            .expect("Home");
        let open_obj = names.object(home_comp, "open_btn").expect("open_btn");
        let open_el = plan
            .instance_content(home_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(open_obj)))
            .expect("open_el");
        let open_id = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap()
            + plan.instance_place(open_el).unwrap();

        // 1. Push waiting Detail1 with Hero P, bump Home to pre-flush Detail1.
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_id), &[], 110).unwrap();
        let detail1 = session.presented(1).unwrap().presentation;
        let hero_p = session.device().alive.view.of(Instance(detail1.instance)).unwrap().nested[0]
            .state
            .made_with
            .expect("Hero P");
        let wake_bump = session.wake_asked().expect("bump_home wake");
        session.delivery().unwrap().wake(wake_bump).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        assert!(live_ids.contains(&hero_p));

        // 2. Push & mount move Detail2, carry Hero P into Detail2 via row_begun.
        let wake_d2 = session.wake_asked().expect("push_d2 wake");
        session.delivery().unwrap().wake(wake_d2).unwrap();
        let detail2 = session.presented(2).unwrap().presentation;
        assert_eq!(session.write_phase(detail2, Phase::Entering), Ok(true));
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        session.delivery().unwrap().row_begun(detail2, 140).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);

        // 3. Replace Detail2 with non-move Detail3 and mark Detail2 left while Detail1 STILL waits:
        //    Detail2 MUST emit Drop(P) cleanly (NOT suppressed by Detail1's stale pre-flush snapshot!).
        let wake_replace = session.wake_asked().expect("replace_d2 wake");
        session.delivery().unwrap().wake(wake_replace).unwrap();
        session.left(detail2).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        assert_eq!(
            drop_counts.get(&hero_p).copied().unwrap_or(0),
            1,
            "leaving Detail2 must emit Drop(P) even while pre-flushed Detail1 still waits: {drop_counts:?}"
        );
        assert!(!live_ids.contains(&hero_p), "Hero P must not leak on the artboard");

        // 4. Release Detail1 via write_phase: zero double-drop, zero fault.
        assert_eq!(session.write_phase(detail1, Phase::Entering), Ok(false));
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        assert_eq!(drop_counts.get(&hero_p).copied().unwrap_or(0), 1);
    }

    /// UNIV-8305 r10 P2: Command IDs are allocated independently per native
    /// page. When two open native pages A and B each have a leaving in-scene
    /// row with the SAME root ID, rounding page A while page B's leaving row
    /// is still in `self.leaving` must NOT suppress page A's `Drop`!
    #[test]
    fn empty_surface_two_native_pages_do_not_suppress_each_others_leaving_drops() {
        const TWO_PAGES_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  page_a "/a"
  detail_a "/a/detail"
  page_b "/b"
  detail_b "/b/detail"

event client opened()

component Main
  state stage = 0
  on opened
    begin
  task pop_b when stage == 1
    after(10ms, do_pop_b)
  task pop_page_b_and_detail_a when stage == 2
    after(10ms, do_pop_detail_a)
  action begin
    nav = push(push(push(push(nav, path("page_a")), path("detail_a")), path("page_b")), path("detail_b"))
  action do_pop_b
    stage = 2
    nav = back(nav)
  action do_pop_detail_a
    stage = 0
    nav = back(back(nav))
  action start_pops
    stage = 1
  view
    for e in stack(nav) key=e.id
      if e.name == "page_a"
        Page() presentation="cover"
      if e.name == "detail_a"
        Detail(trigger=start_pops) presentation="none"
      if e.name == "page_b"
        Page() presentation="cover"
      if e.name == "detail_b"
        Detail(trigger=start_pops) presentation="none"

component Page
  view
    column width=390 height=844 background-color="#FFFFFF"
      text "Page" font-size=16 color="#111111"

component Detail
  props
    trigger: action
  view
    column width=390 height=844 background-color="#F8FAFC"
      button id="go_btn" press=trigger width=160 height=48 background-color="#2563EB"
        text "Go" font-size=16 color="#FFFFFF"
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            TWO_PAGES_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "two-pages-drop-scope", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{r:#?}"));
        let (mut session, _) = Session::open(
            &primer_plan::encode_plan(plan.tables()).unwrap(),
        )
        .expect("session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        assert_eq!(session.presented_count(), 4);
        let page_a = session.presented(0).unwrap().presentation;
        let detail_a = session.presented(1).unwrap().presentation;
        let page_b = session.presented(2).unwrap().presentation;
        let detail_b = session.presented(3).unwrap().presentation;

        // Mount both native pages and their in-scene details.
        assert_eq!(session.write_phase(detail_a, Phase::Entering), Ok(false));
        assert_eq!(session.write_phase(detail_b, Phase::Entering), Ok(false));
        session.round(page_a, true, &[], &mut |_| true).unwrap();
        session.round(page_b, true, &[], &mut |_| true).unwrap();

        let root_a = session.device().alive.view.of(Instance(detail_a.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
        let root_b = session.device().alive.view.of(Instance(detail_b.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
        assert_eq!(root_a, root_b, "independent native pages A and B allocate identical root IDs ({root_a})");

        // Trigger the pop sequence via detail_b's button:
        // 1) pop detail_b (enters self.leaving on page_b);
        // 2) pop page_b (Wait: instead, keep page_b open by popping detail_b while leaving page_b mounted,
        //    OR verify page_b's live detail_b with the SAME root ID does NOT suppress page_a's leaving detail_a!).
        let detail_comp = plan
            .tables()
            .components
            .iter()
            .enumerate()
            .find_map(|(i, c)| (plan.tables().string(c.name) == Some("Detail")).then(|| ComponentId(u32::try_from(i).unwrap())))
            .expect("Detail");
        let go_obj = names.object(detail_comp, "go_btn").expect("go_btn");
        let go_el = plan
            .instance_content(detail_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(go_obj)))
            .expect("go_el");
        let go_b_id = root_b + plan.instance_place(go_el).unwrap();
        session.delivery().unwrap().scene_press(page_b, PressTarget::Created(go_b_id), &[], 110).unwrap();

        // Pop detail_b (leaving on page_b with root_b == root_a!), then pop page_b + detail_a.
        // First: verify while detail_b is STILL alive on page_b (in `self.leaving` on page_b!),
        // rounding page_a after detail_a is popped MUST NOT suppress Drop(root_a)!
        // Even better: check when page_b is STILL on stack with detail_b live on page_b (both in `view.instances`
        // AND in `self.leaving`!) while detail_a leaves page_a!
        let wake1 = session.wake_asked().expect("pop_b wake");
        session.delivery().unwrap().wake(wake1).unwrap();
        assert_eq!(session.presented_count(), 3, "detail_b now in self.leaving on page_b");
        session.left(detail_b).unwrap();

        // Now pop page_b? Wait: if we pop page_b, detail_b is discarded with page_b!
        // Verify page_b's round drops root_b EVEN THOUGH detail_a is STILL live on page_a with the exact same root ID!
        let mut page_b_ops = Vec::new();
        session
            .round(page_b, true, &[], &mut |op| {
                page_b_ops.push(op.clone());
                true
            })
            .unwrap();
        let page_b_drops: Vec<u64> = decode_command_tags_and_refs(&page_b_ops)
            .into_iter()
            .filter_map(|(tag, id, _)| (tag == 3).then_some(id))
            .collect();
        assert!(
            page_b_drops.contains(&root_b),
            "page_b leaving detail_b must emit Drop({root_b}) even though page_a has live detail_a with identical ID {root_a}: {page_b_drops:?}"
        );
    }

    /// UNIV-8305 r11 P1: When a pre-flushed waiting row (`Detail1`) has its
    /// transferable root `P` carried forward into `Detail2` (`presentation="move"`),
    /// then `Detail2` pops and delivers exiting `row_begun` back-carrying `P`
    /// into `Detail1`, `surface_pre_flushed[Detail1]` must restore `P` so
    /// popping still-waiting `Detail1` (both before AND after `Detail2` tears
    /// down) emits `Drop(P)` cleanly with zero leak and zero double-drop.
    #[test]
    fn empty_surface_reverse_carry_into_preflushed_waiting_row_drops_carried_root_on_pop() {
        const REVERSE_CARRY_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  home "/"
  d1 "/d1"
  d2 "/d2"

event client opened()

component Main
  state home_extra = false
  state stage = 0
  on opened
    begin
  task bump_home when stage == 1
    after(10ms, do_bump_home)
  task push_d2 when stage == 2 and here
    after(10ms, do_push_d2)
  task pop_d2 when stage == 3
    after(50ms, do_pop_d2)
  task pop_d1 when stage == 4
    after(50ms, do_pop_d1)
  action begin
    nav = push(nav, path("home"))
  action do_push_d1
    stage = 1
    nav = push(nav, path("d1"))
  action do_bump_home
    stage = 2
    home_extra = true
  action do_push_d2
    stage = 3
    nav = push(nav, path("d2"))
  action do_pop_d2
    stage = 4
    nav = back(nav)
  action do_pop_d1
    stage = 0
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(show_extra=home_extra, push_d1=do_push_d1) presentation="cover"
      if e.name == "d1"
        Detail1() presentation="none"
      if e.name == "d2"
        Detail2() presentation="custom"

component Hero transferable
  view
    column width=120 height=48 background-color="#2563EB"
      text "Hero" font-size=16 color="#FFFFFF"

component Home
  props
    show_extra: boolean
    push_d1: action
  view
    column width=390 height=844 background-color="#FFFFFF"
      button id="open_btn" press=push_d1 width=160 height=48 background-color="#2563EB"
        text "Open" font-size=16 color="#FFFFFF"
      if show_extra
        box width=40 height=40 background-color="#16A34A"

component Detail1
  view
    Hero id="hero" shared-element="hero"

component Detail2
  view
    Hero id="hero" shared-element="hero"
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            REVERSE_CARRY_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "reverse-carry-preflush", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{r:#?}"));
        let (mut session, _) = Session::open(
            &primer_plan::encode_plan(plan.tables()).unwrap(),
        )
        .expect("session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;

        let mut live_ids: BTreeSet<u64> = BTreeSet::new();
        let mut drop_counts: BTreeMap<u64, usize> = BTreeMap::new();
        let apply_tracking = |session: &mut Session, live_ids: &mut BTreeSet<u64>, drop_counts: &mut BTreeMap<u64, usize>| {
            let mut ops = Vec::new();
            session
                .round(home, true, &[], &mut |op| {
                    ops.push(op.clone());
                    true
                })
                .expect("round succeeds");
            let cmds = decode_command_tags_and_refs(&ops);
            for &(tag, id, _) in &cmds {
                if tag == 1 {
                    assert!(live_ids.insert(id), "duplicate Create id={id}");
                } else if tag == 3 {
                    *drop_counts.entry(id).or_default() += 1;
                    assert!(live_ids.remove(&id), "double/invalid Drop({id})! cmds={cmds:?}");
                }
            }
        };
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);

        let home_comp = plan
            .tables()
            .components
            .iter()
            .enumerate()
            .find_map(|(i, c)| (plan.tables().string(c.name) == Some("Home")).then(|| ComponentId(u32::try_from(i).unwrap())))
            .expect("Home");
        let open_obj = names.object(home_comp, "open_btn").expect("open_btn");
        let open_el = plan
            .instance_content(home_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(open_obj)))
            .expect("open_el");
        let open_id = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap()
            + plan.instance_place(open_el).unwrap();

        // 1. Push waiting Detail1 with Hero P, bump Home to pre-flush Detail1.
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_id), &[], 110).unwrap();
        let detail1 = session.presented(1).unwrap().presentation;
        let hero_p = session.device().alive.view.of(Instance(detail1.instance)).unwrap().nested[0]
            .state
            .made_with
            .expect("Hero P");
        let wake_bump = session.wake_asked().expect("bump_home wake");
        session.delivery().unwrap().wake(wake_bump).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        assert!(live_ids.contains(&hero_p));

        // 2. Push & mount move Detail2, forward-carry Hero P into Detail2 (strips P from Detail1's snapshot).
        let wake_d2 = session.wake_asked().expect("push_d2 wake");
        session.delivery().unwrap().wake(wake_d2).unwrap();
        let detail2 = session.presented(2).unwrap().presentation;
        assert_eq!(session.write_phase(detail2, Phase::Entering), Ok(true));
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        session.delivery().unwrap().row_begun(detail2, 140).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        assert_eq!(
            session.surface_pre_flushed.get(&detail1.instance).unwrap().nested[0].state.made_with,
            None,
            "forward carry stripped Hero P from Detail1's pre-flushed snapshot"
        );

        // 3. Pop Detail2, write Exiting, and deliver exiting row_begun to back-carry Hero P into still-waiting Detail1!
        let wake_pop_d2 = session.wake_asked().expect("pop_d2 wake");
        session.delivery().unwrap().wake(wake_pop_d2).unwrap();
        assert_eq!(session.presented_count(), 2);
        assert_eq!(session.write_phase(detail2, Phase::Exiting), Ok(true));
        session.delivery().unwrap().row_begun(detail2, 190).unwrap();
        assert_eq!(
            session.surface_pre_flushed.get(&detail1.instance).unwrap().nested[0].state.made_with,
            Some(hero_p),
            "reverse carry restored Hero P into Detail1's pre-flushed snapshot"
        );

        // 4. Pop still-waiting Detail1 BEFORE any further round (AND mark Detail2 left), then round Home:
        //    Detail1's restored snapshot MUST emit Drop(P) cleanly, zero leak and zero double-drop!
        let wake_pop_d1 = session.wake_asked().expect("pop_d1 wake");
        session.delivery().unwrap().wake(wake_pop_d1).unwrap();
        assert_eq!(session.presented_count(), 1);
        session.left(detail2).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut drop_counts);
        assert_eq!(
            drop_counts.get(&hero_p).copied().unwrap_or(0),
            1,
            "back-carried Hero P ({hero_p}) must be dropped EXACTLY ONCE when Detail1 pops while waiting: {drop_counts:?}"
        );
        assert!(!live_ids.contains(&hero_p), "Hero P must not leak on the artboard");
    }

    /// UNIV-8305 r12 P1: When a transferable component (`Hero`) has emitted
    /// conditional arm `X` and live motion `M_X` in mounted `Detail2`, and
    /// reverse-carrying `Hero` back into still-waiting `Detail1` supplies props
    /// selecting arm `Y` and motion `M_Y` (queuing `[End(M_X), Drop(X),
    /// Create(Y), Play(M_Y)]` in `self.held[Detail1]` without applying them),
    /// `surface_pre_flushed[Detail1]` must record `from`'s pre-delivery emitted
    /// state (`X`, `M_X`) rather than post-delivery uncreated (`Y`, `M_Y`), so
    /// popping `Detail1` before another round ends `M_X` and drops `Hero`
    /// cleanly (never ending uncreated `M_Y`) with zero fault and zero leak.
    #[test]
    fn empty_surface_reverse_carry_prop_swap_drops_pre_delivery_emitted_arm_not_uncreated_arm() {
        const COND_CARRY_SWAP_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  home "/"
  d1 "/d1"
  d2 "/d2"

event client opened()

keyframes fade_x
  0% opacity=0.4
  100% opacity=1

keyframes fade_y
  0% opacity=0.5
  100% opacity=1

component Main
  state home_extra = false
  state stage = 0
  on opened
    begin
  task bump_home when stage == 1
    after(10ms, do_bump_home)
  task push_d2 when stage == 2 and here
    after(10ms, do_push_d2)
  task pop_d2 when stage == 3
    after(50ms, do_pop_d2)
  task pop_d1 when stage == 4
    after(50ms, do_pop_d1)
  action begin
    nav = push(nav, path("home"))
  action do_push_d1
    stage = 1
    nav = push(nav, path("d1"))
  action do_bump_home
    stage = 2
    home_extra = true
  action do_push_d2
    stage = 3
    nav = push(nav, path("d2"))
  action do_pop_d2
    stage = 4
    nav = back(nav)
  action do_pop_d1
    stage = 0
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(show_extra=home_extra, push_d1=do_push_d1) presentation="cover"
      if e.name == "d1"
        Detail1() presentation="none"
      if e.name == "d2"
        Detail2() presentation="custom"

component Hero transferable
  props
    show_x: boolean
  view
    column width=120 height=48 background-color="#111827"
      if show_x
        box width=60 height=24 background-color="#2563EB" animation="fade_x 200ms linear infinite"
      else
        box width=60 height=24 background-color="#16A34A" animation="fade_y 200ms linear infinite"

component Home
  props
    show_extra: boolean
    push_d1: action
  view
    column width=390 height=844 background-color="#FFFFFF"
      button id="open_btn" press=push_d1 width=160 height=48 background-color="#2563EB"
        text "Open" font-size=16 color="#FFFFFF"
      if show_extra
        box width=40 height=40 background-color="#16A34A"

component Detail1
  view
    Hero(show_x=false) id="hero" shared-element="hero"

component Detail2
  view
    Hero(show_x=true) id="hero" shared-element="hero"
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            COND_CARRY_SWAP_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "reverse-carry-prop-swap", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{r:#?}"));
        let (mut session, _) = Session::open(
            &primer_plan::encode_plan(plan.tables()).unwrap(),
        )
        .expect("session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;

        let mut live_ids: BTreeSet<u64> = BTreeSet::new();
        let mut live_motions: BTreeSet<u64> = BTreeSet::new();
        let mut drop_counts: BTreeMap<u64, usize> = BTreeMap::new();
        let mut end_counts: BTreeMap<u64, usize> = BTreeMap::new();
        let apply_tracking = |session: &mut Session,
                              live_ids: &mut BTreeSet<u64>,
                              live_motions: &mut BTreeSet<u64>,
                              drop_counts: &mut BTreeMap<u64, usize>,
                              end_counts: &mut BTreeMap<u64, usize>| {
            let mut ops = Vec::new();
            session
                .round(home, true, &[], &mut |op| {
                    ops.push(op.clone());
                    true
                })
                .expect("round succeeds");
            let cmds = decode_command_tags_and_refs(&ops);
            for &(tag, id, _) in &cmds {
                match tag {
                    1 => assert!(live_ids.insert(id), "duplicate Create id={id}"),
                    3 => {
                        *drop_counts.entry(id).or_default() += 1;
                        assert!(live_ids.remove(&id), "double/invalid Drop({id})! cmds={cmds:?}");
                    }
                    5 => assert!(live_motions.insert(id), "duplicate Play motion={id}"),
                    6 => {
                        *end_counts.entry(id).or_default() += 1;
                        assert!(live_motions.remove(&id), "double/invalid End({id})! cmds={cmds:?}");
                    }
                    _ => {}
                }
            }
        };
        apply_tracking(&mut session, &mut live_ids, &mut live_motions, &mut drop_counts, &mut end_counts);

        let home_comp = plan
            .tables()
            .components
            .iter()
            .enumerate()
            .find_map(|(i, c)| (plan.tables().string(c.name) == Some("Home")).then(|| ComponentId(u32::try_from(i).unwrap())))
            .expect("Home");
        let open_obj = names.object(home_comp, "open_btn").expect("open_btn");
        let open_el = plan
            .instance_content(home_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(open_obj)))
            .expect("open_el");
        let open_id = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap()
            + plan.instance_place(open_el).unwrap();

        // 1. Push waiting Detail1 (`show_x=false` -> arm Y1 + motion M_Y1), bump Home to pre-flush Detail1.
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_id), &[], 110).unwrap();
        let detail1 = session.presented(1).unwrap().presentation;
        let d1_hero = &session.device().alive.view.of(Instance(detail1.instance)).unwrap().nested[0].state;
        let hero_root = d1_hero.made_with.expect("Hero root");
        let arm_y1 = d1_hero.made[0].expect("Detail1 arm Y1");
        let motion_y1 = d1_hero.live_motions.iter().flatten().next().expect("M_Y1").motion;
        let wake_bump = session.wake_asked().expect("bump_home wake");
        session.delivery().unwrap().wake(wake_bump).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut live_motions, &mut drop_counts, &mut end_counts);
        assert!(live_ids.contains(&hero_root) && live_ids.contains(&arm_y1) && live_motions.contains(&motion_y1));

        // 2. Push & mount move Detail2 (`show_x=true`), forward-carry Hero into Detail2:
        //    Detail2 ends M_Y1, drops Y1, creates emitted arm X, and plays live motion M_X!
        let wake_d2 = session.wake_asked().expect("push_d2 wake");
        session.delivery().unwrap().wake(wake_d2).unwrap();
        let detail2 = session.presented(2).unwrap().presentation;
        assert_eq!(session.write_phase(detail2, Phase::Entering), Ok(true));
        apply_tracking(&mut session, &mut live_ids, &mut live_motions, &mut drop_counts, &mut end_counts);
        session.delivery().unwrap().row_begun(detail2, 140).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut live_motions, &mut drop_counts, &mut end_counts);
        let d2_hero = &session.device().alive.view.of(Instance(detail2.instance)).unwrap().nested[0].state;
        let arm_x = d2_hero.made[0].expect("Detail2 emitted arm X");
        let motion_x = d2_hero.live_motions.iter().flatten().next().expect("M_X").motion;
        assert!(live_ids.contains(&arm_x) && live_motions.contains(&motion_x), "emitted arm X & motion M_X live on artboard");
        assert!(!live_ids.contains(&arm_y1) && !live_motions.contains(&motion_y1), "old arm Y1 & motion M_Y1 cleaned up");

        // 3. Pop Detail2, write Exiting, deliver exiting row_begun back-carrying Hero into still-waiting Detail1:
        //    Detail1 queues `[End(M_X), Drop(X), Create(Y2), Play(M_Y2)]` in `self.held[Detail1]` (NOT applied!),
        //    so `surface_pre_flushed[Detail1]` MUST record pre-delivery emitted `(X, M_X)`, NOT uncreated `(Y2, M_Y2)`!
        let wake_pop_d2 = session.wake_asked().expect("pop_d2 wake");
        session.delivery().unwrap().wake(wake_pop_d2).unwrap();
        assert_eq!(session.write_phase(detail2, Phase::Exiting), Ok(true));
        session.delivery().unwrap().row_begun(detail2, 190).unwrap();
        let d1_post = &session.device().alive.view.of(Instance(detail1.instance)).unwrap().nested[0].state;
        let uncreated_y2 = d1_post.made[0].expect("Detail1 uncreated Y2");
        let uncreated_m_y2 = d1_post.live_motions.iter().flatten().next().expect("uncreated M_Y2").motion;
        assert_ne!(arm_x, uncreated_y2);
        assert_ne!(motion_x, uncreated_m_y2);
        assert!(!live_ids.contains(&uncreated_y2) && !live_motions.contains(&uncreated_m_y2));
        let snap_hero = &session.surface_pre_flushed.get(&detail1.instance).unwrap().nested[0].state;
        assert_eq!(snap_hero.made[0], Some(arm_x), "snapshot records pre-delivery emitted arm X");
        assert_eq!(
            snap_hero.live_motions.iter().flatten().next().map(|m| m.motion),
            Some(motion_x),
            "snapshot records pre-delivery live motion M_X (not uncreated M_Y2)"
        );

        // 4. Pop still-waiting Detail1 before releasing (and mark Detail2 left), then round Home:
        //    MUST emit End(M_X) and Drop(hero_root) cleanly (never End(M_Y2) or Drop(Y2))!
        let wake_pop_d1 = session.wake_asked().expect("pop_d1 wake");
        session.delivery().unwrap().wake(wake_pop_d1).unwrap();
        session.left(detail2).unwrap();
        apply_tracking(&mut session, &mut live_ids, &mut live_motions, &mut drop_counts, &mut end_counts);
        assert_eq!(end_counts.get(&motion_x).copied().unwrap_or(0), 1, "live motion M_X ended once");
        assert_eq!(end_counts.get(&uncreated_m_y2).copied().unwrap_or(0), 0, "uncreated M_Y2 never ended");
        assert_eq!(drop_counts.get(&hero_root).copied().unwrap_or(0), 1, "Hero root dropped once");
        assert_eq!(drop_counts.get(&uncreated_y2).copied().unwrap_or(0), 0, "uncreated Y2 never dropped");
        assert!(!live_motions.contains(&motion_x) && !live_ids.contains(&hero_root), "zero leaked motion or root");
    }

    /// UNIV-8305 r4 P1 #2 + P1 #3 on a zero-`.riv` empty surface:
    /// - P1 #3: popping a mounted `presentation="move"` row (`Checkout`) BEFORE
    ///   its entering `row_begun` is delivered chooses `RowStep::Cut` so
    ///   `Plans`'s modified `Progress` is never clobbered by `Checkout`'s
    ///   untouched placeholder.
    /// - P1 #2: when forward carry (`row_begun`), pop, back carry (`row_begun`),
    ///   and `left` all happen before the next page round, `apply_page` replays
    ///   the leaving row's earlier forward `Move` BEFORE the bottom row's
    ///   later back `Move`, and BOTH BEFORE `Checkout`'s teardown `Drop`.
    #[test]
    fn empty_surface_move_pop_before_begun_and_same_round_forward_back_order() {
        const MOVE_R4_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  plans "/"
  checkout "/checkout"

event client opened()

component Main
  on opened
    begin
  action begin
    nav = push(nav, path("plans"))
  action go_checkout
    nav = push(nav, path("checkout"))
  action do_pop
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=go_checkout) presentation="cover"
      if e.name == "checkout"
        Checkout(back=do_pop) presentation="custom"

component Progress transferable
  state taps = 0
  action tap
    taps = taps + 1
  view
    button id="progress_tap" press=tap width=120 height=40 background-color="#2563EB"
      text "Taps" color="#FFFFFF" font-size=14

component Plans
  props
    next: action
  view
    column width=390 height=844 padding=16 gap=12 background-color="#FFFFFF"
      Progress id="shared_progress" shared-element="shared_progress"
      button id="next_btn" press=next width=160 height=48 background-color="#111111"
        text "Next" color="#FFFFFF" font-size=16

component Checkout
  props
    back: action
  view
    column width=390 height=844 padding=16 gap=12 background-color="#F8FAFC"
      Progress id="shared_progress" shared-element="shared_progress"
      button id="back_btn" press=back width=160 height=48 background-color="#DC2626"
        text "Back" color="#FFFFFF" font-size=16
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            MOVE_R4_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "empty-move-r4", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{r:#?}"));
        let (mut session, _) = Session::open(
            &primer_plan::encode_plan(plan.tables()).unwrap(),
        )
        .expect("empty-surface session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let plans = session.presented(0).unwrap().presentation;
        session.round(plans, true, &[], &mut |_| true).unwrap();

        let comp_id = |name: &str| -> ComponentId {
            plan.tables()
                .components
                .iter()
                .enumerate()
                .find_map(|(i, c)| (plan.tables().string(c.name) == Some(name)).then(|| ComponentId(u32::try_from(i).unwrap())))
                .expect(name)
        };
        let plans_comp = comp_id("Plans");
        let checkout_comp = comp_id("Checkout");
        let progress_comp = comp_id("Progress");
        let back_obj = names.object(checkout_comp, "back_btn").expect("back_btn");
        let back_elem = plan
            .instance_content(checkout_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(back_obj)))
            .expect("back_btn elem");
        let back_offset = plan.instance_place(back_elem).unwrap();

        let progress_tap_obj = names.object(progress_comp, "progress_tap").expect("progress_tap");
        let progress_elem = plan
            .instance_content(progress_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(progress_tap_obj)))
            .expect("progress_tap elem");
        let plans_view = session.device().alive.view.of(Instance(plans.instance)).unwrap();
        let plans_root_id = plans_view.state.as_ref().unwrap().made_with.unwrap();
        let progress_base = plans_view.nested[0].state.made_with.unwrap();
        let progress_tap_id = progress_base + plan.instance_place(progress_elem).unwrap();

        // Tap Progress on Plans: taps 0 -> 1.
        session.delivery().unwrap().scene_press(plans, PressTarget::Created(progress_tap_id), &[], 150).unwrap();
        session.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(
            session.device().alive.view.of(Instance(plans.instance)).unwrap().nested[0].state.slots[0],
            primer_plan::Value::Number(Number::new(1.0).unwrap()),
        );

        let next_obj = names.object(plans_comp, "next_btn").expect("next_btn");
        let next_elem = plan
            .instance_content(plans_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(next_obj)))
            .expect("next_btn elem");
        let next_id = plans_root_id + plan.instance_place(next_elem).unwrap();

        // --- P1 #3: Push & mount Checkout, then pop BEFORE entering `row_begun` ---
        session.delivery().unwrap().scene_press(plans, PressTarget::Created(next_id), &[], 200).unwrap();
        let checkout1 = session.presented(1).unwrap().presentation;
        assert_eq!(session.write_phase(checkout1, Phase::Entering), Ok(true));
        session.round(plans, true, &[], &mut |_| true).unwrap();

        // Pop without delivering entering row_begun.
        let back1_id = session.device().alive.view.of(Instance(checkout1.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap() + back_offset;
        session.delivery().unwrap().scene_press(plans, PressTarget::Created(back1_id), &[], 210).unwrap();
        assert_eq!(session.presented_count(), 1);
        assert_eq!(session.write_phase(checkout1, Phase::Exiting), Ok(true));
        assert!(
            matches!(session.row_step(checkout1), Ok(RowStep::Fade(PresentationDurations { entering_ms, exiting_ms })) if entering_ms > 0 && exiting_ms > 0),
            "popping Checkout before entering row_begun must Fade instead of back-carrying untouched placeholder: {:?}",
            session.row_step(checkout1)
        );
        // Even if a host calls row_begun on the non-carrying exit, it must be a no-op.
        session.delivery().unwrap().row_begun(checkout1, 215).unwrap();
        session.left(checkout1).unwrap();
        session.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(
            session.device().alive.view.of(Instance(plans.instance)).unwrap().nested[0].state.slots[0],
            primer_plan::Value::Number(Number::new(1.0).unwrap()),
            "Plans's modified Progress (taps == 1) must NOT be clobbered"
        );

        // --- P1 #2: Mount Checkout2, then forward carry + pop + back carry + left ALL before next round ---
        session.delivery().unwrap().scene_press(plans, PressTarget::Created(next_id), &[], 300).unwrap();
        let checkout2 = session.presented(1).unwrap().presentation;
        let checkout2_root_id = session.device().alive.view.of(Instance(checkout2.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
        assert_eq!(session.write_phase(checkout2, Phase::Entering), Ok(true));
        session.round(plans, true, &[], &mut |_| true).unwrap();

        // Forward carry (Plans -> Checkout2), NO round yet.
        session.delivery().unwrap().row_begun(checkout2, 310).unwrap();
        // Pop Checkout2, write Exiting, back carry (Checkout2 -> Plans), mark left — STILL before round!
        let back2_id = checkout2_root_id + back_offset;
        session.delivery().unwrap().scene_press(plans, PressTarget::Created(back2_id), &[], 320).unwrap();
        assert_eq!(session.presented_count(), 1);
        assert_eq!(session.write_phase(checkout2, Phase::Exiting), Ok(true));
        assert!(matches!(
            session.row_step(checkout2),
            Ok(RowStep::Move { length_ms, .. }) if length_ms > 0
        ));
        session.delivery().unwrap().row_begun(checkout2, 325).unwrap();
        session.left(checkout2).unwrap();

        let mut applied = Vec::new();
        session
            .round(plans, true, &[], &mut |op| {
                applied.push(op.clone());
                true
            })
            .unwrap();
        let cmds = decode_command_tags_and_refs(&applied);
        // TAG_MOVE = 4, TAG_DROP = 3.
        let forward_move = cmds
            .iter()
            .position(|&(tag, id, parent)| tag == 4 && id == progress_base && parent == checkout2_root_id)
            .expect("forward Move of Progress under Checkout2 root");
        let back_move = cmds
            .iter()
            .position(|&(tag, id, parent)| tag == 4 && id == progress_base && parent == plans_root_id)
            .expect("back Move of Progress back under Plans root");
        let teardown_drop = cmds
            .iter()
            .position(|&(tag, id, _)| tag == 3 && id == checkout2_root_id)
            .expect("teardown Drop of Checkout2 root");
        assert!(
            forward_move < back_move && back_move < teardown_drop,
            "commands must execute in causal order forward_move({forward_move}) < back_move({back_move}) < teardown_drop({teardown_drop}): {cmds:?}"
        );
        assert_eq!(
            session.device().alive.view.of(Instance(plans.instance)).unwrap().nested[0].state.slots[0],
            primer_plan::Value::Number(Number::new(1.0).unwrap()),
            "Plans retains live carried Progress (taps == 1)"
        );
    }

    /// UNIV-8305 r4 P2 #4: when a round reports a Back press on `Detail`
    /// followed by `Detail`'s root-component `animationend` completion (same
    /// component-local name `"animationend 1"` as `Home`'s root animation),
    /// `Session::round` must NOT deliver `Detail`'s completion (or a raw
    /// unprefixed `"animationend 1"`) to the awakened `Home`, while still
    /// delivering `Home`'s own `#m <home_def_base> animationend 1`.
    #[test]
    fn empty_surface_departing_row_root_animationend_does_not_fire_on_awakened_row() {
        const ROOT_ANIM_SESSION_NUX: &[(&str, &str)] = &[(
            "main.pr",
            r##"routes nav
  home "/"
  detail "/detail"

event client opened()

keyframes fade
  0% opacity=0.4
  100% opacity=1

component Main
  on opened
    begin
  action begin
    nav = push(nav, path("home"))
  action open_detail
    nav = push(nav, path("detail"))
  action go_back
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go_detail=open_detail) presentation="cover"
      if e.name == "detail"
        Detail(go_back=go_back) presentation="none"

component Home
  props
    go_detail: action
  state done = 0
  action on_done
    done = done + 1
  view
    column width=390 height=844 background-color="#FFFFFF"
      box width=80 height=40 background-color="#2563EB" animation="fade 200ms linear" animationend=on_done
      button id="open_btn" press=go_detail width=160 height=48 background-color="#2563EB"
        text "Open" color="#FFFFFF" font-size=16

component Detail
  props
    go_back: action
  state done = 0
  action on_done
    done = done + 1
  view
    column width=390 height=844 background-color="#F8FAFC"
      box width=80 height=40 background-color="#16A34A" animation="fade 200ms linear" animationend=on_done
      button id="back_btn" press=go_back width=160 height=48 background-color="#DC2626"
        text "Back" color="#FFFFFF" font-size=16
"##,
        )];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            ROOT_ANIM_SESSION_NUX,
            "main",
            &primer_compile::Header { app: "app", experience: "empty-root-anim-isolation", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{r:#?}"));
        let (mut session, _) = Session::open(
            &primer_plan::encode_plan(plan.tables()).unwrap(),
        )
        .expect("empty-surface session opens");
        session.delivery().unwrap().start("opened", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;
        session.round(home, true, &[], &mut |_| true).unwrap();

        let comp_id = |name: &str| -> ComponentId {
            plan.tables()
                .components
                .iter()
                .enumerate()
                .find_map(|(i, c)| (plan.tables().string(c.name) == Some(name)).then(|| ComponentId(u32::try_from(i).unwrap())))
                .expect(name)
        };
        let home_comp = comp_id("Home");
        let detail_comp = comp_id("Detail");
        let created_id_of = |session: &Session, pres: Presentation, comp: ComponentId, obj_name: &str| -> u64 {
            let obj = names.object(comp, obj_name).expect(obj_name);
            let elem = plan
                .instance_content(comp)
                .iter()
                .copied()
                .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(obj)))
                .expect(obj_name);
            session.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap()
                + plan.instance_place(elem).unwrap()
        };

        let home_def_base = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().live_motions[0]
            .as_ref()
            .unwrap()
            .def_base;
        let open_id = created_id_of(&session, home, home_comp, "open_btn");
        session.delivery().unwrap().scene_press(home, PressTarget::Created(open_id), &[], 150).unwrap();
        let detail = session.presented(1).unwrap().presentation;
        assert_eq!(session.write_phase(detail, Phase::Entering), Ok(false));
        session.round(home, true, &[], &mut |_| true).unwrap();

        let detail_def_base = session.device().alive.view.of(Instance(detail.instance)).unwrap().state.as_ref().unwrap().live_motions[0]
            .as_ref()
            .unwrap()
            .def_base;
        assert_ne!(home_def_base, detail_def_base, "Home and Detail root motions must have distinct def_bases");
        let back_id = created_id_of(&session, detail, detail_comp, "back_btn");
        let detail_end = format!("#m {detail_def_base} animationend 1");
        let home_end = format!("#m {home_def_base} animationend 1");

        // One round delivers Back press on Detail followed by Detail's animationend AND raw "animationend 1".
        let reports = [
            Reported { listener_target: None, created_id: Some(back_id), event: Some(TAP_EVENT), path: Vec::new(), text: None, script_event: None },
            Reported { listener_target: None, created_id: None, event: Some(&detail_end), path: Vec::new(), text: None, script_event: None },
            Reported { listener_target: None, created_id: None, event: Some("animationend 1"), path: Vec::new(), text: None, script_event: None },
        ];
        session.round(home, true, &reports, &mut |_| true).unwrap();
        assert_eq!(session.presented_count(), 1, "Detail popped");
        assert!(!session.device().alive.view.of(Instance(home.instance)).unwrap().asleep, "Home awakened");
        assert_eq!(
            session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().slots[0],
            primer_plan::Value::Number(Number::new(0.0).unwrap()),
            "Home's animationend handler must NOT fire on departing Detail's completion or raw animationend 1"
        );

        // Delivering Home's own tagged completion fires Home's handler (done 0 -> 1).
        let home_reports = [Reported {
            listener_target: None,
            created_id: None,
            event: Some(&home_end),
            path: Vec::new(),
            text: None,
            script_event: None,
        }];
        session.round(home, true, &home_reports, &mut |_| true).unwrap();
        assert_eq!(
            session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().slots[0],
            primer_plan::Value::Number(Number::new(1.0).unwrap()),
            "Home's own tagged animationend completion must fire Home's handler"
        );
    }

    /// UNIV-8345 P1 + UNIV-8368: Zero-`.riv` empty-surface `presentation="fade"`
    /// and `presentation="move"` (both non-carried and carried `transferable`)
    /// run real timed animations with non-zero halves, emit intermediate opacity
    /// updates and signal `Half::Entered`/`Half::Exited` when Reduce Motion is
    /// off, and per the 2026-11-29 ruling (`plans/nux-motion-plan.md:157`) play
    /// timed plain fades (with instant carries before the fade) when Reduce
    /// Motion is on.
    #[test]
    fn empty_surface_fade_and_move_animate_over_time_and_fade_under_reduce_motion() {
        const SRC: &str = r#"routes nav
  plans "/plans"
  faded "/faded"
  moved_plain "/moved_plain"
  moved_carry "/moved_carry"

event client started()

component App
  on started
    open_plans

  action open_plans
    nav = push(nav, path("plans"))

  action push_fade
    nav = push(nav, path("faded"))

  action push_plain_move
    nav = push(nav, path("moved_plain"))

  action push_carry_move
    nav = push(nav, path("moved_carry"))

  action pop_top
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(go_fade=push_fade, go_plain=push_plain_move, go_carry=push_carry_move) presentation="cover"
      if e.name == "faded"
        Faded(go_back=pop_top) presentation="fade"
      if e.name == "moved_plain"
        PlainMove(go_back=pop_top) presentation="custom"
      if e.name == "moved_carry"
        CarryMove(go_back=pop_top) presentation="custom"

component Badge transferable
  state hits = 0
  action bump
    hits = hits + 1
  view
    button id="badge_btn" press=bump
      text "B"

component Plans
  props
    go_fade: action
    go_plain: action
    go_carry: action
  view
    column
      Badge id="shared_badge" shared-element="shared_badge"
      button id="fade_btn" press=go_fade
        text "Fade"
      button id="plain_btn" press=go_plain
        text "PlainMove"
      button id="carry_btn" press=go_carry
        text "CarryMove"

component Faded
  props
    go_back: action
  view
    column
      button id="back_btn" press=go_back
        text "Back"

component PlainMove
  props
    go_back: action
  view
    column
      button id="back_btn" press=go_back
        text "Back"

component CarryMove
  props
    go_back: action
  view
    column
      Badge id="shared_badge" shared-element="shared_badge"
      button id="back_btn" press=go_back
        text "Back"
"#;

        let files = [("main.pr", SRC)];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            &files,
            "main",
            &primer_compile::Header { app: "app", experience: "empty-fade-move", version: 1 },
        )
        .unwrap_or_else(|refused| panic!("{refused:#?}"));
        assert!(scene.file.is_empty(), "Stage 8b-1 emits zero .riv scene bytes");

        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");
        let open_session = |reduce_motion: bool| {
            let (mut s, _) = Session::open(&plan_bytes).expect("open");
            if reduce_motion {
                let mut env = s.environment();
                env.reduce_motion = true;
                s.delivery().unwrap().environment(env, 0).unwrap();
            }
            s.delivery().unwrap().start("started", 100).unwrap();
            let p = s.presented(0).unwrap().presentation;
            s.round(p, true, &[], &mut |_| true).unwrap();
            s
        };

        let created_id = |s: &Session, pres: Presentation, comp: ComponentId, id: &str| -> u64 {
            let obj = names.object(comp, id).expect(id);
            let el = s
                .plan
                .instance_content(comp)
                .iter()
                .copied()
                .find(|&el| s.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(obj)))
                .expect("element");
            let base = s.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
            base + s.plan.instance_place(el).unwrap()
        };

        let extract_opacity_sets = |ops: &[Operation], target_id: u64| -> Vec<f32> {
            let mut values = Vec::new();
            for op in ops {
                match op {
                    Operation::SetCreated { id, property: 18, value: primer_plan::property::Written::Number(v), .. }
                        if *id == target_id =>
                    {
                        values.push(*v);
                    }
                    Operation::Commands { buffer, .. } => {
                        if buffer.len() < 24 {
                            continue;
                        }
                        let mut offset = 24usize;
                        while offset + 8 <= buffer.len() {
                            let tag = u16::from_le_bytes(buffer[offset..offset + 2].try_into().unwrap());
                            let len = u32::from_le_bytes(buffer[offset + 4..offset + 8].try_into().unwrap()) as usize;
                            if len < 8 || offset + len > buffer.len() {
                                break;
                            }
                            if tag == 2 && len >= 28 {
                                let rec = &buffer[offset..offset + len];
                                let ref_kind = u32::from_le_bytes(rec[8..12].try_into().unwrap());
                                let id = u64::from_le_bytes(rec[12..20].try_into().unwrap());
                                let prop = u16::from_le_bytes(rec[20..22].try_into().unwrap());
                                let vk = rec[22];
                                if ref_kind == 2 && id == target_id && prop == 18 && vk == 1 {
                                    values.push(f32::from_le_bytes(rec[24..28].try_into().unwrap()));
                                }
                            }
                            offset += len;
                        }
                    }
                    _ => {}
                }
            }
            values
        };

        // --- 1. Reduce Motion OFF: fade, non-carried move, and carried move all animate ---
        let mut s = open_session(false);
        let plans = s.presented(0).unwrap().presentation;
        let plans_comp = s.plan.tables().stack_routes[0].component;

        // 1a. presentation="fade"
        let fade_btn = created_id(&s, plans, plans_comp, "fade_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(fade_btn), &[], 1_000).unwrap();
        let faded = s.presented(1).unwrap().presentation;
        let faded_root = s.device().alive.view.of(Instance(faded.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
        assert_eq!(s.write_phase(faded, Phase::Entering), Ok(true));
        let entering_ms = match s.row_step(faded) {
            Ok(RowStep::Fade(PresentationDurations { entering_ms, exiting_ms })) => {
                assert!(entering_ms > 0 && exiting_ms > 0);
                entering_ms
            }
            other => panic!("expected timed RowStep::Fade, got {other:?}"),
        };
        let mut ops0 = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            ops0.push(op.clone());
            true
        }).unwrap();
        let op0 = extract_opacity_sets(&ops0, faded_root);
        assert_eq!(op0.last().copied(), Some(0.0), "fade starts at opacity 0.0: {op0:?}");
        assert_eq!(s.half(faded), Ok(None));

        // Midpoint: intermediate opacity strictly in (0, 1) and half still None.
        s.set_now(1_000 + i64::from(entering_ms / 2));
        let mut ops_mid = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            ops_mid.push(op.clone());
            true
        }).unwrap();
        let op_mid = extract_opacity_sets(&ops_mid, faded_root);
        let mid_v = *op_mid.last().expect("midpoint opacity write");
        assert!(mid_v > 0.05 && mid_v < 0.95, "midpoint fade opacity must be intermediate, got {mid_v}");
        assert_eq!(s.half(faded), Ok(None));

        // End: opacity reaches 1.0 and Half::Entered is signaled.
        s.set_now(1_000 + i64::from(entering_ms));
        let mut ops_end = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            ops_end.push(op.clone());
            true
        }).unwrap();
        assert_eq!(extract_opacity_sets(&ops_end, faded_root).last().copied(), Some(1.0));
        assert_eq!(s.half(faded), Ok(Some(Half::Entered)));
        assert_eq!(s.write_phase(faded, Phase::Idle), Ok(true));
        s.round(plans, true, &[], &mut |_| true).unwrap();

        // Exit fade: 1.0 -> intermediate -> 0.0 + Half::Exited.
        let faded_comp = s.plan.tables().stack_routes[1].component;
        let back_btn = created_id(&s, faded, faded_comp, "back_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(back_btn), &[], 2_000).unwrap();
        assert_eq!(s.write_phase(faded, Phase::Exiting), Ok(true));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        s.set_now(2_000 + i64::from(entering_ms / 2));
        let mut exit_mid_ops = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            exit_mid_ops.push(op.clone());
            true
        }).unwrap();
        let exit_mid = *extract_opacity_sets(&exit_mid_ops, faded_root).last().expect("exit midpoint opacity");
        assert!(exit_mid > 0.05 && exit_mid < 0.95, "exit midpoint opacity must be intermediate, got {exit_mid}");
        s.set_now(2_000 + i64::from(entering_ms));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(faded), Ok(Some(Half::Exited)));
        s.left(faded).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();

        // 1b. Non-carried presentation="move" animates as timed Fade (NOT Cut).
        let plain_btn = created_id(&s, plans, plans_comp, "plain_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(plain_btn), &[], 3_000).unwrap();
        let plain_move = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(plain_move, Phase::Entering), Ok(true));
        assert!(
            matches!(s.row_step(plain_move), Ok(RowStep::Fade(PresentationDurations { entering_ms, exiting_ms })) if entering_ms > 0 && exiting_ms > 0),
            "non-carried empty-surface move must animate with non-zero FadeHalves: {:?}",
            s.row_step(plain_move)
        );
        s.round(plans, true, &[], &mut |_| true).unwrap();
        s.set_now(3_000 + i64::from(entering_ms));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(plain_move), Ok(Some(Half::Entered)));
        s.write_phase(plain_move, Phase::Idle).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();
        let plain_comp = s.plan.tables().stack_routes[2].component;
        let plain_back = created_id(&s, plain_move, plain_comp, "back_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(plain_back), &[], 4_000).unwrap();
        s.write_phase(plain_move, Phase::Exiting).unwrap();
        s.left(plain_move).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();

        // 1c. Carried presentation="move" reports Move with NON-ZERO length_ms when Reduce Motion is OFF.
        let carry_btn = created_id(&s, plans, plans_comp, "carry_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(carry_btn), &[], 5_000).unwrap();
        let carry_move = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(carry_move, Phase::Entering), Ok(true));
        assert!(
            matches!(s.row_step(carry_move), Ok(RowStep::Move { length_ms, .. }) if length_ms > 0),
            "carried empty-surface move with Reduce Motion OFF must report non-zero Move: {:?}",
            s.row_step(carry_move)
        );

        // --- 2. Reduce Motion ON: fade stays a fade, move degrades to fade, carried move lands at once then fades ---
        let mut rm = open_session(true);
        let rm_plans = rm.presented(0).unwrap().presentation;

        let rm_fade_btn = created_id(&rm, rm_plans, plans_comp, "fade_btn");
        rm.delivery().unwrap().scene_press(rm_plans, PressTarget::Created(rm_fade_btn), &[], 1_000).unwrap();
        let rm_faded = rm.presented(1).unwrap().presentation;
        assert_eq!(rm.write_phase(rm_faded, Phase::Entering), Ok(true));
        assert!(
            matches!(rm.row_step(rm_faded), Ok(RowStep::Fade(PresentationDurations { entering_ms, exiting_ms })) if entering_ms > 0 && exiting_ms > 0),
            "Reduce Motion fade stays a timed fade: {:?}",
            rm.row_step(rm_faded)
        );
        rm.round(rm_plans, true, &[], &mut |_| true).unwrap();
        rm.set_now(1_000 + i64::from(entering_ms));
        rm.round(rm_plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(rm.half(rm_faded), Ok(Some(Half::Entered)));
        assert_eq!(rm.write_phase(rm_faded, Phase::Idle), Ok(true));
        rm.round(rm_plans, true, &[], &mut |_| true).unwrap();
        let rm_back = created_id(&rm, rm_faded, faded_comp, "back_btn");
        rm.delivery().unwrap().scene_press(rm_plans, PressTarget::Created(rm_back), &[], 2_000).unwrap();
        assert_eq!(rm.write_phase(rm_faded, Phase::Exiting), Ok(true));
        assert!(
            matches!(rm.row_step(rm_faded), Ok(RowStep::Fade(PresentationDurations { entering_ms, exiting_ms })) if entering_ms > 0 && exiting_ms > 0),
            "Reduce Motion fade exit stays a timed fade: {:?}",
            rm.row_step(rm_faded)
        );
        rm.round(rm_plans, true, &[], &mut |_| true).unwrap();
        rm.set_now(2_000 + i64::from(entering_ms));
        rm.round(rm_plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(rm.half(rm_faded), Ok(Some(Half::Exited)));
        rm.left(rm_faded).unwrap();
        rm.round(rm_plans, true, &[], &mut |_| true).unwrap();

        let rm_plain_btn = created_id(&rm, rm_plans, plans_comp, "plain_btn");
        rm.delivery().unwrap().scene_press(rm_plans, PressTarget::Created(rm_plain_btn), &[], 3_000).unwrap();
        let rm_plain = rm.presented(1).unwrap().presentation;
        assert_eq!(rm.write_phase(rm_plain, Phase::Entering), Ok(true));
        assert!(
            matches!(rm.row_step(rm_plain), Ok(RowStep::Fade(PresentationDurations { entering_ms, exiting_ms })) if entering_ms > 0 && exiting_ms > 0),
            "Reduce Motion non-carried move degrades to timed fade: {:?}",
            rm.row_step(rm_plain)
        );
        rm.round(rm_plans, true, &[], &mut |_| true).unwrap();
        rm.set_now(3_000 + i64::from(entering_ms));
        rm.round(rm_plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(rm.half(rm_plain), Ok(Some(Half::Entered)));
        rm.write_phase(rm_plain, Phase::Idle).unwrap();
        rm.round(rm_plans, true, &[], &mut |_| true).unwrap();
        let rm_plain_back = created_id(&rm, rm_plain, plain_comp, "back_btn");
        rm.delivery().unwrap().scene_press(rm_plans, PressTarget::Created(rm_plain_back), &[], 4_000).unwrap();
        assert_eq!(rm.write_phase(rm_plain, Phase::Exiting), Ok(true));
        rm.left(rm_plain).unwrap();
        rm.round(rm_plans, true, &[], &mut |_| true).unwrap();

        let rm_carry_btn = created_id(&rm, rm_plans, plans_comp, "carry_btn");
        rm.delivery().unwrap().scene_press(rm_plans, PressTarget::Created(rm_carry_btn), &[], 5_000).unwrap();
        let rm_carry = rm.presented(1).unwrap().presentation;
        assert_eq!(rm.write_phase(rm_carry, Phase::Entering), Ok(true));
        assert!(
            matches!(rm.row_step(rm_carry), Ok(RowStep::FadeCarrying { halves: PresentationDurations { entering_ms, exiting_ms }, .. }) if entering_ms > 0 && exiting_ms > 0),
            "Reduce Motion carried move plays timed FadeCarrying: {:?}",
            rm.row_step(rm_carry)
        );
    }

    /// UNIV-8345 r3 (P1 + P2 #1 + P2 #2 + P2 #3):
    /// - Non-carried `presentation="move"` with shared `id="hero"` chooses
    ///   `RowStep::Move` with non-zero `length_ms` (and degrades to a plain
    ///   fade under Reduce Motion).
    /// - Dynamic root `opacity=alpha` (`alpha = 0.5`) settles at `0.5` (NOT `1.0`).
    /// - Popping an entering fade row mid-entrance immediately signals
    ///   `Half::Entered` (no freeze), ignores `Phase::Idle` opacity restore, and
    ///   decreases monotonically from the interrupted partial opacity down to `0.0`
    ///   with NO flash to `1.0`.
    /// - Exiting fade exclusions are strictly scoped to the row's own native page
    ///   so another native page's matching command IDs never suppress exiting fade
    ///   opacity writes.
    #[test]
    fn empty_surface_r3_move_step_dynamic_opacity_interrupted_fade_and_page_scoped_exclusions() {
        const SRC: &str = r##"routes nav
  home "/"
  hero_move "/hero"
  dyn_fade "/dyn"
  sheet_page "/sheet"
  sheet_fade "/sheet-fade"

event client started()

component App
  on started
    open_home
  action open_home
    nav = push(nav, path("home"))
  action go_hero
    nav = push(nav, path("hero_move"))
  action go_dyn
    nav = push(nav, path("dyn_fade"))
  action go_sheet
    nav = push(nav, path("sheet_page"))
  action go_sheet_fade
    nav = push(nav, path("sheet_fade"))
  action go_back
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go_hero=go_hero, go_dyn=go_dyn, go_sheet=go_sheet) presentation="cover"
      if e.name == "hero_move"
        HeroMove(go_back=go_back) presentation="custom"
      if e.name == "dyn_fade"
        DynFade(go_back=go_back) presentation="fade"
      if e.name == "sheet_page"
        SheetPage(go_fade=go_sheet_fade, go_back=go_back) presentation="sheet" swipe="back_btn"
      if e.name == "sheet_fade"
        SheetFade(go_back=go_back) presentation="fade"

component Home
  props
    go_hero: action
    go_dyn: action
    go_sheet: action
  view
    column width=390 height=844
      box id="hero" shared-element="hero" width=64 height=64 background-color="#ff6600"
      button id="hero_btn" press=go_hero
        text "Hero"
      button id="dyn_btn" press=go_dyn
        text "Dyn"
      button id="sheet_btn" press=go_sheet
        text "Sheet"

component HeroMove
  props
    go_back: action
  view
    column width=390 height=844
      box id="hero" shared-element="hero" width=320 height=320 background-color="#00cc66"
      button id="back_btn" press=go_back
        text "Back"

component DynFade
  props
    go_back: action
  state alpha = 0.5
  view
    column id="dyn_root" width=390 height=844 opacity=alpha
      button id="back_btn" press=go_back
        text "Back"

component SheetPage
  props
    go_fade: action
    go_back: action
  view
    column width=390 height=844
      button id="sf_btn" press=go_fade
        text "SF"
      button id="back_btn" press=go_back
        text "Back"

component SheetFade
  props
    go_back: action
  view
    column id="sf_root" width=390 height=844
      button id="back_btn" press=go_back
        text "Back"
"##;
        let files = [("main.pr", SRC)];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            &files,
            "main",
            &primer_compile::Header { app: "app", experience: "empty-r3", version: 1 },
        )
        .unwrap_or_else(|refused| panic!("{refused:#?}"));
        assert!(scene.file.is_empty());

        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("plan");

        let created_id = |s: &Session, pres: Presentation, comp: ComponentId, id: &str| -> u64 {
            let obj = names.object(comp, id).expect(id);
            let el = s
                .plan
                .instance_content(comp)
                .iter()
                .copied()
                .find(|&el| s.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(obj)))
                .expect("element");
            let base = s.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
            base + s.plan.instance_place(el).unwrap()
        };
        let extract_opacity_sets = |ops: &[Operation], target_id: u64| -> Vec<f32> {
            let mut values = Vec::new();
            for op in ops {
                match op {
                    Operation::SetCreated { id, property: 18, value: primer_plan::property::Written::Number(v), .. }
                        if *id == target_id =>
                    {
                        values.push(*v);
                    }
                    Operation::Commands { buffer, .. } => {
                        if buffer.len() < 24 {
                            continue;
                        }
                        let mut offset = 24usize;
                        while offset + 8 <= buffer.len() {
                            let tag = u16::from_le_bytes(buffer[offset..offset + 2].try_into().unwrap());
                            let len = u32::from_le_bytes(buffer[offset + 4..offset + 8].try_into().unwrap()) as usize;
                            if len < 8 || offset + len > buffer.len() {
                                break;
                            }
                            if tag == 2 && len >= 28 {
                                let rec = &buffer[offset..offset + len];
                                let ref_kind = u32::from_le_bytes(rec[8..12].try_into().unwrap());
                                let id = u64::from_le_bytes(rec[12..20].try_into().unwrap());
                                let prop = u16::from_le_bytes(rec[20..22].try_into().unwrap());
                                let vk = rec[22];
                                if ref_kind == 2 && id == target_id && prop == 18 && vk == 1 {
                                    values.push(f32::from_le_bytes(rec[24..28].try_into().unwrap()));
                                }
                            }
                            offset += len;
                        }
                    }
                    _ => {}
                }
            }
            values
        };

        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        s.delivery().unwrap().start("started", 100).unwrap();
        let home = s.presented(0).unwrap().presentation;
        s.round(home, true, &[], &mut |_| true).unwrap();
        let home_comp = s.plan.tables().stack_routes[0].component;
        let hero_comp = s.plan.tables().stack_routes[1].component;
        let dyn_comp = s.plan.tables().stack_routes[2].component;
        let sheet_comp = s.plan.tables().stack_routes[3].component;
        let sf_comp = s.plan.tables().stack_routes[4].component;

        // 1. P1: non-carried presentation="move" with shared id="hero" chooses RowStep::Move!
        let hero_btn = created_id(&s, home, home_comp, "hero_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(hero_btn), &[], 1_000).unwrap();
        let hero_pres = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(hero_pres, Phase::Entering), Ok(true));
        assert!(
            matches!(s.row_step(hero_pres), Ok(RowStep::Move { length_ms, .. }) if length_ms > 0),
            "non-carried shared-id move must report RowStep::Move: {:?}",
            s.row_step(hero_pres)
        );
        s.round(home, true, &[], &mut |_| true).unwrap();
        s.set_now(1_400);
        s.round(home, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(hero_pres), Ok(Some(Half::Entered)));
        s.write_phase(hero_pres, Phase::Idle).unwrap();
        s.round(home, true, &[], &mut |_| true).unwrap();
        let hero_back = created_id(&s, hero_pres, hero_comp, "back_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(hero_back), &[], 1_500).unwrap();
        assert_eq!(s.write_phase(hero_pres, Phase::Exiting), Ok(true));
        assert!(
            matches!(s.row_step(hero_pres), Ok(RowStep::Move { length_ms, .. }) if length_ms > 0),
            "reverse non-carried shared-id move must report RowStep::Move: {:?}",
            s.row_step(hero_pres)
        );
        s.left(hero_pres).unwrap();
        s.round(home, true, &[], &mut |_| true).unwrap();

        // 2. P2 #1: dynamic root opacity=alpha (alpha=0.5) settles at 0.5, NOT 1.0!
        let dyn_btn = created_id(&s, home, home_comp, "dyn_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(dyn_btn), &[], 2_000).unwrap();
        let dyn_pres = s.presented(1).unwrap().presentation;
        let dyn_root = created_id(&s, dyn_pres, dyn_comp, "dyn_root");
        assert_eq!(s.write_phase(dyn_pres, Phase::Entering), Ok(true));
        s.round(home, true, &[], &mut |_| true).unwrap();
        s.set_now(2_400);
        let mut end_ops = Vec::new();
        s.round(home, true, &[], &mut |op| {
            end_ops.push(op.clone());
            true
        })
        .unwrap();
        let end_alpha = extract_opacity_sets(&end_ops, dyn_root).last().copied().expect("end opacity");
        assert!((end_alpha - 0.5).abs() < 0.01, "dynamic opacity=0.5 must reach 0.5, got {end_alpha}");
        let mut idle_ops = Vec::new();
        s.write_phase(dyn_pres, Phase::Idle).unwrap();
        s.round(home, true, &[], &mut |op| {
            idle_ops.push(op.clone());
            true
        })
        .unwrap();
        let idle_alpha = extract_opacity_sets(&idle_ops, dyn_root).last().copied().expect("idle opacity");
        assert!((idle_alpha - 0.5).abs() < 0.01, "Phase::Idle must settle dynamic opacity=0.5 to 0.5 (not 1.0), got {idle_alpha}");
        let dyn_back = created_id(&s, dyn_pres, dyn_comp, "back_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(dyn_back), &[], 2_500).unwrap();
        s.left(dyn_pres).unwrap();
        s.round(home, true, &[], &mut |_| true).unwrap();

        // 3. P2 #3: popping an entering fade row mid-entrance does NOT freeze and does NOT flash to 1.0!
        s.delivery().unwrap().scene_press(home, PressTarget::Created(dyn_btn), &[], 3_000).unwrap();
        let dyn2 = s.presented(1).unwrap().presentation;
        let dyn2_root = created_id(&s, dyn2, dyn_comp, "dyn_root");
        assert_eq!(s.write_phase(dyn2, Phase::Entering), Ok(true));
        s.round(home, true, &[], &mut |_| true).unwrap();
        s.set_now(3_120);
        let mut enter_mid_ops = Vec::new();
        s.round(home, true, &[], &mut |op| {
            enter_mid_ops.push(op.clone());
            true
        })
        .unwrap();
        let mid_alpha = extract_opacity_sets(&enter_mid_ops, dyn2_root).last().copied().expect("mid enter opacity");
        assert!(mid_alpha > 0.05 && mid_alpha < 0.45, "mid enter opacity for alpha=0.5 must be partial, got {mid_alpha}");

        // Pop mid-entrance at t=3_120: immediately signals Half::Entered!
        let dyn2_back = created_id(&s, dyn2, dyn_comp, "back_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(dyn2_back), &[], 3_120).unwrap();
        assert_eq!(s.half(dyn2), Ok(Some(Half::Entered)), "popping an entering row must immediately end entrance without freezing");
        // Ending the interrupted Arrive turn with Phase::Idle must NOT flash opacity to 0.5/1.0.
        s.write_phase(dyn2, Phase::Idle).unwrap();
        let mut after_idle_ops = Vec::new();
        s.round(home, true, &[], &mut |op| {
            after_idle_ops.push(op.clone());
            true
        })
        .unwrap();
        assert!(
            extract_opacity_sets(&after_idle_ops, dyn2_root).is_empty(),
            "Phase::Idle on an interrupted leaving row must not restore full opacity"
        );
        // Exiting fade starts at mid_alpha and decreases strictly monotonically to 0.0!
        assert_eq!(s.write_phase(dyn2, Phase::Exiting), Ok(true));
        let mut prev = mid_alpha + 0.001;
        for t in [3_120, 3_220, 3_320, 3_520] {
            s.set_now(t);
            let mut ops = Vec::new();
            s.round(home, true, &[], &mut |op| {
                ops.push(op.clone());
                true
            })
            .unwrap();
            let val = extract_opacity_sets(&ops, dyn2_root).last().copied().expect("exit opacity");
            assert!(
                val <= prev,
                "exit opacity at t={t} must never flash above {prev}, got {val}"
            );
            prev = val;
        }
        assert!(prev < 0.01, "interrupted exit fade must reach 0.0, got {prev}");
        assert_eq!(s.half(dyn2), Ok(Some(Half::Exited)));
        s.left(dyn2).unwrap();
        s.round(home, true, &[], &mut |_| true).unwrap();

        // 4. P2 #2: two native pages (`home` and `sheet`) allocate independent command IDs;
        //    an exiting fade on `sheet` whose base ID collides with `home` must still emit opacity!
        let sheet_btn = created_id(&s, home, home_comp, "sheet_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(sheet_btn), &[], 4_000).unwrap();
        let sheet = s.presented(1).unwrap().presentation;
        s.round(sheet, true, &[], &mut |_| true).unwrap();
        let sf_btn = created_id(&s, sheet, sheet_comp, "sf_btn");
        s.delivery().unwrap().scene_press(sheet, PressTarget::Created(sf_btn), &[], 4_100).unwrap();
        let sf = s.presented(2).unwrap().presentation;
        let sf_root = created_id(&s, sf, sf_comp, "sf_root");
        // Verify home's page and sheet's page both start from independent low command IDs,
        // or force-collide a base on `home` if needed to guarantee the collision test is active.
        let sf_base = s.device().alive.view.of(Instance(sf.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
        let home_orig_base = s.device.alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().made_with;
        s.device.alive.view.instances.iter_mut().find(|i| i.instance == Instance(home.instance)).unwrap().state.as_mut().unwrap().made_with = Some(sf_base);
        s.write_phase(sf, Phase::Entering).unwrap();
        s.round(sheet, true, &[], &mut |_| true).unwrap();
        s.set_now(4_500);
        s.round(sheet, true, &[], &mut |_| true).unwrap();
        s.write_phase(sf, Phase::Idle).unwrap();
        s.round(sheet, true, &[], &mut |_| true).unwrap();
        let sf_back = created_id(&s, sf, sf_comp, "back_btn");
        s.delivery().unwrap().scene_press(sheet, PressTarget::Created(sf_back), &[], 4_600).unwrap();
        assert_eq!(s.write_phase(sf, Phase::Exiting), Ok(true));
        s.set_now(4_800);
        let mut sheet_exit_ops = Vec::new();
        s.round(sheet, true, &[], &mut |op| {
            sheet_exit_ops.push(op.clone());
            true
        })
        .unwrap();
        let sheet_exit_alpha = extract_opacity_sets(&sheet_exit_ops, sf_root);
        assert!(
            !sheet_exit_alpha.is_empty(),
            "colliding command base on another native page (`home`) must NOT suppress exiting fade opacity on `sheet`"
        );
        // Restore home's base for clean test end.
        s.device.alive.view.instances.iter_mut().find(|i| i.instance == Instance(home.instance)).unwrap().state.as_mut().unwrap().made_with = home_orig_base;
    }

    /// UNIV-8345 r5 (P1 + P2 #2 + P2 #4):
    /// - P1: `LiveFlight` record IDs come from the shared monotonic command ID
    ///   sequence on the native page (never `1 << 62`), so every `Create` across
    ///   push -> pop -> push cycles stays strictly ascending for `IdMark`.
    /// - P2 #2: Mid-flight pop interruption seeds reverse `LiveFlight::fade`
    ///   (62036) and `LiveFlight::cornerTopLeft` (62037) from the exact last
    ///   applied live values instead of snapping to resting endpoints.
    /// - P2 #4: Authored row-root `opacity=0.5` scales `LiveFlight::fade` so
    ///   lifted descendants preserve row-root opacity across `stop_before`.
    #[test]
    fn empty_surface_r5_flight_id_monotonicity_and_interrupted_controls() {
        const SRC: &str = r##"routes nav
  home "/"
  detail "/detail"

event client started()

component App
  on started
    open_home
  action open_home
    nav = push(nav, path("home"))
  action go_detail
    nav = push(nav, path("detail"))
  action go_back
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go_detail=go_detail) presentation="cover"
      if e.name == "detail"
        Detail(go_back=go_back) presentation="custom"

component Home
  props
    go_detail: action
  view
    column width=390 height=844 opacity=0.5
      box id="hero" shared-element="hero" width=64 height=64 border-radius=8 background-color="#ff6600"
      button id="go_btn" press=go_detail
        text "Go"

component Detail
  props
    go_back: action
  view
    column width=390 height=844 opacity=0.5
      box id="hero" shared-element="hero" width=320 height=320 border-radius=24 background-color="#00cc6680"
      button id="back_btn" press=go_back
        text "Back"
"##;
        let files = [("main.pr", SRC)];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            &files,
            "main",
            &primer_compile::Header { app: "app", experience: "r5-flight-ids", version: 1 },
        )
        .expect("compile r5-flight-ids");
        assert!(scene.file.is_empty(), "empty-surface build");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");
        let created_id = |s: &Session, pres: Presentation, comp: ComponentId, id: &str| -> u64 {
            let obj = names.object(comp, id).expect(id);
            let el = s
                .plan
                .instance_content(comp)
                .iter()
                .copied()
                .find(|&el| s.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(obj)))
                .expect("element");
            let base = s.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
            base + s.plan.instance_place(el).unwrap()
        };

        let mut high_water_mark = 0u64;
        let mut check_monotonic_and_collect = |ops: &[Operation]| -> (Vec<(u64, u16)>, Vec<(u64, u16, f32)>) {
            let mut creates = Vec::new();
            let mut sets = Vec::new();
            for op in ops {
                match op {
                    Operation::SetCreated { id, property, value: primer_plan::property::Written::Number(v), .. } => {
                        sets.push((*id, *property, *v));
                    }
                    Operation::Commands { buffer, .. } => {
                        if buffer.len() < 24 {
                            continue;
                        }
                        let mut offset = 24usize;
                        while offset + 8 <= buffer.len() {
                            let tag = u16::from_le_bytes(buffer[offset..offset + 2].try_into().unwrap());
                            let len = u32::from_le_bytes(buffer[offset + 4..offset + 8].try_into().unwrap()) as usize;
                            if len < 8 || offset + len > buffer.len() {
                                break;
                            }
                            let rec = &buffer[offset..offset + len];
                            if tag == 1 && len >= 18 {
                                let id = u64::from_le_bytes(rec[8..16].try_into().unwrap());
                                let kind = u16::from_le_bytes(rec[16..18].try_into().unwrap());
                                assert!(
                                    id > high_water_mark,
                                    "IdMark monotonicity violated: Create id={id} (kind={kind}) <= high_water_mark={high_water_mark}"
                                );
                                assert!(
                                    id < (1u64 << 32),
                                    "LiveFlight/object id={id} must come from shared monotonic counter, not high namespace"
                                );
                                high_water_mark = id;
                                creates.push((id, kind));
                            } else if tag == 2 && len >= 28 {
                                let ref_kind = u32::from_le_bytes(rec[8..12].try_into().unwrap());
                                let id = u64::from_le_bytes(rec[12..20].try_into().unwrap());
                                let prop = u16::from_le_bytes(rec[20..22].try_into().unwrap());
                                let vk = rec[22];
                                if ref_kind == 2 && vk == 1 {
                                    sets.push((id, prop, f32::from_le_bytes(rec[24..28].try_into().unwrap())));
                                }
                            }
                            offset += len;
                        }
                    }
                    _ => {}
                }
            }
            (creates, sets)
        };

        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        s.delivery().unwrap().start("started", 100).unwrap();
        let home = s.presented(0).unwrap().presentation;
        let home_comp = s.plan.tables().stack_routes[0].component;
        let detail_comp = s.plan.tables().stack_routes[1].component;
        let mut ops = Vec::new();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let _ = check_monotonic_and_collect(&ops);

        // Push Detail #1 and step halfway through entrance (t=1150ms).
        let go_btn = created_id(&s, home, home_comp, "go_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(go_btn), &[], 1_000).unwrap();
        let detail1 = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(detail1, Phase::Entering), Ok(true));
        ops.clear();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (creates1, sets1) = check_monotonic_and_collect(&ops);
        let flight_recs1: Vec<u64> = creates1.iter().filter_map(|&(id, k)| (k == 62003).then_some(id)).collect();
        assert_eq!(flight_recs1.len(), 2, "expected 2 LiveFlight records on forward push");
        // P2 #4: lower copy frame-0 fade must be `1.0 * 0.5 = 0.5` (authored row-root opacity=0.5 preserved!).
        let lower_init_fade = sets1
            .iter()
            .find_map(|&(id, prop, v)| (id == flight_recs1[0] && prop == 62036).then_some(v))
            .expect("lower initial fade");
        assert!(
            (lower_init_fade - 0.5).abs() < 1e-4,
            "authored row-root opacity=0.5 must scale lower copy fade to 0.5, got {lower_init_fade}"
        );

        // Advance mid-entrance to t=1150ms and capture live applied fade & cornerTopLeft for both copies.
        s.set_now(1_150);
        ops.clear();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (_, mid_sets) = check_monotonic_and_collect(&ops);
        let mid_lower_fade = mid_sets.iter().rev().find_map(|&(id, prop, v)| (id == flight_recs1[0] && prop == 62036).then_some(v)).expect("mid lower fade");
        let mid_upper_fade = mid_sets.iter().rev().find_map(|&(id, prop, v)| (id == flight_recs1[1] && prop == 62036).then_some(v)).expect("mid upper fade");
        let mid_corner = mid_sets.iter().rev().find_map(|&(id, prop, v)| (id == flight_recs1[0] && prop == 62037).then_some(v)).expect("mid corner");
        assert!(mid_lower_fade > 0.05 && mid_lower_fade < 0.45, "mid lower fade under 0.5 root opacity expected in (0.05, 0.45), got {mid_lower_fade}");
        assert!(mid_upper_fade > 0.05 && mid_upper_fade < 0.45, "mid upper fade under 0.5 root opacity expected in (0.05, 0.45), got {mid_upper_fade}");
        assert!(mid_corner > 9.0 && mid_corner < 23.0, "mid cornerTopLeft expected strictly between 8 and 24, got {mid_corner}");

        // Interrupt mid-entrance by popping Detail #1 at t=1150ms!
        let back_btn = created_id(&s, detail1, detail_comp, "back_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(back_btn), &[], 1_150).unwrap();
        assert_eq!(s.write_phase(detail1, Phase::Idle), Ok(true));
        assert_eq!(s.write_phase(detail1, Phase::Exiting), Ok(true));
        ops.clear();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (rev_creates, rev_sets) = check_monotonic_and_collect(&ops);
        let rev_flight_recs: Vec<u64> = rev_creates.iter().filter_map(|&(id, k)| (k == 62003).then_some(id)).collect();
        assert_eq!(rev_flight_recs.len(), 2, "expected 2 LiveFlight records on reverse exit");
        // P2 #2: Reverse frame-0 fade and cornerTopLeft MUST match the exact interrupted mid-flight values!
        let rev_lower_fade0 = rev_sets.iter().find_map(|&(id, prop, v)| (id == rev_flight_recs[0] && prop == 62036).then_some(v)).expect("rev lower fade0");
        let rev_upper_fade0 = rev_sets.iter().find_map(|&(id, prop, v)| (id == rev_flight_recs[1] && prop == 62036).then_some(v)).expect("rev upper fade0");
        let rev_corner0 = rev_sets.iter().find_map(|&(id, prop, v)| (id == rev_flight_recs[0] && prop == 62037).then_some(v)).expect("rev corner0");
        assert!(
            (rev_lower_fade0 - mid_lower_fade).abs() < 1e-4,
            "reverse lower fade must seed from live mid-flight value {mid_lower_fade}, got {rev_lower_fade0}"
        );
        assert!(
            (rev_upper_fade0 - mid_upper_fade).abs() < 1e-4,
            "reverse upper fade must seed from live mid-flight value {mid_upper_fade}, got {rev_upper_fade0}"
        );
        assert!(
            (rev_corner0 - mid_corner).abs() < 1e-3,
            "reverse cornerTopLeft must seed from live mid-flight value {mid_corner}, got {rev_corner0}"
        );

        // Finish exit and tear down Detail #1.
        s.set_now(1_600);
        ops.clear();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let _ = check_monotonic_and_collect(&ops);
        assert_eq!(s.half(detail1), Ok(Some(Half::Exited)));
        s.left(detail1).unwrap();
        ops.clear();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let _ = check_monotonic_and_collect(&ops);

        // P1: Push Detail #2 again — ALL newly created Detail #2 objects & LiveFlight records MUST exceed previous high_water_mark!
        s.delivery().unwrap().scene_press(home, PressTarget::Created(go_btn), &[], 2_000).unwrap();
        let detail2 = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(detail2, Phase::Entering), Ok(true));
        ops.clear();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (creates2, _) = check_monotonic_and_collect(&ops);
        assert!(
            creates2.iter().any(|&(_, k)| k != 62003) && creates2.iter().any(|&(_, k)| k == 62003),
            "second push must create both Detail #2 UI elements and LiveFlight records strictly above prior IdMark: {creates2:?}"
        );
    }

    /// UNIV-8345 r6 (P2 #1 + P2 #2 + P2 #5):
    /// - P2 #1: Two opaque shared boxes (`holds == true`) flying under
    ///   `opacity=0.5` row roots emit Porter-Duff `source-over` fades
    ///   (`a_u = t * r`, `a_l = (r - a_u) / (1 - a_u)`) whose composited alpha
    ///   `a_u + a_l * (1 - a_u)` stays constant at `0.5` across the entire
    ///   flight (no `0.75` mid-flight bump, no drop at landing).
    /// - P2 #2: When a destination row root's bound `opacity=alpha` changes
    ///   dynamically (`0 -> 1`) mid-flight, subsequent flight ticks refresh
    ///   `root_opacity.1` live so lifted descendants track `1.0` instead of
    ///   fading toward stale `0.0`.
    /// - P2 #5: Structural `BeginFlights` refusal from the host propagates
    ///   `Err(Status::Faulted)` + `FaultCode::EngineFailed` instead of being
    ///   swallowed silently.
    #[test]
    fn empty_surface_r6_held_row_opacity_dynamic_binding_and_begin_refusal() {
        const SRC: &str = r##"routes nav
  home "/"
  held "/held"
  dyn_dest "/dyn"

event client started()

component App
  on started
    open_home
  action open_home
    nav = push(nav, path("home"))
  action go_held
    nav = push(nav, path("held"))
  action go_dyn
    nav = push(nav, path("dyn_dest"))
  action go_back
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go_held=go_held, go_dyn=go_dyn) presentation="cover"
      if e.name == "held"
        HeldDetail(go_back=go_back) presentation="custom"
      if e.name == "dyn_dest"
        DynDetail(go_back=go_back) presentation="custom"

component Home
  props
    go_held: action
    go_dyn: action
  view
    column width=390 height=844 opacity=0.5
      box id="hero" shared-element="hero" width=64 height=64 background-color="#ff6600"
      button id="held_btn" press=go_held
        text "Held"
      button id="dyn_btn" press=go_dyn
        text "Dyn"

component HeldDetail
  props
    go_back: action
  view
    column width=390 height=844 opacity=0.5
      box id="hero" shared-element="hero" width=320 height=320 background-color="#00cc66"
      button id="back_btn" press=go_back
        text "Back"

component DynDetail
  props
    go_back: action
  state dest_alpha = 0.0
  action reveal
    dest_alpha = 1.0
  view
    column width=390 height=844 opacity=dest_alpha
      box id="hero" shared-element="hero" width=320 height=320 background-color="#00cc66"
      button id="reveal_btn" press=reveal
        text "Reveal"
      button id="back_btn" press=go_back
        text "Back"
"##;
        let files = [("main.pr", SRC)];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            &files,
            "main",
            &primer_compile::Header { app: "app", experience: "r6-held-dyn-refusal", version: 1 },
        )
        .expect("compile r6");
        assert!(scene.file.is_empty(), "empty-surface build");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");
        let created_id = |s: &Session, pres: Presentation, comp: ComponentId, id: &str| -> u64 {
            let obj = names.object(comp, id).expect(id);
            let el = s
                .plan
                .instance_content(comp)
                .iter()
                .copied()
                .find(|&el| s.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(obj)))
                .expect("element");
            let base = s.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
            base + s.plan.instance_place(el).unwrap()
        };
        let extract_flight_fades = |ops: &[Operation]| -> (Vec<u64>, Vec<(u64, f32)>, bool) {
            let mut recs = Vec::new();
            let mut fades = Vec::new();
            let mut saw_begin = false;
            for op in ops {
                match op {
                    Operation::SetCreated { id, property: 62036, value: primer_plan::property::Written::Number(v), .. } => {
                        fades.push((*id, *v));
                    }
                    Operation::Commands { buffer, .. } => {
                        if buffer.len() < 24 {
                            continue;
                        }
                        let mut offset = 24usize;
                        while offset + 8 <= buffer.len() {
                            let tag = u16::from_le_bytes(buffer[offset..offset + 2].try_into().unwrap());
                            let len = u32::from_le_bytes(buffer[offset + 4..offset + 8].try_into().unwrap()) as usize;
                            if len < 8 || offset + len > buffer.len() {
                                break;
                            }
                            let rec = &buffer[offset..offset + len];
                            if tag == 1 && len >= 18 {
                                let id = u64::from_le_bytes(rec[8..16].try_into().unwrap());
                                let kind = u16::from_le_bytes(rec[16..18].try_into().unwrap());
                                if kind == 62003 {
                                    recs.push(id);
                                }
                            } else if tag == 2 && len >= 28 {
                                let ref_kind = u32::from_le_bytes(rec[8..12].try_into().unwrap());
                                let id = u64::from_le_bytes(rec[12..20].try_into().unwrap());
                                let prop = u16::from_le_bytes(rec[20..22].try_into().unwrap());
                                let vk = rec[22];
                                if ref_kind == 2 && prop == 62036 && vk == 1 {
                                    fades.push((id, f32::from_le_bytes(rec[24..28].try_into().unwrap())));
                                }
                            } else if tag == 13 {
                                saw_begin = true;
                            }
                            offset += len;
                        }
                    }
                    _ => {}
                }
            }
            (recs, fades, saw_begin)
        };

        // 1. P2 #1: Held opaque boxes under opacity=0.5 row roots composite to constant 0.5!
        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        s.delivery().unwrap().start("started", 100).unwrap();
        let home = s.presented(0).unwrap().presentation;
        let home_comp = s.plan.tables().stack_routes[0].component;
        let held_comp = s.plan.tables().stack_routes[1].component;
        let dyn_comp = s.plan.tables().stack_routes[2].component;
        s.round(home, true, &[], &mut |_| true).unwrap();

        let held_btn = created_id(&s, home, home_comp, "held_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(held_btn), &[], 1_000).unwrap();
        let held = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(held, Phase::Entering), Ok(true));
        let mut ops = Vec::new();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (recs, fades0, saw_begin) = extract_flight_fades(&ops);
        assert!(saw_begin && recs.len() == 2, "expected atomic BeginFlights with 2 held records");
        let (lower_rec, upper_rec) = (recs[0], recs[1]);
        let a_l0 = fades0.iter().rev().find_map(|&(id, v)| (id == lower_rec).then_some(v)).expect("a_l0");
        let a_u0 = fades0.iter().rev().find_map(|&(id, v)| (id == upper_rec).then_some(v)).expect("a_u0");
        assert!((a_l0 - 0.5).abs() < 1e-4 && a_u0.abs() < 1e-4, "t=0 expected (0.5, 0.0), got ({a_l0}, {a_u0})");

        for t in [1_080, 1_160, 1_240, 1_320, 1_400] {
            s.set_now(t);
            ops.clear();
            s.round(home, true, &[], &mut |op| {
                ops.push(op.clone());
                true
            })
            .unwrap();
            let (_, fades, _) = extract_flight_fades(&ops);
            let a_l = fades.iter().rev().find_map(|&(id, v)| (id == lower_rec).then_some(v)).expect("a_l");
            let a_u = fades.iter().rev().find_map(|&(id, v)| (id == upper_rec).then_some(v)).expect("a_u");
            let composite = a_u + a_l * (1.0 - a_u);
            assert!(
                (composite - 0.5).abs() < 1e-4,
                "at t={t} held opaque copies under opacity=0.5 must composite to 0.5 (not 0.75!), got a_l={a_l}, a_u={a_u}, composite={composite}"
            );
        }
        assert_eq!(s.write_phase(held, Phase::Idle), Ok(true));
        s.round(home, true, &[], &mut |_| true).unwrap();
        let held_back = created_id(&s, held, held_comp, "back_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(held_back), &[], 1_500).unwrap();
        assert_eq!(s.write_phase(held, Phase::Exiting), Ok(true));
        s.set_now(2_000);
        s.round(home, true, &[], &mut |_| true).unwrap();
        s.left(held).unwrap();
        s.round(home, true, &[], &mut |_| true).unwrap();

        // 2. P2 #2: Destination row root bound `opacity=dest_alpha` changes 0 -> 1 mid-flight!
        let dyn_btn = created_id(&s, home, home_comp, "dyn_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(dyn_btn), &[], 3_000).unwrap();
        let dyn_pres = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(dyn_pres, Phase::Entering), Ok(true));
        ops.clear();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (dyn_recs, _, _) = extract_flight_fades(&ops);
        assert_eq!(dyn_recs.len(), 2);
        let (dyn_lower, dyn_upper) = (dyn_recs[0], dyn_recs[1]);

        // Advance to t=3100 while dest_alpha is still 0.0 -> effective r shrinks below 0.5.
        s.set_now(3_100);
        ops.clear();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (_, before_fades, _) = extract_flight_fades(&ops);
        let before_l = before_fades.iter().rev().find_map(|&(id, v)| (id == dyn_lower).then_some(v)).expect("before_l");
        let before_u = before_fades.iter().rev().find_map(|&(id, v)| (id == dyn_upper).then_some(v)).expect("before_u");
        let before_comp = before_u + before_l * (1.0 - before_u);
        assert!(before_comp < 0.45, "while dest_alpha=0.0, composite alpha must be decaying toward 0.0, got {before_comp}");

        // Flip dest_alpha = 1.0 mid-flight via `reveal_btn` at t=3150!
        let reveal_btn = created_id(&s, dyn_pres, dyn_comp, "reveal_btn");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(reveal_btn), &[], 3_150).unwrap();
        ops.clear();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (_, mid_fades, _) = extract_flight_fades(&ops);
        let mid_l = mid_fades.iter().rev().find_map(|&(id, v)| (id == dyn_lower).then_some(v)).expect("mid_l");
        let mid_u = mid_fades.iter().rev().find_map(|&(id, v)| (id == dyn_upper).then_some(v)).expect("mid_u");
        let mid_comp = mid_u + mid_l * (1.0 - mid_u);
        assert!(
            mid_comp > 0.55,
            "after dest_alpha flips 0 -> 1 mid-flight (from 0.5 -> 1.0), lifted composite alpha must refresh above 0.55 immediately, got {mid_comp}"
        );
        // At landing (t=3400), upper copy fade must reach 1.0 (NOT stale 0.0!).
        s.set_now(3_400);
        ops.clear();
        s.round(home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (_, end_fades, _) = extract_flight_fades(&ops);
        let end_u = end_fades.iter().rev().find_map(|&(id, v)| (id == dyn_upper).then_some(v)).expect("end_u");
        assert!((end_u - 1.0).abs() < 1e-4, "landing upper copy fade must reach refreshed 1.0, got {end_u}");

        // 3. P2 #5: Structural `BeginFlights` refusal must propagate `FaultCode::EngineFailed`!
        let (mut s_refuse, _) = Session::open(&plan_bytes).expect("open refuse");
        s_refuse.delivery().unwrap().start("started", 100).unwrap();
        let home2 = s_refuse.presented(0).unwrap().presentation;
        s_refuse.round(home2, true, &[], &mut |_| true).unwrap();
        let held_btn2 = created_id(&s_refuse, home2, home_comp, "held_btn");
        s_refuse.delivery().unwrap().scene_press(home2, PressTarget::Created(held_btn2), &[], 1_000).unwrap();
        let held2 = s_refuse.presented(1).unwrap().presentation;
        assert_eq!(s_refuse.write_phase(held2, Phase::Entering), Ok(true));
        let refused = s_refuse.round(home2, true, &[], &mut |op| {
            // Simulate structural engine refusal on any command batch containing TAG_BEGIN_FLIGHTS (13).
            !extract_flight_fades(core::slice::from_ref(op)).2
        });
        assert_eq!(refused, Err(Status::Faulted), "BeginFlights refusal must fault the session instead of succeeding silently");
        assert_eq!(s_refuse.rows().last(), Some(&Row::End { reason: Ending::Fault(FaultCode::EngineFailed) }));
    }

    /// UNIV-8345 r7 (P2 #1 + P2 #2):
    /// - P2 #1a: Held lower copy under an opaque row root (`r = 1.0`) stays at
    ///   `1.0` continuously at `t = 1.0` and on pop frame 0 (no `0.0` flash).
    /// - P2 #1b: When the upper box has an opaque fill AND `visibility="hidden"`
    ///   under an `opacity=0.5` row root, the lower copy stays held at `0.5`
    ///   across forward landing and pop frame 0 instead of dropping to `0.0`.
    /// - P2 #2: Refreshing destination row-root opacity mid-flight uses the
    ///   recorded `to_row_root` command ID directly, so mounting a second
    ///   top-level conditional sibling mid-flight does not stall opacity
    ///   updates when the bound opacity resets.
    #[test]
    fn empty_surface_r7_held_opaque_hidden_upper_and_multi_root_opacity_refresh() {
        const SRC: &str = r##"routes nav
  home_opaque "/opaque"
  opaque_detail "/opaque-detail"
  home_dim "/dim"
  hidden_upper "/hidden-upper"
  multi_root "/multi-root"

event client started()

component App
  on started
    open_opaque
  action open_opaque
    nav = push(nav, path("home_opaque"))
  action go_opaque_detail
    nav = push(nav, path("opaque_detail"))
  action open_dim
    nav = push(nav, path("home_dim"))
  action go_hidden_upper
    nav = push(nav, path("hidden_upper"))
  action go_multi_root
    nav = push(nav, path("multi_root"))
  action go_back
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home_opaque"
        OpaqueHome(go_detail=go_opaque_detail, go_dim=open_dim) presentation="cover"
      if e.name == "opaque_detail"
        OpaqueDetail(go_back=go_back) presentation="custom"
      if e.name == "home_dim"
        DimHome(go_hidden=go_hidden_upper, go_multi=go_multi_root) presentation="cover"
      if e.name == "hidden_upper"
        HiddenUpperDetail(go_back=go_back) presentation="custom"
      if e.name == "multi_root"
        MultiRootDetail(go_back=go_back) presentation="custom"

component OpaqueHome
  props
    go_detail: action
    go_dim: action
  view
    column width=390 height=844
      box id="hero" shared-element="hero" width=64 height=64 background-color="#ff6600"
      button id="opaque_btn" press=go_detail
        text "Opaque"
      button id="dim_btn" press=go_dim
        text "Dim"

component OpaqueDetail
  props
    go_back: action
  view
    column width=390 height=844
      box id="hero" shared-element="hero" width=320 height=320 background-color="#00cc66"
      button id="back_btn" press=go_back
        text "Back"

component DimHome
  props
    go_hidden: action
    go_multi: action
  view
    column width=390 height=844 opacity=0.5
      box id="hero" shared-element="hero" width=64 height=64 background-color="#ff6600"
      box id="badge" shared-element="badge" width=32 height=32 background-color="#3399ff"
      button id="hidden_btn" press=go_hidden
        text "Hidden"
      button id="multi_btn" press=go_multi
        text "Multi"

component HiddenUpperDetail
  props
    go_back: action
  view
    column width=390 height=844 opacity=0.5
      box id="hero" shared-element="hero" width=320 height=320 background-color="#00cc66" visibility="hidden"
      button id="back_btn" press=go_back
        text "Back"

component MultiRootDetail
  props
    go_back: action
  state dest_alpha = 0.0
  state show_sibling = false
  action brighten
    dest_alpha = 1.0
  action mount_and_reset
    show_sibling = true
    dest_alpha = 0.2
  view
    column width=390 height=844 opacity=dest_alpha
      box id="hero" shared-element="hero" width=320 height=320 background-color="#00cc66"
      box id="badge" shared-element="badge" width=96 height=96 background-color="#9933ff"
      button id="brighten_btn" press=brighten
        text "Brighten"
      button id="reset_btn" press=mount_and_reset
        text "Reset"
      button id="back_btn" press=go_back
        text "Back"
    if show_sibling
      box id="extra_root" width=24 height=24 background-color="#3366ff"
"##;
        let files = [("main.pr", SRC)];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            &files,
            "main",
            &primer_compile::Header { app: "app", experience: "r7-closeout", version: 1 },
        )
        .expect("compile r7");
        assert!(scene.file.is_empty(), "empty-surface build");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");
        let created_id = |s: &Session, pres: Presentation, comp: ComponentId, id: &str| -> u64 {
            let obj = names.object(comp, id).expect(id);
            let el = s
                .plan
                .instance_content(comp)
                .iter()
                .copied()
                .find(|&el| s.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(obj)))
                .expect("element");
            let base = s.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
            base + s.plan.instance_place(el).unwrap()
        };
        let extract_flight_fades = |ops: &[Operation]| -> (Vec<u64>, Vec<(u64, f32)>) {
            let mut recs = Vec::new();
            let mut fades = Vec::new();
            for op in ops {
                match op {
                    Operation::SetCreated { id, property: 62036, value: primer_plan::property::Written::Number(v), .. } => {
                        fades.push((*id, *v));
                    }
                    Operation::Commands { buffer, .. } => {
                        if buffer.len() < 24 {
                            continue;
                        }
                        let mut offset = 24usize;
                        while offset + 8 <= buffer.len() {
                            let tag = u16::from_le_bytes(buffer[offset..offset + 2].try_into().unwrap());
                            let len = u32::from_le_bytes(buffer[offset + 4..offset + 8].try_into().unwrap()) as usize;
                            if len < 8 || offset + len > buffer.len() {
                                break;
                            }
                            let rec = &buffer[offset..offset + len];
                            if tag == 1 && len >= 18 {
                                let id = u64::from_le_bytes(rec[8..16].try_into().unwrap());
                                let kind = u16::from_le_bytes(rec[16..18].try_into().unwrap());
                                if kind == 62003 {
                                    recs.push(id);
                                }
                            } else if tag == 2 && len >= 28 {
                                let ref_kind = u32::from_le_bytes(rec[8..12].try_into().unwrap());
                                let id = u64::from_le_bytes(rec[12..20].try_into().unwrap());
                                let prop = u16::from_le_bytes(rec[20..22].try_into().unwrap());
                                let vk = rec[22];
                                if ref_kind == 2 && prop == 62036 && vk == 1 {
                                    fades.push((id, f32::from_le_bytes(rec[24..28].try_into().unwrap())));
                                }
                            }
                            offset += len;
                        }
                    }
                    _ => {}
                }
            }
            (recs, fades)
        };

        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        s.delivery().unwrap().start("started", 100).unwrap();
        let opaque_home = s.presented(0).unwrap().presentation;
        let opaque_home_comp = s.plan.tables().stack_routes[0].component;
        let opaque_detail_comp = s.plan.tables().stack_routes[1].component;
        let dim_home_comp = s.plan.tables().stack_routes[2].component;
        let hidden_upper_comp = s.plan.tables().stack_routes[3].component;
        let multi_root_comp = s.plan.tables().stack_routes[4].component;
        s.round(opaque_home, true, &[], &mut |_| true).unwrap();

        // 1a. P2 #1a: Opaque row roots (r = 1.0): held lower copy stays 1.0 at t=1.0 AND pop frame 0!
        let opaque_btn = created_id(&s, opaque_home, opaque_home_comp, "opaque_btn");
        s.delivery().unwrap().scene_press(opaque_home, PressTarget::Created(opaque_btn), &[], 1_000).unwrap();
        let opaque_detail = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(opaque_detail, Phase::Entering), Ok(true));
        let mut ops = Vec::new();
        s.round(opaque_home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (recs, _) = extract_flight_fades(&ops);
        assert_eq!(recs.len(), 2);
        let (lower_rec, upper_rec) = (recs[0], recs[1]);

        s.set_now(1_400);
        ops.clear();
        s.round(opaque_home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (_, end_fades) = extract_flight_fades(&ops);
        let end_l = end_fades.iter().rev().find_map(|&(id, v)| (id == lower_rec).then_some(v)).expect("end_l");
        let end_u = end_fades.iter().rev().find_map(|&(id, v)| (id == upper_rec).then_some(v)).expect("end_u");
        assert!(
            (end_l - 1.0).abs() < 1e-4 && (end_u - 1.0).abs() < 1e-4,
            "at r=1.0, t=1.0 held lower copy must stay 1.0 (no 0.0 drop), got ({end_l}, {end_u})"
        );
        assert_eq!(s.write_phase(opaque_detail, Phase::Idle), Ok(true));
        s.round(opaque_home, true, &[], &mut |_| true).unwrap();

        let opaque_back = created_id(&s, opaque_detail, opaque_detail_comp, "back_btn");
        s.delivery().unwrap().scene_press(opaque_home, PressTarget::Created(opaque_back), &[], 2_000).unwrap();
        assert_eq!(s.write_phase(opaque_detail, Phase::Exiting), Ok(true));
        ops.clear();
        s.round(opaque_home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (pop_recs, pop_fades0) = extract_flight_fades(&ops);
        assert_eq!(pop_recs.len(), 2);
        let pop_l0 = pop_fades0.iter().rev().find_map(|&(id, v)| (id == pop_recs[0]).then_some(v)).expect("pop_l0");
        let pop_u0 = pop_fades0.iter().rev().find_map(|&(id, v)| (id == pop_recs[1]).then_some(v)).expect("pop_u0");
        assert!(
            (pop_l0 - 1.0).abs() < 1e-4 && (pop_u0 - 1.0).abs() < 1e-4,
            "on pop frame 0 at r=1.0, held lower copy must stay 1.0 (no 0.0 flash), got ({pop_l0}, {pop_u0})"
        );
        s.set_now(2_500);
        s.round(opaque_home, true, &[], &mut |_| true).unwrap();
        s.left(opaque_detail).unwrap();
        s.round(opaque_home, true, &[], &mut |_| true).unwrap();

        // 1b. P2 #1b: Upper box has opaque fill + visibility="hidden" under opacity=0.5 row root.
        let dim_btn = created_id(&s, opaque_home, opaque_home_comp, "dim_btn");
        s.delivery().unwrap().scene_press(opaque_home, PressTarget::Created(dim_btn), &[], 3_000).unwrap();
        let dim_home = s.presented(1).unwrap().presentation;
        s.round(dim_home, true, &[], &mut |_| true).unwrap();

        let hidden_btn = created_id(&s, dim_home, dim_home_comp, "hidden_btn");
        s.delivery().unwrap().scene_press(dim_home, PressTarget::Created(hidden_btn), &[], 4_000).unwrap();
        let hidden_detail = s.presented(2).unwrap().presentation;
        assert_eq!(s.write_phase(hidden_detail, Phase::Entering), Ok(true));
        ops.clear();
        s.round(dim_home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (h_recs, h_fades0) = extract_flight_fades(&ops);
        assert_eq!(h_recs.len(), 2);
        let h_l0 = h_fades0.iter().rev().find_map(|&(id, v)| (id == h_recs[0]).then_some(v)).expect("h_l0");
        assert!((h_l0 - 0.5).abs() < 1e-4, "t=0 lower fade expected 0.5, got {h_l0}");

        s.set_now(4_400);
        ops.clear();
        s.round(dim_home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (_, h_end_fades) = extract_flight_fades(&ops);
        let h_end_l = h_end_fades.iter().rev().find_map(|&(id, v)| (id == h_recs[0]).then_some(v)).expect("h_end_l");
        assert!(
            (h_end_l - 0.5).abs() < 1e-4,
            "when upper has visibility=hidden under opacity=0.5 row root, lower must stay held at 0.5 (not drop to 0.0), got {h_end_l}"
        );
        assert_eq!(s.write_phase(hidden_detail, Phase::Idle), Ok(true));
        s.round(dim_home, true, &[], &mut |_| true).unwrap();

        let hidden_back = created_id(&s, hidden_detail, hidden_upper_comp, "back_btn");
        s.delivery().unwrap().scene_press(dim_home, PressTarget::Created(hidden_back), &[], 5_000).unwrap();
        assert_eq!(s.write_phase(hidden_detail, Phase::Exiting), Ok(true));
        ops.clear();
        s.round(dim_home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (h_pop_recs, h_pop_fades0) = extract_flight_fades(&ops);
        assert_eq!(h_pop_recs.len(), 2);
        let h_pop_l0 = h_pop_fades0.iter().rev().find_map(|&(id, v)| (id == h_pop_recs[0]).then_some(v)).expect("h_pop_l0");
        assert!(
            (h_pop_l0 - 0.5).abs() < 1e-4,
            "on pop frame 0 with visibility=hidden upper under opacity=0.5, returning lower copy must stay 0.5 (not flash to 0.0), got {h_pop_l0}"
        );
        s.set_now(5_500);
        s.round(dim_home, true, &[], &mut |_| true).unwrap();
        s.left(hidden_detail).unwrap();
        s.round(dim_home, true, &[], &mut |_| true).unwrap();

        // 2. P2 #2: Destination brightens 0 -> 1 mid-flight, then mounts a second
        //    top-level conditional sibling AND resets bound opacity 1 -> 0.2!
        let multi_btn = created_id(&s, dim_home, dim_home_comp, "multi_btn");
        s.delivery().unwrap().scene_press(dim_home, PressTarget::Created(multi_btn), &[], 6_000).unwrap();
        let multi_detail = s.presented(2).unwrap().presentation;
        assert_eq!(s.write_phase(multi_detail, Phase::Entering), Ok(true));
        ops.clear();
        s.round(dim_home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (m_recs, _) = extract_flight_fades(&ops);
        assert_eq!(m_recs.len(), 4, "two matched pairs (hero + badge) yield 4 lifted copies sharing the same row roots");
        let (m_upper_hero, m_upper_badge) = (m_recs[1], m_recs[3]);

        // Brighten dest_alpha 0.0 -> 1.0 at t=6100.
        let brighten_btn = created_id(&s, multi_detail, multi_root_comp, "brighten_btn");
        s.delivery().unwrap().scene_press(dim_home, PressTarget::Created(brighten_btn), &[], 6_100).unwrap();
        ops.clear();
        s.round(dim_home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        // Now mount top-level conditional sibling (`show_sibling = true`, so
        // `surface_row_root` returns `None`) AND reset `dest_alpha = 0.2` at t=6200!
        let reset_btn = created_id(&s, multi_detail, multi_root_comp, "reset_btn");
        s.delivery().unwrap().scene_press(dim_home, PressTarget::Created(reset_btn), &[], 6_200).unwrap();
        ops.clear();
        s.round(dim_home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        // Confirm the row really has 2 top-level roots now (`surface_row_root` is `None`),
        // and `surface_row_root_opacities` returns both roots in one traversal.
        let multi_iv = s.device().alive.view.of(Instance(multi_detail.instance)).expect("multi iv");
        assert!(
            surface_row_root(&s.plan, multi_root_comp, multi_iv).is_none(),
            "mounting conditional sibling must produce 2 top-level roots so surface_row_root returns None"
        );
        let root_map = surface_row_root_opacities(&s.plan, multi_root_comp, multi_iv);
        assert_eq!(root_map.len(), 2, "expected 2 top-level roots in cached opacity map");
        assert!(
            root_map.values().any(|&a| (a - 0.2).abs() < 1e-4) && root_map.values().any(|&a| (a - 1.0).abs() < 1e-4),
            "expected root opacities {{0.2, 1.0}}, got {root_map:?}"
        );
        // At landing (t=6400), BOTH matched upper copies must track the reset dest_alpha = 0.2 (NOT stale 1.0!).
        s.set_now(6_400);
        ops.clear();
        s.round(dim_home, true, &[], &mut |op| {
            ops.push(op.clone());
            true
        })
        .unwrap();
        let (_, m_end_fades) = extract_flight_fades(&ops);
        let m_end_hero = m_end_fades.iter().rev().find_map(|&(id, v)| (id == m_upper_hero).then_some(v)).expect("m_end_hero");
        let m_end_badge = m_end_fades.iter().rev().find_map(|&(id, v)| (id == m_upper_badge).then_some(v)).expect("m_end_badge");
        assert!(
            (m_end_hero - 0.2).abs() < 1e-4 && (m_end_badge - 0.2).abs() < 1e-4,
            "all lifted copies sharing to_row_root must refresh dest_alpha -> 0.2 via cached map, got ({m_end_hero}, {m_end_badge})"
        );
    }

    #[test]
    fn video_events_arming_throttling_and_runtime_video_assets() {
        let source = r#"
routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state clip: string = ""
  state poster_url: string = ""
  state time_updates: number = 0
  state last_t: number = 0
  state dur: number = 0
  state ended_count: number = 0

  action load_one
    clip = "https://cdn.nuxie.io/gen/intro-1.mp4"
    poster_url = "https://cdn.nuxie.io/gen/intro-1.jpg"
  action load_two
    clip = "https://cdn.nuxie.io/gen/intro-2.mp4"
  action clear_all
    clip = ""
    poster_url = ""
  action on_time(t: number)
    time_updates = time_updates + 1
    last_t = t
  action on_dur(d: number)
    dur = d
  action on_ended
    ended_count = ended_count + 1

  view
    column
      video clip id="v1" poster=poster_url timeupdate=on_time durationchange=on_dur ended=on_ended width=320 height=180
      video "assets/static.mp4" id="v2" width=160 height=90
      button id="b1" press=load_one
        text "One"
      button id="b2" press=load_two
        text "Two"
      button id="b3" press=clear_all
        text "Clear"
      text `${time_updates}:${last_t}:${dur}:${ended_count}` id="status"
"#;
        let assets = [primer_compile::Asset {
            path: "assets/static.mp4",
            kind: primer_compile::AssetKind::Video { width: 160, height: 90 },
            bytes: 1024,
        }];
        let (plan, names, scene) = primer_compile::compile_with_scene_in(
            &[("main.pr", source)],
            &assets,
            &[],
            "main",
            &primer_compile::Header { app: "app", experience: "video-session", version: 1 },
        )
        .unwrap();
        let plan_bytes = primer_plan::encode_plan(plan.tables()).unwrap();
        let (mut session, _) = Session::open(&plan_bytes).unwrap();
        session.delivery().unwrap().start("started", 100).unwrap();
        let home = session.presented(0).unwrap().presentation;
        let home_comp = plan.tables().components.iter().position(|c| plan.tables().string(c.name) == Some("Home")).map(|i| primer_plan::ComponentId(i as u32)).unwrap();

        // Initial `""` runtime clip and poster produce zero runtime video/image assets; static video excluded.
        assert!(session.runtime_video_assets().is_empty());
        assert!(session.runtime_image_assets().is_empty());

        // Helper to resolve VideoBase created id for element id.
        let video_created_id = |s: &Session, elem_id: &str| -> u64 {
            let obj = names.object(home_comp, elem_id).unwrap();
            let iv = s.device().alive.view.of(Instance(home.instance)).unwrap();
            let base = iv.state.as_ref().unwrap().made_with.unwrap();
            let t = s.plan.tables();
            for &el in s.plan.instance_content(home_comp) {
                let objs = t.element_objects_of(el).unwrap();
                if objs.first().and_then(|o| o.object) == Some(obj) {
                    let before = s.plan.instance_place(el).unwrap();
                    let pos = objs.iter().position(|o| o.kind == VIDEO_TYPE_KEY).unwrap();
                    return base + before + pos as u64;
                }
            }
            panic!("missing video {elem_id}")
        };
        let v1_id = video_created_id(&session, "v1");
        let v2_id = video_created_id(&session, "v2");

        // Arming flags: v1 has timeupdate | durationchange | ended; v2 has 0.
        let v1_flags = session.video_events_armed(home, SceneTarget::Created(v1_id), &[]).unwrap();
        assert_eq!(
            v1_flags,
            nux_scene_driver::VIDEO_EVENT_TIMEUPDATE
                | nux_scene_driver::VIDEO_EVENT_DURATIONCHANGE
                | nux_scene_driver::VIDEO_EVENT_ENDED
        );
        let v2_flags = session.video_events_armed(home, SceneTarget::Created(v2_id), &[]).unwrap();
        assert_eq!(v2_flags, 0);

        // Deliver `timeupdate` at 1000ms (passes), 1100ms (throttled <250ms), 1249ms (throttled), 1250ms (passes!).
        session.delivery().unwrap().scene_video_event(home, SceneTarget::Created(v1_id), VideoEvent::TimeUpdate(1.0), &[], 1_000).unwrap();
        session.delivery().unwrap().scene_video_event(home, SceneTarget::Created(v1_id), VideoEvent::TimeUpdate(1.1), &[], 1_100).unwrap();
        session.delivery().unwrap().scene_video_event(home, SceneTarget::Created(v1_id), VideoEvent::TimeUpdate(1.2), &[], 1_249).unwrap();
        session.delivery().unwrap().scene_video_event(home, SceneTarget::Created(v1_id), VideoEvent::TimeUpdate(1.25), &[], 1_250).unwrap();
        session.delivery().unwrap().scene_video_event(home, SceneTarget::Created(v1_id), VideoEvent::DurationChange(30.0), &[], 1_260).unwrap();
        session.delivery().unwrap().scene_video_event(home, SceneTarget::Created(v1_id), VideoEvent::Ended, &[], 1_300).unwrap();
        // Unarmed event on v1 (`Pause`) and on v2 (`TimeUpdate`) pass over cleanly with Ok(()).
        session.delivery().unwrap().scene_video_event(home, SceneTarget::Created(v1_id), VideoEvent::Pause, &[], 1_310).unwrap();
        session.delivery().unwrap().scene_video_event(home, SceneTarget::Created(v2_id), VideoEvent::TimeUpdate(5.0), &[], 1_320).unwrap();

        let status_obj = names.object(home_comp, "status").unwrap();
        let status_binding = plan.tables().bindings_of(home_comp).unwrap().iter().position(|b| b.object == status_obj && plan.tables().string(b.key) == Some("text")).unwrap();
        let status_val = session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().written[status_binding].clone();
        assert_eq!(status_val, Some(primer_plan::Value::text("2:1.25:30:1")), "only 2 timeupdates (at 1000ms and 1250ms) must step");

        // Runtime video & poster address tracking across rounds + `""` clear.
        let button_created_id = |s: &Session, elem_id: &str| -> u64 {
            let obj = names.object(home_comp, elem_id).unwrap();
            let iv = s.device().alive.view.of(Instance(home.instance)).unwrap();
            let base = iv.state.as_ref().unwrap().made_with.unwrap();
            let t = s.plan.tables();
            for &el in s.plan.instance_content(home_comp) {
                let objs = t.element_objects_of(el).unwrap();
                if objs.first().and_then(|o| o.object) == Some(obj) {
                    return base + s.plan.instance_place(el).unwrap();
                }
            }
            panic!("missing button {elem_id}")
        };
        let b1 = button_created_id(&session, "b1");
        let b2 = button_created_id(&session, "b2");
        let b3 = button_created_id(&session, "b3");
        session.delivery().unwrap().scene_press(home, PressTarget::Created(b1), &[], 2_000).unwrap();
        assert_eq!(session.runtime_video_assets(), &["https://cdn.nuxie.io/gen/intro-1.mp4".to_owned()]);
        assert_eq!(session.runtime_image_assets(), &["https://cdn.nuxie.io/gen/intro-1.jpg".to_owned()]);
        session.delivery().unwrap().scene_press(home, PressTarget::Created(b2), &[], 2_100).unwrap();
        assert_eq!(
            session.runtime_video_assets(),
            &[
                "https://cdn.nuxie.io/gen/intro-1.mp4".to_owned(),
                "https://cdn.nuxie.io/gen/intro-2.mp4".to_owned(),
            ]
        );
        assert_eq!(session.runtime_image_assets(), &["https://cdn.nuxie.io/gen/intro-1.jpg".to_owned()]);
        session.delivery().unwrap().scene_press(home, PressTarget::Created(b3), &[], 2_200).unwrap();
        assert_eq!(session.runtime_video_assets().len(), 2, "clearing to \"\" must not add empty string");
        assert_eq!(session.runtime_image_assets().len(), 1);

        // Regression test for UNIV-8367 P3 #7: backward clock jump (now < prev)
        // must NOT stall `timeupdate` in `heard_video` (before fix,
        // `now.saturating_sub(prev)` evaluated to 0 < 250ms forever).
        session.video_timeupdate_at.insert((home.instance, 2, v1_id), 10_000);
        session
            .delivery()
            .unwrap()
            .scene_video_event(home, SceneTarget::Created(v1_id), VideoEvent::TimeUpdate(2.5), &[], 2_300)
            .unwrap();
        let status_after_back = session
            .device()
            .alive
            .view
            .of(Instance(home.instance))
            .unwrap()
            .state
            .as_ref()
            .unwrap()
            .written[status_binding]
            .clone();
        assert_eq!(
            status_after_back,
            Some(primer_plan::Value::text("3:2.5:30:1")),
            "backward clock jump (now=2300 < prev=10000) must deliver timeupdate instead of stalling"
        );
        // After resetting `video_timeupdate_at` to 2300, normal 250ms throttling resumes.
        session
            .delivery()
            .unwrap()
            .scene_video_event(home, SceneTarget::Created(v1_id), VideoEvent::TimeUpdate(2.6), &[], 2_400)
            .unwrap();
        session
            .delivery()
            .unwrap()
            .scene_video_event(home, SceneTarget::Created(v1_id), VideoEvent::TimeUpdate(2.75), &[], 2_550)
            .unwrap();
        let status_after_resume = session
            .device()
            .alive
            .view
            .of(Instance(home.instance))
            .unwrap()
            .state
            .as_ref()
            .unwrap()
            .written[status_binding]
            .clone();
        assert_eq!(
            status_after_resume,
            Some(primer_plan::Value::text("4:2.75:30:1")),
            "2400ms must be throttled and 2550ms must pass after clock reset"
        );
    }

    /// Regression test for UNIV-8367 P2 #3: `created_video_ids` must be scoped
    /// per `Instance` (so an `Image` on page B at the same created id as a
    /// `Video` on page A never misclassifies as a video asset), and
    /// `forget_journey()` must clear both `created_video_ids` and
    /// `video_timeupdate_at`.
    #[test]
    fn video_created_ids_are_scoped_per_instance_and_cleared_on_forget_journey() {
        let source = r##"
routes nav
  page_a "/"
  page_b "/b"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("page_a"))
  action open_b
    nav = push(nav, path("page_b"))
  view
    for e in stack(nav) key=e.id
      if e.name == "page_a"
        PageA(go_b=open_b)
      if e.name == "page_b"
        PageB presentation="cover"

component PageA
  props
    go_b: action
  state clip: string = ""
  state ticks: number = 0
  action on_time(t: number)
    ticks = ticks + 1
  view
    column
      video clip id="vid_a" timeupdate=on_time width=320 height=180
      button id="to_b" press=go_b
        text "Next"

component PageB
  state pic: string = ""
  action load_pic
    pic = "https://cdn.nuxie.io/page-b-hero.png"
  view
    column background-color="#111111"
      image pic id="img_b" width=320 height=180
      button id="load_b" press=load_pic
        text "Load"
"##;
        let (plan, names, scene) = primer_compile::compile_with_scene_in(
            &[("main.pr", source)],
            &[],
            &[],
            "main",
            &primer_compile::Header { app: "app", experience: "video-scope", version: 1 },
        )
        .unwrap();
        let plan_bytes = primer_plan::encode_plan(plan.tables()).unwrap();
        let (mut session, _) = Session::open(&plan_bytes).unwrap();
        session.delivery().unwrap().start("started", 100).unwrap();
        let page_a = session.presented(0).unwrap().presentation;
        let comp_a = plan.tables().components.iter().position(|c| plan.tables().string(c.name) == Some("PageA")).map(|i| primer_plan::ComponentId(i as u32)).unwrap();
        let comp_b = plan.tables().components.iter().position(|c| plan.tables().string(c.name) == Some("PageB")).map(|i| primer_plan::ComponentId(i as u32)).unwrap();

        let elem_created_id = |s: &Session, page: Presentation, comp: primer_plan::ComponentId, elem_id: &str, kind: Option<u16>| -> u64 {
            let obj = names.object(comp, elem_id).unwrap();
            let iv = s.device().alive.view.of(Instance(page.instance)).unwrap();
            let base = iv.state.as_ref().unwrap().made_with.unwrap();
            let t = s.plan.tables();
            for &el in s.plan.instance_content(comp) {
                let objs = t.element_objects_of(el).unwrap();
                if objs.first().and_then(|o| o.object) == Some(obj) {
                    let before = s.plan.instance_place(el).unwrap();
                    let pos = match kind {
                        Some(k) => objs.iter().position(|o| o.kind == k).unwrap(),
                        None => 0,
                    };
                    return base + before + pos as u64;
                }
            }
            panic!("missing {elem_id}")
        };

        let vid_a_id = elem_created_id(&session, page_a, comp_a, "vid_a", Some(VIDEO_TYPE_KEY));
        assert!(session.created_video_ids.get(&page_a.instance).is_some_and(|s| s.contains(&vid_a_id)));

        // Deliver a timeupdate on PageA so `video_timeupdate_at` is populated.
        session
            .delivery()
            .unwrap()
            .scene_video_event(page_a, SceneTarget::Created(vid_a_id), VideoEvent::TimeUpdate(1.0), &[], 500)
            .unwrap();
        assert!(!session.video_timeupdate_at.is_empty());

        // Push PageB (separate native page whose Image created id matches PageA's Video created id!).
        let to_b = elem_created_id(&session, page_a, comp_a, "to_b", None);
        session.delivery().unwrap().scene_press(page_a, PressTarget::Created(to_b), &[], 600).unwrap();
        let page_b = session.presented(1).unwrap().presentation;
        assert_ne!(page_a.instance, page_b.instance);
        let img_b_id = elem_created_id(&session, page_b, comp_b, "img_b", Some(409));
        assert_eq!(img_b_id, vid_a_id, "test expects identical per-page created ids across PageA Video and PageB Image");

        // Mutate PageB's runtime `image` binding: must record under runtime_image_assets, NEVER runtime_video_assets!
        let load_b = elem_created_id(&session, page_b, comp_b, "load_b", None);
        session.delivery().unwrap().scene_press(page_b, PressTarget::Created(load_b), &[], 700).unwrap();
        assert_eq!(session.runtime_image_assets(), &["https://cdn.nuxie.io/page-b-hero.png".to_owned()]);
        assert!(
            session.runtime_video_assets().is_empty(),
            "PageB Image update at same id as PageA Video must not leak into runtime_video_assets: {:?}",
            session.runtime_video_assets()
        );

        // `forget_journey()` must clear both `created_video_ids` and `video_timeupdate_at`.
        session.forget_journey();
        assert!(session.created_video_ids.is_empty(), "forget_journey must clear created_video_ids");
        assert!(session.video_timeupdate_at.is_empty(), "forget_journey must clear video_timeupdate_at");
    }

    fn univ_8368_fixture() -> (Vec<u8>, primer_plan::SceneNames, primer_plan::Plan) {
        const SRC: &str = r##"routes nav
  plans "/plans"
  faded "/faded"
  hero_move "/hero_move"
  carry_move "/carry_move"

event client started()

component App
  on started
    open_plans

  action open_plans
    nav = push(nav, path("plans"))

  action push_fade
    nav = push(nav, path("faded"))

  action push_hero_move
    nav = push(nav, path("hero_move"))

  action push_carry_move
    nav = push(nav, path("carry_move"))

  action pop_top
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(go_fade=push_fade, go_hero=push_hero_move, go_carry=push_carry_move) presentation="cover"
      if e.name == "faded"
        Faded(go_back=pop_top) presentation="fade"
      if e.name == "hero_move"
        HeroMove(go_back=pop_top) presentation="custom"
      if e.name == "carry_move"
        CarryMove(go_back=pop_top) presentation="custom"

component Badge transferable
  state hits = 0
  action bump
    hits = hits + 1
  view
    button id="badge_btn" press=bump
      text "B"

component Plans
  props
    go_fade: action
    go_hero: action
    go_carry: action
  view
    column width=390 height=844
      box id="hero" shared-element="hero" width=64 height=64 background-color="#ff6600"
      Badge id="shared_badge" shared-element="shared_badge"
      button id="fade_btn" press=go_fade
        text "Fade"
      button id="hero_btn" press=go_hero
        text "HeroMove"
      button id="carry_btn" press=go_carry
        text "CarryMove"

component Faded
  props
    go_back: action
  view
    column width=390 height=844
      button id="back_btn" press=go_back
        text "Back"

component HeroMove
  props
    go_back: action
  view
    column width=390 height=844
      box id="hero" shared-element="hero" width=320 height=320 background-color="#00cc66"
      button id="back_btn" press=go_back
        text "Back"

component CarryMove
  props
    go_back: action
  view
    column width=390 height=844
      Badge id="shared_badge" shared-element="shared_badge"
      button id="back_btn" press=go_back
        text "Back"
"##;
        let files = [("main.pr", SRC)];
        let (plan, names, scene) = primer_compile::compile_with_scene(
            &files,
            "main",
            &primer_compile::Header { app: "app", experience: "univ-8368", version: 1 },
        )
        .unwrap_or_else(|refused| panic!("{refused:#?}"));
        assert!(scene.file.is_empty(), "Stage 8 emits zero .riv bytes");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");
        (plan_bytes, names, plan)
    }

    fn univ_8368_extract_opacity_sets(ops: &[Operation], target_id: u64) -> Vec<f32> {
        let mut values = Vec::new();
        for op in ops {
            match op {
                Operation::SetCreated { id, property: 18, value: primer_plan::property::Written::Number(v), .. }
                    if *id == target_id =>
                {
                    values.push(*v);
                }
                Operation::Commands { buffer, .. } => {
                    if buffer.len() < 24 {
                        continue;
                    }
                    let mut offset = 24usize;
                    while offset + 8 <= buffer.len() {
                        let tag = u16::from_le_bytes(buffer[offset..offset + 2].try_into().unwrap());
                        let len = u32::from_le_bytes(buffer[offset + 4..offset + 8].try_into().unwrap()) as usize;
                        if len < 8 || offset + len > buffer.len() {
                            break;
                        }
                        if tag == 2 && len >= 28 {
                            let rec = &buffer[offset..offset + len];
                            let ref_kind = u32::from_le_bytes(rec[8..12].try_into().unwrap());
                            let id = u64::from_le_bytes(rec[12..20].try_into().unwrap());
                            let prop = u16::from_le_bytes(rec[20..22].try_into().unwrap());
                            let vk = rec[22];
                            if ref_kind == 2 && id == target_id && prop == 18 && vk == 1 {
                                values.push(f32::from_le_bytes(rec[24..28].try_into().unwrap()));
                            }
                        }
                        offset += len;
                    }
                }
                _ => {}
            }
        }
        values
    }

    fn univ_8368_created_id(s: &Session, names: &primer_plan::SceneNames, pres: Presentation, comp: ComponentId, id: &str) -> u64 {
        let obj = names.object(comp, id).expect(id);
        let el = s
            .plan
            .instance_content(comp)
            .iter()
            .copied()
            .find(|&el| s.plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(obj)))
            .expect("element");
        let base = s.device().alive.view.of(Instance(pres.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
        base + s.plan.instance_place(el).unwrap()
    }

    /// UNIV-8368: Under `reduce_motion = true` on zero-`.riv` empty surfaces,
    /// `presentation="fade"` still plays a timed opacity fade (does not cut),
    /// per the 2026-11-29 ruling (`plans/nux-motion-plan.md:157`).
    #[test]
    fn empty_surface_reduce_motion_fade_still_plays_timed_fade() {
        let (plan_bytes, names, _) = univ_8368_fixture();
        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        let mut env = s.environment();
        env.reduce_motion = true;
        s.delivery().unwrap().environment(env, 0).unwrap();
        s.delivery().unwrap().start("started", 100).unwrap();
        let plans = s.presented(0).unwrap().presentation;
        s.round(plans, true, &[], &mut |_| true).unwrap();

        let plans_comp = s.plan.tables().stack_routes[0].component;
        let faded_comp = s.plan.tables().stack_routes[1].component;
        let fade_btn = univ_8368_created_id(&s, &names, plans, plans_comp, "fade_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(fade_btn), &[], 1_000).unwrap();
        let faded = s.presented(1).unwrap().presentation;
        let faded_root = s.device().alive.view.of(Instance(faded.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();

        assert_eq!(s.write_phase(faded, Phase::Entering), Ok(true), "fade must be held under Reduce Motion");
        let (entering_ms, exiting_ms) = match s.row_step(faded) {
            Ok(RowStep::Fade(PresentationDurations { entering_ms, exiting_ms })) => {
                assert!(entering_ms > 0 && exiting_ms > 0);
                (entering_ms, exiting_ms)
            }
            other => panic!("expected RowStep::Fade under Reduce Motion, got {other:?}"),
        };
        let mut ops0 = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            ops0.push(op.clone());
            true
        })
        .unwrap();
        assert_eq!(univ_8368_extract_opacity_sets(&ops0, faded_root).last().copied(), Some(0.0));
        assert_eq!(s.half(faded), Ok(None));

        s.set_now(1_000 + i64::from(entering_ms / 2));
        let mut ops_mid = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            ops_mid.push(op.clone());
            true
        })
        .unwrap();
        let mid_v = *univ_8368_extract_opacity_sets(&ops_mid, faded_root).last().expect("mid opacity");
        assert!(mid_v > 0.05 && mid_v < 0.95, "mid opacity must be intermediate, got {mid_v}");
        assert_eq!(s.half(faded), Ok(None));

        s.set_now(1_000 + i64::from(entering_ms));
        let mut ops_end = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            ops_end.push(op.clone());
            true
        })
        .unwrap();
        assert_eq!(univ_8368_extract_opacity_sets(&ops_end, faded_root).last().copied(), Some(1.0));
        assert_eq!(s.half(faded), Ok(Some(Half::Entered)));
        assert_eq!(s.write_phase(faded, Phase::Idle), Ok(true));
        s.round(plans, true, &[], &mut |_| true).unwrap();

        // Exit fade also plays under Reduce Motion.
        let back_btn = univ_8368_created_id(&s, &names, faded, faded_comp, "back_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(back_btn), &[], 2_000).unwrap();
        assert_eq!(s.write_phase(faded, Phase::Exiting), Ok(true));
        assert!(matches!(s.row_step(faded), Ok(RowStep::Fade(PresentationDurations { exiting_ms: ms, .. })) if ms == exiting_ms));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        s.set_now(2_000 + i64::from(exiting_ms / 2));
        let mut exit_mid_ops = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            exit_mid_ops.push(op.clone());
            true
        })
        .unwrap();
        let exit_mid = *univ_8368_extract_opacity_sets(&exit_mid_ops, faded_root).last().expect("exit mid opacity");
        assert!(exit_mid > 0.05 && exit_mid < 0.95, "exit mid opacity must be intermediate, got {exit_mid}");
        assert_eq!(s.half(faded), Ok(None));
        s.set_now(2_000 + i64::from(exiting_ms));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(faded), Ok(Some(Half::Exited)));
        s.left(faded).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();
    }

    /// UNIV-8368: Under `reduce_motion = true` on zero-`.riv` empty surfaces,
    /// a non-carried `presentation="move"` row degrades to a plain opacity fade
    /// both forward and back (no flights, no cut).
    #[test]
    fn empty_surface_reduce_motion_non_carried_move_fades_both_ways() {
        let (plan_bytes, names, _) = univ_8368_fixture();
        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        let mut env = s.environment();
        env.reduce_motion = true;
        s.delivery().unwrap().environment(env, 0).unwrap();
        s.delivery().unwrap().start("started", 100).unwrap();
        let plans = s.presented(0).unwrap().presentation;
        s.round(plans, true, &[], &mut |_| true).unwrap();

        let plans_comp = s.plan.tables().stack_routes[0].component;
        let hero_comp = s.plan.tables().stack_routes[2].component;
        let hero_btn = univ_8368_created_id(&s, &names, plans, plans_comp, "hero_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(hero_btn), &[], 1_000).unwrap();
        let hero = s.presented(1).unwrap().presentation;
        let hero_root = s.device().alive.view.of(Instance(hero.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();

        assert_eq!(s.write_phase(hero, Phase::Entering), Ok(true), "non-carried move must hold entering fade under Reduce Motion");
        let (entering_ms, exiting_ms) = match s.row_step(hero) {
            Ok(RowStep::Fade(PresentationDurations { entering_ms, exiting_ms })) => {
                assert!(entering_ms > 0 && exiting_ms > 0);
                (entering_ms, exiting_ms)
            }
            other => panic!("expected RowStep::Fade for non-carried move under Reduce Motion, got {other:?}"),
        };
        assert!(
            s.surface_fades.get(&hero.instance).is_some_and(|f| f.move_spec.is_none()),
            "Reduce Motion non-carried move must not create in-place flights"
        );
        let mut ops0 = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            ops0.push(op.clone());
            true
        })
        .unwrap();
        assert_eq!(univ_8368_extract_opacity_sets(&ops0, hero_root).last().copied(), Some(0.0));
        s.set_now(1_000 + i64::from(entering_ms / 2));
        let mut ops_mid = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            ops_mid.push(op.clone());
            true
        })
        .unwrap();
        let mid_v = *univ_8368_extract_opacity_sets(&ops_mid, hero_root).last().expect("mid opacity");
        assert!(mid_v > 0.05 && mid_v < 0.95, "mid opacity must be intermediate, got {mid_v}");
        assert_eq!(s.half(hero), Ok(None));
        s.set_now(1_000 + i64::from(entering_ms));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(hero), Ok(Some(Half::Entered)));
        assert_eq!(s.write_phase(hero, Phase::Idle), Ok(true));
        s.round(plans, true, &[], &mut |_| true).unwrap();

        // Way back also degrades to plain fade (no flights, no cut).
        let back_btn = univ_8368_created_id(&s, &names, hero, hero_comp, "back_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(back_btn), &[], 2_000).unwrap();
        assert_eq!(s.write_phase(hero, Phase::Exiting), Ok(true));
        assert!(
            matches!(s.row_step(hero), Ok(RowStep::Fade(PresentationDurations { exiting_ms: ms, .. })) if ms == exiting_ms),
            "reverse non-carried move under Reduce Motion must report RowStep::Fade, got {:?}",
            s.row_step(hero)
        );
        assert!(
            s.surface_fades.get(&hero.instance).is_some_and(|f| f.move_spec.is_none()),
            "Reduce Motion reverse move must not create in-place flights"
        );
        s.round(plans, true, &[], &mut |_| true).unwrap();
        s.set_now(2_000 + i64::from(exiting_ms / 2));
        let mut exit_mid_ops = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            exit_mid_ops.push(op.clone());
            true
        })
        .unwrap();
        let exit_mid = *univ_8368_extract_opacity_sets(&exit_mid_ops, hero_root).last().expect("exit mid opacity");
        assert!(exit_mid > 0.05 && exit_mid < 0.95, "exit mid opacity must be intermediate, got {exit_mid}");
        s.set_now(2_000 + i64::from(exiting_ms));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(hero), Ok(Some(Half::Exited)));
        s.left(hero).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();
    }

    /// UNIV-8368: Under `reduce_motion = true` on zero-`.riv` empty surfaces,
    /// a carried `presentation="move"` row reports `RowStep::FadeCarrying` with
    /// non-zero fade halves, lands the carried element in one frame on
    /// `row_begun`, and then plays the timed opacity fade both forward and back.
    #[test]
    fn empty_surface_reduce_motion_carried_move_lands_in_one_frame_then_fades() {
        let (plan_bytes, names, plan) = univ_8368_fixture();
        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        let mut env = s.environment();
        env.reduce_motion = true;
        s.delivery().unwrap().environment(env, 0).unwrap();
        s.delivery().unwrap().start("started", 100).unwrap();
        let plans = s.presented(0).unwrap().presentation;
        s.round(plans, true, &[], &mut |_| true).unwrap();

        let comp_id = |name: &str| -> ComponentId {
            plan.tables()
                .components
                .iter()
                .enumerate()
                .find_map(|(i, c)| (plan.tables().string(c.name) == Some(name)).then(|| ComponentId(u32::try_from(i).unwrap())))
                .expect(name)
        };
        let plans_comp = comp_id("Plans");
        let carry_comp = comp_id("CarryMove");
        let badge_comp = comp_id("Badge");

        // Bump Badge on Plans: hits 0 -> 1.
        let badge_btn_obj = names.object(badge_comp, "badge_btn").expect("badge_btn");
        let badge_btn_el = plan
            .instance_content(badge_comp)
            .iter()
            .copied()
            .find(|&el| plan.tables().element_objects_of(el).is_some_and(|objs| objs.first().and_then(|o| o.object) == Some(badge_btn_obj)))
            .expect("badge_btn el");
        let badge_base = s.device().alive.view.of(Instance(plans.instance)).unwrap().nested[0].state.made_with.unwrap();
        let badge_btn_id = badge_base + plan.instance_place(badge_btn_el).unwrap();
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(badge_btn_id), &[], 200).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(
            s.device().alive.view.of(Instance(plans.instance)).unwrap().nested[0].state.slots[0],
            primer_plan::Value::Number(Number::new(1.0).unwrap())
        );

        // Push CarryMove forward under Reduce Motion.
        let carry_btn = univ_8368_created_id(&s, &names, plans, plans_comp, "carry_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(carry_btn), &[], 1_000).unwrap();
        let carry = s.presented(1).unwrap().presentation;
        let carry_root = s.device().alive.view.of(Instance(carry.instance)).unwrap().state.as_ref().unwrap().made_with.unwrap();
        assert_eq!(s.write_phase(carry, Phase::Entering), Ok(true), "carried move under Reduce Motion must hold entering fade");
        let (entering_ms, exiting_ms) = match s.row_step(carry) {
            Ok(RowStep::FadeCarrying { halves: PresentationDurations { entering_ms, exiting_ms }, other, .. }) => {
                assert_eq!(other, plans.instance);
                assert!(entering_ms > 0 && exiting_ms > 0, "FadeCarrying halves must be non-zero");
                (entering_ms, exiting_ms)
            }
            other => panic!("expected timed RowStep::FadeCarrying under Reduce Motion, got {other:?}"),
        };
        assert!(
            s.surface_fades.get(&carry.instance).is_some_and(|f| f.move_spec.is_none()),
            "Reduce Motion carried move must not start in-place flights"
        );
        // Frame 1: mounts carry at opacity 0.0, then row_begun lands carry in the same frame!
        let mut ops0 = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            ops0.push(op.clone());
            true
        })
        .unwrap();
        assert_eq!(univ_8368_extract_opacity_sets(&ops0, carry_root).last().copied(), Some(0.0));
        s.delivery().unwrap().row_begun(carry, 1_000).unwrap();
        let mut carry_ops = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            carry_ops.push(op.clone());
            true
        })
        .unwrap();
        assert_eq!(
            s.device().alive.view.of(Instance(carry.instance)).unwrap().nested[0].state.slots[0],
            primer_plan::Value::Number(Number::new(1.0).unwrap()),
            "carry lands in one frame before the fade finishes"
        );
        assert_eq!(s.half(carry), Ok(None), "fade is still playing after carry lands");

        // Midpoint: intermediate opacity, carried state already present on CarryMove.
        s.set_now(1_000 + i64::from(entering_ms / 2));
        let mut ops_mid = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            ops_mid.push(op.clone());
            true
        })
        .unwrap();
        let mid_v = *univ_8368_extract_opacity_sets(&ops_mid, carry_root).last().expect("mid opacity");
        assert!(mid_v > 0.05 && mid_v < 0.95, "mid opacity must be intermediate, got {mid_v}");
        assert_eq!(s.half(carry), Ok(None));

        // End: opacity 1.0 + Half::Entered.
        s.set_now(1_000 + i64::from(entering_ms));
        let mut ops_end = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            ops_end.push(op.clone());
            true
        })
        .unwrap();
        assert_eq!(univ_8368_extract_opacity_sets(&ops_end, carry_root).last().copied(), Some(1.0));
        assert_eq!(s.half(carry), Ok(Some(Half::Entered)));
        assert_eq!(s.write_phase(carry, Phase::Idle), Ok(true));
        s.round(plans, true, &[], &mut |_| true).unwrap();

        // Bump carried Badge on CarryMove: hits 1 -> 2.
        let carried_badge_base = s.device().alive.view.of(Instance(carry.instance)).unwrap().nested[0].state.made_with.unwrap();
        let carried_badge_btn = carried_badge_base + plan.instance_place(badge_btn_el).unwrap();
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(carried_badge_btn), &[], 1_800).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(
            s.device().alive.view.of(Instance(carry.instance)).unwrap().nested[0].state.slots[0],
            primer_plan::Value::Number(Number::new(2.0).unwrap())
        );

        // Pop CarryMove back under Reduce Motion: carry back lands in one frame, then fade plays.
        let back_btn = univ_8368_created_id(&s, &names, carry, carry_comp, "back_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(back_btn), &[], 2_000).unwrap();
        assert_eq!(s.write_phase(carry, Phase::Exiting), Ok(true));
        assert!(
            matches!(s.row_step(carry), Ok(RowStep::FadeCarrying { halves: PresentationDurations { exiting_ms: ms, .. }, other, .. }) if ms == exiting_ms && other == plans.instance),
            "back carried move under Reduce Motion must report timed RowStep::FadeCarrying, got {:?}",
            s.row_step(carry)
        );
        s.delivery().unwrap().row_begun(carry, 2_000).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(
            s.device().alive.view.of(Instance(plans.instance)).unwrap().nested[0].state.slots[0],
            primer_plan::Value::Number(Number::new(2.0).unwrap()),
            "back carry lands on Plans in one frame"
        );
        assert_eq!(s.half(carry), Ok(None));

        s.set_now(2_000 + i64::from(exiting_ms / 2));
        let mut exit_mid_ops = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            exit_mid_ops.push(op.clone());
            true
        })
        .unwrap();
        let exit_mid = *univ_8368_extract_opacity_sets(&exit_mid_ops, carry_root).last().expect("exit mid opacity");
        assert!(exit_mid > 0.05 && exit_mid < 0.95, "exit mid opacity must be intermediate, got {exit_mid}");
        assert_eq!(s.half(carry), Ok(None));

        s.set_now(2_000 + i64::from(exiting_ms));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(carry), Ok(Some(Half::Exited)));
        s.left(carry).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();
    }

    /// UNIV-8368: Toggling `environment.reduce_motion` mid-flight on an empty
    /// surface leaves the already in-flight step undisturbed (both OFF->ON and
    /// ON->OFF) and applies the new setting on the subsequent reverse step.
    #[test]
    fn empty_surface_reduce_motion_toggled_mid_flight_leaves_in_flight_step_undisturbed() {
        let (plan_bytes, names, _) = univ_8368_fixture();
        for reduced_first in [false, true] {
            let (mut s, _) = Session::open(&plan_bytes).expect("open");
            let mut env = s.environment();
            env.reduce_motion = reduced_first;
            s.delivery().unwrap().environment(env, 0).unwrap();
            s.delivery().unwrap().start("started", 100).unwrap();
            let plans = s.presented(0).unwrap().presentation;
            s.round(plans, true, &[], &mut |_| true).unwrap();

            let plans_comp = s.plan.tables().stack_routes[0].component;
            let hero_comp = s.plan.tables().stack_routes[2].component;
            let hero_btn = univ_8368_created_id(&s, &names, plans, plans_comp, "hero_btn");
            s.delivery().unwrap().scene_press(plans, PressTarget::Created(hero_btn), &[], 1_000).unwrap();
            let hero = s.presented(1).unwrap().presentation;

            assert_eq!(s.write_phase(hero, Phase::Entering), Ok(true), "reduced_first={reduced_first}");
            let expected_ms = if reduced_first {
                match s.row_step(hero) {
                    Ok(RowStep::Fade(PresentationDurations { entering_ms, .. })) if entering_ms > 0 => entering_ms,
                    other => panic!("reduced_first=true must start as RowStep::Fade, got {other:?}"),
                }
            } else {
                match s.row_step(hero) {
                    Ok(RowStep::Move { length_ms, .. }) if length_ms > 0 => length_ms,
                    other => panic!("reduced_first=false must start as RowStep::Move, got {other:?}"),
                }
            };
            s.round(plans, true, &[], &mut |_| true).unwrap();
            assert_eq!(
                s.surface_fades.get(&hero.instance).is_some_and(|f| f.move_spec.is_some()),
                !reduced_first,
                "first paint must match initial reduced_first={reduced_first}"
            );

            // Toggle Reduce Motion mid-flight!
            let mut toggled = s.environment();
            toggled.reduce_motion = !reduced_first;
            s.delivery().unwrap().environment(toggled, 1_000 + i64::from(expected_ms / 2)).unwrap();
            if reduced_first {
                assert!(
                    matches!(s.row_step(hero), Ok(RowStep::Fade(PresentationDurations { entering_ms, .. })) if entering_ms == expected_ms),
                    "toggling reduce_motion OFF mid-fade must keep RowStep::Fade"
                );
            } else {
                assert!(
                    matches!(s.row_step(hero), Ok(RowStep::Move { length_ms, .. }) if length_ms == expected_ms),
                    "toggling reduce_motion ON mid-move must keep RowStep::Move"
                );
            }
            s.round(plans, true, &[], &mut |_| true).unwrap();
            assert_eq!(s.half(hero), Ok(None), "mid-flight toggle must not prematurely end step");
            assert_eq!(
                s.surface_fades.get(&hero.instance).is_some_and(|f| f.move_spec.is_some()),
                !reduced_first,
                "in-flight move_spec must remain undisturbed after mid-flight toggle"
            );

            // Complete forward step.
            s.set_now(1_000 + i64::from(expected_ms));
            s.round(plans, true, &[], &mut |_| true).unwrap();
            assert_eq!(s.half(hero), Ok(Some(Half::Entered)));
            assert_eq!(s.write_phase(hero, Phase::Idle), Ok(true));
            s.round(plans, true, &[], &mut |_| true).unwrap();

            // Way back picks up the toggled Reduce Motion setting.
            let back_btn = univ_8368_created_id(&s, &names, hero, hero_comp, "back_btn");
            s.delivery().unwrap().scene_press(plans, PressTarget::Created(back_btn), &[], 2_000).unwrap();
            assert_eq!(s.write_phase(hero, Phase::Exiting), Ok(true));
            let back_ms = if reduced_first {
                // Now reduce_motion is OFF -> way back plays Move!
                match s.row_step(hero) {
                    Ok(RowStep::Move { length_ms, .. }) if length_ms > 0 => length_ms,
                    other => panic!("after toggling OFF, way back must be RowStep::Move, got {other:?}"),
                }
            } else {
                // Now reduce_motion is ON -> way back plays Fade!
                match s.row_step(hero) {
                    Ok(RowStep::Fade(PresentationDurations { exiting_ms, .. })) if exiting_ms > 0 => exiting_ms,
                    other => panic!("after toggling ON, way back must be RowStep::Fade, got {other:?}"),
                }
            };
            s.round(plans, true, &[], &mut |_| true).unwrap();
            s.set_now(2_000 + i64::from(back_ms));
            s.round(plans, true, &[], &mut |_| true).unwrap();
            assert_eq!(s.half(hero), Ok(Some(Half::Exited)));
            s.left(hero).unwrap();
            s.round(plans, true, &[], &mut |_| true).unwrap();
        }
    }

    /// UNIV-7193: On-demand `source server` reads surface through `call_asks`,
    /// `call_arrival`, and `call_arrival_json`, stay ephemeral in memory (never
    /// persisted into `disk()`), prune immediately when arguments supersede an
    /// in-flight call, and settle cleanly via `asked()`.
    #[test]
    fn source_server_live_read_tracks_prunes_and_settles_without_persisting() {
        const SOURCE_SERVER: [(&str, &str); 1] = [(
            "main.pr",
            r#"
routes nav
  main "/"

event client started()

shape Lookup
  found: boolean

source server check_code(code: string): Lookup

component App
  state code = "ALPHA"
  resource result: Lookup = check_code(code=code)

  on started
    begin

  action begin
    nav = push(nav, path("main"))

  action change_code
    code = "BETA"

  view
    for e in stack(nav) key=e.id
      Main(change_code=change_code)  presentation="sheet" swipe=none

component Main
  props
    change_code: action

  view
    column
      text "Lookup"
      button id="swap" press=change_code
        text "Swap"
"#,
        )];

        let (mut s, names) = opened_with_names(&SOURCE_SERVER);
        s.delivery().unwrap().online(true, 500).unwrap();
        s.delivery().unwrap().start("started", 1_000).unwrap();

        // Live read call is surfaced in `call_asks()` and encodes wire + JSON arrivals.
        let asks = s.call_asks();
        assert_eq!(asks.len(), 1, "live source server read must surface in call_asks");
        let first_call = asks[0];
        let first_wire = s.call_arrival(first_call).unwrap();
        let decoded = conversation::decode_call_arrival(s.plan(), &first_wire).unwrap();
        assert_eq!(decoded.arguments, vec![Value::text("ALPHA")]);
        let (send_name, args_json) = s.call_arrival_json(first_call).unwrap();
        assert_eq!(send_name, "check_code");
        assert!(args_json.contains("ALPHA"), "got {args_json}");

        // Ephemeral read arrivals are NOT persisted to disk across kill.
        assert!(s.device().disk.call_arrivals.is_empty(), "read arrivals must stay in alive, not disk");
        assert_eq!(s.device().alive.read_arrivals.len(), 1);

        // Changing `code` via button tap supersedes the first call immediately and starts a second.
        let page = s.presented(0).unwrap().presentation;
        s.round(page, true, &[], &mut |_| true).unwrap();
        let swap_box = created_id_by_name(&s, &names, page, "Main", "swap");
        s.delivery()
            .unwrap()
            .scene_press(page, PressTarget::Created(swap_box), &[], 2_000)
            .unwrap();
        let asks_after = s.call_asks();
        assert_eq!(asks_after.len(), 1, "superseded read call must be pruned immediately");
        let second_call = asks_after[0];
        assert_ne!(second_call, first_call);
        assert_eq!(s.device().alive.read_arrivals.len(), 1);
        let (_, args_json_2) = s.call_arrival_json(second_call).unwrap();
        assert!(args_json_2.contains("BETA"), "got {args_json_2}");

        // Settling via `asked()` with a server reply resolves the resource and clears `call_asks()`.
        let reply_bytes = conversation::encode_asked(&nux_conversation::Asked::Reply(
            nux_machine::Reply::Value(vec![Value::Bool(true)]),
        ))
        .unwrap();
        let outcome = s.delivery().unwrap().asked(second_call, &reply_bytes, 3_000).unwrap();
        assert!(matches!(outcome, AskedAbout::Replied));
        assert!(s.call_asks().is_empty());
        assert!(s.device().alive.read_arrivals.is_empty());
    }

    #[test]
    fn finger_driven_magic_move_scrub_release_and_moveend() {
        const SRC: &str = "\
routes nav
  first \"/\"
  second \"/second\"

event client started()

component App
  state landed = 0

  on started
    open

  action open
    nav = push(nav, path(\"first\"))

  action go_second
    nav = push(nav, path(\"second\"))

  action on_landed
    landed = landed + 1

  view
    for e in stack(nav) key=e.id
      if e.name == \"first\"
        First(go=go_second) presentation=\"cover\"
      if e.name == \"second\"
        Second() presentation=\"custom\" presentationend=on_landed

component First
  props
    go: action
  view
    column
      box id=\"hero\" shared-element=\"hero\" width=80 height=80 background-color=#2255dd
      box id=\"badge\" shared-element=\"badge\" width=24 height=24 background-color=#dd5522
      button id=\"go\" press=go
        text \"Go\"

component Second
  view
    column
      box id=\"hero\" shared-element=\"hero\" width=160 height=160 background-color=#2255dd
      box id=\"badge\" shared-element=\"badge\" width=48 height=48 background-color=#dd5522
      text \"Second\" id=\"title\"
";
        let files = [("main.pr", SRC)];
        let header = primer_compile::Header { app: "app", experience: "moveend", version: 1 };
        let (plan, names, scene) = primer_compile::compile_with_scene(&files, "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");

        // Case 1: Interactive scrub at 0.5 holds mid-flight; release(commit=true) settles and fires `moveend=` ONCE
        // even with multiple flight elements (`hero` + `badge`) and ignores unrelated `#f <cmd> moveend` reports.
        {
            let (mut s, _) = Session::open(&plan_bytes).expect("open");
            s.delivery().unwrap().start("started", 100).unwrap();
            let first = s.presented(0).unwrap().presentation;
            s.round(first, true, &[], &mut |_| true).unwrap();

            let first_comp = s.plan.tables().stack_routes[0].component;
            let go_btn = univ_8368_created_id(&s, &names, first, first_comp, "go");
            s.delivery().unwrap().scene_press(first, PressTarget::Created(go_btn), &[], 1_000).unwrap();
            let second = s.presented(1).unwrap().presentation;

            assert_eq!(s.write_phase(second, Phase::Entering), Ok(true));
            s.round(first, true, &[], &mut |_| true).unwrap();

            // Scrub interactively to 0.5: even advancing wall clock by 10s must NOT finish while Interactive,
            // and holding a finger still (no further scrub) does not report `holds_writes` on the next tick.
            s.presentation_scrub(second, 0.5).unwrap();
            assert!(s.holds_writes(first).unwrap());
            s.set_now(11_000);
            s.round(first, true, &[], &mut |_| true).unwrap();
            assert_eq!(s.half(second), Ok(None), "Interactive fade must never auto-complete");
            assert_eq!(s.slot("landed"), Ok(SlotValue::Number(0.0)));
            assert!((s.surface_fades.get(&second.instance).unwrap().last_eased - 0.5).abs() < 1e-4);
            s.set_now(11_016);
            assert!(!s.holds_writes(first).unwrap(), "Interactive hold with unchanged progress must not spam writes");

            // An unrelated in-place flight `#f 99 moveend` report must NOT spuriously fire route `moveend=`.
            let spurious = Reported {
                listener_target: None,
                created_id: None,
                event: Some("#f 99 moveend"),
                path: Vec::new(),
                text: None,
                script_event: None,
            };
            s.round(first, true, &[spurious], &mut |_| true).unwrap();
            assert_eq!(s.slot("landed"), Ok(SlotValue::Number(0.0)), "in-place `#f` flight must not fire route `moveend=`");

            // Release with commit=true: settles via 3-regime spring and fires `presentationend=on_landed` ONCE!
            s.presentation_release(second, true, 1.0).unwrap();
            s.set_now(13_000);
            s.round(first, true, &[], &mut |_| true).unwrap();
            assert_eq!(s.half(second), Ok(Some(Half::Entered)));
            assert_eq!(s.slot("landed"), Ok(SlotValue::Number(1.0)), "`presentationend=` must fire exactly once on committed settle");
        }

        // Case 2: Interactive scrub at 0.4 + release(commit=false) settles back to 0.0 WITHOUT firing `presentationend=`
        // and keeps `first` (`under`) awake instead of putting it to sleep and blanking the screen.
        {
            let (mut s, _) = Session::open(&plan_bytes).expect("open");
            s.delivery().unwrap().start("started", 100).unwrap();
            let first = s.presented(0).unwrap().presentation;
            s.round(first, true, &[], &mut |_| true).unwrap();

            let first_comp = s.plan.tables().stack_routes[0].component;
            let go_btn = univ_8368_created_id(&s, &names, first, first_comp, "go");
            s.delivery().unwrap().scene_press(first, PressTarget::Created(go_btn), &[], 1_000).unwrap();
            let second = s.presented(1).unwrap().presentation;

            assert_eq!(s.write_phase(second, Phase::Entering), Ok(true));
            s.round(first, true, &[], &mut |_| true).unwrap();

            s.presentation_scrub(second, 0.4).unwrap();
            s.round(first, true, &[], &mut |_| true).unwrap();
            let first_iv = s.device.alive.view.of(Instance(first.instance)).unwrap().clone();
            let sleep_ops = nux_scene_driver::surface_sleep_operations(&s.plan, first_comp, &first_iv, true).unwrap();
            let expected_sleep_ops = s.translate_ops_for_page(first.instance, sleep_ops);
            assert!(!expected_sleep_ops.is_empty(), "expected non-empty sleep ops for under row");

            s.presentation_release(second, false, -1.0).unwrap();
            s.set_now(5_000);
            let mut cancel_ops = Vec::new();
            s.round(first, true, &[], &mut |op| {
                cancel_ops.push(op.clone());
                true
            })
            .unwrap();
            assert_eq!(s.half(second), Ok(None), "cancelled interactive move must not record Half::Entered");
            assert_eq!(s.slot("landed"), Ok(SlotValue::Number(0.0)), "cancelled move must NOT fire `moveend=`");
            assert!(
                !expected_sleep_ops.iter().any(|sop| cancel_ops.contains(sop)),
                "cancelled interactive move must NOT put `under` row back to sleep (would blank screen)"
            );
        }
    }

    #[test]
    fn open_link_emits_unawaited_client_call_row_without_reply_or_call_asks() {
        const SRC: &str = "\
use open_link from \"nux/app\"

routes nav
  home \"/\"

event client started()

component App
  on started
    open

  action open
    nav = push(nav, path(\"home\"))

  action visit
    open_link(url=\"https://example.com\")

  view
    for e in stack(nav) key=e.id
      Home(visit=visit) presentation=\"cover\"

component Home
  props
    visit: action
  view
    column
      button id=\"link\" press=visit
        text \"Open\"
";
        let files = [("main.pr", SRC)];
        let header = primer_compile::Header { app: "app", experience: "open_link", version: 1 };
        let (plan, names, scene) = primer_compile::compile_with_scene(&files, "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");

        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        s.delivery().unwrap().start("started", 100).unwrap();
        let home = s.presented(0).unwrap().presentation;
        s.round(home, true, &[], &mut |_| true).unwrap();

        let home_comp = s.plan.tables().stack_routes[0].component;
        let btn = univ_8368_created_id(&s, &names, home, home_comp, "link");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(btn), &[], 1_000).unwrap();

        let calls: Vec<&Row> = s.rows().iter().filter(|row| matches!(row, Row::Call { .. })).collect();
        let [Row::Call { id, ext, library, awaited, place, arguments, .. }] = calls.as_slice() else {
            panic!("expected one Row::Call for open_link, got {:?}", s.rows());
        };
        let call_id = *id;
        assert_eq!(ext, "open_link");
        assert_eq!(library.as_deref(), Some("nux/app"));
        assert!(!*awaited);
        assert_eq!(*place, primer_plan::Place::Client);
        assert_eq!(
            arguments,
            &vec![crate::rows::Argument {
                name: "url".to_owned(),
                value: crate::rows::ArgumentValue::Text("https://example.com".to_owned()),
            }]
        );

        // Unawaited client sends do not register in `call_asks()` or `call_arrivals`
        // and do not expect a `reply()`.
        assert!(s.call_asks().is_empty());
        assert!(s.device().disk.call_arrivals.is_empty());
        assert_eq!(
            s.delivery().unwrap().reply(call_id, Given::Fields(Vec::new()), 2_000),
            Err(Status::UnknownCall)
        );
    }

    #[test]
    fn standalone_refuses_server_externs_and_sync_calls_atomically() {
        let source = r#"
routes nav
  home "/"

event client started()
send server notify_cloud(tag: string)

component Root
  state count = 0  persist

  on started
    open

  action open
    nav = push(nav, path("home"))

  action bump_ok
    count = count + 1

  action bump_server
    count = count + 1
    notify_cloud(tag="hi")

  view
    for e in stack(nav) key=e.id
      Home(bump_ok=bump_ok, bump_server=bump_server)  presentation="cover"

component Home
  props
    bump_ok: action
    bump_server: action
  view
    column
      button id="ok" press=bump_ok
        text "OK"
      button id="srv" press=bump_server
        text "Srv"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-refusal", version: 1 };
        let (plan, names, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open_standalone(&plan_bytes).expect("open standalone");
        assert!(s.is_standalone());
        s.delivery().unwrap().online(true, 10).unwrap();
        s.delivery().unwrap().clear(true, 10).unwrap();
        s.delivery().unwrap().presence(true, 10).unwrap();
        s.delivery().unwrap().start("started", 100).unwrap();
        let home = s.presented(0).unwrap().presentation;
        s.round(home, true, &[], &mut |_| true).unwrap();

        // Standalone never records cloud outbox items and sync calls fail cleanly.
        s.reached();
        s.say();
        assert!(s.reports().is_empty());
        assert_eq!(s.device().unsaid_count(), 0);
        assert!(s.ask_if_current().is_none());
        assert_eq!(s.delivery().unwrap().taken_through(1), Err(Status::ServerUnavailable));
        assert_eq!(s.delivery().unwrap().taken(&[]), Err(Status::ServerUnavailable));
        assert_eq!(s.delivery().unwrap().answer(&[]), Err(Status::ServerUnavailable));
        assert_eq!(
            s.delivery()
                .unwrap()
                .asked(CallId { record: RecordId(1), generation: 0, counter: 1 }, &[], 150),
            Err(Status::ServerUnavailable)
        );
        assert_eq!(s.delivery().unwrap().copy(&[], 150), Err(Status::ServerUnavailable));

        // Invoking a server extern rolls back atomically (state unchanged, no rows).
        let home_comp = s.plan.tables().stack_routes[0].component;
        let ok_btn = univ_8368_created_id(&s, &names, home, home_comp, "ok");
        let srv_btn = univ_8368_created_id(&s, &names, home, home_comp, "srv");
        assert_eq!(
            s.delivery().unwrap().scene_press(home, PressTarget::Created(srv_btn), &[], 200),
            Err(Status::ServerUnavailable)
        );
        assert_eq!(s.slot("count"), Ok(SlotValue::Number(0.0)));
        assert!(s.rows().is_empty());

        // Driver round skips the refused server-extern report while still running
        // valid reports in the same batch, then reports `ServerUnavailable` and
        // records it for `take_last_round_refusal`.
        let batch = [
            Reported::press(PressTarget::Created(srv_btn), Vec::new()),
            Reported::press(PressTarget::Created(ok_btn), Vec::new()),
        ];
        s.set_now(250);
        assert_eq!(s.take_last_round_refusal(), None);
        assert_eq!(s.round(home, true, &batch, &mut |_| true), Err(Status::ServerUnavailable));
        assert_eq!(s.take_last_round_refusal(), Some(Status::ServerUnavailable));
        assert_eq!(s.take_last_round_refusal(), None);
        assert_eq!(s.slot("count"), Ok(SlotValue::Number(1.0)));
        assert_eq!(s.device().unsaid_count(), 0);
    }

    #[test]
    fn standalone_endurance_over_250_unawaited_client_sends_and_restarts_leaves_outbox_empty() {
        let source = r#"
use open_link from "nux/app"

routes nav
  home "/"

event client started()

component Root
  state clicks = 0  persist

  on started
    open

  action open
    nav = push(nav, path("home"))

  action ping
    clicks = clicks + 1
    open_link(url="https://example.com")

  action done
    exit

  view
    for e in stack(nav) key=e.id
      Home(ping=ping, done=done)  presentation="cover"

component Home
  props
    ping: action
    done: action
  view
    column
      button id="ping" press=ping
        text "Ping"
      button id="done" press=done
        text "Done"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-endurance", version: 1 };
        let (plan, names, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open_standalone(&plan_bytes).expect("open standalone");
        s.delivery().unwrap().start("started", 100).unwrap();
        let home = s.presented(0).unwrap().presentation;
        s.round(home, true, &[], &mut |_| true).unwrap();
        let home_comp = s.plan.tables().stack_routes[0].component;
        let ping_btn = univ_8368_created_id(&s, &names, home, home_comp, "ping");
        let done_btn = univ_8368_created_id(&s, &names, home, home_comp, "done");

        // Exceeds both legacy MAX_UNSAID (64) and MAX_SENDS on a single continuously open view.
        for i in 1..=260 {
            s.delivery()
                .unwrap()
                .scene_press(home, PressTarget::Created(ping_btn), &[], 100 + i * 10)
                .expect("standalone client send must retire locally without MAX_SENDS");
        }
        assert_eq!(s.slot("clicks"), Ok(SlotValue::Number(260.0)));
        assert_eq!(s.device().unsaid_count(), 0);
        assert!(s.reports().is_empty());

        // Exit resets persisted state for the next fresh start.
        s.delivery().unwrap().scene_press(home, PressTarget::Created(done_btn), &[], 5_000).unwrap();
        assert!(s.device().disk.given.is_none());
        s.delivery().unwrap().start("started", 6_000).unwrap();
        assert_eq!(s.slot("clicks"), Ok(SlotValue::Number(0.0)));
    }

    #[test]
    fn standalone_relaunch_preserves_saved_value_over_entry_initializer() {
        let source = r#"
routes nav
  home "/"

event client started()

component Root
  state count = 0  persist

  on started
    open

  action open
    count = 1
    nav = push(nav, path("home"))

  action bump
    count = count + 1

  view
    for e in stack(nav) key=e.id
      Home(bump=bump)  presentation="cover"

component Home
  props
    bump: action
  view
    column
      button id="bump" press=bump
        text "Bump"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-relaunch", version: 1 };
        let (plan, names, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s1, _) = Session::open_standalone(&plan_bytes).expect("open standalone 1");
        s1.delivery().unwrap().start("started", 100).unwrap();
        let home = s1.presented(0).unwrap().presentation;
        s1.round(home, true, &[], &mut |_| true).unwrap();
        let home_comp = s1.plan.tables().stack_routes[0].component;
        let bump_btn = univ_8368_created_id(&s1, &names, home, home_comp, "bump");
        s1.delivery().unwrap().scene_press(home, PressTarget::Created(bump_btn), &[], 200).unwrap();
        assert_eq!(s1.slot("count"), Ok(SlotValue::Number(2.0)));
        let disk = s1.disk().expect("encode standalone disk");

        // Relaunch: restore disk and start -> joins open checkpoint without
        // re-running `open` (count stays 2, not reset to 1) and emits Row::Present.
        let (mut s2, _) = Session::open_standalone(&plan_bytes).expect("open standalone 2");
        s2.restore(&disk).expect("restore standalone disk");
        s2.delivery().unwrap().start("started", 500).expect("relaunch start");
        assert_eq!(s2.slot("count"), Ok(SlotValue::Number(2.0)));
        assert!(
            s2.rows().iter().any(|r| matches!(r, Row::Present { .. })),
            "relaunch must emit Row::Present for the restored open page"
        );
    }

    #[test]
    fn standalone_relaunch_settles_abandoned_client_calls_and_unblocks_queued_mutations() {
        let source = r#"
routes nav
  home "/"

shape Receipt
  ok: boolean

event client started()
send client charge(tag: string): Receipt

component Root
  state completed = 0  persist
  mutation order: Receipt  queue  then on_order

  on started
    open

  action open
    nav = push(nav, path("home"))
    send order = charge(tag="first")
    send order = charge(tag="second")

  action on_order
    completed = completed + 1

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "Checkout"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-abandoned-call", version: 1 };
        let (plan, _, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s1, _) = Session::open_standalone(&plan_bytes).expect("open standalone 1");
        s1.delivery().unwrap().start("started", 100).unwrap();
        let first_calls: Vec<(CallId, String)> = s1
            .rows()
            .iter()
            .filter_map(|row| match row {
                Row::Call { id, ext, arguments, .. } if ext == "charge" => {
                    let tag = arguments
                        .iter()
                        .find_map(|arg| (arg.name == "tag").then_some(&arg.value))
                        .and_then(|v| match v {
                            crate::rows::ArgumentValue::Text(s) => Some(s.clone()),
                            _ => None,
                        })
                        .unwrap_or_default();
                    Some((*id, tag))
                }
                _ => None,
            })
            .collect();
        assert_eq!(first_calls.len(), 1);
        assert_eq!(first_calls[0].1, "first");
        let disk_bytes = s1.disk().expect("encode disk with pending call");

        // Relaunch: abandoned `first` settles as interrupted (never replayed!),
        // unblocking queued `second` call cleanly.
        let (mut s2, _) = Session::open_standalone(&plan_bytes).expect("open standalone 2");
        s2.restore(&disk_bytes).expect("restore standalone disk");
        s2.delivery().unwrap().start("started", 500).expect("relaunch start");
        assert_eq!(s2.slot("completed"), Ok(SlotValue::Number(0.0)));
        assert_eq!(
            s2.device()
                .alive
                .copy
                .as_ref()
                .and_then(|c| c.mutations().first())
                .and_then(|m| m.failure.as_ref())
                .map(|f| f.reason.as_str()),
            Some("interrupted")
        );

        let relaunch_calls: Vec<(CallId, String)> = s2
            .rows()
            .iter()
            .filter_map(|row| match row {
                Row::Call { id, ext, arguments, .. } if ext == "charge" => {
                    let tag = arguments
                        .iter()
                        .find_map(|arg| (arg.name == "tag").then_some(&arg.value))
                        .and_then(|v| match v {
                            crate::rows::ArgumentValue::Text(s) => Some(s.clone()),
                            _ => None,
                        })
                        .unwrap_or_default();
                    Some((*id, tag))
                }
                _ => None,
            })
            .collect();
        assert_eq!(relaunch_calls.len(), 1, "queued second call must unblock cleanly without replaying first");
        assert_eq!(relaunch_calls[0].1, "second");

        s2.delivery()
            .unwrap()
            .reply(relaunch_calls[0].0, Given::Fields(vec![SlotValue::Bool(true)]), 600)
            .expect("reply to unblocked queued call");
        assert_eq!(s2.slot("completed"), Ok(SlotValue::Number(1.0)));
    }

    #[test]
    fn standalone_checkpoint_give_overflow_faults_cleanly_and_keeps_counts_consistent() {
        let big = "x".repeat(60_000);
        let mut decls = String::new();
        let mut swap_body = String::new();
        for i in 0..9 {
            decls.push_str(&format!("  state e{i}: string = \"{big}\"\n"));
            decls.push_str(&format!("  state p{i}: string = \"\"  persist\n"));
            swap_body.push_str(&format!("    p{i} = e{i}\n"));
            swap_body.push_str(&format!("    e{i} = \"\"\n"));
        }
        let source = format!(
            r#"
routes nav
  home "/"

event client started()

component Root
{decls}
  on started
    open

  action open
    nav = push(nav, path("home"))

  action swap
{swap_body}
  view
    for e in stack(nav) key=e.id
      Home(swap=swap)  presentation="cover"

component Home
  props
    swap: action
  view
    column
      button press=swap id="swap"
        text "Swap"
"#
        );
        let header = primer_compile::Header { app: "app", experience: "standalone-give-overflow", version: 1 };
        let (plan, names, _) = primer_compile::compile_with_scene(&[("main.pr", &source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s1, _) = Session::open_standalone(&plan_bytes).expect("open standalone 1");
        s1.delivery().unwrap().start("started", 100).unwrap();
        let home = s1.presented(0).unwrap().presentation;
        s1.round(home, true, &[], &mut |_| true).unwrap();
        let home_comp = s1.plan.tables().stack_routes[0].component;
        let swap_btn = univ_8368_created_id(&s1, &names, home, home_comp, "swap");

        assert_eq!(
            s1.delivery().unwrap().scene_press(home, PressTarget::Created(swap_btn), &[], 200),
            Err(Status::Faulted),
            "standalone checkpoint overflow on Record::give must fault cleanly instead of persisting open counts without checkpoint"
        );
        assert!(s1.device.disk.given.is_none());
        assert!(s1.device.disk.counts.entries.iter().all(|e| !e.open));
        let disk_bytes = s1.disk().expect("encode disk after checkpoint overflow fault");

        let (mut s2, _) = Session::open_standalone(&plan_bytes).expect("open standalone 2");
        s2.restore(&disk_bytes).expect("restore disk after fault");
        s2.delivery()
            .unwrap()
            .start("started", 300)
            .expect("relaunch after checkpoint overflow fault must start cleanly instead of declining Open");
    }

    #[test]
    fn standalone_adopt_migrates_checkpoint_and_rejects_active_server_extern() {
        let v1 = r#"
routes nav
  home "/"

event client started()

component Root
  state count = 0  persist

  on started
    open

  action open
    nav = push(nav, path("home"))

  action bump
    count = count + 1

  view
    for e in stack(nav) key=e.id
      Home(bump=bump, label="v1")  presentation="cover"

component Home
  props
    bump: action
    label: string
  view
    column
      text label
      button id="bump" press=bump
        text "Bump"
"#;
        let v2_ok = r#"
routes nav
  home "/"

event client started()

component Root
  state prefix = "v2"  persist
  state count = 0  persist

  on started
    open

  action open
    nav = push(nav, path("home"))

  action bump
    count = count + 1

  view
    for e in stack(nav) key=e.id
      Home(bump=bump, label=prefix)  presentation="cover"

component Home
  props
    bump: action
    label: string
  view
    column
      text label
      button id="bump" press=bump
        text "Bump"
"#;
        let v2_srv = r#"
routes nav
  home "/"

source server remote_banner(): string
event client started()

component Root
  state prefix = "v2"  persist
  state count = 0  persist
  resource banner = remote_banner()

  on started
    open

  action open
    nav = push(nav, path("home"))

  action bump
    count = count + 1

  view
    for e in stack(nav) key=e.id
      Home(bump=bump, label=banner)  presentation="cover"

component Home
  props
    bump: action
    label: string
  view
    column
      text label
      button id="bump" press=bump
        text "Bump"
"#;
        let h1 = primer_compile::Header { app: "app", experience: "standalone-adopt", version: 1 };
        let h2 = primer_compile::Header { app: "app", experience: "standalone-adopt", version: 2 };
        let (p1, names1, _) = primer_compile::compile_with_scene(&[("main.pr", v1)], "main", &h1).expect("compile v1");
        let (p2_ok, _, _) = primer_compile::compile_with_scene(&[("main.pr", v2_ok)], "main", &h2).expect("compile v2 ok");
        let (p2_srv, _, _) = primer_compile::compile_with_scene(&[("main.pr", v2_srv)], "main", &h2).expect("compile v2 srv");
        let b1 = primer_plan::encode_plan(p1.tables()).expect("encode v1");
        let b2_ok = primer_plan::encode_plan(p2_ok.tables()).expect("encode v2 ok");

        let (mut s1, _) = Session::open_standalone(&b1).expect("open standalone v1");
        s1.delivery().unwrap().start("started", 100).unwrap();
        let home = s1.presented(0).unwrap().presentation;
        s1.round(home, true, &[], &mut |_| true).unwrap();
        let home_comp = s1.plan.tables().stack_routes[0].component;
        let bump_btn = univ_8368_created_id(&s1, &names1, home, home_comp, "bump");
        s1.delivery().unwrap().scene_press(home, PressTarget::Created(bump_btn), &[], 200).unwrap();
        assert_eq!(s1.slot("count"), Ok(SlotValue::Number(1.0)));

        // Adopting a compatible standalone v2 migrates `disk.given` for relaunch.
        let p2_ok_name = p2_ok.name();
        s1.adopt(p2_ok, &[]).expect("adopt compatible standalone v2");
        assert_eq!(s1.slot("count"), Ok(SlotValue::Number(1.0)));
        assert_eq!(s1.slot("prefix"), Ok(SlotValue::Text("v2")));

        // Adopting a plan whose reactive step invokes a server extern is refused atomically.
        let refused = s1.adopt(p2_srv, &[]).expect_err("adopt with active server extern must refuse");
        assert!(matches!(refused, AdoptRefused::MachineRejected(_)));
        assert_eq!(s1.plan().name(), p2_ok_name);

        let disk_bytes = s1.disk().expect("encode migrated standalone v2 disk");
        let (mut s2, _) = Session::open_standalone(&b2_ok).expect("open standalone v2");
        s2.restore(&disk_bytes).expect("restore migrated v2 disk");
        s2.delivery().unwrap().start("started", 300).expect("relaunch start after adopt");
        assert_eq!(s2.slot("count"), Ok(SlotValue::Number(1.0)));
        assert_eq!(s2.slot("prefix"), Ok(SlotValue::Text("v2")));
    }

    #[test]
    fn cloud_session_handles_over_200_offline_saves_without_max_unsaid_cap() {
        let source = r#"
routes nav
  home "/"

event client started()

component Root
  state count = 0  persist

  on started
    open

  action open
    nav = push(nav, path("home"))

  action bump
    count = count + 1

  view
    for e in stack(nav) key=e.id
      Home(bump=bump)  presentation="cover"

component Home
  props
    bump: action
  view
    column
      button id="bump" press=bump
        text "Bump"
"#;
        let header = primer_compile::Header { app: "app", experience: "cloud-offline-saves", version: 1 };
        let (plan, names, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open(&plan_bytes).expect("open cloud session");
        s.delivery().unwrap().start("started", 100).unwrap();
        let home = s.presented(0).unwrap().presentation;
        s.round(home, true, &[], &mut |_| true).unwrap();
        let home_comp = s.plan.tables().stack_routes[0].component;
        let bump_btn = univ_8368_created_id(&s, &names, home, home_comp, "bump");

        for i in 1..=210 {
            s.delivery()
                .unwrap()
                .scene_press(home, PressTarget::Created(bump_btn), &[], 100 + i * 10)
                .expect("offline cloud saves past 64 must succeed cleanly without TooMuchUnsaid");
        }
        assert_eq!(s.slot("count"), Ok(SlotValue::Number(210.0)));
        assert!(s.device().unsaid_count() > 200);
        s.say();
        assert!(s.reports().len() > 200);
    }

    #[test]
    fn standalone_once_entry_counts_start_and_declines_duplicate_start() {
        let source = r#"
routes nav
  home "/"

event client started()

component Root
  on started
    once(open)

  action open
    nav = push(nav, path("home"))

  action done
    exit

  view
    for e in stack(nav) key=e.id
      Home(done=done)  presentation="cover"

component Home
  props
    done: action
  view
    column
      button id="done" press=done
        text "Done"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-once", version: 1 };
        let (plan, names, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open_standalone(&plan_bytes).expect("open standalone");
        s.delivery().unwrap().start("started", 100).expect("first start");
        assert_eq!(s.device.disk.counts.entries[0].starts, 1);
        assert!(s.device.disk.counts.entries[0].open);

        // Second start while open must decline as Once (counts preserved!).
        assert!(matches!(s.delivery().unwrap().start("started", 150), Err(Status::Declined(_))));
        assert_eq!(s.declined(), Some(Reason::Begin(Declined::Once)));

        // Exit cleanly, then starting again still declines as Once with open=false.
        let home = s.presented(0).unwrap().presentation;
        s.round(home, true, &[], &mut |_| true).unwrap();
        let home_comp = s.plan.tables().stack_routes[0].component;
        let done_btn = univ_8368_created_id(&s, &names, home, home_comp, "done");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(done_btn), &[], 200).unwrap();
        assert!(!s.device.disk.counts.entries[0].open);
        assert_eq!(s.device.disk.counts.entries[0].starts, 1);
        assert!(matches!(s.delivery().unwrap().start("started", 300), Err(Status::Declined(_))));
        assert_eq!(s.declined(), Some(Reason::Begin(Declined::Once)));
    }

    #[test]
    fn standalone_rejects_queued_server_send_before_committing_step() {
        let source = r#"
routes nav
  home "/"

shape Receipt
  ok: boolean

send client local_job(tag: string): Receipt
send server remote_job(tag: string): Receipt
event client started()

component Root
  state done = 0  persist
  mutation job: Receipt  queue  then on_job

  on started
    open

  action open
    nav = push(nav, path("home"))
    send job = local_job(tag="local")

  action enqueue_server
    send job = remote_job(tag="remote")

  action on_job
    done = done + 1

  view
    for e in stack(nav) key=e.id
      Home(enqueue_server=enqueue_server)  presentation="cover"

component Home
  props
    enqueue_server: action
  view
    column
      button id="srv" press=enqueue_server
        text "Queue Server"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-queued-server", version: 1 };
        let (plan, names, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open_standalone(&plan_bytes).expect("open standalone");
        s.delivery().unwrap().start("started", 100).expect("start local job");
        let call_id = s
            .rows()
            .iter()
            .find_map(|row| match row {
                Row::Call { id, ext, .. } if ext == "local_job" => Some(*id),
                _ => None,
            })
            .expect("initial local_job call");
        let home = s.presented(0).unwrap().presentation;
        s.round(home, true, &[], &mut |_| true).unwrap();
        let home_comp = s.plan.tables().stack_routes[0].component;
        let srv_btn = univ_8368_created_id(&s, &names, home, home_comp, "srv");

        // Enqueueing a server send behind the in-flight client send must refuse atomically.
        assert_eq!(
            s.delivery().unwrap().scene_press(home, PressTarget::Created(srv_btn), &[], 200),
            Err(Status::ServerUnavailable)
        );
        assert!(
            s.device().alive.copy.as_ref().unwrap().mutations()[0].waiting.is_empty(),
            "refused server send must not remain queued in mutation.waiting"
        );

        // Replying to the in-flight client send succeeds without triggering any server call.
        s.delivery()
            .unwrap()
            .reply(call_id, Given::Fields(vec![SlotValue::Bool(true)]), 300)
            .expect("reply to local_job");
        assert_eq!(s.slot("done"), Ok(SlotValue::Number(1.0)));
    }

    #[test]
    fn standalone_rolls_back_presence_when_server_extern_is_refused() {
        let source = r#"
routes nav
  home "/"

send server notify_away()
event client started()

component Root
  on started
    open

  task away  when not here
    change(send_away)

  action open
    nav = push(nav, path("home"))

  action send_away
    notify_away()

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "Home"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-presence-rollback", version: 1 };
        let (plan, _, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open_standalone(&plan_bytes).expect("open standalone");
        s.delivery().unwrap().presence(true, 50).unwrap();
        s.delivery().unwrap().start("started", 100).unwrap();

        // First presence(false) triggers server extern and refuses atomically.
        assert_eq!(s.delivery().unwrap().presence(false, 200), Err(Status::ServerUnavailable));
        // Repeating presence(false) must STILL refuse rather than short-circuiting Ok(())
        // because world.here and device.known rolled back.
        assert_eq!(s.delivery().unwrap().presence(false, 250), Err(Status::ServerUnavailable));
        assert!(s.world.here);
    }

    #[test]
    fn standalone_relaunch_handles_backward_clock_and_presents_page() {
        let source = r#"
routes nav
  home "/"

event client started()

component Root
  state count = 0  persist

  on started
    open

  action open
    count = 42
    nav = push(nav, path("home"))

  action bump
    count = count + 1

  view
    for e in stack(nav) key=e.id
      Home(bump=bump)  presentation="cover"

component Home
  props
    bump: action
  view
    column
      text "Home"
      button id="bump" press=bump
        text "Bump"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-backward-clock", version: 1 };
        let (plan, names, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s1, _) = Session::open_standalone(&plan_bytes).expect("open standalone 1");
        s1.delivery().unwrap().start("started", 10_000).unwrap();
        let disk_bytes_1 = s1.disk().expect("encode disk 1");

        // Relaunch 1 with backward device clock: joins cleanly, emits Row::Present,
        // keeps disk.told unset, and accepts subsequent taps at earlier timestamps.
        let (mut s2, _) = Session::open_standalone(&plan_bytes).expect("open standalone 2");
        s2.restore(&disk_bytes_1).expect("restore standalone disk 1");
        s2.delivery().unwrap().start("started", 1_000).expect("relaunch 1 with backward clock");
        assert!(
            s2.rows().iter().any(|r| matches!(r, Row::Present { .. })),
            "relaunch with backward clock must still emit Row::Present"
        );
        assert!(s2.device.disk.told.is_none(), "standalone local resume must never set disk.told");
        assert_eq!(s2.slot("count"), Ok(SlotValue::Number(42.0)));

        let home2 = s2.presented(0).unwrap().presentation;
        s2.round(home2, true, &[], &mut |_| true).unwrap();
        let home_comp = s2.plan.tables().stack_routes[0].component;
        let bump_btn2 = univ_8368_created_id(&s2, &names, home2, home_comp, "bump");
        s2.delivery()
            .unwrap()
            .scene_press(home2, PressTarget::Created(bump_btn2), &[], 1_100)
            .expect("tap at earlier device timestamp after backward-clock relaunch");
        assert_eq!(s2.slot("count"), Ok(SlotValue::Number(43.0)));

        // Driver round after set_now with earlier device timestamp also updates state.
        s2.set_now(1_200);
        s2.round(home2, true, &[Reported::press(PressTarget::Created(bump_btn2), Vec::new())], &mut |_| true)
            .expect("driver round tap at earlier device timestamp");
        assert_eq!(s2.slot("count"), Ok(SlotValue::Number(44.0)));

        // Consecutive second relaunch: saving after a local resume restores cleanly
        // (not rejected as CloudSnapshotInStandalone) and preserves updated state.
        let disk_bytes_2 = s2.disk().expect("encode disk 2");
        let (mut s3, _) = Session::open_standalone(&plan_bytes).expect("open standalone 3");
        s3.restore(&disk_bytes_2).expect("second consecutive standalone restore must succeed");
        s3.delivery().unwrap().start("started", 1_300).expect("relaunch 2 with backward clock");
        assert!(s3.rows().iter().any(|r| matches!(r, Row::Present { .. })));
        assert_eq!(s3.slot("count"), Ok(SlotValue::Number(44.0)));
    }

    #[test]
    fn standalone_environment_refusal_leaves_view_environment_unchanged() {
        let source = r#"
use device from "nux/app"

routes nav
  home "/"

send server notify_reduced()
event client started()

component Root
  on started
    open

  task reduced  when here and device.prefersReducedMotion
    change(call_srv)

  action open
    nav = push(nav, path("home"))

  action call_srv
    notify_reduced()

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "Home"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-env-refusal", version: 1 };
        let (plan, _, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open_standalone(&plan_bytes).expect("open standalone");
        s.delivery().unwrap().online(true, 50).unwrap();
        s.delivery().unwrap().start("started", 100).unwrap();
        let before_env = s.environment();
        assert!(!before_env.reduce_motion);

        let mut next_env = before_env.clone();
        next_env.reduce_motion = true;
        assert_eq!(s.delivery().unwrap().environment(next_env.clone(), 200), Err(Status::ServerUnavailable));
        assert_eq!(s.environment(), before_env, "refused environment() must not leave new view.environment committed");
        assert!(!s.world.reduce_motion);
        assert!(s.rows().is_empty());

        // Repeating the same environment() call still refuses atomically.
        assert_eq!(s.delivery().unwrap().environment(next_env, 250), Err(Status::ServerUnavailable));
        assert_eq!(s.environment(), before_env);
    }

    #[test]
    fn standalone_presence_return_refusal_does_not_commit_catchup_wake() {
        let source = r#"
routes nav
  home "/"

send server notify_back()
event client started()

component Root
  state away_ticks = 0  persist

  on started
    open

  task wait  when not here and away_ticks == 0
    after(5s, mark_away)

  task back  when here and away_ticks > 0
    change(call_srv)

  action open
    nav = push(nav, path("home"))

  action mark_away
    away_ticks = away_ticks + 1

  action call_srv
    notify_back()

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "Home"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-presence-catchup-refusal", version: 1 };
        let (plan, _, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open_standalone(&plan_bytes).expect("open standalone");
        s.delivery().unwrap().presence(true, 50).unwrap();
        s.delivery().unwrap().start("started", 100).unwrap();
        s.delivery().unwrap().presence(false, 200).unwrap();
        assert_eq!(s.slot("away_ticks"), Ok(SlotValue::Number(0.0)));
        assert!(!s.world.here);
        let saved_before = s.device.disk.given.clone();

        // Returning after 5s would run the catch-up wake (setting away_ticks=1)
        // and then trigger `notify_back()` on `here=true`: the entire presence(true)
        // call must refuse atomically without committing the catch-up wake.
        assert_eq!(s.delivery().unwrap().presence(true, 6_000), Err(Status::ServerUnavailable));
        assert_eq!(s.slot("away_ticks"), Ok(SlotValue::Number(0.0)));
        assert_eq!(s.device.disk.given, saved_before);
        assert!(!s.world.here);
        assert!(s.rows().is_empty());

        // Repeating presence(true) still refuses cleanly.
        assert_eq!(s.delivery().unwrap().presence(true, 6_500), Err(Status::ServerUnavailable));
        assert_eq!(s.slot("away_ticks"), Ok(SlotValue::Number(0.0)));
    }

    #[test]
    fn standalone_restore_refuses_cloud_snapshot_with_replication_state() {
        let source = r#"
routes nav
  home "/"

event client started()

component Root
  state count = 0  persist

  on started
    open

  action open
    count = 1
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "Home"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-refuse-cloud-disk", version: 1 };
        let (plan, _, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut cloud, _) = Session::open(&plan_bytes).expect("open cloud");
        cloud.delivery().unwrap().start("started", 100).unwrap();
        cloud.say();
        let cloud_disk = cloud.disk().expect("encode cloud disk");

        let (mut standalone, _) = Session::open_standalone(&plan_bytes).expect("open standalone");
        assert_eq!(standalone.restore(&cloud_disk), Err(Restore::CloudSnapshotInStandalone));
        standalone.say();
        assert!(standalone.reports().is_empty());
        assert_eq!(standalone.device().unsaid_count(), 0);
    }

    #[test]
    fn standalone_resume_restores_secondary_entry_without_original_trigger() {
        let source = r#"
routes nav
  home "/"

event client app_launch()
event client deep_link(code: string)

component Root
  state promo_code = ""  persist

  on app_launch
    open_home

  on deep_link
    open_promo

  action open_home
    nav = push(nav, path("home"))

  action open_promo(code: string)
    promo_code = code
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "Home"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-resume-secondary", version: 1 };
        let (plan, _, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s1, _) = Session::open_standalone(&plan_bytes).expect("open standalone 1");
        assert_eq!(s1.delivery().unwrap().resume(50), Ok(false));
        s1.delivery()
            .unwrap()
            .start_with("deep_link", &[("code", Some(SlotValue::Text("VIP50")))], 100)
            .0
            .expect("start via deep_link");
        assert_eq!(s1.slot("promo_code"), Ok(SlotValue::Text("VIP50")));
        let disk_bytes = s1.disk().expect("encode standalone disk");

        // Relaunch: resume without knowing the original `deep_link(code)` trigger.
        let (mut s2, _) = Session::open_standalone(&plan_bytes).expect("open standalone 2");
        s2.restore(&disk_bytes).expect("restore standalone disk");
        assert_eq!(s2.delivery().unwrap().resume(200), Ok(true));
        assert!(s2.rows().iter().any(|r| matches!(r, Row::Present { .. })));
        assert_eq!(s2.slot("promo_code"), Ok(SlotValue::Text("VIP50")));
        // Second resume while already live is a no-op returning Ok(false).
        assert_eq!(s2.delivery().unwrap().resume(250), Ok(false));
    }

    #[test]
    fn standalone_wake_and_take_rollback_clock_updates_when_server_extern_is_refused() {
        struct FixedClock;
        impl Clock for FixedClock {
            fn next_time_of_day(&self, now: Moment, _hour: u8, _minute: u8) -> Option<Moment> {
                // Returns next multiple of 10_000ms strictly after `now`.
                let next = ((now.0 / 10_000) + 1) * 10_000;
                Some(Moment(next))
            }
        }

        let source = r#"
routes nav
  home "/"

send server notify_evening()
event client started()

component Root
  state armed = false

  on started
    open

  task ping  when armed
    after(next 18:00, call_srv)

  action open
    armed = true
    nav = push(nav, path("home"))

  action call_srv
    notify_evening()

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "Home"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-wake-rollback", version: 1 };
        let (plan, _, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open_standalone(&plan_bytes).expect("open standalone");
        s.delivery().unwrap().clock(Box::new(FixedClock), 1_000).unwrap();
        s.delivery().unwrap().start("started", 1_000).unwrap();
        let wake_at = s.wake_asked().expect("wake at 10_000");
        assert_eq!(wake_at, 10_000);
        let disk_before = s.disk().expect("disk before refused wake");

        // Refused wake at clock boundary must leave disk() bytes identical.
        assert_eq!(s.delivery().unwrap().wake(wake_at), Err(Status::ServerUnavailable));
        assert_eq!(s.disk().expect("disk after refused wake"), disk_before);

        // Refused catch_up/take at clock boundary must also leave disk() bytes identical.
        let mut catch_up = s.catch_up(wake_at);
        let due = catch_up.next(&s).expect("due wake");
        assert_eq!(s.delivery().unwrap().take(due), Err(Status::ServerUnavailable));
        assert_eq!(s.disk().expect("disk after refused take"), disk_before);
    }

    #[test]
    fn standalone_restore_rejects_unloadable_or_inconsistent_checkpoint() {
        let source = r#"
routes nav
  home "/"

event client started()

component Root
  state count = 0  persist

  on started
    open

  action open
    count = 1
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "Home"
"#;
        let header = primer_compile::Header { app: "app", experience: "standalone-bad-checkpoint", version: 1 };
        let (plan, _, _) = primer_compile::compile_with_scene(&[("main.pr", source)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s1, _) = Session::open_standalone(&plan_bytes).expect("open standalone 1");
        s1.delivery().unwrap().start("started", 100).unwrap();

        // Case 1: counts say open=true, but given checkpoint is missing.
        let mut missing_given = s1.device.disk.clone();
        missing_given.given = None;
        let bad_missing = missing_given.encode(&plan).expect("encode missing given");
        let (mut s2, _) = Session::open_standalone(&plan_bytes).expect("open standalone 2");
        assert_eq!(s2.restore(&bad_missing), Err(Restore::InvalidStandaloneCheckpoint));

        // Case 2: given checkpoint fails Record::load (missing root slot).
        let mut bad_record = s1.device.disk.clone();
        bad_record.given.as_mut().unwrap().slots.clear();
        let bad_checkpoint = bad_record.encode(&plan).expect("encode bad checkpoint");
        let (mut s3, _) = Session::open_standalone(&plan_bytes).expect("open standalone 3");
        assert_eq!(s3.restore(&bad_checkpoint), Err(Restore::InvalidStandaloneCheckpoint));
    }

    #[test]
    fn standalone_adopt_refuses_newly_active_client_call() {
        let v1 = r#"
routes nav
  home "/"

event client started()

component Root
  on started
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home(label="v1")  presentation="cover"

component Home
  props
    label: string
  view
    column
      text label
"#;
        let v2_client_src = r#"
routes nav
  home "/"

source client fetch_banner(): string
event client started()

component Root
  resource banner = fetch_banner()

  on started
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home(label=banner)  presentation="cover"

component Home
  props
    label: string
  view
    column
      text label
"#;
        let h1 = primer_compile::Header { app: "app", experience: "standalone-adopt-client-call", version: 1 };
        let h2 = primer_compile::Header { app: "app", experience: "standalone-adopt-client-call", version: 2 };
        let (p1, _, _) = primer_compile::compile_with_scene(&[("main.pr", v1)], "main", &h1).expect("compile v1");
        let (p2, _, _) = primer_compile::compile_with_scene(&[("main.pr", v2_client_src)], "main", &h2).expect("compile v2");
        let b1 = primer_plan::encode_plan(p1.tables()).expect("encode v1");

        let (mut s, _) = Session::open_standalone(&b1).expect("open standalone");
        s.delivery().unwrap().start("started", 100).unwrap();
        let disk_before = s.disk().expect("disk before adopt");

        let refused = s.adopt(p2, &[]).expect_err("adopt adding undispatched client source call must refuse");
        assert!(matches!(refused, AdoptRefused::MachineRejected(_)));
        assert_eq!(s.disk().expect("disk unchanged after refused adopt"), disk_before);
    }

    #[test]
    fn host_supplied_client_resources_work_pre_start_live_and_across_resume() {
        let src = r#"
use device from "nux/app"

routes nav
  home "/"

shape User
  name: string
  tier: enum<"free", "pro">
  seats: number
  tags: string[]
  note: option<string>
  renewed_at: moment
  grace: duration

resource client user: User
resource client flag: boolean
event client started()

component Root
  state captured_name = ""
  state captured_flag = false
  state captured_online = false

  on started
    open

  action open
    captured_name = user.name
    captured_flag = flag
    captured_online = device.onLine
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home(title=user.name, active=flag, online=device.onLine)  presentation="cover"

component Home
  props
    title: string
    active: boolean
    online: boolean
  view
    column
      text title
"#;
        let header = primer_compile::Header { app: "app", experience: "host-resources", version: 1 };
        let (plan, _, _) = primer_compile::compile_with_scene(&[("main.pr", src)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open_standalone(&plan_bytes).expect("open standalone");

        // Introspection lists `device` (not host-settable), `user` (shape, host-settable),
        // and `flag` (boolean, host-settable).
        let infos: Vec<ResourceInfo<'_>> = (0..s.resource_count()).filter_map(|i| s.resource_info(i)).collect();
        let dev = infos.iter().find(|r| r.name == "device").expect("device row");
        assert!(!dev.host_settable);
        let user = infos.iter().find(|r| r.name == "user").expect("user row");
        assert_eq!(user.value_kind, ResourceValueKind::Shape);
        assert!(!user.optional);
        assert!(user.host_settable);
        let flag = infos.iter().find(|r| r.name == "flag").expect("flag row");
        assert_eq!(flag.value_kind, ResourceValueKind::Boolean);
        assert!(flag.host_settable);

        // Runtime-owned `device` and unknown resources are refused; `online` + `environment` keep working.
        assert_eq!(
            s.delivery().unwrap().set_resource_json("device", r#"{"onLine":true,"prefersReducedMotion":false,"platform":"ios"}"#, 100),
            Err(Status::ResourceDoesNotFit)
        );
        assert_eq!(s.delivery().unwrap().set_resource("missing", SlotValue::Bool(true), 100), Err(Status::UnknownResource));
        assert_eq!(s.delivery().unwrap().set_resource("flag", SlotValue::Text("bad"), 100), Err(Status::ResourceDoesNotFit));
        assert_eq!(
            s.delivery().unwrap().set_resource_json("user", r#"{"name":"A","tier":"pro","seats":1,"tags":[],"renewed_at":1000,"grace":500,"extra":true}"#, 100),
            Err(Status::ResourceDoesNotFit),
            "unknown field in JSON must be rejected"
        );
        assert_eq!(
            s.delivery().unwrap().set_resource_json("user", r#"{"name":"A","name":"B","tier":"pro","seats":1,"tags":[],"renewed_at":1000,"grace":500}"#, 100),
            Err(Status::ResourceDoesNotFit),
            "duplicate key in JSON must be rejected"
        );
        assert_eq!(
            s.delivery().unwrap().set_resource_json("user", r#"{"name":"A","tier":"bogus","seats":1,"tags":[],"renewed_at":1000,"grace":500}"#, 100),
            Err(Status::ResourceDoesNotFit),
            "invalid enum case in JSON must be rejected"
        );

        // Valid pre-start host resources + `online` + `environment`.
        s.delivery().unwrap().online(true, 100).unwrap();
        s.delivery().unwrap().set_resource("flag", SlotValue::Bool(true), 100).unwrap();
        s.delivery()
            .unwrap()
            .set_resource_json(
                "user",
                r#"{"name":"Ada","tier":"pro","seats":3,"tags":["vip"],"renewed_at":"2026-12-16T00:00:00.000Z","grace":60000}"#,
                100,
            )
            .unwrap();

        s.delivery().unwrap().start("started", 200).unwrap();
        assert_eq!(s.slot("captured_name"), Ok(SlotValue::Text("Ada")));
        assert_eq!(s.slot("captured_flag"), Ok(SlotValue::Bool(true)));
        assert_eq!(s.slot("captured_online"), Ok(SlotValue::Bool(true)));

        // Live reactive update mid-session updates the open record's knowledge & scene writes.
        s.delivery()
            .unwrap()
            .set_resource_json(
                "user",
                r#"{"name":"Grace","tier":"free","seats":1,"tags":[],"note":"upgraded","renewed_at":1700000000000,"grace":30000}"#,
                300,
            )
            .unwrap();
        let disk = s.disk().expect("disk");

        // Relaunch: setting a new host resource value BEFORE restore + resume updates the resumed record!
        let (mut s2, _) = Session::open_standalone(&plan_bytes).expect("open standalone 2");
        s2.delivery().unwrap().set_resource("flag", SlotValue::Bool(false), 400).unwrap();
        s2.restore(&disk).expect("restore");
        assert!(s2.delivery().unwrap().resume(500).expect("resume"));
        let flag_idx = (0..s2.resource_count())
            .find(|&i| s2.resource_info(i).is_some_and(|r| r.name == "flag"))
            .expect("flag index");
        assert_eq!(
            s2.device.alive.copy.as_ref().unwrap().known().resources[flag_idx].state,
            ResourceState::Ready(Value::Bool(false))
        );
    }

    #[test]
    fn host_supplied_map_resource_json_decodes_in_utf16_map_key_order() {
        let src = r#"
routes nav
  home "/"

resource client scores: map(enum<"zeta", "alpha">, number)
event client started()

component Root
  state alpha_score = 0
  state zeta_score = 0

  on started
    open

  action open
    alpha_score = scores["alpha"]
    zeta_score = scores["zeta"]
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "ok"
"#;
        let header = primer_compile::Header { app: "app", experience: "host-map-resource", version: 1 };
        let (plan, _, _) = primer_compile::compile_with_scene(&[("main.pr", src)], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open_standalone(&plan_bytes).expect("open standalone");
        let scores_info = s.resource_info(0).expect("scores info");
        assert_eq!(scores_info.name, "scores");
        assert_eq!(scores_info.value_kind, ResourceValueKind::Shape);
        assert!(scores_info.host_settable);

        // Reject missing required key and unknown key.
        assert_eq!(
            s.delivery().unwrap().set_resource_json("scores", r#"{"alpha":10}"#, 100),
            Err(Status::ResourceDoesNotFit)
        );
        assert_eq!(
            s.delivery().unwrap().set_resource_json("scores", r#"{"alpha":10,"zeta":20,"beta":30}"#, 100),
            Err(Status::ResourceDoesNotFit)
        );

        // Supply in reverse order; must land in UTF-16 key order (`alpha`, `zeta`).
        s.delivery()
            .unwrap()
            .set_resource_json("scores", r#"{"zeta":99,"alpha":42}"#, 100)
            .unwrap();
        s.delivery().unwrap().start("started", 200).unwrap();
        assert_eq!(s.slot("alpha_score"), Ok(SlotValue::Number(42.0)));
        assert_eq!(s.slot("zeta_score"), Ok(SlotValue::Number(99.0)));
    }

    #[test]
    fn host_resources_enforce_admitted_inside_some_known_budget_and_clear_stale_on_restore() {
        // 1. A 65,535-byte string exceeds `admitted_inside_some` (65,535 + 1 text + 1 some > 65,536)
        //    and must be rejected upfront instead of faulting on read.
        // 2. Combining 17 large resources that exceed `MAX_KNOWN_SIZE` must be rejected
        //    atomically before mutating world/device knowledge.
        // 3. Restoring disk on a fresh launch without calling `set_resource` clears stale
        //    host resources back to `Loading` so old launch values cannot leak.
        let mut src = String::from("routes nav\n  home \"/\"\n\n");
        for i in 0..17 {
            src.push_str(&format!("resource client r{i}: string\n"));
        }
        src.push_str("shape Wide\n");
        for i in 0..40 {
            src.push_str(&format!("  f{i}: option<string>\n"));
        }
        src.push_str("resource client wide: Wide[]\n");
        src.push_str("event client started()\n\ncomponent Root\n  state first = \"\"\n  derive has_wide = first(wide)\n");
        for i in 0..17 {
            src.push_str(&format!("  derive d{i} = r{i} != \"\"\n"));
        }
        src.push_str("  on started\n    open\n  action open\n    first = r0\n    nav = push(nav, path(\"home\"))\n");
        src.push_str(
            r#"  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column
      text "ok"
"#,
        );
        let header = primer_compile::Header { app: "app", experience: "host-resource-limits", version: 1 };
        let (plan, _, _) = primer_compile::compile_with_scene(&[("main.pr", src.as_str())], "main", &header).expect("compile");
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode");

        let (mut s, _) = Session::open_standalone(&plan_bytes).expect("open standalone");

        // `MAX_VALUE_SIZE` (65,536): a 65,535-byte string has size 65,536 -> fails `admitted_inside_some`!
        let too_big = "a".repeat(primer_plan::limits::MAX_VALUE_SIZE as usize - 1);
        assert_eq!(
            s.delivery().unwrap().set_resource("r0", SlotValue::Text(&too_big), 100),
            Err(Status::ResourceDoesNotFit)
        );
        // Widening bomb: 2,000 empty objects × 41 units > MAX_VALUE_SIZE -> rejected during JSON conversion!
        let mut bomb = String::from("[");
        for i in 0..2_000 {
            if i > 0 {
                bomb.push(',');
            }
            bomb.push_str("{}");
        }
        bomb.push(']');
        assert_eq!(
            s.delivery().unwrap().set_resource_json("wide", &bomb, 100),
            Err(Status::ResourceDoesNotFit)
        );

        let max_ok = "a".repeat(primer_plan::limits::MAX_VALUE_SIZE as usize - 2);
        s.delivery().unwrap().set_resource("r0", SlotValue::Text(&max_ok), 100).unwrap();

        // Fill r0..r16 with 63,000-byte strings until MAX_KNOWN_SIZE (1 MiB) is exceeded.
        let chunk = "b".repeat(63_000);
        let mut overflowed = false;
        for i in 0..17 {
            let name = format!("r{i}");
            match s.delivery().unwrap().set_resource(&name, SlotValue::Text(&chunk), 100) {
                Ok(()) => {}
                Err(Status::ResourceDoesNotFit) => {
                    overflowed = true;
                    break;
                }
                Err(other) => panic!("unexpected error on {name}: {other:?}"),
            }
        }
        assert!(overflowed, "aggregate resources exceeding MAX_KNOWN_SIZE must return ResourceDoesNotFit");

        // Starting must still succeed cleanly and read `r0` without faulting.
        s.delivery().unwrap().start("started", 200).unwrap();
        assert_eq!(s.slot("first"), Ok(SlotValue::Text(&chunk)));

        // Restoring disk on a fresh cloud session without setting `r0` must clear stale `r0` to `Loading`.
        let (mut cloud1, _) = Session::open(&plan_bytes).expect("open cloud 1");
        cloud1.delivery().unwrap().set_resource("r0", SlotValue::Text("stale-secret"), 100).unwrap();
        let cloud_disk = cloud1.disk().expect("cloud disk");

        let (mut cloud2, _) = Session::open(&plan_bytes).expect("open cloud 2");
        cloud2.restore(&cloud_disk).expect("restore cloud 2");
        let r0_idx = (0..cloud2.resource_count())
            .find(|&i| cloud2.resource_info(i).is_some_and(|r| r.name == "r0"))
            .expect("r0 index");
        assert_eq!(
            cloud2.device.known().resources[r0_idx].state,
            ResourceState::Loading,
            "restore must clear stale host resources from the previous launch"
        );
    }

    /// UNIV-8705: Empty-surface `presentation="move"` with a `transferable`
    /// component defers `BeginFlights` until `row_begun` lands `EventKind::Carried`,
    /// emits a 2-copy forward flight (hidden placeholder `fade=(0,0)` + living
    /// carried `Layout` copy `fade=(1,1)`), and emits a 1-copy backward flight
    /// (`element == from == to == carried_id`) when the leaving row vacates its slot.
    #[test]
    fn empty_surface_univ_8705_carried_move_emits_deferred_flights_forward_and_back() {
        let (plan_bytes, names, _) = univ_8368_fixture();
        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        s.delivery().unwrap().start("started", 100).unwrap();
        let plans = s.presented(0).unwrap().presentation;
        s.round(plans, true, &[], &mut |_| true).unwrap();

        let plans_comp = s.plan.tables().stack_routes[0].component;
        let carry_comp = s.plan.tables().stack_routes[3].component;
        let carry_btn = univ_8368_created_id(&s, &names, plans, plans_comp, "carry_btn");

        // Forward push: Home (Plans) -> CarryMove.
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(carry_btn), &[], 1_000).unwrap();
        let carry = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(carry, Phase::Entering), Ok(true));
        assert!(
            s.surface_fades
                .get(&carry.instance)
                .and_then(|f| f.move_spec.as_ref())
                .is_some_and(|spec| spec.waiting_for_carry),
            "carried move must wait for row_begun before launching BeginFlights"
        );

        // Round 1 (mount round before row_begun): mounts CarryMove at opacity 0 with ZERO active copies yet.
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert!(
            s.surface_fades
                .get(&carry.instance)
                .and_then(|f| f.move_spec.as_ref())
                .is_some_and(|spec| spec.waiting_for_carry && spec.active_copies.is_empty()),
            "mount round before row_begun must not start flights"
        );
        assert_eq!(s.half(carry), Ok(None));

        // row_begun delivers EventKind::Carried and arms BeginFlights for Round 2!
        s.delivery().unwrap().row_begun(carry, 1_020).unwrap();
        let mut forward_ops = Vec::new();
        s.round(plans, true, &[], &mut |op| {
            forward_ops.push(op.clone());
            true
        })
        .unwrap();
        let fwd_copies = s
            .surface_fades
            .get(&carry.instance)
            .and_then(|f| f.move_spec.as_ref())
            .expect("forward move_spec")
            .active_copies
            .clone();
        assert_eq!(fwd_copies.len(), 2, "forward carried flight must emit hidden placeholder + living copy: {fwd_copies:?}");
        assert_eq!(fwd_copies[0].fade, (0.0, 0.0), "departing placeholder must stay hidden");
        assert_eq!(fwd_copies[0].size_mode, FlightSizeMode::Scale);
        assert_eq!(fwd_copies[1].fade, (1.0, 1.0), "living carried instance must fly at full opacity");
        assert_eq!(fwd_copies[1].size_mode, FlightSizeMode::Layout);
        assert_eq!(fwd_copies[1].from_id, fwd_copies[0].element_id);
        assert_eq!(fwd_copies[1].to_id, fwd_copies[1].element_id);
        let carried_el = fwd_copies[1].element_id;

        // Finish forward flight -> Half::Entered + Phase::Idle.
        let length_ms = match s.row_step(carry) {
            Ok(RowStep::Move { length_ms, .. }) => length_ms,
            other => panic!("expected RowStep::Move, got {other:?}"),
        };
        s.set_now(1_020 + i64::from(length_ms));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(carry), Ok(Some(Half::Entered)));
        assert_eq!(s.write_phase(carry, Phase::Idle), Ok(true));
        s.round(plans, true, &[], &mut |_| true).unwrap();

        // Pop CarryMove back: write_phase(Exiting) + row_begun -> 1-copy back flight with from == to == carried_el!
        let back_btn = univ_8368_created_id(&s, &names, carry, carry_comp, "back_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(back_btn), &[], 2_000).unwrap();
        assert_eq!(s.write_phase(carry, Phase::Exiting), Ok(true));
        s.delivery().unwrap().row_begun(carry, 2_000).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();
        let back_copies = s
            .surface_fades
            .get(&carry.instance)
            .and_then(|f| f.move_spec.as_ref())
            .expect("backward move_spec")
            .active_copies
            .clone();
        assert_eq!(back_copies.len(), 1, "backward carried flight from vacated leaving row must emit 1 copy: {back_copies:?}");
        assert_eq!(back_copies[0].element_id, carried_el);
        assert_eq!(back_copies[0].from_id, carried_el);
        assert_eq!(back_copies[0].to_id, carried_el);
        assert_eq!(back_copies[0].size_mode, FlightSizeMode::Layout);
        assert_eq!(back_copies[0].fade, (1.0, 1.0));

        // Finish backward flight -> Half::Exited + left().
        s.set_now(2_000 + i64::from(length_ms));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(carry), Ok(Some(Half::Exited)));
        s.left(carry).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();

        // Mid-flight forward interruption: push CarryMove #2, advance halfway, pop before landing.
        let carry_btn2 = univ_8368_created_id(&s, &names, plans, plans_comp, "carry_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(carry_btn2), &[], 3_000).unwrap();
        let carry2 = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(carry2, Phase::Entering), Ok(true));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        s.delivery().unwrap().row_begun(carry2, 3_000).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();
        let carried_el2 = s
            .surface_fades
            .get(&carry2.instance)
            .and_then(|f| f.move_spec.as_ref())
            .expect("fwd2 move_spec")
            .active_copies[1]
            .element_id;
        let mid_now = 3_000 + i64::from(length_ms / 2);
        s.set_now(mid_now);
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(carry2), Ok(None));

        let back_btn2 = univ_8368_created_id(&s, &names, carry2, carry_comp, "back_btn");
        s.delivery().unwrap().scene_press(plans, PressTarget::Created(back_btn2), &[], mid_now).unwrap();
        assert_eq!(s.write_phase(carry2, Phase::Exiting), Ok(true));
        s.delivery().unwrap().row_begun(carry2, mid_now).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();
        let rev_spec = s
            .surface_fades
            .get(&carry2.instance)
            .and_then(|f| f.move_spec.as_ref())
            .expect("interrupted back move_spec");
        assert!(rev_spec.from_root_opacity_pinned, "mid-flight reversal must seed from interrupted flight state");
        assert_eq!(rev_spec.active_copies.len(), 1);
        assert_eq!(rev_spec.active_copies[0].element_id, carried_el2);
        assert_eq!(rev_spec.active_copies[0].from_id, carried_el2);
        assert_eq!(rev_spec.active_copies[0].to_id, carried_el2);

        s.set_now(mid_now + i64::from(length_ms));
        s.round(plans, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(carry2), Ok(Some(Half::Exited)));
        s.left(carry2).unwrap();
        s.round(plans, true, &[], &mut |_| true).unwrap();
    }

    #[test]
    fn open_standalone_app_admits_deep_app_plan_while_open_standalone_refuses() {
        use primer_compile::{CheckOptions, Header, check_with_options, emit};
        use primer_plan::encode_plan;

        let mut src = String::from(
            "routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      L0\n\n",
        );
        for i in 0..9 {
            src.push_str(&format!("component L{i}\n  view\n    column\n      L{}\n\n", i + 1));
        }
        src.push_str("component L9\n  view\n    text \"Deep\"\n");
        let checked = check_with_options(
            &[("main.pr", &src)],
            CheckOptions { app_profile: true, ..CheckOptions::default() },
            "main",
        )
        .expect("deep app compiles");
        let plan = emit(&checked, &Header { app: "app", experience: "deep-session", version: 1 })
            .expect("deep app emits");
        let bytes = encode_plan(plan.tables()).expect("encodes PRMP");

        assert!(
            Session::open_standalone(&bytes).is_err(),
            "Session::open_standalone must retain experience MAX_VIEW_DEPTH limit"
        );
        let (session, _) = Session::open_standalone_app(&bytes)
            .expect("Session::open_standalone_app must admit deep app plan");
        assert!(session.is_standalone());
    }

    #[test]
    fn phase1_dynamic_shared_element_in_for_custom_spring_overshoot_and_fade_presentationend() {
        const SRC: &str = r##"routes nav
  list "/"
  detail "/detail"
  faded "/faded"

event client started()

shape Card
  id: string
  label: string

keyframes slide_in
  0% translate="0 40"
  100% translate="0 0"

component App
  state picked = "b"
  state custom_landed = 0
  state fade_landed = 0

  on started
    open_list

  action open_list
    nav = push(nav, path("list"))

  action open_detail
    nav = push(nav, path("detail"))

  action open_faded
    nav = push(nav, path("faded"))

  action go_back
    nav = back(nav)

  action on_custom_end
    custom_landed = custom_landed + 1

  action on_fade_end
    fade_landed = fade_landed + 1

  view
    for e in stack(nav) key=e.id
      if e.name == "list"
        List(go_detail=open_detail, go_fade=open_faded) presentation="cover"
      if e.name == "detail"
        Detail(item_id=picked, go_back=go_back) presentation="custom" presentation-timing="300ms -primer-spring(0.55) / 180ms linear" presentationend=on_custom_end
      if e.name == "faded"
        Faded(go_back=go_back) presentation="fade" presentation-timing="150ms linear" presentationend=on_fade_end

component List
  props
    go_detail: action
    go_fade: action
  state cards: Card[] = [Card(id="a", label="A"), Card(id="b", label="B"), Card(id="c", label="C")]
  view
    column width=390 height=844
      for card in cards key=card.id
        box shared-element=`card-${card.id}` width=100 height=60 background-color="#2255dd"
          text card.label
      button id="go_detail" press=go_detail
        text "Detail"
      button id="go_fade" press=go_fade
        text "Fade"

component Detail
  props
    item_id: string
    go_back: action
  view
    column width=390 height=844
      box shared-element=`card-${item_id}` width=300 height=180 background-color="#2255dd"
      box width=120 height=40 animation="slide_in" animation-timeline="-primer-presentation"
      button id="back" press=go_back
        text "Back"

component Faded
  props
    go_back: action
  view
    column width=390 height=844
      text "Faded"
      button id="back" press=go_back
        text "Back"
"##;
        let files = [("main.pr", SRC)];
        let (plan, names, _scene) = primer_compile::compile_with_scene(
            &files,
            "main",
            &primer_compile::Header { app: "app", experience: "phase1-rt", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");
        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        s.delivery().unwrap().start("started", 100).unwrap();
        let list = s.presented(0).unwrap().presentation;
        s.round(list, true, &[], &mut |_| true).unwrap();

        let list_comp = s.plan.tables().stack_routes[0].component;
        let detail_comp = s.plan.tables().stack_routes[1].component;
        let go_detail = univ_8368_created_id(&s, &names, list, list_comp, "go_detail");

        // 1. Push Detail: dynamic `card-b` pairs from `for` loop, reports 300ms enter / 180ms exit,
        //    drives unclamped spring overshoot (> 1.0) on PROP_PRESENTATION_PROGRESS (62050) and flight progress,
        //    and fires `presentationend=on_custom_end` on landing.
        s.delivery().unwrap().scene_press(list, PressTarget::Created(go_detail), &[], 1_000).unwrap();
        let detail = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(detail, Phase::Entering), Ok(true));
        assert!(
            matches!(s.row_step(detail), Ok(RowStep::Move { length_ms: 300, .. })),
            "expected 300ms dynamic for-loop Move, got {:?}",
            s.row_step(detail)
        );
        let mut saw_pres_overshoot = false;
        let mut saw_flight_overshoot = false;
        for dt in [0i64, 60, 120, 160, 200, 240, 300] {
            s.set_now(1_000 + dt);
            let mut ops = Vec::new();
            s.round(list, true, &[], &mut |op| {
                ops.push(op.clone());
                true
            })
            .unwrap();
            for op in &ops {
                if let Operation::SetCreated { property, value: primer_plan::property::Written::Number(v), .. } = op {
                    if *property == nux_scene_driver::PROP_PRESENTATION_PROGRESS && *v > 1.0 {
                        saw_pres_overshoot = true;
                    }
                    if *property == 62033 && *v > 1.0 {
                        saw_flight_overshoot = true;
                    }
                }
            }
        }
        assert!(saw_pres_overshoot, "spring presentation-timing must emit > 1.0 overshoot on PROP_PRESENTATION_PROGRESS");
        assert!(saw_flight_overshoot, "spring presentation-timing must emit > 1.0 overshoot on LiveFlight progress");
        assert_eq!(s.half(detail), Ok(Some(Half::Entered)));
        assert_eq!(s.write_phase(detail, Phase::Idle), Ok(true));
        s.round(list, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.slot("custom_landed"), Ok(SlotValue::Number(1.0)), "custom presentationend fires once");

        // Exit uses asymmetric 180ms timing!
        let back_btn = univ_8368_created_id(&s, &names, detail, detail_comp, "back");
        s.delivery().unwrap().scene_press(list, PressTarget::Created(back_btn), &[], 2_000).unwrap();
        assert_eq!(s.write_phase(detail, Phase::Exiting), Ok(true));
        assert!(
            matches!(s.row_step(detail), Ok(RowStep::Move { length_ms: 180, .. })),
            "expected asymmetric 180ms exit Move, got {:?}",
            s.row_step(detail)
        );
        s.set_now(2_180);
        s.round(list, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(detail), Ok(Some(Half::Exited)));
        s.left(detail).unwrap();
        s.round(list, true, &[], &mut |_| true).unwrap();

        // 2. Push Faded: `presentation="fade"` with `presentation-timing="150ms linear"` and `presentationend=on_fade_end`.
        let go_fade = univ_8368_created_id(&s, &names, list, list_comp, "go_fade");
        s.delivery().unwrap().scene_press(list, PressTarget::Created(go_fade), &[], 3_000).unwrap();
        let faded = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(faded, Phase::Entering), Ok(true));
        assert_eq!(
            s.row_step(faded),
            Ok(RowStep::Fade(PresentationDurations { entering_ms: 150, exiting_ms: 150 }))
        );
        s.round(list, true, &[], &mut |_| true).unwrap();
        s.set_now(3_150);
        s.round(list, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.half(faded), Ok(Some(Half::Entered)));
        assert_eq!(s.write_phase(faded, Phase::Idle), Ok(true));
        s.round(list, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.slot("fade_landed"), Ok(SlotValue::Number(1.0)), "fade presentationend fires once on landing");
    }

    #[test]
    fn phase2_wake_beneath_interactive_back_cancel_recatch_and_commit_with_for_shared_element_and_carry() {
        const SRC: &str = r##"routes nav
  list "/"
  detail "/detail"

event client started()

shape Card
  id: string
  label: string

keyframes slide_in
  0% translate="0 40"
  100% translate="0 0"

component App
  state picked = "b"
  state back_commits = 0

  on started
    open_list

  action open_list
    nav = push(nav, path("list"))

  action open_detail
    nav = push(nav, path("detail"))

  action go_back
    back_commits = back_commits + 1
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "list"
        List(go_detail=open_detail) presentation="cover"
      if e.name == "detail"
        Detail(item_id=picked, go_back=go_back) presentation="custom" presentation-timing="300ms -primer-spring(0.45)" swipe="back_btn"

component Badge transferable
  props
    title: string
  state taps = 0
  view
    box width=80 height=40 background-color="#33aa55"
      text title

component List
  props
    go_detail: action
  state cards: Card[] = [Card(id="a", label="A"), Card(id="b", label="B")]
  view
    column width=390 height=844
      for card in cards key=card.id
        box shared-element=`card-${card.id}` width=120 height=60 background-color="#2255dd"
          text card.label
      Badge(title="Live") shared-element="live-badge"
      button id="go_detail" press=go_detail
        text "Detail"

component Detail
  props
    item_id: string
    go_back: action
  view
    column width=390 height=844
      box shared-element=`card-${item_id}` width=320 height=200 background-color="#2255dd"
      Badge(title="Live") shared-element="live-badge"
      box width=120 height=40 animation="slide_in" animation-timeline="-primer-presentation"
      button id="back_btn" press=go_back
        text "Back"
"##;
        let files = [("main.pr", SRC)];
        let (plan, names, _scene) = primer_compile::compile_with_scene(
            &files,
            "main",
            &primer_compile::Header { app: "app", experience: "phase2-back", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");
        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        s.delivery().unwrap().start("started", 100).unwrap();
        let list = s.presented(0).unwrap().presentation;
        s.round(list, true, &[], &mut |_| true).unwrap();

        let list_comp = s.plan.tables().stack_routes[0].component;
        let go_detail = univ_8368_created_id(&s, &names, list, list_comp, "go_detail");
        s.delivery().unwrap().scene_press(list, PressTarget::Created(go_detail), &[], 1_000).unwrap();
        let detail = s.presented(1).unwrap().presentation;

        // Finish entering transition so Detail rests on top with transferable Badge carried in.
        assert_eq!(s.write_phase(detail, Phase::Entering), Ok(true));
        let mut mount_ops = Vec::new();
        s.round(list, true, &[], &mut |op| {
            mount_ops.push(op.clone());
            true
        })
        .unwrap();
        s.delivery().unwrap().row_begun(detail, 1_000).unwrap();
        s.set_now(1_400);
        s.round(list, true, &[], &mut |op| {
            mount_ops.push(op.clone());
            true
        })
        .unwrap();
        assert_eq!(s.write_phase(detail, Phase::Idle), Ok(true));
        s.round(list, true, &[], &mut |op| {
            mount_ops.push(op.clone());
            true
        })
        .unwrap();
        // Verify PROP_TRANSITION_DRAG_MODE (62051) was emitted as ContentLeft (1).
        assert!(
            mount_ops.iter().any(|op| matches!(
                op,
                Operation::SetCreated {
                    property: nux_scene_driver::PROP_TRANSITION_DRAG_MODE,
                    value: primer_plan::property::Written::Unsigned(1),
                    ..
                }
            )),
            "expected PROP_TRANSITION_DRAG_MODE=1 (ContentLeft) on top custom swipe route"
        );

        // 1. Cancel path: Wake-Beneath interactive back leaves Record untouched.
        assert_eq!(s.presentation_begin_interactive(detail, Gesture::Back), Ok(true));
        assert_eq!(s.interactive_back_active(), Some(detail));
        let mut begin_ops = Vec::new();
        s.set_now(2_000);
        s.round(list, true, &[], &mut |op| {
            begin_ops.push(op.clone());
            true
        })
        .unwrap();
        assert!(
            begin_ops.iter().any(|op| matches!(op, Operation::Commands { .. })),
            "interactive back must emit BeginFlights commands for dynamic shared-element + carried transferable"
        );
        assert!(
            !s.interactive_back.as_ref().unwrap().active_copies.is_empty(),
            "interactive back must populate active flight copies"
        );
        // Scrub to 0.4: zero Record mutation, back_commits still 0, stack still [list, detail].
        s.presentation_scrub(detail, 0.4).unwrap();
        s.set_now(2_050);
        s.round(list, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.slot("back_commits"), Ok(SlotValue::Number(0.0)));
        assert_eq!(s.stack().len(), 2);

        // Release cancel (commit=false) with positive velocity toward 1.0.
        s.presentation_release(detail, false, 2.5).unwrap();
        s.set_now(4_000);
        let mut cancel_ops = Vec::new();
        s.round(list, true, &[], &mut |op| {
            cancel_ops.push(op.clone());
            true
        })
        .unwrap();
        assert_eq!(s.interactive_back_active(), None);
        assert_eq!(s.slot("back_commits"), Ok(SlotValue::Number(0.0)));
        assert_eq!(s.stack().len(), 2, "cancelled interactive back must leave stack untouched");
        assert!(
            cancel_ops.iter().any(|op| matches!(op, Operation::Commands { .. })),
            "cancelled interactive back must emit EndFlights commands"
        );

        // 2. Mid-settle re-catch & reverse into high-velocity commit.
        assert_eq!(s.presentation_begin_interactive(detail, Gesture::Back), Ok(true));
        s.set_now(5_000);
        s.round(list, true, &[], &mut |_| true).unwrap();
        s.presentation_scrub(detail, 0.5).unwrap();
        s.set_now(5_020);
        s.round(list, true, &[], &mut |_| true).unwrap();
        // Start settling back toward cancel (1.0)...
        s.presentation_release(detail, false, 1.5).unwrap();
        s.set_now(5_060);
        s.round(list, true, &[], &mut |_| true).unwrap();
        assert_eq!(s.interactive_back_active(), Some(detail), "still mid-settle at +40ms");
        // ...re-grab mid-settle and reverse to commit with strong negative velocity!
        assert_eq!(s.presentation_begin_interactive(detail, Gesture::Back), Ok(true));
        s.presentation_scrub(detail, 0.35).unwrap();
        s.set_now(5_080);
        s.round(list, true, &[], &mut |_| true).unwrap();
        s.presentation_release(detail, true, -6.0).unwrap();

        let mut saw_overshoot_pres = false;
        let mut saw_overshoot_flight = false;
        for dt in [20i64, 50, 90, 140, 200, 350, 2000] {
            s.set_now(5_080 + dt);
            let mut ops = Vec::new();
            s.round(list, true, &[], &mut |op| {
                ops.push(op.clone());
                true
            })
            .unwrap();
            for op in &ops {
                if let Operation::SetCreated { property, value: primer_plan::property::Written::Number(v), .. } = op {
                    if *property == nux_scene_driver::PROP_PRESENTATION_PROGRESS && *v < 0.0 {
                        saw_overshoot_pres = true;
                    }
                    if *property == 62033 && *v > 1.0 {
                        saw_overshoot_flight = true;
                    }
                }
            }
        }
        assert!(saw_overshoot_pres, "high-velocity spring settle toward 0.0 must overshoot < 0.0 on PROP_PRESENTATION_PROGRESS");
        assert!(saw_overshoot_flight, "high-velocity spring settle must overshoot > 1.0 on LiveFlight progress");
        assert_eq!(s.interactive_back_active(), None);
        assert_eq!(s.slot("back_commits"), Ok(SlotValue::Number(1.0)), "commit must fire swipe action exactly once");
        assert_eq!(s.stack().len(), 1, "committed interactive back must pop Detail");
        assert!(s.leaving.is_empty(), "already_settled interactive commit must drop Detail immediately with no second exit animation");
        assert!(s.surface_fades.is_empty(), "already_settled interactive commit must not start a replay SurfaceFade");
    }

    #[test]
    fn phase2_presses_only_confirm_external_queue_background_adopt_and_peer_mirroring() {
        const SRC: &str = r##"routes nav
  home "/"
  confirm "/confirm"
  detail "/detail"

event client started()

component App
  state confirm_prompts = 0
  state detail_pops = 0
  state wakes = 0

  on started
    open_home

  action open_home
    nav = push(nav, path("home"))

  action open_confirm
    nav = push(nav, path("confirm"))

  action open_detail
    nav = push(nav, path("detail"))

  action ask_confirm
    confirm_prompts = confirm_prompts + 1

  action pop_detail
    detail_pops = detail_pops + 1
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go_confirm=open_confirm, go_detail=open_detail) presentation="cover"
      if e.name == "confirm"
        ConfirmPage(on_back=ask_confirm) presentation="custom" swipe="back_btn"
      if e.name == "detail"
        DetailPage(on_back=pop_detail) presentation="fade" swipe="back_btn"

component Home
  props
    go_confirm: action
    go_detail: action
  view
    column width=390 height=844
      button id="go_confirm" press=go_confirm
        text "Confirm"
      button id="go_detail" press=go_detail
        text "Detail"

component ConfirmPage
  props
    on_back: action
  view
    column width=390 height=844
      button id="back_btn" press=on_back
        text "Back"

component DetailPage
  props
    on_back: action
  view
    column width=390 height=844
      button id="back_btn" press=on_back
        text "Back"
"##;
        let files = [("main.pr", SRC)];
        let (plan, names, _scene) = primer_compile::compile_with_scene(
            &files,
            "main",
            &primer_compile::Header { app: "app", experience: "phase2-edge", version: 1 },
        )
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let plan_bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");
        let (mut s, _) = Session::open(&plan_bytes).expect("open");
        s.delivery().unwrap().start("started", 100).unwrap();
        let home = s.presented(0).unwrap().presentation;
        s.round(home, true, &[], &mut |_| true).unwrap();

        // Attach a Duo peer display to verify peer mirroring during InteractiveBack.
        let peer_id = s
            .attach_peer_display(crate::peer::PeerDisplayConfig::new(Place::default()))
            .expect("attach peer");
        s.peer_round(peer_id, home, true, &[], &mut |_| true).unwrap();

        let home_comp = s.plan.tables().stack_routes[0].component;
        // 1. Presses-only (`ask_confirm` does NOT pop ConfirmPage): must NOT wake under or launch flights.
        let go_confirm = univ_8368_created_id(&s, &names, home, home_comp, "go_confirm");
        s.delivery().unwrap().scene_press(home, PressTarget::Created(go_confirm), &[], 500).unwrap();
        let confirm = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(confirm, Phase::Idle), Ok(false));
        s.round(home, true, &[], &mut |_| true).unwrap();

        assert_eq!(s.presentation_begin_interactive(confirm, Gesture::Back), Ok(true));
        assert!(s.interactive_back.as_ref().unwrap().presses_only);
        // Cancel does nothing.
        s.presentation_release(confirm, false, 0.0).unwrap();
        assert_eq!(s.slot("confirm_prompts"), Ok(SlotValue::Number(0.0)));
        // Commit fires ask_confirm once without popping ConfirmPage.
        assert_eq!(s.presentation_begin_interactive(confirm, Gesture::Back), Ok(true));
        s.presentation_release(confirm, true, -2.0).unwrap();
        assert_eq!(s.slot("confirm_prompts"), Ok(SlotValue::Number(1.0)));
        assert_eq!(s.stack().len(), 2);

        // 2. Push DetailPage (`fade` + `swipe="back_btn"`), verify peer mirroring, FIFO external event queue,
        //    backgrounding (`presence(false)`), and `adopt` mid-scrub!
        let go_detail = univ_8368_created_id(&s, &names, home, home_comp, "go_detail");
        s.delivery().unwrap().closed(confirm.instance, 600).unwrap();
        s.left(confirm).unwrap();
        s.round(home, true, &[], &mut |_| true).unwrap();
        s.delivery().unwrap().scene_press(home, PressTarget::Created(go_detail), &[], 700).unwrap();
        let detail = s.presented(1).unwrap().presentation;
        assert_eq!(s.write_phase(detail, Phase::Idle), Ok(false));
        s.round(home, true, &[], &mut |_| true).unwrap();
        s.peer_round(peer_id, home, true, &[], &mut |_| true).unwrap();

        // Begin interactive back on DetailPage -> queue an external press behind the fence!
        assert_eq!(s.presentation_begin_interactive(detail, Gesture::Back), Ok(true));
        s.presentation_scrub(detail, 0.5).unwrap();
        s.set_now(800);
        s.round(home, true, &[], &mut |_| true).unwrap();
        let mut peer_ops = Vec::new();
        s.peer_round(peer_id, home, true, &[], &mut |op| {
            peer_ops.push(op.clone());
            true
        })
        .unwrap();
        assert!(
            peer_ops.iter().any(|op| matches!(
                op,
                Operation::SetCreated {
                    property: nux_scene_driver::PROP_PRESENTATION_PROGRESS,
                    value: primer_plan::property::Written::Number(v),
                    ..
                } if (*v - 0.5).abs() < 1e-3
            )),
            "Duo peer must mirror InteractiveBack scrubbed PROP_PRESENTATION_PROGRESS"
        );

        // Deliver an external event while fenced: must be queued, NOT mutate Record yet!
        s.delivery().unwrap().scene_press(home, PressTarget::Created(go_confirm), &[], 850).unwrap();
        assert_eq!(s.stack().len(), 2, "external delivery must queue behind active InteractiveBack");

        // App backgrounding (`presence(false)`) mid-scrub force-cancels InteractiveBack and flushes the queued event!
        s.delivery().unwrap().presence(false, 900).unwrap();
        assert_eq!(s.interactive_back_active(), None, "presence(false) must force-settle active InteractiveBack");
        s.round(home, true, &[], &mut |_| true).unwrap();
        // Verify adopt mid-scrub cleanly cancels InteractiveBack and succeeds without IncompatibleSurface!
        s.delivery().unwrap().presence(true, 1_000).unwrap();
        let top = s.presented(s.stack().len() - 1).unwrap().presentation;
        assert_eq!(s.presentation_begin_interactive(top, Gesture::Back), Ok(true));
        s.presentation_scrub(top, 0.6).unwrap();
        s.set_now(1_050);
        s.round(home, true, &[], &mut |_| true).unwrap();
        let (plan2, _, _) = primer_compile::compile_with_scene(
            &files,
            "main",
            &primer_compile::Header { app: "app", experience: "phase2-edge", version: 2 },
        )
        .unwrap();
        s.adopt(plan2, &[]).expect("adopt mid-scrub must cleanly force-cancel InteractiveBack and succeed");
        assert_eq!(s.interactive_back_active(), None);
    }

    #[test]
    fn start_entry_server_reads_ready_covers_multi_read_holdout_server_place_malformed_and_adopt() {
        use nux_conversation::Answer;
        use nux_machine::{Held as MachineHeld, HeldAnswer};
        use primer_plan::{Builder, Place, Provides, ReadId, Value, encode_plan};

        let encode_held = |answers: Vec<HeldAnswer>| -> Vec<u8> {
            conversation::encode_answer(&Answer {
                current: true,
                heard: None,
                elsewhere: false,
                has: None,
                held: MachineHeld { answers },
            })
            .expect("encode answer")
        };

        // Exact wire parity check against `fast-launch-vectors.json` hex strings.
        let empty_wire = encode_held(Vec::new());
        assert_eq!(empty_wire, b"PRMC\x04\x05\x00\x01\x00\x00\x00\x00\x00\x00\x00");
        let sleep_wire = encode_held(vec![HeldAnswer {
            read: ReadId(0),
            value: Value::Text("sleep".to_owned()),
        }]);
        assert_eq!(
            sleep_wire,
            b"PRMC\x04\x05\x00\x01\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\x03\x05\x00\x00\x00sleep"
        );

        // 1. Multiple server reads (`customer` + `assigned`): partial Held => false, complete => true;
        //    also verify `Session::hold` (preview without Delivery::answer) and holdout `Value::None`.
        let multi_pr = "\
use customer from \"nuxie/person\"
use assigned from \"nuxie/experiments\"

shape Profile
  plan: option<string>

routes nav
  home \"/\"

event client go()

component Root
  resource who: Profile = customer()
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")

  on go
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (multi_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", multi_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "multi-reads", version: 1 },
        )
        .expect("multi-reads compiles");
        let deps = multi_plan.entry_server_dependencies(EntryId(0));
        assert!(deps.requires_server_answers);
        assert!(!deps.has_non_read_server_dependency);
        assert_eq!(deps.server_reads, vec![ReadId(0), ReadId(1)]);

        let multi_bytes = encode_plan(multi_plan.tables()).expect("encode multi");
        let (mut ms, _) = Session::open(&multi_bytes).expect("open multi");
        assert_eq!(ms.start_entry_server_reads_ready(0), Some(false));

        // Partial Held: only ReadId(0) answered (`customer`), ReadId(1) (`assigned`) omitted -> false.
        let partial_wire = encode_held(vec![HeldAnswer {
            read: ReadId(0),
            value: Value::Record(vec![Value::None]),
        }]);
        ms.delivery().unwrap().answer(&partial_wire).expect("deliver partial");
        assert_eq!(ms.start_entry_server_reads_ready(0), Some(false));

        // Complete Held: both ReadId(0) and ReadId(1) answered -> true.
        let complete_wire = encode_held(vec![
            HeldAnswer {
                read: ReadId(0),
                value: Value::Record(vec![Value::None]),
            },
            HeldAnswer {
                read: ReadId(1),
                value: Value::Text("sleep".to_owned()),
            },
        ]);
        ms.delivery().unwrap().answer(&complete_wire).expect("deliver complete");
        assert_eq!(ms.start_entry_server_reads_ready(0), Some(true));

        // Non-fitting values (unknown enum variant or `Value::None` on a plain enum) land a
        // `shape` failure (`current == false`) -> must report ready = false!
        let bad_variant_wire = encode_held(vec![
            HeldAnswer {
                read: ReadId(0),
                value: Value::Record(vec![Value::None]),
            },
            HeldAnswer {
                read: ReadId(1),
                value: Value::Text("unknown_variant".to_owned()),
            },
        ]);
        ms.delivery().unwrap().answer(&bad_variant_wire).expect("deliver unknown variant");
        assert_eq!(ms.start_entry_server_reads_ready(0), Some(false));

        let plain_none_wire = encode_held(vec![
            HeldAnswer {
                read: ReadId(0),
                value: Value::Record(vec![Value::None]),
            },
            HeldAnswer {
                read: ReadId(1),
                value: Value::None,
            },
        ]);
        ms.delivery().unwrap().answer(&plain_none_wire).expect("deliver plain enum none");
        assert_eq!(ms.start_entry_server_reads_ready(0), Some(false));

        // Optional enum holdout (`option<enum<...>>` answered with `Value::None`) fits its
        // declared answer type (`held_verdict == Ok`) -> ready = true!
        let opt_enum_pr = "\
use assigned from \"nuxie/experiments\"

routes nav
  home \"/\"

event client go()

component Root
  resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\")

  on go
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (opt_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", opt_enum_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "opt-holdout", version: 1 },
        )
        .expect("opt-holdout compiles");
        let opt_bytes = encode_plan(opt_plan.tables()).expect("encode opt");
        let (mut opt_s, _) = Session::open(&opt_bytes).expect("open opt");
        assert_eq!(opt_s.start_entry_server_reads_ready(0), Some(false));
        let opt_holdout_wire = encode_held(vec![HeldAnswer { read: ReadId(0), value: Value::None }]);
        opt_s.delivery().unwrap().answer(&opt_holdout_wire).expect("deliver opt holdout");
        assert_eq!(opt_s.start_entry_server_reads_ready(0), Some(true));
        let opt_assigned_wire = encode_held(vec![HeldAnswer {
            read: ReadId(0),
            value: Value::Some(Box::new(Value::Text("sleep".to_owned()))),
        }]);
        opt_s.delivery().unwrap().answer(&opt_assigned_wire).expect("deliver opt assigned");
        assert_eq!(opt_s.start_entry_server_reads_ready(0), Some(true));
        let opt_bad_wire = encode_held(vec![HeldAnswer {
            read: ReadId(0),
            value: Value::Some(Box::new(Value::Text("bogus".to_owned()))),
        }]);
        opt_s.delivery().unwrap().answer(&opt_bad_wire).expect("deliver opt bogus");
        assert_eq!(opt_s.start_entry_server_reads_ready(0), Some(false));

        // Malformed Held (out-of-range ReadId(99) or duplicate ReadId(0)) -> fail-closed false!
        let oob_wire = encode_held(vec![
            HeldAnswer { read: ReadId(0), value: Value::Record(vec![Value::None]) },
            HeldAnswer { read: ReadId(1), value: Value::Text("sleep".to_owned()) },
            HeldAnswer { read: ReadId(99), value: Value::Bool(true) },
        ]);
        ms.delivery().unwrap().answer(&oob_wire).expect("deliver oob held");
        assert_eq!(ms.start_entry_server_reads_ready(0), Some(false));

        let dup_wire = encode_held(vec![
            HeldAnswer { read: ReadId(0), value: Value::Record(vec![Value::None]) },
            HeldAnswer { read: ReadId(0), value: Value::Record(vec![Value::None]) },
        ]);
        ms.delivery().unwrap().answer(&dup_wire).expect("deliver dup held");
        assert_eq!(ms.start_entry_server_reads_ready(0), Some(false));

        // Adopting a 1-read plan after receiving 2 server answers clears stale `device.alive.held`
        // so supplying the new 1 read via `Session::hold` agrees with `Session::start` (no Declined::Known).
        let (mut adopted_s, _) = Session::open(&multi_bytes).expect("open 2-read plan");
        adopted_s.delivery().unwrap().answer(&complete_wire).expect("deliver 2 server answers");
        assert_eq!(adopted_s.start_entry_server_reads_ready(0), Some(true));
        adopted_s.adopt(opt_plan.clone(), &[]).expect("adopt 1-read plan over 2-read plan");
        assert_eq!(adopted_s.start_entry_server_reads_ready(0), Some(false));
        adopted_s.hold(MachineHeld {
            answers: vec![HeldAnswer { read: ReadId(0), value: Value::None }],
        });
        assert_eq!(adopted_s.start_entry_server_reads_ready(0), Some(true));
        adopted_s.delivery().unwrap().start("go", 100).expect("start after adopt must not decline with Known");
        assert_eq!(adopted_s.presented_count(), 1);

        // Editor preview `Session::hold` (without `Delivery::answer`) satisfies read-only deps,
        // including duplicate entries deduplicated identically to `Session::held()`.
        let (mut preview, _) = Session::open(&multi_bytes).expect("open preview");
        assert_eq!(preview.start_entry_server_reads_ready(0), Some(false));
        preview.hold(MachineHeld {
            answers: vec![
                HeldAnswer { read: ReadId(0), value: Value::Record(vec![Value::None]) },
                HeldAnswer { read: ReadId(0), value: Value::Record(vec![Value::None]) },
                HeldAnswer { read: ReadId(1), value: Value::Text("calm".to_owned()) },
            ],
        });
        assert_eq!(preview.start_entry_server_reads_ready(0), Some(true));
        preview.delivery().unwrap().start("go", 100).expect("preview with deduplicated hold starts");
        assert!(!preview.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // 2. Inactive conditional server read (`crates/primer-compile/fixtures/username`):
        //    `check_username(name=asked) when asked != ""` is proven inactive at startup, so
        //    static `requires_server_answers` stays conservative (`true`) while dynamic readiness
        //    reports `true` after `emptyHeld` and starts immediately with zero server calls.
        let username_files = [
            ("main.pr", include_str!("../../primer-compile/fixtures/username/main.pr")),
            ("app.pr", include_str!("../../primer-compile/fixtures/username/app.pr")),
        ];
        let (username_plan, _, _) = primer_compile::compile_with_scene(
            &username_files,
            "main",
            &primer_compile::Header { app: "app", experience: "username", version: 1 },
        )
        .expect("username fixture compiles");
        let username_bytes = encode_plan(username_plan.tables()).expect("encode username");
        let (mut us, _) = Session::open(&username_bytes).expect("open username");
        assert_eq!(us.start_entry_requires_server_answers(0), Some(true));
        us.delivery().unwrap().answer(&empty_wire).expect("deliver emptyHeld to username");
        assert_eq!(us.start_entry_server_reads_ready(0), Some(true), "inactive conditional server read must be ready");
        us.delivery().unwrap().start("signup_started", 100).expect("username starts immediately");
        assert_eq!(us.presented_count(), 1);
        assert!(!us.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // Inactive conditional server read whose `arguments` read `count("go")` must NOT require
        // a live server answer (even on a standalone session), because `nux-machine` skips
        // evaluating `arguments` when `when` is false!
        let inactive_arg_fact_pr = "\
use check_username from \"app\"
use count from \"nuxie/person\"

routes nav
  home \"/\"

event client go()

component Root
  state asked = \"\"
  resource seen = count(\"go\")
  resource check = check_username(name=(seen > 0 ? asked : \"guest\"))  when asked != \"\"

  on go
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (inactive_arg_plan, _, _) = primer_compile::compile_with_scene(
            &[
                ("main.pr", inactive_arg_fact_pr),
                ("app.pr", include_str!("../../primer-compile/fixtures/username/app.pr")),
            ],
            "main",
            &primer_compile::Header { app: "app", experience: "inactive-arg-fact", version: 1 },
        )
        .expect("inactive-arg-fact compiles");
        let inactive_arg_bytes = encode_plan(inactive_arg_plan.tables()).expect("encode inactive-arg-fact");
        let (mut ias, _) = Session::open_standalone(&inactive_arg_bytes).expect("open standalone inactive-arg-fact");
        assert_eq!(ias.start_entry_requires_server_answers(0), Some(true));
        assert_eq!(
            ias.start_entry_server_reads_ready(0),
            Some(true),
            "server fact used only in proven-inactive conditional read arguments must not block standalone start"
        );
        ias.delivery().unwrap().start("go", 100).expect("standalone inactive-arg-fact starts cleanly");
        assert_eq!(ias.presented_count(), 1);
        assert!(!ias.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // Contrast A: conditional server read whose `when` is initially false at `Record::make`
        // but becomes true during startup action (`asked = "alice"`): `Record::make` skips landing
        // any `Held` answer, so starting emits a server call EVEN WITH `check_ok_wire` loaded ->
        // readiness MUST report `false` both before and after `check_ok_wire`!
        let active_cond_pr = "\
use check_username from \"app\"

routes nav
  home \"/\"

event client go()

component Root
  state asked = \"\"
  resource check = check_username(name=asked)  when asked != \"\"

  on go
    request
  action request
    asked = \"alice\"
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (active_cond_plan, _, _) = primer_compile::compile_with_scene(
            &[
                ("main.pr", active_cond_pr),
                ("app.pr", include_str!("../../primer-compile/fixtures/username/app.pr")),
            ],
            "main",
            &primer_compile::Header { app: "app", experience: "active-cond", version: 1 },
        )
        .expect("active-cond compiles");
        let active_cond_bytes = encode_plan(active_cond_plan.tables()).expect("encode active-cond");
        let (mut acs, _) = Session::open(&active_cond_bytes).expect("open active-cond");
        acs.delivery().unwrap().answer(&empty_wire).expect("deliver emptyHeld");
        assert_eq!(
            acs.start_entry_server_reads_ready(0),
            Some(false),
            "conditional read activated by startup action must NOT be ready on emptyHeld"
        );
        let check_ok_wire = encode_held(vec![HeldAnswer {
            read: ReadId(0),
            value: Value::Record(vec![Value::Bool(false)]),
        }]);
        acs.delivery().unwrap().answer(&check_ok_wire).expect("deliver check answer");
        assert_eq!(
            acs.start_entry_server_reads_ready(0),
            Some(false),
            "held answer cannot land at Record::make when `when` is initially false"
        );
        acs.delivery().unwrap().start("go", 100).expect("start active-cond");
        assert!(
            acs.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, awaited: true, .. })),
            "actual start emits awaited server call for check_username"
        );

        // Contrast B: unconditional server read whose `arguments` are mutated by the startup
        // action (`asked` changes from "" to "alice"): held answer landed for "" is invalidated
        // and `Stepping::look` emits a new server call for "alice" -> readiness MUST report `false`!
        let arg_mut_pr = "\
use check_username from \"app\"

routes nav
  home \"/\"

event client go()

component Root
  state asked = \"\"
  resource check = check_username(name=asked)

  on go
    request
  action request
    asked = \"alice\"
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (arg_mut_plan, _, _) = primer_compile::compile_with_scene(
            &[
                ("main.pr", arg_mut_pr),
                ("app.pr", include_str!("../../primer-compile/fixtures/username/app.pr")),
            ],
            "main",
            &primer_compile::Header { app: "app", experience: "arg-mut", version: 1 },
        )
        .expect("arg-mut compiles");
        let arg_mut_bytes = encode_plan(arg_mut_plan.tables()).expect("encode arg-mut");
        let (mut ams, _) = Session::open(&arg_mut_bytes).expect("open arg-mut");
        ams.delivery().unwrap().answer(&check_ok_wire).expect("deliver check answer for empty args");
        assert_eq!(
            ams.start_entry_server_reads_ready(0),
            Some(false),
            "startup write changing unconditional read arguments must report ready = false"
        );
        ams.delivery().unwrap().start("go", 100).expect("start arg-mut");
        assert!(
            ams.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, awaited: true, .. })),
            "actual start emits awaited server call for updated argument"
        );

        // 3. Startup action explicitly executing `refresh headline` invalidates any pre-start
        //    `Held` answer (`ReadRecord::refreshed` sets `pending = true`) -> ready = false,
        //    WHEREAS a guarded `if pending(headline) { refresh headline }` or a task guarded by
        //    `when pending(headline)` is provably skipped when `Held` supplies `"sleep"` -> ready = true!
        let refresh_pr = "\
use assigned from \"nuxie/experiments\"

routes nav
  home \"/\"

event client go()

component Root
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")

  on go
    request
  action request
    refresh headline
  task show  when not pending(headline) and here
    change(present)
  action present
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (refresh_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", refresh_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "startup-refresh", version: 1 },
        )
        .expect("startup-refresh compiles");
        let refresh_bytes = encode_plan(refresh_plan.tables()).expect("encode refresh");
        let (mut rs, _) = Session::open(&refresh_bytes).expect("open refresh");
        rs.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep to startup-refresh");
        assert_eq!(
            rs.start_entry_server_reads_ready(0),
            Some(false),
            "unconditional startup `refresh` must report ready = false even with valid Held answer"
        );

        let guarded_refresh_pr = "\
use assigned from \"nuxie/experiments\"

routes nav
  home \"/\"

event client go()

component Root
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")

  on go
    request
  action request
    if pending(headline)
      refresh headline
    nav = push(nav, path(\"home\"))
  task retry  when pending(headline)
    change(refetch)
  action refetch
    refresh headline
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (guarded_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", guarded_refresh_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "guarded-refresh", version: 1 },
        )
        .expect("guarded-refresh compiles");
        let guarded_bytes = encode_plan(guarded_plan.tables()).expect("encode guarded-refresh");
        let (mut gs, _) = Session::open(&guarded_bytes).expect("open guarded-refresh");
        gs.delivery().unwrap().answer(&empty_wire).expect("emptyHeld");
        assert_eq!(gs.start_entry_server_reads_ready(0), Some(false));
        gs.delivery().unwrap().answer(&sleep_wire).expect("assignedSleep");
        assert_eq!(
            gs.start_entry_server_reads_ready(0),
            Some(true),
            "provably skipped `if pending(headline)` and `when pending(headline)` refreshes must report ready = true"
        );
        gs.delivery().unwrap().start("go", 100).expect("guarded-refresh starts immediately");
        assert_eq!(gs.presented_count(), 1);
        assert!(!gs.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // 4. Client-only 0-read plan with malformed Held (out-of-range ReadId(0)) must report
        //    ready = false (matching `begin::handed` declining with Declined::Known).
        let mut b_client_only = Builder::new("app", "client-only-malformed", 1);
        let noop_c = b_client_only.action("noop", &[], &[], |_| {});
        let e_c = b_client_only.entry(noop_c, &[]);
        b_client_only.entry_on_event(e_c, Place::Client, "go");
        let client_only_plan = Plan::load(b_client_only.finish(), &Provides::nothing()).expect("client-only loads");
        let client_only_bytes = encode_plan(client_only_plan.tables()).expect("encode client-only");
        let (mut cs, _) = Session::open(&client_only_bytes).expect("open client-only");
        assert_eq!(cs.start_entry_server_reads_ready(0), Some(true));
        cs.delivery().unwrap().answer(&sleep_wire).expect("deliver OOB ReadId(0) to 0-read plan");
        assert_eq!(
            cs.start_entry_server_reads_ready(0),
            Some(false),
            "malformed out-of-range Held on client-only entry must report ready = false"
        );

        // 5. `Place::Server` start entry: alone AND paired with a server read; also verify
        //    `entry_requires_server_answers` early-exit parity across many server entries & derives.
        let mut b_many = Builder::new("app", "many-server-entries", 1);
        let bool_ty = b_many.boolean();
        for i in 0..200 {
            b_many.derive(&format!("d{i}"), bool_ty, |e| {
                e.boolean(true);
            });
        }
        let noop_m = b_many.action("noop", &[], &[], |_| {});
        for i in 0..200 {
            let e = b_many.entry(noop_m, &[]);
            b_many.entry_on_event(e, Place::Server, &format!("ev_{i}"));
        }
        let many_plan = Plan::load(b_many.finish(), &Provides::nothing()).expect("many-server loads");
        for i in 0..200u32 {
            assert!(many_plan.entry_requires_server_answers(EntryId(i)));
        }
        assert!(many_plan.entry_server_dependencies(EntryId(0)).requires_server_answers);

        let mut b_srv_only = Builder::new("app", "srv-only", 1);
        let noop = b_srv_only.action("noop", &[], &[], |_| {});
        let e_srv = b_srv_only.entry(noop, &[]);
        b_srv_only.entry_on_event(e_srv, Place::Server, "promoted");
        let srv_only_plan = Plan::load(b_srv_only.finish(), &Provides::nothing()).expect("srv-only loads");
        let srv_only_bytes = encode_plan(srv_only_plan.tables()).expect("encode srv-only");
        let (mut s_srv, _) = Session::open(&srv_only_bytes).expect("open srv-only");
        assert_eq!(s_srv.start_entry_server_reads_ready(0), Some(false));
        s_srv.delivery().unwrap().answer(&empty_wire).expect("deliver emptyHeld");
        assert_eq!(s_srv.start_entry_server_reads_ready(0), Some(true));

        // Adopting a new plan resets `server_answer_received`, requiring a fresh server answer!
        s_srv.adopt(srv_only_plan.clone(), &[]).expect("adopt resets server_answer_received");
        assert_eq!(s_srv.start_entry_server_reads_ready(0), Some(false));
        s_srv.delivery().unwrap().answer(&empty_wire).expect("fresh answer after adopt");
        assert_eq!(s_srv.start_entry_server_reads_ready(0), Some(true));

        // `Place::Server` entry WITH a server read (`assigned`) must still require that read in Held!
        let mut b_srv_read = Builder::new("app", "srv-with-read", 1);
        let str_ty = b_srv_read.text();
        let src = b_srv_read.declare_source("assigned", &[("name", str_ty)], Place::Server, str_ty);
        let r0 = b_srv_read.read("headline", src, 1, |e| {
            e.text("headline");
        });
        let noop2 = b_srv_read.action("noop", &[], &[], |_| {});
        let e_srv2 = b_srv_read.entry(noop2, &[]);
        b_srv_read.entry_on_event(e_srv2, Place::Server, "promoted");
        let srv_read_plan = Plan::load(
            b_srv_read.finish(),
            &Provides::nothing().performing([("assigned", Place::Server)]),
        )
        .expect("srv-read loads");
        let srv_read_deps = srv_read_plan.entry_server_dependencies(e_srv2);
        assert!(srv_read_deps.has_non_read_server_dependency);
        assert_eq!(srv_read_deps.server_reads, vec![r0]);

        let srv_read_bytes = encode_plan(srv_read_plan.tables()).expect("encode srv-read");
        let (mut s_srv2, _) = Session::open(&srv_read_bytes).expect("open srv-read");
        assert_eq!(s_srv2.start_entry_server_reads_ready(0), Some(false));
        s_srv2.delivery().unwrap().answer(&empty_wire).expect("emptyHeld");
        assert_eq!(s_srv2.start_entry_server_reads_ready(0), Some(false));
        s_srv2.delivery().unwrap().answer(&sleep_wire).expect("assignedSleep");
        assert_eq!(s_srv2.start_entry_server_reads_ready(0), Some(true));

        // 6. Server read whose argument depends on a known host fact (`count("go")`)
        //    must evaluate against the session's known world: ready = false before
        //    live server answer, ready = true after valid held answer (matching
        //    immediate start with zero server calls).
        let fact_arg_pr = "\
use count from \"nuxie/person\"

routes nav
  home \"/\"

event client go()
source server check_count(n: number): string

component Root
  resource seen = count(\"go\")
  resource info: string = check_count(n=seen)

  on go
    open_home
  action open_home
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (fact_arg_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", fact_arg_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "fact-arg", version: 1 },
        )
        .expect("fact-arg compiles");
        let fact_arg_bytes = encode_plan(fact_arg_plan.tables()).expect("encode fact-arg");
        let (mut s_fact_arg, _) = Session::open(&fact_arg_bytes).expect("open fact-arg");
        assert_eq!(s_fact_arg.start_entry_server_reads_ready(0), Some(false));
        s_fact_arg.delivery().unwrap().answer(&empty_wire).expect("emptyHeld");
        assert_eq!(s_fact_arg.start_entry_server_reads_ready(0), Some(false));
        let ok_wire = encode_held(vec![HeldAnswer { read: ReadId(0), value: Value::text("ok") }]);
        s_fact_arg.delivery().unwrap().answer(&ok_wire).expect("valid held for fact-arg");
        assert_eq!(
            s_fact_arg.start_entry_server_reads_ready(0),
            Some(true),
            "server read whose argument depends on known count() must report ready = true after valid held answer"
        );
        s_fact_arg.delivery().unwrap().start("go", 100).expect("fact-arg starts immediately");
        assert_eq!(s_fact_arg.presented_count(), 1);
        assert!(!s_fact_arg.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // 7. Provably inactive startup task writing `asked` (guarded by `clicked = false`
        //    which no startup action writes) must NOT falsely invalidate conditional
        //    server read `check_username(name=asked) when asked != ""`.
        let inactive_task_write_pr = "\
routes nav
  home \"/\"

event client go()
source server check_username(name: string): boolean

component Root
  state clicked: boolean = false
  state asked: string = \"\"
  resource check: boolean = check_username(name=asked)  when asked != \"\"

  on go
    open_home
  action open_home
    nav = push(nav, path(\"home\"))
  task submit  when clicked
    change(do_submit)
  action do_submit
    asked = \"alice\"
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (itw_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", inactive_task_write_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "inactive-task-write", version: 1 },
        )
        .expect("inactive-task-write compiles");
        let itw_bytes = encode_plan(itw_plan.tables()).expect("encode inactive-task-write");
        let (mut s_itw, _) = Session::open(&itw_bytes).expect("open inactive-task-write");
        assert_eq!(
            s_itw.start_entry_server_reads_ready(0),
            Some(true),
            "writes from provably inactive startup task must not taint conditional server read"
        );
        s_itw.delivery().unwrap().start("go", 100).expect("inactive-task-write starts immediately");
        assert_eq!(s_itw.presented_count(), 1);
        assert!(!s_itw.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // 8. Active startup task with guarded refresh AND unrelated read/write of a
        //    startup-written slot (`nav = push(nav, path("home"))`) must prove the
        //    refresh is skipped (both before and after the nav write), while a
        //    refresh actually guarded by the mutated slot still reports ready = false.
        let task_unrelated_write_pr = "\
use assigned from \"nuxie/experiments\"

routes nav
  home \"/\"

event client go()

component Root
  state ready_flag: boolean = true
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")

  on go
    noop
  action noop
    ready_flag = true
  task setup  when ready_flag and here
    change(do_setup)
  action do_setup
    if pending(headline)
      refresh headline
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (tuw_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", task_unrelated_write_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "task-unrelated-write", version: 1 },
        )
        .expect("task-unrelated-write compiles");
        let tuw_bytes = encode_plan(tuw_plan.tables()).expect("encode task-unrelated-write");
        let (mut s_tuw, _) = Session::open(&tuw_bytes).expect("open task-unrelated-write");
        s_tuw.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_tuw.start_entry_server_reads_ready(0),
            Some(true),
            "guarded refresh in active task with unrelated nav read/write must report ready = true"
        );
        s_tuw.delivery().unwrap().start("go", 100).expect("task-unrelated-write starts immediately");
        assert_eq!(s_tuw.presented_count(), 1);
        assert!(!s_tuw.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // Conversely, when the refresh guard DOES depend on a startup-mutated slot,
        // readiness must fail closed (`Some(false)`).
        let task_tainted_refresh_pr = "\
use assigned from \"nuxie/experiments\"

routes nav
  home \"/\"

event client go()

component Root
  state trigger_refresh: boolean = false  persist
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")

  on go
    set_flag
  action set_flag
    trigger_refresh = true
    nav = push(nav, path(\"home\"))
  task maybe_refresh  when true
    change(do_maybe)
  action do_maybe
    if trigger_refresh
      refresh headline
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (ttr_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", task_tainted_refresh_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "task-tainted-refresh", version: 1 },
        )
        .expect("task-tainted-refresh compiles");
        let ttr_bytes = encode_plan(ttr_plan.tables()).expect("encode task-tainted-refresh");
        let (mut s_ttr, _) = Session::open(&ttr_bytes).expect("open task-tainted-refresh");
        s_ttr.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_ttr.start_entry_server_reads_ready(0),
            Some(false),
            "refresh guarded by startup-mutated slot must report ready = false"
        );

        // 9. Separate load vs step budgets: 24 valid server reads each holding a
        //    60,000-byte text answer must report ready = true (matching `Record::make`
        //    separating `Budget::for_load()` from `Budget::new()`).
        let mut b_big_held = Builder::new("app", "big-held-budget", 1);
        let str_big = b_big_held.text();
        let src_big = b_big_held.declare_source("fetch", &[("k", str_big)], Place::Server, str_big);
        let mut big_answers = Vec::new();
        let payload = "x".repeat(60_000);
        for i in 0..24u32 {
            let k = format!("k{i}");
            let r = b_big_held.read(&format!("r{i}"), src_big, 1, |e| {
                e.text(&k);
            });
            big_answers.push(HeldAnswer { read: r, value: Value::text(&payload) });
        }
        let home_c = b_big_held.component("Home");
        let home_rt = b_big_held.route("home", home_c, primer_plan::Presentation::Push);
        let noop_big = b_big_held.action("noop", &[], &[], |e| {
            e.go(home_rt, false);
        });
        let e_big = b_big_held.entry(noop_big, &[]);
        b_big_held.entry_on_event(e_big, Place::Client, "go");
        let big_plan = Plan::load(
            b_big_held.finish(),
            &Provides::nothing().performing([("fetch", Place::Server)]),
        )
        .expect("big-held plan loads");
        let big_bytes = encode_plan(big_plan.tables()).expect("encode big-held");
        let (mut s_big, _) = Session::open(&big_bytes).expect("open big-held");
        let big_wire = encode_held(big_answers);
        s_big.delivery().unwrap().answer(&big_wire).expect("deliver 24x60KB held");
        assert_eq!(
            s_big.start_entry_server_reads_ready(0),
            Some(true),
            "24 valid 60KB held answers must report ready = true under separate load/step budgets"
        );
        s_big.delivery().unwrap().start("go", 100).expect("big-held starts cleanly");
        assert!(!s_big.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // 10. Restored standalone checkpoint with an overdue/pending `after(1s, ...)`
        //     task that activates a conditional server read must report ready = false
        //     (matching `start()` returning `Err(ServerUnavailable)` on `Arrive`).
        let checkpoint_timer_pr = "\
routes nav
  home \"/\"

event client go()
source server check_username(name: string): boolean

component Root
  state asked: string = \"\"  persist
  resource check: boolean = check_username(name=asked)  when asked != \"\"

  on go
    open_home
  action open_home
    nav = push(nav, path(\"home\"))
  task arm_check  when asked == \"\"
    after(1s, set_asked)
  action set_asked
    asked = \"alice\"
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (cp_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", checkpoint_timer_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "cp-timer", version: 1 },
        )
        .expect("cp-timer compiles");
        let cp_bytes = encode_plan(cp_plan.tables()).expect("encode cp-timer");
        let (mut s_cp1, _) = Session::open_standalone(&cp_bytes).expect("open standalone 1");
        assert_eq!(s_cp1.start_entry_server_reads_ready(0), Some(true));
        s_cp1.delivery().unwrap().start("go", 100).expect("initial standalone start succeeds");
        let saved_disk = s_cp1.disk().expect("save standalone disk");
        let (mut s_cp2, _) = Session::open_standalone(&cp_bytes).expect("open standalone 2");
        s_cp2.restore(&saved_disk).expect("restore standalone checkpoint");
        assert_eq!(
            s_cp2.start_entry_server_reads_ready(0),
            Some(false),
            "restored standalone checkpoint with pending timer activating server read must report ready = false"
        );
        assert_eq!(
            s_cp2.delivery().unwrap().start("go", 2000),
            Err(Status::ServerUnavailable),
            "overdue timer on Arrive triggers server read refusal in standalone"
        );

        // 11. Genuine `Record::make` ActionCheck fault (40KB + 40KB string concat > MAX_VALUE_SIZE)
        //     must report ready = false (matching `start` immediately faulting without presenting).
        let init_fault_pr = "\
routes nav
  home \"/\"

event client go()
source server fetch(k: string): string

component Root
  resource r0: string = fetch(k=\"a\")
  derive boom = `${r0}${r0}`
  resource r1: string = fetch(k=\"b\")

  on go
    open_home
  action open_home
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (fault_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", init_fault_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "init-fault", version: 1 },
        )
        .expect("init-fault compiles");
        let fault_bytes = encode_plan(fault_plan.tables()).expect("encode init-fault");
        let (mut s_fault, _) = Session::open(&fault_bytes).expect("open init-fault");
        let huge_wire = encode_held(vec![
            HeldAnswer { read: ReadId(0), value: Value::text("a".repeat(40_000)) },
            HeldAnswer { read: ReadId(1), value: Value::text("ok") },
        ]);
        s_fault.delivery().unwrap().answer(&huge_wire).expect("deliver 40KB held");
        assert_eq!(
            s_fault.start_entry_server_reads_ready(0),
            Some(false),
            "genuine Record::make ActionCheck fault must report ready = false"
        );

        // 12. Branch-sensitive entry writes: `if pending(headline) { asked = "alice" }`
        //     must NOT activate `check_username(name=asked) when asked != ""` when
        //     `headline` landed current.
        let skipped_entry_write_pr = "\
use assigned from \"nuxie/experiments\"

routes nav
  home \"/\"

event client go()
source server check_username(name: string): boolean

component Root
  state asked: string = \"\"
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")
  resource check: boolean = check_username(name=asked)  when asked != \"\"

  on go
    open_home
  action open_home
    if pending(headline)
      asked = \"alice\"
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (sew_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", skipped_entry_write_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "skipped-entry-write", version: 1 },
        )
        .expect("skipped-entry-write compiles");
        let sew_bytes = encode_plan(sew_plan.tables()).expect("encode skipped-entry-write");
        let (mut s_sew, _) = Session::open(&sew_bytes).expect("open skipped-entry-write");
        s_sew.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_sew.start_entry_server_reads_ready(0),
            Some(true),
            "entry write inside skipped `if pending(headline)` branch must not block readiness"
        );
        s_sew.delivery().unwrap().start("go", 100).expect("skipped-entry-write starts immediately");
        assert_eq!(s_sew.presented_count(), 1);
        assert!(!s_sew.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // 13. Future clock task `after(next 18:00, update)` refreshing `headline`
        //     never fires during a fresh start (World::next_at is strictly > now or absent)
        //     and must report ready = true once `headline` is held.
        let next_clock_pr = "\
use assigned from \"nuxie/experiments\"

routes nav
  home \"/\"

event client go()

component Root
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")

  on go
    open_home
  action open_home
    nav = push(nav, path(\"home\"))
  task evening  when true
    after(next 18:00, refetch)
  action refetch
    refresh headline
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (nc_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", next_clock_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "next-clock", version: 1 },
        )
        .expect("next-clock compiles");
        let nc_bytes = encode_plan(nc_plan.tables()).expect("encode next-clock");
        let (mut s_nc, _) = Session::open(&nc_bytes).expect("open next-clock");
        s_nc.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_nc.start_entry_server_reads_ready(0),
            Some(true),
            "future `after(next 18:00, ...)` refresh task must report ready = true"
        );
        s_nc.delivery().unwrap().start("go", 100).expect("next-clock starts immediately");
        assert_eq!(s_nc.presented_count(), 1);
        assert!(!s_nc.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // 14. Task's own write `again = true` after `if again { refresh headline }`
        //     reads pre-commit `again = false` and runs once per step -> ready = true!
        let self_write_task_pr = "\
use assigned from \"nuxie/experiments\"

routes nav
  home \"/\"

event client go()

component Root
  state again: boolean = false  persist
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")

  on go
    open_home
  action open_home
    nav = push(nav, path(\"home\"))
  task mark_seen  when true
    change(do_mark)
  action do_mark
    if again
      refresh headline
    again = true
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (swt_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", self_write_task_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "self-write-task", version: 1 },
        )
        .expect("self-write-task compiles");
        let swt_bytes = encode_plan(swt_plan.tables()).expect("encode self-write-task");
        let (mut s_swt, _) = Session::open(&swt_bytes).expect("open self-write-task");
        s_swt.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_swt.start_entry_server_reads_ready(0),
            Some(true),
            "task's own write `again = true` after `if again {{ refresh headline }}` must report ready = true"
        );
        s_swt.delivery().unwrap().start("go", 100).expect("self-write-task starts immediately");
        assert_eq!(s_swt.presented_count(), 1);
        assert!(!s_swt.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // 15. Clock-dependent task guard (`when now > 100` refreshing `headline`) must
        //     report ready = false even before `start("go", 200)` advances the clock,
        //     whereas storing `now` in an unrelated `opened_at` slot must report ready = true.
        let mut b_clk_task = Builder::new("app", "clock-task-guard", 1);
        let str_ct = b_clk_task.text();
        let src_ct = b_clk_task.declare_source("assigned", &[("name", str_ct)], Place::Server, str_ct);
        let r_ct = b_clk_task.read("headline", src_ct, 1, |e| {
            e.text("headline");
        });
        let c_ct = b_clk_task.component("Home");
        let rt_ct = b_clk_task.route("home", c_ct, primer_plan::Presentation::Push);
        let open_ct = b_clk_task.action("open", &[], &[], |e| {
            e.go(rt_ct, false);
        });
        let refetch_ct = b_clk_task.action("refetch", &[], &[], |e| {
            e.refresh(r_ct);
        });
        b_clk_task.task(
            "later_refresh",
            |e| {
                e.now().moment(100).greater();
            },
            primer_plan::TaskSchedule::Change,
            refetch_ct,
        );
        let e_ct = b_clk_task.entry(open_ct, &[]);
        b_clk_task.entry_on_event(e_ct, Place::Client, "go");
        let clk_task_plan = Plan::load(
            b_clk_task.finish(),
            &Provides::nothing().performing([("assigned", Place::Server)]),
        )
        .expect("clock-task-guard loads");
        let clk_task_bytes = encode_plan(clk_task_plan.tables()).expect("encode clock-task-guard");
        let (mut s_ct, _) = Session::open(&clk_task_bytes).expect("open clock-task-guard");
        s_ct.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_ct.start_entry_server_reads_ready(0),
            Some(false),
            "clock-dependent task guard (`now > 100`) refreshing server read must report ready = false"
        );

        // Unrelated clock write (`opened_at = now`) must NOT block a satisfied constant-arg read.
        let mut b_clk_unrel = Builder::new("app", "clock-unrelated-write", 1);
        let str_cu = b_clk_unrel.text();
        let mom_cu = b_clk_unrel.moment();
        let opt_mom_cu = b_clk_unrel.optional(mom_cu);
        let opened_at = b_clk_unrel.slot("opened_at", opt_mom_cu, |e| {
            e.none();
        });
        let src_cu = b_clk_unrel.declare_source("assigned", &[("name", str_cu)], Place::Server, str_cu);
        let _r_cu = b_clk_unrel.read("headline", src_cu, 1, |e| {
            e.text("headline");
        });
        let c_cu = b_clk_unrel.component("Home");
        let rt_cu = b_clk_unrel.route("home", c_cu, primer_plan::Presentation::Push);
        let open_cu = b_clk_unrel.action("open", &[], &[opened_at], |e| {
            e.now().some().store(opened_at).go(rt_cu, false);
        });
        let e_cu = b_clk_unrel.entry(open_cu, &[]);
        b_clk_unrel.entry_on_event(e_cu, Place::Client, "go");
        let clk_unrel_plan = Plan::load(
            b_clk_unrel.finish(),
            &Provides::nothing().performing([("assigned", Place::Server)]),
        )
        .expect("clock-unrelated-write loads");
        let clk_unrel_bytes = encode_plan(clk_unrel_plan.tables()).expect("encode clock-unrelated-write");
        let (mut s_cu, _) = Session::open(&clk_unrel_bytes).expect("open clock-unrelated-write");
        s_cu.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_cu.start_entry_server_reads_ready(0),
            Some(true),
            "writing `now` to an unrelated slot must not block a satisfied held server read"
        );
        s_cu.delivery().unwrap().start("go", 200).expect("clock-unrelated-write starts immediately");
        assert!(!s_cu.rows().iter().any(|r| matches!(r, Row::Call { place: Place::Server, .. })));

        // 16. Initially active server read disabled during startup (`need = current(read)`)
        //     must STILL report ready = false when Held is empty.
        let disable_active_pr = "\
routes nav
  home \"/\"

event client go()
source server check_username(name: string): boolean

component Root
  state need: boolean = true
  resource check: boolean = check_username(name=\"alice\")  when need

  on go
    open_home
  action open_home
    need = not pending(check)
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (da_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", disable_active_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "disable-active", version: 1 },
        )
        .expect("disable-active compiles");
        let da_bytes = encode_plan(da_plan.tables()).expect("encode disable-active");
        let (mut s_da, _) = Session::open(&da_bytes).expect("open disable-active");
        s_da.delivery().unwrap().answer(&empty_wire).expect("deliver emptyHeld");
        assert_eq!(
            s_da.start_entry_server_reads_ready(0),
            Some(false),
            "initially active server read with missing Held must report ready = false even if startup disables its guard"
        );

        // 17. Entry with an awaited server mutation and ZERO declared server reads must
        //     report ready = false even after `emptyHeld` (consistent with plans that also
        //     declare an unrelated inactive read).
        let mut b_srv_mut = Builder::new("app", "srv-mutation-only", 1);
        let str_sm = b_srv_mut.text();
        let ans_sm = b_srv_mut.shape(&[("ok", str_sm)]);
        let ext_sm = b_srv_mut.declare_answered("submit", &[("v", str_sm)], Place::Server, ans_sm);
        let mut_sm = b_srv_mut.mutation("sub", ans_sm, primer_plan::Mode::Newest, None);
        let send_sm = b_srv_mut.action("do_send", &[], &[], |e| {
            e.text("hi").send_into(ext_sm, mut_sm, 1);
        });
        let e_sm = b_srv_mut.entry(send_sm, &[]);
        b_srv_mut.entry_on_event(e_sm, Place::Client, "go");
        let srv_mut_plan = Plan::load(
            b_srv_mut.finish(),
            &Provides::nothing().performing([("submit", Place::Server)]),
        )
        .expect("srv-mutation-only loads");
        let srv_mut_bytes = encode_plan(srv_mut_plan.tables()).expect("encode srv-mutation-only");
        let (mut s_sm, _) = Session::open(&srv_mut_bytes).expect("open srv-mutation-only");
        s_sm.delivery().unwrap().answer(&empty_wire).expect("deliver emptyHeld");
        assert_eq!(
            s_sm.start_entry_server_reads_ready(0),
            Some(false),
            "entry emitting an awaited server mutation on start must report ready = false"
        );

        // 18. Parameterized entries:
        //     (a) `since(true_derive) != none` transitions during step 1 stamping -> ready = false;
        //     (b) provably inactive read (`when asked`, `asked = false` unwritten) whose argument
        //         slot `key` is written by the parameterized action -> ready = true!
        let mut b_param_stamp = Builder::new("app", "param-stamp", 1);
        let str_ps = b_param_stamp.text();
        let d_fact = b_param_stamp.derive_fact("always_on", |e| {
            e.boolean(true);
        });
        let src_ps = b_param_stamp.declare_source("fetch", &[("k", str_ps)], Place::Server, str_ps);
        let r_ps = b_param_stamp.read("r", src_ps, 1, |e| {
            e.text("k");
        });
        b_param_stamp.read_when(r_ps, |e| {
            e.since_fact(primer_plan::FactRef::Derive(d_fact)).none().not_equal();
        });
        let c_ps = b_param_stamp.component("Home");
        let rt_ps = b_param_stamp.route("home", c_ps, primer_plan::Presentation::Push);
        let act_ps = b_param_stamp.action("open", &[("x", str_ps)], &[], |e| {
            e.go(rt_ps, false);
        });
        let e_ps = b_param_stamp.entry(act_ps, &[]);
        b_param_stamp.entry_on_event(e_ps, Place::Client, "go");
        let param_stamp_plan = Plan::load(
            b_param_stamp.finish(),
            &Provides::nothing().performing([("fetch", Place::Server)]),
        )
        .expect("param-stamp loads");
        let param_stamp_bytes = encode_plan(param_stamp_plan.tables()).expect("encode param-stamp");
        let (mut s_ps, _) = Session::open(&param_stamp_bytes).expect("open param-stamp");
        s_ps.delivery().unwrap().answer(&empty_wire).expect("deliver emptyHeld");
        assert_eq!(
            s_ps.start_entry_server_reads_ready(0),
            Some(false),
            "parameterized entry with `since(derived_fact)` conditional read must report ready = false"
        );

        let mut b_param_inact = Builder::new("app", "param-inactive-arg", 1);
        let str_pi = b_param_inact.text();
        let bool_pi = b_param_inact.boolean();
        let asked_pi = b_param_inact.slot("asked", bool_pi, |e| {
            e.boolean(false);
        });
        let key_pi = b_param_inact.slot("key", str_pi, |e| {
            e.text("");
        });
        let src_pi = b_param_inact.declare_source("fetch", &[("k", str_pi)], Place::Server, str_pi);
        let r_pi = b_param_inact.read("r", src_pi, 1, |e| {
            e.slot(key_pi);
        });
        b_param_inact.read_when(r_pi, |e| {
            e.slot(asked_pi);
        });
        let c_pi = b_param_inact.component("Home");
        let rt_pi = b_param_inact.route("home", c_pi, primer_plan::Presentation::Push);
        let act_pi = b_param_inact.action("open", &[("k", str_pi)], &[key_pi], |e| {
            e.param(0).store(key_pi).go(rt_pi, false);
        });
        let e_pi = b_param_inact.entry(act_pi, &[]);
        b_param_inact.entry_on_event(e_pi, Place::Client, "go");
        let param_inact_plan = Plan::load(
            b_param_inact.finish(),
            &Provides::nothing().performing([("fetch", Place::Server)]),
        )
        .expect("param-inactive-arg loads");
        let param_inact_bytes = encode_plan(param_inact_plan.tables()).expect("encode param-inactive-arg");
        let (s_pi, _) = Session::open(&param_inact_bytes).expect("open param-inactive-arg");
        assert_eq!(
            s_pi.start_entry_server_reads_ready(0),
            Some(true),
            "parameterized entry writing argument slot of a provably inactive read must report ready = true"
        );

        // 19. Queued server mutation behind a client send in `Mode::Queue` must report ready = false.
        let mut b_qmut = Builder::new("app", "queued-server-mut", 1);
        let str_q = b_qmut.text();
        let ans_q = b_qmut.shape(&[("ok", str_q)]);
        let ext_cli = b_qmut.declare_answered("cli_step", &[("v", str_q)], Place::Client, ans_q);
        let ext_srv = b_qmut.declare_answered("srv_step", &[("v", str_q)], Place::Server, ans_q);
        let mut_q = b_qmut.mutation("q", ans_q, primer_plan::Mode::Queue, None);
        let act_q = b_qmut.action("enqueue_both", &[], &[], |e| {
            e.text("a").send_into(ext_cli, mut_q, 1).text("b").send_into(ext_srv, mut_q, 1);
        });
        let e_q = b_qmut.entry(act_q, &[]);
        b_qmut.entry_on_event(e_q, Place::Client, "go");
        let qmut_plan = Plan::load(
            b_qmut.finish(),
            &Provides::nothing().performing([("cli_step", Place::Client), ("srv_step", Place::Server)]),
        )
        .expect("queued-server-mut loads");
        let qmut_bytes = encode_plan(qmut_plan.tables()).expect("encode queued-server-mut");
        let (mut s_q, _) = Session::open(&qmut_bytes).expect("open queued-server-mut");
        s_q.delivery().unwrap().answer(&empty_wire).expect("deliver emptyHeld");
        assert_eq!(
            s_q.start_entry_server_reads_ready(0),
            Some(false),
            "queued server mutation behind client send in Mode::Queue must report ready = false"
        );

        // 20. Clock-dependent entry exit (`now < 100`) gating a startup refresh must report ready = false;
        //     unrelated UI derive (`now < 100`) alongside a held constant-arg read must report ready = true;
        //     and a read guarded by `ask and now > 100` where entry sets `ask = true` and ends must report ready = false.
        let mut b_exit_clk = Builder::new("app", "clock-exit-refresh", 1);
        let str_ec = b_exit_clk.text();
        let src_ec = b_exit_clk.declare_source("assigned", &[("name", str_ec)], Place::Server, str_ec);
        let r_ec = b_exit_clk.read("headline", src_ec, 1, |e| {
            e.text("headline");
        });
        let act_ec = b_exit_clk.action("refetch", &[], &[], |e| {
            e.refresh(r_ec);
        });
        let e_ec = b_exit_clk.entry(act_ec, &[&|e| {
            e.now().moment(100).less();
        }]);
        b_exit_clk.entry_on_event(e_ec, Place::Client, "go");
        let exit_clk_plan = Plan::load(
            b_exit_clk.finish(),
            &Provides::nothing().performing([("assigned", Place::Server)]),
        )
        .expect("clock-exit-refresh loads");
        let exit_clk_bytes = encode_plan(exit_clk_plan.tables()).expect("encode clock-exit-refresh");
        let (mut s_ec, _) = Session::open(&exit_clk_bytes).expect("open clock-exit-refresh");
        s_ec.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_ec.start_entry_server_reads_ready(0),
            Some(false),
            "clock-dependent entry exit gating a startup refresh must report ready = false"
        );

        let mut b_ui_timer = Builder::new("app", "unrelated-ui-timer", 1);
        let str_ut = b_ui_timer.text();
        let bool_ut = b_ui_timer.boolean();
        let _ui_derive = b_ui_timer.derive("banner_soon", bool_ut, |e| {
            e.now().moment(100).less();
        });
        let src_ut = b_ui_timer.declare_source("assigned", &[("name", str_ut)], Place::Server, str_ut);
        let _r_ut = b_ui_timer.read("headline", src_ut, 1, |e| {
            e.text("headline");
        });
        let c_ut = b_ui_timer.component("Home");
        let rt_ut = b_ui_timer.route("home", c_ut, primer_plan::Presentation::Push);
        let act_ut = b_ui_timer.action("open", &[], &[], |e| {
            e.go(rt_ut, false);
        });
        let e_ut = b_ui_timer.entry(act_ut, &[]);
        b_ui_timer.entry_on_event(e_ut, Place::Client, "go");
        let ui_timer_plan = Plan::load(
            b_ui_timer.finish(),
            &Provides::nothing().performing([("assigned", Place::Server)]),
        )
        .expect("unrelated-ui-timer loads");
        let ui_timer_bytes = encode_plan(ui_timer_plan.tables()).expect("encode unrelated-ui-timer");
        let (mut s_ut, _) = Session::open(&ui_timer_bytes).expect("open unrelated-ui-timer");
        s_ut.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_ut.start_entry_server_reads_ready(0),
            Some(true),
            "unrelated UI timer derive (`now < 100`) must not block readiness for a held constant-arg read"
        );

        let mut b_end_clk = Builder::new("app", "ended-read-clock", 1);
        let str_ek = b_end_clk.text();
        let bool_ek = b_end_clk.boolean();
        let ask_ek = b_end_clk.slot("ask", bool_ek, |e| {
            e.boolean(false);
        });
        let src_ek = b_end_clk.declare_source("fetch", &[("k", str_ek)], Place::Server, str_ek);
        let r_ek = b_end_clk.read("r", src_ek, 1, |e| {
            e.text("k");
        });
        b_end_clk.read_when(r_ek, |e| {
            let done = e.label();
            let after = e.label();
            e.slot(ask_ek).jump_if_false(done);
            e.now().moment(100).greater().jump(after);
            e.place(done).boolean(false);
            e.place(after);
        });
        let act_ek = b_end_clk.action("set_ask", &[], &[ask_ek], |e| {
            e.boolean(true).store(ask_ek);
        });
        let e_ek = b_end_clk.entry(act_ek, &[]);
        b_end_clk.entry_on_event(e_ek, Place::Client, "go");
        let end_clk_plan = Plan::load(
            b_end_clk.finish(),
            &Provides::nothing().performing([("fetch", Place::Server)]),
        )
        .expect("ended-read-clock loads");
        let end_clk_bytes = encode_plan(end_clk_plan.tables()).expect("encode ended-read-clock");
        let (mut s_ek, _) = Session::open(&end_clk_bytes).expect("open ended-read-clock");
        s_ek.delivery().unwrap().answer(&empty_wire).expect("deliver emptyHeld");
        assert_eq!(
            s_ek.start_entry_server_reads_ready(0),
            Some(false),
            "server read with clock-dependent guard must stay ready = false even when probe ends and drops derives"
        );

        // 21. Transient mid-step invalidation undone by a Change task (`key = "b"` -> `pending(r)` -> `key = "a"`)
        //     must report ready = false because startup observed the missing-answer state.
        let transient_inval_pr = "\
routes nav
  home \"/\"

event client go()
source server fetch(k: string): string

component Root
  state k: string = \"a\"
  resource r: string = fetch(k=k)

  on go
    flip
  action flip
    k = \"b\"
  task revert  when pending(r) and here
    change(do_revert)
  action do_revert
    k = \"a\"
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (ti_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", transient_inval_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "transient-inval", version: 1 },
        )
        .expect("transient-inval compiles");
        let ti_bytes = encode_plan(ti_plan.tables()).expect("encode transient-inval");
        let (mut s_ti, _) = Session::open(&ti_bytes).expect("open transient-inval");
        let a_wire = encode_held(vec![HeldAnswer { read: ReadId(0), value: Value::text("val") }]);
        s_ti.delivery().unwrap().answer(&a_wire).expect("deliver held for k=a");
        assert_eq!(
            s_ti.start_entry_server_reads_ready(0),
            Some(false),
            "mid-step server read invalidation observed and undone by a Change task must report ready = false"
        );

        // 22. Parameterized entry with deferred `after(next 18:00, refetch)` task and
        //     positive-delay `after(5s, send_srv_mut)` task must report ready = true once held.
        let param_deferred_pr = "\
use assigned from \"nuxie/experiments\"

routes nav
  home \"/\"

shape Ack
  ok: boolean

event client go(tag: string)
send server ping(): Ack

component Root
  resource headline: enum<\"calm\", \"sleep\"> = assigned(\"headline\")
  mutation m: Ack  then done

  on go
    open_home
  action open_home(tag: string)
    nav = push(nav, path(\"home\"))
  task evening  when true
    after(next 18:00, refetch)
  task delayed_ping  when true
    after(5s, send_srv_mut)
  action refetch
    refresh headline
  action send_srv_mut
    send m = ping()
  action done
    exit
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (pd_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", param_deferred_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "param-deferred", version: 1 },
        )
        .expect("param-deferred compiles");
        let pd_bytes = encode_plan(pd_plan.tables()).expect("encode param-deferred");
        let (mut s_pd, _) = Session::open(&pd_bytes).expect("open param-deferred");
        s_pd.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_pd.start_entry_server_reads_ready(0),
            Some(true),
            "parameterized entry with deferred `after(next 18:00, refetch)` must report ready = true"
        );

        // 23. Restored standalone checkpoint with a keyed `Change` task that
        //     changes its own key on its 1st firing (staying Armed at `saved_now`)
        //     and activates a server read on its 2nd firing at `saved_now + 1`
        //     must report ready = false.
        let rearmed_change_pr = "\
routes nav
  home \"/\"

event client go()
source server fetch(k: string): string

component Root
  state stage: number = 0  persist
  state ask: boolean = false  persist
  resource r: string = fetch(\"k\")  when ask

  on go
    open
  action open
    nav = push(nav, path(\"home\"))
  task rearm_task  when stage < 2  key=stage
    change(advance)
  action advance
    if stage == 0
      stage = 1
    else
      ask = true
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (ra_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", rearmed_change_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "rearmed-change", version: 1 },
        )
        .expect("rearmed-change compiles");
        let ra_bytes = encode_plan(ra_plan.tables()).expect("encode rearmed-change");
        let (mut s_ra1, _) = Session::open_standalone(&ra_bytes).expect("open rearm 1");
        s_ra1.delivery().unwrap().start("go", 200).expect("initial start fires stage 0 -> 1");
        let ra_disk = s_ra1.disk().expect("save rearm disk");
        let (mut s_ra2, _) = Session::open_standalone(&ra_bytes).expect("open rearm 2");
        s_ra2.restore(&ra_disk).expect("restore rearm disk");
        assert_eq!(
            s_ra2.start_entry_server_reads_ready(0),
            Some(false),
            "restored checkpoint with rearmed keyed Change task activating server read must report ready = false"
        );
        assert_eq!(
            s_ra2.delivery().unwrap().start("go", 201),
            Err(Status::ServerUnavailable),
            "starting at saved_now + 1 fires rearmed task and refuses server read in standalone"
        );

        // 24. `AfterMoment(100)` refresh task guarded by a true flag followed by
        //     a `Change` task clearing that flag must report ready = false;
        //     an `AfterMoment(100)` refresh task guarded by literal `false`
        //     must still report ready = true.
        let mut b_am_disarm = Builder::new("app", "after-moment-disarm", 1);
        let str_ad = b_am_disarm.text();
        let bool_ad = b_am_disarm.boolean();
        let flag_ad = b_am_disarm.slot("flag", bool_ad, |e| {
            e.boolean(true);
        });
        let src_ad = b_am_disarm.declare_source("assigned", &[("name", str_ad)], Place::Server, str_ad);
        let r_ad = b_am_disarm.read("headline", src_ad, 1, |e| {
            e.text("headline");
        });
        let c_ad = b_am_disarm.component("Home");
        let rt_ad = b_am_disarm.route("home", c_ad, primer_plan::Presentation::Push);
        let act_open_ad = b_am_disarm.action("open", &[], &[], |e| {
            e.go(rt_ad, false);
        });
        let act_refetch_ad = b_am_disarm.action("refetch", &[], &[], |e| {
            e.refresh(r_ad);
        });
        let act_clear_ad = b_am_disarm.action("clear", &[], &[flag_ad], |e| {
            e.boolean(false).store(flag_ad);
        });
        b_am_disarm.task(
            "due_refetch",
            |e| {
                e.slot(flag_ad);
            },
            primer_plan::TaskSchedule::AfterMoment(&|e| {
                e.moment(100).some();
            }),
            act_refetch_ad,
        );
        b_am_disarm.task(
            "disarm_flag",
            |e| {
                e.slot(flag_ad);
            },
            primer_plan::TaskSchedule::Change,
            act_clear_ad,
        );
        let e_ad = b_am_disarm.entry(act_open_ad, &[]);
        b_am_disarm.entry_on_event(e_ad, Place::Client, "go");
        let ad_plan = Plan::load(
            b_am_disarm.finish(),
            &Provides::nothing().performing([("assigned", Place::Server)]),
        )
        .expect("after-moment-disarm loads");
        let ad_bytes = encode_plan(ad_plan.tables()).expect("encode after-moment-disarm");
        let (mut s_ad, _) = Session::open(&ad_bytes).expect("open after-moment-disarm");
        s_ad.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_ad.start_entry_server_reads_ready(0),
            Some(false),
            "AfterMoment(100) refresh task disarmed later by a Change task must report ready = false"
        );

        let mut b_am_false = Builder::new("app", "after-moment-false", 1);
        let str_af = b_am_false.text();
        let src_af = b_am_false.declare_source("assigned", &[("name", str_af)], Place::Server, str_af);
        let r_af = b_am_false.read("headline", src_af, 1, |e| {
            e.text("headline");
        });
        let c_af = b_am_false.component("Home");
        let rt_af = b_am_false.route("home", c_af, primer_plan::Presentation::Push);
        let act_open_af = b_am_false.action("open", &[], &[], |e| {
            e.go(rt_af, false);
        });
        let act_refetch_af = b_am_false.action("refetch", &[], &[], |e| {
            e.refresh(r_af);
        });
        b_am_false.task(
            "never_due",
            |e| {
                e.boolean(false);
            },
            primer_plan::TaskSchedule::AfterMoment(&|e| {
                e.moment(100).some();
            }),
            act_refetch_af,
        );
        let e_af = b_am_false.entry(act_open_af, &[]);
        b_am_false.entry_on_event(e_af, Place::Client, "go");
        let af_plan = Plan::load(
            b_am_false.finish(),
            &Provides::nothing().performing([("assigned", Place::Server)]),
        )
        .expect("after-moment-false loads");
        let af_bytes = encode_plan(af_plan.tables()).expect("encode after-moment-false");
        let (mut s_af, _) = Session::open(&af_bytes).expect("open after-moment-false");
        s_af.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_af.start_entry_server_reads_ready(0),
            Some(true),
            "AfterMoment(100) refresh task with `when false` must report ready = true"
        );

        // 25. Clock-dependent `Instr::Exit` in entry action (`if now < 100 { exit }`)
        //     preventing an unconditional `Change` refresh task at probe time 0
        //     must report ready = false.
        let mut b_act_exit = Builder::new("app", "clock-action-exit", 1);
        let str_ae = b_act_exit.text();
        let src_ae = b_act_exit.declare_source("assigned", &[("name", str_ae)], Place::Server, str_ae);
        let r_ae = b_act_exit.read("headline", src_ae, 1, |e| {
            e.text("headline");
        });
        let act_ae = b_act_exit.action("maybe_exit", &[], &[], |e| {
            let l_after = e.label();
            e.now().moment(100).less().jump_if_false(l_after);
            e.exit();
            e.place(l_after);
        });
        let act_ref_ae = b_act_exit.action("refetch", &[], &[], |e| {
            e.refresh(r_ae);
        });
        b_act_exit.task(
            "always_refetch",
            |e| {
                e.boolean(true);
            },
            primer_plan::TaskSchedule::Change,
            act_ref_ae,
        );
        let e_ae = b_act_exit.entry(act_ae, &[]);
        b_act_exit.entry_on_event(e_ae, Place::Client, "go");
        let ae_plan = Plan::load(
            b_act_exit.finish(),
            &Provides::nothing().performing([("assigned", Place::Server)]),
        )
        .expect("clock-action-exit loads");
        let ae_bytes = encode_plan(ae_plan.tables()).expect("encode clock-action-exit");
        let (mut s_ae, _) = Session::open(&ae_bytes).expect("open clock-action-exit");
        s_ae.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_ae.start_entry_server_reads_ready(0),
            Some(false),
            "clock-dependent `Instr::Exit` gating a Change refresh task must report ready = false"
        );

        // 26. With a UTC clock installed, a server read guarded by comparing
        //     `next 00:01` against a fixed moment must report ready = false.
        struct UtcMinuteClock;
        impl Clock for UtcMinuteClock {
            fn next_time_of_day(&self, now: Moment, _hour: u8, minute: u8) -> Option<Moment> {
                let day = 86_400_000i64;
                let target = i64::from(minute) * 60_000;
                let base = now.0.div_euclid(day) * day + target;
                Some(Moment(if base > now.0 { base } else { base + day }))
            }
        }
        let mut b_tod_guard = Builder::new("app", "tod-resource-guard", 1);
        let str_tg = b_tod_guard.text();
        let mom_tg = b_tod_guard.moment();
        let res_tg = b_tod_guard.resource("next 00:01", mom_tg, Place::Client, true);
        let src_tg = b_tod_guard.declare_source("fetch", &[("k", str_tg)], Place::Server, str_tg);
        let r_tg = b_tod_guard.read("r", src_tg, 1, |e| {
            e.text("k");
        });
        b_tod_guard.read_when(r_tg, |e| {
            e.resource(res_tg).moment(60_000).some().not_equal();
        });
        let c_tg = b_tod_guard.component("Home");
        let rt_tg = b_tod_guard.route("home", c_tg, primer_plan::Presentation::Push);
        let act_tg = b_tod_guard.action("open", &[], &[], |e| {
            e.go(rt_tg, false);
        });
        let e_tg = b_tod_guard.entry(act_tg, &[]);
        b_tod_guard.entry_on_event(e_tg, Place::Client, "go");
        let tg_plan = Plan::load(
            b_tod_guard.finish(),
            &Provides::nothing().performing([("fetch", Place::Server)]),
        )
        .expect("tod-resource-guard loads");
        let tg_bytes = encode_plan(tg_plan.tables()).expect("encode tod-resource-guard");
        let (mut s_tg, _) = Session::open(&tg_bytes).expect("open tod-resource-guard");
        s_tg.delivery().unwrap().clock(Box::new(UtcMinuteClock), 0).expect("set clock");
        assert_eq!(
            s_tg.start_entry_server_reads_ready(0),
            Some(false),
            "read guarded by non-overridden `next HH:MM` resource with a clock installed must report ready = false"
        );

        // 27. Transient refresh of a held, active server read later disabled by
        //     a `when pending(read)` task must report ready = false.
        let mut b_tref = Builder::new("app", "transient-refresh", 1);
        let str_tr = b_tref.text();
        let bool_tr = b_tref.boolean();
        let on_tr = b_tref.slot("on", bool_tr, |e| {
            e.boolean(true);
        });
        let src_tr = b_tref.declare_source("assigned", &[("name", str_tr)], Place::Server, str_tr);
        let r_tr = b_tref.read("headline", src_tr, 1, |e| {
            e.text("headline");
        });
        b_tref.read_when(r_tr, |e| {
            e.slot(on_tr);
        });
        let act_tr = b_tref.action("refetch", &[], &[], |e| {
            e.refresh(r_tr);
        });
        let act_off_tr = b_tref.action("disable", &[], &[on_tr], |e| {
            e.boolean(false).store(on_tr);
        });
        b_tref.task(
            "disable_when_pending",
            |e| {
                e.read_pending(r_tr);
            },
            primer_plan::TaskSchedule::Change,
            act_off_tr,
        );
        let e_tr = b_tref.entry(act_tr, &[]);
        b_tref.entry_on_event(e_tr, Place::Client, "go");
        let tr_plan = Plan::load(
            b_tref.finish(),
            &Provides::nothing().performing([("assigned", Place::Server)]),
        )
        .expect("transient-refresh loads");
        let tr_bytes = encode_plan(tr_plan.tables()).expect("encode transient-refresh");
        let (mut s_tr, _) = Session::open(&tr_bytes).expect("open transient-refresh");
        s_tr.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_tr.start_entry_server_reads_ready(0),
            Some(false),
            "transient refresh of a held active server read disabled by `when pending(read)` must report ready = false"
        );

        // 28. Conditional client source taking a server fact (`Fact`) as an
        //     argument, enabled by the entry action and disabled by a
        //     `when pending(check)` task, must report ready = false before any
        //     server answer.
        let mut b_tcf = Builder::new("app", "transient-cond-fact", 1);
        let num_tcf = b_tcf.number();
        let bool_tcf = b_tcf.boolean();
        let fact_tcf = b_tcf.fact("go_count", num_tcf, primer_plan::Value::number(0.0).unwrap());
        let active_tcf = b_tcf.slot("active", bool_tcf, |e| {
            e.boolean(false);
        });
        let src_tcf = b_tcf.declare_source("check_count", &[("n", num_tcf)], Place::Client, bool_tcf);
        let r_tcf = b_tcf.read("check", src_tcf, 1, |e| {
            e.fact(fact_tcf);
        });
        b_tcf.read_when(r_tcf, |e| {
            e.slot(active_tcf);
        });
        let c_tcf = b_tcf.component("Home");
        let rt_tcf = b_tcf.route("home", c_tcf, primer_plan::Presentation::Push);
        let act_open_tcf = b_tcf.action("open", &[], &[active_tcf], |e| {
            e.boolean(true).store(active_tcf).go(rt_tcf, false);
        });
        let act_dis_tcf = b_tcf.action("disable", &[], &[active_tcf], |e| {
            e.boolean(false).store(active_tcf);
        });
        b_tcf.task(
            "hide_when_pending",
            |e| {
                e.read_pending(r_tcf);
            },
            primer_plan::TaskSchedule::Change,
            act_dis_tcf,
        );
        let e_tcf = b_tcf.entry(act_open_tcf, &[]);
        b_tcf.entry_on_event(e_tcf, Place::Client, "go");
        let tcf_plan = Plan::load(
            b_tcf.finish(),
            &Provides::nothing().performing([("check_count", Place::Client)]),
        )
        .expect("transient-cond-fact loads");
        let tcf_bytes = encode_plan(tcf_plan.tables()).expect("encode transient-cond-fact");
        let (s_tcf, _) = Session::open(&tcf_bytes).expect("open transient-cond-fact");
        assert_eq!(
            s_tcf.start_entry_server_reads_ready(0),
            Some(false),
            "transient activation of a conditional client read using a server fact must report ready = false before server answer"
        );

        // 29. Server read guarded by an initially-false slot never written by
        //     startup, with `now > 100` in its argument, must report ready = true.
        let mut b_inact_clk = Builder::new("app", "inactive-clock-arg", 1);
        let bool_ic = b_inact_clk.boolean();
        let str_ic = b_inact_clk.text();
        let en_ic = b_inact_clk.slot("enabled", bool_ic, |e| {
            e.boolean(false);
        });
        let src_ic = b_inact_clk.declare_source("fetch", &[("late", bool_ic)], Place::Server, str_ic);
        let r_ic = b_inact_clk.read("r", src_ic, 1, |e| {
            e.now().moment(100).greater();
        });
        b_inact_clk.read_when(r_ic, |e| {
            e.slot(en_ic);
        });
        let c_ic = b_inact_clk.component("Home");
        let rt_ic = b_inact_clk.route("home", c_ic, primer_plan::Presentation::Push);
        let act_ic = b_inact_clk.action("open", &[], &[], |e| {
            e.go(rt_ic, false);
        });
        let e_ic = b_inact_clk.entry(act_ic, &[]);
        b_inact_clk.entry_on_event(e_ic, Place::Client, "go");
        let ic_plan = Plan::load(
            b_inact_clk.finish(),
            &Provides::nothing().performing([("fetch", Place::Server)]),
        )
        .expect("inactive-clock-arg loads");
        let ic_bytes = encode_plan(ic_plan.tables()).expect("encode inactive-clock-arg");
        let (s_ic, _) = Session::open(&ic_bytes).expect("open inactive-clock-arg");
        assert_eq!(
            s_ic.start_entry_server_reads_ready(0),
            Some(true),
            "provably inactive server read with `now > 100` in arguments must report ready = true"
        );

        // 30. Action containing BOTH `opened_at = now` AND `if pending(headline) { refresh headline }`
        //     must report ready = true when `headline` is held.
        let mut b_mixed_clk = Builder::new("app", "unrelated-now-with-conditional-refresh", 1);
        let str_mc = b_mixed_clk.text();
        let mom_mc = b_mixed_clk.moment();
        let opened_mc = b_mixed_clk.slot("opened_at", mom_mc, |e| {
            e.moment(0);
        });
        let src_mc = b_mixed_clk.declare_source("assigned", &[("name", str_mc)], Place::Server, str_mc);
        let r_mc = b_mixed_clk.read("headline", src_mc, 1, |e| {
            e.text("headline");
        });
        let c_mc = b_mixed_clk.component("Home");
        let rt_mc = b_mixed_clk.route("home", c_mc, primer_plan::Presentation::Push);
        let act_mc = b_mixed_clk.action("open", &[], &[opened_mc], |e| {
            let l_done = e.label();
            e.now().store(opened_mc);
            e.read_pending(r_mc).jump_if_false(l_done);
            e.refresh(r_mc);
            e.place(l_done).go(rt_mc, false);
        });
        let e_mc = b_mixed_clk.entry(act_mc, &[]);
        b_mixed_clk.entry_on_event(e_mc, Place::Client, "go");
        let mc_plan = Plan::load(
            b_mixed_clk.finish(),
            &Provides::nothing().performing([("assigned", Place::Server)]),
        )
        .expect("unrelated-now-with-conditional-refresh loads");
        let mc_bytes = encode_plan(mc_plan.tables()).expect("encode unrelated-now-with-conditional-refresh");
        let (mut s_mc, _) = Session::open(&mc_bytes).expect("open unrelated-now-with-conditional-refresh");
        s_mc.delivery().unwrap().answer(&sleep_wire).expect("deliver sleep");
        assert_eq!(
            s_mc.start_entry_server_reads_ready(0),
            Some(true),
            "`opened_at = now` alongside skipped `if pending(headline) {{ refresh headline }}` must report ready = true"
        );

        // 31. Restored standalone checkpoint with a literal-false server read
        //     and an unrelated delayed UI timer (`after(5s, update_ui)`) must
        //     report ready = true both before saving and after restoring.
        let restored_ui_timer_pr = "\
routes nav
  home \"/\"

event client go()
source server check_username(name: string): boolean

component Root
  state banner: boolean = false
  resource check: boolean = check_username(\"alice\")  when false

  on go
    open
  action open
    nav = push(nav, path(\"home\"))
  task show_banner  when true
    after(5s, set_banner)
  action set_banner
    banner = true
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\"
";
        let (rut_plan, _, _) = primer_compile::compile_with_scene(
            &[("main.pr", restored_ui_timer_pr)],
            "main",
            &primer_compile::Header { app: "app", experience: "restored-ui-timer", version: 1 },
        )
        .expect("restored-ui-timer compiles");
        let rut_bytes = encode_plan(rut_plan.tables()).expect("encode restored-ui-timer");
        let (mut s_rut1, _) = Session::open_standalone(&rut_bytes).expect("open restored-ui-timer 1");
        assert_eq!(
            s_rut1.start_entry_server_reads_ready(0),
            Some(true),
            "unrelated UI timer + inactive server read must report ready = true before saving"
        );
        s_rut1.delivery().unwrap().start("go", 100).expect("initial standalone start succeeds");
        let rut_disk = s_rut1.disk().expect("save restored-ui-timer disk");
        let (mut s_rut2, _) = Session::open_standalone(&rut_bytes).expect("open restored-ui-timer 2");
        s_rut2.restore(&rut_disk).expect("restore restored-ui-timer disk");
        assert_eq!(
            s_rut2.start_entry_server_reads_ready(0),
            Some(true),
            "restored standalone checkpoint with unrelated UI timer and inactive server read must report ready = true"
        );
        s_rut2.delivery().unwrap().start("go", 10_000).expect("start after UI timer deadline succeeds");
    }
}
