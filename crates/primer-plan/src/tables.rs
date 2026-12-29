//! The tables of a plan, as plain rows. [`Tables`] is a draft: anything can
//! be in it. [`crate::Plan::load`] checks a draft and is the only way to get
//! a plan.

use core::cmp::Ordering;

use crate::ids::{
    ActionId, ArmId, ComponentId, DataId, EngineEventId, EntryId, EnumValueId, ExitAnimationId, ExternId, FieldId, HandedId, HandlerId,
    MutationId, ReadId, RefreshId, RegionId, RouteId, RowId, Rows, SlotId, StackRouteId, StrId, SwipeControlId, TypeId, VariantFieldId,
    VariantId, WriteId, BindingId, ElementId, FollowId, FollowPartId, MotionId, MotionPartId,
};
use crate::flow::{
    AnchorRow, ArgumentRow, ArmPropFill, ArmPropRow, ArmRow, BindingRow, ComponentActionRow, ComponentRow, Does, EngineEventRow, EntryRow, EntryWaitReadRow,
    EventArgumentRow, ExitAnimationRow, ExitObjectRow, ExitRow, ExitTargetRow, Fill, HandedRow, HandlerRow, InputRow, On, OverlayRow, OwnSlotRow, PlanGoal, PropRow, PropType, RegionRow,
    DetentRow, PathParamRow, RoutePropRow, RouteRow, Router, Shows, StackPropRow, StackRouteRow, SwipeControlRow, SwipeSideRow, IslandRow,
    ObjectArmRow, BindingTargetRow, ConstantRow, ElementAt, ElementObjectRow, ElementRow, FaceRow, FaceSlotRow, SiteConstantRow, SiteTargetRow, FollowPartRow, FollowRow, FollowTargetRow,
    MotionInputRow, MotionPartRow, MotionRow, MotionTargetRow, MotionTriggerRow,
};
use crate::known::{FactRow, ResourceRow, TaskRow};
use crate::instr::{Code, Instr};
use crate::limits::{MAX_ENTRY_ID, MAX_VALUE_SIZE};
use crate::load::{Meter, Table};
use crate::load_router::router_types;
use crate::scene::{ComponentTransition, Hearing, SceneAsset, SharedElementRow};
use crate::value::{Plain, Value};

/// What the plan is and what it needs. The bytes add a magic and a format
/// version before these fields (see `bytes/header.rs`). The rest of the
/// format's header (digests, compiler identity, platforms, libraries) is not
/// built.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    /// The machine level the plan needs.
    pub level: u32,
    pub app: StrId,
    pub experience: StrId,
    /// The published version.
    pub version: u32,
    /// Whether the program ever needs the server (the machine spec's section
    /// 7): a client holding a record with nothing presented, no call
    /// unanswered and nothing owed hands it over only when this is set. The
    /// compiler works it out; the machine takes it as given.
    pub needs_server: bool,
    /// Which kind of program this is: the Experience a person's record
    /// runs, or the server program a call's record runs.
    pub kind: PlanKind,
}

/// The two kinds of program, each run by records of the one record type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlanKind {
    /// The Experience: the plan a phone gets, whose records are a person's.
    #[default]
    Experience,
    /// The server program: what the steps beneath each `send server` line
    /// compile to. It has no components, no routes and no scene; each entry
    /// answers a send, and each record is one call's, held only on the
    /// server. A client host refuses it at load.
    Server,
}

impl PlanKind {
    pub fn name(self) -> &'static str {
        match self {
            PlanKind::Experience => "experience",
            PlanKind::Server => "server",
        }
    }
}

/// A row of `types`.
#[derive(Clone, Debug, PartialEq)]
pub enum TypeKind {
    Number,
    Boolean,
    Text,
    Duration,
    Moment,
    /// Its values are these rows of `enum_values`, in order.
    Enum { values: Rows<EnumValueId> },
    /// Its fields are these rows of `fields`, in order. A value is a record.
    /// Optional human-readable `label` from `shape Name label="..."` (UNIV-7310).
    Shape { fields: Rows<FieldId>, label: Option<StrId> },
    List(TypeId),
    Optional(TypeId),
    /// A map keyed by an enum. A value is a record with one field per value of
    /// the key, in the text order of the key's words ([`Tables::map_keys`]).
    Map { key: TypeId, value: TypeId },
    /// A nominal tagged union (`enum Name`). Its variants are these rows of
    /// `variants`, in order. A value is a record `[Text(variant_name), ...fields]`.
    TaggedEnum { variants: Rows<VariantId> },
}

/// A row of `variants`: one variant of a tagged enum.
#[derive(Clone, Debug, PartialEq)]
pub struct VariantRow {
    pub enum_ty: TypeId,
    pub name: StrId,
    pub fields: Rows<VariantFieldId>,
}

/// A row of `variant_fields`: one payload field of a tagged enum variant.
#[derive(Clone, Debug, PartialEq)]
pub struct VariantFieldRow {
    pub variant: VariantId,
    pub name: StrId,
    pub ty: TypeId,
}

/// A row of `fields`: one field of a shape.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldRow {
    pub shape: TypeId,
    pub name: StrId,
    pub ty: TypeId,
    /// Optional human-readable label from `field: T label="..."` (UNIV-7310).
    pub label: Option<StrId>,
}

/// A row of `rules`: one rule a field of a shape holds its value to. A
/// field has at most one row of each kind, and the rows may be in any
/// order. What a rule means is [`crate::rules`]'s, and only its.
#[derive(Clone, Debug, PartialEq)]
pub struct RuleRow {
    pub field: FieldId,
    pub kind: RuleKind,
}

/// What a rule asks of a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RuleKind {
    /// The value is answered.
    Required,
    /// The text is of this form.
    Format(Format),
    /// The number, the text's length or the list's count is at least this.
    Least(f64),
    /// The number, the text's length or the list's count is at most this.
    Most(f64),
}

/// The forms a text can be held to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Email,
    Url,
    Tel,
}

impl Format {
    /// The name in a plan's text.
    pub fn name(self) -> &'static str {
        match self {
            Format::Email => "email",
            Format::Url => "url",
            Format::Tel => "tel",
        }
    }
}

/// A row of `enum_values`: one value of an enum.
#[derive(Clone, Debug, PartialEq)]
pub struct EnumValueRow {
    pub of: TypeId,
    pub name: StrId,
}

/// A row of `features`: one named feature the plan needs.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureRow {
    pub name: StrId,
}

/// A row of `slots`: a piece of root state. Component slots, and so the
/// owner column, arrive with components.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotRow {
    pub name: StrId,
    pub ty: TypeId,
    /// The starting value. It reads no state and stores nothing.
    pub start: Code,
    /// Whether the slot is part of the record.
    pub in_record: bool,
    /// Whether the slot is saved to the server as the person goes: a step on
    /// a client that changes it says so (the machine's `save` effect).
    pub saved: bool,
    /// Whether the author marked the slot `persist`, rather than the
    /// compiler saving it for a condition the server judges: a copy given
    /// while a Client Experience is open carries its value as the server
    /// last heard it, where a slot only the compiler saves is given as it
    /// stood at the opening. A slot marked so is also `saved`.
    pub persist: bool,
}

/// A row of `derives`: a computed value.
#[derive(Clone, Debug, PartialEq)]
pub struct DeriveRow {
    pub name: StrId,
    pub ty: TypeId,
    /// Reads slots and derives with a smaller row number; stores nothing.
    pub body: Code,
    /// Marked as a fact: a boolean whose last moment of becoming true the
    /// record keeps, so `since` can read it.
    pub fact: bool,
}

/// Where an action can run. An action "needs a client" exactly when its
/// home is `client`. The loader refuses an action whose body contains a `go`
/// or a call to a `runs client` extern unless its home is `client`; one
/// marked `client` that contains neither is accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Home {
    Client,
    Server,
    Either,
}

impl Home {
    pub fn name(self) -> &'static str {
        match self {
            Home::Client => "client",
            Home::Server => "server",
            Home::Either => "either",
        }
    }
}

/// A row of `actions`: a named change.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionRow {
    pub name: StrId,
    /// A shape type whose fields are the parameters, in order.
    pub params: TypeId,
    /// The slots it may store.
    pub writes: Rows<WriteId>,
    pub body: Code,
    pub home: Home,
}

impl ActionRow {
    /// Whether it needs a client: run or owe applies to it.
    pub fn needs_client(&self) -> bool {
        self.home == Home::Client
    }
}

/// A row of `writes`: one slot an action writes.
#[derive(Clone, Debug, PartialEq)]
pub struct WriteRow {
    pub action: ActionId,
    pub slot: SlotId,
}

/// Where an extern runs: the client or the server. Exactly one: a row with
/// no place, or with both, cannot be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Client,
    Server,
}

impl Place {
    pub const ALL: [Place; 2] = [Place::Client, Place::Server];

    /// The word the language uses after `runs`.
    pub fn name(self) -> &'static str {
        match self {
            Place::Client => "client",
            Place::Server => "server",
        }
    }
}

/// A row of `externs`: the declaration of a send going out, or of a source
/// a read asks.
///
/// A send is one of two kinds. One with an answer type is sent into a
/// mutation (`Instr::SendInto`), performed by the host where it runs, and
/// answered with a value of that shape or a failure. One with none is told
/// (`Instr::Send`): written to the record and delivered at the next report,
/// with no connection needed when it is made, and never answered. Its place
/// only says where the action that tells it runs.
///
/// A source is read-only: it changes nothing and is never told. In an
/// Experience plan it is asked only by a row of `reads`; a server program
/// has no reads, and there a step asks it into a mutation, as a send. It
/// is performed by the host where it runs and answered as a send into a
/// mutation is. It always has an answer type.
#[derive(Clone, Debug, PartialEq)]
pub struct ExternRow {
    pub name: StrId,
    /// A shape type whose fields are the parameters, in order.
    pub params: TypeId,
    pub place: Place,
    /// The type of its answer. A declaration sent into a mutation has one,
    /// a shape; a told one has none. A source may have any type, or none,
    /// when each read of it says the type of its answer
    /// ([`Tables::read_answer`]) and each step that asks it the type of
    /// what it holds ([`Tables::sent_answer`]).
    pub answer: Option<TypeId>,
    /// Whether it is a source: never told, and asked into a mutation only
    /// in a server program.
    pub source: bool,
    /// Who answers it. The machine does not read it; a host answers the
    /// name by it.
    pub by: AnsweredBy,
}

/// Maximum byte length of a `functions.<tool>.<fn>` segment (tool handle or
/// function name).
pub const MAX_FUNCTION_TARGET_SEGMENT_BYTES: usize = 64;

/// Structured target for a cloud extern declared with
/// `needs cloud, functions.<tool>.<fn>`, dispatched by the server host to an
/// App Tool backend function instead of an external App server.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FunctionTarget {
    pub tool_handle: String,
    pub function_name: String,
}

impl FunctionTarget {
    /// Whether `handle` is a valid `<tool>` segment in `functions.<tool>.<fn>`:
    /// 1..=64 ASCII bytes, starting with a lowercase letter (`a`–`z`),
    /// containing only lowercase letters, digits, `_`, or `-`, not ending with
    /// `-`, and never the reserved `"self"` workspace-tool alias.
    pub fn is_valid_tool_handle(handle: &str) -> bool {
        let bytes = handle.as_bytes();
        let Some(&first) = bytes.first() else {
            return false;
        };
        let Some(&last) = bytes.last() else {
            return false;
        };
        if bytes.len() > MAX_FUNCTION_TARGET_SEGMENT_BYTES
            || !first.is_ascii_lowercase()
            || last == b'-'
            || handle == "self"
        {
            return false;
        }
        bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    }

