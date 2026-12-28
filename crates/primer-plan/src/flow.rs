//! The rows of the flow: components, the routes that present them, the
//! handlers on them, and the entries that start a record and the exits that
//! end it.
//!
//! Each holds only what the machine reads. A component has its props, its
//! own slots, its own actions, its bindings, its regions (with their arms and
//! what an arm gives the props of a component it instances), its animator
//! and script inputs, and its `engine_events` rows.

use crate::ids::{
    ActionId, ArgumentId, ArmId, ArmPropId, BindingId, ComponentActionId, ComponentId, DataId, EngineEventId,
    EntryId, EntryWaitReadId, EventArgumentId, ExitConstantId, ExitId, ExitObjectId, ExitTargetId, FactId, HandedId, HandlerId, InputId, ObjectId, OwnSlotId, PropId, ReadId, RegionId,
    DetentId, PathParamId, RouteId, RoutePropId, Rows, SlotId, StackPropId, StackRouteId, StrId, SwipeControlId, SwipeSideId,
    TaskId, TypeId, ElementId, ElementObjectId, ConstantId, SiteConstantId, FaceSlotId, FollowConstantId, FollowPartId, FollowTargetId,
    MotionConstantId, MotionInputId, MotionPartId, MotionTargetId, MotionTriggerId,
};
use crate::instr::Code;
use crate::property::ValueKind;
use crate::scene::PresentationTiming;
use crate::tables::Place;

/// Authored static `status-bar=` appearance on a component's root view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatusBarAppearance {
    /// Automatic contrast ink derived from root `color-scheme`, opaque backdrop
    /// luminance, or device `env(dark)`.
    #[default]
    Auto,
    /// White/light ink, visible.
    LightContent,
    /// Dark/black ink, visible.
    DarkContent,
    /// Status bar hidden (fade-out on iOS & Play; transient swipe-reveal on Android).
    Hidden,
}

impl StatusBarAppearance {
    pub const ALL: [Self; 4] = [Self::Auto, Self::LightContent, Self::DarkContent, Self::Hidden];

    /// Parses the authored Primer word (`"auto"`, `"light-content"`,
    /// `"dark-content"`, `"hidden"`), returning `None` for unrecognized text.
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "auto" => Some(Self::Auto),
            "light-content" => Some(Self::LightContent),
            "dark-content" => Some(Self::DarkContent),
            "hidden" => Some(Self::Hidden),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::LightContent => "light-content",
            Self::DarkContent => "dark-content",
            Self::Hidden => "hidden",
        }
    }
}

/// Authored static `home-bar=` appearance on a component's root view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HomeBarAppearance {
    /// Automatic contrast ink (Android & Editor/Play; dynamic on iOS), visible.
    #[default]
    Auto,
    /// White/light pill ink (Android & Editor/Play; no-op on iOS), visible.
    LightContent,
    /// Dark/black pill ink (Android & Editor/Play; no-op on iOS), visible.
    DarkContent,
    /// iOS `prefersHomeIndicatorAutoHidden = true`; Android transient nav bar hide;
    /// Editor/Play hides/dims the home indicator pill.
    AutoHide,
}

impl HomeBarAppearance {
    pub const ALL: [Self; 4] = [Self::Auto, Self::LightContent, Self::DarkContent, Self::AutoHide];

    /// Parses the authored Primer word (`"auto"`, `"light-content"`,
    /// `"dark-content"`, `"auto-hide"`), returning `None` for unrecognized text.
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "auto" => Some(Self::Auto),
            "light-content" => Some(Self::LightContent),
            "dark-content" => Some(Self::DarkContent),
            "auto-hide" => Some(Self::AutoHide),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::LightContent => "light-content",
            Self::DarkContent => "dark-content",
            Self::AutoHide => "auto-hide",
        }
    }
}

/// Static `color-scheme=` authored on a component's root element, if any.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RootColorScheme {
    #[default]
    None,
    Light,
    Dark,
}

impl RootColorScheme {
    pub const ALL: [Self; 3] = [Self::None, Self::Light, Self::Dark];
}

/// Static system-bar metadata emitted for a component's root element.
/// Dynamic `status-bar=` / `home-bar=` expressions additionally emit host-state
/// `BindingRow` entries on the component's root object.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComponentSystemBars {
    pub status_bar: StatusBarAppearance,
    pub home_bar: HomeBarAppearance,
    pub root_color_scheme: RootColorScheme,
    /// Solid root `background-color` in light mode (`0xAARRGGBB`, `0` = none).
    pub root_backdrop_light: u32,
    /// Solid root `background-color` in dark mode (`0xAARRGGBB`, `0` = none).
    pub root_backdrop_dark: u32,
}

/// Resolved status-bar value asserted by `expect status-bar "<value>"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedStatusBar {
    LightContent,
    DarkContent,
    Hidden,
}

impl ResolvedStatusBar {
    pub const ALL: [Self; 3] = [Self::LightContent, Self::DarkContent, Self::Hidden];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LightContent => "light-content",
            Self::DarkContent => "dark-content",
            Self::Hidden => "hidden",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "light-content" => Some(Self::LightContent),
            "dark-content" => Some(Self::DarkContent),
            "hidden" => Some(Self::Hidden),
            _ => None,
        }
    }
}

/// Resolved home-bar value asserted by `expect home-bar "<value>"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedHomeBar {
    LightContent,
    DarkContent,
    AutoHide,
}

impl ResolvedHomeBar {
    pub const ALL: [Self; 3] = [Self::LightContent, Self::DarkContent, Self::AutoHide];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LightContent => "light-content",
            Self::DarkContent => "dark-content",
            Self::AutoHide => "auto-hide",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "light-content" => Some(Self::LightContent),
            "dark-content" => Some(Self::DarkContent),
            "auto-hide" => Some(Self::AutoHide),
            _ => None,
        }
    }
}

/// Effective per-presentation status bar and home/navigation bar appearance
/// consumed identically by Editor Canvas, Play, Recordings, iOS, and Android.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedSystemBars {
    /// `true` => white/light ink; `false` => dark/black ink.
    pub status_light_ink: bool,
    /// `true` => status bar shown; `false` => status bar hidden.
    pub status_visible: bool,
    /// `true` => white/light pill ink; `false` => dark/black pill ink (no-op on iOS).
    pub home_light_ink: bool,
    /// `true` => iOS `prefersHomeIndicatorAutoHidden` / Android transient nav bar / Editor hidden pill.
    pub home_auto_hide: bool,
}

impl ResolvedSystemBars {
    /// Canonical resolved status-bar state for test assertions.
    pub const fn status(self) -> ResolvedStatusBar {
        if !self.status_visible {
            ResolvedStatusBar::Hidden
        } else if self.status_light_ink {
            ResolvedStatusBar::LightContent
        } else {
            ResolvedStatusBar::DarkContent
        }
    }

    /// Canonical resolved home-bar state for test assertions.
    pub const fn home(self) -> ResolvedHomeBar {
        if self.home_auto_hide {
            ResolvedHomeBar::AutoHide
        } else if self.home_light_ink {
            ResolvedHomeBar::LightContent
        } else {
            ResolvedHomeBar::DarkContent
        }
    }
}

/// Returns `true` when white ink achieves higher or equal WCAG 2.1 contrast
/// against `argb` (`0xAARRGGBB`) than black ink (relative luminance <= ~0.1791).
/// Matches `ExperienceShellPalette.swift` (`nuxieContrastWithWhite >= nuxieContrastWithBlack`).
pub fn prefers_light_ink_on_argb(argb: u32) -> bool {
    fn linearize(channel: u8) -> f64 {
        let s = f64::from(channel) / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    }
    let r = ((argb >> 16) & 0xff) as u8;
    let g = ((argb >> 8) & 0xff) as u8;
    let b = (argb & 0xff) as u8;
    let lum = 0.2126 * linearize(r) + 0.7152 * linearize(g) + 0.0722 * linearize(b);
    let contrast_white = 1.05 / (lum + 0.05);
    let contrast_black = (lum + 0.05) / 0.05;
    contrast_white >= contrast_black
}

