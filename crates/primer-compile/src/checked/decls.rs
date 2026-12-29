//! Declarations in a checked program: types, shapes, resources, sends, components and tasks.

#[allow(unused_imports)]
use primer_plan::{RouterOp, TextStyle};
#[allow(unused_imports)]
use std::sync::Arc;

#[allow(unused_imports)]
use crate::syntax::{Duration, Mode, Name, Operator, Side, Span, Text, TimeOfDay};
#[allow(unused_imports)]
use crate::words;
#[allow(unused_imports)]
use super::*;

/// The type of a value.
///
/// A core type is built from the built-in types, enums and shapes, by
/// lists, `?` and maps keyed by an enum. The others are where this says,
/// and nowhere else:
///
/// - An action ([`Ty::Action`]) is the type of a prop: `action` or
///   `action(T)`, taking core values, and only run.
/// - [`Ty::Stated`] is the type of a parameter with no type, on a `source`
///   or `send` line with no steps beneath it, or its `?`: each argument
///   handed to one is a value of a declared shape ([`Ty::Shape`]).
///
/// Every other declaration and every other expression has a core type.
///
/// [`Ty::Refused`] is never anywhere in a [`Checked`].
///
/// A type's deepest value is at most
/// [`primer_plan::limits::MAX_VALUE_DEPTH`] levels deep, and each level of its
/// tree is a level of that value, so its tree is no deeper. A shape is
/// named by its id, never written out.
#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    Number,
    Boolean,
    /// `string`.
    Text,
    Duration,
    Moment,
    Enum(EnumId),
    Shape(ShapeId),
    /// A declared top-level associated-value enum (`enum Name`), nominal by id.
    TaggedEnum(TaggedEnumId),
    List(Box<Ty>),
    Optional(Box<Ty>),
    /// A map from a key to a value of `value`. Keyed by an enum, it holds a
    /// value for every value of the enum.
    Map { key: Key, value: Box<Ty> },
    /// `action`, or `action(T)`: an action and the values it takes, in
    /// order.
    Action(Vec<Ty>),
    /// The router a `routes` table declares: read only as the first value
    /// of the router's functions, and written only from them.
    Router,
    /// A place to go, `path("detail", id)`: handed only to `push`,
    /// `replace` and `go`.
    Place,
    /// An entry of the stack: its `id`, `name` and `params`.
    Entry,
    /// What `e.params` is: a parameter of the entry's route is read from it
    /// by name.
    Params,
    /// A parameter with no type, `props`: each call states its type by
    /// handing a value of a shape declared or brought in, and the plan has
    /// a row of the declaration for each shape stated
    /// (`emit::Emit::extern_for`).
    Stated,
    /// What the checker gives a value it has refused, so that one mistake
    /// is refused once and not again at every place it reaches. It is a
    /// type of its own, apart from every type a program can have, and it
    /// is never in a [`Checked`]: each place that makes one refuses, and
    /// [`crate::check`] gives a program only when nothing was refused.
    Refused,
}

impl Ty {
    /// Whether this is the type of a parameter with no type, [`Ty::Stated`]
    /// or its `?`: a call states it, or leaves out the `?` one.
    pub fn stated(&self) -> bool {
        match self {
            Ty::Stated => true,
            Ty::Optional(inner) => **inner == Ty::Stated,
            _ => false,
        }
    }
}

/// What a map is keyed by: an enum, which it holds a value for each value
/// of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Enum(EnumId),
}

/// `name: type`, declared.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldDecl {
    pub span: Span,
    pub name: Name,
    pub ty: Ty,
    /// Optional human-readable label on a shape's field (`label="..."`, UNIV-7310).
    pub label: Option<String>,
    /// The rules a shape's field carries after its type, each one that
    /// fits it, in the order written. Empty for every other field.
    pub rules: Vec<Rule>,
}

