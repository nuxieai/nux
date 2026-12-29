//! Events: one thing that happened, with the moment it happened.
//!
//! The list of kinds is closed: `start`, `scene`, `closed`, `reply`,
//! `known`, `wake`, `arrive`, `environment`, `place`, `carried`,
//! `opened`, `navigate` and `refreshed`.

use primer_plan::{EngineEventId, EntryId, HandlerId, PlanName, ReadId, RegionId, SlotId, StackRouteId, Value};

use crate::effect::CallId;
use crate::known::KnownItem;
use crate::view::{Environment, Place};

/// A moment: whole milliseconds since the Unix epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Moment(pub i64);

impl Moment {
    /// The moment `ms` milliseconds later, held at the ends of the range.
    pub fn after(self, ms: i64) -> Moment {
        Moment(self.0.saturating_add(ms))
    }
}

/// Which side the host delivering an event is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Client,
    Server,
}

impl Side {
    pub fn name(self) -> &'static str {
        match self {
            Side::Client => "client",
            Side::Server => "server",
        }
    }
}

/// A presented route's instance number. Made from the record's counter, so
/// it stays the same for as long as the route is presented and is never
/// reused by the record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instance(pub u64);

impl primer_plan::compact_map::EncodedKey for Instance {
    type Raw = u64;
    #[inline]
    fn to_raw(self) -> u64 {
        self.0
    }
    #[inline]
    fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

/// One step of a path naming an instance under a presented one: a region
/// of the instance above it, and which of the region's arms (by position)
/// or which row of a `for` (by its key).
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub region: RegionId,
    pub key: Key,
}

/// Which instance of a region a step names.
#[derive(Clone, Debug, PartialEq)]
pub enum Key {
    /// The instance an `if`, its hidden form or a `match` shows, by the
    /// arm's position among the region's arms.
    Arm(u32),
    /// A row of a `for`, by its key.
    Row(Value),
}

/// What a `scene` event heard: a touch on a handled object, or another
/// engine event the plan asked to hear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Handler(HandlerId),
    Engine(EngineEventId),
}

/// An event, in its envelope. The envelope says what step 1 needs to tell
/// whether the event is for this record: the plan's name and the record's
/// generation. `now` is the only clock the machine has.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub now: Moment,
    pub side: Side,
    pub plan: PlanName,
    pub generation: u32,
    pub kind: EventKind,
}