impl ComponentSystemBars {
    /// Resolves effective system bar appearance from static metadata, optional
    /// runtime-bound `status-bar` / `home-bar` strings, component `canvas`,
    /// device `env_dark`, and sheet presentation state.
    pub fn resolve(
        &self,
        status_override: Option<&str>,
        home_override: Option<&str>,
        canvas: u32,
        env_dark: bool,
        is_sheet: bool,
    ) -> ResolvedSystemBars {
        let auto_light_ink = self.auto_light_ink(canvas, env_dark);
        let status_spec = status_override
            .map(|word| StatusBarAppearance::parse(word).unwrap_or(StatusBarAppearance::Auto))
            .unwrap_or(self.status_bar);
        let home_spec = home_override
            .map(|word| HomeBarAppearance::parse(word).unwrap_or(HomeBarAppearance::Auto))
            .unwrap_or(self.home_bar);

        let (status_light_ink, status_visible) = if is_sheet {
            // Sheet presentations sit below a dimmed backing card; the host
            // owns the top status bar in light ink and sheets never hide it.
            (true, true)
        } else {
            match status_spec {
                StatusBarAppearance::Auto => (auto_light_ink, true),
                StatusBarAppearance::LightContent => (true, true),
                StatusBarAppearance::DarkContent => (false, true),
                StatusBarAppearance::Hidden => (auto_light_ink, false),
            }
        };

        let (home_light_ink, home_auto_hide) = match home_spec {
            HomeBarAppearance::Auto => (auto_light_ink, false),
            HomeBarAppearance::LightContent => (true, false),
            HomeBarAppearance::DarkContent => (false, false),
            HomeBarAppearance::AutoHide => (auto_light_ink, true),
        };

        ResolvedSystemBars { status_light_ink, status_visible, home_light_ink, home_auto_hide }
    }

    fn auto_light_ink(&self, canvas: u32, env_dark: bool) -> bool {
        match self.root_color_scheme {
            RootColorScheme::Dark => return true,
            RootColorScheme::Light => return false,
            RootColorScheme::None => {}
        }
        let backdrop = if env_dark { self.root_backdrop_dark } else { self.root_backdrop_light };
        let backdrop_alpha = (backdrop >> 24) & 0xff;
        let canvas_alpha = (canvas >> 24) & 0xff;
        if backdrop_alpha == 255 {
            return prefers_light_ink_on_argb(backdrop);
        }
        if backdrop_alpha > 0 && canvas_alpha == 255 {
            let composited = composite_over_opaque_argb(backdrop, canvas);
            return prefers_light_ink_on_argb(composited);
        }
        if backdrop_alpha == 0 && canvas_alpha == 255 {
            return prefers_light_ink_on_argb(canvas);
        }
        env_dark
    }
}

/// Source-over composites `src` (`0xAARRGGBB`) over an opaque `dst` (`0xFFRRGGBB`).
fn composite_over_opaque_argb(src: u32, dst: u32) -> u32 {
    let a = (src >> 24) & 0xff;
    let inv = 255 - a;
    let blend = |shift: u32| -> u32 {
        let s = (src >> shift) & 0xff;
        let d = (dst >> shift) & 0xff;
        (s * a + d * inv + 127) / 255
    };
    0xff00_0000 | (blend(16) << 16) | (blend(8) << 8) | blend(0)
}

/// A row of `components`: one component. Its props, own slots, own actions,
/// bindings, regions, inputs and engine events are ranges of their tables,
/// each row of which names it back.
#[derive(Clone, Debug, PartialEq)]
pub struct ComponentRow {
    pub name: StrId,
    pub props: Rows<PropId>,
    pub slots: Rows<OwnSlotId>,
    pub actions: Rows<ComponentActionId>,
    pub bindings: Rows<BindingId>,
    pub regions: Rows<RegionId>,
    pub inputs: Rows<InputId>,
    pub engine_events: Rows<EngineEventId>,
    /// How many objects its part of the scene pool holds. An object is
    /// named by its number below this; the scene pool is not in this crate.
    pub objects: u32,
    /// The object the component's scene hangs from.
    pub root: ObjectId,
    /// The color, 0xAARRGGBB, a host clears a surface to before it draws
    /// this component presented on it: CSS's `Canvas`. A use of the
    /// component inside another's view paints nothing behind it. 0, a
    /// clear surface, when the plan gives none.
    pub canvas: u32,
    /// System status-bar and home-bar appearance metadata authored on this
    /// component's root element.
    pub system_bars: ComponentSystemBars,
}

/// A prop's type: a value of a type, or an action taking the fields of a
/// shape as its arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropType {
    Value(TypeId),
    Action(TypeId),
}

/// A row of `props`: one prop of a component. Code in the component names
/// it by its position among the component's props.
#[derive(Clone, Debug, PartialEq)]
pub struct PropRow {
    pub component: ComponentId,
    pub name: StrId,
    pub ty: PropType,
}

/// A row of `component_slots`: one of a component's own slots. It lives in
/// the view, not the record. Code in the component names it by its position
/// among the component's slots.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnSlotRow {
    pub component: ComponentId,
    pub name: StrId,
    pub ty: TypeId,
    /// The starting value. It reads only the component's props and
    /// constants.
    pub start: Code,
}

/// A row of `component_actions`: a change to a component's own slots, run
/// by its handlers. It may call one of its component's action props, which
/// reaches the root action its route gave; it makes no other request.
#[derive(Clone, Debug, PartialEq)]
pub struct ComponentActionRow {
    pub component: ComponentId,
    pub name: StrId,
    /// A shape type whose fields are the parameters, in order.
    pub params: TypeId,
    pub body: Code,
}

/// When a binding is worked out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// When its inputs change: the machine writes it, in a `scene` effect.
    Changes,
    /// Every frame, because it reads a live value: the Drawing host writes
    /// it with the machine's evaluator and no step. The machine loads and
    /// checks such a row and never writes it.
    EveryFrame,
}

/// A row of `bindings`: a property of an object set from an expression.
#[derive(Clone, Debug, PartialEq)]
pub struct BindingRow {
    pub component: ComponentId,
    pub object: ObjectId,
    /// The property's key, from the string pool.
    pub key: StrId,
    /// Reads only the component's own slots, its props and constants.
    pub value: Code,
    pub when: When,
}

/// The kind of a region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionKind {
    /// Its subject is a boolean: the first arm shows while it is true, the
    /// second, if there is one, while it is false.
    If,
    /// As `If`, but the state under an arm is kept while it is hidden.
    Hidden,
    /// Its subject is a number: the arm at that position shows, and none
    /// when it is not a whole number below the count of arms.
    Match,
    /// Its subject is a list: one row of its one arm per item, mounted,
    /// removed and reordered by the item's key.
    For,
    /// A use of a component: no subject, and one arm, always a component,
    /// shown for as long as the instance above it lives. Nothing hides or
    /// resets it on its own.
    Use,
    /// Content passed into a component's `slot` (`children` in its view):
    /// no arms of its own, optional boolean subject (for `if cond` around
    /// `children`), seated on the created route. Renders the enclosing use
    /// site's `SlotFill` component directly in its holder, resetting whenever
    /// it stops showing.
    Children,
}

impl RegionKind {
    pub fn name(self) -> &'static str {
        match self {
            RegionKind::If => "if",
            RegionKind::Hidden => "hidden",
            RegionKind::Match => "match",
            RegionKind::For => "for",
            RegionKind::Use => "use",
            RegionKind::Children => "children",
        }
    }

    /// Whether the state under an arm is reset when it stops showing: the
    /// only pairing the loader accepts. A use's arm never stops showing on
    /// its own.
    pub fn resets(self) -> bool {
        !matches!(self, RegionKind::Hidden | RegionKind::Use)
    }
}