/// A rule on a shape's field, checked: what the plan's `rules` table holds
/// for the field ([`primer_plan::RuleKind`]), and where it is written.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub span: Span,
    pub kind: primer_plan::RuleKind,
}

/// A list of an enum's values as written, `enum<"annual", "monthly">`: one
/// for each order a set of values is written in. Its order is what a
/// message prints, and its first value is the empty value of a place that
/// writes it.
#[derive(Debug, Clone, PartialEq)]
pub struct EnumDecl {
    /// Its members, in the order written.
    pub values: Vec<String>,
    /// Its set, a position in [`Checked::sets`].
    pub set: usize,
}

/// A set of an enum's values, in the order of the first list of it the
/// checker meets. A value is its position here, in every list that writes
/// the set; the plan holds it as its word.
#[derive(Debug, Clone)]
pub struct EnumSet {
    pub values: Vec<String>,
    /// Each value's position in `values`, found by its text: the index the
    /// checker built as it kept the set, handed on so a value is looked up
    /// once and not by reading the set ([`Checked::holds_value`]).
    pub(crate) positions: crate::hashed::HashMap<String, usize>,
}

/// Two sets are equal when they list the same values in the same order:
/// `positions` is worked out from `values`, and is never walked.
impl PartialEq for EnumSet {
    fn eq(&self, other: &Self) -> bool {
        self.values == other.values
    }
}

/// What a read of the case name `id` names has every property of, where
/// that is more than the read itself: the value its view `match` matched,
/// the `?` taken off, out of `matched` ([`Checked::matched`]). A read of a
/// case name is what was matched; an analysis asks this of
/// [`Read::Matched`] and walks what it gives as it walks any value.
///
/// None for a `match` written in a value: its case name is read only in
/// its own case, so whatever walks the read walked what was matched where
/// the `match` is, and the read adds nothing to it (a name declared inside
/// what is walked is that walk's own). A `match` in lines gives its name
/// as a `let` ([`Read::Let`]). The one place this is said, for the
/// checker as it checks and for the emitter.
pub fn matched_subject(matched: &[Option<Expr>], id: usize) -> Option<&Expr> {
    matched.get(id).and_then(Option::as_ref)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapeDecl {
    pub file: FileId,
    pub span: Span,
    pub name: Name,
    /// Optional human-readable title on a shape header (`label="..."`, UNIV-7310).
    pub label: Option<String>,
    /// In order: a field is its position.
    pub fields: Vec<FieldDecl>,
    /// Field names declaring an explicit `= <default>` expression.
    pub defaulted_fields: Vec<String>,
    /// Whether it holds an entry of the stack, in a field or in a shape a
    /// field holds, however deep.
    pub holds_entry: bool,
    /// How deep its deepest value is, as the machine counts a value: 1
    /// more than its deepest field ([`Checked::depth`]).
    pub depth: u32,
    /// Non-library files where this shape is in scope (either declared locally,
    /// brought in via `use` / re-export / alias, or built-in and unshadowed).
    pub in_files: Vec<FileId>,
}

/// One variant of a declared [`TaggedEnumDecl`].
#[derive(Debug, Clone, PartialEq)]
pub struct VariantDecl {
    pub span: Span,
    pub name: Name,
    /// Positional payload fields, in declaration order (empty for unit variants).
    pub fields: Vec<FieldDecl>,
}

/// A declared top-level associated-value enum (`enum Name`).
#[derive(Debug, Clone, PartialEq)]
pub struct TaggedEnumDecl {
    pub file: FileId,
    pub span: Span,
    pub name: Name,
    /// Variants in declaration order (non-empty).
    pub variants: Vec<VariantDecl>,
    /// Whether any variant payload holds an entry/router/params.
    pub holds_entry: bool,
    /// Deepest runtime value depth across all variants:
    /// `1 + max(1, max over variants & fields of field.depth)`.
    pub depth: u32,
    /// Non-library files where this enum is in scope.
    pub in_files: Vec<FileId>,
}

/// How a `Read::Matched(id)` view binder extracts its payload value from
/// [`Checked::matched`]`[id]`.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchedExtract {
    pub enum_id: TaggedEnumId,
    /// `(variant_index, field_index)` pairs from which this binder extracts its
    /// payload (1 entry for single-variant arms/`if case`, 2+ for shared OR arms).
    pub from: Vec<(usize, usize)>,
    /// Type of the bound payload value.
    pub ty: Ty,
    /// Shared id grouping all binders of the same match arm / `if case` so
    /// the subject expression is evaluated once per arm.
    pub subject_group: usize,
}