/// What happened.
#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    /// An entry's trigger passed `begin`. `fields` are the trigger's fields,
    /// the arguments of the entry's `do` action.
    Start { entry: EntryId, fields: Vec<Value> },
    /// An engine event on an instance: the presented instance, then the
    /// path to the instance under it (empty for the presented one), for one
    /// of its component's `handlers` or `engine_events` rows, with the
    /// values it carried.
    Scene {
        instance: Instance,
        path: Vec<Step>,
        heard: Heard,
        values: Vec<Value>,
    },
    /// The person closed a presented component with a system gesture.
    Closed { instance: Instance },
    /// The reply to a send into a mutation: the answer's fields, or a
    /// failure. The machine never makes a failure itself; a host hands it
    /// one.
    Reply { call: CallId, reply: Reply },
    /// New values for resources and facts, `here` and `clear` among them,
    /// each with its moments as the host gave them.
    Known { items: Vec<KnownItem> },
    /// The moment the record asked for has come. Its `now` is that moment,
    /// even when the host delivers it late.
    Wake,
    /// The host that has just taken the record, its generation raised, says
    /// so, with what it holds of its own (`holders_items`): items as a
    /// `known` carries them, checked and learned as a `known`'s are, before
    /// anything owed or due is judged, once every holder-owned row is given
    /// back to its start (`Known::give_back_holders_own`). It runs no
    /// action: what is owed is settled by the steps after the action.
    /// `given` is what a copy is given beside the record: saved slots'
    /// values as the server has them, each with the moment it changed. Those
    /// that fit are laid on the record after the items, before anything
    /// owed or due is judged, and the rest held, never refusing the event;
    /// a task they switch on is armed from that moment.
    Arrive { items: Vec<KnownItem>, given: Vec<GivenValue> },
    /// The session's environment, whole, when any of it changed: the step
    /// takes it into the view and works out again only the bindings that
    /// read a field that changed. It runs no action.
    Environment { environment: Environment },
    /// Where one presented instance is shown, whole, when any of it
    /// changed (its insets, its size, or whether it is the top of its
    /// native page): the step takes it into that instance's part of the
    /// view and works out again only the bindings under it that read a
    /// field that changed. It runs no action. One for an instance not
    /// presented changes nothing, as a late `closed` does.
    Place { instance: Instance, place: Place },
    /// A `move` step between two pages began that carries one living
    /// instance of a `transferable` component from one use to another: the
    /// use it went into, by its presented instance and the path to it, and
    /// the use it came from, the same way. The view moves what it holds
    /// for the instance into the use it went into, and the use it came
    /// from starts again. The use it came from is under a presented
    /// instance, or one that left in the latest change of the stack
    /// ([`crate::View::left`]). For a client. It runs no action.
    Carried {
        into: Instance,
        into_path: Vec<Step>,
        from: Instance,
        from_path: Vec<Step>,
    },
    /// A client took a copy of the record and what was owed ran on it: the
    /// server's record is open (a Client Experience is open). For the
    /// server only, and only for a record that has started. It carries
    /// nothing and runs no action.
    Opened,
    /// An opened link's address, as the host has it: the path, then an
    /// optional `?query`, not percent-decoded, with no scheme or domain.
    /// For a client, and only for a record that has started. When it is
    /// taken ([`crate::takes`]) the root's `on navigate` line hears it: its
    /// action runs with the location the address matched
    /// ([`crate::matched`]), its query included, as its one value.
    Navigate { address: String },
    /// A host holds newer answers for reads the record has answered or
    /// asked, and hands them in, each with the arguments it answers: the
    /// reads are asked again and answered in this one step. Each answer
    /// for the arguments its read has now drops any ask out (its late
    /// reply then fails step 1, as after a `refresh`), settles a refresh
    /// owed and lands as a reply lands; one for arguments its read no
    /// longer has is skipped. The derives are worked out again once, over
    /// every answer, so nothing reads some new answers beside old ones. It
    /// runs no action.
    Refreshed { answers: Vec<ReadAnswer> },
    /// The host or session reports that the presentation for `instance` has
    /// settled on screen. Transitions `e.presented` from `false` to `true`
    /// and dispatches the route's `presentationend=` action if declared, at
    /// most once per mounted instance.
    PresentationEnd { instance: Instance },
    /// A hosted `surface="web"` session completed and returned to the native
    /// client carrying updated `persist` slots and a target default-surface
    /// route to push, replace, or navigate to on the router stack.
    WebSurfaceResume {
        route: StackRouteId,
        params: Vec<Value>,
        persisted_state: Vec<(SlotId, Value)>,
        mode: WebReturnMode,
    },
    /// The person closed the hosted `surface="web"` session without finishing:
    /// clears waiting mode and rolls back slots written by the transition step
    /// while leaving the held native route mounted.
    WebSurfaceCancel,
}

/// How [`EventKind::WebSurfaceResume`] applies the target native route to the
/// router stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebReturnMode {
    Push,
    Replace,
    Go,
}

/// One read's newer answer a host hands in ([`EventKind::Refreshed`]): the
/// read, the arguments the answer is for, in the order of its source's
/// parameters as an ask carries them, and the answer, as a reply to that
/// ask would carry it.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadAnswer {
    pub read: ReadId,
    pub arguments: Vec<Value>,
    pub reply: Reply,
}

