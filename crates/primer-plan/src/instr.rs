//! The instruction list, and code bodies as ranges of the code pool.

use crate::ids::{
    DataId, DeriveId, ExternId, FactId, FieldId, MutationId, ObjectId, ReadId, ResourceId, RouteId, SlotId, StackRouteId, StrId,
    TypeId,
};
use crate::known::FactRef;

/// A code body: `len` instructions of the code pool from `start`, with
/// `locals` local values. Jump targets and offsets in diagnostics count from
/// `start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Code {
    pub start: u32,
    pub len: u32,
    pub locals: u16,
}

/// One instruction of the stack machine.
///
/// Binary operators pop the right operand, then the left. `and` and `or` are
/// compiled as jumps and have no instruction. Jumps go forward only, to an
/// offset in the same body counted from the body's start.
///
/// The requests are their own group after `StoreSlot`, each popping its
/// arguments and pushing nothing. They are allowed only in an action's body,
/// outside any region: presenting and leaving routes, ending the record,
/// telling a send, sending into a mutation and clearing one, and asking a
/// read again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Instr {
    // Values.
    /// Push a number. The loader refuses one that is not finite.
    Number(f64),
    Bool(bool),
    /// Push a text from the string pool.
    Text(StrId),
    /// Push the empty optional.
    None,
    /// Push a duration in milliseconds.
    Duration(i64),
    /// Push a moment in milliseconds since the epoch.
    Moment(i64),
    /// Push a constant from the data pool.
    Const(DataId),
    /// Pop a value, push it as a present optional.
    Some,
    /// Pop this many values, push them as a record (first pushed is field 0).
    Record(u16),
    /// Pop this many values, push them as a list (first pushed is item 0).
    List(u16),

    // Reading.
    Slot(SlotId),
    Derive(DeriveId),
    /// Push a mutation's value as an optional: `none` before an answer, the
    /// answer's record after one. A read of state.
    Mutation(MutationId),
    /// Push whether a send into the mutation is out or waits its turn. A
    /// read of state.
    MutationPending(MutationId),
    /// Push whether the mutation's latest send failed with no answer. A read
    /// of state.
    MutationFailed(MutationId),
    /// Push the mutation's failure as an optional of `ty`, the plan's
    /// `Failure` shape: `none` until a send fails. A read of state.
    MutationFailure { mutation: MutationId, ty: TypeId },
    /// Push a read's latest answer as an optional: `none` before one
    /// lands. A read of state.
    ReadValue(ReadId),
    /// Push whether the read is pending: its `when` holds, and its
    /// arguments now have no answer or failure, or a refresh is owed or
    /// out. Worked out from its facts and its arguments as the pass has
    /// them, so it reads only a read worked out before it. A read of state.
    ReadPending(ReadId),
    /// Push whether the read failed: its `when` holds, the latest failure
    /// is for its arguments now with no answer for them since, and no
    /// refresh is owed. A read of state, worked out as `ReadPending` is.
    ReadFailed(ReadId),
    /// Push the read's failure as an optional of `ty`, the plan's `Failure`
    /// shape: `none` unless the read failed (`ReadFailed`). A read of
    /// state.
    ReadFailure { read: ReadId, ty: TypeId },
    /// Push whether the read is current: its `when` holds, and its latest
    /// answer is for its arguments now with no later failure for them. A
    /// refresh leaves it so. A read of state, worked out as `ReadPending`
    /// is.
    ReadCurrent(ReadId),
    /// Push an action's parameter, by position.
    Param(u16),
    /// Push one of the component's own slots, by its position among them.
    /// Only code of a component reads one.
    Own(u16),
    /// Push one of the component's value props, by its position among its
    /// props. Only code of a component reads one.
    Prop(u16),
    Local(u16),
    /// Pop a value into a local.
    SetLocal(u16),
    /// Pop a record, push its field at this position.
    Field(u16),
    /// Pop an index and a list, push the item as an optional: `none` when the
    /// index is not a whole number inside the list.
    Item,

    // Rules.
    /// Pop a record of this shape, push whether it passes its fields' rules,
    /// reading inward ([`crate::rules::passes`]). The loader refuses a type
    /// that is not a shape, or one with no rule on any field it reads
    /// inward.
    Valid(TypeId),
    /// Pop this field's value, push the word of the first of its rules it
    /// breaks as an optional text, `none` when it breaks none
    /// ([`crate::rules::broken`], [`crate::rules::Broken::word`]). The
    /// loader refuses a field with no rule.
    Problem(FieldId),

    // Arithmetic and tests.
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Negate,
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Not,
    /// Text with text. A number is made text first, by the built-in
    /// [`Builtin::NumberText`].
    Concat,

    // Control.
    Jump(u32),
    /// Pop a boolean, jump when it is false.
    JumpIfFalse(u32),
    /// Pop an optional. Jump when it is `none`; otherwise push what it holds.
    JumpIfNone(u32),
    /// Pop an optional, push what it holds. Trips on `none`.
    Unwrap,
    /// Pop the body's value and end it.
    Return,

    // Lists.
    /// Pop a list. Run the next `len` instructions once per item, with the
    /// item in local `item`; that region ends in [`Instr::EndRegion`]. Push
    /// the list of the region's values.
    Map { item: u16, len: u32 },
    /// As `Map`, keeping the items whose region gives `true`.
    Filter { item: u16, len: u32 },
    /// Pop the region's value and end one pass of it.
    EndRegion,

    // Calling.
    /// Call a built-in function by its number ([`Builtin`]).
    Call(u16),

    // The router.
    /// One of the router's pure functions ([`RouterOp`]). Only a plan with a
    /// router holds one.
    Router(RouterOp),

    // Changing.
    /// Pop a value and hold it for this slot until the action ends.
    StoreSlot(SlotId),
    /// Pop a value and hold it for this own slot of the component until its
    /// action ends. Only a component action stores one.
    StoreOwn(u16),

    // Requests.
    /// Ask to present a route; with `replace`, in place of the top one.
    Go { route: RouteId, replace: bool },
    /// Ask to leave the top route.
    Back,
    /// Pop an optional text, the reason, and ask to close whatever is
    /// presented.
    Dismiss,
    /// Ask to end the record.
    Exit,
    /// Pop a record, the answer, and ask to end the record with it. Only a
    /// server program's actions answer, past an entry that has an answer
    /// type; the answer must fit that type.
    Answer,
    /// Pop a record, the arguments, and tell `ext`, a declaration with no
    /// answer type: the send is written to the record and delivered at the
    /// next report.
    Send(ExternId),
    /// Pop a record, the arguments, and ask to send them to `ext`, whose
    /// answer lands in `mutation`. `ext`'s answer type is the mutation's
    /// type.
    SendInto { ext: ExternId, mutation: MutationId },
    /// Ask to assign `none` to the mutation: its value and failure are
    /// cleared and any answer on its way is dropped. Its calls are still
    /// performed.
    ClearMutation(MutationId),
    /// Ask the read again: the machine asks it with the arguments it has
    /// once the action has landed, if its `when` holds.
    Refresh(ReadId),
    /// Pop a record, the arguments, and ask to call this action prop of the
    /// component, by its position among its props: the root action its route
    /// gave runs. Only a component action asks, and at most once.
    CallProp(u16),
    /// Ask to fire a trigger, by its name, on an object of the component:
    /// a write in the step's `scene` batch, after the properties. Only a
    /// component action asks.
    Fire { object: ObjectId, trigger: StrId },
    /// Trigger an imperative client haptic preset.
    ///
    /// Pops `intensity: number` (when `has_intensity` is `true`, otherwise
    /// defaults to `1.0`) then `preset: text` from the stack.
    Haptic { has_intensity: bool },

    // What is known, and time. None may be read by a starting value.
    /// Push the event's `now`: a moment that grows with time.
    Now,
    /// Push the core fact `app.open`.
    AppOpen,
    /// Push the core fact `clear`.
    Clear,
    /// Push a resource's value as an optional: what it holds when ready,
    /// `none` while loading or failed.
    Resource(ResourceId),
    /// Push a resource's state as its word, a value of the enum type `ty`,
    /// whose words are exactly `loading`, `ready` and `failed`
    /// ([`crate::RESOURCE_STATES`]).
    ResourceState { resource: ResourceId, ty: TypeId },
    /// Push a host fact's value.
    Fact(FactId),
    /// Pop a moment, push `now` less it: a duration that grows with time.
    Since,
    /// Push how long ago the fact last became true, as an optional duration
    /// that grows with time: `none` if it never has.
    SinceFact(FactRef),

    // The environment.
    /// Push one field of the environment the client delivered: what it
    /// tells the Experience about where it is shown. Only a binding reads
    /// one, so only a client runs it; the loader refuses it in every other
    /// body.
    Env(EnvField),
}

