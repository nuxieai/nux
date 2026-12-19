//! Effects: what a step asks the host to do, in order. The list is closed.
//!
//! Every effect that leaves the machine and could be performed twice carries
//! an id that does not change on a repeat: a `note` by its [`NoteId`], a
//! `call` by its [`CallId`], a `present` and a `pop` by the route's
//! [`Instance`]. A told send joins the record's sends; on the client, a
//! client-placed told send also emits a fire-and-forget `call` (`awaited: false`).

use primer_plan::{ExternId, ObjectId, Place, Presentation, RegionId, RouteId, SlotId, StackRouteId, StrId, Value};

use crate::event::{Failure, Instance, Moment, Step};
use crate::fault::FaultCode;
use crate::record::RecordId;

/// Maximum number of imperative `Effect::Haptic` commands emitted in a single step.
pub const MAX_HAPTICS_PER_STEP: usize = 16;

/// Closed set of 11 built-in haptic presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HapticPreset {
    Selection,
    Light,
    Medium,
    Heavy,
    Soft,
    Rigid,
    Success,
    Warning,
    Error,
    Nudge,
    Buzz,
}

impl HapticPreset {
    pub const ALL: [HapticPreset; 11] = [
        HapticPreset::Selection,
        HapticPreset::Light,
        HapticPreset::Medium,
        HapticPreset::Heavy,
        HapticPreset::Soft,
        HapticPreset::Rigid,
        HapticPreset::Success,
        HapticPreset::Warning,
        HapticPreset::Error,
        HapticPreset::Nudge,
        HapticPreset::Buzz,
    ];

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "selection" => Some(Self::Selection),
            "light" => Some(Self::Light),
            "medium" => Some(Self::Medium),
            "heavy" => Some(Self::Heavy),
            "soft" => Some(Self::Soft),
            "rigid" => Some(Self::Rigid),
            "success" => Some(Self::Success),
            "warning" => Some(Self::Warning),
            "error" => Some(Self::Error),
            "nudge" => Some(Self::Nudge),
            "buzz" => Some(Self::Buzz),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Selection => "selection",
            Self::Light => "light",
            Self::Medium => "medium",
            Self::Heavy => "heavy",
            Self::Soft => "soft",
            Self::Rigid => "rigid",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Nudge => "nudge",
            Self::Buzz => "buzz",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Present this route as this instance.
    Present {
        route: RouteId,
        instance: Instance,
        presentation: Presentation,
    },
    /// Remove this presented instance.
    Pop { instance: Instance },
    /// Close whatever is presented.
    Dismiss { reason: Option<String> },
    /// The record has ended.
    End { reason: Ending },
    /// A line for the person's log.
    Note { kind: NoteKind, id: NoteId },
    /// Perform a send under this id, where its declaration runs. A send into
    /// a mutation or a source read waits for its reply (`awaited: true`); a
    /// bare client-placed told send emitted on the client is fire-and-forget
    /// (`awaited: false`) and expects no reply.
    Call {
        id: CallId,
        ext: ExternId,
        place: Place,
        arguments: Vec<Value>,
        awaited: bool,
    },
    /// A batch of writes to one presented instance's tree of the scene, in
    /// [`Write::rank`] order, top down within a kind. Only a client step
    /// emits one, and a property or input write only when its value is new.
    /// An instance that left on top of its native page gets one more, in
    /// the step it leaves, with only what reads whether the platform's
    /// controls are placed ([`crate::View::left`]).
    Scene { instance: Instance, writes: Vec<Write> },
    /// Send `wake` at this moment, or at none. Every step of a record that
    /// has not ended emits one, after everything but `save` and `hand over`.
    WakeAt { at: Option<Moment> },
    /// The slots saved as the person goes that this step changed. A step on
    /// a client that leaves a saved slot with a value other than the one it
    /// had when the step began emits one, after everything but `hand over`,
    /// a step that ends the record included. It lists each such slot in slot
    /// order with its new value, and carries the record's generation. A
    /// step on the server emits none. A host sends it to the server in order
    /// with everything else it says, and keeps it while there is no
    /// connection.
    Save { generation: u32, slots: Vec<(SlotId, Value)> },
    /// Step 13 (section 7). On a client: this copy has ended its Client
    /// Experience, so its ending is said; until it is said the client
    /// still has the copy and carries on with it. On the server: the record
    /// is offered to the person's clients, and the server keeps it. The last
    /// effect of every step that leaves the record so. The record does not
    /// change for it.
    HandOver,
    /// Cross-surface transition on a native client (`ios` / `android`):
    /// navigation crossed onto a `surface="web"` route, so the machine holds
    /// the native stack in waiting mode and asks the host to open the hosted
    /// web surface session carrying the route, its named path parameters, and
    /// all current `persist` slot values.
    OpenWebSurface {
        route: StackRouteId,
        params: Vec<(String, String)>,
        query: String,
        persisted_state: Vec<(SlotId, Value)>,
    },
    /// Ephemeral client haptic actuation emitted by an action's `haptic`
    /// statement. Never written to `record.sends` or the server outbox.
    Haptic {
        preset: HapticPreset,
        intensity: f32,
    },
}