impl EventKind {
    pub fn name(&self) -> &'static str {
        match self {
            EventKind::Start { .. } => "start",
            EventKind::Scene { .. } => "scene",
            EventKind::Closed { .. } => "closed",
            EventKind::Reply { .. } => "reply",
            EventKind::Known { .. } => "known",
            EventKind::Wake => "wake",
            EventKind::Arrive { .. } => "arrive",
            EventKind::Environment { .. } => "environment",
            EventKind::Place { .. } => "place",
            EventKind::Carried { .. } => "carried",
            EventKind::Opened => "opened",
            EventKind::Navigate { .. } => "navigate",
            EventKind::Refreshed { .. } => "refreshed",
            EventKind::PresentationEnd { .. } => "presentationend",
            EventKind::WebSurfaceResume { .. } => "web_surface_resume",
            EventKind::WebSurfaceCancel => "web_surface_cancel",
        }
    }
}

/// A value a copy is given beside the record: a slot the plan saves, its
/// value as the server has it, and the moment it changed on the device that
/// saved it. The record's own form of a saved slot is [`crate::Saved`]; this
/// is what an `arrive` carries.
#[derive(Clone, Debug, PartialEq)]
pub struct GivenValue {
    pub slot: SlotId,
    pub value: Value,
    pub changed: Moment,
}

/// What a send into a mutation got back: the fields of its extern's answer
/// type, or a failure.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Value(Vec<Value>),
    Failure(Failure),
}

/// Why a send into a mutation got no answer. The plan reads it as its
/// `Failure` shape: `code`, then `reason` and `message`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: FailureCode,
    /// For the program: a short stable word.
    pub reason: String,
    /// For the person: a sentence.
    pub message: String,
}

impl Failure {
    /// The failure a read takes for an answer that is not of its answer
    /// type: the code `shape`.
    pub fn shape() -> Failure {
        Failure {
            code: FailureCode::Shape,
            reason: "shape".to_owned(),
            message: "The answer is not of the type it is read as.".to_owned(),
        }
    }

    /// The failure a call of the server gets while the client has no
    /// connection: the code `offline`.
    pub fn offline() -> Failure {
        Failure {
            code: FailureCode::Offline,
            reason: "offline".to_owned(),
            message: "You're offline. Try again when you're connected.".to_owned(),
        }
    }

    /// The failure as the plan reads it, a record of the `Failure` shape
    /// `ty`: its code's word, a value of the shape's first field's enum,
    /// then its two texts. `None` for a type that is not that shape.
    pub fn value(&self, t: &primer_plan::Tables, ty: primer_plan::TypeId) -> Option<Value> {
        if !t.is_failure(ty) {
            return None;
        }
        Some(Value::Record(vec![Value::text(self.code.name()), Value::Text(self.reason.clone()), Value::Text(self.message.clone())]))
    }

    /// Its measure, as the value [`Failure::value`] makes. `None` past the
    /// size rule as a program reads it, inside a `some` (`failure(x)`), so
    /// a failure admitted can always be read.
    pub fn measure(&self) -> Option<primer_plan::Measure> {
        let measure = primer_plan::Measure::failure(self.code.name().len(), self.reason.len(), self.message.len());
        measure.admitted_inside_some().then_some(measure)
    }
}

/// A failure's code, read by a program as its word ([`FailureCode::name`],
/// one of [`primer_plan::FAILURE_CODES`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureCode {
    /// The host could not reach where the extern runs.
    Offline,
    /// No answer came in time.
    Timeout,
    /// The other side said no.
    Refused,
    /// An answer came that is not the answer type.
    Shape,
    /// Anything else.
    Error,
}

impl FailureCode {
    pub const ALL: [FailureCode; 5] = [
        FailureCode::Offline,
        FailureCode::Timeout,
        FailureCode::Refused,
        FailureCode::Shape,
        FailureCode::Error,
    ];

    pub fn name(self) -> &'static str {
        match self {
            FailureCode::Offline => "offline",
            FailureCode::Timeout => "timeout",
            FailureCode::Refused => "refused",
            FailureCode::Shape => "shape",
            FailureCode::Error => "error",
        }
    }

    /// Whether this transport/runtime failure code is eligible for declarative
    /// resource retry (`retry=backoff(...)`). `Refused` and `Shape` are always
    /// terminal (0 retries).
    pub const fn is_retryable(self) -> bool {
        matches!(
            self,
            FailureCode::Offline | FailureCode::Timeout | FailureCode::Error
        )
    }
}