/// `resource client|server <name>: <Type>`: a value a host hands in.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourceDecl {
    pub file: FileId,
    pub span: Span,
    pub name: Name,
    pub ty: Ty,
    /// The side whose host hands it in.
    pub from: Side,
    /// Optional `needs` capabilities declared on this library resource.
    pub needs: Option<crate::DeclaredNeeds>,
}

/// `send client|server name(parameters): Answer`: a send with an answer
/// type.
#[derive(Debug, Clone, PartialEq)]
pub struct ExternDecl {
    pub file: FileId,
    pub span: Span,
    pub name: Name,
    pub parameters: Vec<FieldDecl>,
    /// Where it runs.
    pub place: Side,
    /// The type of its answer: a shape for a send, any type for a source,
    /// and none for a source that leaves it to each read of it to say.
    pub answer: Option<Ty>,
    /// Declared with `source`: a resource of the root asks it, and
    /// nothing sends it.
    pub source: bool,
    /// The shapes its parameters with no type are handed ([`Handed`]).
    pub handed: Handed,
    /// Optional `needs` capabilities declared on this library extern.
    pub needs: Option<crate::DeclaredNeeds>,
}

/// `send client|server name(parameters)`: a send with no answer type.
#[derive(Debug, Clone, PartialEq)]
pub struct SendDecl {
    pub file: FileId,
    pub span: Span,
    pub name: Name,
    pub parameters: Vec<FieldDecl>,
    /// Where it runs.
    pub place: Side,
    /// The shapes its parameters with no type are handed ([`Handed`]).
    pub handed: Handed,
    /// Optional `needs` capabilities declared on this library send.
    pub needs: Option<crate::DeclaredNeeds>,
}

/// The shapes the calls of one `source` or `send` hand each of its
/// parameters with no type, in this program: each call the checker takes
/// adds the shape it states ([`Handed::hand`]), once. The one record of
/// that fact: the plan's row for a call is chosen by the shapes it states,
/// each one of these, and a test's path into such a parameter,
/// `props.plan`, names a field one of them has.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Handed {
    /// Each parameter by its position, with a shape handed to it, in the
    /// order first handed.
    shapes: Vec<(usize, ShapeId)>,
    /// The same pairs, to tell one already there without a walk of them.
    known: std::collections::BTreeSet<(usize, ShapeId)>,
}

impl Handed {
    /// The shapes the parameter at `parameter` is handed, in the order
    /// first handed: none for a parameter with a type, or one no call
    /// gives.
    pub fn of(&self, parameter: usize) -> impl Iterator<Item = ShapeId> + '_ {
        self.shapes.iter().filter(move |(at, _)| *at == parameter).map(|(_, shape)| *shape)
    }

    /// A call hands `shape` to the parameter at `parameter`.
    pub(crate) fn hand(&mut self, parameter: usize, shape: ShapeId) {
        if self.known.insert((parameter, shape)) {
            self.shapes.push((parameter, shape));
        }
    }
}

/// `fn name(parameters): Type = value`: its body is worked out where it
/// is called.
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionDecl {
    pub file: FileId,
    pub span: Span,
    pub name: Name,
    pub parameters: Vec<FieldDecl>,
    pub returns: Ty,
    pub body: Expr,
}

