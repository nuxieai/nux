//! The root's tests, written as plain data beside the plan: each step with
//! nothing left to resolve, for a harness that runs plans.
//!
//! A test changes nothing in the plan. It names rows the program made
//! (what a host answers, routes, actions, sends, mutations) and never
//! makes one: a `given` of something the program never reads is refused
//! (`test.not_answered`), and so is an answer to a send it never sends
//! into a mutation, and `expect sent` or `expect not sent` of a send it
//! never makes (`test.sent`), and `expect called` or `expect not called`
//! of a send it never sends into a mutation (`test.called`). An `expect
//! saved` of a state that neither the author's `persist` nor a task's
//! `when` saves is refused (`test.saved`) once the plan is finished, where
//! the compiler's own mark is known ([`Emit::refuse_unsaved_expected`]).
//! A value is written as the plan's constant ([`Emit::fixed`]), whose
//! types the rows it is given to already made; that no type was made is
//! checked once all tests are written (a fault if one was).
//!
//! What a step carries:
//!
//! - A row of what the host answers, a route, an action, a mutation and a
//!   send, by its id in the plan: the plan holds each one's name, and a
//!   send's row the name and type of each field it carries. A host row is
//!   found by what was asked ([`known`](super::known)'s identity), never
//!   by its printed name.
//! - The event's name, as the step writes it: the host knows it by name.
//! - An element a step names by its `id`: on each component that has it, the
//!   component's row, the element's object, the region and arm of each
//!   view `if` above it with the condition as written and where, and the
//!   lines of its text, their words written out or their objects. The
//!   runner reads from these alone whether it is there and what it says.
//! - A moment or a length of time in the plan's units, milliseconds, on
//!   the test's own clock, which starts at midnight of day zero.
//!
//! Text is copied once for each step that writes it (a test's name, an
//! event, an `id`), and each copy is charged; a value is copied once more
//! for each `given` of one key of the same row, charged by its size.
//!
//! Every value a step carries, a `given`'s and an answer's fields, is held
//! to the plan's value limits by one function ([`Emit::within_limits`]),
//! and refused (`limit.plan`) where it is written when past them:
//! the machine turns away an event whose values are past them. A step as a
//! whole is held to what the machine admits as one event
//! ([`Emit::admitted`]).

use std::collections::BTreeMap;

use primer_plan::{ActionId, ComponentId, DeriveId, ExternId, FactId, Measure, MutationId, ObjectId, Place, Plain, ReadId, RegionId, ResourceId, RouteId, SlotId, StackRouteId, TypeId, Value};

use super::known::{Asked, Host};
pub use super::types::Conversion;
use super::{Emit, Stop};
use crate::checked::{AsWritten, CheckedStep, Compared, ExprKind, GivenKey, Held, HeldPart, HeldRead, HostKey, Key, Read, TestDecl, TestDoes, TestElement, Ty, Under};
pub use crate::checked::RowKeyLiteral;
pub use crate::checked::Typed;
pub use crate::checked::ReadIs;
pub use crate::checked::TestSettings;
use crate::refusals::{self as ids, Remedy, Written};
use crate::syntax::{Side, Span, TimeOfDay};
use crate::take_clock::{StepTiming, SwipeDirection};
use crate::words;

/// A test, compiled.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledTest {
    /// `test "name"`, without its quotes.
    pub name: String,
    /// The file the test is written in: its path, with `.pr`.
    pub file: String,
    /// Where the test is written in its file.
    pub span: Span,
    /// Each row the client works out on the person's clock (`until next
    /// 18:00`), which the test's host answers as the clock moves.
    pub times: Vec<NextTime>,
    /// The row of `nux/app`'s `device`, whether the person's device has
    /// a connection ([`crate::library::CONNECTION`]), when the program
    /// reads it: the test's host hands it in before the first step and
    /// sets it at each `offline` and `online`. None for a program that
    /// does not read it, and for a test that starts with `call`.
    pub connection: Option<ResourceId>,
    /// What the test's host answers from its start, before any step: the
    /// answer each read of the root starts with, as the `given`s before
    /// the test's first step folded it ([`HostRow::Read`]), which no step
    /// carries.
    pub answers: Vec<Answered>,
    pub steps: Vec<TestStep>,
    /// Which kind of test it is: what it runs before its steps.
    pub kind: TestKind,
    /// Each device an `on` line names, in the order of its first use: the
    /// name of each device [`Act::On`] numbers, after the device with no
    /// name when the test has one. Empty for a test with no `on` line.
    pub devices: Vec<String>,
    /// Whether the test has a device with no name, device 0, which its
    /// steps act on until the first `on` line: there is one unless the
    /// test's first step is an `on` line. A test that starts with `call`
    /// has none.
    pub unnamed: bool,
    /// What every device of the test starts with of what the person's
    /// device gives the Experience, before its first step: the size each
    /// presented page is given, the scheme and the body text size, each as
    /// the test's own line or its test file's gives it, and none of a kind
    /// neither writes ([`TestSettings`]). A change between steps, and what
    /// a device an `on` line names starts with, is a step
    /// ([`Act::Size`], [`Act::Scheme`], [`Act::TextSize`]). None of any
    /// kind for a test that starts with `call`.
    pub settings: TestSettings,
    /// For a `take`, its total length on the take's own clock, in
    /// milliseconds, worked out once by the compiler; `None` for a `test`.
    pub duration_ms: Option<i64>,
    /// Canonical capability names required by each root `on` hearing, keyed by
    /// host event name, used by test runners to enforce `provide` overrides.
    pub hearing_needs: Vec<(String, Vec<String>)>,
    /// Canonical capability names required by each root `task`, keyed by task
    /// name, used by test runners to enforce `provide` overrides.
    pub task_needs: Vec<(String, Vec<String>)>,
    /// Canonical capability names required by each root `action`, keyed by
    /// action name, used by test runners to enforce `provide` overrides on
    /// scene handlers and other action dispatches.
    pub action_needs: Vec<(String, Vec<String>)>,
}

/// The kinds of compiled story: a test that plays a person, a `take` that
/// plays a person, and a test that starts with `call`, which runs a send's
/// steps on a call's record of the server program.
#[derive(Debug, Clone, PartialEq)]
pub enum TestKind {
    /// A test that runs the root, on the Experience plan.
    Component,
    /// A `take` that runs the root, on the Experience plan.
    Take,
    /// `call send name=value`: the server program's call of `send`, its
    /// parameters these values by position, its `call` line at `at`.
    Call { send: String, fields: Vec<Value>, at: Span },
}

/// What a step answers a send or a source with.
#[derive(Debug, Clone, PartialEq)]
pub enum ReplyParts {
    /// The fields of a shape, in its order: the answer the declaration
    /// says, or the one shape every read and `let` of a source that says
    /// none states.
    Fields(Vec<Value>),
    /// The one value of an answer the declaration says, of any type but a
    /// shape.
    One(Value),
    /// To a source that does not say what it answers: the value as
    /// written. The runner takes it as the type of the read or `let` whose
    /// ask it answers, when it answers (`Tables::reply_taken_as`), as a
    /// real host's reply is taken; one it cannot be taken as is that
    /// read's `shape` failure.
    Written(Plain),
}

/// A row of what the host answers, and the value it answers.
#[derive(Debug, Clone, PartialEq)]
pub struct Answered {
    pub row: HostRow,
    pub value: Value,
}

/// A row of the plan that holds the next moment the person's clock shows
/// a time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextTime {
    pub row: ResourceId,
    pub hour: u8,
    pub minute: u8,
}

/// One step, the line it is written on, and for a `take`, when it starts
/// and how long it lasts on the take's own clock.
#[derive(Debug, Clone, PartialEq)]
pub struct TestStep {
    pub span: Span,
    pub act: Act,
    pub timing: Option<StepTiming>,
}

/// A row of what the host answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRow {
    /// Worked out on the server and handed in.
    Fact(FactId),
    /// Asked of the client.
    Resource(ResourceId),
    /// A read of the root that asks a source, which the host already
    /// holds an answer for when the Experience starts: given before the
    /// test's first step, and handed at every start of the test by the
    /// side whose source it is.
    Read(ReadId),
}

/// What a step does or expects.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// The host answers this row with this value from now on: the whole
    /// row's value, with every key or field an earlier `given` of the same
    /// test set and the rest the empty value of its type. Of a row the app
    /// answers, only the `given`s on the same device count: each device
    /// folds its own. Never of a read's row: that is in
    /// [`CompiledTest::answers`].
    Given { row: HostRow, value: Value },
    /// The clock moves to this moment.
    ClockTo(i64),
    /// The clock moves on by this many milliseconds.
    ClockBy(i64),
    /// The app or the server tells the side that starts what hears it
    /// this event, by the name the host sends it by, with the values the
    /// action it starts takes, in order.
    Event { name: String, side: Place, fields: Vec<Value> },
    /// In a `take`: pauses the take's own clock by this many milliseconds.
    Wait(i64),
    /// The person taps the element on the instance on top, when it is
    /// there.
    Tap(Element),
    /// The person taps the element twice in sequence on the instance on
    /// top, when it is there.
    TapTwice(Element),
    /// The person presses and holds the element on the instance on top,
    /// when it is there.
    Press(Element),
    /// The person presses a keyboard key (e.g. `"Escape"` to dismiss the topmost overlay).
    PressKey(String),
    /// The person focuses a focusable control on the instance on top.
    Focus(Element),
    /// The person blurs the currently focused control on the instance on top.
    Blur(Element),
    /// The person types into the `input` on the instance on top, when it
    /// is there: text that replaces what is in it, or Return.
    Type { element: Element, typed: Typed },
    /// The person moves the `slider` on the instance on top to `value`.
    Slide { element: Element, value: f64 },
    /// The person chooses `value` in the `select` on the instance on top.
    Select { element: Element, value: String },
    /// Sets the capabilities provided to the test runtime (`provide ...`).
    Provide(Vec<String>),
    AppCloses,
    AppOpens,
    Offline,
    Online,
    /// The steps after this one act on this device: its number among the
    /// test's devices, 0 the device with no name when the test has one,
    /// then each of [`CompiledTest::devices`] in order. A number's first
    /// use is a device with the app closed and a connection.
    On(u8),
    /// The oldest send or ask of `ext` still out is answered with these
    /// parts.
    Reply { ext: ExternId, reply: ReplyParts },
    /// The oldest send of `ext` still out fails with the failure code at
    /// this position among the codes, and this reason and message.
    Fail { ext: ExternId, code: usize, reason: String, message: String },
    /// The route on top, or none.
    ExpectRoute(Option<RouteId>),
    /// In a plan with a router: the route of the entry on top, or none.
    ExpectEntry(Option<StackRouteId>),
    /// In a plan with a router: the sheet whose part of the stack is on
    /// top is swiped down. The runner finds it by native page
    /// (`nux_machine::page`): the bottom of the native page on top when it
    /// is a sheet, else the nearest sheet below a run of pushed pages with
    /// no cover between. What the swipe does is the machine's rule over the
    /// plan's `swipe_controls` (`nux_machine::swipe_would`): it reads the
    /// top entry of the sheet's part, a `fade` or `none` row drawn inside
    /// one of its pages included; it presses there the control the sheet's
    /// row names, does nothing while that control is disabled, and where
    /// that entry shows no such control, closes the sheet with everything
    /// over it.
    Swipe,
    /// In a plan with a router: the pushed page on top is swiped from the
    /// edge. It is the bottom of the native page on top, a push with an
    /// entry beneath it. The swipe presses the control its own row names on
    /// the top entry of that page, and does nothing while that control is
    /// disabled; where the row names none, or that entry shows no such
    /// control, the page pops with the rows drawn inside it. The rule is as
    /// for [`Act::Swipe`].
    SwipeBack,
    /// Swipes an element in `direction` by `share` of its box (0 to 1).
    /// `Left` delivers the element's `swipeleft=` action; `Right`
    /// delivers its `swiperight=` action; `Up` and `Down` need a screen.
    SwipeElement { element: Element, direction: SwipeDirection, share: f64 },
    /// Ballistic flick on an element in `direction` (needs a screen).
    Flick { element: Element, direction: SwipeDirection },
    /// Scrolls a `scroll` element by `(x, y)` points (needs a screen).
    Scroll { element: Element, x: f64, y: f64 },
    /// Scrolls a `scroll` element to a 0-based snap index (when snapped) or
    /// offset in points.
    ScrollTo { element: Element, target: f64 },
    /// Drags an element with `-primer-drag-timeline=`, a `scene3d`, a `canvas`,
    /// or a `model3d` with `orbit` enabled by `(x, y)` points (needs a screen).
    Drag { element: Element, x: f64, y: f64 },
    /// Pulls the sheet on top by `(x, y)` points (needs a screen).
    PullSheet { x: f64, y: f64 },
    /// The platform's own back action on the top page or sheet.
    Back,
    /// An opened link's address handed to the record, as an app hands it:
    /// taken when the record is open and the plan's router matches it
    /// (`nux_machine::takes`), and then delivered as the `navigate` event.
    /// With `refused`, the address is expected turned away.
    Navigate { address: String, refused: bool },
    /// The record owes this action.
    ExpectOwed(ActionId),
    /// The side holding the record.
    ExpectHeld(Place),
    ExpectEnded,
    /// What `read` reaches in the record holds `value` (or, with `equal`
    /// false, does not), a value of the plan's type `ty`. `shapes` names
    /// each shape type `ty` reaches, so a runner can write a value of it
    /// as the author writes one. `empty`, for a read of a resource that
    /// asks a source, is what it reads before an answer lands: its type's
    /// empty value; none for any other row.
    ExpectState { read: StateRead, equal: bool, value: Value, ty: TypeId, shapes: Vec<ShapeName>, empty: Option<Value> },
    /// What `read` reaches in the record holds the tagged-enum variant named `variant`.
    ExpectStateIs { read: StateRead, variant: String, ty: TypeId, shapes: Vec<ShapeName>, empty: Option<Value> },
    /// The server has `value` for the slot of a root state marked
    /// `persist`, named `name` as written (or, with `equal` false, does
    /// not), a value of the plan's type `ty`; `shapes` as for
    /// [`Act::ExpectState`].
    ExpectSaved { slot: SlotId, name: String, equal: bool, value: Value, ty: TypeId, shapes: Vec<ShapeName> },
    /// The server has the tagged-enum variant named `variant` for persisted root slot `slot`.
    ExpectSavedIs { slot: SlotId, name: String, variant: String, ty: TypeId, shapes: Vec<ShapeName> },
    /// The mutation, named `name` as written, is `pending` (or, with
    /// `failed`, its latest send failed), or with `not` is not.
    ExpectAsked { mutation: MutationId, name: String, failed: bool, not: bool },
    /// The resource that asks a source, named `name` as written, has an
    /// ask out, failed its newest ask, or is current, as `is` says; or,
    /// with `not`, is not.
    ExpectRead { read: ReadId, name: String, is: ReadIs, not: bool },
    /// `expect state` on a compile-time constant resource (such as a
    /// publish-time media asset): `found` is the constant value already
    /// resolved along `path`.
    ExpectConstant { name: String, path: Vec<ReadPart>, equal: bool, found: Value, expected: Value, ty: TypeId, shapes: Vec<ShapeName> },
    /// `expect state pending(x)` / `failed(x)` / `current(x)` on a
    /// compile-time constant resource (never pending, never failed, always
    /// current).
    ExpectConstantRead { name: String, is: ReadIs, not: bool },
    /// The element is there, and its text is these words.
    ExpectText { element: Element, words: String },
    /// The element is there.
    ExpectHas(Element),
    /// The element is not there.
    ExpectMissing(Element),
    /// The focusable control (or `none`) currently holds focus on the instance on top.
    ExpectFocused(Option<Element>),
    /// Since the last step that named this send, or the test's start, the
    /// Experience made exactly one send of it whose fields named hold
    /// these values; the fields not compared may hold anything. `send` is
    /// one row of the declaration, and a send through any row of its name
    /// is one of it: a declaration with a parameter with no type has a row
    /// for each shape its calls state (`Emit::extern_for`). `shapes` names
    /// each shape type the send's fields reach, through every row, so a
    /// runner can write any send of it as the author writes one.
    ExpectSent { send: ExternId, fields: Vec<SentValue>, shapes: Vec<ShapeName> },
    /// Since the last step that named this send, or the test's start, the
    /// Experience made no send of it, through any row of its name.
    ExpectNotSent { send: ExternId, shapes: Vec<ShapeName> },
    /// Since the last step that named this send, or the test's start, the
    /// Experience sent it into a mutation exactly once, through any row of
    /// its name, with the parameters compared, each by its name, handed
    /// these values; the others may hold anything. `shapes` names each
    /// shape type its parameters reach.
    ExpectCalled { ext: ExternId, fields: Vec<CalledValue>, shapes: Vec<ShapeName> },
    /// Since the last step that named this send, or the test's start, the
    /// Experience sent it into no mutation.
    ExpectNotCalled { ext: ExternId, shapes: Vec<ShapeName> },
    /// Since the last `expect haptic` / `expect not haptic` step (or test start),
    /// the Experience emitted exactly one haptic matching `preset` (and matching
    /// `intensity` within `1e-4` when written).
    ExpectHaptic { preset: String, intensity: Option<f32> },
    /// Since the last `expect haptic` / `expect not haptic` step (or test start),
    /// the Experience emitted no haptic (or none matching `preset` when written).
    ExpectNotHaptic { preset: Option<String> },
    /// The top presentation resolves to this status-bar state (`"light-content"`,
    /// `"dark-content"`, or `"hidden"`).
    ExpectStatusBar(primer_plan::ResolvedStatusBar),
    /// The top presentation resolves to this home-bar state (`"light-content"`,
    /// `"dark-content"`, or `"auto-hide"`).
    ExpectHomeBar(primer_plan::ResolvedHomeBar),
    /// From now on each page presented is given this width and height, in
    /// points, with no insets: on the device the steps act on, or, before
    /// any [`Act::On`], on every device, those made later too.
    Size { width: u32, height: u32 },
    /// From now on the scheme is dark, or light, on the same devices.
    Scheme { dark: bool },
    /// From now on reduced motion is on (`reduce`) or off (`no-preference`),
    /// on the same devices.
    Motion { reduce: bool },
    /// From now on the body text size, one `rem`, is this many points, on
    /// the same devices.
    TextSize(f64),
}

