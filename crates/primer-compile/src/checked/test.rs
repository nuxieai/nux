//! Checked `test` blocks, settings, steps and expectations.

#[allow(unused_imports)]
use primer_plan::{RouterOp, TextStyle};
#[allow(unused_imports)]
use std::sync::Arc;

#[allow(unused_imports)]
use crate::syntax::{Duration, Mode, Name, Operator, Side, Span, Text, TimeOfDay};
use crate::take_clock::{StepTiming, SwipeDirection};
#[allow(unused_imports)]
use crate::words;
#[allow(unused_imports)]
use super::*;

/// `test "name"` or `take name` that plays a person, checked: every step
/// resolved. It runs the root: a `test` is written in a test file, and a
/// `take` at the top of any other `.pr` file of the Experience.
#[derive(Debug, Clone, PartialEq)]
pub struct TestDecl {
    /// The file it is written in.
    pub file: FileId,
    pub span: Span,
    pub name: Text,
    /// Whether this is a `take` rather than a `test`.
    pub take: bool,
    pub steps: Vec<TestStepDecl>,
    /// Each device an `on` line names, in the order of its first use.
    pub devices: Vec<String>,
    /// Whether the test has a device with no name: one is there unless its
    /// first step is an `on` line.
    pub unnamed: bool,
    /// What every device of the test starts with of what the person's
    /// device gives the Experience: the test's own `size`, `prefer` and
    /// `text-size` lines before its first step and before any `on` line,
    /// each kind over the line of the same kind at the top of its test
    /// file. Such a line written after an `on` line, before the first
    /// step, is a step of the test, on that device.
    pub settings: TestSettings,
    /// For a `take`, the total length on the take's own clock, in
    /// milliseconds, worked out once by the checker; `None` for a `test`.
    pub duration_ms: Option<i64>,
}

/// What a test starts with of what the person's device gives the
/// Experience ([`TestDecl::settings`]): none of a kind that no line writes,
/// so a test that writes none runs as one with no such lines.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TestSettings {
    /// `size 390x844`: the width and the height, in points, each presented
    /// page is given, with no insets.
    pub size: Option<(u32, u32)>,
    /// `prefer prefers-color-scheme dark` or `light`: whether the scheme
    /// is dark.
    pub dark: Option<bool>,
    /// `prefer prefers-reduced-motion reduce` or `no-preference`: whether
    /// the person asked the device for less motion.
    pub reduce_motion: Option<bool>,
    /// `text-size 23`: the body text size in points, one `rem`.
    pub text_size: Option<f64>,
}

/// The steps beneath a `send server` line, checked: an action's lines in a
/// context of the send's parameters and the steps' own `let`s. Each value
/// they hold is a local, numbered as [`Read::Parameter`] reads it: the
/// parameters first, then each `let` in the order written.
#[derive(Debug, Clone, PartialEq)]
pub struct StepsDecl {
    pub file: FileId,
    /// The send's line and every line beneath it.
    pub span: Span,
    /// The send whose steps these are.
    pub of: StepsOf,
    /// The type of each local, by its number.
    pub locals: Vec<Ty>,
    /// How many of the locals are the send's parameters.
    pub parameters: usize,
    /// Each `let` that waits for a call's answer, in the order written:
    /// what [`Step::SendInto`] names by its `mutation` in these steps.
    pub awaited: Vec<Awaited>,
    pub steps: Vec<Step>,
    /// The last line, the answer, for a send with an answer type.
    pub answer: Option<Expr>,
}

/// The send a body of steps belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepsOf {
    Extern(ExternId),
    Send(SendId),
}

/// `let name = call(…)` of a send with an answer type, in steps: the steps
/// wait for the answer, which `name` then holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Awaited {
    /// The local `name` is.
    pub local: usize,
    pub ext: ExternId,
    /// The type of the answer `name` holds.
    pub ty: Ty,
    /// Every local in reach of the lines after it, itself among them, in
    /// order: what those lines may read once the answer lands.
    pub scope: Vec<usize>,
    /// Publish-time media value or finite-domain lookup table when every input
    /// to this step is known at publish; the server program replaces the call
    /// with this value or lookup.
    pub media_asset: Option<crate::media::MediaAsset>,
}