/// A `derive` outside any component: a fact about the person.
#[derive(Debug, Clone, PartialEq)]
pub struct FactDecl {
    pub file: FileId,
    pub span: Span,
    pub name: Name,
    pub ty: Ty,
    pub value: Expr,
    /// Whether it reads something only the server works out: a resource
    /// or a fact that does.
    pub server: bool,
}

/// One slot declared by a component (`slot` or `slot <name>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotDecl {
    /// `None` for the unnamed default `slot`, or `Some(name)` for `slot <name>`.
    pub name: Option<String>,
    pub span: Span,
    /// Whether any `children` placement for this slot in the component's view
    /// specifies default fallback nodes.
    pub has_fallback: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComponentDecl {
    pub file: FileId,
    pub span: Span,
    pub name: Name,
    /// Whether it is the program.
    pub root: bool,
    /// Whether this component was explicitly marked with `export component` or
    /// re-exported via `export use`.
    pub explicitly_exported: bool,
    /// Where it is marked `transferable`, when it is: one living instance
    /// of it flies between two of its uses a `move` row pairs
    /// ([`crate::emit::moves`]). A page's mark is refused
    /// (`transferable.page`).
    pub transferable: Option<Span>,
    /// Where it declares the unnamed default `slot`, when it takes direct
    /// child elements from its use sites.
    pub slot: Option<Span>,
    /// All slots declared by this component (unnamed default slot and named
    /// `slot <name>` declarations), in declaration order.
    pub slots: Vec<SlotDecl>,
    /// Whether any expression in this component calls `has_slot()` or
    /// `has_slot(<name>)`, requiring call-site specialization in `emit/slots.rs`.
    pub uses_has_slot: bool,
    /// Present when this component was synthesized as a slot fill during slot
    /// lowering (`emit/slots.rs`):
    /// - `Some(Some(receiver))`: mounted via `RegionKind::Children` in `receiver`
    ///   (inherits `receiver`'s single shared layout context at emit).
    /// - `Some(None)`: mounted via a specialized `ViewNode::Use` inside a
    ///   specialized receiver clone (`placed_site` sets layout per placement).
    pub slot_fill: Option<Option<ComponentId>>,
    /// For a specialized receiver clone created by `emit/slots.rs`: each
    /// `(use_span, target_component)` inside `view` that leads to the lowered
    /// slot fill (either a replaced `children` placement or a forwarding use).
    pub slot_uses: Vec<(Span, ComponentId)>,
    pub props: Vec<FieldDecl>,
    pub states: Vec<StateDecl>,
    pub derives: Vec<DeriveDecl>,
    /// Its `mutation`s, in the order written. Only the root has any.
    pub mutations: Vec<MutationDecl>,
    /// Its resources that ask a source, in the order written. Only the
    /// root has any.
    pub reads: Vec<ReadDecl>,
    /// The states in the order written, then the derives and the root's
    /// resources that ask a source in an order in which each reads only
    /// the ones before it: a resource's `when` and arguments, and a derive
    /// that reads a resource, come after what they read. A state's start
    /// reads no state or derive.
    pub value_order: Vec<Value>,
    pub actions: Vec<ActionDecl>,
    /// The router of the root's `routes` table, in a program that has
    /// one: which component each route shows and how.
    pub router: Option<RouterDecl>,
    /// Its `on` lines, in the order written: the plan's first entry rows,
    /// in that order. Only the root has any.
    pub hearings: Vec<HearingDecl>,
    /// Its tasks, in the order written. Only the root has any.
    pub tasks: Vec<TaskDecl>,
    /// What it shows, in the order written: empty when it has no `view`.
    /// The root has none.
    pub view: Vec<ViewNode>,
    /// Host-read tags written in its view, in the order written.
    pub host_tags: Vec<HostTagDecl>,
    /// Present when this component is a recording (its view holds a
    /// `recording-device`): its validated size and `keyframes` block.
    /// A recording component never ships to a phone or the server.
    pub recording: Option<RecordingInfo>,
    /// Its `test` blocks, in the order written. Only the root has any: a
    /// test elsewhere is refused (`test.file`).
    pub tests: Vec<TestDecl>,
    /// Its one state machine, when it writes an `animator`.
    pub animator: Option<AnimatorDecl>,
}