/// One field of the environment, each its own read: a change to one works
/// out again only what reads that one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EnvField {
    /// Whether the scheme is dark: a boolean.
    Dark,
    /// The body text size, in points: one `rem`.
    TextSize,
    /// The safe area insets, in points.
    InsetTop,
    InsetRight,
    InsetBottom,
    InsetLeft,
    /// The size available, in points.
    Width,
    Height,
    /// One of the phone's text styles' size, in points, at the person's
    /// text setting: what `font=title1` sizes a text by.
    StyleSize(TextStyle),
    /// One of the phone's text styles' weight, from 1 to 1000: what
    /// `font=title1` weights a text by.
    StyleWeight(TextStyle),
    /// Whether this host places the platform's own controls over the
    /// boxes the compiler marks for them (an `input`'s island): a boolean.
    /// Only the bindings the compiler writes to hide the engine's copy of
    /// such a control read it; no word of the language does.
    PlatformControls,
    /// The person's locale tag (for example `"en-US"`): text.
    Locale,
    /// The client platform (`"ios"`, `"android"`, or `"web"`): text.
    Platform,
    /// The live height of the visible soft keyboard from the screen's bottom
    /// edge, in points (`0` when dismissed).
    KeyboardInsetHeight,
    /// `max(safe-area-inset-bottom, keyboard-inset-height)`, in points.
    BottomInset,
}