/// A parameter `expect called` compares: its name, by which each call is
/// read through its own row, and what it is compared with.
#[derive(Debug, Clone, PartialEq)]
pub struct CalledValue {
    pub parameter: String,
    /// The fields within the parameter's value it compares, `product.id`:
    /// none for the whole value.
    pub path: Vec<String>,
    pub value: Compare,
}

/// What a parameter, or a field within one, is compared with: a value
/// written out, of its type; one key of what a host answers, read when the
/// step runs (`expect called` only); or a value written within a parameter
/// with no type, or as the whole of one, as written ([`Stated`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Compare {
    Written(Value),
    Answer(HostRead),
    Stated(Stated),
}

/// A value a test compares within a parameter with no type, or as the
/// whole of one, `props.plan="annual"` or `props=Bought(plan="annual")`:
/// as written, since each call states the parameter's shape. The runner
/// reaches the field through the row a send or a call went through and
/// takes the value as that field's type there (`Tables::taken_as`), the
/// one rule a written answer is taken by, then compares; one it cannot be
/// taken as does not hold. `rows`, for a whole parameter compared with a
/// shape written out: the rows of the declaration whose calls stated that
/// shape for it (`Emit::extern_for`), and a send or a call through any
/// other row does not hold it. None: a send through any row may.
#[derive(Debug, Clone, PartialEq)]
pub struct Stated {
    pub plain: Plain,
    pub rows: Option<Vec<ExternId>>,
}

/// One key of what a host answers, `prices["monthly"].amount`: the row, the
/// key's position in the row's record, each field below it, and how the
/// author wrote it. Read from what the test's host answers the row when
/// the step runs, or the row's empty value while it has not answered, then
/// turned into the parameter's type as the call turns what it hands
/// (`conversion`), and compared in that type.
#[derive(Debug, Clone, PartialEq)]
pub struct HostRead {
    pub row: HostRow,
    /// As written: `prices["monthly"].amount`.
    pub spelled: String,
    /// The map as written, `prices`, or the call, `price_of(…)`.
    pub base: String,
    pub key: ReadPart,
    /// Each key of the map, by its field in the row's record: the text
    /// order of the enum's values.
    pub keys: Vec<String>,
    /// Each field below the key, `ReadPart::Field`.
    pub path: Vec<ReadPart>,
    pub empty: Value,
    /// From the type the read reaches to the parameter's.
    pub conversion: Conversion,
}

/// A field `expect sent` compares: the parameter by its name among the
/// fields the send's row carries, each field within its value by name
/// (`props.plan`; none for the whole value), and the value written out:
/// of that field's type ([`Compare::Written`]), or as written within a
/// parameter with no type ([`Compare::Stated`]). By name, since the rows
/// of one declaration may carry their parameters at different positions.
#[derive(Debug, Clone, PartialEq)]
pub struct SentValue {
    pub parameter: String,
    pub path: Vec<String>,
    pub value: Compare,
}

/// An element a step names by its `id`: on each component a route
/// presents whose view (or nested component / keyed `for` row) has the `id`,
/// where it is. It is there when the Experience is open, the app is open,
/// the component on top is one of these, each enclosing `if`/`match` above
/// it shows its side, and every keyed `for` row along `within` is rendered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// The `id`, as written between its quotes.
    pub id: String,
    /// Optional `in "<scope>"` ancestor component scope IDs, outermost first.
    pub scopes: Vec<String>,
    /// Optional `key=<lit>[, <lit>...]` row key literals, outermost first.
    pub keys: Vec<RowKeyLiteral>,
    pub on: Vec<ElementOn>,
}

/// An element of one presented component's view, inside a nested component,
/// or inside a keyed `for` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementOn {
    /// The presented component's row, and its name.
    pub component: ComponentId,
    pub screen: String,
    /// Each use or keyed `for` row the element is within, from the presented
    /// component's view down: the machine's path to the instance whose view
    /// holds it (none for its own), and that component's row.
    pub within: Vec<Within>,
    pub view: ComponentId,
    /// The element's object, in `view`: an element with an `id`, and the
    /// element at the top of a used component's view, is always one.
    pub object: ObjectId,
    /// Each view `if` above it on the presented component, outermost first.
    pub under: Vec<IfSide>,
    /// Additional view `if`/`match`/conditional-`children` guards on nested
    /// components or `for` rows along `within`, paired with the prefix length
    /// of `within` at which each guard lives.
    pub nested_under: Vec<(usize, IfSide)>,
    /// The `text` lines its text is read from, in the order written: its
    /// own words, or the lines inside it. Their words, each counted only
    /// when the line is there, joined with one space, are its text; the
    /// runs of one paragraph are one line ([`TextPart::paragraph`]).
    pub lines: Vec<TextPart>,
}

/// Which instance inside a region a [`Within`] step enters: one arm of a
/// component use / conditional / slot region, or one keyed row of a `for`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WithinKey {
    Arm(u32),
    Row(RowKeyLiteral),
}

/// One use or keyed `for` row an element is within: the region that shows it
/// and the arm or row key, as a step of the machine's path names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Within {
    pub region: RegionId,
    pub key: WithinKey,
}

/// One side of a view's `if`, or one case of a view's `match`: its
/// region, the arm that shows the side or case (0 the `if`'s own, 1 its
/// `else`; a case's position among the cases), the `if`'s condition or the
/// value the `match` matches as written, the case's pattern as written for
/// a case, and where the `if` or `match` is, in the file of its component
/// (its path, with `.pr`) and the line. For a side of an `if` with `else
/// if` lines, `chain` holds each of its conditions in order, as written,
/// with the line it is on, and `condition` is the side's own, empty for the
/// `else`; for any other side it is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IfSide {
    pub region: RegionId,
    pub arm: u32,
    pub condition: String,
    pub case: Option<String>,
    pub file: String,
    pub line: u32,
    pub chain: Vec<(String, u32)>,
}

/// A line whose words are part of an element's text: its words, the view
/// `if`s between the element and it, and where it is written. A run of a
/// paragraph names the line its paragraph is written on: the runs of one
/// paragraph are read as one line, their words joined with nothing
/// between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextPart {
    pub words: Words,
    /// Relative steps from the owning element's component down into any packed
    /// synthetic `$fb_*` fallback component that holds this text line.
    pub within: Vec<Within>,
    /// Emitted component holding this line's object when `within` is non-empty.
    pub view: Option<ComponentId>,
    pub under: Vec<IfSide>,
    /// Guards owned by components along `within` (depth `1..=within.len()`).
    pub nested_under: Vec<(usize, IfSide)>,
    pub file: String,
    pub line: u32,
    pub paragraph: Option<u32>,
}

/// The words of a line: written out, which the compiled step carries, or
/// read from what the line's object is given under `key` as the view
/// runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Words {
    Written(String),
    Read { object: ObjectId, key: String },
}

/// What `expect state` reads: a slot or a derive row of the root, then
/// each part below it. A value that may be `none` on the way is read
/// through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateRead {
    pub row: RootRow,
    /// The state's, the derive's or the mutation's name, as written.
    pub name: String,
    pub path: Vec<ReadPart>,
}

/// A slot, a derive row, a mutation row or a read row of the root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootRow {
    Slot(SlotId),
    Derive(DeriveId),
    Mutation(MutationId),
    Read(ReadId),
}

/// One part read below a root value, and how the author wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadPart {
    /// `.label`: a field of a shape, by its position in the record.
    Field { at: u32, name: String },
    /// `["annual"]`: the value of a map keyed by an enum, by the key's
    /// position in the record, which is its position in the enum.
    Key { at: u32, name: String },
    /// `[0]`: an item of a list, from 0.
    Item(u32),
}

/// A shape type of the plan, and the shape's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeName {
    pub ty: TypeId,
    pub name: String,
}

/// A row's key while a test's `given`s are folded into its value: the
/// row's kind, a fact, a resource or a read, then its number.
type RowKey = (u8, u32);

fn host_row(row: Host) -> HostRow {
    match row {
        Host::Fact(fact) => HostRow::Fact(fact),
        Host::Resource(resource) => HostRow::Resource(resource),
    }
}

fn row_key(row: HostRow) -> RowKey {
    match row {
        HostRow::Fact(fact) => (0, fact.0),
        HostRow::Resource(resource) => (1, resource.0),
        HostRow::Read(read) => (2, read.0),
    }
}

/// Whether the app answers a row, on each device for itself: a resource,
/// which the client is asked. The server answers a fact, the same for
/// every device. A read's held answer is given before the test's first
/// step and handed at every start of the test, so it is one fold for
/// every device.
fn app_answers(key: RowKey) -> bool {
    key.0 == 1
}

/// The devices of a test while its `given`s are folded: each folds its own
/// rows the app answers ([`app_answers`]), and every device shares one fold
/// of the rows the server answers.
struct Devices {
    /// The device the steps act on, by the number [`Act::On`] gives it.
    on: u8,
    /// The folds of the rows the app answers on each device the steps
    /// have left, by its number.
    away: BTreeMap<u8, BTreeMap<RowKey, Value>>,
}

/// A moment's length of a day, an hour and a minute, in milliseconds.
const DAY: i64 = 86_400_000;
const HOUR: i64 = 3_600_000;
const MINUTE: i64 = 60_000;

/// The moment `clock to HH:MM` moves the clock to from `now`.
///
/// PROVISIONAL, UNIV-6445: the next moment, at or after `now`, at which
/// the person's clock shows that time of day. A test's clock starts at
/// midnight of day zero (the plan's section 7, item 9), so `clock to 09:00`
/// is 9 hours, and a later `clock to 08:00` the next morning. No document
/// says whether moving the clock to the time it already shows stays or
/// goes on a day; it stays.
pub(super) fn clock_to(now: i64, time: TimeOfDay) -> i64 {
    let of_day = i64::from(time.hour).saturating_mul(HOUR).saturating_add(i64::from(time.minute).saturating_mul(MINUTE));
    let midnight = now.saturating_sub(now.rem_euclid(DAY));
    let at = midnight.saturating_add(of_day);
    if at < now { at.saturating_add(DAY) } else { at }
}

fn place(side: Side) -> Place {
    match side {
        Side::Client | Side::Web => Place::Client,
        Side::Server => Place::Server,
    }
}

impl<'p> Emit<'p> {
    /// The tests that play a person, the root's and its test files', once
    /// the program's rows are made: none is made for them.
    pub(super) fn tests(&mut self) -> Vec<CompiledTest> {
        let Some(root) = self.root() else { return Vec::new() };
        if self.meter.out() || self.stopped() {
            return Vec::new();
        }
        let types = self.types.rows;
        let times = self.hosts.next_times(self.meter);
        let connection = self.connection();
        let hearing_needs: Vec<(String, Vec<String>)> = self
            .m()
            .each(&root.hearings)
            .map(|h| {
                self.meter.charge(h.host.len().saturating_add(h.needs.len()));
                (h.host.clone(), h.needs.clone())
            })
            .collect();
        let task_needs: Vec<(String, Vec<String>)> = self
            .m()
            .each(&root.tasks)
            .map(|t| {
                self.meter.charge(t.name.text.len().saturating_add(t.needs.len()));
                (t.name.text.clone(), t.needs.clone())
            })
            .collect();
        let action_needs: Vec<(String, Vec<String>)> = self
            .m()
            .each(&root.actions)
            .map(|a| {
                self.meter.charge(a.name.text.len().saturating_add(a.needs.len()));
                (a.name.text.clone(), a.needs.clone())
            })
            .collect();
        let mut out = Vec::new();
        for test in self.m().each(&root.tests) {
            if let Ok(test) = self.test(test, &times, connection, &hearing_needs, &task_needs, &action_needs) {
                out.push(test);
            }
        }
        if self.types.rows != types {
            let _ = self.fault("a test's value made a type the program's plan does not have");
        }
        out
    }

    /// The plan's row of the connection, `nux/app`'s `device`
    /// ([`crate::library::CONNECTION`]), when the program reads it: found
    /// by the library that declares it, never by its name alone, which a
    /// program's own resource may have.
    fn connection(&self) -> Option<ResourceId> {
        let program = self.program;
        let (path, name) = crate::library::CONNECTION;
        let declared = self.m().each(program.resources.iter()).position(|declared| {
            declared.name.text == name && program.files.get(declared.file.0).is_some_and(|file| file.shipped && file.path == path)
        })?;
        self.hosts.resource_row(declared)
    }