impl Effect {
    pub fn name(&self) -> &'static str {
        match self {
            Effect::Present { .. } => "present",
            Effect::Pop { .. } => "pop",
            Effect::Dismiss { .. } => "dismiss",
            Effect::End { .. } => "end",
            Effect::Note { .. } => "note",
            Effect::Call { .. } => "call",
            Effect::Scene { .. } => "scene",
            Effect::WakeAt { .. } => "wake_at",
            Effect::Save { .. } => "save",
            Effect::HandOver => "hand_over",
            Effect::OpenWebSurface { .. } => "open_web_surface",
            Effect::Haptic { .. } => "haptic",
        }
    }
}

/// An engine object a command names: one the scene file holds, by the
/// plan's object (the driver finds where it is), or one made by command, by
/// the id its `Create` gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectRef {
    File(ObjectId),
    Id(u64),
}

/// A value a [`Write::SetId`] writes, as the engine's commands take it.
#[derive(Clone, Debug, PartialEq)]
pub enum CommandValue {
    Number(f32),
    Unsigned(u32),
    Bool(bool),
    /// 0xAARRGGBB.
    Color(u32),
    Text(String),
    Bytes(Vec<u8>),
    /// An object made by command, by its id.
    Id(u64),
    /// An asset of the scene file, by its name.
    Asset(String),
}

/// What a [`Write::Drop`] plays while the dropped element leaves: the
/// command-made `LinearAnimation` definition's id and the ids of its target
/// objects, in target-slot order (`KeyedObject::objectId`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropExit {
    pub definition: u64,
    pub targets: Vec<u64>,
}