    /// Whether `name` is a valid `<fn>` segment in `functions.<tool>.<fn>`:
    /// 1..=64 ASCII bytes matching `^[a-z][a-z0-9_]{0,63}$`.
    pub fn is_valid_function_name(name: &str) -> bool {
        let bytes = name.as_bytes();
        let Some(&first) = bytes.first() else {
            return false;
        };
        if bytes.len() > MAX_FUNCTION_TARGET_SEGMENT_BYTES || !first.is_ascii_lowercase() {
            return false;
        }
        bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    }

    /// Parses a static `functions.<tool>.<fn>` domain capability identifier
    /// into a validated [`FunctionTarget`].
    pub fn parse_capability(capability_id: &str) -> Option<Self> {
        let rest = capability_id.strip_prefix("functions.")?;
        let (tool, function) = rest.split_once('.')?;
        if function.contains('.') {
            return None;
        }
        if !Self::is_valid_tool_handle(tool) || !Self::is_valid_function_name(function) {
            return None;
        }
        Some(Self {
            tool_handle: tool.to_owned(),
            function_name: function.to_owned(),
        })
    }

    /// Canonical `W54` capability identifier (`functions.<tool>.<fn>`).
    pub fn capability_id(&self) -> String {
        format!("functions.{}.{}", self.tool_handle, self.function_name)
    }
}

/// Who answers a declaration of `externs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnsweredBy {
    /// The app: its code on her phone for a `client` row, its own server
    /// for a `server` row. A line of the author's own with nothing beneath
    /// it.
    App,
    /// Nuxie's server runs the steps written beneath it. Only on a
    /// `server` row; in a server program, exactly the rows whose name an
    /// entry answers.
    Steps,
    /// A library Nuxie ships declares it, named by the path a `use` names
    /// it by, such as `nuxie/person`: the host answers by that library.
    Library(StrId),
    /// An App Tool backend function declared with `needs cloud, functions.<tool>.<fn>`.
    /// Only on a `server` row; the server host dispatches it to the App Tool's
    /// backend function rather than an external App server.
    Function { tool: StrId, function: StrId },
}

/// What a mutation does with a second send while one is out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Single-flight (default): a repeat send while one is pending is ignored
    /// cleanly, preserving the in-flight call and its answer/failure callbacks.
    Drop,
    /// `latest`: the newest wins — the send out before it is let go, and its
    /// answer is dropped when it comes. Its call is still performed.
    Newest,
    /// `queue`: sends wait their turn; each is made once the one before it is
    /// answered, or failed, and its `then`/`else` has run.
    Queue,
    /// `parallel`: every send is made at once; the last answer to arrive is
    /// what the place holds.
    Parallel,
}

impl Mode {
    /// The word the language uses, or `drop` for none written.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Drop => "drop",
            Mode::Newest => "latest",
            Mode::Queue => "queue",
            Mode::Parallel => "parallel",
        }
    }
}

/// A row of `mutations`: a place in the root an answer lands in. It reads
/// as an optional of its type: none before an answer, the answer after one.
#[derive(Clone, Debug, PartialEq)]
pub struct MutationRow {
    pub name: StrId,
    /// A shape type: the answer type of every declaration sent into it.
    pub ty: TypeId,
    pub mode: Mode,
    /// An action run once each time an answer lands (taking 0 params when
    /// `then_takes_value` is `false`, or 1 param of type `ty` when `true`).
    /// A `parallel` mutation has none.
    pub then: Option<ActionId>,
    /// Whether `then` receives the unwrapped landed answer as parameter 0.
    pub then_takes_value: bool,
    /// An action run once each time a send fails at the transport level
    /// (taking 0 params when `else_takes_failure` is `false`, or 1 param of
    /// type `Failure` when `true`). A `parallel` mutation has none.
    pub else_action: Option<ActionId>,
    /// Whether `else_action` receives the unwrapped `Failure` record as parameter 0.
    pub else_takes_failure: bool,
    /// The reads asked again each time an answer lands: rows of
    /// `refreshes` that are its own, each naming a read, in strictly
    /// ascending read order.
    pub refreshes: Rows<RefreshId>,
}

/// A row of `refreshes`: one read a mutation asks again when its answer
/// lands.
#[derive(Clone, Debug, PartialEq)]
pub struct RefreshRow {
    pub mutation: MutationId,
    pub read: ReadId,
}

/// Exponential backoff retry policy on a `resource` read:
/// `retry=backoff(<max_attempts>, base=<base_ms>, max=<max_ms>)`.
///
/// Bounds validated by compiler and loader:
/// - `1 <= max_attempts <= 10`
/// - `1 <= base_ms <= 60_000` (1ms..=60s)
/// - `base_ms <= max_ms <= 300_000` (base..=5m)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadRetry {
    pub max_attempts: u8,
    pub base_ms: i64,
    pub max_ms: i64,
}

impl ReadRetry {
    /// Whether all fields fall within the v1 literal bounds.
    pub const fn is_valid(self) -> bool {
        self.max_attempts >= crate::limits::MIN_RETRY_ATTEMPTS
            && self.max_attempts <= crate::limits::MAX_RETRY_ATTEMPTS
            && self.base_ms >= crate::limits::MIN_RETRY_BASE_MS
            && self.base_ms <= crate::limits::MAX_RETRY_BASE_MS
            && self.max_ms >= self.base_ms
            && self.max_ms <= crate::limits::MAX_RETRY_MAX_MS
    }

    /// Deterministic backoff delay in milliseconds for retry `attempt`
    /// (`1 <= attempt <= max_attempts`): `min(base_ms * 2^(attempt - 1), max_ms)`
    /// computed with saturating `i128` arithmetic.
    pub fn delay_ms(self, attempt: u8) -> i64 {
        let shift = u32::from(attempt.saturating_sub(1)).min(62);
        let factor = 1i128.checked_shl(shift).unwrap_or(i128::MAX);
        let scaled = i128::from(self.base_ms).saturating_mul(factor);
        let capped = scaled.min(i128::from(self.max_ms));
        i64::try_from(capped).unwrap_or(self.max_ms)
    }
}

/// A row of `reads`: a value of the root asked of a source. The record
/// keeps facts: the latest answer and the arguments it answers, the latest
/// failure and the arguments it failed for, the ask out and its arguments,
/// whether a refresh is owed, and any active backoff retry state. Whether
/// the read is current, pending or failed is worked out from those facts
/// and its `when` and arguments as they are, never kept. It reads as an
/// optional of its answer type ([`Tables::read_answer`]): none before an
/// answer.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadRow {
    pub name: StrId,
    /// A row of `externs` that is a source.
    pub source: ExternId,
    /// Gives a record of the source's parameters. Reads the root's state
    /// and what is known, worked out in each pass over the derives.
    pub arguments: Code,
    /// Gives a boolean: the read asks only while it holds. With none, it
    /// always does.
    pub when: Option<Code>,
    /// Where its `when` and arguments are worked out in a pass over the
    /// derives: after the first `position` derives and before the rest. The
    /// rows are in the order they are worked out, so positions never fall
    /// from one row to the next. Its bodies read only the derives and reads
    /// before it; a derive reads only reads before it.
    pub position: u32,
    /// Whether its answer is kept off the client between launches: a host
    /// keeps a read's last answer between launches unless it is set. The
    /// machine does not read it.
    pub transient: bool,
    /// The type of its answer, written here only when its source declares
    /// none: `resource headline: Headline = assigned("headline")`. Read
    /// through [`Tables::read_answer`], never alone.
    pub answer: Option<TypeId>,
    /// Optional declarative retry policy (`retry=backoff(...)`).
    pub retry: Option<ReadRetry>,
}

/// How an answer arrives from a host, by its type
/// ([`Tables::answer_parts`]): the values of a reply are a shape's fields,
/// in order, or the one value of any other type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnswerParts<'t> {
    Fields(&'t [FieldRow]),
    One(TypeId),
}

impl AnswerParts<'_> {
    /// The type of each value of the reply, in order.
    pub fn types(self) -> Vec<TypeId> {
        match self {
            AnswerParts::Fields(fields) => fields.iter().map(|field| field.ty).collect(),
            AnswerParts::One(ty) => vec![ty],
        }
    }

    /// The answer the values of a reply make: a record of a shape's fields,
    /// or the one value. `None` when there are not as many as it takes.
    /// Whether each is of its type is [`Tables::fits`]'s to judge.
    pub fn value(self, mut parts: Vec<Value>) -> Option<Value> {
        match self {
            AnswerParts::Fields(fields) => (parts.len() == fields.len()).then_some(Value::Record(parts)),
            AnswerParts::One(_) => {
                let one = parts.pop()?;
                parts.is_empty().then_some(one)
            }
        }
    }

    /// The values of a reply that carry `answer`, the inverse of
    /// [`AnswerParts::value`].
    pub fn parts(self, mut answer: Value) -> Option<Vec<Value>> {
        if let AnswerParts::One(_) = self {
            return Some(vec![answer]);
        }
        match &mut answer {
            Value::Record(fields) => Some(core::mem::take(fields)),
            _ => None,
        }
    }
}

/// A row of `prepared`: a read the server makes ahead of time, when it
/// prepares a person's data, so an Experience starts with its answer. The
/// read has no `when` and asks a `server` source; the rows are strictly
/// ascending by read. Which reads are listed is the compiler's rule. The
/// machine does not read it: making prepared reads, carrying their answers
/// and keeping them belong to the hosts.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedRow {
    pub read: ReadId,
}

/// The codes a failure carries, in the order of the `Failure` shape's code
/// enum: `offline`, `timeout`, `refused`, `shape`, `error`.
pub const FAILURE_CODES: [&str; 5] = ["offline", "timeout", "refused", "shape", "error"];

/// The words a resource's state is read as: `loading`, `ready`, `failed`.
pub const RESOURCE_STATES: [&str; 3] = ["loading", "ready", "failed"];

/// The rank of each of `words` in text order, the order of their UTF-16
/// code units: the order a map keyed by an enum holds its values in
/// ([`Tables::map_keys`]), which the compiler writes by too. Equal words
/// keep their order.
pub fn text_order<S: AsRef<str>>(words: &[S]) -> Vec<usize> {
    let mut sorted: Vec<usize> = (0..words.len()).collect();
    crate::compact_sort::sort_by(&mut sorted, |one, other| {
        let word = |at: &usize| words.get(*at).map_or("", AsRef::as_ref);
        word_cmp(word(one), word(other))
    });
    let mut ranks = vec![0; words.len()];
    for (rank, at) in sorted.into_iter().enumerate() {
        if let Some(slot) = ranks.get_mut(at) {
            *slot = rank;
        }
    }
    ranks
}

/// Two words in text order: by their UTF-16 code units. A comparison reads
/// no more of either than the shorter holds, and one unit past it.
fn word_cmp(one: &str, other: &str) -> Ordering {
    one.encode_utf16().cmp(other.encode_utf16())
}

/// How many comparisons a binary search of `count` rows makes at most:
/// the bits of `count`, and at least one.
pub(crate) fn search_steps(count: usize) -> usize {
    (usize::BITS.saturating_sub(count.leading_zeros()) as usize).max(1)
}