/// A test that starts with `call`: `call` of one send's steps, then what
/// answers the calls those steps make and what they are expected to send.
#[derive(Debug, Clone, PartialEq)]
pub struct CallTestDecl {
    pub file: FileId,
    pub span: Span,
    pub name: Text,
    /// The steps it calls, by position in [`Checked::steps`], and the
    /// `call` line that calls them.
    pub call: usize,
    pub called: Span,
    /// The value of each parameter of the send it calls, written out, by
    /// position; `none` stands for an optional one not given.
    pub fields: Vec<Expr>,
    /// The steps after `call`: answers, failures, `expect sent` and
    /// `expect not sent`.
    pub steps: Vec<TestStepDecl>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TestStepDecl {
    /// The line the step is written on.
    pub span: Span,
    pub does: TestDoes,
    /// For a step of a `take`, when it starts on the take's own clock
    /// and how long it lasts; `None` for a step of a `test`.
    pub timing: Option<StepTiming>,
}

/// A test's answer to a source that does not declare its answer type, as
/// written: what can be known of it before the read that asks has said
/// its type.
#[derive(Debug, Clone, PartialEq)]
pub enum AsWritten {
    /// A number, a boolean, a text or a duration, written out, of its own
    /// type.
    Fixed(Expr),
    /// A case, found by its name in the enum of the read that asks.
    Case(String),
    /// The `none` of the optional that asks.
    None,
    List(Vec<AsWritten>),
    /// A shape written out: each of its fields, by name.
    Fields(Vec<(String, AsWritten)>),
}

/// What a step of a test does or expects, resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum TestDoes {
    /// `given read = value`. `read` is what a host answers as one row: a
    /// resource read whole, or a read of the root. With `key`, the
    /// step gives the value of that key of the map the row holds, by the
    /// position of the enum's value, or of the row itself when it is a
    /// shape, and down the fields it names below that, and `value` is
    /// typed as what that reaches; with none, `value` is typed as the row. A `given` of one key of what a host
    /// answers ([`HostKey`]) is carried here with the resource as `read`.
    Given { read: Expr, key: Option<GivenKey>, value: Expr },
    /// `provide drafts.read, experiments.read` or `provide none`: sets the
    /// capability environment in a test.
    Provide(Vec<String>),
    /// `clock to 09:00`.
    ClockTo(TimeOfDay),
    /// `clock +2d`.
    ClockBy(Duration),
    /// `event signed_up plan="free"`: an event the root hears on an `on`
    /// line, by the name the host sends it by, with the values its action
    /// takes, in order: the first of the event's values, each written out,
    /// and `none` for an optional one the step leaves out.
    Heard { host: String, side: Side, fields: Vec<Expr> },
    /// `wait 1s`: pauses the take's own clock for this length of time.
    Wait(Duration),
    /// `tap "id"`: the element, which is tapped on the component on top when
    /// it is there.
    Tap(TestElement),
    /// `tap "id" twice`: the element, tapped twice in sequence.
    TapTwice(TestElement),
    /// `press "id"`: long press on the element.
    Press(TestElement),
    /// `press key "Escape"`: keyboard key press (dismisses topmost overlay on `"Escape"`).
    PressKey(String),
    /// `focus "id"`: moves keyboard focus to a focusable control.
    Focus(TestElement),
    /// `blur "id"`: moves keyboard focus away from a currently focused control.
    Blur(TestElement),
    /// `type "id" "text"`, `type "id" key "Enter"`: an `input`, typed into
    /// on the component on top when it is there.
    Type(TestElement, Typed),
    /// `slide "vol" 75`.
    Slide(TestElement, f64),
    /// `select "plan" "pro"`.
    Select(TestElement, String),
    AppCloses,
    AppOpens,
    Offline,
    Online,
    /// `on ipad`: the steps after it act on this device, by its number
    /// among the test's devices, the device with no name first when the
    /// test has one, then each name in the order of its first use.
    On(u8),
    /// `create_contact answers id="c_1"`: a send with an answer type, and
    /// the values its answer arrives as, of type `ty`: a value for each
    /// field of a shape, in the shape's order, or the one value of any
    /// other type (`check answers true`).
    Answers { ext: ExternId, ty: Ty, parts: Vec<Expr> },
    /// `variant_of answers sleep`, to a source that does not declare its
    /// answer type: the value as written, given no read's type here. The
    /// host takes it as the type of the read or `let` whose ask it answers,
    /// when it answers, as it takes a host's reply.
    AnswersWritten { ext: ExternId, value: AsWritten },
    /// `create_contact fails "timeout" reason="busy"`: a send with an
    /// answer type, the failure's code by its position among the codes,
    /// and its reason and message, empty when not written.
    Fails { ext: ExternId, code: usize, reason: String, message: String },
    /// In a program with a router, `expect route detail`, a route of its
    /// table by position, or `expect route none`.
    ExpectEntry(Option<usize>),
    /// `swipe`: the sheet on top is swiped down. What it presses is the
    /// plan's to say (`swipe_controls`).
    Swipe,
    /// `swipe back`: the pushed page on top is swiped from the edge, as
    /// the plan says, as for `swipe`.
    SwipeBack,
    /// `swipe "<id>" up|down|left|right [<share>]`: swipes an element in
    /// a direction by a share of its box (0 to 1, default
    /// [`crate::take_clock::DEFAULT_SWIPE_SHARE`]).
    SwipeElement { element: TestElement, direction: SwipeDirection, share: f64 },
    /// `flick "<id>" up|down|left|right`: ballistic flick of an element.
    Flick { element: TestElement, direction: SwipeDirection },
    /// `scroll "<id>" by <x> <y>`: scrolls a `scroll` element by points.
    Scroll { element: TestElement, x: f64, y: f64 },
    /// `scroll "<id>" to <target>`: scrolls a `scroll` element to a 0-based
    /// snap index (when snapped) or offset in points.
    ScrollTo { element: TestElement, target: f64 },
    /// `drag "<id>" by <x> <y>`: drags an element that declares
    /// `-primer-drag-timeline=` or handles pointer drags natively (`scene3d`,
    /// `canvas`, or `model3d` with `orbit` enabled).
    Drag { element: TestElement, x: f64, y: f64 },
    /// `pull sheet by <x> <y>`: pulls the sheet on top by points.
    PullSheet { x: f64, y: f64 },
    /// `back`: the platform's own back action on the top page or sheet.
    Back,
    /// `navigate "<address>"`: the address handed to the root's
    /// `on navigate` line as an app hands it; with `refused`, expected
    /// turned away. Whether it is taken is the harness's to say, by the
    /// machine's rule.
    Navigate { address: String, refused: bool },
    /// `expect owed ask`: a root action by position.
    ExpectOwed(usize),
    /// `expect held client`.
    ExpectHeld(Side),
    ExpectEnded,
    /// `expect state read == value`, or `!=`: a state, a derive or a
    /// mutation of the root, read down its fields and keys, whether it
    /// holds the value (`equal`) or not, and the value written out, typed
    /// as what the read reaches.
    ExpectState { read: HeldRead, equal: bool, value: Expr },
    /// `expect state panel is creating` or `expect state panel is Panel.creating`.
    ExpectStateIs { read: HeldRead, of: TaggedEnumId, variant: usize },
    /// `expect saved goal == value`, or `!=`: a state of the root, by
    /// position, as written and where its name is written (`at`), whether
    /// the server has the value for it (`equal`) or not, and the value
    /// written out, typed as the state. Whether the state is saved is
    /// known once the plan is finished, where `test.saved` is raised for
    /// one that is not.
    ExpectSaved { state: usize, name: String, at: Span, equal: bool, value: Expr },
    /// `expect saved panel is creating` or `expect saved panel is Panel.creating`.
    ExpectSavedIs { state: usize, name: String, at: Span, of: TaggedEnumId, variant: usize },
    /// `expect state failed(bought)`, `expect state not pending(bought)`:
    /// a mutation of the root by position, whether `failed` (or
    /// `pending`) is asked, and whether `not` is written before it.
    ExpectAsked { mutation: usize, name: String, failed: bool, not: bool },
    /// `expect state pending(check)`, `failed(check)` or `current(check)`,
    /// or with `not`: a resource of the root that asks a source, by its
    /// position among the root's reads, as written, what is asked of it,
    /// and whether `not` is written before it.
    ExpectRead { read: usize, name: String, is: ReadIs, not: bool },
    /// `expect text "id" == "words"`: the element, and the words it shows,
    /// as written between the quotes.
    ExpectText { element: TestElement, words: String },
    /// `expect has "id"`.
    ExpectHas(TestElement),
    /// `expect missing "id"`.
    ExpectMissing(TestElement),
    /// `expect focused "id"` or `expect focused none`.
    ExpectFocused(Option<TestElement>),
    /// `expect sent exposed name="headline"`: a send in reach of the root,
    /// and each field written, in the order written: the parameter by its
    /// position in the send's, and the value written out, typed as it.
    ExpectSent { send: SendId, fields: Vec<SentField> },
    /// `expect not sent exposed`: a send in reach of the root.
    ExpectNotSent(SendId),
    /// `expect called purchase product.id="app.pro.yearly"`: a send with an
    /// answer type in reach of the root, and each parameter written, in
    /// the order written: the parameter by its position in the send's, and
    /// the value it is compared with.
    ExpectCalled { ext: ExternId, fields: Vec<CalledField> },
    /// `expect not called purchase`: a send with an answer type in reach
    /// of the root.
    ExpectNotCalled(ExternId),
    /// `expect haptic "selection"` or `expect haptic "medium" intensity=0.85`.
    ExpectHaptic { preset: String, intensity: Option<f32> },
    /// `expect not haptic` (any haptic) or `expect not haptic "selection"`.
    ExpectNotHaptic(Option<String>),
    /// `expect status-bar "<value>"`: expected resolved status bar state.
    ExpectStatusBar(primer_plan::ResolvedStatusBar),
    /// `expect home-bar "<value>"`: expected resolved home bar state.
    ExpectHomeBar(primer_plan::ResolvedHomeBar),
    /// `size 390x844`: from now on each page presented on the device the
    /// steps act on, or on every device before any `on` line, is given
    /// this width and height, in points, with no insets.
    Size { width: u32, height: u32 },
    /// `prefer prefers-color-scheme dark` or `light`: from now on the
    /// scheme is dark, or light, there.
    Scheme { dark: bool },
    /// `prefer prefers-reduced-motion reduce` or `no-preference`: from now
    /// on the person's device asks for less motion, or not, there.
    Motion { reduce: bool },
    /// `text-size 23`: from now on the body text size is this many points
    /// there.
    TextSize(f64),
}