/// How many fields come before the text styles' in [`EnvField::ALL`].
const PLAIN_FIELDS: usize = 8;

impl EnvField {
    /// Every field, in order: the plain fields, then each text style's
    /// size, then each one's weight, the styles in [`TextStyle::ALL`]'s
    /// order, then whether the host places the platform's controls, then
    /// the locale and platform strings, then the keyboard insets.
    pub const ALL: [EnvField; 35] = [
        EnvField::Dark,
        EnvField::TextSize,
        EnvField::InsetTop,
        EnvField::InsetRight,
        EnvField::InsetBottom,
        EnvField::InsetLeft,
        EnvField::Width,
        EnvField::Height,
        EnvField::StyleSize(TextStyle::LargeTitle),
        EnvField::StyleSize(TextStyle::Title1),
        EnvField::StyleSize(TextStyle::Title2),
        EnvField::StyleSize(TextStyle::Title3),
        EnvField::StyleSize(TextStyle::Headline),
        EnvField::StyleSize(TextStyle::Body),
        EnvField::StyleSize(TextStyle::Callout),
        EnvField::StyleSize(TextStyle::Subheadline),
        EnvField::StyleSize(TextStyle::Footnote),
        EnvField::StyleSize(TextStyle::Caption1),
        EnvField::StyleSize(TextStyle::Caption2),
        EnvField::StyleWeight(TextStyle::LargeTitle),
        EnvField::StyleWeight(TextStyle::Title1),
        EnvField::StyleWeight(TextStyle::Title2),
        EnvField::StyleWeight(TextStyle::Title3),
        EnvField::StyleWeight(TextStyle::Headline),
        EnvField::StyleWeight(TextStyle::Body),
        EnvField::StyleWeight(TextStyle::Callout),
        EnvField::StyleWeight(TextStyle::Subheadline),
        EnvField::StyleWeight(TextStyle::Footnote),
        EnvField::StyleWeight(TextStyle::Caption1),
        EnvField::StyleWeight(TextStyle::Caption2),
        EnvField::PlatformControls,
        EnvField::Locale,
        EnvField::Platform,
        EnvField::KeyboardInsetHeight,
        EnvField::BottomInset,
    ];