    fn test(
        &mut self,
        test: &'p TestDecl,
        times: &[NextTime],
        connection: Option<ResourceId>,
        hearing_needs: &[(String, Vec<String>)],
        task_needs: &[(String, Vec<String>)],
        action_needs: &[(String, Vec<String>)],
    ) -> Result<CompiledTest, Stop> {
        let mut now: i64 = 0;
        let mut given: BTreeMap<RowKey, Value> = BTreeMap::new();
        let mut answers = Vec::new();
        let mut devices = Devices { on: 0, away: BTreeMap::new() };
        let mut steps = Vec::new();
        let mut refused = false;
        for step in self.m().each(&test.steps) {
            self.at = (test.file, step.span);
            let moved = match &step.does {
                TestDoes::On(device) => self.move_to(&mut devices, &mut given, *device),
                _ => Ok(()),
            };
            match moved.and_then(|()| self.act(&step.does, &mut now, &mut given)).and_then(|act| self.admitted(&act).map(|()| act)) {
                // The answer a read starts with is what the host answers
                // from the start: folded here, and handed with the rest
                // before the test's first start, below.
                Ok(Act::Given { row: HostRow::Read(_), .. }) => {}
                Ok(act) => steps.push(TestStep { span: step.span, act, timing: step.timing }),
                Err(Stop) => refused = true,
            }
        }
        if refused {
            return Err(Stop);
        }
        // Each read's answer as its `given`s folded it, in the order of the
        // reads. The checker takes them only before the first step.
        for (key, value) in self.m().each(given.iter()) {
            if key.0 == 2 {
                let value = self.copied(value)?;
                answers.push(Answered { row: HostRow::Read(ReadId(key.1)), value });
            }
        }
        // The checker holds a test to the devices the test runner plays.
        if test.devices.len().saturating_add(usize::from(test.unnamed)) > crate::limits::MAX_TEST_DEVICES {
            return Err(self.fault("a test with more devices than the test runner plays"));
        }
        // The name, the file's path, the clock's rows and the devices'
        // names, copied once for the test.
        let file = format!("{}{}", self.program.files.get(test.file.0).map_or("", |file| file.path.as_str()), words::SOURCE_EXTENSION);
        let named: usize = self.m().each(&test.devices).map(String::len).sum();
        self.meter.charge(test.name.text.len().saturating_add(file.len()).saturating_add(times.len()).saturating_add(named));
        let times = times.to_vec();
        let hearing_needs = self
            .m()
            .each(hearing_needs)
            .map(|(host, caps)| {
                self.meter.charge(host.len().saturating_add(caps.len()));
                (host.clone(), caps.clone())
            })
            .collect();
        let task_needs = self
            .m()
            .each(task_needs)
            .map(|(task, caps)| {
                self.meter.charge(task.len().saturating_add(caps.len()));
                (task.clone(), caps.clone())
            })
            .collect();
        let action_needs = self
            .m()
            .each(action_needs)
            .map(|(action, caps)| {
                self.meter.charge(action.len().saturating_add(caps.len()));
                (action.clone(), caps.clone())
            })
            .collect();
        Ok(CompiledTest {
            name: test.name.text.clone(),
            file,
            span: test.span,
            times,
            connection,
            answers,
            steps,
            kind: if test.take { TestKind::Take } else { TestKind::Component },
            devices: test.devices.clone(),
            unnamed: test.unnamed,
            settings: test.settings,
            duration_ms: test.duration_ms,
            hearing_needs,
            task_needs,
            action_needs,
        })
    }

    /// The steps move to device `to`: `given` keeps the rows the app
    /// answers on the device they leave for it, and takes `to`'s own, or on
    /// its first use what the host answers from the start. The rows the
    /// server answers stay in `given` as they are.
    fn move_to(&mut self, devices: &mut Devices, given: &mut BTreeMap<RowKey, Value>, to: u8) -> Result<(), Stop> {
        if devices.on == to {
            return Ok(());
        }
        let left: Vec<RowKey> = self.m().each(given.keys()).copied().filter(|key| app_answers(*key)).collect();
        let mut kept = BTreeMap::new();
        for key in self.m().each(left) {
            if let Some(value) = given.remove(&key) {
                self.meter.charge(super::code::find(kept.len(), 1));
                kept.insert(key, value);
            }
        }
        self.meter.charge(super::code::find(devices.away.len(), 1));
        devices.away.insert(devices.on, kept);
        let own = devices.away.remove(&to).unwrap_or_default();
        for (key, value) in self.m().each(own) {
            self.meter.charge(super::code::find(given.len(), 1));
            given.insert(key, value);
        }
        devices.on = to;
        Ok(())
    }

    pub(super) fn act(&mut self, does: &'p TestDoes, now: &mut i64, given: &mut BTreeMap<RowKey, Value>) -> Result<Act, Stop> {
        Ok(match does {
            TestDoes::Given { read, key, value } => self.given(read, key.as_ref(), value, given)?,
            TestDoes::ClockTo(time) => {
                *now = clock_to(*now, *time);
                Act::ClockTo(*now)
            }
            TestDoes::ClockBy(length) => {
                let length = super::types::millis(length);
                *now = now.saturating_add(length);
                Act::ClockBy(length)
            }
            TestDoes::Heard { host, side, fields } => {
                self.meter.charge(host.len());
                let declared_tys: &[crate::checked::FieldDecl] = self
                    .program
                    .components
                    .get(self.program.root.0)
                    .and_then(|root| self.m().each(&root.hearings).find(|h| h.host == *host && h.side == *side))
                    .map_or(&[], |h| h.values.as_slice());
                let mut values = Vec::new();
                for (idx, field) in self.m().each(fields).enumerate() {
                    let want = declared_tys.get(idx).map_or(&field.ty, |decl| &decl.ty);
                    values.push(self.written_out(field, want)?);
                }
                let side = match side {
                    crate::syntax::Side::Client | crate::syntax::Side::Web => Place::Client,
                    crate::syntax::Side::Server => Place::Server,
                };
                Act::Event { name: host.clone(), side, fields: values }
            }
            TestDoes::Wait(length) => Act::Wait(super::types::millis(length)),
            TestDoes::Tap(element) => Act::Tap(self.test_element(element)?),
            TestDoes::TapTwice(element) => Act::TapTwice(self.test_element(element)?),
            TestDoes::Press(element) => Act::Press(self.test_element(element)?),
            TestDoes::PressKey(key) => {
                self.meter.charge(key.len());
                Act::PressKey(key.clone())
            }
            TestDoes::Focus(element) => Act::Focus(self.test_element(element)?),
            TestDoes::Blur(element) => Act::Blur(self.test_element(element)?),
            TestDoes::Type(element, typed) => {
                if let Typed::Text(text) = typed {
                    self.meter.charge(text.len());
                }
                Act::Type { element: self.test_element(element)?, typed: typed.clone() }
            }
            TestDoes::Slide(element, value) => Act::Slide { element: self.test_element(element)?, value: *value },
            TestDoes::Select(element, value) => {
                self.meter.charge(value.len());
                Act::Select { element: self.test_element(element)?, value: value.clone() }
            }
            TestDoes::ExpectText { element, words } => {
                self.meter.charge(words.len());
                Act::ExpectText { element: self.test_element(element)?, words: words.clone() }
            }
            TestDoes::ExpectHas(element) => Act::ExpectHas(self.test_element(element)?),
            TestDoes::ExpectMissing(element) => Act::ExpectMissing(self.test_element(element)?),
            TestDoes::ExpectFocused(None) => Act::ExpectFocused(None),
            TestDoes::ExpectFocused(Some(element)) => Act::ExpectFocused(Some(self.test_element(element)?)),
            TestDoes::Provide(caps) => {
                for cap in self.m().each(caps) {
                    self.meter.charge(cap.len());
                }
                Act::Provide(caps.clone())
            }
            TestDoes::AppCloses => Act::AppCloses,
            TestDoes::AppOpens => Act::AppOpens,
            TestDoes::Offline => Act::Offline,
            TestDoes::Online => Act::Online,
            TestDoes::Size { width, height } => Act::Size { width: *width, height: *height },
            TestDoes::Scheme { dark } => Act::Scheme { dark: *dark },
            TestDoes::Motion { reduce } => Act::Motion { reduce: *reduce },
            TestDoes::TextSize(size) => Act::TextSize(*size),
            TestDoes::On(device) => Act::On(*device),
            // The values the answer arrives as: a shape's fields, or the
            // one value of any other type.
            TestDoes::Answers { ext, ty, parts } => {
                let program = self.program;
                let row = self.answered_row(ext.0)?;
                let reply = match ty {
                    Ty::Shape(shape) => {
                        let Some(shape) = program.shapes.get(shape.0) else {
                            return Err(self.fault("an answer of a shape the program does not declare"));
                        };
                        let mut values = Vec::new();
                        for (field, value) in self.m().each(shape.fields.iter().zip(parts)) {
                            values.push(self.written_out(value, &field.ty)?);
                        }
                        ReplyParts::Fields(values)
                    }
                    ty => {
                        let [value] = parts.as_slice() else {
                            return Err(self.fault("an answer of one value given as several"));
                        };
                        ReplyParts::One(self.written_out(value, ty)?)
                    }
                };
                Act::Reply { ext: row, reply }
            }
            TestDoes::AnswersWritten { ext, value } => {
                let row = self.answered_row(ext.0)?;
                Act::Reply { ext: row, reply: ReplyParts::Written(self.plain(value)?) }
            }
            TestDoes::Fails { ext, code, reason, message } => {
                let row = self.answered_row(ext.0)?;
                self.meter.charge(reason.len().saturating_add(message.len()));
                Act::Fail { ext: row, code: *code, reason: reason.clone(), message: message.clone() }
            }
            TestDoes::ExpectEntry(None) => Act::ExpectEntry(None),
            TestDoes::ExpectEntry(Some(route)) => match self.stack_routes.get(*route) {
                Some(row) => Act::ExpectEntry(Some(*row)),
                None => return Err(self.fault("a route of the router with no row in the plan")),
            },
            TestDoes::Swipe => Act::Swipe,
            TestDoes::SwipeBack => Act::SwipeBack,
            TestDoes::SwipeElement { element, direction, share } => {
                Act::SwipeElement { element: self.test_element(element)?, direction: *direction, share: *share }
            }
            TestDoes::Flick { element, direction } => Act::Flick { element: self.test_element(element)?, direction: *direction },
            TestDoes::Scroll { element, x, y } => Act::Scroll { element: self.test_element(element)?, x: *x, y: *y },
            TestDoes::ScrollTo { element, target } => Act::ScrollTo { element: self.test_element(element)?, target: *target },
            TestDoes::Drag { element, x, y } => Act::Drag { element: self.test_element(element)?, x: *x, y: *y },
            TestDoes::PullSheet { x, y } => Act::PullSheet { x: *x, y: *y },
            TestDoes::Back => Act::Back,
            TestDoes::Navigate { address, refused } => Act::Navigate { address: address.clone(), refused: *refused },
            TestDoes::ExpectOwed(action) => Act::ExpectOwed(self.root_action(*action)?),
            TestDoes::ExpectHeld(side) => Act::ExpectHeld(place(*side)),
            TestDoes::ExpectEnded => Act::ExpectEnded,
            TestDoes::ExpectState { read, equal, value } => self.expect_state(read, *equal, value)?,
            TestDoes::ExpectStateIs { read, of, variant } => self.expect_state_is(read, *of, *variant)?,
            TestDoes::ExpectSaved { state, name, at, equal, value } => self.expect_saved(*state, name, *at, *equal, value)?,
            TestDoes::ExpectSavedIs { state, name, at, of, variant } => self.expect_saved_is(*state, name, *at, *of, *variant)?,
            TestDoes::ExpectAsked { mutation, name, failed, not } => {
                let Some(row) = self.mutations.get(*mutation).copied() else {
                    return Err(self.fault("a mutation with no row"));
                };
                self.meter.charge(name.len());
                Act::ExpectAsked { mutation: row, name: name.clone(), failed: *failed, not: *not }
            }
            TestDoes::ExpectRead { read, name, is, not } => {
                if self.is_media_asset_read(*read) {
                    self.meter.charge(name.len());
                    Act::ExpectConstantRead { name: name.clone(), is: *is, not: *not }
                } else {
                    let Some(row) = self.reads.get(*read).copied().flatten() else {
                        return Err(self.fault("a read with no row"));
                    };
                    self.meter.charge(name.len());
                    Act::ExpectRead { read: row, name: name.clone(), is: *is, not: *not }
                }
            }
            TestDoes::ExpectSent { send, fields } => {
                let (row, shapes) = self.sent_row(send.0)?;
                let program = self.program;
                let Some(declared) = program.sends.get(send.0) else {
                    return Err(self.fault("a send the program does not declare"));
                };
                let mut compared = Vec::new();
                for field in self.m().each(fields) {
                    let Some(parameter) = declared.parameters.get(field.parameter) else {
                        return Err(self.fault("a field past the send's parameters"));
                    };
                    let value = match &field.value {
                        Compared::Written(value) => {
                            let Some(ty) = self.within_type(&parameter.ty, &field.path) else {
                                return Err(self.fault("a value written out of its type within a parameter with no type"));
                            };
                            Compare::Written(self.written_out(value, ty)?)
                        }
                        Compared::Stated { value, shape } => Compare::Stated(self.stated_value(super::Named::Send, send.0, field.parameter, value, *shape)?),
                        Compared::Answer(_) => return Err(self.fault("a send's field compared with what a host answers")),
                    };
                    self.meter.charge(parameter.name.text.len());
                    compared.push(SentValue { parameter: parameter.name.text.clone(), path: field.path.clone(), value });
                }
                Act::ExpectSent { send: row, fields: compared, shapes }
            }
            TestDoes::ExpectNotSent(send) => {
                let (row, shapes) = self.sent_row(send.0)?;
                Act::ExpectNotSent { send: row, shapes }
            }
            TestDoes::ExpectCalled { ext, fields } => {
                let (row, shapes) = self.called_row(ext.0)?;
                let program = self.program;
                let Some(declared) = program.externs.get(ext.0) else {
                    return Err(self.fault("a send the program does not declare"));
                };
                let mut compared = Vec::new();
                for field in self.m().each(fields) {
                    let Some(parameter) = declared.parameters.get(field.parameter) else {
                        return Err(self.fault("a parameter past the send's"));
                    };
                    // The type the value is compared at: the parameter's,
                    // or the field's within it; none within a parameter
                    // with no type.
                    let ty = self.within_type(&parameter.ty, &field.path);
                    let value = match &field.value {
                        Compared::Written(value) => {
                            let Some(ty) = ty else {
                                return Err(self.fault("a value written out of its type for a parameter with no type"));
                            };
                            Compare::Written(self.written_out(value, ty)?)
                        }
                        Compared::Stated { value, shape } => Compare::Stated(self.stated_value(super::Named::Extern, ext.0, field.parameter, value, *shape)?),
                        Compared::Answer(key) => Compare::Answer(self.host_read_of(key, ty)?),
                    };
                    self.meter.charge(parameter.name.text.len());
                    compared.push(CalledValue { parameter: parameter.name.text.clone(), path: field.path.clone(), value });
                }
                Act::ExpectCalled { ext: row, fields: compared, shapes }
            }
            TestDoes::ExpectNotCalled(ext) => {
                let (row, shapes) = self.called_row(ext.0)?;
                Act::ExpectNotCalled { ext: row, shapes }
            }
            TestDoes::ExpectHaptic { preset, intensity } => Act::ExpectHaptic { preset: preset.clone(), intensity: *intensity },
            TestDoes::ExpectNotHaptic(preset) => Act::ExpectNotHaptic { preset: preset.clone() },
            TestDoes::ExpectStatusBar(value) => Act::ExpectStatusBar(*value),
            TestDoes::ExpectHomeBar(value) => Act::ExpectHomeBar(*value),
        })
    }