/// Every table and pool of a plan.
#[derive(Clone, Debug, PartialEq)]
pub struct Tables {
    pub header: Header,
    pub types: Vec<TypeKind>,
    pub fields: Vec<FieldRow>,
    /// The rules fields hold their values to. A server's plan and a
    /// client's slice carry the same rows.
    pub rules: Vec<RuleRow>,
    pub enum_values: Vec<EnumValueRow>,
    /// The rows of `enum_values` with each enum's own rows in the text
    /// order of their words ([`text_order`]), row for row beside that
    /// table, so an enum's range of `enum_values` is its range here too.
    /// Not in the plan's bytes: [`crate::Plan::load`] works it out once,
    /// charged to its meter, so whether a text is one of an enum's words is
    /// a binary search ([`Tables::fits`]) and a map's keys are read in
    /// order ([`Tables::map_keys`]). It holds 4 bytes for each row of
    /// `enum_values`. Empty in a draft that has not loaded, where no text
    /// is one of an enum's words.
    pub word_order: Vec<EnumValueId>,
    pub variants: Vec<VariantRow>,
    pub variant_fields: Vec<VariantFieldRow>,
    /// The rows of `variants` with each tagged enum's own rows in the text
    /// order of their names ([`text_order`]), row for row beside `variants`.
    /// Not in the plan's bytes: [`crate::Plan::load`] works it out once so
    /// [`Tables::find_variant`] and [`Tables::fits`] look up variants by
    /// binary search.
    pub variant_order: Vec<VariantId>,
    pub features: Vec<FeatureRow>,
    pub slots: Vec<SlotRow>,
    pub derives: Vec<DeriveRow>,
    pub actions: Vec<ActionRow>,
    pub writes: Vec<WriteRow>,
    pub components: Vec<ComponentRow>,
    pub props: Vec<PropRow>,
    pub component_slots: Vec<OwnSlotRow>,
    pub component_actions: Vec<ComponentActionRow>,
    pub bindings: Vec<BindingRow>,
    pub regions: Vec<RegionRow>,
    pub arms: Vec<ArmRow>,
    /// Each object that sits beneath an arm, and the nearest arm.
    pub object_arms: Vec<ObjectArmRow>,
    /// Created content: its elements, in order of component and then view
    /// order, each element's objects and each object's constants.
    pub elements: Vec<ElementRow>,
    pub element_objects: Vec<ElementObjectRow>,
    pub constants: Vec<ConstantRow>,
    /// The engine properties each binding whose object is made writes, in
    /// order of binding.
    pub binding_targets: Vec<BindingTargetRow>,
    /// Constant properties placed arms give their shown components' root
    /// objects, tiled by `ArmRow::site`.
    pub site_constants: Vec<SiteConstantRow>,
    /// Engine properties of placed child components' root objects written by
    /// bindings of the parent component, in order of binding.
    pub site_targets: Vec<SiteTargetRow>,
    /// One-shot exit animations played when made root elements are dropped,
    /// strictly ascending by element, with their parentless definition objects,
    /// those objects' constants, and their target slots.
    pub exit_animations: Vec<ExitAnimationRow>,
    pub exit_objects: Vec<ExitObjectRow>,
    pub exit_constants: Vec<ConstantRow>,
    pub exit_targets: Vec<ExitTargetRow>,
    /// Face tables for command-route `ValueKind::Face` targets, each naming a
    /// non-empty range of `face_slots`.
    pub faces: Vec<FaceRow>,
    /// Slots of `faces`, tiled in face order: weight range, slant, and font
    /// asset name in the string pool.
    pub face_slots: Vec<FaceSlotRow>,
    /// Command-route follow motions (`PlayFollow`/`BindSource`/`End`), in
    /// order of component.
    pub follows: Vec<FollowRow>,
    pub follow_parts: Vec<FollowPartRow>,
    pub follow_constants: Vec<ConstantRow>,
    pub follow_targets: Vec<FollowTargetRow>,
    /// Command-route time-based animations and animators
    /// (`Play`/`Bind`/`Input`/`End`), in order of component.
    pub motions: Vec<MotionRow>,
    pub motion_parts: Vec<MotionPartRow>,
    pub motion_constants: Vec<ConstantRow>,
    pub motion_targets: Vec<MotionTargetRow>,
    pub motion_inputs: Vec<MotionInputRow>,
    pub motion_triggers: Vec<MotionTriggerRow>,
    pub arm_props: Vec<ArmPropRow>,
    pub handed: Vec<HandedRow>,
    pub inputs: Vec<InputRow>,
    pub engine_events: Vec<EngineEventRow>,
    pub event_arguments: Vec<EventArgumentRow>,
    pub routes: Vec<RouteRow>,
    pub route_props: Vec<RoutePropRow>,
    /// The router, in a plan whose stack is a root slot: such a plan has no
    /// `routes`, and the six tables after this one hold its routes and the
    /// controls a swipe on its pages presses.
    pub router: Option<Router>,
    pub stack_routes: Vec<StackRouteRow>,
    pub path_params: Vec<PathParamRow>,
    pub detents: Vec<DetentRow>,
    pub stack_props: Vec<StackPropRow>,
    pub swipe_controls: Vec<SwipeControlRow>,
    pub swipe_sides: Vec<SwipeSideRow>,
    /// Each `input` a phone host draws as the platform's own field.
    pub islands: Vec<IslandRow>,
    /// Elements declaring `anchor="--name"` within a component.
    pub anchors: Vec<AnchorRow>,
    /// Anchored `overlay` elements within a component.
    pub overlays: Vec<OverlayRow>,
    pub handlers: Vec<HandlerRow>,
    pub arguments: Vec<ArgumentRow>,
    pub entries: Vec<EntryRow>,
    pub exits: Vec<ExitRow>,
    pub entry_wait_reads: Vec<EntryWaitReadRow>,
    /// The Experience's goal, if any.
    pub goal: Option<PlanGoal>,
    pub externs: Vec<ExternRow>,
    pub mutations: Vec<MutationRow>,
    pub refreshes: Vec<RefreshRow>,
    pub reads: Vec<ReadRow>,
    pub prepared: Vec<PreparedRow>,
    pub resources: Vec<ResourceRow>,
    pub facts: Vec<FactRow>,
    pub tasks: Vec<TaskRow>,
    /// The root's `on` event subscriptions, in source order.
    pub hearings: Vec<Hearing>,
    /// Scene assets referenced by this plan's views, in deterministic order.
    pub assets: Vec<SceneAsset>,
    /// Per-component transition metadata (`fade` and `custom` timing), sorted
    /// strictly ascending by component id.
    pub transitions: Vec<ComponentTransition>,
    /// Dynamic `shared-element=` declarations across components (including
    /// inside `for`/`if`/`match` and child components), sorted ascending by
    /// component id.
    pub shared_elements: Vec<SharedElementRow>,
    pub strings: Vec<String>,
    pub code: Vec<Instr>,
    pub data: Vec<Value>,
}

/// An entry of a plan that starts on an event: the side that starts it,
/// where the event is seen, and the event's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start<'a> {
    pub place: Place,
    pub event: &'a str,
}

/// The Experience's goal, read from a plan: the event name and its time
/// limit in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Goal<'a> {
    pub event: &'a str,
    pub within_ms: i64,
}

impl Tables {
    /// Empty tables with only `header` populated.
    pub(crate) fn empty(header: Header) -> Self {
        Self {
            header,
            types: Vec::new(),
            fields: Vec::new(),
            rules: Vec::new(),
            enum_values: Vec::new(),
            word_order: Vec::new(),
            variants: Vec::new(),
            variant_fields: Vec::new(),
            variant_order: Vec::new(),
            features: Vec::new(),
            slots: Vec::new(),
            derives: Vec::new(),
            actions: Vec::new(),
            writes: Vec::new(),
            components: Vec::new(),
            props: Vec::new(),
            component_slots: Vec::new(),
            component_actions: Vec::new(),
            bindings: Vec::new(),
            regions: Vec::new(),
            arms: Vec::new(),
            object_arms: Vec::new(),
            elements: Vec::new(),
            element_objects: Vec::new(),
            constants: Vec::new(),
            binding_targets: Vec::new(),
            site_constants: Vec::new(),
            site_targets: Vec::new(),
            exit_animations: Vec::new(),
            exit_objects: Vec::new(),
            exit_constants: Vec::new(),
            exit_targets: Vec::new(),
            faces: Vec::new(),
            face_slots: Vec::new(),
            follows: Vec::new(),
            follow_parts: Vec::new(),
            follow_constants: Vec::new(),
            follow_targets: Vec::new(),
            motions: Vec::new(),
            motion_parts: Vec::new(),
            motion_constants: Vec::new(),
            motion_targets: Vec::new(),
            motion_inputs: Vec::new(),
            motion_triggers: Vec::new(),
            arm_props: Vec::new(),
            handed: Vec::new(),
            inputs: Vec::new(),
            engine_events: Vec::new(),
            event_arguments: Vec::new(),
            routes: Vec::new(),
            route_props: Vec::new(),
            router: None,
            stack_routes: Vec::new(),
            path_params: Vec::new(),
            detents: Vec::new(),
            stack_props: Vec::new(),
            swipe_controls: Vec::new(),
            swipe_sides: Vec::new(),
            islands: Vec::new(),
            anchors: Vec::new(),
            overlays: Vec::new(),
            handlers: Vec::new(),
            arguments: Vec::new(),
            entries: Vec::new(),
            exits: Vec::new(),
            entry_wait_reads: Vec::new(),
            goal: None,
            externs: Vec::new(),
            mutations: Vec::new(),
            refreshes: Vec::new(),
            reads: Vec::new(),
            prepared: Vec::new(),
            resources: Vec::new(),
            facts: Vec::new(),
            tasks: Vec::new(),
            hearings: Vec::new(),
            assets: Vec::new(),
            transitions: Vec::new(),
            shared_elements: Vec::new(),
            strings: Vec::new(),
            code: Vec::new(),
            data: Vec::new(),
        }
    }

