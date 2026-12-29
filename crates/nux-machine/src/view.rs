//! The view: the state of the components showing right now (section 1).
//!
//! For each presented instance, in the record's stack order, the view holds
//! a tree: the presented instance, and under it, per region, which arm is
//! showing and the instances its arms hold (for a `for`, keyed rows in
//! order; for a use, its one instance), at most `MAX_VIEW_DEPTH` deep. Every instance has its
//! component's own slots, the last value of each of its props, and the last
//! value written for each of its bindings and inputs; a row also keeps its
//! item and its index as its list was last worked out ([`RowItem`]), and
//! nothing else has one. The tree is flat: the
//! instances under a presented one are a list ([`Nested`]), each naming the
//! one above it by its place in the list, always earlier, and the step from
//! it (a region and a key), so nothing about a view recurses, its drop
//! included. An instance is named to the engine, and by a `scene` event, by
//! its path: the presented instance, then those steps. The view exists only
//! on a client, is never saved and never crosses: a step on the server
//! returns it empty. What the client tells the Experience about where it
//! is shown (section 14) belongs here too, in two parts. The session's
//! [`Environment`] (light or dark, the text size, the text styles, and
//! whether the host places the platform's own controls) is one for the whole
//! view: a host seeds it in the view it hands the first step and delivers
//! each change as an `environment` event; settling keeps it, and so does a
//! record's end, a fault's included, since it is the client's, not the
//! record's: every view the machine makes from one it held is made by
//! [`View::remade`], which carries it over. Each presented instance's
//! [`Place`] (its four safe area insets, the size available to it, and
//! whether it is the presentation the platform's controls are placed over)
//! is that instance's own: it starts with no insets and no size, on top, a
//! `place` event tells one presented instance a new one, and it is kept
//! with its instance (by settling and by following the stack) and leaves
//! with it. Only a binding reads either, field by field: the session's
//! environment and the place of the presented instance it is under, so a
//! change works out again only the bindings that read a field it changed,
//! and a place told to one presented instance works out nothing under
//! another. The environment says whether the host places the platform's
//! controls at all; each place says whether its presented instance is the
//! one they are placed over, and a binding reads the two together.
//!
//! **What a host applies together.** A step's view and its `scene` effects
//! are one result: the view says what was last written to each instance's
//! part of the scene, and the effects are the writes that make the scene
//! say it. A host keeps the view a step returned and applies its `scene`
//! effects in the same frame, or keeps neither. Handing a step a view that
//! does not match what the engine shows makes the step write only what
//! changed against the view, never what the engine is missing.
//!
//! **The shape of a tree.** The instances under an instance are exactly
//! those its state says: one for each region whose showing arm instances a
//! component (a use's one arm shows once the instance is worked out), one
//! for each row a `for` counts as mounted, each with its own
//! key, and besides them only the instances of arms a hidden region hid
//! (one per arm that instances a component). Nothing else is under it: no
//! instance under an arm that shows an object, under a region or arm its
//! component does not have, or under an arm that is not showing in a region
//! that resets. A view handed in whose region shows an arm, or keeps a
//! value last written, beneath an arm that is not showing fits this shape:
//! step 11 hides that arm and forgets that value.
//!
//! **A view handed in is settled first** ([`settle`], the one place this is
//! decided), at the top of every client step. A presented instance's tree
//! is kept whole or not at all: one that does not fit (not the shape above,
//! so an instance missing or an extra or repeated one; a count or a value
//! that does not fit its component; an item on anything but a row, a row
//! without one, an item not of its `for`'s item type, or an index not below
//! its `for`'s count of rows; nested past `MAX_VIEW_DEPTH`; a `for`
//! past `MAX_ROWS`; a tree past `MAX_INSTANCES`; or a whole past
//! `MAX_VIEW_SIZE`) starts again, not yet worked out. Such an instance is worked out when it is first needed, by a
//! `scene` on it or by step 11, from its props and its slots' starting
//! values, and step 11 writes every binding and input of it and shows its
//! arms. Settling reads only lengths before it has checked them against the
//! plan's counts and limits, and measures each value before it compares or
//! keeps it, so what it allocates is bounded by `MAX_PRESENTED` and
//! `MAX_INSTANCES` whatever it is handed. Its work is charged as it goes to
//! `MAX_SETTLE_WORK`: one unit per instance and per entry of its state, each
//! value and key twice by its size (a row's item among them, its index as
//! one unit), each tree's key sort before it runs (by
//! the count and the keys' sizes, times the bits of the count, which also
//! pays for the pass over the sorted keys that checks the shape: each key
//! once and a lookup per run), and each presented instance's lookup. The
//! shape's counts are made in the checks each instance already pays for. A tree whose charge would pass it starts
//! again, and so does every tree after it, so the bound cannot be passed by
//! more than one value's measure. A view a step returned never reaches it:
//! step 11 charged at least that view's instances and entries to
//! `MAX_VIEW_STEPS`, and its values and keys fit `MAX_VIEW_SIZE`
//! (`MAX_SETTLE_WORK` is the sum). The only work proportional to a larger
//! view is dropping it, which frees what the caller allocated.
//!
//! **Step 11** ([`Bindings::work_out`]) runs on a client after everything
//! else, while the record is open, on a budget of its own
//! (`MAX_VIEW_STEPS`). For each presented instance it walks the tree top
//! down. At each instance it works out the props whose reads changed (all
//! of them for an instance new or shown again, and for a row whose list was
//! worked out again, with its new item and index, which the row keeps in
//! place of the ones it had; a row whose list was not worked out again keeps
//! its own), then each region whose
//! subject's reads changed (all of them for an instance new or shown
//! again). An instance is new when its state is fresh
//! ([`ComponentView::fresh`]): started this step, or in a step that did
//! not reach step 11, by whatever started it, so a `scene` or engine event
//! that starts the instance itself is worked out as one new would be,
//! keeping the own slots its action stored. An `if` or `match` whose arm changes emits a hide of the old arm,
//! a reset under it, and a show of the new; the old arm's instances are
//! discarded and the new arm's start from their initial values. The hidden
//! form emits a hide and a show only: the hidden arm's instances are kept
//! as they are and not worked out, and one shown again is worked out whole
//! and writes each binding and input whose value differs from the one last
//! written to it. A use has no subject and writes nothing of its own: its
//! instance is made with the instance above it and kept, followed like a
//! showing arm, for as long as that one is; it is lost only with it (an
//! `if` or `match` above discarding the arm, a row removed, a presentation
//! closed). A `for` works out its list, checks each item against its item
//! type (the subject has no type of its own, so nothing else does) and
//! works out each item's key; an item not of that type, a key
//! that is not a number, boolean, text, enum value, duration or moment, two
//! items with one key, or more than `MAX_ROWS` items is a fault. It emits a
//! remove for each row gone (its state is discarded), in the old order; a
//! mount at the end for each new row, in the new order; then a move for
//! each row not yet at its place, from the first place to the last, each
//! moving the row that belongs there from where it is: applied one at a
//! time to the old order, they give the new one. Rows that stay keep their
//! state, and the instance's state keeps the count of rows mounted. A
//! region whose object sits beneath an arm of the instance that is not
//! showing (the plan's `object_arms`) works out nothing and shows no arm:
//! it emits the hide and reset of the arm it showed, and a `for` removes
//! its rows, so an `if` or `match` beneath an arm resets with it. When the
//! arm shows again, each region beneath it is worked out whole. Then each binding and input whose reads changed, or never
//! written, is worked out and written when its value is new; one whose
//! object sits beneath an arm that is not showing is skipped and what was
//! last written to it forgotten, while the engine keeps what it shows, so
//! it is worked out and written in the step the arm shows again. Then the
//! triggers a `scene` fired on that instance. One `scene` effect per
//! presented instance holds all of it, ordered by [`Write::rank`] and top
//! down within a kind. An instance that left the stack on top of its native
//! page is told, in the step it leaves, that it is on top no longer: one
//! more `scene` effect names it, with only what reads that
//! ([`Bindings::work_out`]). What changed in the root is followed without running
//! code: the plan keeps what each derive, prop, subject, binding and input
//! reads (`Plan::derive_reads` and the others), and the step marks the slots
//! its actions stored, what a `known` brought, `now` when it moved and the
//! mutations and the reads when they changed. A trip anywhere in step 11, its budget
//! running out, a limit passed or the view passing `MAX_VIEW_SIZE` ends the
//! record in `action.check`: everything is worked out before any of it is
//! kept, so a fault leaves no half-written batch.
//!
//! **A call up through action props** ([`reach`]). What a `scene` heard
//! runs in the instance it names: its arguments, then a component action
//! over that instance's state, which may call an action prop. A route's
//! prop names a root action with fixed values, and the call ends there. An
//! arm's prop names an action of the instance above (an own action, or one
//! of its action props) and the values handed ahead: they are worked out
//! over that instance's state at the call and, in a `for`, over the item
//! and index the calling row keeps (the caller is the row; the code runs
//! over the instance above it), then the prop's arguments
//! follow, and the same turn runs there, one instance up. Every own action
//! that ran keeps its stores for its own instance; at most one root action
//! is reached, and a trip anywhere lands nothing.

use core::cmp::Ordering;
use std::collections::BTreeMap;

use primer_plan::compact_map::{CompactSet, EncodedMap, EncodedSet};

use primer_plan::limits::{
    ADMISSION_BYTES_PER_UNIT, MAX_EVENT_SIZE, MAX_PRESENTED, MAX_SCENE_WRITES, MAX_STEP_WRITES,
    MAX_VALUE_DEPTH, MAX_VIEW_SIZE, MAX_VIEW_STEPS,
};
#[cfg(test)]
use primer_plan::limits::MAX_SETTLE_WORK;
use primer_plan::{
    ActionId, ArmAt, ArmId, ArmPropFill, ArmPropId, ComponentId, Does, ElementId, ElementObjectId, EngineValue, EnvField, EventArgumentId,
    ExitAnimationId, Fill, FollowId, InputId, Measure, MotionId, Number, ObjectId, OwnSlotId, OwnSlotRow, Plan, Presentation, PresentationTiming, PropRow, PropType,
    Read, RegionId, RegionKind, RoutePropId, RowId, Shows, StackPropId, StrId, Tables, TextStyle, TimingCurve, TimingHalf, TypeId, TypeKind, Value, When,
};

use crate::effect::{CommandValue, Effect, ObjectRef, Write};
use crate::made;
use crate::eval::{Budget, Env, Failed, OwnStores, Reads, RunResult, TripKind, evaluate, evaluate_body, evaluate_body_and_spend, evaluate_own};
use crate::event::{Heard, Instance, Key, Moment, Step};
use crate::fault::{Body, Fault};
use crate::record::{OnStack, Record, RecordId, Shown};
use crate::router;
use crate::state::end_of;
use crate::transaction::admit;

/// The state of the components showing right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// One per presented instance, in the record's stack order.
    pub instances: Vec<InstanceView>,
    /// The presented instances that left the stack in its latest change,
    /// in the order they were presented: read as the use a `carried`
    /// event's instance came from, when its page left in the step that
    /// carries it, and by step 11 once, in the step each leaves, to take
    /// the platform's controls off one that was on top
    /// ([`Bindings::work_out`]). [`follow`] is the one place that says what
    /// left: it sets them at each change of the stack and so drops the ones
    /// before. Never saved, never in a record and never sent to the server.
    pub left: Vec<Left>,
    pub environment: Environment,
    /// Whether in-scene stack rows on the same native page share one command-built
    /// surface (`ArtboardInstance`) and command-ID registry (`true` on an empty
    /// command-built surface, `false` on the `.riv` `ArtboardComponentList` page
    /// route where each row has its own `ArtboardInstance` and `PagePlayer`
    /// manages row sleeping across fade/move transitions).
    pub shared_surface: bool,
}

/// A presented instance that left the stack in its latest change
/// ([`View::left`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Left {
    /// What the stack presented it as, its instance among it.
    pub presented: OnStack,
    /// On a shared command-built surface (`View::shared_surface`), when this
    /// leaving row was an in-scene row over a native page's bottom entry, the
    /// owning bottom row's [`Instance`] (so `settle` resolves its shared
    /// parentless def caches directly without heuristic scanning).
    pub page_bottom: Option<Instance>,
    /// Its part of the view as it left.
    pub view: InstanceView,
}

/// The session's environment (section 14): what the client tells the
/// Experience about where it is shown that is the same for everything it
/// presents. Only a client has one; it is never saved and the server never
/// reads it. Every field is a finite number or a boolean by its type, so
/// any environment a host hands in holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Environment {
    /// Whether the scheme is dark.
    pub dark: bool,
    /// The body text size: one `rem`.
    pub text_size: Number,
    /// Each of the phone's text styles' size, in points, at the person's
    /// text setting, by [`TextStyle::index`].
    pub style_sizes: [Number; TextStyle::ALL.len()],
    /// Each of the phone's text styles' weight, by [`TextStyle::index`].
    pub style_weights: [Number; TextStyle::ALL.len()],
    /// Whether this host places the platform's own controls over the
    /// boxes the compiler marks for them, in place of the engine's copy:
    /// true on a phone host that draws an `input` as the platform's own
    /// field. Which presentation they are placed over is each place's
    /// ([`Place::on_top`]). False until the client says otherwise, so a
    /// test, the canvas and a recording draw the engine's copy.
    pub platform_controls: bool,
    /// Whether the person has asked the device to reduce motion: a `move`
    /// row then plays the plain fade, with nothing flying. The one place
    /// that says so; false until the client says otherwise.
    pub reduce_motion: bool,
    /// The person's BCP-47 locale tag (for example `"en-US"`), empty until
    /// the client says otherwise.
    pub locale: String,
    /// The client platform (`"ios"`, `"android"`, or `"web"`), empty until
    /// the client says otherwise.
    pub platform: String,
    /// Whether the client hardware supports haptic playback (`device.supportsHaptics`),
    /// false until the client says otherwise.
    pub supports_haptics: bool,
}

/// The body text size before a client says otherwise: the default body
/// size on an iPhone, which one `rem` is.
const DEFAULT_TEXT_SIZE: f64 = 17.0;

impl Default for Environment {
    /// Light, at the default body text size and each text style's default
    /// size and weight ([`TextStyle::default_size`],
    /// [`TextStyle::default_weight`]), with the engine drawing every
    /// control and motion not reduced, until the client says otherwise.
    fn default() -> Environment {
        let number = |value: f64| Number::new(value).unwrap_or(Number::ZERO);
        Environment {
            dark: false,
            text_size: number(DEFAULT_TEXT_SIZE),
            style_sizes: TextStyle::ALL.map(|style| number(style.default_size())),
            style_weights: TextStyle::ALL.map(|style| number(style.default_weight())),
            platform_controls: false,
            reduce_motion: false,
            locale: String::new(),
            platform: String::new(),
            supports_haptics: false,
        }
    }
}

impl Environment {
    /// One field's value as a binding under a presented instance whose
    /// place is `place` reads it: light or dark, the text size and the
    /// text styles from the session, the insets and the size from the
    /// place, whether the platform's controls are placed over it from
    /// both: the host places them, and the place is on top, and the locale
    /// and platform strings from the session. The one place a field is
    /// matched to where it is held.
    pub fn read(&self, place: &Place, field: EnvField) -> Value {
        let styled = |numbers: &[Number], style: TextStyle| Value::Number(numbers.get(style.index()).copied().unwrap_or(Number::ZERO));
        match field {
            EnvField::Dark => Value::Bool(self.dark),
            EnvField::TextSize => Value::Number(self.text_size),
            EnvField::InsetTop => Value::Number(place.inset_top),
            EnvField::InsetRight => Value::Number(place.inset_right),
            EnvField::InsetBottom => Value::Number(place.inset_bottom),
            EnvField::InsetLeft => Value::Number(place.inset_left),
            EnvField::Width => Value::Number(place.width),
            EnvField::Height => Value::Number(place.height),
            EnvField::StyleSize(style) => styled(&self.style_sizes, style),
            EnvField::StyleWeight(style) => styled(&self.style_weights, style),
            EnvField::PlatformControls => Value::Bool(self.platform_controls && place.on_top),
            EnvField::Locale => Value::Text(self.locale.clone()),
            EnvField::Platform => Value::Text(self.platform.clone()),
            EnvField::KeyboardInsetHeight => Value::Number(place.keyboard_inset_height),
            EnvField::BottomInset => Value::Number(
                if place.keyboard_inset_height.get() > place.inset_bottom.get() {
                    place.keyboard_inset_height
                } else {
                    place.inset_bottom
                },
            ),
        }
    }

    /// Which fields differ from `other`'s, by [`EnvField::index`]: never a
    /// field of a place.
    pub(crate) fn changed(&self, other: &Environment) -> [bool; EnvField::ALL.len()] {
        let place = Place::default();
        EnvField::ALL.map(|field| self.read(&place, field) != other.read(&place, field))
    }
}

/// Where one presented instance is shown (section 14): its four safe area
/// insets and the size available to it, in points, and whether it is the
/// top of its native page. The client tells each presented instance its
/// own, a push inside a sheet included; the machine holds no rule about
/// which presentation gets which. Never saved, never read by the server,
/// and every number finite by its type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub inset_top: Number,
    pub inset_right: Number,
    pub inset_bottom: Number,
    pub inset_left: Number,
    /// Height of the visible soft keyboard from the screen's bottom edge, in points (`0` when dismissed).
    pub keyboard_inset_height: Number,
    pub width: Number,
    pub height: Number,
    /// Whether this presented instance is the top of its native page, the
    /// one presentation of the page a host places the platform's controls
    /// over ([`Environment::platform_controls`]): every other presentation
    /// of the page, and one that has left it, draws the engine's copy.
    pub on_top: bool,
}

impl Default for Place {
    /// No insets and no size, until the client tells the instance its
    /// place; on top, as a presentation alone on its page is.
    fn default() -> Place {
        Place {
            inset_top: Number::ZERO,
            inset_right: Number::ZERO,
            inset_bottom: Number::ZERO,
            inset_left: Number::ZERO,
            keyboard_inset_height: Number::ZERO,
            width: Number::ZERO,
            height: Number::ZERO,
            on_top: true,
        }
    }
}

impl Place {
    /// Which fields differ from `other`'s, by [`EnvField::index`]: never
    /// the session's but whether the platform's controls are placed, which
    /// a change of `on_top` alone marks.
    pub(crate) fn changed(&self, other: &Place) -> [bool; EnvField::ALL.len()] {
        let session = Environment { platform_controls: true, ..Environment::default() };
        EnvField::ALL.map(|field| session.read(self, field) != session.read(other, field))
    }
}

/// One presented instance's part of the view.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceView {
    pub instance: Instance,
    /// Where it is shown, as the client last told it: the place its
    /// bindings, and those of every instance under it, read.
    pub place: Place,
    /// `None` until a step works out its props and its slots' starting
    /// values.
    pub state: Option<ComponentView>,
    /// The instances under it, each after the one it is under: empty until
    /// it is worked out.
    pub nested: Vec<Nested>,
    /// The id the next object made by command under it takes (`Write::Create`),
    /// in it or in any instance under it: from 1, as 0 names the instance's
    /// own artboard, given in view order and never given again while it is
    /// presented. At a billion objects a second the 64 bits last about 585
    /// years; a step that would give one past them ends the Experience
    /// (`TripKind::IdsRanOut`).
    pub next_id: u64,
    /// Whether this presented stack row's command-built subtree is currently
    /// asleep (`Write::Sleep { asleep: true }`) because an in-scene row above
    /// it covers it on the same native page.
    pub asleep: bool,
}

/// An instance under a presented one.
#[derive(Clone, Debug, PartialEq)]
pub struct Nested {
    /// The instance it is under, by its place in [`InstanceView::nested`],
    /// always earlier; `None` for the presented instance.
    pub parent: Option<u32>,
    /// The region of that instance it is in, and its key there.
    pub step: Step,
    pub state: ComponentView,
}

/// A worked-out instance: its component's own slots, the last value of each
/// prop (`none` for an action prop, which has no value), for a row its item
/// and index, the last value
/// written for each binding (`None` for one never written, and always for
/// an every-frame binding, which the machine does not write) and each input
/// (`None` for one never written), and for each region what it shows: the
/// arm showing (`None` when none is), and for a `for` how many rows it has
/// mounted (always `Some`, zero included). The instances under it are
/// exactly those these say (the module note's shape).
#[derive(Clone, Debug, PartialEq)]
pub struct ComponentView {
    pub slots: Vec<Value>,
    pub props: Vec<Value>,
    /// For a row of a `for`, its item and its index as its list was last
    /// worked out; `None` for every other instance.
    pub item: Option<RowItem>,
    pub written: Vec<Option<Value>>,
    pub inputs: Vec<Option<Value>>,
    pub showing: Vec<Option<u32>>,
    /// For each region, while an arm on the created route shows, the id of
    /// the first object its content was made with: the arm's elements' objects
    /// took ids from it up, one each, in element order and each element's
    /// objects in order. `None` while the region shows no such arm.
    pub made: Vec<Option<u64>>,
    /// For a component with content made with each instance
    /// (`ElementAt::Instance`), the id of the first object that content was
    /// made with: its elements' objects took ids from it up, one each, in
    /// element order and each element's objects in order. `None` until a
    /// fresh instance is worked out the first time, which makes it; a
    /// carried instance keeps its own and makes nothing again. Always
    /// `None` for a component with none.
    pub made_with: Option<u64>,
    /// Exit animation definitions already created on this instance's artboard,
    /// sorted by [`ExitAnimationId`]: `(exit, definition_id)`. Populated on the
    /// artboard-owning instance (never on a placed child) and reused whenever
    /// an element with that exit animation is dropped.
    pub exit_defs: Vec<(ExitAnimationId, u64)>,
    /// Follow animation definitions already created on this instance's artboard,
    /// sorted by [`FollowId`]: `(follow, definition_id)`. Populated on the
    /// artboard-owning instance (never on a placed child) and reused whenever
    /// a follow motion plays again (including after a placed child remounts).
    pub follow_defs: Vec<(FollowId, u64)>,
    /// Parentless trailing element-definition objects (such as transition
    /// interpolators) already created on this instance's artboard, sorted by
    /// [`ElementObjectId`]: `(element_object, created_id)`. Populated on the
    /// artboard-owning instance and reused across repeated arm toggles and
    /// placed-component mounts so parentless definitions never leak.
    pub shared_defs: Vec<(ElementObjectId, u64)>,
    /// Currently playing follow motion id and last bound source for each
    /// `follows` row of this component (`None` when not playing).
    pub follow_motions: Vec<Option<(u64, Option<ObjectRef>)>>,
    /// Command-route animation and animator definitions already created on
    /// this instance's artboard, sorted by [`MotionId`]: `(motion, def_base)`.
    /// Populated on the artboard-owning instance (never on a placed child) and
    /// reused whenever a motion plays again.
    pub motion_defs: Vec<(MotionId, u64)>,
    /// Currently playing command-route animation or animator motion for each
    /// `motions` row of this component (`None` when not playing).
    pub live_motions: Vec<Option<LiveMotion>>,
    /// Currently playing command-built `LinearAnimation` easing carried
    /// numeric/color bindings over a `move` flight (`None` when none is active).
    pub carry_easing: Option<Box<CarryEasing>>,
    /// Pooled parentless carry-easing `CubicEaseInterpolator` and
    /// `LinearAnimation` definitions on this artboard-owning instance (and
    /// merged across in-scene rows of a shared page via `PageDefs`).
    pub carry_defs: Option<Box<CarryDefs>>,
    /// Started, or carried into another use by a `carried` event, and not
    /// yet worked out there: started, nothing is written or shown, whoever
    /// started it; carried, it holds what was last written where it came
    /// from. Step 11 works an instance holding it out whole (every prop,
    /// region, binding and input), keeping its own slots and writing what
    /// differs from what was last written, and no state it keeps holds it.
    /// A view handed back without step 11 keeps it, so the next step works
    /// the instance out.
    pub fresh: bool,
}

/// One currently playing command-route animation or animator motion on a
/// component instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveMotion {
    /// The `CommandId` given to `Play`.
    pub motion: u64,
    /// The first `CommandId` (`def_base`) of this motion's created definition
    /// parts (`parts[0]`), used to resolve `MotionInput` part ids and to
    /// identify placed-child `#m <def_base> <event>` engine reports.
    pub def_base: u64,
    /// Last resolved target object per target slot (`None` while that slot's
    /// element sits in a hidden created arm).
    pub targets: Vec<Option<ObjectRef>>,
}

/// One numeric or color endpoint of a carried property easing track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CarryValue {
    Number(f32),
    /// 0xAARRGGBB.
    Color(u32),
}

impl CarryValue {
    pub(crate) fn from_command_value(value: &CommandValue) -> Option<Self> {
        match *value {
            CommandValue::Number(n) if n.is_finite() => Some(Self::Number(n)),
            CommandValue::Color(c) => Some(Self::Color(c)),
            _ => None,
        }
    }

    pub(crate) fn to_command_value(self) -> CommandValue {
        match self {
            Self::Number(n) => CommandValue::Number(n),
            Self::Color(c) => CommandValue::Color(c),
        }
    }

    pub(crate) fn same_kind(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::Number(_), Self::Number(_)) | (Self::Color(_), Self::Color(_))
        )
    }

    pub(crate) fn lerp(self, end: Self, t: f32) -> Self {
        match (self, end) {
            (Self::Number(a), Self::Number(b)) => {
                if t <= 0.0 {
                    Self::Number(a)
                } else {
                    // Keep numeric interpolation unclamped so spring / cubic-bezier
                    // overshoot retargeting starts from the live displayed value.
                    Self::Number(a + (b - a) * t)
                }
            }
            (Self::Color(a), Self::Color(b)) => {
                let t = t.clamp(0.0, 1.0);
                if t <= 0.0 {
                    Self::Color(a)
                } else if t >= 1.0 {
                    Self::Color(b)
                } else {
                    let mix = |shift: u32| -> u32 {
                        let ca = ((a >> shift) & 0xff) as f32;
                        let cb = ((b >> shift) & 0xff) as f32;
                        let v = ca + (cb - ca) * t;
                        if v <= 0.0 {
                            0
                        } else if v >= 255.0 {
                            255
                        } else {
                            (v + 0.5) as u32
                        }
                    };
                    Self::Color((mix(24) << 24) | (mix(16) << 16) | (mix(8) << 8) | mix(0))
                }
            }
            _ => end,
        }
    }
}

/// Evaluate `cubic-bezier(x1, y1, x2, y2)` y-progress at normalized time `x`
/// in `[0, 1]` using 18-step monotonic bisection.
fn cubic_bezier_y(x: f32, [x1, y1, x2, y2]: [f32; 4]) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let sample = |t: f32, p1: f32, p2: f32| -> f32 {
        let u = 1.0 - t;
        3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..18 {
        let mid = 0.5 * (lo + hi);
        if sample(mid, x1, x2) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    sample(0.5 * (lo + hi), y1, y2)
}

const SPRING_REST_TOLERANCE: f64 = 1e-3;
const SPRING_CRITICAL_REST: f64 = 9.233_413_476_451_586;
const SPRING_CRITICAL_EPS: f64 = 1e-4;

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

/// Evaluate one [`TimingHalf`] curve at `elapsed_ms`, matching
/// `nux-engine/src/motion.rs::spring_evaluate` bit-for-bit.
fn timing_progress(elapsed_ms: i64, timing: TimingHalf) -> f32 {
    if elapsed_ms <= 0 || timing.duration_ms == 0 {
        return 0.0;
    }
    if elapsed_ms >= i64::from(timing.duration_ms) {
        return 1.0;
    }
    let factor = (elapsed_ms as f64) / (timing.duration_ms as f64);
    match timing.curve {
        TimingCurve::CubicBezier(c) => cubic_bezier_y(factor as f32, c),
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

/// Canonical cache key for a [`TimingCurve`] in [`CarryDefKey`] / [`CarryDefs`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CarryCurveKey {
    CubicBezier([u32; 4]),
    SpringBounce { duration_ms: u32, bounce: u32 },
    SpringPhysics([u32; 3]),
}

impl CarryCurveKey {
    pub(crate) fn from_curve(curve: TimingCurve) -> Self {
        let canon = |v: f32| if v == 0.0 { 0.0f32.to_bits() } else { v.to_bits() };
        match curve {
            TimingCurve::CubicBezier([x1, y1, x2, y2]) => Self::CubicBezier([canon(x1), canon(y1), canon(x2), canon(y2)]),
            TimingCurve::SpringBounce { duration_ms, bounce } => Self::SpringBounce { duration_ms, bounce: canon(bounce) },
            TimingCurve::SpringPhysics { stiffness, damping, mass } => Self::SpringPhysics([canon(stiffness), canon(damping), canon(mass)]),
        }
    }
}

/// One numeric or color property track eased across a carry flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarryTrack {
    pub target: u64,
    pub property: u16,
    pub binding: u32,
    pub start: CarryValue,
    pub end: CarryValue,
}

impl CarryTrack {
    /// Current eased value at `elapsed_ms` along `timing`.
    pub(crate) fn value_at(&self, elapsed_ms: i64, timing: TimingHalf) -> CarryValue {
        if elapsed_ms <= 0 || timing.duration_ms == 0 {
            return self.start;
        }
        if elapsed_ms >= i64::from(timing.duration_ms) {
            return self.end;
        }
        let y = timing_progress(elapsed_ms, timing);
        self.start.lerp(self.end, y)
    }
}

/// Maximum number of pooled carry-easing `LinearAnimation` definitions cached
/// per artboard so hostile mid-flight retargeting cannot grow view state
/// without bound.
pub(crate) const MAX_CARRY_DEFS: usize = 64;

/// Canonical key for one track inside a pooled carry-easing `LinearAnimation`
/// definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CarryTrackKey {
    pub slot: u32,
    pub property: u16,
    /// `0` for `CarryValue::Number`, `1` for `CarryValue::Color`.
    pub kind: u8,
    pub start_bits: u32,
    pub end_bits: u32,
}

impl CarryTrackKey {
    pub(crate) fn from_track(slot: u32, track: &CarryTrack) -> Self {
        let canonical_f32 = |v: f32| if v == 0.0 { 0.0f32.to_bits() } else { v.to_bits() };
        match (track.start, track.end) {
            (CarryValue::Number(a), CarryValue::Number(b)) => Self {
                slot,
                property: track.property,
                kind: 0,
                start_bits: canonical_f32(a),
                end_bits: canonical_f32(b),
            },
            (CarryValue::Color(a), CarryValue::Color(b)) => Self {
                slot,
                property: track.property,
                kind: 1,
                start_bits: a,
                end_bits: b,
            },
            _ => Self {
                slot,
                property: track.property,
                kind: 2,
                start_bits: 0,
                end_bits: 0,
            },
        }
    }
}

/// Canonical cache key for a pooled carry-easing `LinearAnimation` definition.
/// Because `KeyedObject.objectId` indexes into `Command::Play`'s `targets`
/// slice rather than hardcoding target ids, any repeated carry with matching
/// track endpoints and duration reuses the exact same definition id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CarryDefKey {
    pub duration_ms: u32,
    pub curve: CarryCurveKey,
    pub tracks: Vec<CarryTrackKey>,
}

/// Parentless carry-easing definition cache on an artboard-owning instance.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CarryDefs {
    /// Shared interpolator ids sorted by [`CarryCurveKey`].
    pub interpolators: Vec<(CarryCurveKey, u64)>,
    /// Sorted by [`CarryDefKey`]: `(key, linear_animation_id)`.
    pub animations: Vec<(CarryDefKey, u64)>,
}

impl CarryDefs {
    /// View-size units charged for this cache in `fits`, `measured`, and `clone_charged`.
    pub(crate) fn units(&self) -> u32 {
        let mut total = u32::try_from(self.interpolators.len()).unwrap_or(u32::MAX).saturating_add(1);
        for (key, _) in &self.animations {
            total = total
                .saturating_add(u32::try_from(key.tracks.len()).unwrap_or(u32::MAX))
                .saturating_add(1);
        }
        total
    }

    /// Merge `src` into `self` in sorted key order, deduplicating by key and
    /// capping cached animations at [`MAX_CARRY_DEFS`].
    fn merge_from(&mut self, src: &Self, budget: &mut Budget) -> RunResult<()> {
        if src.interpolators.is_empty() && src.animations.is_empty() {
            return Ok(());
        }
        let cost = self.units().saturating_add(src.units());
        budget.spend_view(cost)?;
        if !src.interpolators.is_empty() {
            let mut merged_interps: Vec<(CarryCurveKey, u64)> =
                Vec::with_capacity(self.interpolators.len().saturating_add(src.interpolators.len()).min(MAX_CARRY_DEFS));
            let (mut i, mut j) = (0usize, 0usize);
            while merged_interps.len() < MAX_CARRY_DEFS {
                match (self.interpolators.get(i), src.interpolators.get(j)) {
                    (Some(&a), Some(&b)) => match a.0.cmp(&b.0) {
                        Ordering::Less => {
                            merged_interps.push(a);
                            i = i.saturating_add(1);
                        }
                        Ordering::Greater => {
                            merged_interps.push(b);
                            j = j.saturating_add(1);
                        }
                        Ordering::Equal => {
                            merged_interps.push(a);
                            i = i.saturating_add(1);
                            j = j.saturating_add(1);
                        }
                    },
                    (Some(&a), None) => {
                        merged_interps.push(a);
                        i = i.saturating_add(1);
                    }
                    (None, Some(&b)) => {
                        merged_interps.push(b);
                        j = j.saturating_add(1);
                    }
                    (None, None) => break,
                }
            }
            self.interpolators = merged_interps;
        }
        if src.animations.is_empty() {
            return Ok(());
        }
        if self.animations.is_empty() {
            let take = src.animations.len().min(MAX_CARRY_DEFS);
            if let Some(slice) = src.animations.get(..take) {
                self.animations.extend_from_slice(slice);
            }
            return Ok(());
        }
        let mut merged: Vec<(CarryDefKey, u64)> =
            Vec::with_capacity(self.animations.len().saturating_add(src.animations.len()).min(MAX_CARRY_DEFS));
        let (mut i, mut j) = (0usize, 0usize);
        while merged.len() < MAX_CARRY_DEFS {
            match (self.animations.get(i), src.animations.get(j)) {
                (Some(a), Some(b)) => match a.0.cmp(&b.0) {
                    Ordering::Less => {
                        merged.push(a.clone());
                        i = i.saturating_add(1);
                    }
                    Ordering::Greater => {
                        merged.push(b.clone());
                        j = j.saturating_add(1);
                    }
                    Ordering::Equal => {
                        merged.push(a.clone());
                        i = i.saturating_add(1);
                        j = j.saturating_add(1);
                    }
                },
                (Some(a), None) => {
                    merged.push(a.clone());
                    i = i.saturating_add(1);
                }
                (None, Some(b)) => {
                    merged.push(b.clone());
                    j = j.saturating_add(1);
                }
                (None, None) => break,
            }
        }
        self.animations = merged;
        Ok(())
    }

    /// Merge `src` into `self` in sorted key order without a step budget (used
    /// when committing an applied in-scene row's parentless definition cache
    /// into its page's bottom row), deduplicating by key and capping at
    /// [`MAX_CARRY_DEFS`].
    fn merge_from_in_place(&mut self, src: &Self) {
        if !src.interpolators.is_empty() {
            let mut merged_interps: Vec<(CarryCurveKey, u64)> =
                Vec::with_capacity(self.interpolators.len().saturating_add(src.interpolators.len()).min(MAX_CARRY_DEFS));
            let (mut i, mut j) = (0usize, 0usize);
            while merged_interps.len() < MAX_CARRY_DEFS {
                match (self.interpolators.get(i), src.interpolators.get(j)) {
                    (Some(&a), Some(&b)) => match a.0.cmp(&b.0) {
                        Ordering::Less => {
                            merged_interps.push(a);
                            i = i.saturating_add(1);
                        }
                        Ordering::Greater => {
                            merged_interps.push(b);
                            j = j.saturating_add(1);
                        }
                        Ordering::Equal => {
                            merged_interps.push(a);
                            i = i.saturating_add(1);
                            j = j.saturating_add(1);
                        }
                    },
                    (Some(&a), None) => {
                        merged_interps.push(a);
                        i = i.saturating_add(1);
                    }
                    (None, Some(&b)) => {
                        merged_interps.push(b);
                        j = j.saturating_add(1);
                    }
                    (None, None) => break,
                }
            }
            self.interpolators = merged_interps;
        }
        if src.animations.is_empty() {
            return;
        }
        if self.animations.is_empty() {
            let take = src.animations.len().min(MAX_CARRY_DEFS);
            if let Some(slice) = src.animations.get(..take) {
                self.animations.extend_from_slice(slice);
            }
            return;
        }
        let mut merged: Vec<(CarryDefKey, u64)> =
            Vec::with_capacity(self.animations.len().saturating_add(src.animations.len()).min(MAX_CARRY_DEFS));
        let (mut i, mut j) = (0usize, 0usize);
        while merged.len() < MAX_CARRY_DEFS {
            match (self.animations.get(i), src.animations.get(j)) {
                (Some(a), Some(b)) => match a.0.cmp(&b.0) {
                    Ordering::Less => {
                        merged.push(a.clone());
                        i = i.saturating_add(1);
                    }
                    Ordering::Greater => {
                        merged.push(b.clone());
                        j = j.saturating_add(1);
                    }
                    Ordering::Equal => {
                        merged.push(a.clone());
                        i = i.saturating_add(1);
                        j = j.saturating_add(1);
                    }
                },
                (Some(a), None) => {
                    merged.push(a.clone());
                    i = i.saturating_add(1);
                }
                (None, Some(b)) => {
                    merged.push(b.clone());
                    j = j.saturating_add(1);
                }
                (None, None) => break,
            }
        }
        self.animations = merged;
    }
}

/// One `PropertyTransition` record temporarily silenced (`propertyKey = 0`)
/// during a carry flight so any active CSS transition on that property is
/// cancelled immediately at take-off and restored once the carry ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SilencedTransition {
    /// Live `PropertyTransition` command object id.
    pub id: u64,
    /// Original `PropertyTransitionBase::propertyKeyPropertyKey` value to restore.
    pub property: u16,
    /// Element that owns this `PropertyTransition`.
    pub element: ElementId,
    /// Object index within `element` (`id == element_id + position`).
    pub position: u32,
    /// True when `element` is a placed child's root (`site_targets`) rather
    /// than an element of the owning component itself.
    pub on_child: bool,
}

/// Active command-built `LinearAnimation` easing carried numeric/color
/// bindings on a component instance across a `custom` presentation flight.
#[derive(Clone, Debug, PartialEq)]
pub struct CarryEasing {
    pub motion: u64,
    pub started_at: Moment,
    /// Moment when the enclosing surface row entered `Command::Sleep`
    /// (`None` while awake).
    pub paused_at: Option<Moment>,
    /// Cumulative milliseconds spent paused under `Command::Sleep`.
    pub paused_ms: u64,
    pub timing: TimingHalf,
    pub tracks: Vec<CarryTrack>,
    /// `PropertyTransition` records silenced at take-off and restored when
    /// this carry easing ends or finishes.
    pub silenced_transitions: Vec<SilencedTransition>,
}

impl CarryEasing {
    /// Mark this carry easing paused when its surface row sleeps at `now`.
    pub(crate) fn pause(&mut self, now: Moment) {
        if self.paused_at.is_none() {
            self.paused_at = Some(now);
        }
    }

    /// Resume this carry easing when its surface row wakes at `now`.
    pub(crate) fn resume(&mut self, now: Moment) {
        if let Some(paused_at) = self.paused_at.take() {
            let delta = u64::try_from(now.0.saturating_sub(paused_at.0).max(0)).unwrap_or(0);
            self.paused_ms = self.paused_ms.saturating_add(delta);
        }
    }

    /// Active (non-sleeping) elapsed milliseconds from `started_at` to `now`.
    pub(crate) fn effective_elapsed_ms(&self, now: Moment) -> i64 {
        let raw = now.0.saturating_sub(self.started_at.0);
        if raw <= 0 {
            return 0;
        }
        let active_pause = self
            .paused_at
            .map_or(0u64, |p| u64::try_from(now.0.saturating_sub(p.0).max(0)).unwrap_or(0));
        let total_paused = self.paused_ms.saturating_add(active_pause);
        let raw_u64 = u64::try_from(raw).unwrap_or(0);
        i64::try_from(raw_u64.saturating_sub(total_paused)).unwrap_or(i64::MAX)
    }

    /// View-size units charged for this `CarryEasing`.
    pub(crate) fn units(&self) -> u32 {
        u32::try_from(self.tracks.len())
            .unwrap_or(u32::MAX)
            .saturating_add(u32::try_from(self.silenced_transitions.len()).unwrap_or(u32::MAX))
            .saturating_add(1)
    }
}

/// A row's item and its index in its list, as step 11 last worked the
/// list out: what the row's props were worked out with, and what a value
/// handed ahead from the row's arm reads when the row calls (parameters 0
/// and 1). The row is named by its key; the index is the author's `for`
/// index, a value, never a name for the row.
#[derive(Clone, Debug, PartialEq)]
pub struct RowItem {
    pub item: Value,
    pub index: u32,
}

impl RowItem {
    /// The item and its index as the parameters of code that reads them,
    /// with their measures: the item is measured and charged by its size
    /// before it is copied.
    fn params(&self, budget: &mut Budget) -> RunResult<([Value; 2], [Measure; 2])> {
        let measure = self.item.measure_with(budget.max_value_size()).ok_or_else(|| budget.fail_view(TripKind::ValueLimit))?;
        budget.spend_view(measure.size)?;
        let index = Value::number(f64::from(self.index)).unwrap_or(Value::None);
        Ok(([self.item.clone(), index], [measure, Measure::LEAF]))
    }
}

impl View {
    /// The view of a presented instance, if it has one.
    pub fn of(&self, instance: Instance) -> Option<&InstanceView> {
        self.instances.iter().find(|view| view.instance == instance)
    }

    /// A view the machine makes from this one: `instances`, in this view's
    /// environment. The environment is the client's input, which no step
    /// chooses, and the instances are what the machine keeps and throws
    /// away; so every view the machine settles, follows, empties, or hands
    /// back after an end or a fault is made here, and none drops the
    /// environment with the instances. Each instance carries its own place,
    /// so one kept keeps its place and one thrown away takes its place with
    /// it. (The server's view is the one exception: the server has no
    /// environment, so a server step is handed and returns the default
    /// view.) What left is kept only by settling and following, which set
    /// it themselves; every other view made here keeps none.
    pub(crate) fn remade(&self, instances: Vec<InstanceView>) -> View {
        View {
            instances,
            left: Vec::new(),
            environment: self.environment.clone(),
            shared_surface: self.shared_surface,
        }
    }

    /// This view with nothing presented: [`View::remade`] over no
    /// instances.
    pub(crate) fn emptied(&self) -> View {
        self.remade(Vec::new())
    }
    /// Commit parentless definition caches (`exit_defs`, `follow_defs`,
    /// `shared_defs`, `motion_defs`, `carry_defs`) from an already-applied
    /// in-scene row `from` into the native page's bottom row `bottom` on a
    /// shared surface.
    ///
    /// Call only once `from`'s commands have been applied to the engine so a
    /// row popped before its first mount round never records nonexistent
    /// definition IDs in `bottom`.
    pub fn commit_page_defs(&mut self, bottom: Instance, from: &InstanceView) {
        if !self.shared_surface || bottom == from.instance {
            return;
        }
        let Some(src) = from.state.as_ref() else {
            return;
        };
        let Some(dst_inst) = self.instances.iter_mut().find(|one| one.instance == bottom) else {
            return;
        };
        let Some(dst) = dst_inst.state.as_mut() else {
            return;
        };
        merge_sorted_by_key_in_place(&mut dst.exit_defs, &src.exit_defs);
        merge_sorted_by_key_in_place(&mut dst.follow_defs, &src.follow_defs);
        merge_sorted_by_key_in_place(&mut dst.shared_defs, &src.shared_defs);
        merge_sorted_pairs_in_place(&mut dst.motion_defs, &src.motion_defs);
        if let Some(src_carry) = src.carry_defs.as_deref() {
            dst.carry_defs
                .get_or_insert_with(|| Box::new(CarryDefs::default()))
                .merge_from_in_place(src_carry);
        }
        dst_inst.next_id = dst_inst.next_id.max(from.next_id);
    }

    /// Like [`View::commit_page_defs`], committing from a currently presented
    /// in-scene row `from` without cloning its `InstanceView`.
    pub fn commit_presented_page_defs(&mut self, bottom: Instance, from: Instance) {
        if !self.shared_surface || bottom == from {
            return;
        }
        let Some(bottom_idx) = self.instances.iter().position(|one| one.instance == bottom) else {
            return;
        };
        let Some(from_idx) = self.instances.iter().position(|one| one.instance == from) else {
            return;
        };
        let (dst_inst, src_inst) = if bottom_idx < from_idx {
            let (head, tail) = self.instances.split_at_mut(from_idx);
            (&mut head[bottom_idx], &tail[0])
        } else {
            let (head, tail) = self.instances.split_at_mut(bottom_idx);
            (&mut tail[0], &head[from_idx])
        };
        let (Some(dst), Some(src)) = (dst_inst.state.as_mut(), src_inst.state.as_ref()) else {
            return;
        };
        merge_sorted_by_key_in_place(&mut dst.exit_defs, &src.exit_defs);
        merge_sorted_by_key_in_place(&mut dst.follow_defs, &src.follow_defs);
        merge_sorted_by_key_in_place(&mut dst.shared_defs, &src.shared_defs);
        merge_sorted_pairs_in_place(&mut dst.motion_defs, &src.motion_defs);
        if let Some(src_carry) = src.carry_defs.as_deref() {
            dst.carry_defs
                .get_or_insert_with(|| Box::new(CarryDefs::default()))
                .merge_from_in_place(src_carry);
        }
        dst_inst.next_id = dst_inst.next_id.max(src_inst.next_id);
    }
}

/// Compact `Option<u32>` node index (`u32::MAX` means `None` / root) so
/// [`Filled`] and [`SlotContext`] keep their minimal size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeRef(u32);

impl NodeRef {
    const NONE: NodeRef = NodeRef(u32::MAX);

    fn from_opt(node: Option<u32>) -> NodeRef {
        NodeRef(node.unwrap_or(u32::MAX))
    }

    fn to_opt(self) -> Option<u32> {
        (self.0 != u32::MAX).then_some(self.0)
    }
}

/// The content passed into a component instance by the use-site arm that
/// created it (stage 6): the arm carrying the [`primer_plan::SlotFill`], the
/// slot fill component, the caller instance whose scope fills its props and
/// receives its action calls, and (when the use is a `for` row) the row node
/// holding the `RowItem`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SlotContext {
    pub arm: ArmId,
    pub component: ComponentId,
    pub caller: NodeRef,
    pub row_holder: NodeRef,
}

/// Where an instance's props come from: its route or its row of the
/// router's stack (with the entry it shows), the arm of a region of the
/// instance above it, the slot fill passed by an ancestor arm, or
/// caller-supplied values for [`component_view`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Filled {
    Route(OnStack),
    Arm(ArmId),
    Slot {
        arm: ArmId,
        caller: NodeRef,
        row_holder: NodeRef,
    },
    Given,
}

/// The component an arm instances, if it instances one.
/// Whether the arm at `at` is not showing, by what each of the instance's
/// regions shows: something beneath no arm is never hidden.
fn hidden(showing: &[Option<u32>], at: Option<ArmAt>) -> bool {
    at.is_some_and(|at| showing.get(at.region as usize).copied().flatten() != Some(at.arm))
}

/// Whether the arm at `at` shows now and did not before this step.
fn entered(showing: &[Option<u32>], before: &[Option<u32>], at: Option<ArmAt>) -> bool {
    at.is_some_and(|at| {
        let k = at.region as usize;
        showing.get(k).copied().flatten() == Some(at.arm) && before.get(k).copied().flatten() != Some(at.arm)
    })
}

fn arm_component(t: &Tables, arm: ArmId) -> Option<ComponentId> {
    match t.arms.get(arm.index())?.shows {
        Shows::Component { component, .. } => Some(component),
        Shows::Object(_) => None,
    }
}

/// Whether `arm` of `component` is currently showing in `showing`.
fn arm_showing(t: &Tables, showing: &[Option<u32>], component: ComponentId, arm: ArmId) -> bool {
    let Some(arm_row) = t.arms.get(arm.index()) else { return false };
    let Some(region_row) = t.regions.get(arm_row.region.index()) else { return false };
    let Some(region_pos) = region_position(t, component, arm_row.region) else { return false };
    if region_row.kind == RegionKind::For {
        return showing.get(region_pos).copied().flatten().unwrap_or(0) > 0;
    }
    let Some(arm_pos) = arm.0.checked_sub(region_row.arms.start) else { return false };
    showing.get(region_pos).copied().flatten() == Some(arm_pos)
}

/// A region's position among its component's regions, when it is one of
/// `component`'s.
fn region_position(t: &Tables, component: ComponentId, region: RegionId) -> Option<usize> {
    let row = t.components.get(component.index())?;
    let offset = region.0.checked_sub(row.regions.start)?;
    (offset < row.regions.len).then_some(offset as usize)
}

/// Whether a value can be a `for` key: one compared exactly.
fn exact(value: &Value) -> bool {
    matches!(
        value,
        Value::Number(_) | Value::Bool(_) | Value::Text(_) | Value::Duration(_) | Value::Moment(_)
    )
}

/// A total order on keys that agrees with their equality (numbers compare
/// by value, so `-0` and `0` are one key). Keys of different kinds order by
/// kind; anything that is not a key orders after every key.
fn key_order(a: &Value, b: &Value) -> Ordering {
    let rank = |value: &Value| match value {
        Value::Number(_) => 0u8,
        Value::Bool(_) => 1,
        Value::Text(_) => 2,
        Value::Duration(_) => 3,
        Value::Moment(_) => 4,
        _ => 5,
    };
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.get().partial_cmp(&y.get()).unwrap_or(Ordering::Equal),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Text(x), Value::Text(y)) => x.cmp(y),
        (Value::Duration(x), Value::Duration(y)) | (Value::Moment(x), Value::Moment(y)) => x.cmp(y),
        _ => rank(a).cmp(&rank(b)),
    }
}

/// Convert a binding's evaluated `value` for `kind` into a command value:
/// `ValueKind::Face(table)` resolves weight and slant against the plan's
/// `faces` table into `CommandValue::Asset(name)`, `ValueKind::ImageAsset`
/// passes a text address straight through as `CommandValue::Asset(name)`
/// (including `""` to clear the image), each charging `budget` for the slots
/// inspected and asset name copied; every other kind goes through
/// [`primer_plan::property::ValueKind::written`].
fn written_command(
    t: &Tables,
    kind: primer_plan::property::ValueKind,
    value: &Value,
    budget: &mut Budget,
) -> RunResult<Option<CommandValue>> {
    use primer_plan::property::{ValueKind, Written};
    if let ValueKind::Face(table) = kind {
        let Some(slots) = t.face_slots_of(table) else {
            return Ok(None);
        };
        budget.spend_view(u32::try_from(slots.len()).unwrap_or(u32::MAX).saturating_add(1))?;
        let Some(name) = t.face_asset(table, value) else {
            return Ok(None);
        };
        budget.spend_view(u32::try_from(name.len()).unwrap_or(u32::MAX))?;
        return Ok(Some(CommandValue::Asset(name.to_owned())));
    }
    if matches!(kind, ValueKind::ImageAsset | ValueKind::VideoAsset) {
        let Value::Text(name) = value else {
            return Ok(None);
        };
        budget.spend_view(u32::try_from(name.len()).unwrap_or(u32::MAX))?;
        return Ok(Some(CommandValue::Asset(name.clone())));
    }
    Ok(kind.written(value).map(|written| match written {
        Written::Number(n) => CommandValue::Number(n),
        Written::Unsigned(n) => CommandValue::Unsigned(n),
        Written::Bool(b) => CommandValue::Bool(b),
        Written::Color(c) => CommandValue::Color(c),
        Written::Text(text) => CommandValue::Text(text),
    }))
}

/// Whether any placed arm in `arms` overrides `(root, position, property)`.
pub(crate) fn any_site_overrides(
    plan: &Plan,
    arms: &[ArmId],
    root: u32,
    position: u32,
    property: u16,
    budget: &mut Budget,
) -> RunResult<bool> {
    if arms.is_empty() {
        return Ok(false);
    }
    let step = plan.site_override_steps().max(1);
    for &arm in arms {
        budget.spend_view(step)?;
        if plan.site_overrides(arm, root, position, property) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The writes of a binding to made objects: one `SetId` for each engine
/// property it writes whose element is made now, by the id of the
/// target's object, each value as [`written_command`] takes it (a number
/// through `look::narrow`, a face through `faces` as `CommandValue::Asset`).
/// A target whose content is not made is skipped: the binding writes it
/// again when that content is made. None at all when one target cannot hold
/// the value, as a driver writes nothing of a `Set` it cannot carry. Each
/// write carries the path and its own copy of the value, and each target is
/// charged for both (`path_cost` and the value's size) before it is read.
fn made_sets(
    plan: &Plan,
    state: &ComponentView,
    placing_arms: &[ArmId],
    (path, path_cost): (&[Step], u32),
    targets: &[primer_plan::BindingTargetRow],
    value: &Value,
    budget: &mut Budget,
) -> RunResult<Vec<Write>> {
    let t = plan.tables();
    let max_val = budget.max_value_size();
    let each = path_cost.saturating_add(1).saturating_add(value.measure_with(max_val).map_or(u32::MAX, |measure| measure.size));
    let mut writes = Vec::with_capacity(targets.len());
    for target in targets {
        budget.spend_view(each)?;
        let Some(value) = written_command(t, target.kind, value, budget)? else {
            return Ok(Vec::new());
        };
        let Some(id) = made::element_id(plan, state, target.element).and_then(|first| first.checked_add(u64::from(target.position))) else {
            continue;
        };
        if !placing_arms.is_empty()
            && let Some(root_idx) = plan.instance_root_index(target.element)
            && any_site_overrides(plan, placing_arms, root_idx, target.position, target.property, budget)?
        {
            continue;
        }
        writes.push(Write::SetId {
            at: path.to_vec(),
            id,
            property: target.property,
            value,
        });
    }
    Ok(writes)
}

/// The writes of a parent binding to placed child components' root objects
/// (`site_targets`): one `SetId` for each target whose placed child is live
/// and has made content, carrying the owning artboard's path. Nothing is
/// written for a target whose placed arm is not currently showing, when an
/// enclosing wrapper arm in `outer_arms` overrides that property, or when
/// one target cannot hold `value`.
#[allow(clippy::too_many_arguments)]
fn site_sets(
    plan: &Plan,
    tree: &Tree,
    owner: Option<u32>,
    outer_arms: &[ArmId],
    (path, path_cost): (&[Step], u32),
    targets: &[primer_plan::SiteTargetRow],
    value: &Value,
    budget: &mut Budget,
) -> RunResult<Vec<Write>> {
    let t = plan.tables();
    let max_val = budget.max_value_size();
    let each = path_cost.saturating_add(1).saturating_add(value.measure_with(max_val).map_or(u32::MAX, |measure| measure.size));
    let mut writes = Vec::with_capacity(targets.len());
    for target in targets {
        budget.spend_view(each)?;
        let Some(command_value) = written_command(t, target.kind, value, budget)? else {
            return Ok(Vec::new());
        };
        if !outer_arms.is_empty()
            && any_site_overrides(plan, outer_arms, target.root, target.position, target.property, budget)?
        {
            continue;
        }
        let arm_row = t.arms.get(target.arm.index()).ok_or_else(|| budget.fail_mismatch())?;
        let region_row = t.regions.get(arm_row.region.index()).ok_or_else(|| budget.fail_mismatch())?;
        let children: Vec<u32> = if region_row.kind == RegionKind::For {
            tree.children_of_region(owner, arm_row.region, budget)?
        } else {
            let arm_pos = target.arm.0.checked_sub(region_row.arms.start).ok_or_else(|| budget.fail_mismatch())?;
            tree.child_for(owner, arm_row.region, arm_pos, budget)?.into_iter().collect()
        };
        for (idx, child) in children.into_iter().enumerate() {
            if idx > 0 {
                budget.spend_view(each)?;
            }
            let Some(leaf) = tree.resolve_wrapped_child(plan, child, budget)? else {
                continue;
            };
            let Some(child_state) = tree.state(Some(leaf)) else {
                continue;
            };
            let Some(child_comp) = tree.component(Some(leaf)) else {
                continue;
            };
            let Some(&root_el) = plan.instance_roots(child_comp).get(target.root as usize) else {
                return Err(budget.fail_mismatch());
            };
            let Some(first) = made::element_id(plan, child_state, root_el) else {
                continue;
            };
            let Some(id) = first.checked_add(u64::from(target.position)) else {
                return Err(budget.fail_mismatch());
            };
            writes.push(Write::SetId {
                at: path.to_vec(),
                id,
                property: target.property,
                value: command_value.clone(),
            });
        }
    }
    Ok(writes)
}

/// The order of two steps' keys: arms by position before rows by key.
fn step_key_order(a: &Key, b: &Key) -> Ordering {
    match (a, b) {
        (Key::Arm(x), Key::Arm(y)) => x.cmp(y),
        (Key::Arm(_), Key::Row(_)) => Ordering::Less,
        (Key::Row(_), Key::Arm(_)) => Ordering::Greater,
        (Key::Row(x), Key::Row(y)) => key_order(x, y),
    }
}

/// The one place that says whether an instance's engine occurrence lives
/// on when the instance ends because one above it does, or because the
/// arm `step` names is reset: an arm's or a use's does, kept in the
/// occurrence above (a reset returns it in place, keeping what was made in
/// it); a placed `for` row's elements live in its parent's artboard and must
/// be dropped; a host-route row's occurrence ends with its list. A presented
/// instance's occurrence ends with it (a pop), so it is never asked.
fn outlives(t: &Tables, step: &Step) -> bool {
    match step.key {
        Key::Arm(_) => true,
        Key::Row(_) => t.arm_at(step.region, 0).is_some_and(|arm| made::placed(t, arm)),
    }
}

fn key_size(key: &Key, max_value_size: u32) -> u32 {
    match key {
        Key::Arm(_) => 1,
        Key::Row(value) => value.size_with(max_value_size).unwrap_or(u32::MAX),
    }
}

/// Whether `state` fits `component`: one value per own slot, prop, binding
/// and input and one arm per region, each own slot's value of its type,
/// each value prop's of its type and each action prop's `none`, each input
/// of its type, each arm showing one the region has (a use's its one arm
/// unless the instance is fresh), each `for` a count of rows inside
/// `MAX_ROWS`, an item exactly on a row (`rows` is the count of rows its
/// `for` has mounted and its item type, `None` for any other instance) of
/// that type with an index below that count, the first id of each region's
/// made content exactly while it shows an arm on the created route, and of
/// the content made with the instance exactly when its component has some,
/// unless the instance is fresh and has none yet, every id of each given
/// before `next_id` and none of them 0, and the total inside
/// `room`. The counts are
/// compared first, so a value is never walked unless its list has the
/// plan's length; each value is measured (a walk that stops at the size
/// rule) before it is type checked, a row's item among them. Its size and how many instances its
/// showing arms and mounted rows put under it (the module note's shape), or
/// `None`. Charged to `work` (the module note).
#[allow(clippy::too_many_arguments)]
fn fits(
    plan: &Plan,
    component: ComponentId,
    state: &ComponentView,
    presentation_source: Option<u64>,
    owner_follow_defs: &[(FollowId, u64)],
    owner_motion_defs: &[(MotionId, u64)],
    rows: Option<(u32, TypeId)>,
    has_slot: bool,
    room: u32,
    next_id: u64,
    work: &mut Work,
) -> Option<(u32, u32)> {
    let t = plan.tables();
    let slots = t.component_slots_of(component)?;
    let props = t.props_of(component)?;
    let bindings = t.bindings_of(component)?;
    let inputs = t.inputs_of(component)?;
    let regions = t.regions_of(component)?;
    let follows = t.follows_of(component);
    let motions = t.motions_of(component);
    if state.slots.len() != slots.len()
        || state.props.len() != props.len()
        || state.written.len() != bindings.len()
        || state.inputs.len() != inputs.len()
        || state.showing.len() != regions.len()
        || state.made.len() != regions.len()
        || state.follow_motions.len() != follows.len()
        || state.live_motions.len() != motions.len()
    {
        return None;
    }
    let entries = [
        state.slots.len(),
        state.props.len(),
        state.written.len(),
        state.inputs.len(),
        state.showing.len(),
        state.follow_motions.len(),
        state.live_motions.len(),
    ]
    .into_iter()
    .fold(1usize, usize::saturating_add);
    work.spend(u32::try_from(entries).unwrap_or(u32::MAX))?;
    // The instance's own unit, checked on its own: an instance with no
    // values still takes room.
    let mut size: u32 = 1;
    if size > room {
        return None;
    }
    let max_val = plan.limits().max_value_size;
    // A row's item of its `for`'s item type and its index (one unit), and
    // none on anything else.
    match (&state.item, rows) {
        (None, None) => {}
        (Some(row), Some((count, ty))) if row.index < count => {
            let measured = row.item.measure_with(max_val)?.size.saturating_add(Measure::LEAF.size);
            work.spend(measured.saturating_mul(2))?;
            size = size.saturating_add(measured);
            if size > room || !t.fits_with(&row.item, ty, max_val) {
                return None;
            }
        }
        _ => return None,
    }
    let mut add = |value: &Value| -> Option<()> {
        let measured = value.measure_with(max_val)?.size;
        work.spend(measured.saturating_mul(2))?;
        size = size.saturating_add(measured);
        (size <= room).then_some(())
    };
    for (value, row) in state.slots.iter().zip(slots) {
        add(value)?;
        if !t.fits_with(value, row.ty, max_val) {
            return None;
        }
    }
    for (value, row) in state.props.iter().zip(props) {
        add(value)?;
        let fits = match row.ty {
            PropType::Value(ty) => t.fits_with(value, ty, max_val),
            PropType::Action(_) => *value == Value::None,
        };
        if !fits {
            return None;
        }
    }
    for (written, row) in state.written.iter().zip(bindings) {
        match (written, row.when) {
            (Some(value), When::Changes) => add(value)?,
            (None, _) => {}
            (Some(_), When::EveryFrame) => return None,
        }
    }
    for (written, row) in state.inputs.iter().zip(inputs) {
        if let Some(value) = written {
            add(value)?;
            if !t.fits_with(value, row.ty, max_val) {
                return None;
            }
        }
    }
    work.spend(u32::try_from(state.made.len()).unwrap_or(u32::MAX))?;
    for ((showing, made), row) in state.showing.iter().zip(&state.made).zip(regions) {
        let arm = showing
            .filter(|_| !matches!(row.kind, RegionKind::For | RegionKind::Children))
            .and_then(|arm| row.arms.nth(arm));
        match (arm.filter(|arm| made::created_object(t, *arm)), made) {
            (None, None) => {}
            (Some(_), None) if state.fresh => {}
            (Some(arm), Some(first)) => {
                let end = first.checked_add(plan.content_size(arm))?;
                if *first == 0 || end > next_id {
                    return None;
                }
            }
            _ => return None,
        }
    }
    // The content made with the instance: made once it is worked out, so
    // absent only while it is fresh, and none for a component with none.
    work.spend(1)?;
    match (plan.instance_size(component), state.made_with) {
        (0, None) => {}
        (0, Some(_)) => return None,
        (_, None) if state.fresh => {}
        (_, None) => return None,
        (size, Some(first)) => {
            if first == 0 || first.checked_add(size)? > next_id {
                return None;
            }
        }
    }
    if state.exit_defs.len() > t.exit_animations.len() {
        return None;
    }
    work.spend(u32::try_from(state.exit_defs.len()).unwrap_or(u32::MAX))?;
    let mut prev_exit: Option<ExitAnimationId> = None;
    for &(exit, def_id) in &state.exit_defs {
        if prev_exit.is_some_and(|p| p >= exit) || t.exit_animations.get(exit.index()).is_none() || def_id == 0 || def_id >= next_id {
            return None;
        }
        prev_exit = Some(exit);
    }
    let exit_defs = u32::try_from(state.exit_defs.len()).unwrap_or(u32::MAX);
    size = size.saturating_add(exit_defs);
    if size > room {
        return None;
    }
    if state.follow_defs.len() > t.follows.len() {
        return None;
    }
    work.spend(u32::try_from(state.follow_defs.len()).unwrap_or(u32::MAX))?;
    let mut prev_follow: Option<FollowId> = None;
    for &(follow, def_id) in &state.follow_defs {
        if prev_follow.is_some_and(|p| p >= follow) || t.follows.get(follow.index()).is_none() || def_id == 0 || def_id >= next_id {
            return None;
        }
        prev_follow = Some(follow);
    }
    let follow_defs = u32::try_from(state.follow_defs.len()).unwrap_or(u32::MAX);
    let follow_motions = u32::try_from(state.follow_motions.len()).unwrap_or(u32::MAX);
    size = size.saturating_add(follow_defs).saturating_add(follow_motions);
    if size > room {
        return None;
    }
    if state.shared_defs.len() > t.element_objects.len() {
        return None;
    }
    work.spend(u32::try_from(state.shared_defs.len()).unwrap_or(u32::MAX))?;
    let mut prev_shared: Option<ElementObjectId> = None;
    for &(obj, def_id) in &state.shared_defs {
        if prev_shared.is_some_and(|p| p >= obj)
            || t.element_objects.get(obj.index()).is_none_or(|row| row.parent.is_some())
            || def_id == 0
            || def_id >= next_id
        {
            return None;
        }
        prev_shared = Some(obj);
    }
    let shared_defs = u32::try_from(state.shared_defs.len()).unwrap_or(u32::MAX);
    size = size.saturating_add(shared_defs);
    if size > room {
        return None;
    }
    let first_follow = t.follows.partition_point(|row| row.component < component);
    let follow_log = u32::BITS.saturating_sub(owner_follow_defs.len().leading_zeros()).saturating_add(1);
    work.spend(u32::try_from(follows.len()).unwrap_or(u32::MAX).saturating_mul(follow_log))?;
    for (idx, (motion, row)) in state.follow_motions.iter().zip(follows).enumerate() {
        let follow_id = FollowId(u32::try_from(first_follow.saturating_add(idx)).ok()?);
        let active = !state.fresh
            && match row.arm {
                None => true,
                Some(arm) => made::arm_made_showing(plan, state, arm),
            };
        match (active, motion) {
            (false, None) => {}
            (true, Some((m, source))) => {
                if owner_follow_defs.binary_search_by_key(&follow_id, |(id, _)| *id).is_err() || *m == 0 || *m >= next_id {
                    return None;
                }
                if *source != made::resolve_follow_ref(plan, state, presentation_source, row.source) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    let motion_defs = u32::try_from(state.motion_defs.len()).unwrap_or(u32::MAX);
    let live_motions = u32::try_from(state.live_motions.len()).unwrap_or(u32::MAX);
    size = size.saturating_add(motion_defs).saturating_add(live_motions);
    if size > room {
        return None;
    }
    work.spend(motion_defs)?;
    let mut prev_motion: Option<(MotionId, u64)> = None;
    for &(motion, def_base) in &state.motion_defs {
        let m_row = t.motions.get(motion.index())?;
        if prev_motion.is_some_and(|p| p >= (motion, def_base))
            || def_base == 0
            || def_base.checked_add(u64::from(m_row.parts.len))? > next_id
        {
            return None;
        }
        prev_motion = Some((motion, def_base));
    }
    let first_motion = t.motions.partition_point(|row| row.component < component);
    let motion_log = u32::BITS.saturating_sub(owner_motion_defs.len().leading_zeros()).saturating_add(1);
    work.spend(u32::try_from(motions.len()).unwrap_or(u32::MAX).saturating_mul(motion_log))?;
    for (idx, (live, row)) in state.live_motions.iter().zip(motions).enumerate() {
        let motion_id = MotionId(u32::try_from(first_motion.saturating_add(idx)).ok()?);
        let active = !state.fresh
            && match row.arm {
                None => true,
                Some(arm) => made::arm_made_showing(plan, state, arm),
            };
        match (active, live) {
            (false, None) => {}
            (true, Some(lm)) => {
                if lm.motion == 0
                    || lm.motion >= next_id
                    || lm.def_base == 0
                    || lm.def_base.checked_add(u64::from(row.parts.len))? > next_id
                {
                    return None;
                }
                if owner_motion_defs.binary_search(&(motion_id, lm.def_base)).is_err() {
                    return None;
                }
                let target_rows = t.motion_targets_of(motion_id)?;
                if lm.targets.len() != target_rows.len() {
                    return None;
                }
                let t_len = u32::try_from(lm.targets.len()).unwrap_or(u32::MAX);
                work.spend(t_len)?;
                size = size.saturating_add(t_len);
                if size > room {
                    return None;
                }
                for (got, t_row) in lm.targets.iter().zip(target_rows) {
                    if *got != made::resolve_motion_target(plan, state, t_row.target, lm.def_base) {
                        return None;
                    }
                }
            }
            _ => return None,
        }
    }
    if let Some(ce) = &state.carry_easing {
        let valid_motion = (ce.motion != 0 && ce.motion < next_id && ce.timing.duration_ms != 0)
            || (ce.motion == 0 && ce.timing.duration_ms == 0 && !ce.silenced_transitions.is_empty());
        if state.fresh
            || !valid_motion
            || ce.tracks.is_empty()
            || ce.tracks.len() > MAX_SCENE_WRITES as usize
            || ce.silenced_transitions.len() > MAX_SCENE_WRITES as usize
        {
            return None;
        }
        let units = ce.units();
        work.spend(units)?;
        size = size.saturating_add(units);
        if size > room {
            return None;
        }
        for track in &ce.tracks {
            if track.target == 0 || track.target >= next_id {
                return None;
            }
            match (track.start, track.end) {
                (CarryValue::Number(a), CarryValue::Number(b)) if a.is_finite() && b.is_finite() => {}
                (CarryValue::Color(_), CarryValue::Color(_)) => {}
                _ => return None,
            }
        }
        for st in &ce.silenced_transitions {
            let row = t.elements.get(st.element.index())?;
            if st.id == 0 || st.id >= next_id || st.property == 0 || st.position >= row.objects.len {
                return None;
            }
        }
    }
    if let Some(cd) = &state.carry_defs {
        if cd.interpolators.len() > MAX_CARRY_DEFS || cd.animations.len() > MAX_CARRY_DEFS {
            return None;
        }
        let mut prev_interp: Option<CarryCurveKey> = None;
        for &(key, interp) in &cd.interpolators {
            if interp == 0 || interp >= next_id || prev_interp.is_some_and(|p| p >= key) {
                return None;
            }
            prev_interp = Some(key);
        }
        let units = cd.units();
        work.spend(units)?;
        size = size.saturating_add(units);
        if size > room {
            return None;
        }
        let mut prev_key: Option<&CarryDefKey> = None;
        for (key, def_id) in &cd.animations {
            if key.duration_ms == 0
                || key.tracks.is_empty()
                || key.tracks.len() > MAX_SCENE_WRITES as usize
                || *def_id == 0
                || *def_id >= next_id
                || prev_key.is_some_and(|p| p >= key)
            {
                return None;
            }
            prev_key = Some(key);
        }
    }
    let mut under: u32 = 0;
    for (showing, row) in state.showing.iter().zip(regions) {
        match (showing, row.kind) {
            (None, RegionKind::For) => return None,
            (Some(rows), RegionKind::For) => {
                if *rows > plan.limits().max_rows {
                    return None;
                }
                under = under.saturating_add(*rows);
            }
            // A use shows its one arm from the time its instance is worked
            // out, so its instance is always required; a fresh one shows
            // nothing yet. An `if`, its hidden form and a `match` may show
            // none.
            (None, RegionKind::Use) if !state.fresh => return None,
            (None, RegionKind::Children) => {}
            (Some(arm), RegionKind::Children) => {
                if *arm != 0 || !has_slot {
                    return None;
                }
                under = under.saturating_add(1);
            }
            (None, _) => {}
            (Some(arm), _) => {
                if *arm >= row.arms.len {
                    return None;
                }
                if row.arms.nth(*arm).and_then(|arm| arm_component(t, arm)).is_some() {
                    under = under.saturating_add(1);
                }
            }
        }
    }
    let regions = u32::try_from(regions.len()).unwrap_or(u32::MAX);
    let size = size.saturating_add(regions);
    (size <= room).then_some((size, under))
}

/// The component a presented route, or an entry's row, shows.
fn component_of(t: &Tables, on: OnStack) -> Option<ComponentId> {
    match on.shown {
        Shown::Route(route) => t.routes.get(route.index()).map(|row| row.component),
        Shown::Entry(route) => t.stack_routes.get(route.index()).map(|row| row.component),
    }
}

fn presentation_of(t: &Tables, on: OnStack) -> Option<Presentation> {
    match on.shown {
        Shown::Route(route) => t.routes.get(route.index()).map(|row| row.presentation),
        Shown::Entry(route) => t.stack_routes.get(route.index()).map(|row| row.presentation),
    }
}

/// Whether each presented instance in `stack` is covered by an in-scene row
/// above it on the same native page (`Presentation::in_scene`). Computed in
/// one O(N) reverse pass over `stack`.
fn row_covered(t: &Tables, stack: &[OnStack]) -> Vec<bool> {
    let mut covered = vec![false; stack.len()];
    let mut page_has_above = false;
    for (i, entry) in stack.iter().enumerate().rev() {
        if let Some(slot) = covered.get_mut(i) {
            *slot = page_has_above;
        }
        page_has_above = presentation_of(t, *entry).is_some_and(Presentation::in_scene);
    }
    covered
}

/// Settle a view handed to a client step against the record (the module
/// note): every presented instance in stack order, with its tree kept when
/// it fits and started again otherwise; nothing for an instance not
/// presented. A view with more instances than `MAX_PRESENTED` is not read
/// at all. It cannot fail.
pub fn settle(plan: &Plan, record: &Record, view: View) -> View {
    settle_work(plan, record, view).0
}

/// [`settle`], and the work it charged against `MAX_SETTLE_WORK`, for tests
/// that bound it.
pub fn settle_work(plan: &Plan, record: &Record, mut view: View) -> (View, u32) {
    let mut work = Work { done: 0, limit: plan.limits().max_settle_work() };
    let t = plan.tables();
    let held = core::mem::take(&mut view.instances);
    let mut handed: Vec<Option<InstanceView>> = if held.len() <= MAX_PRESENTED as usize {
        held.into_iter().map(Some).collect()
    } else {
        Vec::new()
    };
    let mut room = MAX_VIEW_SIZE;
    let stack = record.stack();
    let mut instances: Vec<InstanceView> = Vec::with_capacity(stack.len().min(MAX_PRESENTED as usize));
    let mut is_page_bottom: Vec<bool> = Vec::with_capacity(stack.len().min(MAX_PRESENTED as usize));
    let mut page_bottom_idx: Option<usize> = None;
    for (idx, presented) in stack.iter().take(MAX_PRESENTED as usize).enumerate() {
        let lookup = work.spend(u32::try_from(handed.len()).unwrap_or(u32::MAX));
        let found = handed
            .iter_mut()
            .find(|view| view.as_ref().is_some_and(|view| view.instance == presented.instance))
            .and_then(Option::take)
            .filter(|_| lookup.is_some());
        // Stack entry 0 is always a native-page bottom regardless of
        // presentation, matching `page::bottom`.
        let in_scene = view.shared_surface && idx > 0 && presentation_of(t, *presented).is_some_and(Presentation::in_scene);
        if !in_scene {
            page_bottom_idx = Some(instances.len());
        }
        is_page_bottom.push(!in_scene);
        let page_defs = if in_scene {
            page_bottom_idx
                .and_then(|idx| instances.get(idx))
                .and_then(|bottom| bottom.state.as_ref())
                .map(|bottom| (bottom.follow_defs.as_slice(), bottom.motion_defs.as_slice()))
        } else {
            None
        };
        // The place is what the client told, not part of the tree: a tree
        // that does not fit starts again in the place it was told.
        let place = found.as_ref().map_or_else(Place::default, |view| view.place);
        // The counter is kept whatever the tree: an id given while the
        // instance is presented is never given again.
        let next_id = found.as_ref().map_or(1, |view| view.next_id.max(1));
        let was_asleep = found.as_ref().is_some_and(|view| view.asleep);
        let tree = found.and_then(|view| {
            let state = view.state?;
            let (size, nested) = settle_tree(plan, component_of(t, *presented)?, &state, view.nested, page_defs, room, next_id, &mut work)?;
            room = room.saturating_sub(size);
            Some((state, nested))
        });
        let (state, nested) = match tree {
            Some((state, nested)) => (Some(state), nested),
            None => (None, Vec::new()),
        };
        let asleep = view.shared_surface && was_asleep && state.is_some();
        instances.push(InstanceView {
            instance: presented.instance,
            place,
            state,
            nested,
            next_id,
            asleep,
        });
    }
    // What left, in the room the presented instances leave: one not on the
    // stack, worked out, whose tree fits what it was presented as. One that
    // does not is dropped; a view with more than `MAX_PRESENTED` keeps none.
    let held = core::mem::take(&mut view.left);
    let mut left: Vec<Left> = Vec::new();
    if held.len() <= MAX_PRESENTED as usize {
        for one in held {
            let lookup = work.spend(u32::try_from(stack.len()).unwrap_or(u32::MAX));
            if lookup.is_none() || one.view.instance != one.presented.instance || stack.iter().any(|on| on.instance == one.presented.instance) {
                continue;
            }
            let InstanceView { instance, place, state, nested, next_id, asleep } = one.view;
            let next_id = next_id.max(1);
            let Some(state) = state else { continue };
            let Some(component) = component_of(t, one.presented) else { continue };
            let owner_bottom = one.page_bottom.filter(|&b| view.shared_surface && b != instance);
            let page_defs = if let Some(owner) = owner_bottom {
                let owner_cost = u32::try_from(instances.len().saturating_add(left.len()))
                    .unwrap_or(u32::MAX)
                    .saturating_add(1);
                if work.spend(owner_cost).is_none() {
                    continue;
                }
                instances
                    .iter()
                    .zip(&is_page_bottom)
                    .find(|(inst, is_bottom)| **is_bottom && inst.instance == owner)
                    .and_then(|(inst, _)| inst.state.as_ref())
                    .or_else(|| {
                        left.iter()
                            .find(|prev| prev.page_bottom.is_none() && prev.view.instance == owner)
                            .and_then(|prev| prev.view.state.as_ref())
                    })
                    .map(|bottom| (bottom.follow_defs.as_slice(), bottom.motion_defs.as_slice()))
            } else {
                None
            };
            let Some((size, nested)) = settle_tree(plan, component, &state, nested, page_defs, room, next_id, &mut work) else { continue };
            let asleep = view.shared_surface && asleep;
            room = room.saturating_sub(size);
            left.push(Left {
                presented: one.presented,
                page_bottom: owner_bottom,
                view: InstanceView { instance, place, state: Some(state), nested, next_id, asleep },
            });
        }
    }
    let mut settled = view.remade(instances);
    settled.left = left;
    (settled, work.done)
}

/// Settling's work so far, against `plan.limits().max_settle_work()` (the module note).
struct Work {
    done: u32,
    limit: u32,
}

impl Work {
    /// Charge `units`; `None` once the total passes the bound.
    fn spend(&mut self, units: u32) -> Option<()> {
        self.done = self.done.saturating_add(units);
        (self.done <= self.limit).then_some(())
    }
}

/// Whether a presented instance's tree fits (the module note), and its
/// size. Every instance is checked against the one above it in one pass in
/// order, since the one above always comes first, and counted against what
/// that one's showing arms and mounted rows require; then the keys are
/// sorted to find two instances with one place and to count each `for`'s
/// rows against its count. The tree has the shape when nothing is repeated,
/// each `for` has its count, and every instance has as many required
/// instances under it as it requires.
#[allow(clippy::too_many_arguments)]
fn settle_tree(
    plan: &Plan,
    component: ComponentId,
    state: &ComponentView,
    nested: Vec<Nested>,
    page_defs: Option<(&[(FollowId, u64)], &[(MotionId, u64)])>,
    room: u32,
    next_id: u64,
    work: &mut Work,
) -> Option<(u32, Vec<Nested>)> {
    let t = plan.tables();
    let limits = plan.limits();
    if nested.len() > limits.max_instances as usize {
        return None;
    }
    let root_follow_defs = page_defs.map_or(state.follow_defs.as_slice(), |(f, _)| f);
    let root_motion_defs = page_defs.map_or(state.motion_defs.as_slice(), |(_, m)| m);
    let presentation_source = made::presentation_source_id(plan, component, state, &nested);
    let (mut size, under) = fits(plan, component, state, presentation_source, root_follow_defs, root_motion_defs, None, false, room, next_id, work)?;
    // The presented instance's required instances, and those found.
    let mut root = (under, 0u32);
    // Each instance's component, depth, required instances and those found,
    // in order.
    let mut places: Vec<Checked> = Vec::with_capacity(nested.len());
    // The keys' sizes, for the sort's charge.
    let mut keys: u32 = 0;
    for (i, node) in nested.iter().enumerate() {
        work.spend(1)?;
        let (above, depth, above_state, above_slot, above_ab_owner) = match node.parent {
            None => (component, 0, state, None, None),
            Some(parent) if (parent as usize) < i => {
                let place = places.get(parent as usize)?;
                (place.component, place.depth, &nested.get(parent as usize)?.state, place.slot, place.ab_owner)
            }
            Some(_) => return None,
        };
        let depth = depth.saturating_add(1);
        if depth > limits.max_view_depth {
            return None;
        }
        let position = region_position(t, above, node.step.region)?;
        let region = t.regions.get(node.step.region.index())?;
        // The child component, its slot context, whether it is placed, whether
        // the instance above requires it, and for a row the count of rows its
        // `for` has mounted and its item type.
        let (child, child_slot, is_placed, required, rows) = match (&node.step.key, region.kind) {
            (Key::Row(key), RegionKind::For) => {
                let measured = key.measure_with(limits.max_value_size)?.size;
                work.spend(measured.saturating_mul(2))?;
                keys = keys.saturating_add(measured);
                size = size.saturating_add(measured);
                if size > room || !exact(key) {
                    return None;
                }
                let count = above_state.showing.get(position).copied().flatten()?;
                let arm = region.arms.nth(0)?;
                let child = arm_component(t, arm)?;
                let row_idx = u32::try_from(i).ok()?;
                let child_slot = t.arms.get(arm.index()).and_then(|row| row.slot).map(|fill| SlotContext {
                    arm,
                    component: fill.component,
                    caller: NodeRef::from_opt(node.parent),
                    row_holder: NodeRef::from_opt(Some(row_idx)),
                });
                (child, child_slot, made::placed(t, arm), true, Some((count, region.item?)))
            }
            (Key::Arm(0), RegionKind::Children) => {
                if above_state.showing.get(position).copied().flatten() != Some(0) {
                    return None;
                }
                let ctx = above_slot?;
                let child_slot = ctx.caller.to_opt().and_then(|c| places.get(c as usize).and_then(|p| p.slot));
                (ctx.component, child_slot, true, true, None)
            }
            (Key::Arm(arm), kind) if !matches!(kind, RegionKind::For | RegionKind::Children) => {
                let showing = above_state.showing.get(position).copied().flatten() == Some(*arm);
                // A region that resets, and a use, hold only the showing
                // arm's; one that hides keeps the arms it hid as well.
                if (region.reset || region.kind == RegionKind::Use) && !showing {
                    return None;
                }
                let arm_id = region.arms.nth(*arm)?;
                let child = arm_component(t, arm_id)?;
                let child_slot = t.arms.get(arm_id.index()).and_then(|row| row.slot).map(|fill| SlotContext {
                    arm: arm_id,
                    component: fill.component,
                    caller: NodeRef::from_opt(node.parent),
                    row_holder: NodeRef::NONE,
                });
                (child, child_slot, made::placed(t, arm_id), showing, None)
            }
            _ => return None,
        };
        if required {
            let found = match node.parent {
                None => &mut root.1,
                Some(parent) => &mut places.get_mut(parent as usize)?.found,
            };
            *found = found.saturating_add(1);
        }
        let ab_owner = if is_placed { above_ab_owner } else { Some(u32::try_from(i).ok()?) };
        let (owner_follow_defs, owner_motion_defs) = match ab_owner {
            None => (root_follow_defs, root_motion_defs),
            Some(idx) => {
                let owner_state = &nested.get(idx as usize)?.state;
                (owner_state.follow_defs.as_slice(), owner_state.motion_defs.as_slice())
            }
        };
        let (child_size, child_under) = fits(
            plan,
            child,
            &node.state,
            presentation_source,
            owner_follow_defs,
            owner_motion_defs,
            rows,
            child_slot.is_some(),
            room.saturating_sub(size),
            next_id,
            work,
        )?;
        size = size.saturating_add(child_size);
        if size > room {
            return None;
        }
        places.push(Checked {
            component: child,
            slot: child_slot,
            depth,
            under: child_under,
            found: 0,
            ab_owner,
        });
    }
    // The sort and the pass after it compare each key a logarithmic number
    // of times, each comparison walking at most the smaller key.
    let count = u32::try_from(nested.len()).unwrap_or(u32::MAX);
    let log = u32::BITS.saturating_sub(count.leading_zeros()).saturating_add(1);
    work.spend(count.saturating_add(keys).saturating_mul(log))?;
    let mut order: Vec<&Nested> = nested.iter().collect();
    primer_plan::compact_sort::sort_by(&mut order, |a, b| {
        a.parent
            .cmp(&b.parent)
            .then(a.step.region.cmp(&b.step.region))
            .then_with(|| step_key_order(&a.step.key, &b.step.key))
    });
    // Each run of one instance's region: no two with one key, at most
    // `MAX_ROWS`, and a `for`'s as many as its count. Paid by the sort's
    // charge: each key once and a lookup per run.
    let mut first = 0usize;
    while let Some(head) = order.get(first) {
        let place = (head.parent, head.step.region);
        let mut end = first.saturating_add(1);
        while let Some(next) = order.get(end) {
            if (next.parent, next.step.region) != place {
                break;
            }
            let previous = order.get(end.saturating_sub(1))?;
            if step_key_order(&previous.step.key, &next.step.key) == Ordering::Equal {
                return None;
            }
            end = end.saturating_add(1);
        }
        let run = end.saturating_sub(first);
        if run > limits.max_rows as usize {
            return None;
        }
        let (above, above_state) = match head.parent {
            None => (component, state),
            Some(parent) => (places.get(parent as usize)?.component, &nested.get(parent as usize)?.state),
        };
        if t.regions.get(head.step.region.index())?.kind == RegionKind::For {
            let position = region_position(t, above, head.step.region)?;
            if above_state.showing.get(position).copied().flatten() != u32::try_from(run).ok() {
                return None;
            }
        }
        first = end;
    }
    // Every `for` that has rows has its count, so one with none found
    // leaves its instance short.
    let whole = root.0 == root.1 && places.iter().all(|place| place.under == place.found);
    whole.then_some((size, nested))
}

/// A nested instance as settling checks it: its component and depth, the
/// instances its showing arms and mounted rows require under it, and those
/// found.
struct Checked {
    component: ComponentId,
    slot: Option<SlotContext>,
    depth: u32,
    under: u32,
    found: u32,
    ab_owner: Option<u32>,
}

/// Follow the record's stack after a step has changed it: every presented
/// instance in order, keeping the view of one that was there, its place
/// with it, and an instance just presented not yet worked out, in no place
/// yet told. `before` is the stack the settled view was settled against.
/// The one place that says what left ([`View::left`]): when the stack's
/// instances changed, the ones no longer on it that were worked out, and
/// what was kept as left before is dropped; when they did not, what left
/// before is kept. Bounded by `MAX_PRESENTED` squared lookups.
pub(crate) fn follow(t: &Tables, record: &Record, before: &[OnStack], mut view: View) -> View {
    let shared_surface = view.shared_surface;
    let mut old: Vec<Option<InstanceView>> = core::mem::take(&mut view.instances).into_iter().map(Some).collect();
    let stack = record.stack();
    let changed = stack.len() != before.len() || stack.iter().zip(before).any(|(now, was)| now.instance != was.instance);
    let instances = stack
        .iter()
        .map(|presented| {
            old.iter_mut()
                .find(|view| view.as_ref().is_some_and(|view| view.instance == presented.instance))
                .and_then(Option::take)
                .unwrap_or(InstanceView {
                    instance: presented.instance,
                    place: Place::default(),
                    state: None,
                    nested: Vec::new(),
                    next_id: 1,
                    asleep: false,
                })
        })
        .collect();
    let left = if changed {
        // The settled view has one entry per instance of `before`, in order.
        before
            .iter()
            .enumerate()
            .zip(old)
            .filter_map(|((idx, presented), view)| {
                let view = view.filter(|view| view.instance == presented.instance && view.state.is_some())?;
                let page_bottom = if shared_surface && idx > 0 && presentation_of(t, *presented).is_some_and(Presentation::in_scene) {
                    crate::page::bottom(t, before, idx)
                        .and_then(|b| before.get(b))
                        .map(|on| on.instance)
                        .filter(|&b| b != presented.instance)
                } else {
                    None
                };
                Some(Left { presented: *presented, page_bottom, view })
            })
            .collect()
    } else {
        core::mem::take(&mut view.left)
    };
    let mut followed = view.remade(instances);
    followed.left = left;
    followed
}

/// Where a `carried` event's use is: under the presented instance at this
/// position of the stack, or under the one at this place of
/// [`View::left`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Holder {
    Presented(usize),
    Left(usize),
}

/// What step 1 found a `carried` event to name: the use the instance went
/// into, the use it came from (each its holder and its place in that
/// holder's `nested`), the state the use it came from starts again with,
/// and when the use is placed (`ArmRoute::Created`, `Shows::Component`),
/// the target instance, source placing arm, and carried component.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Carry {
    pub into: (usize, usize),
    pub from: (Holder, usize),
    pub fresh: ComponentView,
    pub placed: Option<(Instance, ArmId, ComponentId)>,
    pub timing: TimingHalf,
}

/// One detached descendant node from a carried or replaced subtree, carrying
/// its pre-resolved `ComponentId` (computed before `split` while the full
/// ancestor slot chain was still intact) so teardown never has to reconstruct
/// nested `RegionKind::Children` slot bindings.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DetachedNode {
    pub parent: Option<u32>,
    pub step: Step,
    pub component: Option<ComponentId>,
    pub state: ComponentView,
}

/// When `EventKind::Carried` carried a placed component instance in this
/// step, what step 11 needs to drop the replaced placeholder in `into` and
/// either move the carried subtree by command (on a `shared_surface`) or
/// rebuild its elements in `into`'s artboard while dropping the old elements
/// from `from`'s artboard (on separate `.riv` per-row artboards).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CarriedPlaced {
    pub shared_surface: bool,
    pub from: Instance,
    pub from_asleep: bool,
    pub into: Instance,
    pub into_node: u32,
    pub from_arm: ArmId,
    pub replaced_component: ComponentId,
    pub replaced_state: ComponentView,
    pub replaced_nested: Vec<DetachedNode>,
    pub keep_replaced_root: bool,
    pub vacated: Option<VacatedPlaced>,
    /// On a `shared_surface`, any source `RegionKind::Children` slot-fill
    /// subtrees detached from the carried component because `into`'s ancestor
    /// slot chain differs from `from`'s at some forwarding depth. Each tuple
    /// holds the detached root's `ComponentId`, its state, and its pre-resolved
    /// descendants.
    pub dropped_slots: Vec<(ComponentId, ComponentView, Vec<DetachedNode>)>,
    /// Take-off binding values and prior carry easing state for every node in
    /// the carried subtree (the carried root at `into_node` and each kept
    /// descendant grafted after it), sorted by `old_node`. Used in step 11 to
    /// ease changed numeric/color properties over the flight.
    pub take_off: Vec<CarryNodeTakeOff>,
    /// Presentation timing half (`enter` on forward push, `exit` on pop back)
    /// governing the carried subtree's easing curve and duration.
    pub timing: TimingHalf,
}

/// Take-off binding snapshot for one node in a carried placed subtree.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CarryNodeTakeOff {
    pub old_node: u32,
    pub written: Vec<Option<Value>>,
    pub prev_easing: Option<Box<CarryEasing>>,
}

/// On separate `.riv` per-row artboards (`!view.shared_surface`), the old
/// placed command subtree left behind in `from`'s artboard when `from` is
/// still presented, so step 11 drops it before creating `from`'s replacement.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VacatedPlaced {
    pub from: Instance,
    pub from_node: u32,
    pub component: ComponentId,
    pub state: ComponentView,
    pub nested: Vec<DetachedNode>,
    pub keep_root_elements: bool,
}

/// Active slot binding at a `Nested` node: the slot-fill component passed to
/// this node, the caller node index (`None` = route root) that supplied it,
/// and the supplier node index (where `arm.slot` lived) that originated it.
type ActiveSlot = (ComponentId, Option<usize>, usize);

/// Resolve every `Nested` node's instantiated `ComponentId` and active
/// `RegionKind::Children` slot binding in one forward O(N) pass, handling
/// arbitrarily nested forwarding `children` chains.
fn resolve_nested_tree(t: &Tables, nested: &[Nested]) -> (Vec<Option<ComponentId>>, Vec<Option<ActiveSlot>>) {
    let mut comps: Vec<Option<ComponentId>> = Vec::with_capacity(nested.len());
    let mut slots: Vec<Option<ActiveSlot>> = Vec::with_capacity(nested.len());
    for (i, node) in nested.iter().enumerate() {
        let parent = node.parent.map(|p| p as usize);
        let Some(region) = t.regions.get(node.step.region.index()) else {
            comps.push(None);
            slots.push(None);
            continue;
        };
        if region.kind == RegionKind::Children {
            let parent_slot = parent.and_then(|p| slots.get(p).copied().flatten());
            comps.push(parent_slot.map(|(comp, _, _)| comp));
            slots.push(parent_slot.and_then(|(_, caller, _)| caller.and_then(|c| slots.get(c).copied().flatten())));
        } else {
            let arm_pos = match node.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm = t.arm_at(node.step.region, arm_pos);
            comps.push(arm.and_then(|a| arm_component(t, a)));
            let arm_slot = arm
                .and_then(|a| t.arms.get(a.index()))
                .and_then(|row| row.slot)
                .map(|s| s.component);
            slots.push(arm_slot.map(|comp| (comp, parent, i)));
        }
    }
    (comps, slots)
}

/// Walk the ancestor slot chain supplied to `start` from innermost (depth 0)
/// outward, returning `(slot_component, supplier_node_index)` pairs.
fn slot_chain_at(slots: &[Option<ActiveSlot>], start: usize) -> Vec<(ComponentId, usize)> {
    let mut chain = Vec::new();
    let mut cur = Some(start);
    let mut steps = 0usize;
    while let Some(idx) = cur {
        if steps > slots.len() {
            break;
        }
        steps = steps.saturating_add(1);
        let Some((comp, caller, supplier)) = slots.get(idx).copied().flatten() else {
            break;
        };
        chain.push((comp, supplier));
        cur = caller;
    }
    chain
}

/// Clear runtime command-object handles on a carried component's state when
/// moving across separate `.riv` per-row artboards (`!view.shared_surface`),
/// while preserving all logical state (`slots`, `props`, `item`, `showing`).
fn clear_command_handles(state: &mut ComponentView) {
    state.written.fill(None);
    state.inputs.fill(None);
    state.made.fill(None);
    state.made_with = None;
    state.exit_defs.clear();
    state.follow_defs.clear();
    state.follow_motions.fill(None);
    state.shared_defs.clear();
    state.motion_defs.clear();
    state.live_motions.fill(None);
    state.carry_easing = None;
    state.carry_defs = None;
    state.fresh = true;
}

/// Step 1 for a `carried`: both paths measured, the use it went into live
/// under a presented instance and the use it came from live under a
/// presented instance or one that left ([`View::left`]), each the instance
/// of a use, worked out, under two different presented instances, both of
/// one component; and the use it came from started again from its props,
/// as a use's instance is made. Everything charged to `budget`.
pub(crate) fn carry_found(
    plan: &Plan,
    stack: &[OnStack],
    view: &View,
    settled_presentations: &[Instance],
    (into, into_path): (Instance, &[Step]),
    (from, from_path): (Instance, &[Step]),
    budget: &mut Budget,
) -> Option<Carry> {
    let t = plan.tables();
    path_size(plan, into_path, budget)?;
    path_size(plan, from_path, budget)?;
    if into == from {
        return None;
    }
    let at = stack.iter().position(|one| one.instance == into)?;
    let held = view.instances.get(at).filter(|held| held.instance == into)?;
    let (into_node, into_component, into_arm) = used(t, held, *stack.get(at)?, into_path, budget)?;
    let (holder, from_view, presented) = match stack.iter().position(|one| one.instance == from) {
        Some(at) => (Holder::Presented(at), view.instances.get(at).filter(|held| held.instance == from)?, *stack.get(at)?),
        None => {
            budget.take_opt(u32::try_from(view.left.len()).unwrap_or(u32::MAX))?;
            let k = view.left.iter().position(|one| one.view.instance == from)?;
            let one = view.left.get(k)?;
            (Holder::Left(k), &one.view, one.presented)
        }
    };
    let (from_node, from_component, from_arm) = used(t, from_view, presented, from_path, budget)?;
    if from_component != into_component || made::placed(t, into_arm) != made::placed(t, from_arm) {
        return None;
    }
    let placed = made::placed(t, into_arm).then_some((into, from_arm, into_component));
    // The move resolves slot trees and splits both lists once.
    let lists = held.nested.len().saturating_add(from_view.nested.len());
    budget.take_opt(u32::try_from(lists.saturating_mul(2)).unwrap_or(u32::MAX))?;
    // Charge up front for snapshotting the carried subtree's take-off binding
    // values and prior carry easing state (and on separate `.riv` per-row
    // artboards, the vacated source handle snapshot).
    if placed.is_some() {
        let mut inside = vec![false; from_view.nested.len()];
        if let Some(slot) = inside.get_mut(from_node) {
            *slot = true;
        }
        let charge_vacated = !view.shared_surface && matches!(holder, Holder::Presented(_));
        for (i, node) in from_view.nested.iter().enumerate() {
            let in_sub = i == from_node || node.parent.is_some_and(|p| inside.get(p as usize).copied().unwrap_or(false));
            if in_sub {
                if let Some(slot) = inside.get_mut(i) {
                    *slot = true;
                }
                let mut node_cost = node
                    .state
                    .written
                    .len()
                    .saturating_add(node.state.carry_easing.as_ref().map_or(0, |ce| ce.units() as usize))
                    .saturating_add(1);
                if charge_vacated {
                    node_cost = node_cost
                        .saturating_add(node.state.made.len())
                        .saturating_add(node.state.follow_motions.len())
                        .saturating_add(node.state.live_motions.len())
                        .saturating_add(node.state.showing.len());
                }
                budget.take_opt(u32::try_from(node_cost).unwrap_or(u32::MAX))?;
                let max_val = budget.max_value_size();
                for value in node.state.written.iter().flatten() {
                    let size = value.size_with(max_val).unwrap_or(u32::MAX);
                    budget.take_opt(size)?;
                }
            }
        }
    }
    let timing = match holder {
        Holder::Presented(_) => match stack.get(at).map(|on| on.shown) {
            Some(Shown::Entry(route)) => t
                .stack_routes
                .get(route.index())
                .and_then(|row| row.timing)
                .unwrap_or_else(PresentationTiming::default_timing)
                .enter,
            _ => PresentationTiming::default_timing().enter,
        },
        Holder::Left(_) => match presented.shown {
            Shown::Entry(route) => t
                .stack_routes
                .get(route.index())
                .and_then(|row| row.timing)
                .unwrap_or_else(PresentationTiming::default_timing)
                .exit,
            _ => PresentationTiming::default_timing().exit,
        },
    };
    let props = &from_view.nested.get(from_node)?.state.props;
    let max_val = budget.max_value_size();
    let size = props.iter().map(|value| value.measure_with(max_val).map_or(u32::MAX, |measure| measure.size)).fold(0u32, u32::saturating_add);
    budget.take_opt(size)?;
    let fresh = start_from(t, from_component, props.clone(), &[], Some((&view.environment, &from_view.place)), settled_presentations, budget).ok()?;
    Some(Carry { into: (at, into_node), from: (holder, from_node), fresh, placed, timing })
}

/// The instance `path` names under `view`, presented as `route`, when it is
/// live, worked out and the instance of a use: its place in `nested`, its
/// component, and its placing arm.
fn used(t: &Tables, view: &InstanceView, route: OnStack, path: &[Step], budget: &mut Budget) -> Option<(usize, ComponentId, ArmId)> {
    let last = path.last()?;
    let region = t.regions.get(last.region.index())?;
    if region.kind == RegionKind::Children {
        return None;
    }
    let arm_pos = match last.key {
        Key::Arm(pos) => pos,
        Key::Row(_) => 0,
    };
    let arm = t.arm_at(last.region, arm_pos)?;
    if !matches!(t.arms.get(arm.index()).map(|a| a.shows), Some(Shows::Component { .. })) {
        return None;
    }
    let (Some(node), component) = find(t, view, route, path, budget)? else {
        return None;
    };
    let node = usize::try_from(node).ok()?;
    (!view.nested.get(node)?.state.fresh).then_some((node, component, arm))
}

/// Carry what step 1 found ([`carry_found`], which charged it): the use it
/// went into takes the state of the use it came from and every instance
/// under it, and is worked out by step 11 whole where it is now, keeping
/// its own slots and writing only what differs from what was last written;
/// the use it came from starts again, with nothing under it. For a placed
/// use, returns the replaced placeholder state so step 11 drops it and
/// moves the carried subtree by command.
pub(crate) fn carry(t: &Tables, view: &mut View, found: Carry) -> Option<CarriedPlaced> {
    let Carry { into: (at, into_node), from: (holder, from_node), mut fresh, placed, timing } = found;
    let shared_surface = view.shared_surface;
    let (target_next, target_kept_root, target_comps, into_chain) = {
        let target = view.instances.get(at)?;
        let kept_root = if !shared_surface && placed.is_some() {
            target.nested.get(into_node).and_then(|n| n.state.made_with)
        } else {
            None
        };
        let (comps, slots) = resolve_nested_tree(t, &target.nested);
        let chain = slot_chain_at(&slots, into_node);
        (target.next_id, kept_root, comps, chain)
    };
    let source = match holder {
        Holder::Presented(at) => view.instances.get_mut(at),
        Holder::Left(k) => view.left.get_mut(k).map(|one| &mut one.view),
    };
    let Some(source) = source else { return None };
    let from_instance = source.instance;
    let from_asleep = source.asleep;
    // The content made in what moves keeps its ids on a shared surface, so
    // neither instance gives any of the other's ids again.
    let source_next = source.next_id;
    if shared_surface {
        source.next_id = source.next_id.max(target_next);
    }
    let (source_comps, source_slots) = resolve_nested_tree(t, &source.nested);
    let source_parents: Vec<Option<usize>> = source.nested.iter().map(|n| n.parent.map(|p| p as usize)).collect();
    let from_chain = slot_chain_at(&source_slots, from_node);
    // The instances under a node come after it, so its own place is the
    // same once they are taken out.
    let (kept, mut moved, moved_orig) = split(core::mem::take(&mut source.nested), from_node);
    source.nested = kept;
    let Some(top) = source.nested.get_mut(from_node) else { return None };
    let source_kept_root = if !shared_surface && placed.is_some() {
        top.state.made_with
    } else {
        None
    };
    if source_kept_root.is_some() {
        // Keep `from`'s existing root box in place so an active `.riv`
        // `LiveMove` flying element never loses its parent; `from` resets
        // bindings, arms, and children inside it.
        fresh.made_with = source_kept_root;
    }
    let mut state = core::mem::replace(&mut top.state, fresh);
    let vacated = if !shared_surface
        && matches!(holder, Holder::Presented(_))
        && let Some((_, _, comp)) = placed
    {
        let snapshot_state = ComponentView {
            slots: Vec::new(),
            props: Vec::new(),
            item: None,
            written: Vec::new(),
            inputs: Vec::new(),
            showing: state.showing.clone(),
            made: state.made.clone(),
            made_with: state.made_with,
            exit_defs: Vec::new(),
            follow_defs: Vec::new(),
            follow_motions: state.follow_motions.clone(),
            shared_defs: Vec::new(),
            motion_defs: Vec::new(),
            live_motions: state.live_motions.clone(),
            carry_easing: state.carry_easing.clone(),
            carry_defs: None,
            fresh: false,
        };
        let snapshot_nested: Vec<DetachedNode> = moved
            .iter()
            .zip(&moved_orig)
            .map(|((parent, step, st), &orig)| DetachedNode {
                parent: *parent,
                step: step.clone(),
                component: source_comps.get(orig).copied().flatten(),
                state: ComponentView {
                    slots: Vec::new(),
                    props: Vec::new(),
                    item: None,
                    written: Vec::new(),
                    inputs: Vec::new(),
                    showing: st.showing.clone(),
                    made: st.made.clone(),
                    made_with: st.made_with,
                    exit_defs: Vec::new(),
                    follow_defs: Vec::new(),
                    follow_motions: st.follow_motions.clone(),
                    shared_defs: Vec::new(),
                    motion_defs: Vec::new(),
                    live_motions: st.live_motions.clone(),
                    carry_easing: st.carry_easing.clone(),
                    carry_defs: None,
                    fresh: false,
                },
            })
            .collect();
        Some(VacatedPlaced {
            from: from_instance,
            from_node: u32::try_from(from_node).ok()?,
            component: comp,
            state: snapshot_state,
            nested: snapshot_nested,
            keep_root_elements: source_kept_root.is_some(),
        })
    } else {
        None
    };
    // Compare the full ancestor slot chain supplied to `from_node` against
    // `into_node`. At any forwarding depth where the supplied slot-fill
    // component differs, detach every `RegionKind::Children` subtree consuming
    // that source supplier from `moved` and clear its parent's `showing` entry
    // so `into` never reuses `RouteA`'s fill state as `RouteB`'s fill. On a
    // shared surface, retain each detached subtree with its pre-resolved
    // `ComponentId`s so step 11 drops all nested engine roots cleanly.
    let mut detached_supplier: Vec<bool> = vec![false; source_comps.len()];
    let mut any_detached_slot = false;
    for (depth, &(from_comp, supplier)) in from_chain.iter().enumerate() {
        if into_chain.get(depth).map(|(c, _)| *c) != Some(from_comp)
            && let Some(flag) = detached_supplier.get_mut(supplier)
        {
            *flag = true;
            any_detached_slot = true;
        }
    }
    let mut dropped_slots: Vec<(ComponentId, ComponentView, Vec<DetachedNode>)> = Vec::new();
    if any_detached_slot && !moved.is_empty() {
        let mut dropped: Vec<bool> = vec![false; moved.len()];
        let mut dropped_root_of: Vec<Option<usize>> = vec![None; moved.len()];
        let mut clear_showing: Vec<(Option<usize>, RegionId)> = Vec::new();
        for (i, ((parent, step, _), &orig)) in moved.iter().zip(&moved_orig).enumerate() {
            let parent_idx = parent.map(|p| p as usize);
            if let Some(p) = parent_idx
                && dropped.get(p).copied().unwrap_or(false)
            {
                dropped[i] = true;
                dropped_root_of[i] = dropped_root_of.get(p).copied().flatten();
                continue;
            }
            let Some(region) = t.regions.get(step.region.index()) else { continue };
            if region.kind == RegionKind::Children {
                let consumed_supplier = source_parents
                    .get(orig)
                    .copied()
                    .flatten()
                    .and_then(|p| source_slots.get(p).copied().flatten())
                    .map(|(_, _, supplier)| supplier);
                if consumed_supplier.is_some_and(|s| detached_supplier.get(s).copied().unwrap_or(false)) {
                    dropped[i] = true;
                    dropped_root_of[i] = Some(i);
                    clear_showing.push((parent_idx, step.region));
                }
            }
        }
        for (parent_idx, region_id) in clear_showing {
            let Some(region) = t.regions.get(region_id.index()) else { continue };
            let Some(comp_row) = t.components.get(region.component.index()) else { continue };
            let Some(pos) = region_id.0.checked_sub(comp_row.regions.start) else { continue };
            let target_state = match parent_idx {
                None => &mut state,
                Some(p) => match moved.get_mut(p) {
                    Some((_, _, st)) => st,
                    None => continue,
                },
            };
            if let Some(slot) = target_state.showing.get_mut(pos as usize) {
                *slot = None;
            }
        }
        let mut kept_remap: Vec<Option<u32>> = vec![None; moved.len()];
        let mut kept_moved: Vec<Moved> = Vec::with_capacity(moved.len());
        let mut drop_bucket: Vec<Option<usize>> = vec![None; moved.len()];
        let mut drop_remap: Vec<Option<u32>> = vec![None; moved.len()];
        for (i, ((parent, step, node_state), orig)) in moved.into_iter().zip(moved_orig).enumerate() {
            if !dropped[i] {
                let new_parent = parent.and_then(|p| kept_remap.get(p as usize).copied().flatten());
                kept_remap[i] = u32::try_from(kept_moved.len()).ok();
                kept_moved.push((new_parent, step, node_state));
            } else if shared_surface {
                let comp = source_comps.get(orig).copied().flatten();
                if dropped_root_of[i] == Some(i) {
                    if let Some(root_comp) = comp {
                        let bucket = dropped_slots.len();
                        drop_bucket[i] = Some(bucket);
                        dropped_slots.push((root_comp, node_state, Vec::new()));
                    }
                } else if let Some(root_i) = dropped_root_of[i]
                    && let Some(bucket) = drop_bucket.get(root_i).copied().flatten()
                    && let Some((_, _, kids)) = dropped_slots.get_mut(bucket)
                {
                    let new_parent = match parent.map(|p| p as usize) {
                        Some(p) if p == root_i => None,
                        Some(p) => drop_remap.get(p).copied().flatten(),
                        None => None,
                    };
                    drop_remap[i] = u32::try_from(kids.len()).ok();
                    kids.push(DetachedNode {
                        parent: new_parent,
                        step,
                        component: comp,
                        state: node_state,
                    });
                }
            }
        }
        moved = kept_moved;
    }
    // Snapshot take-off binding values and prior carry easing state for every
    // carried node before `clear_command_handles` clears them on separate `.riv`
    // artboards. After `grafted`, `state` sits at `into_node` and `moved[k]`
    // sits at `into_node + 1 + k`, so `take_off` is strictly sorted by `old_node`.
    let take_off = if placed.is_some() {
        let base_node = u32::try_from(into_node).ok()?;
        let mut snap = Vec::with_capacity(moved.len().saturating_add(1));
        snap.push(CarryNodeTakeOff {
            old_node: base_node,
            written: state.written.clone(),
            prev_easing: state.carry_easing.take(),
        });
        for (k, (_, _, child_state)) in moved.iter_mut().enumerate() {
            let child_node = base_node.checked_add(1)?.checked_add(u32::try_from(k).ok()?)?;
            snap.push(CarryNodeTakeOff {
                old_node: child_node,
                written: child_state.written.clone(),
                prev_easing: child_state.carry_easing.take(),
            });
        }
        snap
    } else {
        Vec::new()
    };
    if !shared_surface && placed.is_some() {
        clear_command_handles(&mut state);
        // Keep `into`'s existing root box in place so an active `.riv`
        // `LiveMove` flying element never loses its parent; step 11 updates
        // bindings, arms, children, and follow motions inside it.
        state.made_with = target_kept_root;
        for (_, _, child_state) in &mut moved {
            clear_command_handles(child_state);
        }
    } else {
        // Worked out whole by step 11 where it is now.
        state.fresh = true;
    }
    let Some(target) = view.instances.get_mut(at) else { return None };
    if shared_surface || placed.is_none() {
        target.next_id = target.next_id.max(source_next);
    }
    let (kept, replaced_moved, replaced_orig) = split(core::mem::take(&mut target.nested), into_node);
    let replaced_nested: Vec<DetachedNode> = replaced_moved
        .into_iter()
        .zip(replaced_orig)
        .map(|((parent, step, state), orig)| DetachedNode {
            parent,
            step,
            component: target_comps.get(orig).copied().flatten(),
            state,
        })
        .collect();
    let (nested, replaced_state) = grafted(kept, into_node, moved, state);
    target.nested = nested;
    let (into, from_arm, replaced_component) = placed?;
    let replaced_state = replaced_state?;
    let into_node = u32::try_from(into_node).ok()?;
    Some(CarriedPlaced {
        shared_surface,
        from: from_instance,
        from_asleep,
        into,
        into_node,
        from_arm,
        replaced_component,
        replaced_state,
        replaced_nested,
        keep_replaced_root: !shared_surface && target_kept_root.is_some(),
        vacated,
        dropped_slots,
        take_off,
        timing,
    })
}

/// What one instance moved holds: the one above it by its place among the
/// moved ones (`None` for one right under the node they were under), its
/// step and its state.
pub(crate) type Moved = (Option<u32>, Step, ComponentView);

/// `nested` split in two: the instances not under the one at `at`, each
/// naming the one above it by its new place, and those under it, in order
/// ([`Moved`]), together with each moved node's original index in `nested`.
fn split(nested: Vec<Nested>, at: usize) -> (Vec<Nested>, Vec<Moved>, Vec<usize>) {
    let mut kept_places: Vec<Option<u32>> = vec![None; nested.len()];
    let mut moved_places: Vec<Option<u32>> = vec![None; nested.len()];
    let (mut kept, mut moved, mut moved_orig) = (Vec::with_capacity(nested.len()), Vec::new(), Vec::new());
    for (i, node) in nested.into_iter().enumerate() {
        let parent = node.parent.map(|parent| parent as usize);
        let inside = match parent {
            Some(parent) if parent == at => Some(None),
            Some(parent) => moved_places.get(parent).copied().flatten().map(Some),
            None => None,
        };
        match inside {
            Some(above) => {
                if let Some(place) = moved_places.get_mut(i) {
                    *place = u32::try_from(moved.len()).ok();
                }
                moved.push((above, node.step, node.state));
                moved_orig.push(i);
            }
            None => {
                let parent = node.parent.and_then(|parent| kept_places.get(parent as usize).copied().flatten());
                if let Some(place) = kept_places.get_mut(i) {
                    *place = u32::try_from(kept.len()).ok();
                }
                kept.push(Nested { parent, ..node });
            }
        }
    }
    (kept, moved, moved_orig)
}

/// `nested`, which holds nothing under the one at `at`, with `state` in
/// that one's place and `moved` under it, right after it; also returns the
/// state that was replaced at `at`.
fn grafted(nested: Vec<Nested>, at: usize, moved: Vec<Moved>, state: ComponentView) -> (Vec<Nested>, Option<ComponentView>) {
    let shift = u32::try_from(moved.len()).unwrap_or(u32::MAX);
    let here = u32::try_from(at).unwrap_or(u32::MAX);
    let mut out: Vec<Nested> = Vec::with_capacity(nested.len().saturating_add(moved.len()));
    let (mut moved, mut state) = (Some(moved), Some(state));
    let mut replaced = None;
    for (i, node) in nested.into_iter().enumerate() {
        let parent = node.parent.map(|parent| if parent > here { parent.saturating_add(shift) } else { parent });
        if i == at {
            let next_state = match state.take() {
                Some(next) => {
                    replaced = Some(node.state);
                    next
                }
                None => node.state,
            };
            out.push(Nested { parent, step: node.step, state: next_state });
            let base = u32::try_from(out.len()).unwrap_or(u32::MAX);
            for (above, step, state) in moved.take().unwrap_or_default() {
                out.push(Nested { parent: Some(above.map_or(here, |above| base.saturating_add(above))), step, state });
            }
        } else {
            out.push(Nested { parent, ..node });
        }
    }
    (out, replaced)
}

/// What the root reads for a prop: the record's state, what is known and
/// `now`, plus an optional pure inspection [`crate::eval::QueryMask`].
pub(crate) struct Root<'a> {
    pub record: &'a Record,
    pub now: Moment,
    pub query_mask: crate::eval::QueryMask,
}

impl Root<'_> {
    fn reads(&self) -> Reads<'_> {
        let env = Env {
            now: self.now,
            known: &self.record.known,
        };
        let mut reads = self.record.state.reads(Some(env), &[], &[]);
        reads.query_mask = self.query_mask;
        reads
    }
}

/// The value a route gives prop `position` of its component, worked out
/// over the root and checked against the prop's type. An action prop has
/// none. A row of the router's stack works it out with the entry it shows
/// as its one parameter.
fn prop_value(t: &Tables, on: OnStack, position: usize, root: &Root<'_>, budget: &mut Budget) -> RunResult<Value> {
    let route = match on.shown {
        Shown::Route(route) => route,
        Shown::Entry(route) => return row_value(t, route, on.instance, position, root, budget),
    };
    let (Some(row), Some(fill)) = (
        t.routes.get(route.index()),
        t.route_props_of(route).and_then(|rows| rows.get(position)),
    ) else {
        return Err(budget.fail_mismatch());
    };
    let id = RoutePropId(row.props.start.saturating_add(u32::try_from(position).unwrap_or(u32::MAX)));
    let fail_body = Body::Prop(id);
    let Fill::Value(code) = fill.fill else {
        return Ok(Value::None);
    };
    let ty = match t.props_of(row.component).and_then(|props| props.get(position)).map(|prop| prop.ty) {
        Some(PropType::Value(ty)) => ty,
        _ => return Err(budget.fail_mismatch()),
    };
    budget.spend_body(1, fail_body)?;
    let out = evaluate_body_and_spend(t, code, &root.reads(), fail_body, budget)?;
    if !t.fits_with(&out.value, ty, budget.max_value_size()) {
        return Err(budget.fail_body(fail_body, end_of(code.len), TripKind::DoesNotFit));
    }
    Ok(out.value)
}

/// The value a row of the router's stack gives prop `position`, worked
/// out over the root with the entry as its one parameter. Instance 0 is no
/// entry's id; sizing a row at admission (`presenting_work`) stands an
/// entry in for one: id 1, the first a stack gives, so it fits the entries'
/// type, with empty parameter texts and an empty query.
fn row_value(
    t: &Tables,
    route: primer_plan::StackRouteId,
    instance: Instance,
    position: usize,
    root: &Root<'_>,
    budget: &mut Budget,
) -> RunResult<Value> {
    let (Some(row), Some(fill)) = (
        t.stack_routes.get(route.index()),
        t.stack_props_of(route).and_then(|rows| rows.get(position)),
    ) else {
        return Err(budget.fail_mismatch());
    };
    let id = StackPropId(row.props.start.saturating_add(u32::try_from(position).unwrap_or(u32::MAX)));
    let fail_body = Body::StackProp(id);
    let Fill::Value(code) = fill.fill else {
        return Ok(Value::None);
    };
    let ty = match t.props_of(row.component).and_then(|props| props.get(position)).map(|prop| prop.ty) {
        Some(PropType::Value(ty)) => ty,
        _ => return Err(budget.fail_mismatch()),
    };
    budget.spend_body(1, fail_body)?;
    let found = root
        .record
        .router
        .and_then(|slot| root.record.state.slots.get(slot.index()))
        .and_then(|value| router::find(value, instance))
        .cloned();
    let entry = match found {
        Some(entry) => entry,
        None if instance.0 == 0 => Value::Record(vec![
            Value::Number(primer_plan::Number::saturate(1.0)),
            Value::Number(primer_plan::Number::saturate(f64::from(route.0))),
            Value::List(vec![Value::Text(String::new()); row.params.len as usize]),
            Value::Text(String::new()),
        ]),
        None => return Err(budget.fail_mismatch()),
    };
    let max_val = budget.max_value_size();
    let measure = entry.measure_with(max_val).ok_or_else(|| budget.fail_mismatch())?;
    budget.spend_body_at(measure.size, 0, fail_body)?;
    let params = [entry];
    let measures = [measure];
    let reads = Reads {
        params: &params,
        param_measures: &measures,
        ..root.reads()
    };
    let out = evaluate_body_and_spend(t, code, &reads, fail_body, budget)?;
    if !t.fits_with(&out.value, ty, max_val) {
        return Err(budget.fail_body(fail_body, end_of(code.len), TripKind::DoesNotFit));
    }
    Ok(out.value)
}

/// What an arm's props read besides constants: the state of the instance
/// above, and in a `for` the item and its index.
struct Above<'a> {
    state: &'a ComponentView,
    item: &'a [Value],
    measures: &'a [Measure],
    environment: Option<(&'a Environment, &'a Place)>,
    settled_presentations: &'a [Instance],
}

/// Shared evaluation for arm prop fills and slot prop fills over `above`.
fn eval_above_prop(
    t: &Tables,
    component: ComponentId,
    props_start: u32,
    fill: ArmPropFill,
    position: usize,
    above: &Above<'_>,
    budget: &mut Budget,
) -> RunResult<Value> {
    let id = ArmPropId(props_start.saturating_add(u32::try_from(position).unwrap_or(u32::MAX)));
    let fail_body = Body::ArmProp(id);
    let ArmPropFill::Value(code) = fill else {
        return Ok(Value::None);
    };
    let ty = match t.props_of(component).and_then(|props| props.get(position)).map(|prop| prop.ty) {
        Some(PropType::Value(ty)) => ty,
        _ => return Err(budget.fail_mismatch()),
    };
    budget.spend_body(1, fail_body)?;
    let reads = Reads {
        own: &above.state.slots,
        props: &above.state.props,
        params: above.item,
        param_measures: above.measures,
        environment: above.environment,
        settled_presentations: above.settled_presentations,
        ..Reads::NOTHING
    };
    let out = evaluate_body_and_spend(t, code, &reads, fail_body, budget)?;
    if !t.fits_with(&out.value, ty, budget.max_value_size()) {
        return Err(budget.fail_body(fail_body, end_of(code.len), TripKind::DoesNotFit));
    }
    Ok(out.value)
}

/// The value an arm gives prop `position` of its component, worked out over
/// the instance above it, as a route's is over the root.
fn arm_prop_value(t: &Tables, arm: ArmId, position: usize, above: &Above<'_>, budget: &mut Budget) -> RunResult<Value> {
    let (Some(Shows::Component { component, props }), Some(fill)) = (
        t.arms.get(arm.index()).map(|row| row.shows),
        t.arm_props_of(arm).and_then(|rows| rows.get(position)),
    ) else {
        return Err(budget.fail_mismatch());
    };
    eval_above_prop(t, component, props.start, fill.fill, position, above, budget)
}

/// The value an arm's slot fill gives prop `position` of its slot component,
/// worked out over the caller instance's state (and, in a `for`, the row's
/// item and index).
fn slot_prop_value(t: &Tables, arm: ArmId, position: usize, above: &Above<'_>, budget: &mut Budget) -> RunResult<Value> {
    let (Some(slot), Some(fill)) = (
        t.arms.get(arm.index()).and_then(|row| row.slot),
        t.slot_props_of(arm).and_then(|rows| rows.get(position)),
    ) else {
        return Err(budget.fail_mismatch());
    };
    eval_above_prop(t, slot.component, slot.props.start, fill.fill, position, above, budget)
}

/// Pre-validated starting prop and own-slot values for [`component_view`].
#[derive(Clone, Copy)]
struct Given<'a> {
    props: &'a [Value],
    own: &'a [Option<Value>],
}

impl Given<'_> {
    const EMPTY: Given<'static> = Given { props: &[], own: &[] };
}

/// One pre-validated starting prop value from [`component_view`], charged by
/// its size before it is copied.
fn given_prop_value(values: &[Value], position: usize, budget: &mut Budget) -> RunResult<Value> {
    let value = values.get(position).ok_or_else(|| budget.fail_mismatch())?;
    let size = value.size_with(budget.max_value_size()).unwrap_or(u32::MAX);
    budget.spend_view(size.saturating_add(1))?;
    Ok(value.clone())
}

/// Where a prop's value is worked out from.
enum From<'a, 'r> {
    Root(OnStack, &'a Root<'r>),
    Above(ArmId, Above<'a>),
    Slot(ArmId, Above<'a>),
    Given(&'a [Value]),
}

impl From<'_, '_> {
    fn value(&self, t: &Tables, position: usize, budget: &mut Budget) -> RunResult<Value> {
        match self {
            From::Root(route, root) => prop_value(t, *route, position, root, budget),
            From::Above(arm, above) => arm_prop_value(t, *arm, position, above, budget),
            From::Slot(arm, above) => slot_prop_value(t, *arm, position, above, budget),
            From::Given(values) => given_prop_value(values, position, budget),
        }
    }
}

/// An instance worked out from its props: every own slot's starting value
/// from `given_own` when supplied or from its declared `start` over the
/// props (each checked against its type), and nothing written or showing yet.
fn start_from(
    t: &Tables,
    component: ComponentId,
    values: Vec<Value>,
    given_own: &[Option<Value>],
    environment: Option<(&Environment, &Place)>,
    settled_presentations: &[Instance],
    budget: &mut Budget,
) -> RunResult<ComponentView> {
    let (Some(slots), Some(bindings), Some(inputs), Some(regions), Some(row)) = (
        t.component_slots_of(component),
        t.bindings_of(component),
        t.inputs_of(component),
        t.regions_of(component),
        t.components.get(component.index()),
    ) else {
        return Err(budget.fail_mismatch());
    };
    let mut own = Vec::with_capacity(slots.len());
    for (offset, slot) in (0u32..).zip(slots) {
        if let Some(Some(value)) = given_own.get(offset as usize) {
            let size = value.size_with(budget.max_value_size()).unwrap_or(u32::MAX);
            budget.spend_view(size.saturating_add(1))?;
            own.push(value.clone());
            continue;
        }
        let id = OwnSlotId(row.slots.start.saturating_add(offset));
        let fail_body = Body::OwnStart(id);
        budget.spend_body(1, fail_body)?;
        let reads = Reads {
            props: &values,
            environment,
            settled_presentations,
            ..Reads::NOTHING
        };
        let out = evaluate_body_and_spend(t, slot.start, &reads, fail_body, budget)?;
        if !t.fits_with(&out.value, slot.ty, budget.max_value_size()) {
            return Err(budget.fail_body(fail_body, end_of(slot.start.len), TripKind::DoesNotFit));
        }
        own.push(out.value);
    }
    let follows_len = t.follows_of(component).len();
    let motions_len = t.motions_of(component).len();
    let slots_work = follows_len.saturating_add(motions_len);
    if slots_work > 0 {
        budget.spend_view(u32::try_from(slots_work).unwrap_or(u32::MAX))?;
    }
    Ok(ComponentView {
        slots: own,
        props: values,
        item: None,
        written: vec![None; bindings.len()],
        inputs: vec![None; inputs.len()],
        showing: regions
            .iter()
            .map(|region| (region.kind == RegionKind::For).then_some(0))
            .collect(),
        made: vec![None; regions.len()],
        made_with: None,
        exit_defs: Vec::new(),
        follow_defs: Vec::new(),
        shared_defs: Vec::new(),
        follow_motions: vec![None; follows_len],
        motion_defs: Vec::new(),
        live_motions: vec![None; motions_len],
        carry_easing: None,
        carry_defs: None,
        fresh: true,
    })
}

/// Work a presented instance out from nothing: every prop over the root,
/// then every own slot's starting value over the props, each checked
/// against its type. Nothing is written or shown yet.
pub(crate) fn start(
    t: &Tables,
    route: OnStack,
    root: &Root<'_>,
    environment: Option<(&Environment, &Place)>,
    budget: &mut Budget,
) -> Result<ComponentView, Fault> {
    start_inner(t, route, root, environment, budget).map_err(|Failed| budget.take_fault())
}

fn start_inner(
    t: &Tables,
    route: OnStack,
    root: &Root<'_>,
    environment: Option<(&Environment, &Place)>,
    budget: &mut Budget,
) -> RunResult<ComponentView> {
    let component = component_of(t, route).ok_or_else(|| budget.fail_mismatch())?;
    let props = t.props_of(component).ok_or_else(|| budget.fail_mismatch())?;
    let mut values = Vec::with_capacity(props.len());
    for position in 0..props.len() {
        values.push(prop_value(t, route, position, root, budget)?);
    }
    start_from(t, component, values, &[], environment, root.record.settled_presentations(), budget)
}

/// What a `scene` reaches once its arguments are worked out and the
/// actions its call came to have run: for each instance a component action
/// ran on, the own slots it stores, by position, and the triggers it fires;
/// and the root action it reaches with its arguments, if any.
pub(crate) struct Reached {
    pub ran: Vec<Ran>,
    pub root: Option<(ActionId, Vec<Value>)>,
}

/// One component action a `scene` ran: the instance, by its place in
/// [`InstanceView::nested`] (`None` for the presented instance), the own
/// slots it stores and the triggers it fires.
pub(crate) struct Ran {
    pub node: Option<u32>,
    pub stores: Vec<(u16, Value)>,
    pub fires: Vec<(ObjectId, StrId)>,
    pub haptics: Vec<(crate::effect::HapticPreset, f32)>,
}

/// A presented instance as a `scene` reads it: the route that presented
/// it, its state, and the instances under it.
pub(crate) struct Held<'a> {
    pub route: OnStack,
    pub top: &'a ComponentView,
    pub nested: &'a [Nested],
    pub environment: Option<(&'a Environment, &'a Place)>,
    pub settled_presentations: &'a [Instance],
}

/// Resolve a nested instance `node` in `nested` by walking its ancestor chain
/// top-down (at most `MAX_VIEW_DEPTH` steps), returning its component, how its
/// props and action props are filled, its active slot context, and the parent
/// instance its action props call up into (`above`).
fn resolve_nested(t: &Tables, max_view_depth: u32, nested: &[Nested], node: u32) -> Option<(ComponentId, Filled, Option<SlotContext>, Option<u32>)> {
    let mut chain: Vec<u32> = Vec::new();
    let mut cur = Some(node);
    for _ in 0..=(max_view_depth as usize) {
        let Some(idx) = cur else { break };
        chain.push(idx);
        cur = nested.get(idx as usize)?.parent;
    }
    if cur.is_some() {
        return None;
    }
    chain.reverse();
    let mut slots: Vec<(u32, Option<SlotContext>)> = Vec::with_capacity(chain.len());
    let mut cur_slot: Option<SlotContext> = None;
    let mut last = None;
    for idx in chain {
        let entry = nested.get(idx as usize)?;
        let region = t.regions.get(entry.step.region.index())?;
        let (comp, filled, next_slot, above) = if region.kind == RegionKind::Children {
            let ctx = cur_slot?;
            let next_slot = ctx.caller.to_opt().and_then(|c| slots.iter().find(|(id, _)| *id == c).and_then(|(_, s)| *s));
            let filled = Filled::Slot {
                arm: ctx.arm,
                caller: ctx.caller,
                row_holder: ctx.row_holder,
            };
            (ctx.component, filled, next_slot, ctx.caller.to_opt())
        } else {
            let arm = match entry.step.key {
                Key::Arm(arm) => region.arms.nth(arm)?,
                Key::Row(_) => region.arms.nth(0)?,
            };
            let comp = arm_component(t, arm)?;
            let next_slot = t.arms.get(arm.index()).and_then(|row| row.slot).map(|fill| SlotContext {
                arm,
                component: fill.component,
                caller: NodeRef::from_opt(entry.parent),
                row_holder: NodeRef::from_opt((region.kind == RegionKind::For).then_some(idx)),
            });
            (comp, Filled::Arm(arm), next_slot, entry.parent)
        };
        slots.push((idx, next_slot));
        cur_slot = next_slot;
        last = Some((comp, filled, next_slot, above));
    }
    last
}

/// Resolves the [`ComponentId`] of every nested instance in `nested` (in one
/// forward pass, since each parent appears earlier in `nested`).
pub(crate) fn nested_components(t: &Tables, nested: &[Nested]) -> Vec<Option<ComponentId>> {
    let mut comps: Vec<Option<ComponentId>> = Vec::with_capacity(nested.len());
    let mut slots: Vec<Option<SlotContext>> = Vec::with_capacity(nested.len());
    for (idx, entry) in nested.iter().enumerate() {
        let parent_slot = entry.parent.and_then(|p| slots.get(p as usize).copied().flatten());
        let resolved = t.regions.get(entry.step.region.index()).and_then(|region| {
            if region.kind == RegionKind::Children {
                let ctx = parent_slot?;
                let next_slot = ctx.caller.to_opt().and_then(|c| slots.get(c as usize).copied().flatten());
                Some((ctx.component, next_slot))
            } else {
                let arm = match entry.step.key {
                    Key::Arm(arm) => region.arms.nth(arm)?,
                    Key::Row(_) => region.arms.nth(0)?,
                };
                let comp = arm_component(t, arm)?;
                let idx_u32 = u32::try_from(idx).ok()?;
                let next_slot = t.arms.get(arm.index()).and_then(|row| row.slot).map(|fill| SlotContext {
                    arm,
                    component: fill.component,
                    caller: NodeRef::from_opt(entry.parent),
                    row_holder: NodeRef::from_opt((region.kind == RegionKind::For).then_some(idx_u32)),
                });
                Some((comp, next_slot))
            }
        });
        match resolved {
            Some((comp, next_slot)) => {
                comps.push(Some(comp));
                slots.push(next_slot);
            }
            None => {
                comps.push(None);
                slots.push(None);
            }
        }
    }
    comps
}

impl Held<'_> {
    /// The instance at `node`: its state, its component, where its props
    /// come from, and the instance above it (`None` for the presented one).
    fn at(&self, plan: &Plan, node: Option<u32>) -> Option<(&ComponentView, ComponentId, Filled, Option<Option<u32>>)> {
        let t = plan.tables();
        let Some(i) = node else {
            return Some((self.top, component_of(t, self.route)?, Filled::Route(self.route), None));
        };
        let nested = self.nested.get(i as usize)?;
        let (component, filled, _, above) = resolve_nested(t, plan.limits().max_view_depth, self.nested, i)?;
        Some((&nested.state, component, filled, Some(above)))
    }
}

/// What a `scene` heard, read from its row: what it does, the values it
/// carries, its argument bodies (borrowed from the plan and
/// read one at a time, so a trip in the first costs nothing for the rest),
/// and the parameters of what it does.
struct HeardRow<'t> {
    does: Does,
    fields: &'t [primer_plan::FieldRow],
    bodies: Bodies<'t>,
    params: &'t [primer_plan::FieldRow],
}

/// A heard row's argument bodies, as the plan holds them, with the id of
/// the first.
enum Bodies<'t> {
    Handler(&'t [primer_plan::ArgumentRow], u32),
    Engine(&'t [primer_plan::EventArgumentRow], u32),
}

impl Bodies<'_> {
    /// Each body's code and the body it is, in order.
    fn iter(&self) -> impl Iterator<Item = (primer_plan::Code, Body)> + '_ {
        let (handler, engine) = match self {
            Bodies::Handler(rows, start) => (Some((*rows, *start)), None),
            Bodies::Engine(rows, start) => (None, Some((*rows, *start))),
        };
        let handler = handler.into_iter().flat_map(|(rows, start)| {
            (0u32..)
                .zip(rows)
                .map(move |(offset, a)| (a.body, Body::Argument(primer_plan::ArgumentId(start.saturating_add(offset)))))
        });
        let engine = engine.into_iter().flat_map(|(rows, start)| {
            (0u32..)
                .zip(rows)
                .map(move |(offset, a)| (a.body, Body::EventArgument(EventArgumentId(start.saturating_add(offset)))))
        });
        handler.chain(engine)
    }
}

fn heard_row(t: &Tables, heard: Heard) -> Option<HeardRow<'_>> {
    match heard {
        Heard::Handler(handler) => {
            let row = t.handlers.get(handler.index())?;
            Some(HeardRow {
                does: row.does,
                fields: t.event_values(handler)?,
                bodies: Bodies::Handler(t.arguments_of(handler)?, row.arguments.start),
                params: t.handler_params(handler)?,
            })
        }
        Heard::Engine(event) => {
            let row = t.engine_events.get(event.index())?;
            Some(HeardRow {
                does: row.does,
                fields: t.engine_event_values(event)?,
                bodies: Bodies::Engine(t.event_arguments_of(event)?, row.arguments.start),
                params: t.engine_event_params(event)?,
            })
        }
    }
}

/// The component a `scene` heard is on.
pub(crate) fn heard_component(t: &Tables, heard: Heard) -> Option<ComponentId> {
    match heard {
        Heard::Handler(handler) => t.handlers.get(handler.index()).map(|row| row.component),
        Heard::Engine(event) => t.engine_events.get(event.index()).map(|row| row.component),
    }
}

/// The values a `scene`'s row carries.
pub(crate) fn heard_values(t: &Tables, heard: Heard) -> Option<&[primer_plan::FieldRow]> {
    match heard {
        Heard::Handler(handler) => t.event_values(handler),
        Heard::Engine(event) => t.engine_event_values(event),
    }
}

/// Step 3 and the component's part of step 4 for a `scene` on the instance
/// `node` names in `held`, for the row it heard, with the values step 1
/// admitted: its arguments over that instance, then what it does. A
/// component action runs over its instance's own slots as one transaction
/// (its stores checked against their types before any lands); an action
/// prop is followed to what filled it. A route's gives its root action. An
/// arm's gives what the instance above does, with the values the arm hands
/// ahead worked out over that instance first (in a `for`, with the item and
/// index the calling row keeps as their parameters), and the call goes on there:
/// one instance up each time, until a component action calls no prop or a
/// route's root action is reached. Nothing is kept here: the step lands the
/// stores, then runs the root action as step 4 runs any. A trip is a fault.
pub(crate) fn reach(
    plan: &Plan,
    held: &Held<'_>,
    node: Option<u32>,
    heard: Heard,
    values: &[Value],
    budget: &mut Budget,
) -> Result<Reached, Fault> {
    reach_inner(plan, held, node, heard, values, budget).map_err(|Failed| budget.take_fault())
}

fn reach_inner(
    plan: &Plan,
    held: &Held<'_>,
    node: Option<u32>,
    heard: Heard,
    values: &[Value],
    budget: &mut Budget,
) -> RunResult<Reached> {
    let t = plan.tables();
    let row = heard_row(t, heard).ok_or_else(|| budget.fail_mismatch())?;
    let value_measures = admit(t, values, row.fields, budget).map_err(|t| budget.fail_check(Body::View, t))?;
    let (state, ..) = held.at(plan, node).ok_or_else(|| budget.fail_mismatch())?;
    // Grown as each argument is worked out and charged.
    let mut args = Vec::new();
    {
        let reads = Reads {
            own: &state.slots,
            props: &state.props,
            params: values,
            param_measures: &value_measures,
            environment: held.environment,
            settled_presentations: held.settled_presentations,
            ..Reads::NOTHING
        };
        for (code, body) in row.bodies.iter() {
            let fail_body = body;
            budget.spend_body(1, fail_body)?;
            let out = evaluate_body_and_spend(t, code, &reads, fail_body, budget)?;
            args.push(out.value);
        }
    }
    let mut measures = admit(t, &args, row.params, budget).map_err(|t| budget.fail_check(Body::View, t))?;
    let mut does = row.does;
    let mut at = node;
    let mut ran = Vec::new();
    // Each turn ends the call, turns an action's call of a prop into that
    // prop on the same instance, or goes one instance up: at most two turns
    // an instance, and a path is at most `MAX_VIEW_DEPTH` instances under
    // the presented one.
    for _ in 0..(plan.limits().max_view_depth as usize).saturating_add(1).saturating_mul(2) {
        let (state, component, filled, above) = held.at(plan, at).ok_or_else(|| budget.fail_mismatch())?;
        match does {
            Does::Action(position) => {
                let row = t.components.get(component.index()).ok_or_else(|| budget.fail_mismatch())?;
                let action = t
                    .component_actions_of(component)
                    .and_then(|actions| actions.get(position as usize))
                    .ok_or_else(|| budget.fail_mismatch())?;
                let id = primer_plan::ComponentActionId(row.actions.start.saturating_add(u32::from(position)));
                let fail_body = Body::ComponentAction(id);
                let slots = t.component_slots_of(component).ok_or_else(|| budget.fail_mismatch())?;
                let mut own = OwnStores::new(slots.len(), budget).map_err(|t| budget.fail_check(fail_body, t))?;
                let reads = Reads {
                    own: &state.slots,
                    props: &state.props,
                    params: &args,
                    param_measures: &measures,
                    environment: held.environment,
                    settled_presentations: held.settled_presentations,
                    ..Reads::NOTHING
                };
                evaluate_own(t, action.body, &reads, &mut own, budget).map_err(|t| budget.fail_check(fail_body, t))?;
                // Each store must fit its slot before any lands.
                let end = end_of(action.body.len);
                let max_val = budget.max_value_size();
                let mut stores = Vec::with_capacity(own.stores.len());
                for (position, value, measure) in own.stores {
                    budget.spend_body_at(measure.size, end, fail_body)?;
                    let fits = slots.get(position as usize).is_some_and(|slot| t.fits_with(&value, slot.ty, max_val));
                    if !fits {
                        return Err(budget.fail_body(fail_body, end, TripKind::DoesNotFit));
                    }
                    stores.push((position, value));
                }
                ran.push(Ran {
                    node: at,
                    stores,
                    fires: own.fires,
                    haptics: own.haptics,
                });
                let Some((prop, arguments, _)) = own.call else {
                    return Ok(Reached { ran, root: None });
                };
                // The prop's arguments, as a handler's are.
                let shape = match t.props_of(component).and_then(|props| props.get(prop as usize)) {
                    Some(row) => match row.ty {
                        PropType::Action(shape) => shape,
                        PropType::Value(_) => return Err(budget.fail_body(fail_body, end, TripKind::RequestNotAllowed)),
                    },
                    None => return Err(budget.fail_body(fail_body, end, TripKind::BadIndex { table: "props" })),
                };
                let fields = t.fields_of(shape).ok_or_else(|| budget.fail_mismatch())?;
                measures = admit(t, &arguments, fields, budget).map_err(|t| budget.fail_check(fail_body, t))?;
                args = arguments;
                does = Does::Prop(prop);
            }
            Does::Prop(prop) => match filled {
                Filled::Route(on) => {
                    let fill = match on.shown {
                        Shown::Route(route) => t.action_fill(route, prop),
                        Shown::Entry(route) => t.stack_action_fill(route, prop),
                    };
                    let (action, leading) = fill.ok_or_else(|| budget.fail_mismatch())?;
                    // Each leading value is charged by its size before it is
                    // copied.
                    let max_val = budget.max_value_size();
                    let mut all = Vec::with_capacity(leading.len().saturating_add(args.len()));
                    for value in leading {
                        budget.spend_view(value.size_with(max_val).unwrap_or(u32::MAX))?;
                        all.push(value.clone());
                    }
                    all.extend(args);
                    return Ok(Reached {
                        ran,
                        root: Some((action, all)),
                    });
                }
                Filled::Arm(arm) | Filled::Slot { arm, .. } => {
                    let (next, handed, up, row) = match filled {
                        Filled::Arm(arm) => {
                            let (next, handed) = t.arm_action_fill(arm, prop).ok_or_else(|| budget.fail_mismatch())?;
                            let Some(up) = above else {
                                return Err(budget.fail_mismatch());
                            };
                            let region = t
                                .arms
                                .get(arm.index())
                                .and_then(|row| t.regions.get(row.region.index()))
                                .ok_or_else(|| budget.fail_mismatch())?;
                            let row = match (region.kind, &state.item) {
                                (RegionKind::For, Some(row)) => Some(row.params(budget)?),
                                (RegionKind::For, None) => return Err(budget.fail_mismatch()),
                                _ => None,
                            };
                            (next, handed, up, row)
                        }
                        Filled::Slot { caller, row_holder, .. } => {
                            let (next, handed) = t.slot_action_fill(arm, prop).ok_or_else(|| budget.fail_mismatch())?;
                            let up = caller.to_opt();
                            let row = match row_holder.to_opt() {
                                Some(holder_idx) => {
                                    let holder_state = held.nested.get(holder_idx as usize).map(|n| &n.state).ok_or_else(|| budget.fail_mismatch())?;
                                    let item = holder_state.item.as_ref().ok_or_else(|| budget.fail_mismatch())?;
                                    Some(item.params(budget)?)
                                }
                                None => None,
                            };
                            (next, handed, up, row)
                        }
                        _ => return Err(budget.fail_mismatch()),
                    };
                    let (up_state, up_component, ..) = held.at(plan, up).ok_or_else(|| budget.fail_mismatch())?;
                    let (params, param_measures) = match &row {
                        Some((values, measures)) => (values.as_slice(), measures.as_slice()),
                        None => (&[] as &[Value], &[] as &[Measure]),
                    };
                    let mut all = Vec::with_capacity((handed.len as usize).saturating_add(args.len()));
                    let reads = Reads {
                        own: &up_state.slots,
                        props: &up_state.props,
                        params,
                        param_measures,
                        environment: held.environment,
                        settled_presentations: held.settled_presentations,
                        ..Reads::NOTHING
                    };
                    for id in handed.iter() {
                        let fail_body = Body::Handed(id);
                        let code = t.handed.get(id.index()).map(|row| row.body).ok_or_else(|| budget.fail_mismatch())?;
                        budget.spend_body(1, fail_body)?;
                        let out = evaluate_body_and_spend(t, code, &reads, fail_body, budget)?;
                        all.push(out.value);
                    }
                    all.extend(args);
                    let params = t.does_params(up_component, next).ok_or_else(|| budget.fail_mismatch())?;
                    measures = admit(t, &all, params, budget).map_err(|t| budget.fail_check(Body::View, t))?;
                    args = all;
                    does = next;
                    at = up;
                }
                Filled::Given => return Err(budget.fail_mismatch()),
            },
        }
    }
    Err(budget.fail_mismatch())
}

/// The instance a path names under a presented one, when it names a live
/// one: each step's region is one of the instance above it, the arm it
/// names is the one showing (a row of a `for` is live while it is mounted),
/// and an instance is there. Its place in [`InstanceView::nested`] (`None`
/// for the presented instance) and its component. The path is at most `MAX_VIEW_DEPTH` long and its keys were
/// measured (step 1); each lookup walks the list once, charged with the
/// sizes it compares.
pub(crate) fn find(
    t: &Tables,
    view: &InstanceView,
    route: OnStack,
    path: &[Step],
    budget: &mut Budget,
) -> Option<(Option<u32>, ComponentId)> {
    let mut component = component_of(t, route)?;
    if path.is_empty() {
        return Some((None, component));
    }
    let mut state = view.state.as_ref()?;
    let mut at: Option<u32> = None;
    let mut cur_slot: Option<SlotContext> = None;
    let mut slots: Vec<(u32, Option<SlotContext>)> = Vec::with_capacity(path.len());
    for step in path {
        let position = region_position(t, component, step.region)?;
        let region = t.regions.get(step.region.index())?;
        let max_val = budget.max_value_size();
        let wanted = key_size(&step.key, max_val);
        let next_kind = match (&step.key, region.kind) {
            (Key::Row(_), RegionKind::For) => {
                let arm = region.arms.nth(0)?;
                let comp = arm_component(t, arm)?;
                let slot_fill = t.arms.get(arm.index()).and_then(|r| r.slot).map(|fill| (arm, fill.component, true));
                (comp, Some(slot_fill))
            }
            (Key::Arm(0), RegionKind::Children) => {
                if state.showing.get(position).copied().flatten() != Some(0) {
                    return None;
                }
                let ctx = cur_slot?;
                (ctx.component, None)
            }
            (Key::Arm(arm), kind) if !matches!(kind, RegionKind::For | RegionKind::Children) => {
                if state.showing.get(position).copied().flatten() != Some(*arm) {
                    return None;
                }
                let arm_id = region.arms.nth(*arm)?;
                let comp = arm_component(t, arm_id)?;
                let slot_fill = t.arms.get(arm_id.index()).and_then(|r| r.slot).map(|fill| (arm_id, fill.component, false));
                (comp, Some(slot_fill))
            }
            _ => return None,
        };
        budget.take_opt(u32::try_from(view.nested.len()).unwrap_or(u32::MAX))?;
        let mut found = None;
        for (i, node) in view.nested.iter().enumerate() {
            if node.parent != at || node.step.region != step.region {
                continue;
            }
            budget.take_opt(wanted.min(key_size(&node.step.key, max_val)).saturating_add(1))?;
            if step_key_order(&node.step.key, &step.key) == Ordering::Equal {
                found = Some((i, node));
                break;
            }
        }
        let (i, node) = found?;
        let idx = u32::try_from(i).ok()?;
        let next_slot = match next_kind.1 {
            None => {
                let ctx = cur_slot?;
                ctx.caller.to_opt().and_then(|c| slots.iter().find(|(id, _)| *id == c).and_then(|(_, s)| *s))
            }
            Some(slot_fill) => slot_fill.map(|(arm, comp, is_for)| SlotContext {
                arm,
                component: comp,
                caller: NodeRef::from_opt(at),
                row_holder: NodeRef::from_opt(is_for.then_some(idx)),
            }),
        };
        slots.push((idx, next_slot));
        cur_slot = next_slot;
        at = Some(idx);
        state = &node.state;
        component = next_kind.0;
    }
    Some((at, component))
}

/// Step 1's measure of a path from outside: at most `MAX_VIEW_DEPTH` steps,
/// counted before anything in it is read, and its keys inside
/// `MAX_EVENT_SIZE` in all. Their size, charged.
pub(crate) fn path_size(plan: &Plan, path: &[Step], budget: &mut Budget) -> Option<u32> {
    if path.len() > plan.limits().max_view_depth as usize {
        return None;
    }
    let max_val = plan.limits().max_value_size;
    let mut size: u32 = 0;
    for step in path {
        let measure = match &step.key {
            Key::Arm(_) => Measure::LEAF,
            Key::Row(value) => value.measure_with(max_val)?,
        };
        size = size.saturating_add(measure.size);
        if size > MAX_EVENT_SIZE {
            return None;
        }
        budget.take_opt(measure.size)?;
    }
    Some(size)
}

/// What changed in the root during a step, for step 11: the slots its
/// actions stored, the rows a `known` brought, `now` when it moved, the
/// mutations and the reads' facts when they changed; and, worked out from
/// these, the derives and what each read is.
#[derive(Clone, Debug)]
pub(crate) struct Changed {
    pub slots: Vec<bool>,
    pub resources: Vec<bool>,
    pub facts: Vec<bool>,
    pub here: bool,
    pub clear: bool,
    pub now: bool,
    /// Whether any mutation's value, failure or sends changed.
    pub mutations: bool,
    /// Whether any read's facts changed (its answer, its failure, its ask
    /// out, its refresh owed).
    pub reads: bool,
    /// Each field of the session's environment an `environment` event
    /// changed, by [`EnvField::index`].
    pub env: [bool; EnvField::ALL.len()],
    /// The presented instance a `place` event told, and each field of its
    /// place that changed, by [`EnvField::index`].
    pub place: Option<(Instance, [bool; EnvField::ALL.len()])>,
    /// Whether any stack entry's `e.presented` transitioned to `true` in this step.
    pub presented: bool,
    derives: Vec<bool>,
    /// Per read, whether its `when` or arguments read something that
    /// changed, so what it is may have.
    asked: Vec<bool>,
}

impl Default for Changed {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            resources: Vec::new(),
            facts: Vec::new(),
            here: false,
            clear: false,
            now: false,
            mutations: false,
            reads: false,
            env: [false; EnvField::ALL.len()],
            place: None,
            presented: false,
            derives: Vec::new(),
            asked: Vec::new(),
        }
    }
}

impl Changed {
    pub(crate) fn new(t: &Tables) -> Changed {
        Changed {
            slots: vec![false; t.slots.len()],
            resources: vec![false; t.resources.len()],
            facts: vec![false; t.facts.len()],
            derives: vec![false; t.derives.len()],
            asked: vec![false; t.reads.len()],
            ..Changed::default()
        }
    }

    fn read(&self, read: Read) -> bool {
        let at = |marks: &[bool], index: usize| marks.get(index).copied().unwrap_or(true);
        match read {
            Read::Slot(slot) => at(&self.slots, slot.index()),
            Read::Derive(derive) => at(&self.derives, derive.index()),
            Read::Mutation(_) => self.mutations,
            Read::Asked(read) => self.reads || at(&self.asked, read.index()),
            Read::AppOpen => self.here,
            Read::Clear => self.clear,
            Read::Resource(resource) => at(&self.resources, resource.index()),
            Read::Fact(fact) => at(&self.facts, fact.index()),
            Read::Now => self.now,
            // The root's code never reads the environment (the loader
            // refuses it), so only the session's marks are asked here.
            Read::Env(field) => self.env.get(field.index()).copied().unwrap_or(true),
            Read::EntryPresented => self.presented,
            // The root's code reads neither.
            Read::Own(_) | Read::Prop(_) => false,
        }
    }

    /// What changed of the environment for the bindings of everything under
    /// the presented instance `instance`: the session's fields, and its
    /// place's when a `place` event told it.
    fn env_of(&self, instance: Instance) -> [bool; EnvField::ALL.len()] {
        let mut marks = self.env;
        if let Some((told, place)) = self.place
            && told == instance
        {
            for (mark, changed) in marks.iter_mut().zip(place) {
                *mark = *mark || changed;
            }
        }
        marks
    }

    /// Each derive changed when something it reads did, and each read's
    /// `when` or arguments when something they read did: in the order the
    /// derives' pass works them out, since each reads only what is worked
    /// out before it. Charged one unit per read.
    fn derives(&mut self, plan: &Plan, budget: &mut Budget) -> RunResult<()> {
        let rows = &plan.tables().reads;
        let mut next = 0;
        for d in 0..=self.derives.len() {
            while rows.get(next).is_some_and(|row| row.position as usize <= d) {
                let reads = plan.ask_reads(primer_plan::ReadId(u32::try_from(next).unwrap_or(u32::MAX)));
                budget.spend_view(u32::try_from(reads.len()).unwrap_or(u32::MAX).saturating_add(1))?;
                let changed = reads.iter().any(|read| self.read(*read));
                if let Some(mark) = self.asked.get_mut(next) {
                    *mark = changed;
                }
                next += 1;
            }
            if d == self.derives.len() {
                break;
            }
            let reads = plan.derive_reads(primer_plan::DeriveId(u32::try_from(d).unwrap_or(u32::MAX)));
            budget.spend_view(u32::try_from(reads.len()).unwrap_or(u32::MAX).saturating_add(1))?;
            let changed = reads.iter().any(|read| self.read(*read));
            if let Some(mark) = self.derives.get_mut(d) {
                *mark = changed;
            }
        }
        Ok(())
    }
}

/// What changed of one instance in this step: each own slot a `scene`
/// stored (every one, for an instance new in this step) and each prop whose
/// value is new; and each field of the environment that changed for it:
/// the session's, the same for every instance, and its presented
/// instance's place's, only under the presented instance that was told.
pub(crate) struct Marks {
    own: Vec<bool>,
    props: Vec<bool>,
    env: [bool; EnvField::ALL.len()],
    row_item_changed: bool,
    presented: bool,
}

// A worked-out instance is charged at least three units and allocates its
// node twice over (the tree's vector grows), its paths', kids' and marks'
// headers, three copies of its stack entry, and one boxed `Task`; a write is
// charged at least two units for at most three copies
// (`ADMISSION_BYTES_PER_UNIT`).
const _: () = assert!(
    2 * core::mem::size_of::<Nested>()
        + 2 * core::mem::size_of::<ComponentId>()
        + 2 * core::mem::size_of::<Option<SlotContext>>()
        + 4 * core::mem::size_of::<(Vec<Step>, u32)>()
        + 2 * core::mem::size_of::<Vec<u32>>()
        + 2 * core::mem::size_of::<Marks>()
        + 3 * core::mem::size_of::<StepTask>()
        + core::mem::size_of::<Task>()
        <= 3 * ADMISSION_BYTES_PER_UNIT as usize
        && 3 * core::mem::size_of::<Write>() <= 2 * ADMISSION_BYTES_PER_UNIT as usize
);

impl Marks {
    /// Whether code of this instance reading `reads` reads something that
    /// changed, charged one unit per read.
    fn touched(&self, reads: &[Read], budget: &mut Budget, body: Body) -> RunResult<bool> {
        budget.spend_body(u32::try_from(reads.len()).unwrap_or(u32::MAX).saturating_add(1), body)?;
        Ok(reads.iter().any(|read| match read {
            Read::Own(position) => self.own.get(*position as usize).copied().unwrap_or(true),
            Read::Prop(position) => self.props.get(*position as usize).copied().unwrap_or(true),
            Read::Env(field) => self.env.get(field.index()).copied().unwrap_or(true),
            Read::EntryPresented => self.presented,
            _ => false,
        }))
    }
}

/// The instances a `scene` ran a component action on in this step: their
/// presented instance, and for each its place in the view's `nested` as the
/// step began (`None` for the presented instance), the own slots it stored,
/// by position, and the triggers it fired.
pub(crate) struct Stored {
    pub instance: Instance,
    pub at: Vec<StoredAt>,
}

/// One instance a `scene` ran a component action on (see [`Stored`]).
pub(crate) struct StoredAt {
    pub node: Option<u32>,
    pub slots: Vec<u16>,
    pub fires: Vec<(ObjectId, StrId)>,
}

impl Stored {
    /// What was stored and fired on the instance at `node`, if anything.
    fn on(&self, node: Option<u32>) -> Option<&StoredAt> {
        self.at.iter().find(|at| at.node == node)
    }
}

/// Step 11's inputs beside the view.
pub(crate) struct Bindings<'a> {
    pub plan: &'a Plan,
    pub root: Root<'a>,
    pub changed: Changed,
    pub stored: Option<Stored>,
    /// When `EventKind::Carried` moved a placed component in this step, the
    /// replaced placeholder state to drop and the source placing arm.
    pub carried_placed: Option<CarriedPlaced>,
    /// The session's environment the view holds, which the bindings read
    /// beside their presented instance's place.
    pub environment: Environment,
    /// Whether this is admission measuring a route over a new record
    /// (`load_plan`), not a step showing it. A new record's values that
    /// have not arrived are all their type's empty value, and empty values
    /// are alike, so keys read from them repeat where the values that
    /// arrive later would not. So while admitting, a `for` whose keys
    /// repeat is not a refusal: its rows are laid out all the same, so the
    /// route's whole work is counted. A step that shows the rows still
    /// ends the Experience on a repeated key.
    pub admitting: bool,
    /// When `true` (used by [`follow_component_view`] for at-rest adoption),
    /// each followed node re-evaluates its own state slots from their declared
    /// `start` expressions after its props are updated, preserving only root
    /// overrides supplied in `given.own`.
    pub reevaluate_own: bool,
}

/// How an instance is worked out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// From nothing: every prop, its slots' starting values, every binding
    /// and input written and every region worked out.
    New,
    /// Kept, and shown again or under one that is: everything worked out
    /// again and written where it differs from what was last written.
    Whole,
    /// Kept and showing: only what reads something that changed.
    Follow,
}

/// One instance waiting to be worked out, top down.
struct Task {
    /// Its place in the old tree, if it was there (its place in `nested`;
    /// `None` for the presented instance).
    old: Option<Option<u32>>,
    /// The instance above it in the new tree, by its place in the new
    /// `nested`; `None` for the presented instance or one right under it.
    above: Option<Option<u32>>,
    step: Option<Step>,
    how: How,
}

/// What is done with an instance.
enum How {
    /// Kept under a hidden arm, with everything under it: copied as it is,
    /// nothing worked out, so nothing about how it would be is held. When
    /// `clear_handles` is true (a placed arm whose visual elements were
    /// dropped on hide), command handles are cleared so elements rebuild when
    /// shown again while preserving all logical state (`slots`).
    Carry { clear_handles: bool },
    /// Worked out in this mode, its props filled by `filled`.
    Work {
        mode: Mode,
        filled: Filled,
        component: ComponentId,
        /// For a row whose list was worked out again: its item and index.
        item: Option<RowItem>,
    },
}

impl Task {
    fn work(old: Option<Option<u32>>, above: Option<Option<u32>>, step: Option<Step>, mode: Mode, filled: Filled, component: ComponentId, item: Option<RowItem>) -> Task {
        Task {
            old,
            above,
            step,
            how: How::Work {
                mode,
                filled,
                component,
                item,
            },
        }
    }
}

/// One unit of work in step 11's top-down stack: start an instance, make a
/// created inline arm's elements, or finish an instance's bindings, inputs
/// and fires after its seated regions have run.
enum StepTask {
    Node(Box<Task>),
    Show {
        owner: Option<u32>,
        k: usize,
        arm: ArmId,
    },
    ForPlaced {
        owner: Option<u32>,
        k: usize,
        region: RegionId,
        entries: Vec<(Task, bool)>,
        has_moves: bool,
    },
    ForRowStart {
        stay_or_new: bool,
    },
    ForRowDone {
        stay_or_new: bool,
    },
    ForPlacedEnd,
    RelocateCarried {
        node: u32,
        parent_ref: ObjectRef,
        anchor_before: Option<ObjectRef>,
        batch_first_new_id: u64,
        from_arm: ArmId,
        from_asleep: bool,
        row_asleep: bool,
    },
    Finish {
        owner: Option<u32>,
        old: Option<Option<u32>>,
        everything: bool,
        shown_now: Vec<ArmId>,
    },
}

impl StepTask {
    fn node(task: Task) -> Self {
        Self::Node(Box::new(task))
    }
}

/// Record every live command-route motion `def_base` on `state` into `used`
/// under the step's metering budget.
fn record_live_event_defs(
    state: &ComponentView,
    used: &mut CompactSet<u64>,
    budget: &mut Budget,
) -> RunResult<()> {
    budget.spend_view(u32::try_from(state.live_motions.len()).unwrap_or(u32::MAX).saturating_add(1))?;
    for lm in state.live_motions.iter().flatten() {
        used.insert(lm.def_base);
    }
    Ok(())
}

/// Parentless definition caches shared across every in-scene row of one native
/// page on a shared command-built surface (`View::shared_surface`).
///
/// Parentless definitions (transition interpolators, follow/motion/exit
/// animation definitions) cannot be dropped by `Command::Drop`
/// (`BatchProblem::DropNotLayoutBox`) and are reused for the lifetime of the
/// page artboard. Pooling them on the page's bottom row guarantees zero
/// duplicate parentless definitions leak across repeated push/pop cycles.
#[derive(Default)]
struct PageDefs {
    exit_defs: Vec<(ExitAnimationId, u64)>,
    follow_defs: Vec<(FollowId, u64)>,
    shared_defs: Vec<(ElementObjectId, u64)>,
    motion_defs: Vec<(MotionId, u64)>,
    carry_defs: Option<CarryDefs>,
}

fn merge_sorted_by_key_in_place<K: Ord + Copy, V: Copy>(dst: &mut Vec<(K, V)>, src: &[(K, V)]) {
    if src.is_empty() {
        return;
    }
    if dst.is_empty() {
        dst.extend_from_slice(src);
        return;
    }
    let mut merged = Vec::with_capacity(dst.len().saturating_add(src.len()));
    let (mut i, mut j) = (0usize, 0usize);
    while let (Some(&a), Some(&b)) = (dst.get(i), src.get(j)) {
        match a.0.cmp(&b.0) {
            core::cmp::Ordering::Less => {
                merged.push(a);
                i = i.saturating_add(1);
            }
            core::cmp::Ordering::Greater => {
                merged.push(b);
                j = j.saturating_add(1);
            }
            core::cmp::Ordering::Equal => {
                merged.push(a);
                i = i.saturating_add(1);
                j = j.saturating_add(1);
            }
        }
    }
    if let Some(rest) = dst.get(i..) {
        merged.extend_from_slice(rest);
    }
    if let Some(rest) = src.get(j..) {
        merged.extend_from_slice(rest);
    }
    *dst = merged;
}

fn merge_sorted_by_key<K: Ord + Copy, V: Copy>(
    dst: &mut Vec<(K, V)>,
    src: &[(K, V)],
    budget: &mut Budget,
) -> RunResult<()> {
    if src.is_empty() {
        return Ok(());
    }
    let cost = u32::try_from(dst.len().saturating_add(src.len())).unwrap_or(u32::MAX).saturating_add(1);
    budget.spend_view(cost)?;
    merge_sorted_by_key_in_place(dst, src);
    Ok(())
}

fn merge_sorted_pairs_in_place<K: Ord + Copy, V: Ord + Copy>(dst: &mut Vec<(K, V)>, src: &[(K, V)]) {
    if src.is_empty() {
        return;
    }
    if dst.is_empty() {
        dst.extend_from_slice(src);
        return;
    }
    let mut merged = Vec::with_capacity(dst.len().saturating_add(src.len()));
    let (mut i, mut j) = (0usize, 0usize);
    while let (Some(&a), Some(&b)) = (dst.get(i), src.get(j)) {
        match a.cmp(&b) {
            core::cmp::Ordering::Less => {
                merged.push(a);
                i = i.saturating_add(1);
            }
            core::cmp::Ordering::Greater => {
                merged.push(b);
                j = j.saturating_add(1);
            }
            core::cmp::Ordering::Equal => {
                merged.push(a);
                i = i.saturating_add(1);
                j = j.saturating_add(1);
            }
        }
    }
    if let Some(rest) = dst.get(i..) {
        merged.extend_from_slice(rest);
    }
    if let Some(rest) = src.get(j..) {
        merged.extend_from_slice(rest);
    }
    *dst = merged;
}

fn merge_sorted_pairs<K: Ord + Copy, V: Ord + Copy>(
    dst: &mut Vec<(K, V)>,
    src: &[(K, V)],
    budget: &mut Budget,
) -> RunResult<()> {
    if src.is_empty() {
        return Ok(());
    }
    let cost = u32::try_from(dst.len().saturating_add(src.len())).unwrap_or(u32::MAX).saturating_add(1);
    budget.spend_view(cost)?;
    merge_sorted_pairs_in_place(dst, src);
    Ok(())
}

impl PageDefs {
    fn clear(&mut self) {
        self.exit_defs.clear();
        self.follow_defs.clear();
        self.shared_defs.clear();
        self.motion_defs.clear();
        self.carry_defs = None;
    }

    fn merge_from(&mut self, state: &ComponentView, budget: &mut Budget) -> RunResult<()> {
        merge_sorted_by_key(&mut self.exit_defs, &state.exit_defs, budget)?;
        merge_sorted_by_key(&mut self.follow_defs, &state.follow_defs, budget)?;
        merge_sorted_by_key(&mut self.shared_defs, &state.shared_defs, budget)?;
        merge_sorted_pairs(&mut self.motion_defs, &state.motion_defs, budget)?;
        if let Some(src) = state.carry_defs.as_deref() {
            self.carry_defs.get_or_insert_with(CarryDefs::default).merge_from(src, budget)?;
        }
        Ok(())
    }

    fn merge_into(&self, state: &mut ComponentView, budget: &mut Budget) -> RunResult<()> {
        merge_sorted_by_key(&mut state.exit_defs, &self.exit_defs, budget)?;
        merge_sorted_by_key(&mut state.follow_defs, &self.follow_defs, budget)?;
        merge_sorted_by_key(&mut state.shared_defs, &self.shared_defs, budget)?;
        merge_sorted_pairs(&mut state.motion_defs, &self.motion_defs, budget)?;
        if let Some(src) = self.carry_defs.as_ref() {
            state
                .carry_defs
                .get_or_insert_with(|| Box::new(CarryDefs::default()))
                .merge_from(src, budget)?;
        }
        Ok(())
    }
}

/// One presented instance worked out: its state, the instances under it,
/// its writes in order, and its counter of ids after them.
type Worked = (ComponentView, Vec<Nested>, Vec<Write>, u64);

impl Bindings<'_> {
    /// Step 11 (the module note): the view worked out, and the `scene`
    /// effects, one per instance with a write, in stack order. The view
    /// must already follow the record's stack.
    ///
    /// Then each instance that left ([`View::left`]) whose place says it is
    /// on top: it no longer is, so its place says so from now on and its
    /// bindings that read whether the platform's controls are placed are
    /// worked out once more, and nothing else of it, as a `place` that
    /// changed that alone would work them out. Their writes are one `scene`
    /// effect naming it, after the presented instances'. A later step
    /// finds its place no longer on top and writes nothing more for it.
    pub(crate) fn work_out(self, view: &mut View, budget: &mut Budget) -> Result<Vec<Effect>, Fault> {
        self.work_out_inner(view, budget).map_err(|Failed| budget.take_fault())
    }

    fn work_out_inner(mut self, view: &mut View, budget: &mut Budget) -> RunResult<Vec<Effect>> {
        self.changed.derives(self.plan, budget)?;
        let mut worked: Vec<(ComponentView, Vec<Nested>, u64, bool)> = Vec::with_capacity(view.instances.len());
        let mut batches = Vec::new();
        let mut total: usize = 0;
        let presented = self.root.record.stack();
        let shared_surface = view.shared_surface;
        let covered = if shared_surface {
            row_covered(self.plan.tables(), &presented)
        } else {
            vec![false; presented.len()]
        };
        // On a shared command-built surface, synchronize monotonic `next_id`
        // AND parentless definition caches (`exit_defs`, `follow_defs`,
        // `shared_defs`, `motion_defs`, `carry_defs`) across rows sharing one native page
        // (`Presentation::in_scene`): a non-in-scene entry starts its own
        // surface, while in-scene rows above it share its id space and reuse
        // its parentless definitions so repeated push/pop cycles never leak
        // parentless definitions on the shared artboard. On the `.riv`
        // `ArtboardComponentList` page route (`!shared_surface`), each row has
        // its own `ArtboardInstance` and `PagePlayer` manages row sleep/wake
        // across fade/move transitions.
        let mut page_next_id: u64 = 1;
        let mut page_start: usize = 0;
        let mut page_defs = PageDefs::default();
        // On a shared command-built surface, collect every `def_base` live
        // across all presented and leaving rows (plus any placeholder replaced
        // by a carry in this step) so carrying an event-bearing placed
        // component out of a still-presented row never allows its source
        // placeholder to reuse the carried component's `def_base` and collide
        // on `#m <base>`.
        let mut shared_used_defs: CompactSet<u64> = CompactSet::new();
        if shared_surface {
            for inst in &view.instances {
                for state in inst.state.iter().chain(inst.nested.iter().map(|n| &n.state)) {
                    record_live_event_defs(state, &mut shared_used_defs, budget)?;
                }
            }
            for one in &view.left {
                for state in one.view.state.iter().chain(one.view.nested.iter().map(|n| &n.state)) {
                    record_live_event_defs(state, &mut shared_used_defs, budget)?;
                }
            }
            if let Some(carried) = &self.carried_placed {
                record_live_event_defs(&carried.replaced_state, &mut shared_used_defs, budget)?;
                for node in &carried.replaced_nested {
                    record_live_event_defs(&node.state, &mut shared_used_defs, budget)?;
                }
                for (_, slot_state, slot_nested) in &carried.dropped_slots {
                    record_live_event_defs(slot_state, &mut shared_used_defs, budget)?;
                    for node in slot_nested {
                        record_live_event_defs(&node.state, &mut shared_used_defs, budget)?;
                    }
                }
            }
        }
        for (idx, (instance, presented)) in view.instances.iter().zip(&presented).enumerate() {
            // Stack entry 0 is always a native-page bottom regardless of
            // presentation, matching `page::bottom` and `settle_work`.
            let in_scene = shared_surface && idx > 0 && presentation_of(self.plan.tables(), *presented).is_some_and(Presentation::in_scene);
            let mut inherited_left = false;
            if !in_scene {
                if shared_surface {
                    if let Some((bottom_state, _, _, _)) = worked.get_mut(page_start)
                        && idx > page_start
                    {
                        page_defs.merge_into(bottom_state, budget)?;
                    }
                    for (_, _, next_id, _) in worked.get_mut(page_start..idx).unwrap_or_default() {
                        *next_id = (*next_id).max(page_next_id);
                    }
                    page_defs.clear();
                }
                page_start = idx;
                page_next_id = instance.next_id.max(1);
                if shared_surface
                    && let Some(carried) = &self.carried_placed
                    && carried.into == instance.instance
                    && let Some(left) = view.left.iter().find(|one| one.view.instance == carried.from)
                {
                    if let Some(left_state) = left.view.state.as_ref() {
                        page_defs.merge_from(left_state, budget)?;
                        inherited_left = true;
                    }
                    page_next_id = page_next_id.max(left.view.next_id);
                }
            } else {
                page_next_id = page_next_id.max(instance.next_id);
            }
            let start_next_id = if in_scene || inherited_left {
                instance.next_id.max(page_next_id)
            } else {
                instance.next_id.max(1)
            };
            let want_asleep = shared_surface && covered.get(idx).copied().unwrap_or(false);
            let (mut state, mut nested, mut writes, next_id) = self.instance(
                instance,
                *presented,
                start_next_id,
                want_asleep,
                shared_surface.then_some(&mut shared_used_defs),
                (in_scene || inherited_left).then_some(&page_defs),
                budget,
            )?;
            if shared_surface {
                page_next_id = page_next_id.max(next_id);
                // On a shared surface, parentless definition tables for the
                // entire native page live exclusively on the page's bottom row
                // (moved, not copied, before `measured()` so view size never
                // grows post-`work_out` and concurrently pending in-scene rows
                // immediately reuse the same single definition IDs). The
                // `Create` writes remain in the allocating row's batch so all
                // `Create` IDs stay strictly ascending for the engine's
                // monotonic high-water mark; `Session::leave` salvages
                // parentless def `Create`+`SetId` writes onto the bottom row
                // if an unmounted in-scene row is popped before mounting.
                page_defs.merge_from(&state, budget)?;
                if in_scene {
                    state.exit_defs.clear();
                    state.follow_defs.clear();
                    state.shared_defs.clear();
                    state.motion_defs.clear();
                    state.carry_defs = None;
                }
            }
            if shared_surface {
                let mut sleeps = if want_asleep != instance.asleep {
                    let component = component_of(self.plan.tables(), *presented).ok_or_else(|| budget.fail_mismatch())?;
                    made::sleep_roots(self.plan, component, &mut state, &mut nested, want_asleep, self.root.now, budget)?
                } else if want_asleep && !writes.is_empty() {
                    // Already-covered row: put any newly created/moved top-level
                    // surface roots and any newly started surface follow motions
                    // to sleep in the same batch.
                    budget.spend_view(u32::try_from(writes.len()).unwrap_or(u32::MAX))?;
                    let mut new_roots = Vec::new();
                    let mut new_motions = Vec::new();
                    for write in &writes {
                        match write {
                            Write::Create { at, id, parent: Some(ObjectRef::File(ObjectId(0))), .. }
                            | Write::MoveId { at, id, parent: ObjectRef::File(ObjectId(0)), .. }
                                if at.is_empty() =>
                            {
                                new_roots.push(*id);
                            }
                            Write::Play { at, motion, .. } | Write::PlayFollow { at, motion, .. } if at.is_empty() => {
                                new_motions.push(*motion);
                            }
                            _ => {}
                        }
                    }
                    let mut out = Vec::new();
                    if !new_roots.is_empty() {
                        for id in new_roots {
                            budget.spend_view(1)?;
                            out.push(Write::Sleep {
                                at: Vec::new(),
                                root: ObjectRef::Id(id),
                                asleep: true,
                                motions: core::mem::take(&mut new_motions),
                            });
                        }
                    } else if let Some((&first_motion, rest_motions)) = new_motions.split_first() {
                        budget.spend_view(1)?;
                        out.push(Write::Sleep {
                            at: Vec::new(),
                            root: ObjectRef::Id(first_motion),
                            asleep: true,
                            motions: rest_motions.to_vec(),
                        });
                    }
                    out
                } else {
                    Vec::new()
                };
                if !sleeps.is_empty() {
                    writes.append(&mut sleeps);
                    if writes.len() > MAX_SCENE_WRITES as usize {
                        return Err(budget.fail_view(TripKind::ViewLimit));
                    }
                    budget.spend_view(u32::try_from(writes.len()).unwrap_or(u32::MAX).saturating_mul(2))?;
                    primer_plan::compact_sort::sort_by_key(&mut writes, Write::rank);
                }
            }
            total = total.saturating_add(writes.len());
            if total > MAX_STEP_WRITES as usize {
                return Err(budget.fail_view(TripKind::ViewLimit));
            }
            worked.push((state, nested, next_id, want_asleep));
            if !writes.is_empty() {
                batches.push(Effect::Scene {
                    instance: instance.instance,
                    writes,
                });
            }
        }
        if shared_surface {
            if let Some((bottom_state, _, _, _)) = worked.get_mut(page_start) {
                page_defs.merge_into(bottom_state, budget)?;
            }
            for (_, _, next_id, _) in worked.get_mut(page_start..).unwrap_or_default() {
                *next_id = (*next_id).max(page_next_id);
            }
        }
        // The whole view is measured before it is kept.
        measured(worked.iter().map(|(state, nested, _, _)| (state, nested.as_slice())), budget)?;
        // Each instance that left on top. A fault ends the record and
        // drops this view, so its place is changed here, before its work.
        let mut covered = Vec::new();
        for k in 0..view.left.len() {
            let Some(one) = view.left.get_mut(k).filter(|one| one.view.place.on_top) else {
                continue;
            };
            let was = one.view.place;
            one.view.place.on_top = false;
            // An instance step 11 has not worked out where it is was never
            // drawn there, so nothing of it reads anything yet. No real
            // flow leaves one: every step works out what it presents
            // before the next can pop it. A hostile view can hand one in,
            // as `over_random_views_a_step_keeps_the_views_promise`
            // (`tests/view.rs`) does.
            let unworked = one.view.state.as_ref().is_none_or(|state| state.fresh) || one.view.nested.iter().any(|node| node.state.fresh);
            if unworked {
                continue;
            }
            let mut changed = Changed::new(self.plan.tables());
            changed.place = Some((one.view.instance, one.view.place.changed(&was)));
            let quiet = Bindings {
                plan: self.plan,
                root: Root {
                    record: self.root.record,
                    now: self.root.now,
                    query_mask: self.root.query_mask,
                },
                changed,
                stored: None,
                carried_placed: None,
                environment: self.environment.clone(),
                admitting: self.admitting,
                reevaluate_own: self.reevaluate_own,
            };
            let Some(one) = view.left.get(k) else { continue };
            let owner_bottom = one.page_bottom.filter(|&b| shared_surface && b != one.view.instance);
            let left_in_scene = owner_bottom.is_some();
            let mut left_page_defs = PageDefs::default();
            if let Some(owner) = owner_bottom {
                let owner_state = view
                    .instances
                    .iter()
                    .zip(&worked)
                    .find(|(inst, _)| inst.instance == owner)
                    .map(|(_, (state, _, _, _))| state)
                    .or_else(|| {
                        view.left
                            .iter()
                            .find(|prev| prev.page_bottom.is_none() && prev.view.instance == owner)
                            .and_then(|prev| prev.view.state.as_ref())
                    });
                if let Some(owner_state) = owner_state {
                    left_page_defs.merge_from(owner_state, budget)?;
                }
            }
            // Its tree's values only change one boolean for another, so it
            // is no larger than the view settling kept.
            let (mut state, nested, writes, next_id) = quiet.instance(
                &one.view,
                one.presented,
                one.view.next_id.max(1),
                false,
                shared_surface.then_some(&mut shared_used_defs),
                left_in_scene.then_some(&left_page_defs),
                budget,
            )?;
            if left_in_scene {
                state.exit_defs.clear();
                state.follow_defs.clear();
                state.shared_defs.clear();
                state.motion_defs.clear();
                state.carry_defs = None;
            }
            total = total.saturating_add(writes.len());
            if total > MAX_STEP_WRITES as usize {
                return Err(budget.fail_view(TripKind::ViewLimit));
            }
            if !writes.is_empty() {
                batches.push(Effect::Scene {
                    instance: one.view.instance,
                    writes,
                });
            }
            covered.push((k, state, nested, next_id));
        }
        for (instance, (state, nested, next_id, asleep)) in view.instances.iter_mut().zip(worked) {
            instance.state = Some(state);
            instance.nested = nested;
            instance.next_id = next_id;
            instance.asleep = asleep;
        }
        for (k, state, nested, next_id) in covered {
            if let Some(one) = view.left.get_mut(k) {
                one.view.state = Some(state);
                one.view.nested = nested;
                one.view.next_id = next_id;
            }
        }
        Ok(batches)
    }

    /// One presented instance's tree, top down: each instance from a stack
    /// of tasks, its children pushed after it in reverse, so the new tree
    /// and its writes come out in order. The writes are ordered by kind
    /// last, keeping that order within a kind.
    #[allow(clippy::too_many_arguments)]
    fn instance(
        &self,
        view: &InstanceView,
        route: OnStack,
        start_next_id: u64,
        row_asleep: bool,
        shared_used_defs: Option<&mut CompactSet<u64>>,
        shared_page_defs: Option<&PageDefs>,
        budget: &mut Budget,
    ) -> RunResult<Worked> {
        let component = component_of(self.plan.tables(), route).ok_or_else(|| budget.fail_mismatch())?;
        self.instance_filled(view, component, Filled::Route(route), Given::EMPTY, start_next_id, row_asleep, shared_used_defs, shared_page_defs, budget)
    }

    /// One instance's tree, top down, for `component` with its root props and
    /// own slots filled by `filled` (reading `given` when `filled` is
    /// [`Filled::Given`]).
    #[allow(clippy::too_many_arguments)]
    fn instance_filled(
        &self,
        view: &InstanceView,
        component: ComponentId,
        filled: Filled,
        given: Given<'_>,
        start_next_id: u64,
        row_asleep: bool,
        mut shared_used_defs: Option<&mut CompactSet<u64>>,
        shared_page_defs: Option<&PageDefs>,
        budget: &mut Budget,
    ) -> RunResult<Worked> {
        // Each old instance's children, in order: slot 0 for the presented
        // instance, `i + 1` for `nested[i]`.
        let old = &view.nested;
        budget.spend_view(u32::try_from(old.len()).unwrap_or(u32::MAX).saturating_add(1))?;
        let mut kids: Vec<Vec<u32>> = vec![Vec::new(); old.len().saturating_add(1)];
        for (i, node) in old.iter().enumerate() {
            let slot = node.parent.map_or(0, |p| (p as usize).saturating_add(1));
            if let Some(list) = kids.get_mut(slot) {
                list.push(u32::try_from(i).unwrap_or(u32::MAX));
            }
        }
        let stored = self.stored.as_ref().filter(|stored| stored.instance == view.instance);
        let mut out = Tree {
            root_component: component,
            root: None,
            nested: Vec::new(),
            components: Vec::new(),
            slots: Vec::new(),
            paths: Vec::new(),
            engine_paths: Vec::new(),
            kids: vec![Vec::new()],
            marks: Vec::new(),
            root_marks: None,
            writes: Vec::new(),
            shown_top_arms: Vec::new(),
            placed_for_stack: Vec::new(),
            reordered_for_anchors: Vec::new(),
            relocating_carried: None,
            carried_node: None,
            pending_motion_defs: EncodedMap::new(),
            used_event_defs: CompactSet::new(),
            changed_inputs: EncodedSet::new(),
            pending_motion_fires: Vec::new(),
            initial_next_id: start_next_id.max(1),
            pending_carry_easings: Vec::new(),
            shared_surface: shared_used_defs.is_some(),
            next_id: start_next_id.max(1),
            max_view_depth: self.plan.limits().max_view_depth,
            max_instances: self.plan.limits().max_instances,
        };
        let root_mode = match (view.state.is_some(), matches!(filled, Filled::Given)) {
            (true, true) => Mode::Whole,
            (true, false) => Mode::Follow,
            (false, _) => Mode::New,
        };
        let mut stack = vec![StepTask::node(Task::work(
            view.state.as_ref().map(|_| None),
            None,
            None,
            root_mode,
            filled,
            component,
            None,
        ))];
        while let Some(task) = stack.pop() {
            match task {
                StepTask::Node(task) => {
                    let next = self.node(view, &kids, *task, stored, given, row_asleep, shared_page_defs, &mut out, budget)?;
                    stack.extend(next.into_iter().rev());
                }
                StepTask::Show { owner, k, arm } => {
                    let mut writes = made::show(self.plan, &mut out, owner, k, arm, budget)?;
                    out.writes.append(&mut writes);
                    if out.writes.len() > MAX_SCENE_WRITES as usize {
                        return Err(budget.fail_view(TripKind::ViewLimit));
                    }
                }
                StepTask::ForPlaced {
                    owner,
                    k,
                    region,
                    entries,
                    has_moves,
                } => {
                    let region_row = self.plan.tables().regions.get(region.index()).ok_or_else(|| budget.fail_mismatch())?;
                    let parent = made::object_ref(self.plan, &out, owner, region_row.object, budget)?.ok_or_else(|| budget.fail_mismatch())?;
                    let anchor_before = made::after_for_move(self.plan, &out, owner, made::Seated::Region(k), budget)?;
                    let stable_anchor = made::after_for_create(self.plan, &out, owner, made::Seated::Region(k), budget)?;
                    let row_count = entries.len();
                    out.placed_for_stack.push(PlacedForCursor {
                        owner,
                        region,
                        anchor_before,
                        stable_anchor,
                        parent,
                        batch_first_new_id: out.next_id,
                        current_row: None,
                        current_row_moved: false,
                        has_moves,
                        rows: Vec::with_capacity(row_count),
                    });
                    stack.push(StepTask::ForPlacedEnd);
                    for (row_task, stay_or_new) in entries.into_iter().rev() {
                        stack.push(StepTask::ForRowDone { stay_or_new });
                        stack.push(StepTask::node(row_task));
                        stack.push(StepTask::ForRowStart { stay_or_new });
                    }
                }
                StepTask::ForRowStart { stay_or_new } => {
                    let row_node = u32::try_from(out.nested.len()).map_err(|_| budget.fail_view(TripKind::ViewLimit))?;
                    let cursor = out.placed_for_stack.last_mut().ok_or_else(|| budget.fail_mismatch())?;
                    cursor.current_row = Some(row_node);
                    cursor.current_row_moved = !stay_or_new;
                }
                StepTask::ForRowDone { stay_or_new } => {
                    let row_node = {
                        let cursor = out.placed_for_stack.last_mut().ok_or_else(|| budget.fail_mismatch())?;
                        let row_node = cursor.current_row.take().ok_or_else(|| budget.fail_mismatch())?;
                        cursor.current_row_moved = false;
                        cursor.rows.push((row_node, stay_or_new));
                        row_node
                    };
                    if stay_or_new
                        && let Some(last_id) = made::last_top_root(self.plan, &out, row_node, budget)?
                        && let Some(cursor) = out.placed_for_stack.last_mut()
                    {
                        cursor.stable_anchor = Some(ObjectRef::Id(last_id));
                    }
                }
                StepTask::ForPlacedEnd => {
                    let cursor = out.placed_for_stack.pop().ok_or_else(|| budget.fail_mismatch())?;
                    let delegated_to_carried = self
                        .plan
                        .tables()
                        .regions
                        .get(cursor.region.index())
                        .is_some_and(|r| r.object == ObjectId(0))
                        && out.is_in_relocating_carried(self.plan.tables(), cursor.owner);
                    if cursor.has_moves && !delegated_to_carried {
                        out.reordered_for_anchors
                            .push((cursor.owner, cursor.region, cursor.stable_anchor));
                        let (engine_path, engine_path_cost) = out.engine_path(cursor.owner);
                        let engine_path_owned = engine_path.to_vec();
                        let mut final_anchor = cursor.anchor_before;
                        for (row_node, stay_or_new) in cursor.rows {
                            let roots = made::live_top_roots(self.plan, &out, row_node, budget)?;
                            for id in roots {
                                if !stay_or_new && id < cursor.batch_first_new_id {
                                    budget.spend_view(engine_path_cost.saturating_add(1))?;
                                    out.writes.push(Write::MoveId {
                                        at: engine_path_owned.clone(),
                                        id,
                                        parent: cursor.parent,
                                        after: final_anchor,
                                    });
                                }
                                final_anchor = Some(ObjectRef::Id(id));
                            }
                        }
                        if out.writes.len() > MAX_SCENE_WRITES as usize {
                            return Err(budget.fail_view(TripKind::ViewLimit));
                        }
                    }
                }
                StepTask::RelocateCarried {
                    node,
                    parent_ref,
                    anchor_before,
                    batch_first_new_id,
                    from_arm,
                    from_asleep,
                    row_asleep,
                } => {
                    if let Some(rc) = out.relocating_carried.take() {
                        out.reordered_for_anchors.push((rc.parent, rc.region, rc.stable_anchor));
                    }
                    let carried_motions = self.collect_carried_motions_in_tree(&out, node, batch_first_new_id, budget)?;
                    let mut moved = made::relocate(
                        self.plan,
                        &out,
                        node,
                        parent_ref,
                        anchor_before,
                        batch_first_new_id,
                        from_arm,
                        from_asleep,
                        &carried_motions,
                        row_asleep,
                        budget,
                    )?;
                    out.writes.append(&mut moved);
                    if out.writes.len() > MAX_SCENE_WRITES as usize {
                        return Err(budget.fail_view(TripKind::ViewLimit));
                    }
                }
                StepTask::Finish {
                    owner,
                    old,
                    everything,
                    shown_now,
                } => {
                    self.finish_node(view, owner, old, everything, &shown_now, stored, row_asleep, &mut out, budget)?;
                }
            }
        }
        let nested_count = u32::try_from(out.nested.len()).map_err(|_| budget.fail_mismatch())?;
        // Seed `used_event_defs` with:
        // 1. Every `def_base` live across other rows on a shared surface (swapped
        //    in/out in O(1) so per-row work is O(row motions), and so a source
        //    row's fresh placeholder cannot reuse a `def_base` carried to
        //    another presented row and collide on `#m <base>`).
        // 2. Every `def_base` that was live on this instance at the start of
        //    this step (including any placeholder replaced or vacated by
        //    `carry`), so a same-step replacement cannot immediately reuse an
        //    ended row's `def_base` and misroute an already-queued end report.
        // 3. Every `def_base` currently held by a live motion in the rebuilt tree.
        let is_shared = shared_used_defs.is_some();
        if let Some(shared) = shared_used_defs.as_deref_mut() {
            core::mem::swap(&mut out.used_event_defs, shared);
        }
        let defs_result: RunResult<()> = (|| {
            if !is_shared {
                for state in view.state.iter().chain(view.nested.iter().map(|n| &n.state)) {
                    record_live_event_defs(state, &mut out.used_event_defs, budget)?;
                }
                if let Some(carried) = &self.carried_placed {
                    if carried.into == view.instance {
                        record_live_event_defs(&carried.replaced_state, &mut out.used_event_defs, budget)?;
                        for node in &carried.replaced_nested {
                            record_live_event_defs(&node.state, &mut out.used_event_defs, budget)?;
                        }
                    }
                    if let Some(vacated) = &carried.vacated
                        && vacated.from == view.instance
                    {
                        record_live_event_defs(&vacated.state, &mut out.used_event_defs, budget)?;
                        for node in &vacated.nested {
                            record_live_event_defs(&node.state, &mut out.used_event_defs, budget)?;
                        }
                    }
                }
            }
            for state in out.root.iter().chain(out.nested.iter().map(|n| &n.state)) {
                record_live_event_defs(state, &mut out.used_event_defs, budget)?;
            }
            for owner in core::iter::once(None).chain((0..nested_count).map(Some)) {
                let mut def_writes = made::ensure_follow_defs(self.plan, &mut out, owner, budget)?;
                out.writes.append(&mut def_writes);
                let mut motion_def_writes = made::ensure_motion_defs(self.plan, &mut out, owner, budget)?;
                out.writes.append(&mut motion_def_writes);
            }
            Ok(())
        })();
        if let Some(shared) = shared_used_defs {
            core::mem::swap(&mut out.used_event_defs, shared);
        }
        defs_result?;
        // Emit carry easing `LinearAnimation` definitions after all other
        // `Create`s so definition ids stay strictly ascending, then emit their
        // `Play` commands after `reconcile_motions` and before `reconcile_follows`.
        // When the artboard's carry definition cache hits `MAX_CARRY_DEFS` on a
        // cache miss, `emit_carry_easing_def` returns `None` and we snap
        // cleanly via direct `Write::SetId` without creating more parentless
        // runtime definitions.
        let pending_carries = core::mem::take(&mut out.pending_carry_easings);
        let mut carry_defs: Vec<(Option<u32>, u64, Vec<Option<ObjectRef>>, TimingHalf, Vec<CarryTrack>, Vec<SilencedTransition>)> =
            Vec::with_capacity(pending_carries.len());
        for (owner, timing, tracks, silenced_transitions, cancel_targets) in pending_carries {
            let (engine_path, engine_path_cost) = {
                let (p, c) = out.engine_path(owner);
                (p.to_vec(), c)
            };
            match made::emit_carry_easing_def(self.plan, &mut out, owner, &tracks, timing, budget)? {
                Some((anim_id, targets, mut def_writes)) => {
                    out.writes.append(&mut def_writes);
                    // Silence active `PropertyTransition` records BEFORE emitting
                    // `SetId(target, prop, start)` so `Operation::Commands` sets
                    // `propertyKey = 0` first and the trailing `SetCreated`
                    // cancels any running CSS transition at take-off.
                    for &st in &silenced_transitions {
                        budget.spend_view(engine_path_cost.saturating_add(1))?;
                        out.writes.push(Write::SetId {
                            at: engine_path.clone(),
                            id: st.id,
                            property: made::PROPERTY_TRANSITION_PROPERTY_KEY,
                            value: CommandValue::Unsigned(0),
                        });
                    }
                    for (target_id, prop, start) in cancel_targets {
                        budget.spend_view(engine_path_cost.saturating_add(1))?;
                        out.writes.push(Write::SetId {
                            at: engine_path.clone(),
                            id: target_id,
                            property: prop,
                            value: start.to_command_value(),
                        });
                    }
                    carry_defs.push((owner, anim_id, targets, timing, tracks, silenced_transitions));
                }
                None => {
                    // Hard cap reached on cache miss: silence active
                    // `PropertyTransition`s BEFORE emitting `SetId(..., end)`
                    // so `Operation::Commands` sets `propertyKey = 0` first
                    // and the trailing `Operation::SetCreated` cancels any
                    // running CSS transition and snaps immediately to
                    // `track.end` without starting a new transition. Retain a
                    // zero-motion `CarryEasing` record when any transition was
                    // silenced so the next step restores `propertyKey` cleanly
                    // before any non-carry write.
                    for &st in &silenced_transitions {
                        budget.spend_view(engine_path_cost.saturating_add(1))?;
                        out.writes.push(Write::SetId {
                            at: engine_path.clone(),
                            id: st.id,
                            property: made::PROPERTY_TRANSITION_PROPERTY_KEY,
                            value: CommandValue::Unsigned(0),
                        });
                    }
                    for track in &tracks {
                        budget.spend_view(engine_path_cost.saturating_add(1))?;
                        out.writes.push(Write::SetId {
                            at: engine_path.clone(),
                            id: track.target,
                            property: track.property,
                            value: track.end.to_command_value(),
                        });
                    }
                    if !silenced_transitions.is_empty()
                        && let Some(state) = out.state_mut(owner)
                    {
                        state.carry_easing = Some(Box::new(CarryEasing {
                            motion: 0,
                            started_at: self.root.now,
                            paused_at: None,
                            paused_ms: 0,
                            timing: TimingHalf { duration_ms: 0, curve: timing.curve },
                            tracks,
                            silenced_transitions,
                        }));
                    }
                }
            }
        }
        // Reconcile `Play` motions (rank 11) before `PlayFollow` motions (rank 12)
        // so motion ids remain strictly ascending in rank-sorted command order.
        for owner in core::iter::once(None).chain((0..nested_count).map(Some)) {
            if out.state(owner).is_some_and(|s| s.fresh) {
                continue;
            }
            let mut motion_writes = made::reconcile_motions(self.plan, &mut out, owner, budget)?;
            out.writes.append(&mut motion_writes);
        }
        for (owner, anim_id, targets, timing, tracks, silenced_transitions) in carry_defs {
            let (motion, play_write) = made::emit_carry_easing_play(&mut out, owner, anim_id, targets, budget)?;
            out.writes.push(play_write);
            if let Some(state) = out.state_mut(owner) {
                state.carry_easing = Some(Box::new(CarryEasing {
                    motion,
                    started_at: self.root.now,
                    paused_at: None,
                    paused_ms: 0,
                    timing,
                    tracks,
                    silenced_transitions,
                }));
            }
        }
        for owner in core::iter::once(None).chain((0..nested_count).map(Some)) {
            if out.state(owner).is_some_and(|s| s.fresh) {
                continue;
            }
            let mut follow_writes = made::reconcile_follows(self.plan, &mut out, owner, budget)?;
            out.writes.append(&mut follow_writes);
            let mut overlay_writes = made::reconcile_overlays(self.plan, &out, owner, budget)?;
            out.writes.append(&mut overlay_writes);
        }
        if out.writes.len() > MAX_SCENE_WRITES as usize {
            return Err(budget.fail_view(TripKind::ViewLimit));
        }
        let Some(state) = out.root else {
            return Err(budget.fail_mismatch());
        };
        let mut writes = out.writes;
        budget.spend_view(u32::try_from(writes.len()).unwrap_or(u32::MAX).saturating_mul(2))?;
        primer_plan::compact_sort::sort_by_key(&mut writes, Write::rank);
        Ok((state, out.nested, writes, out.next_id))
    }

    /// Work out one instance (the module note), adding it and its structural
    /// writes to `out`. Returns the tasks for its seated regions (in seat
    /// order), then its own [`StepTask::Finish`] (bindings, inputs and fires),
    /// then its file-route children, in execution order.
    #[allow(clippy::too_many_arguments)]
    fn node(
        &self,
        view: &InstanceView,
        kids: &[Vec<u32>],
        task: Task,
        stored: Option<&Stored>,
        given: Given<'_>,
        row_asleep: bool,
        shared_page_defs: Option<&PageDefs>,
        out: &mut Tree,
        budget: &mut Budget,
    ) -> RunResult<Vec<StepTask>> {
        let t = self.plan.tables();
        let old_state: Option<&ComponentView> = match task.old {
            None => None,
            Some(None) => view.state.as_ref(),
            Some(Some(i)) => view.nested.get(i as usize).map(|node| &node.state),
        };
        let old_slot = match task.old {
            Some(Some(i)) => (i as usize).saturating_add(1),
            _ => 0,
        };
        let old_kids: &[u32] = if task.old.is_some() { kids.get(old_slot).map_or(&[], Vec::as_slice) } else { &[] };
        let (mode, filled, component, item) = match task.how {
            How::Carry { clear_handles } => {
                let Some(state) = old_state else {
                    return Err(budget.fail_mismatch());
                };
                let Some(step) = task.step else {
                    return Err(budget.fail_mismatch());
                };
                let region = t.regions.get(step.region.index()).ok_or_else(|| budget.fail_mismatch())?;
                let (component, slot) = if region.kind == RegionKind::Children {
                    let ctx = out.slot(task.above.flatten()).ok_or_else(|| budget.fail_mismatch())?;
                    (ctx.component, out.slot(ctx.caller.to_opt()))
                } else {
                    let arm_pos = match step.key {
                        Key::Arm(arm) => arm,
                        Key::Row(_) => 0,
                    };
                    let arm = t.arm_at(step.region, arm_pos).ok_or_else(|| budget.fail_mismatch())?;
                    let component = arm_component(t, arm).ok_or_else(|| budget.fail_mismatch())?;
                    let next_idx = u32::try_from(out.nested.len()).map_err(|_| budget.fail_view(TripKind::ViewLimit))?;
                    let slot = t.arms.get(arm.index()).and_then(|row| row.slot).map(|fill| SlotContext {
                        arm,
                        component: fill.component,
                        caller: NodeRef::from_opt(task.above.flatten()),
                        row_holder: NodeRef::from_opt((region.kind == RegionKind::For).then_some(next_idx)),
                    });
                    (component, slot)
                };
                let mut state = state.clone_charged(budget)?;
                if clear_handles {
                    clear_command_handles(&mut state);
                }
                let preserve_fresh = state.fresh;
                let index = out.push(
                    task.above.flatten(),
                    Some(step),
                    component,
                    slot,
                    state,
                    (Vec::new(), 0),
                    (Vec::new(), 0),
                    None,
                    budget,
                )?;
                if preserve_fresh
                    && let Some(node) = index.and_then(|i| out.nested.get_mut(i as usize))
                {
                    node.state.fresh = true;
                }
                return Ok(old_kids
                    .iter()
                    .map(|&i| {
                        StepTask::node(Task {
                            old: Some(Some(i)),
                            above: Some(index),
                            step: view.nested.get(i as usize).map(|node| node.step.clone()),
                            how: How::Carry { clear_handles },
                        })
                    })
                    .collect());
            }
            How::Work {
                mode,
                filled,
                component,
                item,
            } => (mode, filled, component, item),
        };
        // A state started and never worked out is worked out whole, however
        // the task came: a step that started it before step 11 (a `scene`
        // or engine event that came with no view, or one settling refused)
        // followed it as kept. Its own slots are kept, with what an action
        // stored in them this step.
        let mode = match (mode, old_state) {
            (Mode::Follow, Some(state)) if state.fresh => Mode::Whole,
            _ => mode,
        };
        let (Some(comp_row), Some(props), Some(bindings), Some(inputs), Some(regions), Some(slots)) = (
            t.components.get(component.index()),
            t.props_of(component),
            t.bindings_of(component),
            t.inputs_of(component),
            t.regions_of(component),
            t.component_slots_of(component),
        ) else {
            return Err(budget.fail_mismatch());
        };
        // One unit for the instance and one for each row it holds, whatever
        // its code costs.
        let rows = props
            .len()
            .saturating_add(slots.len())
            .saturating_add(bindings.len())
            .saturating_add(inputs.len())
            .saturating_add(regions.len())
            .saturating_add(1);
        budget.spend_view(u32::try_from(rows).unwrap_or(u32::MAX))?;
        // The path that names it: the one above's, and its step.
        let above_path: &[Step] = match task.above {
            None => &[],
            Some(None) => &[],
            Some(Some(i)) => out.paths.get(i as usize).map_or(&[], |(path, _)| path.as_slice()),
        };
        let mut path = Vec::with_capacity(above_path.len().saturating_add(1));
        // What one copy of the path costs, charged before each write that
        // holds one is made: one unit a step and its key's size.
        let mut path_cost: u32 = 0;
        let max_val = budget.max_value_size();
        for step in above_path.iter().chain(task.step.as_ref()) {
            let cost = key_size(&step.key, max_val).saturating_add(1);
            budget.spend_view(cost)?;
            path_cost = path_cost.saturating_add(cost);
            path.push(step.clone());
        }
        if path.len() > out.max_view_depth as usize {
            return Err(budget.fail_view(TripKind::ViewLimit));
        }
        // The path of the instance that owns the artboard where this
        // instance's commands run: its parent's for a placed instance (or a
        // slot fill, which is always placed), its own for one that owns an
        // artboard.
        let is_placed = matches!(filled, Filled::Arm(arm) if made::placed(t, arm)) || matches!(filled, Filled::Slot { .. });
        let (engine_path, engine_path_cost) = if is_placed {
            let parent = task.above.ok_or_else(|| budget.fail_mismatch())?;
            let (parent_path, parent_cost) = out.engine_path(parent);
            budget.spend_view(parent_cost.saturating_add(1))?;
            (parent_path.to_vec(), parent_cost)
        } else {
            budget.spend_view(path_cost.saturating_add(1))?;
            (path.clone(), path_cost)
        };
        let everything = mode != Mode::Follow;
        let row_item_changed = item.is_some();
        // Props.
        let (mut state, prop_marks) = {
            let above_marks = match filled {
                Filled::Slot { caller, .. } => out.marks(caller.to_opt()),
                _ => match task.above {
                    None => None,
                    Some(None) => out.root_marks.as_ref(),
                    Some(Some(i)) => out.marks.get(i as usize),
                },
            };
            let above_state = match filled {
                Filled::Slot { caller, .. } => out.state(caller.to_opt()),
                _ => match task.above {
                    None => None,
                    Some(None) => out.root.as_ref(),
                    Some(Some(i)) => out.nested.get(i as usize).map(|node| &node.state),
                },
            };
            let slot_row_changed = match filled {
                Filled::Slot { row_holder, .. } => row_holder.to_opt().and_then(|h| out.marks(Some(h))).is_some_and(|m| m.row_item_changed),
                _ => false,
            };
            // The item is charged before it is copied.
            let params = match filled {
                Filled::Slot { row_holder, .. } => match row_holder.to_opt().and_then(|h| out.state(Some(h))).and_then(|s| s.item.as_ref()) {
                    Some(row) => Some(row.params(budget)?),
                    None => None,
                },
                _ => match &item {
                    Some(row) => Some(row.params(budget)?),
                    None => None,
                },
            };
            let (item_values, measures) = match &params {
                Some((values, measures)) => (values.as_slice(), measures.as_slice()),
                None => (&[] as &[Value], &[] as &[Measure]),
            };
            let from = match (filled, above_state) {
                (Filled::Route(route), _) => From::Root(route, &self.root),
                (Filled::Given, _) => From::Given(given.props),
                (Filled::Arm(arm), Some(state)) => From::Above(
                    arm,
                    Above {
                        state,
                        item: item_values,
                        measures,
                        environment: Some((&self.environment, &view.place)),
                        settled_presentations: self.root.record.settled_presentations(),
                    },
                ),
                (Filled::Slot { arm, .. }, Some(state)) => From::Slot(
                    arm,
                    Above {
                        state,
                        item: item_values,
                        measures,
                        environment: Some((&self.environment, &view.place)),
                        settled_presentations: self.root.record.settled_presentations(),
                    },
                ),
                (Filled::Arm(_) | Filled::Slot { .. }, None) => return Err(budget.fail_mismatch()),
            };
            #[derive(Clone, Copy)]
            enum SlotAbove<'a> {
                Ref(&'a Value),
                FixedDark(bool),
            }
            let slot_above_inherited = |position: usize| -> Option<(SlotAbove<'_>, bool)> {
                if !matches!(filled, Filled::Slot { .. }) {
                    return None;
                }
                let prop_name = t.string(props.get(position)?.name)?;
                if !matches!(prop_name, "inherited color" | "inherited color dark" | "inherited dark") {
                    return None;
                }
                let above_node = task.above.flatten();
                let above_comp = out.component(above_node)?;
                match self.plan.slot_placement_carrier(above_comp) {
                    primer_plan::SlotCarrierKind::None => return None,
                    primer_plan::SlotCarrierKind::ColorOnly if prop_name == "inherited dark" => return None,
                    primer_plan::SlotCarrierKind::ColorAndDark if prop_name == "inherited dark" => {
                        return Some((SlotAbove::FixedDark(true), false));
                    }
                    primer_plan::SlotCarrierKind::ColorAndLight if prop_name == "inherited dark" => {
                        return Some((SlotAbove::FixedDark(false), false));
                    }
                    primer_plan::SlotCarrierKind::All
                    | primer_plan::SlotCarrierKind::ColorOnly
                    | primer_plan::SlotCarrierKind::ColorAndDark
                    | primer_plan::SlotCarrierKind::ColorAndLight => {}
                }
                let above_props = t.props_of(above_comp)?;
                let above_pos = above_props.iter().position(|row| t.string(row.name) == Some(prop_name))?;
                let above_val = out.state(above_node)?.props.get(above_pos)?;
                let above_dirty = out
                    .marks(above_node)
                    .is_some_and(|m| m.props.get(above_pos).copied().unwrap_or(false));
                Some((SlotAbove::Ref(above_val), above_dirty))
            };
            match old_state.filter(|_| mode != Mode::New) {
                None => {
                    let mut values = Vec::with_capacity(props.len());
                    for position in 0..props.len() {
                        match slot_above_inherited(position) {
                            Some((SlotAbove::Ref(above_val), _)) if !matches!(above_val, Value::None) => {
                                let size = above_val.measure_with(budget.max_value_size()).map_or(u32::MAX, |m| m.size);
                                budget.spend_view(size.saturating_add(1))?;
                                values.push(above_val.clone());
                            }
                            Some((SlotAbove::FixedDark(dark), _)) => {
                                budget.spend_view(3)?;
                                values.push(Value::some(Value::Bool(dark)));
                            }
                            _ => values.push(from.value(t, position, budget)?),
                        }
                    }
                    let own_overrides = match filled {
                        Filled::Given => given.own,
                        Filled::Route(_) | Filled::Arm(_) | Filled::Slot { .. } => &[],
                    };
                    (start_from(t, component, values, own_overrides, Some((&self.environment, &view.place)), self.root.record.settled_presentations(), budget)?, vec![true; props.len()])
                }
                Some(old) => {
                    let mut state = old.clone_charged(budget)?;
                    let mut marks = vec![false; props.len()];
                    let all = everything || item.is_some() || slot_row_changed;
                    for (position, mark) in marks.iter_mut().enumerate() {
                        let offset = u32::try_from(position).unwrap_or(u32::MAX);
                        let (reads, body) = match filled {
                            Filled::Route(OnStack {
                                shown: Shown::Route(route),
                                ..
                            }) => {
                                let start = t.routes.get(route.index()).map_or(0, |row| row.props.start);
                                let id = RoutePropId(start.saturating_add(offset));
                                (self.plan.prop_reads(id), Body::Prop(id))
                            }
                            Filled::Route(OnStack {
                                shown: Shown::Entry(route),
                                ..
                            }) => {
                                let start = t.stack_routes.get(route.index()).map_or(0, |row| row.props.start);
                                let id = StackPropId(start.saturating_add(offset));
                                (self.plan.stack_prop_reads(id), Body::StackProp(id))
                            }
                            Filled::Arm(arm) => {
                                let start = match t.arms.get(arm.index()).map(|row| row.shows) {
                                    Some(Shows::Component { props, .. }) => props.start,
                                    _ => 0,
                                };
                                let id = ArmPropId(start.saturating_add(offset));
                                (self.plan.arm_prop_reads(id), Body::ArmProp(id))
                            }
                            Filled::Slot { arm, .. } => {
                                let start = t.arms.get(arm.index()).and_then(|row| row.slot).map_or(0, |slot| slot.props.start);
                                let id = ArmPropId(start.saturating_add(offset));
                                (self.plan.arm_prop_reads(id), Body::ArmProp(id))
                            }
                            Filled::Given => (&[] as &[Read], Body::View),
                        };
                        let above_inherited = slot_above_inherited(position);
                        let above_dirty = above_inherited.is_some_and(|(_, dirty)| dirty);
                        let touched = match (filled, above_marks) {
                            (Filled::Route(_), _) => {
                                budget.spend_body(u32::try_from(reads.len()).unwrap_or(u32::MAX), body)?;
                                reads.iter().any(|read| self.changed.read(*read))
                            }
                            (Filled::Arm(_) | Filled::Slot { .. }, Some(marks)) => marks.touched(reads, budget, body)?,
                            (Filled::Arm(_) | Filled::Slot { .. }, None) => true,
                            (Filled::Given, _) => false,
                        };
                        if !all && !touched && !above_dirty {
                            continue;
                        }
                        let value = match above_inherited {
                            Some((SlotAbove::Ref(above_val), _)) if !matches!(above_val, Value::None) => {
                                let size = above_val.measure_with(budget.max_value_size()).map_or(u32::MAX, |m| m.size);
                                budget.spend_view(size.saturating_add(1))?;
                                above_val.clone()
                            }
                            Some((SlotAbove::FixedDark(dark), _)) => {
                                budget.spend_view(3)?;
                                Value::some(Value::Bool(dark))
                            }
                            _ => from.value(t, position, budget)?,
                        };
                        if let Some(old) = state.props.get_mut(position) {
                            compare_charged(old, &value, budget, body)?;
                            if *old != value {
                                *old = value;
                                *mark = true;
                            }
                        }
                    }
                    if self.reevaluate_own {
                        let own_overrides = match filled {
                            Filled::Given => given.own,
                            Filled::Route(_) | Filled::Arm(_) | Filled::Slot { .. } => &[],
                        };
                        let current_props = core::mem::take(&mut state.props);
                        let fresh = start_from(t, component, current_props, own_overrides, Some((&self.environment, &view.place)), self.root.record.settled_presentations(), budget)?;
                        state.props = fresh.props;
                        state.slots = fresh.slots;
                    }
                    (state, marks)
                }
            }
        };
        // A row worked out with its item keeps it, in place of the one it
        // had; a row whose list was not worked out again keeps its own.
        if let Some(row) = item {
            state.item = Some(row);
        }
        let stored_here = match (stored, task.old) {
            (Some(stored), Some(node)) => stored.on(node),
            _ => None,
        };
        let own_marks = match (mode, stored_here) {
            (Mode::New, _) => vec![true; slots.len()],
            _ if self.reevaluate_own => vec![true; slots.len()],
            (_, Some(stored)) => {
                let mut marks = vec![false; slots.len()];
                for position in &stored.slots {
                    if let Some(mark) = marks.get_mut(*position as usize) {
                        *mark = true;
                    }
                }
                marks
            }
            _ => vec![false; slots.len()],
        };
        let marks = Marks {
            own: own_marks,
            props: prop_marks,
            env: self.changed.env_of(view.instance),
            row_item_changed,
            presented: self.changed.presented,
        };
        let new = mode == Mode::New || old_state.is_none();
        let follow_mode = if mode == Mode::Follow { Mode::Follow } else { Mode::Whole };
        // The place this instance takes in the new tree, which its children
        // and seated tasks name: nothing is pushed to `out` before this
        // instance is pushed right after the regions loop.
        let owner = match task.step {
            None => None,
            Some(_) => Some(u32::try_from(out.nested.len()).map_err(|_| budget.fail_view(TripKind::ViewLimit))?),
        };
        let my_slot = match filled {
            Filled::Route(_) | Filled::Given => None,
            Filled::Arm(arm) => t.arms.get(arm.index()).and_then(|row| {
                let fill = row.slot?;
                let is_for = t.regions.get(row.region.index()).is_some_and(|r| r.kind == RegionKind::For);
                Some(SlotContext {
                    arm,
                    component: fill.component,
                    caller: NodeRef::from_opt(task.above.flatten()),
                    row_holder: NodeRef::from_opt(if is_for { owner } else { None }),
                })
            }),
            Filled::Slot { caller, .. } => out.slot(caller.to_opt()),
        };
        let above = Some(owner);
        // What each region showed before this step, so an arm shown now and
        // not then is known: what sits beneath it is worked out whole.
        budget.spend_view(u32::try_from(state.showing.len()).unwrap_or(u32::MAX))?;
        let before: Vec<Option<u32>> = if new { vec![None; state.showing.len()] } else { state.showing.clone() };
        // Regions, in order. Seated work (inline created arm shows and placed
        // component instances) is collected and sorted by seat order so each
        // earlier sibling is made before one seated after it walks `after`.
        let mut seated_tasks: Vec<((u32, usize, u32, usize), StepTask)> = Vec::new();
        let mut file_children: Vec<StepTask> = Vec::new();
        let mut structure = Vec::new();
        let mut shown_now: Vec<ArmId> = Vec::new();
        // The instances under this one that end while their place or engine
        // occurrence lives on: a reset arm's, by their places in `nested`.
        let mut ended: Vec<(u32, bool)> = Vec::new();
        for (offset, region) in (0u32..).zip(regions) {
            let id = RegionId(comp_row.regions.start.saturating_add(offset));
            let k = offset as usize;
            let fail_body = Body::Subject(id);
            let mine = |i: &&u32| view.nested.get(**i as usize).is_some_and(|node| node.step.region == id);
            if region.kind == RegionKind::Children {
                let held = self.plan.region_under(id);
                let away = hidden(&state.showing, held);
                let was = if new { None } else { state.showing.get(k).copied().flatten() };
                let now = if my_slot.is_none() || away {
                    None
                } else if let Some(subject_code) = region.subject {
                    let again = everything
                        || entered(&state.showing, &before, held)
                        || marks.touched(self.plan.subject_reads(id), budget, Body::Subject(id))?;
                    if again {
                        budget.spend_body(1, fail_body)?;
                        let reads = Reads {
                            own: &state.slots,
                            props: &state.props,
                            environment: Some((&self.environment, &view.place)),
                            settled_presentations: self.root.record.settled_presentations(),
                            ..Reads::NOTHING
                        };
                        let out_value = evaluate_body_and_spend(t, subject_code, &reads, fail_body, budget)?;
                        match out_value.value {
                            Value::Bool(b) => b.then_some(0),
                            value => {
                                return Err(budget.fail_wrong(fail_body, subject_code, "boolean", &value));
                            }
                        }
                    } else {
                        was
                    }
                } else {
                    Some(0)
                };
                if let Some(slot) = state.showing.get_mut(k) {
                    *slot = now;
                }
                budget.spend_view(u32::try_from(old_kids.len()).unwrap_or(u32::MAX))?;
                let old_children: Vec<u32> = old_kids.iter().filter(mine).copied().collect();
                let away_in_dropped = made::inside_hidden(self.plan, component, &state.showing, id);
                let changed = now != was;
                let expected_slot_row = my_slot.and_then(|ctx| t.components.get(ctx.component.index()));
                let mut kept = None;
                for i in old_children {
                    let shape_matches = expected_slot_row.is_some_and(|row| {
                        view.nested.get(i as usize).is_some_and(|node| {
                            node.step.key == Key::Arm(0)
                                && node.state.slots.len() == row.slots.len as usize
                                && node.state.props.len() == row.props.len as usize
                                && node.state.showing.len() == row.regions.len as usize
                                && node.state.written.len() == row.bindings.len as usize
                                && node.state.inputs.len() == row.inputs.len as usize
                        })
                    });
                    if now == Some(0) && !changed && shape_matches && kept.is_none() {
                        kept = Some(i);
                    } else {
                        ended.push((i, !away_in_dropped));
                    }
                }
                if now == Some(0)
                    && let Some(ctx) = my_slot
                {
                    let step = Some(Step {
                        region: id,
                        key: Key::Arm(0),
                    });
                    let slot_filled = Filled::Slot {
                        arm: ctx.arm,
                        caller: ctx.caller,
                        row_holder: ctx.row_holder,
                    };
                    let child_task = match kept {
                        Some(i) => Task::work(Some(Some(i)), above, step, follow_mode, slot_filled, ctx.component, None),
                        None => Task::work(None, above, step, Mode::New, slot_filled, ctx.component, None),
                    };
                    seated_tasks.push((made::region_order(self.plan, component, regions, k), StepTask::node(child_task)));
                }
                continue;
            }
            // A use shows its one arm for as long as this instance lives:
            // its instance is kept and followed, or made with this one.
            // Nothing hides, shows or resets it.
            let Some(subject_code) = region.subject else {
                let arm = region.arms.nth(0).ok_or_else(|| budget.fail_mismatch())?;
                let child = arm_component(t, arm).ok_or_else(|| budget.fail_mismatch())?;
                if let Some(slot) = state.showing.get_mut(k) {
                    *slot = Some(0);
                }
                budget.spend_view(u32::try_from(old_kids.len()).unwrap_or(u32::MAX))?;
                let kept = old_kids.iter().filter(mine).copied().find(|i| {
                    view.nested.get(*i as usize).is_some_and(|node| node.step.key == Key::Arm(0))
                });
                let step = Some(Step {
                    region: id,
                    key: Key::Arm(0),
                });
                let child_task = match kept {
                    Some(i) => Task::work(Some(Some(i)), above, step, follow_mode, Filled::Arm(arm), child, None),
                    None => Task::work(None, above, step, Mode::New, Filled::Arm(arm), child, None),
                };
                if made::placed(t, arm) {
                    if kept.is_none_or(|i| view.nested.get(i as usize).is_some_and(|node| node.state.made_with.is_none() || node.state.fresh)) {
                        shown_now.push(arm);
                    }
                    seated_tasks.push((made::region_order(self.plan, component, regions, k), StepTask::node(child_task)));
                } else {
                    file_children.push(StepTask::node(child_task));
                }
                continue;
            };
            // A region held beneath an arm that is not showing works out
            // nothing and shows no arm; one whose arm was just shown is
            // worked out whole. The arm's region comes before this one, so
            // what it shows is already this step's.
            let held = self.plan.region_under(id);
            let away = hidden(&state.showing, held);
            let mut again = !away
                && (everything
                    || entered(&state.showing, &before, held)
                    || marks.touched(self.plan.subject_reads(id), budget, Body::Subject(id))?);
            // A `for` is worked out again too when what its rows' props read
            // changed, so each row has its item to work them out with.
            if region.kind == RegionKind::For && !again && !away {
                let fills = match region.arms.nth(0).and_then(|arm| t.arms.get(arm.index())).map(|row| row.shows) {
                    Some(Shows::Component { props, .. }) => props,
                    _ => primer_plan::Rows::empty(),
                };
                for fill in fills.iter() {
                    let fill: ArmPropId = fill;
                    if marks.touched(self.plan.arm_prop_reads(fill), budget, Body::ArmProp(fill))? {
                        again = true;
                        break;
                    }
                }
            }
            let subject = if again {
                budget.spend_body(1, fail_body)?;
                let reads = Reads {
                    own: &state.slots,
                    props: &state.props,
                    environment: Some((&self.environment, &view.place)),
                    settled_presentations: self.root.record.settled_presentations(),
                    ..Reads::NOTHING
                };
                Some(evaluate_body(t, subject_code, &reads, fail_body, budget)?)
            } else {
                None
            };
            budget.spend_view(u32::try_from(old_kids.len()).unwrap_or(u32::MAX))?;
            let old_children: Vec<u32> = old_kids.iter().filter(mine).copied().collect();
            if region.kind == RegionKind::For {
                let arm = region.arms.nth(0).ok_or_else(|| budget.fail_mismatch())?;
                let row_component = arm_component(t, arm).ok_or_else(|| budget.fail_mismatch())?;
                // Away, it has no rows.
                let list = if away { Some(Value::List(Vec::new())) } else { subject.map(|out_value| out_value.value) };
                if made::placed(t, arm) {
                    let away_in_dropped = made::inside_hidden(self.plan, component, &state.showing, id);
                    match list {
                        None => {
                            let entries: Vec<(Task, bool)> = old_children
                                .into_iter()
                                .map(|i| {
                                    let step = view.nested.get(i as usize).map(|node| node.step.clone());
                                    (
                                        Task::work(Some(Some(i)), above, step, follow_mode, Filled::Arm(arm), row_component, None),
                                        true,
                                    )
                                })
                                .collect();
                            if !entries.is_empty() {
                                seated_tasks.push((
                                    made::region_order(self.plan, component, regions, k),
                                    StepTask::ForPlaced {
                                        owner,
                                        k,
                                        region: id,
                                        entries,
                                        has_moves: false,
                                    },
                                ));
                            }
                        }
                        Some(list) => {
                            let (rows, stay, has_moves) =
                                self.rows_placed(region, id, list, view, &old_children, away_in_dropped, &mut ended, budget)?;
                            if let Some(slot) = state.showing.get_mut(k) {
                                *slot = Some(u32::try_from(rows.len()).unwrap_or(u32::MAX));
                            }
                            let mut any_new = false;
                            let mut entries = Vec::with_capacity(rows.len());
                            for (idx, (item, index, key, old)) in rows.into_iter().enumerate() {
                                if old.is_none_or(|i| view.nested.get(i as usize).is_some_and(|n| n.state.made_with.is_none() || n.state.fresh)) {
                                    any_new = true;
                                }
                                let mode = if old.is_some() { follow_mode } else { Mode::New };
                                let stay_or_new = old.is_none() || stay.get(idx).copied().unwrap_or(false);
                                let step = Some(Step {
                                    region: id,
                                    key: Key::Row(key),
                                });
                                let item = Some(RowItem { item, index });
                                entries.push((
                                    Task::work(old.map(Some), above, step, mode, Filled::Arm(arm), row_component, item),
                                    stay_or_new,
                                ));
                            }
                            if any_new {
                                shown_now.push(arm);
                            }
                            if !entries.is_empty() {
                                seated_tasks.push((
                                    made::region_order(self.plan, component, regions, k),
                                    StepTask::ForPlaced {
                                        owner,
                                        k,
                                        region: id,
                                        entries,
                                        has_moves,
                                    },
                                ));
                            }
                        }
                    }
                    continue;
                }
                match list {
                    None => {
                        // Not worked out again: the rows stay as they are,
                        // and so does their count.
                        for i in old_children {
                            let step = view.nested.get(i as usize).map(|node| node.step.clone());
                            file_children.push(StepTask::node(Task::work(
                                Some(Some(i)),
                                above,
                                step,
                                follow_mode,
                                Filled::Arm(arm),
                                row_component,
                                None,
                            )));
                        }
                    }
                    Some(list) => {
                        let at = (path.as_slice(), path_cost);
                        let rows = self.rows(region, id, list, at, view, &old_children, &mut structure, budget)?;
                        if let Some(slot) = state.showing.get_mut(k) {
                            *slot = Some(u32::try_from(rows.len()).unwrap_or(u32::MAX));
                        }
                        for (item, index, key, old) in rows {
                            let mode = if old.is_some() { follow_mode } else { Mode::New };
                            let step = Some(Step {
                                region: id,
                                key: Key::Row(key),
                            });
                            let item = Some(RowItem { item, index });
                            file_children.push(StepTask::node(Task::work(
                                old.map(Some),
                                above,
                                step,
                                mode,
                                Filled::Arm(arm),
                                row_component,
                                item,
                            )));
                        }
                    }
                }
                continue;
            }
            let was = if new { None } else { state.showing.get(k).copied().flatten() };
            let now = match subject {
                None if away => None,
                None => was,
                Some(out_value) => {
                    budget.spend_body_at(out_value.measure.size, end_of(subject_code.len), fail_body)?;
                    match (region.kind, out_value.value) {
                        (RegionKind::If | RegionKind::Hidden, Value::Bool(true)) => Some(0),
                        (RegionKind::If | RegionKind::Hidden, Value::Bool(false)) => (region.arms.len > 1).then_some(1),
                        (RegionKind::Match, Value::Number(n)) => {
                            let n = n.get();
                            // A whole number below the count of arms, so it
                            // fits a `u32` exactly.
                            let whole = n >= 0.0 && n.fract() == 0.0 && n < f64::from(region.arms.len);
                            whole.then_some(n as u32)
                        }
                        (_, value) => {
                            let expected = if region.kind == RegionKind::Match { "number" } else { "boolean" };
                            return Err(budget.fail_body(fail_body, end_of(subject_code.len), TripKind::WrongKind {
                                    expected,
                                    found: value.kind(),
                                },));
                        }
                    }
                }
            };
            if let Some(slot) = state.showing.get_mut(k) {
                *slot = now;
            }
            let changed = now != was;
            if changed {
                let created_obj = |arm: Option<u32>| arm.and_then(|arm| region.arms.nth(arm)).filter(|arm| made::created_object(t, *arm));
                let placed_arm = |arm: Option<u32>| arm.and_then(|arm| region.arms.nth(arm)).filter(|arm| made::placed(t, *arm));
                let writes = u32::from(was.is_some())
                    .saturating_mul(1u32.saturating_add(u32::from(region.reset)))
                    .saturating_add(u32::from(now.is_some()));
                budget.spend_view(writes.saturating_mul(engine_path_cost.max(path_cost).saturating_add(1)))?;
                // An inline arm on the created route is dropped by its first
                // object unless it was made inside content an arm not showing
                // drops with it; a placed arm's instance ends below. Neither
                // writes `Hide` or `Reset`.
                if let Some(was_arm) = created_obj(was) {
                    let first = match state.made.get_mut(k).and_then(Option::take) {
                        Some(id) => Some(id),
                        None if state.fresh => None,
                        None => return Err(budget.fail_mismatch()),
                    };
                    if let Some(first) = first
                        && !made::inside_hidden(self.plan, component, &state.showing, id)
                    {
                        let owner_exit_defs = if is_placed {
                            let ab_owner = out.artboard_owner(t, task.above.flatten());
                            out.state(ab_owner).map_or(&[][..], |s| s.exit_defs.as_slice())
                        } else {
                            state.exit_defs.as_slice()
                        };
                        let exit = made::drop_exit_for_arm(self.plan, was_arm, first, owner_exit_defs, budget)?;
                        structure.push(Write::Drop {
                            at: engine_path.clone(),
                            id: first,
                            exit,
                        });
                    }
                } else if placed_arm(was).is_some() {
                    // Dropped through `ended` below.
                } else if let Some(arm) = was {
                    structure.push(Write::Hide {
                        at: path.clone(),
                        region: id,
                        arm,
                    });
                    if region.reset {
                        structure.push(Write::Reset {
                            at: path.clone(),
                            region: id,
                            arm,
                        });
                    }
                }
                // Made once every region shows what it shows now, in seat
                // order, so each knows the siblings it comes after.
                if let Some(arm) = created_obj(now) {
                    shown_now.push(arm);
                    seated_tasks.push((
                        made::region_order(self.plan, component, regions, k),
                        StepTask::Show { owner, k, arm },
                    ));
                } else if placed_arm(now).is_some() {
                    // Made when the placed child's `StepTask::Node` runs below.
                } else if let Some(arm) = now {
                    structure.push(Write::Show {
                        at: path.clone(),
                        region: id,
                        arm,
                    });
                }
            } else if let Some(arm) = now
                .and_then(|arm| region.arms.nth(arm))
                .filter(|arm| made::created_object(t, *arm))
                && state.made.get(k).copied().flatten().is_none()
            {
                // A carried subtree rebuilt in a new `.riv` artboard preserves
                // `showing` while clearing `made`: recreate its showing inline
                // created arm in the destination artboard.
                shown_now.push(arm);
                seated_tasks.push((
                    made::region_order(self.plan, component, regions, k),
                    StepTask::Show { owner, k, arm },
                ));
            }
            let shown = |arm: u32| region.arms.nth(arm).and_then(|id| arm_component(t, id).map(|c| (id, c)));
            let keyed = |i: &u32| match view.nested.get(*i as usize).map(|node| &node.step.key) {
                Some(Key::Arm(arm)) => Some(*arm),
                _ => None,
            };
            let away_in_dropped = made::inside_hidden(self.plan, component, &state.showing, id);
            let mut has_shown = false;
            for i in &old_children {
                let Some(arm) = keyed(i) else {
                    continue;
                };
                let Some((arm_id, child)) = shown(arm) else {
                    continue;
                };
                let step = Some(Step {
                    region: id,
                    key: Key::Arm(arm),
                });
                let is_arm_placed = made::placed(t, arm_id);
                if Some(arm) == now {
                    // A region that resets keeps only an arm that stayed.
                    if region.reset && changed {
                        ended.push((*i, !(is_arm_placed && away_in_dropped)));
                        continue;
                    }
                    has_shown = true;
                    let mode = if changed { Mode::Whole } else { follow_mode };
                    let child_task = Task::work(Some(Some(*i)), above, step, mode, Filled::Arm(arm_id), child, None);
                    if is_arm_placed {
                        if view.nested.get(*i as usize).is_some_and(|node| node.state.made_with.is_none() || node.state.fresh) {
                            shown_now.push(arm_id);
                        }
                        seated_tasks.push((made::region_order(self.plan, component, regions, k), StepTask::node(child_task)));
                    } else {
                        file_children.push(StepTask::node(child_task));
                    }
                } else if !region.reset {
                    let drop_placed = is_arm_placed && Some(arm) == was;
                    if drop_placed {
                        ended.push((*i, !away_in_dropped));
                    }
                    file_children.push(StepTask::node(Task {
                        old: Some(Some(*i)),
                        above,
                        step,
                        how: How::Carry { clear_handles: drop_placed },
                    }));
                } else {
                    ended.push((*i, !(is_arm_placed && away_in_dropped)));
                }
            }
            if let (false, Some(arm)) = (has_shown, now) {
                if let Some((arm_id, child)) = shown(arm) {
                    let step = Some(Step {
                        region: id,
                        key: Key::Arm(arm),
                    });
                    let child_task = Task::work(None, above, step, Mode::New, Filled::Arm(arm_id), child, None);
                    if made::placed(t, arm_id) {
                        shown_now.push(arm_id);
                        seated_tasks.push((made::region_order(self.plan, component, regions, k), StepTask::node(child_task)));
                    } else {
                        file_children.push(StepTask::node(child_task));
                    }
                }
            }
        }
        // On a shared command-built surface, seed an in-scene row's root
        // definition caches from the page's shared pool before any element or
        // motion definitions are looked up or created.
        if task.above.is_none()
            && let Some(page_defs) = shared_page_defs
        {
            page_defs.merge_into(&mut state, budget)?;
        }
        // What the instances that ended made, dropped from the place or engine
        // occurrence they leave behind.
        let owner_exit_defs = if is_placed {
            let ab_owner = out.artboard_owner(t, task.above.flatten());
            out.state(ab_owner).map_or(&[][..], |s| s.exit_defs.as_slice())
        } else {
            state.exit_defs.as_slice()
        };
        for (i, drop_elements) in ended {
            let mut writes = self.ended(view, kids, i, drop_elements, (&engine_path, engine_path_cost), owner_exit_defs, budget)?;
            structure.append(&mut writes);
        }
        // Push this instance into `out` before making its own content, so
        // `made::start` and every seated task can read its place and state.
        let make_own = state.fresh && state.made_with.is_none();
        let pushed = out.push(
            task.above.flatten(),
            task.step,
            component,
            my_slot,
            state,
            (path, path_cost),
            (engine_path, engine_path_cost),
            Some(marks),
            budget,
        )?;
        debug_assert_eq!(pushed, owner);
        // The content made with a fresh instance, the first time it is
        // worked out, before any arm's: a carried placed component (including
        // conditional-only components with `made_with == None`) always drops
        // its replaced destination placeholder first, then either relocates
        // its existing subtree by `Command::Move` (on a shared surface) or
        // rebuilds its elements in the destination artboard (on separate `.riv`
        // per-row artboards). On separate `.riv` artboards, a still-presented
        // vacated source site also drops its old elements before rebuilding.
        if let Some(vacated) = self
            .carried_placed
            .as_ref()
            .and_then(|c| c.vacated.as_ref())
            .filter(|v| v.from == view.instance && task.old == Some(Some(v.from_node)))
        {
            let (ep, ep_cost) = out.engine_path(owner);
            let mut drops = self.drop_replaced_placed_parts(
                vacated.component,
                &vacated.state,
                &vacated.nested,
                vacated.keep_root_elements,
                (ep, ep_cost),
                budget,
            )?;
            structure.append(&mut drops);
        }
        let mut relocate_task: Option<StepTask> = None;
        if let Some(carried) = self
            .carried_placed
            .as_ref()
            .filter(|c| c.into == view.instance && task.old == Some(Some(c.into_node)))
        {
            let (ep, ep_cost) = out.engine_path(owner);
            let mut drops = self.drop_replaced_placed_parts(
                carried.replaced_component,
                &carried.replaced_state,
                &carried.replaced_nested,
                carried.keep_replaced_root,
                (ep, ep_cost),
                budget,
            )?;
            structure.append(&mut drops);
            for (slot_comp, slot_state, slot_nested) in &carried.dropped_slots {
                let mut slot_drops = self.drop_replaced_placed_parts(
                    *slot_comp,
                    slot_state,
                    slot_nested,
                    false,
                    (ep, ep_cost),
                    budget,
                )?;
                structure.append(&mut slot_drops);
            }
            if carried.shared_surface {
                let node_idx = owner.ok_or_else(|| budget.fail_mismatch())?;
                let parent_node = task.above.flatten();
                let step_region = out.nested.get(node_idx as usize).ok_or_else(|| budget.fail_mismatch())?.step.region;
                let parent_component = out.component(parent_node).ok_or_else(|| budget.fail_mismatch())?;
                let parent_comp_row = t.components.get(parent_component.index()).ok_or_else(|| budget.fail_mismatch())?;
                let k_parent = usize::try_from(
                    step_region.0.checked_sub(parent_comp_row.regions.start).ok_or_else(|| budget.fail_mismatch())?,
                )
                .map_err(|_| budget.fail_mismatch())?;
                let parent_ref = made::object_ref(self.plan, out, owner, ObjectId(0), budget)?.ok_or_else(|| budget.fail_mismatch())?;
                let anchor_before = made::after_for_move(self.plan, out, parent_node, made::Seated::Region(k_parent), budget)?;
                let stable_anchor = made::after_for_create(self.plan, out, parent_node, made::Seated::Region(k_parent), budget)?;
                let batch_first_new_id = out.next_id;
                out.relocating_carried = Some(RelocatingCarried {
                    node: node_idx,
                    parent: parent_node,
                    region: step_region,
                    stable_anchor,
                });
                out.carried_node = Some(node_idx);
                relocate_task = Some(StepTask::RelocateCarried {
                    node: node_idx,
                    parent_ref,
                    anchor_before,
                    batch_first_new_id,
                    from_arm: carried.from_arm,
                    from_asleep: carried.from_asleep,
                    row_asleep,
                });
            } else if out.state(owner).is_some_and(|s| s.made_with.is_none()) {
                let mut writes = made::start(self.plan, out, owner, budget)?;
                structure.append(&mut writes);
            }
        } else if make_own {
            let mut writes = made::start(self.plan, out, owner, budget)?;
            structure.append(&mut writes);
        }
        out.writes.append(&mut structure);
        if out.writes.len() > MAX_SCENE_WRITES as usize {
            return Err(budget.fail_view(TripKind::ViewLimit));
        }
        // Seated tasks in seat order, then carried relocation (if any), then
        // this instance's bindings/inputs/fires, then file-route children.
        let seated_count = u32::try_from(seated_tasks.len()).unwrap_or(u32::MAX);
        let seated_log = u32::BITS.saturating_sub(seated_count.leading_zeros()).saturating_add(1);
        budget.spend_view(seated_count.saturating_mul(seated_log))?;
        primer_plan::compact_sort::sort_by_key(&mut seated_tasks, |(order, _)| *order);
        let mut next = Vec::with_capacity(
            seated_tasks
                .len()
                .saturating_add(file_children.len())
                .saturating_add(usize::from(relocate_task.is_some()))
                .saturating_add(1),
        );
        next.extend(seated_tasks.into_iter().map(|(_, task)| task));
        if let Some(relocate_task) = relocate_task {
            next.push(relocate_task);
        }
        next.push(StepTask::Finish {
            owner,
            old: task.old,
            everything,
            shown_now,
        });
        next.extend(file_children);
        Ok(next)
    }

    /// Finish one instance after its seated regions have run: its bindings,
    /// inputs and fired triggers.
    #[allow(clippy::too_many_arguments)]
    fn finish_node(
        &self,
        view: &InstanceView,
        owner: Option<u32>,
        old: Option<Option<u32>>,
        everything: bool,
        shown_now: &[ArmId],
        stored: Option<&Stored>,
        row_asleep: bool,
        out: &mut Tree,
        budget: &mut Budget,
    ) -> RunResult<()> {
        let t = self.plan.tables();
        let component = out.component(owner).ok_or_else(|| budget.fail_mismatch())?;
        let (Some(comp_row), Some(bindings), Some(inputs)) = (
            t.components.get(component.index()),
            t.bindings_of(component),
            t.inputs_of(component),
        ) else {
            return Err(budget.fail_mismatch());
        };
        let placing_arms = out.placed_arm_chain(self.plan, owner, budget)?;
        let outer_site_arms: &[ArmId] = if self.plan.single_use_wrapper(component).is_some() {
            placing_arms.as_slice()
        } else {
            &[]
        };
        let carried_for_view = self.carried_placed.as_ref().filter(|c| c.into == view.instance);
        let carried_from_arm = if let Some(carried) = carried_for_view.filter(|c| c.shared_surface)
            && let Some(carried_idx) = out.carried_node
            && out.in_wrapper_subtree(self.plan, owner, carried_idx, budget)?
        {
            Some(carried.from_arm)
        } else {
            None
        };
        let carry_take_off = match (carried_for_view, old) {
            (Some(carried), Some(Some(old_node))) => carried
                .take_off
                .binary_search_by_key(&old_node, |entry| entry.old_node)
                .ok()
                .and_then(|pos| carried.take_off.get(pos)),
            _ => None,
        };
        let stored_here = match (stored, old) {
            (Some(stored), Some(node)) => stored.on(node),
            _ => None,
        };
        let mut sets = Vec::new();
        let mut carry_tracks: Vec<CarryTrack> = Vec::new();
        let mut silenced_transitions: Vec<SilencedTransition> = Vec::new();
        let mut cancel_targets: Vec<(u64, u16, CarryValue)> = Vec::new();
        // If this carried node had an earlier carry easing motion still on the
        // same shared surface, end it before applying new writes or starting a
        // replacement carry easing motion.
        if let Some(take_off) = carry_take_off
            && let Some(prev) = &take_off.prev_easing
            && prev.motion != 0
            && carried_for_view.is_some_and(|c| c.shared_surface)
        {
            let (engine_path, engine_path_cost) = out.engine_path(owner);
            budget.spend_view(engine_path_cost.saturating_add(1))?;
            sets.push(Write::End {
                at: engine_path.to_vec(),
                motion: prev.motion,
            });
        }
        let ease_carried = carry_take_off.is_some() && !self.environment.reduce_motion && !row_asleep;
        for (offset, binding) in (0u32..).zip(bindings) {
            let id = primer_plan::BindingId(comp_row.bindings.start.saturating_add(offset));
            let fail_body = Body::Binding(id);
            if binding.when == When::EveryFrame {
                continue;
            }
            let state = out.state(owner).ok_or_else(|| budget.fail_mismatch())?;
            // A binding with a target in content made this step writes it
            // there whatever it last wrote elsewhere.
            let targets = t.binding_targets_of(id);
            let site_targets = t.site_targets_of(id);
            let target_count = targets.len().saturating_add(site_targets.len());
            budget.spend_view(u32::try_from(target_count).unwrap_or(u32::MAX))?;
            // Beneath an arm that is not showing (or a site-only binding whose
            // placed arms are none of them showing): skipped, and what was last
            // written forgotten, so it is written again when the arm shows.
            let site_only_hidden = !self.plan.binding_made(id)
                && targets.is_empty()
                && !site_targets.is_empty()
                && site_targets.iter().all(|target| !arm_showing(t, &state.showing, component, target.arm));
            if hidden(&state.showing, self.plan.binding_under(id)) || site_only_hidden {
                let state_mut = out.state_mut(owner).ok_or_else(|| budget.fail_mismatch())?;
                *state_mut.written.get_mut(offset as usize).ok_or_else(|| budget.fail_mismatch())? = None;
                continue;
            }
            let mut child_arm_remade = false;
            if (!out.shown_top_arms.is_empty() || out.carried_node.is_some()) && !site_targets.is_empty() {
                'site_remade: for target in site_targets {
                    budget.spend_view(1)?;
                    let arm_row = t.arms.get(target.arm.index()).ok_or_else(|| budget.fail_mismatch())?;
                    let region_row = t.regions.get(arm_row.region.index()).ok_or_else(|| budget.fail_mismatch())?;
                    if region_row.kind == RegionKind::For {
                        if let Some(carried_idx) = out.carried_node
                            && let Some(nested) = out.nested.get(carried_idx as usize)
                            && nested.parent == owner
                            && nested.step.region == arm_row.region
                        {
                            child_arm_remade = true;
                            break 'site_remade;
                        }
                        budget.spend_view(u32::try_from(out.shown_top_arms.len()).unwrap_or(u32::MAX))?;
                        for &(leaf_child, child_arm) in &out.shown_top_arms {
                            let mut cur = leaf_child;
                            let mut matched_row = false;
                            for _ in 0..=(out.max_view_depth as usize) {
                                budget.spend_view(1)?;
                                let Some(nested) = out.nested.get(cur as usize) else {
                                    break;
                                };
                                if nested.parent == owner && nested.step.region == arm_row.region {
                                    matched_row = true;
                                    break;
                                }
                                let Some(parent) = nested.parent else {
                                    break;
                                };
                                let Some(parent_comp) = out.component(Some(parent)) else {
                                    break;
                                };
                                if self.plan.single_use_wrapper(parent_comp).is_none() {
                                    break;
                                }
                                cur = parent;
                            }
                            if !matched_row {
                                continue;
                            }
                            let Some(child_comp) = out.component(Some(leaf_child)) else {
                                continue;
                            };
                            let Some(&root_el) = self.plan.instance_roots(child_comp).get(target.root as usize) else {
                                continue;
                            };
                            if self.plan.element_place(root_el).is_some_and(|(a, _)| a == child_arm) {
                                child_arm_remade = true;
                                break 'site_remade;
                            }
                        }
                        continue;
                    }
                    let arm_pos = target.arm.0.checked_sub(region_row.arms.start).ok_or_else(|| budget.fail_mismatch())?;
                    let Some(child) = out.child_for(owner, arm_row.region, arm_pos, budget)? else {
                        continue;
                    };
                    if let Some(carried_idx) = out.carried_node
                        && out.wrapper_chain_contains(self.plan, child, carried_idx, budget)?
                    {
                        child_arm_remade = true;
                        break;
                    }
                    let Some(leaf) = out.resolve_wrapped_child(self.plan, child, budget)? else {
                        continue;
                    };
                    let Some(child_comp) = out.component(Some(leaf)) else {
                        continue;
                    };
                    let Some(&root_el) = self.plan.instance_roots(child_comp).get(target.root as usize) else {
                        continue;
                    };
                    if let Some((child_arm, _)) = self.plan.element_place(root_el) {
                        budget.spend_view(u32::try_from(out.shown_top_arms.len()).unwrap_or(u32::MAX))?;
                        if out.shown_top_arms.contains(&(leaf, child_arm)) {
                            child_arm_remade = true;
                            break;
                        }
                    }
                }
            }
            let marks = out.marks(owner).ok_or_else(|| budget.fail_mismatch())?;
            let mut restored_from_site = false;
            if let Some(from_arm) = carried_from_arm {
                if !targets.is_empty() && !placing_arms.contains(&from_arm) {
                    let step_cost = self.plan.site_override_steps().max(1);
                    for target in targets {
                        if let Some(r) = self.plan.instance_root_index(target.element) {
                            budget.spend_view(step_cost)?;
                            if self.plan.site_overrides(from_arm, r, target.position, target.property)
                                && !any_site_overrides(self.plan, &placing_arms, r, target.position, target.property, budget)?
                            {
                                restored_from_site = true;
                                break;
                            }
                        }
                    }
                }
                if !restored_from_site && !site_targets.is_empty() && !outer_site_arms.contains(&from_arm) {
                    let step_cost = self.plan.site_override_steps().max(1);
                    for target in site_targets {
                        budget.spend_view(step_cost)?;
                        if self.plan.site_overrides(from_arm, target.root, target.position, target.property)
                            && !any_site_overrides(self.plan, outer_site_arms, target.root, target.position, target.property, budget)?
                        {
                            restored_from_site = true;
                            break;
                        }
                    }
                }
            }
            let mid_flight_recarry = carry_take_off
                .and_then(|take_off| take_off.prev_easing.as_ref())
                .is_some_and(|prev| {
                    let elapsed = prev.effective_elapsed_ms(self.root.now);
                    elapsed < i64::from(prev.timing.duration_ms) && prev.tracks.iter().any(|track| track.binding == offset)
                });
            let remade = child_arm_remade
                || restored_from_site
                || mid_flight_recarry
                || (!shown_now.is_empty()
                    && (targets
                        .iter()
                        .any(|target| self.plan.element_place(target.element).is_some_and(|(arm, _)| shown_now.contains(&arm)))
                        || site_targets.iter().any(|target| shown_now.contains(&target.arm))));
            let last = state.written.get(offset as usize).ok_or_else(|| budget.fail_mismatch())?.as_ref().filter(|_| !remade);
            let changed = everything || last.is_none() || marks.touched(self.plan.binding_reads(id), budget, Body::Binding(id))?;
            if !changed {
                continue;
            }
            let out_value = {
                let reads = Reads {
                    own: &state.slots,
                    props: &state.props,
                    // The session's environment, and the place of the
                    // presented instance this one is under (its own, for the
                    // presented instance).
                    environment: Some((&self.environment, &view.place)),
                    settled_presentations: self.root.record.settled_presentations(),
                    ..Reads::NOTHING
                };
                evaluate_body(t, binding.value, &reads, fail_body, budget)?
            };
            if let Some(last) = last {
                compare_charged(last, &out_value.value, budget, Body::Binding(id))?;
                if *last == out_value.value {
                    continue;
                }
            }
            // Kept in the view and written: two copies.
            budget.spend_body_at(out_value.measure.size, end_of(binding.value.len), fail_body)?;
            let (path, path_cost) = out.path(owner);
            let (engine_path, engine_path_cost) = out.engine_path(owner);
            let is_made = self.plan.binding_made(id) || !site_targets.is_empty();
            let write_path_cost = if is_made { engine_path_cost } else { path_cost };
            budget.spend_view(write_path_cost.saturating_add(1))?;
            // The file's objects through the scene's addresses, and made
            // objects by their ids: a binding of a made object or of use-site
            // targets writes its targets alone.
            let is_host_state = t.string(binding.key).is_some_and(primer_plan::property::words::is_host_state_key);
            if !is_made && !is_host_state {
                sets.push(Write::Set {
                    at: path.to_vec(),
                    object: binding.object,
                    key: binding.key,
                    value: out_value.value.clone(),
                });
            }
            let new_made = made_sets(self.plan, state, &placing_arms, (engine_path, engine_path_cost), targets, &out_value.value, budget)?;
            let new_site = if !site_targets.is_empty() {
                site_sets(
                    self.plan,
                    out,
                    owner,
                    outer_site_arms,
                    (engine_path, engine_path_cost),
                    site_targets,
                    &out_value.value,
                    budget,
                )?
            } else {
                Vec::new()
            };
            let take_off_value = carry_take_off
                .and_then(|take_off| take_off.written.get(offset as usize))
                .and_then(Option::as_ref);
            if ease_carried && let Some(old_val) = take_off_value {
                let prev_easing = carry_take_off.and_then(|take_off| take_off.prev_easing.as_deref());
                let had_made = !new_made.is_empty();
                let old_made = if had_made {
                    made_sets(self.plan, state, &placing_arms, (engine_path, engine_path_cost), targets, old_val, budget)?
                } else {
                    Vec::new()
                };
                collect_carry_easing_sets(
                    offset,
                    &old_made,
                    new_made,
                    prev_easing,
                    self.root.now,
                    out.initial_next_id,
                    &mut sets,
                    &mut carry_tracks,
                    budget,
                )?;
                if had_made {
                    collect_silenced_transitions_for_made(
                        self.plan,
                        state,
                        &placing_arms,
                        carried_from_arm,
                        targets,
                        offset,
                        &carry_tracks,
                        out.initial_next_id,
                        &mut silenced_transitions,
                        &mut cancel_targets,
                        budget,
                    )?;
                }
                if !new_site.is_empty() {
                    let old_site = site_sets(
                        self.plan,
                        out,
                        owner,
                        outer_site_arms,
                        (engine_path, engine_path_cost),
                        site_targets,
                        old_val,
                        budget,
                    )?;
                    collect_carry_easing_sets(
                        offset,
                        &old_site,
                        new_site,
                        prev_easing,
                        self.root.now,
                        out.initial_next_id,
                        &mut sets,
                        &mut carry_tracks,
                        budget,
                    )?;
                    collect_silenced_transitions_for_site(
                        self.plan,
                        out,
                        owner,
                        site_targets,
                        carried_from_arm,
                        offset,
                        &carry_tracks,
                        out.initial_next_id,
                        &mut silenced_transitions,
                        &mut cancel_targets,
                        budget,
                    )?;
                }
            } else {
                sets.extend(new_made);
                sets.extend(new_site);
            }
            if let Some(slot) = out.state_mut(owner).and_then(|state| state.written.get_mut(offset as usize)) {
                *slot = Some(out_value.value);
            }
        }
        // Restore any `PropertyTransition` records silenced by a previous carry
        // that are not kept silenced by this carry (for example when a carry
        // snaps under Reduce Motion, lands asleep, or no longer eases that
        // property), respecting destination `site_constants` so an explicit
        // `propertyKey = 0` disable at the destination use site is never
        // overwritten.
        if let Some(take_off) = carry_take_off
            && let Some(prev) = &take_off.prev_easing
            && !prev.silenced_transitions.is_empty()
            && carried_for_view.is_some_and(|c| c.shared_surface)
        {
            let (engine_path, engine_path_cost) = {
                let (p, c) = out.engine_path(owner);
                (p.to_vec(), c)
            };
            let mut restore_writes: Vec<Write> = Vec::new();
            for &prev_st in &prev.silenced_transitions {
                budget.spend_view(u32::try_from(silenced_transitions.len()).unwrap_or(u32::MAX).saturating_add(1))?;
                if silenced_transitions.iter().any(|st| st.id == prev_st.id) {
                    continue;
                }
                if let Some(dest_key) = restored_transition_property_key(self.plan, out, owner, &placing_arms, prev_st, budget)? {
                    budget.spend_view(engine_path_cost.saturating_add(1))?;
                    restore_writes.push(Write::SetId {
                        at: engine_path.clone(),
                        id: prev_st.id,
                        property: made::PROPERTY_TRANSITION_PROPERTY_KEY,
                        value: CommandValue::Unsigned(dest_key),
                    });
                }
            }
            if !restore_writes.is_empty() {
                restore_writes.append(&mut sets);
                sets = restore_writes;
            }
        }
        if !carry_tracks.is_empty() {
            let carry_timing = carried_for_view.map_or_else(|| PresentationTiming::default_timing().enter, |c| c.timing);
            out.pending_carry_easings
                .push((owner, carry_timing, carry_tracks, silenced_transitions, cancel_targets));
        } else if carry_take_off.is_none()
            && let Some(active) = out.state(owner).and_then(|s| s.carry_easing.as_ref())
        {
            // Non-carry step on a node with an active carry easing: if Reduce
            // Motion turned on or any binding write targets an eased property,
            // end the carry motion, restore any silenced `PropertyTransition`s
            // (so the new write transitions normally), and snap untouched
            // tracks to their end.
            let tracks_len = u32::try_from(active.tracks.len()).unwrap_or(u32::MAX);
            let sets_len = u32::try_from(sets.len()).unwrap_or(u32::MAX);
            budget.spend_view(tracks_len.saturating_mul(sets_len.saturating_add(1)).saturating_add(1))?;
            let touches_eased = self.environment.reduce_motion
                || sets.iter().any(|w| {
                    matches!(
                        w,
                        Write::SetId { id, property, .. }
                            if active.tracks.iter().any(|track| track.target == *id && track.property == *property)
                    )
                });
            let finished_with_silenced = !touches_eased
                && active.paused_at.is_none()
                && !active.silenced_transitions.is_empty()
                && active.effective_elapsed_ms(self.root.now) >= i64::from(active.timing.duration_ms);
            if touches_eased
                && let Some(ended) = out.state_mut(owner).and_then(|s| s.carry_easing.take())
            {
                let (engine_path, engine_path_cost) = {
                    let (p, c) = out.engine_path(owner);
                    (p.to_vec(), c)
                };
                // Prepend `End` and transition restores BEFORE `sets` so even
                // when `ended.motion == 0` (no rank-6 `Write::End`), restoring
                // `PropertyTransition.propertyKey` enters `Operation::Commands`
                // before `sets`'s `Operation::SetCreated`.
                let mut prefix: Vec<Write> = Vec::new();
                if ended.motion != 0 {
                    budget.spend_view(engine_path_cost.saturating_add(1))?;
                    prefix.push(Write::End {
                        at: engine_path.clone(),
                        motion: ended.motion,
                    });
                }
                for st in ended.silenced_transitions {
                    if let Some(dest_key) = restored_transition_property_key(self.plan, out, owner, &placing_arms, st, budget)? {
                        budget.spend_view(engine_path_cost.saturating_add(1))?;
                        prefix.push(Write::SetId {
                            at: engine_path.clone(),
                            id: st.id,
                            property: made::PROPERTY_TRANSITION_PROPERTY_KEY,
                            value: CommandValue::Unsigned(dest_key),
                        });
                    }
                }
                if !prefix.is_empty() {
                    prefix.append(&mut sets);
                    sets = prefix;
                }
                if ended.motion != 0 {
                    for track in ended.tracks {
                        let overwritten = sets.iter().any(|w| {
                            matches!(w, Write::SetId { id, property, .. } if *id == track.target && *property == track.property)
                        });
                        if !overwritten {
                            budget.spend_view(engine_path_cost.saturating_add(1))?;
                            sets.push(Write::SetId {
                                at: engine_path.clone(),
                                id: track.target,
                                property: track.property,
                                value: track.end.to_command_value(),
                            });
                        }
                    }
                }
            } else if finished_with_silenced {
                let silenced = if out.state(owner).and_then(|s| s.carry_easing.as_ref()).is_some_and(|ce| ce.motion == 0) {
                    out.state_mut(owner)
                        .and_then(|s| s.carry_easing.take())
                        .map(|ce| ce.silenced_transitions)
                        .unwrap_or_default()
                } else {
                    out.state_mut(owner)
                        .and_then(|s| s.carry_easing.as_deref_mut())
                        .map(|ce| core::mem::take(&mut ce.silenced_transitions))
                        .unwrap_or_default()
                };
                if !silenced.is_empty() {
                    let (engine_path, engine_path_cost) = {
                        let (p, c) = out.engine_path(owner);
                        (p.to_vec(), c)
                    };
                    let mut prefix: Vec<Write> = Vec::new();
                    for st in silenced {
                        if let Some(dest_key) = restored_transition_property_key(self.plan, out, owner, &placing_arms, st, budget)? {
                            budget.spend_view(engine_path_cost.saturating_add(1))?;
                            prefix.push(Write::SetId {
                                at: engine_path.clone(),
                                id: st.id,
                                property: made::PROPERTY_TRANSITION_PROPERTY_KEY,
                                value: CommandValue::Unsigned(dest_key),
                            });
                        }
                    }
                    if !prefix.is_empty() {
                        prefix.append(&mut sets);
                        sets = prefix;
                    }
                }
            }
        }
        {
            let (state, marks, (path, path_cost)) = match owner {
                None => (
                    out.root.as_mut().ok_or_else(|| budget.fail_mismatch())?,
                    out.root_marks.as_ref().ok_or_else(|| budget.fail_mismatch())?,
                    (&[] as &[Step], 0u32),
                ),
                Some(i) => {
                    let idx = i as usize;
                    let state = out.nested.get_mut(idx).map(|node| &mut node.state).ok_or_else(|| budget.fail_mismatch())?;
                    let marks = out.marks.get(idx).ok_or_else(|| budget.fail_mismatch())?;
                    let (path, path_cost) = out.paths.get(idx).map_or((&[] as &[Step], 0u32), |(p, c)| (p.as_slice(), *c));
                    (state, marks, (path, path_cost))
                }
            };
            let mut changed_motion_inputs: Vec<u32> = Vec::new();
            for (offset, input) in (0u32..).zip(inputs) {
                let id = InputId(comp_row.inputs.start.saturating_add(offset));
                let fail_body = Body::Input(id);
                if hidden(&state.showing, self.plan.input_under(id)) {
                    *state.inputs.get_mut(offset as usize).ok_or_else(|| budget.fail_mismatch())? = None;
                    continue;
                }
                let last = state.inputs.get(offset as usize).ok_or_else(|| budget.fail_mismatch())?;
                let changed = everything || last.is_none() || marks.touched(self.plan.input_reads(id), budget, Body::Input(id))?;
                if !changed {
                    continue;
                }
                let out_value = {
                    let reads = Reads {
                        own: &state.slots,
                        props: &state.props,
                        environment: Some((&self.environment, &view.place)),
                        settled_presentations: self.root.record.settled_presentations(),
                        ..Reads::NOTHING
                    };
                    evaluate_body_and_spend(t, input.value, &reads, fail_body, budget)?
                };
                if !t.fits_with(&out_value.value, input.ty, budget.max_value_size()) {
                    return Err(budget.fail_body(fail_body, end_of(input.value.len), TripKind::DoesNotFit));
                }
                if let Some(last) = last {
                    compare_charged(last, &out_value.value, budget, Body::Input(id))?;
                    if *last == out_value.value {
                        continue;
                    }
                }
                budget.spend_body_at(out_value.measure.size, end_of(input.value.len), fail_body)?;
                if self.plan.motion_input(id).is_some() {
                    changed_motion_inputs.push(offset);
                } else {
                    budget.spend_view(path_cost.saturating_add(1))?;
                    sets.push(Write::Input {
                        at: path.to_vec(),
                        object: input.object,
                        input: input.input,
                        value: out_value.value.clone(),
                    });
                }
                if let Some(slot) = state.inputs.get_mut(offset as usize) {
                    *slot = Some(out_value.value);
                }
            }
            for offset in changed_motion_inputs {
                out.changed_inputs.insert((owner, offset));
            }
        }
        // The triggers a `scene` fired on this instance: resolved through
        // `made::object_ref` onto the owning artboard's engine path, so a
        // placed instance firing on a made object or on `ObjectId(0)` reaches
        // its target.
        if let Some(stored) = stored_here {
            let (engine_path, engine_path_cost) = out.engine_path(owner);
            let mut command_fires: Vec<(primer_plan::MotionId, u32)> = Vec::new();
            for (object, trigger) in &stored.fires {
                if let Some((motion_id, part_pos)) = self.plan.motion_trigger(component, *object, *trigger) {
                    command_fires.push((motion_id, part_pos));
                    continue;
                }
                let Some(resolved) = made::object_ref(self.plan, out, owner, *object, budget)? else {
                    continue;
                };
                budget.spend_view(engine_path_cost.saturating_add(1))?;
                match resolved {
                    ObjectRef::File(resolved_object) => {
                        sets.push(Write::Fire {
                            at: engine_path.to_vec(),
                            object: resolved_object,
                            trigger: *trigger,
                        });
                    }
                    ObjectRef::Id(id) => {
                        sets.push(Write::FireId {
                            at: engine_path.to_vec(),
                            id,
                            trigger: *trigger,
                        });
                    }
                }
            }
            for (motion_id, part_pos) in command_fires {
                out.pending_motion_fires.push((owner, motion_id, part_pos));
            }
        }
        out.writes.append(&mut sets);
        if out.writes.len() > MAX_SCENE_WRITES as usize {
            return Err(budget.fail_view(TripKind::ViewLimit));
        }
        Ok(())
    }

    /// The drops for the instance at `nested[node]`, under an instance whose
    /// artboard path is `path`, when it ends while its place or engine
    /// occurrence lives on (a reset arm's), and for each instance under it
    /// whose place or occurrence lives on with it ([`outlives`]): what each
    /// made, from the artboard it leaves behind ([`made::ended`]). A placed
    /// instance keeps its parent's artboard path, and a placed child inside a
    /// made object of its parent is skipped because dropping that object drops
    /// it too.
    fn ended(
        &self,
        view: &InstanceView,
        kids: &[Vec<u32>],
        node: u32,
        drop_elements: bool,
        (path, path_cost): (&[Step], u32),
        exit_defs: &[(ExitAnimationId, u64)],
        budget: &mut Budget,
    ) -> RunResult<Vec<Write>> {
        let t = self.plan.tables();
        let mut writes = Vec::new();
        let mut stack: Vec<(u32, Vec<Step>, u32, bool, &[(ExitAnimationId, u64)])> = vec![(node, path.to_vec(), path_cost, drop_elements, exit_defs)];
        while let Some((i, mut at, mut cost, drops_own, mut defs)) = stack.pop() {
            let one = view.nested.get(i as usize).ok_or_else(|| budget.fail_mismatch())?;
            if !outlives(t, &one.step) {
                continue;
            }
            let (component, filled, ..) = resolve_nested(t, self.plan.limits().max_view_depth, &view.nested, i).ok_or_else(|| budget.fail_mismatch())?;
            let is_placed_node = matches!(filled, Filled::Arm(arm_id) if made::placed(t, arm_id))
                || matches!(filled, Filled::Slot { .. });
            if !is_placed_node {
                let step_cost = key_size(&one.step.key, budget.max_value_size()).saturating_add(1);
                cost = cost.saturating_add(step_cost);
                budget.spend_view(step_cost)?;
                at.push(one.step.clone());
                defs = one.state.exit_defs.as_slice();
            }
            // What `ended` walks: the instance's content, its regions, its follow motions, and its live motions.
            let walked = self
                .plan
                .instance_content(component)
                .len()
                .saturating_add(one.state.made.len())
                .saturating_add(one.state.follow_motions.len())
                .saturating_add(one.state.live_motions.len());
            budget.spend_view(u32::try_from(walked).unwrap_or(u32::MAX))?;
            let drops = if drops_own {
                made::ended(self.plan, component, &one.state, &at, defs, budget)?
            } else {
                let mut ended = made::end_follows(&one.state, &at);
                ended.extend(made::end_motions(&one.state, &at));
                ended
            };
            budget.spend_view(u32::try_from(drops.len()).unwrap_or(u32::MAX).saturating_mul(cost.saturating_add(1)))?;
            writes.extend(drops);
            let under = kids.get((i as usize).saturating_add(1)).map_or(&[] as &[u32], Vec::as_slice);
            budget.spend_view(u32::try_from(under.len()).unwrap_or(u32::MAX).saturating_mul(cost.saturating_add(1)))?;
            for &child in under.iter().rev() {
                let child_in_dropped = if let Some(child_node) = view.nested.get(child as usize)
                    && let Some(child_region) = t.regions.get(child_node.step.region.index())
                    && self.plan.made_object(component, child_region.object).is_some()
                {
                    let child_arm = match child_node.step.key {
                        Key::Arm(child_arm) => child_arm,
                        Key::Row(_) => 0,
                    };
                    child_region.kind == RegionKind::Children
                        || t.arm_at(child_node.step.region, child_arm).is_some_and(|id| made::placed(t, id))
                } else {
                    false
                };
                stack.push((child, at.clone(), cost, drops_own && !child_in_dropped, defs));
            }
        }
        Ok(writes)
    }

    /// Collect all surviving carried surface motion IDs (`follow_motions` and
    /// `live_motions` with `id < batch_first_new_id`) belonging to `root_node`
    /// and its placed descendants in `tree`.
    fn collect_carried_motions_in_tree(
        &self,
        tree: &Tree,
        root_node: u32,
        batch_first_new_id: u64,
        budget: &mut Budget,
    ) -> RunResult<Vec<u64>> {
        let t = self.plan.tables();
        let owner_state = tree.state(Some(root_node)).ok_or_else(|| budget.fail_mismatch())?;
        let owner_len = owner_state
            .follow_motions
            .len()
            .saturating_add(owner_state.live_motions.len())
            .saturating_add(usize::from(owner_state.carry_easing.is_some()));
        budget.spend_view(u32::try_from(owner_len).unwrap_or(u32::MAX).saturating_add(1))?;
        let mut motions: Vec<u64> = owner_state
            .follow_motions
            .iter()
            .flatten()
            .map(|(id, _)| *id)
            .chain(owner_state.live_motions.iter().flatten().map(|lm| lm.motion))
            .chain(owner_state.carry_easing.iter().filter(|ce| ce.motion != 0).map(|ce| ce.motion))
            .filter(|&id| id < batch_first_new_id)
            .collect();
        let mut stack: Vec<u32> = Vec::new();
        if let Some(children) = tree.kids.get((root_node as usize).saturating_add(1)) {
            budget.spend_view(u32::try_from(children.len()).unwrap_or(u32::MAX))?;
            stack.extend(children.iter().copied());
        }
        while let Some(i) = stack.pop() {
            let Some(node) = tree.nested.get(i as usize) else {
                continue;
            };
            if !made::step_placed_in_surface(t, &node.step) {
                continue;
            }
            let len = node
                .state
                .follow_motions
                .len()
                .saturating_add(node.state.live_motions.len())
                .saturating_add(usize::from(node.state.carry_easing.is_some()));
            budget.spend_view(u32::try_from(len).unwrap_or(u32::MAX).saturating_add(1))?;
            for (id, _) in node.state.follow_motions.iter().flatten() {
                if *id < batch_first_new_id {
                    motions.push(*id);
                }
            }
            for lm in node.state.live_motions.iter().flatten() {
                if lm.motion < batch_first_new_id {
                    motions.push(lm.motion);
                }
            }
            if let Some(ce) = &node.state.carry_easing
                && ce.motion != 0
                && ce.motion < batch_first_new_id
            {
                motions.push(ce.motion);
            }
            if let Some(children) = tree.kids.get((i as usize).saturating_add(1)) {
                budget.spend_view(u32::try_from(children.len()).unwrap_or(u32::MAX))?;
                stack.extend(children.iter().copied());
            }
        }
        Ok(motions)
    }

    /// Drops for a placed component subtree replaced (or vacated on a separate
    /// `.riv` artboard) by `EventKind::Carried`: immediate drops (`exit: None`)
    /// for its roots (unless `keep_root_elements` retains the `.riv` `LiveMove`
    /// flight root while dropping inline arms inside it) and any non-dropped
    /// placed children under it, plus ending all active `follow_motions` and
    /// `live_motions`.
    #[allow(clippy::too_many_arguments)]
    fn drop_replaced_placed_parts(
        &self,
        root_component: ComponentId,
        root_state: &ComponentView,
        nested: &[DetachedNode],
        keep_root_elements: bool,
        (path, path_cost): (&[Step], u32),
        budget: &mut Budget,
    ) -> RunResult<Vec<Write>> {
        let t = self.plan.tables();
        budget.spend_view(u32::try_from(nested.len()).unwrap_or(u32::MAX).saturating_add(1))?;
        let mut kids: Vec<Vec<u32>> = vec![Vec::new(); nested.len().saturating_add(1)];
        for (i, node) in nested.iter().enumerate() {
            let slot = node.parent.map_or(0, |p| (p as usize).saturating_add(1));
            if let Some(list) = kids.get_mut(slot) {
                list.push(u32::try_from(i).unwrap_or(u32::MAX));
            }
        }
        let mut writes = Vec::new();
        let mut stack: Vec<(Option<u32>, Option<ComponentId>, bool, Vec<Step>, u32)> =
            vec![(None, Some(root_component), true, path.to_vec(), path_cost)];
        while let Some((node, component, drop_elements, at, cost)) = stack.pop() {
            let state = match node {
                None => root_state,
                Some(i) => match nested.get(i as usize) {
                    Some(detached) => &detached.state,
                    None => return Err(budget.fail_mismatch()),
                },
            };
            let keep_this_root = node.is_none() && keep_root_elements;
            let content_len = component.map_or(0, |comp| self.plan.instance_content(comp).len());
            let walked = content_len
                .saturating_add(state.made.len())
                .saturating_add(state.follow_motions.len())
                .saturating_add(state.live_motions.len());
            budget.spend_view(u32::try_from(walked).unwrap_or(u32::MAX).saturating_add(1))?;
            let drops = match (drop_elements, component) {
                (true, Some(comp)) if keep_this_root => made::ended_keeping_instance_roots(self.plan, comp, state, &at, budget)?,
                (true, Some(comp)) => made::ended(self.plan, comp, state, &at, &[], budget)?,
                _ => {
                    let mut ended = made::end_follows(state, &at);
                    ended.extend(made::end_motions(state, &at));
                    ended
                }
            };
            budget.spend_view(u32::try_from(drops.len())
                        .unwrap_or(u32::MAX)
                        .saturating_mul(cost.saturating_add(1)))?;
            writes.extend(drops);
            let slot = node.map_or(0, |i| (i as usize).saturating_add(1));
            let under = kids.get(slot).map_or(&[] as &[u32], Vec::as_slice);
            budget.spend_view(u32::try_from(under.len()).unwrap_or(u32::MAX).saturating_mul(cost.saturating_add(1)))?;
            for &child in under.iter().rev() {
                let Some(child_node) = nested.get(child as usize) else { continue };
                let step = &child_node.step;
                if !outlives(t, step) {
                    continue;
                }
                let Some(region) = t.regions.get(step.region.index()) else { continue };
                let child_comp = child_node.component;
                let child_placed = if region.kind == RegionKind::Children {
                    true
                } else {
                    let child_arm = match step.key {
                        Key::Arm(child_arm) => child_arm,
                        Key::Row(_) => 0,
                    };
                    let Some(arm_id) = t.arm_at(step.region, child_arm) else { continue };
                    made::placed(t, arm_id)
                };
                let child_in_dropped = drop_elements
                    && child_placed
                    && component.is_some_and(|comp| {
                        self.plan.made_object(comp, region.object).is_some_and(|(holder_el, _)| {
                            match self.plan.element_place(holder_el) {
                                None => !keep_this_root && state.made_with.is_some(),
                                Some(_) => true,
                            }
                        })
                    });
                let mut child_at = at.clone();
                let mut child_cost = cost;
                if !child_placed {
                    let step_cost = key_size(&step.key, budget.max_value_size()).saturating_add(1);
                    child_cost = child_cost.saturating_add(step_cost);
                    budget.spend_view(step_cost)?;
                    child_at.push(step.clone());
                }
                stack.push((Some(child), child_comp, drop_elements && !child_in_dropped, child_at, child_cost));
            }
        }
        Ok(writes)
    }

    /// A `for`'s rows once its list is worked out again: each item of the
    /// `for`'s item type and its key (exact, distinct, at most `MAX_ROWS`
    /// items), the removes, mounts and
    /// moves that take the old rows to the new (the module note), and the
    /// new rows in order, each with its item, index, key and its old
    /// instance if it had one.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn for_keys_sorted(
        &self,
        region: &primer_plan::RegionRow,
        id: RegionId,
        mut list: Value,
        budget: &mut Budget,
    ) -> RunResult<(Vec<Value>, Vec<Value>, Vec<u32>, u32, u32)> {
        let t = self.plan.tables();
        let subject_body = Body::Subject(id);
        let key_body = Body::Key(id);
        let end = end_of(region.subject.map_or(0, |code| code.len));
        let Value::List(items) = &mut list else {
            return Err(budget.fail_body(
                subject_body,
                end,
                TripKind::WrongKind {
                    expected: "list",
                    found: list.kind(),
                },
            ));
        };
        let limits = self.plan.limits();
        if items.len() > limits.max_rows as usize {
            return Err(budget.fail_body(subject_body, end, TripKind::ViewLimit));
        }
        let items = core::mem::take(items);
        let key_code = region.key.ok_or_else(|| budget.fail_mismatch())?;
        let item_ty = region.item.ok_or_else(|| budget.fail_mismatch())?;
        let key_end = end_of(key_code.len);
        let mut keys = Vec::with_capacity(items.len());
        for item in &items {
            let measure = item.measure_with(limits.max_value_size).ok_or_else(|| budget.fail_body(subject_body, end, TripKind::ValueLimit))?;
            // Type checking it walks it.
            budget.spend_body_at(measure.size, end, subject_body)?;
            if !t.fits_with(item, item_ty, limits.max_value_size) {
                return Err(budget.fail_body(subject_body, end, TripKind::DoesNotFit));
            }
            budget.spend_body(1, key_body)?;
            let params = core::slice::from_ref(item);
            let measures = [measure];
            let reads = Reads {
                params,
                param_measures: &measures,
                settled_presentations: self.root.record.settled_presentations(),
                ..Reads::NOTHING
            };
            let out = evaluate_body_and_spend(t, key_code, &reads, key_body, budget)?;
            if !exact(&out.value) {
                return Err(budget.fail_body(key_body, key_end, TripKind::KeyNotExact));
            }
            keys.push(out.value);
        }
        let max_val = budget.max_value_size();
        let count = u32::try_from(keys.len()).unwrap_or(u32::MAX);
        let sizes: u32 = keys.iter().map(|key| key.size_with(max_val).unwrap_or(u32::MAX)).fold(0, u32::saturating_add);
        let log = u32::BITS.saturating_sub(count.leading_zeros()).saturating_add(1);
        budget.spend_body(count.saturating_mul(log).saturating_add(sizes.saturating_mul(log)), key_body)?;
        let mut sorted: Vec<u32> = (0..count).collect();
        primer_plan::compact_sort::sort_by(&mut sorted, |a, b| match (keys.get(*a as usize), keys.get(*b as usize)) {
            (Some(a), Some(b)) => key_order(a, b),
            _ => Ordering::Equal,
        });
        // Two rows with one key end the Experience. Admission is the one
        // exception ([`Bindings::admitting`]): it lays the rows out anyway.
        for pair in sorted.windows(2) {
            if let [a, b] = pair
                && let (Some(a), Some(b)) = (keys.get(*a as usize), keys.get(*b as usize))
                && key_order(a, b) == Ordering::Equal
                && !self.admitting
            {
                return Err(budget.fail_body(key_body, key_end, TripKind::DuplicateKey));
            }
        }
        Ok((items, keys, sorted, count, log))
    }

    fn rows(
        &self,
        region: &primer_plan::RegionRow,
        id: RegionId,
        list: Value,
        (path, path_cost): (&[Step], u32),
        view: &InstanceView,
        old_children: &[u32],
        structure: &mut Vec<Write>,
        budget: &mut Budget,
    ) -> RunResult<Vec<(Value, u32, Value, Option<u32>)>> {
        let (items, keys, sorted, count, log) = self.for_keys_sorted(region, id, list, budget)?;
        let max_val = budget.max_value_size();
        // Each old row's new place, by binary search.
        let mut taken = vec![None; keys.len()];
        let mut staying: Vec<u32> = Vec::with_capacity(old_children.len());
        for &i in old_children {
            let Some(Key::Row(old_key)) = view.nested.get(i as usize).map(|node| &node.step.key) else {
                continue;
            };
            budget.spend_view(log.saturating_mul(old_key.size_with(max_val).unwrap_or(u32::MAX).saturating_add(1)))?;
            let place = sorted
                .binary_search_by(|probe| keys.get(*probe as usize).map_or(Ordering::Less, |key| key_order(key, old_key)))
                .ok()
                .and_then(|at| sorted.get(at).copied());
            match place {
                Some(place) => {
                    if let Some(slot) = taken.get_mut(place as usize) {
                        *slot = Some(i);
                    }
                    staying.push(place);
                }
                None => {
                    let cost = old_key.size_with(max_val).unwrap_or(u32::MAX).saturating_add(path_cost);
                    budget.spend_view(cost)?;
                    structure.push(Write::Remove {
                        at: path.to_vec(),
                        region: id,
                        key: old_key.clone(),
                    });
                }
            }
        }
        // New rows mount at the end, in the new order.
        let mut current = staying;
        for (place, old) in (0u32..).zip(&taken) {
            if old.is_none() {
                let key = keys.get(place as usize).ok_or_else(|| budget.fail_mismatch())?;
                budget.spend_view(key.size_with(max_val).unwrap_or(u32::MAX).saturating_add(path_cost))?;
                let key = key.clone();
                structure.push(Write::Mount {
                    at: path.to_vec(),
                    region: id,
                    key,
                });
                current.push(place);
            }
        }
        // Then each place from the first is given the row that belongs
        // there, from wherever it is. Once places before `place` hold their
        // rows, the rest stand in their order before the step, so the row at
        // `place` is the first of them not yet placed: one pass over that
        // order, each row skipped once, finds every move.
        budget.spend_view(count.saturating_mul(2))?;
        let mut placed = vec![false; current.len()];
        let mut head = 0usize;
        for place in 0..count {
            while current.get(head).is_some_and(|row| placed.get(*row as usize).copied().unwrap_or(true)) {
                head = head.saturating_add(1);
            }
            let here = current.get(head).copied().ok_or_else(|| budget.fail_mismatch())?;
            let Some(mark) = placed.get_mut(place as usize) else {
                return Err(budget.fail_mismatch());
            };
            *mark = true;
            if here == place {
                continue;
            }
            let key = keys.get(place as usize).ok_or_else(|| budget.fail_mismatch())?;
            budget.spend_view(key.size_with(max_val).unwrap_or(u32::MAX).saturating_add(path_cost))?;
            let key = key.clone();
            structure.push(Write::Move {
                at: path.to_vec(),
                region: id,
                key,
                to: place,
            });
        }
        Ok(items
            .into_iter()
            .zip(keys)
            .zip(taken)
            .zip(0u32..)
            .map(|(((item, key), old), index)| (item, index, key, old))
            .collect())
    }

    /// A placed `for`'s rows once its list is worked out again: validates each
    /// item and key (exact, distinct, at most `MAX_ROWS`), queues removed old
    /// rows into `ended` (dropping their own roots only when not
    /// `away_in_dropped`, while still ending any live follow motions), and
    /// computes an O(N log N) longest increasing subsequence (`stay`) of
    /// surviving rows in their old order so only out-of-order surviving rows
    /// emit `Write::MoveId`.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn rows_placed(
        &self,
        region: &primer_plan::RegionRow,
        id: RegionId,
        list: Value,
        view: &InstanceView,
        old_children: &[u32],
        away_in_dropped: bool,
        ended: &mut Vec<(u32, bool)>,
        budget: &mut Budget,
    ) -> RunResult<(Vec<(Value, u32, Value, Option<u32>)>, Vec<bool>, bool)> {
        let (items, keys, sorted, _count, log) = self.for_keys_sorted(region, id, list, budget)?;
        let max_val = budget.max_value_size();
        let mut taken = vec![None; keys.len()];
        let mut staying: Vec<usize> = Vec::with_capacity(old_children.len());
        for &i in old_children {
            let Some(Key::Row(old_key)) = view.nested.get(i as usize).map(|node| &node.step.key) else {
                continue;
            };
            budget.spend_view(log.saturating_mul(old_key.size_with(max_val).unwrap_or(u32::MAX).saturating_add(1)))?;
            let place = sorted
                .binary_search_by(|probe| keys.get(*probe as usize).map_or(Ordering::Less, |key| key_order(key, old_key)))
                .ok()
                .and_then(|at| sorted.get(at).copied());
            match place {
                Some(place) => {
                    let place_idx = place as usize;
                    if let Some(slot) = taken.get_mut(place_idx) {
                        *slot = Some(i);
                    }
                    staying.push(place_idx);
                }
                None => {
                    ended.push((i, !away_in_dropped));
                }
            }
        }
        let (stay, has_moves) = lis_stay(keys.len(), &staying, budget)?;
        let rows = items
            .into_iter()
            .zip(keys)
            .zip(taken)
            .zip(0u32..)
            .map(|(((item, key), old), index)| (item, index, key, old))
            .collect();
        Ok((rows, stay, has_moves))
    }
}

/// O(N log N) longest increasing subsequence over `surviving` (new row indices
/// in their old relative order). Returns `(stay, has_moves)` where `stay[p]` is
/// true for surviving rows kept stationary and `has_moves` is true when at
/// least one surviving row must move.
fn lis_stay(new_len: usize, surviving: &[usize], budget: &mut Budget) -> RunResult<(Vec<bool>, bool)> {
    let n = u32::try_from(surviving.len()).unwrap_or(u32::MAX);
    let log = u32::BITS.saturating_sub(n.leading_zeros()).saturating_add(2);
    budget.spend_view(n.saturating_mul(log).saturating_add(1))?;
    let mut stay = vec![false; new_len];
    if surviving.is_empty() {
        return Ok((stay, false));
    }
    let mut tails: Vec<usize> = Vec::with_capacity(surviving.len());
    let mut prev: Vec<Option<usize>> = vec![None; surviving.len()];
    for (idx, &val) in surviving.iter().enumerate() {
        let pos = tails.partition_point(|&t| surviving.get(t).copied().unwrap_or(0) < val);
        if let Some(p) = pos.checked_sub(1).and_then(|p| tails.get(p).copied())
            && let Some(slot) = prev.get_mut(idx)
        {
            *slot = Some(p);
        }
        if let Some(slot) = tails.get_mut(pos) {
            *slot = idx;
        } else {
            tails.push(idx);
        }
    }
    let mut cur = tails.last().copied();
    let mut kept = 0usize;
    while let Some(idx) = cur {
        if let Some(&new_pos) = surviving.get(idx)
            && let Some(slot) = stay.get_mut(new_pos)
        {
            *slot = true;
            kept = kept.saturating_add(1);
        }
        cur = prev.get(idx).copied().flatten();
    }
    Ok((stay, kept < surviving.len()))
}

/// Active state for one placed `for` region while its rows run in order,
/// providing O(1) anchor tracking for new/staying rows and deferred `MoveId`
/// emission for moved rows.
pub(crate) struct PlacedForCursor {
    owner: Option<u32>,
    region: RegionId,
    anchor_before: Option<ObjectRef>,
    stable_anchor: Option<ObjectRef>,
    parent: ObjectRef,
    batch_first_new_id: u64,
    current_row: Option<u32>,
    current_row_moved: bool,
    has_moves: bool,
    rows: Vec<(u32, bool)>,
}

/// The new tree of one presented instance as it is worked out: the
/// presented instance's component and state, the instances under it in order
/// with each one's component, logical path and artboard path (empty for one
/// carried under a hidden arm, which is never written), its children by
/// index, what changed of each, and the writes so far.
pub(crate) struct Tree {
    root_component: ComponentId,
    root: Option<ComponentView>,
    pub(crate) nested: Vec<Nested>,
    components: Vec<ComponentId>,
    slots: Vec<Option<SlotContext>>,
    paths: Vec<(Vec<Step>, u32)>,
    engine_paths: Vec<(Vec<Step>, u32)>,
    kids: Vec<Vec<u32>>,
    marks: Vec<Marks>,
    root_marks: Option<Marks>,
    writes: Vec<Write>,
    /// Top-level created arms (`ObjectId(0)`) of placed child instances shown
    /// during this step, as `(child_node_index, arm_id)`, so the parent's
    /// `site_targets` bindings write their current values to the newly made
    /// arm root even when the parent's own inputs did not change.
    pub(crate) shown_top_arms: Vec<(u32, ArmId)>,
    /// Stack of active placed `for` reconciliations (nested `for` inside `for`
    /// pushes onto this stack), bounded by `MAX_VIEW_DEPTH`.
    pub(crate) placed_for_stack: Vec<PlacedForCursor>,
    /// Final post-`Create` (pre-`MoveId`) stable anchor for each placed `for`
    /// region that emitted `Write::MoveId` in this step, keyed by
    /// `(owner, region)`. Because the runtime executes all `Command::Create`
    /// before all `Command::Move`, any later `Write::Create` seating after a
    /// reordered `for` anchors on this pre-move stable object rather than on a
    /// row whose `MoveId` has not run yet.
    pub(crate) reordered_for_anchors: Vec<(Option<u32>, RegionId, Option<ObjectRef>)>,
    /// Active carried placed component awaiting `StepTask::RelocateCarried`:
    /// while its seated children run, any newly created `ObjectId(0)` root
    /// inside it anchors on `stable_anchor` (which advances as new roots are
    /// created) rather than on an already-live root whose `MoveId` has not
    /// executed yet.
    pub(crate) relocating_carried: Option<RelocatingCarried>,
    /// Node index in `nested` of the carried placed component relocated on a
    /// shared surface during this step, if any.
    pub(crate) carried_node: Option<u32>,
    /// `def_base` selected in [`made::ensure_motion_defs`] for placed motions
    /// with events, picked up in O(log N) by [`made::reconcile_motions`].
    pub(crate) pending_motion_defs: EncodedMap<(Option<u32>, usize), u64>,
    /// `def_base` values currently claimed by live motions in this instance,
    /// so event-bearing placed motions reuse idle cached definitions without
    /// colliding with any live sibling or carried copy.
    pub(crate) used_event_defs: CompactSet<u64>,
    /// `(owner, input_offset)` pairs whose `state.inputs[offset]` changed in
    /// `finish_node`, consumed in O(log N) by [`made::reconcile_motions`] to
    /// emit `Write::MotionInput`.
    pub(crate) changed_inputs: EncodedSet<(Option<u32>, u32)>,
    /// `(owner, motion_id, part_pos)` triggers fired in `finish_node`,
    /// consumed by [`made::reconcile_motions`] to emit `Write::MotionFire`.
    pub(crate) pending_motion_fires: Vec<(Option<u32>, primer_plan::MotionId, u32)>,
    /// Value of `next_id` at the start of this step, so carried binding writes
    /// distinguish newly created objects (`id >= initial_next_id`) from
    /// already-live objects (`id < initial_next_id`).
    pub(crate) initial_next_id: u64,
    /// Carried numeric/color easing tracks, silenced `PropertyTransition`s,
    /// and live transition-cancellation writes collected in `finish_node` for
    /// carried nodes, emitted as pooled `LinearAnimation` defs + `Play`
    /// commands at the end of step 11.
    #[allow(clippy::type_complexity)]
    pub(crate) pending_carry_easings: Vec<(Option<u32>, TimingHalf, Vec<CarryTrack>, Vec<SilencedTransition>, Vec<(u64, u16, CarryValue)>)>,
    /// Whether this instance is being built on a shared command-built surface
    /// (`View::shared_surface`), where root-component motions with events must
    /// also use per-instance `#m <def_base> <orig>` tags so departing rows'
    /// completions cannot collide with awakened rows' handlers.
    pub(crate) shared_surface: bool,
    /// The presented instance's counter of ids (`InstanceView::next_id`).
    pub(crate) next_id: u64,
    max_view_depth: u32,
    max_instances: u32,
}

impl Tree {
    /// Add a worked-out instance: the presented one when it has no step,
    /// otherwise under `above`. Its place, past `MAX_INSTANCES` a fault.
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        above: Option<u32>,
        step: Option<Step>,
        component: ComponentId,
        slot_ctx: Option<SlotContext>,
        mut state: ComponentView,
        path: (Vec<Step>, u32),
        engine_path: (Vec<Step>, u32),
        marks: Option<Marks>,
        budget: &mut Budget,
    ) -> RunResult<Option<u32>> {
        // What is kept has been worked out, or is carried under a hidden
        // arm and worked out whole when it shows again.
        state.fresh = false;
        budget.spend_view(1)?;
        let Some(step) = step else {
            self.root = Some(state);
            self.root_marks = marks;
            return Ok(None);
        };
        if self.nested.len() >= self.max_instances as usize {
            return Err(budget.fail_view(TripKind::ViewLimit));
        }
        let index = u32::try_from(self.nested.len()).map_err(|_| budget.fail_view(TripKind::ViewLimit))?;
        self.nested.push(Nested {
            parent: above,
            step,
            state,
        });
        self.components.push(component);
        self.slots.push(slot_ctx);
        self.paths.push(path);
        self.engine_paths.push(engine_path);
        self.kids.push(Vec::new());
        let slot = above.map_or(0, |p| (p as usize).saturating_add(1));
        if let Some(list) = self.kids.get_mut(slot) {
            list.push(index);
        }
        self.marks.push(marks.unwrap_or(Marks {
            own: Vec::new(),
            props: Vec::new(),
            env: [false; EnvField::ALL.len()],
            row_item_changed: false,
            presented: false,
        }));
        Ok(Some(index))
    }

    pub(crate) fn slot(&self, node: Option<u32>) -> Option<SlotContext> {
        self.slots.get(node? as usize).copied().flatten()
    }

    pub(crate) fn is_children(&self, t: &Tables, node: Option<u32>) -> bool {
        let Some(nested) = node.and_then(|i| self.nested.get(i as usize)) else {
            return false;
        };
        t.regions.get(nested.step.region.index()).is_some_and(|r| r.kind == RegionKind::Children)
    }

    pub(crate) fn component(&self, node: Option<u32>) -> Option<ComponentId> {
        match node {
            None => Some(self.root_component),
            Some(i) => self.components.get(i as usize).copied(),
        }
    }

    pub(crate) fn state(&self, node: Option<u32>) -> Option<&ComponentView> {
        match node {
            None => self.root.as_ref(),
            Some(i) => self.nested.get(i as usize).map(|node| &node.state),
        }
    }

    pub(crate) fn state_mut(&mut self, node: Option<u32>) -> Option<&mut ComponentView> {
        match node {
            None => self.root.as_mut(),
            Some(i) => self.nested.get_mut(i as usize).map(|node| &mut node.state),
        }
    }

    pub(crate) fn placed_arm(&self, t: &Tables, node: Option<u32>) -> Option<ArmId> {
        let nested = self.nested.get(node? as usize)?;
        let arm = match nested.step.key {
            Key::Arm(arm) => arm,
            Key::Row(_) => 0,
        };
        t.arm_at(nested.step.region, arm).filter(|arm| made::placed(t, *arm))
    }

    /// All placed arms that enclose `node` directly or through a chain of
    /// single-use wrapper components, ordered innermost to outermost.
    pub(crate) fn placed_arm_chain(&self, plan: &Plan, node: Option<u32>, budget: &mut Budget) -> RunResult<Vec<ArmId>> {
        let t = plan.tables();
        let Some(first_arm) = self.placed_arm(t, node) else {
            return Ok(Vec::new());
        };
        let mut arms = vec![first_arm];
        let mut cur = node;
        for _ in 0..(self.max_view_depth as usize) {
            budget.spend_view(1)?;
            let Some((Some(parent), _)) = self.parent_step(cur) else {
                break;
            };
            let Some(parent_comp) = self.component(Some(parent)) else {
                break;
            };
            if plan.single_use_wrapper(parent_comp).is_none() {
                break;
            }
            let Some(parent_arm) = self.placed_arm(t, Some(parent)) else {
                break;
            };
            arms.push(parent_arm);
            cur = Some(parent);
        }
        Ok(arms)
    }

    /// Follow a chain of single-use wrapper components from `node` down to the
    /// wrapped single-root leaf instance (or return `Some(node)` if `node` is
    /// not a single-use wrapper). Returns `None` if an intermediate wrapper's
    /// child instance is not yet present in `self`.
    pub(crate) fn resolve_wrapped_child(&self, plan: &Plan, mut node: u32, budget: &mut Budget) -> RunResult<Option<u32>> {
        for _ in 0..=(self.max_view_depth as usize) {
            budget.spend_view(1)?;
            let Some(comp) = self.component(Some(node)) else {
                return Ok(None);
            };
            let Some((region, _)) = plan.single_use_wrapper(comp) else {
                return Ok(Some(node));
            };
            let Some(next) = self.child_for(Some(node), region, 0, budget)? else {
                return Ok(None);
            };
            node = next;
        }
        Ok(None)
    }

    /// Whether `node` is `target` or sits inside a chain of single-use
    /// wrapper ancestors whose top (or intermediate) node is `target`.
    fn in_wrapper_subtree(&self, plan: &Plan, node: Option<u32>, target: u32, budget: &mut Budget) -> RunResult<bool> {
        let Some(mut cur) = node else {
            return Ok(false);
        };
        for _ in 0..=(self.max_view_depth as usize) {
            budget.spend_view(1)?;
            if cur == target {
                return Ok(true);
            }
            let Some((Some(parent), _)) = self.parent_step(Some(cur)) else {
                return Ok(false);
            };
            let Some(parent_comp) = self.component(Some(parent)) else {
                return Ok(false);
            };
            if plan.single_use_wrapper(parent_comp).is_none() {
                return Ok(false);
            }
            cur = parent;
        }
        Ok(false)
    }

    /// Whether following single-use wrappers downward from `node` visits
    /// `target`.
    fn wrapper_chain_contains(&self, plan: &Plan, mut node: u32, target: u32, budget: &mut Budget) -> RunResult<bool> {
        for _ in 0..=(self.max_view_depth as usize) {
            budget.spend_view(1)?;
            if node == target {
                return Ok(true);
            }
            let Some(comp) = self.component(Some(node)) else {
                return Ok(false);
            };
            let Some((region, _)) = plan.single_use_wrapper(comp) else {
                return Ok(false);
            };
            let Some(next) = self.child_for(Some(node), region, 0, budget)? else {
                return Ok(false);
            };
            node = next;
        }
        Ok(false)
    }

    pub(crate) fn is_placed(&self, t: &Tables, node: Option<u32>) -> bool {
        self.placed_arm(t, node).is_some() || self.is_children(t, node)
    }

    pub(crate) fn artboard_owner(&self, t: &Tables, mut node: Option<u32>) -> Option<u32> {
        for _ in 0..=(self.max_view_depth as usize) {
            if !self.is_placed(t, node) {
                return node;
            }
            let Some((parent, _)) = self.parent_step(node) else {
                return None;
            };
            node = parent;
        }
        None
    }

    pub(crate) fn parent_step(&self, node: Option<u32>) -> Option<(Option<u32>, &Step)> {
        let nested = self.nested.get(node? as usize)?;
        Some((nested.parent, &nested.step))
    }

    fn marks(&self, node: Option<u32>) -> Option<&Marks> {
        match node {
            None => self.root_marks.as_ref(),
            Some(i) => self.marks.get(i as usize),
        }
    }

    fn path(&self, node: Option<u32>) -> (&[Step], u32) {
        match node.and_then(|i| self.paths.get(i as usize)) {
            Some((path, cost)) => (path.as_slice(), *cost),
            None => (&[], 0),
        }
    }

    pub(crate) fn engine_path(&self, node: Option<u32>) -> (&[Step], u32) {
        match node.and_then(|i| self.engine_paths.get(i as usize)) {
            Some((path, cost)) => (path.as_slice(), *cost),
            None => (&[], 0),
        }
    }

    pub(crate) fn child_for(&self, parent: Option<u32>, region: RegionId, arm: u32, budget: &mut Budget) -> RunResult<Option<u32>> {
        let slot = parent.map_or(0, |p| (p as usize).saturating_add(1));
        let list = self.kids.get(slot).map_or(&[] as &[u32], Vec::as_slice);
        budget.spend_view(u32::try_from(list.len()).unwrap_or(u32::MAX).saturating_add(1))?;
        for &i in list {
            if let Some(node) = self.nested.get(i as usize)
                && node.step.region == region
                && node.step.key == Key::Arm(arm)
            {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    pub(crate) fn children_of_region(&self, parent: Option<u32>, region: RegionId, budget: &mut Budget) -> RunResult<Vec<u32>> {
        let slot = parent.map_or(0, |p| (p as usize).saturating_add(1));
        let list = self.kids.get(slot).map_or(&[] as &[u32], Vec::as_slice);
        budget.spend_view(u32::try_from(list.len()).unwrap_or(u32::MAX).saturating_add(1))?;
        let mut out = Vec::new();
        for &i in list {
            if let Some(node) = self.nested.get(i as usize)
                && node.step.region == region
            {
                out.push(i);
            }
        }
        Ok(out)
    }

    pub(crate) fn rows_before_in_region(
        &self,
        parent: Option<u32>,
        region: RegionId,
        stop_at: u32,
        budget: &mut Budget,
    ) -> RunResult<Vec<u32>> {
        let slot = parent.map_or(0, |p| (p as usize).saturating_add(1));
        let list = self.kids.get(slot).map_or(&[] as &[u32], Vec::as_slice);
        budget.spend_view(u32::try_from(list.len()).unwrap_or(u32::MAX).saturating_add(1))?;
        let mut out = Vec::new();
        for &i in list {
            if i == stop_at {
                break;
            }
            if let Some(node) = self.nested.get(i as usize)
                && node.step.region == region
                && matches!(node.step.key, Key::Row(_))
            {
                out.push(i);
            }
        }
        Ok(out)
    }

    pub(crate) fn placed_for_anchor(&self, parent: Option<u32>, region: RegionId) -> Option<Option<ObjectRef>> {
        self.placed_for_stack
            .iter()
            .rev()
            .find(|cursor| cursor.owner == parent && cursor.region == region)
            .map(|cursor| cursor.stable_anchor)
    }

    pub(crate) fn reordered_for_anchor(
        &self,
        parent: Option<u32>,
        region: RegionId,
        budget: &mut Budget,
    ) -> RunResult<Option<Option<ObjectRef>>> {
        if self.reordered_for_anchors.is_empty() {
            return Ok(None);
        }
        budget.spend_view(u32::try_from(self.reordered_for_anchors.len()).unwrap_or(u32::MAX))?;
        Ok(self
            .reordered_for_anchors
            .iter()
            .rev()
            .find(|(owner, r, _)| *owner == parent && *r == region)
            .map(|(_, _, anchor)| *anchor))
    }

    /// If `start` (at `ObjectId(0)`) sits inside the top-level (`ObjectId(0)`)
    /// chain of a currently-running moved `for` row, returns that `for`
    /// cursor's index in `placed_for_stack`.
    fn moved_for_cursor_index(&self, t: &Tables, start: Option<u32>) -> Option<usize> {
        if self.placed_for_stack.is_empty() {
            return None;
        }
        let mut cur = start;
        for _ in 0..=(self.max_view_depth as usize) {
            let idx = cur?;
            if let Some(pos) = self.placed_for_stack.iter().rposition(|cursor| cursor.current_row == Some(idx)) {
                return self.placed_for_stack.get(pos).filter(|c| c.current_row_moved).map(|_| pos);
            }
            let (parent, step) = self.parent_step(cur)?;
            if !self.is_placed(t, cur) {
                return None;
            }
            let region = t.regions.get(step.region.index())?;
            if region.object != ObjectId(0) {
                return None;
            }
            cur = parent;
        }
        None
    }

    /// Active carried placed component relocation anchor state.
    pub(crate) fn is_in_relocating_carried(&self, t: &Tables, start: Option<u32>) -> bool {
        let Some(rc) = self.relocating_carried else {
            return false;
        };
        let mut cur = start;
        for _ in 0..=(self.max_view_depth as usize) {
            if cur == Some(rc.node) {
                return true;
            }
            let Some((parent, step)) = self.parent_step(cur) else {
                return false;
            };
            if !self.is_placed(t, cur) {
                return false;
            }
            let Some(region) = t.regions.get(step.region.index()) else {
                return false;
            };
            if region.object != ObjectId(0) {
                return false;
            }
            cur = parent;
        }
        false
    }

    pub(crate) fn moved_for_anchor(&self, t: &Tables, start: Option<u32>) -> Option<Option<ObjectRef>> {
        if self.is_in_relocating_carried(t, start) {
            return self.relocating_carried.map(|rc| rc.stable_anchor);
        }
        if let Some(pos) = self.moved_for_cursor_index(t, start) {
            return self.placed_for_stack.get(pos).map(|cursor| cursor.stable_anchor);
        }
        None
    }

    pub(crate) fn advance_moved_for_anchor(&mut self, t: &Tables, start: Option<u32>, id: u64) {
        if let Some(pos) = self.moved_for_cursor_index(t, start)
            && let Some(cursor) = self.placed_for_stack.get_mut(pos)
        {
            cursor.stable_anchor = Some(ObjectRef::Id(id));
        }
        if self.is_in_relocating_carried(t, start)
            && let Some(rc) = self.relocating_carried.as_mut()
        {
            rc.stable_anchor = Some(ObjectRef::Id(id));
        }
    }
}

/// Active carried placed component awaiting `StepTask::RelocateCarried`.
#[derive(Clone, Copy)]
pub(crate) struct RelocatingCarried {
    pub node: u32,
    pub parent: Option<u32>,
    pub region: RegionId,
    pub stable_anchor: Option<ObjectRef>,
}

/// Measure worked-out trees as a view, charged: past `MAX_VIEW_SIZE` is a
/// fault.
fn measured<'a>(trees: impl IntoIterator<Item = (&'a ComponentView, &'a [Nested])>, budget: &mut Budget) -> RunResult<()> {
    let mut size: u32 = 0;
    let mut add = |measure: Measure, budget: &mut Budget| -> RunResult<()> {
        size = size.saturating_add(measure.size);
        budget.spend_view(measure.size)?;
        if size > MAX_VIEW_SIZE {
            return Err(budget.fail_view(TripKind::StateLimit));
        }
        Ok(())
    };
    let max_val = budget.max_value_size();
    let measure = |value: &Value| {
        value.measure_with(max_val).unwrap_or(Measure {
            size: u32::MAX,
            depth: u32::MAX,
        })
    };
    for (root, nested) in trees {
        let states = core::iter::once(root).chain(nested.iter().map(|node| &node.state));
        for state in states {
            // The instance's own unit, its regions', its cached exit and
            // follow definitions', and its follow motion slots, checked before
            // and apart from its values.
            let regions = u32::try_from(state.showing.len()).unwrap_or(u32::MAX);
            let exit_defs = u32::try_from(state.exit_defs.len()).unwrap_or(u32::MAX);
            let follow_defs = u32::try_from(state.follow_defs.len()).unwrap_or(u32::MAX);
            let follow_motions = u32::try_from(state.follow_motions.len()).unwrap_or(u32::MAX);
            let motion_defs = u32::try_from(state.motion_defs.len()).unwrap_or(u32::MAX);
            let live_motions = u32::try_from(state.live_motions.len()).unwrap_or(u32::MAX);
            let motion_targets: u32 = state
                .live_motions
                .iter()
                .flatten()
                .fold(0u32, |acc, lm| acc.saturating_add(u32::try_from(lm.targets.len()).unwrap_or(u32::MAX)));
            let shared_defs = u32::try_from(state.shared_defs.len()).unwrap_or(u32::MAX);
            let carry_tracks = state.carry_easing.as_ref().map_or(0u32, |ce| ce.units());
            let carry_defs = state.carry_defs.as_ref().map_or(0u32, |cd| cd.units());
            add(
                Measure {
                    size: regions
                        .saturating_add(exit_defs)
                        .saturating_add(follow_defs)
                        .saturating_add(follow_motions)
                        .saturating_add(motion_defs)
                        .saturating_add(live_motions)
                        .saturating_add(motion_targets)
                        .saturating_add(shared_defs)
                        .saturating_add(carry_tracks)
                        .saturating_add(carry_defs)
                        .saturating_add(1),
                    depth: 1,
                },
                budget,
            )?;
            // A row's item, and its index as one unit.
            if let Some(row) = &state.item {
                add(measure(&row.item), budget)?;
                add(Measure::LEAF, budget)?;
            }
            let values = state
                .slots
                .iter()
                .chain(&state.props)
                .chain(state.written.iter().flatten())
                .chain(state.inputs.iter().flatten());
            for value in values {
                add(measure(value), budget)?;
            }
        }
        for node in nested {
            if let Key::Row(key) = &node.step.key {
                add(measure(key), budget)?;
            }
        }
    }
    Ok(())
}

impl ComponentView {
    /// A copy, charged by the size of what it holds.
    fn clone_charged(&self, budget: &mut Budget) -> RunResult<ComponentView> {
        // One unit for it and one per entry, written or not, as settling
        // charges it, then each value by its size.
        let entries = [self.slots.len(), self.props.len(), self.written.len(), self.inputs.len()]
            .into_iter()
            .fold(1usize, usize::saturating_add);
        budget.spend_view(u32::try_from(entries).unwrap_or(u32::MAX))?;
        let values = self
            .slots
            .iter()
            .chain(&self.props)
            .chain(self.written.iter().flatten())
            .chain(self.inputs.iter().flatten());
        let max_val = budget.max_value_size();
        for value in values {
            let size = value.size_with(max_val).unwrap_or(u32::MAX);
            budget.spend_view(size)?;
        }
        if let Some(row) = &self.item {
            let size = row.item.size_with(max_val).unwrap_or(u32::MAX).saturating_add(1);
            budget.spend_view(size)?;
        }
        let live_motion_targets: usize = self
            .live_motions
            .iter()
            .flatten()
            .fold(0usize, |acc, lm| acc.saturating_add(lm.targets.len()));
        budget.spend_view(u32::try_from(
                    self.showing
                        .len()
                        .saturating_add(self.exit_defs.len())
                        .saturating_add(self.follow_defs.len())
                        .saturating_add(self.follow_motions.len())
                        .saturating_add(self.motion_defs.len())
                        .saturating_add(self.live_motions.len())
                        .saturating_add(live_motion_targets)
                        .saturating_add(self.shared_defs.len())
                        .saturating_add(self.carry_easing.as_ref().map_or(0usize, |ce| ce.units() as usize))
                        .saturating_add(self.carry_defs.as_ref().map_or(0usize, |cd| cd.units() as usize)),
                )
                .unwrap_or(u32::MAX))?;
        Ok(self.clone())
    }
}

/// Split `new_sets` for one binding on a carried node into immediate writes
/// (`sets`) and eased numeric/color tracks (`carry_tracks`).
///
/// Any numeric or color `Write::SetId` whose value changed from its take-off
/// value (or mid-flight value from `prev_easing`), and whose target object had
/// no changed non-numeric/color sibling property (such as a CSS length unit
/// switch `auto -> px` or `% -> px`) in the same binding, is recorded as a
/// [`CarryTrack`]. Newly created targets (`id >= initial_next_id`) receive
/// their `start` value in the atomic `Create` batch; already-live targets omit
/// `Write::SetId` so `Operation::SetCreated` never starts a CSS transition
/// while the carry `LinearAnimation` applies frame 0 (`start`) immediately on
/// settle.
#[allow(clippy::too_many_arguments)]
fn collect_carry_easing_sets(
    binding_offset: u32,
    old_sets: &[Write],
    new_sets: Vec<Write>,
    prev_easing: Option<&CarryEasing>,
    now: Moment,
    initial_next_id: u64,
    sets: &mut Vec<Write>,
    carry_tracks: &mut Vec<CarryTrack>,
    budget: &mut Budget,
) -> RunResult<()> {
    let old_len = u32::try_from(old_sets.len()).unwrap_or(u32::MAX);
    let new_len = u32::try_from(new_sets.len()).unwrap_or(u32::MAX);
    budget.spend_view(new_len.saturating_mul(old_len.saturating_add(1)).saturating_add(1))?;
    let prev_active = prev_easing.filter(|prev| {
        let elapsed = prev.effective_elapsed_ms(now);
        elapsed < i64::from(prev.timing.duration_ms)
    });
    // Record any target object whose non-numeric/color sibling property (e.g.
    // `width_kind`: Auto/Points/Percent) changed in this binding so we snap
    // across unit/mode switches instead of interpolating incompatible numbers.
    let mut mode_changed_ids: Vec<u64> = Vec::new();
    for new_w in &new_sets {
        let Write::SetId { id, property, value, .. } = new_w else { continue };
        if CarryValue::from_command_value(value).is_some() {
            continue;
        }
        let same_in_old = old_sets.iter().any(|old_w| {
            matches!(old_w, Write::SetId { id: oid, property: op, value: ov, .. } if oid == id && op == property && ov == value)
        });
        if !same_in_old && !mode_changed_ids.contains(id) {
            mode_changed_ids.push(*id);
        }
    }
    for new_w in new_sets {
        let Write::SetId { at, id, property, value } = new_w else {
            sets.push(new_w);
            continue;
        };
        let Some(end) = CarryValue::from_command_value(&value) else {
            sets.push(Write::SetId { at, id, property, value });
            continue;
        };
        if mode_changed_ids.contains(&id) {
            sets.push(Write::SetId { at, id, property, value });
            continue;
        }
        let old_start = old_sets.iter().find_map(|old_w| match old_w {
            Write::SetId { id: oid, property: op, value: ov, .. } if *oid == id && *op == property => {
                CarryValue::from_command_value(ov).filter(|start| start.same_kind(end))
            }
            _ => None,
        });
        let mid_start = prev_active.and_then(|prev| {
            let elapsed = prev.effective_elapsed_ms(now);
            prev.tracks
                .iter()
                .find(|track| track.binding == binding_offset && track.target == id && track.property == property)
                .or_else(|| {
                    prev.tracks
                        .iter()
                        .find(|track| track.binding == binding_offset && track.property == property)
                })
                .map(|track| track.value_at(elapsed, prev.timing))
                .filter(|start| start.same_kind(end))
        });
        let Some(start) = mid_start.or(old_start) else {
            sets.push(Write::SetId { at, id, property, value });
            continue;
        };
        if start == end {
            sets.push(Write::SetId { at, id, property, value });
            continue;
        }
        let track = CarryTrack {
            target: id,
            property,
            binding: binding_offset,
            start,
            end,
        };
        if let Some(existing) = carry_tracks
            .iter_mut()
            .find(|existing| existing.target == id && existing.property == property)
        {
            *existing = track;
        } else {
            carry_tracks.push(track);
        }
        if id >= initial_next_id {
            sets.push(Write::SetId {
                at,
                id,
                property,
                value: start.to_command_value(),
            });
        }
    }
    Ok(())
}

/// Inspect one element's `PropertyTransition` child records under
/// `target_position` for `property`. Any record active at the destination site
/// is appended to `out_silenced` (so its `propertyKey` is silenced to `0` at
/// take-off and restored when the carry ends), and if either destination or
/// source had an active transition on `(target_position, property)` then
/// `*needs_cancel` is set so a `SetCreated` write of `start` cancels any
/// running runtime transition immediately.
#[allow(clippy::too_many_arguments)]
fn collect_silenced_transitions_for_element(
    plan: &Plan,
    element: ElementId,
    first_id: u64,
    target_position: u32,
    property: u16,
    dest_arms: &[ArmId],
    from_arm: Option<ArmId>,
    on_child: bool,
    out_silenced: &mut Vec<SilencedTransition>,
    needs_cancel: &mut bool,
    budget: &mut Budget,
) -> RunResult<()> {
    let t = plan.tables();
    let row = t.elements.get(element.index()).ok_or_else(|| budget.fail_mismatch())?;
    let objs = t.element_objects_of(element).ok_or_else(|| budget.fail_mismatch())?;
    budget.spend_view(u32::try_from(objs.len()).unwrap_or(u32::MAX).saturating_add(1))?;
    let root_idx = plan.instance_root_index(element);
    let prop_u32 = u32::from(property);
    for (pos, obj) in (0u32..).zip(objs) {
        if obj.kind != made::PROPERTY_TRANSITION_TYPE_KEY || obj.parent != Some(target_position) {
            continue;
        }
        let row_number = row.objects.start.saturating_add(pos);
        let constants = t.constants_of(row_number).ok_or_else(|| budget.fail_mismatch())?;
        budget.spend_view(u32::try_from(constants.len()).unwrap_or(u32::MAX).saturating_add(1))?;
        let base_key = constants
            .iter()
            .find_map(|c| match (c.property, &c.value) {
                (made::PROPERTY_TRANSITION_PROPERTY_KEY, EngineValue::Unsigned(k)) => Some(*k),
                _ => None,
            })
            .unwrap_or(0);
        let site_key_for = |arms: &[ArmId], budget: &mut Budget| -> RunResult<Option<u32>> {
            let Some(r) = root_idx else { return Ok(None) };
            for &arm in arms.iter().rev() {
                let site = t.site_constants_of(arm).ok_or_else(|| budget.fail_mismatch())?;
                budget.spend_view(u32::try_from(site.len()).unwrap_or(u32::MAX).saturating_add(1))?;
                for sc in site {
                    if sc.root == r && sc.position == pos && sc.property == made::PROPERTY_TRANSITION_PROPERTY_KEY
                        && let EngineValue::Unsigned(k) = sc.value
                    {
                        return Ok(Some(k));
                    }
                }
            }
            Ok(None)
        };
        let dest_key = site_key_for(dest_arms, budget)?.unwrap_or(base_key);
        let from_key = match from_arm {
            Some(fa) => site_key_for(core::slice::from_ref(&fa), budget)?.unwrap_or(base_key),
            None => base_key,
        };
        if dest_key == prop_u32 {
            let pt_id = first_id.checked_add(u64::from(pos)).ok_or_else(|| budget.fail_mismatch())?;
            budget.spend_view(u32::try_from(out_silenced.len()).unwrap_or(u32::MAX).saturating_add(1))?;
            if !out_silenced.iter().any(|st| st.id == pt_id) {
                out_silenced.push(SilencedTransition {
                    id: pt_id,
                    property,
                    element,
                    position: pos,
                    on_child,
                });
            }
            *needs_cancel = true;
        } else if from_key == prop_u32 {
            *needs_cancel = true;
        }
    }
    Ok(())
}

/// Record a `(target, property, start)` cancellation write, deduplicating by
/// `(target, property)`.
fn record_cancel_target(cancel_targets: &mut Vec<(u64, u16, CarryValue)>, target: u64, property: u16, start: CarryValue) {
    if let Some(existing) = cancel_targets.iter_mut().find(|(id, prop, _)| *id == target && *prop == property) {
        existing.2 = start;
    } else {
        cancel_targets.push((target, property, start));
    }
}

/// Find `PropertyTransition`s on already-live own binding targets eased by
/// `carry_tracks` for `binding_offset`.
#[allow(clippy::too_many_arguments)]
fn collect_silenced_transitions_for_made(
    plan: &Plan,
    state: &ComponentView,
    placing_arms: &[ArmId],
    from_arm: Option<ArmId>,
    targets: &[primer_plan::BindingTargetRow],
    binding_offset: u32,
    carry_tracks: &[CarryTrack],
    initial_next_id: u64,
    out_silenced: &mut Vec<SilencedTransition>,
    cancel_targets: &mut Vec<(u64, u16, CarryValue)>,
    budget: &mut Budget,
) -> RunResult<()> {
    for track in carry_tracks {
        if track.binding != binding_offset || track.target >= initial_next_id {
            continue;
        }
        budget.spend_view(u32::try_from(targets.len()).unwrap_or(u32::MAX).saturating_add(1))?;
        let mut needs_cancel = false;
        for target in targets {
            if target.property != track.property {
                continue;
            }
            let Some(first) = made::element_id(plan, state, target.element) else {
                continue;
            };
            if first.checked_add(u64::from(target.position)) != Some(track.target) {
                continue;
            }
            collect_silenced_transitions_for_element(
                plan,
                target.element,
                first,
                target.position,
                track.property,
                placing_arms,
                from_arm,
                false,
                out_silenced,
                &mut needs_cancel,
                budget,
            )?;
        }
        if needs_cancel {
            record_cancel_target(cancel_targets, track.target, track.property, track.start);
        }
    }
    Ok(())
}

/// Find `PropertyTransition`s on already-live placed-child root targets
/// (`site_targets`) eased by `carry_tracks` for `binding_offset`.
#[allow(clippy::too_many_arguments)]
fn collect_silenced_transitions_for_site(
    plan: &Plan,
    tree: &Tree,
    owner: Option<u32>,
    site_targets: &[primer_plan::SiteTargetRow],
    from_arm: Option<ArmId>,
    binding_offset: u32,
    carry_tracks: &[CarryTrack],
    initial_next_id: u64,
    out_silenced: &mut Vec<SilencedTransition>,
    cancel_targets: &mut Vec<(u64, u16, CarryValue)>,
    budget: &mut Budget,
) -> RunResult<()> {
    let t = plan.tables();
    for track in carry_tracks {
        if track.binding != binding_offset || track.target >= initial_next_id {
            continue;
        }
        budget.spend_view(u32::try_from(site_targets.len()).unwrap_or(u32::MAX).saturating_add(1))?;
        let mut needs_cancel = false;
        for target in site_targets {
            if target.property != track.property {
                continue;
            }
            let arm_row = t.arms.get(target.arm.index()).ok_or_else(|| budget.fail_mismatch())?;
            let region_row = t.regions.get(arm_row.region.index()).ok_or_else(|| budget.fail_mismatch())?;
            let children: Vec<u32> = if region_row.kind == RegionKind::For {
                tree.children_of_region(owner, arm_row.region, budget)?
            } else {
                let arm_pos = target.arm.0.checked_sub(region_row.arms.start).ok_or_else(|| budget.fail_mismatch())?;
                tree.child_for(owner, arm_row.region, arm_pos, budget)?.into_iter().collect()
            };
            for child in children {
                let Some(leaf) = tree.resolve_wrapped_child(plan, child, budget)? else {
                    continue;
                };
                let Some(child_state) = tree.state(Some(leaf)) else {
                    continue;
                };
                let Some(child_comp) = tree.component(Some(leaf)) else {
                    continue;
                };
                let Some(&root_el) = plan.instance_roots(child_comp).get(target.root as usize) else {
                    continue;
                };
                let Some(first) = made::element_id(plan, child_state, root_el) else {
                    continue;
                };
                if first.checked_add(u64::from(target.position)) != Some(track.target) {
                    continue;
                }
                let full_arms = tree.placed_arm_chain(plan, Some(leaf), budget)?;
                collect_silenced_transitions_for_element(
                    plan,
                    root_el,
                    first,
                    target.position,
                    track.property,
                    &full_arms,
                    from_arm,
                    true,
                    out_silenced,
                    &mut needs_cancel,
                    budget,
                )?;
            }
        }
        if needs_cancel {
            record_cancel_target(cancel_targets, track.target, track.property, track.start);
        }
    }
    Ok(())
}

/// If `st` still refers to a live `PropertyTransition` command object owned by
/// `owner` (or a live placed child of `owner`), return the non-zero
/// `propertyKey` that `st` should hold at the current placing site (`None` when
/// dropped or explicitly disabled with `propertyKey = 0` by destination
/// `site_constants`).
fn restored_transition_property_key(
    plan: &Plan,
    tree: &Tree,
    owner: Option<u32>,
    placing_arms: &[ArmId],
    st: SilencedTransition,
    budget: &mut Budget,
) -> RunResult<Option<u32>> {
    let t = plan.tables();
    let owned_child_arms: Vec<ArmId>;
    let dest_arms: &[ArmId] = if !st.on_child {
        budget.spend_view(1)?;
        let Some(state) = tree.state(owner) else {
            return Ok(None);
        };
        if made::element_id(plan, state, st.element).and_then(|first| first.checked_add(u64::from(st.position))) != Some(st.id) {
            return Ok(None);
        }
        placing_arms
    } else {
        budget.spend_view(u32::try_from(tree.nested.len()).unwrap_or(u32::MAX).saturating_add(1))?;
        let mut found_leaf: Option<u32> = None;
        for (idx, node) in tree.nested.iter().enumerate() {
            if node.parent != owner {
                continue;
            }
            let Ok(child) = u32::try_from(idx) else { continue };
            let Some(leaf) = tree.resolve_wrapped_child(plan, child, budget)? else {
                continue;
            };
            let Some(leaf_state) = tree.state(Some(leaf)) else {
                continue;
            };
            if made::element_id(plan, leaf_state, st.element).and_then(|first| first.checked_add(u64::from(st.position))) == Some(st.id) {
                found_leaf = Some(leaf);
                break;
            }
        }
        let Some(leaf) = found_leaf else {
            return Ok(None);
        };
        owned_child_arms = tree.placed_arm_chain(plan, Some(leaf), budget)?;
        &owned_child_arms
    };
    let row = t.elements.get(st.element.index()).ok_or_else(|| budget.fail_mismatch())?;
    let row_number = row.objects.start.saturating_add(st.position);
    let constants = t.constants_of(row_number).ok_or_else(|| budget.fail_mismatch())?;
    budget.spend_view(u32::try_from(constants.len()).unwrap_or(u32::MAX).saturating_add(1))?;
    let base_key = constants
        .iter()
        .find_map(|c| match (c.property, &c.value) {
            (made::PROPERTY_TRANSITION_PROPERTY_KEY, EngineValue::Unsigned(k)) => Some(*k),
            _ => None,
        })
        .unwrap_or(0);
    let mut dest_key = base_key;
    if let Some(r) = plan.instance_root_index(st.element) {
        'arms: for &arm in dest_arms.iter().rev() {
            let site = t.site_constants_of(arm).ok_or_else(|| budget.fail_mismatch())?;
            budget.spend_view(u32::try_from(site.len()).unwrap_or(u32::MAX).saturating_add(1))?;
            for sc in site {
                if sc.root == r
                    && sc.position == st.position
                    && sc.property == made::PROPERTY_TRANSITION_PROPERTY_KEY
                    && let EngineValue::Unsigned(k) = sc.value
                {
                    dest_key = k;
                    break 'arms;
                }
            }
        }
    }
    Ok((dest_key != 0).then_some(dest_key))
}

/// Comparing two values walks both.
fn compare_charged(a: &Value, b: &Value, budget: &mut Budget, body: Body) -> RunResult<()> {
    let max_val = budget.max_value_size();
    let size = a
        .size_with(max_val)
        .unwrap_or(u32::MAX)
        .saturating_add(b.size_with(max_val).unwrap_or(u32::MAX));
    budget.spend_body(size, body)
}

/// Presenting one instance of `route` over `record` (a new one), as step 11
/// would: its props and starting slots, every binding and input written,
/// its regions worked out with the tree they make, and the view measured,
/// on `budget` (`load_plan` gives it a route's share of step 11's). The
/// record is borrowed and nothing tracks changes: an instance not yet
/// worked out reads none of them, and a new record awaits no answer.
/// `admitting` is true for admission, where a repeated key is not a
/// refusal ([`Bindings::admitting`]); false presents it as a step would.
pub(crate) fn presenting_work(plan: &Plan, record: &Record, shown: Shown, admitting: bool, budget: &mut Budget) -> Result<(), Fault> {
    presenting_work_inner(plan, record, shown, admitting, budget).map_err(|Failed| budget.take_fault())
}

fn presenting_work_inner(plan: &Plan, record: &Record, shown: Shown, admitting: bool, budget: &mut Budget) -> RunResult<()> {
    let route = OnStack {
        shown,
        instance: Instance(0),
    };
    let bindings = Bindings {
        plan,
        root: Root {
            record,
            now: Record::clock_of(record.now),
            query_mask: crate::eval::QueryMask::NONE,
        },
        changed: Changed::default(),
        stored: None,
        carried_placed: None,
        environment: Environment::default(),
        admitting,
        reevaluate_own: false,
    };
    let view = InstanceView {
        instance: Instance(0),
        place: Place::default(),
        state: None,
        nested: Vec::new(),
        next_id: 1,
        asleep: false,
    };
    let (state, nested, _, _) = bindings.instance(&view, route, 1, false, None, None, budget)?;
    measured([(&state, nested.as_slice())], budget)
}

/// The initial `scene` writes and worked-out view tree for presenting `shown`
/// over an unstarted record ([`Record::new`]) in `environment` at `place`:
/// every prop worked out from the unstarted record (empty and zero values, no
/// invented prop values), every own slot from its start, and every region,
/// binding, and input worked out with `environment` and `place`.
pub fn initial_view(
    plan: &Plan,
    shown: Shown,
    environment: Environment,
    place: Place,
) -> Result<(ComponentView, Vec<Nested>, Vec<Write>), Fault> {
    let record = Record::new(plan, RecordId(0))?;
    let route = OnStack {
        shown,
        instance: Instance(0),
    };
    let bindings = Bindings {
        plan,
        root: Root {
            record: &record,
            now: Record::clock_of(record.now),
            query_mask: crate::eval::QueryMask::NONE,
        },
        changed: Changed::default(),
        stored: None,
        carried_placed: None,
        environment,
        admitting: true,
        reevaluate_own: false,
    };
    let view = InstanceView {
        instance: Instance(0),
        place,
        state: None,
        nested: Vec::new(),
        next_id: 1,
        asleep: false,
    };
    let mut budget = Budget::with_limits(MAX_VIEW_STEPS, plan.limits());
    let (state, nested, writes, _) = bindings.instance(&view, route, 1, false, None, None, &mut budget).map_err(|Failed| budget.take_fault())?;
    Ok((state, nested, writes))
}

/// Purely evaluates a cloned [`View`] over `record` with an optional
/// [`crate::eval::QueryMask`] (re-evaluating root derives and all affected
/// bindings/regions while preserving every presented instance's component-local
/// `own` state and never executing actions, tasks, or sends).
pub fn view_with_masked_queries(
    plan: &Plan,
    record: &Record,
    view: &View,
    environment: Environment,
    mask: crate::eval::QueryMask,
) -> Result<(View, Vec<Effect>), Fault> {
    let mut masked_record = record.clone();
    let now = Record::clock_of(masked_record.now);
    if masked_record.ended.is_none() {
        let mut derive_budget = Budget::for_limits(plan.limits());
        let env = Env {
            now,
            known: &masked_record.known,
        };
        masked_record
            .state
            .rework_with_mask(plan.tables(), Some(env), false, mask, &mut derive_budget)
            .map_err(|Failed| derive_budget.take_fault())?;
    }
    let mut changed = Changed::new(plan.tables());
    changed.mutations =
        mask.clear_pending_mutation.is_some() || mask.clear_failed_mutation.is_some();
    changed.reads = mask.clear_pending_read.is_some() || mask.clear_failed_read.is_some();
    let mut cloned_view = view.clone();
    let bindings = Bindings {
        plan,
        root: Root {
            record: &masked_record,
            now,
            query_mask: mask,
        },
        changed,
        stored: None,
        carried_placed: None,
        environment,
        admitting: false,
        reevaluate_own: false,
    };
    let mut view_budget = Budget::for_limits(plan.limits());
    let effects = bindings.work_out(&mut cloned_view, &mut view_budget)?;
    Ok((cloned_view, effects))
}

/// The initial `scene` writes for presenting `shown` over an unstarted record
/// ([`Record::new`]) in `environment` at `place` ([`initial_view`]).
pub fn initial_writes(plan: &Plan, shown: Shown, environment: Environment, place: Place) -> Result<Vec<Write>, Fault> {
    initial_view(plan, shown, environment, place).map(|(_, _, writes)| writes)
}

#[cfg(test)]
thread_local! {
    static EMPTY_VALUE_PEAK_WORK: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_empty_value_peak_work() {
    EMPTY_VALUE_PEAK_WORK.with(|peak| peak.set(0));
}

#[cfg(test)]
pub(crate) fn empty_value_peak_work() -> usize {
    EMPTY_VALUE_PEAK_WORK.with(core::cell::Cell::get)
}

#[cfg(test)]
fn record_empty_value_work(len: usize) {
    EMPTY_VALUE_PEAK_WORK.with(|peak| {
        if len > peak.get() {
            peak.set(len);
        }
    });
}

/// The empty or zero value of `ty` (matching what an unstarted record holds
/// for a value that has not arrived): `0`, `false`, `""`, `none`, `[]`, the
/// first word of an enum, or a record of empty values. Walks iteratively under
/// `MAX_VALUE_DEPTH`, `MAX_VALUE_SIZE`, and `budget`, charging each container's
/// children before queuing one lazy cursor frame so the work list never grows
/// past `MAX_VALUE_DEPTH`.
fn empty_value(t: &Tables, ty: TypeId, budget: &mut Budget) -> RunResult<Value> {
    let entry = t.entry_type();
    let location = t.location_type();
    enum Frame<'a> {
        Build {
            ty: TypeId,
            depth: u32,
        },
        Shape {
            fields: &'a [primer_plan::FieldRow],
            next: usize,
            depth: u32,
        },
        Map {
            value: TypeId,
            count: usize,
            done: usize,
            depth: u32,
        },
        TaggedEnum {
            tag: String,
            fields: &'a [primer_plan::VariantFieldRow],
            next: usize,
            depth: u32,
        },
    }
    let max_val = budget.max_value_size();
    let mut size: u32 = 0;
    let charge = |parts: u32, size: &mut u32, budget: &mut Budget| -> RunResult<()> {
        *size = size.saturating_add(parts);
        if *size > max_val {
            return Err(budget.fail_view(TripKind::ValueLimit));
        }
        budget.spend_view(parts)?;
        Ok(())
    };
    // Every `Build` frame has its own 1 unit charged before it is queued.
    charge(1, &mut size, budget)?;
    let mut work: Vec<Frame<'_>> = vec![Frame::Build { ty, depth: 1 }];
    let mut values: Vec<Value> = Vec::new();
    loop {
        #[cfg(test)]
        record_empty_value_work(work.len());
        let Some(frame) = work.pop() else {
            break;
        };
        match frame {
            Frame::Shape { fields, next, depth } => {
                if let Some(field) = fields.get(next) {
                    let next = next.saturating_add(1);
                    work.push(Frame::Shape { fields, next, depth });
                    work.push(Frame::Build { ty: field.ty, depth });
                } else {
                    let start = values.len().checked_sub(fields.len()).ok_or_else(|| budget.fail_mismatch())?;
                    let items = values.split_off(start);
                    values.push(Value::Record(items));
                }
            }
            Frame::Map { value, count, done, depth } => {
                if done < count {
                    let done = done.saturating_add(1);
                    work.push(Frame::Map { value, count, done, depth });
                    work.push(Frame::Build { ty: value, depth });
                } else {
                    let start = values.len().checked_sub(count).ok_or_else(|| budget.fail_mismatch())?;
                    let items = values.split_off(start);
                    values.push(Value::Record(items));
                }
            }
            Frame::TaggedEnum { tag, fields, next, depth } => {
                if let Some(field) = fields.get(next) {
                    let next = next.saturating_add(1);
                    work.push(Frame::TaggedEnum { tag, fields, next, depth });
                    work.push(Frame::Build { ty: field.ty, depth });
                } else {
                    let start = values.len().checked_sub(fields.len()).ok_or_else(|| budget.fail_mismatch())?;
                    let mut items = Vec::with_capacity(fields.len().saturating_add(1));
                    items.push(Value::Text(tag));
                    items.extend(values.drain(start..));
                    values.push(Value::Record(items));
                }
            }
            Frame::Build { ty, depth } => {
                if depth > MAX_VALUE_DEPTH {
                    return Err(budget.fail_view(TripKind::ValueLimit));
                }
                let kind = t.type_kind(ty).ok_or_else(|| budget.fail_mismatch())?;
                match kind {
                    TypeKind::Number => values.push(Value::Number(Number::ZERO)),
                    TypeKind::Boolean => values.push(Value::Bool(false)),
                    TypeKind::Text => values.push(Value::Text(String::new())),
                    TypeKind::Duration => values.push(Value::Duration(0)),
                    TypeKind::Moment => values.push(Value::Moment(0)),
                    TypeKind::Optional(_) => values.push(Value::None),
                    TypeKind::List(_) => values.push(Value::List(Vec::new())),
                    TypeKind::Enum { values: rows } => {
                        let first = rows
                            .iter()
                            .next()
                            .and_then(|id| t.enum_values.get(id.index()))
                            .and_then(|row| t.string(row.name))
                            .ok_or_else(|| budget.fail_mismatch())?;
                        let extra = u32::try_from(first.len()).unwrap_or(u32::MAX);
                        if extra > 0 {
                            charge(extra, &mut size, budget)?;
                        }
                        values.push(Value::Text(first.to_owned()));
                    }
                    TypeKind::Shape { .. } if entry == Some(ty) => {
                        let row = t.stack_routes.first().ok_or_else(|| budget.fail_mismatch())?;
                        let params_len = usize::try_from(row.params.len).map_err(|_| budget.fail_mismatch())?;
                        let needed_depth = if params_len > 0 { depth.saturating_add(2) } else { depth.saturating_add(1) };
                        if needed_depth > MAX_VALUE_DEPTH {
                            return Err(budget.fail_view(TripKind::ValueLimit));
                        }
                        let extra = 4u32.saturating_add(row.params.len);
                        charge(extra, &mut size, budget)?;
                        values.push(Value::Record(vec![
                            Value::Number(Number::saturate(1.0)),
                            Value::Number(Number::ZERO),
                            Value::List(vec![Value::Text(String::new()); params_len]),
                            Value::Text(String::new()),
                        ]));
                    }
                    TypeKind::Shape { .. } if location == Some(ty) => {
                        let row = t.stack_routes.first().ok_or_else(|| budget.fail_mismatch())?;
                        let params_len = usize::try_from(row.params.len).map_err(|_| budget.fail_mismatch())?;
                        let needed_depth = if params_len > 0 { depth.saturating_add(2) } else { depth.saturating_add(1) };
                        if needed_depth > MAX_VALUE_DEPTH {
                            return Err(budget.fail_view(TripKind::ValueLimit));
                        }
                        let extra = 3u32.saturating_add(row.params.len);
                        charge(extra, &mut size, budget)?;
                        values.push(Value::Record(vec![
                            Value::Number(Number::ZERO),
                            Value::List(vec![Value::Text(String::new()); params_len]),
                            Value::Text(String::new()),
                        ]));
                    }
                    TypeKind::Shape { .. } => {
                        let fields = t.fields_of(ty).ok_or_else(|| budget.fail_mismatch())?;
                        if fields.is_empty() {
                            values.push(Value::Record(Vec::new()));
                        } else {
                            let next_depth = depth.saturating_add(1);
                            if next_depth > MAX_VALUE_DEPTH {
                                return Err(budget.fail_view(TripKind::ValueLimit));
                            }
                            let count = u32::try_from(fields.len()).unwrap_or(u32::MAX);
                            charge(count, &mut size, budget)?;
                            work.push(Frame::Shape {
                                fields,
                                next: 0,
                                depth: next_depth,
                            });
                        }
                    }
                    TypeKind::Map { key, value } => {
                        let Some(TypeKind::Enum { values: keys }) = t.type_kind(*key) else {
                            return Err(budget.fail_mismatch());
                        };
                        let count = usize::try_from(keys.len).map_err(|_| budget.fail_mismatch())?;
                        if count == 0 {
                            values.push(Value::Record(Vec::new()));
                        } else {
                            let next_depth = depth.saturating_add(1);
                            if next_depth > MAX_VALUE_DEPTH {
                                return Err(budget.fail_view(TripKind::ValueLimit));
                            }
                            charge(keys.len, &mut size, budget)?;
                            work.push(Frame::Map {
                                value: *value,
                                count,
                                done: 0,
                                depth: next_depth,
                            });
                        }
                    }
                    TypeKind::TaggedEnum { .. } => {
                        let first = t
                            .variants_of(ty)
                            .and_then(<[_]>::first)
                            .ok_or_else(|| budget.fail_mismatch())?;
                        let tag = t.string(first.name).ok_or_else(|| budget.fail_mismatch())?;
                        let fields = t
                            .variant_fields_range(first.fields)
                            .ok_or_else(|| budget.fail_mismatch())?;
                        let next_depth = depth.saturating_add(1);
                        if next_depth > MAX_VALUE_DEPTH {
                            return Err(budget.fail_view(TripKind::ValueLimit));
                        }
                        let tag_units = 1u32.saturating_add(u32::try_from(tag.len()).unwrap_or(u32::MAX));
                        let field_units = u32::try_from(fields.len()).unwrap_or(u32::MAX);
                        charge(tag_units.saturating_add(field_units), &mut size, budget)?;
                        if fields.is_empty() {
                            values.push(Value::Record(vec![Value::Text(tag.to_owned())]));
                        } else {
                            work.push(Frame::TaggedEnum {
                                tag: tag.to_owned(),
                                fields,
                                next: 0,
                                depth: next_depth,
                            });
                        }
                    }
                }
            }
        }
    }
    let value = values.pop().ok_or_else(|| budget.fail_mismatch())?;
    if !values.is_empty() {
        return Err(budget.fail_mismatch());
    }
    Ok(value)
}

/// Validate caller-supplied prop values for [`component_view`] and fill any
/// omitted prop with its empty or zero value (`none` for an action prop).
fn resolve_given_props(t: &Tables, prop_rows: &[PropRow], props: &[(u32, Value)], budget: &mut Budget) -> RunResult<Vec<Value>> {
    let count = u32::try_from(props.len().saturating_add(prop_rows.len()).saturating_add(1)).unwrap_or(u32::MAX);
    budget.spend_view(count)?;
    let max_val = budget.max_value_size();
    let mut slots: Vec<Option<Value>> = vec![None; prop_rows.len()];
    for (position, value) in props {
        let Some(index) = usize::try_from(*position).ok() else {
            return Err(budget.fail_view(TripKind::BadIndex { table: "props" }));
        };
        let Some(prop_row) = prop_rows.get(index) else {
            return Err(budget.fail_view(TripKind::BadIndex { table: "props" }));
        };
        let measure = value.measure_with(max_val).ok_or_else(|| budget.fail_view(TripKind::ValueLimit))?;
        budget.spend_view(measure.size)?;
        let fits = match prop_row.ty {
            PropType::Value(ty) => t.fits_with(value, ty, max_val),
            PropType::Action(_) => *value == Value::None,
        };
        if !fits {
            return Err(budget.fail_view(TripKind::DoesNotFit));
        }
        let slot = slots.get_mut(index).ok_or_else(|| budget.fail_mismatch())?;
        *slot = Some(value.clone());
    }
    let mut resolved = Vec::with_capacity(prop_rows.len());
    for (slot, prop_row) in slots.into_iter().zip(prop_rows) {
        let value = match slot {
            Some(value) => value,
            None => match prop_row.ty {
                PropType::Value(ty) => {
                    let value = empty_value(t, ty, budget)?;
                    if !t.fits_with(&value, ty, max_val) {
                        return Err(budget.fail_view(TripKind::DoesNotFit));
                    }
                    value
                }
                PropType::Action(_) => Value::None,
            },
        };
        resolved.push(value);
    }
    Ok(resolved)
}

/// Validate caller-supplied own-slot values for [`component_view`]. Omitted
/// slots stay `None` so [`start_from`] works them out from their declared
/// `start`.
fn resolve_given_own(
    t: &Tables,
    slot_rows: &[OwnSlotRow],
    own: &[(u32, Value)],
    budget: &mut Budget,
) -> RunResult<Vec<Option<Value>>> {
    let count = u32::try_from(own.len().saturating_add(slot_rows.len()).saturating_add(1)).unwrap_or(u32::MAX);
    budget.spend_view(count)?;
    let max_val = budget.max_value_size();
    let mut slots: Vec<Option<Value>> = vec![None; slot_rows.len()];
    for (position, value) in own {
        let Some(index) = usize::try_from(*position).ok() else {
            return Err(budget.fail_view(TripKind::BadIndex { table: "component_slots" }));
        };
        let Some(slot_row) = slot_rows.get(index) else {
            return Err(budget.fail_view(TripKind::BadIndex { table: "component_slots" }));
        };
        let measure = value.measure_with(max_val).ok_or_else(|| budget.fail_view(TripKind::ValueLimit))?;
        budget.spend_view(measure.size)?;
        if !t.fits_with(value, slot_row.ty, max_val) {
            return Err(budget.fail_view(TripKind::DoesNotFit));
        }
        let slot = slots.get_mut(index).ok_or_else(|| budget.fail_mismatch())?;
        *slot = Some(value.clone());
    }
    Ok(slots)
}

/// The `scene` writes and worked-out view tree for any `component` at rest
/// over an unstarted record ([`Record::new`]) in `environment` at `place`,
/// with starting values given in `props` by each prop's position in the
/// component's `props` table and in `own` by each state slot's position in
/// the component's own state table.
///
/// Any prop not named in `props` starts at its empty or zero value (`none`
/// for an action prop), with nothing invented. Any own state slot not named
/// in `own` starts from its declared `start`. A position past either table,
/// a value of the wrong kind for its prop or slot, or an unknown component
/// is refused with a [`Fault`]. Runs no action, task, or send.
pub fn component_view(
    plan: &Plan,
    component: ComponentId,
    props: &[(u32, Value)],
    own: &[(u32, Value)],
    environment: Environment,
    place: Place,
) -> Result<(ComponentView, Vec<Nested>, Vec<Write>), Fault> {
    let t = plan.tables();
    let prop_rows = t.props_of(component).ok_or_else(Fault::mismatch)?;
    let slot_rows = t.component_slots_of(component).ok_or_else(Fault::mismatch)?;
    let mut budget = Budget::with_limits(MAX_VIEW_STEPS, plan.limits());
    let resolved_props = resolve_given_props(t, prop_rows, props, &mut budget).map_err(|Failed| budget.take_fault())?;
    let resolved_own = resolve_given_own(t, slot_rows, own, &mut budget).map_err(|Failed| budget.take_fault())?;
    let record = Record::new(plan, RecordId(0))?;
    let bindings = Bindings {
        plan,
        root: Root {
            record: &record,
            now: Record::clock_of(record.now),
            query_mask: crate::eval::QueryMask::NONE,
        },
        changed: Changed::default(),
        stored: None,
        carried_placed: None,
        environment,
        admitting: true,
        reevaluate_own: false,
    };
    let view = InstanceView {
        instance: Instance(0),
        place,
        state: None,
        nested: Vec::new(),
        next_id: 1,
        asleep: false,
    };
    let given = Given {
        props: &resolved_props,
        own: &resolved_own,
    };
    let (state, nested, writes, _) = bindings.instance_filled(&view, component, Filled::Given, given, 1, false, None, None, &mut budget).map_err(|Failed| budget.take_fault())?;
    measured([(&state, nested.as_slice())], &mut budget).map_err(|Failed| budget.take_fault())?;
    Ok((state, nested, writes))
}

/// Evaluate only `component`'s initial own-slot values and resolved props from
/// `plan` in `environment` at `place` without instantiating its view subtree.
///
/// Any prop omitted from `props` gets its type's empty value (`none` for an
/// action prop); any own slot omitted from `own` evaluates its declared `start`
/// expression over the resolved props and `(environment, place)`.
pub fn component_initial_slots_and_props(
    plan: &Plan,
    component: ComponentId,
    props: &[(u32, Value)],
    own: &[(u32, Value)],
    environment: Environment,
    place: Place,
) -> Result<(Vec<Value>, Vec<Value>), Fault> {
    let t = plan.tables();
    let prop_rows = t.props_of(component).ok_or_else(Fault::mismatch)?;
    let slot_rows = t.component_slots_of(component).ok_or_else(Fault::mismatch)?;
    let mut budget = Budget::with_limits(MAX_VIEW_STEPS, plan.limits());
    let resolved_props = resolve_given_props(t, prop_rows, props, &mut budget).map_err(|Failed| budget.take_fault())?;
    let resolved_own = resolve_given_own(t, slot_rows, own, &mut budget).map_err(|Failed| budget.take_fault())?;
    let cv = start_from(t, component, resolved_props, &resolved_own, Some((&environment, &place)), &[], &mut budget).map_err(|Failed| budget.take_fault())?;
    Ok((cv.slots, cv.props))
}

/// Evaluate the placement value props supplied to the nested node at `target`
/// in `nested` (given migrated ancestor states in `root_state` and `nested`) in
/// `environment` at `place`.
///
/// `adopted_rows` optionally supplies adopted [`RowItem`] overrides keyed by
/// `nested` index so slotted descendants under a `for` row initialize from the
/// adopted row item and index without mutating `nested[h].state.item`.
///
/// Returns `(prop_index, value)` pairs for every value prop of the target
/// component (action props are omitted because [`component_initial_slots_and_props`]
/// supplies `Value::None` for them).
#[allow(clippy::too_many_arguments)]
pub fn nested_placement_props(
    plan: &Plan,
    root_component: ComponentId,
    root_state: &ComponentView,
    nested: &[Nested],
    adopted_rows: &BTreeMap<u32, RowItem>,
    target: u32,
    environment: &Environment,
    place: Place,
) -> Result<Vec<(u32, Value)>, Fault> {
    nested_placement_props_with(
        plan,
        root_component,
        root_state,
        nested,
        &|idx| adopted_rows.get(&idx),
        target,
        environment,
        place,
    )
}

/// Companion to [`nested_placement_props`] backed by [`EncodedMap`] so
/// internal callers do not monomorphize `BTreeMap<u32, RowItem>`.
#[allow(clippy::too_many_arguments)]
pub fn nested_placement_props_compact(
    plan: &Plan,
    root_component: ComponentId,
    root_state: &ComponentView,
    nested: &[Nested],
    adopted_rows: &EncodedMap<u32, RowItem>,
    target: u32,
    environment: &Environment,
    place: Place,
) -> Result<Vec<(u32, Value)>, Fault> {
    nested_placement_props_with(
        plan,
        root_component,
        root_state,
        nested,
        &|idx| adopted_rows.get(&idx),
        target,
        environment,
        place,
    )
}

#[allow(clippy::too_many_arguments)]
fn nested_placement_props_with<'a>(
    plan: &Plan,
    root_component: ComponentId,
    root_state: &ComponentView,
    nested: &[Nested],
    adopted_row: &dyn Fn(u32) -> Option<&'a RowItem>,
    target: u32,
    environment: &Environment,
    place: Place,
) -> Result<Vec<(u32, Value)>, Fault> {
    let mut budget = Budget::with_limits(MAX_VIEW_STEPS, plan.limits());
    nested_placement_props_inner(plan, root_component, root_state, nested, adopted_row, target, environment, place, &mut budget)
        .map_err(|Failed| budget.take_fault())
}

#[allow(clippy::too_many_arguments)]
fn nested_placement_props_inner<'a>(
    plan: &Plan,
    root_component: ComponentId,
    root_state: &ComponentView,
    nested: &[Nested],
    adopted_row: &dyn Fn(u32) -> Option<&'a RowItem>,
    target: u32,
    environment: &Environment,
    place: Place,
    budget: &mut Budget,
) -> RunResult<Vec<(u32, Value)>> {
    let t = plan.tables();
    let (component, filled, _, above) =
        resolve_nested(t, plan.limits().max_view_depth, nested, target).ok_or_else(|| budget.fail_mismatch())?;
    let props = t.props_of(component).ok_or_else(|| budget.fail_mismatch())?;
    let target_entry = nested.get(target as usize).ok_or_else(|| budget.fail_mismatch())?;
    let above_node = match filled {
        Filled::Slot { caller, .. } => caller.to_opt(),
        _ => above,
    };
    let above_state = match above_node {
        None => root_state,
        Some(i) => &nested.get(i as usize).ok_or_else(|| budget.fail_mismatch())?.state,
    };
    let params = match filled {
        Filled::Slot { row_holder, .. } => match row_holder.to_opt().and_then(|h| {
            adopted_row(h).or_else(|| nested.get(h as usize).and_then(|n| n.state.item.as_ref()))
        }) {
            Some(row) => Some(row.params(budget)?),
            None => None,
        },
        _ => match adopted_row(target).or(target_entry.state.item.as_ref()) {
            Some(row) => Some(row.params(budget)?),
            None => None,
        },
    };
    let (item_values, measures) = match &params {
        Some((values, measures)) => (values.as_slice(), measures.as_slice()),
        None => (&[] as &[Value], &[] as &[Measure]),
    };
    let from = match filled {
        Filled::Arm(arm) => From::Above(
            arm,
            Above {
                state: above_state,
                item: item_values,
                measures,
                environment: Some((environment, &place)),
                settled_presentations: &[],
            },
        ),
        Filled::Slot { arm, .. } => From::Slot(
            arm,
            Above {
                state: above_state,
                item: item_values,
                measures,
                environment: Some((environment, &place)),
                settled_presentations: &[],
            },
        ),
        Filled::Route(_) | Filled::Given => return Err(budget.fail_mismatch()),
    };

    // For `Children` slot fills, resolve any carrier-inherited props from the
    // immediate parent (`target_entry.parent`), matching `Bindings::node`.
    let slot_parent_comp = if matches!(filled, Filled::Slot { .. }) {
        match target_entry.parent {
            None => Some(root_component),
            Some(p) => resolve_nested(t, plan.limits().max_view_depth, nested, p).map(|(c, ..)| c),
        }
    } else {
        None
    };
    let slot_parent_state = if matches!(filled, Filled::Slot { .. }) {
        match target_entry.parent {
            None => Some(root_state),
            Some(p) => nested.get(p as usize).map(|n| &n.state),
        }
    } else {
        None
    };

    let mut out = Vec::with_capacity(props.len());
    for (position, prop_row) in props.iter().enumerate() {
        if !matches!(prop_row.ty, PropType::Value(_)) {
            continue;
        }
        let mut inherited: Option<Value> = None;
        if matches!(filled, Filled::Slot { .. })
            && let Some(prop_name) = t.string(prop_row.name)
            && matches!(prop_name, "inherited color" | "inherited color dark" | "inherited dark")
            && let (Some(p_comp), Some(p_state)) = (slot_parent_comp, slot_parent_state)
        {
            let carrier = plan.slot_placement_carrier(p_comp);
            match carrier {
                primer_plan::SlotCarrierKind::None => {}
                primer_plan::SlotCarrierKind::ColorOnly if prop_name == "inherited dark" => {}
                primer_plan::SlotCarrierKind::ColorAndDark if prop_name == "inherited dark" => {
                    inherited = Some(Value::some(Value::Bool(true)));
                }
                primer_plan::SlotCarrierKind::ColorAndLight if prop_name == "inherited dark" => {
                    inherited = Some(Value::some(Value::Bool(false)));
                }
                primer_plan::SlotCarrierKind::All
                | primer_plan::SlotCarrierKind::ColorOnly
                | primer_plan::SlotCarrierKind::ColorAndDark
                | primer_plan::SlotCarrierKind::ColorAndLight => {
                    if let Some(p_props) = t.props_of(p_comp)
                        && let Some(p_pos) = p_props.iter().position(|r| t.string(r.name) == Some(prop_name))
                        && let Some(p_val) = p_state.props.get(p_pos)
                        && !matches!(p_val, Value::None)
                    {
                        inherited = Some(p_val.clone());
                    }
                }
            }
        }
        let val = match inherited {
            Some(v) => v,
            None => from.value(t, position, budget)?,
        };
        let pos_u32 = u32::try_from(position).map_err(|_| budget.fail_mismatch())?;
        out.push((pos_u32, val));
    }
    Ok(out)
}

/// Evaluate the active arm index (`Some(arm_pos)` or `None` when hidden) for a
/// branch region (`If`, `Hidden`, `Match`) on `component` given its migrated
/// `slots` and `props` in `environment` at `place`.
///
/// Returns `Some(target_arm)` when the region is a branch region whose subject
/// evaluates cleanly, or `None` for non-branch regions (`Use`, `For`, `Children`)
/// or if evaluation cannot be resolved.
pub fn region_target_arm(
    plan: &Plan,
    component: ComponentId,
    slots: &[Value],
    props: &[Value],
    region_k: usize,
    environment: &Environment,
    place: Place,
) -> Option<Option<u32>> {
    let t = plan.tables();
    let region = t.regions_of(component)?.get(region_k)?;
    if !matches!(
        region.kind,
        RegionKind::If | RegionKind::Hidden | RegionKind::Match | RegionKind::Children
    ) {
        return None;
    }
    let subject_code = region.subject?;
    let mut budget = Budget::with_limits(MAX_VIEW_STEPS, plan.limits());
    let reads = Reads {
        own: slots,
        props,
        environment: Some((environment, &place)),
        ..Reads::NOTHING
    };
    let out_value = evaluate(t, subject_code, &reads, None, &mut budget).ok()?;
    match (region.kind, out_value.value) {
        (RegionKind::If | RegionKind::Hidden | RegionKind::Children, Value::Bool(true)) => Some(Some(0)),
        (RegionKind::Children, Value::Bool(false)) => Some(None),
        (RegionKind::If | RegionKind::Hidden, Value::Bool(false)) => Some((region.arms.len > 1).then_some(1)),
        (RegionKind::Match, Value::Number(n)) => {
            let n = n.get();
            let whole = n >= 0.0 && n.fract() == 0.0 && n < f64::from(region.arms.len);
            Some(whole.then_some(n as u32))
        }
        _ => None,
    }
}

/// Evaluate a `RegionKind::For` region's list expression on `component` given
/// migrated `slots` and `props` in `environment` at `place`, returning
/// `(key, RowItem { item, index })` pairs sorted by key for O(log N) lookup
/// via [`find_for_row`].
///
/// Returns `None` for non-`For` regions or if evaluation fails / produces
/// non-exact or duplicate keys.
pub fn for_region_rows(
    plan: &Plan,
    component: ComponentId,
    slots: &[Value],
    props: &[Value],
    region_k: usize,
    environment: &Environment,
    place: Place,
) -> Option<Vec<(Value, RowItem)>> {
    let t = plan.tables();
    let region = t.regions_of(component)?.get(region_k)?;
    if region.kind != RegionKind::For {
        return None;
    }
    let subject_code = region.subject?;
    let key_code = region.key?;
    let item_ty = region.item?;
    let limits = plan.limits();
    let mut budget = Budget::with_limits(MAX_VIEW_STEPS, limits);
    let reads = Reads {
        own: slots,
        props,
        environment: Some((environment, &place)),
        ..Reads::NOTHING
    };
    let mut out_value = evaluate(t, subject_code, &reads, None, &mut budget).ok()?.value;
    let Value::List(items) = &mut out_value else {
        return None;
    };
    if items.len() > limits.max_rows as usize {
        return None;
    }
    let items = core::mem::take(items);
    let mut rows: Vec<(Value, RowItem)> = Vec::with_capacity(items.len());
    for (idx, item) in items.into_iter().enumerate() {
        let index = u32::try_from(idx).ok()?;
        let measure = item.measure_with(limits.max_value_size)?;
        if !t.fits_with(&item, item_ty, limits.max_value_size) {
            return None;
        }
        let params = core::slice::from_ref(&item);
        let measures = [measure];
        let key_reads = Reads {
            params,
            param_measures: &measures,
            ..Reads::NOTHING
        };
        let key_out = evaluate(t, key_code, &key_reads, None, &mut budget).ok()?;
        if !exact(&key_out.value) {
            return None;
        }
        rows.push((key_out.value, RowItem { item, index }));
    }
    primer_plan::compact_sort::sort_by(&mut rows, |(a, _), (b, _)| key_order(a, b));
    for pair in rows.windows(2) {
        if let [(a, _), (b, _)] = pair
            && key_order(a, b) == Ordering::Equal
        {
            return None;
        }
    }
    Some(rows)
}

/// Binary-search a key-sorted slice produced by [`for_region_rows`] for `key`.
pub fn find_for_row<'a>(sorted_rows: &'a [(Value, RowItem)], key: &Value) -> Option<&'a RowItem> {
    sorted_rows
        .binary_search_by(|(candidate, _)| key_order(candidate, key))
        .ok()
        .and_then(|pos| sorted_rows.get(pos))
        .map(|(_, row)| row)
}

/// Settle and reactively follow a migrated [`ComponentView`] tree for any
/// `component` over an unstarted record ([`Record::new`]) in `environment` at
/// `place`, applying `props` via [`Filled::Given`] and allocating fresh command
/// IDs starting at `next_id`.
///
/// When `reevaluate_own` is `true`, each followed node re-evaluates its own
/// state slots from their declared `start` expressions after its props are
/// updated, preserving only root own-slot overrides explicitly present in
/// `own`.
///
/// Validates `(state, nested)` via `settle_tree` before following; returns
/// [`Fault::mismatch`] if the migrated tree does not fit `plan`.
#[allow(clippy::too_many_arguments)]
pub fn follow_component_view(
    plan: &Plan,
    component: ComponentId,
    state: ComponentView,
    nested: Vec<Nested>,
    next_id: u64,
    props: &[(u32, Value)],
    own: &[(u32, Value)],
    reevaluate_own: bool,
    environment: Environment,
    place: Place,
) -> Result<(ComponentView, Vec<Nested>, Vec<Write>, u64), Fault> {
    let t = plan.tables();
    let prop_rows = t.props_of(component).ok_or_else(Fault::mismatch)?;
    let slot_rows = t.component_slots_of(component).ok_or_else(Fault::mismatch)?;
    let mut budget = Budget::with_limits(MAX_VIEW_STEPS, plan.limits());
    let resolved_props = resolve_given_props(t, prop_rows, props, &mut budget).map_err(|Failed| budget.take_fault())?;
    let resolved_own = resolve_given_own(t, slot_rows, own, &mut budget).map_err(|Failed| budget.take_fault())?;
    let next_id = next_id.max(1);
    let mut work = Work { done: 0, limit: plan.limits().max_settle_work() };
    let (_, settled_nested) = settle_tree(plan, component, &state, nested, None, MAX_VIEW_SIZE, next_id, &mut work)
        .ok_or_else(Fault::mismatch)?;
    let record = Record::new(plan, RecordId(0))?;
    let bindings = Bindings {
        plan,
        root: Root {
            record: &record,
            now: Record::clock_of(record.now),
            query_mask: crate::eval::QueryMask::NONE,
        },
        changed: Changed::default(),
        stored: None,
        carried_placed: None,
        environment,
        admitting: false,
        reevaluate_own,
    };
    let view = InstanceView {
        instance: Instance(0),
        place,
        state: Some(state),
        nested: settled_nested,
        next_id,
        asleep: false,
    };
    let given = Given {
        props: &resolved_props,
        own: &resolved_own,
    };
    let (new_state, new_nested, writes, final_next_id) =
        bindings.instance_filled(&view, component, Filled::Given, given, next_id, false, None, None, &mut budget).map_err(|Failed| budget.take_fault())?;
    measured([(&new_state, new_nested.as_slice())], &mut budget).map_err(|Failed| budget.take_fault())?;
    Ok((new_state, new_nested, writes, final_next_id))
}

/// Evaluate every value prop supplied by `on` (`Shown::Route` or `Shown::Entry`)
/// against `record`, returning `(prop_index, value)` pairs for use when adopting
/// a live session onto `plan`. Returns `None` if any value prop fails to evaluate.
pub fn route_prop_values(plan: &Plan, record: &Record, on: OnStack) -> Option<Vec<(u32, Value)>> {
    let t = plan.tables();
    let comp = match on.shown {
        Shown::Route(route) => t.routes.get(route.index()).map(|row| row.component)?,
        Shown::Entry(route) => t.stack_routes.get(route.index()).map(|row| row.component)?,
    };
    let props = t.props_of(comp)?;
    let root = Root {
        record,
        now: Record::clock_of(record.now),
        query_mask: crate::eval::QueryMask::NONE,
    };
    let mut budget = Budget::with_limits(MAX_VIEW_STEPS, plan.limits());
    let mut out = Vec::with_capacity(props.len());
    for (pos, prop) in props.iter().enumerate() {
        if matches!(prop.ty, PropType::Value(_)) {
            let val = prop_value(t, on, pos, &root, &mut budget).ok()?;
            let pos_u32 = u32::try_from(pos).ok()?;
            out.push((pos_u32, val));
        }
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::arithmetic_side_effects)]
mod tests {
    use primer_plan::{
        Arm, Builder, ElementAt, EngineValue, FollowRef, MadeFollowPart, MadeObject, Place, Presentation, Provides, RegionKind, Seat,
    };

    use super::*;
    use crate::load_plan;

    #[test]
    fn fits_and_measured_count_follow_motions() {
        let mut b = Builder::new("app", "follow-motions-size", 1);
        let boolean = b.boolean();
        let page = b.component("Page");
        b.own_slot(page, "active", boolean, |e| {
            e.boolean(false);
        });
        let holder = b.object(page, "holder");
        let card_obj = b.object(page, "card");
        let r0 = b.region(
            page,
            RegionKind::If,
            holder,
            |e| {
                e.own(0);
            },
            &[Arm::Created(card_obj)],
        );
        b.seat(r0, Seat { after: None, order: 0 });
        let arm_id = ArmId(0);
        let card = b.element(
            page,
            ElementAt::Arm(arm_id),
            &[
                MadeObject { kind: 409, parent: None, object: Some(card_obj), constants: &[] },
                MadeObject { kind: 60007, parent: Some(0), object: None, constants: &[] },
            ],
        );
        let follows_len = 25usize;
        for _ in 0..follows_len {
            b.follow(
                page,
                Some(arm_id),
                &[
                    MadeFollowPart { kind: 31, constants: &[(55, EngineValue::Unsigned(1000))] },
                    MadeFollowPart { kind: 60006, constants: &[(60040, EngineValue::Number(80.0))] },
                ],
                0,
                &[FollowRef::Made { element: card, position: 0 }],
                FollowRef::Made { element: card, position: 1 },
            );
        }
        let route = b.route("page", page, Presentation::Push);
        let open = b.action("open", &[], &[], |e| {
            e.go(route, false);
        });
        let entry = b.entry(open, &[]);
        b.entry_on_event(entry, Place::Client, "go");

        let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
        let state = ComponentView {
            slots: vec![Value::Bool(false)],
            props: vec![],
            item: None,
            written: vec![],
            inputs: vec![],
            showing: vec![None],
            made: vec![None],
            made_with: None,
            exit_defs: vec![],
            follow_defs: vec![],
            follow_motions: vec![None; follows_len],
            motion_defs: vec![],
            live_motions: vec![],
            carry_easing: None,
            carry_defs: None,
            shared_defs: vec![],
            fresh: false,
        };

        // Exact size is: 1 (instance) + 1 (bool slot) + 25 (follow_motions) + 1 (region) = 28.
        let expected_size = 28u32;
        let mut work = Work { done: 0, limit: MAX_SETTLE_WORK };
        assert_eq!(fits(&plan, page, &state, None, &[], &[], None, false, expected_size, 1, &mut work), Some((expected_size, 0)));
        assert!(work.done > follows_len as u32, "fits must charge work for follow_motions: {}", work.done);

        let mut work_tight = Work { done: 0, limit: MAX_SETTLE_WORK };
        assert_eq!(fits(&plan, page, &state, None, &[], &[], None, false, expected_size - 1, 1, &mut work_tight), None);

        // `measured` must count `follow_motions.len()` against both `budget` and `MAX_VIEW_SIZE`.
        let no_nested: &[Nested] = &[];
        let mut exact_budget = Budget::with(expected_size);
        assert!(measured([(&state, no_nested)], &mut exact_budget).is_ok());
        let mut short_budget = Budget::with(expected_size - 1);
        assert!(measured([(&state, no_nested)], &mut short_budget).is_err());

        let mut huge_state = state;
        huge_state.follow_motions = vec![None; MAX_VIEW_SIZE as usize];
        let mut generous_budget = Budget::with(MAX_VIEW_SIZE.saturating_mul(2));
        assert!(measured([(&huge_state, no_nested)], &mut generous_budget).is_err());
    }

    #[test]
    fn fits_and_measured_count_live_motions() {
        use primer_plan::{MadeMotionPart, MotionTarget};

        let mut b = Builder::new("app", "live-motions-size", 1);
        let boolean = b.boolean();
        let page = b.component("Page");
        b.own_slot(page, "active", boolean, |e| {
            e.boolean(false);
        });
        let holder = b.object(page, "holder");
        let card_obj = b.object(page, "card");
        let r0 = b.region(
            page,
            RegionKind::If,
            holder,
            |e| {
                e.own(0);
            },
            &[Arm::Created(card_obj)],
        );
        b.seat(r0, Seat { after: None, order: 0 });
        let arm_id = ArmId(0);
        let card = b.element(
            page,
            ElementAt::Arm(arm_id),
            &[MadeObject { kind: 409, parent: None, object: Some(card_obj), constants: &[] }],
        );
        let motions_len = 25usize;
        for _ in 0..motions_len {
            b.motion(
                page,
                Some(arm_id),
                &[MadeMotionPart { kind: 53, constants: &[] }],
                0,
                &[MotionTarget::Made { element: card, position: 0 }],
                &[],
                false,
            );
        }
        let route = b.route("page", page, Presentation::Push);
        let open = b.action("open", &[], &[], |e| {
            e.go(route, false);
        });
        let entry = b.entry(open, &[]);
        b.entry_on_event(entry, Place::Client, "go");

        let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
        let state = ComponentView {
            slots: vec![Value::Bool(false)],
            props: vec![],
            item: None,
            written: vec![],
            inputs: vec![],
            showing: vec![None],
            made: vec![None],
            made_with: None,
            exit_defs: vec![],
            follow_defs: vec![],
            follow_motions: vec![],
            motion_defs: vec![],
            live_motions: vec![None; motions_len],
            carry_easing: None,
            carry_defs: None,
            shared_defs: vec![],
            fresh: false,
        };

        // Exact size is: 1 (instance) + 1 (bool slot) + 25 (live_motions) + 1 (region) = 28.
        let expected_size = 28u32;
        let mut work = Work { done: 0, limit: MAX_SETTLE_WORK };
        assert_eq!(fits(&plan, page, &state, None, &[], &[], None, false, expected_size, 1, &mut work), Some((expected_size, 0)));
        assert!(work.done > motions_len as u32, "fits must charge work for live_motions: {}", work.done);

        let mut work_tight = Work { done: 0, limit: MAX_SETTLE_WORK };
        assert_eq!(fits(&plan, page, &state, None, &[], &[], None, false, expected_size - 1, 1, &mut work_tight), None);

        let no_nested: &[Nested] = &[];
        let mut exact_budget = Budget::with(expected_size);
        assert!(measured([(&state, no_nested)], &mut exact_budget).is_ok());
        let mut short_budget = Budget::with(expected_size - 1);
        assert!(measured([(&state, no_nested)], &mut short_budget).is_err());

        let mut huge_state = state;
        huge_state.live_motions = vec![None; MAX_VIEW_SIZE as usize];
        let mut generous_budget = Budget::with(MAX_VIEW_SIZE.saturating_mul(2));
        assert!(measured([(&huge_state, no_nested)], &mut generous_budget).is_err());
    }

    /// UNIV-8305 r5 P2 #2 + P2 #3: on `shared_surface = true`, parentless
    /// definitions created by concurrently pushed in-scene rows are emitted
    /// ONCE on the native page's bottom row, stored ONLY on `bottom_state`
    /// (zero duplication onto in-scene rows), and settle cleanly for both
    /// presented and leaving in-scene rows without growing view size.
    #[test]
    fn shared_surface_in_scene_defs_stay_single_copy_and_settle_tight() {
        use primer_plan::{Builder, Does, ElementAt, MadeMotionPart, MadeObject, MotionTarget, ObjectId, Place, Presentation, Provides, Seat};
        use crate::{Counts, Event, EventKind, Held, Known, KnownFact, KnownItem, Moment, RecordId, Side, Trigger, begin, load_plan, step};

        let mut b = Builder::new("app", "shared-defs-tight", 1);
        let home = b.component("Home");
        let home_root = b.object(home, "home_root");
        b.element(
            home,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[MadeObject { kind: 409, parent: None, object: Some(home_root), constants: &[] }],
        );

        let detail = b.component("Detail");
        let p_pop = b.action_prop(detail, "on_pop", &[]);
        let detail_root = b.object(detail, "detail_root");
        let detail_el = b.element(
            detail,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[
                MadeObject { kind: 409, parent: None, object: Some(detail_root), constants: &[] },
                MadeObject { kind: 28, parent: None, object: None, constants: &[] },
            ],
        );
        b.motion(
            detail,
            None,
            &[MadeMotionPart { kind: 53, constants: &[] }],
            0,
            &[MotionTarget::Made { element: detail_el, position: 0 }],
            &[],
            false,
        );

        let r_home = b.route("home", home, Presentation::Cover);
        let r_detail = b.route("detail", detail, Presentation::None);
        let open = b.action("open", &[], &[], |e| {
            e.go(r_home, false);
            e.go(r_detail, false);
            e.go(r_detail, false);
        });
        let pop_one = b.action("pop_one", &[], &[], |e| {
            e.back();
        });
        b.fill_action(r_detail, p_pop, pop_one, &[]);
        let h_pop = b.on(detail, detail_root, "tap", &[], Does::Prop(p_pop), &[]);
        let entry = b.entry(open, &[]);
        b.entry_on_event(entry, Place::Client, "go");

        let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
        let mut known = Known::start(plan.tables()).expect("known");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact { fact, value: Value::Bool(true), changed: Moment(0), became_true: Some(Moment(0)) });
        }
        let trigger = Trigger::Event { name: "go".to_owned(), fields: vec![] };
        let begun = begin(&plan, &Counts::new(&plan), &known, &Held::default(), entry, &trigger, Side::Client, Moment(0), RecordId(1), None).expect("begin");
        let start_ev = Event { now: Moment(0), side: Side::Client, plan: plan.name(), generation: begun.record.generation(), kind: begun.event.kind };
        let res = step(&plan, begun.record, View { shared_surface: true, ..View::default() }, start_ev);
        assert_eq!(res.record.ended(), None);
        assert_eq!(res.view.instances.len(), 3, "Home + 2 concurrently pushed in-scene Details");

        let detail1_inst = res.view.instances[1].instance;
        let home_state = res.view.instances[0].state.as_ref().expect("Home state");
        assert_eq!(home_state.shared_defs.len(), 1, "exactly 1 shared_def pooled on Home");
        assert_eq!(home_state.motion_defs.len(), 1, "exactly 1 motion_def pooled on Home");
        for idx in [1usize, 2] {
            let st = res.view.instances[idx].state.as_ref().expect("Detail state");
            assert!(st.shared_defs.is_empty() && st.motion_defs.is_empty(), "in-scene row {idx} keeps empty def tables");
            assert_eq!(st.live_motions[0].as_ref().unwrap().def_base, home_state.motion_defs[0].1);
        }

        // Only ONE parentless Create per def across ALL effects in the step (kept in detail1's
        // batch in strictly ascending ID order; detail2 reuses them with zero duplicates).
        let shared_id = home_state.shared_defs[0].1;
        let motion_base = home_state.motion_defs[0].1;
        let parentless_creates: Vec<(Instance, u64)> = res
            .effects
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } => Some(writes.iter().filter_map(move |w| match w {
                    Write::Create { id, parent: None, .. } => Some((*instance, *id)),
                    _ => None,
                })),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(
            parentless_creates,
            vec![(detail1_inst, shared_id), (detail1_inst, motion_base)],
            "two concurrently pushed in-scene rows emit each parentless def ONCE: {parentless_creates:?}"
        );

        // Settle preserves the view without growing size.
        assert_eq!(settle(&plan, &res.record, res.view.clone()), res.view);

        // Pop the top Detail so it enters `view.left` with live_motions pointing at Home's motion_defs:
        // settle must ALSO preserve the leaving row in `view.left`!
        let home_inst = res.view.instances[0].instance;
        let top = res.view.instances[2].instance;
        let pop_ev = Event {
            now: Moment(10),
            side: Side::Client,
            plan: plan.name(),
            generation: res.record.generation(),
            kind: EventKind::Scene { instance: top, path: vec![], heard: crate::Heard::Handler(h_pop), values: vec![] },
        };
        let after_pop = step(&plan, res.record, res.view, pop_ev);
        assert_eq!(after_pop.view.instances.len(), 2);
        assert_eq!(after_pop.view.left.len(), 1);
        assert_eq!(after_pop.view.left[0].page_bottom, Some(home_inst));
        assert_eq!(settle(&plan, &after_pop.record, after_pop.view.clone()), after_pop.view);
    }

    /// UNIV-8305 r6 P2 #1: Stack entry 0 is always a native-page bottom
    /// regardless of presentation (matching `page::bottom`). Pushing two
    /// animated `Presentation::None` (in-scene) rows starting at stack entry 0
    /// pools defs on row 0 and preserves row 1's tree across `settle`.
    #[test]
    fn settle_treats_stack_entry_zero_with_in_scene_presentation_as_page_bottom() {
        use crate::{Counts, Event, Held, Known, KnownFact, KnownItem, Moment, RecordId, Side, Trigger, begin, step};
        use primer_plan::{Builder, ElementAt, MadeMotionPart, MadeObject, MotionTarget, ObjectId, Place, Presentation, Provides, Seat};

        let mut b = Builder::new("app", "in-scene-entry-zero-bottom", 1);
        let screen = b.component("Screen");
        let root_obj = b.object(screen, "root");
        let screen_el = b.element(
            screen,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[MadeObject { kind: 409, parent: None, object: Some(root_obj), constants: &[] }],
        );
        b.motion(
            screen,
            None,
            &[MadeMotionPart { kind: 53, constants: &[] }],
            0,
            &[MotionTarget::Made { element: screen_el, position: 0 }],
            &[],
            false,
        );
        let r_screen = b.route("screen", screen, Presentation::None);
        let open = b.action("open", &[], &[], |e| {
            e.go(r_screen, false);
            e.go(r_screen, false);
        });
        let entry = b.entry(open, &[]);
        b.entry_on_event(entry, Place::Client, "go");

        let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
        let mut known = Known::start(plan.tables()).expect("known");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact { fact, value: Value::Bool(true), changed: Moment(0), became_true: Some(Moment(0)) });
        }
        let trigger = Trigger::Event { name: "go".to_owned(), fields: vec![] };
        let begun = begin(&plan, &Counts::new(&plan), &known, &Held::default(), entry, &trigger, Side::Client, Moment(0), RecordId(1), None).expect("begin");
        let start_ev = Event { now: Moment(0), side: Side::Client, plan: plan.name(), generation: begun.record.generation(), kind: begun.event.kind };
        let res = step(&plan, begun.record, View { shared_surface: true, ..View::default() }, start_ev);
        assert_eq!(res.record.ended(), None);
        assert_eq!(res.view.instances.len(), 2);

        let row0 = res.view.instances[0].state.as_ref().expect("row 0 state");
        let row1 = res.view.instances[1].state.as_ref().expect("row 1 state");
        assert_eq!(row0.motion_defs.len(), 1, "entry 0 owns the shared page's motion_defs");
        assert!(row1.motion_defs.is_empty(), "row 1 keeps empty motion_defs");
        assert_eq!(row1.live_motions[0].as_ref().unwrap().def_base, row0.motion_defs[0].1);

        let settled = settle(&plan, &res.record, res.view.clone());
        assert_eq!(settled, res.view, "settle must treat entry 0 as page bottom and preserve row 1's tree");
    }

    /// UNIV-8305 r6 P2 #2 + P2 #3:
    /// - On a two-page stack where Page 1 has its own follow (`FollowId(0)`)
    ///   and Page 2's popped in-scene `Detail2` has its own follow
    ///   (`FollowId(1)`) with NO live motions, `Left::page_bottom` resolves
    ///   Page 2 directly so `settle` preserves `Detail2`'s leaving tree instead
    ///   of picking Page 1's `follow_defs`.
    /// - A hostile leaving in-scene row with hundreds of thousands of `None`
    ///   entries in `live_motions`/`follow_motions` is rejected in O(1) without
    ///   bypassing `MAX_SETTLE_WORK`.
    #[test]
    fn settle_left_in_scene_follow_uses_owning_page_and_bounds_hostile_vectors() {
        use crate::{Counts, Event, EventKind, Held, Known, KnownFact, KnownItem, Moment, RecordId, Side, Trigger, begin, step};
        use primer_plan::{Builder, Does, ElementAt, FollowRef, MadeFollowPart, MadeObject, ObjectId, Place, Presentation, Provides, Seat};

        let mut b = Builder::new("app", "two-page-left-follow", 1);
        let page1 = b.component("Page1");
        let p1_root = b.object(page1, "root");
        let p1_el = b.element(
            page1,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[
                MadeObject { kind: 409, parent: None, object: Some(p1_root), constants: &[] },
                MadeObject { kind: 60007, parent: Some(0), object: None, constants: &[] },
            ],
        );
        b.follow(
            page1,
            None,
            &[
                MadeFollowPart { kind: 31, constants: &[(55, EngineValue::Unsigned(1000))] },
                MadeFollowPart { kind: 60006, constants: &[(60040, EngineValue::Number(80.0))] },
            ],
            0,
            &[FollowRef::Made { element: p1_el, position: 0 }],
            FollowRef::Made { element: p1_el, position: 1 },
        );

        let page2 = b.component("Page2");
        let p2_root = b.object(page2, "root");
        b.element(
            page2,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[MadeObject { kind: 409, parent: None, object: Some(p2_root), constants: &[] }],
        );

        let detail2 = b.component("Detail2");
        let d2_pop = b.action_prop(detail2, "pop", &[]);
        let d2_root = b.object(detail2, "root");
        let d2_el = b.element(
            detail2,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[
                MadeObject { kind: 409, parent: None, object: Some(d2_root), constants: &[] },
                MadeObject { kind: 60007, parent: Some(0), object: None, constants: &[] },
            ],
        );
        b.follow(
            detail2,
            None,
            &[
                MadeFollowPart { kind: 31, constants: &[(55, EngineValue::Unsigned(1000))] },
                MadeFollowPart { kind: 60006, constants: &[(60040, EngineValue::Number(120.0))] },
            ],
            0,
            &[FollowRef::Made { element: d2_el, position: 0 }],
            FollowRef::Made { element: d2_el, position: 1 },
        );

        let r_p1 = b.route("p1", page1, Presentation::Cover);
        let r_p2 = b.route("p2", page2, Presentation::Cover);
        let r_d2 = b.route("d2", detail2, Presentation::Fade);
        let open = b.action("open", &[], &[], |e| {
            e.go(r_p1, false);
            e.go(r_p2, false);
            e.go(r_d2, false);
        });
        let pop_one = b.action("pop_one", &[], &[], |e| {
            e.back();
        });
        b.fill_action(r_d2, d2_pop, pop_one, &[]);
        let h_pop = b.on(detail2, d2_root, "tap", &[], Does::Prop(d2_pop), &[]);
        let entry = b.entry(open, &[]);
        b.entry_on_event(entry, Place::Client, "go");

        let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
        let mut known = Known::start(plan.tables()).expect("known");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact { fact, value: Value::Bool(true), changed: Moment(0), became_true: Some(Moment(0)) });
        }
        let trigger = Trigger::Event { name: "go".to_owned(), fields: vec![] };
        let begun = begin(&plan, &Counts::new(&plan), &known, &Held::default(), entry, &trigger, Side::Client, Moment(0), RecordId(1), None).expect("begin");
        let start_ev = Event { now: Moment(0), side: Side::Client, plan: plan.name(), generation: begun.record.generation(), kind: begun.event.kind };
        let res = step(&plan, begun.record, View { shared_surface: true, ..View::default() }, start_ev);
        assert_eq!(res.record.ended(), None);
        assert_eq!(res.view.instances.len(), 3);
        let page2_inst = res.view.instances[1].instance;
        let detail2_inst = res.view.instances[2].instance;

        // Pop Detail2 so it enters `view.left` with `page_bottom == Some(page2_inst)`.
        let pop_ev = Event {
            now: Moment(10),
            side: Side::Client,
            plan: plan.name(),
            generation: res.record.generation(),
            kind: EventKind::Scene { instance: detail2_inst, path: vec![], heard: crate::Heard::Handler(h_pop), values: vec![] },
        };
        let after_pop = step(&plan, res.record, res.view, pop_ev);
        assert_eq!(after_pop.record.ended(), None);
        assert_eq!(after_pop.view.instances.len(), 2);
        assert_eq!(after_pop.view.left.len(), 1);
        assert_eq!(after_pop.view.left[0].page_bottom, Some(page2_inst), "Left tracks exact owning Page 2 bottom");
        assert!(after_pop.view.instances[0].state.as_ref().unwrap().follow_defs.len() == 1, "Page 1 holds FollowId(0)");
        assert!(after_pop.view.instances[1].state.as_ref().unwrap().follow_defs.len() == 1, "Page 2 holds FollowId(1)");
        assert!(after_pop.view.left[0].view.state.as_ref().unwrap().follow_defs.is_empty());
        assert!(after_pop.view.left[0].view.state.as_ref().unwrap().follow_motions[0].is_some());

        // P2 #2: settle must resolve Page 2's follow_defs and preserve Detail2 in `view.left`!
        let settled = settle(&plan, &after_pop.record, after_pop.view.clone());
        assert_eq!(settled, after_pop.view, "settle preserves Detail2 leaving row via owning Page 2 follow_defs");

        // P2 #3: Hostile leaving row with 200k `None` entries in live_motions & follow_motions
        // is rejected immediately with bounded metered work (never performs an unmetered scan).
        let mut hostile = after_pop.view.clone();
        let left_state = hostile.left[0].view.state.as_mut().unwrap();
        left_state.live_motions = vec![None; 200_000];
        left_state.follow_motions = vec![None; 200_000];
        let (settled_hostile, work_done) = settle_work(&plan, &after_pop.record, hostile);
        assert!(settled_hostile.left.is_empty(), "oversized hostile leaving row is rejected");
        assert!(work_done <= MAX_SETTLE_WORK && work_done < 1_000, "settle_work stayed O(1) bounded: {work_done}");
    }

    /// UNIV-8305 r7 P2 #2: Replacing a sole animated `Presentation::None`
    /// stack-entry-0 row (which is a native-page bottom with `page_bottom == None`,
    /// NOT an in-scene child of another page) must keep its own `motion_defs`
    /// when `Bindings::work_out` handles its `on_top: true -> false` transition
    /// in `view.left`, so `settle` preserves its leaving tree.
    #[test]
    fn replacing_sole_in_scene_entry_zero_row_preserves_leaving_tree_across_settle() {
        use crate::{Counts, Event, EventKind, Held, Known, KnownFact, KnownItem, Moment, RecordId, Side, Trigger, begin, step};
        use primer_plan::{Builder, Does, ElementAt, MadeMotionPart, MadeObject, MotionTarget, ObjectId, Place, Presentation, Provides, Seat};

        let mut b = Builder::new("app", "replace-sole-entry-zero-none", 1);
        let screen = b.component("Screen");
        let p_replace = b.action_prop(screen, "replace", &[]);
        let root_obj = b.object(screen, "root");
        let screen_el = b.element(
            screen,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[MadeObject { kind: 409, parent: None, object: Some(root_obj), constants: &[] }],
        );
        b.motion(
            screen,
            None,
            &[MadeMotionPart { kind: 53, constants: &[] }],
            0,
            &[MotionTarget::Made { element: screen_el, position: 0 }],
            &[],
            false,
        );
        let r_screen = b.route("screen", screen, Presentation::None);
        let open = b.action("open", &[], &[], |e| {
            e.go(r_screen, false);
        });
        let do_replace = b.action("do_replace", &[], &[], |e| {
            e.go(r_screen, true);
        });
        b.fill_action(r_screen, p_replace, do_replace, &[]);
        let h_replace = b.on(screen, root_obj, "tap", &[], Does::Prop(p_replace), &[]);
        let entry = b.entry(open, &[]);
        b.entry_on_event(entry, Place::Client, "go");

        let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
        let mut known = Known::start(plan.tables()).expect("known");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact { fact, value: Value::Bool(true), changed: Moment(0), became_true: Some(Moment(0)) });
        }
        let trigger = Trigger::Event { name: "go".to_owned(), fields: vec![] };
        let begun = begin(&plan, &Counts::new(&plan), &known, &Held::default(), entry, &trigger, Side::Client, Moment(0), RecordId(1), None).expect("begin");
        let start_ev = Event { now: Moment(0), side: Side::Client, plan: plan.name(), generation: begun.record.generation(), kind: begun.event.kind };
        let res = step(&plan, begun.record, View { shared_surface: true, ..View::default() }, start_ev);
        assert_eq!(res.record.ended(), None);
        assert_eq!(res.view.instances.len(), 1);
        let first_inst = res.view.instances[0].instance;

        // Mark row 0 as `on_top = true` (as `tell_places` does once mounted) so
        // replacing it runs the `view.left` `on_top: true -> false` branch in `work_out`.
        let place_ev = Event {
            now: Moment(5),
            side: Side::Client,
            plan: plan.name(),
            generation: res.record.generation(),
            kind: EventKind::Place {
                instance: first_inst,
                place: crate::Place { on_top: true, ..crate::Place::default() },
            },
        };
        let mounted = step(&plan, res.record, res.view, place_ev);
        assert_eq!(mounted.record.ended(), None);
        assert!(mounted.view.instances[0].place.on_top);

        // Replace the sole entry-0 `Presentation::None` row with a new instance.
        let replace_ev = Event {
            now: Moment(10),
            side: Side::Client,
            plan: plan.name(),
            generation: mounted.record.generation(),
            kind: EventKind::Scene { instance: first_inst, path: vec![], heard: crate::Heard::Handler(h_replace), values: vec![] },
        };
        let replaced = step(&plan, mounted.record, mounted.view, replace_ev);
        assert_eq!(replaced.record.ended(), None);
        assert_eq!(replaced.view.instances.len(), 1);
        assert_eq!(replaced.view.left.len(), 1);
        assert_eq!(replaced.view.left[0].page_bottom, None, "entry 0 is a native-page bottom, not an in-scene child");
        assert_eq!(
            replaced.view.left[0].view.state.as_ref().unwrap().motion_defs.len(),
            1,
            "entry-0 leaving row must retain its own motion_defs after work_out"
        );
        let settled = settle(&plan, &replaced.record, replaced.view.clone());
        assert_eq!(settled, replaced.view, "settle must preserve the replaced entry-0 leaving tree");
    }

    #[test]
    fn workspace_tool_limits_raise_reads_rows_and_value_size_while_mobile_stays_strict() {
        use crate::{Event, EventKind, Side, load_plan_with_limits, step};
        use primer_plan::limits::{MAX_READS, MAX_ROWS, MAX_VALUE_SIZE, PlanLimits};

        // 1. Reads: 40 reads rejected under Mobile (32), accepted under WorkspaceTool (64).
        let build_reads_plan = |read_count: usize| {
            let mut b = Builder::new("app", "reads-budget", 1);
            let num = b.number();
            let src = b.declare_source("fetch_metric", &[], Place::Client, num);
            for i in 0..read_count {
                b.read(&format!("r_{i}"), src, 0, |_| {});
            }
            let page = b.component("Page");
            let route = b.route("home", page, Presentation::Push);
            let open = b.action("open", &[], &[], |e| {
                e.go(route, false);
            });
            let entry = b.entry(open, &[]);
            b.entry_on_event(entry, Place::Client, "go");
            b.finish()
        };
        let provides = Provides::nothing().performing([("fetch_metric", Place::Client)]);
        let tables_40 = build_reads_plan(MAX_READS as usize + 8);
        assert!(
            load_plan_with_limits(tables_40.clone(), &provides, PlanLimits::mobile()).is_err(),
            "40 reads must be rejected under Mobile budget"
        );
        assert!(
            load_plan_with_limits(tables_40, &provides, PlanLimits::workspace_tool()).is_ok(),
            "40 reads must be admitted under WorkspaceTool budget"
        );
        let tables_65 = build_reads_plan(PlanLimits::workspace_tool().max_reads as usize + 1);
        assert!(
            load_plan_with_limits(tables_65, &provides, PlanLimits::workspace_tool()).is_err(),
            "65 reads must exceed WorkspaceTool max_reads (64)"
        );

        // 2. Runtime value size: 120_000-byte string rejected under Mobile (65_536),
        //    accepted under WorkspaceTool (262_144), and 270_000-byte string rejected under WorkspaceTool.
        let mut vb = Builder::new("app", "value-budget", 1);
        let text = vb.text();
        let slot = vb.slot("payload", text, |e| {
            e.text("");
        });
        let set = vb.action("set_payload", &[("v", text)], &[slot], |e| {
            e.param(0);
            e.store(slot);
        });
        let entry = vb.entry(set, &[]);
        vb.entry_on_event(entry, Place::Client, "load");
        let val_tables = vb.finish();

        let mobile_plan = load_plan_with_limits(val_tables.clone(), &Provides::nothing(), PlanLimits::mobile()).unwrap();
        let tool_plan = load_plan_with_limits(val_tables, &Provides::nothing(), PlanLimits::workspace_tool()).unwrap();

        let mid_str = "x".repeat((MAX_VALUE_SIZE as usize) + 40_000);
        let huge_str = "y".repeat((PlanLimits::workspace_tool().max_value_size as usize) + 1024);

        let mobile_rec = Record::new(&mobile_plan, RecordId(1)).unwrap();
        let mobile_res = step(
            &mobile_plan,
            mobile_rec,
            View::default(),
            Event {
                now: Moment(1),
                side: Side::Client,
                plan: mobile_plan.name(),
                generation: 0,
                kind: EventKind::Start { entry, fields: vec![Value::Text(mid_str.clone())] },
            },
        );
        assert!(
            mobile_res.record.entry().is_none(),
            "105KB value must be rejected by Mobile step admission"
        );
        assert_eq!(mobile_res.record.slot(slot), Some(&Value::Text(String::new())));

        let tool_rec = Record::new(&tool_plan, RecordId(1)).unwrap();
        let tool_res = step(
            &tool_plan,
            tool_rec,
            View::default(),
            Event {
                now: Moment(1),
                side: Side::Client,
                plan: tool_plan.name(),
                generation: 0,
                kind: EventKind::Start { entry, fields: vec![Value::Text(mid_str.clone())] },
            },
        );
        assert_eq!(tool_res.record.entry(), Some(entry));
        assert_eq!(tool_res.record.ended(), Some(crate::Ending::Finished));
        assert_eq!(tool_res.record.slot(slot), Some(&Value::Text(mid_str)));

        let tool_rec2 = Record::new(&tool_plan, RecordId(2)).unwrap();
        let over_res = step(
            &tool_plan,
            tool_rec2,
            View::default(),
            Event {
                now: Moment(1),
                side: Side::Client,
                plan: tool_plan.name(),
                generation: 0,
                kind: EventKind::Start { entry, fields: vec![Value::Text(huge_str)] },
            },
        );
        assert!(
            over_res.record.entry().is_none(),
            "value exceeding WorkspaceTool max_value_size must still be rejected"
        );

        // 3. Dynamic `for` rows: 300 items trips ViewLimit on Mobile (256), mounts cleanly on WorkspaceTool (1024).
        let mut fb = Builder::new("app", "rows-budget", 1);
        let num = fb.number();
        let list_num = fb.list(num);
        let rows_slot = fb.slot("items", list_num, |e| {
            e.list(0);
        });
        let row_comp = fb.component("Row");
        let page_comp = fb.component("Page");
        let items_prop = fb.value_prop(page_comp, "items", list_num);
        let holder = fb.object(page_comp, "list");
        let _r0 = fb.for_each(
            page_comp,
            holder,
            num,
            move |e| {
                e.prop(items_prop);
            },
            |e| {
                e.param(0);
            },
            Arm::Component(row_comp, &[]),
        );
        let route = fb.route("home", page_comp, Presentation::Push);
        fb.fill_value(route, items_prop, move |e| {
            e.slot(rows_slot);
        });
        let open = fb.action("open", &[("xs", list_num)], &[rows_slot], |e| {
            e.param(0);
            e.store(rows_slot);
            e.go(route, false);
        });
        let f_entry = fb.entry(open, &[]);
        fb.entry_on_event(f_entry, Place::Client, "go");
        let for_tables = fb.finish();

        let items_300: Vec<Value> = (0..(MAX_ROWS + 44))
            .map(|i| Value::number(f64::from(i)).unwrap())
            .collect();

        let m_plan = load_plan_with_limits(for_tables.clone(), &Provides::nothing(), PlanLimits::mobile()).unwrap();
        let m_rec = Record::new(&m_plan, RecordId(1)).unwrap();
        let m_res = step(
            &m_plan,
            m_rec,
            View::default(),
            Event {
                now: Moment(1),
                side: Side::Client,
                plan: m_plan.name(),
                generation: 0,
                kind: EventKind::Start { entry: f_entry, fields: vec![Value::List(items_300.clone())] },
            },
        );
        assert!(
            m_res.record.ended().is_some(),
            "300 rows in `for` must fault under Mobile MAX_ROWS (256)"
        );

        let t_plan = load_plan_with_limits(for_tables, &Provides::nothing(), PlanLimits::workspace_tool()).unwrap();
        let t_rec = Record::new(&t_plan, RecordId(1)).unwrap();
        let t_res = step(
            &t_plan,
            t_rec,
            View::default(),
            Event {
                now: Moment(1),
                side: Side::Client,
                plan: t_plan.name(),
                generation: 0,
                kind: EventKind::Start { entry: f_entry, fields: vec![Value::List(items_300)] },
            },
        );
        assert_eq!(t_res.record.ended(), None, "300 rows in `for` must succeed under WorkspaceTool budget");
        assert_eq!(t_res.view.instances[0].nested.len(), (MAX_ROWS + 44) as usize);
    }

    #[test]
    fn workspace_tool_value_limit_covers_component_view_run_action_sends_structured_and_move_version() {
        use primer_plan::limits::PlanLimits;
        use primer_plan::{Builder, Place as PlanPlace, Provides, Value};

        use crate::event::{Event, EventKind, Side};
        use crate::known::{FactKnown, KnownFact, KnownItem};
        use crate::move_version::move_record;
        use crate::record::{Record, RecordId};
        use crate::state::State;
        use crate::step::step;
        use crate::transaction::run_action;
        use crate::load_plan_with_limits;

        let big_str = "z".repeat(100_000);

        // 1. `component_view` accepts a 100KB string prop under WorkspaceTool.
        let mut cvb = Builder::new("app", "cv-budget", 1);
        let text = cvb.text();
        let comp = cvb.component("Card");
        let label_prop = cvb.value_prop(comp, "label", text);
        let obj = cvb.object(comp, "lbl");
        cvb.bind(comp, obj, "text", move |e| {
            e.prop(label_prop);
        });
        let cv_plan = load_plan_with_limits(cvb.finish(), &Provides::nothing(), PlanLimits::workspace_tool()).unwrap();
        let (cv_state, _, _) = component_view(
            &cv_plan,
            comp,
            &[(0, Value::Text(big_str.clone()))],
            &[],
            Environment::default(),
            super::Place::default(),
        )
        .expect("100KB string prop must succeed in component_view under WorkspaceTool");
        assert_eq!(cv_state.props[0], Value::Text(big_str.clone()));

        // 2. `run_action` + structured list of 70,000 empty strings + told send with 100KB payload.
        let mut ab = Builder::new("app", "action-send-budget", 1);
        let t_text = ab.text();
        let t_list_text = ab.list(t_text);
        let list_slot = ab.slot("items", t_list_text, |e| {
            e.list(0);
        });
        let text_slot = ab.slot("note", t_text, |e| {
            e.text("");
        });
        let emit_ext = ab.declare_told("emit_big", &[("body", t_text)], PlanPlace::Client);
        let store_list = ab.action("store_list", &[("xs", t_list_text)], &[list_slot], |e| {
            e.param(0);
            e.store(list_slot);
        });
        let store_and_send = ab.action("store_and_send", &[("s", t_text)], &[text_slot], move |e| {
            e.param(0);
            e.store(text_slot);
            e.param(0);
            e.send(emit_ext, 1);
        });
        let e_list = ab.entry(store_list, &[]);
        ab.entry_on_event(e_list, PlanPlace::Client, "load_list");
        let e_send = ab.entry(store_and_send, &[]);
        ab.entry_on_event(e_send, PlanPlace::Client, "send_big");
        let ab_tables = ab.finish();
        let ab_provides = Provides::nothing().performing([("emit_big", PlanPlace::Client)]);
        let ab_plan = load_plan_with_limits(ab_tables, &ab_provides, PlanLimits::workspace_tool()).unwrap();

        let mut st = State::new(&ab_plan).unwrap();
        let outcome = run_action(&ab_plan, &mut st, store_and_send, vec![Value::Text(big_str.clone())])
            .expect("run_action with 100KB arg + told send must succeed under WorkspaceTool");
        assert_eq!(outcome.writes.len(), 1);
        assert_eq!(outcome.requests.len(), 1);

        let list_70k = Value::List(vec![Value::Text(String::new()); 70_000]);
        let list_rec = Record::new(&ab_plan, RecordId(10)).unwrap();
        let list_res = step(
            &ab_plan,
            list_rec,
            View::default(),
            Event {
                now: Moment(1),
                side: Side::Client,
                plan: ab_plan.name(),
                generation: 0,
                kind: EventKind::Start { entry: e_list, fields: vec![list_70k.clone()] },
            },
        );
        assert_eq!(list_res.record.ended(), Some(crate::Ending::Finished));
        assert_eq!(list_res.record.slot(list_slot), Some(&list_70k));

        // 3. Large 100KB facts survive `move_record` AND `Arrive` (`given_back`/`resized`) under WorkspaceTool.
        let mut fb = Builder::new("app", "fact-move-budget", 1);
        let f_text = fb.text();
        let f_bool = fb.boolean();
        let non_holder_fact = fb.fact("big_note", f_text, Value::Text(String::new()));
        let holder_fact = fb.fact("device_blob", f_text, Value::Text(String::new()));
        fb.fact_holder(holder_fact);
        let ready_slot = fb.slot("ready", f_bool, |e| {
            e.boolean(false);
        });
        let start_act = fb.action("start", &[], &[ready_slot], |e| {
            e.boolean(true);
            e.store(ready_slot);
        });
        let noop_act = fb.action("noop", &[], &[], |_| {});
        fb.task(
            "wait_later",
            move |e| {
                e.slot(ready_slot);
            },
            primer_plan::TaskSchedule::After(60_000),
            noop_act,
        );
        let f_entry = fb.entry(start_act, &[]);
        fb.entry_on_event(f_entry, PlanPlace::Server, "open");
        let f_tables = fb.finish();
        let f_plan = load_plan_with_limits(f_tables, &Provides::nothing(), PlanLimits::workspace_tool()).unwrap();

        let rec = Record::new(&f_plan, RecordId(20)).unwrap();
        let started = step(
            &f_plan,
            rec,
            View::default(),
            Event {
                now: Moment(1),
                side: Side::Server,
                plan: f_plan.name(),
                generation: 0,
                kind: EventKind::Start { entry: f_entry, fields: vec![] },
            },
        );
        assert!(started.record.entry().is_some());
        assert_eq!(started.record.ended(), None);
        let started = step(
            &f_plan,
            started.record,
            started.view,
            Event {
                now: Moment(2),
                side: Side::Server,
                plan: f_plan.name(),
                generation: 0,
                kind: EventKind::Known {
                    items: vec![
                        KnownItem::Fact {
                            fact: KnownFact::Fact(non_holder_fact),
                            value: Value::Text(big_str.clone()),
                            changed: Moment(2),
                            became_true: None,
                        },
                        KnownItem::Fact {
                            fact: KnownFact::Fact(holder_fact),
                            value: Value::Text(big_str.clone()),
                            changed: Moment(2),
                            became_true: None,
                        },
                    ],
                },
            },
        );
        assert_eq!(
            started.record.known().fact(KnownFact::Fact(non_holder_fact)).map(|f| &f.value),
            Some(&Value::Text(big_str.clone())),
            "100KB fact must be recorded by Known event under WorkspaceTool"
        );
        let moved = move_record(&f_plan, &f_plan, &started.record, Moment(4))
            .expect("move_record must preserve 100KB facts under WorkspaceTool");
        assert_eq!(
            moved.record.known().fact(KnownFact::Fact(non_holder_fact)),
            Some(&FactKnown {
                value: Value::Text(big_str.clone()),
                changed: Some(Moment(2)),
                became_true: None,
            }),
            "100KB non-holder fact must survive version move under WorkspaceTool"
        );
        // `Arrive` on server gives back client-held `holder_fact` (100KB) via `Known::given_back`/`resized`.
        let arrived = step(
            &f_plan,
            moved.record,
            View::default(),
            Event {
                now: Moment(5),
                side: Side::Server,
                plan: f_plan.name(),
                generation: 1,
                kind: EventKind::Arrive { items: vec![], given: vec![] },
            },
        );
        assert_eq!(
            arrived.record.known().fact(KnownFact::Fact(non_holder_fact)).map(|f| &f.value),
            Some(&Value::Text(big_str)),
            "Arrive must resize 100KB holder-owned fact cleanly under WorkspaceTool"
        );
        assert_eq!(
            arrived.record.known().fact(KnownFact::Fact(holder_fact)).map(|f| &f.value),
            Some(&Value::Text(String::new())),
            "Arrive on server must reset holder-owned fact back to its starting value"
        );
    }
}