/// One write of a `scene` effect: hiding and showing an arm the scene file
/// holds, rows by key, objects made, set and dropped by command, properties,
/// animator and script inputs, and triggers.
#[derive(Clone, Debug, PartialEq)]
pub enum Write {
    /// Hide the arm at `arm` of `region` of the instance at `at`.
    Hide { at: Vec<Step>, region: RegionId, arm: u32 },
    /// Reset what the engine holds under that arm: sent with a hide when the
    /// region resets, never for the hidden form.
    Reset { at: Vec<Step>, region: RegionId, arm: u32 },
    /// Remove the row `key` of the `for` `region`, and what is under it.
    Remove { at: Vec<Step>, region: RegionId, key: Value },
    /// Mount a new row `key` at the end of the `for` `region`.
    Mount { at: Vec<Step>, region: RegionId, key: Value },
    /// Move the row `key` of the `for` `region` to position `to`.
    Move { at: Vec<Step>, region: RegionId, key: Value, to: u32 },
    /// Show the arm at `arm` of `region` of the instance at `at`.
    Show { at: Vec<Step>, region: RegionId, arm: u32 },
    /// Take the box made by command with id `id`, and everything under it,
    /// out of the instance at `at`'s artboard, optionally playing `exit`
    /// while it leaves.
    Drop { at: Vec<Step>, id: u64, exit: Option<DropExit> },
    /// Make an object of `kind` (the engine's type key) with id `id` in the
    /// instance at `at`'s artboard, under `parent` (none for a parentless
    /// motion definition object), right after its child `after`, or first
    /// when `after` is none.
    Create { at: Vec<Step>, id: u64, kind: u16, parent: Option<ObjectRef>, after: Option<ObjectRef> },
    /// Move the layout box made by command with id `id` (and everything under
    /// it) under `parent`, right after its child `after`, or first when
    /// `after` is none. Its objects keep their ids and state.
    MoveId { at: Vec<Step>, id: u64, parent: ObjectRef, after: Option<ObjectRef> },
    /// Set the property `property` (the engine's key) of the object made by
    /// command with id `id`.
    SetId { at: Vec<Step>, id: u64, property: u16, value: CommandValue },
    /// Start a command-route time-based animation or animator `motion` playing
    /// `definition` on `targets` (an empty slot may be bound later with `Bind`).
    Play { at: Vec<Step>, motion: u64, definition: u64, targets: Vec<Option<ObjectRef>> },
    /// Start a command-route follow motion `motion` playing `definition` on
    /// `targets`, following `source` (or unconnected at progress 0 when `source`
    /// is none).
    PlayFollow { at: Vec<Step>, motion: u64, definition: u64, targets: Vec<ObjectRef>, source: Option<ObjectRef> },
    /// Bind target slot `slot` of a live command-route motion `motion` to `object`.
    Bind { at: Vec<Step>, motion: u64, slot: u32, object: ObjectRef },
    /// Rebind a live follow motion `motion` to `source` (or unbind when none).
    BindSource { at: Vec<Step>, motion: u64, source: Option<ObjectRef> },
    /// Write `value` to input `input` (the `CommandId` of a `StateMachine*`
    /// input part) of a live command-route animator `motion`.
    MotionInput { at: Vec<Step>, motion: u64, input: u64, value: CommandValue },
    /// Fire trigger `input` (the `CommandId` of a `StateMachineTrigger` part)
    /// on a live command-route animator `motion`.
    MotionFire { at: Vec<Step>, motion: u64, input: u64 },
    /// Stop a live command-route motion `motion`.
    End { at: Vec<Step>, motion: u64 },
    /// Put the command-built subtree rooted at `root` (and any playing
    /// `motions` owned by that subtree) to sleep (`asleep: true`) or wake it
    /// (`asleep: false`).
    Sleep { at: Vec<Step>, root: ObjectRef, asleep: bool, motions: Vec<u64> },
    /// Set the property `key` of `object` of the instance at `at`.
    Set { at: Vec<Step>, object: ObjectId, key: StrId, value: Value },
    /// Set the input `input` of the animator or script on `object`.
    Input { at: Vec<Step>, object: ObjectId, input: StrId, value: Value },
    /// Fire the trigger `trigger` on `object` of the scene file.
    Fire { at: Vec<Step>, object: ObjectId, trigger: StrId },
    /// Fire the trigger `trigger` on the object made by command with id `id`
    /// in the instance at `at`'s artboard.
    FireId { at: Vec<Step>, id: u64, trigger: StrId },
}

impl Write {
    /// Where the write goes in its batch: structure first, in the order
    /// hide, reset, remove, mount, move, show; then what is made by
    /// command, in the order drop, create, move by id, set by id, sleep, so
    /// a row or an arm mounted or shown in the same batch exists before
    /// anything is made in it, a parent or newly created anchor exists before
    /// an existing box or carried subtree moves into/after it, an object
    /// exists before it is set, and a row sleeps after any carried subtree
    /// has moved out of it; then property and
    /// input writes; then triggers. A batch is ordered by this, and within
    /// one kind top down.
    pub fn rank(&self) -> u8 {
        match self {
            Write::Hide { .. } => 0,
            Write::Reset { .. } => 1,
            Write::Remove { .. } => 2,
            Write::Mount { .. } => 3,
            Write::Move { .. } => 4,
            Write::Show { .. } => 5,
            Write::End { .. } => 6,
            Write::Drop { .. } => 7,
            Write::Create { .. } => 8,
            Write::MoveId { .. } => 9,
            Write::SetId { .. } => 10,
            Write::Play { .. } => 11,
            Write::PlayFollow { .. } => 12,
            Write::Bind { .. } => 13,
            Write::BindSource { .. } => 14,
            Write::MotionInput { .. } => 15,
            Write::MotionFire { .. } => 16,
            Write::Sleep { .. } => 17,
            Write::Set { .. } | Write::Input { .. } => 18,
            Write::Fire { .. } | Write::FireId { .. } => 19,
        }
    }