/// A row of `regions`: an `if`, its hidden form, a `match`, a `for` or a
/// use in a component's view.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionRow {
    pub component: ComponentId,
    pub kind: RegionKind,
    /// For every kind but a use (and never for one): reads only the
    /// component's own slots, its props and constants.
    pub subject: Option<Code>,
    /// For a `for` (and only for one), the key of one item: reads only the
    /// item, parameter 0, and constants.
    pub key: Option<Code>,
    /// For a `for` (and only for one), the type of one item of its list:
    /// what its key and its arm read as parameter 0, and what a row's kept
    /// item is checked against.
    pub item: Option<TypeId>,
    /// The object it controls: hidden in place, the list rows mount in, or
    /// the one a use's instance is shown in.
    pub object: ObjectId,
    /// Whether the state under an arm is reset when it stops showing, both
    /// what the engine holds and the own slots of the components inside:
    /// yes for `if`, `match` and `for` (a removed row), no for the hidden
    /// form and a use.
    pub reset: bool,
    pub arms: Rows<ArmId>,
    /// Where the content of its created arms sits among the created
    /// children of its object, the holder: present exactly when one of its
    /// arms is on the created route.
    pub seat: Option<Seat>,
}

/// What an arm shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shows {
    /// An object of the region's component: on the file's route shown and
    /// hidden in place, on the created route the first object of the
    /// element made at the arm.
    Object(ObjectId),
    /// An instance of a component, with one row per prop of it, in order.
    Component { component: ComponentId, props: Rows<ArmPropId> },
}

/// Content passed into a component's `slot` at a use site: a wholly-made
/// component whose props (`arm_props`) are evaluated in the caller's scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotFill {
    pub component: ComponentId,
    pub props: Rows<ArmPropId>,
}

/// A row of `arms`: one branch of a region, or a `for`'s row template.
#[derive(Clone, Debug, PartialEq)]
pub struct ArmRow {
    pub region: RegionId,
    /// How its content reaches the engine. The compiler decides it once.
    pub route: ArmRoute,
    pub shows: Shows,
    /// Constant properties the use site gives the shown component's root
    /// objects (`site_constants`). Empty for every arm that is not placed.
    pub site: Rows<SiteConstantId>,
    /// Content passed into the shown component's `slot`, when the arm shows a
    /// component and the use site wrote content beneath it.
    pub slot: Option<SlotFill>,
}

impl ArmRow {
    /// Whether this arm makes inline elements on the created route
    /// (`ArmRoute::Created` showing an object).
    pub fn is_created_object(&self) -> bool {
        self.route == ArmRoute::Created && matches!(self.shows, Shows::Object(_))
    }

    /// Whether this arm places a component instance in its parent on the
    /// created route (`ArmRoute::Created` showing a component).
    pub fn is_placed(&self) -> bool {
        self.route == ArmRoute::Created && matches!(self.shows, Shows::Component { .. })
    }
}

/// How an arm's content reaches the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArmRoute {
    /// The scene file holds it, hidden and shown in place.
    File,
    /// The machine makes it when the arm starts showing and drops it when
    /// the arm stops. An `if` or `match` arm that shows an object makes one
    /// element (`elements`) whose `at` is the arm; a `use`, `if` or `match`
    /// arm that shows a component places that component's wholly-made
    /// instance in its parent's holder. Its region has a seat.
    Created,
}

impl ArmRoute {
    pub fn name(self) -> &'static str {
        match self {
            ArmRoute::File => "file",
            ArmRoute::Created => "created",
        }
    }
}

/// Where made content sits among the created children of the object that
/// holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seat {
    /// The sibling it comes after that is not made by a seat: one the scene
    /// file holds, or an object of an element. None: first.
    pub after: Option<ObjectId>,
    /// Its order among the holder's created children: no two seats of one
    /// holder share it.
    pub order: u32,
}

/// When an element is made and dropped, and where it sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElementAt {
    /// The top of an arm's content on the created route: made when the arm
    /// starts showing, dropped when it stops, in its region's holder at its
    /// region's seat.
    Arm(ArmId),
    /// The top of content made when an instance of the component is made,
    /// dropped when the instance ends, in `holder` (an object the scene file
    /// holds) at `seat`.
    Instance { holder: ObjectId, seat: Seat },
    /// Under the object at `position` of an earlier element of the same
    /// component, made and dropped with it.
    Under { element: ElementId, position: u32 },
}

/// A row of `elements`: one authored element of created content. A
/// component's elements are rows next to each other, in view order, and
/// each element's objects are rows of `element_objects` right after the
/// previous element's.
#[derive(Clone, Debug, PartialEq)]
pub struct ElementRow {
    pub component: ComponentId,
    pub at: ElementAt,
    pub objects: Rows<ElementObjectId>,
}

/// A row of `element_objects`: one engine object of an element, in tree
/// order, parents first.
#[derive(Clone, Debug, PartialEq)]
pub struct ElementObjectRow {
    /// The engine's type key.
    pub kind: u16,
    /// Its parent, by position among the element's objects before it. None
    /// for the first object (whose parent is the element's place) or for an
    /// unnamed parentless definition object (such as a transition
    /// interpolator) at a later position.
    pub parent: Option<u32>,
    pub constants: Rows<ConstantId>,
    /// The plan's object this is, when the plan names it (a region's
    /// holder, a binding's, handler's or input's object, a seat's holder or
    /// sibling). No other row of the plan says an object is made.
    pub object: Option<ObjectId>,
}

/// A value of an engine property, as the engine's commands take it.
#[derive(Clone, Debug, PartialEq)]
pub enum EngineValue {
    Number(f32),
    Unsigned(u32),
    Bool(bool),
    /// 0xAARRGGBB.
    Color(u32),
    Text(StrId),
    Bytes(Vec<u8>),
    /// An object of the same element, by position.
    Object(u32),
    /// An asset of the scene file, by name.
    Asset(StrId),
}

/// A row of `constants`: a property an object is made with.
#[derive(Clone, Debug, PartialEq)]
pub struct ConstantRow {
    /// The engine's property key.
    pub property: u16,
    pub value: EngineValue,
}

/// A row of `binding_targets`: one engine property of a made object a
/// binding writes, its own object's or another made object's that follows
/// it. The rows are in order of binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingTargetRow {
    pub binding: BindingId,
    pub element: ElementId,
    /// The object's position among the element's objects.
    pub position: u32,
    /// The engine's property key.
    pub property: u16,
    pub kind: ValueKind,
}

/// A row of `site_constants`: a constant property a placed use gives an
/// object of one of the shown component's root elements, winning over the
/// component's own value for that property.
#[derive(Clone, Debug, PartialEq)]
pub struct SiteConstantRow {
    /// Which top-level root element (`ElementAt::Instance` or top-level
    /// `ElementAt::Arm` under `ObjectId(0)`) of the shown component, in root
    /// order.
    pub root: u32,
    /// The object's position among that root element's objects.
    pub position: u32,
    /// The engine's property key.
    pub property: u16,
    pub value: EngineValue,
}

/// A row of `site_targets`: one engine property of a placed child component's
/// root object that a binding of the parent component writes, winning over
/// the child component's own value for that property. The rows are in order
/// of binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SiteTargetRow {
    pub binding: BindingId,
    pub arm: ArmId,
    /// Which top-level root element (`ElementAt::Instance` or top-level
    /// `ElementAt::Arm` under `ObjectId(0)`) of the arm's shown component, in
    /// root order.
    pub root: u32,
    /// The object's position among that root element's objects.
    pub position: u32,
    /// The engine's property key.
    pub property: u16,
    pub kind: ValueKind,
}