    /// The Experience's goal, if the plan declares one.
    pub fn goal(&self) -> Option<Goal<'_>> {
        let goal = self.goal?;
        Some(Goal {
            event: self.string(goal.event).unwrap_or_default(),
            within_ms: goal.within_ms,
        })
    }

    /// Every entry that starts on an event, in the plan's order of
    /// entries: what a host asks to know whether an event it saw starts a
    /// record of this plan.
    pub fn starts(&self) -> Vec<Start<'_>> {
        self.entries
            .iter()
            .filter_map(|entry| match entry.on {
                On::Event(name) => Some(Start { place: entry.starts, event: self.string(name).unwrap_or_default() }),
                On::Becomes(_) | On::BecomesNot(_) | On::Api | On::Rest(_) => None,
            })
            .collect()
    }

    /// Whether this plan declares any hosted web surface: at least one
    /// `surface="web"` stack route or an `event web` entry.
    pub fn has_web_surface(&self) -> bool {
        self.stack_routes.iter().any(|route| route.surface == crate::flow::RouteSurface::Web)
            || self.entries.iter().any(|entry| entry.entry_surface == crate::flow::EntrySurface::Web)
    }

    /// The hosted web entry event name (`event web <name>`), if any.
    pub fn web_entry_event(&self) -> Option<&str> {
        self.entries.iter().find_map(|entry| {
            if entry.entry_surface != crate::flow::EntrySurface::Web {
                return None;
            }
            match entry.on {
                On::Event(name) => self.string(name),
                On::Becomes(_) | On::BecomesNot(_) | On::Api | On::Rest(_) => None,
            }
        })
    }

    /// Names of all `surface="web"` routes, in stack route table order.
    pub fn web_routes(&self) -> Vec<&str> {
        self.stack_routes
            .iter()
            .filter(|route| route.surface == crate::flow::RouteSurface::Web)
            .filter_map(|route| self.string(route.name))
            .collect()
    }

    /// Names of default-surface (native) routes that have an outgoing
    /// transition to at least one `surface="web"` route (directly via action
    /// fills, through a mutation's `then`, or by writing state that triggers a
    /// task pushing a web route), in stack route table order.
    pub fn native_to_web_transitions(&self) -> Vec<&str> {
        use crate::flow::{Fill, RouteSurface};
        use crate::instr::{Instr, RouterOp};

        let has_web_route = self.stack_routes.iter().any(|route| route.surface == RouteSurface::Web);
        if !has_web_route || self.stack_routes.is_empty() {
            return Vec::new();
        }

        let is_web_path = |instr: &Instr| {
            matches!(
                instr,
                Instr::Router(RouterOp::Path { route, count: _ })
                    if self
                        .stack_routes
                        .get(route.index())
                        .is_some_and(|row| row.surface == RouteSurface::Web)
            )
        };

        // 0. Derives whose body constructs or flows from a `surface="web"` route path.
        // Memoized with 3-state marks (0 = unvisited, 1 = visiting, 2 = false, 3 = true)
        // for O(derives + code) time and O(derives) memory.
        let mut derive_state = vec![0u8; self.derives.len()];
        for start in 0..self.derives.len() {
            if derive_state.get(start).copied().unwrap_or(2) >= 2 {
                continue;
            }
            let mut stack: Vec<(usize, bool)> = vec![(start, false)];
            while let Some((d_idx, expanded)) = stack.pop() {
                if expanded {
                    let targets = self.derives.get(d_idx).and_then(|d| self.body(d.body)).is_some_and(|body| {
                        body.iter().any(|instr| match instr {
                            instr if is_web_path(instr) => true,
                            Instr::Derive(prev) => derive_state.get(prev.index()).copied() == Some(3),
                            _ => false,
                        })
                    });
                    if let Some(slot) = derive_state.get_mut(d_idx) {
                        *slot = if targets { 3 } else { 2 };
                    }
                    continue;
                }
                let state = derive_state.get(d_idx).copied().unwrap_or(2);
                if state != 0 {
                    continue;
                }
                if let Some(slot) = derive_state.get_mut(d_idx) {
                    *slot = 1;
                }
                stack.push((d_idx, true));
                if let Some(body) = self.derives.get(d_idx).and_then(|d| self.body(d.body)) {
                    for instr in body {
                        if let Instr::Derive(prev) = instr
                            && derive_state.get(prev.index()).copied() == Some(0)
                        {
                            stack.push((prev.index(), false));
                        }
                    }
                }
            }
        }

        // 1. Direct: actions whose body references a `surface="web"` stack route path
        // or a derive that produces one.
        let mut action_targets_web = vec![false; self.actions.len()];
        for (idx, action) in self.actions.iter().enumerate() {
            if let Some(body) = self.body(action.body) {
                let targets = body.iter().any(|instr| match instr {
                    instr if is_web_path(instr) => true,
                    Instr::Derive(d) => derive_state.get(d.index()).copied() == Some(3),
                    _ => false,
                });
                if let Some(slot) = action_targets_web.get_mut(idx) {
                    *slot = targets;
                }
            }
        }

        // 2 & 3. Fixed-point reachability across mutation `then` continuations
        // and chained task triggers (slot writes or mutation state changes ->
        // task `when` -> task action), sharing one `seen_derives` / `seen_tasks`
        // bitvec for O(derives + tasks + slots + mutations + code) memory and
        // monotone convergence.
        let mut seen_tasks = vec![false; self.tasks.len()];
        let mut seen_derives = vec![false; self.derives.len()];
        let mut derive_worklist: Vec<usize> = Vec::new();
        let mut web_trigger_slots = vec![false; self.slots.len()];
        let mut web_trigger_mutations = vec![false; self.mutations.len()];
        let mut changed = true;
        while changed {
            changed = false;
            // Expand newly-discovered web-targeting tasks into trigger slots and mutations.
            for (t_idx, task) in self.tasks.iter().enumerate() {
                if seen_tasks.get(t_idx).copied().unwrap_or(true)
                    || !action_targets_web.get(task.action.index()).copied().unwrap_or(false)
                {
                    continue;
                }
                if let Some(flag) = seen_tasks.get_mut(t_idx) {
                    *flag = true;
                }
                if let Some(body) = self.body(task.when) {
                    for instr in body {
                        match instr {
                            Instr::Slot(s) => {
                                if let Some(flag) = web_trigger_slots.get_mut(s.index()) {
                                    *flag = true;
                                }
                            }
                            Instr::Mutation(m)
                            | Instr::MutationPending(m)
                            | Instr::MutationFailed(m)
                            | Instr::MutationFailure { mutation: m, .. } => {
                                if let Some(flag) = web_trigger_mutations.get_mut(m.index()) {
                                    *flag = true;
                                }
                            }
                            Instr::Derive(d) => {
                                if !seen_derives.get(d.index()).copied().unwrap_or(true) {
                                    derive_worklist.push(d.index());
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            while let Some(d_idx) = derive_worklist.pop() {
                let Some(flag) = seen_derives.get_mut(d_idx) else { continue };
                if *flag {
                    continue;
                }
                *flag = true;
                if let Some(body) = self.derives.get(d_idx).and_then(|d| self.body(d.body)) {
                    for instr in body {
                        match instr {
                            Instr::Slot(s) => {
                                if let Some(slot_flag) = web_trigger_slots.get_mut(s.index()) {
                                    *slot_flag = true;
                                }
                            }
                            Instr::Mutation(m)
                            | Instr::MutationPending(m)
                            | Instr::MutationFailed(m)
                            | Instr::MutationFailure { mutation: m, .. } => {
                                if let Some(mut_flag) = web_trigger_mutations.get_mut(m.index()) {
                                    *mut_flag = true;
                                }
                            }
                            Instr::Derive(prev) => {
                                if !seen_derives.get(prev.index()).copied().unwrap_or(true) {
                                    derive_worklist.push(prev.index());
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            // Propagate backwards into actions via mutation `then`, trigger mutations, or trigger slot writes.
            for (idx, action) in self.actions.iter().enumerate() {
                if action_targets_web.get(idx).copied().unwrap_or(false) {
                    continue;
                }
                let via_mutation = self.body(action.body).is_some_and(|body| {
                    body.iter().any(|instr| match instr {
                        Instr::SendInto { mutation, .. } => {
                            web_trigger_mutations.get(mutation.index()).copied().unwrap_or(false)
                                || self
                                    .mutations
                                    .get(mutation.index())
                                    .is_some_and(|m| {
                                        m.then
                                            .and_then(|a| action_targets_web.get(a.index()).copied())
                                            .unwrap_or(false)
                                            || m.else_action
                                                .and_then(|a| action_targets_web.get(a.index()).copied())
                                                .unwrap_or(false)
                                    })
                        }
                        Instr::ClearMutation(mutation) => {
                            web_trigger_mutations.get(mutation.index()).copied().unwrap_or(false)
                        }
                        _ => false,
                    })
                });
                let via_task = !via_mutation
                    && action.writes.iter().any(|w| {
                        self.writes
                            .get(w.index())
                            .and_then(|row| web_trigger_slots.get(row.slot.index()).copied())
                            .unwrap_or(false)
                    });
                if (via_mutation || via_task)
                    && let Some(slot) = action_targets_web.get_mut(idx)
                {
                    *slot = true;
                    changed = true;
                }
            }
        }

        // 4. Collect default-surface routes whose action fills or moveend reach a web route.
        let mut out = Vec::new();
        for route in &self.stack_routes {
            if route.surface != RouteSurface::Default {
                continue;
            }
            let via_prop = route.props.iter().any(|prop_id| {
                self.stack_props.get(prop_id.index()).is_some_and(|prop| match prop.fill {
                    Fill::Action { action, .. } => action_targets_web.get(action.index()).copied().unwrap_or(false),
                    Fill::Value(_) => false,
                })
            });
            let via_moveend = route
                .presentationend
                .and_then(|action| action_targets_web.get(action.index()).copied())
                .unwrap_or(false);
            if (via_prop || via_moveend) && let Some(name) = self.string(route.name) {
                out.push(name);
            }
        }
        out
    }

    pub fn string(&self, id: StrId) -> Option<&str> {
        self.strings.get(id.index()).map(String::as_str)
    }

    pub fn type_kind(&self, id: TypeId) -> Option<&TypeKind> {
        self.types.get(id.index())
    }

    /// The instructions of a body, when its range is inside the code pool.
    pub fn body(&self, code: Code) -> Option<&[Instr]> {
        let end = code.start.checked_add(code.len)?;
        self.code.get(code.start as usize..end as usize)
    }

    /// The parameters of an action: the fields of its params shape, in
    /// order, when that type is a shape whose field rows exist. Borrowed, so
    /// asking costs nothing however many actions share the shape.
    pub fn params(&self, action: ActionId) -> Option<&[FieldRow]> {
        self.fields_of(self.actions.get(action.index())?.params)
    }

    /// The fields of a shape type, in order, when it is one whose field rows
    /// exist.
    pub fn fields_of(&self, shape: TypeId) -> Option<&[FieldRow]> {
        let TypeKind::Shape { fields, .. } = self.type_kind(shape)? else {
            return None;
        };
        self.fields.get(fields.start as usize..fields.end()? as usize)
    }

    /// The variants of a tagged enum type, in declared order, when it is one
    /// whose variant rows exist.
    pub fn variants_of(&self, ty: TypeId) -> Option<&[VariantRow]> {
        let TypeKind::TaggedEnum { variants } = self.type_kind(ty)? else {
            return None;
        };
        self.variants.get(variants.start as usize..variants.end()? as usize)
    }

    /// The payload fields of a tagged enum variant, in declared order, when
    /// its range exists.
    pub fn variant_fields_of(&self, variant: VariantId) -> Option<&[VariantFieldRow]> {
        let row = self.variants.get(variant.index())?;
        self.variant_fields.get(row.fields.start as usize..row.fields.end()? as usize)
    }

    /// The payload fields for `fields`, when its range exists.
    pub fn variant_fields_range(&self, fields: Rows<VariantFieldId>) -> Option<&[VariantFieldRow]> {
        self.variant_fields.get(fields.start as usize..fields.end()? as usize)
    }

    /// The name of the variant row `variant`.
    pub(crate) fn variant_name(&self, variant: VariantId) -> Option<&str> {
        self.variants.get(variant.index()).and_then(|row| self.string(row.name))
    }

    /// Two rows of `variants` in the text order of their names.
    fn variants_cmp(&self, one: VariantId, other: VariantId) -> Ordering {
        match (self.variant_name(one), self.variant_name(other)) {
            (Some(one), Some(other)) => word_cmp(one, other),
            (one, other) => one.is_some().cmp(&other.is_some()),
        }
    }

    /// Puts `rows`, one tagged enum's rows of `variants`, in the text order of
    /// their names, keeping the order of equal names.
    pub(crate) fn order_variants(&self, rows: &mut [VariantId]) {
        crate::compact_sort::sort_by(rows, |one, other| self.variants_cmp(*one, *other));
    }

    /// Finds the variant of tagged enum `ty` named `name`. Uses binary search
    /// over `variant_order` on loaded plans (and returns `None` on unloaded
    /// drafts without `variant_order`, matching `holds_word`).
    pub fn find_variant(&self, ty: TypeId, name: &str) -> Option<(VariantId, &VariantRow)> {
        let TypeKind::TaggedEnum { variants } = self.type_kind(ty)? else {
            return None;
        };
        let ordered = self.variant_order.get(variants.start as usize..variants.end()? as usize)?;
        let pos = ordered
            .binary_search_by(|row| self.variant_name(*row).map_or(Ordering::Less, |held| word_cmp(held, name)))
            .ok()?;
        let id = *ordered.get(pos)?;
        let row = self.variants.get(id.index())?;
        Some((id, row))
    }

    /// The values a handler's event carries: the fields of its values shape.
    pub fn event_values(&self, handler: HandlerId) -> Option<&[FieldRow]> {
        self.fields_of(self.handlers.get(handler.index())?.values)
    }

    /// The argument rows of a handler, when its range exists.
    pub fn arguments_of(&self, handler: HandlerId) -> Option<&[ArgumentRow]> {
        let row = self.handlers.get(handler.index())?;
        self.arguments.get(row.arguments.start as usize..row.arguments.end()? as usize)
    }

    /// The exit rows of an entry, when its range exists.
    pub fn exits_of(&self, entry: EntryId) -> Option<&[ExitRow]> {
        let row = self.entries.get(entry.index())?;
        self.exits.get(row.exits.start as usize..row.exits.end()? as usize)
    }

    /// The write rows an action declares, when its range exists.
    pub fn writes_of(&self, action: ActionId) -> Option<&[WriteRow]> {
        let row = self.actions.get(action.index())?;
        self.writes.get(row.writes.start as usize..row.writes.end()? as usize)
    }

    /// The fields of an extern's declared answer, for one whose answer
    /// type is a shape.
    pub fn answer_fields(&self, ext: ExternId) -> Option<&[FieldRow]> {
        self.fields_of(self.externs.get(ext.index())?.answer?)
    }

    /// The type of a read's answer: its source's answer type when the
    /// source declares one, and the read's own when it does not. The one
    /// place this is decided; the loader holds every read to exactly one
    /// of the two.
    pub fn read_answer(&self, read: ReadId) -> Option<TypeId> {
        let row = self.read(read)?;
        self.externs.get(row.source.index())?.answer.or(row.answer)
    }

    /// The type of the answer to `ext` sent into `mutation`: the mutation's
    /// type, which is the declaration's answer type when it declares one.
    /// A source that declares none answers a step that asks it with the
    /// type the step says (`let who: Customer = customer()`), which is its
    /// mutation's. None when the two differ, or for a told declaration.
    pub fn sent_answer(&self, ext: ExternId, mutation: MutationId) -> Option<TypeId> {
        let row = self.externs.get(ext.index())?;
        let target = self.mutation(mutation)?.ty;
        match row.answer {
            Some(answer) => (answer == target).then_some(target),
            None => row.source.then_some(target),
        }
    }

    /// How an answer of type `ty` arrives: as the fields of a shape, in
    /// order, or, for any other type, as one value.
    pub fn answer_parts(&self, ty: TypeId) -> Option<AnswerParts<'_>> {
        match self.type_kind(ty)? {
            TypeKind::Shape { .. } => Some(AnswerParts::Fields(self.fields_of(ty)?)),
            _ => Some(AnswerParts::One(ty)),
        }
    }

    /// `plain` taken as a value of type `ty`: the one rule by which a value
    /// a host hands becomes a typed one, for a host's reply, an event's
    /// value and a test's answer alike. A boolean, a number, a text and a
    /// duration each only as a type of its kind; a case, or a text, as the
    /// enum's value it spells, held as that word;
    /// for an optional, `none` as its `none` and any other value taken as
    /// the type inside and put in a `some`; a list item by item; a shape's
    /// fields, each by its name, when they are exactly the shape's. `None`
    /// when it cannot be taken as `ty`: a text that is none of an enum's
    /// values among them.
    pub fn taken_as(&self, ty: TypeId, plain: &Plain) -> Option<Value> {
        match (self.type_kind(ty)?, plain) {
            (TypeKind::Optional(_), Plain::None) => Some(Value::None),
            (TypeKind::Optional(inner), plain) => Some(Value::some(self.taken_as(*inner, plain)?)),
            (TypeKind::Boolean, Plain::Bool(value)) => Some(Value::Bool(*value)),
            (TypeKind::Number, Plain::Number(value)) => Some(Value::Number(*value)),
            (TypeKind::Text, Plain::Text(value)) => Some(Value::text(value.as_str())),
            (TypeKind::Duration, Plain::Duration(value)) => Some(Value::Duration(*value)),
            (TypeKind::Enum { values }, Plain::Case(name) | Plain::Text(name)) => self.holds_word(*values, name).then(|| Value::text(name.as_str())),
            (TypeKind::List(item), Plain::List(items)) => items.iter().map(|plain| self.taken_as(*item, plain)).collect::<Option<Vec<_>>>().map(Value::List),
            (TypeKind::Shape { .. }, Plain::Fields(given)) => {
                let fields = self.fields_of(ty)?;
                if given.len() != fields.len() {
                    return None;
                }
                fields
                    .iter()
                    .map(|field| {
                        let name = self.string(field.name)?;
                        let (_, plain) = given.iter().find(|(given, _)| given == name)?;
                        self.taken_as(field.ty, plain)
                    })
                    .collect::<Option<Vec<_>>>()
                    .map(Value::Record)
            }
            _ => None,
        }
    }

    /// The values of a reply that carry `plain` taken as the answer type
    /// `answer` ([`Tables::taken_as`], [`AnswerParts::parts`]): a shape's
    /// fields, or the one value of any other type. `None` when it cannot be
    /// taken as `answer`.
    pub fn reply_taken_as(&self, answer: TypeId, plain: &Plain) -> Option<Vec<Value>> {
        self.answer_parts(answer)?.parts(self.taken_as(answer, plain)?)
    }

    /// Who answers the extern `ext`.
    pub fn answered_by(&self, ext: ExternId) -> Option<AnsweredBy> {
        Some(self.externs.get(ext.index())?.by)
    }

    /// Structured [`FunctionTarget`] for an extern row answered by an App Tool
    /// backend function (`AnsweredBy::Function`), or `None` otherwise.
    pub fn extern_function_target(&self, row: &ExternRow) -> Option<FunctionTarget> {
        let AnsweredBy::Function { tool, function } = row.by else {
            return None;
        };
        Some(FunctionTarget {
            tool_handle: self.string(tool)?.to_owned(),
            function_name: self.string(function)?.to_owned(),
        })
    }

    /// Structured [`FunctionTarget`] for extern `ext`, when answered by an App
    /// Tool backend function (`needs cloud, functions.<tool>.<fn>`).
    pub fn function_target(&self, ext: ExternId) -> Option<FunctionTarget> {
        self.extern_function_target(self.externs.get(ext.index())?)
    }

    /// All `(extern_name, FunctionTarget)` pairs in `tables.externs`, in row
    /// order.
    pub fn function_targets(&self) -> Vec<(&str, FunctionTarget)> {
        self.externs
            .iter()
            .filter_map(|row| {
                let target = self.extern_function_target(row)?;
                let name = self.string(row.name)?;
                Some((name, target))
            })
            .collect()
    }

    /// The mutation row `mutation`.
    pub fn mutation(&self, mutation: MutationId) -> Option<&MutationRow> {
        self.mutations.get(mutation.index())
    }

    /// The read row `read`.
    pub fn read(&self, read: ReadId) -> Option<&ReadRow> {
        self.reads.get(read.index())
    }

    /// The source a read asks: its `externs` row.
    pub fn read_source(&self, read: ReadId) -> Option<&ExternRow> {
        self.externs.get(self.read(read)?.source.index())
    }

    /// The refresh rows of a mutation, when its range exists.
    pub fn refreshes_of(&self, mutation: MutationId) -> Option<&[RefreshRow]> {
        let row = self.mutations.get(mutation.index())?;
        self.refreshes.get(row.refreshes.start as usize..row.refreshes.end()? as usize)
    }

    /// The words of the enum type `ty`, in the order its rows list them.
    /// `None` for a type that is not an enum, or a row that names no text.
    /// It reads every word: to read one, or to ask whether a text is one,
    /// use [`Tables::enum_word`], [`Tables::first_word`] or
    /// [`Tables::has_word`].
    pub fn enum_words(&self, ty: TypeId) -> Option<Vec<&str>> {
        let TypeKind::Enum { values } = self.type_kind(ty)? else {
            return None;
        };
        values
            .iter()
            .map(|value| self.enum_values.get(value.index()).and_then(|row| self.string(row.name)))
            .collect()
    }

    /// The first word the rows of the enum type `ty` list, in the order
    /// they were written: read from its first row alone, so it costs the
    /// same however many words the enum has. `None` for a type that is not
    /// an enum, or one with no words.
    pub fn first_word(&self, ty: TypeId) -> Option<&str> {
        self.enum_word(ty, 0)
    }

    /// The word at position `at` of those the rows of the enum type `ty`
    /// list, in the order they were written: read from that row alone.
    /// `None` for a type that is not an enum, or a position past its words.
    pub fn enum_word(&self, ty: TypeId, at: usize) -> Option<&str> {
        let TypeKind::Enum { values } = self.type_kind(ty)? else {
            return None;
        };
        self.word_at(values.nth(u32::try_from(at).ok()?)?)
    }

    /// Whether `word` is one of the words of the enum type `ty`: a binary
    /// search, as [`Tables::fits`] does for a text of an enum. `false` for
    /// a type that is not an enum, and in a draft that has not loaded.
    pub fn has_word(&self, ty: TypeId, word: &str) -> bool {
        matches!(self.type_kind(ty), Some(TypeKind::Enum { values }) if self.holds_word(*values, word))
    }

    /// The word the row `value` of `enum_values` names.
    pub(crate) fn word_at(&self, value: EnumValueId) -> Option<&str> {
        self.enum_values.get(value.index()).and_then(|row| self.string(row.name))
    }

    /// Two rows of `enum_values` in the text order of their words, a row
    /// that names no string first: the order `word_order` holds.
    fn rows_cmp(&self, one: EnumValueId, other: EnumValueId) -> Ordering {
        match (self.word_at(one), self.word_at(other)) {
            (Some(one), Some(other)) => word_cmp(one, other),
            (one, other) => one.is_some().cmp(&other.is_some()),
        }
    }

    /// Puts `rows`, one enum's rows of `enum_values`, in the text order of
    /// their words, keeping the order of equal words: how the loader works
    /// out `word_order`.
    pub(crate) fn order_words(&self, rows: &mut [EnumValueId]) {
        crate::compact_sort::sort_by(rows, |one, other| self.rows_cmp(*one, *other));
    }

    /// The rows `values` in the text order of their words, from
    /// `word_order`. `None` in a draft that has not loaded.
    fn in_text_order(&self, values: Rows<EnumValueId>) -> Option<&[EnumValueId]> {
        self.word_order.get(values.start as usize..values.end()? as usize)
    }

    /// Whether `word` is one of the words the rows `values` name: the one
    /// rule for whether a text is a value of an enum. A binary search of
    /// the rows in text order (`word_order`): at most `search_steps` of
    /// the count of words comparisons, each reading no
    /// more of `word` than it holds and one unit past it, so its work is
    /// bounded by the size of `word` times that.
    fn holds_word(&self, values: Rows<EnumValueId>, word: &str) -> bool {
        self.in_text_order(values).is_some_and(|rows| {
            rows.binary_search_by(|row| self.word_at(*row).map_or(Ordering::Less, |held| word_cmp(held, word))).is_ok()
        })
    }

    /// Whether the enum type `ty` holds exactly the words `words`, in any
    /// order: the failure codes and a resource's states. The counts are
    /// compared first, so the work is bounded by `words`, not the type.
    pub fn holds_exactly(&self, ty: TypeId, words: &[&str]) -> bool {
        match self.type_kind(ty) {
            Some(TypeKind::Enum { values }) => {
                values.len as usize == words.len() && words.iter().all(|word| self.holds_word(*values, word))
            }
            _ => false,
        }
    }

    /// Whether the types `one` and `other` hold the same values: one type,
    /// two enums of the same words in any order, as a value of an enum is
    /// held as its word, or lists, optionals or maps of such. A type
    /// nested past [`crate::limits::MAX_VALUE_DEPTH`] holds no value, and
    /// is the same as no other.
    ///
    /// Charged to `meter` as it goes, named at `table` and `row`: a unit
    /// for each pair of types, and for two enums of as many words, each of
    /// `other`'s words found among `one`'s (`holds_word`) at its
    /// size, 1 and its bytes, for each step of that search.
    pub(crate) fn same_values(&self, one: TypeId, other: TypeId, meter: &mut Meter, table: Table, row: usize) -> crate::load::LoadResult<bool> {
        let mut pending = vec![(one, other, 0u32)];
        while let Some((one, other, depth)) = pending.pop() {
            meter.charge(1, table, row)?;
            if one == other {
                continue;
            }
            if depth > crate::limits::MAX_VALUE_DEPTH {
                return Ok(false);
            }
            let deeper = depth.saturating_add(1);
            match (self.type_kind(one), self.type_kind(other)) {
                (Some(TypeKind::Enum { values: mine }), Some(TypeKind::Enum { values: theirs })) => {
                    if mine.len != theirs.len {
                        return Ok(false);
                    }
                    let steps = search_steps(mine.len as usize);
                    for value in theirs.iter() {
                        let Some(word) = self.word_at(value) else {
                            return Ok(false);
                        };
                        meter.charge(word.len().saturating_add(1).saturating_mul(steps), table, row)?;
                        if !self.holds_word(*mine, word) {
                            return Ok(false);
                        }
                    }
                }
                (Some(TypeKind::List(a)), Some(TypeKind::List(b))) | (Some(TypeKind::Optional(a)), Some(TypeKind::Optional(b))) => pending.push((*a, *b, deeper)),
                (Some(TypeKind::Map { key: a, value: c }), Some(TypeKind::Map { key: b, value: d })) => {
                    pending.push((*a, *b, deeper));
                    pending.push((*c, *d, deeper));
                }
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// The words of the map key `key`, an enum type, in the order a map's
    /// record holds its values: the text order of the words, by their
    /// UTF-16 code units ([`text_order`]), whatever order the type's rows
    /// list them in. Read from `word_order`, so the work is the words it
    /// gives. `None` in a draft that has not loaded.
    pub fn map_keys(&self, key: TypeId) -> Option<Vec<&str>> {
        let TypeKind::Enum { values } = self.type_kind(key)? else {
            return None;
        };
        self.in_text_order(*values)?.iter().map(|row| self.word_at(*row)).collect()
    }

    /// Whether `ty` is the known `Failure` shape: three fields, a code that
    /// is an enum of the five [`FAILURE_CODES`] in any order, then two
    /// texts, `reason` and `message`.
    pub fn is_failure(&self, ty: TypeId) -> bool {
        let Some([code, reason, message]) = self.fields_of(ty) else {
            return false;
        };
        let codes = self.holds_exactly(code.ty, &FAILURE_CODES);
        codes
            && matches!(self.type_kind(reason.ty), Some(TypeKind::Text))
            && matches!(self.type_kind(message.ty), Some(TypeKind::Text))
    }

    /// The props of a component, in order, when its range exists.
    pub fn props_of(&self, component: ComponentId) -> Option<&[PropRow]> {
        let row = self.components.get(component.index())?;
        self.props.get(row.props.start as usize..row.props.end()? as usize)
    }

    /// The own slots of a component, in order, when its range exists.
    pub fn component_slots_of(&self, component: ComponentId) -> Option<&[OwnSlotRow]> {
        let row = self.components.get(component.index())?;
        self.component_slots.get(row.slots.start as usize..row.slots.end()? as usize)
    }

    /// The own actions of a component, in order, when its range exists.
    pub fn component_actions_of(&self, component: ComponentId) -> Option<&[ComponentActionRow]> {
        let row = self.components.get(component.index())?;
        self.component_actions.get(row.actions.start as usize..row.actions.end()? as usize)
    }

    /// The bindings of a component, in order, when its range exists.
    pub fn bindings_of(&self, component: ComponentId) -> Option<&[BindingRow]> {
        let row = self.components.get(component.index())?;
        self.bindings.get(row.bindings.start as usize..row.bindings.end()? as usize)
    }

    /// The prop rows of a route, one per prop of its component, when its
    /// range exists.
    pub fn route_props_of(&self, route: RouteId) -> Option<&[RoutePropRow]> {
        let row = self.routes.get(route.index())?;
        self.route_props.get(row.props.start as usize..row.props.end()? as usize)
    }

    /// The prop rows of a route of the router, one per prop of its
    /// component, when its range exists.
    pub fn stack_props_of(&self, route: StackRouteId) -> Option<&[StackPropRow]> {
        let row = self.stack_routes.get(route.index())?;
        self.stack_props.get(row.props.start as usize..row.props.end()? as usize)
    }

    /// The parameter rows of a route of the router, when its range exists.
    pub fn path_params_of(&self, route: StackRouteId) -> Option<&[PathParamRow]> {
        let row = self.stack_routes.get(route.index())?;
        self.path_params.get(row.params.start as usize..row.params.end()? as usize)
    }

    /// The detent rows of a route of the router, when its range exists.
    pub fn detents_of(&self, route: StackRouteId) -> Option<&[DetentRow]> {
        let row = self.stack_routes.get(route.index())?;
        self.detents.get(row.detents.start as usize..row.detents.end()? as usize)
    }

    /// The side rows of a swipe's control, outermost first, when its range
    /// exists.
    pub fn swipe_sides_of(&self, control: SwipeControlId) -> Option<&[SwipeSideRow]> {
        let row = self.swipe_controls.get(control.index())?;
        self.swipe_sides.get(row.sides.start as usize..row.sides.end()? as usize)
    }

    /// What a route of the router gives one of its component's action
    /// props: the root action and its leading constants.
    pub fn stack_action_fill(&self, route: StackRouteId, prop: u16) -> Option<(ActionId, &[Value])> {
        match self.stack_props_of(route)?.get(prop as usize)?.fill {
            Fill::Action { action, leading } => Some((action, self.leading(leading)?)),
            Fill::Value(_) => None,
        }
    }

    /// The constants a fill hands its root action first, when its range
    /// exists.
    pub fn leading(&self, leading: Rows<DataId>) -> Option<&[Value]> {
        self.data.get(leading.start as usize..leading.end()? as usize)
    }

    /// The parameters of what a handler does: the fields of its component
    /// action's parameters, or of its action prop's argument shape.
    pub fn handler_params(&self, handler: HandlerId) -> Option<&[FieldRow]> {
        let row = self.handlers.get(handler.index())?;
        self.does_params(row.component, row.does)
    }

    /// The parameters of what a handler or an engine event of `component`
    /// does.
    pub fn does_params(&self, component: ComponentId, does: Does) -> Option<&[FieldRow]> {
        match does {
            Does::Action(position) => {
                let action = self.component_actions_of(component)?.get(position as usize)?;
                self.fields_of(action.params)
            }
            Does::Prop(position) => match self.props_of(component)?.get(position as usize)?.ty {
                PropType::Action(shape) => self.fields_of(shape),
                PropType::Value(_) => None,
            },
        }
    }

    /// The regions of a component, in order, when its range exists.
    pub fn regions_of(&self, component: ComponentId) -> Option<&[RegionRow]> {
        let row = self.components.get(component.index())?;
        self.regions.get(row.regions.start as usize..row.regions.end()? as usize)
    }

    /// The arms of a region, in order, when its range exists.
    pub fn arms_of(&self, region: RegionId) -> Option<&[ArmRow]> {
        let row = self.regions.get(region.index())?;
        self.arms.get(row.arms.start as usize..row.arms.end()? as usize)
    }

    /// The arm of a region at `position`, by its row number.
    pub fn arm_at(&self, region: RegionId, position: u32) -> Option<ArmId> {
        self.regions.get(region.index())?.arms.nth(position)
    }

    /// The elements of a component, in view order: a binary search of the
    /// rows, which are in order of component.
    pub fn elements_of(&self, component: ComponentId) -> Option<&[ElementRow]> {
        let first = self.elements.partition_point(|element| element.component < component);
        let end = self.elements.partition_point(|element| element.component <= component);
        self.elements.get(first..end)
    }

    /// The objects of an element, in tree order, when its range exists.
    pub fn element_objects_of(&self, element: ElementId) -> Option<&[ElementObjectRow]> {
        let row = self.elements.get(element.index())?;
        self.element_objects.get(row.objects.start as usize..row.objects.end()? as usize)
    }

    /// The constants an element's object is made with, by the object's row,
    /// when its range exists.
    pub fn constants_of(&self, object: u32) -> Option<&[ConstantRow]> {
        let row = self.element_objects.get(object as usize)?;
        self.constants.get(row.constants.start as usize..row.constants.end()? as usize)
    }

    /// The engine properties of made objects a binding writes: a binary
    /// search of the rows, which are in order of binding. Empty for a
    /// binding that writes only objects the scene file holds.
    pub fn binding_targets_of(&self, binding: BindingId) -> &[BindingTargetRow] {
        let first = self.binding_targets.partition_point(|target| target.binding < binding);
        let end = self.binding_targets.partition_point(|target| target.binding <= binding);
        self.binding_targets.get(first..end).unwrap_or(&[])
    }

    /// The constant properties a placed arm gives its shown component's root
    /// objects, when its range exists.
    pub fn site_constants_of(&self, arm: ArmId) -> Option<&[SiteConstantRow]> {
        let row = self.arms.get(arm.index())?;
        self.site_constants.get(row.site.start as usize..row.site.end()? as usize)
    }

    /// The engine properties of placed child components' root objects a parent
    /// binding writes: a binary search of the rows, which are in order of
    /// binding. Empty for a binding with none.
    pub fn site_targets_of(&self, binding: BindingId) -> &[SiteTargetRow] {
        let first = self.site_targets.partition_point(|target| target.binding < binding);
        let end = self.site_targets.partition_point(|target| target.binding <= binding);
        self.site_targets.get(first..end).unwrap_or(&[])
    }

    /// The definition objects of an exit animation, in creation order, when its
    /// range exists.
    pub fn exit_objects_of(&self, exit: ExitAnimationId) -> Option<&[ExitObjectRow]> {
        let row = self.exit_animations.get(exit.index())?;
        self.exit_objects.get(row.objects.start as usize..row.objects.end()? as usize)
    }

    /// The constants an exit animation's definition object is made with, by the
    /// object's row, when its range exists.
    pub fn exit_constants_of(&self, object: u32) -> Option<&[ConstantRow]> {
        let row = self.exit_objects.get(object as usize)?;
        self.exit_constants.get(row.constants.start as usize..row.constants.end()? as usize)
    }

    /// The target slots of an exit animation, in target-slot order, when its
    /// range exists.
    pub fn exit_targets_of(&self, exit: ExitAnimationId) -> Option<&[ExitTargetRow]> {
        let row = self.exit_animations.get(exit.index())?;
        self.exit_targets.get(row.targets.start as usize..row.targets.end()? as usize)
    }

    /// The slots of the face table `table` (`ValueKind::Face`), when it
    /// exists and its range is in bounds.
    pub fn face_slots_of(&self, table: u32) -> Option<&[FaceSlotRow]> {
        let row = self.faces.get(table as usize)?;
        self.face_slots.get(row.slots.start as usize..row.slots.end()? as usize)
    }

    /// The font asset name in the string pool that the face table `table`
    /// chooses for `value` (`700 italic`).
    pub fn face_asset(&self, table: u32, value: &Value) -> Option<&str> {
        let slots = self.face_slots_of(table)?;
        let Value::Text(face) = value else { return None };
        let (weight, slant) = face.split_once(' ')?;
        let weight = crate::property::look::weight_written(&Value::text(weight))?;
        let at = crate::property::look::nearest(slots, weight, slant == crate::property::words::ITALIC)?;
        self.string(slots.get(at)?.asset)
    }

    /// Per-component transition timing for `component`, if any.
    pub fn transition(&self, component: ComponentId) -> Option<&ComponentTransition> {
        let at = self.transitions.binary_search_by_key(&component, |row| row.component).ok()?;
        self.transitions.get(at)
    }

    /// The `shared-element=` declarations of `component`, in ascending order of
    /// component id.
    pub fn shared_elements_of(&self, component: ComponentId) -> &[SharedElementRow] {
        let first = self.shared_elements.partition_point(|row| row.component < component);
        let end = self.shared_elements.partition_point(|row| row.component <= component);
        self.shared_elements.get(first..end).unwrap_or(&[])
    }

    /// The command-route follow motions of `component`, in order: a binary
    /// search of `follows`, which are in ascending order of component.
    pub fn follows_of(&self, component: ComponentId) -> &[FollowRow] {
        let first = self.follows.partition_point(|follow| follow.component < component);
        let end = self.follows.partition_point(|follow| follow.component <= component);
        self.follows.get(first..end).unwrap_or(&[])
    }

    /// The parentless definition parts of follow motion `follow`.
    pub fn follow_parts_of(&self, follow: FollowId) -> Option<&[FollowPartRow]> {
        let row = self.follows.get(follow.index())?;
        self.follow_parts.get(row.parts.start as usize..row.parts.end()? as usize)
    }

    /// The constant properties of follow definition part `part`.
    pub fn follow_constants_of(&self, part: FollowPartId) -> Option<&[ConstantRow]> {
        let row = self.follow_parts.get(part.index())?;
        self.follow_constants.get(row.constants.start as usize..row.constants.end()? as usize)
    }

    /// The target slots of follow motion `follow`, in slot order.
    pub fn follow_targets_of(&self, follow: FollowId) -> Option<&[FollowTargetRow]> {
        let row = self.follows.get(follow.index())?;
        self.follow_targets.get(row.targets.start as usize..row.targets.end()? as usize)
    }

    /// The command-route time-based animations and animators of `component`,
    /// in order: a binary search of `motions`, which are in ascending order of
    /// component.
    pub fn motions_of(&self, component: ComponentId) -> &[MotionRow] {
        let first = self.motions.partition_point(|motion| motion.component < component);
        let end = self.motions.partition_point(|motion| motion.component <= component);
        self.motions.get(first..end).unwrap_or(&[])
    }

    /// The parentless definition parts of command-route motion `motion`.
    pub fn motion_parts_of(&self, motion: MotionId) -> Option<&[MotionPartRow]> {
        let row = self.motions.get(motion.index())?;
        self.motion_parts.get(row.parts.start as usize..row.parts.end()? as usize)
    }

    /// The constant properties of command-route motion definition part `part`.
    pub fn motion_constants_of(&self, part: MotionPartId) -> Option<&[ConstantRow]> {
        let row = self.motion_parts.get(part.index())?;
        self.motion_constants.get(row.constants.start as usize..row.constants.end()? as usize)
    }

    /// The target slots of command-route motion `motion`, in slot order.
    pub fn motion_targets_of(&self, motion: MotionId) -> Option<&[MotionTargetRow]> {
        let row = self.motions.get(motion.index())?;
        self.motion_targets.get(row.targets.start as usize..row.targets.end()? as usize)
    }

    /// The component `inputs` rows wired to `motion`, in order.
    pub fn motion_inputs_of(&self, motion: MotionId) -> Option<&[MotionInputRow]> {
        let row = self.motions.get(motion.index())?;
        self.motion_inputs.get(row.inputs.start as usize..row.inputs.end()? as usize)
    }

    /// The component animator triggers wired to `motion`, in order.
    pub fn motion_triggers_of(&self, motion: MotionId) -> Option<&[MotionTriggerRow]> {
        let row = self.motions.get(motion.index())?;
        self.motion_triggers.get(row.triggers.start as usize..row.triggers.end()? as usize)
    }

    /// The client reads an entry waits for before starting, in order.
    pub fn entry_wait_reads_of(&self, entry: EntryId) -> Option<&[EntryWaitReadRow]> {
        let row = self.entries.get(entry.index())?;
        self.entry_wait_reads
            .get(row.wait_reads.start as usize..row.wait_reads.end()? as usize)
    }

    /// The element made when an arm on the created route starts showing:
    /// the one element of the arm's component whose place is the arm.
    pub fn root_element(&self, arm: ArmId) -> Option<ElementId> {
        let region = self.regions.get(self.arms.get(arm.index())?.region.index())?;
        let first = self.elements.partition_point(|element| element.component < region.component);
        let elements = self.elements_of(region.component)?;
        let at = elements.iter().position(|element| element.at == ElementAt::Arm(arm))?;
        Some(ElementId(u32::try_from(first.checked_add(at)?).ok()?))
    }

    /// The prop rows of an arm that instances a component, one per prop of
    /// it, when its range exists; empty for an object.
    pub fn arm_props_of(&self, arm: ArmId) -> Option<&[ArmPropRow]> {
        match self.arms.get(arm.index())?.shows {
            Shows::Object(_) => Some(&[]),
            Shows::Component { props, .. } => self.arm_props.get(props.start as usize..props.end()? as usize),
        }
    }

    /// The prop rows of an arm's passed slot fill, when it carries one and
    /// its range exists; empty when it carries no slot.
    pub fn slot_props_of(&self, arm: ArmId) -> Option<&[ArmPropRow]> {
        match self.arms.get(arm.index())?.slot {
            None => Some(&[]),
            Some(slot) => self.arm_props.get(slot.props.start as usize..slot.props.end()? as usize),
        }
    }

    /// The inputs of a component, in order, when its range exists.
    pub fn inputs_of(&self, component: ComponentId) -> Option<&[InputRow]> {
        let row = self.components.get(component.index())?;
        self.inputs.get(row.inputs.start as usize..row.inputs.end()? as usize)
    }

    /// The engine events of a component, in order, when its range exists.
    pub fn engine_events_of(&self, component: ComponentId) -> Option<&[EngineEventRow]> {
        let row = self.components.get(component.index())?;
        self.engine_events.get(row.engine_events.start as usize..row.engine_events.end()? as usize)
    }

    /// The values an engine event carries: the fields of its values shape.
    pub fn engine_event_values(&self, event: EngineEventId) -> Option<&[FieldRow]> {
        self.fields_of(self.engine_events.get(event.index())?.values)
    }

    /// The argument rows of an engine event, when its range exists.
    pub fn event_arguments_of(&self, event: EngineEventId) -> Option<&[EventArgumentRow]> {
        let row = self.engine_events.get(event.index())?;
        self.event_arguments.get(row.arguments.start as usize..row.arguments.end()? as usize)
    }

    /// The parameters of what an engine event does.
    pub fn engine_event_params(&self, event: EngineEventId) -> Option<&[FieldRow]> {
        let row = self.engine_events.get(event.index())?;
        self.does_params(row.component, row.does)
    }

    /// What an arm gives one of its component's action props: what the
    /// region's component does, and the rows of the values it hands ahead.
    pub fn arm_action_fill(&self, arm: ArmId, prop: u16) -> Option<(Does, Rows<HandedId>)> {
        match self.arm_props_of(arm)?.get(prop as usize)?.fill {
            ArmPropFill::Action { does, values } => Some((does, values)),
            ArmPropFill::Value(_) => None,
        }
    }

    /// What an arm's slot fill gives one of its fill component's action props:
    /// what the caller's component does, and the rows of the values it hands
    /// ahead.
    pub fn slot_action_fill(&self, arm: ArmId, prop: u16) -> Option<(Does, Rows<HandedId>)> {
        match self.slot_props_of(arm)?.get(prop as usize)?.fill {
            ArmPropFill::Action { does, values } => Some((does, values)),
            ArmPropFill::Value(_) => None,
        }
    }

    /// What a route gives one of its component's action props: the root
    /// action and its leading constants.
    pub fn action_fill(&self, route: RouteId, prop: u16) -> Option<(ActionId, &[Value])> {
        match self.route_props_of(route)?.get(prop as usize)?.fill {
            Fill::Action { action, leading } => Some((action, self.leading(leading)?)),
            Fill::Value(_) => None,
        }
    }

    /// Whether `values` are the fields of the shape `shape`: one per field,
    /// each of its type. Walks as [`Tables::fits`] does.
    pub fn fits_fields(&self, values: &[Value], shape: TypeId) -> bool {
        self.fits_fields_with(values, shape, MAX_VALUE_SIZE)
    }

    /// Like [`Self::fits_fields`], stepping up to an explicit `max_value_size` budget.
    pub fn fits_fields_with(&self, values: &[Value], shape: TypeId, max_value_size: u32) -> bool {
        match self.fields_of(shape) {
            Some(fields) => {
                values.len() == fields.len()
                    && values
                        .iter()
                        .zip(fields)
                        .all(|(value, field)| self.fits_with(value, field.ty, max_value_size))
            }
            None => false,
        }
    }

    /// Where `slot` is in the writes `action` declares, by binary search: the
    /// loader checks each action's writes are its own and in strictly
    /// ascending slot order. In a draft that breaks that order the answer
    /// may be `None` for a declared slot, never a position that is not it.
    pub fn write_position(&self, action: ActionId, slot: SlotId) -> Option<usize> {
        let writes = self.writes_of(action)?;
        let position = writes.binary_search_by(|write| write.slot.cmp(&slot)).ok()?;
        writes.get(position).filter(|write| write.action == action)?;
        Some(position)
    }

    /// In a plan with a router, the type of one of its entries: the item
    /// type of the first field of the router slot's shape. `None` in a plan
    /// with no router, or one whose router slot is not of that form.
    pub fn entry_type(&self) -> Option<TypeId> {
        router_types(self).map(|types| types.entry)
    }

    /// In a plan with a router whose row names one (its `location`), the
    /// type of a location: a record of a route, its parameter values and a
    /// query, which `path` makes and the event an address raises carries.
    /// `None` in any other plan.
    pub fn location_type(&self) -> Option<TypeId> {
        router_types(self).and_then(|types| types.place)
    }

    /// Whether a route and its parameter values are a place of this plan:
    /// the route a whole number that is a row of `stack_routes`, with as
    /// many parameter values as that row takes, each a text.
    fn makes_place(&self, route: f64, params: &[Value]) -> bool {
        let whole = route >= 0.0 && route.fract() == 0.0;
        let row = (whole && route < self.stack_routes.len() as f64).then(|| self.stack_routes.get(route as usize)).flatten();
        row.is_some_and(|row| row.params.len as usize == params.len()) && params.iter().all(|param| matches!(param, Value::Text(_)))
    }

    /// Whether the fields of a record are an entry a step of this plan
    /// could make: its id a whole number at least 1 and below
    /// `MAX_ENTRY_ID` (no stack gives `MAX_ENTRY_ID` itself: a function
    /// that would trips), its route and parameter values a place of this
    /// plan ([`Tables::makes_place`]), and its query a text.
    fn makes_entry(&self, items: &[Value]) -> bool {
        match items {
            [Value::Number(id), Value::Number(route), Value::List(params), Value::Text(_)] => {
                let id = id.get();
                id >= 0.0 && id.fract() == 0.0 && id >= 1.0 && id < MAX_ENTRY_ID as f64 && self.makes_place(route.get(), params)
            }
            _ => false,
        }
    }

    /// Whether the fields of a record are a location of this plan: a place
    /// of it ([`Tables::makes_place`]) and a query, a text.
    fn makes_location(&self, items: &[Value]) -> bool {
        match items {
            [Value::Number(route), Value::List(params), Value::Text(_)] => self.makes_place(route.get(), params),
            _ => false,
        }
    }

    /// Whether `value` is a value of type `ty`. Walks without recursion, and
    /// gives `false` for a type row that does not exist. In a plan with a
    /// router, a value of its entries' type ([`Tables::entry_type`]) fits
    /// only when it is an entry a step of this plan could make: its id a
    /// whole number at least 1 and below `MAX_ENTRY_ID`, its route a row of
    /// `stack_routes` and as many parameters as that row takes, each a
    /// text, and its query a text. That holds wherever the entry is, on the
    /// stack or kept in a slot, a list, an optional or a shape's field. A
    /// value of the location type ([`Tables::location_type`]) fits only
    /// when its route and parameters are as an entry's must be.
    pub fn fits(&self, value: &Value, ty: TypeId) -> bool {
        self.fits_with(value, ty, MAX_VALUE_SIZE)
    }

    /// Like [`Self::fits`], stepping up to an explicit `max_value_size` budget.
    pub fn fits_with(&self, value: &Value, ty: TypeId, max_value_size: u32) -> bool {
        let entry = self.entry_type();
        let location = self.location_type();
        let mut steps: u32 = 0;
        let mut pending: Vec<(&Value, TypeId)> = vec![(value, ty)];
        while let Some((value, ty)) = pending.pop() {
            steps = steps.saturating_add(1);
            if steps > max_value_size {
                return false;
            }
            let Some(kind) = self.type_kind(ty) else {
                return false;
            };
            let fits = match (kind, value) {
                (TypeKind::Number, Value::Number(_))
                | (TypeKind::Boolean, Value::Bool(_))
                | (TypeKind::Text, Value::Text(_))
                | (TypeKind::Duration, Value::Duration(_))
                | (TypeKind::Moment, Value::Moment(_))
                | (TypeKind::Optional(_), Value::None) => true,
                (TypeKind::Enum { values }, Value::Text(word)) => self.holds_word(*values, word),
                (TypeKind::Shape { fields, .. }, Value::Record(items)) => {
                    let mut ok = items.len() == fields.len as usize
                        && (entry != Some(ty) || self.makes_entry(items))
                        && (location != Some(ty) || self.makes_location(items));
                    for (item, field) in items.iter().zip(fields.iter()) {
                        match self.fields.get(field.index()) {
                            Some(row) => pending.push((item, row.ty)),
                            None => ok = false,
                        }
                    }
                    ok
                }
                (TypeKind::List(item_ty), Value::List(items)) => {
                    pending.extend(items.iter().map(|item| (item, *item_ty)));
                    true
                }
                (TypeKind::Optional(inner), Value::Some(item)) => {
                    pending.push((item, *inner));
                    true
                }
                (TypeKind::Map { key, value: value_ty }, Value::Record(items)) => {
                    match self.type_kind(*key) {
                        Some(TypeKind::Enum { values }) if items.len() == values.len as usize => {
                            pending.extend(items.iter().map(|item| (item, *value_ty)));
                            true
                        }
                        _ => false,
                    }
                }
                (TypeKind::TaggedEnum { .. }, Value::Record(items)) => {
                    let Some(Value::Text(tag)) = items.first() else {
                        return false;
                    };
                    let Some((_, variant)) = self.find_variant(ty, tag) else {
                        return false;
                    };
                    if (variant.fields.len as usize).checked_add(1) != Some(items.len()) {
                        return false;
                    }
                    let mut ok = true;
                    for (item, field_id) in items.iter().skip(1).zip(variant.fields.iter()) {
                        match self.variant_fields.get(field_id.index()) {
                            Some(row) => pending.push((item, row.ty)),
                            None => ok = false,
                        }
                    }
                    ok
                }
                _ => false,
            };
            if !fits {
                return false;
            }
        }
        true
    }

    /// What `value`, read as a value of type `ty`, keeps outside the
    /// router's slot: the largest id of an entry it holds outside any router
    /// value (0 when it holds none), or `None` when a router value in it is
    /// not a stack ([`stack_holds`]). A router value anywhere but the
    /// router's slot is held to a stack's own rules and no more: its
    /// entries' ids rise, each below that value's own next id, which is in
    /// bounds. Its entries are not held to the router slot's next id: a
    /// `push` not yet stored rightly holds its new entry at that id. Walks
    /// as [`Tables::fits`] does, which the caller has checked first, without
    /// recursion and inside `MAX_VALUE_SIZE` steps (each entry of a router
    /// value one more), and gives `None` for a value that is not of its
    /// type. In a plan with no router it is `Some(0)` for every value.
    pub fn largest_kept(&self, value: &Value, ty: TypeId) -> Option<u64> {
        self.largest_kept_with(value, ty, MAX_VALUE_SIZE)
    }

    /// Like [`Self::largest_kept`], stepping up to an explicit `max_value_size` budget.
    pub fn largest_kept_with(&self, value: &Value, ty: TypeId, max_value_size: u32) -> Option<u64> {
        let Some(types) = router_types(self) else {
            return Some(0);
        };
        let mut largest: u64 = 0;
        let mut steps: u32 = 0;
        let mut pending: Vec<(&Value, TypeId)> = vec![(value, ty)];
        while let Some((value, ty)) = pending.pop() {
            steps = steps.saturating_add(1);
            if steps > max_value_size {
                return None;
            }
            if ty == types.router {
                let entries = match value {
                    Value::Record(fields) => match fields.first() {
                        Some(Value::List(entries)) => entries.len(),
                        _ => 0,
                    },
                    _ => 0,
                };
                steps = steps.saturating_add(u32::try_from(entries).unwrap_or(u32::MAX));
                if steps > max_value_size || !stack_holds(value) {
                    return None;
                }
                continue;
            }
            if ty == types.entry {
                let id = match value {
                    Value::Record(items) => items.first().and_then(whole_id),
                    _ => None,
                };
                largest = largest.max(id?);
                continue;
            }
            let kind = self.type_kind(ty)?;
            match (kind, value) {
                (TypeKind::Shape { fields, .. }, Value::Record(items)) => {
                    for (item, field) in items.iter().zip(fields.iter()) {
                        pending.push((item, self.fields.get(field.index())?.ty));
                    }
                }
                (TypeKind::List(item_ty), Value::List(items)) => {
                    pending.extend(items.iter().map(|item| (item, *item_ty)));
                }
                (TypeKind::Optional(inner), Value::Some(item)) => pending.push((item, *inner)),
                (TypeKind::Map { value: value_ty, .. }, Value::Record(items)) => {
                    pending.extend(items.iter().map(|item| (item, *value_ty)));
                }
                (TypeKind::TaggedEnum { .. }, Value::Record(items)) => {
                    let Some(Value::Text(tag)) = items.first() else {
                        return None;
                    };
                    let (_, variant) = self.find_variant(ty, tag)?;
                    if (variant.fields.len as usize).checked_add(1) != Some(items.len()) {
                        return None;
                    }
                    for (item, field_id) in items.iter().skip(1).zip(variant.fields.iter()) {
                        pending.push((item, self.variant_fields.get(field_id.index())?.ty));
                    }
                }
                (TypeKind::TaggedEnum { .. }, _) => return None,
                _ => {}
            }
        }
        Some(largest)
    }

    /// Whether this plan uses any PRMP v34 haptic construct:
    /// - `Instr::Haptic` in `code`,
    /// - `KeyFrameHaptic` (`60010`) in motion/follow/exit/element parts,
    /// - `LayoutCssStyle.hapticPrepare` (`61114`) in any compiled constant table, or
    /// - the `device` resource shape exposing `"supportsHaptics"`.
    pub fn uses_haptics(&self) -> bool {
        use crate::flow::{KEYFRAME_HAPTIC_TYPE_KEY, LAYOUT_CSS_STYLE_HAPTIC_PREPARE_KEY};

        if self.code.iter().any(|instr| matches!(instr, Instr::Haptic { .. })) {
            return true;
        }
        if self.motion_parts.iter().any(|p| p.kind == KEYFRAME_HAPTIC_TYPE_KEY)
            || self.follow_parts.iter().any(|p| p.kind == KEYFRAME_HAPTIC_TYPE_KEY)
            || self.exit_objects.iter().any(|p| p.kind == KEYFRAME_HAPTIC_TYPE_KEY)
            || self.element_objects.iter().any(|p| p.kind == KEYFRAME_HAPTIC_TYPE_KEY)
        {
            return true;
        }
        if self.constants.iter().any(|c| c.property == LAYOUT_CSS_STYLE_HAPTIC_PREPARE_KEY)
            || self.site_constants.iter().any(|c| c.property == LAYOUT_CSS_STYLE_HAPTIC_PREPARE_KEY)
            || self.motion_constants.iter().any(|c| c.property == LAYOUT_CSS_STYLE_HAPTIC_PREPARE_KEY)
            || self.follow_constants.iter().any(|c| c.property == LAYOUT_CSS_STYLE_HAPTIC_PREPARE_KEY)
            || self.exit_constants.iter().any(|c| c.property == LAYOUT_CSS_STYLE_HAPTIC_PREPARE_KEY)
        {
            return true;
        }
        self.resources.iter().any(|resource| {
            self.string(resource.name) == Some("device")
                && self.fields_of(resource.ty).is_some_and(|fields| {
                    fields
                        .iter()
                        .any(|field| self.string(field.name) == Some("supportsHaptics"))
                })
        })
    }
}

/// A number that is a whole count no larger than `MAX_ENTRY_ID`, as an id
/// or a next id.
fn whole_id(value: &Value) -> Option<u64> {
    match value {
        Value::Number(n) if n.get() >= 0.0 && n.get().fract() == 0.0 && n.get() <= MAX_ENTRY_ID as f64 => Some(n.get() as u64),
        _ => None,
    }
}

/// Whether a value of the router's type is a stack in what is a stack's
/// own: its next id a whole number from 1 to `MAX_ENTRY_ID`, and its
/// entries' ids whole numbers that rise from above 0, each below that next
/// id. That each entry is one a step of the plan could make is the fit of
/// the value to its type ([`Tables::fits`]), which the caller has checked
/// first. How many entries the router's own slot may hold is the
/// machine's to check. The router's slot, and a router value anywhere
/// else ([`Tables::largest_kept`]), are each held to it.
pub fn stack_holds(value: &Value) -> bool {
    let Value::Record(fields) = value else {
        return false;
    };
    let [Value::List(entries), next] = fields.as_slice() else {
        return false;
    };
    let Some(next) = whole_id(next) else {
        return false;
    };
    if next < 1 {
        return false;
    }
    let mut below = 0;
    for entry in entries {
        let id = match entry {
            Value::Record(items) => items.first().and_then(whole_id),
            _ => None,
        };
        match id {
            Some(id) if id > below && id < next => below = id,
            _ => return false,
        }
    }
    true
}