/// Validated metadata of a recording component (one whose view writes a
/// `recording-device`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordingInfo {
    /// Root element `width`, in whole even points.
    pub width: u32,
    /// Root element `height`, in whole even points.
    pub height: u32,
    /// The `keyframes` block its root element plays, a position in
    /// [`Checked::keyframes`].
    pub keyframes: usize,
}

impl ComponentDecl {
    /// Whether this component is a recording (its view holds a
    /// `recording-device`) and therefore never ships.
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// Whether the Experience of this root can be alive with no component
    /// showing: it has a task, which keeps it alive then. The
    /// one place this is decided (`persist.missing`).
    pub fn alive_between_screens(&self) -> bool {
        !self.tasks.is_empty()
    }
}

/// `mutation name: Answer [queue | parallel] [refreshes …] [then action] [else action]`:
/// where the answers of the sends made into it land.
#[derive(Debug, Clone, PartialEq)]
pub struct MutationDecl {
    pub span: Span,
    pub name: Name,
    /// The shape of the answers it holds.
    pub ty: Ty,
    /// `queue` or `parallel`; with neither, the newest send wins.
    pub mode: Option<Mode>,
    /// The root action, by position, run once each time an answer lands.
    pub then: Option<usize>,
    /// Whether `then` accepts 1 parameter (the unwrapped answer of type `ty`).
    pub then_takes_value: bool,
    /// The root action, by position, run once each time a send fails at
    /// transport.
    pub else_action: Option<usize>,
    /// Whether `else_action` accepts 1 parameter (the `Failure` record).
    pub else_takes_failure: bool,
    /// The root's resources that ask a source, by position, asked again
    /// each time an answer lands: ascending, each once.
    pub refreshes: Vec<usize>,
}

/// `resource taken = check(name=name) [when name != ""] [transient]`: a
/// read of a source, in the root.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadDecl {
    pub span: Span,
    pub name: Name,
    /// The source it asks.
    pub source: ExternId,
    /// The type of its answer, the source's or the one written at the
    /// read (`Checker::read_type`).
    pub ty: Ty,
    /// What it asks with, one for each of the source's parameters.
    pub arguments: Vec<Argument>,
    /// It asks only while this holds.
    pub when: Option<Expr>,
    /// Whether its `when` or arguments read something only the server
    /// works out, as [`DeriveDecl::server`]: whatever reads the resource,
    /// in any of the five ways, reads that too.
    pub server: bool,
    /// `transient` is written on it: its answer is kept off the person's
    /// device between launches.
    pub transient: bool,
    /// Optional declarative retry policy (`retry=backoff(...)`).
    pub retry: Option<primer_plan::ReadRetry>,
    /// Whether the server makes it ahead of time, by the checker's rule
    /// (`Checker::prepared`).
    pub prepared: bool,
    /// It reads `nuxie/person`'s `count` ([`crate::library::COUNT`]), the
    /// checker's word for it (`Checker::is_count`): nothing asks it. Her
    /// device and the server each keep the number as she tracks, so the
    /// plan holds it as a fact named by the read's call, never as a read
    /// row, and it is never prepared.
    pub count: bool,
    /// When this read calls a publish-time `nuxie/media` step or chain, its
    /// compile-time constant or finite-domain lookup table: no `ReadRow` or
    /// `ExternRow` is emitted.
    pub media_asset: Option<crate::media::MediaAsset>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StateDecl {
    pub span: Span,
    pub name: Name,
    pub ty: Ty,
    /// The starting value. It reads only what is fixed when the plan is
    /// made and, in a component that is not the root, the component's
    /// props.
    pub value: Expr,
    /// `persist` is written on it, a state of the root: its value is saved
    /// to the server as the person goes.
    pub persist: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeriveDecl {
    pub span: Span,
    pub name: Name,
    pub ty: Ty,
    pub value: Expr,
    /// As [`FactDecl::server`].
    pub server: bool,
}

/// Where an action may run (the machine document, section 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    /// It needs a client: it grows the stack, or makes a `send client`,
    /// itself or through an action it runs on a line; or it sends into a
    /// mutation whose `then` needs a client. An answer comes back where
    /// its call was made, so its `then` can run what needs a client only
    /// there (the plan's loader holds every action to this).
    Client,
    /// It needs the server: it makes a `send server` and needs no client.
    Server,
    /// Either.
    Either,
}