/// A row of `exit_animations`: a one-shot command-made animation played when
/// `element` (an arm's root or a component's root made with its instance) is
/// dropped. Its definition objects live in `exit_objects` (created parentless
/// in order on the owning artboard) and its target objects in `exit_targets`
/// (each belonging to `element` or an element made under it, in target-slot
/// order). The rows are strictly ascending by `element`.
#[derive(Clone, Debug, PartialEq)]
pub struct ExitAnimationRow {
    pub element: ElementId,
    /// Position of the `LinearAnimation` among `objects`.
    pub definition: u32,
    pub objects: Rows<ExitObjectId>,
    pub targets: Rows<ExitTargetId>,
}

/// A row of `exit_objects`: one parentless engine object of an exit animation
/// definition, in creation order (interpolators before the keyframes that
/// reference them; `LinearAnimation`, then each `KeyedObject`, `KeyedProperty`
/// and `KeyFrame*`).
#[derive(Clone, Debug, PartialEq)]
pub struct ExitObjectRow {
    /// The engine's type key.
    pub kind: u16,
    pub constants: Rows<ExitConstantId>,
}

/// A row of `exit_targets`: one made object an exit animation keys, in the
/// slot order its `KeyedObject::objectId` rows index (`0..targets.len()`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitTargetRow {
    pub element: ElementId,
    /// The object's position among `element`'s objects.
    pub position: u32,
}

/// A row of `faces`: the faces a text whose face is worked out as the view
/// runs may switch to, as a write of its weight and slant chooses one
/// (`ValueKind::Face`).
#[derive(Clone, Debug, PartialEq)]
pub struct FaceRow {
    /// Its slots in `face_slots`, tiled in face order: upright ones first
    /// and then italic ones, each lightest first.
    pub slots: Rows<FaceSlotId>,
}

/// A row of `face_slots`: one face of a [`FaceRow`], with the weights it
/// draws (lightest first), whether it draws italic text, and its font
/// asset's name in the string pool (as `EngineValue::Asset` names an asset
/// of the scene file).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceSlotRow {
    pub weights: (f64, f64),
    pub italic: bool,
    pub asset: StrId,
}

impl crate::property::look::Weighed for FaceSlotRow {
    fn weights(&self) -> (f64, f64) {
        self.weights
    }

    fn italic(&self) -> bool {
        self.italic
    }
}

/// Where an engine object named by a command-route follow motion lives in its
/// component: loaded from the scene file, made by command, or the enclosing
/// route presentation's root progress source (`-primer-presentation`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowRef {
    /// An object of the scene file, resolved through `ComponentAddresses::objects`.
    File(ObjectId),
    /// The object at `position` among the objects of `element`.
    Made { element: ElementId, position: u32 },
    /// The enclosing route's presentation progress (`animation-timeline="-primer-presentation"`).
    /// Valid only for [`FollowRow::source`], never as a follow target.
    Presentation,
}

/// A row of `follows`: one command-route follow motion (`PlayFollow` /
/// `BindSource` / `End`) owned by `component`. Rows are in ascending order of
/// `component`.
#[derive(Clone, Debug, PartialEq)]
pub struct FollowRow {
    pub component: ComponentId,
    /// When this follow motion starts and ends: `None` for the life of the
    /// component instance, or `Some(arm)` for a follower inside an inline
    /// created arm.
    pub arm: Option<ArmId>,
    /// Parentless engine objects of this follow's `LinearAnimation` definition
    /// (`follow_parts`), in batch creation order.
    pub parts: Rows<FollowPartId>,
    /// Position within `parts` of the `LinearAnimation` part whose id is
    /// passed as `definition` to `PlayFollow`.
    pub animation: u32,
    /// Target objects (`follow_targets`) filling `PlayFollow`'s target slots,
    /// in slot order.
    pub targets: Rows<FollowTargetId>,
    /// The live follow source (`DragSource` or `ScrollConstraint`).
    pub source: FollowRef,
}

/// A row of `follow_parts`: one parentless engine object of a follow motion's
/// definition.
#[derive(Clone, Debug, PartialEq)]
pub struct FollowPartRow {
    /// The engine's type key.
    pub kind: u16,
    /// Constant properties set on this part (`follow_constants`), in order.
    /// `EngineValue::Object(pos)` names an earlier part at `pos` within the
    /// same `FollowRow`'s `parts` (such as an interpolator).
    pub constants: Rows<FollowConstantId>,
}

/// A row of `follow_targets`: one target slot of a follow motion's `PlayFollow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FollowTargetRow {
    pub target: FollowRef,
}

/// What a target slot of a command-route motion's `Play` / `Bind` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionTarget {
    /// An object of the scene file, resolved through `ComponentAddresses::objects`.
    File(ObjectId),
    /// The object at `position` among the objects of `element`.
    Made { element: ElementId, position: u32 },
    /// A definition part at `part` within the owning `MotionRow`'s `parts`
    /// (such as an `Event` targeted by a `KeyFrameCallback` cue).
    Part(u32),
}

/// A row of `motions`: one command-route time-based animation or animator
/// (`Play` / `Bind` / `Input` / `End`) owned by `component`. Rows are in
/// ascending order of `component`.
#[derive(Clone, Debug, PartialEq)]
pub struct MotionRow {
    pub component: ComponentId,
    /// When this motion starts and ends: `None` for the life of the component
    /// instance, or `Some(arm)` for a motion owned by an inline created arm.
    pub arm: Option<ArmId>,
    /// Parentless engine objects of this motion's definition (`motion_parts`),
    /// in batch creation order (`Event`s, interpolators, `LinearAnimation`s,
    /// `StateMachine` and its inputs/layers/states/transitions/fire-events).
    pub parts: Rows<MotionPartId>,
    /// Position within `parts` of the `StateMachine` (or `LinearAnimation`)
    /// passed as `definition` to `Play`.
    pub definition: u32,
    /// Target objects (`motion_targets`) filling `Play`'s target slots, in
    /// slot order. Slots whose element sits in a hidden created arm start empty
    /// (`None`) and are bound with `Bind` when that arm opens.
    pub targets: Rows<MotionTargetId>,
    /// Component `inputs` rows wired to `StateMachineNumber` input parts of
    /// this motion (`motion_inputs`).
    pub inputs: Rows<MotionInputId>,
    /// Component triggers wired to `StateMachineTrigger` parts of this motion
    /// (`motion_triggers`).
    pub triggers: Rows<MotionTriggerId>,
    /// Whether `parts` includes any `Event` parts (for `animationend=`,
    /// `animationcue=`, or `animator` state `enter=`). Placed instances with
    /// `has_events` tag their event names per live motion so sibling placed
    /// instances never collide on the shared artboard.
    pub has_events: bool,
}

/// A row of `motion_parts`: one parentless engine object of a command-route
/// motion's definition.
#[derive(Clone, Debug, PartialEq)]
pub struct MotionPartRow {
    /// The engine's type key.
    pub kind: u16,
    /// Constant properties set on this part (`motion_constants`), in order.
    /// `EngineValue::Object(pos)` names an earlier part at `pos` within the
    /// same `MotionRow`'s `parts` (an interpolator, `LinearAnimation`, or `Event`).
    pub constants: Rows<MotionConstantId>,
}

/// Engine type key for `KeyFrameHaptic` (`defs/nuxie/keyframe_haptic.json`).
pub const KEYFRAME_HAPTIC_TYPE_KEY: u16 = 60010;
/// Engine property key for `KeyFrameHaptic.durationMs` (`uint`, default `30`).
pub const KEYFRAME_HAPTIC_DURATION_MS_KEY: u16 = 60055;
/// Engine property key for `KeyFrameHaptic.intensity` (`double`, default `0.5`).
pub const KEYFRAME_HAPTIC_INTENSITY_KEY: u16 = 60056;
/// Engine property key for `LayoutCssStyle.hapticPrepare` (`bool`, default `false`).
pub const LAYOUT_CSS_STYLE_HAPTIC_PREPARE_KEY: u16 = 61114;

/// A row of `motion_targets`: one target slot of a command-route motion's
/// `Play` / `Bind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionTargetRow {
    pub target: MotionTarget,
}