    /// Whether the write is one of what is made by command: a drop, a
    /// create, a move by id, a set by id, a motion command, or a sleep.
    /// A host carries those of one batch for one artboard instance together,
    /// as one batch of commands.
    pub fn is_command(&self) -> bool {
        matches!(
            self,
            Write::End { .. }
                | Write::Drop { .. }
                | Write::Create { .. }
                | Write::MoveId { .. }
                | Write::SetId { .. }
                | Write::Play { .. }
                | Write::PlayFollow { .. }
                | Write::Bind { .. }
                | Write::BindSource { .. }
                | Write::MotionInput { .. }
                | Write::MotionFire { .. }
                | Write::Sleep { .. }
        )
    }

    /// The path of the instance it is for.
    pub fn at(&self) -> &[Step] {
        match self {
            Write::Hide { at, .. }
            | Write::Reset { at, .. }
            | Write::Remove { at, .. }
            | Write::Mount { at, .. }
            | Write::Move { at, .. }
            | Write::Show { at, .. }
            | Write::End { at, .. }
            | Write::Drop { at, .. }
            | Write::Create { at, .. }
            | Write::MoveId { at, .. }
            | Write::SetId { at, .. }
            | Write::Play { at, .. }
            | Write::PlayFollow { at, .. }
            | Write::Bind { at, .. }
            | Write::BindSource { at, .. }
            | Write::MotionInput { at, .. }
            | Write::MotionFire { at, .. }
            | Write::Sleep { at, .. }
            | Write::Set { at, .. }
            | Write::Input { at, .. }
            | Write::Fire { at, .. }
            | Write::FireId { at, .. } => at,
        }
    }
}

/// Why a record ended. A person's record finishes, exits or faults; a
/// call's record, a record of a server program, also answers or fails,
/// and never exits.
#[derive(Clone, Debug, PartialEq)]
pub enum Ending {
    /// Nothing was left to do.
    Finished,
    /// An exit condition held, or an action asked for `exit`.
    Exited,
    /// A fault, with its code.
    Fault(FaultCode),
    /// A call's record answered its send with these fields, a record of
    /// the entry's answer type.
    Answered(Vec<Value>),
    /// A call the record made failed, and the record with it: nothing
    /// after that call ran.
    Failed(Failure),
    /// The step that took its `start` changed nothing: every slot holds its
    /// starting value, nothing is shown, waited on, armed or owed, and no
    /// send was told and no call asked for. The start did not happen: the
    /// step's one effect is this ending, with no note, and the host drops
    /// the record and takes it into the counts with `unstarted`, so it is
    /// never counted. Only in an Experience plan.
    Unstarted,
}

impl Ending {
    /// The stable text form: `finished`, `exited`, `answered`, `failed`,
    /// `unstarted`, or the fault's code.
    pub fn as_str(&self) -> &'static str {
        match self {
            Ending::Finished => "finished",
            Ending::Exited => "exited",
            Ending::Fault(code) => code.as_str(),
            Ending::Answered(_) => "answered",
            Ending::Failed(_) => "failed",
            Ending::Unstarted => "unstarted",
        }
    }
}

/// The kind of a `note`. The list is closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    Started,
    Shown,
    Ended,
}

impl NoteKind {
    pub fn name(self) -> &'static str {
        match self {
            NoteKind::Started => "started",
            NoteKind::Shown => "shown",
            NoteKind::Ended => "ended",
        }
    }
}

/// An id made from the record's id, its generation and a number from its
/// counter, so the same step on the same record always makes the same id: a
/// note's, a call's or a send's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id {
    pub record: RecordId,
    pub generation: u32,
    pub counter: u64,
}

/// A note's id.
pub type NoteId = Id;

/// An extern call's id. An `answer` names its call by it.
pub type CallId = Id;

/// A send's id. The host says a send was delivered by it.
pub type SentId = Id;