/// `on signed_up` in the root, and the line beneath it: the event it
/// hears, and the action that runs each time it happens.
#[derive(Debug, Clone, PartialEq)]
pub struct HearingDecl {
    pub span: Span,
    /// The event as the `on` line names it.
    pub event: Name,
    /// The name the host sends it by: an author's own event is its own
    /// name, and one a Nuxie library declares is `$` and its name,
    /// `$app_opened`.
    pub host: String,
    /// Where the event happens, and so the side that starts the
    /// Experience.
    pub side: Side,
    /// The event's values, in order, as its `event` line declares them.
    pub values: Vec<FieldDecl>,
    /// How often it may start an Experience for her: `Always` for the
    /// action alone, `Once` for `once(…)`, and `Every` for `per=`.
    pub limit: Frequency,
    /// The root action it runs, by position. It takes the first of the
    /// event's values, as many as it has parameters.
    pub action: usize,
    /// Whether it hears `nux/app`'s `navigate`
    /// ([`crate::library::NAVIGATE`]): the router's entry for an opened
    /// link's address, which starts nothing.
    pub navigate: bool,
    /// Optional finite owed delivery window (`within <dur>`), for `event server`
    /// hearings whose action needs a client.
    pub within: Option<Duration>,
    /// Optional fallback root action (`else <action>`) run when `within`
    /// expires while away.
    pub otherwise: Option<usize>,
    /// Canonical sorted capability names required to run this hearing
    /// (union of declared `needs` on `on` and its target action's requirements).
    pub needs: Vec<String>,
}

/// How often an `on` line may start an Experience for one person.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Frequency {
    /// Each time the event happens: the action alone.
    Always,
    /// `once(begin)`: one time ever.
    Once,
    /// `once(begin, per=7d)`: once in each span of this length, from the
    /// last start.
    Every(Duration),
}

/// `task name  when <condition> key=<value>` and its schedule, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskDecl {
    pub span: Span,
    pub name: Name,
    /// The condition that arms it, a boolean.
    pub when: Expr,
    /// When it changes while the task is armed, the task starts again: a
    /// string, a number, a boolean or an enum value.
    pub key: Option<Expr>,
    pub schedule: Schedule,
    /// The root action it runs, by position. It takes nothing.
    pub action: usize,
    /// Whether `when` can hold only while the person is here, so the task
    /// can come due only then. The one place this is decided is
    /// `only_while_here` in `check::flow`.
    pub only_here: bool,
    /// Whether its `when` or key reads what only the person's device
    /// knows, which the server is never told: a `resource client`, or a
    /// read of a `source client` (`reads_phone_fact` in `check`).
    /// The plan marks it, and the server never looks at it.
    pub phone: bool,
    /// When its `when` reads something other than state, the side that
    /// judges it with no Experience open, where it can start one: the side
    /// that runs it while she is away in an open Experience. The server
    /// for a task that can run while she is away
    /// ([`TaskDecl::runs_while_away`]); her device for one that holds only
    /// while she is here or reads what only her device knows, since her
    /// app is open whenever it can hold (`tasks` in `check::flow`). None
    /// for a task that only runs inside an Experience.
    pub starts: Option<Side>,
    /// `change(once(begin))`: it starts an Experience once ever for her,
    /// through an `on rest` row of its own.
    pub once: bool,
    /// Its waiting condition, a boolean: `when` with each part that reads
    /// a fact given the answer that helps it come true. The one place this
    /// is decided is `waiting_condition` in `check::flow`.
    pub waits: Expr,
    /// What the machine runs at the start to judge whether the task is
    /// standing, which then has no waiting condition in its row: each fact
    /// part and each clock part given the answer that helps, and each call
    /// part as written.
    pub open: Expr,
    /// Optional finite owed delivery window (`within <dur>`) for timed tasks
    /// whose action needs a client.
    pub within: Option<Duration>,
    /// Optional fallback root action (`else <action>`) run when `within`
    /// expires while away.
    pub otherwise: Option<usize>,
    /// Whether the task explicitly declared `needs server` (requiring a server
    /// runtime and refused in standalone mode).
    pub needs_server: bool,
    /// Canonical sorted capability names required to arm and run this task.
    pub needs: Vec<String>,
}