    /// The plan's row of a send with an answer type that a step answers or
    /// fails. The row is made where a line of the program sends it into a
    /// mutation, never for a test: a send no line makes is refused where
    /// the step is written.
    fn answered_row(&mut self, ext: usize) -> Result<ExternId, Stop> {
        let program = self.program;
        match self.externs.get(ext).copied().flatten() {
            Some(row) => Ok(row),
            None => {
                let name = program.externs.get(ext).map_or("", |declared| declared.name.text.as_str());
                let message = format!("no line of the program sends `{name}` into a mutation, so no send of it waits for this answer");
                Err(self.refuse_here(ids::TEST_NOT_ANSWERED, message, ids::TEST_NOT_ANSWERED.remedy()))
            }
        }
    }

    /// The plan's row of a send with an answer type a step names, and the
    /// names of the shapes its parameters reach. The row is made where a
    /// line of the program sends it into a mutation, never for a test: a
    /// send no line makes is refused where the step is written.
    fn called_row(&mut self, ext: usize) -> Result<(ExternId, Vec<ShapeName>), Stop> {
        let program = self.program;
        let Some(declared) = program.externs.get(ext) else {
            return Err(self.fault("a send the program does not declare"));
        };
        let Some(row) = self.externs.get(ext).copied().flatten() else {
            let name = &declared.name.text;
            let message = format!("no line of the program sends `{name}` into a mutation, so a test sees no send of it");
            let ways = [format!("write `{} name = {name}(…)` in the action that makes the send", words::SEND), "name a send a line of the program makes".to_string()];
            return Err(self.refuse_here(ids::TEST_CALLED, message, Remedy::one_of(Written::CalledNotMade, "", &ways, ".")));
        };
        let mut shapes: Vec<ShapeName> = Vec::new();
        for parameter in self.m().each(&declared.parameters) {
            let named = self.shapes_named(&parameter.ty)?;
            for shape in self.m().each(named) {
                if !self.m().each(shapes.iter()).any(|known| known.ty == shape.ty) {
                    shapes.push(shape);
                }
            }
        }
        self.stated_shapes(super::Named::Extern, ext, &mut shapes)?;
        Ok((row, shapes))
    }

    /// One key of what a host answers, which `expect called` compares a
    /// parameter of type `want` with, by the plan's row: the row the
    /// program made for the call, the key by its field in the map's record
    /// and the fields by position, the map's keys in the record's order
    /// (text order), the row's empty value, and how what it reads becomes
    /// a `want`; with no
    /// `want`, for a parameter with no type, what it reads as it is.
    fn host_read_of(&mut self, key: &'p HostKey, want: Option<&Ty>) -> Result<HostRead, Stop> {
        let row = self.host_row_of(&key.call)?;
        let program = self.program;
        let Ty::Map { key: Key::Enum(enumeration), value } = &key.call.ty else {
            return Err(self.fault("a host's key read of what is not a map keyed by an enum"));
        };
        let keys = self.keys_in_order(*enumeration);
        let empty = self.empty_value(&key.call.ty)?;
        let (Some(Ok(at)), mut ty) = (key.at.key.map(u32::try_from), &**value) else {
            return Err(self.fault("a key past the plan's count"));
        };
        let mut path = Vec::new();
        for (&field, name) in self.m().each(key.at.fields.iter().zip(&key.field_names)) {
            let Ty::Shape(shape) = ty else {
                return Err(self.fault("a field of what is not a shape"));
            };
            let (Some(declared), Ok(position)) = (program.shapes.get(shape.0).and_then(|declared| declared.fields.get(field)), u32::try_from(field)) else {
                return Err(self.fault("a field past the shape's"));
            };
            ty = &declared.ty;
            path.push(ReadPart::Field { at: position, name: name.clone() });
        }
        let mut spelled = format!("{}[{}]", key.base, words::quoted(&key.key_name).unwrap_or_default());
        for name in self.m().each(&key.field_names) {
            spelled.push_str(words::DOT);
            spelled.push_str(name);
        }
        let conversion = self.conversion(ty, want.unwrap_or(ty))?;
        self.meter.charge(spelled.len().saturating_add(key.base.len()).saturating_add(key.key_name.len()));
        Ok(HostRead { row, spelled, base: key.base.clone(), key: ReadPart::Key { at, name: key.key_name.clone() }, keys, path, empty, conversion })
    }

    /// The row the program made for a resource a host answers, which a test
    /// reads or gives.
    fn host_row_of(&mut self, read: &'p crate::checked::Expr) -> Result<HostRow, Stop> {
        let asked = match &read.kind {
            ExprKind::Read(read) => match read {
                Read::Resource(resource) => Asked::Resource(resource.0),
                // A test names what a host answers, never a case name.
                Read::Matched(_)
                | Read::Prop(_)
                | Read::State(_)
                | Read::Derive(_)
                | Read::Parameter(_)
                | Read::Fact(_)
                | Read::Value { .. }
                | Read::AppOpen
                | Read::Mutation(_)
                | Read::Asked(_)
                | Read::Let(_) => return Err(self.fault("a host's key read of what no host answers")),
            },
            _ => return Err(self.fault("a host's key read of what no host answers")),
        };
        Ok(host_row(self.answered(&asked, &read.ty)?))
    }