/// The place in a row a `given` gives: one key of a map, by its field in
/// the map's record (the text order of the enum's values), when the row
/// is a map (none for a row that is a
/// shape), and each field below it, by its position in its shape,
/// outermost first.
#[derive(Debug, Clone, PartialEq)]
pub struct GivenKey {
    pub key: Option<usize>,
    pub fields: Vec<usize>,
}

/// A parameter `expect called` compares: a parameter of the send by
/// position, and the value it is compared with.
#[derive(Debug, Clone, PartialEq)]
pub struct CalledField {
    pub parameter: usize,
    /// The fields within the parameter's value it compares, by name,
    /// `product.id`: none to compare the whole value.
    pub path: Vec<String>,
    pub value: Compared,
}

/// What a parameter of a call is compared with.
#[derive(Debug, Clone, PartialEq)]
pub enum Compared {
    /// A value written out, of the parameter's type or the field's.
    Written(Expr),
    /// One key of what a host answers, read when the step runs.
    Answer(HostKey),
    /// A value written out within a parameter with no type, or as the
    /// whole of one: as written ([`AsWritten`]), since its type is the one
    /// each call states, and taken as the type of what a send carried there
    /// when the step runs, as a written answer is taken as the asking
    /// read's. `shape`, for a whole parameter compared with a shape written
    /// out, `props=Bought(plan="annual")`: the shape, which only a send
    /// whose call stated it holds.
    Stated { value: AsWritten, shape: Option<ShapeId> },
}