    /// The field's position in [`EnvField::ALL`].
    pub fn index(self) -> usize {
        let styles = TextStyle::ALL.len();
        let after_styles = PLAIN_FIELDS.saturating_add(styles).saturating_add(styles);
        match self {
            EnvField::Dark => 0,
            EnvField::TextSize => 1,
            EnvField::InsetTop => 2,
            EnvField::InsetRight => 3,
            EnvField::InsetBottom => 4,
            EnvField::InsetLeft => 5,
            EnvField::Width => 6,
            EnvField::Height => 7,
            EnvField::StyleSize(style) => PLAIN_FIELDS.saturating_add(style.index()),
            EnvField::StyleWeight(style) => PLAIN_FIELDS.saturating_add(styles).saturating_add(style.index()),
            EnvField::PlatformControls => after_styles,
            EnvField::Locale => after_styles.saturating_add(1),
            EnvField::Platform => after_styles.saturating_add(2),
            EnvField::KeyboardInsetHeight => after_styles.saturating_add(3),
            EnvField::BottomInset => after_styles.saturating_add(4),
        }
    }

    /// Whether the field is a boolean: the scheme, and whether the host
    /// places the platform's controls.
    pub fn is_boolean(self) -> bool {
        matches!(self, EnvField::Dark | EnvField::PlatformControls)
    }

    /// Whether the field is text: the locale tag or the platform name.
    pub fn is_text(self) -> bool {
        matches!(self, EnvField::Locale | EnvField::Platform)
    }
}

/// The field's name in a plan's text: `text-size`, and for a text style
/// its name and the part, `title1-size` and `title1-weight`.
impl core::fmt::Display for EnvField {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let plain = match self {
            EnvField::Dark => "dark",
            EnvField::TextSize => "text-size",
            EnvField::InsetTop => "inset-top",
            EnvField::InsetRight => "inset-right",
            EnvField::InsetBottom => "inset-bottom",
            EnvField::InsetLeft => "inset-left",
            EnvField::Width => "width",
            EnvField::Height => "height",
            EnvField::PlatformControls => "platform-controls",
            EnvField::Locale => "locale",
            EnvField::Platform => "platform",
            EnvField::KeyboardInsetHeight => "keyboard-inset-height",
            EnvField::BottomInset => "bottom-inset",
            EnvField::StyleSize(style) => return write!(f, "{}-size", style.name()),
            EnvField::StyleWeight(style) => return write!(f, "{}-weight", style.name()),
        };
        f.write_str(plain)
    }
}

/// One of the phone's eleven text styles: a size and a weight the phone
/// gives for each, at the person's text setting, which `font=title1` and
/// `font-size=title1` read from the environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TextStyle {
    LargeTitle,
    Title1,
    Title2,
    Title3,
    Headline,
    Body,
    Callout,
    Subheadline,
    Footnote,
    Caption1,
    Caption2,
}

impl TextStyle {
    /// Every style, largest first, as the phone lists them.
    pub const ALL: [TextStyle; 11] = [
        TextStyle::LargeTitle,
        TextStyle::Title1,
        TextStyle::Title2,
        TextStyle::Title3,
        TextStyle::Headline,
        TextStyle::Body,
        TextStyle::Callout,
        TextStyle::Subheadline,
        TextStyle::Footnote,
        TextStyle::Caption1,
        TextStyle::Caption2,
    ];