    /// The type a field within a value of `ty` has, by the names in
    /// `path`, as the program declares it; none within a parameter with
    /// no type, whose shape each call states.
    fn within_type(&self, ty: &'p Ty, path: &[String]) -> Option<&'p Ty> {
        let program = self.program;
        let mut ty = ty;
        for name in self.m().each(path) {
            let shape = match ty {
                Ty::Shape(shape) => shape,
                Ty::Optional(inner) => match &**inner {
                    Ty::Shape(shape) => shape,
                    _ => return None,
                },
                _ => return None,
            };
            let declared = program.shapes.get(shape.0)?;
            ty = &self.m().each(&declared.fields).find(|field| field.name.text == *name)?.ty;
        }
        if ty.stated() { None } else { Some(ty) }
    }

    /// A value a test compares within the parameter `parameter` of the
    /// declaration `of` `index`, one with no type, or as the whole of it
    /// ([`Stated`]): as written, measured as written ([`Plain::measure`]),
    /// and, for a whole parameter compared with `shape`, the rows whose
    /// calls stated that shape for it.
    fn stated_value(&mut self, of: super::Named, index: usize, parameter: usize, value: &'p AsWritten, shape: Option<crate::checked::ShapeId>) -> Result<Stated, Stop> {
        let plain = self.plain(value)?;
        self.plain_within_limits(&plain)?;
        let rows = match shape {
            Some(shape) => Some(self.rows_stating(of, index, parameter, shape)?),
            None => None,
        };
        Ok(Stated { plain, rows })
    }

    /// Each shape type a parameter with no type of the declaration `of` is
    /// stated as, by the rows made of it ([`Emit::extern_for`]), and each
    /// shape type their fields reach.
    fn stated_shapes(&mut self, of: super::Named, index: usize, shapes: &mut Vec<ShapeName>) -> Result<(), Stop> {
        let program = self.program;
        let stated: Vec<crate::checked::ShapeId> = self
            .m()
            .each(self.rows.keys())
            .filter(|(named, at, _)| *named == of && *at == index)
            .flat_map(|(_, _, stated)| stated.iter().flatten().copied()) // unmetered: one shape for each parameter of a row, the rows charged above
            .collect();
        for shape in self.m().each(stated) {
            let Some(declared) = program.shapes.get(shape.0) else {
                return Err(self.fault("a shape the program does not declare"));
            };
            let ty = self.ty(&Ty::Shape(shape))?;
            let mut named = vec![ShapeName { ty, name: declared.name.text.clone() }];
            for field in self.m().each(&declared.fields) {
                named.extend(self.shapes_named(&field.ty)?); // unmetered: `shapes_named` charges each shape it reaches
            }
            for shape in self.m().each(named) {
                if !self.m().each(shapes.iter()).any(|known| known.ty == shape.ty) {
                    shapes.push(shape);
                }
            }
        }
        Ok(())
    }

    /// The plan's row of a send a step names, and the names of the shapes
    /// its fields reach. The row is made where a line of the program
    /// makes the send, never for a test: a send no line makes is refused
    /// where the step is written.
    fn sent_row(&mut self, send: usize) -> Result<(ExternId, Vec<ShapeName>), Stop> {
        let program = self.program;
        let Some(declared) = program.sends.get(send) else {
            return Err(self.fault("a send the program does not declare"));
        };
        let Some(row) = self.sends.get(send).copied().flatten() else {
            let name = &declared.name.text;
            let message = format!("no line of the program sends `{name}`, so a test sees no send of it");
            let ways = [format!("write a line that sends `{name}` in the action that makes it"), "name a send a line of the program makes".to_string()];
            return Err(self.refuse_here(ids::TEST_SENT, message, Remedy::one_of(Written::SentNotMade, "", &ways, ".")));
        };
        let mut shapes: Vec<ShapeName> = Vec::new();
        for parameter in self.m().each(&declared.parameters) {
            let named = self.shapes_named(&parameter.ty)?;
            for shape in self.m().each(named) {
                if !self.m().each(shapes.iter()).any(|known| known.ty == shape.ty) {
                    shapes.push(shape);
                }
            }
        }
        self.stated_shapes(super::Named::Send, send, &mut shapes)?;
        Ok((row, shapes))
    }

    /// The element a step names, by the plan's rows: each presented
    /// component's row and name, the element's object, the region and arm of
    /// each view `if` above it, and each line of its text, written out or
    /// by its object. Each was made when the view was written.
    fn test_element(&mut self, element: &'p TestElement) -> Result<Element, Stop> {
        let mut on = Vec::new();
        for one in self.m().each(&element.on) {
            let entries = self.element_on(one)?;
            on.extend(self.m().each(entries));
        }
        self.meter.charge(element.id.text.len());
        for scope in self.m().each(&element.scopes) {
            self.meter.charge(scope.len().saturating_add(1));
        }
        self.meter.charge(element.keys.len());
        Ok(Element {
            id: element.id.text.clone(),
            scopes: element.scopes.clone(),
            keys: element.keys.clone(),
            on,
        })
    }

    /// One presented component's element, as a step reads it. Returns one
    /// [`ElementOn`] per placement when a slotted receiver renders `children`
    /// in multiple places, or an empty vector when a slotted receiver declares
    /// `slot` without rendering `children` anywhere.
    fn element_on(&mut self, one: &'p crate::checked::ElementOn) -> Result<Vec<ElementOn>, Stop> {
        let program = self.program;
        let (Some(row), Some(declared)) = (self.components.get(one.component.0).copied().flatten(), program.components.get(one.component.0)) else {
            return Err(self.fault("a step's element on a component with no row in the plan"));
        };
        let root_file = format!("{}{}", program.files.get(declared.file.0).map_or("", |file| file.path.as_str()), words::SOURCE_EXTENSION);
        // Down each use, slot-fill `children`, or keyed `for` row to the
        // lowered component whose view holds the element, fanning out across
        // all `children` placements of a slotted receiver.
        // `step_views[step_depth]` records `(within_depth, lowered_component)`
        // for `step_depth` in `0..=one.steps.len()`.
        let mut paths: Vec<(Vec<Within>, Vec<(usize, IfSide)>, ComponentId, Vec<Vec<(usize, ComponentId)>>)> =
            vec![(Vec::new(), Vec::new(), row, vec![vec![(0usize, row)]])];
        let max_paths = program.max_instances() as usize;
        for step in self.m().each(&one.steps) {
            let mut next_paths = Vec::new();
            for (within, nested_under, view, step_views) in self.m().each(paths) {
                match step {
                    CheckedStep::UseComponent { span } => {
                        let Some((extra_w, region, arm, shown)) = self.find_use_in_or_fallbacks(view, *span) else {
                            if self.is_slot_specialized(view) {
                                continue;
                            }
                            return Err(self.fault("a step's use with no region"));
                        };
                        let mut w = within;
                        let mut sv = step_views;
                        if !extra_w.is_empty() {
                            if let Some(last) = sv.last_mut() {
                                for (step_w, fb_comp) in self.m().each(extra_w) {
                                    w.push(step_w);
                                    last.push((w.len(), fb_comp));
                                }
                            } else {
                                for (step_w, _) in self.m().each(extra_w) {
                                    w.push(step_w);
                                }
                            }
                        }
                        w.push(Within { region, key: WithinKey::Arm(arm) });
                        sv.push(vec![(w.len(), shown)]);
                        next_paths.push((w, nested_under, shown, sv));
                    }
                    CheckedStep::UseSlot { span, slot, receiver_keys, receiver_uses } => {
                        let Some((extra_w, region, arm, shown)) = self.find_use_in_or_fallbacks(view, *span) else {
                            if self.is_slot_specialized(view) {
                                continue;
                            }
                            return Err(self.fault("a step's slot use with no region"));
                        };
                        let holder_view = extra_w.last().map_or(view, |&(_, fb_comp)| fb_comp);
                        let mut base_w = within;
                        let mut base_sv = step_views;
                        if !extra_w.is_empty() {
                            if let Some(last) = base_sv.last_mut() {
                                for (step_w, fb_comp) in self.m().each(extra_w) {
                                    base_w.push(step_w);
                                    last.push((base_w.len(), fb_comp));
                                }
                            } else {
                                for (step_w, _) in self.m().each(extra_w) {
                                    base_w.push(step_w);
                                }
                            }
                        }
                        if let Some(slot_comp) = self.view_slot_fills.get(&(holder_view, *span, slot.clone())).copied() {
                            let mut visited = Vec::new();
                            let sub_paths = self.follow_slot_children(shown, slot_comp, receiver_keys, receiver_uses, &mut visited)?;
                            let base_depth = base_w.len().saturating_add(1);
                            for (sub_within, sub_nu, consumed_keys, consumed_uses) in self.m().each(sub_paths) {
                                if consumed_keys != receiver_keys.len() || consumed_uses != receiver_uses.len() {
                                    continue;
                                }
                                if next_paths.len() >= max_paths {
                                    break;
                                }
                                self.meter.charge(base_w.len().saturating_add(sub_within.len()).saturating_add(nested_under.len()).saturating_add(sub_nu.len()).saturating_add(1));
                                let mut w = base_w.clone();
                                w.push(Within { region, key: WithinKey::Arm(arm) });
                                w.extend(self.m().each(sub_within));
                                let mut nu = nested_under.clone();
                                for (depth, side) in self.m().each(sub_nu) {
                                    nu.push((base_depth.saturating_add(depth), side));
                                }
                                let mut sv = base_sv.clone();
                                sv.push(vec![(w.len(), slot_comp)]);
                                next_paths.push((w, nu, slot_comp, sv));
                            }
                        } else if slot.is_none() && receiver_keys.is_empty() && receiver_uses.is_empty() {
                            let mut w = base_w;
                            w.push(Within { region, key: WithinKey::Arm(arm) });
                            let mut sv = base_sv;
                            sv.push(vec![(w.len(), shown)]);
                            next_paths.push((w, nested_under, shown, sv));
                        }
                    }
                    CheckedStep::ForRow { span, key, into_slot, slot, receiver_keys, receiver_uses } => {
                        let Some((extra_w, region, row_comp)) = self.find_for_in_or_fallbacks(view, *span) else {
                            if self.is_slot_specialized(view) {
                                continue;
                            }
                            return Err(self.fault("a step's `for` row with no region"));
                        };
                        let holder_view = extra_w.last().map_or(view, |&(_, fb_comp)| fb_comp);
                        let mut base_w = within;
                        let mut base_sv = step_views;
                        if !extra_w.is_empty() {
                            if let Some(last) = base_sv.last_mut() {
                                for (step_w, fb_comp) in self.m().each(extra_w) {
                                    base_w.push(step_w);
                                    last.push((base_w.len(), fb_comp));
                                }
                            } else {
                                for (step_w, _) in self.m().each(extra_w) {
                                    base_w.push(step_w);
                                }
                            }
                        }
                        if *into_slot
                            && let Some(slot_comp) = self.view_slot_fills.get(&(holder_view, *span, slot.clone())).copied()
                        {
                            let mut visited = Vec::new();
                            let sub_paths = self.follow_slot_children(row_comp, slot_comp, receiver_keys, receiver_uses, &mut visited)?;
                            let base_depth = base_w.len().saturating_add(1);
                            for (sub_within, sub_nu, consumed_keys, consumed_uses) in self.m().each(sub_paths) {
                                if consumed_keys != receiver_keys.len() || consumed_uses != receiver_uses.len() {
                                    continue;
                                }
                                if next_paths.len() >= max_paths {
                                    break;
                                }
                                self.meter.charge(base_w.len().saturating_add(sub_within.len()).saturating_add(nested_under.len()).saturating_add(sub_nu.len()).saturating_add(1));
                                let mut w = base_w.clone();
                                w.push(Within { region, key: WithinKey::Row(key.clone()) });
                                w.extend(self.m().each(sub_within));
                                let mut nu = nested_under.clone();
                                for (depth, side) in self.m().each(sub_nu) {
                                    nu.push((base_depth.saturating_add(depth), side));
                                }
                                let mut sv = base_sv.clone();
                                sv.push(vec![(w.len(), slot_comp)]);
                                next_paths.push((w, nu, slot_comp, sv));
                            }
                        } else if slot.is_none() && receiver_keys.is_empty() && receiver_uses.is_empty() {
                            let mut w = base_w;
                            w.push(Within { region, key: WithinKey::Row(key.clone()) });
                            let mut sv = base_sv;
                            sv.push(vec![(w.len(), row_comp)]);
                            next_paths.push((w, nested_under, row_comp, sv));
                        }
                    }
                }
            }
            paths = next_paths;
            if paths.is_empty() {
                return Ok(Vec::new());
            }
        }
        let holder_file = match program.components.get(one.view.0) {
            Some(holder) if !one.steps.is_empty() => format!("{}{}", program.files.get(holder.file.0).map_or("", |file| file.path.as_str()), words::SOURCE_EXTENSION),
            _ => root_file.clone(),
        };
        let mut out = Vec::new();
        for (mut within, mut nested_under, view, mut step_views) in self.m().each(paths) {
            let Some((extra_w, elem_view, object)) = self.find_object_in_or_fallbacks(view, one.element) else {
                if self.is_slot_specialized(view) {
                    continue;
                }
                return Err(self.fault("a step's element with no object"));
            };
            if !extra_w.is_empty() {
                if let Some(last) = step_views.last_mut() {
                    for (step_w, fb_comp) in self.m().each(extra_w) {
                        within.push(step_w);
                        last.push((within.len(), fb_comp));
                    }
                } else {
                    for (step_w, _) in self.m().each(extra_w) {
                        within.push(step_w);
                    }
                }
            }
            let mut under = Vec::new();
            let mut dead_guard = false;
            for (step_depth, guard_comp, side) in self.m().each(&one.under) {
                let Some(candidates) = step_views.get(*step_depth) else {
                    return Err(self.fault("a view's `if` or `match` guard depth past the step path"));
                };
                let Some((within_depth, lowered_comp, region)) = self
                    .m()
                    .each(candidates)
                    .find_map(|&(d, lowered_comp)| self.view_regions.get(&(lowered_comp, side.span)).copied().map(|r| (d, lowered_comp, r)))
                else {
                    if let Some(kept_arm) = self
                        .m()
                        .each(candidates)
                        .find_map(|&(_, lowered_comp)| self.folded_if_arm(lowered_comp, side.span))
                    {
                        if kept_arm == Some(side.arm) {
                            continue;
                        }
                        dead_guard = true;
                        break;
                    }
                    if self.m().each(candidates).any(|&(_, lowered_comp)| self.is_slot_specialized(lowered_comp)) {
                        dead_guard = true;
                        break;
                    }
                    return Err(self.fault("a view's `if` or `match` with no region"));
                };
                let arm = if self.is_flipped_if(lowered_comp, side.span) {
                    if side.arm == 1 {
                        0
                    } else {
                        dead_guard = true;
                        break;
                    }
                } else {
                    side.arm
                };
                let guard_file = program
                    .components
                    .get(guard_comp.0)
                    .map(|c| format!("{}{}", program.files.get(c.file.0).map_or("", |file| file.path.as_str()), words::SOURCE_EXTENSION))
                    .unwrap_or_else(|| root_file.clone());
                let case = side.case.as_ref().map_or(0, String::len);
                let chain: usize = self.m().each(&side.chain).map(|(condition, _)| condition.len()).sum();
                self.meter.charge(side.condition.len().saturating_add(guard_file.len()).saturating_add(case).saturating_add(chain));
                let if_side = IfSide {
                    region,
                    arm,
                    condition: side.condition.clone(),
                    case: side.case.clone(),
                    file: guard_file,
                    line: side.span.start.line,
                    chain: side.chain.clone(),
                };
                if within_depth == 0 {
                    under.push(if_side);
                } else {
                    nested_under.push((within_depth, if_side));
                }
            }
            if dead_guard {
                continue;
            }
            let row_of_lines = elem_view;
            let mut lines = Vec::new();
            for line in self.m().each(&one.lines) {
                let (words, extra_chain, text_view) = if let Some((chain, folded)) =
                    self.find_folded_text_in_or_fallbacks(row_of_lines, line.element)
                {
                    self.meter.charge(folded.len());
                    let tv = chain.last().map(|&(_, c)| c);
                    (Words::Written(folded), chain, tv)
                } else {
                    match &line.words {
                        Some(words) => {
                            self.meter.charge(words.len());
                            let chain = self
                                .find_object_in_or_fallbacks(row_of_lines, line.element)
                                .map(|(p, _, _)| p)
                                .unwrap_or_default();
                            let tv = chain.last().map(|&(_, c)| c);
                            (Words::Written(words.clone()), chain, tv)
                        }
                        None => {
                            if let Some((chain, comp, object)) = self.find_object_in_or_fallbacks(row_of_lines, line.element) {
                                let tv = (!chain.is_empty()).then_some(comp);
                                (Words::Read { object, key: line.key.to_owned() }, chain, tv)
                            } else if self.is_slot_specialized(row_of_lines) {
                                continue;
                            } else {
                                return Err(self.fault("a line of text read as the view runs with no object"));
                            }
                        }
                    }
                };
                let Some((line_under, line_nested_under)) =
                    self.sides_in_chain(row_of_lines, &extra_chain, &line.under, &holder_file)?
                else {
                    continue;
                };
                let line_within: Vec<Within> = self.m().each(extra_chain).map(|(w, _)| w).collect();
                lines.push(TextPart {
                    words,
                    within: line_within,
                    view: text_view,
                    under: line_under,
                    nested_under: line_nested_under,
                    file: holder_file.clone(),
                    line: line.element.start.line,
                    paragraph: line.paragraph,
                });
            }
            self.meter.charge(declared.name.text.len().saturating_add(holder_file.len()));
            out.push(ElementOn { component: row, screen: declared.name.text.clone(), within, view: elem_view, object, under, nested_under, lines });
        }
        Ok(out)
    }

    fn is_slot_specialized(&self, emitted: ComponentId) -> bool {
        self.emitted_to_checked
            .get(&emitted)
            .is_some_and(|cid| self.slot_lowered.specialized.contains(cid))
    }

    fn folded_if_arm(&self, emitted: ComponentId, span: Span) -> Option<Option<u32>> {
        let cid = self.emitted_to_checked.get(&emitted)?;
        self.slot_lowered.folded_ifs.get(&(*cid, span)).copied()
    }

    fn is_flipped_if(&self, emitted: ComponentId, span: Span) -> bool {
        self.emitted_to_checked
            .get(&emitted)
            .is_some_and(|cid| self.slot_lowered.flipped_ifs.contains(&(*cid, span)))
    }

    fn folded_text_of(&self, emitted: ComponentId, span: Span) -> Option<&str> {
        let cid = self.emitted_to_checked.get(&emitted)?;
        self.slot_lowered.folded_text.get(&(*cid, span)).map(String::as_str)
    }

    fn find_folded_text_in_or_fallbacks(
        &self,
        start: ComponentId,
        span: Span,
    ) -> Option<(Vec<(Within, ComponentId)>, String)> {
        let mut stack: Vec<(ComponentId, Vec<(Within, ComponentId)>)> = vec![(start, Vec::new())];
        let mut seen: std::collections::HashSet<ComponentId> = std::collections::HashSet::new();
        while let Some((comp, path)) = stack.pop() {
            if !seen.insert(comp) || path.len() > 16 {
                continue;
            }
            if let Some(text) = self.folded_text_of(comp, span) {
                return Some((path, text.to_owned()));
            }
            for (step, fb_comp) in self.m().each(self.fallback_uses_of(comp)) {
                let mut next = path.clone();
                next.push((step, fb_comp));
                stack.push((fb_comp, next));
            }
        }
        None
    }

    fn fallback_uses_of(&self, emitted: ComponentId) -> Vec<(Within, ComponentId)> {
        let Some(cid) = self.emitted_to_checked.get(&emitted) else {
            return Vec::new();
        };
        let Some(entries) = self.slot_lowered.fallback_uses.get(cid) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for &(span, _) in self.m().each(entries) {
            if let Some((region, arm, shown)) = self.view_uses.get(&(emitted, span)).copied() {
                out.push((Within { region, key: WithinKey::Arm(arm) }, shown));
            }
        }
        out
    }

    fn find_object_in_or_fallbacks(
        &self,
        start: ComponentId,
        span: Span,
    ) -> Option<(Vec<(Within, ComponentId)>, ComponentId, ObjectId)> {
        let mut stack: Vec<(ComponentId, Vec<(Within, ComponentId)>)> = vec![(start, Vec::new())];
        let mut seen: std::collections::HashSet<ComponentId> = std::collections::HashSet::new();
        while let Some((comp, path)) = stack.pop() {
            if !seen.insert(comp) || path.len() > 16 {
                continue;
            }
            if let Some(obj) = self.view_objects.get(&(comp, span)).copied() {
                return Some((path, comp, obj));
            }
            for (step, fb_comp) in self.m().each(self.fallback_uses_of(comp)) {
                let mut next = path.clone();
                next.push((step, fb_comp));
                stack.push((fb_comp, next));
            }
        }
        None
    }

    fn find_use_in_or_fallbacks(
        &self,
        start: ComponentId,
        span: Span,
    ) -> Option<(Vec<(Within, ComponentId)>, RegionId, u32, ComponentId)> {
        let mut stack: Vec<(ComponentId, Vec<(Within, ComponentId)>)> = vec![(start, Vec::new())];
        let mut seen: std::collections::HashSet<ComponentId> = std::collections::HashSet::new();
        while let Some((comp, path)) = stack.pop() {
            if !seen.insert(comp) || path.len() > 16 {
                continue;
            }
            if let Some((region, arm, shown)) = self.view_uses.get(&(comp, span)).copied() {
                return Some((path, region, arm, shown));
            }
            for (step, fb_comp) in self.m().each(self.fallback_uses_of(comp)) {
                let mut next = path.clone();
                next.push((step, fb_comp));
                stack.push((fb_comp, next));
            }
        }
        None
    }

    fn find_for_in_or_fallbacks(
        &self,
        start: ComponentId,
        span: Span,
    ) -> Option<(Vec<(Within, ComponentId)>, RegionId, ComponentId)> {
        let mut stack: Vec<(ComponentId, Vec<(Within, ComponentId)>)> = vec![(start, Vec::new())];
        let mut seen: std::collections::HashSet<ComponentId> = std::collections::HashSet::new();
        while let Some((comp, path)) = stack.pop() {
            if !seen.insert(comp) || path.len() > 16 {
                continue;
            }
            if let Some((region, row_comp)) = self.view_fors.get(&(comp, span)).copied() {
                return Some((path, region, row_comp));
            }
            for (step, fb_comp) in self.m().each(self.fallback_uses_of(comp)) {
                let mut next = path.clone();
                next.push((step, fb_comp));
                stack.push((fb_comp, next));
            }
        }
        None
    }

    /// Returns all `(within, nested_under, consumed_keys, consumed_uses)` paths
    /// from `receiver` down to every matching `children` placement (direct
    /// `RegionKind::Children`, specialized receiver `slot_uses`, and transitive
    /// forwarding `Use`/`For` sites). `receiver_keys` matches
    /// `((file, for_span), key)` for each enclosing `for` loop in order, and
    /// `receiver_uses` matches each enclosing `id`-bearing forwarding `Use`
    /// `(file, span)` in order.
    fn follow_slot_children(
        &mut self,
        receiver: ComponentId,
        target_slot: ComponentId,
        receiver_keys: &[((crate::checked::FileId, Span), crate::checked::RowKeyLiteral)],
        receiver_uses: &[(crate::checked::FileId, Span)],
        visited: &mut Vec<ComponentId>,
    ) -> Result<Vec<(Vec<Within>, Vec<(usize, IfSide)>, usize, usize)>, Stop> {
        self.meter.charge(visited.len().saturating_add(1));
        if visited.contains(&receiver) || visited.len() > self.program.max_view_depth() as usize {
            return Err(self.fault("a slot component's `children` cycle"));
        }
        visited.push(receiver);
        let max_paths = self.program.max_instances() as usize;
        let recv_checked = self
            .m()
            .each(self.components.iter().enumerate())
            .find_map(|(idx, cid)| (*cid == Some(receiver)).then_some(idx))
            .and_then(|idx| self.program.components.get(idx));
        let recv_file = recv_checked.map(|c| c.file).unwrap_or(crate::checked::FileId(0));
        let file = recv_checked
            .and_then(|c| self.program.files.get(c.file.0))
            .map(|f| format!("{}{}", f.path, words::SOURCE_EXTENSION))
            .unwrap_or_default();
        let mut results: Vec<(Vec<Within>, Vec<(usize, IfSide)>, usize, usize)> = Vec::new();
        let mut handled_spans: std::collections::HashSet<Span> = std::collections::HashSet::new();
        let mut forwards: Vec<(bool, Span)> = Vec::new();
        let mut id_use_spans: std::collections::HashSet<Span> = std::collections::HashSet::new();
        if let Some(comp) = recv_checked {
            self.scan_forwarding_sites(&comp.view, &mut forwards, &mut id_use_spans);
        }

        // 1. Direct `RegionKind::Children` placements in `receiver`.
        if let Some(entries) = self.view_children.get(&receiver).cloned() {
            for (region, conditional, span) in self.m().each(entries) {
                if results.len() >= max_paths {
                    break;
                }
                let mut nu = Vec::new();
                if conditional {
                    self.meter.charge(file.len().saturating_add(words::CHILDREN.len()));
                    nu.push((
                        0,
                        IfSide {
                            region,
                            arm: 0,
                            condition: words::CHILDREN.to_owned(),
                            case: None,
                            file: file.clone(),
                            line: span.start.line,
                            chain: Vec::new(),
                        },
                    ));
                }
                results.push((vec![Within { region, key: WithinKey::Arm(0) }], nu, 0, 0));
            }
        }

        // 2. Specialized receiver `slot_uses` (where `children` was lowered
        //    directly into `ViewNode::Use` or forwarded through a specialized
        //    `Use` or `For`).
        if let Some(comp) = recv_checked
            && !comp.slot_uses.is_empty()
        {
            for &(use_span, _) in self.m().each(&comp.slot_uses) {
                handled_spans.insert(use_span);
                if let Some((region, arm, shown)) = self.view_uses.get(&(receiver, use_span)).copied() {
                    let (use_consumed, next_uses) = if id_use_spans.contains(&use_span) {
                        if receiver_uses.first() == Some(&(recv_file, use_span)) {
                            (1usize, &receiver_uses[1..])
                        } else {
                            continue;
                        }
                    } else {
                        (0usize, receiver_uses)
                    };
                    self.meter.charge(file.len().saturating_add(words::CHILDREN.len()));
                    let guard = (
                        0,
                        IfSide {
                            region,
                            arm,
                            condition: words::CHILDREN.to_owned(),
                            case: None,
                            file: file.clone(),
                            line: use_span.start.line,
                            chain: Vec::new(),
                        },
                    );
                    if shown == target_slot {
                        if results.len() < max_paths {
                            results.push((vec![Within { region, key: WithinKey::Arm(arm) }], vec![guard], 0, use_consumed));
                        }
                    } else if let Some(inner_slots) = self.view_slot_fills_by_span.get(&(receiver, use_span)).cloned() {
                        for inner_slot in self.m().each(inner_slots) {
                            if inner_slot == target_slot {
                                continue;
                            }
                            let first_paths = self.follow_slot_children(shown, inner_slot, receiver_keys, next_uses, visited)?;
                            for (w1, nu1, ck1, cu1) in self.m().each(&first_paths) {
                                let rest_keys = receiver_keys.get(*ck1..).unwrap_or(&[]);
                                let rest_uses = next_uses.get(*cu1..).unwrap_or(&[]);
                                let second_paths = self.follow_slot_children(inner_slot, target_slot, rest_keys, rest_uses, visited)?;
                                for (w2, nu2, ck2, cu2) in self.m().each(&second_paths) {
                                    if results.len() >= max_paths {
                                        break;
                                    }
                                    self.meter.charge(w1.len().saturating_add(w2.len()).saturating_add(nu1.len()).saturating_add(nu2.len()).saturating_add(1));
                                    let mut w = Vec::with_capacity(1usize.saturating_add(w1.len()).saturating_add(w2.len()));
                                    w.push(Within { region, key: WithinKey::Arm(arm) });
                                    w.extend(self.m().each(w1.iter().cloned()));
                                    w.extend(self.m().each(w2.iter().cloned()));
                                    let mut nu = vec![guard.clone()];
                                    for (d, s) in self.m().each(nu1) {
                                        nu.push((d.saturating_add(1), s.clone()));
                                    }
                                    let shift2 = w1.len().saturating_add(1);
                                    for (d, s) in self.m().each(nu2) {
                                        nu.push((d.saturating_add(shift2), s.clone()));
                                    }
                                    results.push((w, nu, ck1.saturating_add(*ck2), use_consumed.saturating_add(*cu1).saturating_add(*cu2)));
                                }
                            }
                        }
                    } else {
                        let sub_paths = self.follow_slot_children(shown, target_slot, receiver_keys, next_uses, visited)?;
                        for (sub_w, sub_nu, ck, cu) in self.m().each(sub_paths) {
                            if results.len() >= max_paths {
                                break;
                            }
                            self.meter.charge(sub_w.len().saturating_add(sub_nu.len()).saturating_add(1));
                            let mut w = Vec::with_capacity(1 + sub_w.len());
                            w.push(Within { region, key: WithinKey::Arm(arm) });
                            w.extend(self.m().each(sub_w));
                            let mut nu = vec![guard.clone()];
                            for (d, s) in self.m().each(sub_nu) {
                                nu.push((d.saturating_add(1), s));
                            }
                            results.push((w, nu, ck, use_consumed.saturating_add(cu)));
                        }
                    }
                } else if let Some((region, shown)) = self.view_fors.get(&(receiver, use_span)).copied()
                    && let Some(((want_site, first_key), rest_keys)) = receiver_keys.split_first()
                    && *want_site == (recv_file, use_span)
                {
                    if shown == target_slot {
                        if results.len() < max_paths {
                            results.push((vec![Within { region, key: WithinKey::Row(first_key.clone()) }], Vec::new(), 1, 0));
                        }
                    } else if let Some(inner_slots) = self.view_slot_fills_by_span.get(&(receiver, use_span)).cloned() {
                        for inner_slot in self.m().each(inner_slots) {
                            if inner_slot == target_slot {
                                continue;
                            }
                            let first_paths = self.follow_slot_children(shown, inner_slot, rest_keys, receiver_uses, visited)?;
                            for (w1, nu1, ck1, cu1) in self.m().each(&first_paths) {
                                let rest_keys2 = rest_keys.get(*ck1..).unwrap_or(&[]);
                                let rest_uses2 = receiver_uses.get(*cu1..).unwrap_or(&[]);
                                let second_paths = self.follow_slot_children(inner_slot, target_slot, rest_keys2, rest_uses2, visited)?;
                                for (w2, nu2, ck2, cu2) in self.m().each(&second_paths) {
                                    if results.len() >= max_paths {
                                        break;
                                    }
                                    self.meter.charge(w1.len().saturating_add(w2.len()).saturating_add(nu1.len()).saturating_add(nu2.len()).saturating_add(1));
                                    let mut w = Vec::with_capacity(1usize.saturating_add(w1.len()).saturating_add(w2.len()));
                                    w.push(Within { region, key: WithinKey::Row(first_key.clone()) });
                                    w.extend(self.m().each(w1.iter().cloned()));
                                    w.extend(self.m().each(w2.iter().cloned()));
                                    let mut nu = Vec::new();
                                    for (d, s) in self.m().each(nu1) {
                                        nu.push((d.saturating_add(1), s.clone()));
                                    }
                                    let shift2 = w1.len().saturating_add(1);
                                    for (d, s) in self.m().each(nu2) {
                                        nu.push((d.saturating_add(shift2), s.clone()));
                                    }
                                    results.push((w, nu, 1usize.saturating_add(*ck1).saturating_add(*ck2), cu1.saturating_add(*cu2)));
                                }
                            }
                        }
                    } else {
                        let sub_paths = self.follow_slot_children(shown, target_slot, rest_keys, receiver_uses, visited)?;
                        for (sub_w, sub_nu, ck, cu) in self.m().each(sub_paths) {
                            if results.len() >= max_paths {
                                break;
                            }
                            self.meter.charge(sub_w.len().saturating_add(sub_nu.len()).saturating_add(1));
                            let mut w = Vec::with_capacity(1 + sub_w.len());
                            w.push(Within { region, key: WithinKey::Row(first_key.clone()) });
                            w.extend(self.m().each(sub_w));
                            let mut nu = Vec::new();
                            for (d, s) in self.m().each(sub_nu) {
                                nu.push((d.saturating_add(1), s));
                            }
                            results.push((w, nu, 1usize.saturating_add(ck), cu));
                        }
                    }
                }
            }
        }

        // 3. Unspecialized transitive forwarding `Use` and `For` sites in `receiver`.
        for (is_for, site_span) in self.m().each(forwards) {
            if handled_spans.contains(&site_span) {
                continue;
            }
            if !is_for {
                let (use_consumed, next_uses) = if id_use_spans.contains(&site_span) {
                    if receiver_uses.first() == Some(&(recv_file, site_span)) {
                        (1usize, &receiver_uses[1..])
                    } else {
                        continue;
                    }
                } else {
                    (0usize, receiver_uses)
                };
                let Some((region, arm, inner_receiver)) = self.view_uses.get(&(receiver, site_span)).copied() else {
                    continue;
                };
                let Some(inner_slots) = self.view_slot_fills_by_span.get(&(receiver, site_span)).cloned() else {
                    continue;
                };
                self.meter.charge(file.len().saturating_add(words::CHILDREN.len()));
                let guard = (
                    0,
                    IfSide {
                        region,
                        arm,
                        condition: words::CHILDREN.to_owned(),
                        case: None,
                        file: file.clone(),
                        line: site_span.start.line,
                        chain: Vec::new(),
                    },
                );
                for inner_slot in self.m().each(inner_slots) {
                    let first_paths = self.follow_slot_children(inner_receiver, inner_slot, receiver_keys, next_uses, visited)?;
                    for (w1, nu1, ck1, cu1) in self.m().each(&first_paths) {
                        let rest_keys = receiver_keys.get(*ck1..).unwrap_or(&[]);
                        let rest_uses = next_uses.get(*cu1..).unwrap_or(&[]);
                        let second_paths = self.follow_slot_children(inner_slot, target_slot, rest_keys, rest_uses, visited)?;
                        for (w2, nu2, ck2, cu2) in self.m().each(&second_paths) {
                            if results.len() >= max_paths {
                                break;
                            }
                            self.meter.charge(w1.len().saturating_add(w2.len()).saturating_add(nu1.len()).saturating_add(nu2.len()).saturating_add(1));
                            let mut w = Vec::with_capacity(1usize.saturating_add(w1.len()).saturating_add(w2.len()));
                            w.push(Within { region, key: WithinKey::Arm(arm) });
                            w.extend(self.m().each(w1.iter().cloned()));
                            w.extend(self.m().each(w2.iter().cloned()));
                            let mut nu = vec![guard.clone()];
                            for (d, s) in self.m().each(nu1) {
                                nu.push((d.saturating_add(1), s.clone()));
                            }
                            let shift2 = w1.len().saturating_add(1);
                            for (d, s) in self.m().each(nu2) {
                                nu.push((d.saturating_add(shift2), s.clone()));
                            }
                            results.push((w, nu, ck1.saturating_add(*ck2), use_consumed.saturating_add(*cu1).saturating_add(*cu2)));
                        }
                    }
                }
            } else {
                let Some((region, inner_receiver)) = self.view_fors.get(&(receiver, site_span)).copied() else {
                    continue;
                };
                let Some(inner_slots) = self.view_slot_fills_by_span.get(&(receiver, site_span)).cloned() else {
                    continue;
                };
                let Some(((want_site, first_key), rest_keys)) = receiver_keys.split_first() else {
                    continue;
                };
                if *want_site != (recv_file, site_span) {
                    continue;
                }
                for inner_slot in self.m().each(inner_slots) {
                    let first_paths = self.follow_slot_children(inner_receiver, inner_slot, rest_keys, receiver_uses, visited)?;
                    for (w1, nu1, ck1, cu1) in self.m().each(&first_paths) {
                        let rest_keys2 = rest_keys.get(*ck1..).unwrap_or(&[]);
                        let rest_uses2 = receiver_uses.get(*cu1..).unwrap_or(&[]);
                        let second_paths = self.follow_slot_children(inner_slot, target_slot, rest_keys2, rest_uses2, visited)?;
                        for (w2, nu2, ck2, cu2) in self.m().each(&second_paths) {
                            if results.len() >= max_paths {
                                break;
                            }
                            self.meter.charge(w1.len().saturating_add(w2.len()).saturating_add(nu1.len()).saturating_add(nu2.len()).saturating_add(1));
                            let mut w = Vec::with_capacity(1usize.saturating_add(w1.len()).saturating_add(w2.len()));
                            w.push(Within { region, key: WithinKey::Row(first_key.clone()) });
                            w.extend(self.m().each(w1.iter().cloned()));
                            w.extend(self.m().each(w2.iter().cloned()));
                            let mut nu = Vec::new();
                            for (d, s) in self.m().each(nu1) {
                                nu.push((d.saturating_add(1), s.clone()));
                            }
                            let shift2 = w1.len().saturating_add(1);
                            for (d, s) in self.m().each(nu2) {
                                nu.push((d.saturating_add(shift2), s.clone()));
                            }
                            results.push((w, nu, 1usize.saturating_add(*ck1).saturating_add(*ck2), cu1.saturating_add(*cu2)));
                        }
                    }
                }
            }
        }

        visited.pop();
        Ok(results)
    }

    fn scan_forwarding_sites(
        &self,
        nodes: &'p [crate::checked::ViewNode],
        out: &mut Vec<(bool, Span)>,
        id_use_spans: &mut std::collections::HashSet<Span>,
    ) {
        for node in self.m().each(nodes) {
            match node {
                crate::checked::ViewNode::Element(el) => self.scan_forwarding_sites(&el.children, out, id_use_spans),
                crate::checked::ViewNode::If { then, otherwise, .. } => {
                    self.scan_forwarding_sites(core::slice::from_ref(then.as_ref()), out, id_use_spans);
                    if let Some(otherwise) = otherwise {
                        self.scan_forwarding_sites(core::slice::from_ref(otherwise.as_ref()), out, id_use_spans);
                    }
                }
                crate::checked::ViewNode::Match { cases, .. } => {
                    for case in self.m().each(cases) {
                        self.scan_forwarding_sites(core::slice::from_ref(&case.shows), out, id_use_spans);
                    }
                }
                crate::checked::ViewNode::Use(used) => {
                    if used.id.is_some() {
                        id_use_spans.insert(used.span);
                    }
                    if let Some((slot_comp, _)) = &used.slot_fill
                        && self.program.components.get(slot_comp.0).is_some_and(|c| c.slot.is_some())
                    {
                        out.push((false, used.span));
                    }
                }
                crate::checked::ViewNode::For(row) => {
                    if let Some((slot_comp, _)) = &row.row.slot_fill
                        && self.program.components.get(slot_comp.0).is_some_and(|c| c.slot.is_some())
                    {
                        out.push((true, row.span));
                    }
                }
                crate::checked::ViewNode::Children { .. } => {}
            }
        }
    }

    /// Each view `if` side and `match` case across `row` and any packed `$fb_*`
    /// fallback chain, returning `(top_under, nested_under)` or `None` when a
    /// branch was pruned during slot specialization.
    fn sides_in_chain(
        &mut self,
        row: ComponentId,
        extra_chain: &[(Within, ComponentId)],
        under: &'p [Under],
        file: &str,
    ) -> Result<Option<(Vec<IfSide>, Vec<(usize, IfSide)>)>, Stop> {
        let mut top = Vec::new();
        let mut nested = Vec::new();
        for side in self.m().each(under) {
            let mut found: Option<(usize, ComponentId, RegionId)> = self
                .view_regions
                .get(&(row, side.span))
                .copied()
                .map(|r| (0usize, row, r));
            if found.is_none() {
                for (idx, &(_, fb_comp)) in self.m().each(extra_chain.iter().enumerate()) {
                    if let Some(r) = self.view_regions.get(&(fb_comp, side.span)).copied() {
                        found = Some((idx.saturating_add(1), fb_comp, r));
                        break;
                    }
                }
            }
            let Some((depth, comp, region)) = found else {
                let folded = self
                    .folded_if_arm(row, side.span)
                    .or_else(|| self.m().each(extra_chain).find_map(|&(_, c)| self.folded_if_arm(c, side.span)));
                if let Some(kept_arm) = folded {
                    if kept_arm == Some(side.arm) {
                        continue;
                    }
                    return Ok(None);
                }
                if self.is_slot_specialized(row)
                    || self.m().each(extra_chain).any(|&(_, c)| self.is_slot_specialized(c))
                {
                    return Ok(None);
                }
                return Err(self.fault("a view's `if` or `match` with no region"));
            };
            let arm = if self.is_flipped_if(comp, side.span) {
                if side.arm == 1 {
                    0
                } else {
                    return Ok(None);
                }
            } else {
                side.arm
            };
            let case = side.case.as_ref().map_or(0, String::len);
            let chain: usize = self.m().each(&side.chain).map(|(condition, _)| condition.len()).sum();
            self.meter.charge(side.condition.len().saturating_add(file.len()).saturating_add(case).saturating_add(chain));
            let if_side = IfSide {
                region,
                arm,
                condition: side.condition.clone(),
                case: side.case.clone(),
                file: file.to_owned(),
                line: side.span.start.line,
                chain: side.chain.clone(),
            };
            if depth == 0 {
                top.push(if_side);
            } else {
                nested.push((depth, if_side));
            }
        }
        Ok(Some((top, nested)))
    }

    /// `expect state read == value`: the row the read starts at, each part
    /// below it, the value written out as one of the type it reaches, and
    /// the names of the shapes that type reaches. Every type is one the
    /// program's rows made already.
    fn expect_state(&mut self, read: &'p HeldRead, equal: bool, value: &'p crate::checked::Expr) -> Result<Act, Stop> {
        let row = match read.held {
            Held::State(index) => match self.slots.get(index) {
                Some(slot) => RootRow::Slot(*slot),
                None => return Err(self.fault("a state with no slot")),
            },
            Held::Derive(index) => match self.derives.get(index).copied().flatten() {
                Some(derive) => RootRow::Derive(derive),
                None => return Err(self.fault("a derive with no row")),
            },
            Held::Mutation(index) => match self.mutations.get(index) {
                Some(mutation) => RootRow::Mutation(*mutation),
                None => return Err(self.fault("a mutation with no row")),
            },
            Held::Read(index) if self.is_media_asset_read(index) => {
                let Some(declared) = self.root().and_then(|root| root.reads.get(index)) else {
                    return Err(self.fault("a read the root does not declare"));
                };
                match &declared.media_asset {
                    Some(crate::media::MediaAsset::Constant(asset)) => {
                        let mut found = self.media_constant(asset, &declared.ty)?;
                        let mut path = Vec::new();
                        for part in self.m().each(&read.path) {
                            let position = |at: usize| u32::try_from(at).ok();
                            match part {
                                HeldPart::Field { index, name } => {
                                    self.meter.charge(name.len());
                                    let Some(at) = position(*index) else { return Err(self.fault("a field past the plan's count")) };
                                    path.push(ReadPart::Field { at, name: name.clone() });
                                    found = match &found {
                                        Value::Record(fields) => fields.get(*index).cloned().unwrap_or(Value::None),
                                        _ => Value::None,
                                    };
                                }
                                HeldPart::Key { index, name } => {
                                    self.meter.charge(name.len());
                                    let Some(at) = position(*index) else { return Err(self.fault("a key past the plan's count")) };
                                    path.push(ReadPart::Key { at, name: name.clone() });
                                    found = match &found {
                                        Value::Record(fields) => fields.get(*index).cloned().unwrap_or(Value::None),
                                        _ => Value::None,
                                    };
                                }
                                HeldPart::Item(at) => {
                                    path.push(ReadPart::Item(*at));
                                    found = match &found {
                                        Value::List(items) => items.get(*at as usize).cloned().unwrap_or(Value::None),
                                        _ => Value::None,
                                    };
                                }
                            }
                        }
                        let expected = self.written_out(value, &read.ty)?;
                        let ty = self.ty(&read.ty)?;
                        let shapes = self.shapes_named(&read.ty)?;
                        self.meter.charge(read.name.len());
                        return Ok(Act::ExpectConstant { name: read.name.clone(), path, equal, found, expected, ty, shapes });
                    }
                    Some(crate::media::MediaAsset::Table { .. }) => match self.media_derives.get(index).copied().flatten() {
                        Some(derive) => RootRow::Derive(derive),
                        None => return Err(self.fault("a media asset lookup with no derive row")),
                    },
                    None => return Err(self.fault("a media asset read with no value")),
                }
            }
            Held::Read(index) => match self.reads.get(index).copied().flatten() {
                Some(row) => RootRow::Read(row),
                None => return Err(self.fault("a read with no row")),
            },
        };
        // A read reads as its type's empty value before an answer lands. A
        // Level-2 media lookup is a derive row, never empty.
        let empty = match read.held {
            Held::Read(index) if !self.is_media_asset_read(index) => match self.root().and_then(|root| root.reads.get(index)) {
                Some(declared) => Some(self.empty_value(&declared.ty)?),
                None => return Err(self.fault("a read the root does not declare")),
            },
            Held::Read(_) | Held::State(_) | Held::Derive(_) | Held::Mutation(_) => None,
        };
        let mut path = Vec::new();
        for part in self.m().each(&read.path) {
            let position = |at: usize| u32::try_from(at).ok();
            path.push(match part {
                HeldPart::Field { index, name } => {
                    self.meter.charge(name.len());
                    let Some(at) = position(*index) else { return Err(self.fault("a field past the plan's count")) };
                    ReadPart::Field { at, name: name.clone() }
                }
                HeldPart::Key { index, name } => {
                    self.meter.charge(name.len());
                    let Some(at) = position(*index) else { return Err(self.fault("a key past the plan's count")) };
                    ReadPart::Key { at, name: name.clone() }
                }
                HeldPart::Item(at) => ReadPart::Item(*at),
            });
        }
        let value = self.written_out(value, &read.ty)?;
        let ty = self.ty(&read.ty)?;
        let shapes = self.shapes_named(&read.ty)?;
        self.meter.charge(read.name.len());
        Ok(Act::ExpectState { read: StateRead { row, name: read.name.clone(), path }, equal, value, ty, shapes, empty })
    }

    /// `expect saved goal == value`: the slot of the root state, the value
    /// written out as one of the state's type, and the names of the shapes
    /// that type reaches. The slot is kept, with the name written `at`, to
    /// be held to a saved slot once the plan is finished
    /// ([`Emit::refuse_unsaved_expected`]).
    fn expect_saved(&mut self, state: usize, name: &'p str, at: Span, equal: bool, value: &'p crate::checked::Expr) -> Result<Act, Stop> {
        let Some(slot) = self.slots.get(state).copied() else {
            return Err(self.fault("a state with no slot"));
        };
        self.meter.charge(1);
        let file = self.at.0;
        self.expected_saved.push((slot, name, (file, at)));
        let Some(declared) = self.root().and_then(|root| root.states.get(state)) else {
            return Err(self.fault("a state the root does not declare"));
        };
        let value = self.written_out(value, &declared.ty)?;
        let ty = self.ty(&declared.ty)?;
        let shapes = self.shapes_named(&declared.ty)?;
        self.meter.charge(name.len());
        Ok(Act::ExpectSaved { slot, name: name.to_owned(), equal, value, ty, shapes })
    }

    fn expect_state_is(&mut self, read: &'p HeldRead, of: crate::checked::TaggedEnumId, variant: usize) -> Result<Act, Stop> {
        let Some(vname) = self
            .program
            .tagged_enums
            .get(of.0)
            .and_then(|info| info.variants.get(variant))
            .map(|v| v.name.text.clone())
        else {
            return Err(self.fault("an `expect state … is` variant past its enum"));
        };
        let row = match read.held {
            Held::State(index) => match self.slots.get(index) {
                Some(slot) => RootRow::Slot(*slot),
                None => return Err(self.fault("a state with no slot")),
            },
            Held::Derive(index) => match self.derives.get(index).copied().flatten() {
                Some(derive) => RootRow::Derive(derive),
                None => return Err(self.fault("a derive with no row")),
            },
            Held::Mutation(index) => match self.mutations.get(index) {
                Some(mutation) => RootRow::Mutation(*mutation),
                None => return Err(self.fault("a mutation with no row")),
            },
            Held::Read(index) => match self.reads.get(index).copied().flatten() {
                Some(row) => RootRow::Read(row),
                None => return Err(self.fault("a read with no row")),
            },
        };
        let empty = match read.held {
            Held::Read(index) if !self.is_media_asset_read(index) => match self.root().and_then(|root| root.reads.get(index)) {
                Some(declared) => Some(self.empty_value(&declared.ty)?),
                None => return Err(self.fault("a read the root does not declare")),
            },
            Held::Read(_) | Held::State(_) | Held::Derive(_) | Held::Mutation(_) => None,
        };
        let mut path = Vec::new();
        for part in self.m().each(&read.path) {
            let position = |at: usize| u32::try_from(at).ok();
            path.push(match part {
                HeldPart::Field { index, name } => {
                    self.meter.charge(name.len());
                    let Some(at) = position(*index) else { return Err(self.fault("a field past the plan's count")) };
                    ReadPart::Field { at, name: name.clone() }
                }
                HeldPart::Key { index, name } => {
                    self.meter.charge(name.len());
                    let Some(at) = position(*index) else { return Err(self.fault("a key past the plan's count")) };
                    ReadPart::Key { at, name: name.clone() }
                }
                HeldPart::Item(at) => ReadPart::Item(*at),
            });
        }
        let ty = self.ty(&read.ty)?;
        let shapes = self.shapes_named(&read.ty)?;
        self.meter.charge(read.name.len().saturating_add(vname.len()));
        Ok(Act::ExpectStateIs {
            read: StateRead { row, name: read.name.clone(), path },
            variant: vname,
            ty,
            shapes,
            empty,
        })
    }

    fn expect_saved_is(&mut self, state: usize, name: &'p str, at: Span, of: crate::checked::TaggedEnumId, variant: usize) -> Result<Act, Stop> {
        let Some(vname) = self
            .program
            .tagged_enums
            .get(of.0)
            .and_then(|info| info.variants.get(variant))
            .map(|v| v.name.text.clone())
        else {
            return Err(self.fault("an `expect saved … is` variant past its enum"));
        };
        let Some(slot) = self.slots.get(state).copied() else {
            return Err(self.fault("a state with no slot"));
        };
        self.meter.charge(1);
        let file = self.at.0;
        self.expected_saved.push((slot, name, (file, at)));
        let Some(declared) = self.root().and_then(|root| root.states.get(state)) else {
            return Err(self.fault("a state the root does not declare"));
        };
        let ty = self.ty(&declared.ty)?;
        let shapes = self.shapes_named(&declared.ty)?;
        self.meter.charge(name.len().saturating_add(vname.len()));
        Ok(Act::ExpectSavedIs { slot, name: name.to_owned(), variant: vname, ty, shapes })
    }

    /// Refuses each `expect saved` whose slot is not saved in the finished
    /// tables `t`: neither the author's `persist` nor a task's `when`
    /// saves it.
    pub(super) fn refuse_unsaved_expected(&mut self, t: &primer_plan::Tables) {
        let expected = core::mem::take(&mut self.expected_saved);
        for (slot, name, at) in self.m().each(expected) {
            if t.slots.get(primer_plan::RowId::index(slot)).is_some_and(|row| row.saved) {
                continue;
            }
            self.at = at;
            let message = format!(
                "`{name}` is a state of the root that is not saved as the person goes: it is not marked `{}`, and no `{}`'s `{}` reads it",
                words::PERSIST,
                words::TASK,
                words::WHEN
            );
            let _ = self.refuse_here(ids::TEST_SAVED, message, ids::TEST_SAVED.remedy());
        }
    }

    /// Each shape type `ty` reaches, once, and the shape's name, followed
    /// with a list of its own rather than by recursion.
    fn shapes_named(&mut self, ty: &'p Ty) -> Result<Vec<ShapeName>, Stop> {
        let program = self.program;
        let mut named: Vec<ShapeName> = Vec::new();
        let mut seen: Vec<usize> = Vec::new();
        let mut seen_enums: Vec<usize> = Vec::new();
        let mut pending: Vec<&'p Ty> = vec![ty];
        while let Some(ty) = pending.pop() {
            self.meter.charge(1);
            if self.meter.out() {
                return Err(Stop);
            }
            match ty {
                Ty::Shape(shape) => {
                    self.meter.charge(seen.len());
                    if seen.contains(&shape.0) {
                        continue;
                    }
                    seen.push(shape.0);
                    let Some(declared) = program.shapes.get(shape.0) else {
                        return Err(self.fault("a shape the program does not declare"));
                    };
                    let id = self.ty(ty)?;
                    self.meter.charge(declared.name.text.len());
                    named.push(ShapeName { ty: id, name: declared.name.text.clone() });
                    pending.extend(self.m().each(&declared.fields).map(|field| &field.ty));
                }
                Ty::TaggedEnum(enum_id) => {
                    self.meter.charge(seen_enums.len());
                    if seen_enums.contains(&enum_id.0) {
                        continue;
                    }
                    seen_enums.push(enum_id.0);
                    let Some(declared) = program.tagged_enums.get(enum_id.0) else {
                        return Err(self.fault("a tagged enum the program does not declare"));
                    };
                    let id = self.ty(ty)?;
                    self.meter.charge(declared.name.text.len());
                    named.push(ShapeName { ty: id, name: declared.name.text.clone() });
                    for variant in self.m().each(&declared.variants) {
                        pending.extend(self.m().each(&variant.fields).map(|field| &field.ty));
                    }
                }
                Ty::List(inner) | Ty::Optional(inner) => pending.push(inner),
                Ty::Map { value, .. } => pending.push(value),
                _ => {}
            }
        }
        Ok(named)
    }

    /// `given read = value`, `given read[key] = value`, `given
    /// read[key].field = value`, or `given read.field = value` of a row
    /// that is a shape: the row's whole value, folded into what
    /// the test gave it before or what its host answers from the start
    /// ([`CompiledTest::answers`]), the empty value of its type when
    /// neither. `given` holds the folds the device the steps act on sees
    /// ([`Emit::move_to`]).
    fn given(&mut self, read: &'p crate::checked::Expr, key: Option<&'p GivenKey>, value: &'p crate::checked::Expr, given: &mut BTreeMap<RowKey, Value>) -> Result<Act, Stop> {
        let asked = match &read.kind {
            ExprKind::Read(reading) => match reading {
                // A count read in the root: the fact the test starts from.
                Read::Asked(index) if self.root().and_then(|root| root.reads.get(*index)).is_some_and(|read| read.count) => Asked::Count { read: *index },
                // A read of the root: the answer the Experience starts with.
                Read::Asked(index) => {
                    let Some(row) = self.reads.get(*index).copied().flatten() else {
                        return Err(self.fault("a resource that asks a source with no row"));
                    };
                    return self.given_into(HostRow::Read(row), read, key, value, given);
                }
                Read::Resource(resource) => Asked::Resource(resource.0),
                // A `given` names what a host answers, never a case name.
                Read::Matched(_)
                | Read::Prop(_)
                | Read::State(_)
                | Read::Derive(_)
                | Read::Parameter(_)
                | Read::Fact(_)
                | Read::Value { .. }
                | Read::AppOpen
                | Read::Mutation(_)
                | Read::Let(_) => return Err(self.fault("a `given` of what no host answers")),
            },
            _ => return Err(self.fault("a `given` of what no host answers")),
        };
        let row = host_row(self.answered(&asked, &read.ty)?);
        self.given_into(row, read, key, value, given)
    }

    /// [`Self::given`] of `row`, once the row is found: the value given,
    /// or the key or fields given folded into the row's value so far.
    fn given_into(&mut self, row: HostRow, read: &'p crate::checked::Expr, key: Option<&'p GivenKey>, value: &'p crate::checked::Expr, given: &mut BTreeMap<RowKey, Value>) -> Result<Act, Stop> {
        let whole = match key {
            None => self.written_out(value, &read.ty)?,
            Some(key) => {
                // The type of the place given: the map's entry, or the row
                // itself when it is a shape, or a field of either.
                let mut ty: &'p Ty = match (key.key, &read.ty) {
                    (Some(_), Ty::Map { value: of, .. }) => of,
                    (None, Ty::Shape(_)) => &read.ty,
                    _ => return Err(self.fault("a key given of what is not a map, or a field of what is not a shape")),
                };
                let program = self.program;
                for &field in self.m().each(&key.fields) {
                    let Ty::Shape(shape) = ty else {
                        return Err(self.fault("a field given of what is not a shape"));
                    };
                    let Some(declared) = program.shapes.get(shape.0).and_then(|declared| declared.fields.get(field)) else {
                        return Err(self.fault("a field past the shape's"));
                    };
                    ty = &declared.ty;
                }
                let entry = self.written_out(value, ty)?;
                self.meter.charge(super::code::find(given.len(), 1));
                let mut whole = match given.get(&row_key(row)) {
                    Some(before) => self.copied(before)?,
                    None => self.empty_value(&read.ty)?,
                };
                let mut place = &mut whole;
                if let Some(at) = key.key {
                    let Value::Record(entries) = place else {
                        return Err(self.fault("a map whose value is not a record"));
                    };
                    let Some(held) = entries.get_mut(at) else {
                        return Err(self.fault("a key past the map's values"));
                    };
                    place = held;
                }
                let mut target: Option<&mut Value> = Some(place);
                for &field in self.m().each(&key.fields) {
                    let Some(cur) = target.take() else {
                        break;
                    };
                    let Value::Record(fields) = cur else {
                        return Err(self.fault("a shape whose value is not a record"));
                    };
                    if let Some(next) = fields.get_mut(field) {
                        target = Some(next);
                    } else if matches!(read.ty, Ty::Shape(shape) if self.device_shape == Some(shape) && !self.uses_device_supports_haptics) {
                        // A test wrote `given device.supportsHaptics = ...` on a program that
                        // never reads `device.supportsHaptics` (3-field `Device` shape).
                        break;
                    } else {
                        return Err(self.fault("a field past the record's"));
                    }
                }
                if let Some(slot) = target {
                    *slot = entry;
                }
                whole
            }
        };
        let kept = self.copied(&whole)?;
        self.meter.charge(super::code::find(given.len(), 1));
        given.insert(row_key(row), kept);
        Ok(Act::Given { row, value: whole })
    }