/// One key of what a host answers: a resource, read whole or through the
/// root's `derive` that is exactly that read, then one key of the map it
/// holds and any fields below it. `call` is the resource read, as the
/// program's row of it is found; `base` the read before the
/// key as written (`prices`), `at` the key and the fields by position,
/// and `key_name` and `field_names` their names, for a message.
#[derive(Debug, Clone, PartialEq)]
pub struct HostKey {
    pub call: Expr,
    pub base: String,
    pub at: GivenKey,
    pub key_name: String,
    /// Each field's name below the key, by the same position as `at.fields`.
    pub field_names: Vec<String>,
    /// The type the read reaches.
    pub ty: Ty,
}

/// A field `expect sent` compares: a parameter of the send by position,
/// and the value written out ([`Compared::Written`], or
/// [`Compared::Stated`] within a parameter with no type).
#[derive(Debug, Clone, PartialEq)]
pub struct SentField {
    pub parameter: usize,
    /// The fields within the parameter's value it compares, by name,
    /// `props.plan`: none to compare the whole value.
    pub path: Vec<String>,
    pub value: Compared,
}

/// What a `type` step types into an `input`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    /// The text that replaces what was in it.
    Text(String),
    /// Return, which runs its `submit=` action.
    Enter,
}

/// One literal row key for targeting a keyed `for` loop row in a test step.
///
/// Uses canonical IEEE-754 bits for numbers so `RowKeyLiteral`, `WithinKey`,
/// `Within`, `ElementOn`, and `Element` all derive `Eq`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RowKeyLiteral {
    /// A `string` or `enum` row key (both held as `Value::Text` at runtime).
    Text(String),
    /// Canonical finite `f64` bits (`-0.0` normalized to `+0.0`).
    Number(u64),
    Bool(bool),
    /// Whole milliseconds (matching `primer_plan::Value::Duration`).
    Duration(i64),
}