    /// Each style's name as an author writes it, in [`TextStyle::ALL`]'s
    /// order: the one list of them.
    pub const NAMES: [&'static str; 11] =
        ["large-title", "title1", "title2", "title3", "headline", "body", "callout", "subheadline", "footnote", "caption1", "caption2"];

    /// Each style's size in points before a client says otherwise: an
    /// iPhone's at the default text setting, in [`TextStyle::ALL`]'s order.
    const DEFAULT_SIZES: [f64; 11] = [34.0, 28.0, 22.0, 20.0, 17.0, 17.0, 16.0, 15.0, 13.0, 12.0, 11.0];

    /// The style's position in [`TextStyle::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// The style at `index` of [`TextStyle::ALL`].
    pub fn at(index: usize) -> Option<TextStyle> {
        TextStyle::ALL.get(index).copied()
    }

    /// The style an author writes as `name`.
    pub fn named(name: &str) -> Option<TextStyle> {
        TextStyle::NAMES.iter().position(|known| *known == name).and_then(TextStyle::at)
    }

    /// Its name as an author writes it: `title1`.
    pub fn name(self) -> &'static str {
        TextStyle::NAMES.get(self.index()).copied().unwrap_or_default()
    }

    /// Its size in points before a client says otherwise: an iPhone's at
    /// the default text setting.
    pub fn default_size(self) -> f64 {
        TextStyle::DEFAULT_SIZES.get(self.index()).copied().unwrap_or(0.0)
    }

    /// Its weight before a client says otherwise: an iPhone's, regular
    /// but for `headline`, which is semibold.
    pub fn default_weight(self) -> f64 {
        match self {
            TextStyle::Headline => 600.0,
            _ => 400.0,
        }
    }
}

impl Instr {
    /// How many values the instruction pops and pushes when it falls through
    /// to the next instruction. For `JumpIfNone` that is the present case;
    /// when it jumps it pushes nothing. `Map` and `Filter` count only the list
    /// popped and the list pushed; their region is counted on its own. `None`
    /// for a call to a function that does not exist.
    pub fn stack_effect(self) -> Option<(u32, u32)> {
        Some(match self {
            Instr::Number(_)
            | Instr::Bool(_)
            | Instr::Text(_)
            | Instr::None
            | Instr::Duration(_)
            | Instr::Moment(_)
            | Instr::Const(_)
            | Instr::Slot(_)
            | Instr::Derive(_)
            | Instr::Mutation(_)
            | Instr::MutationPending(_)
            | Instr::MutationFailed(_)
            | Instr::MutationFailure { .. }
            | Instr::ReadValue(_)
            | Instr::ReadPending(_)
            | Instr::ReadFailed(_)
            | Instr::ReadFailure { .. }
            | Instr::ReadCurrent(_)
            | Instr::Param(_)
            | Instr::Own(_)
            | Instr::Prop(_)
            | Instr::Local(_)
            | Instr::Now
            | Instr::AppOpen
            | Instr::Clear
            | Instr::Resource(_)
            | Instr::ResourceState { .. }
            | Instr::Fact(_)
            | Instr::SinceFact(_)
            | Instr::Env(_) => (0, 1),
            Instr::Record(count) | Instr::List(count) => (u32::from(count), 1),
            Instr::Some
            | Instr::Field(_)
            | Instr::Valid(_)
            | Instr::Problem(_)
            | Instr::Negate
            | Instr::Not
            | Instr::Unwrap
            | Instr::Since
            | Instr::JumpIfNone(_)
            | Instr::Router(
                RouterOp::Back
                | RouterOp::Empty
                | RouterOp::Top
                | RouterOp::Depth
                | RouterOp::EntryId
                | RouterOp::EntryRoute
                | RouterOp::EntryParam(_)
                | RouterOp::EntryPresented
                | RouterOp::Query(_),
            )
            | Instr::Map { .. }
            | Instr::Filter { .. } => (1, 1),
            Instr::Item
            | Instr::Add
            | Instr::Subtract
            | Instr::Multiply
            | Instr::Divide
            | Instr::Remainder
            | Instr::Equal
            | Instr::NotEqual
            | Instr::Less
            | Instr::LessOrEqual
            | Instr::Greater
            | Instr::GreaterOrEqual
            | Instr::Concat
            | Instr::Router(RouterOp::Push | RouterOp::Replace | RouterOp::Go | RouterOp::Open) => (2, 1),
            Instr::Router(RouterOp::New) => (0, 1),
            Instr::Router(RouterOp::Path { count, .. }) => (u32::from(count), 1),
            Instr::SetLocal(_)
            | Instr::JumpIfFalse(_)
            | Instr::Return
            | Instr::EndRegion
            | Instr::StoreSlot(_)
            | Instr::StoreOwn(_)
            | Instr::Dismiss
            | Instr::Send(_)
            | Instr::SendInto { .. }
            | Instr::Answer
            | Instr::CallProp(_) => (1, 0),
            Instr::Jump(_)
            | Instr::Go { .. }
            | Instr::Back
            | Instr::Exit
            | Instr::Fire { .. }
            | Instr::ClearMutation(_)
            | Instr::Refresh(_) => (0, 0),
            Instr::Haptic { has_intensity } => (if has_intensity { 2 } else { 1 }, 0),
            Instr::Call(number) => (Builtin::from_number(number)?.arity(), 1),
        })
    }