/// A row of `motion_inputs`: binds one component `InputRow` to the
/// `StateMachineNumber` part at `part` within the owning `MotionRow`'s `parts`,
/// so changes to that input emit `Write::MotionInput` instead of `Write::Input`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionInputRow {
    pub input: InputId,
    /// Position within the owning `MotionRow`'s `parts`.
    pub part: u32,
}

/// A row of `motion_triggers`: binds a `(object, trigger)` fire instruction
/// (`Instr::Fire`) to the `StateMachineTrigger` part at `part` within the
/// owning `MotionRow`'s `parts`, so firing that trigger emits
/// `Write::MotionFire` instead of `Write::Fire`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionTriggerRow {
    pub object: ObjectId,
    pub trigger: StrId,
    /// Position within the owning `MotionRow`'s `parts`.
    pub part: u32,
}

/// A row of `object_arms`: an object of a component that sits beneath an
/// arm of an `if`, its hidden form or a `match` of the same component, and
/// the nearest such arm, which is on the file's route. An object beneath
/// no arm has no row, and neither has an object an element makes: the
/// element's place says which arm it sits beneath. While that
/// arm is not showing, the machine works out nothing that names the
/// object: its bindings and inputs are skipped, and a region it holds
/// shows no arm (a `for`, no rows). A host that works out a binding every
/// frame skips it the same way. An arm that shows an object has that
/// object's row naming it. The rows are in order of component, then
/// object, one at most per object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectArmRow {
    pub component: ComponentId,
    pub object: ObjectId,
    pub arm: ArmId,
}

/// A row of `arm_props`: what an arm gives one prop of the component it
/// instances.
#[derive(Clone, Debug, PartialEq)]
pub struct ArmPropRow {
    pub arm: ArmId,
    pub fill: ArmPropFill,
}

/// What an arm gives one prop of the component it instances.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArmPropFill {
    /// A value prop: code over the region's component's own slots and props
    /// and, in a `for`, the item (parameter 0) and its index (parameter 1).
    Value(Code),
    /// An action prop: what the region's component does (one of its own
    /// actions, or one of its action props), with these values handed ahead
    /// as its first arguments and the prop's arguments after them. The
    /// values are worked out over the instance above when the child calls,
    /// and in a `for` over the calling row's item and index as well.
    Action { does: Does, values: Rows<HandedId> },
}

/// A row of `handed`: one value an arm's action fill hands what the
/// region's component does. Reads only that component's own slots, its
/// props and constants and, in a `for`, the calling row's item (parameter
/// 0) and its index (parameter 1), as an arm's value does; stores and
/// requests nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct HandedRow {
    pub fill: ArmPropId,
    pub body: Code,
}

/// A row of `inputs`: a value the machine hands an animator or a script.
#[derive(Clone, Debug, PartialEq)]
pub struct InputRow {
    pub component: ComponentId,
    pub object: ObjectId,
    /// The input's name, from the string pool.
    pub input: StrId,
    pub ty: TypeId,
    /// Reads only the component's own slots, its props and constants.
    pub value: Code,
}

/// A row of `engine_events`: an engine event the plan asked to hear that is
/// not a touch on a handled object (a size changing, an animation
/// finishing, an animator arriving in a state), and what it does, as a
/// handler's.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineEventRow {
    pub component: ComponentId,
    pub object: ObjectId,
    /// The event's name, such as `finished`.
    pub event: StrId,
    /// A shape type whose fields are the values the event carries.
    pub values: TypeId,
    pub does: Does,
    /// One argument row per parameter of what it does, in order.
    pub arguments: Rows<EventArgumentId>,
}

/// A row of `event_arguments`: one argument an engine event hands what it
/// does. Reads as a handler's argument does.
#[derive(Clone, Debug, PartialEq)]
pub struct EventArgumentRow {
    pub event: EngineEventId,
    pub body: Code,
}

/// What a route gives one prop of its component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// A value prop: code over the root's slots, derives and what is known.
    Value(Code),
    /// An action prop: a root action, with these constants as its first
    /// arguments and the prop's arguments after them.
    Action { action: ActionId, leading: Rows<DataId> },
}

/// A row of `route_props`: what a route gives one prop. A route's rows are
/// one per prop of its component, in the props' order.
#[derive(Clone, Debug, PartialEq)]
pub struct RoutePropRow {
    pub route: RouteId,
    pub fill: Fill,
}

/// How a route is presented. The machine only carries it to the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    Push,
    Sheet,
    Cover,
    /// The presentations drawn inside the page beneath
    /// ([`Presentation::in_scene`]).
    Fade,
    None,
    Custom,
}

impl Presentation {
    pub const ALL: [Presentation; 6] = [
        Presentation::Push,
        Presentation::Sheet,
        Presentation::Cover,
        Presentation::Fade,
        Presentation::None,
        Presentation::Custom,
    ];

    /// The word the language uses.
    pub fn name(self) -> &'static str {
        match self {
            Presentation::Push => "push",
            Presentation::Sheet => "sheet",
            Presentation::Cover => "cover",
            Presentation::Fade => "fade",
            Presentation::None => "none",
            Presentation::Custom => "custom",
        }
    }

    /// Whether a component shown this way is drawn inside the page beneath
    /// it, as a row of that page, rather than in a native page of its own:
    /// true for `fade`, `none` and `custom`, false for `push`, `sheet` and
    /// `cover`. The one place this is written.
    pub fn in_scene(self) -> bool {
        match self {
            Presentation::Push | Presentation::Sheet | Presentation::Cover => false,
            Presentation::Fade | Presentation::None | Presentation::Custom => true,
        }
    }
}

/// A row of `routes`: a component the program can present.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteRow {
    pub name: StrId,
    pub component: ComponentId,
    pub presentation: Presentation,
    /// The action a `closed` runs once the component and everything above it
    /// have left, if any. It takes no parameters.
    pub close: Option<ActionId>,
    /// One row per prop of its component, in order.
    pub props: Rows<RoutePropId>,
}

/// The router: one root slot whose value is the stack of entries. A plan
/// with a router has no `routes`; it has `stack_routes`, one per route of
/// the router.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Router {
    /// The root slot that holds the stack. It starts empty, is part of the
    /// record and is not saved as the person goes.
    pub slot: SlotId,
    /// The type of a location, if the plan names one: a record of a route,
    /// its parameter values and a query, which `path` makes and an opened
    /// link's address is matched to. A value of this type is the router's
    /// own wherever a row declares it: a prop, a parameter, an argument
    /// ([`crate::Tables::location_type`]).
    pub location: Option<TypeId>,
    /// The row an address that matches no route's path names, if the
    /// table has one: a row of `stack_routes` whose path takes no
    /// parameters.
    pub notfound: Option<StackRouteId>,
    /// The `on` line that hears the event an address raises, if the root
    /// has one: an entry whose trigger is an event and whose action takes
    /// exactly one value, of the type `location` names.
    pub navigate: Option<EntryId>,
}

/// Which surface hosts a route row of the stack.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum RouteSurface {
    /// Runs on the Experience's target platform(s) (native on iOS/Android, or
    /// the customer's web app on `web:web`).
    #[default]
    Default = 0,
    /// Runs on Nuxie's hosted web runtime (`surface="web"`).
    Web = 1,
}

impl RouteSurface {
    pub const ALL: [RouteSurface; 2] = [RouteSurface::Default, RouteSurface::Web];

    pub fn name(self) -> &'static str {
        match self {
            RouteSurface::Default => "default",
            RouteSurface::Web => "web",
        }
    }
}

/// Which surface triggers an entry row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum EntrySurface {
    #[default]
    Client = 0,
    Server = 1,
    Web = 2,
}

impl EntrySurface {
    pub const ALL: [EntrySurface; 3] = [EntrySurface::Client, EntrySurface::Server, EntrySurface::Web];