impl RowKeyLiteral {
    /// Constructs a canonical finite number row key (`-0.0` normalized to `+0.0`).
    pub fn number(value: f64) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        let normalized = if value == 0.0 { 0.0 } else { value };
        Some(Self::Number(normalized.to_bits()))
    }

    /// Converts a duration literal (`negative` for `-5s`) into whole milliseconds.
    pub fn from_duration(duration: &Duration, negative: bool) -> Self {
        let unit: i64 = match duration.unit {
            crate::syntax::Unit::Milliseconds => 1,
            crate::syntax::Unit::Seconds => 1_000,
            crate::syntax::Unit::Minutes => 60_000,
            crate::syntax::Unit::Hours => 3_600_000,
            crate::syntax::Unit::Days => 86_400_000,
        };
        let ms = i64::from(duration.count).saturating_mul(unit);
        Self::Duration(if negative { ms.saturating_neg() } else { ms })
    }

    /// Converts to the runtime `primer_plan::Value` matching `nux_machine::Key::Row`.
    pub fn to_value(&self) -> primer_plan::Value {
        match self {
            Self::Text(text) => primer_plan::Value::text(text.as_str()),
            Self::Number(bits) => primer_plan::Value::number(f64::from_bits(*bits))
                .unwrap_or(primer_plan::Value::Number(primer_plan::Number::ZERO)),
            Self::Bool(b) => primer_plan::Value::Bool(*b),
            Self::Duration(ms) => primer_plan::Value::Duration(*ms),
        }
    }

    /// Formats this key literal as canonical Primer test syntax (for `key=...`).
    pub fn format_primer(&self) -> String {
        match self {
            Self::Text(text) => words::quoted(text)
                .unwrap_or_else(|| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))),
            Self::Number(bits) => {
                let n = f64::from_bits(*bits);
                if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
                    format!("{}", n as i64)
                } else {
                    format!("{n}")
                }
            }
            Self::Bool(b) => if *b { words::TRUE } else { words::FALSE }.to_owned(),
            Self::Duration(ms) => {
                let ms = *ms;
                if ms == 0 {
                    "0ms".to_owned()
                } else if ms % 86_400_000 == 0 {
                    format!("{}d", ms / 86_400_000)
                } else if ms % 3_600_000 == 0 {
                    format!("{}h", ms / 3_600_000)
                } else if ms % 60_000 == 0 {
                    format!("{}m", ms / 60_000)
                } else if ms % 1_000 == 0 {
                    format!("{}s", ms / 1_000)
                } else {
                    format!("{ms}ms")
                }
            }
        }
    }
}