    /// Whether this reads `now` or what is known, which a starting value may
    /// not.
    pub fn reads_known(self) -> bool {
        matches!(
            self,
            Instr::Now
                | Instr::AppOpen
                | Instr::Clear
                | Instr::Resource(_)
                | Instr::ResourceState { .. }
                | Instr::Fact(_)
                | Instr::Since
                | Instr::SinceFact(_)
        )
    }

    /// Whether this is a request, allowed only in an action's body outside
    /// any region.
    pub fn is_request(self) -> bool {
        matches!(
            self,
            Instr::Go { .. }
                | Instr::Back
                | Instr::Dismiss
                | Instr::Exit
                | Instr::Answer
                | Instr::Send(_)
                | Instr::SendInto { .. }
                | Instr::ClearMutation(_)
                | Instr::Refresh(_)
                | Instr::CallProp(_)
                | Instr::Fire { .. }
                | Instr::Haptic { .. }
        )
    }
}

/// The router's functions. Each is pure: it takes values and gives one,
/// and the stack changes only when an action stores the router it gives in
/// the router's slot. A router value, a place and an entry may be given
/// only to these: the loader refuses code that compares one, joins one
/// into text, puts one in a list or a record, keeps one in a local, or
/// stores one anywhere but the router's slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouterOp {
    /// Push the empty stack. Only the router slot's starting value holds
    /// it, so no id is used twice on the stack within a record.
    New,
    /// Pop `count` texts, the route's parameter values in path order, and
    /// push the place they make. `count` is the route's parameter count.
    Path { route: StackRouteId, count: u16 },
    /// Pop a place, then a router; push the router with a new entry for
    /// that place on top, with a new id.
    Push,
    /// Pop a router; push it without its top entry. An empty stack is
    /// unchanged.
    Back,
    /// Pop a router; push it with no entries and the same next id, so no
    /// id is used twice on the stack.
    Empty,
    /// Pop a place, then a router; push the router with its top entry
    /// replaced by a new one for that place, with a new id. On an empty
    /// stack, as `Push`.
    Replace,
    /// Pop a place, then a router. If the top entry is that place (same
    /// route, same parameter values), push the router unchanged; else if an
    /// entry below is, push it without the entries over the nearest such
    /// one; else as `Push`.
    Go,
    /// Pop a place, then a router; push the router with its stack replaced
    /// by the place's chain: the rows its row is nested under, outermost
    /// first, then its own, each parent's parameter values taken from its
    /// child's at the positions the child's row names (its `fills`). Entries at the bottom of the stack that are the
    /// chain's first places (same route, same parameter values, at the same
    /// position) keep their ids; from the first that differs, every place
    /// of the chain is a new entry with a new id.
    Open,
    /// Pop a router; push its top entry as an optional, `none` when empty.
    Top,
    /// Pop a router; push how many entries it holds.
    Depth,
    /// Pop an entry; push its id, a number.
    EntryId,
    /// Pop an entry; push its route's name as text.
    EntryRoute,
    /// Pop an entry; push its parameter value at this position, a text.
    /// Trips when the route has no parameter there.
    EntryParam(u16),
    /// Pop an entry; push whether its presentation has settled (`bool`).
    EntryPresented,
    /// Pop an entry; push the first value of the query the entry keeps
    /// under this name, a string of the pool: percent-decoded, a `+` read as
    /// a space, and any bytes that are not UTF-8 after decoding each read
    /// as a replacement character. Empty text when the query names no such
    /// value, or is empty.
    Query(StrId),
}