    pub fn name(self) -> &'static str {
        match self {
            EntrySurface::Client => "client",
            EntrySurface::Server => "server",
            EntrySurface::Web => "web",
        }
    }
}

/// A row of `stack_routes`: one route of the router, its path, and the row
/// of the stack that shows an entry of it.
#[derive(Clone, Debug, PartialEq)]
pub struct StackRouteRow {
    /// The route's name, which an entry's route name reads.
    pub name: StrId,
    /// The path pattern as written, such as `/detail/:id`.
    pub path: StrId,
    /// The parameters' names, in the order the path writes them; at most
    /// [`crate::limits::MAX_ROUTE_PARAMS`].
    pub params: Rows<PathParamId>,
    /// The component an entry of this route shows.
    pub component: ComponentId,
    /// Push, sheet or cover, each a native page of its own; or fade, none
    /// or custom, drawn inside the page beneath it
    /// ([`Presentation::in_scene`]).
    pub presentation: Presentation,
    /// The heights a sheet may rest at; at most
    /// [`crate::limits::MAX_DETENTS`].
    pub detents: Rows<DetentId>,
    pub swipe: Swipe,
    /// One row per prop of its component, in order.
    pub props: Rows<StackPropId>,
    /// The row it is nested under, if any: an earlier row of this table.
    /// Only `open` reads it, putting the parent's page beneath this one's.
    pub parent: Option<StackRouteId>,
    /// Which of this row's parameters fills each of its parent's: one
    /// position among this row's own parameters per parameter of the
    /// parent, in the parent's order. Empty for a row nested under none.
    /// `open` hands a parent its values by these, never by name.
    pub fills: Vec<u8>,
    /// The root action (taking no parameters) run when a `custom` or `fade`
    /// presentation entering this row lands, if any.
    pub presentationend: Option<ActionId>,
    /// Explicit enter/exit timing for `custom` or `fade` presentations, if
    /// authored via `presentation-timing=`. `None` uses default timing
    /// (`400ms cubic-bezier(0.4, 0, 0.2, 1)`).
    pub timing: Option<PresentationTiming>,
    /// Which surface renders this route (`default` or `web`).
    pub surface: RouteSurface,
}

/// A row of `path_params`: one parameter of a route of the router.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathParamRow {
    pub route: StackRouteId,
    pub name: StrId,
}

/// A row of `detents`: one height a sheet of the stack may rest at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DetentRow {
    pub route: StackRouteId,
    pub detent: Detent,
}

/// A height a sheet may rest at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Detent {
    Medium,
    Large,
    /// A height in points, finite and above zero.
    Points(f64),
    /// A percent of the height available, above zero and at most 100.
    Percent(f64),
    FitContent,
}

impl Detent {
    /// The word the language uses, and the number for the two that have
    /// one.
    pub fn name(self) -> &'static str {
        match self {
            Detent::Medium => "medium",
            Detent::Large => "large",
            Detent::Points(_) => "points",
            Detent::Percent(_) => "percent",
            Detent::FitContent => "fit-content",
        }
    }
}

/// Interactive gesture mode for a `swipe=` control on an in-scene presentation
/// (`"custom"` or `"fade"`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwipeMode {
    /// Full-width horizontal swipe back (RTL-aware), yielding to inner
    /// horizontal scrollers with scroll room, sliders, canvases, and drags.
    #[default]
    ContentLeft,
    /// Leading-edge-only horizontal swipe back, taking precedence over
    /// non-captured inner horizontal scrollers.
    EdgeLeft,
    /// Downward drag-to-dismiss, yielding to vertical scrollers until at top.
    Down,
}

impl SwipeMode {
    pub const ALL: [SwipeMode; 3] = [SwipeMode::ContentLeft, SwipeMode::EdgeLeft, SwipeMode::Down];

    pub fn name(self) -> &'static str {
        match self {
            SwipeMode::ContentLeft => "content-left",
            SwipeMode::EdgeLeft => "edge-left",
            SwipeMode::Down => "down",
        }
    }
}

/// What a swipe gesture on a route of the stack does: not said, nothing, or a
/// press of the control with this id (and gesture mode for in-scene routes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swipe {
    Unsaid,
    None,
    Control { id: StrId, mode: SwipeMode },
}

impl Swipe {
    pub fn control_id(self) -> Option<StrId> {
        match self {
            Swipe::Control { id, .. } => Some(id),
            Swipe::Unsaid | Swipe::None => None,
        }
    }

    pub fn mode(self) -> Option<SwipeMode> {
        match self {
            Swipe::Control { mode, .. } => Some(mode),
            Swipe::Unsaid | Swipe::None => None,
        }
    }
}

/// The engine event a press is heard as: what a swipe's control's handler
/// hears.
pub const TAP_EVENT: &str = "tap";

/// The engine event a control's `blur=` handler hears.
pub const BLUR_EVENT: &str = "blur";

/// The engine event an anchored `overlay`'s `dismiss=` handler hears.
pub const DISMISS_EVENT: &str = "dismiss";

/// The key of the binding the machine writes a control's `disabled=` to,
/// where it is worked out as the view runs.
pub const DISABLED_KEY: &str = "disabled";

/// The key of the binding the machine writes a control's `focus=` to,
/// where it is worked out as the view runs.
pub const FOCUS_KEY: &str = "focus";

/// A row of `swipe_controls`: one control a swipe may press, in a plan with
/// a router. There is one for each pair of a component some row of the
/// stack shows and an `id` some row names in its swipe, where that
/// component's own view has an element of that `id` with a press, outside
/// any use and any row of a `for`. A pair with no row has no such control:
/// a swipe there closes the sheet or pops the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwipeControlRow {
    pub component: ComponentId,
    /// The `id`, as a row's swipe names it.
    pub id: StrId,
    /// The element of that `id`: an object of the component.
    pub object: ObjectId,
    /// What its press runs: the component's handler of [`TAP_EVENT`] on
    /// that object.
    pub handler: HandlerId,
    /// Each side of a view `if` above the element, outermost first: the
    /// control shows only while every one of them does.
    pub sides: Rows<SwipeSideId>,
    pub disabled: SwipeDisabled,
}

/// A control tracked by the machine and driver: an `input` (platform or
/// custom), a `button` with `appearance="platform"`, or a `toggle`, `slider`,
/// or `select` (platform or custom).
#[derive(Debug, Clone, PartialEq)]
pub struct IslandRow {
    pub component: ComponentId,
    /// The control's object: its box.
    pub object: ObjectId,
    /// Which control: 0 input, 1 button, 2 toggle, 3 slider, 4 select.
    pub control_kind: u8,
    /// 0 platform (host places native control over box), 1 custom (engine draws it).
    pub appearance: u8,
    /// For `input` (`control_kind == 0`), its `type` in `InputKind`'s order:
    /// 0 text, 1 email, 2 password, 3 search, 4 tel, 5 url, 6 number.
    /// Must be 0 for other controls.
    pub input_kind: u8,
    /// For `input` (`control_kind == 0`), its `maxlength` (>= 1), or 16383
    /// when none is written: the most UTF-16 code units the machine keeps
    /// from any report. Must be 0 for other controls.
    pub maxlength: u32,
    /// For `input` (`control_kind == 0`), whether `autofocus=true` requests
    /// automatic focus when the view presents. Must be `false` for other controls.
    pub autofocus: bool,
    /// For `input` (`control_kind == 0`), its `autocomplete` in
    /// `InputAutocomplete`'s order (0 = `off`). Must be 0 for other controls.
    pub autocomplete: u8,
    /// For `input` (`control_kind == 0`), its `return-key` in
    /// `InputReturnKey`'s order (0 = `default`). Must be 0 for other controls.
    pub return_key: u8,
}

impl IslandRow {
    pub const CONTROL_INPUT: u8 = 0;
    pub const CONTROL_BUTTON: u8 = 1;
    pub const CONTROL_TOGGLE: u8 = 2;
    pub const CONTROL_SLIDER: u8 = 3;
    pub const CONTROL_SELECT: u8 = 4;