/// One descent step from a presented screen component down to a targeted element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckedStep {
    /// Descend through a `ViewNode::Use` into the used component's own `view`.
    UseComponent { span: Span },
    /// Descend through a `ViewNode::Use` into its passed slot children (`used.children`).
    /// `receiver_keys` holds `((file, for_span), row_key)` pairs (outermost first) for
    /// any `for` loops inside the receiver component enclosing the matched
    /// `children` placement, and `receiver_uses` holds `(file, span)` pairs of
    /// `id`-bearing forwarding `Use` sites inside the receiver along that placement.
    UseSlot {
        span: Span,
        /// `None` for the unnamed default `slot`, or `Some(name)` for `slot <name>`.
        slot: Option<String>,
        receiver_keys: Vec<((FileId, Span), RowKeyLiteral)>,
        receiver_uses: Vec<(FileId, Span)>,
    },
    /// Descend through a `ViewNode::For` loop into one keyed row (`key=...`).
    /// When `into_slot` is true, descends into `row.row.children` (or named
    /// `slot`) via the row's slot fill rather than into `row.row.component`'s
    /// own `view`, with `receiver_keys` / `receiver_uses` identifying the
    /// matched `children` placement inside `row.row.component`.
    ForRow {
        span: Span,
        key: RowKeyLiteral,
        into_slot: bool,
        /// When `into_slot` is true: `None` for default `slot`, or `Some(name)` for `slot <name>`.
        slot: Option<String>,
        receiver_keys: Vec<((FileId, Span), RowKeyLiteral)>,
        receiver_uses: Vec<(FileId, Span)>,
    },
}

/// An element a step of a test names by its `id`: on each component a
/// route of the root presents whose view (or nested component / keyed `for`
/// row) has the `id`, where it is. Which one is read is the component on
/// top when the step runs.
#[derive(Debug, Clone, PartialEq)]
pub struct TestElement {
    pub id: Text,
    /// Ancestor scope IDs written with `in "<scope>"`, outermost first.
    pub scopes: Vec<String>,
    /// Row key literals written with `key=<lit>[, <lit>...]`, outermost first.
    pub keys: Vec<RowKeyLiteral>,
    pub on: Vec<ElementOn>,
}