impl TaskDecl {
    /// Whether a task can run while the person is away, the server running
    /// it then: its `when` does not hold only while she is here
    /// (`only_here`) and it reads nothing only her device knows (`phone`).
    /// The one place this is decided: the rules of what runs while she is
    /// away (`away` in `check::flow`) and the side a task that starts an
    /// Experience is judged on (`starts`) both ask it.
    pub fn runs_while_away(only_here: bool, phone: bool) -> bool {
        !only_here && !phone
    }
}

/// When a task runs its action.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Schedule {
    /// `after(6h, a)`.
    After(Duration),
    /// `after(next 18:00, a)`.
    AfterNext(TimeOfDay),
    /// `every(1h, a)`.
    Every(Duration),
    /// `change(a)`.
    Change,
}

/// A `preview` block, checked: its file, spans, target component (always
/// declared in `file` and never the root), optional `color-scheme`, and each
/// non-action prop's checked expression.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewDecl {
    pub file: FileId,
    /// The whole `preview` block: its heading line and its use.
    pub span: Span,
    /// The quoted name on the `preview` line.
    pub name: Text,
    /// The component use beneath the `preview` line.
    pub use_span: Span,
    /// The component it previews.
    pub component: ComponentId,
    /// Optional `color-scheme` fixed on the preview's use.
    pub scheme: Option<Scheme>,
    /// Each prop given on the preview's use, in the component's prop order.
    pub props: Vec<PreviewPropDecl>,
}

/// One prop filled on a `preview`'s use.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewPropDecl {
    /// Position in the component's `props` list.
    pub prop: usize,
    /// The checked expression for this prop's value.
    pub value: Expr,
}

/// A value written on a `person`'s `given` line, matching `PlayWorld`'s
/// `WorldValue` (`none`, boolean, finite number, or string / enum word).
#[derive(Debug, Clone, PartialEq)]
pub enum PersonValue {
    None,
    Boolean(bool),
    Number(f64),
    String(String),
}

/// One checked `given` line of a top-level `person` block.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonGivenDecl {
    pub span: Span,
    /// The root `resource` name (`pro`, `who`, `headline`, `annual_product`).
    pub read: String,
    /// Optional shape field on that resource (`plan`, `owned`).
    pub field: Option<String>,
    pub value: PersonValue,
}

/// A checked top-level `person "<Name>"` block from the root file: carried
/// only for the editor map and never emitted to a device or the server.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonDecl {
    pub file: FileId,
    /// The whole `person` block: its heading line and any `given` lines beneath it.
    pub span: Span,
    /// The quoted name on the `person` line.
    pub name: Text,
    /// Its `given` lines in source order (may be empty).
    pub given: Vec<PersonGivenDecl>,
}