    /// A value a test writes out, as the plan's constant of type `want`.
    pub(super) fn written_out(&mut self, value: &'p crate::checked::Expr, want: &Ty) -> Result<Value, Stop> {
        let at = self.at;
        self.at = (at.0, value.span);
        let fixed = self.fixed(value, want);
        let result = match fixed {
            Ok(Some(constant)) => self.within_limits(&constant).map(|_| constant),
            Ok(None) => Err(self.refuse_here(
                ids::TEST_VALUE_NOT_FIXED,
                "a test's value is written out in full: a literal, an enum value, or a list or shape of them".to_string(), ids::TEST_VALUE_NOT_FIXED.remedy(),
            )),
            Err(stop) => Err(stop),
        };
        self.at = at;
        result
    }

    /// A copy of a value, charged by its size.
    fn copied(&mut self, value: &Value) -> Result<Value, Stop> {
        self.within_limits(value)?;
        Ok(value.clone())
    }

    /// The one check that a step is one the machine admits, by what the
    /// machine measures when it admits the event the step becomes: each
    /// value it carries measured ([`Value::measure`]) and inside the plan's
    /// value limits, and their sizes in all inside
    /// [`MAX_EVENT_SIZE`](primer_plan::limits::MAX_EVENT_SIZE), the most one
    /// event carries (the machine's `transaction::admit` for an answer's
    /// fields, `known_holds` for a `known`'s values). Past it, the step is
    /// refused where it is written (`limit.plan`).
    ///
    /// What a step answers a send or a source with is then held as one
    /// value, and the machine admits a reply only when that value keeps
    /// the size rule as a program reads it, inside a `some`
    /// ([`Measure::admitted_inside_some`], the machine's `admit_reply`): a
    /// shape's answer as one record of its fields ([`Measure::holding`]),
    /// any other answer as the one value it is, a failure as one record of
    /// its code and two texts ([`Measure::failure`]). The step is held to
    /// the same measure, so a field or a text each inside the rule that
    /// make a value past it are refused here too. An answer to a source
    /// that does not say what it answers is measured as written
    /// ([`Plain::measure`]); the optional the asking read may wrap it in is
    /// the machine's to measure when the test runs.
    ///
    /// What a record knows in all, which the machine also holds a `known`
    /// and a `start` to (`MAX_KNOWN_SIZE`), is not measured here: primer-plan
    /// has no public measure of it (UNIV-6445).
    pub(super) fn admitted(&mut self, act: &Act) -> Result<(), Stop> {
        // Typed text is the one value its edit hands the machine.
        let typed = match act {
            Act::Type { typed: Typed::Text(text), .. } => Some(Value::text(text.as_str())),
            Act::Select { value, .. } => Some(Value::text(value.as_str())),
            _ => None,
        };
        let carried: &[Value] = match act {
            Act::Given { value, .. } => std::slice::from_ref(value),
            Act::Type { .. } | Act::Select { .. } => typed.as_slice(),
            Act::Slide { .. } => &[],
            Act::Reply { reply: ReplyParts::Fields(fields), .. } | Act::Event { fields, .. } => fields,
            Act::Reply { reply: ReplyParts::One(value), .. } => std::slice::from_ref(value),
            // Measured as written, below.
            Act::Reply { reply: ReplyParts::Written(_), .. }
            // A tap carries no value of the test's: its fields are the
            // engine's.
            | Act::Wait(_)
            | Act::Tap { .. }
            | Act::TapTwice(_)
            | Act::Press(_)
            | Act::PressKey(_)
            | Act::Focus(_)
            | Act::Blur(_)
            | Act::ClockTo(_)
            | Act::ClockBy(_)
            | Act::AppCloses
            | Act::AppOpens
            | Act::Offline
            | Act::Online
            // The environment and a place the runner tells the machine
            // hold only numbers and a boolean, each a fixed size.
            | Act::Size { .. }
            | Act::Scheme { .. }
            | Act::Motion { .. }
            | Act::TextSize(_)
            | Act::Provide(_)
            | Act::On(_)
            | Act::ExpectRoute(_)
            | Act::ExpectEntry(_)
            | Act::Swipe
            | Act::SwipeBack
            | Act::SwipeElement { .. }
            | Act::Flick { .. }
            | Act::Scroll { .. }
            | Act::ScrollTo { .. }
            | Act::Drag { .. }
            | Act::PullSheet { .. }
            | Act::Back
            // The address is the machine's to read, and to refuse past its
            // bound (`Unreadable`).
            | Act::Navigate { .. }
            | Act::ExpectOwed(_)
            | Act::ExpectHeld(_)
            | Act::ExpectEnded
            // What a step expects is compared with the record, never
            // delivered to the machine.
            | Act::ExpectState { .. }
            | Act::ExpectStateIs { .. }
            | Act::ExpectSaved { .. }
            | Act::ExpectSavedIs { .. }
            | Act::ExpectAsked { .. }
            | Act::ExpectRead { .. }
            | Act::ExpectConstant { .. }
            | Act::ExpectConstantRead { .. }
            // A failure's texts are measured as the value it is held as,
            // below.
            | Act::Fail { .. }
            | Act::ExpectText { .. }
            | Act::ExpectHas(_)
            | Act::ExpectMissing(_)
            | Act::ExpectFocused(_)
            | Act::ExpectSent { .. }
            | Act::ExpectNotSent { .. }
            | Act::ExpectCalled { .. }
            | Act::ExpectNotCalled { .. }
            | Act::ExpectHaptic { .. }
            | Act::ExpectNotHaptic { .. }
            | Act::ExpectStatusBar(_)
            | Act::ExpectHomeBar(_) => &[],
        };
        let mut total: u32 = 0;
        for value in self.m().each(carried) {
            let size = self.within_limits(value)?;
            total = total.saturating_add(size);
        }
        // A written answer's parts are a shape's fields when it is taken as
        // a shape, and else the one value: each measured as written.
        let written: Vec<&Plain> = match act {
            Act::Reply { reply: ReplyParts::Written(Plain::Fields(fields)), .. } => self.m().each(fields).map(|(_, value)| value).collect(),
            Act::Reply { reply: ReplyParts::Written(plain), .. } => vec![plain],
            _ => Vec::new(),
        };
        for plain in self.m().each(written) {
            let size = self.plain_within_limits(plain)?.size;
            total = total.saturating_add(size);
        }
        if total > primer_plan::limits::MAX_EVENT_SIZE {
            let message = format!(
                "the values this step gives come to {total} parts, and one step gives at most {}",
                primer_plan::limits::MAX_EVENT_SIZE
            );
            return Err(self.too_large(ids::LIMIT_PLAN, &message));
        }
        let (held, what, shorten) = match act {
            Act::Reply { reply: ReplyParts::Fields(fields), .. } => {
                let measures: Vec<Measure> = self.m().each(fields).filter_map(Value::measure).collect();
                (Measure::holding(measures), "the answer this step gives is held as one record of its fields", "the texts or values it gives")
            }
            Act::Reply { reply: ReplyParts::One(value), .. } => match value.measure() {
                Some(measure) => (measure, "the answer this step gives is held as the one value it is", "the text or value it gives"),
                None => return Ok(()),
            },
            // The type a written answer is taken as is the asking read's,
            // known only when the test runs: here it is measured as the
            // value it is for a type with no optional in it, which is exact
            // for such a type and the least it can be for an optional. The
            // machine admits the reply the runner forms from it as it
            // admits any host's reply.
            Act::Reply { reply: ReplyParts::Written(plain), .. } => match plain.measure() {
                Some(measure) => (measure, "the answer this step gives is held as the one value it is", "the text or value it gives"),
                None => return Ok(()),
            },
            Act::Fail { code, reason, message, .. } => {
                // The code is held as its word.
                let code = words::FAILURE_CODES.get(*code).map_or(0, |word| word.len());
                (Measure::failure(code, reason.len(), message.len()), "the failure this step gives is held in its mutation as one record of its code, `reason` and `message`", "its `reason` or `message`")
            }
            // The answer a read starts with is held as a reply's answer is
            // (the machine's `Held::holds`).
            Act::Given { row: HostRow::Read(_), value } => match value.measure() {
                Some(measure) => (measure, "the answer this `given` gives is held as the one value it is", "the text or value it gives"),
                None => return Ok(()),
            },
            _ => return Ok(()),
        };
        if held.admitted_inside_some() {
            return Ok(());
        }
        let read = Measure::holding([held]);
        let (most, deepest) = (primer_plan::limits::MAX_VALUE_SIZE, primer_plan::limits::MAX_VALUE_DEPTH);
        let message = format!(
            "{what} and read inside a `some`, which comes to {} parts and {} levels, and a value is at most {most} parts and {deepest} levels deep",
            read.size, read.depth
        );
        let fix = Remedy::written(Written::StepTooLarge, format!("Shorten {shorten}, so the value it is read as is at most {most} parts and {deepest} levels deep."));
        Err(self.refuse_here(ids::LIMIT_PLAN, message, fix))
    }