    pub const APPEARANCE_PLATFORM: u8 = 0;
    pub const APPEARANCE_CUSTOM: u8 = 1;

    /// Whether this row is a platform-drawn native island (`appearance == 0`).
    pub const fn is_platform(&self) -> bool {
        self.appearance == Self::APPEARANCE_PLATFORM
    }

    /// Whether this row is an engine-drawn `input` (`control_kind == Input && appearance == Custom`).
    pub const fn is_drawn_field(&self) -> bool {
        self.control_kind == Self::CONTROL_INPUT && self.appearance == Self::APPEARANCE_CUSTOM
    }
}

/// Preferred placement of an anchored `overlay` relative to its anchor element.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum OverlayPlacement {
    Top = 0,
    TopStart = 1,
    TopEnd = 2,
    #[default]
    Bottom = 3,
    BottomStart = 4,
    BottomEnd = 5,
    Left = 6,
    LeftStart = 7,
    LeftEnd = 8,
    Right = 9,
    RightStart = 10,
    RightEnd = 11,
}

impl OverlayPlacement {
    pub const ALL: [OverlayPlacement; 12] = [
        OverlayPlacement::Top,
        OverlayPlacement::TopStart,
        OverlayPlacement::TopEnd,
        OverlayPlacement::Bottom,
        OverlayPlacement::BottomStart,
        OverlayPlacement::BottomEnd,
        OverlayPlacement::Left,
        OverlayPlacement::LeftStart,
        OverlayPlacement::LeftEnd,
        OverlayPlacement::Right,
        OverlayPlacement::RightStart,
        OverlayPlacement::RightEnd,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            OverlayPlacement::Top => "top",
            OverlayPlacement::TopStart => "top-start",
            OverlayPlacement::TopEnd => "top-end",
            OverlayPlacement::Bottom => "bottom",
            OverlayPlacement::BottomStart => "bottom-start",
            OverlayPlacement::BottomEnd => "bottom-end",
            OverlayPlacement::Left => "left",
            OverlayPlacement::LeftStart => "left-start",
            OverlayPlacement::LeftEnd => "left-end",
            OverlayPlacement::Right => "right",
            OverlayPlacement::RightStart => "right-start",
            OverlayPlacement::RightEnd => "right-end",
        }
    }

    pub fn from_keyword(word: &str) -> Option<Self> {
        match word {
            "top" => Some(OverlayPlacement::Top),
            "top-start" => Some(OverlayPlacement::TopStart),
            "top-end" => Some(OverlayPlacement::TopEnd),
            "bottom" => Some(OverlayPlacement::Bottom),
            "bottom-start" => Some(OverlayPlacement::BottomStart),
            "bottom-end" => Some(OverlayPlacement::BottomEnd),
            "left" => Some(OverlayPlacement::Left),
            "left-start" => Some(OverlayPlacement::LeftStart),
            "left-end" => Some(OverlayPlacement::LeftEnd),
            "right" => Some(OverlayPlacement::Right),
            "right-start" => Some(OverlayPlacement::RightStart),
            "right-end" => Some(OverlayPlacement::RightEnd),
            _ => None,
        }
    }

    pub const fn as_u32(self) -> u32 {
        self as u32
    }

    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(OverlayPlacement::Top),
            1 => Some(OverlayPlacement::TopStart),
            2 => Some(OverlayPlacement::TopEnd),
            3 => Some(OverlayPlacement::Bottom),
            4 => Some(OverlayPlacement::BottomStart),
            5 => Some(OverlayPlacement::BottomEnd),
            6 => Some(OverlayPlacement::Left),
            7 => Some(OverlayPlacement::LeftStart),
            8 => Some(OverlayPlacement::LeftEnd),
            9 => Some(OverlayPlacement::Right),
            10 => Some(OverlayPlacement::RightStart),
            11 => Some(OverlayPlacement::RightEnd),
            _ => None,
        }
    }
}