impl RouterOp {
    /// The name in a plan's text.
    pub fn name(self) -> &'static str {
        match self {
            RouterOp::New => "router_new",
            RouterOp::Path { .. } => "path",
            RouterOp::Push => "router_push",
            RouterOp::Back => "router_back",
            RouterOp::Empty => "router_empty",
            RouterOp::Replace => "router_replace",
            RouterOp::Go => "router_go",
            RouterOp::Open => "router_open",
            RouterOp::Top => "router_top",
            RouterOp::Depth => "router_depth",
            RouterOp::EntryId => "entry_id",
            RouterOp::EntryRoute => "entry_route",
            RouterOp::EntryParam(_) => "entry_param",
            RouterOp::EntryPresented => "entry_presented",
            RouterOp::Query(_) => "router_query",
        }
    }

    /// Whether this can leave the router with an entry it did not have, so
    /// an action holding it needs a client.
    pub fn grows(self) -> bool {
        matches!(self, RouterOp::Push | RouterOp::Replace | RouterOp::Go | RouterOp::Open)
    }
}

/// The built-in functions `Call` can name. The `functions` table, with
/// library functions and where their data is, comes in a later slice; until
/// then a call names one of these by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    /// `length(list) -> number`.
    Length,
    /// `abs(number) -> number`.
    Abs,
    /// `number_text(number) -> text`: the number as text, by the one rule
    /// [`Number::text`](crate::Number::text).
    NumberText,
    /// `parse_digits(text, width) -> option<number>`: exact `width` (1..=15)
    /// ASCII digits parsed as a non-negative integer.
    ParseDigits,
    /// `parse_int(text) -> option<number>`: optional leading `-` + ASCII digits
    /// within IEEE-754 safe integer bounds (`-9007199254740991..=9007199254740991`),
    /// normalizing `"-0"` to `0`.
    ParseInt,
    /// `parse_number(text) -> option<number>`: optional leading `-` + ASCII
    /// decimal (`-?[0-9]+(\.[0-9]+)?`) parsed as finite IEEE-754 double,
    /// normalizing `"-0"` / `"-0.0"` to `0`.
    ParseNumber,
    /// `append(list, value) -> list`: returns a new list with `value` appended
    /// at the end, tripping `ValueLimit` if the result exceeds `max_value_size`
    /// or `MAX_VALUE_DEPTH`.
    Append,
}

impl Builtin {
    pub const ALL: [Builtin; 7] = [
        Builtin::Length,
        Builtin::Abs,
        Builtin::NumberText,
        Builtin::ParseDigits,
        Builtin::ParseInt,
        Builtin::ParseNumber,
        Builtin::Append,
    ];

    pub fn from_number(number: u16) -> Option<Builtin> {
        match number {
            0 => Some(Builtin::Length),
            1 => Some(Builtin::Abs),
            2 => Some(Builtin::NumberText),
            3 => Some(Builtin::ParseDigits),
            4 => Some(Builtin::ParseInt),
            5 => Some(Builtin::ParseNumber),
            6 => Some(Builtin::Append),
            _ => None,
        }
    }

    pub fn number(self) -> u16 {
        match self {
            Builtin::Length => 0,
            Builtin::Abs => 1,
            Builtin::NumberText => 2,
            Builtin::ParseDigits => 3,
            Builtin::ParseInt => 4,
            Builtin::ParseNumber => 5,
            Builtin::Append => 6,
        }
    }

    pub fn arity(self) -> u32 {
        match self {
            Builtin::Length
            | Builtin::Abs
            | Builtin::NumberText
            | Builtin::ParseInt
            | Builtin::ParseNumber => 1,
            Builtin::ParseDigits | Builtin::Append => 2,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Builtin::Length => "length",
            Builtin::Abs => "abs",
            Builtin::NumberText => "number_text",
            Builtin::ParseDigits => "parse_digits",
            Builtin::ParseInt => "parse_int",
            Builtin::ParseNumber => "parse_number",
            Builtin::Append => "append",
        }
    }
}