    /// A written answer's value against the plan's value limits, as
    /// [`Self::within_limits`] holds a value, charged by its size.
    fn plain_within_limits(&mut self, plain: &Plain) -> Result<Measure, Stop> {
        match plain.measure() {
            Some(measure) => {
                self.meter.charge(usize::try_from(measure.size).unwrap_or(usize::MAX));
                Ok(measure)
            }
            None => {
                let message = format!(
                    "this value is larger than a value may be: a value is at most {} levels deep and {} parts",
                    primer_plan::limits::MAX_VALUE_DEPTH,
                    primer_plan::limits::MAX_VALUE_SIZE
                );
                Err(self.too_large(ids::LIMIT_PLAN, &message))
            }
        }
    }

    /// A test's value as written ([`AsWritten`]), an answer or one compared
    /// within a parameter with no type, as the plain value the runner hands
    /// the machine's rule (`Tables::taken_as`): each literal its own value,
    /// a case by its name, a shape's fields by their names.
    fn plain(&mut self, value: &'p AsWritten) -> Result<Plain, Stop> {
        Ok(match value {
            AsWritten::Fixed(expr) => match &self.written_out(expr, &expr.ty)? {
                Value::Bool(value) => Plain::Bool(*value),
                Value::Number(value) => Plain::Number(*value),
                Value::Text(value) => Plain::Text(value.clone()),
                Value::Duration(value) => Plain::Duration(*value),
                _ => return Err(self.fault("a written answer's value that is no literal")),
            },
            AsWritten::Case(name) => {
                self.meter.charge(name.len());
                Plain::Case(name.clone())
            }
            AsWritten::None => Plain::None,
            AsWritten::List(items) => {
                let mut out = Vec::new();
                for item in self.m().each(items) {
                    out.push(self.plain(item)?);
                }
                Plain::List(out)
            }
            AsWritten::Fields(fields) => {
                let mut out = Vec::new();
                for (name, item) in self.m().each(fields) {
                    self.meter.charge(name.len());
                    out.push((name.clone(), self.plain(item)?));
                }
                Plain::Fields(out)
            }
        })
    }

    /// The one check of a value a step carries against the plan's value
    /// limits ([`Value::within_limits`], the rule the machine admits an
    /// event's values by), charged by the value's size: past them, the
    /// value is refused where it is written, never compiled into a step
    /// the machine would turn away. Every value a step carries passes
    /// here: each written out ([`Self::written_out`]) and each a `given`
    /// folds ([`Self::copied`]).
    fn within_limits(&mut self, value: &Value) -> Result<u32, Stop> {
        match value.size() {
            Some(size) => {
                self.meter.charge(usize::try_from(size).unwrap_or(usize::MAX));
                Ok(size)
            }
            None => {
                let message = format!(
                    "this value is larger than a value may be: a value is at most {} levels deep and {} parts",
                    primer_plan::limits::MAX_VALUE_DEPTH,
                    primer_plan::limits::MAX_VALUE_SIZE
                );
                Err(self.too_large(ids::LIMIT_PLAN, &message))
            }
        }
    }
}