/// Whether `name` is a valid dashed anchor identifier (`--` followed by one or
/// more ASCII alphanumeric, `-`, or `_` characters).
pub fn is_valid_anchor_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("--") else {
        return false;
    };
    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A row of `anchors`: one view element in a component declaring `anchor="--name"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnchorRow {
    pub component: ComponentId,
    /// The anchor element's box object in `component`.
    pub object: ObjectId,
    /// The declared dashed anchor name (e.g. `"--info"`).
    pub name: StrId,
}

/// A row of `overlays`: one anchored `overlay` element in a component's view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayRow {
    pub component: ComponentId,
    /// The `overlay` element's box object in `component`.
    pub object: ObjectId,
    /// The target anchor element's box object in the same `component`.
    pub anchor: ObjectId,
    /// The declared dashed anchor name (matching the component's `AnchorRow`).
    pub anchor_name: StrId,
    /// Preferred side & alignment relative to the anchor.
    pub placement: OverlayPlacement,
    /// Gap in points between anchor edge and overlay edge.
    pub offset: f32,
    /// Whether to flip to the opposite side and clamp inside safe viewport bounds.
    pub flip: bool,
    /// Whether keyboard focus stays trapped inside the overlay while open.
    pub trap_focus: bool,
    /// Optional 0-arg `dismiss=` handler (`DISMISS_EVENT`) on `object`.
    pub dismiss: Option<HandlerId>,
}

/// When a swipe's control takes no press: never, always (a fixed
/// `disabled=true`), or while the binding the machine writes its
/// `disabled=` to last wrote true.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeDisabled {
    Never,
    Always,
    Bound(BindingId),
}

/// A row of `swipe_sides`: one side of a view `if` a swipe's control sits
/// on: the `if`'s region, of the control's component, and the arm that
/// shows the side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwipeSideRow {
    pub control: SwipeControlId,
    pub region: RegionId,
    pub arm: u32,
}

/// A row of `stack_props`: what a row of the stack gives one prop. A route's
/// rows are one per prop of its component, in the props' order. A value
/// fill is code over the root's state that may also read the entry it is
/// worked out for, as its one parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct StackPropRow {
    pub route: StackRouteId,
    pub fill: Fill,
}

/// What a handler, an engine event or an arm's action fill does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    /// Runs one of its component's own actions, by its position among them.
    Action(u16),
    /// Calls one of its component's action props, by its position among the
    /// props: what its route or its arm gave it runs.
    Prop(u16),
}

/// A row of `handlers`: an engine event on an object of a component, and
/// what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct HandlerRow {
    pub component: ComponentId,
    /// The object the scene keeps a listener on.
    pub object: ObjectId,
    /// The kind of engine event, such as `press`.
    pub event: StrId,
    /// A shape type whose fields are the values the event carries, in order.
    /// Argument bodies read them as parameters.
    pub values: TypeId,
    pub does: Does,
    /// One argument row per parameter of what it does, in order.
    pub arguments: Rows<ArgumentId>,
}

/// A row of `arguments`: one argument a handler hands what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct ArgumentRow {
    pub handler: HandlerId,
    /// Reads the component's own slots, its props, the event's values and
    /// constants; stores and requests nothing.
    pub body: Code,
}

/// An entry's `on`: what starts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    /// An event, by its name. Its fields are the arguments of the entry's
    /// `do`.
    Event(StrId),
    /// A boolean host fact becoming true.
    Becomes(FactId),
    /// A boolean host fact becoming not true.
    BecomesNot(FactId),
    /// A request through the API. Its fields are the arguments of `do`.
    Api,
    /// A root task's `when` came true with no record: the side's host asks
    /// `begin_at_rest` whenever what it knows changes and no record is
    /// open. It has no `if`, `within`, `else`, exits or goals, and its
    /// action takes no parameters and needs no client. With no task, the
    /// side's one shared row, which starts every time, for every task of
    /// the side that starts through it; with a task, that task's own row,
    /// which starts once ever and is that task's only way to run (a task
    /// row's `starts`). Its counts are carried to a new version by the
    /// task's name, never by the row's number.
    Rest(Option<TaskId>),
}

/// How often an entry may start for one person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frequency {
    /// Every time its trigger comes.
    Always,
    /// Once ever.
    Once,
    /// Once in each span of this many milliseconds, counted from the last
    /// start.
    Every(i64),
}

/// A row of `entries`: how a record starts.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryRow {
    /// The side that runs `begin` for it, where its trigger is seen.
    pub starts: Place,
    pub on: On,
    /// Gives a boolean, read with what the starting side knows and no
    /// record: reads no state or parameters, stores and requests nothing.
    pub if_: Option<Code>,
    pub frequency: Frequency,
    /// The action `do` runs. Its parameters are the fields of the trigger.
    pub action: ActionId,
    /// The entry's exit conditions.
    pub exits: Rows<ExitId>,
    /// A fixed duration in milliseconds: when the action needs a client, its
    /// deadline is the start's `now` plus this. With none it has no deadline.
    pub within: Option<i64>,
    /// The action run instead once that deadline has come, if any. It takes
    /// no parameters.
    pub else_: Option<ActionId>,
    /// In a server program, the send this entry answers: a record starts
    /// for each call of it, `on api`, with the call's arguments as its
    /// fields. Every entry of a server program has one; an Experience
    /// plan's entries have none.
    pub answers: Option<Answers>,
    /// Client reads that this entry's `if_` or `action` transitively reads
    /// (excluding reads gated by mutable-state `when`), so client hosts know
    /// which client reads to hold or prime before running this entry.
    pub wait_reads: Rows<EntryWaitReadId>,
    /// Which surface triggers this entry (`client`, `server`, or `web`).
    pub entry_surface: EntrySurface,
}

/// A row of `entry_wait_reads`: one client `ReadId` an entry waits on before
/// starting (`UNIV-6488`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryWaitReadRow {
    pub entry: EntryId,
    pub read: ReadId,
}

/// The send a server program's entry answers, and what it answers with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answers {
    /// The send's name, as the Experience plan's `externs` row names it.
    pub send: StrId,
    /// Its answer type, a shape: the record ends with a value of it
    /// (`Instr::Answer`). With none the send is told and nothing waits for
    /// an answer, and the record ends when its steps are done.
    pub answer: Option<TypeId>,
}

/// The Experience's goal: the event whose arrival within `within_ms` of a
/// start counts as conversion. Read by the server to stamp start events;
/// never read by the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanGoal {
    pub event: StrId,
    /// A positive duration in milliseconds, at most 90 days
    /// (`crate::limits::MAX_GOAL_WITHIN_MS`).
    pub within_ms: i64,
}

/// A row of `exits`: a condition that ends the record.
#[derive(Clone, Debug, PartialEq)]
pub struct ExitRow {
    pub entry: EntryId,
    /// Gives a boolean. Reads state; stores and requests nothing.
    pub condition: Code,
}

#[cfg(test)]
mod system_bars_tests {
    use super::*;

    #[test]
    fn wcag_contrast_matches_ios_shell_palette_threshold() {
        assert!(prefers_light_ink_on_argb(0xff00_0000));
        assert!(prefers_light_ink_on_argb(0xff11_1827));
        assert!(prefers_light_ink_on_argb(0xff75_7575)); // L ≈ 0.1779 <= 0.1791
        assert!(!prefers_light_ink_on_argb(0xff76_7676)); // L ≈ 0.1812 > 0.1791
        assert!(!prefers_light_ink_on_argb(0xffff_ffff));
        assert!(!prefers_light_ink_on_argb(0xfff5_f5f7));
    }

    #[test]
    fn auto_precedence_and_sheet_override() {
        // Explicit root color-scheme overrides backdrop and env_dark.
        let bars = ComponentSystemBars {
            root_color_scheme: RootColorScheme::Dark,
            root_backdrop_light: 0xffff_ffff,
            root_backdrop_dark: 0xffff_ffff,
            ..Default::default()
        };
        let resolved = bars.resolve(None, None, 0xffff_ffff, false, false);
        assert_eq!(resolved, ResolvedSystemBars {
            status_light_ink: true,
            status_visible: true,
            home_light_ink: true,
            home_auto_hide: false,
        });

        // Dark backdrop in light mode resolves to light ink even when env_dark is false.
        let dark_paywall = ComponentSystemBars {
            root_backdrop_light: 0xff0d_0e14,
            root_backdrop_dark: 0xff0d_0e14,
            ..Default::default()
        };
        let resolved = dark_paywall.resolve(None, None, 0xffff_ffff, false, false);
        assert!(resolved.status_light_ink);
        assert!(resolved.home_light_ink);

        // Transparent dark variant in `light-dark(#000000, #00000000)` must NOT
        // borrow the opaque light black backdrop; it exposes the white canvas.
        let transparent_dark = ComponentSystemBars {
            root_backdrop_light: 0xff00_0000,
            root_backdrop_dark: 0x0000_0000,
            ..Default::default()
        };
        assert!(transparent_dark.resolve(None, None, 0xffff_ffff, false, false).status_light_ink);
        assert!(!transparent_dark.resolve(None, None, 0xffff_ffff, true, false).status_light_ink);

        // Semi-transparent `#70707080` composited over opaque white canvas renders
        // ~#b7b7b7 (light surface -> dark ink), not raw #707070 (dark surface).
        let translucent = ComponentSystemBars {
            root_backdrop_light: 0x8070_7070,
            root_backdrop_dark: 0x8070_7070,
            ..Default::default()
        };
        assert!(!translucent.resolve(None, None, 0xffff_ffff, false, false).status_light_ink);
        assert!(translucent.resolve(None, None, 0xff00_0000, false, false).status_light_ink);

        // Adaptive light-dark backdrop flips cleanly with env_dark.
        let adaptive = ComponentSystemBars {
            root_backdrop_light: 0xfff8_f9fa,
            root_backdrop_dark: 0xff0b_0c10,
            ..Default::default()
        };
        assert!(!adaptive.resolve(None, None, 0, false, false).status_light_ink);
        assert!(adaptive.resolve(None, None, 0, true, false).status_light_ink);

        // Split hero: explicit light-content top, dark-content bottom.
        let split = ComponentSystemBars {
            status_bar: StatusBarAppearance::LightContent,
            home_bar: HomeBarAppearance::DarkContent,
            ..Default::default()
        };
        let resolved = split.resolve(None, None, 0, false, false);
        assert_eq!(resolved, ResolvedSystemBars {
            status_light_ink: true,
            status_visible: true,
            home_light_ink: false,
            home_auto_hide: false,
        });

        // Sheet forces visible light status bar while preserving sheet home-bar.
        let hidden_sheet = ComponentSystemBars {
            status_bar: StatusBarAppearance::Hidden,
            home_bar: HomeBarAppearance::AutoHide,
            root_backdrop_light: 0xffff_ffff,
            ..Default::default()
        };
        let resolved = hidden_sheet.resolve(None, None, 0, false, true);
        assert_eq!(resolved, ResolvedSystemBars {
            status_light_ink: true,
            status_visible: true,
            home_light_ink: false,
            home_auto_hide: true,
        });

        // Dynamic overrides supersede static values; unrecognized strings fall back to auto.
        let resolved = dark_paywall.resolve(Some("hidden"), Some("auto-hide"), 0, false, false);
        assert_eq!(resolved, ResolvedSystemBars {
            status_light_ink: true,
            status_visible: false,
            home_light_ink: true,
            home_auto_hide: true,
        });
        let fallback = dark_paywall.resolve(Some("bogus"), Some("bogus"), 0, false, false);
        assert_eq!(fallback, ResolvedSystemBars {
            status_light_ink: true,
            status_visible: true,
            home_light_ink: true,
            home_auto_hide: false,
        });
    }
}