/// An element of one presented component's view (or inside a nested component
/// or keyed `for` row): the presented component, each descent step (`steps`),
/// the checked component holding the element (`view`, or enclosing component
/// for an inline `for` prior to lowering), the element span, its tag, every
/// enclosing `if`/`match` guard paired with `(step_depth, guard_component)`,
/// and the `text` lines its text is read from.
#[derive(Debug, Clone, PartialEq)]
pub struct ElementOn {
    pub component: ComponentId,
    pub steps: Vec<CheckedStep>,
    pub view: ComponentId,
    pub element: Span,
    pub tag: Name,
    /// `(step_depth, guard_component, Under)` where `step_depth` is in
    /// `0..=steps.len()` (0 on the presented screen component, `k+1` inside the
    /// component entered by `steps[k]`).
    pub under: Vec<(usize, ComponentId, Under)>,
    pub lines: Vec<TextLine>,
    /// When it is an `input`: the most UTF-16 code units it takes, and whether
    /// it has a `submit=`.
    pub input: Option<(u32, bool)>,
    /// Whether the element declares `swiperight=`.
    pub has_swiperight: bool,
    /// Whether the element declares `swipeleft=`.
    pub has_swipeleft: bool,
    /// Whether the element declares `swipeup=`.
    pub has_swipeup: bool,
    /// Whether the element declares `swipedown=`.
    pub has_swipedown: bool,
    /// Whether the element declares `-primer-drag-timeline=`.
    pub has_drag_timeline: bool,
    /// Whether the element handles pointer drags natively without
    /// `-primer-drag-timeline=` (`scene3d`, `canvas`, or `model3d` with `orbit`
    /// enabled or dynamically bound).
    pub pointer_draggable: bool,
    /// On a `scroll`, its scroll axis and snap mode.
    pub scroll_axis: super::ScrollAxis,
    pub scroll_snap: super::ScrollSnap,
    /// Whether this element is a built-in focusable control (`input`, `button`, `toggle`, `slider`, `select`).
    pub focusable: bool,
}

/// One side of a view's `if`, or one case of a view's `match`, an element
/// sits on: the `if` or `match` (where it is written, which names its
/// region), the arm of that region the side or case is (0 an `if`'s own
/// side and 1 its `else`; a case's position among the cases; a side's
/// position among the sides of an `if` with `else if` lines, its `else`
/// last), the condition or the value matched as written, and, for a
/// case, its pattern as written. For a side of an `if` with `else if`
/// lines, `chain` holds each of its conditions in order, as written, with
/// the line it is on, and `condition` is the side's own, empty for the
/// `else`; for any other side it is empty.
#[derive(Debug, Clone, PartialEq)]
pub struct Under {
    pub span: Span,
    pub arm: u32,
    pub condition: String,
    pub case: Option<String>,
    pub chain: Vec<(String, u32)>,
}

/// A line whose text is part of an element's: the element that shows it,
/// its words when they are written out (otherwise they are read as the
/// view runs), and each view `if` between the element read and it.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    pub element: Span,
    pub words: Option<String>,
    pub under: Vec<Under>,
    /// The key its words are read under as the view runs: an element's
    /// content ([`crate::words::CONTENT_KEY`]), or an `input`'s value
    /// ([`primer_plan::property::words::VALUE`]).
    pub key: &'static str,
    /// For a run, the line its paragraph is written on: the runs of one
    /// paragraph are read as one line, their words joined with nothing
    /// between them, as the paragraph draws them.
    pub paragraph: Option<u32>,
}

/// What `expect state` reads: a state or a derive of the root, then each
/// field and key it is read by, as written, and the type of what it
/// reaches. A value that may be `none` on the way is read through: the
/// step fails where it is `none`.
#[derive(Debug, Clone, PartialEq)]
pub struct HeldRead {
    pub held: Held,
    /// The name of the state or the derive, as written.
    pub name: String,
    pub path: Vec<HeldPart>,
    pub ty: Ty,
}

/// A state, a derive, a mutation or a resource that asks a source, of the
/// root, by its position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    State(usize),
    Derive(usize),
    Mutation(usize),
    Read(usize),
}

/// What `expect state` asks of a resource that asks a source: that the
/// arguments it has now have no answer yet, or a refresh is owed
/// (`pending`), that the ask for them failed (`failed`), or that its latest
/// answer is for them (`current`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadIs {
    Pending,
    Failed,
    Current,
}

/// One part of what `expect state` reads, below the state or the derive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldPart {
    /// `.label`: a field of a shape, by its position, and its name.
    Field { index: usize, name: String },
    /// `["annual"]`: the value of a map keyed by an enum at one of the
    /// enum's values, by its field in the map's record (the text order of
    /// the enum's values), and its name.
    Key { index: usize, name: String },
    /// `[0]`: an item of a list, from 0.
    Item(u32),
}
