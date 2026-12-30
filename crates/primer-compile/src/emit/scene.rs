//! The engine's records for each component with a view, written beside
//! the plan, and the address table that says where each of the plan's
//! scene writes and engine events lands in them (views plan, sections 4
//! and 7).
//!
//! **Records.** One artboard for each component with a view, in the
//! order of its plan row. Each element is a layout box with its own
//! layout record and layout style; a background is a fill, a border a
//! stroke that a `BoxBorder` draws over the border's ring; an element that
//! shows text holds a text with one run, its style, its color's fill, and
//! two axes of its face (`wght`, and `opsz` at its size), and the font
//! asset it draws in: its `font-family`'s face, named by its path, or
//! the phone's own font ([`Scene::assets`]); an `image`
//! holds an image under its box, which clips it, with its `fit`, naming
//! its picture among the file's assets ([`Scene::assets`]): one asset for
//! each picture, its size in pixels written and its bytes left to the
//! host. The image takes part in the box's layout through a participant
//! whose layout record fills the box's content box, which makes the box
//! a replaced element: the engine sizes it from the picture's size and
//! ratio before the bytes are there. A `symbol` holds its icon under its
//! box, which clips it, as the drawing's own shapes: one node that scales
//! and moves the drawing's view box whole and centered into the box, each
//! shape beneath it with its paths, its fill and stroke, and each clip the
//! engine's clip over its shape naming a shape of its contours that draws
//! nothing ([`Emit::symbol_records`]). A paint the drawing leaves to the
//! current color draws in the element's `color` as a text's color does;
//! the box's sides not written are written as the checker sized them.
//! What a screen
//! reader is told of a text, a `button` and an element with a `role=` is
//! the engine's own semantic record ([`semantics`]). Each property of
//! the look lands in its records ([`look::PROPERTIES`]): a value written
//! out is in the records, and every other value with a meaning (read as
//! the view runs, built from other values, or chosen as the view runs) is
//! bound, starts at its initial value and is the machine's to write
//! ([`look::attribute`]). A property nothing gives is its initial value in
//! every record it sets: the engine's layout records start at it, and every
//! other record (a paint's color, a text's style and axes) has it written.
//! A text with no `color` and a border with no `border-color` draw in the
//! color the element inherits, or its own ([`look::inks`]): written out,
//! the records hold it; worked out, each is one more target of the address
//! of the `color` it follows, so every record property has one writer.
//! A text with no `font-size` is `1rem`, which the machine works out from
//! the component's unconditional sizer binding, and every unsized text in
//! the view targets it. Each side of an `if` or case of a
//! `match` on the created route ([`Emit::arm_can_create`]) is absent from
//! the scene file and made by command when it shows; each side on the
//! scene-file route starts hidden (`display: none`) and the machine shows
//! the side that holds. An artboard whose view has a `press`, uses
//! a component or holds a `scroll` has one state machine holding only
//! listeners, each raising the tap event on its box. There is no view
//! model, data bind or converter.
//!
//! **Scrolls.** A `scroll` is its viewport, an element as any other with
//! `overflow-y: scroll` on its layout record. What it holds, its own text
//! and its elements, is drawn in a
//! content box under it, the compiler's own: a `flow-root`, border-box,
//! 100% wide and 100% tall, so what the `scroll` holds takes the
//! viewport's content box as its containing block and what overflows it
//! passes through the content box to the viewport; and the engine's
//! scroll constraint on it, vertical, which takes a press that moves 10
//! points as a drag. The engine moves the boxes in the content box, so a
//! `scroll`'s own text is drawn in one more box of the compiler's own, a
//! block first in the content box, as a `text` element's words are in
//! its box. The file holds one scroll physics
//! at the engine's defaults after the backboard when any view holds a
//! `scroll`, and every constraint names it.
//!
//! **Uses.** A component used in a view is its own artboard, written once
//! however many views use it, and each use is a host in the artboard of
//! the view that uses it: a nested artboard naming the component's
//! artboard, its item record (where it is placed: its sizes, margins,
//! flex and pins, [`crate::words::USE_PLACEMENT`]), and, when the
//! component's artboard has a state machine, the record that runs it, so a
//! touch inside reaches it. With none written there, a use sizes as its
//! component's root element does: the root's own width, height, margins
//! and flex are the host's, and the root fills the host inside its
//! occurrence ([`Fit`]). A use under an `if` is hidden and shown by the
//! `display` of the component's artboard's own record inside that one
//! occurrence (the engine reads a hosted artboard's display from there),
//! and reset by naming its host. The address table says which host each
//! use is ([`HostAddress`]): a write's path of regions is a path of hosts,
//! and a report's path of hosts a path of regions.
//!
//! **Rows.** A `for` is the engine's keyed list at its place among its
//! siblings, whose record names the row component's artboard
//! (`rowArtboardId`). It starts empty: the host's driver mounts, removes
//! and moves each row by the machine's key, and each row is a fresh
//! instance of that artboard laid out at the list's place. Its
//! [`HostAddress`] is marked as rows, so a step through it names a row by
//! its key.
//!
//! **Order.** Each artboard's objects are numbered from the artboard, 0,
//! in the order written: the artboard's own layout record, then each
//! element and use in the view's order (an element's box, its layout
//! record, its background, its border, an `image`'s image, its participant
//! and that one's layout record, a `symbol`'s node and its shapes, the
//! last shape first, each after its clips' shapes, with its clips, its
//! paths and their vertices, its fill and its stroke and their colors,
//! a stroke drawn apart before its fill's shape, then a `scroll`'s content box,
//! its layout record and its constraint, and when the `scroll` has its
//! own text the box that holds it and its layout record, its text, its
//! text's semantic
//! record, the semantic record under its box; a use's host, its item
//! record, the record that runs its machine; a `for`'s list), then the
//! tap event, then one layout style for the artboard and one for each box,
//! which the engine's layout reads beside the layout record.
//!
//! **Bounded.** Each element is drawn once, one level deeper, and each
//! record is charged as it is written.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use primer_plan::property::look::{DISPLAY_BLOCK, DISPLAY_FLEX, DISPLAY_FLOW_ROOT, DISPLAY_NONE, INSET_LENGTH, LIMIT_POINTS, SIZE_MAX_CONTENT, SIZE_PERCENT, SIZE_POINTS};
use primer_plan::property::{Keywords, ValueKind, Written};
use primer_plan::{
    BindingId, ComponentId, ComponentTransition, HandlerId, ObjectId, PresentationTiming, RegionId, SceneAsset, SharedElementKey, SharedElementRow, SharedElementTarget, StrId, Value,
};
use super::scene_addresses::{
    ARTBOARD_RECORD, Addresses, ArmAddress, ComponentAddresses, FaceSlot, FaceTable, FieldAddress, Fit, HandlerAddress, HostAddress, Lent, MachineInput, NestedInput, ObjectAddress, PAGE_ROWS,
    PageAddress, PropertyAddress, Target, found, keyed,
};
use super::animation_graph::{RuntimeObjectRecord, RuntimeProperty, RuntimePropertyValue as V};
// A drawing's numbers, held to a 32-bit float the one way the walk holds
// them (`rive_compiler_svg::held_f32`): its box, its fit, its points,
// its strokes and its fades.
use rive_compiler_svg::stored_f32 as stored;

use super::look::{self, Ink, Inks, Keys, Property, Record, Writer};
use super::moves;
#[path = "element.rs"]
mod element;
#[path = "motion.rs"]
pub(super) mod motion;
use super::semantics::{self, Heard, Read, Role, Row};
use super::{Emit, Gen};
use crate::check::meter::Meter;
use crate::checked::{
    ComponentDecl, Curve, Ease, Eased, ElementDecl, Expr, FaceDecl, FaceFile, ForDecl, InputDecl, KeyedPaint, KeyedShape, Shown, Svg, Symbol, SymbolContour, SymbolPaint, SymbolShape, SymbolStroke, TagDecl, TagValue, UseDecl,
    ViewNode, alpha, faded,
};
use crate::syntax::Span;
use crate::words;

/// The engine's records of a program's views, and where each write lands.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    /// The file: one artboard for each component with a view.
    pub file: Vec<u8>,
    pub addresses: Addresses,
    /// The file's assets, each at its position among them, which is the
    /// id the records that draw it name: the asset at index 0 is the
    /// file's first. None holds its bytes: the host fills each before the
    /// file is drawn, a font's face and a picture by its path in the
    /// folder.
    pub assets: Vec<SceneAsset>,
}

/// What putting a table of `rows` in order and checking it costs: a
/// comparison a level of the sort for each row, and one a row more.
fn sorting(rows: usize) -> usize {
    rows.saturating_mul(super::code::find(rows, 1).saturating_add(1))
}

/// The page artboard's name.
const PAGE: &str = "page";

/// Fork-band schema key for `PropertyTransition.endEvent` (string).
const PROP_PROP_TRANSITION_END_EVENT: u16 = 60051;

/// A component's view as the plan's rows were written for it: what the
/// records are drawn from.
pub(super) struct Viewed<'p> {
    pub(super) component: ComponentId,
    pub(super) decl: &'p ComponentDecl,
    /// Each element's object, if it is one, in the view's order.
    pub(super) objects: Vec<Option<ObjectId>>,
    /// Each element's own `TextBase` object (or a `scroll`'s leading words box)
    /// when a leading seated child sits after it, in the view's order.
    pub(super) text_objects: Vec<Option<ObjectId>>,
    /// Each `scroll` element's inner content-box object, when seated or
    /// command-made children attach inside it, in the view's order.
    pub(super) content_objects: Vec<Option<ObjectId>>,
    /// Each `nux/recording` host tag's allocated plan object (for command-route
    /// standalone recording artboards), in source order.
    pub(super) recording_tag_objects: Vec<Option<ObjectId>>,
    /// Each object of a part of an `svg`, by the part's span (UNIV-7827).
    pub(super) parts: HashMap<Span, ObjectId>,
    /// Each use, in the view's order.
    pub(super) uses: Vec<UseViewed>,
    /// Each `for`, in the view's order.
    pub(super) fors: Vec<ForViewed>,
    /// Each handler, the object it is on, and the engine event it hears.
    pub(super) handlers: Vec<(ObjectId, HandlerId, &'p str)>,
    /// Each `if` or `match` with any arm on the scene-file route, and each
    /// such arm's position and object (`None` for a use arm); created arms
    /// have no `ArmAddress`.
    pub(super) regions: Vec<(RegionId, Vec<(u32, Option<ObjectId>)>)>,
    /// Where each element's color comes from, the answer the plan's rows
    /// were written from.
    pub(super) inks: Inks<'p>,
    /// The unconditional object hosting the file-held `1rem` sizer binding
    /// when the view has any file-held text with no `font-size`.
    pub(super) file_sizer: Option<ObjectId>,
    /// The unconditional object hosting the file-held inherited `color`
    /// binding when the view has any file-held element following its
    /// inherited `color` prop.
    pub(super) file_ink: Option<ObjectId>,
    /// What a screen reader gets of each element, the answer the plan's
    /// rows were written from too.
    pub(super) heard: Heard<'p>,
    /// Where each element, use and `for` sits, for the editor's map.
    pub(super) places: crate::map::Places,
}

/// A use as the plan's rows were written for it: its object when where it
/// is placed is worked out, the region and arm that show it, and its
/// component's row.
pub(super) struct UseViewed {
    pub(super) object: Option<ObjectId>,
    pub(super) region: RegionId,
    pub(super) arm: u32,
    pub(super) component: ComponentId,
    pub(super) placed: bool,
    pub(super) holder: ObjectId,
}

/// One root element of a wholly-made component (an unconditional root or a
/// top-level `if`/`match` arm root), recorded when its board is drawn so
/// placed use sites can target its objects by position.
struct PlacedRootInfo<'p> {
    decl: &'p ElementDecl,
    is_arm: bool,
    first_top_node: bool,
    layout_pos: u32,
    semantic_pos: Option<u32>,
    semantic_state_flags: u32,
}

/// One `PropertyTransitionBase` emitted for a wholly-made single-root
/// component's own `transition=`, so placed use sites can disable it
/// (`propertyKey = 0`) when the site overrides that property or supplies its
/// own `transition=`.
#[derive(Clone, Copy)]
struct RootTransition {
    target_pos: u32,
    prop_key: u16,
    pt_pos: u32,
    placed_by_use: bool,
}

/// Deduplication key for a transition easing curve (`Ease`) on a made element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum EaseKey {
    Linear,
    Cubic([u32; 4]),
    Bounce(u32),
    Physics([u32; 3]),
}

impl EaseKey {
    fn of(ease: Ease) -> Self {
        match ease {
            Ease::Curve(Curve::Linear | Curve::Hold) => Self::Linear,
            Ease::Curve(Curve::Cubic { x1, y1, x2, y2 }) => Self::Cubic([x1.to_bits(), y1.to_bits(), x2.to_bits(), y2.to_bits()]),
            Ease::Curve(Curve::SpringBounce(bounce)) | Ease::Bounce(bounce) => Self::Bounce(bounce.to_bits()),
            Ease::Physics { stiffness, damping, mass } => Self::Physics([stiffness.to_bits(), damping.to_bits(), mass.to_bits()]),
        }
    }
}

/// Deduplication key for a template `PropertyTransitionBase` emitted on a
/// single-root wholly-made component with default `propertyKey = 0` (inert)
/// and activated per placed use site via `site_constants`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct SiteTransitionKey {
    on_layout: bool,
    property: u16,
    duration_bits: u32,
    delay_bits: u32,
    ease: EaseKey,
    reducible: bool,
}

impl SiteTransitionKey {
    fn new(on_layout: bool, property: u16, eased: &Eased, reduced: words::Reduced) -> Self {
        Self {
            on_layout,
            property,
            duration_bits: transition_seconds(eased.duration).to_bits(),
            delay_bits: transition_seconds(eased.delay).to_bits(),
            ease: EaseKey::of(eased.ease),
            reducible: reduced == words::Reduced::Lands,
        }
    }
}

/// Root descriptions of a wholly-made component, in root order.
struct PlacedComponentInfo<'p> {
    roots: Vec<PlacedRootInfo<'p>>,
    root_transitions: Vec<RootTransition>,
    site_transitions: BTreeMap<SiteTransitionKey, u32>,
}

/// Use-site rows collected while drawing a parent board, emitted into the
/// plan once every component's `elements` rows exist.
struct PendingSite<'p> {
    component: ComponentId,
    arm: primer_plan::ArmId,
    constants: Vec<(u32, u32, u16, primer_plan::EngineValue)>,
    targets: Vec<(ObjectId, &'p str, primer_plan::SiteTarget)>,
}

/// The one rule saying where a placed component's roots go: directly under
/// `holder` (the parent's element holding the use, or `ObjectId(0)` at the
/// top of the view), so every root of a several-root component lays out as
/// a direct child of that `row`, `column`, or `stack`.
pub(super) fn placed_roots_holder(holder: ObjectId) -> ObjectId {
    holder
}

/// Under a `stack`, whether a top-level root of a placed component floats
/// (`position: absolute`): every root floats when the use itself floats,
/// and when the use is the stack's flow child, roots belonging to its first
/// top-level view node (its first static root or the mutually exclusive
/// arms of a leading `if`/`match`) flow and later top-level roots float.
fn placed_root_floats(stack: bool, use_floats: bool, first_top_node: bool) -> bool {
    stack && (use_floats || !first_top_node)
}

/// A `for` as the plan's rows were written for it: its region holder (`list`,
/// the `ArtboardComponentList` object on the host route or the parent holder
/// when placed), optional site-binding object (`object`, when placed with
/// dynamic placement or hiding), its region, its row's component, and whether
/// its rows are placed directly in the parent (`Arm::Placed`).
pub(super) struct ForViewed {
    pub(super) list: ObjectId,
    pub(super) object: Option<ObjectId>,
    pub(super) region: RegionId,
    pub(super) component: ComponentId,
    pub(super) placed: bool,
}

/// One artboard written: its position among the artboards, whether it
/// has a state machine, and its view's one element, when that is all its
/// view is: the root a use sizes as.
#[derive(Debug, Clone, Copy)]
struct Drawing<'p> {
    artboard: u32,
    machine: bool,
    /// Its root element, when its view is one element, and the root's
    /// layout record.
    root: Option<(&'p ElementDecl, u32)>,
    /// The inputs of its machine the plan writes: the first one's place
    /// among the machine's inputs, and how many there are, one after
    /// another. A host of it writes a record for each.
    inputs: (u32, u32),
}

/// The file's records before they are encoded ([`Emit::filed`]): its
/// addresses and assets, and each artboard's elements as their
/// descriptions are written in it, by the artboard's first record in the
/// file.
struct Filed {
    addresses: Addresses,
    assets: Vec<SceneAsset>,
    /// True when every viewed component in this compile is wholly command-made
    /// (zero scene-file `placed` elements and zero nested-artboard hosts).
    all_made: bool,
}

/// One artboard being written.
struct Board<'m> {
    meter: &'m Meter,
    /// Its objects, the artboard first: each one's position is its local id.
    records: Vec<RuntimeObjectRecord>,
    /// What follows its objects: its state machine.
    machine: Vec<RuntimeObjectRecord>,
    /// The local id of each box.
    boxes: Vec<u32>,
    /// Whether its view holds a `scroll`.
    scrolls: bool,
    /// Whether its view holds a runtime `image <string>` (`CheckedPicture::Runtime`)
    /// or runtime `video poster=<string>` (`VideoPoster::Runtime`).
    has_runtime_picture: bool,
    /// Whether its view holds a runtime `video <string>` (`VideoSource::Runtime`).
    has_runtime_video: bool,
    /// Each side of an `if`, by its object: its box, its layout record and
    /// its authored `display`.
    sides: BTreeMap<ObjectId, (u32, u32, u32)>,
    /// Each `input`'s field, by its local id, and whether it has a
    /// `change=` and a `submit=`.
    fields: Vec<(u32, bool, bool)>,
    /// Each `input`'s field and placeholder, by its object: what its
    /// edits and Return report from.
    field_of: BTreeMap<ObjectId, FieldAddress>,
    /// Each face worked out as the view runs that a write's target reads
    /// ([`ValueKind::Face`]), by the table's position: its files' assets
    /// are found once every artboard is written ([`FaceTable`]).
    running: Vec<&'m FaceDecl>,
    /// Each element of its view, as its description is written in it, in
    /// the order drawn ([`element`]): the faces and pictures each names
    /// are found once every artboard is written ([`Scene::assets`]).
    placed: Vec<element::Placed<'m>>,
    /// Its records and their properties, as charged.
    written: usize,
    /// The address table's rows as they are found, made into
    /// [`ComponentAddresses`] once the artboard is written.
    objects: Vec<ObjectAddress>,
    properties: Vec<PropertyAddress>,
    handlers: Vec<HandlerAddress>,
    arms: Vec<ArmAddress>,
    hosts: Vec<HostAddress>,
    /// The next element's place among the view's objects.
    cursor: usize,
    /// The next use's place among the view's uses.
    used: usize,
    /// The next `for`'s place among the view's `for`s.
    rowed: usize,
    /// The layout record of the first element at the top of the view.
    root_layout: Option<u32>,
    /// Each key of a use's root that the host owns ([`Lent`]).
    lent: Vec<Lent>,
    /// The box of each side of an `if` that is an element, around what is
    /// being drawn, outermost first.
    sides_around: Vec<u32>,
    /// Each box and host drawn inside a side, beside the side's box
    /// ([`ComponentAddresses::inside`]).
    inside: Vec<(u32, u32)>,
    /// The `display` that shows each host's artboard inside its
    /// occurrence, by the host: a column when it holds one root element
    /// ([`Fit`]), else as written.
    host_display: BTreeMap<u32, u32>,
    /// What each box's layout style holds beside its parent, by the box:
    /// its corner radii in points.
    styled: BTreeMap<u32, Vec<RuntimeProperty>>,
    /// Each target of an address in a box's layout style, written before
    /// the style: the address's place, the target's place, and the box.
    restyled: Vec<(usize, usize, u32)>,
    /// The place of the address of each `color` the machine works out, by
    /// its element's place in the view's order: what follows it is one
    /// more target of it.
    inked: BTreeMap<usize, usize>,
    /// The place of the address of the file-held inherited `color` binding:
    /// every file-held element following the component's inherited `color`
    /// prop is a target of it.
    inherited_ink: Option<usize>,
    /// The place of the address of the file-held `1rem` text-size sizer:
    /// every file-held text of the view with no `font-size` is a target of it.
    sized: Option<usize>,
    /// The box the elements at the top of the view are drawn in: the
    /// artboard, or the fade box of a component a `fade` row presents.
    top: u32,
    /// The fade box and its backdrop, when a `fade` row presents the
    /// component ([`FadeBoxes`]).
    fade: Option<FadeBoxes>,
    /// What follows its objects and comes before its machine: the
    /// timelines of its fade or its steps ([`Emit::played`]) and of its
    /// animations ([`motion`]).
    timelines: Vec<RuntimeObjectRecord>,
    /// How many interpolators its timelines hold: each is one of its
    /// objects, numbered after its records ([`Emit::graph`]).
    interpolators: usize,
    /// Each element's animation as it is drawn, written once its fade and
    /// steps are ([`motion`]).
    motions: Vec<motion::Motion<'m>>,
    /// Each `scroll` element's `ScrollConstraint` local id and each swipeable
    /// element's `DragSource` local id, by the element's span, for
    /// `AnimationFollow` records ([`Emit::follow_records`]).
    follow_sources: HashMap<Span, u32>,
    /// Each made element's `ScrollConstraint` or `DragSource`, by the element's
    /// span: `(made_idx, position)` in `made` and its description's objects,
    /// for command-route follow motions.
    made_follow_sources: HashMap<Span, (usize, u32)>,
    /// Command-route follow motions lowered to plan `follows` rows in
    /// [`Emit::made_rows`].
    made_follows: Vec<PendingFollow>,
    /// Command-route time-based animations and animators lowered to plan
    /// `motions` rows in [`Emit::made_rows`].
    made_motions: Vec<PendingMotion>,
    /// Whether this component's entire view is made by command.
    is_made: bool,
    /// Whether this component's `animator` is emitted on the command route
    /// (rather than into the scene file's `StateMachineBase`).
    animator_by_command: bool,
    /// Its elements that fly, in the order of its view, each keyed by its
    /// place, counted from 1 ([`Shows::keyed`]): an element's flight key is
    /// in its description, and a use's in its item record or placed site.
    flying: HashMap<&'m str, u32>,
    /// The `id` of each element and use of its view that has one: each
    /// that flies has its flight key.
    ided: BTreeSet<&'m str>,
    /// The box of each element, the host of each use and the list of each
    /// `for` of its view, each in the view's order: where the editor's map
    /// finds them in the records ([`crate::map::Drawn`]).
    drawn: crate::map::Drawn,
    /// What each `transition` of its view eases, the transition, and
    /// whether it lands under reduced motion: written once its styles are
    /// ([`Emit::transitions`]).
    eased: Vec<(Eases, &'m Eased, words::Reduced)>,
    /// Scene-file `transitionend=` event names keyed by target local_id.
    transition_end_events: BTreeMap<u32, String>,
    /// The transition covering `color` of the nearest ancestor up to the
    /// `color` source `.0`: what a text or border following that `color` with
    /// no `color` transition of its own eases by
    /// ([`Board::follows_eased`], [`Emit::drawn_made`]).
    color_eased: Option<(look::ColorSource, &'m Eased, words::Reduced)>,
    /// Each element of its view made by command with its instance
    /// ([`Emit::file_cannot_hold`]), in the order drawn: none of its records
    /// is in the artboard, and the plan's element rows hold its
    /// description.
    made: Vec<Made<'m>>,
    /// The place in `made` of the element whose children are being drawn,
    /// while it is one.
    made_above: Option<usize>,
    /// Each box whose `visibility` is its own, by its local id: the one it
    /// gives, and the animation that keys it, by a range or by keys. Every
    /// other layout record takes the value of the box above it
    /// ([`Emit::veiled`]).
    veils: BTreeMap<u32, motion::Veil<'m>>,
    /// The event each state of its `animator` that runs an action as it
    /// starts fires, by the state's layer and place, once written
    /// ([`Emit::ending_events`]).
    entered: Vec<((usize, usize), u32)>,
    /// Each input of its machine, by its name, and its place among the
    /// machine's inputs: the engine sets it by name in a row of the page,
    /// and by its place in a nested artboard.
    inputs: Vec<(String, u32)>,
    /// Each host's record of an input of the machine of the artboard it
    /// holds ([`NestedInput`]).
    nested: Vec<NestedInput>,
    /// Use-site rows (`site_constants` and `site_targets`) collected for
    /// placed uses in this view.
    pending_sites: Vec<PendingSite<'m>>,
    /// Dynamic and static `shared-element=` declarations collected while
    /// drawing this component, flushed into `shared_elements` in [`Emit::made_rows`].
    pending_shared_elements: Vec<PendingSharedElement>,
    /// The checked component id being emitted for this board, if any.
    checked: Option<crate::checked::ComponentId>,
    /// Whether any placed use of this component may hide it from a screen
    /// reader (`hiding_of != Some(false)`), so each root ensures a
    /// `SemanticDataBase` child under its box.
    needs_root_semantic: bool,
    /// Whether this component receives screen-reader hiding through its
    /// synthetic `inherited.hidden` prop.
    inherited_hidden: bool,
    /// Whether this component receives `stack` placement mode through its
    /// synthetic `inherited.stack` prop.
    inherited_stack: bool,
    /// Whether this component clears its screen-level `move` flight keys when
    /// placed inside another component via its synthetic `inherited.suppress_flight` prop.
    inherited_suppress_flight: bool,
    /// Template `PropertyTransitionBase` specifications required by placed use
    /// sites with `transition=` targeting this single-root component.
    site_transition_specs: Vec<(SiteTransitionKey, &'m Eased, words::Reduced)>,
    /// When drawing a recording component's standalone artboard: its host
    /// tags, emitted node identities, and custom property tracks.
    recording: Option<RecordingBoard<'m>>,
}

/// Recording-only tag state held on [`Board`] while drawing a recording's
/// standalone artboard.
pub(super) struct RecordingBoard<'m> {
    host_tags: Vec<&'m crate::checked::HostTagDecl>,
    nodes: Vec<Option<super::recording::RecordingTagNode>>,
}

/// What a transition record eases ([`Emit::transitions`]): the targets of
/// a bound key's address that one element or use added, rows `from` to
/// `to`, written once every box's style is; or one target known where it
/// is found (a use's root key lent to its host's item record). A text that
/// follows another element's `color` or text size adds its rows to that
/// element's address, and they ease by its own `transition`, not by the
/// other element's ([`Board::follows_eased`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Eases {
    Rows { address: usize, from: usize, to: usize },
    Target(Target),
}

/// Whether a target of `kind` takes a number or a color a transition eases
/// between: any other is a word, a text, a switch, a kind of length or an
/// asset, which lands at once.
pub(super) fn eases_kind(kind: ValueKind) -> bool {
    matches!(
        kind,
        ValueKind::Number
            | ValueKind::Size
            | ValueKind::Fraction
            | ValueKind::Color
            | ValueKind::Faded
            | ValueKind::Share
            | ValueKind::LineHeight
            | ValueKind::Points(_)
            | ValueKind::Percent(_)
            | ValueKind::Filter(_)
    )
}

/// Milliseconds as a `PropertyTransition`'s seconds, clamped to what an `f32`
/// holds.
fn transition_seconds(ms: f64) -> f32 {
    (ms / 1000.0).clamp(0.0, f64::from(f32::MAX)) as f32
}

/// Whether the values `value` (and `disabled`, when worked out as the view
/// runs) can take for `property` all ease into one another without passing
/// through a unit flip or sentinel:
/// - A layout length (`LayoutCssStyle` points and percent, and `auto` or
///   `none` where its initial is a word) eases only when every reachable
///   value is in one unit (all points or all percents, never `auto` or
///   `none`): the engine cannot mix points and percent in one `calc()`
///   value (`css_layout/style.rs`), and CSS does not interpolate to or
///   from `auto` (CSS Transitions 1, 3; CSS Values 4, 5.6.1).
///   `border-radius` stores points on `LayoutComponentStyle` and percents
///   on `LayoutCssStyle` and sums `point + percent * size`
///   (`css_layout/paint.rs`), matching Chrome's `calc()` interpolation.
/// - `line-height` eases only when no reachable value is `normal` (unset
///   or keyword), since `normal` is encoded as `LINE_HEIGHT_NORMAL` (-1)
///   and CSS does not ease between `normal` and a number.
fn values_ease(meter: &Meter, property: &Property, value: &Shown, disabled: Option<(&Expr, &Shown)>) -> bool {
    let layout_points = meter.each(property.aims).any(|aim| aim.record == Record::Layout && matches!(aim.kind, ValueKind::Points(_)));
    let layout_percent = meter.each(property.aims).any(|aim| aim.record == Record::Layout && matches!(aim.kind, ValueKind::Percent(_)));
    let line_height = meter.each(property.aims).any(|aim| aim.kind == ValueKind::LineHeight);
    if !(layout_points && layout_percent) && !line_height {
        return true;
    }
    #[derive(Default)]
    struct Kinds {
        points: bool,
        percent: bool,
        keyword: bool,
    }
    fn walk(meter: &Meter, property: &Property, shown: &Shown, kinds: &mut Kinds) {
        meter.charge(1);
        match shown {
            Shown::Chosen { then, otherwise, .. } => {
                walk(meter, property, then, kinds);
                walk(meter, property, otherwise, kinds);
            }
            Shown::Fixed(_) | Shown::Bound(_) | Shown::Length(_) => kinds.points = true,
            Shown::Percent(_) => kinds.percent = true,
            Shown::Keyword(_) => kinds.keyword = true,
            Shown::Unset => {
                if matches!(property.initial, look::Initial::Word(_)) {
                    kinds.keyword = true;
                }
            }
            Shown::Color(_)
            | Shown::Gradient(_)
            | Shown::Shadow(_)
            | Shown::InsetShadow(_)
            | Shown::Filter(_)
            | Shown::BackdropFilter(_)
            | Shown::Token(_)
            | Shown::Sides(_)
            | Shown::Apart(_)
            | Shown::Transition(_) => {}
        }
    }
    let mut kinds = Kinds::default();
    walk(meter, property, value, &mut kinds);
    if let Some((_, part)) = disabled {
        walk(meter, property, part, &mut kinds);
    }
    !kinds.keyword && !(kinds.points && kinds.percent)
}

/// The transitions `attributes` declare in their `transition`, when they
/// declare one ([`crate::checked::Shown::Transition`]).
fn transitions_of<'p>(meter: &Meter, attributes: &'p [crate::checked::AttributeDecl]) -> Option<&'p [Eased]> {
    meter.each(attributes).find_map(|attribute| match &attribute.value {
        Shown::Transition(eased) if attribute.name.text == words::TRANSITION => Some(eased.as_slice()),
        _ => None,
    })
}

/// An element made by command with its instance, as the board draws it:
/// its component's row, where it is made, its object, the local id its
/// records count from while they are written, and its description.
struct Made<'p> {
    component: ComponentId,
    decl: Option<&'p ElementDecl>,
    at: MadeAt,
    /// Scene-file parent box local id for `Top` and `Arm` roots (read by
    /// [`Emit::veiled`] to inherit `visibility`).
    parent: u32,
    /// Enclosing made element index in `board.made` when this element sits
    /// inside another made element (`Under` or a nested `Arm` root), read by
    /// [`Emit::veiled`] to inherit `visibility`.
    made_parent: Option<usize>,
    object: Option<ObjectId>,
    /// Named child objects inside `description.objects` (beside `object` at
    /// position `0`), such as a paragraph's runs: each `(position, object_id)`
    /// attaches that `ObjectId` to its [`primer_plan::MadeObject`].
    run_objects: Vec<(u32, ObjectId)>,
    /// The position among `description.objects` and plan `ObjectId` of this
    /// element's own `TextBase` (or a `scroll`'s leading words box) when a
    /// leading seated child sits after it.
    text_object: Option<(usize, ObjectId)>,
    /// For a command-made `scroll` whose inner content box holds seated
    /// regions, `(content_position, content_object_id)`.
    content_object: Option<(u32, ObjectId)>,
    /// Named `svg` part nodes inside `description.objects` (e.g. a part with
    /// `animationend=` or `animationcue=`): each `(position, object_id)`
    /// attaches that `ObjectId` to its [`primer_plan::MadeObject`].
    part_objects: Vec<(u32, ObjectId)>,
    base: u32,
    description: element::Description<'p>,
    /// Each property of its objects a binding writes: the binding's
    /// object and key, its own or one above it that it follows, and the
    /// property.
    bound: Vec<(ObjectId, &'p str, element::Aim)>,
    /// This element's own `-primer-exit-animation=`, lowered to tracks on its own
    /// object positions.
    exit_motion: Option<motion::MadeExitMotion>,
    /// Tracks from headings this element joins on another element's exit
    /// animation, keyed by that exit animation's clock.
    exit_joined: Vec<(usize, Vec<motion::MadeExitTrack>)>,
    /// Own `PropertyTransitionBase` objects emitted on a single-root component.
    root_transitions: Vec<RootTransition>,
    /// Template `PropertyTransitionBase` objects emitted on a single-root
    /// component for placed use sites with `transition=`.
    site_transitions: BTreeMap<SiteTransitionKey, u32>,
}

/// One target or source of a command-route follow motion before `board.made`
/// indices are mapped to plan [`primer_plan::ElementId`]s.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PendingFollowRef {
    File(ObjectId),
    Made { made: usize, position: u32 },
    Presentation,
}

/// Target of a `shared-element=` row before `board.made` indices are mapped to
/// plan [`primer_plan::ElementId`]s.
enum PendingSharedTarget {
    Made(usize),
    Use(primer_plan::ArmId),
}

/// Key of a `shared-element=` row before dynamic bindings are resolved.
enum PendingSharedKey {
    Static(StrId),
    Bound(ObjectId),
}

/// One `shared-element=` declaration gathered on a [`Board`] for
/// [`Emit::made_rows`].
struct PendingSharedElement {
    component: ComponentId,
    target: PendingSharedTarget,
    key: PendingSharedKey,
    meta: moves::SharedMeta,
}

/// One parentless engine object of a command-route follow definition.
pub(super) struct PendingFollowPart {
    pub(super) kind: u16,
    pub(super) constants: Vec<(u16, element::Held)>,
}

/// One command-route follow motion gathered for [`Emit::made_rows`].
pub(super) struct PendingFollow {
    pub(super) component: ComponentId,
    pub(super) arm: Option<primer_plan::ArmId>,
    pub(super) animation: u32,
    pub(super) source: PendingFollowRef,
    pub(super) targets: Vec<PendingFollowRef>,
    pub(super) parts: Vec<PendingFollowPart>,
}

/// One target slot of a command-route time-based animation or animator before
/// `board.made` indices are mapped to plan [`primer_plan::ElementId`]s.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PendingMotionTarget {
    File(ObjectId),
    Made { made: usize, position: u32 },
    Part(u32),
}

/// One parentless engine object of a command-route animation/animator definition.
pub(super) struct PendingMotionPart {
    pub(super) kind: u16,
    pub(super) constants: Vec<(u16, element::Held)>,
}

/// One command-route time-based animation or animator gathered for
/// [`Emit::made_rows`].
pub(super) struct PendingMotion {
    pub(super) component: ComponentId,
    pub(super) arm: Option<primer_plan::ArmId>,
    pub(super) definition: u32,
    pub(super) targets: Vec<PendingMotionTarget>,
    pub(super) inputs: Vec<(String, u32)>,
    pub(super) triggers: Vec<(String, u32)>,
    pub(super) has_events: bool,
    pub(super) parts: Vec<PendingMotionPart>,
}

/// Where an element made by command sits, decided when the plan's rows are
/// written ([`super::view`]) and read when the scene's records are drawn:
/// made with its instance at a seat in a file holder, or the root of a
/// created arm.
#[derive(Clone, Copy)]
pub(super) enum ViewMade {
    Instance { holder: ObjectId, seat: primer_plan::Seat },
    Arm(primer_plan::ArmId),
}

/// Where an element made by command is made: the top of what the instance
/// makes in an object the file holds at a seat, the root of a created arm,
/// or under the object at `position` of an earlier one, by its place among
/// the board's.
#[derive(Clone, Copy)]
enum MadeAt {
    Top { holder: ObjectId, seat: primer_plan::Seat },
    Arm(primer_plan::ArmId),
    Under { made: usize, position: u32 },
}

/// The local id the records of the first element made with its instance
/// count from: past every id an artboard's own records take, so that one
/// made is never read as one of them. Each made element's count on from
/// the last.
const MADE_BASE: u32 = 1 << 30;

/// The local id the editor's map gives the first placed component use of a
/// component (`PLACED_USE_BASE + use_index`): past both scene-file local ids
/// and [`MADE_BASE`] element description ids, and still within `i32::MAX`, so
/// each placed use has a unique id in `MapUse::local_id` without a host record.
const PLACED_USE_BASE: u32 = 3 << 29;

/// What an artboard is to the page's steps, beside its view.
struct Shows<'a, 'p> {
    /// Its checker id, used to decide whether its artboard writes a state
    /// machine ([`Emit::artboard_writes_machine`]).
    checked: Option<crate::checked::ComponentId>,
    /// A `fade` row presents it.
    fades: bool,
    /// It is a row of a page that a `move` row presents a component on:
    /// its artboard clips nothing, so the engine draws it as a page,
    /// whose own fade leaves a flight at its own strength (BUILD-37 probe
    /// 1c).
    unclipped: bool,
    /// Its elements that fly, in the order of its view, each keyed by its
    /// place, counted from 1 ([`moves::Moves::keyed`]).
    keyed: &'a [&'p str],
    /// Its steps, when a `custom` row presents it.
    upper: Option<&'a moves::Upper<'p>>,
    /// The route presentation timing when a `custom` or `fade` row presents it.
    timing: Option<PresentationTiming>,
    /// Every component with a view, by the checker's id: its own id and
    /// its artboard's name.
    named: &'a BTreeMap<crate::checked::ComponentId, (ComponentId, &'p str)>,
    moves: &'a moves::Moves<'p>,
}

/// One step of the page, as it is written on the page's artboard: its
/// name, the names of its two artboards, the index of its flight timeline
/// among the upper artboard's animations when it flies anything, and each
/// unit's outgoing and incoming element keys and flight keys.
struct PageStep {
    name: String,
    from: String,
    to: String,
    animation: Option<u32>,
    /// Each unit's four keys, and whether it transfers: a carried pair's
    /// one flight record, named as both its outgoing and its incoming one.
    units: Vec<([u32; 4], bool)>,
}

/// What a component's steps write: the halves its machine plays and the
/// page's records of them.
struct Stepped {
    plays: Vec<Play>,
    page: Vec<PageStep>,
}

/// What a fade or a step's opacity is keyed on, by local id: the record
/// whose opacity fades, the layout record whose overflow clips while it
/// fades when it has one, and the backdrop's layout record, whose
/// `display` shows it while it fades.
#[derive(Debug, Clone, Copy)]
struct Carrier {
    faded: u32,
    clip: Option<u32>,
    backdrop: u32,
}

/// One step a component's machine plays: its number, and its two halves.
struct Play {
    number: f32,
    entering: Half,
    exiting: Half,
}

/// One half of a step: its timeline's name, its layer's, and each flight
/// record it keys.
struct Half {
    timeline: String,
    layer: String,
    flights: Vec<Flown>,
}

/// A flight record a half keys, by local id: its fade from the half's
/// start to its end, none for a carried pair's one record, which flies the
/// living instance at full strength, and when its pair shares one
/// outline, the corners it runs from and to ([`moves::Pair::outline`]).
struct Flown {
    local_id: u32,
    fade: Option<(f32, f32)>,
    corners: Option<[[f32; 4]; 2]>,
    filter_blur: Option<[f32; 2]>,
    backdrop_blur: Option<[f32; 2]>,
}

impl Play {
    /// The plain fade: step 1, its timelines named by the events that say
    /// its halves have ended, flying nothing.
    fn fade() -> Play {
        use primer_plan::step_inputs::{ENTER_DONE_EVENT, EXIT_DONE_EVENT, FADE_STEP};
        let half = |timeline: &str, layer: &str| Half { timeline: timeline.to_owned(), layer: layer.to_owned(), flights: Vec::new() };
        Play { number: FADE_STEP, entering: half(ENTER_DONE_EVENT, "entering"), exiting: half(EXIT_DONE_EVENT, "exiting") }
    }
}

/// The records of a component a `fade` row presents that its fade keys, by
/// their local ids ([`Emit::fade_box`]).
#[derive(Debug, Clone, Copy)]
struct FadeBoxes {
    /// The fade box, whose opacity fades.
    wrapper: u32,
    /// Its layout record, whose overflow clips while it fades.
    wrapper_layout: u32,
    /// The backdrop's layout record, whose `display` shows it while the
    /// component fades.
    backdrop_layout: u32,
}

/// The border records of an element: none, one uniform `SolidColor` and
/// `BoxBorder` covering all four sides, or one pair per active side
/// (`[top, right, bottom, left]`) when sides differ in color or style.
#[derive(Debug, Clone, Copy)]
enum DrawnBorder {
    None,
    Uniform { color: u32, border: u32 },
    Sides([Option<(u32, u32)>; 4]),
}

/// Engine record local IDs emitted for `<shader>`, `<model3d>`, and `<scene3d>`
/// graphics nodes and their child input slots, used when binding `keyframes`
/// tracks in [`Emit::graphics_join_tracks`].
#[derive(Debug, Default)]
pub(super) struct GraphicsDrawn {
    pub(super) model3d: Option<u32>,
    pub(super) shader: Option<u32>,
    pub(super) shader_inputs: HashMap<String, (u32, crate::checked::ShaderInputKind)>,
    pub(super) scene3d: Option<u32>,
    pub(super) scene3d_inputs: HashMap<String, (u32, crate::checked::Scene3dInputKind)>,
}

/// The records of one element that its look lands in, by their local ids.
#[derive(Debug, Clone, Copy)]
struct Drawn {
    /// Its box: its layout style is found by it once written.
    at: u32,
    layout: u32,
    /// When a non-`scroll` box uses `overflow-x`/`overflow-y` `"scroll"` or
    /// `"auto"`, the inner scroll-content `LayoutCssStyle` that mirrors
    /// container-inner layout properties (`flex-*`, `align-*`, `justify-*`,
    /// `gap`) for native scrolling while `layout` stays intact for DOM CSS.
    content_layout: Option<u32>,
    background: Option<u32>,
    /// Its outer shadow's color, feather and `BoxShadow` records.
    shadow: Option<(u32, u32, u32)>,
    /// Its `BoxFilter` (`61006`) record, when CSS `filter` or `backdrop-filter` is active.
    box_filter: Option<u32>,
    border: DrawnBorder,
    text: Option<Texted>,
    /// A paragraph's `TextBase`, whose runs draw its styles and words.
    paragraph: Option<u32>,
    /// Whether this is a run of a paragraph, which has no box or `TextBase`
    /// of its own.
    run: bool,
    /// Whether its text is an `input`'s field, which is no `Text`.
    field: bool,
    /// An `input`'s placeholder: a text's look lands there too, and its
    /// color at a third, unless a `::placeholder` gives the placeholder's
    /// own ([`Record::HintColor`]).
    hint: Option<Texted>,
    /// Whether a `::placeholder` gives the placeholder's color.
    hint_colored: bool,
    /// The colors of an `input`'s caret and its selection, which its text's
    /// color lands in too: the caret's as it is, the selection's at a
    /// third ([`ValueKind::Faded`]).
    marks: Option<(u32, u32)>,
    /// A `symbol`'s paints left to the current color, where its `color`
    /// lands as a text's does: their place among the element's paints
    /// ([`element::Writing::paints`]), from and past.
    paints: Option<(usize, usize)>,
}

/// One step on [`Emit::drawn`]'s explicit work stack, so deeply nested views
/// do not grow the call stack.
enum DrawStep<'p> {
    List {
        nodes: &'p [ViewNode],
        parent: u32,
        above: Option<&'p ElementDecl>,
        floats_all: bool,
    },
    Node {
        node: &'p ViewNode,
        parent: u32,
        above: Option<&'p ElementDecl>,
        side: bool,
        floats: bool,
    },
    HostTag {
        tag_index: usize,
        parent: u32,
        floats: bool,
    },
    AfterElement {
        around: bool,
        prev_color_eased: Option<(look::ColorSource, &'p Eased, words::Reduced)>,
        pop_path: bool,
    },
    AfterMade {
        around: Option<usize>,
        prev_color_eased: Option<(look::ColorSource, &'p Eased, words::Reduced)>,
        pop_path: bool,
    },
}

/// What [`Emit::drawn_element`] leaves for [`Emit::drawn`] to draw next and
/// restore once the element's children are drawn.
enum DrawnChildren<'p> {
    Element {
        holder: u32,
        around: bool,
        prev_color_eased: Option<(look::ColorSource, &'p Eased, words::Reduced)>,
    },
    Made {
        holder: u32,
        around: Option<usize>,
        prev_color_eased: Option<(look::ColorSource, &'p Eased, words::Reduced)>,
    },
}

/// The event records of an artboard, each when something raises it:
/// an `input`'s edit and Return.
#[derive(Debug, Clone, Copy)]
struct Events {
    change: Option<u32>,
    submit: Option<u32>,
}

/// The records of an element's text.
#[derive(Debug, Clone, Copy)]
struct Texted {
    text: u32,
    style: u32,
    color: u32,
    weight: u32,
    optical: u32,
    decoration: Option<u32>,
    css_text: Option<u32>,
}

/// The records of an `input`'s field that the look and the machine write.
#[derive(Debug, Clone, Copy)]
struct FieldRecords {
    /// The field's text, its style, color and axes.
    field: Texted,
    /// Its focus.
    focus: u32,
    /// Its caret's and its selection's colors.
    caret: u32,
    selection: u32,
    /// The box the field sits in, which draws nothing of its own: hidden
    /// with its opacity while the host places the platform's field.
    words: u32,
    /// The placeholder's text and run, and its holder's layout record.
    hint: Option<(Texted, u32, u32)>,
}

impl Drawn {
    /// A box with only its `LayoutComponent` and `LayoutCssStyle` records
    /// (used for host-read tags that draw nothing and carry a layout box).
    fn host_box(at: u32, layout: u32) -> Self {
        Self {
            at,
            layout,
            content_layout: None,
            background: None,
            shadow: None,
            box_filter: None,
            border: DrawnBorder::None,
            text: None,
            paragraph: None,
            run: false,
            field: false,
            hint: None,
            hint_colored: false,
            marks: None,
            paints: None,
        }
    }

    /// The record `record` is, for each but the layout style, which is
    /// written after every box; `None` when the element has none. Used for
    /// single-record lookups and for the unwritten-initial pass (`lands`).
    fn local(self, record: Record) -> Option<u32> {
        if self.run {
            return match record {
                Record::TextStyle => self.text.map(|text| text.style),
                Record::TextColor => self.text.map(|text| text.color),
                Record::Optical => self.text.map(|text| text.optical),
                Record::Weight => self.text.map(|text| text.weight),
                Record::TextDecoration => self.text.and_then(|text| text.decoration),
                Record::TextCss => self.text.and_then(|text| text.css_text),
                _ => None,
            };
        }
        let side = |index: usize| match self.border {
            DrawnBorder::Sides(sides) => sides.get(index).copied().flatten(),
            _ => None,
        };
        match record {
            Record::Element => Some(self.at),
            Record::Layout => Some(self.layout),
            Record::Style => None,
            Record::Background => self.background,
            Record::ShadowColor => self.shadow.map(|(color, _, _)| color),
            Record::ShadowFeather => self.shadow.map(|(_, feather, _)| feather),
            Record::ShadowBox => self.shadow.map(|(_, _, box_shadow)| box_shadow),
            Record::BoxFilter => self.box_filter,
            Record::BorderColor => match self.border {
                DrawnBorder::Uniform { color, .. } => Some(color),
                _ => None,
            },
            Record::BorderStyle => match self.border {
                DrawnBorder::Uniform { border, .. } => Some(border),
                _ => None,
            },
            Record::BorderTopColor => side(0).map(|(color, _)| color),
            Record::BorderRightColor => side(1).map(|(color, _)| color),
            Record::BorderBottomColor => side(2).map(|(color, _)| color),
            Record::BorderLeftColor => side(3).map(|(color, _)| color),
            Record::BorderTopStyle => side(0).map(|(_, border)| border),
            Record::BorderRightStyle => side(1).map(|(_, border)| border),
            Record::BorderBottomStyle => side(2).map(|(_, border)| border),
            Record::BorderLeftStyle => side(3).map(|(_, border)| border),
            Record::Text => self.paragraph.or_else(|| self.text.filter(|_| !self.field).map(|text| text.text)),
            Record::Field => self.text.filter(|_| self.field).map(|text| text.text),
            Record::TextStyle => self.text.map(|text| text.style),
            Record::TextCss => self.text.filter(|_| !self.field).and_then(|text| text.css_text),
            Record::TextColor => self.text.map(|text| text.color),
            Record::Optical => self.text.map(|text| text.optical),
            Record::Weight => self.text.map(|text| text.weight),
            Record::TextDecoration => self.text.and_then(|text| text.decoration),
            Record::HintColor => self.hint.filter(|_| self.hint_colored).map(|hint| hint.color),
        }
    }

    /// Every record `record` writes into: up to four when a uniform
    /// `border-color` or `border-style` lands on a per-side border, else
    /// [`Self::local`].
    pub(super) fn locals(self, record: Record) -> [Option<u32>; 4] {
        match (record, self.border) {
            (Record::BorderColor, DrawnBorder::Sides(sides)) => sides.map(|side| side.map(|(color, _)| color)),
            (Record::BorderStyle, DrawnBorder::Sides(sides)) => sides.map(|side| side.map(|(_, border)| border)),
            _ => [self.local(record), None, None, None],
        }
    }

    /// Like [`Self::locals`], also mirroring container-inner layout properties
    /// (`flex-*`, `justify-*`, `align-*`, `gap`, `row-gap`, `column-gap`) onto
    /// `content_layout` when the element uses an overflow-scroll inner content box.
    pub(super) fn locals_for_property(self, record: Record, property_name: &str) -> [Option<u32>; 4] {
        if record == Record::Layout
            && let Some(content_layout) = self.content_layout
            && matches!(
                property_name,
                "flex-direction"
                    | "justify-content"
                    | "align-items"
                    | "flex-wrap"
                    | "align-content"
                    | "gap"
                    | "row-gap"
                    | "column-gap"
            )
        {
            return [Some(self.layout), Some(content_layout), None, None];
        }
        self.locals(record)
    }

    /// Whether `record` is one of its records a property lands in: one it
    /// has ([`Self::local`]), or a text's color on a `symbol` with a paint
    /// that follows its `color`, which lands in each such paint. A drawing
    /// whose paints all keep their own colors follows no `color`, as the
    /// checker has it ([`crate::checked::Symbol::follows_color`]).
    fn lands(self, record: Record) -> bool {
        self.local(record).is_some() || (record == Record::TextColor && self.paints.is_some_and(|(from, past)| past > from))
    }

    /// The record of an `input`'s placeholder that `record` is, for each
    /// of a text's records; its color only while no `::placeholder` gives
    /// one, and then at a third ([`Self::aimed`]).
    fn hinted(self, record: Record) -> Option<u32> {
        let hint = self.hint?;
        match record {
            Record::Text => Some(hint.text),
            Record::TextStyle => Some(hint.style),
            Record::TextColor => Some(hint.color).filter(|_| !self.hint_colored),
            Record::Optical => Some(hint.optical),
            Record::Weight => Some(hint.weight),
            _ => None,
        }
    }
}

/// The key of the binding the machine writes to an `input`'s engine copy
/// from whether the host places the platform's own controls: its words'
/// opacity, its placeholder's `display` and its focus, each where nothing
/// else decides it. The record under its box is not among them: a screen
/// reader reads the field in its place either way.
pub(super) const PLATFORM_KEY: &str = "platform controls";
/// The key of the binding the machine writes to an `input`'s focus when
/// its `disabled=` is worked out: refused while the host places the
/// platform's controls, and while it is disabled.
/// Internal binding keys for attached `shader-effect` and `shader-paint`
/// properties so they never collide with the owner element's own `opacity` /
/// `paused` bindings.
pub(super) const SHADER_EFFECT_ENABLED_KEY: &str = "$shader-effect:enabled";
pub(super) const SHADER_EFFECT_MAX_SAMPLE_OFFSET_KEY: &str = "$shader-effect:max-sample-offset";
pub(super) const SHADER_EFFECT_PAUSED_KEY: &str = "$shader-effect:paused";
pub(super) const SHADER_EFFECT_TIME_SCALE_KEY: &str = "$shader-effect:time-scale";
pub(super) const SHADER_EFFECT_RESOLUTION_SCALE_KEY: &str = "$shader-effect:resolution-scale";
pub(super) const SHADER_PAINT_OPACITY_KEY: &str = "$shader-paint:opacity";
pub(super) const SHADER_PAINT_PAUSED_KEY: &str = "$shader-paint:paused";
pub(super) const SHADER_PAINT_TIME_SCALE_KEY: &str = "$shader-paint:time-scale";

pub(super) const FIELD_FOCUS_KEY: &str = "field focus";

/// Whether `element`'s `disabled=` is written out true.
fn written_disabled(meter: &Meter, element: &ElementDecl) -> bool {
    match &element.disabled {
        Some(Shown::Bound(expr) | Shown::Fixed(expr)) => matches!(semantics::written(meter, expr), Some(Value::Bool(true))),
        _ => false,
    }
}

/// The engine's kinds of object a library's tag may name that go under
/// an element's text, not its box: a text's modifiers
/// ([`Emit::tag_records`]).
const TEXT_KINDS: &[&str] = &["TextModifierGroup"];

/// For each kind of object a library's tag may name whose properties
/// take effect only with a flag set: the kind, the property that holds
/// its flags, and for each property the flags it sets. A text modifier
/// group changes only what its flags say; its opacity is the group's
/// own blended toward the text's (`INVERT_OPACITY`), so `opacity=0`
/// hides the words its ranges cover and leaves the rest.
const ENGINE_FLAGS: &[(&str, &str, &[(&str, u32)])] = &[(
    "TextModifierGroup",
    "modifierFlags",
    &[("opacity", MODIFY_OPACITY | INVERT_OPACITY), ("x", MODIFY_TRANSLATION), ("y", MODIFY_TRANSLATION), ("rotation", MODIFY_ROTATION), ("scaleX", MODIFY_SCALE), ("scaleY", MODIFY_SCALE), ("originX", MODIFY_ORIGIN), ("originY", MODIFY_ORIGIN)],
)];
/// A text modifier group's flags (`TextModifierFlags` in the engine).
const MODIFY_ORIGIN: u32 = 1 << 0;
const MODIFY_TRANSLATION: u32 = 1 << 2;
const MODIFY_ROTATION: u32 = 1 << 3;
const MODIFY_SCALE: u32 = 1 << 4;
const MODIFY_OPACITY: u32 = 1 << 5;
const INVERT_OPACITY: u32 = 1 << 6;

/// A listener's type: text typed in the field it is on.
const LISTEN_TEXT: u32 = 8;
/// A listener's type: a key pressed in the field it is on.
const LISTEN_KEYBOARD: u32 = 15;
/// The key a field's `submit` listener hears: Return.
const KEY_ENTER: u32 = 257;
/// A keyboard input's key that matches every key.
const KEY_ANY: u32 = u32::MAX;
/// The engine's modifier keys, each a bit of a keyboard input's
/// modifiers: Shift, Control, Alt and the system key. An input matches
/// one set of them exactly, so one input for each set matches a key
/// pressed with any.
const MODIFIER_BITS: u32 = 4;
const MODIFIER_SETS: u32 = 1 << MODIFIER_BITS;
/// A key's phases: pressed, and pressed or held.
const PHASE_DOWN: u32 = 1;
const PHASE_DOWN_REPEAT: u32 = 3;
/// `written`, a color as written, at a third ([`primer_plan::property::look::faded`]), written as
/// `#rrggbbaa`: the placeholder's color on a side of a `class=` choice
/// whose style gives no `::placeholder`. `None` for no color.
pub(crate) fn faded_written(written: &str) -> Option<String> {
    let color = primer_plan::property::look::faded(primer_plan::property::look::color(written)?);
    Some(format!("#{:06x}{:02x}", color & 0x00FF_FFFF, color >> 24))
}

/// The width of an `input`'s caret, as the engine draws it.
const CARET_WIDTH: f32 = 1.0;

/// `properties` with `key` set to `value`: the one it holds replaced, as
/// a later value of the look replaces an earlier one, or one more.
fn put(properties: &mut Vec<RuntimeProperty>, key: u16, value: V) {
    match properties.iter_mut().find(|one| one.key == key) { // unmetered: charged by every caller, one for each property it holds
        Some(one) => one.value = value,
        None => properties.push(property(key, value)),
    }
}

fn property(key: u16, value: V) -> RuntimeProperty {
    RuntimeProperty { key, value }
}

/// The opacity a `symbol`'s `paint` is drawn at, which is its shape's: a
/// paint left to the current color takes the element's `color` whole, so
/// the opacity it was drawn with (the alpha the reader kept in its color)
/// is its shape's; a paint of its own color keeps its alpha in its color.
fn opacity(paint: SymbolPaint) -> f64 {
    if !paint.current {
        return 1.0;
    }
    let [alpha, ..] = paint.color.to_be_bytes();
    f64::from(alpha) / 255.0
}

/// Whether each vertex of a keyed `path`'s one shape, in order across its
/// contours, has a handle of some length under its resting `d` or under
/// any `d` its animation keys (UNIV-7802): written with both handles, so
/// a key of either lands in a record that has it.
fn keyed_curves(meter: &Meter, shapes: &[SymbolShape], shaped: &KeyedShape) -> Vec<bool> {
    let handled = |vertex: &crate::checked::SymbolVertex| vertex.in_distance.abs() > f64::EPSILON || vertex.out_distance.abs() > f64::EPSILON;
    let Some(shape) = shapes.first() else { return Vec::new() };
    // unmetered: each vertex once, charged as the drawing was walked
    let mut curved: Vec<bool> = shape.contours.iter().flat_map(|contour| contour.vertices.iter().map(handled)).collect();
    for contours in meter.each(&shaped.contours) {
        // unmetered: as above
        for (at, vertex) in contours.iter().flat_map(|contour| contour.vertices.iter()).enumerate() {
            if let Some(slot) = curved.get_mut(at) {
                *slot |= handled(vertex);
            }
        }
    }
    curved
}

/// The records of an `svg`'s parts a key lands in, by each part's span
/// (UNIV-7827): its node, any origin wrapper nodes keyed by a descendant
/// `path`'s `d` (UNIV-8001), and each of its shapes' paints.
#[derive(Debug, Default)]
pub(super) struct PartRecords {
    pub(super) nodes: HashMap<Span, u32>,
    pub(super) shapes: HashMap<Span, Vec<ShapeIds>>,
    pub(super) origins: HashMap<Span, OriginNodes>,
    /// Emitted `ShapeBase` local ids paired with whether each shape owns a `StrokeBase`.
    pub(super) shape_nodes: Vec<(u32, bool)>,
}

/// Wrapper nodes of a moved part whose box varies with a keyed `d`
/// (UNIV-8001): the first `above` node, the origin wrapper directly above
/// the part's node, and the inverse-origin wrapper directly beneath it.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct OriginNodes {
    pub(super) above: Option<u32>,
    pub(super) origin: Option<u32>,
    pub(super) inverse: Option<u32>,
}

/// The records of one drawn shape a key lands in: its fill's color, and
/// its stroke and the stroke's color; and each copy of its own contours
/// written, its fill's and its stroke's drawn apart, each its vertices'
/// local ids in order, contour by contour, which a keyed `d` lands in
/// (UNIV-7802).
#[derive(Debug, Default, Clone)]
pub(super) struct ShapeIds {
    /// Emitted `ShapeBase` local ids paired with whether each shape owns a `StrokeBase`.
    pub(super) shapes: Vec<(u32, bool)>,
    pub(super) fill: Option<u32>,
    pub(super) stroke: Option<(u32, u32)>,
    /// The two dashes of a stroke whose dashes are keyed: the dash and
    /// the gap ([`Emit::shape_dashes`]).
    pub(super) dashes: Option<(u32, u32)>,
    /// The `TrimPathBase` emitted under a trimmed stroke ([`Emit::shape_trim`]).
    pub(super) trim: Option<u32>,
    pub(super) vertices: Vec<Vec<u32>>,
}

/// The engine's dash and gap for `dash`, a keyed stroke's dashes as read:
/// `dash - offset` and the gap, so its dash draws the line from its start
/// as far as SVG's does ([`Emit::shape_dashes`]). None where they are not
/// one dash and one gap, which the checker refuses.
pub(super) fn dash_lengths(dash: &rive_compiler_svg::VectorDash) -> Option<[f64; 2]> {
    match dash.lengths.as_slice() {
        [on, off] => Some([on - dash.offset, *off]),
        _ => None,
    }
}

/// A picture's side in pixels as the engine holds it, an `f32`. The
/// checker lets no side past [`crate::limits::MAX_PICTURE_SIDE`], 8,192,
/// which a `u16` holds and an `f32` holds exactly.
fn picture_side(pixels: u32) -> f32 {
    f32::from(u16::try_from(pixels).unwrap_or(u16::MAX))
}

/// `written` in the encoder's form: a mapping of each kind to its record
/// field, which changes no value.
fn record_value(written: Written) -> V {
    match written {
        Written::Number(value) => V::Double(value),
        Written::Unsigned(value) => V::Uint(value),
        Written::Bool(value) => V::Bool(value),
        Written::Color(value) => V::Color(value),
        Written::Text(value) => V::String(value),
    }
}

/// A value as an author would read it in an error: a number as the
/// language shows it, a text quoted and cut after 64 characters.
fn shown_value(value: &Value) -> String {
    match value {
        Value::Number(number) => number.text(),
        Value::Bool(value) => value.to_string(),
        Value::Text(text) => {
            let mut cut: String = text.chars().take(64).collect(); // unmetered: at most 64
            if cut.len() < text.len() {
                cut.push('…');
            }
            format!("\"{cut}\"")
        }
        _ => "this value".to_owned(),
    }
}

impl<'m> Board<'m> {
    /// Notes that `eases`, the targets of the key `name`, eases as the last
    /// of `transitions` that covers `name` says ([`Eased::of`]), when one
    /// does.
    fn eases(&mut self, transitions: Option<&'m [Eased]>, name: &str, eases: Eases) -> Option<(&'m Eased, words::Reduced)> {
        self.meter.charge(1);
        let eased = transitions.and_then(|transitions| Eased::of(transitions, name))?;
        let reduced = words::eased(name)?;
        self.eased.push((eases, eased, reduced));
        Some((eased, reduced))
    }

    /// Notes that the rows `from` to `to` of the address at `address`,
    /// which an element added by following the key `name` of the element
    /// that wrote the address ([`Self::follow`]), ease by the following
    /// element's `transitions` when one covers `name`. Else a color eases
    /// as the nearest ancestor on the way up to its source that covers
    /// `color` does, as CSS's inherited color shows each value of that
    /// ancestor's transition; a text size that follows the view's first
    /// follows a sibling, not a parent, and lands at once.
    fn follows_eased(&mut self, transitions: Option<&'m [Eased]>, name: &str, color_source: Option<look::ColorSource>, address: usize, (from, to): (usize, usize)) {
        let rows = Eases::Rows { address, from, to };
        if transitions.and_then(|transitions| Eased::of(transitions, name)).is_some() {
            self.eases(transitions, name, rows);
            return;
        }
        let Some(source) = color_source else {
            return;
        };
        if let Some((active, eased, reduced)) = self.color_eased
            && active == source
        {
            self.eased.push((rows, eased, reduced));
        }
    }
}

impl Board<'_> {
    /// The box or host `local_id`, drawn inside each side around it.
    fn drawn_inside(&mut self, local_id: u32) {
        let meter = self.meter;
        for side in meter.each(&self.sides_around) {
            self.inside.push((*side, local_id));
        }
    }

    /// Write a record of `type_key`; its local id.
    fn push(&mut self, type_key: u16, properties: Vec<RuntimeProperty>) -> u32 {
        let units = properties.len().saturating_add(1);
        self.meter.charge(units);
        self.written = self.written.saturating_add(units);
        let id = u32::try_from(self.records.len()).unwrap_or(u32::MAX);
        self.records.push(RuntimeObjectRecord { type_key, properties });
        id
    }

    fn set(&mut self, local_id: u32, key: u16, value: V) {
        self.meter.charge(1);
        self.written = self.written.saturating_add(1);
        if let Some(record) = usize::try_from(local_id).ok().and_then(|at| self.records.get_mut(at)) {
            record.properties.push(property(key, value));
        }
    }

    /// Set `key` of the record `local_id` to `value`, replacing the value
    /// it holds ([`put`]).
    fn put(&mut self, local_id: u32, key: u16, value: V) {
        let Some(record) = usize::try_from(local_id).ok().and_then(|at| self.records.get_mut(at)) else { return };
        self.meter.charge(record.properties.len().saturating_add(1));
        let before = record.properties.len();
        put(&mut record.properties, key, value);
        if record.properties.len() > before {
            self.written = self.written.saturating_add(1);
        }
    }

    /// Set `key` of the record `local_id` to `value` as [`Board::put`]
    /// does, and in the description of the element that draws it, if one
    /// does, so the record it is written whole from holds it too.
    pub(super) fn put_drawn(&mut self, local_id: u32, key: u16, value: V) {
        self.meter.charge(super::code::find(self.placed.len(), 1));
        let after = self.placed.partition_point(|placed| placed.base <= local_id); // unmetered: charged above
        let placed = after.checked_sub(1).and_then(|last| self.placed.get_mut(last));
        if let Some((placed, position)) = placed.and_then(|placed| placed.position(local_id).map(|position| (placed, position))) {
            if let Some(object) = placed.description.objects.get_mut(position) {
                self.meter.charge(object.constants.len().saturating_add(1));
                match object.constants.iter_mut().find(|one| one.key == key) { // unmetered: charged above
                    Some(one) => one.value = element::Held::Value(value.clone()),
                    None => object.constants.push(element::Constant { key, value: element::Held::Value(value.clone()) }),
                }
            }
        }
        self.put(local_id, key, value);
    }

    /// Each of `targets`, of the element whose box is `at`, one more target
    /// of the address at `address`, written already: a text or a border
    /// that follows a `color` the machine works out, or a text with no
    /// `font-size` that follows the component's `1rem` sizer. The rows they
    /// take in the address, from and to.
    fn follow(&mut self, address: usize, targets: Vec<(Target, bool)>, at: u32) -> (usize, usize) {
        let meter = self.meter;
        let rows = |board: &Self| board.properties.get(address).map_or(0, |one| one.targets.len());
        let from = rows(self);
        for (target, styled) in meter.each(targets) {
            let row = self.properties.get_mut(address).map(|one| {
                one.targets.push(target);
                one.targets.len().saturating_sub(1)
            });
            if let (true, Some(row)) = (styled, row) {
                self.restyled.push((address, row, at));
            }
        }
        (from, rows(self))
    }

    /// The value the record `local_id` holds of `key`, as written so far:
    /// the last written, as the engine reads it.
    fn holds(&self, local_id: u32, key: u16) -> Option<&V> {
        let record = usize::try_from(local_id).ok().and_then(|at| self.records.get(at))?;
        self.meter.charge(record.properties.len().saturating_add(1));
        record.properties.iter().rev().find(|one| one.key == key).map(|one| &one.value) // unmetered: charged above
    }

    /// The value the layout style of the box `at` holds of `key`, as
    /// written so far: an element's in its description, else one put on
    /// the board ([`Records::put_style`]).
    fn style_holds(&self, at: u32, key: u16) -> Option<&V> {
        self.meter.charge(super::code::find(self.placed.len(), 1));
        let after = self.placed.partition_point(|placed| placed.base <= at); // unmetered: charged above
        let placed = after.checked_sub(1).and_then(|last| self.placed.get(last));
        if let Some((placed, position)) = placed.and_then(|placed| Some((placed, placed.position(at)?))) {
            let style = placed.description.style_of(position)?;
            let constants = &placed.description.objects.get(style)?.constants;
            if constants.is_empty() {
                return None;
            }
            self.meter.charge(constants.len().saturating_add(1));
            return constants.iter().find(|one| one.key == key).and_then(|one| match &one.value { // unmetered: charged above
                element::Held::Value(value) => Some(value),
                _ => None,
            });
        }
        let properties = self.styled.get(&at)?;
        self.meter.charge(properties.len().saturating_add(1));
        properties.iter().find(|one| one.key == key).map(|one| &one.value) // unmetered: charged above
    }

    /// The description of each element of its view, those its artboard
    /// holds and then those made with its instance: what names the file's
    /// assets.
    fn descriptions(&self) -> impl Iterator<Item = &element::Description<'_>> {
        self.placed.iter().map(|placed| &placed.description).chain(self.made.iter().map(|made| &made.description)) // unmetered: an iterator, each caller walks it through the meter
    }

    /// The local id the next record takes.
    fn next(&self) -> u32 {
        u32::try_from(self.records.len()).unwrap_or(u32::MAX)
    }

    /// The flight key of the element or use whose `id` is `id`, when it
    /// flies: its place among those that fly, counted from 1.
    fn flight_key(&self, id: &str) -> Option<u32> {
        self.meter.charge(1);
        self.flying.get(id).copied()
    }
}

/// Where a property of an element's records is written: the board, for a
/// use's records, or the element's own description as it is written
/// ([`element::Writing`]).
trait Records {
    /// Write `key` of the record `local_id` as `value`, after what it holds.
    fn set(&mut self, local_id: u32, key: u16, value: V);
    /// Set `key` of the record `local_id` to `value`, replacing the value
    /// it holds ([`put`]).
    fn put(&mut self, local_id: u32, key: u16, value: V);
    /// Set `key` of the layout style of the box `at`, written after every
    /// box, to `value` ([`put`]).
    fn put_style(&mut self, at: u32, key: u16, value: V);
    /// The colors of the paints of a `symbol` or `svg` left to the current
    /// color, from and past their place ([`Drawn::paints`]).
    fn paints(&self, from: usize, past: usize) -> Vec<u32>;
}

impl Records for Board<'_> {
    fn set(&mut self, local_id: u32, key: u16, value: V) {
        Board::set(self, local_id, key, value);
    }

    fn put(&mut self, local_id: u32, key: u16, value: V) {
        Board::put(self, local_id, key, value);
    }

    fn put_style(&mut self, at: u32, key: u16, value: V) {
        let properties = self.styled.entry(at).or_default();
        self.meter.charge(properties.len().saturating_add(1));
        let before = properties.len();
        put(properties, key, value);
        if properties.len() > before {
            self.written = self.written.saturating_add(1);
        }
    }

    /// A use draws no paints of its own.
    fn paints(&self, _from: usize, _past: usize) -> Vec<u32> {
        Vec::new()
    }
}

/// Whether `element` directly holds a component `use` or `for` that is not
/// placed (reachable only under the test-only `compile_with_scene_made_in`
/// oracle switch where components stay in the scene file).
pub(super) fn made_has_unplaced_use(element: &ElementDecl, checked: crate::checked::ComponentId, placed_uses: &HashSet<(crate::checked::ComponentId, Span)>) -> bool {
    // unmetered: an element's children, each placed once
    for child in &element.children {
        match child {
            ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) if !placed_uses.contains(&(checked, used.span)) => return true,
            ViewNode::Element(_) | ViewNode::Use(_) | ViewNode::For(_) | ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::Children { .. } => {}
        }
    }
    false
}

/// The arms of one component's view chosen for the created route
/// (`ArmRoute::Created`) by [`Emit::arm_can_create`], keyed by each arm's
/// root element or placed use span.
#[derive(Default)]
pub(super) struct CreatedArms {
    spans: HashSet<Span>,
}

impl CreatedArms {
    /// Whether `node` is an arm root chosen for `ArmRoute::Created`.
    pub(super) fn has(&self, node: &ViewNode) -> bool {
        match node {
            ViewNode::Element(element) => self.spans.contains(&element.span),
            ViewNode::Use(used) => self.spans.contains(&used.span),
            ViewNode::Children { .. } => true,
            _ => false,
        }
    }

    /// Whether `node` is an `if` or `match` with at least one created arm.
    pub(super) fn any_in(&self, node: &ViewNode) -> bool {
        match node {
            ViewNode::If { then, otherwise, .. } => self.has(then) || otherwise.as_deref().is_some_and(|arm| self.has(arm)),
            ViewNode::Match { cases, .. } => cases.iter().any(|case| self.has(&case.shows)), // unmetered: cases of one match
            _ => false,
        }
    }

    /// Whether `node` is an `if` or `match` whose every arm is created.
    pub(super) fn all_in(&self, node: &ViewNode) -> bool {
        match node {
            ViewNode::If { then, otherwise, .. } => self.has(then) && otherwise.as_deref().is_none_or(|arm| self.has(arm)),
            ViewNode::Match { cases, .. } => !cases.is_empty() && cases.iter().all(|case| self.has(&case.shows)), // unmetered: cases of one match
            _ => false,
        }
    }
}

/// State carried through one pass of [`Emit::decide_nodes`].
struct ArmWalk {
    checked: crate::checked::ComponentId,
    created: HashSet<Span>,
}

/// Position context for one arm passed to [`Emit::arm_can_create`].
#[derive(Clone, Copy)]
struct ArmPlace {
    seatable: bool,
    order: usize,
    in_instance_made: bool,
}

/// Whether an `svg` element's `shader-paint` will emit zero `ShapeBase`
/// owners because it reads `p.stroke_uv` and every drawn shape in the `<svg>`
/// is fill-only (no `StrokeBase`). Both `emit::view` (plan bindings) and
/// `emit::scene` (scene records) consult this so no orphaned reactive binding
/// is ever emitted.
pub(super) fn svg_paint_skips_all_shapes(
    meter: &crate::check::meter::Meter,
    element: &ElementDecl,
    paint: &crate::checked::ShaderPaint,
) -> bool {
    if !paint.uses_stroke_uv {
        return false;
    }
    let Some(svg) = &element.svg else {
        return false;
    };
    fn walk_parts(
        meter: &crate::check::meter::Meter,
        parts: &[ElementDecl],
        any_drawn: &mut bool,
        any_stroked: &mut bool,
    ) {
        for part_el in meter.each(parts) {
            let Some(part) = &part_el.part else { continue };
            for shape in meter.each(&part.shapes) {
                if shape.fill.is_some() || shape.stroke.is_some() {
                    *any_drawn = true;
                }
                if shape.stroke.is_some() {
                    *any_stroked = true;
                }
            }
            walk_parts(meter, &part.parts, any_drawn, any_stroked);
        }
    }
    let mut any_drawn = false;
    let mut any_stroked = false;
    walk_parts(meter, &svg.parts, &mut any_drawn, &mut any_stroked);
    any_drawn && !any_stroked
}

impl<'p> Emit<'p> {
    /// The one authority for whether `component`'s artboard writes a
    /// `StateMachineBase` (called by [`Self::board`] when emitting listeners):
    /// a scene-file `animator` block (`has_file_animator`), a scene-file
    /// time-based animation (`has_file_motion`), a `fade` or `move` route
    /// presentation, any host-route `use` or `for`, `swiperight=`/`swipeleft=`,
    /// `input`, or `scroll`. Element `press=` handlers
    /// (`LayoutCssStyle.pressable`), styled run `press=` handlers
    /// (`TextValueRun.pressable`), and command-route animations/animators do
    /// not require a scene-file state machine.
    fn artboard_writes_machine(
        &self,
        checked: crate::checked::ComponentId,
        component: &'p ComponentDecl,
        has_file_motion: bool,
        has_file_animator: bool,
    ) -> bool {
        if has_file_animator || has_file_motion {
            return true;
        }
        if let Some(router) = self.root().and_then(|root| root.router.as_ref()) {
            let presented = self
                .m()
                .each(&router.routes)
                .any(|route| route.component == checked && matches!(route.presentation, crate::checked::Presentation::Fade | crate::checked::Presentation::Custom));
            if presented {
                return true;
            }
        }
        let mut visited = vec![false; self.program.components.len()]; // unmetered: one per component
        if let Some(slot) = visited.get_mut(checked.0) {
            *slot = true;
        }
        let mut pending: Vec<(crate::checked::ComponentId, &'p ViewNode)> =
            self.m().each(component.view.iter().rev()).map(|node| (checked, node)).collect();
        // unmetered: each node once, charged as pushed
        while let Some((owner_checked, node)) = pending.pop() {
            match node {
                ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) => {
                    if !self.use_placed(owner_checked, used) {
                        return true;
                    }
                    if let Some(slot) = visited.get_mut(used.component.0)
                        && !*slot
                        && let Some(target) = self.program.components.get(used.component.0)
                    {
                        *slot = true;
                        pending.extend(self.m().each(target.view.iter().rev()).map(|child| (used.component, child)));
                    }
                }
                ViewNode::Element(element) => {
                    if element.swiperight.is_some()
                        || element.swipeleft.is_some()
                        || element.swipeup.is_some()
                        || element.swipedown.is_some()
                        || element.input.is_some()
                        || element.tag.text == "scroll"
                    {
                        return true;
                    }
                    pending.extend(self.m().each(element.children.iter().rev()).map(|child| (owner_checked, child)));
                }
                ViewNode::If { then, otherwise, .. } => {
                    if let Some(otherwise) = otherwise {
                        pending.push((owner_checked, otherwise));
                    }
                    pending.push((owner_checked, then));
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.m().each(cases.iter().rev()) {
                        pending.push((owner_checked, &case.shows));
                    }
                }
                ViewNode::Children { .. } => {}
            }
        }
        false
    }

    /// Whether any route of the root router uses `Presentation::Custom`.
    fn has_move_route(&self) -> bool {
        self.root()
            .and_then(|root| root.router.as_ref())
            .is_some_and(|router| self.m().each(&router.routes).any(|route| route.presentation == crate::checked::Presentation::Custom))
    }
}

/// Whether a component's top-level root elements (static roots or top-level
/// `if`/`match` arm roots) own a `SemanticDataBase` record whose `isHidden`
/// state is statically true or dynamically bound.
#[derive(Clone, Copy, Default)]
pub(super) struct RootHiding {
    pub(super) static_hidden: bool,
    pub(super) dynamic_hidden: bool,
}

/// Whether `view` has any direct top-level `use` (either at top level or as an
/// arm of a top-level `if` or `match`).
pub(super) fn has_top_level_use(meter: &Meter, view: &[ViewNode]) -> bool {
    meter.each(view).any(|node| match node {
        ViewNode::Use(_) => true,
        ViewNode::If { then, otherwise, .. } => {
            matches!(then.as_ref(), ViewNode::Use(_))
                || otherwise.as_deref().is_some_and(|arm| matches!(arm, ViewNode::Use(_)))
        }
        ViewNode::Match { cases, .. } => meter.each(cases).any(|case| matches!(case.shows.as_ref(), ViewNode::Use(_))),
        _ => false,
    })
}

/// Index in `nodes` of the single flow child inside a `stack` (the first
/// unconditional unpinned `Element` or `Use`, or — when `allow_leading_choice`
/// is true for a component's top-level view — index `0` if it is a leading
/// `if`/`match` and no unconditional unpinned child follows).
pub(super) fn flow_node_index(meter: &Meter, nodes: &[ViewNode], allow_leading_choice: bool) -> Option<usize> {
    let pinned = |attributes: &[crate::checked::AttributeDecl]| {
        meter.each(attributes).any(|attribute| words::PINS.contains(&attribute.name.text.as_str())) // unmetered: four words
    };
    let direct = meter.each(nodes).position(|node| match node {
        ViewNode::Element(element) => !pinned(element.attributes.as_slice()),
        ViewNode::Use(used) => !used.placement_carrier && !pinned(used.attributes.as_slice()),
        ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_) | ViewNode::Children { .. } => false,
    });
    if direct.is_some() {
        return direct;
    }
    if allow_leading_choice && matches!(nodes.first(), Some(ViewNode::If { .. } | ViewNode::Match { .. })) {
        return Some(0);
    }
    None
}

fn count_elements(meter: &Meter, nodes: &[ViewNode], cursor: &mut usize) {
    let mut pending: Vec<&ViewNode> = meter.each(nodes.iter().rev()).collect();
    // unmetered: each node once, charged as pushed
    while let Some(node) = pending.pop() {
        match node {
            ViewNode::Element(el) => {
                *cursor = cursor.saturating_add(1);
                pending.extend(meter.each(el.children.iter().rev()));
            }
            ViewNode::If { then, otherwise, .. } => {
                if let Some(otherwise) = otherwise {
                    pending.push(otherwise);
                }
                pending.push(then);
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter().rev()) {
                    pending.push(&case.shows);
                }
            }
            ViewNode::Use(_) | ViewNode::For(_) | ViewNode::Children { .. } => {}
        }
    }
}

pub(super) fn root_hiding_of(meter: &Meter, view: &[ViewNode], heard: &semantics::Heard<'_>) -> RootHiding {
    let mut out = RootHiding::default();
    let mut cursor = 0usize;
    let mut pending: Vec<&ViewNode> = meter.each(view.iter().rev()).collect();
    // unmetered: each node once, charged as pushed
    while let Some(node) = pending.pop() {
        match node {
            ViewNode::Element(el) => {
                let at = cursor;
                cursor = cursor.saturating_add(1);
                if semantics::read(el).record.is_some()
                    && let Some(row) = heard.row(at)
                {
                    match row.hidden.fixed() {
                        Some(true) => out.static_hidden = true,
                        None => out.dynamic_hidden = true,
                        Some(false) => {}
                    }
                }
                count_elements(meter, &el.children, &mut cursor);
            }
            ViewNode::If { then, otherwise, .. } => {
                if let Some(otherwise) = otherwise {
                    pending.push(otherwise);
                }
                pending.push(then);
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter().rev()) {
                    pending.push(&case.shows);
                }
            }
            ViewNode::Use(_) | ViewNode::For(_) | ViewNode::Children { .. } => {}
        }
    }
    out
}

impl<'p> Emit<'p> {
    /// Decides once before views are emitted which components are made by
    /// command (`components_made_flags`), which use/`for` sites are placed
    /// (`placed_uses`), which components carry screen-level `move` flight keys
    /// (`flight_keys`), and which placed components need root `SemanticDataBase`
    /// records for screen-reader hiding (`placed_site_hidden`).
    ///
    /// With all scene-file gates lifted, every non-root component in a product
    /// compile (and the recording component in a standalone recording compile)
    /// is unconditionally made by command and every `use` / `for` site inside
    /// it is unconditionally placed.
    pub(super) fn decide_made_and_placed(&mut self) {
        let count = self.program.components.len();
        self.components_made_flags = vec![false; count]; // unmetered: one per component
        self.placed_uses.clear();
        self.placed_site_hidden = vec![false; count]; // unmetered: one per component
        self.flight_keys = (0..count).map(|_| crate::hashed::HashMap::new()).collect(); // unmetered: one per component
        if self.has_move_route() {
            let meter = self.meter;
            let moves = moves::of(self.program, meter);
            for (component, ids) in meter.each(&moves.keyed) {
                if let Some(map) = self.flight_keys.get_mut(component.0) {
                    for id in meter.each(ids) {
                        map.insert(*id, primer_plan::property::flight_key_hash(id));
                    }
                }
            }
        }
        for (index, component) in self.m().each(self.program.components.iter().enumerate()) {
            if component.root || (!self.for_recording && component.is_recording()) || u32::try_from(component.view.len()).is_err() {
                continue;
            }
            if let Some(slot) = self.components_made_flags.get_mut(index) {
                *slot = true;
            }
        }
        for (index, component) in self.m().each(self.program.components.iter().enumerate()) {
            if !self.components_made_flags.get(index).copied().unwrap_or(false) {
                continue;
            }
            let checked = crate::checked::ComponentId(index);
                let mut pending: Vec<&'p ViewNode> = self.m().each(&component.view).collect();
                // unmetered: each node once, charged as pushed
                while let Some(node) = pending.pop() {
                    match node {
                        ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) => {
                            if self.components_made_flags.get(used.component.0).copied().unwrap_or(false) {
                                self.placed_uses.insert((checked, used.span));
                            }
                        }
                        ViewNode::Element(element) => pending.extend(self.m().each(&element.children)),
                        ViewNode::If { then, otherwise, .. } => {
                            pending.push(then);
                            if let Some(otherwise) = otherwise {
                                pending.push(otherwise);
                            }
                        }
                        ViewNode::Match { cases, .. } => {
                            for case in self.m().each(cases) {
                                pending.push(&case.shows);
                            }
                        }
                        ViewNode::Children { .. } => {}
                    }
                }
            }
        // Mark every made component that at least one placed site may hide
        // from a screen reader, so its root elements carry a `SemanticDataBase`
        // child under their box.
        if !self.placed_uses.is_empty() {
            let program = self.program;
            for (index, component) in self.m().each(program.components.iter().enumerate()) {
                if component.root || component.view.is_empty() {
                    continue;
                }
                let heard = semantics::heard(self.m(), program, &component.view);
                let checked = crate::checked::ComponentId(index);
                let mut sites: Vec<&'p UseDecl> = Vec::new();
                let mut pending: Vec<&'p ViewNode> = self.m().each(&component.view).collect();
                // unmetered: each node once, charged as pushed
                while let Some(node) = pending.pop() {
                    match node {
                        ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) if self.placed_uses.contains(&(checked, used.span)) => sites.push(used),
                        ViewNode::Element(element) => pending.extend(self.m().each(&element.children)),
                        ViewNode::If { then, otherwise, .. } => {
                            pending.push(then);
                            if let Some(otherwise) = otherwise {
                                pending.push(otherwise);
                            }
                        }
                        ViewNode::Match { cases, .. } => {
                            for case in self.m().each(cases) {
                                pending.push(&case.shows);
                            }
                        }
                        ViewNode::Use(_) | ViewNode::For(_) | ViewNode::Children { .. } => {}
                    }
                }
                for used in self.m().each(&sites) {
                    if heard.hiding_of(self.m(), used).is_some_and(|hidden| hidden.fixed() != Some(false))
                        && let Some(slot) = self.placed_site_hidden.get_mut(used.component.0)
                    {
                        *slot = true;
                    }
                }
            }
        }
    }

    /// The one route function deciding whether `component`'s whole view is
    /// made by command (`ElementAt::Instance` with `ObjectId(0)` as holder).
    /// Computed once by [`Self::decide_made_and_placed`].
    pub(super) fn component_made(&self, checked: crate::checked::ComponentId, _component: &'p ComponentDecl) -> bool {
        self.components_made_flags.get(checked.0).copied().unwrap_or(false)
    }

    /// Whether the use site `used` in component `checked` is placed in its
    /// parent (`Arm::Placed`, no host). Computed once by
    /// [`Self::decide_made_and_placed`].
    pub(super) fn use_placed(&self, checked: crate::checked::ComponentId, used: &UseDecl) -> bool {
        self.placed_uses.contains(&(checked, used.span))
    }
}

impl<'p> Emit<'p> {

    /// Which arms of `component`'s view take the created route
    /// (`ArmRoute::Created`), decided once by [`Self::arm_can_create`].
    pub(super) fn created_arms(&self, checked: crate::checked::ComponentId, component: &'p ComponentDecl) -> CreatedArms {
        let mut walk = ArmWalk {
            checked,
            created: HashSet::new(),
        };
        let component_made = self.component_made(checked, component);
        self.decide_nodes(&component.view, component_made, &mut walk);
        CreatedArms { spans: walk.created }
    }

    /// Walks one sibling list, calling [`Self::arm_can_create`] for every
    /// `if` and `match` arm.
    fn decide_nodes(&self, nodes: &'p [ViewNode], in_instance_made: bool, walk: &mut ArmWalk) {
        let mut seatable = true;
        for (order, node) in self.m().each(nodes.iter().enumerate()) {
            match node {
                ViewNode::Element(element) => {
                    self.decide_nodes(&element.children, in_instance_made, walk);
                    seatable = true;
                }
                ViewNode::If { then, otherwise, .. } => {
                    let place = ArmPlace { seatable, order, in_instance_made };
                    let then_ok = self.arm_can_create(then, place, walk);
                    let otherwise_ok = match otherwise {
                        Some(otherwise) => self.arm_can_create(otherwise, place, walk),
                        None => true,
                    };
                    if !(then_ok && otherwise_ok) {
                        seatable = false;
                    }
                }
                ViewNode::Match { cases, .. } => {
                    let place = ArmPlace { seatable, order, in_instance_made };
                    let mut all_cases_ok = !cases.is_empty();
                    for case in self.m().each(cases) {
                        if !self.arm_can_create(&case.shows, place, walk) {
                            all_cases_ok = false;
                        }
                    }
                    if !all_cases_ok {
                        seatable = false;
                    }
                }
                ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) => {
                    if !self.use_placed(walk.checked, used) {
                        seatable = false;
                    }
                }
                ViewNode::Children { .. } => {}
            }
        }
    }

    /// Whether an arm of an `if` or `match` takes the created route
    /// (`ArmRoute::Created`). Always `true` in product compiles; may return
    /// `false` only under `components_in_file` or `u32` seat-order overflow.
    fn arm_can_create(&self, arm: &'p ViewNode, place: ArmPlace, walk: &mut ArmWalk) -> bool {
        let root = match arm {
            ViewNode::Element(root) => root,
            ViewNode::Use(used) => {
                if self.use_placed(walk.checked, used) {
                    self.meter.charge(1);
                    walk.created.insert(used.span);
                    return true;
                }
                return false;
            }
            ViewNode::Children { .. } => return true,
            ViewNode::For(_) | ViewNode::If { .. } | ViewNode::Match { .. } => return false,
        };
        let subtree_ok = self.arm_element_can_create(root, place.in_instance_made, walk);
        let can_seat_order = u32::try_from(place.order).is_ok();
        if place.seatable && can_seat_order && subtree_ok {
            self.meter.charge(1);
            walk.created.insert(root.span);
            true
        } else {
            false
        }
    }

    /// Element-level checks for [`Self::arm_can_create`], walking `element`
    /// and its children once.
    fn arm_element_can_create(&self, element: &'p ElementDecl, in_instance_made: bool, walk: &mut ArmWalk) -> bool {
        let mut ok = true;
        let mut seatable = true;
        for (order, child) in self.m().each(element.children.iter().enumerate()) {
            match child {
                ViewNode::Element(child_el) => {
                    if !self.arm_element_can_create(child_el, in_instance_made, walk) {
                        ok = false;
                    }
                    seatable = true;
                }
                ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) => {
                    if !self.use_placed(walk.checked, used) {
                        ok = false;
                        seatable = false;
                    }
                }
                ViewNode::Children { .. } => {}
                ViewNode::If { then, otherwise, .. } => {
                    let place = ArmPlace { seatable, order, in_instance_made };
                    let then_ok = self.arm_can_create(then, place, walk);
                    let otherwise_ok = match otherwise {
                        Some(otherwise) => self.arm_can_create(otherwise, place, walk),
                        None => true,
                    };
                    if !then_ok || !otherwise_ok {
                        ok = false;
                        seatable = false;
                    }
                }
                ViewNode::Match { cases, .. } => {
                    let place = ArmPlace { seatable, order, in_instance_made };
                    let mut all_cases_ok = !cases.is_empty();
                    for case in self.m().each(cases) {
                        if !self.arm_can_create(&case.shows, place, walk) {
                            ok = false;
                            all_cases_ok = false;
                        }
                    }
                    if !all_cases_ok {
                        seatable = false;
                    }
                }
            }
        }
        ok
    }
}

impl<'p> Emit<'p> {
    /// The records of every component with a view, and their addresses. A
    /// fault is recorded, and stops the plan, when the engine's registry
    /// lacks a key the records name or the file cannot be encoded.
    pub(super) fn scene(&mut self) -> Scene {
        self.encode_scene(true, None)
    }

    /// Standalone scene for a single recording component (omits the Experience
    /// `page` artboard and populates each tag's emitted node identity).
    pub(super) fn recording_scene(&mut self, tags: &mut [super::recording::RecordingTag]) -> Scene {
        self.encode_scene(false, Some(tags))
    }

    fn encode_scene(&mut self, include_page: bool, recording_tags: Option<&mut [super::recording::RecordingTag]>) -> Scene {
        let Some(Filed { addresses, assets, all_made }) = self.filed_for(include_page, recording_tags, true) else {
            return Scene::default();
        };
        if !all_made {
            let _ = self.faulted(None, "unexpected scene-file component on command-only route");
            return Scene::default();
        }
        // Every product Nux Experience and standalone recording artboard emits
        // zero `.riv` scene bytes and opens on `EngineFile::new_empty` + host
        // asset registration.
        let mut timing_only: Vec<ComponentAddresses> = Vec::new();
        for component in self.m().each(addresses.components()) {
            let Some(timing) = component.timing() else {
                continue;
            };
            if let Some(one) = ComponentAddresses::new(
                component.component,
                0,
                0,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )
            .map(|one| one.with_timing(Some(timing)))
            {
                timing_only.push(one);
            }
        }
        self.meter.charge(sorting(timing_only.len()));
        let empty_addresses = if timing_only.is_empty() {
            Addresses::default()
        } else {
            Addresses::new(timing_only).unwrap_or_default()
        };
        Scene { file: Vec::new(), addresses: empty_addresses, assets }
    }

    /// Populates the plan's element tables (`made_rows`) for views with
    /// command-made elements when [`Self::scene`] was not called.
    pub(super) fn populate_made(&mut self) {
        let _ = self.filed_for(true, None, true);
    }

    /// If `start` is a single-use wrapper whose view is `[ViewNode::Use(_)]`
    /// and whose chain terminates at a single-root element component
    /// (`[ViewNode::Element(_)]`), returns `(leaf_checked_id, leaf_plan_id,
    /// intermediate_uses_outermost_first, leaf_root_element)`.
    fn single_use_wrapper_chain(
        &self,
        start: crate::checked::ComponentId,
    ) -> Option<(crate::checked::ComponentId, ComponentId, Vec<&'p UseDecl>, &'p ElementDecl)> {
        let first = self.program.components.get(start.0)?;
        let [ViewNode::Use(first_use)] = first.view.as_slice() else {
            return None;
        };
        let mut inner_uses = vec![first_use];
        let mut current = first_use.component.0;
        let mut seen = vec![start.0];
        let max_depth = self.program.max_view_depth() as usize;
        loop {
            if !self.meter.charge(seen.len().saturating_add(1)) {
                return None;
            }
            if seen.contains(&current) || seen.len() > max_depth {
                return None;
            }
            seen.push(current);
            let comp = self.program.components.get(current)?;
            match comp.view.as_slice() {
                [ViewNode::Element(el)] => {
                    let leaf_id = self.components.get(current).copied().flatten()?;
                    return Some((crate::checked::ComponentId(current), leaf_id, inner_uses, el));
                }
                [ViewNode::Use(next)] => {
                    inner_uses.push(next);
                    current = next.component.0;
                }
                _ => return None,
            }
        }
    }

    /// Template `PropertyTransitionBase` specifications required by one placed
    /// `use` site `used` (with `use_transitions`, optionally traversing
    /// intermediate single-use wrapper `inner_uses` outermost-first) targeting
    /// single-root `root`: both the site's own dynamic placement attributes,
    /// any unoverridden dynamic placement attributes on intermediate wrappers,
    /// and any unoverridden dynamic root placement attributes
    /// (`look::placed_by_use`).
    fn site_transition_entries(
        &self,
        keys: &Keys,
        used: &'p UseDecl,
        inner_uses: &[&'p UseDecl],
        root: &'p ElementDecl,
        use_transitions: &'p [Eased],
    ) -> Vec<(SiteTransitionKey, &'p Eased, words::Reduced)> {
        let mut outer_given: BTreeSet<(bool, u16)> = BTreeSet::new();
        let mut seen: BTreeSet<(bool, u16)> = BTreeSet::new();
        let mut out: Vec<(SiteTransitionKey, &'p Eased, words::Reduced)> = Vec::new();
        for site in core::iter::once(used).chain(inner_uses.iter().copied()) {
            self.meter.charge(1);
            // Within one site, later overlapping attributes override earlier ones
            // (e.g. `margin=8 margin-top=(...)` eases `margin-top`); across sites,
            // outer wrapper sites always win over inner sites (`outer_given`).
            let mut site_entries: BTreeMap<(bool, u16), Option<(SiteTransitionKey, &'p Eased, words::Reduced)>> = BTreeMap::new();
            for attribute in self.m().each(&site.attributes) {
                let Some(property) = look::property(&attribute.name.text) else { continue };
                match look::placement(self.m(), &self.program.tokens, attribute) {
                    Writer::Records(_) => {
                        for aim in self.m().each(property.aims) {
                            let key = (aim.record == Record::Layout, keys.get(aim.key));
                            self.meter.charge(super::code::find(outer_given.len(), 1));
                            if outer_given.contains(&key) {
                                continue;
                            }
                            self.meter.charge(super::code::find(site_entries.len(), 1));
                            site_entries.insert(key, None);
                        }
                    }
                    Writer::Machine(worked) => {
                        let eases = match worked {
                            look::Worked::Look { value, disabled } => values_ease(self.m(), property, value, disabled),
                            _ => true,
                        };
                        for aim in self.m().each(property.aims) {
                            let on_layout = aim.record == Record::Layout;
                            let prop_key = keys.get(aim.key);
                            let key = (on_layout, prop_key);
                            self.meter.charge(super::code::find(outer_given.len(), 1));
                            if outer_given.contains(&key) {
                                continue;
                            }
                            let entry = (eases && eases_kind(aim.kind))
                                .then(|| {
                                    let eased = Eased::of(use_transitions, &attribute.name.text)?;
                                    let reduced = words::eased(&attribute.name.text)?;
                                    Some((SiteTransitionKey::new(on_layout, prop_key, eased, reduced), eased, reduced))
                                })
                                .flatten();
                            self.meter.charge(super::code::find(site_entries.len(), 1));
                            site_entries.insert(key, entry);
                        }
                    }
                    Writer::Unmeant => {}
                }
            }
            for (key, entry) in self.m().each(site_entries) {
                self.meter.charge(super::code::find(outer_given.len(), 1));
                outer_given.insert(key);
                if let Some(entry) = entry
                    && seen.insert(key)
                {
                    out.push(entry);
                }
            }
        }
        for attribute in self.m().each(&root.attributes) {
            let name = attribute.name.text.as_str();
            let Some(property) = look::property(name).filter(|_| look::placed_by_use(name)) else { continue };
            let Writer::Machine(worked) = look::root_placement(self.m(), &self.program.tokens, root, attribute) else { continue };
            let eases = match worked {
                look::Worked::Look { value, disabled } => values_ease(self.m(), property, value, disabled),
                _ => true,
            };
            if !eases {
                continue;
            }
            for aim in self.m().each(property.aims) {
                let on_layout = aim.record == Record::Layout;
                let prop_key = keys.get(aim.key);
                self.meter.charge(super::code::find(outer_given.len(), 1));
                if !outer_given.contains(&(on_layout, prop_key))
                    && eases_kind(aim.kind)
                    && seen.insert((on_layout, prop_key))
                    && let Some(eased) = Eased::of(use_transitions, name)
                    && let Some(reduced) = words::eased(name)
                {
                    out.push((SiteTransitionKey::new(on_layout, prop_key, eased, reduced), eased, reduced));
                }
            }
        }
        out
    }

    /// Collects deduplicated template `PropertyTransitionBase` specifications
    /// per wholly-made single-root target component across all placed use sites
    /// with `transition=` (including through single-use wrapper chains) before
    /// artboards are emitted.
    fn collect_site_transitions(
        &self,
        keys: &Keys,
        viewed: &[Viewed<'p>],
        named: &BTreeMap<crate::checked::ComponentId, (ComponentId, &'p str)>,
    ) -> BTreeMap<ComponentId, Vec<(SiteTransitionKey, &'p Eased, words::Reduced)>> {
        let mut by_target: BTreeMap<ComponentId, BTreeMap<SiteTransitionKey, (&'p Eased, words::Reduced)>> = BTreeMap::new();
        for one in self.m().each(viewed) {
            self.meter.charge(named.len());
            let Some(caller_checked) = named.iter().find(|(_, (id, _))| *id == one.component).map(|(checked, _)| *checked) else {
                continue;
            };
            let mut pending: Vec<&'p ViewNode> = self.m().each(&one.decl.view).collect();
            // unmetered: each node once, charged as pushed
            while let Some(node) = pending.pop() {
                match node {
                    ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) => {
                        if !self.use_placed(caller_checked, used) {
                            continue;
                        }
                        let Some(use_transitions) = transitions_of(self.m(), &used.attributes) else {
                            continue;
                        };
                        let (target_id, inner_uses, root) = if let Some((_, leaf_id, inner, el)) = self.single_use_wrapper_chain(used.component) {
                            (leaf_id, inner, el)
                        } else {
                            let Some(target_id) = self.components.get(used.component.0).copied().flatten() else {
                                continue;
                            };
                            let Some(root) = self.program.components.get(used.component.0).and_then(|c| alone(&c.view)) else {
                                continue;
                            };
                            (target_id, Vec::new(), root)
                        };
                        let entries = self.site_transition_entries(keys, used, &inner_uses, root, use_transitions);
                        if !entries.is_empty() {
                            self.meter.charge(super::code::find(by_target.len(), 1));
                            let map = by_target.entry(target_id).or_default();
                            for (key, eased, reduced) in self.m().each(entries) {
                                self.meter.charge(super::code::find(map.len(), 1));
                                map.entry(key).or_insert((eased, reduced));
                            }
                        }
                    }
                    ViewNode::Element(element) => pending.extend(self.m().each(&element.children)),
                    ViewNode::If { then, otherwise, .. } => {
                        pending.push(then);
                        if let Some(otherwise) = otherwise {
                            pending.push(otherwise);
                        }
                    }
                    ViewNode::Match { cases, .. } => {
                        for case in self.m().each(cases) {
                            pending.push(&case.shows);
                        }
                    }
                    ViewNode::Children { .. } => {}
                }
            }
        }
        let mut result: BTreeMap<ComponentId, Vec<(SiteTransitionKey, &'p Eased, words::Reduced)>> = BTreeMap::new();
        for (target, specs) in self.m().each(by_target) {
            let list = self.m().each(specs).map(|(key, (eased, reduced))| (key, eased, reduced)).collect();
            result.insert(target, list);
        }
        result
    }

    fn filed_for(
        &mut self,
        include_page: bool,
        mut recording_tags: Option<&mut [super::recording::RecordingTag]>,
        skip_riv_records: bool,
    ) -> Option<Filed> {
        let keys = match Keys::find() {
            Ok(keys) => keys,
            Err(missing) => {
                let _ = self.faulted(None, &format!("the engine's definitions have no `{missing}`"));
                return None;
            }
        };
        let viewed = core::mem::take(&mut self.viewed);
        let mut boards = Vec::new();
        // Each artboard written, by its component: a component's is written
        // before any view that uses it ([`super::Emit::used_first`]).
        let mut drawings: BTreeMap<ComponentId, Drawing<'p>> = BTreeMap::new();
        // Each wholly made component's top-level root layout and semantic
        // record positions, written before any parent that places it.
        let mut placed_components: BTreeMap<ComponentId, PlacedComponentInfo<'p>> = BTreeMap::new();
        let mut all_pending_sites: Vec<PendingSite<'p>> = Vec::new();
        let faded = self.faded();
        let presented_timings = self.presented_timings();
        // The steps of each component a `custom` row presents, and what each
        // artboard is to them.
        let program = self.program;
        let moves = moves::of_with(program, self.m(), |owner, used| self.use_placed(owner, used));
        let mut named = BTreeMap::new();
        for one in self.m().each(&viewed) {
            let checked = crate::checked::ComponentId(self.m().each(&self.components).position(|id| *id == Some(one.component)).unwrap_or(usize::MAX));
            named.insert(checked, (one.component, one.decl.name.text.as_str()));
        }
        let mut site_transitions_by_comp = self.collect_site_transitions(&keys, &viewed, &named);
        let rows = self.stack_shown();
        let mut page_steps = Vec::new();
        let mut next_artboard: u32 = 0;
        let mut all_made = true;
        for one in self.m().each(&viewed) {
            let artboard = next_artboard;
            self.meter.charge(super::code::find(faded.len(), 1).saturating_add(rows.len()).saturating_add(named.len()));
            let checked = named.iter().find(|(_, (id, _))| *id == one.component).map(|(checked, _)| *checked); // unmetered: charged above
            let is_made = checked.is_some_and(|checked| self.component_made(checked, one.decl));
            let shows = Shows {
                checked,
                fades: faded.contains(&one.component),
                unclipped: moves.any() && rows.contains(&one.component), // unmetered: charged above
                keyed: checked.and_then(|checked| moves.keyed.get(&checked)).map_or(&[][..], Vec::as_slice),
                upper: checked.and_then(|checked| moves.upper.iter().find(|upper| upper.component == checked)), // unmetered: charged above
                timing: presented_timings.get(&one.component).copied(),
                named: &named,
                moves: &moves,
            };
            let board_tags = if one.decl.recording.is_some() { recording_tags.as_deref_mut() } else { None };
            let site_specs = site_transitions_by_comp.remove(&one.component).unwrap_or_default();
            match self.board(&keys, one, artboard, &drawings, &placed_components, &shows, site_specs, board_tags) {
                Ok(mut written) => {
                    if is_made {
                        let meter = self.m();
                        let pinned = |element: &ElementDecl| {
                            meter.each(&element.attributes).any(|attribute| words::PINS.contains(&attribute.name.text.as_str())) // unmetered: four words
                        };
                        let mut first_top_spans: HashSet<Span> = HashSet::default();
                        if let Some(flow_idx) = flow_node_index(meter, &one.decl.view, true) {
                            match one.decl.view.get(flow_idx) {
                                Some(ViewNode::Element(element)) if !pinned(element) => {
                                    first_top_spans.insert(element.span);
                                }
                                Some(ViewNode::If { then, otherwise, .. }) => {
                                    if let ViewNode::Element(element) = then.as_ref()
                                        && !pinned(element)
                                    {
                                        first_top_spans.insert(element.span);
                                    }
                                    if let Some(ViewNode::Element(element)) = otherwise.as_deref()
                                        && !pinned(element)
                                    {
                                        first_top_spans.insert(element.span);
                                    }
                                }
                                Some(ViewNode::Match { cases, .. }) => {
                                    for case in self.m().each(cases) {
                                        if let ViewNode::Element(element) = case.shows.as_ref()
                                            && !pinned(element)
                                        {
                                            first_top_spans.insert(element.span);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        let mut roots = Vec::new();
                        let mut root_transitions = Vec::new();
                        let mut site_transitions = BTreeMap::new();
                        let is_single_root_comp = alone(&one.decl.view).is_some();
                        for made in self.m().each(&written.0.made) {
                            let is_top_static = matches!(made.at, MadeAt::Top { holder, .. } if holder == ObjectId(0));
                            let is_top_arm = matches!(made.at, MadeAt::Arm(_)) && made.made_parent.is_none() && made.parent == written.0.top;
                            if is_top_static || is_top_arm {
                                let Some(layout_pos) = made.description.layout_position(&keys, self.m()) else {
                                    let _ = self.faulted(None, "a made component's root element has no layout record");
                                    return None;
                                };
                                let semantic_pos = made.description.semantic_position(&keys, self.m());
                                let semantic_state_flags = semantic_pos.map_or(0, |pos| made.description.semantic_state_flags(pos, &keys, self.m()));
                                if let Some(decl) = made.decl {
                                    roots.push(PlacedRootInfo {
                                        decl,
                                        is_arm: is_top_arm,
                                        first_top_node: first_top_spans.contains(&decl.span),
                                        layout_pos,
                                        semantic_pos,
                                        semantic_state_flags,
                                    });
                                }
                                if is_single_root_comp && is_top_static {
                                    root_transitions.extend(self.m().each(&made.root_transitions).copied());
                                    for (&k, &v) in self.m().each(&made.site_transitions) {
                                        self.meter.charge(super::code::find(site_transitions.len(), 1));
                                        site_transitions.insert(k, v);
                                    }
                                }
                            }
                        }
                        self.meter.charge(super::code::find(placed_components.len(), 1));
                        placed_components.insert(one.component, PlacedComponentInfo { roots, root_transitions, site_transitions });
                    }
                    all_pending_sites.append(&mut written.0.pending_sites);
                    // Every component with a view keeps its own artboard holding
                    // only its own records so the editor canvas can open it and
                    // make its content into it; placed uses still write no host
                    // and do not name this artboard.
                    next_artboard = next_artboard.saturating_add(1);
                    page_steps.append(&mut written.2);
                    // Where the editor's map finds each element of the view.
                    let drawn = core::mem::take(&mut written.0.drawn);
                    self.mapped.push(crate::map::Mapped { component: one.component, decl: one.decl, artboard, places: one.places.clone(), drawn });
                    let written = (written.0, written.1);
                    if !is_made || !written.0.placed.is_empty() || !written.1.hosts().is_empty() {
                        all_made = false;
                    }
                    self.meter.charge(super::code::find(drawings.len(), 1));
                    let root = if written.1.fits().is_empty() { None } else { alone(&one.decl.view).zip(written.0.root_layout) };
                    // The inputs of its machine the plan writes, one run of
                    // places ([`Self::graph`]).
                    let places = written.1.inputs().iter().map(|input| input.index); // unmetered: charged as each was written
                    let inputs = places.clone().min().map_or((0, 0), |first| (first, u32::try_from(places.count()).unwrap_or(u32::MAX)));
                    drawings.insert(one.component, Drawing { artboard, machine: !written.0.machine.is_empty(), root, inputs });
                    boards.push(written);
                }
                Err(_) => return None,
            }
        }
        let scrolls = self.m().each(boards.iter().map(|(board, _)| board)).any(|board| board.scrolls);
        let mut records = vec![RuntimeObjectRecord { type_key: keys.get("BackboardBase"), properties: Vec::new() }];
        // The file's one scroll physics, at the engine's defaults: the
        // first, which every scroll constraint names
        // ([`look::SCROLL_PHYSICS`]).
        if scrolls {
            records.push(RuntimeObjectRecord { type_key: keys.get("ElasticScrollPhysicsBase"), properties: Vec::new() });
        }
        // The file's assets, each at its position among them: the
        // platform's upright face first, when a view shows upright text with
        // no `font-family` (each such text names position 0), then its
        // italic face, when a view shows italic text with none, then each
        // face of a font once, then each picture once, each in the order
        // the artboards first draw it. Each other text names its face's
        // position, and each image its picture's. Every asset record is
        // named by `AssetBase`'s name: the platform's faces by their own
        // names, any other by its path in the folder.
        let mut assets = Vec::new();
        let asset_name_key = keys.get("AssetBase::namePropertyKey");
        let asset_key = keys.get("FileAssetBase::assetIdPropertyKey");
        for (italic, name) in [(false, look::PLATFORM_FONT), (true, look::PLATFORM_ITALIC)] { // unmetered: two
            let platform = FaceDecl::Platform { italic };
            // Drawn by a text in that face of the phone's, or by one that
            // may switch to it.
            let drawn = |face: &FaceDecl| match face {
                FaceDecl::Running { files, .. } => files.iter().any(|file| file.path.is_none() && file.italic == italic), // unmetered: a face's files, charged as each was reached
                face => *face == platform,
            };
            // Each board, each of its descriptions and each of their text styles, through the meter.
            let meter = self.m();
            let any_draws = meter
                .each(boards.iter().map(|(board, _)| board))
                .any(|board| meter.each(board.descriptions()).any(|description| meter.each(&description.faces).any(|(_, face)| drawn(face))));
            if any_draws {
                let position = u32::try_from(assets.len()).unwrap_or(u32::MAX);
                assets.push(SceneAsset::PlatformFont { italic });
                records.push(RuntimeObjectRecord {
                    type_key: keys.get("FontAssetBase"),
                    properties: vec![property(asset_name_key, V::String(name.to_owned())), property(asset_key, V::Uint(position))],
                });
            }
        }
        for (board, addresses) in self.m().each(boards.iter_mut()) {
            // Each face a text style names, listed in the order drawn: the
            // style names it by its name ([`element::named`]), whose
            // position is found once every asset is listed.
            let faces = board.descriptions().flat_map(|description| description.faces.iter().map(|(_, face)| *face)); // unmetered: walked through `each` below
            for face in self.m().each(faces) {
                match face {
                    FaceDecl::Platform { .. } => {}
                    FaceDecl::File(path) => {
                        self.font_listed(&keys, &mut assets, &mut records, path);
                    }
                    // Each face it may switch to is listed; it starts in
                    // the one no weight and no slant draw in, until the
                    // machine writes its face.
                    FaceDecl::Running { files, .. } => {
                        for file in self.m().each(files) {
                            self.face_listed(&keys, &mut assets, &mut records, file);
                        }
                        self.meter.charge(files.len());
                    }
                }
            }
            // Each face worked out as the view runs, as its writes read it:
            // its faces' assets, each listed above.
            let mut tables = Vec::new();
            for face in self.m().each(core::mem::take(&mut board.running)) {
                let FaceDecl::Running { files, .. } = face else { continue };
                let mut slots = Vec::new();
                for file in self.m().each(files) {
                    let Some(asset) = self.face_listed(&keys, &mut assets, &mut records, file) else { continue };
                    slots.push(FaceSlot { weights: file.weights, italic: file.italic, asset: u32::try_from(asset).unwrap_or(u32::MAX) });
                }
                tables.push(FaceTable { slots });
            }
            addresses.set_faces(tables);
        }
        for board in self.m().each(boards.iter().map(|(board, _)| board)) {
            for description in self.m().each(board.descriptions()) {
                for (_, picture) in self.m().each(description.pictures.iter()) {
                    self.picture_listed(&keys, asset_name_key, asset_key, &mut assets, &mut records, picture);
                }
                for (_, video) in self.m().each(description.videos.iter()) {
                    match &video.poster {
                        Some(crate::checked::VideoPoster::One(poster)) => {
                            self.picture_listed(&keys, asset_name_key, asset_key, &mut assets, &mut records, poster);
                        }
                        Some(crate::checked::VideoPoster::Choices(_, posters)) => {
                            for poster in self.m().each(posters) {
                                self.picture_listed(&keys, asset_name_key, asset_key, &mut assets, &mut records, poster);
                            }
                        }
                        Some(crate::checked::VideoPoster::Runtime(_)) | None => {}
                    }
                }
                for (_, picture) in self.m().each(description.canvas_images.iter()) {
                    self.picture_listed(&keys, asset_name_key, asset_key, &mut assets, &mut records, picture);
                }
                for (_, picture) in self.m().each(description.shader_images.iter()) {
                    self.picture_listed(&keys, asset_name_key, asset_key, &mut assets, &mut records, picture);
                }
                for picture in self.m().each(description.shader_image_choices.iter()) {
                    self.picture_listed(&keys, asset_name_key, asset_key, &mut assets, &mut records, picture);
                }
                for (_, scene3d) in self.m().each(description.scenes3d.iter()) {
                    for picture in self.m().each(scene3d.images.iter()) {
                        self.picture_listed(&keys, asset_name_key, asset_key, &mut assets, &mut records, picture);
                    }
                }
            }
        }
        // When any `image <expr>` or `video poster=<expr>` falls back to runtime
        // `ImageAsset`, keep every publish-time generated `MediaStep` picture
        // (and video poster) and every production-referenced folder picture
        // registered in `scene.assets` so `primer-folder::publication` still bundles them.
        if self.m().each(&boards).any(|(board, _)| board.has_runtime_picture) {
            for (step_idx, step) in self.m().each(self.program.media_steps.iter().enumerate()) {
                match step.kind {
                    crate::media::MediaKind::Picture => {
                        let picture = crate::checked::Picture {
                            path: step.address.clone(),
                            width: step.width,
                            height: step.height,
                            fit: crate::checked::ImageFit::Fill,
                        };
                        self.picture_listed(&keys, asset_name_key, asset_key, &mut assets, &mut records, &picture);
                    }
                    crate::media::MediaKind::Video => {
                        // Only speculatively register a video's poster for runtime
                        // `image <expr>` fallback when a verified poster actually
                        // exists (or when standing in), OR when a mixed runtime
                        // expression explicitly references this step's `.poster`.
                        if (step.chosen.is_none()
                            || step.poster_bytes > 0
                            || self.program.runtime_video_poster_steps.contains(&step_idx))
                            && let Some(poster_path) = &step.poster
                        {
                            let picture = crate::checked::Picture {
                                path: poster_path.clone(),
                                width: step.poster_width,
                                height: step.poster_height,
                                fit: crate::checked::ImageFit::Fill,
                            };
                            self.picture_listed(&keys, asset_name_key, asset_key, &mut assets, &mut records, &picture);
                        }
                    }
                    crate::media::MediaKind::Model3d | crate::media::MediaKind::Audio => {}
                }
            }
            for picture in self.m().each(&self.program.runtime_folder_pictures) {
                self.picture_listed(&keys, asset_name_key, asset_key, &mut assets, &mut records, picture);
            }
        }
        let source_key = keys.get("VideoAssetBase::sourceKeyPropertyKey");
        let content_type_key = keys.get("VideoAssetBase::contentTypePropertyKey");
        for board in self.m().each(boards.iter().map(|(board, _)| board)) {
            for description in self.m().each(board.descriptions()) {
                for (_, video) in self.m().each(description.videos.iter()) {
                    match &video.source {
                        crate::checked::VideoSource::One(asset) => {
                            self.video_listed(&keys, asset_name_key, asset_key, source_key, content_type_key, &mut assets, &mut records, asset);
                        }
                        crate::checked::VideoSource::Choices(_, choices) => {
                            for asset in self.m().each(choices) {
                                self.video_listed(&keys, asset_name_key, asset_key, source_key, content_type_key, &mut assets, &mut records, asset);
                            }
                        }
                        crate::checked::VideoSource::Empty | crate::checked::VideoSource::Runtime(_) => {}
                    }
                }
                for (_, video) in self.m().each(description.canvas_videos.iter()) {
                    self.video_listed(&keys, asset_name_key, asset_key, source_key, content_type_key, &mut assets, &mut records, video);
                }
                for (_, video) in self.m().each(description.shader_videos.iter()) {
                    self.video_listed(&keys, asset_name_key, asset_key, source_key, content_type_key, &mut assets, &mut records, video);
                }
                for video in self.m().each(description.shader_video_choices.iter()) {
                    self.video_listed(&keys, asset_name_key, asset_key, source_key, content_type_key, &mut assets, &mut records, video);
                }
            }
        }
        if self.m().each(&boards).any(|(board, _)| board.has_runtime_video) {
            for step in self.m().each(&self.program.media_steps) {
                if step.kind == crate::media::MediaKind::Video {
                    let asset = crate::checked::VideoAsset {
                        path: step.address.clone(),
                        width: step.width,
                        height: step.height,
                    };
                    self.video_listed(&keys, asset_name_key, asset_key, source_key, content_type_key, &mut assets, &mut records, &asset);
                }
            }
            for asset in self.m().each(&self.program.runtime_folder_videos) {
                self.video_listed(&keys, asset_name_key, asset_key, source_key, content_type_key, &mut assets, &mut records, asset);
            }
        }
        for board in self.m().each(boards.iter().map(|(board, _)| board)) {
            for description in self.m().each(board.descriptions()) {
                for (_, canvas) in self.m().each(description.canvases.iter()) {
                    for shader_path in self.m().each(canvas.shaders.iter()) {
                        self.meter.charge(assets.len());
                        let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Shader { path } if path == shader_path);
                        if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
                            let position = assets.len();
                            self.meter.charge(shader_path.len());
                            assets.push(SceneAsset::Shader { path: shader_path.clone() });
                            records.push(RuntimeObjectRecord {
                                type_key: keys.get("ShaderAssetBase"),
                                properties: vec![
                                    property(asset_name_key, V::String(shader_path.clone())),
                                    property(asset_key, V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
                                ],
                            });
                        }
                    }
                }
                for shader_path in self.m().each(
                    description
                        .shaders
                        .iter()
                        .chain(description.shader_effects.iter())
                        .chain(description.shader_paints.iter())
                        .chain(description.script_materials3d.iter()) // unmetered: metered by outer self.m().each
                        .map(|(_, path)| *path),
                ) {
                    self.meter.charge(assets.len());
                    let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Shader { path } if path == shader_path);
                    if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
                        let position = assets.len();
                        self.meter.charge(shader_path.len());
                        assets.push(SceneAsset::Shader { path: shader_path.to_owned() });
                        records.push(RuntimeObjectRecord {
                            type_key: keys.get("ShaderAssetBase"),
                            properties: vec![
                                property(asset_name_key, V::String(shader_path.to_owned())),
                                property(asset_key, V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
                            ],
                        });
                    }
                }
                for (_, scene3d) in self.m().each(description.scenes3d.iter()) {
                    for shader_path in self.m().each(scene3d.materials.iter()) {
                        self.meter.charge(assets.len());
                        let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Shader { path } if path == shader_path);
                        if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
                            let position = assets.len();
                            self.meter.charge(shader_path.len());
                            assets.push(SceneAsset::Shader { path: shader_path.clone() });
                            records.push(RuntimeObjectRecord {
                                type_key: keys.get("ShaderAssetBase"),
                                properties: vec![
                                    property(asset_name_key, V::String(shader_path.clone())),
                                    property(asset_key, V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
                                ],
                            });
                        }
                    }
                }
            }
        }
        let model3d_source_key = keys.get("Model3dAssetBase::sourceKeyPropertyKey");
        let model3d_content_type_key = keys.get("Model3dAssetBase::contentTypePropertyKey");
        for board in self.m().each(boards.iter().map(|(board, _)| board)) {
            for description in self.m().each(board.descriptions()) {
                for model_path in self.m().each(description.models3d.iter().chain(description.script_models3d.iter()).map(|(_, path)| *path)) {
                    self.meter.charge(assets.len());
                    let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Model3d { path } if path == model_path);
                    if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
                        let position = assets.len();
                        self.meter.charge(model_path.len());
                        assets.push(SceneAsset::Model3d { path: model_path.to_owned() });
                        records.push(RuntimeObjectRecord {
                            type_key: keys.get("Model3dAssetBase"),
                            properties: vec![
                                property(asset_name_key, V::String(model_path.to_owned())),
                                property(asset_key, V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
                                property(model3d_source_key, V::String(model_path.to_owned())),
                                property(model3d_content_type_key, V::String("model/gltf-binary".to_owned())),
                            ],
                        });
                    }
                }
                for (_, scene3d) in self.m().each(description.scenes3d.iter()) {
                    for model_path in self.m().each(scene3d.models.iter()) {
                        self.meter.charge(assets.len());
                        let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Model3d { path } if path == model_path);
                        if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
                            let position = assets.len();
                            self.meter.charge(model_path.len());
                            assets.push(SceneAsset::Model3d { path: model_path.clone() });
                            records.push(RuntimeObjectRecord {
                                type_key: keys.get("Model3dAssetBase"),
                                properties: vec![
                                    property(asset_name_key, V::String(model_path.clone())),
                                    property(asset_key, V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
                                    property(model3d_source_key, V::String(model_path.clone())),
                                    property(model3d_content_type_key, V::String("model/gltf-binary".to_owned())),
                                ],
                            });
                        }
                    }
                }
            }
        }
        for board in self.m().each(boards.iter().map(|(board, _)| board)) {
            for description in self.m().each(board.descriptions()) {
                for (_, canvas) in self.m().each(description.canvases.iter()) {
                    for proc_path in self.m().each(canvas.audio_processors.iter()) {
                        self.meter.charge(assets.len());
                        let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Script { path } if path == proc_path);
                        if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
                            let position = assets.len();
                            self.meter.charge(proc_path.len());
                            assets.push(SceneAsset::Script { path: proc_path.clone() });
                            records.push(RuntimeObjectRecord {
                                type_key: keys.get("ScriptAssetBase"),
                                properties: vec![
                                    property(asset_name_key, V::String(proc_path.clone())),
                                    property(asset_key, V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
                                ],
                            });
                        }
                    }
                    self.meter.charge(assets.len());
                    let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Script { path } if *path == canvas.script);
                    if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
                        let position = assets.len();
                        self.meter.charge(canvas.script.len());
                        assets.push(SceneAsset::Script { path: canvas.script.clone() });
                        records.push(RuntimeObjectRecord {
                            type_key: keys.get("ScriptAssetBase"),
                            properties: vec![
                                property(asset_name_key, V::String(canvas.script.clone())),
                                property(asset_key, V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
                            ],
                        });
                    }
                }
                for (_, scene3d) in self.m().each(description.scenes3d.iter()) {
                    for proc_path in self.m().each(scene3d.audio_processors.iter()) {
                        self.meter.charge(assets.len());
                        let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Script { path } if path == proc_path);
                        if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
                            let position = assets.len();
                            self.meter.charge(proc_path.len());
                            assets.push(SceneAsset::Script { path: proc_path.clone() });
                            records.push(RuntimeObjectRecord {
                                type_key: keys.get("ScriptAssetBase"),
                                properties: vec![
                                    property(asset_name_key, V::String(proc_path.clone())),
                                    property(asset_key, V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
                                ],
                            });
                        }
                    }
                    self.meter.charge(assets.len());
                    let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Script { path } if *path == scene3d.script);
                    if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
                        let position = assets.len();
                        self.meter.charge(scene3d.script.len());
                        assets.push(SceneAsset::Script { path: scene3d.script.clone() });
                        records.push(RuntimeObjectRecord {
                            type_key: keys.get("ScriptAssetBase"),
                            properties: vec![
                                property(asset_name_key, V::String(scene3d.script.clone())),
                                property(asset_key, V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
                            ],
                        });
                    }
                }
            }
        }
        for board in self.m().each(boards.iter().map(|(board, _)| board)) {
            for description in self.m().each(board.descriptions()) {
                for (_, scene3d) in self.m().each(description.scenes3d.iter()) {
                    for audio_path in self.m().each(scene3d.audio.iter()) {
                        self.meter.charge(assets.len());
                        let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Audio { path } if path == audio_path);
                        if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
                            self.meter.charge(audio_path.len());
                            assets.push(SceneAsset::Audio { path: audio_path.clone() });
                        }
                    }
                }
            }
        }
        if include_page {
            for audio_path in self.m().each(&self.program.action_audio_assets) {
                self.meter.charge(assets.len());
                let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Audio { path } if path == audio_path);
                if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
                    self.meter.charge(audio_path.len());
                    assets.push(SceneAsset::Audio { path: audio_path.clone() });
                }
            }
        }
        // Each element made with its instance, in the plan's element rows:
        // the assets it names are the file's, listed above.
        let made = self
            .m()
            .each(boards.iter_mut())
            .map(|(board, _)| {
                (
                    core::mem::take(&mut board.made),
                    core::mem::take(&mut board.made_follows),
                    core::mem::take(&mut board.made_motions),
                    core::mem::take(&mut board.pending_shared_elements),
                )
            })
            .collect();
        if self.made_rows(&keys, made).is_err() {
            return None;
        }
        for site in self.m().each(all_pending_sites) {
            for (root, position, property, value) in self.m().each(site.constants) {
                self.b.site_constant(site.arm, root, position, property, value);
            }
            for (object, key, target) in self.m().each(site.targets) {
                if !self.b.site_targets(site.component, object, key, &[target]) {
                    let _ = self.faulted(None, "a placed use's site target that no binding writes");
                    return None;
                }
            }
        }
        if include_page || self.for_recording {
            if include_page {
                let mut transitions: Vec<ComponentTransition> = Vec::new();
                for (_, addresses) in self.m().each(&boards) {
                    let Some(timing) = addresses.timing() else {
                        continue;
                    };
                    transitions.push(ComponentTransition {
                        component: addresses.component,
                        timing,
                    });
                }
                self.meter.charge(sorting(transitions.len()));
                self.b.set_transitions(transitions);
            }
            self.meter.charge(assets.len());
            self.b.set_assets(assets.clone());
        }
        if skip_riv_records && all_made {
            let components: Vec<ComponentAddresses> = self.m().each(boards).map(|(_, addresses)| addresses).collect();
            self.meter.charge(sorting(components.len()));
            let Some(addresses) = Addresses::new(components) else {
                let _ = self.faulted(None, "two artboards for one component");
                return None;
            };
            return Some(Filed {
                addresses,
                assets,
                all_made,
            });
        }
        // Each element's records whole, now that every asset it names is
        // listed: each asset named by its position among them.
        let named: Vec<element::Asset> = self.m().each(&assets).map(element::named).collect();
        let parent = keys.get("ComponentBase::parentIdPropertyKey");
        for (board, _) in self.m().each(boards.iter_mut()) {
            if let Err(detail) = self.whole(board, parent, &named, &drawings) {
                let _ = self.faulted(None, detail);
                return None;
            }
        }
        let mut components = Vec::new();
        let mut placed = Vec::new();
        let mut written = records.len();
        for (board, mut addresses) in self.m().each(boards) {
            written = written.saturating_add(board.written).saturating_add(board.timelines.len()).saturating_add(board.machine.len());
            addresses.global = u32::try_from(records.len()).unwrap_or(u32::MAX);
            placed.push((addresses.global, board.placed));
            records.extend(board.records); // unmetered: each record charged as it was written
            records.extend(board.timelines); // unmetered: as above
            records.extend(board.machine); // unmetered: as above
            components.push(addresses);
        }
        // The page, after every component's artboard, so none of theirs
        // moves. Standalone recording scenes omit the Experience page.
        let rows = if include_page { self.presented_artboards(&drawings) } else { Vec::new() };
        let page = match rows.first().copied() {
            Some(first) => {
                let artboard = u32::try_from(drawings.len()).unwrap_or(u32::MAX);
                let global = u32::try_from(records.len()).unwrap_or(u32::MAX);
                let (page, list, units) = self.page(&keys, first, &rows, &page_steps);
                written = written.saturating_add(units);
                records.extend(page); // unmetered: each record charged as it was written
                let size = |key: &str| Target { local_id: 0, property: keys.get(key), kind: ValueKind::Size };
                let (width, height) = (size("LayoutComponentBase::widthPropertyKey"), size("LayoutComponentBase::heightPropertyKey"));
                Some(PageAddress::new(artboard, global, list, width, height, rows))
            }
            None => None,
        };
        // Each record and property is read once more for the header's
        // field types, and once more as it is encoded.
        self.meter.charge(written.saturating_mul(2));
        self.meter.charge(sorting(components.len()));
        let Some(addresses) = Addresses::new(components) else {
            let _ = self.faulted(None, "two artboards for one component");
            return None;
        };
        let addresses = match page {
            Some(page) => addresses.with_page(page),
            None => addresses,
        };
        let _ = (records, placed);
        Some(Filed { addresses, assets, all_made })
    }

    /// Lowers only `target` (and any transitive child components it uses) and
    /// returns the resolved [`crate::lowering::ElementObjectRow`]s for every
    /// element of `target` in view order.
    pub(super) fn lower_component_scene(&mut self, target: ComponentId) -> Option<Vec<Vec<crate::lowering::ElementObjectRow>>> {
        let keys = match Keys::find() {
            Ok(keys) => keys,
            Err(missing) => {
                let _ = self.faulted(None, &format!("the engine's definitions have no `{missing}`"));
                return None;
            }
        };
        let viewed = core::mem::take(&mut self.viewed);
        let mut needed: BTreeSet<ComponentId> = BTreeSet::new();
        needed.insert(target);
        for one in self.m().each(viewed.iter().rev()) {
            if needed.contains(&one.component) {
                for used in self.m().each(&one.uses) {
                    needed.insert(used.component);
                }
                for row in self.m().each(&one.fors) {
                    needed.insert(row.component);
                }
            }
        }
        let mut drawings: BTreeMap<ComponentId, Drawing<'p>> = BTreeMap::new();
        let mut placed_components: BTreeMap<ComponentId, PlacedComponentInfo<'p>> = BTreeMap::new();
        let faded = self.faded();
        let presented_timings = self.presented_timings();
        let program = self.program;
        let moves = moves::of_with(program, self.m(), |owner, used| self.use_placed(owner, used));
        let mut named = BTreeMap::new();
        for one in self.m().each(&viewed) {
            let checked = crate::checked::ComponentId(self.m().each(&self.components).position(|id| *id == Some(one.component)).unwrap_or(usize::MAX));
            named.insert(checked, (one.component, one.decl.name.text.as_str()));
        }
        let mut site_transitions_by_comp = self.collect_site_transitions(&keys, &viewed, &named);
        let rows = self.stack_shown();
        let mut next_artboard: u32 = 0;
        for one in self.m().each(&viewed) {
            let artboard = next_artboard;
            next_artboard = next_artboard.saturating_add(1);
            if !needed.contains(&one.component) {
                continue;
            }
            self.meter.charge(super::code::find(faded.len(), 1).saturating_add(rows.len()).saturating_add(named.len()));
            let checked = named.iter().find(|(_, (id, _))| *id == one.component).map(|(checked, _)| *checked); // unmetered: charged above
            let is_made = checked.is_some_and(|checked| self.component_made(checked, one.decl));
            let shows = Shows {
                checked,
                fades: faded.contains(&one.component),
                unclipped: moves.any() && rows.contains(&one.component), // unmetered: charged above
                keyed: checked.and_then(|checked| moves.keyed.get(&checked)).map_or(&[][..], Vec::as_slice),
                upper: checked.and_then(|checked| moves.upper.iter().find(|upper| upper.component == checked)), // unmetered: charged above
                timing: presented_timings.get(&one.component).copied(),
                named: &named,
                moves: &moves,
            };
            let site_specs = site_transitions_by_comp.remove(&one.component).unwrap_or_default();
            let written = self.board(&keys, one, artboard, &drawings, &placed_components, &shows, site_specs, None).ok()?;
            if one.component == target {
                self.meter.charge(written.0.made.len());
                let mut out: Vec<Vec<crate::lowering::ElementObjectRow>> = Vec::with_capacity(written.0.made.len());
                for made_el in self.m().each(&written.0.made) {
                    let mut run_at = 0usize;
                    self.meter.charge(made_el.description.objects.len());
                    let mut objects: Vec<crate::lowering::ElementObjectRow> = Vec::with_capacity(made_el.description.objects.len());
                    for (position, object) in self.m().each(made_el.description.objects.iter().enumerate()) {
                        let named_obj = if position == 0 {
                            made_el.object
                        } else if made_el.text_object.is_some_and(|(at, _)| at == position) {
                            made_el.text_object.map(|(_, id)| id)
                        } else if made_el.content_object.is_some_and(|(pos, _)| pos as usize == position) {
                            made_el.content_object.map(|(_, oid)| oid)
                        } else if let Some(&(pos, oid)) = made_el.run_objects.get(run_at)
                            && pos as usize == position
                        {
                            run_at = run_at.saturating_add(1);
                            Some(oid)
                        } else if !made_el.part_objects.is_empty() {
                            self.m().each(&made_el.part_objects).find_map(|&(pos, oid)| (pos as usize == position).then_some(oid))
                        } else {
                            None
                        };
                        let constants = self
                            .m()
                            .each(&object.constants)
                            .map(|constant| crate::lowering::ConstantRow {
                                property: constant.key,
                                value: Self::lowered_engine_value(constant.key, &constant.value),
                            })
                            .collect();
                        objects.push(crate::lowering::ElementObjectRow {
                            kind: object.type_key,
                            parent: object.parent.map(|parent| u32::try_from(parent).unwrap_or(u32::MAX)),
                            constants,
                            object: named_obj,
                        });
                    }
                    out.push(objects);
                }
                return Some(out);
            }
            if is_made {
                let meter = self.m();
                let pinned = |element: &ElementDecl| {
                    meter.each(&element.attributes).any(|attribute| words::PINS.contains(&attribute.name.text.as_str())) // unmetered: four words
                };
                let mut first_top_spans: HashSet<Span> = HashSet::default();
                if let Some(flow_idx) = flow_node_index(meter, &one.decl.view, true) {
                    match one.decl.view.get(flow_idx) {
                        Some(ViewNode::Element(element)) if !pinned(element) => {
                            first_top_spans.insert(element.span);
                        }
                        Some(ViewNode::If { then, otherwise, .. }) => {
                            if let ViewNode::Element(element) = then.as_ref()
                                && !pinned(element)
                            {
                                first_top_spans.insert(element.span);
                            }
                            if let Some(ViewNode::Element(element)) = otherwise.as_deref()
                                && !pinned(element)
                            {
                                first_top_spans.insert(element.span);
                            }
                        }
                        Some(ViewNode::Match { cases, .. }) => {
                            for case in self.m().each(cases) {
                                if let ViewNode::Element(element) = case.shows.as_ref()
                                    && !pinned(element)
                                {
                                    first_top_spans.insert(element.span);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                let mut roots = Vec::new();
                let mut root_transitions = Vec::new();
                let mut site_transitions = BTreeMap::new();
                let is_single_root_comp = alone(&one.decl.view).is_some();
                for made in self.m().each(&written.0.made) {
                    let is_top_static = matches!(made.at, MadeAt::Top { holder, .. } if holder == ObjectId(0));
                    let is_top_arm = matches!(made.at, MadeAt::Arm(_)) && made.made_parent.is_none() && made.parent == written.0.top;
                    if is_top_static || is_top_arm {
                        let Some(layout_pos) = made.description.layout_position(&keys, self.m()) else {
                            let _ = self.faulted(None, "a made component's root element has no layout record");
                            return None;
                        };
                        let semantic_pos = made.description.semantic_position(&keys, self.m());
                        let semantic_state_flags = semantic_pos.map_or(0, |pos| made.description.semantic_state_flags(pos, &keys, self.m()));
                        if let Some(decl) = made.decl {
                            roots.push(PlacedRootInfo {
                                decl,
                                is_arm: is_top_arm,
                                first_top_node: first_top_spans.contains(&decl.span),
                                layout_pos,
                                semantic_pos,
                                semantic_state_flags,
                            });
                        }
                        if is_single_root_comp && is_top_static {
                            root_transitions.extend(self.m().each(&made.root_transitions).copied());
                            for (&k, &v) in self.m().each(&made.site_transitions) {
                                self.meter.charge(super::code::find(site_transitions.len(), 1));
                                site_transitions.insert(k, v);
                            }
                        }
                    }
                }
                self.meter.charge(super::code::find(placed_components.len(), 1));
                placed_components.insert(one.component, PlacedComponentInfo { roots, root_transitions, site_transitions });
            }
            self.meter.charge(super::code::find(drawings.len(), 1));
            let root = if written.1.fits().is_empty() { None } else { alone(&one.decl.view).zip(written.0.root_layout) };
            let places = written.1.inputs().iter().map(|input| input.index); // unmetered: charged as each was written
            let inputs = places.clone().min().map_or((0, 0), |first| (first, u32::try_from(places.count()).unwrap_or(u32::MAX)));
            drawings.insert(one.component, Drawing { artboard, machine: !written.0.machine.is_empty(), root, inputs });
        }
        Some(Vec::new())
    }

    fn lowered_engine_value(key: u16, held: &element::Held) -> crate::lowering::EngineValue {
        use crate::lowering::EngineValue as E;
        let bool_field = || super::engine_keys::property_field_type(key) == Some(super::engine_keys::CoreFieldType::Bool);
        match held {
            element::Held::Value(V::Uint(value)) if bool_field() => E::Bool(*value != 0),
            element::Held::Value(V::Uint(value)) => E::Unsigned(*value),
            element::Held::Value(V::Double(value)) => E::Number(*value),
            element::Held::Value(V::Color(value)) => E::Color(*value),
            element::Held::Value(V::Bool(value)) => E::Bool(*value),
            element::Held::Value(V::Bytes(bytes)) => E::Bytes(bytes.clone()),
            element::Held::Value(V::String(text)) => E::Text(text.clone()),
            element::Held::Object(position) => E::Object(u32::try_from(*position).unwrap_or(u32::MAX)),
            element::Held::Asset(
                element::Asset::Font(name)
                | element::Asset::Picture(name)
                | element::Asset::Video(name)
                | element::Asset::Script(name)
                | element::Asset::Shader(name)
                | element::Asset::Model3d(name)
                | element::Asset::Audio(name),
            ) => E::Asset(name.clone()),
            element::Held::Asset(element::Asset::Component(component)) => E::Asset(format!("nux:component:{}", component.0)),
        }
    }

    /// The artboard of each component a route of the stack shows that has
    /// a view, once each, in table order.
    fn presented_artboards(&mut self, drawings: &BTreeMap<ComponentId, Drawing<'p>>) -> Vec<u32> {
        let Some(root) = self.root() else { return Vec::new() };
        let stack = root.router.iter().flat_map(|router| router.routes.iter().map(|route| route.component)); // unmetered: walked through `each` below
        let mut rows: Vec<u32> = Vec::new();
        for component in self.m().each(stack) {
            self.meter.charge(super::code::find(drawings.len(), 1).saturating_add(rows.len()));
            let Some(Some(component)) = self.components.get(component.0).copied() else { continue };
            let Some(drawing) = drawings.get(&component) else { continue };
            if !rows.contains(&drawing.artboard) { // unmetered: charged above, one for each row
                rows.push(drawing.artboard);
            }
        }
        rows
    }

    /// The page's records ([`PageAddress`]), declaring each artboard of
    /// `rows`, `first` among them: the artboard, its layout record as each
    /// artboard has, a plain node, under it the keyed list of page rows
    /// whose `rowArtboardId` is `first`, a `KeyedRowArtboard` under the
    /// list for each other artboard, and the artboard's layout style; then
    /// each step of a component a `move` row presents, `steps`, on the
    /// artboard ([`Self::stepped`]), with its units under it; then its
    /// machine, unnamed, with one empty layer, through which a row's
    /// events reach the host. With the list's local id, and the units
    /// written.
    fn page(&mut self, keys: &Keys, first: u32, rows: &[u32], steps: &[PageStep]) -> (Vec<RuntimeObjectRecord>, u32, usize) {
        let mut records: Vec<RuntimeObjectRecord> = Vec::new();
        let push = |records: &mut Vec<RuntimeObjectRecord>, type_key: &str, properties: Vec<RuntimeProperty>| {
            self.meter.charge(properties.len().saturating_add(1));
            records.push(RuntimeObjectRecord { type_key: keys.get(type_key), properties });
            u32::try_from(records.len().saturating_sub(1)).unwrap_or(u32::MAX)
        };
        let parent = keys.get("ComponentBase::parentIdPropertyKey");
        let (width, height) = look::ARTBOARD_SIZE;
        let page = push(
            &mut records,
            "ArtboardBase",
            vec![
                property(keys.get("ComponentBase::namePropertyKey"), V::String(PAGE.to_owned())),
                property(keys.get("LayoutComponentBase::widthPropertyKey"), V::Double(width)),
                property(keys.get("LayoutComponentBase::heightPropertyKey"), V::Double(height)),
            ],
        );
        push(&mut records, "LayoutCssStyleBase", vec![property(parent, V::Uint(page)), property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_BLOCK))]);
        let node = push(&mut records, "NodeBase", vec![property(parent, V::Uint(page))]);
        let list = push(
            &mut records,
            "ArtboardComponentListBase",
            vec![
                property(parent, V::Uint(node)),
                property(keys.get("ComponentBase::namePropertyKey"), V::String(PAGE_ROWS.to_owned())),
                property(keys.get("ArtboardComponentListBase::rowArtboardIdPropertyKey"), V::Uint(first)),
                property(keys.get("ArtboardComponentListBase::isPageRowsPropertyKey"), V::Bool(true)),
            ],
        );
        for artboard in self.m().each(rows.iter().skip(1)) {
            push(&mut records, "KeyedRowArtboardBase", vec![property(parent, V::Uint(list)), property(keys.get("KeyedRowArtboardBase::artboardIdPropertyKey"), V::Uint(*artboard))]);
        }
        let style = push(&mut records, "LayoutComponentStyleBase", vec![property(parent, V::Uint(page))]);
        self.meter.charge(1);
        if let Some(artboard) = records.first_mut() {
            artboard.properties.push(property(keys.get("LayoutComponentBase::styleIdPropertyKey"), V::Uint(style)));
        }
        let text = |name: &str| V::String(name.to_owned());
        for step in self.m().each(steps) {
            let mut own = vec![
                property(parent, V::Uint(page)),
                property(keys.get("LiveStepBase::namePropertyKey"), text(&step.name)),
                property(keys.get("LiveStepBase::fromArtboardPropertyKey"), text(&step.from)),
                property(keys.get("LiveStepBase::toArtboardPropertyKey"), text(&step.to)),
            ];
            if let Some(animation) = step.animation {
                own.push(property(keys.get("LiveStepBase::flightAnimationIdPropertyKey"), V::Uint(animation)));
            }
            self.meter.charge(step.name.len().saturating_add(step.from.len()).saturating_add(step.to.len()));
            let at = push(&mut records, "LiveStepBase", own);
            for ([outgoing, incoming, outgoing_flight, incoming_flight], transfers) in self.m().each(&step.units) {
                let mut unit = vec![
                    property(parent, V::Uint(at)),
                    property(keys.get("LiveStepUnitBase::outgoingUnitKeyPropertyKey"), V::Uint(*outgoing)),
                    property(keys.get("LiveStepUnitBase::incomingUnitKeyPropertyKey"), V::Uint(*incoming)),
                    property(keys.get("LiveStepUnitBase::outgoingFlightKeyPropertyKey"), V::Uint(*outgoing_flight)),
                    property(keys.get("LiveStepUnitBase::incomingFlightKeyPropertyKey"), V::Uint(*incoming_flight)),
                ];
                if *transfers {
                    unit.push(property(keys.get("LiveStepUnitBase::transfersPropertyKey"), V::Bool(true)));
                }
                push(&mut records, "LiveStepUnitBase", unit);
            }
        }
        for state in ["StateMachineBase", "StateMachineLayerBase", "EntryStateBase", "AnyStateBase", "ExitStateBase"] { // unmetered: five records, each charged as written
            push(&mut records, state, Vec::new());
        }
        // unmetered: each record charged as it was written
        let units = records.iter().map(|record| record.properties.len().saturating_add(1)).fold(0, usize::saturating_add);
        (records, list, units)
    }

    /// One component's artboard, and the page's records of its steps.
    /// `drawings` holds the artboard of each component its view uses.
    ///
    /// A component a `fade` row presents draws its view in its fade box
    /// ([`Self::fade_box`]) and plays its fade ([`Self::played`]). A
    /// component a `move` row presents writes no fade box: it fades as a
    /// whole on its own artboard, over a backdrop ([`Self::backdrop`]),
    /// and flies its elements in its steps ([`Self::stepped`]); its plain
    /// fade, the step a `fade` row of it plays too, is its first.
    #[allow(clippy::too_many_arguments)]
    fn board(
        &mut self,
        keys: &Keys,
        viewed: &Viewed<'p>,
        artboard: u32,
        drawings: &BTreeMap<ComponentId, Drawing<'p>>,
        placed_components: &BTreeMap<ComponentId, PlacedComponentInfo<'p>>,
        shows: &Shows<'_, 'p>,
        site_transition_specs: Vec<(SiteTransitionKey, &'p Eased, words::Reduced)>,
        mut recording_tags: Option<&mut [super::recording::RecordingTag]>,
    ) -> Result<(Board<'p>, ComponentAddresses, Vec<PageStep>), super::Stop> {
        let decl = viewed.decl;
        self.at = (decl.file, decl.span);
        let recording_board = match (decl.recording, recording_tags.as_deref()) {
            (Some(_), Some(tags)) => {
                let host_tags: Vec<&'p crate::checked::HostTagDecl> = self
                    .m()
                    .each(&decl.host_tags)
                    .filter(|tag| tag.library == crate::library::RECORDING)
                    .collect();
                self.meter.charge(tags.len());
                Some(RecordingBoard {
                    host_tags,
                    nodes: vec![None; tags.len()], // unmetered: charged above
                })
            }
            _ => None,
        };
        let mut board = Board {
            meter: self.m(),
            records: Vec::new(),
            machine: Vec::new(),
            boxes: Vec::new(),
            scrolls: false,
            has_runtime_picture: false,
            has_runtime_video: false,
            sides: BTreeMap::new(),
            fields: Vec::new(),
            field_of: BTreeMap::new(),
            running: Vec::new(),
            placed: Vec::new(),
            written: 0,
            objects: Vec::new(),
            properties: Vec::new(),
            handlers: Vec::new(),
            arms: Vec::new(),
            hosts: Vec::new(),
            cursor: 0,
            used: 0,
            rowed: 0,
            root_layout: None,
            lent: Vec::new(),
            sides_around: Vec::new(),
            inside: Vec::new(),
            host_display: BTreeMap::new(),
            styled: BTreeMap::new(),
            restyled: Vec::new(),
            inked: BTreeMap::new(),
            inherited_ink: None,
            sized: None,
            top: 0,
            fade: None,
            timelines: Vec::new(),
            interpolators: 0,
            motions: Vec::new(),
            follow_sources: HashMap::new(),
            made_follow_sources: HashMap::new(),
            made_follows: Vec::new(),
            made_motions: Vec::new(),
            is_made: shows.checked.is_some_and(|checked| self.component_made(checked, decl)),
            animator_by_command: false,
            flying: self
                .m()
                .each(shows.keyed.iter())
                .map(|id| (*id, primer_plan::property::flight_key_hash(id)))
                .collect(),
            ided: BTreeSet::new(),
            drawn: crate::map::Drawn::default(),
            eased: Vec::new(),
            transition_end_events: BTreeMap::new(),
            color_eased: None,
            made: Vec::new(),
            made_above: None,
            veils: BTreeMap::new(),
            entered: Vec::new(),
            inputs: Vec::new(),
            nested: Vec::new(),
            pending_sites: Vec::new(),
            pending_shared_elements: Vec::new(),
            checked: shows.checked,
            needs_root_semantic: shows.checked.is_some_and(|checked| {
                self.placed_site_hidden.get(checked.0).copied().unwrap_or(false)
                    || self.inherited_props.get(checked.0).is_some_and(|p| p.hidden.is_some())
            }),
            inherited_hidden: shows.checked.is_some_and(|checked| self.inherited_props.get(checked.0).is_some_and(|p| p.hidden.is_some())),
            inherited_stack: shows.checked.is_some_and(|checked| self.inherited_props.get(checked.0).is_some_and(|p| p.stack.is_some())),
            inherited_suppress_flight: shows.checked.is_some_and(|checked| self.inherited_props.get(checked.0).is_some_and(|p| p.suppress_flight.is_some())),
            site_transition_specs,
            recording: recording_board,
        };
        let (board_name, width, height) = match decl.recording {
            Some(rec) => (format!("rec_{}", decl.name.text), rec.width as f32, rec.height as f32),
            None => (decl.name.text.clone(), look::ARTBOARD_SIZE.0, look::ARTBOARD_SIZE.1),
        };
        let mut own = vec![
            property(keys.get("ComponentBase::namePropertyKey"), V::String(board_name)),
            property(keys.get("LayoutComponentBase::widthPropertyKey"), V::Double(width)),
            property(keys.get("LayoutComponentBase::heightPropertyKey"), V::Double(height)),
        ];
        if shows.unclipped {
            own.push(property(keys.get("LayoutComponentBase::clipPropertyKey"), V::Bool(false)));
        }
        board.push(keys.get("ArtboardBase"), own);
        let parent = keys.get("ComponentBase::parentIdPropertyKey");
        board.push(
            keys.get("LayoutCssStyleBase"),
            vec![property(parent, V::Uint(0)), property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_BLOCK))],
        );
        // What its fade or its steps key.
        let carrier = match shows.upper {
            Some(_) => Some(Carrier { faded: 0, clip: None, backdrop: Self::backdrop(&mut board, keys, 0) }),
            None if shows.fades => {
                let boxes = Self::fade_box(&mut board, keys);
                board.top = boxes.wrapper;
                board.fade = Some(boxes);
                Some(Carrier { faded: boxes.wrapper, clip: Some(boxes.wrapper_layout), backdrop: boxes.backdrop_layout })
            }
            None => None,
        };
        let top = board.top;
        let (top_above, top_floats_all) = if let Some(Some(receiver)) = decl.slot_fill {
            let ctx = super::receiver_slot_context(self.program, self.meter, receiver.0);
            (ctx.parent, ctx.floats_first)
        } else {
            (None, false)
        };
        self.drawn(&mut board, keys, viewed, drawings, placed_components, &decl.view, top, top_above, top_floats_all)?;
        if let (Some(rec_board), Some(tags)) = (board.recording.as_ref(), recording_tags.as_deref_mut()) {
            for (tag, node) in self.m().each(tags.iter_mut().zip(&rec_board.nodes)) {
                if let Some(node) = node {
                    tag.node = node.clone();
                }
            }
        }
        // Each layout record's `visibility`, now that every one is
        // written ([`motion`]).
        self.veiled(&mut board, keys)?;
        let recording_root = viewed
            .decl
            .recording
            .is_some()
            .then(|| {
                self.m().each(&viewed.decl.view).find_map(|node| match node {
                    ViewNode::Element(element) => element.animation.as_ref(),
                    _ => None,
                })
            })
            .flatten();
        let command_clocks = self.command_motion_clocks(&board, recording_root);
        board.animator_by_command = viewed.decl.animator.as_ref().is_some_and(|anim| {
            board.is_made
                || self.m().each(&board.motions).any(motion::Motion::is_command_state)
                || !anim.triggers.is_empty()
                || self.m().each(&anim.layers).any(|l| l.mix.is_some() || l.additive)
        });
        let has_file_motion = self.has_file_time_motion(&board, &command_clocks, recording_root);
        let has_file_animator = viewed.decl.animator.is_some() && !board.animator_by_command;
        // Each element of it that flies has its flight key, in its
        // description or its use's item record; then the flight records of
        // its steps.
        for id in self.m().each(shows.keyed) {
            self.meter.charge(super::code::find(board.ided.len(), 1));
            if !board.ided.contains(id) {
                return Err(self.fault("an element that flies with no layout record"));
            }
        }
        let stepped = match shows.upper {
            Some(upper) => Some(self.stepped(&mut board, keys, upper, shows)?),
            None => None,
        };

        // The tap event, then the layout styles: the artboard's, then each
        // box's, which every box names.
        let name = keys.get("ComponentBase::namePropertyKey");
        let raised = |board: &mut Board<'p>, raised: bool, event: &str| {
            raised.then(|| board.push(keys.get("EventBase"), vec![property(parent, V::Uint(0)), property(name, V::String(event.to_owned()))]))
        };
        let changed = self.m().each(&board.fields).any(|(_, change, _)| *change);
        let submitted = self.m().each(&board.fields).any(|(_, _, submit)| *submit);
        let events = Events { change: raised(&mut board, changed, primer_plan::property::words::CHANGE), submit: raised(&mut board, submitted, primer_plan::property::words::SUBMIT) };
        // The halves of its fade and its steps each say when they have
        // ended.
        let ended = carrier.is_some().then(|| {
            let entered = raised(&mut board, true, primer_plan::step_inputs::ENTER_DONE_EVENT).unwrap_or_default();
            let exited = raised(&mut board, true, primer_plan::step_inputs::EXIT_DONE_EVENT).unwrap_or_default();
            (entered, exited)
        });
        // Each animation that runs an action when it ends says so by an
        // event of its own ([`motion`]).
        self.ending_events(&mut board, keys, viewed.decl.animator.as_ref(), &command_clocks);
        let style_id = keys.get("LayoutComponentBase::styleIdPropertyKey");
        let artboard_style = board.push(keys.get("LayoutComponentStyleBase"), vec![property(parent, V::Uint(0))]);
        board.set(0, style_id, V::Uint(artboard_style));
        let mut styles = BTreeMap::new();
        // The boxes of its own, the fade box and the backdrop, first.
        for at in self.m().each(core::mem::take(&mut board.boxes)) {
            let mut properties = vec![property(parent, V::Uint(at))];
            // Each charged as it was put.
            properties.append(&mut board.styled.remove(&at).unwrap_or_default());
            self.meter.charge(super::code::find(styles.len(), 1));
            let style = board.push(keys.get("LayoutComponentStyleBase"), properties);
            board.set(at, style_id, V::Uint(style));
            styles.insert(at, style);
        }
        // Then each element's, in the order of its boxes, each named by its
        // box as its description has it.
        let mut placed = core::mem::take(&mut board.placed);
        for one in self.m().each(placed.iter_mut()) {
            one.styles_at = board.next();
            for position in self.m().each(one.description.styles..one.description.objects.len()) {
                self.meter.charge(super::code::find(styles.len(), 1));
                let Some(record) = one.record(position, parent, |_| None) else {
                    return Err(self.fault("an element's layout style it does not hold"));
                };
                let Some(at) = one.description.objects.get(position).and_then(|style| style.parent).map(|at| one.local(at)) else {
                    return Err(self.fault("an element's layout style of no box"));
                };
                let style = board.push(record.type_key, record.properties);
                styles.insert(at, style);
            }
        }
        board.placed = placed;
        // Each address in a layout style, now that the styles are written.
        for (address, target, at) in self.m().each(core::mem::take(&mut board.restyled)) {
            self.meter.charge(super::code::find(styles.len(), 1));
            let style = styles.get(&at).copied();
            let target = board.properties.get_mut(address).and_then(|one| one.targets.get_mut(target));
            let (Some(style), Some(target)) = (style, target) else {
                return Err(self.fault("an address in the layout style of no box"));
            };
            target.local_id = style;
        }
        // Each transition, under each target it eases, now that every
        // target's record is known.
        self.transitions(&mut board, keys);
        // Each follow link of a scroll-driven animation, attached to the
        // artboard before timelines so interpolator ids count past them.
        self.follow_records(&mut board, keys, &command_clocks)?;
        // A view that uses a component has a machine whether or not it
        // has a press, so a touch reaches the machines of what it uses;
        // so does a view that holds a `scroll`, so a drag reaches its
        // scroll constraint.
        // So does a component a `fade` or a `move` row presents, whose fade
        // and steps it plays.
        // So does one with a scene-file time-based animation or animator, which its layers play.
        // Decided by the same authority as created-arm routing
        // ([`Self::artboard_writes_machine`]) so the two cannot disagree.
        if shows.checked.is_some_and(|checked| self.artboard_writes_machine(checked, viewed.decl, has_file_motion, has_file_animator)) {
            self.listeners(&mut board, keys, events);
        }
        if shows.checked.is_some_and(|checked| self.component_made(checked, viewed.decl))
            || self.m().each(&board.made).any(|one| {
                matches!(one.at, MadeAt::Top { holder, .. } if holder == ObjectId(0))
                    || (matches!(one.at, MadeAt::Arm(_)) && one.made_parent.is_none() && one.parent == board.top)
            })
            || self.m().each(&viewed.uses).any(|one| one.placed && one.holder == ObjectId(0))
        {
            board.objects.push(ObjectAddress { object: ObjectId(0), local_id: board.top });
        }
        self.addressed(&mut board, keys, viewed)?;
        self.one_writer(&board)?;
        // Last, once every object of the artboard is written: the
        // timelines' interpolators take the local ids after them
        // ([`Self::played`]).
        let (plays, page) = match stepped {
            Some(stepped) => (stepped.plays, stepped.page),
            None => (vec![Play::fade()], Vec::new()),
        };
        if let (Some(carrier), Some(ended)) = (carrier, ended) {
            let _ = self.played(&mut board, keys, carrier, &plays, ended)?;
        }
        // Its animations' timelines and layers, after its fade's and its
        // steps' ([`motion`]).
        let component_file = self
            .program
            .files
            .get(viewed.decl.file.0)
            .map(|file| {
                if file.is_library() || file.path.ends_with(".pr") {
                    file.path.clone()
                } else {
                    format!("{}.pr", file.path)
                }
            })
            .unwrap_or_default();
        self.motions(
            &mut board,
            keys,
            viewed.component,
            &component_file,
            &viewed.decl.name.text,
            &styles,
            viewed.decl.animator.as_ref(),
            recording_root,
            &command_clocks,
        )?;
        let rows = [board.objects.len(), board.properties.len(), board.handlers.len(), board.arms.len(), board.hosts.len().saturating_mul(2), board.inside.len(), board.field_of.len()];
        for rows in self.m().each(rows) {
            self.meter.charge(sorting(rows));
        }
        // Its id in the file is known once every artboard is written
        // ([`Self::scene`]).
        let addresses = ComponentAddresses::new(
            viewed.component,
            artboard,
            0,
            core::mem::take(&mut board.objects),
            core::mem::take(&mut board.properties),
            core::mem::take(&mut board.handlers),
            core::mem::take(&mut board.arms),
            core::mem::take(&mut board.hosts),
        );
        let Some(addresses) = addresses else {
            return Err(self.fault("two addresses of one artboard share a key"));
        };
        let fits = self.fits(keys, viewed, board.root_layout, board.fade)?;
        let Some(addresses) = addresses.with_fits(fits).with_timing(shows.timing).with_lent(core::mem::take(&mut board.lent)) else {
            return Err(self.fault("a root's key lent to one host twice"));
        };
        let Some(addresses) = addresses.with_inside(core::mem::take(&mut board.inside)) else {
            return Err(self.fault("a box inside one side twice"));
        };
        // Already in the order of the object.
        let Some(addresses) = addresses.with_fields(core::mem::take(&mut board.field_of).into_values().collect()) else {
            return Err(self.fault("an input drawn as two fields"));
        };
        // Each input of its `animator` the plan writes, and each host's
        // record of one of the machine of the artboard it holds.
        let mut inputs = Vec::new();
        if !board.animator_by_command
            && let Some(animator) = viewed.decl.animator.as_ref()
        {
            for (place, _) in self.m().each(animator.moves().into_iter().enumerate()).filter(|(_, (_, _, one))| one.when.is_some()) {
                let name = motion::move_input(place);
                let Some(index) = self.m().each(&board.inputs).find(|(input, _)| *input == name).map(|(_, index)| *index) else {
                    return Err(self.fault("an input of the plan the machine does not hold"));
                };
                inputs.push(MachineInput { input: self.known(&name)?, name, index });
            }
        }
        self.meter.charge(sorting(inputs.len()).saturating_add(sorting(board.nested.len())));
        let Some(addresses) = addresses.with_inputs(inputs) else {
            return Err(self.fault("two inputs of one machine at one place"));
        };
        let Some(addresses) = addresses.with_nested(core::mem::take(&mut board.nested)) else {
            return Err(self.fault("a host's input written twice"));
        };
        Ok((board, addresses, page))
    }

    /// What fits the root element of `viewed`'s view, whose layout record
    /// is `root`, to a host that uses it ([`Fit`]): the artboard a column,
    /// and the root growing to fill it, with none of the outer box its
    /// own: its size auto, its limits none (a minimum of 0, so it shrinks
    /// to a host smaller than its content, as the box it stands for does),
    /// no margins, the flex of a box that fills, its own alignment and no
    /// ratio. None when the view is not one element.
    ///
    /// The root of a component a `fade` row presents is in its fade box
    /// (`fade`, [`Self::fade_box`]), which stands between it and the
    /// artboard as the root does: a column itself, growing to fill the
    /// artboard with no size of its own, so the root fills the host as it
    /// would with no box.
    fn fits(&mut self, keys: &Keys, viewed: &Viewed<'p>, root: Option<u32>, fade: Option<FadeBoxes>) -> Result<Vec<Fit>, super::Stop> {
        let (Some(local_id), Some(_)) = (root, alone(&viewed.decl.view)) else {
            return Ok(Vec::new());
        };
        let display = keys.get("LayoutCssStyleBase::displayPropertyKey");
        let mut fits = vec![Fit { target: Target { local_id: ARTBOARD_RECORD, property: display, kind: ValueKind::Unsigned }, value: Written::Unsigned(DISPLAY_FLEX) }];
        let column = |at: u32| [("flex-direction", at, Value::text("column"))];
        let wrapped = fade.map(|boxes| boxes.wrapper_layout);
        if let Some(wrapper) = wrapped {
            fits.push(Fit { target: Target { local_id: wrapper, property: display, kind: ValueKind::Unsigned }, value: Written::Unsigned(DISPLAY_FLEX) });
        }
        let grows = |at: u32| {
            [
                ("width", at, Value::text("auto")),
                ("height", at, Value::text("auto")),
                ("min-width", at, Value::text("0")),
                ("min-height", at, Value::text("0")),
                ("flex-grow", at, Value::text("1")),
                ("flex-shrink", at, Value::text("1")),
                ("flex-basis", at, Value::text("auto")),
            ]
        };
        let around: Vec<(&str, u32, Value)> = match wrapped {
            Some(wrapper) => column(wrapper).into_iter().chain(grows(wrapper)).collect(), // unmetered: eight parts
            None => Vec::new(),
        };
        let parts = [
            ("flex-direction", ARTBOARD_RECORD, Value::text("column")),
            ("width", local_id, Value::text("auto")),
            ("height", local_id, Value::text("auto")),
            ("min-width", local_id, Value::text("0")),
            ("min-height", local_id, Value::text("0")),
            ("max-width", local_id, Value::text("auto")),
            ("max-height", local_id, Value::text("auto")),
            ("margin-top", local_id, Value::text("0")),
            ("margin-right", local_id, Value::text("0")),
            ("margin-bottom", local_id, Value::text("0")),
            ("margin-left", local_id, Value::text("0")),
            ("flex-grow", local_id, Value::text("1")),
            ("flex-shrink", local_id, Value::text("1")),
            ("flex-basis", local_id, Value::text("auto")),
            ("align-self", local_id, Value::text("auto")),
            ("aspect-ratio", local_id, Value::text("0")),
        ];
        for (name, local_id, value) in self.m().each(parts.into_iter().chain(around)) {
            let Some(property) = look::property(name) else {
                return Err(self.fault("a root's fit the look does not hold"));
            };
            for aim in self.m().each(property.aims) {
                let Some(written) = aim.kind.written(&value) else {
                    return Err(self.fault("a root's fit its property cannot hold"));
                };
                fits.push(Fit { target: Target { local_id, property: keys.get(aim.key), kind: aim.kind }, value: written });
            }
        }
        Ok(fits)
    }

    /// The artboard's one state machine: a listener on each pressed box
    /// that raises the tap on a click, and on a screen reader's tap when a
    /// screen reader reads the box; on each `input`'s field, listeners that
    /// raise `change` on typed text and on every key, pressed or held with
    /// any modifiers, and `submit` on Return, pressed with no modifier; and
    /// nothing else. The field edits its text before its listeners hear
    /// the key, so a key that edits it reports the text it leaves, and the
    /// host's driver drops a report whose text the field already showed.
    /// A key heard by every key's listener is not claimed by it: the host
    /// still has Tab and Escape.
    /// Each transition the view's elements and uses declare, as records:
    /// under each target a transition covers, one Nuxie `PropertyTransition`
    /// naming the target's property, its duration and delay in seconds,
    /// whether it lands under reduced motion ([`words::EASED`]), and its
    /// curve, an interpolator record of its own (none for `linear`, which
    /// the engine eases along when none is named). A target is eased once,
    /// by the first transition found for it. Written once the boxes'
    /// styles are, so a target in a style has its record's id.
    fn transitions(&mut self, board: &mut Board<'p>, keys: &Keys) {
        let parent = keys.get("ComponentBase::parentIdPropertyKey");
        let mut done: BTreeSet<(u32, u16)> = BTreeSet::new();
        let end_events = core::mem::take(&mut board.transition_end_events);
        for (eases, eased, reduced) in self.m().each(core::mem::take(&mut board.eased)) {
            let targets = match eases {
                Eases::Rows { address, from, to } => board.properties.get(address).and_then(|one| one.targets.get(from..to)).map(<[Target]>::to_vec).unwrap_or_default(),
                Eases::Target(target) => vec![target],
            };
            for target in self.m().each(targets) {
                self.meter.charge(super::code::find(done.len(), 1));
                if !eases_kind(target.kind) || !done.insert((target.local_id, target.property)) {
                    continue;
                }
                let interpolator = match eased.ease {
                    Ease::Curve(Curve::Linear | Curve::Hold) => None,
                    Ease::Curve(Curve::Cubic { x1, y1, x2, y2 }) => Some(board.push(
                        keys.get("CubicEaseInterpolatorBase"),
                        vec![
                            property(keys.get("CubicInterpolatorBase::x1PropertyKey"), V::Double(x1)),
                            property(keys.get("CubicInterpolatorBase::y1PropertyKey"), V::Double(y1)),
                            property(keys.get("CubicInterpolatorBase::x2PropertyKey"), V::Double(x2)),
                            property(keys.get("CubicInterpolatorBase::y2PropertyKey"), V::Double(y2)),
                        ],
                    )),
                    Ease::Curve(Curve::SpringBounce(bounce)) | Ease::Bounce(bounce) => Some(board.push(keys.get("SpringInterpolatorBase"), vec![property(keys.get("SpringInterpolatorBase::bouncePropertyKey"), V::Double(bounce))])),
                    Ease::Physics { stiffness, damping, mass } => Some(board.push(
                        keys.get("SpringInterpolatorBase"),
                        vec![
                            property(keys.get("SpringInterpolatorBase::stiffnessPropertyKey"), V::Double(stiffness)),
                            property(keys.get("SpringInterpolatorBase::dampingPropertyKey"), V::Double(damping)),
                            property(keys.get("SpringInterpolatorBase::massPropertyKey"), V::Double(mass)),
                        ],
                    )),
                };
                // Milliseconds as the record's seconds, held to what an
                // `f32` holds.
                let mut properties = vec![
                    property(parent, V::Uint(target.local_id)),
                    property(keys.get("PropertyTransitionBase::propertyKeyPropertyKey"), V::Uint(u32::from(target.property))),
                    property(keys.get("PropertyTransitionBase::durationPropertyKey"), V::Double(transition_seconds(eased.duration))),
                ];
                if eased.delay != 0.0 {
                    properties.push(property(keys.get("PropertyTransitionBase::delayPropertyKey"), V::Double(transition_seconds(eased.delay))));
                }
                if let Some(interpolator) = interpolator {
                    properties.push(property(keys.get("PropertyTransitionBase::interpolatorIdPropertyKey"), V::Uint(interpolator)));
                }
                if reduced == words::Reduced::Lands {
                    properties.push(property(keys.get("PropertyTransitionBase::reduciblePropertyKey"), V::Bool(true)));
                }
                if let Some(ev) = end_events.get(&target.local_id) {
                    properties.push(property(PROP_PROP_TRANSITION_END_EVENT, V::String(ev.clone())));
                }
                board.push(keys.get("PropertyTransitionBase"), properties);
            }
        }
    }

    fn listeners(&mut self, board: &mut Board<'p>, keys: &Keys, events: Events) {
        let record = |type_key: &str, properties: Vec<RuntimeProperty>| RuntimeObjectRecord { type_key: keys.get(type_key), properties };
        let listen = keys.get("ListenerInputTypeBase::listenerTypeValuePropertyKey");
        let mut machine = vec![record("StateMachineBase", Vec::new())];
        let fire = |machine: &mut Vec<RuntimeObjectRecord>, event: u32| {
            machine.push(record("ListenerFireEventBase", vec![property(keys.get("ListenerFireEventBase::eventIdPropertyKey"), V::Uint(event))]));
        };
        let on = |machine: &mut Vec<RuntimeObjectRecord>, target: u32| {
            machine.push(record("StateMachineListenerBase", vec![property(keys.get("StateMachineListenerBase::targetIdPropertyKey"), V::Uint(target))]));
        };
        // A keyboard listener's inputs, each a key with a set of modifiers:
        // the listener hears a key that any of them matches.
        let keyed = |machine: &mut Vec<RuntimeObjectRecord>, key: u32, modifiers: core::ops::Range<u32>, phases: u32| {
            machine.push(record("ListenerInputTypeKeyboardBase", vec![property(listen, V::Uint(LISTEN_KEYBOARD))]));
            for modifiers in modifiers { // unmetered: at most MODIFIER_SETS, charged with the machine below
                machine.push(record(
                    "KeyboardInputBase",
                    vec![
                        property(keys.get("KeyboardInputBase::keyTypePropertyKey"), V::Uint(key)),
                        property(keys.get("KeyboardInputBase::modifiersPropertyKey"), V::Uint(modifiers)),
                        property(keys.get("KeyboardInputBase::keyPhasePropertyKey"), V::Uint(phases)),
                    ],
                ));
            }
        };
        for (field, change, submit) in self.m().each(&board.fields) {
            if let (true, Some(event)) = (*change, events.change) {
                on(&mut machine, *field);
                machine.push(record("ListenerInputTypeBase", vec![property(listen, V::Uint(LISTEN_TEXT))]));
                fire(&mut machine, event);
                on(&mut machine, *field);
                keyed(&mut machine, KEY_ANY, 0..MODIFIER_SETS, PHASE_DOWN_REPEAT);
                fire(&mut machine, event);
            }
            if let (true, Some(event)) = (*submit, events.submit) {
                on(&mut machine, *field);
                keyed(&mut machine, KEY_ENTER, 0..1, PHASE_DOWN);
                fire(&mut machine, event);
            }
        }
        for state in ["StateMachineLayerBase", "EntryStateBase", "AnyStateBase", "ExitStateBase"] { // unmetered: four records
            machine.push(record(state, Vec::new()));
        }
        self.meter.charge(machine.len());
        board.machine = machine;
    }

    /// Summary presentation timing for each component presented by a `custom`
    /// or `fade` route of the root router.
    fn presented_timings(&mut self) -> BTreeMap<ComponentId, PresentationTiming> {
        let Some(root) = self.root() else { return BTreeMap::new() };
        let routes = root.router.iter().flat_map(|router| router.routes.iter()); // unmetered: walked through `each` below
        let mut timings = BTreeMap::new();
        for route in self.m().each(routes) {
            if !matches!(route.presentation, crate::checked::Presentation::Fade | crate::checked::Presentation::Custom) {
                continue;
            }
            self.meter.charge(super::code::find(timings.len(), 1));
            if let Some(Some(component)) = self.components.get(route.component.0).copied() {
                // Store the canonical default at component level; explicit per-route
                // `presentation-timing=` overrides live on each `StackRouteRow.timing`
                // so a route that omits timing never inherits another route's timing.
                timings.entry(component).or_insert_with(PresentationTiming::default_timing);
            }
        }
        timings
    }

    /// The components a `fade` row of the root's stack presents: each one
    /// draws its view in a fade box and plays its fade. A `none` row's
    /// component writes nothing more: it arrives and leaves at once.
    fn faded(&mut self) -> BTreeSet<ComponentId> {
        let Some(root) = self.root() else { return BTreeSet::new() };
        let routes = root.router.iter().flat_map(|router| router.routes.iter()); // unmetered: walked through `each` below
        let mut faded = BTreeSet::new();
        for route in self.m().each(routes) {
            if route.presentation != crate::checked::Presentation::Fade {
                continue;
            }
            self.meter.charge(super::code::find(faded.len(), 1));
            if let Some(Some(component)) = self.components.get(route.component.0).copied() {
                faded.insert(component);
            }
        }
        faded
    }

    /// The components the rows of the root's stack show, once each.
    fn stack_shown(&mut self) -> Vec<ComponentId> {
        let Some(root) = self.root() else { return Vec::new() };
        let routes = root.router.iter().flat_map(|router| router.routes.iter()); // unmetered: walked through `each` below
        let mut shown = Vec::new();
        for route in self.m().each(routes) {
            self.meter.charge(shown.len());
            if let Some(Some(component)) = self.components.get(route.component.0).copied()
                && !shown.contains(&component) // unmetered: charged above
            {
                shown.push(component);
            }
        }
        shown
    }

    /// The fade box of a component a `fade` row presents, which its view is
    /// drawn in, and the backdrop under it, first in it. The box is a block
    /// that holds its children's margins as the artboard does, as wide and
    /// as tall as the artboard, so the view's elements are laid out in it
    /// as they would be in the artboard; a host that uses the component
    /// fits it as it fits the root ([`Fit`]). The backdrop is absolute at
    /// four zero insets, so it takes no room, and paints the canvas the
    /// host would clear behind the component ([`look::CANVAS`]), beneath
    /// the view: its z-index is below the boxes in flow.
    ///
    /// At rest both draw nothing of their own: the box clips nothing and
    /// the backdrop is not shown. Only the fade's timelines turn them on
    /// ([`Self::played`]), so wherever the component is drawn with no fade,
    /// in a use or as a row of a `for`, it draws as it would with no box.
    /// While it fades, the box clips what overflows it and so fades as one
    /// picture, the backdrop inside it, as a CSS element under opacity
    /// does.
    fn fade_box(board: &mut Board<'p>, keys: &Keys) -> FadeBoxes {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let wrapper = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(0))]);
        board.boxes.push(wrapper);
        let wrapper_layout = board.push(
            keys.get("LayoutCssStyleBase"),
            vec![
                property(parent_id, V::Uint(wrapper)),
                property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLOW_ROOT)),
                property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
                property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(look::FULL_PERCENT)),
                property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(look::FULL_PERCENT)),
            ],
        );
        let backdrop_layout = Self::backdrop(board, keys, wrapper);
        FadeBoxes { wrapper, wrapper_layout, backdrop_layout }
    }

    /// The backdrop under what fades, first in `parent`, the fade box or a
    /// `move` row's artboard: absolute at four zero insets, so it takes no
    /// room, painting the canvas the host would clear behind the component
    /// ([`look::CANVAS`]) beneath the view, its z-index below the boxes in
    /// flow, and not shown at rest. Its layout record's local id, whose
    /// `display` the timelines key.
    fn backdrop(board: &mut Board<'p>, keys: &Keys, parent: u32) -> u32 {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let backdrop = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(parent))]);
        board.boxes.push(backdrop);
        let mut css = vec![
            property(parent_id, V::Uint(backdrop)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_NONE)),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
            property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(look::POSITION_ABSOLUTE)),
            // Beneath the view in the fade box's paint order, which the
            // engine keeps as CSS does: a positioned box with no z-index
            // paints over the boxes in flow.
            property(keys.get("LayoutCssStyleBase::zIndexKindPropertyKey"), V::Uint(look::Z_INDEX_NUMBER)),
            property(keys.get("LayoutCssStyleBase::zIndexPropertyKey"), V::Double(look::BENEATH)),
        ];
        for side in ["Top", "Right", "Bottom", "Left"] { // unmetered: four sides
            css.push(property(keys.get(&format!("LayoutCssStyleBase::inset{side}KindPropertyKey")), V::Uint(INSET_LENGTH)));
            css.push(property(keys.get(&format!("LayoutCssStyleBase::inset{side}PropertyKey")), V::Double(0.0)));
        }
        let backdrop_layout = board.push(keys.get("LayoutCssStyleBase"), css);
        let fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(backdrop))]);
        board.push(keys.get("SolidColorBase"), vec![property(parent_id, V::Uint(fill)), property(keys.get("SolidColorBase::colorValuePropertyKey"), V::Color(look::CANVAS))]);
        backdrop_layout
    }

    /// The steps of a component a `move` row presents, `upper`
    /// ([`moves`]): its plain fade first, then each step that flies
    /// anything, numbered in the page's order
    /// ([`primer_plan::step_inputs::move_step`]). A step that flies writes on
    /// this artboard a flight record for each copy of each pair, forward
    /// and then back, the copy beneath first, so its own draws above both
    /// ways (live-moves.md); each half of it plays a timeline that fades
    /// the artboard as the plain fade does and flies each pair: its own
    /// copy fades in arriving and out leaving, and the copy beneath holds
    /// at full strength under it when the pair rule says so
    /// ([`moves::Pair::holds`]), else fades the other way. A carried pair
    /// ([`moves::carry`]) writes one flight record each way, which its unit
    /// names twice and marks as transferring, and its half keys only how
    /// far it has flown: one living instance flies at full strength, with
    /// no corners of its own. A step over a component it shares no element
    /// with plays the plain fade. Each step, flying or not, is named on the
    /// page both ways, with the uses it carries between
    /// ([`MoveStep::carried`]).
    fn stepped(&mut self, board: &mut Board<'p>, keys: &Keys, upper: &moves::Upper<'p>, shows: &Shows<'_, 'p>) -> Result<Stepped, super::Stop> {
        use primer_plan::step_inputs::move_step;
        let parent = keys.get("ComponentBase::parentIdPropertyKey");
        let (key_key, size_key) = (keys.get("LiveFlightBase::keyPropertyKey"), keys.get("LiveFlightBase::sizeModePropertyKey"));
        // Each flight record: its key, counted from 1 on this artboard, and
        // its local id.
        let mut flights: u32 = 0;
        let mut flight = |board: &mut Board<'p>, mode: nuxie_scene_compiler::flight_rules::SizeMode| {
            flights = flights.saturating_add(1);
            let local_id = board.push(keys.get("LiveFlightBase"), vec![property(parent, V::Uint(0)), property(key_key, V::Uint(flights)), property(size_key, V::Uint(mode.value()))]);
            (flights, local_id)
        };
        self.meter.charge(super::code::find(shows.named.len(), 1));
        let Some((_, own)) = shows.named.get(&upper.component).copied() else {
            return Err(self.fault("a component a `custom` row presents with no artboard"));
        };
        let mut plays = vec![Play::fade()];
        let mut page = Vec::new();
        for over in self.m().each(&upper.steps) {
            self.meter.charge(super::code::find(shows.named.len(), 1));
            // A component with no view has no artboard to be beneath.
            let Some((_, under)) = shows.named.get(&over.beneath).copied() else { continue };
            let forward = format!("{under}>{own}");
            let back = format!("{forward}.reverse");
            self.meter.charge(forward.len().saturating_mul(2));
            let (mut onward, mut backward) = (Vec::new(), Vec::new());
            let (mut entering, mut exiting) = (Vec::new(), Vec::new());
            for going in [true, false] { // unmetered: both ways, each pair charged below
                for pair in self.m().each(&over.pairs) {
                    self.meter.charge(shows.keyed.len().saturating_add(shows.moves.keyed.get(&over.beneath).map_or(0, Vec::len)));
                    let (Some(low), Some(top)) = (shows.moves.key(over.beneath, pair.id), shows.moves.key(upper.component, pair.id)) else {
                        return Err(self.fault("an element that flies with no flight key"));
                    };
                    if let Some([lower_use, upper_use]) = pair.carried {
                        if !self.use_placed(over.beneath, lower_use) && !self.use_placed(upper.component, upper_use) {
                            let (carrier, carrier_at) = flight(board, if going { pair.upper } else { pair.lower });
                            let flown = Flown { local_id: carrier_at, fade: None, corners: None, filter_blur: None, backdrop_blur: None };
                            if going {
                                onward.push(([low, top, carrier, carrier], true));
                                entering.push(flown);
                            } else {
                                backward.push(([top, low, carrier, carrier], true));
                                exiting.push(flown);
                            }
                            continue;
                        }
                        let (lower, lower_at) = flight(board, pair.lower);
                        let (own_flight, own_at) = flight(board, pair.upper);
                        if going {
                            onward.push(([low, top, lower, own_flight], false));
                            entering.push(Flown { local_id: lower_at, fade: Some((0.0, 0.0)), corners: None, filter_blur: None, backdrop_blur: None });
                            entering.push(Flown { local_id: own_at, fade: None, corners: None, filter_blur: None, backdrop_blur: None });
                        } else {
                            backward.push(([top, low, own_flight, lower], false));
                            exiting.push(Flown { local_id: lower_at, fade: None, corners: None, filter_blur: None, backdrop_blur: None });
                            exiting.push(Flown { local_id: own_at, fade: Some((0.0, 0.0)), corners: None, filter_blur: None, backdrop_blur: None });
                        }
                        continue;
                    }
                    let (lower, lower_at) = flight(board, pair.lower);
                    let (own_flight, own_at) = flight(board, pair.upper);
                    // Both copies of a pair that shares an outline draw it,
                    // from the copy left to the copy landed on.
                    let flown = |local_id, fade, corners, filter_blur, backdrop_blur| Flown { local_id, fade: Some(fade), corners, filter_blur, backdrop_blur };
                    if going {
                        onward.push(([low, top, lower, own_flight], false));
                        entering.push(flown(lower_at, if pair.holds { (1.0, 1.0) } else { (1.0, 0.0) }, pair.outline, pair.filter_blur, pair.backdrop_blur));
                        entering.push(flown(own_at, (0.0, 1.0), pair.outline, pair.filter_blur, pair.backdrop_blur));
                    } else {
                        let outline = pair.outline.map(|[beneath, own]| [own, beneath]);
                        let filter_blur = pair.filter_blur.map(|[beneath, own]| [own, beneath]);
                        let backdrop_blur = pair.backdrop_blur.map(|[beneath, own]| [own, beneath]);
                        backward.push(([top, low, own_flight, lower], false));
                        exiting.push(flown(lower_at, if pair.holds { (1.0, 1.0) } else { (0.0, 1.0) }, outline, filter_blur, backdrop_blur));
                        exiting.push(flown(own_at, (1.0, 0.0), outline, filter_blur, backdrop_blur));
                    }
                }
            }
            let animation = if over.pairs.is_empty() {
                None
            } else {
                let at = plays.len();
                let number = move_step(u16::try_from(at.saturating_sub(1)).unwrap_or(u16::MAX));
                plays.push(Play {
                    number,
                    entering: Half { timeline: forward.clone(), layer: format!("entering {forward}"), flights: entering },
                    exiting: Half { timeline: back.clone(), layer: format!("exiting {forward}"), flights: exiting },
                });
                u32::try_from(at.saturating_mul(2)).ok()
            };
            page.push(PageStep { name: forward, from: under.to_owned(), to: own.to_owned(), animation, units: onward });
            page.push(PageStep { name: back, from: own.to_owned(), to: under.to_owned(), animation: animation.map(|at| at.saturating_add(1)), units: backward });
        }
        Ok(Stepped { plays, page })
    }

    /// The fade and the steps of a component a `fade` or a `move` row
    /// presents, `plays`, in its one machine ([`Self::listeners`]), written
    /// with the engine compiler's typed animation model: a timeline for
    /// each half of each step, keying the opacity of `carrier` from 0 to 1
    /// arriving and from 1 to 0 leaving, at a step's default length and
    /// curve ([`nuxie_scene_compiler::step_defaults::step_defaults`]), each
    /// turning on its clip, when it has one, and the backdrop at its start
    /// ([`Self::fade_box`], [`Self::backdrop`]), and flying each flight
    /// record of the half from its start to its end along the same curve,
    /// fading it as the half says ([`Self::stepped`]) and running its
    /// corners when its pair shares one outline; the machine's two
    /// number inputs of the step contract ([`primer_plan::step_inputs`]); and
    /// a layer for each half. A half's layer plays its timeline once its
    /// phase and its step's number are written, fires the half's event,
    /// `ended`, when the timeline ends, and holds there until the phase or
    /// the step changes, when it puts back the pose at rest, the records'
    /// own values, and is idle again. Idle and ended key nothing, so a
    /// component at rest asks the engine for no frames. Each half's
    /// timeline is at its place among the artboard's animations: the
    /// halves of each step in turn, arriving first. With each half's
    /// length.
    fn played(&mut self, board: &mut Board<'p>, keys: &Keys, carrier: Carrier, plays: &[Play], ended: (u32, u32)) -> Result<u32, super::Stop> {
        use primer_plan::step_inputs::{PHASE_ENTERING, PHASE_EXITING, PHASE_INPUT, STEP_INPUT};
        use super::animation_graph::{
            AnimationGraphSnapshot, ExitTimeMode, KeyFrame, KeyFrameInterpolation, KeyedObject, KeyedProperty, KeyedPropertyMixBehavior, KeyedPropertyValueType, LayerState, LinearAnimation,
            StateFireAction, StateFireOccurs, StateMachine, StateMachineInput, StateMachineLayer, StateTransition, StateTransitionCondition, TransitionComparator,
        };
        let defaults = nuxie_scene_compiler::step_defaults::step_defaults();
        let Some(curve) = nuxie_scene_compiler::step_defaults::CubicBezier::parse(&defaults.curve) else {
            return Err(self.fault("a step's default curve that is no cubic-bezier"));
        };
        let length = defaults.duration_ms;
        // The timeline of the pose at rest.
        const REST: &str = "rest";
        // The timeline idle and ended play: it keys nothing and lasts no
        // time, so a layer at rest holds the pose it finds and asks the
        // engine for no more frames (UNIV-7468).
        const STILL: &str = "still";
        // A frame a millisecond, so the half lasts exactly its length.
        let frames = length as f32;
        let (wrapper, wrapper_style, backdrop_style, entered, exited) = ("wrapper", "wrapper-style", "backdrop-style", "entered", "exited");
        let mut object_ids = std::collections::HashMap::from([
            (wrapper.to_owned(), carrier.faded),
            (backdrop_style.to_owned(), carrier.backdrop),
            (entered.to_owned(), ended.0),
            (exited.to_owned(), ended.1),
        ]);
        if let Some(clip) = carrier.clip {
            object_ids.insert(wrapper_style.to_owned(), clip);
        }
        // Each flight record, by its local id.
        let flown = |local_id: u32| format!("flight{local_id}");
        for play in self.m().each(plays) {
            for one in self.m().each(play.entering.flights.iter().chain(&play.exiting.flights)) {
                object_ids.insert(flown(one.local_id), one.local_id);
            }
        }
        // A value set at a timeline's start and held.
        let held = |id: &str, key: u16, value: u32| KeyedProperty {
            id: id.to_owned(),
            property_key: key,
            value_type: KeyedPropertyValueType::Uint,
            mix_behavior: KeyedPropertyMixBehavior::Discrete,
            key_frames: vec![KeyFrame { id: format!("{id}.0"), frame: 0.0, value_type: KeyedPropertyValueType::Uint, value: value.into(), interpolation: Some(KeyFrameInterpolation::Hold) }],
        };
        let opacity_key = keys.get("WorldTransformComponentBase::opacityPropertyKey");
        // Two keys along the default curve, from `from` at the start to
        // `to` at the end.
        let eased = |id: String, key: u16, from: f32, to: f32| KeyedProperty {
            id: id.clone(),
            property_key: key,
            value_type: KeyedPropertyValueType::Number,
            mix_behavior: KeyedPropertyMixBehavior::Interpolate,
            key_frames: vec![
                KeyFrame {
                    id: format!("{id}.0"),
                    frame: 0.0,
                    value_type: KeyedPropertyValueType::Number,
                    value: from.into(),
                    interpolation: Some(KeyFrameInterpolation::Cubic { x1: curve.x1 as f32, y1: curve.y1 as f32, x2: curve.x2 as f32, y2: curve.y2 as f32 }),
                },
                KeyFrame { id: format!("{id}.1"), frame: frames, value_type: KeyedPropertyValueType::Number, value: to.into(), interpolation: Some(KeyFrameInterpolation::Linear) },
            ],
        };
        let (progress_key, fade_key) = (keys.get("LiveFlightBase::progressPropertyKey"), keys.get("LiveFlightBase::fadePropertyKey"));
        let corner_keys = ["TopLeft", "TopRight", "BottomRight", "BottomLeft"].map(|corner| keys.get(&format!("LiveFlightBase::corner{corner}PropertyKey")));
        let (filter_blur_key, backdrop_blur_key) = (
            keys.get("LiveFlightBase::filterBlurPropertyKey"),
            keys.get("LiveFlightBase::backdropBlurPropertyKey"),
        );
        // Each flight record of a half, flown from its start to its end and
        // faded as the half says, and when it shares an outline, each of its
        // corners run along the same curve as its progress, so a corner at
        // a frame is `from + (to - from)` times how far it has flown. A
        // record that shares none keeps its own corners: no key, and the
        // record's own -1, "this flight carries no corners".
        let flying = |name: &str, flights: &[Flown]| -> Vec<KeyedObject> {
            flights
                .iter() // unmetered: a half's flight records, charged as each was written
                .map(|one| {
                    let object = flown(one.local_id);
                    let mut keyed = vec![eased(format!("{name}.{object}.progress"), progress_key, 0.0, 1.0)];
                    if let Some((from, to)) = one.fade {
                        keyed.push(eased(format!("{name}.{object}.fade"), fade_key, from, to));
                    }
                    if let Some([from, to]) = one.corners {
                        for (corner, key) in corner_keys.iter().enumerate() { // unmetered: four corners
                            keyed.push(eased(format!("{name}.{object}.corner{corner}"), *key, from[corner], to[corner]));
                        }
                    }
                    if let Some([from, to]) = one.filter_blur {
                        keyed.push(eased(format!("{name}.{object}.filterBlur"), filter_blur_key, from, to));
                    }
                    if let Some([from, to]) = one.backdrop_blur {
                        keyed.push(eased(format!("{name}.{object}.backdropBlur"), backdrop_blur_key, from, to));
                    }
                    KeyedObject { id: format!("{name}.{object}"), object_key: object.clone(), keyed_properties: keyed }
                })
                .collect()
        };
        // A timeline keying the carrier's opacity with `opacity`, its clip
        // on both axes to `clip` when it has one, the backdrop's `display`
        // to `shown`, and `flights`.
        let timeline = |name: &str, duration: f32, opacity: KeyedProperty, clip: u32, shown: u32, flights: Vec<KeyedObject>| LinearAnimation {
            id: name.to_owned(),
            name: Some(name.to_owned()),
            artboard_id: None,
            fps: 1000.0,
            duration,
            speed: 1.0,
            loop_value: 0,
            enable_work_area: None,
            work_start: None,
            work_end: None,
            quantize: None,
            keyed_objects: [
                vec![KeyedObject { id: format!("{name}.wrapper"), object_key: wrapper.to_owned(), keyed_properties: vec![opacity] }],
                carrier
                    .clip
                    .map(|_| KeyedObject {
                        id: format!("{name}.clip"),
                        object_key: wrapper_style.to_owned(),
                        keyed_properties: vec![
                            held(&format!("{name}.clip.x"), keys.get("LayoutCssStyleBase::overflowXPropertyKey"), clip),
                            held(&format!("{name}.clip.y"), keys.get("LayoutCssStyleBase::overflowYPropertyKey"), clip),
                        ],
                    })
                    .into_iter() // unmetered: one or none
                    .collect(),
                vec![KeyedObject {
                    id: format!("{name}.backdrop"),
                    object_key: backdrop_style.to_owned(),
                    keyed_properties: vec![held(&format!("{name}.backdrop.display"), keys.get("LayoutCssStyleBase::displayPropertyKey"), shown)],
                }],
                flights,
            ]
            .concat(),
        };
        // A half: the carrier's opacity from `from` to `to` along the
        // default curve, its clip on and the backdrop shown from its start,
        // and its flights.
        let half = |half: &Half, from: f32, to: f32| {
            let name = half.timeline.as_str();
            timeline(name, frames, eased(format!("{name}.opacity"), opacity_key, from, to), look::OVERFLOW_CLIP, DISPLAY_BLOCK, flying(name, &half.flights))
        };
        // The pose at rest, as the records write it: the box whole and
        // clipping nothing, the backdrop not shown. One frame long.
        let rest = {
            let whole = KeyedProperty {
                id: format!("{REST}.opacity"),
                property_key: opacity_key,
                value_type: KeyedPropertyValueType::Number,
                mix_behavior: KeyedPropertyMixBehavior::Discrete,
                key_frames: vec![KeyFrame { id: format!("{REST}.opacity.0"), frame: 0.0, value_type: KeyedPropertyValueType::Number, value: 1.0.into(), interpolation: Some(KeyFrameInterpolation::Hold) }],
            };
            timeline(REST, 1.0, whole, look::OVERFLOW_VISIBLE, DISPLAY_NONE, Vec::new())
        };
        let still = LinearAnimation {
            id: STILL.to_owned(),
            name: Some(STILL.to_owned()),
            artboard_id: None,
            fps: 1000.0,
            duration: 0.0,
            speed: 1.0,
            loop_value: 0,
            enable_work_area: None,
            work_start: None,
            work_end: None,
            quantize: None,
            keyed_objects: Vec::new(),
        };
        let number = |input: &str, comparator: TransitionComparator, value: f32| StateTransitionCondition::Input { input_id: input.to_owned(), comparator, value: Some(value.into()) };
        let transition = |id: String, from: &str, to: &str, conditions: Vec<StateTransitionCondition>, at_end: bool| StateTransition {
            id,
            from_state_id: from.to_owned(),
            to_state_id: to.to_owned(),
            conditions,
            fire_actions: Vec::new(),
            mix: None,
            mix_time_mode: None,
            exit_time: at_end.then_some(1.0),
            exit_time_mode: at_end.then_some(ExitTimeMode::Normalized),
            random_weight: None,
            enable_exit_time: Some(at_end),
            enable_early_exit: None,
            pause_on_exit: None,
            hold: false,
        };
        // A half's layer: idle, then playing `animation` once its phase and
        // its step's number, `step`, are written, then ended, firing
        // `event`, held there. A change of the phase or the step leaves
        // playing or ended through the rest pose, one frame long, and then
        // idle. Idle and ended play the still timeline.
        let layer = |name: &str, animation: &str, phase: f32, event: &str, step: f32| {
            let still = |id: String, fire_actions| LayerState::Animation { id, animation_id: Some(STILL.to_owned()), speed: None, random: None, reset: None, fire_actions };
            let state = |state: &str| format!("{name}.{state}");
            let states = vec![
                LayerState::Entry { id: state("entry"), random: None, reset: None, fire_actions: Vec::new() },
                LayerState::Any { id: state("any"), random: None, reset: None, fire_actions: Vec::new() },
                LayerState::Exit { id: state("exit"), random: None, reset: None, fire_actions: Vec::new() },
                still(state("idle"), Vec::new()),
                LayerState::Animation { id: state("playing"), animation_id: Some(animation.to_owned()), speed: None, random: None, reset: Some(true), fire_actions: Vec::new() },
                still(
                    state("ended"),
                    vec![StateFireAction::FireEvent {
                        id: state("ended.fire"),
                        event_object_key: event.to_owned(),
                        occurs: Some(StateFireOccurs::AtStart),
                    }],
                ),
                LayerState::Animation { id: state("restoring"), animation_id: Some(REST.to_owned()), speed: None, random: None, reset: Some(true), fire_actions: Vec::new() },
            ];
            let mut transitions = vec![
                transition(state("rest"), &state("entry"), &state("idle"), Vec::new(), false),
                transition(state("start"), &state("idle"), &state("playing"), vec![number("phase", TransitionComparator::Eq, phase), number("step", TransitionComparator::Eq, step)], false),
            ];
            for from in ["playing", "ended"] { // unmetered: two
                transitions.push(transition(state(&format!("{from}.phase")), &state(from), &state("restoring"), vec![number("phase", TransitionComparator::Neq, phase)], false));
                transitions.push(transition(state(&format!("{from}.step")), &state(from), &state("restoring"), vec![number("step", TransitionComparator::Neq, step)], false));
            }
            transitions.push(transition(state("end"), &state("playing"), &state("ended"), Vec::new(), true));
            transitions.push(transition(state("restored"), &state("restoring"), &state("idle"), Vec::new(), true));
            StateMachineLayer { id: name.to_owned(), name: Some(name.to_owned()), states, transitions }
        };
        // Each step's two halves, arriving first, and their layers.
        let (mut halves, mut layers) = (Vec::new(), Vec::new());
        for play in self.m().each(plays) {
            self.meter.charge(play.entering.flights.len().saturating_add(play.exiting.flights.len()));
            halves.push(half(&play.entering, 0.0, 1.0));
            halves.push(half(&play.exiting, 1.0, 0.0));
            layers.push(layer(&play.entering.layer, &play.entering.timeline, PHASE_ENTERING, entered, play.number));
            layers.push(layer(&play.exiting.layer, &play.exiting.timeline, PHASE_EXITING, exited, play.number));
        }
        let snapshot = AnimationGraphSnapshot {
            linear_animations: [halves, vec![rest, still]].concat(),
            state_machines: vec![StateMachine {
                id: "machine".to_owned(),
                name: None,
                artboard_id: None,
                inputs: vec![
                    StateMachineInput::Number { id: "phase".to_owned(), name: PHASE_INPUT.to_owned(), default_value: None },
                    StateMachineInput::Number { id: "step".to_owned(), name: STEP_INPUT.to_owned(), default_value: None },
                ],
                layers,
            }],
        };
        self.graph(board, keys, &snapshot, &object_ids, "fade")?;
        Ok(length)
    }

    /// The records of `snapshot`, the timelines and machine of a fade, a
    /// page's steps or the view's animations (`what`), whose keys name the
    /// artboard's objects by `object_ids`: its timelines after those the
    /// artboard has, its machine's inputs after the machine's own record,
    /// and its layers after the machine's last.
    fn graph(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        snapshot: &super::animation_graph::AnimationGraphSnapshot,
        object_ids: &std::collections::HashMap<String, u32>,
        what: &str,
    ) -> Gen {
        let built = match super::animation_graph::build_animation_graph_runtime_objects(snapshot, object_ids) {
            Ok(built) => built,
            Err(error) => return Err(self.fault(&format!("the {what}'s records could not be built: {} at {}", error.code, error.path))),
        };
        // In the order the engine reads them, which the typed model's
        // ordering gives. A record's dependencies outside the graph, on the
        // artboard's own records, are met already: they come first. The
        // charge pays for each record taken in, its properties (as many as
        // its type has), its dependencies (a few, fixed by its kind) and its
        // ordering.
        self.meter.charge(built.objects.len().saturating_mul(3));
        let known: BTreeSet<&str> = built.objects.iter().map(|object| object.object_key.as_str()).collect(); // unmetered: charged above
        let orderable: Vec<super::animation_graph::OrderableRuntimeObject> = built
            .objects
            .iter() // unmetered: charged above
            .map(|object| super::animation_graph::OrderableRuntimeObject {
                object_key: object.object_key.clone(),
                stable_sort_key: object.stable_sort_key.clone(),
                record: RuntimeObjectRecord { type_key: object.type_key, properties: object.properties.clone() },
                dependencies: object
                    .dependencies
                    .iter() // unmetered: as above
                    .filter(|dependency| known.contains(dependency.target_key.as_str()))
                    .map(|dependency| super::animation_graph::ObjectDependency { target_key: dependency.target_key.clone(), reason: dependency.reason })
                    .collect(),
            })
            .collect(); // unmetered: as above
        let ordered = match super::animation_graph::order_runtime_objects(&orderable) {
            Ok(ordered) => ordered,
            Err(error) => return Err(self.fault(&format!("the {what}'s records could not be ordered: {error}"))),
        };
        // The timelines, then the machine, whose own record is the one the
        // artboard's machine already has: its inputs follow that record,
        // and its layers follow the machine's own. Its timelines follow
        // those the artboard has already, so each state names its timeline
        // by its place among them all.
        let animation_key = keys.get("LinearAnimationBase");
        let before = self.m().each(&board.timelines).filter(|record| record.type_key == animation_key).count();
        let before = u32::try_from(before).unwrap_or(u32::MAX);
        let machine_key = keys.get("StateMachineBase");
        let split = if snapshot.state_machines.is_empty() {
            ordered.len()
        } else {
            let Some(split) = ordered.iter().position(|object| object.record.type_key == machine_key) else { // unmetered: as above
                return Err(self.fault(&format!("the {what}'s records with no machine")));
            };
            split
        };
        // An interpolator is one of the artboard's objects: each takes the
        // next local id after its records and the interpolators written
        // before it, in the order written, and each key names it by that
        // id.
        let interpolator_key = keys.get("InterpolatingKeyFrameBase::interpolatorIdPropertyKey");
        let mut interpolators = std::collections::HashMap::new();
        for object in self.m().each(&ordered[..split]) {
            if object.object_key.contains("/interpolator/") {
                let local_id = board.records.len().saturating_add(board.interpolators).saturating_add(interpolators.len());
                interpolators.insert(object.object_key.clone(), u32::try_from(local_id).unwrap_or(u32::MAX));
            }
        }
        for object in self.m().each(&ordered[..split]) {
            let mut record = object.record.clone();
            let named = object.dependencies.iter().find_map(|dependency| interpolators.get(&dependency.target_key)); // unmetered: a key's two dependencies
            if let Some(local_id) = named.copied() {
                put(&mut record.properties, interpolator_key, V::Uint(local_id));
            }
            board.timelines.push(record);
        }
        let input_key = keys.get("StateMachineNumberBase");
        let inputs: Vec<RuntimeObjectRecord> = self.m().each(&ordered[split..]).filter(|object| object.record.type_key == input_key).map(|object| object.record.clone()).collect();
        // Its inputs follow those the machine has already, so a condition
        // names its input by its place among them all.
        let had = self.m().each(&board.machine).filter(|record| record.type_key == input_key).count();
        let had_u32 = u32::try_from(had).unwrap_or(u32::MAX);
        for (at, input) in self.m().each(snapshot.state_machines.iter().flat_map(|machine| machine.inputs.iter()).enumerate()) {
            let name = match input {
                super::animation_graph::StateMachineInput::Number { name, .. } | super::animation_graph::StateMachineInput::Boolean { name, .. } | super::animation_graph::StateMachineInput::Trigger { name, .. } => name,
            };
            board.inputs.push((name.clone(), had_u32.saturating_add(u32::try_from(at).unwrap_or(u32::MAX))));
        }
        let input_id = keys.get("TransitionInputConditionBase::inputIdPropertyKey");
        board.interpolators = board.interpolators.saturating_add(interpolators.len());
        let (state_key, animation_id) = (keys.get("AnimationStateBase"), keys.get("AnimationStateBase::animationIdPropertyKey"));
        let layers: Vec<RuntimeObjectRecord> = self
            .m()
            .each(&ordered[split..])
            .skip(1)
            .filter(|object| object.record.type_key != input_key)
            .map(|object| {
                let mut record = object.record.clone();
                if record.type_key == state_key {
                    for one in record.properties.iter_mut().filter(|one| one.key == animation_id) { // unmetered: a state's few properties
                        if let V::Uint(at) = one.value {
                            one.value = V::Uint(at.saturating_add(before));
                        }
                    }
                }
                for one in record.properties.iter_mut().filter(|one| one.key == input_id) { // unmetered: a record's few properties
                    if let V::Uint(at) = one.value {
                        one.value = V::Uint(at.saturating_add(had_u32));
                    }
                }
                record
            })
            .collect();
        if let Some(name) = snapshot.state_machines.first().and_then(|machine| machine.name.as_deref())
            && let Some(head) = board.machine.first_mut()
            && head.type_key == machine_key
        {
            put(&mut head.properties, keys.get("AnimationBase::namePropertyKey"), V::String(name.to_owned()));
        }
        let at = board.machine.len().min(1).saturating_add(had).min(board.machine.len());
        board.machine.splice(at..at, inputs);
        board.machine.extend(layers); // unmetered: charged as they were taken
        Ok(())
    }

    /// Each handler's and each `if` side's address, from the boxes drawn.
    fn addressed(&mut self, board: &mut Board<'p>, keys: &Keys, viewed: &Viewed<'p>) -> Gen {
        // The boxes in the order of their objects, each found by a binary
        // search.
        self.meter.charge(sorting(board.objects.len()));
        if keyed(&mut board.objects, |a, b| a.object.cmp(&b.object)).is_none() {
            return Err(self.fault("an object drawn as two boxes"));
        }
        let mut made_objects: HashSet<ObjectId> = HashSet::new();
        for one in self.m().each(&board.made) {
            if let Some(oid) = one.object {
                made_objects.insert(oid);
            }
            for &(_, run_oid) in self.m().each(&one.run_objects) {
                made_objects.insert(run_oid);
            }
        }
        for (object, handler, event) in self.m().each(&viewed.handlers) {
            // A press, swipe, or `scene3d` script event is heard on the
            // element's box (or text run); an edit, Return, or `video` event
            // on its field. A command-made element or run has no scene-file id
            // and routes through `PressTarget::Created` / `surface_script_event_heard`.
            let listener_target = if *event == words::TAP_EVENT
                || *event == words::SWIPERIGHT
                || *event == words::SWIPELEFT
                || *event == words::SWIPEUP
                || *event == words::SWIPEDOWN
            {
                self.meter.charge(super::code::find(board.objects.len(), 1));
                found(&board.objects, object, |one| one.object).map(|one| one.local_id)
            } else if *event == primer_plan::property::words::CHANGE
                || *event == primer_plan::property::words::SUBMIT
                || words::VIDEO_EVENTS.contains(event)
            {
                self.meter.charge(super::code::find(board.field_of.len(), 1));
                board.field_of.get(object).map(|one| one.field).or_else(|| {
                    self.meter.charge(super::code::find(board.objects.len(), 1));
                    found(&board.objects, object, |one| one.object).map(|one| one.local_id)
                })
            } else {
                self.meter.charge(super::code::find(board.objects.len(), 1));
                found(&board.objects, object, |one| one.object).map(|one| one.local_id)
            };
            let Some(listener_target) = listener_target else {
                if made_objects.contains(object) {
                    continue;
                }
                return Err(self.fault("a handler on an object that is no box"));
            };
            board.handlers.push(HandlerAddress { handler: *handler, listener_target, event: (*event).to_owned() });
        }
        let display = keys.get("LayoutCssStyleBase::displayPropertyKey");
        for (region, sides) in self.m().each(&viewed.regions) {
            for &(arm, object) in self.m().each(sides) {
                let side = match object {
                    Some(object) => {
                        self.meter.charge(super::code::find(board.sides.len(), 1));
                        board.sides.get(&object).copied()
                    }
                    // A use: its artboard's own record, inside the
                    // occurrence its host holds, and its host.
                    None => {
                        self.meter.charge(board.hosts.len());
                        let host = board.hosts.iter().find(|one| one.region == *region && one.arm == arm).map(|one| one.host);
                        self.meter.charge(super::code::find(board.host_display.len(), 1));
                        host.map(|host| (host, ARTBOARD_RECORD, board.host_display.get(&host).copied().unwrap_or(DISPLAY_BLOCK)))
                    }
                };
                let Some((reset, record, shown)) = side else {
                    return Err(self.fault("a side of an `if` that is no box and no use"));
                };
                board.arms.push(ArmAddress {
                    region: *region,
                    arm,
                    display: Target { local_id: record, property: display, kind: ValueKind::Unsigned },
                    hidden: DISPLAY_NONE,
                    shown,
                    reset,
                });
            }
        }
        Ok(())
    }

    /// That no property of a record is the target of two addresses: each
    /// write the machine makes has one place it lands, and nothing else
    /// writes there. A fault otherwise, which stops the plan. Made in each
    /// artboard over its own records: a use's side is hidden and shown in
    /// its own occurrence, by that use alone.
    fn one_writer(&mut self, board: &Board<'p>) -> Gen {
        // unmetered: each target charged as it was found, and the sort below
        let mut targets: Vec<(u32, u16)> = board.properties.iter().flat_map(|one| one.targets.iter().map(|target| (target.local_id, target.property))).collect();
        let own = |arm: &&ArmAddress| !board.hosts.iter().any(|one| one.region == arm.region && one.arm == arm.arm); // unmetered: a view holds a use or two
        targets.extend(self.m().each(&board.arms).filter(own).map(|arm| (arm.display.local_id, arm.display.property)));
        self.meter.charge(sorting(targets.len()));
        targets.sort_unstable();
        if targets.windows(2).any(|pair| matches!(pair, [a, b] if a == b)) { // unmetered: as above
            return Err(self.fault("one property of a record is the target of two addresses"));
        }
        Ok(())
    }

    /// `value`, written out for `name` of an element of `viewed`, as the
    /// property of `kind` holds it, through the one conversion the
    /// machine's writes take too ([`ValueKind::written`]). A value the
    /// property cannot hold stops the compile with an error naming the
    /// attribute and the value; nothing is written.
    fn held(&mut self, viewed: &Viewed<'p>, span: Span, name: &str, kind: ValueKind, value: &Value) -> Result<V, super::Stop> {
        if let Value::Text(text) = value {
            self.meter.charge(text.len());
        }
        match kind.written(value) {
            Some(written) => Ok(record_value(written)),
            None => {
                self.at = (viewed.decl.file, span);
                let shown = shown_value(value);
                Err(self.fault(&format!("`{name}` cannot hold {shown}: the engine's property does not take that value")))
            }
        }
    }

    /// Each element and use of `nodes` drawn under `parent`, the box of
    /// the element `above` (none at the top of a view), in the view's
    /// order. Under a `stack` the first element or use written straight
    /// under it with no pin lays out as in a column, and every other child
    /// floats over it ([`look::POSITION_ABSOLUTE`]): a pinned one at the
    /// stack's edges its pins name, and a side of an `if` always.
    ///
    /// Uses an explicit work stack rather than recursing through
    /// [`Self::drawn_element`] so deeply nested views (up to
    /// [`crate::limits::MAX_LEVELS`]) use constant call stack space.
    #[allow(clippy::too_many_arguments)]
    fn drawn(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        drawings: &BTreeMap<ComponentId, Drawing<'p>>,
        placed_components: &BTreeMap<ComponentId, PlacedComponentInfo<'p>>,
        nodes: &'p [ViewNode],
        parent: u32,
        above: Option<&'p ElementDecl>,
        floats_all: bool,
    ) -> Gen {
        let mut path: Vec<crate::syntax::Span> = Vec::new();
        let mut work = vec![DrawStep::List { nodes, parent, above, floats_all }];
        while let Some(step) = work.pop() {
            if !self.meter.charge(1) {
                return Err(super::Stop);
            }
            match step {
                DrawStep::List { nodes, parent, above, floats_all } => {
                    let stack = above.is_some_and(|above| above.tag.text == "stack");
                    let meter = self.m();
                    let pinned = |attributes: &[crate::checked::AttributeDecl]| {
                        meter.each(attributes).any(|attribute| words::PINS.contains(&attribute.name.text.as_str())) // unmetered: four words
                    };
                    if let Some(rec_board) = board.recording.as_ref() {
                        enum ChildItem<'n> {
                            View { node: &'n ViewNode },
                            HostTag { tag_index: usize },
                        }
                        let matching: Vec<(usize, crate::syntax::Pos)> = meter
                            .each(rec_board.host_tags.iter().enumerate())
                            .filter(|(idx, tag)| {
                                rec_board.nodes.get(*idx).is_some_and(Option::is_none)
                                    && tag.place.parents.len() == path.len()
                                    && meter.each(tag.place.parents.iter().zip(&path)).all(|(parent, span)| parent.span == *span)
                            })
                            .map(|(idx, tag)| (idx, tag.span.start))
                            .collect();
                        self.meter.charge(nodes.len().saturating_add(matching.len()));
                        let mut items: Vec<ChildItem<'p>> = Vec::with_capacity(nodes.len().saturating_add(matching.len()));
                        let (mut node_cursor, mut tag_cursor) = (0usize, 0usize);
                        while node_cursor < nodes.len() || tag_cursor < matching.len() {
                            if !self.meter.charge(1) {
                                return Err(super::Stop);
                            }
                            if let Some(&(tag_index, tag_start)) = matching.get(tag_cursor)
                                && nodes.get(node_cursor).is_none_or(|node| tag_start < node.span().start)
                            {
                                items.push(ChildItem::HostTag { tag_index });
                                tag_cursor = tag_cursor.saturating_add(1);
                            } else if let Some(node) = nodes.get(node_cursor) {
                                items.push(ChildItem::View { node });
                                node_cursor = node_cursor.saturating_add(1);
                            } else {
                                break;
                            }
                        }
                        let flow = meter.each(&items).position(|item| match item {
                            ChildItem::View { node: ViewNode::Element(element) } => !pinned(element.attributes.as_slice()),
                            ChildItem::View { node: ViewNode::Use(used) } => !used.placement_carrier && !pinned(used.attributes.as_slice()),
                            ChildItem::View { .. } => false,
                            ChildItem::HostTag { tag_index } => rec_board
                                .host_tags
                                .get(*tag_index)
                                .is_some_and(|tag| tag.boxed && !pinned(tag.placement.as_slice())),
                        });
                        for (at, item) in self.m().each(items.into_iter().enumerate().rev()) {
                            let floats = stack && flow != Some(at);
                            match item {
                                ChildItem::View { node } => {
                                    work.push(DrawStep::Node { node, parent, above, side: false, floats });
                                }
                                ChildItem::HostTag { tag_index } => {
                                    work.push(DrawStep::HostTag { tag_index, parent, floats });
                                }
                            }
                        }
                    } else {
                        let flow = if floats_all {
                            None
                        } else {
                            meter.each(nodes).position(|node| match node {
                                ViewNode::Element(element) => !pinned(element.attributes.as_slice()),
                                ViewNode::Use(used) => !used.placement_carrier && !pinned(used.attributes.as_slice()),
                                // A `stack` holds no `for` (`for.in_stack`).
                                ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_) | ViewNode::Children { .. } => false,
                            })
                        };
                        for (at, node) in self.m().each(nodes.iter().enumerate().rev()) {
                            let floats = stack && flow != Some(at);
                            work.push(DrawStep::Node { node, parent, above, side: false, floats });
                        }
                    }
                }
                DrawStep::HostTag { tag_index, parent, floats } => {
                    self.drawn_host_tag(board, keys, viewed, tag_index, parent, floats)?;
                }
                DrawStep::Node { node, parent, above, side, floats } => match node {
                    ViewNode::Element(element) => match self.drawn_element(board, keys, viewed, element, parent, above, side, floats)? {
                        DrawnChildren::Element { holder, around, prev_color_eased } => {
                            let pop_path = board.recording.is_some();
                            if pop_path {
                                path.push(element.span);
                            }
                            work.push(DrawStep::AfterElement { around, prev_color_eased, pop_path });
                            if !element.paragraph() {
                                work.push(DrawStep::List { nodes: &element.children, parent: holder, above: Some(element), floats_all: false });
                            }
                        }
                        DrawnChildren::Made { holder, around, prev_color_eased } => {
                            let pop_path = board.recording.is_some();
                            if pop_path {
                                path.push(element.span);
                            }
                            work.push(DrawStep::AfterMade { around, prev_color_eased, pop_path });
                            if !element.paragraph() {
                                work.push(DrawStep::List { nodes: &element.children, parent: holder, above: Some(element), floats_all: false });
                            }
                        }
                    },
                    ViewNode::Use(used) => self.drawn_use(board, keys, viewed, drawings, placed_components, used, parent, above, floats)?,
                    ViewNode::If { then, otherwise, .. } if !side => {
                        if let Some(otherwise) = otherwise {
                            work.push(DrawStep::Node { node: otherwise, parent, above, side: true, floats });
                        }
                        work.push(DrawStep::Node { node: then, parent, above, side: true, floats });
                    }
                    ViewNode::If { .. } => return Err(self.fault("an `if` as a side of an `if`")),
                    ViewNode::Match { cases, .. } if !side => {
                        for case in self.m().each(cases.iter().rev()) {
                            work.push(DrawStep::Node { node: &case.shows, parent, above, side: true, floats });
                        }
                    }
                    ViewNode::Match { .. } => return Err(self.fault("a `match` as a side of an `if` or a case of a `match`")),
                    ViewNode::For(rows) if !side && !floats => self.drawn_for(board, keys, viewed, drawings, placed_components, rows, parent, above)?,
                    // Refused by the checker (`for.outside_element`, `for.in_stack`).
                    ViewNode::For(_) => return Err(self.fault("a `for` as a side of an `if`, or in a `stack`")),
                    ViewNode::Children { .. } => {}
                },
                DrawStep::AfterElement { around, prev_color_eased, pop_path } => {
                    if pop_path {
                        path.pop();
                    }
                    if around {
                        board.sides_around.pop();
                    }
                    board.color_eased = prev_color_eased;
                    self.shallower();
                }
                DrawStep::AfterMade { around, prev_color_eased, pop_path } => {
                    if pop_path {
                        path.pop();
                    }
                    board.made_above = around;
                    board.color_eased = prev_color_eased;
                    self.shallower();
                }
            }
        }
        // Every recording tag the checker placed is drawn where it was
        // written: one whose place matched no drawn element is a fault of
        // this emitter, never a node moved silently to the artboard's top.
        let meter = self.m();
        if board.recording.as_ref().is_some_and(|rec| meter.each(rec.nodes.iter()).any(Option::is_none)) {
            return Err(self.fault("a recording tag whose place no drawn element holds"));
        }
        Ok(())
    }

    /// Emits one recording host tag node under `parent` on the command route
    /// that draws nothing and carries the tag's box (authored placement for
    /// `layout="box"` tags, or zero-sized absolute for non-boxed tags).
    fn drawn_host_tag(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        tag_index: usize,
        parent: u32,
        floats: bool,
    ) -> Gen {
        use super::recording::RecordingTagNode;
        if !board.is_made {
            return Err(self.fault("a recording host tag on a non-made artboard"));
        }
        let host_tag = match board.recording.as_ref().and_then(|rec| rec.host_tags.get(tag_index).copied()) {
            Some(host_tag) => host_tag,
            None => return Err(self.fault("a recording host tag missing from its board")),
        };
        let Some(tag_obj) = viewed.recording_tag_objects.get(tag_index).copied().flatten() else {
            return Err(self.fault("a recording host tag with no plan object"));
        };
        let node_name = match &host_tag.id {
            Some(id) => id.text.clone(),
            None => format!("{}#{tag_index}", host_tag.tag.text),
        };
        self.meter.charge(node_name.len());
        let (made_at, made_parent) = match board.made_above {
            Some(above) => {
                let position = board
                    .made
                    .get(above)
                    .and_then(|one| Some((one, parent.checked_sub(one.base)?)))
                    .and_then(|(one, at)| Some((one, usize::try_from(at).ok()?)));
                match position {
                    Some((one, at)) if at < one.description.styles => {
                        (MadeAt::Under { made: above, position: u32::try_from(at).unwrap_or(u32::MAX) }, Some(above))
                    }
                    _ => return Err(self.fault("a recording host tag under no object of the element above it")),
                }
            }
            None => return Err(self.fault("a recording host tag with no enclosing element")),
        };
        let base = match board.made.last() {
            None => MADE_BASE,
            Some(last) => last.base.saturating_add(u32::try_from(last.description.objects.len()).unwrap_or(u32::MAX)),
        };
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let name_key = keys.get("ComponentBase::namePropertyKey");
        let mut writing = element::Writing::at(self.m(), base);
        let node = writing.push(
            keys.get("LayoutComponentBase"),
            vec![property(parent_id, V::Uint(parent)), property(name_key, V::String(node_name.clone()))],
        );
        writing.boxed(node);

        let mut css = vec![
            property(parent_id, V::Uint(node)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_BLOCK)),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
        ];
        if host_tag.boxed {
            let has_pin = self.m().each(&host_tag.placement).any(|attr| words::PINS.contains(&attr.name.text.as_str()));
            if floats || has_pin {
                css.push(property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(look::POSITION_ABSOLUTE)));
            }
            let layout = writing.push(keys.get("LayoutCssStyleBase"), css);
            let drawn = Drawn::host_box(node, layout);
            let program = self.program;
            for attribute in self.m().each(&host_tag.placement) {
                let Some(property) = look::property(&attribute.name.text) else { continue };
                match look::placement(self.m(), &program.tokens, attribute) {
                    Writer::Records(value) => {
                        self.aimed(&mut writing, keys, viewed, drawn, property, attribute.span, &value)?;
                    }
                    Writer::Machine(_) => {
                        return Err(self.fault("a recording host tag placement that depends on the runtime environment"));
                    }
                    Writer::Unmeant => {}
                }
            }
        } else {
            css.push(property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(look::POSITION_ABSOLUTE)));
            css.push(property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(SIZE_POINTS)));
            css.push(property(keys.get("LayoutCssStyleBase::widthPropertyKey"), V::Double(0.0)));
            css.push(property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(SIZE_POINTS)));
            css.push(property(keys.get("LayoutCssStyleBase::heightPropertyKey"), V::Double(0.0)));
            writing.push(keys.get("LayoutCssStyleBase"), css);
        }

        let (description, written) = match writing.close(keys, None, Vec::new()) {
            Ok(closed) => closed,
            Err(detail) => return Err(self.fault(detail)),
        };
        board.written = board.written.saturating_add(written);
        board.made.push(Made {
            component: viewed.component,
            decl: None,
            at: made_at,
            parent,
            made_parent,
            object: Some(tag_obj),
            run_objects: Vec::new(),
            text_object: None,
            content_object: None,
            part_objects: Vec::new(),
            base,
            description,
            bound: Vec::new(),
            exit_motion: None,
            exit_joined: Vec::new(),
            root_transitions: Vec::new(),
            site_transitions: BTreeMap::new(),
        });

        if let Some(rec_board) = board.recording.as_mut()
            && let Some(slot) = rec_board.nodes.get_mut(tag_index)
        {
            *slot = Some(RecordingTagNode { name: node_name, object: tag_obj });
        }
        Ok(())
    }

    /// One `for`: the engine's keyed list at its place under `parent`,
    /// named by its row's `id` (else the row component's name), whose
    /// `rowArtboardId` is the row component's artboard, written before it.
    /// The list starts empty, and the host's driver mounts, removes and
    /// moves each row by its key. Nothing else: each row is laid out as
    /// its component's own artboard, in the list's place among its
    /// siblings; there is no record of a row of its own. A row's root is
    /// not fitted: no host holds its size, so it keeps the size its
    /// component writes. The sides hidden inside a row are written inside
    /// it as it is mounted, as inside a use's occurrence as it starts. No
    /// `for` is in a `stack` (`for.in_stack`), so its list never floats.
    #[allow(clippy::too_many_arguments)]
    fn drawn_for(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        drawings: &BTreeMap<ComponentId, Drawing<'p>>,
        placed_components: &BTreeMap<ComponentId, PlacedComponentInfo<'p>>,
        rows: &'p ForDecl,
        parent: u32,
        above: Option<&'p ElementDecl>,
    ) -> Gen {
        self.deeper()?;
        let place = board.rowed;
        board.rowed = board.rowed.saturating_add(1);
        let Some(one) = viewed.fors.get(place) else {
            return Err(self.fault("a `for` of the view with no rows written"));
        };
        if one.placed {
            let use_index = u32::try_from(viewed.uses.len().saturating_add(board.drawn.fors.len())).unwrap_or(u32::MAX);
            board.drawn.fors.push(PLACED_USE_BASE.saturating_add(use_index));
            self.placed_site(board, keys, viewed, placed_components, &rows.row, one.region, 0, one.component, one.object, above, false)?;
            self.shallower();
            return Ok(());
        }
        self.meter.charge(super::code::find(drawings.len(), 1));
        let Some(drawing) = drawings.get(&one.component).copied() else {
            return Err(self.fault("a `for` of a component whose artboard is not written first"));
        };
        let used = &rows.row;
        let name = used.id.as_ref().map_or(used.name.text.as_str(), |id| id.text.as_str());
        self.meter.charge(name.len());
        let list = board.push(
            keys.get("ArtboardComponentListBase"),
            vec![
                property(keys.get("ComponentBase::parentIdPropertyKey"), V::Uint(parent)),
                property(keys.get("ComponentBase::namePropertyKey"), V::String(name.to_owned())),
                property(keys.get("ArtboardComponentListBase::rowArtboardIdPropertyKey"), V::Uint(drawing.artboard)),
            ],
        );
        board.hosts.push(HostAddress { region: one.region, arm: 0, host: list, component: one.component, rows: true });
        board.drawn.fors.push(list);
        board.drawn_inside(list);
        board.objects.push(ObjectAddress { object: one.list, local_id: list });
        self.hidden_host(board, keys, viewed, used, Some(one.list), list)?;
        self.shallower();
        Ok(())
    }

    /// One use: its host, a nested artboard of its component's artboard
    /// named by its `id` (else the component's name), the host's item
    /// record holding where it is placed, written out or the machine's to
    /// write through the use's object, and the record that runs the
    /// component's machine when it has one. A side of an `if` is hidden
    /// inside its occurrence, which the host's driver starts hidden, so
    /// nothing here is.
    ///
    /// The host owns the use's outer box, and its component's root
    /// element owns none of it ([`Fit`]): each key of where the use is
    /// placed (its size, limits, margins, flex, `align-self`,
    /// `aspect-ratio` and pins) is the use's own where it gives it, and
    /// else the root's, written out in the item record or lent to it as
    /// the root's machine writes it ([`Lent`]). A view that is not one
    /// element lends nothing, and is a block of its content inside the
    /// host. A use that floats in a `stack` is placed absolutely, at the
    /// edges its pins name.
    #[allow(clippy::too_many_arguments)]
    fn drawn_use(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        drawings: &BTreeMap<ComponentId, Drawing<'p>>,
        placed_components: &BTreeMap<ComponentId, PlacedComponentInfo<'p>>,
        used: &'p UseDecl,
        parent: u32,
        above: Option<&'p ElementDecl>,
        floats: bool,
    ) -> Gen {
        self.deeper()?;
        let place = board.used;
        board.used = board.used.saturating_add(1);
        let Some(one) = viewed.uses.get(place) else {
            return Err(self.fault("a use of the view with no rows written"));
        };
        if one.placed {
            self.placed_use(board, keys, viewed, placed_components, used, one, above, floats)?;
            self.shallower();
            return Ok(());
        }
        self.meter.charge(super::code::find(drawings.len(), 1));
        let Some(drawing) = drawings.get(&one.component).copied() else {
            return Err(self.fault("a use of a component whose artboard is not written first"));
        };
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let name = used.id.as_ref().map_or(used.name.text.as_str(), |id| id.text.as_str());
        self.meter.charge(name.len());
        let host = board.push(
            keys.get("NestedArtboardLayoutBase"),
            vec![
                property(parent_id, V::Uint(parent)),
                property(keys.get("ComponentBase::namePropertyKey"), V::String(name.to_owned())),
                property(keys.get("NestedArtboardBase::artboardIdPropertyKey"), V::Uint(drawing.artboard)),
            ],
        );
        board.hosts.push(HostAddress { region: one.region, arm: one.arm, host, component: one.component, rows: false });
        board.drawn.uses.push(host);
        board.drawn_inside(host);
        if let Some(object) = one.object {
            board.objects.push(ObjectAddress { object, local_id: host });
        }
        let mut item = vec![property(parent_id, V::Uint(host))];
        if floats {
            item.push(property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(look::POSITION_ABSOLUTE)));
        }
        let item = board.push(keys.get("LayoutCssStyleBase"), item);
        if let Some(id) = &used.id {
            board.ided.insert(id.text.as_str());
        }
        if let Some(key) = used.shared_element.as_ref().and_then(moves::static_shared_key) {
            board.ided.insert(key);
        }
        if drawing.machine {
            let machine = board.push(
                keys.get("NestedStateMachineBase"),
                vec![property(parent_id, V::Uint(host)), property(keys.get("NestedAnimationBase::animationIdPropertyKey"), V::Uint(0))],
            );
            // A record for each input of its machine the plan writes, which
            // sets that input in this occurrence.
            let (first, count) = drawing.inputs;
            let (number, input_id, value) = (keys.get("NestedNumberBase"), keys.get("NestedInputBase::inputIdPropertyKey"), keys.get("NestedNumberBase::nestedValuePropertyKey"));
            for index in self.m().each(first..first.saturating_add(count)) {
                let record = board.push(number, vec![property(parent_id, V::Uint(machine)), property(input_id, V::Uint(index))]);
                board.nested.push(NestedInput { host, index, target: Target { local_id: record, property: value, kind: ValueKind::Number } });
            }
        }
        self.hidden_host(board, keys, viewed, used, one.object, host)?;
        let drawn = Drawn { at: host, layout: item, content_layout: None, background: None, shadow: None, box_filter: None, border: DrawnBorder::None, text: None, paragraph: None, run: false, field: false, hint: None, hint_colored: false, marks: None, paints: None };
        let program = self.program;
        board.host_display.insert(host, if drawing.root.is_some() { DISPLAY_FLEX } else { DISPLAY_BLOCK });
        // Where its root element is placed is the host's ([`Fit`]): each
        // key the use gives is its own ([`placed_by`]), and each other key
        // the root gives is the root's, written out in the item record, or
        // lent to it as the root's machine writes it ([`Lent`]).
        // What the use's `transition` eases where it is placed: its own
        // keys, and its root's keys lent to the host's item record, which
        // the root's own `transition` eases where the use gives none.
        let use_transitions = transitions_of(self.m(), &used.attributes);
        if let Some((root, from)) = drawing.root {
            let given = placed_by(self.m(), keys, &used.attributes);
            let lent_transitions = use_transitions.or_else(|| transitions_of(self.m(), &root.attributes));
            for attribute in self.m().each(&root.attributes) {
                let name = attribute.name.text.as_str();
                // unmetered: a fixed list of words
                let Some(property) = look::property(name).filter(|_| look::placed_by_use(name)) else { continue };
                match look::root_placement(self.m(), &program.tokens, root, attribute) {
                    Writer::Records(value) => {
                        self.aimed(board, keys, viewed, drawn, property, attribute.span, &value)?;
                    }
                    Writer::Machine(worked) => {
                        let eases = match worked {
                            look::Worked::Look { value, disabled } => values_ease(self.m(), property, value, disabled),
                            _ => true,
                        };
                        for aim in self.m().each(property.aims) {
                            let key = keys.get(aim.key);
                            self.meter.charge(given.len());
                            let to = (!given.contains(&key)).then_some(item);
                            board.lent.push(Lent { host, from, property: key, to });
                            if eases && let Some(item) = to {
                                board.eases(lent_transitions, name, Eases::Target(Target { local_id: item, property: key, kind: aim.kind }));
                            }
                        }
                    }
                    Writer::Unmeant => {}
                }
            }
            // A root `spacer` that gives no grow of its own, and is given
            // none by the use, grows the host as it would grow in place.
            if root.tag.text == words::SPACER && super::view::starts_growing(self.m(), &root.attributes, &used.attributes, above) {
                self.grown(board, keys, viewed, drawn, used.span)?;
            }
            // A root `symbol` is placed as it is in place, the host's: each
            // side neither it nor the use writes `max-content`, its least
            // size, and no shrink unless one of them gives one. What the
            // use gives is written over it below.
            // A root `svg` is placed as a root `symbol` is when statically sized,
            // or preserves its `viewBox` aspect ratio when responsive.
            let drawing = root
                .symbol
                .as_ref()
                .map(|symbol| (symbol.least, symbol.written))
                .or_else(|| root.svg.as_ref().filter(|svg| !svg.responsive).map(|svg| (svg.least, svg.written)));
            if let Some((least, written)) = drawing {
                let meter = self.m();
                let gives = |name: &str| meter.each(root.attributes.iter().chain(&used.attributes)).any(|attribute| attribute.name.text == name);
                let written = (written.0 || gives("width"), written.1 || gives("height"));
                Self::symbol_placed(board, keys, item, least, written, gives("flex-shrink") || gives("flex"));
            } else if let Some(svg) = root.svg.as_ref().filter(|svg| svg.responsive) {
                let meter = self.m();
                let gives = |name: &str| meter.each(root.attributes.iter().chain(&used.attributes)).any(|attribute| attribute.name.text == name);
                if !svg.has_aspect_ratio && !gives("aspect-ratio") && svg.view_box.2 > 0.0 && svg.view_box.3 > 0.0 {
                    board.put(item, keys.get("LayoutCssStyleBase::aspectRatioPropertyKey"), V::Double(stored(svg.view_box.2 / svg.view_box.3)));
                }
            }
        }
        // Where it is placed, each in the item record: written out, or the
        // machine's, starting at its initial value; over its root's.
        for attribute in self.m().each(&used.attributes) {
            let Some(property) = look::property(&attribute.name.text) else { continue };
            let (value, machine, eases) = match look::placement(self.m(), &program.tokens, attribute) {
                Writer::Records(value) => (value, false, false),
                Writer::Machine(worked) => {
                    let eases = match worked {
                        look::Worked::Look { value, disabled } => values_ease(self.m(), property, value, disabled),
                        _ => true,
                    };
                    (property.start(""), true, eases)
                }
                Writer::Unmeant => continue,
            };
            let targets = self.aimed(board, keys, viewed, drawn, property, attribute.span, &value)?;
            if let (true, Some(object)) = (machine, one.object) {
                let key = self.known(&attribute.name.text)?;
                if self.m().each(&targets).any(|(_, styled)| *styled) {
                    return Err(self.fault("a use's placement in a layout style it does not have"));
                }
                let targets: Vec<Target> = self.m().each(targets).map(|(target, _)| target).collect();
                if eases {
                    board.eases(use_transitions, &attribute.name.text, Eases::Rows { address: board.properties.len(), from: 0, to: targets.len() });
                }
                board.properties.push(PropertyAddress { object, key, targets });
            }
        }
        // Its flight key, when it flies, last in its item record.
        if let Some(key) = used.shared_element.as_ref().and_then(moves::static_shared_key).and_then(|s| board.flight_key(s)) {
            board.set(item, keys.get("LayoutCssStyleBase::flightKeyPropertyKey"), V::Uint(key));
        }
        self.shallower();
        Ok(())
    }

    /// A placed component use (`Arm::Placed`): writes no host or scene-file
    /// record and instead collects `site_constants` and `site_targets` for its
    /// placed component's top-level root elements (stack floating, `id=`,
    /// `spacer` root grow, placement attributes, and screen-reader hiding).
    #[allow(clippy::too_many_arguments)]
    fn placed_use(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        placed_components: &BTreeMap<ComponentId, PlacedComponentInfo<'p>>,
        used: &'p UseDecl,
        one: &UseViewed,
        above: Option<&'p ElementDecl>,
        floats: bool,
    ) -> Gen {
        let use_index = u32::try_from(board.drawn.uses.len()).unwrap_or(u32::MAX);
        board.drawn.uses.push(PLACED_USE_BASE.saturating_add(use_index));
        self.placed_site(board, keys, viewed, placed_components, used, one.region, one.arm, one.component, one.object, above, floats)
    }

    #[allow(clippy::too_many_arguments)]
    fn placed_site(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        placed_components: &BTreeMap<ComponentId, PlacedComponentInfo<'p>>,
        used: &'p UseDecl,
        region: RegionId,
        arm_pos: u32,
        component: ComponentId,
        object: Option<ObjectId>,
        above: Option<&'p ElementDecl>,
        floats: bool,
    ) -> Gen {
        self.meter.charge(super::code::find(placed_components.len(), 1));
        let Some(info) = placed_components.get(&component) else {
            return Err(self.fault("a placed use of a component not written before it"));
        };
        let Some(arm) = self.b.arm_of(region, arm_pos) else {
            return Err(self.fault("a placed use whose arm has no row"));
        };
        let mut const_map: BTreeMap<(u32, u32, u16), primer_plan::EngineValue> = BTreeMap::new();
        let mut target_keys: BTreeSet<(u32, u32, u16)> = BTreeSet::new();
        let mut site_targets: Vec<(ObjectId, &'p str, primer_plan::SiteTarget)> = Vec::new();
        let child_inherited = self.inherited_props.get(used.component.0).copied().unwrap_or_default();
        let resolved_wrapper = if info.roots.is_empty() {
            self.single_use_wrapper_chain(used.component)
        } else {
            None
        };
        let is_wrapper = resolved_wrapper.is_some();
        let target_info = match &resolved_wrapper {
            Some((_, leaf_id, _, _)) => {
                self.meter.charge(super::code::find(placed_components.len(), 1));
                placed_components.get(leaf_id).unwrap_or(info)
            }
            None => info,
        };
        let inner_uses: &[&'p UseDecl] = resolved_wrapper.as_ref().map_or(&[], |(_, _, inner, _)| inner.as_slice());
        let stack = above.is_some_and(|above| above.tag.text == "stack");
        if stack && child_inherited.stack.is_none() {
            let pos_key = keys.get("LayoutCssStyleBase::positionPropertyKey");
            for (root_idx, root_info) in self.m().each(info.roots.iter().enumerate()) {
                if placed_root_floats(stack, floats, root_info.first_top_node) {
                    let root = u32::try_from(root_idx).unwrap_or(u32::MAX);
                    const_map.insert((root, root_info.layout_pos, pos_key), primer_plan::EngineValue::Unsigned(look::POSITION_ABSOLUTE));
                }
            }
        }
        if let Some(id) = &used.id {
            board.ided.insert(id.text.as_str());
            if target_info.roots.len() != 1 {
                return Err(self.fault("a placed use with `id=` whose component does not have one root element"));
            }
            self.meter.charge(id.text.len());
            let name_key = keys.get("ComponentBase::namePropertyKey");
            const_map.insert((0, 0, name_key), primer_plan::EngineValue::Text(self.b.string(&id.text)));
        }
        if let Some(shown) = &used.shared_element {
            let Some(root_info) = target_info.roots.first().filter(|_| target_info.roots.len() == 1) else {
                return Err(self.fault("a placed use with `shared-element=` whose component does not have one root element"));
            };
            let flight_key = keys.get("LayoutCssStyleBase::flightKeyPropertyKey");
            if let Some(static_key) = moves::static_shared_key(shown) {
                board.ided.insert(static_key);
                if board.inherited_suppress_flight && board.flight_key(static_key).is_some() {
                    let Some(object) = object else {
                        return Err(self.fault("a placed use with suppressed flight key has no object"));
                    };
                    target_keys.insert((0, root_info.layout_pos, flight_key));
                    site_targets.push((
                        object,
                        super::INHERITED_FLIGHT_KEY,
                        primer_plan::SiteTarget { arm, root: 0, position: root_info.layout_pos, property: flight_key, kind: ValueKind::Unsigned },
                    ));
                } else {
                    const_map.insert((0, root_info.layout_pos, flight_key), primer_plan::EngineValue::Unsigned(primer_plan::property::flight_key_hash(static_key)));
                }
                if let Some(owner_checked) = board.checked {
                    self.meter.charge(static_key.len());
                    let key_str = self.b.string(static_key);
                    let meta = moves::use_shared_meta(self.m(), self.program, owner_checked, used, true);
                    board.pending_shared_elements.push(PendingSharedElement {
                        component: viewed.component,
                        target: PendingSharedTarget::Use(arm),
                        key: PendingSharedKey::Static(key_str),
                        meta,
                    });
                }
            } else if moves::is_dynamic_shared_key(shown) {
                let Some(object) = object else {
                    return Err(self.fault("a placed use with dynamic `shared-element=` has no object"));
                };
                target_keys.insert((0, root_info.layout_pos, flight_key));
                site_targets.push((
                    object,
                    words::SHARED_ELEMENT,
                    primer_plan::SiteTarget { arm, root: 0, position: root_info.layout_pos, property: flight_key, kind: ValueKind::FlightKey },
                ));
                if let Some(owner_checked) = board.checked {
                    let meta = moves::use_shared_meta(self.m(), self.program, owner_checked, used, true);
                    board.pending_shared_elements.push(PendingSharedElement {
                        component: viewed.component,
                        target: PendingSharedTarget::Use(arm),
                        key: PendingSharedKey::Bound(object),
                        meta,
                    });
                }
            }
        }
        let use_gives_grow = self.m().each(&used.attributes).any(|attribute| matches!(attribute.name.text.as_str(), "flex" | "flex-grow"))
            || self.m().each(inner_uses).any(|u| self.m().each(&u.attributes).any(|a| matches!(a.name.text.as_str(), "flex" | "flex-grow")));
        if !use_gives_grow && (target_info.roots.len() == 1 || used.attributes.is_empty()) {
            let grow_key = keys.get("LayoutCssStyleBase::flexGrowPropertyKey");
            for (root_idx, root_info) in self.m().each(target_info.roots.iter().enumerate()) {
                if !root_info.is_arm && root_info.decl.tag.text == words::SPACER {
                    let baseline_grows = super::view::starts_growing_with(self.m(), &root_info.decl.attributes, inner_uses, &[], None);
                    let site_grows = super::view::starts_growing_with(self.m(), &root_info.decl.attributes, inner_uses, &used.attributes, above);
                    if baseline_grows != site_grows {
                        let root = u32::try_from(root_idx).unwrap_or(u32::MAX);
                        let value = if site_grows { stored(look::SPACER_GROW) } else { 0.0 };
                        const_map.insert((root, root_info.layout_pos, grow_key), primer_plan::EngineValue::Number(value));
                    }
                }
            }
        }
        let program = self.program;
        let mut given_root_props: BTreeSet<(u32, u16)> = BTreeSet::new();
        for attribute in self.m().each(&used.attributes) {
            let Some(property) = look::property(&attribute.name.text) else { continue };
            let Some(root_info) = target_info.roots.first().filter(|_| target_info.roots.len() == 1) else {
                return Err(self.fault("a placed use with placement whose component does not have one root element"));
            };
            match look::placement(self.m(), &program.tokens, attribute) {
                Writer::Records(value) => {
                    for aim in self.m().each(property.aims) {
                        let prop_key = keys.get(aim.key);
                        let position = match aim.record {
                            Record::Layout => root_info.layout_pos,
                            Record::Element => 0,
                            _ => return Err(self.fault("a placed use's placement targets a record a root does not hold")),
                        };
                        self.meter.charge(super::code::find(given_root_props.len(), 1));
                        given_root_props.insert((position, prop_key));
                        let v = self.held(viewed, attribute.span, property.name, aim.kind, &value)?;
                        let ev = self.engine_value(prop_key, &element::Held::Value(v));
                        if target_keys.remove(&(0, position, prop_key)) {
                            self.meter.charge(site_targets.len());
                            site_targets.retain(|(_, _, st)| !(st.root == 0 && st.position == position && st.property == prop_key));
                        }
                        const_map.insert((0, position, prop_key), ev);
                    }
                }
                Writer::Machine(_) => {
                    let Some(object) = object else {
                        return Err(self.fault("a placed use whose placement is worked out with no object"));
                    };
                    for aim in self.m().each(property.aims) {
                        let prop_key = keys.get(aim.key);
                        let position = match aim.record {
                            Record::Layout => root_info.layout_pos,
                            Record::Element => 0,
                            _ => return Err(self.fault("a placed use's placement targets a record a root does not hold")),
                        };
                        self.meter.charge(super::code::find(given_root_props.len(), 1));
                        given_root_props.insert((position, prop_key));
                        const_map.remove(&(0, position, prop_key));
                        if !target_keys.insert((0, position, prop_key)) {
                            self.meter.charge(site_targets.len());
                            site_targets.retain(|(_, _, st)| !(st.root == 0 && st.position == position && st.property == prop_key));
                        }
                        site_targets.push((
                            object,
                            attribute.name.text.as_str(),
                            primer_plan::SiteTarget { arm, root: 0, position, property: prop_key, kind: aim.kind },
                        ));
                    }
                }
                Writer::Unmeant => {}
            }
        }
        if target_info.roots.len() == 1
            && let Some(root_info) = target_info.roots.first()
            && !root_info.is_arm
        {
            let use_transitions = transitions_of(self.m(), &used.attributes);
            let pt_prop_key = keys.get("PropertyTransitionBase::propertyKeyPropertyKey");
            for rt in self.m().each(&target_info.root_transitions) {
                self.meter.charge(super::code::find(given_root_props.len(), 1));
                if given_root_props.contains(&(rt.target_pos, rt.prop_key)) || (use_transitions.is_some() && rt.placed_by_use) {
                    const_map.insert((0, rt.pt_pos, pt_prop_key), primer_plan::EngineValue::Unsigned(0));
                }
            }
            if is_wrapper {
                for (st_key, &pt_pos) in self.m().each(&target_info.site_transitions) {
                    let target_pos = if st_key.on_layout { root_info.layout_pos } else { 0 };
                    self.meter.charge(super::code::find(given_root_props.len(), 1));
                    if use_transitions.is_some() || given_root_props.contains(&(target_pos, st_key.property)) {
                        const_map.insert((0, pt_pos, pt_prop_key), primer_plan::EngineValue::Unsigned(0));
                    }
                }
            }
            if let Some(use_transitions) = use_transitions {
                let entries = self.site_transition_entries(keys, used, inner_uses, root_info.decl, use_transitions);
                for (key, _, _) in self.m().each(entries) {
                    self.meter.charge(super::code::find(target_info.site_transitions.len(), 1));
                    let Some(&pt_pos) = target_info.site_transitions.get(&key) else {
                        return Err(self.fault("a placed use's transition missing from its component root"));
                    };
                    const_map.insert((0, pt_pos, pt_prop_key), primer_plan::EngineValue::Unsigned(u32::from(key.property)));
                }
            }
        }
        if child_inherited.hidden.is_none() {
            let Some(hidden) = viewed.heard.hiding_of(self.m(), used) else {
                return Err(self.fault("a use of the view with no reading worked out"));
            };
            let fixed = hidden.fixed();
            if fixed != Some(false) {
                let state_key = keys.get("SemanticDataBase::stateFlagsPropertyKey");
                let hidden_key = keys.get("SemanticDataBase::isHiddenPropertyKey");
                for (root_idx, root_info) in self.m().each(info.roots.iter().enumerate()) {
                    let root = u32::try_from(root_idx).unwrap_or(u32::MAX);
                    let Some(sem_pos) = root_info.semantic_pos else {
                        return Err(self.fault("a hidden placed use whose component's root has no semantic record"));
                    };
                    if fixed == Some(true) {
                        const_map.insert(
                            (root, sem_pos, state_key),
                            primer_plan::EngineValue::Unsigned(root_info.semantic_state_flags | semantics::HIDDEN),
                        );
                    } else {
                        let Some(object) = object else {
                            return Err(self.fault("a use whose reading is worked out with no object"));
                        };
                        target_keys.insert((root, sem_pos, hidden_key));
                        site_targets.push((
                            object,
                            semantics::HIDDEN_KEY,
                            primer_plan::SiteTarget { arm, root, position: sem_pos, property: hidden_key, kind: ValueKind::Bool },
                        ));
                    }
                }
            }
        }
        const_map.retain(|key, _| !target_keys.contains(key));
        if !const_map.is_empty() || !site_targets.is_empty() {
            let constants = self.m().each(const_map).map(|((root, position, property), value)| (root, position, property, value)).collect();
            board.pending_sites.push(PendingSite { component: viewed.component, arm, constants, targets: site_targets });
        }
        Ok(())
    }

    /// The record under the host `host` of `used` that hides from a screen
    /// reader everything its component draws, while what would hide its
    /// records written in place does ([`semantics::Heard::hiding_of`]): the
    /// engine reads an instance's records beneath a record under its host,
    /// and leaves out everything under a record that is hidden. Hidden in
    /// the record when that is fixed, the machine's to write through the
    /// use's `object` when it is not, and none when nothing hides it.
    fn hidden_host(&mut self, board: &mut Board<'p>, keys: &Keys, viewed: &Viewed<'p>, used: &'p UseDecl, object: Option<ObjectId>, host: u32) -> Gen {
        let Some(hidden) = viewed.heard.hiding_of(self.m(), used) else {
            return Err(self.fault("a use of the view with no reading worked out"));
        };
        let fixed = hidden.fixed();
        if fixed == Some(false) {
            return Ok(());
        }
        let mut properties = vec![property(keys.get("ComponentBase::parentIdPropertyKey"), V::Uint(host))];
        if fixed == Some(true) {
            properties.push(property(keys.get("SemanticDataBase::stateFlagsPropertyKey"), V::Uint(semantics::HIDDEN)));
        }
        let record = board.push(keys.get("SemanticDataBase"), properties);
        if fixed.is_none() {
            let Some(object) = object else {
                return Err(self.fault("a use whose reading is worked out with no object"));
            };
            let key = self.known(semantics::HIDDEN_KEY)?;
            let target = Target { local_id: record, property: keys.get("SemanticDataBase::isHiddenPropertyKey"), kind: ValueKind::Bool };
            board.properties.push(PropertyAddress { object, key, targets: vec![target] });
        }
        Ok(())
    }

    /// The plan's string `name`, which a bound key is.
    fn known(&mut self, name: &str) -> Result<StrId, super::Stop> {
        let key = {
            let strings = self.strings.borrow();
            self.meter.charge(super::code::find(strings.known.len(), name.len()));
            strings.known.get(name).copied()
        };
        key.ok_or_else(|| self.fault("a bound key the plan does not name"))
    }

    /// The content box of a `scroll` whose viewport is `viewport`, the box
    /// its elements are drawn in: a `flow-root` under the viewport, as wide
    /// and as tall as the viewport's content box, so a percentage under it
    /// resolves against the viewport, with the engine's scroll constraint
    /// on it, which moves it along `direction` (a `scroll`'s
    /// [`look::SCROLL_VERTICAL`], an `input`'s [`look::SCROLL_HORIZONTAL`])
    /// under a drag, past a press of [`look::SCROLL_THRESHOLD`]. Scene-file
    /// scrolls reference the file's scroll physics ([`look::SCROLL_PHYSICS`]);
    /// command-made scrolls create their own `ElasticScrollPhysicsBase` under
    /// the content box at the engine's defaults and reference it by object id
    /// so they work on file-less empty surfaces too. It is the compiler's own:
    /// no element of the view, no object, no address.
    ///
    /// An `input`'s, `line`, is a flex column that centers its one line
    /// instead, as a browser's `<input>` centers its line in its content
    /// box: a line taller than the box reaches past it evenly at the top
    /// and the bottom, as flex centering does.
    fn scroll_content(board: &mut element::Writing<'p>, keys: &Keys, viewport: u32, direction: u32, line: bool, made: bool) -> (u32, u32) {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let content = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(viewport))]);
        board.boxed(content);
        let display = if line { DISPLAY_FLEX } else { DISPLAY_FLOW_ROOT };
        let mut css = vec![
            property(parent_id, V::Uint(content)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(display)),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
            property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(SIZE_PERCENT)),
            property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(look::SCROLL_CONTENT_SIZE)),
            property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(SIZE_PERCENT)),
            property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(look::SCROLL_CONTENT_SIZE)),
        ];
        if line {
            if let Some(column) = Keywords::Direction.value("column") {
                css.push(property(keys.get("LayoutCssStyleBase::flexDirectionPropertyKey"), V::Uint(column)));
            }
            if let Some(center) = Keywords::Justify.value("center") {
                css.push(property(keys.get("LayoutCssStyleBase::justifyContentPropertyKey"), V::Uint(center)));
            }
        }
        board.push(keys.get("LayoutCssStyleBase"), css);
        let physics_key = keys.get("ScrollConstraintBase::physicsIdPropertyKey");
        let physics = if made {
            board.push(keys.get("ElasticScrollPhysicsBase"), vec![property(parent_id, V::Uint(content))])
        } else {
            look::SCROLL_PHYSICS
        };
        let constraint = board.push(
            keys.get("ScrollConstraintBase"),
            vec![
                property(parent_id, V::Uint(content)),
                property(keys.get("DraggableConstraintBase::directionValuePropertyKey"), V::Uint(direction)),
                property(keys.get("ScrollConstraintBase::thresholdPropertyKey"), V::Double(look::SCROLL_THRESHOLD)),
                property(physics_key, V::Uint(physics)),
            ],
        );
        if made {
            board.refers(constraint, physics_key);
        }
        (content, constraint)
    }

    /// Inner scroll-content box for a non-`scroll` container (`box`, `column`,
    /// `row`, `stack`, etc.) with `overflow-x`/`overflow-y` `"scroll"` or
    /// `"auto"`: preserves the container's own `display` and `flex-direction`
    /// (rather than `DISPLAY_FLOW_ROOT`, which distinguishes explicit `<scroll>`
    /// tags) while registering a native `ScrollConstraint` so wheel/drag
    /// scrolling works on native clients.
    fn overflow_scroll_content(
        board: &mut element::Writing<'p>,
        keys: &Keys,
        viewport: u32,
        direction: u32,
        display: u32,
        flex_direction: Option<&'static str>,
        made: bool,
    ) -> (u32, u32, u32) {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let content = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(viewport))]);
        board.boxed(content);
        let mut css = vec![
            property(parent_id, V::Uint(content)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(display)),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
            property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(SIZE_PERCENT)),
            property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(look::SCROLL_CONTENT_SIZE)),
            property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(SIZE_PERCENT)),
            property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(look::SCROLL_CONTENT_SIZE)),
        ];
        if let Some(dir) = flex_direction.and_then(|word| Keywords::Direction.value(word)) {
            css.push(property(keys.get("LayoutCssStyleBase::flexDirectionPropertyKey"), V::Uint(dir)));
        }
        let content_layout = board.push(keys.get("LayoutCssStyleBase"), css);
        let physics_key = keys.get("ScrollConstraintBase::physicsIdPropertyKey");
        let physics = if made {
            board.push(keys.get("ElasticScrollPhysicsBase"), vec![property(parent_id, V::Uint(content))])
        } else {
            look::SCROLL_PHYSICS
        };
        let constraint = board.push(
            keys.get("ScrollConstraintBase"),
            vec![
                property(parent_id, V::Uint(content)),
                property(keys.get("DraggableConstraintBase::directionValuePropertyKey"), V::Uint(direction)),
                property(keys.get("ScrollConstraintBase::thresholdPropertyKey"), V::Double(look::SCROLL_THRESHOLD)),
                property(physics_key, V::Uint(physics)),
                property(keys.get("App::cssOverflowScroller"), V::Bool(true)),
            ],
        );
        if made {
            board.refers(constraint, physics_key);
        }
        (content, content_layout, constraint)
    }

    /// A box of the compiler's own under `content`, for text that shares
    /// its box with other boxes, or that the engine looks for two boxes
    /// under a scroll constraint: a `scroll`'s own text, first in its
    /// content box, or an `input`'s field, in its content box. A block,
    /// as a `text` element's box is, with its layout record: the engine
    /// measures text only in a box that holds no other box. A `field`'s
    /// box is as wide as its line and a caret after it, so the `input`
    /// scrolls far enough to show the caret at the line's end, as a
    /// browser's field leaves room for it. No element of the view, no
    /// object, no address.
    fn words_box(board: &mut element::Writing<'p>, keys: &Keys, content: u32, field: bool) -> u32 {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let words = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(content))]);
        board.boxed(words);
        let mut css = vec![
            property(parent_id, V::Uint(words)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_BLOCK)),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
        ];
        if field {
            css.push(property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(SIZE_MAX_CONTENT)));
            css.push(property(keys.get("LayoutCssStyleBase::paddingRightPropertyKey"), V::Double(CARET_WIDTH)));
        }
        board.push(keys.get("LayoutCssStyleBase"), css);
        words
    }

    /// Each record of each element `board` draws written whole, once the
    /// file's assets are listed, each named by its position among them
    /// (`named`, each asset by its name): the record its description
    /// gives. A record written over since it was placed, or an asset no
    /// asset of the file is, is the compiler's fault, given as what it is.
    fn whole(&self, board: &mut Board<'p>, parent: u16, named: &[element::Asset], drawings: &BTreeMap<ComponentId, Drawing<'p>>) -> Result<(), &'static str> {
        let Board { placed, records, .. } = board;
        let missing = core::cell::Cell::new(false);
        let asset = |asset: &element::Asset| {
            let found = match asset {
                element::Asset::Component(component) => {
                    self.meter.charge(super::code::find(drawings.len(), 1));
                    drawings.get(component).map(|drawing| drawing.artboard)
                }
                _ => {
                    self.meter.charge(named.len());
                    named.iter().position(|listed| listed == asset).and_then(|at| u32::try_from(at).ok()) // unmetered: charged above
                }
            };
            missing.set(missing.get() || found.is_none());
            found
        };
        for one in self.m().each(placed.iter()) {
            // unmetered: each record charged as it was written
            for position in 0..one.description.styles {
                let whole = one.record(position, parent, &asset).ok_or("an element's record its description does not hold")?;
                let held = usize::try_from(one.local(position)).ok().and_then(|at| records.get_mut(at)).ok_or("an element's record the artboard does not hold")?;
                if held.type_key != whole.type_key || held.properties.len() != whole.properties.len() {
                    return Err("an element's record written over after it was placed");
                }
                *held = whole;
            }
        }
        if missing.get() {
            return Err("an element naming an asset the file does not list");
        }
        Ok(())
    }

    /// `description`, the element whose first record takes the next local
    /// id, written into `board` under `holder`: the records it draws where
    /// it is drawn, each object it names among its layout styles and each
    /// asset left to be written ([`element::PENDING`]) until they are.
    fn written_element(&mut self, board: &mut Board<'p>, keys: &Keys, holder: u32, description: element::Description<'p>) -> Result<usize, super::Stop> {
        let one = element::Placed { base: board.next(), holder, styles_at: element::PENDING, description };
        let parent = keys.get("ComponentBase::parentIdPropertyKey");
        // unmetered: each record charged as it was written
        for position in 0..one.description.styles {
            let Some(record) = one.record(position, parent, |_| None) else {
                return Err(self.fault("an element's record its description does not hold"));
            };
            board.records.push(record);
        }
        board.placed.push(one);
        Ok(board.placed.len().saturating_sub(1))
    }

    /// One element under the element `above`: its box, its layout record,
    /// its paint, its text and what a screen reader is told of it
    /// ([`semantics`]), returning what [`Self::drawn`] needs to draw its
    /// children and restore board state afterward. A side of an `if` starts
    /// hidden. A `scroll` holds its elements in its content box
    /// ([`Self::scroll_content`]).
    #[allow(clippy::too_many_arguments)]
    fn drawn_element(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        parent: u32,
        above: Option<&'p ElementDecl>,
        side: bool,
        floats: bool,
    ) -> Result<DrawnChildren<'p>, super::Stop> {
        self.deeper()?;
        let place = board.cursor;
        let object = viewed.objects.get(place).copied().flatten();
        let text_object = viewed.text_objects.get(place).copied().flatten();
        let content_object = viewed.content_objects.get(place).copied().flatten();
        board.cursor = board.cursor.saturating_add(1);
        let Some(inherits) = viewed.inks.of(place) else {
            return Err(self.fault("an element of the view with no color worked out"));
        };
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let name = element.id.as_ref().map_or(element.tag.text.as_str(), |id| id.text.as_str());
        self.meter.charge(name.len());
        let has_active = self.m().each(&element.attributes).any(|attribute| words::ACTIVE_KEYS.contains(&attribute.name.text.as_str()));
        let mut properties = vec![property(parent_id, V::Uint(parent)), property(keys.get("ComponentBase::namePropertyKey"), V::String(name.to_owned()))];
        if element.press.is_some() || has_active {
            properties.push(property(keys.get("DrawableBase::drawableFlagsPropertyKey"), V::Uint(look::OPAQUE)));
        }
        // Made by command, as the top of what an instance makes, as the root
        // of a created arm, or under an element made so (decided where the
        // plan's rows were written): its records count from past the
        // artboard's, and are not written in it. Check `view_made` before
        // `made_above` so a nested created arm inside a created arm attaches
        // to its own arm rather than to the enclosing element.
        self.meter.charge(1);
        let made_at = match (self.view_made.get(&(viewed.component, element.span)).copied(), board.made_above) {
            (Some(ViewMade::Instance { holder, seat }), _) => Some(MadeAt::Top { holder, seat }),
            (Some(ViewMade::Arm(arm)), _) => Some(MadeAt::Arm(arm)),
            (None, Some(above)) => {
                let position = board.made.get(above).and_then(|one| Some((one, parent.checked_sub(one.base)?))).and_then(|(one, at)| Some((one, usize::try_from(at).ok()?)));
                match position {
                    Some((one, at)) if at < one.description.styles => Some(MadeAt::Under { made: above, position: u32::try_from(at).unwrap_or(u32::MAX) }),
                    _ => return Err(self.fault("an element made with its instance under no object of the one above it")),
                }
            }
            (None, None) => None,
        };
        let base = match (made_at, board.made.last()) {
            (None, _) => board.next(),
            (Some(_), None) => MADE_BASE,
            (Some(_), Some(last)) => last.base.saturating_add(u32::try_from(last.description.objects.len()).unwrap_or(u32::MAX)),
        };
        // Its records, written into its description ([`element`]): each
        // takes the local id it has once the board writes them, the next.
        let mut writing = element::Writing::at(self.m(), base);
        let at = writing.push(keys.get("LayoutComponentBase"), properties);
        writing.boxed(at);
        // Every element takes its place in the editor's map, in view order;
        // a made element's is its local id in its description.
        board.drawn.elements.push(at);
        if let (None, Some(object)) = (made_at, object) {
            board.objects.push(ObjectAddress { object, local_id: at });
            board.drawn_inside(at);
        }

        // How the tag lays out, a constant of the compiler's.
        let tag = element.tag.text.as_str();
        let (mut display, direction) = look::layout(tag);
        if element.picture_choices.is_some() {
            // A multi-choice publish-time `image` holds one child
            // `LayoutComponent` per choice; flex layout transfers both explicit
            // `width` and explicit `height` cleanly to the active replaced child.
            display = DISPLAY_FLEX;
        }
        let mut css = vec![
            property(parent_id, V::Uint(at)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(if side && made_at.is_none() { DISPLAY_NONE } else { display })),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
        ];
        // A `press=` handler, an `:active` look, a `toggle`, `select`, or `option`:
        // `pressablePropertyKey = 1`. A `slider`: `pressablePropertyKey = 2`
        // (slider track mode).
        if element.slider.is_some() {
            css.push(property(keys.get("LayoutCssStyleBase::pressablePropertyKey"), V::Uint(2)));
        } else if element.press.is_some() || element.toggle.is_some() || element.select.is_some() || element.option.is_some() || has_active {
            css.push(property(keys.get("LayoutCssStyleBase::pressablePropertyKey"), V::Uint(1)));
        }
        if self.element_haptic_prepare(viewed.decl, element) {
            css.push(property(keys.get("LayoutCssStyleBase::hapticPreparePropertyKey"), V::Bool(true)));
        }
        if let Some(direction) = direction.and_then(|word| Keywords::Direction.value(word)) {
            css.push(property(keys.get("LayoutCssStyleBase::flexDirectionPropertyKey"), V::Uint(direction)));
        }
        // A child that floats in a `stack` is placed absolutely, in the
        // stack, which holds what floats in it as a relative box does.
        let position = if floats {
            Some(look::POSITION_ABSOLUTE)
        } else {
            (tag == "stack" || tag == words::INPUT || tag == words::TOGGLE || tag == words::SLIDER || tag == words::SELECT || tag == words::PROGRESS).then_some(look::POSITION_RELATIVE)
        };
        if let Some(position) = position {
            css.push(property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(position)));
        }
        if element.toggle.is_some() {
            let has_width = self.m().each(&element.attributes).any(|a| a.name.text == "width");
            let has_height = self.m().each(&element.attributes).any(|a| a.name.text == "height");
            if !has_width {
                css.push(property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(look::SIZE_POINTS)));
                css.push(property(keys.get("LayoutCssStyleBase::widthPropertyKey"), V::Double(51.0)));
            }
            if !has_height {
                css.push(property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_POINTS)));
                css.push(property(keys.get("LayoutCssStyleBase::heightPropertyKey"), V::Double(31.0)));
            }
            if let Some(center) = Keywords::Align.value("center") {
                css.push(property(keys.get("LayoutCssStyleBase::alignItemsPropertyKey"), V::Uint(center)));
            }
        }
        if element.slider.is_some() {
            let has_width = self.m().each(&element.attributes).any(|a| a.name.text == "width" || a.name.text == "min-width");
            let has_height = self.m().each(&element.attributes).any(|a| a.name.text == "height");
            if !has_width {
                css.push(property(keys.get("LayoutCssStyleBase::minWidthKindPropertyKey"), V::Uint(look::LIMIT_POINTS)));
                css.push(property(keys.get("LayoutCssStyleBase::minWidthPropertyKey"), V::Double(120.0)));
            }
            if !has_height {
                css.push(property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_POINTS)));
                css.push(property(keys.get("LayoutCssStyleBase::heightPropertyKey"), V::Double(32.0)));
            }
            if let Some(center) = Keywords::Align.value("center") {
                css.push(property(keys.get("LayoutCssStyleBase::alignItemsPropertyKey"), V::Uint(center)));
            }
        }
        if element.progress.is_some() {
            let has_width = self.m().each(&element.attributes).any(|a| a.name.text == "width" || a.name.text == "min-width");
            let has_height = self.m().each(&element.attributes).any(|a| a.name.text == "height");
            if !has_width {
                css.push(property(keys.get("LayoutCssStyleBase::minWidthKindPropertyKey"), V::Uint(look::LIMIT_POINTS)));
                css.push(property(keys.get("LayoutCssStyleBase::minWidthPropertyKey"), V::Double(120.0)));
            }
            if !has_height {
                css.push(property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_POINTS)));
                css.push(property(keys.get("LayoutCssStyleBase::heightPropertyKey"), V::Double(8.0)));
            }
            if let Some(center) = Keywords::Align.value("center") {
                css.push(property(keys.get("LayoutCssStyleBase::alignItemsPropertyKey"), V::Uint(center)));
            }
        }
        if element.option.is_some() {
            let has_padding = self.m().each(&element.attributes).any(|a| a.name.text.starts_with("padding"));
            if !has_padding {
                css.push(property(keys.get("LayoutCssStyleBase::paddingTopPropertyKey"), V::Double(8.0)));
                css.push(property(keys.get("LayoutCssStyleBase::paddingBottomPropertyKey"), V::Double(8.0)));
                css.push(property(keys.get("LayoutCssStyleBase::paddingLeftPropertyKey"), V::Double(12.0)));
                css.push(property(keys.get("LayoutCssStyleBase::paddingRightPropertyKey"), V::Double(12.0)));
            }
            if let Some(center) = Keywords::Align.value("center") {
                css.push(property(keys.get("LayoutCssStyleBase::alignItemsPropertyKey"), V::Uint(center)));
            }
        }
        // A `scroll` is its viewport: it clips what it holds, which the
        // engine moves under a drag ([`Self::scroll_content`]).
        let scrolls = tag == "scroll";
        // A `symbol`'s box clips its icon, and an `svg`'s its drawing, as
        // an `<svg>` clips what it draws to its box.
        if element.picture.is_some()
            || element.picture_placeholder
            || element.picture_choices.is_some()
            || element.runtime_picture.is_some()
            || element.video.is_some()
            || element.canvas.is_some()
            || element.shader.is_some()
            || element.model3d.is_some()
            || element.scene3d.is_some()
            || element.symbol.is_some()
            || element.svg.is_some()
        {
            css.push(property(keys.get("LayoutCssStyleBase::overflowXPropertyKey"), V::Uint(look::OVERFLOW_CLIP)));
            css.push(property(keys.get("LayoutCssStyleBase::overflowYPropertyKey"), V::Uint(look::OVERFLOW_CLIP)));
        }
        if scrolls {
            match element.scroll_axis {
                crate::checked::ScrollAxis::Y => {
                    css.push(property(keys.get("LayoutCssStyleBase::overflowYPropertyKey"), V::Uint(look::OVERFLOW_SCROLL)));
                }
                crate::checked::ScrollAxis::X => {
                    css.push(property(keys.get("LayoutCssStyleBase::overflowXPropertyKey"), V::Uint(look::OVERFLOW_SCROLL)));
                }
                crate::checked::ScrollAxis::Both => {
                    css.push(property(keys.get("LayoutCssStyleBase::overflowXPropertyKey"), V::Uint(look::OVERFLOW_SCROLL)));
                    css.push(property(keys.get("LayoutCssStyleBase::overflowYPropertyKey"), V::Uint(look::OVERFLOW_SCROLL)));
                }
            }
            board.scrolls = true;
        }
        // An `input` is its field's viewport: it clips its one line, which
        // the engine moves sideways to keep the caret in view
        // ([`Self::input_field`]). It centers what it holds, so its
        // placeholder, placed absolutely with no insets, sits where its
        // line does.
        if element.input.is_some() {
            css.push(property(keys.get("LayoutCssStyleBase::overflowXPropertyKey"), V::Uint(look::OVERFLOW_SCROLL)));
            if let Some(center) = Keywords::Justify.value("center") {
                css.push(property(keys.get("LayoutCssStyleBase::justifyContentPropertyKey"), V::Uint(center)));
            }
            board.scrolls = true;
        }
        let layout = writing.push(keys.get("LayoutCssStyleBase"), css);
        if made_at.is_none()
            && element.transitionend.is_some()
            && let Some(object) = object
        {
            let ev = motion::transition_ended_event(object);
            board.transition_end_events.insert(at, ev.clone());
            board.transition_end_events.insert(layout, ev);
        }
        if let Some(id) = &element.id {
            board.ided.insert(id.text.as_str());
        }
        if let Some(key) = element.shared_element.as_ref().and_then(moves::static_shared_key) {
            board.ided.insert(key);
        }
        if made_at.is_none() && parent == board.top && board.root_layout.is_none() {
            board.root_layout = Some(layout);
        }
        if let (None, true, Some(object)) = (made_at, side, object) {
            self.meter.charge(super::code::find(board.sides.len(), 1));
            board.sides.insert(object, (at, layout, display));
        }

        // Who writes each property of the look, decided once
        // ([`look::attribute`]).
        let (meter, program) = (self.m(), self.program);
        let looks: Vec<(&'p crate::checked::AttributeDecl, &'static Property, Writer<'p>)> = meter
            .each(&element.attributes)
            .filter_map(|attribute| Some((attribute, look::property(&attribute.name.text)?, look::attribute(meter, &program.tokens, element, attribute, inherits))))
            .collect();
        // Whether it gives a property, and whether its animation keys it,
        // asked of the one rule ([`look::has`]): a property either holds
        // has its records.
        let has = |name: &str| look::has(meter, element, &program.keyframes, name);
        // The `visibility` it gives, its own and not the one above it: the
        // last written out ([`Self::veiled`]). One worked out is refused
        // where the plan is written.
        // A style's part that does not hold here, a `:disabled` on an
        // element enabled or a `:checked` on one unchecked, gives none: it
        // takes the one above it.
        let given = meter
            .each(looks.iter().rev())
            .find(|(attribute, _, _)| attribute.name.text == words::VISIBILITY && !matches!(attribute.held(element.disabled.as_ref()).0, crate::checked::Shown::Unset))
            .and_then(|(_, _, writer)| match writer {
            Writer::Records(value) => Some(motion::hides(value)),
            _ => None,
        });
        if let Some(hidden) = given {
            board.veils.entry(at).or_default().given = Some(hidden);
        }

        // An outer shadow draws below the background fill (`CSS_LAYOUT.md`, 4.1).
        // A shadow written out as `"none"` and not keyed by any animation emits
        // no records.
        let shadow_drawn = has(words::BOX_SHADOW).keyed
            || looks.iter().any(|(attribute, _, writer)| { // unmetered: an element's attributes, each read once
                attribute.name.text == words::BOX_SHADOW
                    && !matches!(writer, Writer::Unmeant)
                    && !matches!(writer, Writer::Records(Value::Text(text)) if text == primer_plan::property::shadow::NONE)
            });
        let shadow_inset = looks.iter().any(|(attribute, _, _)| { // unmetered: an element's attributes, each read once
            if attribute.name.text != words::BOX_SHADOW {
                return false;
            }
            let (value, dis) = attribute.held(element.disabled.as_ref());
            shown_has_inset_shadow(value) || dis.is_some_and(|(_, d)| shown_has_inset_shadow(d))
        });
        let shadow = shadow_drawn.then(|| {
            let fill = writing.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(at))]);
            let color = writing.push(keys.get("SolidColorBase"), vec![property(parent_id, V::Uint(fill))]);
            let feather = writing.push(
                keys.get("FeatherBase"),
                vec![
                    property(parent_id, V::Uint(fill)),
                    property(keys.get("FeatherBase::spaceValuePropertyKey"), V::Uint(look::FEATHER_LOCAL)),
                ],
            );
            let mut box_shadow_props = vec![property(parent_id, V::Uint(feather))];
            if shadow_inset {
                box_shadow_props.push(property(primer_plan::property::app_keys::PROP_BOX_SHADOW_INSET, V::Bool(true)));
            }
            let box_shadow = writing.push(keys.get("BoxShadowBase"), box_shadow_props);
            (color, feather, box_shadow)
        });
        let filter_drawn = has(words::FILTER).keyed
            || has(words::BACKDROP_FILTER).keyed
            || looks.iter().any(|(attribute, _, writer)| { // unmetered: an element's attributes, each read once
                (attribute.name.text == words::FILTER || attribute.name.text == words::BACKDROP_FILTER)
                    && !matches!(writer, Writer::Unmeant)
                    && !matches!(writer, Writer::Records(Value::Text(text)) if text == primer_plan::property::filter::NONE)
            });
        let box_filter = filter_drawn.then(|| {
            writing.push(keys.get("BoxFilterBase"), vec![property(parent_id, V::Uint(at))])
        });
        let background = has("background-color").any().then(|| {
            let fill = writing.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(at))]);
            writing.push(keys.get("SolidColorBase"), vec![property(parent_id, V::Uint(fill))])
        });
        // A gradient over the background's color and under its border
        // ([`Self::gradient`]): the fills draw in the order written.
        let gradient = match looks.iter().find(|(attribute, ..)| attribute.name.text == words::BACKGROUND_IMAGE) { // unmetered: an element's attributes, each read once
            Some((attribute, _, writer)) => self.gradient(&mut writing, keys, viewed, at, attribute, writer)?,
            None => Vec::new(),
        };
        // An unassigned `image ""`, `video ""` or `model3d ""` placeholder draws a subtle
        // neutral surface fill when no background fill or gradient is authored.
        let is_empty_media_placeholder = element.picture_placeholder
            || matches!(&element.video, Some(video) if matches!(video.source, crate::checked::VideoSource::Empty))
            || matches!(&element.model3d, Some(model) if matches!(model.source, crate::checked::Model3dSource::Empty));
        if is_empty_media_placeholder && background.is_none() && gradient.is_empty() {
            let fill = writing.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(at))]);
            writing.push(
                keys.get("SolidColorBase"),
                vec![
                    property(parent_id, V::Uint(fill)),
                    property(keys.get("SolidColorBase::colorValuePropertyKey"), V::Color(0x2E808080)),
                ],
            );
        }
        let border = match look::border_plan(meter, element, &program.keyframes) {
            look::BorderPlan::None => DrawnBorder::None,
            look::BorderPlan::Uniform => {
                let stroke = writing.push(keys.get("StrokeBase"), vec![property(parent_id, V::Uint(at))]);
                let color = writing.push(keys.get("SolidColorBase"), vec![property(parent_id, V::Uint(stroke))]);
                let box_border = writing.push(keys.get("BoxBorderBase"), vec![property(parent_id, V::Uint(stroke))]);
                DrawnBorder::Uniform { color, border: box_border }
            }
            look::BorderPlan::Sides(active) => {
                let sides_key = keys.get("BoxBorderBase::sidesPropertyKey");
                let mut built = [None; 4];
                for (side, (on, slot)) in active.into_iter().zip(&mut built).enumerate() { // unmetered: four sides
                    if !on {
                        continue;
                    }
                    let stroke = writing.push(keys.get("StrokeBase"), vec![property(parent_id, V::Uint(at))]);
                    let color = writing.push(keys.get("SolidColorBase"), vec![property(parent_id, V::Uint(stroke))]);
                    let mask = 1u32 << side;
                    let box_border = writing.push(
                        keys.get("BoxBorderBase"),
                        vec![property(parent_id, V::Uint(stroke)), property(sides_key, V::Uint(mask))],
                    );
                    *slot = Some((color, box_border));
                }
                DrawnBorder::Sides(built)
            }
        };
        // A box whose four corners can differ unlinks its corners so the engine
        // reads each `cornerRadius*` key independently instead of broadcasting TL.
        if look::unlinked_corners(meter, element, &program.keyframes) {
            writing.put_style(at, keys.get("LayoutComponentStyleBase::linkCornerRadiusPropertyKey"), V::Bool(false));
        }
        // A box that turns or scales does so about its center, as CSS's
        // does when no origin is written ([`look::ORIGIN`]).
        if look::ABOUT_ORIGIN.iter().any(|name| has(name).any()) { // unmetered: two words
            writing.push(
                keys.get("ComponentOriginBase"),
                vec![
                    property(parent_id, V::Uint(at)),
                    property(keys.get("ComponentOriginBase::originXPropertyKey"), V::Double(look::ORIGIN.0)),
                    property(keys.get("ComponentOriginBase::originYPropertyKey"), V::Double(look::ORIGIN.1)),
                ],
            );
        }

        // What a `scroll` (or a container with `overflow-x`/`overflow-y`
        // `"scroll"`/`"auto"`) holds, its own text and its elements alike, is
        // in its content box, which is what moves.
        let overflow_scroll_dir = look::overflow_scroll_direction(self.m(), element);
        if overflow_scroll_dir.is_some() {
            board.scrolls = true;
        }
        let mut scroll_content_local = None;
        let mut scroll_constraint_local = None;
        let mut content_layout_local = None;
        let mut control_bound: Vec<(&'p str, Vec<(Target, bool)>)> = Vec::new();
        let mut control_texted: Option<Texted> = None;
        let holder = if scrolls {
            let scroll_dir = match element.scroll_axis {
                crate::checked::ScrollAxis::Y => look::SCROLL_VERTICAL,
                crate::checked::ScrollAxis::X => look::SCROLL_HORIZONTAL,
                crate::checked::ScrollAxis::Both => look::SCROLL_BOTH,
            };
            let (content, constraint) = Self::scroll_content(&mut writing, keys, at, scroll_dir, false, made_at.is_some());
            if let Some(scroll) = &element.scroll {
                if scroll.snap != crate::checked::ScrollSnap::None {
                    writing.put(constraint, keys.get("ScrollConstraintBase::snapPropertyKey"), V::Bool(true));
                    writing.put(constraint, keys.get("App::scrollSnapMode"), V::Uint(scroll.snap.wire()));
                    if scroll.snap_align != crate::checked::ScrollSnapAlign::Start {
                        writing.put(constraint, keys.get("App::scrollSnapAlign"), V::Uint(scroll.snap_align.wire()));
                    }
                }
                if scroll.index.is_some() {
                    control_bound.push((
                        primer_plan::property::words::SCROLL_INDEX,
                        vec![(
                            Target {
                                local_id: constraint,
                                property: keys.get("App::scrollTargetIndex"),
                                kind: ValueKind::Number,
                            },
                            false,
                        )],
                    ));
                }
                if scroll.scroll_to.is_some() {
                    control_bound.push((
                        primer_plan::property::words::SCROLL_TO,
                        vec![(
                            Target {
                                local_id: constraint,
                                property: keys.get("App::scrollTo"),
                                kind: ValueKind::Number,
                            },
                            false,
                        )],
                    ));
                }
            }
            scroll_content_local = Some(content);
            scroll_constraint_local = Some(constraint);
            if made_at.is_none() {
                board.follow_sources.insert(element.span, constraint);
            }
            content
        } else if let Some(scroll_dir) = overflow_scroll_dir {
            let (content, content_layout, constraint) =
                Self::overflow_scroll_content(&mut writing, keys, at, scroll_dir, display, direction, made_at.is_some());
            scroll_content_local = Some(content);
            scroll_constraint_local = Some(constraint);
            content_layout_local = Some(content_layout);
            content
        } else if element.tag.text == words::BUTTON && element.is_platform_island() {
            let visual = Self::platform_visual_wrapper(&mut writing, keys, at, direction);
            let opacity = keys.get("WorldTransformComponentBase::opacityPropertyKey");
            control_bound.push((PLATFORM_KEY, vec![(Target { local_id: visual, property: opacity, kind: ValueKind::PlatformOpacity }, false)]));
            scroll_content_local = Some(visual);
            visual
        } else if let Some(select) = &element.select {
            let (visual, trigger_texted, trigger_run, menu) = Self::select_records(&mut writing, keys, element, at);
            control_texted = Some(trigger_texted);
            control_bound.push((
                primer_plan::property::words::CONTROL_SELECT_DISPLAY,
                vec![(Target { local_id: trigger_run, property: keys.get("TextValueRunBase::textPropertyKey"), kind: ValueKind::Text }, false)],
            ));
            if select.appearance == primer_plan::field::Appearance::Platform {
                let opacity = keys.get("WorldTransformComponentBase::opacityPropertyKey");
                control_bound.push((PLATFORM_KEY, vec![(Target { local_id: visual, property: opacity, kind: ValueKind::PlatformOpacity }, false)]));
            }
            scroll_content_local = Some(menu);
            menu
        } else {
            at
        };
        if let Some(toggle) = &element.toggle {
            let has_bg = self.m().each(&element.attributes).any(|a| a.name.text == "background-color");
            if !self.m().each(&element.attributes).any(|a| a.name.text.starts_with("border-radius")) {
                Self::set_pill_radius(&mut writing, keys, at, 999.0);
            }
            let (track, track_layout, track_color) = Self::toggle_records(&mut writing, keys, at, !has_bg);
            control_bound.push((
                primer_plan::property::words::CONTROL_TOGGLE_JUSTIFY,
                vec![(
                    Target { local_id: track_layout, property: keys.get("LayoutCssStyleBase::justifyContentPropertyKey"), kind: ValueKind::Keyword(Keywords::Justify) },
                    false,
                )],
            ));
            if let Some(color_id) = track_color {
                control_bound.push((
                    primer_plan::property::words::CONTROL_TOGGLE_TRACK_BG,
                    vec![(Target { local_id: color_id, property: keys.get("SolidColorBase::colorValuePropertyKey"), kind: ValueKind::Color }, false)],
                ));
            }
            if toggle.appearance == primer_plan::field::Appearance::Platform {
                let opacity = keys.get("WorldTransformComponentBase::opacityPropertyKey");
                control_bound.push((PLATFORM_KEY, vec![(Target { local_id: track, property: opacity, kind: ValueKind::PlatformOpacity }, false)]));
            }
        }
        if let Some(slider) = &element.slider {
            let (visual, fill_layout, thumb_layout) = Self::slider_records(&mut writing, keys, at);
            control_bound.push((
                primer_plan::property::words::CONTROL_SLIDER_PROGRESS,
                vec![
                    (Target { local_id: fill_layout, property: keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), kind: ValueKind::Size }, false),
                    (Target { local_id: thumb_layout, property: keys.get("LayoutCssStyleBase::insetLeftPercentPropertyKey"), kind: ValueKind::Size }, false),
                ],
            ));
            if slider.appearance == primer_plan::field::Appearance::Platform {
                let opacity = keys.get("WorldTransformComponentBase::opacityPropertyKey");
                control_bound.push((PLATFORM_KEY, vec![(Target { local_id: visual, property: opacity, kind: ValueKind::PlatformOpacity }, false)]));
            }
        }
        if element.progress.is_some() {
            let fill_layout = Self::progress_records(&mut writing, keys, at);
            control_bound.push((
                primer_plan::property::words::CONTROL_PROGRESS_FILL,
                vec![(Target { local_id: fill_layout, property: keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), kind: ValueKind::Size }, false)],
            ));
        }
        if element.option.is_some() {
            let (opt_texted, run) = Self::option_records(&mut writing, keys, element, at);
            control_texted = Some(opt_texted);
            control_bound.push((
                primer_plan::property::words::CONTROL_OPTION_LABEL,
                vec![(Target { local_id: run, property: keys.get("TextValueRunBase::textPropertyKey"), kind: ValueKind::Text }, false)],
            ));
        }
        if let (None, Some(content_obj), Some(content_local)) = (made_at, content_object, scroll_content_local) {
            board.objects.push(ObjectAddress { object: content_obj, local_id: content_local });
            board.drawn_inside(content_local);
        }
        let drag_source = if element.swiperight.is_some() || element.swipeleft.is_some() || element.swipeup.is_some() || element.swipedown.is_some() {
            let is_y = element.swipeup.is_some()
                || element.swipedown.is_some()
                || matches!(element.drag_timeline.as_ref().map(|t| t.axis), Some(crate::checked::FollowAxis::Y));
            let (axis, armed_pos, armed_neg) = if is_y {
                (look::DRAG_AXIS_Y, element.swipedown.is_some(), element.swipeup.is_some())
            } else {
                (look::DRAG_AXIS_X, element.swiperight.is_some(), element.swipeleft.is_some())
            };
            let travel = element.swipe_threshold.unwrap_or(look::SWIPE_TRAVEL);
            let mut drag_props = vec![
                property(parent_id, V::Uint(at)),
                property(keys.get("DragSourceBase::axisPropertyKey"), V::Uint(axis)),
                property(keys.get("DragSourceBase::armedPositivePropertyKey"), V::Bool(armed_pos)),
                property(keys.get("DragSourceBase::armedNegativePropertyKey"), V::Bool(armed_neg)),
                property(keys.get("DragSourceBase::travelPropertyKey"), V::Double(travel)),
            ];
            if element.swipe_mode == crate::checked::SwipeMode::Throw {
                drag_props.push(property(keys.get("DragSourceBase::modePropertyKey"), V::Uint(1)));
            }
            if let Some(threshold) = element.swipe_threshold {
                drag_props.push(property(keys.get("DragSourceBase::thresholdPropertyKey"), V::Double(threshold)));
            }
            if let Some(cross_axis) = element.drag_cross_axis {
                drag_props.push(property(keys.get("DragSourceBase::crossAxisPropertyKey"), V::Double(cross_axis)));
            }
            let drag = writing.push(keys.get("DragSourceBase"), drag_props);
            if made_at.is_none() {
                board.follow_sources.insert(element.span, drag);
            }
            Some(drag)
        } else {
            None
        };

        let mut text = None;
        let mut text_base = None;
        let mut content_bound = false;
        if let Some(content) = &element.content {
            // Empty text, until the machine writes it, is the compiler's
            // own.
            let shown = match look::content(self.m(), content) {
                Some(value) => self.held(viewed, element.span, words::CONTENT_KEY, ValueKind::Text, &value)?,
                None => {
                    content_bound = true;
                    V::String(String::new())
                }
            };
            // A `scroll`'s (or overflow-scrollable container's) own words are
            // in a box of their own, first in its content box: the engine moves
            // the boxes there.
            let has_scroll_box = scrolls || overflow_scroll_dir.is_some();
            let words = if has_scroll_box { Self::words_box(&mut writing, keys, holder, false) } else { holder };
            let shows = writing.push(keys.get("TextBase"), vec![property(parent_id, V::Uint(words))]);
            text_base = Some(if has_scroll_box { words } else { shows });
            // The run names its style, written next.
            let style = writing.next().saturating_add(1);
            let style_key = keys.get("TextValueRunBase::styleIdPropertyKey");
            let run = writing.push(
                keys.get("TextValueRunBase"),
                vec![property(parent_id, V::Uint(shows)), property(style_key, V::Uint(style)), property(keys.get("TextValueRunBase::textPropertyKey"), shown)],
            );
            writing.refers(run, style_key);
            let paint = Self::paint(&mut writing, keys, shows, style, &element.face);
            writing.push(keys.get("TextStylePaintBase"), paint);
            let fill = writing.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(style))]);
            let color = writing.push(keys.get("SolidColorBase"), vec![property(parent_id, V::Uint(fill))]);
            let tag_key = keys.get("TextStyleAxisBase::tagPropertyKey");
            let axis = |writing: &mut element::Writing<'p>, tag: u32| writing.push(keys.get("TextStyleAxisBase"), vec![property(parent_id, V::Uint(style)), property(tag_key, V::Uint(tag))]);
            let weight = axis(&mut writing, look::WEIGHT_AXIS);
            let optical = axis(&mut writing, look::OPTICAL_AXIS);
            // A text with no decoration (or a static `"none"` not keyed by
            // any animation) emits no `TextStyleDecoration` record.
            let decoration_drawn = has(words::TEXT_DECORATION).keyed
                || looks.iter().any(|(attribute, _, writer)| { // unmetered: an element's attributes, each read once
                    attribute.name.text == words::TEXT_DECORATION
                        && !matches!(writer, Writer::Unmeant)
                        && !matches!(writer, Writer::Records(Value::Text(text)) if text == words::NONE)
                });
            let decoration = decoration_drawn.then(|| writing.push(keys.get("TextStyleDecorationBase"), vec![property(parent_id, V::Uint(style))]));
            // A text with `white-space` or a non-`"none"` / bound `text-transform`
            // emits one shared `TextStyleCssText` record.
            let transform_drawn = looks.iter().any(|(attribute, _, writer)| { // unmetered: an element's attributes, each read once
                attribute.name.text == words::TEXT_TRANSFORM
                    && !matches!(writer, Writer::Unmeant)
                    && !matches!(writer, Writer::Records(Value::Text(text)) if text == words::NONE)
            });
            let css_text = (has(words::WHITE_SPACE).any() || transform_drawn)
                .then(|| writing.push(keys.get("TextStyleCssTextBase"), vec![property(parent_id, V::Uint(style))]));
            text = Some((run, Texted { text: shows, style, color, weight, optical, decoration, css_text }));
        }
        let made_text_object = match (made_at, text_object, text_base) {
            (None, Some(text_obj), Some(shows)) => {
                board.objects.push(ObjectAddress { object: text_obj, local_id: shows });
                None
            }
            (Some(_), Some(text_obj), Some(shows)) => {
                let Some(pos) = shows.checked_sub(base).and_then(|offset| usize::try_from(offset).ok()) else {
                    return Err(self.fault("a holder's own text outside its made element"));
                };
                Some((pos, text_obj))
            }
            (_, Some(_), None) => {
                return Err(self.fault("a seat after a holder's own text on an element with no text"));
            }
            (_, None, _) => None,
        };
        let paragraph_text = element.paragraph().then(|| writing.push(keys.get("TextBase"), vec![property(parent_id, V::Uint(holder))]));
        // The objects of the tags a library brings in that name this
        // element ([`Self::tag_records`]).
        let mut tagged: Vec<(u32, &'p TagDecl)> = Vec::new();
        self.tag_records(&mut writing, keys, element, text.as_ref().map(|(_, texted)| texted.text).or(paragraph_text), at, &mut tagged)?;
        // An `image`'s picture, under its box. It takes part in the box's
        // layout, filling its content box, so the engine lays the box out
        // as a replaced element: at the picture's size in pixels from its
        // asset when no side is written, the other side by the picture's
        // ratio when one is, before any bytes are there. The asset it names
        // is found once every artboard is written.
        if let Some(picture) = &element.picture {
            let image = writing.push(
                keys.get("ImageBase"),
                vec![property(parent_id, V::Uint(at)), property(keys.get("ImageBase::fitPropertyKey"), V::Uint(look::image_fit(picture.fit)))],
            );
            writing.push(keys.get("LayoutParticipantBase"), vec![property(parent_id, V::Uint(image))]);
            writing.push(
                keys.get("LayoutCssStyleBase"),
                vec![
                    property(parent_id, V::Uint(image)),
                    property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                    property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(100.0)),
                    property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                    property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(100.0)),
                ],
            );
            writing.drew_picture(image, picture);
        }
        let mut runtime_picture_bound: Option<(&'p str, Vec<(Target, bool)>)> = None;
        if let Some(runtime) = &element.runtime_picture {
            board.has_runtime_picture = true;
            let image = writing.push(
                keys.get("ImageBase"),
                vec![property(parent_id, V::Uint(at)), property(keys.get("ImageBase::fitPropertyKey"), V::Uint(look::image_fit(runtime.fit)))],
            );
            writing.push(keys.get("LayoutParticipantBase"), vec![property(parent_id, V::Uint(image))]);
            writing.push(
                keys.get("LayoutCssStyleBase"),
                vec![
                    property(parent_id, V::Uint(image)),
                    property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                    property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(100.0)),
                    property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                    property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(100.0)),
                ],
            );
            runtime_picture_bound = Some((
                words::IMAGE_ASSET_KEY,
                vec![(Target { local_id: image, property: keys.get("ImageBase::assetIdPropertyKey"), kind: ValueKind::ImageAsset }, false)],
            ));
        }
        let mut picture_choice_bound: Vec<(&'p str, Vec<(Target, bool)>)> = Vec::new();
        if let Some(multi) = &element.picture_choices {
            let display_key = keys.get("LayoutCssStyleBase::displayPropertyKey");
            for (index, choice) in self.m().each(multi.choices.iter().enumerate()) {
                // Wrap each choice in its own child `LayoutComponent` holding
                // exactly one `ImageBase` + `LayoutParticipantBase`, so
                // `LayoutComponent::css_picture_host()` recognizes every choice
                // as a replaced element with intrinsic sizing and aspect ratio.
                let choice_box = writing.push(
                    keys.get("LayoutComponentBase"),
                    vec![property(parent_id, V::Uint(at))],
                );
                writing.boxed(choice_box);
                let style = writing.push(
                    keys.get("LayoutCssStyleBase"),
                    vec![
                        property(parent_id, V::Uint(choice_box)),
                        property(display_key, V::Uint(if index == 0 { DISPLAY_FLEX } else { DISPLAY_NONE })),
                        property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
                        property(keys.get("LayoutCssStyleBase::overflowXPropertyKey"), V::Uint(look::OVERFLOW_CLIP)),
                        property(keys.get("LayoutCssStyleBase::overflowYPropertyKey"), V::Uint(look::OVERFLOW_CLIP)),
                        property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                        property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(100.0)),
                        property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                        property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(100.0)),
                    ],
                );
                let image = writing.push(
                    keys.get("ImageBase"),
                    vec![
                        property(parent_id, V::Uint(choice_box)),
                        property(keys.get("ImageBase::fitPropertyKey"), V::Uint(look::image_fit(choice.picture.fit))),
                    ],
                );
                writing.push(keys.get("LayoutParticipantBase"), vec![property(parent_id, V::Uint(image))]);
                writing.push(
                    keys.get("LayoutCssStyleBase"),
                    vec![
                        property(parent_id, V::Uint(image)),
                        property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                        property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(100.0)),
                        property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                        property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(100.0)),
                    ],
                );
                writing.drew_picture(image, &choice.picture);
                picture_choice_bound.push((
                    choice.key.as_str(),
                    vec![(Target { local_id: style, property: display_key, kind: ValueKind::PlatformDisplay }, false)],
                ));
            }
        }
        // A `video`'s media, under its box. Like an `image`, it participates
        // in layout filling its box's content area so the box takes the
        // video's pixel size when no side is written and keeps its ratio when
        // one is; its `VideoAsset` and optional poster `ImageAsset` are
        // resolved once every artboard is written.
        let mut video_bound: Vec<(&'p str, Vec<(Target, bool)>)> = Vec::new();
        if let Some(video) = &element.video
            && !matches!(video.source, crate::checked::VideoSource::Empty)
        {
            let fixed_bool = |shown: &Shown| {
                matches!(shown, Shown::Fixed(expr) if matches!(expr.kind, crate::checked::ExprKind::Boolean(true)))
            };
            let fixed_number = |shown: &Shown| -> Option<f64> {
                match shown {
                    Shown::Fixed(expr) => match &expr.kind {
                        crate::checked::ExprKind::Number(n) => Some(*n),
                        crate::checked::ExprKind::Negative(operand) => match operand.kind {
                            crate::checked::ExprKind::Number(n) => Some(-n),
                            _ => None,
                        },
                        _ => None,
                    },
                    _ => None,
                }
            };
            let mut props = vec![
                property(parent_id, V::Uint(at)),
                property(keys.get("ImageBase::fitPropertyKey"), V::Uint(look::image_fit(video.fit))),
                property(keys.get("VideoBase::audioPolicyPropertyKey"), V::Uint(look::video_audio_policy(video.audio))),
            ];
            match &video.paused {
                None => {
                    props.push(property(keys.get("VideoBase::autoplayPropertyKey"), V::Uint(u32::from(video.autoplay))));
                }
                Some(shown @ Shown::Fixed(_)) => {
                    let is_paused = fixed_bool(shown);
                    props.push(property(keys.get("VideoBase::autoplayPropertyKey"), V::Uint(u32::from(!is_paused))));
                    props.push(property(keys.get("VideoBase::pausedPropertyKey"), V::Bool(is_paused)));
                }
                Some(Shown::Bound(_)) => {
                    props.push(property(keys.get("VideoBase::autoplayPropertyKey"), V::Uint(0)));
                }
                Some(_) => {}
            }
            let loop_init = video.looping.as_ref().is_some_and(fixed_bool);
            props.push(property(keys.get("VideoBase::loopPropertyKey"), V::Bool(loop_init)));
            let muted_init = video.muted.as_ref().is_some_and(fixed_bool);
            props.push(property(keys.get("VideoBase::mutedPropertyKey"), V::Bool(muted_init)));
            if let Some(shown @ Shown::Fixed(_)) = &video.volume
                && let Some(val) = fixed_number(shown)
                && let Some(val) = primer_plan::property::look::narrow(val.clamp(0.0, 1.0), false)
            {
                props.push(property(keys.get("VideoBase::volumePropertyKey"), V::Double(val)));
            }
            if let Some(shown @ Shown::Fixed(_)) = &video.playback_rate
                && let Some(val) = fixed_number(shown)
                && let Some(val) = primer_plan::property::look::narrow(
                    val.clamp(primer_plan::property::look::PLAYBACK_RATE_MIN, primer_plan::property::look::PLAYBACK_RATE_MAX),
                    false,
                )
            {
                props.push(property(keys.get("VideoBase::playbackRatePropertyKey"), V::Double(val)));
            }
            if let Some(shown @ Shown::Fixed(_)) = &video.current_time
                && let Some(val) = fixed_number(shown)
                && let Some(val) = primer_plan::property::look::narrow(val, true)
            {
                props.push(property(keys.get("VideoBase::positionPropertyKey"), V::Double(val)));
            }
            let node = writing.push(keys.get("VideoBase"), props);
            writing.push(keys.get("LayoutParticipantBase"), vec![property(parent_id, V::Uint(node))]);
            writing.push(
                keys.get("LayoutCssStyleBase"),
                vec![
                    property(parent_id, V::Uint(node)),
                    property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                    property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(100.0)),
                    property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(SIZE_PERCENT)),
                    property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(100.0)),
                ],
            );
            writing.drew_video(node, video);
            if matches!(video.paused, Some(Shown::Bound(_))) {
                video_bound.push((
                    words::PAUSED,
                    vec![(Target { local_id: node, property: keys.get("VideoBase::pausedPropertyKey"), kind: ValueKind::Bool }, false)],
                ));
            }
            if matches!(video.muted, Some(Shown::Bound(_))) {
                video_bound.push((
                    words::MUTED,
                    vec![(Target { local_id: node, property: keys.get("VideoBase::mutedPropertyKey"), kind: ValueKind::Bool }, false)],
                ));
            }
            if matches!(video.looping, Some(Shown::Bound(_))) {
                video_bound.push((
                    words::LOOP,
                    vec![(Target { local_id: node, property: keys.get("VideoBase::loopPropertyKey"), kind: ValueKind::Bool }, false)],
                ));
            }
            if matches!(video.volume, Some(Shown::Bound(_))) {
                video_bound.push((
                    words::VOLUME,
                    vec![(Target { local_id: node, property: keys.get("VideoBase::volumePropertyKey"), kind: ValueKind::Fraction }, false)],
                ));
            }
            if matches!(video.playback_rate, Some(Shown::Bound(_))) {
                video_bound.push((
                    words::PLAYBACK_RATE,
                    vec![(Target { local_id: node, property: keys.get("VideoBase::playbackRatePropertyKey"), kind: ValueKind::PlaybackRate }, false)],
                ));
            }
            if matches!(video.current_time, Some(Shown::Bound(_))) {
                video_bound.push((
                    words::CURRENT_TIME,
                    vec![(Target { local_id: node, property: keys.get("VideoBase::positionPropertyKey"), kind: ValueKind::Size }, false)],
                ));
            }
            match &video.source {
                crate::checked::VideoSource::Choices(_, _) | crate::checked::VideoSource::Runtime(_) => {
                    if matches!(video.source, crate::checked::VideoSource::Runtime(_)) {
                        board.has_runtime_video = true;
                    }
                    video_bound.push((
                        words::VIDEO_ASSET_KEY,
                        vec![(Target { local_id: node, property: keys.get("ImageBase::assetIdPropertyKey"), kind: ValueKind::VideoAsset }, false)],
                    ));
                }
                crate::checked::VideoSource::One(_) | crate::checked::VideoSource::Empty => {}
            }
            match &video.poster {
                Some(crate::checked::VideoPoster::Choices(_, _) | crate::checked::VideoPoster::Runtime(_)) => {
                    if matches!(video.poster, Some(crate::checked::VideoPoster::Runtime(_))) {
                        board.has_runtime_picture = true;
                    }
                    video_bound.push((
                        words::VIDEO_POSTER_ASSET_KEY,
                        vec![(Target { local_id: node, property: keys.get("VideoBase::posterAssetIdPropertyKey"), kind: ValueKind::ImageAsset }, false)],
                    ));
                }
                _ => {}
            }
        }
        // A `canvas`'s procedural drawing, under its box: one `ScriptedDrawable`
        // child and one typed `ScriptInput*` child per authored input attribute.
        let mut canvas_bound: Vec<(&'p str, Vec<(Target, bool)>)> = Vec::new();
        if let Some(canvas) = &element.canvas {
            let drawable_name = element.scene_name();
            let drawable_name = if drawable_name.is_empty() { crate::library::CANVAS } else { drawable_name };
            let drawable = writing.push(
                keys.get("ScriptedDrawableBase"),
                vec![
                    property(parent_id, V::Uint(at)),
                    property(keys.get("ComponentBase::namePropertyKey"), V::String(drawable_name.to_owned())),
                ],
            );
            writing.drew_canvas(drawable, canvas);
            for ev in self.m().each(&canvas.events) {
                writing.push(
                    keys.get("Scene3dEventSlotBase"),
                    vec![
                        property(parent_id, V::Uint(drawable)),
                        property(keys.get("ComponentBase::namePropertyKey"), V::String(ev.name.clone())),
                        property(keys.get("Scene3dEventSlotBase::payloadKindPropertyKey"), V::Uint(ev.kind.payload_kind())),
                    ],
                );
            }
            for input in self.m().each(&canvas.inputs) {
                match &input.value {
                    crate::checked::CanvasInputValue::Image(picture) => {
                        let input_node = writing.push(
                            keys.get("ScriptInputImageBase"),
                            vec![
                                property(parent_id, V::Uint(drawable)),
                                property(keys.get("ComponentBase::namePropertyKey"), V::String(input.name.text.clone())),
                            ],
                        );
                        writing.drew_canvas_image(input_node, picture);
                    }
                    crate::checked::CanvasInputValue::Video(video) => {
                        let input_node = writing.push(
                            keys.get("ScriptInputVideoBase"),
                            vec![
                                property(parent_id, V::Uint(drawable)),
                                property(keys.get("ComponentBase::namePropertyKey"), V::String(input.name.text.clone())),
                            ],
                        );
                        writing.drew_canvas_video(input_node, video);
                    }
                    crate::checked::CanvasInputValue::Component(checked_component) => {
                        let Some(plan_component) = self.components.get(checked_component.0).copied().flatten() else {
                            return Err(self.fault("a canvas component input naming no emitted component"));
                        };
                        let input_node = writing.push(
                            keys.get("ScriptInputArtboardBase"),
                            vec![
                                property(parent_id, V::Uint(drawable)),
                                property(keys.get("ComponentBase::namePropertyKey"), V::String(input.name.text.clone())),
                            ],
                        );
                        writing.drew_canvas_component(input_node, plan_component);
                    }
                    crate::checked::CanvasInputValue::Value(_) => {
                        let (type_key_name, prop_key_name, value_kind) = match input.kind {
                            crate::checked::CanvasInputKind::Number => (
                                "ScriptInputNumberBase",
                                "CustomPropertyNumberBase::propertyValuePropertyKey",
                                ValueKind::Number,
                            ),
                            crate::checked::CanvasInputKind::Boolean => (
                                "ScriptInputBooleanBase",
                                "CustomPropertyBooleanBase::propertyValuePropertyKey",
                                ValueKind::Bool,
                            ),
                            crate::checked::CanvasInputKind::String => (
                                "ScriptInputStringBase",
                                "CustomPropertyStringBase::propertyValuePropertyKey",
                                ValueKind::Text,
                            ),
                            crate::checked::CanvasInputKind::Color => (
                                "ScriptInputColorBase",
                                "CustomPropertyColorBase::propertyValuePropertyKey",
                                ValueKind::Color,
                            ),
                            crate::checked::CanvasInputKind::Trigger => (
                                "ScriptInputTriggerBase",
                                "CustomPropertyTriggerBase::propertyValuePropertyKey",
                                ValueKind::Unsigned,
                            ),
                            crate::checked::CanvasInputKind::Image
                            | crate::checked::CanvasInputKind::Video
                            | crate::checked::CanvasInputKind::Component => continue,
                        };
                        let prop_key = keys.get(prop_key_name);
                        let mut props = vec![
                            property(parent_id, V::Uint(drawable)),
                            property(keys.get("ComponentBase::namePropertyKey"), V::String(input.name.text.clone())),
                        ];
                        let fixed = look::canvas_input_fixed(self.m(), &self.program.tokens, input, inherits);
                        if let Some(value) = fixed.as_ref().and_then(|value| value_kind.written(value)) {
                            props.push(property(prop_key, record_value(value)));
                        }
                        let input_node = writing.push(keys.get(type_key_name), props);
                        if fixed.is_none() {
                            canvas_bound.push((
                                input.name.text.as_str(),
                                vec![(Target { local_id: input_node, property: prop_key, kind: value_kind }, false)],
                            ));
                        }
                    }
                }
            }
        }
        let mut graphics_drawn = GraphicsDrawn::default();
        // Declarative `shader` surface (`ShaderDrawable` + `ShaderInput*`).
        if let Some(shader) = &element.shader {
            let drawable_name = element.scene_name();
            let drawable_name = if drawable_name.is_empty() { crate::library::SHADER } else { drawable_name };
            let mut props = vec![
                property(parent_id, V::Uint(at)),
                property(keys.get("ComponentBase::namePropertyKey"), V::String(drawable_name.to_owned())),
            ];
            match shader.geometry {
                crate::checked::ShaderGeometry::Quad => {}
                crate::checked::ShaderGeometry::Grid { columns, rows } => {
                    props.push(property(keys.get("ShaderDrawableBase::geometryKindPropertyKey"), V::Uint(1)));
                    props.push(property(keys.get("ShaderDrawableBase::gridColumnsPropertyKey"), V::Uint(columns)));
                    props.push(property(keys.get("ShaderDrawableBase::gridRowsPropertyKey"), V::Uint(rows)));
                }
                crate::checked::ShaderGeometry::Custom { vertices, instances } => {
                    props.push(property(keys.get("ShaderDrawableBase::geometryKindPropertyKey"), V::Uint(2)));
                    props.push(property(keys.get("ShaderDrawableBase::vertexCountPropertyKey"), V::Uint(vertices)));
                    props.push(property(keys.get("ShaderDrawableBase::instanceCountPropertyKey"), V::Uint(instances)));
                }
            }
            if shader.feedback {
                props.push(property(keys.get("ShaderDrawableBase::hasFeedbackPropertyKey"), V::Bool(true)));
            }
            let drawable = writing.push(keys.get("ShaderDrawableBase"), props);
            graphics_drawn.shader = Some(drawable);
            writing.drew_shader(drawable, &shader.path);
            for (attr_key, opt, prop_name, vkind) in [
                (words::PAUSED, &shader.paused, "ShaderDrawableBase::pausedPropertyKey", ValueKind::Bool),
                (words::SHADER_TIME_SCALE, &shader.time_scale, "ShaderDrawableBase::timeScalePropertyKey", ValueKind::Number),
                (words::SHADER_RESOLUTION_SCALE, &shader.resolution_scale, "ShaderDrawableBase::resolutionScalePropertyKey", ValueKind::Number),
                (words::SHADER_DEPTH, &shader.depth, "ShaderDrawableBase::depthPropertyKey", ValueKind::Bool),
            ] {
                if let Some(shown) = opt {
                    let prop_key = keys.get(prop_name);
                    if let Some(val) = look::shown_fixed(self.m(), shown).and_then(|v| vkind.written(&v)) {
                        writing.set(drawable, prop_key, record_value(val));
                    } else {
                        canvas_bound.push((attr_key, vec![(Target { local_id: drawable, property: prop_key, kind: vkind }, false)]));
                    }
                }
            }
            self.emit_shader_inputs(&mut writing, keys, parent_id, drawable, &shader.inputs, inherits, &mut canvas_bound, Some(&mut graphics_drawn.shader_inputs));
            // Auto-emit missing `ShaderInput*` child records for uniforms keyed
            // solely in `keyframes` (without a static attribute on `<shader>`).
            let name_key = keys.get("ComponentBase::namePropertyKey");
            for join in self.m().each(&element.graphics_keys) {
                for frame in self.m().each(&join.frames) {
                    for key in self.m().each(&frame.keys) {
                        let crate::checked::GraphicsKeyTarget::ShaderInput { name, kind, default } = &key.target else {
                            continue;
                        };
                        if graphics_drawn.shader_inputs.contains_key(name.as_str()) {
                            continue;
                        }
                        let mut input_props = vec![
                            property(parent_id, V::Uint(drawable)),
                            property(name_key, V::String(name.clone())),
                        ];
                        let type_key = match kind {
                            crate::checked::ShaderInputKind::Float => {
                                if let Some(d) = default {
                                    input_props.push(property(keys.get("ShaderInputFloatBase::valuePropertyKey"), V::Double(d[0])));
                                }
                                keys.get("ShaderInputFloatBase")
                            }
                            crate::checked::ShaderInputKind::Int | crate::checked::ShaderInputKind::Uint => {
                                if let Some(d) = default {
                                    input_props.push(property(keys.get("ShaderInputIntBase::valuePropertyKey"), V::Double(d[0])));
                                }
                                keys.get("ShaderInputIntBase")
                            }
                            crate::checked::ShaderInputKind::Color => {
                                if let Some(d) = default {
                                    input_props.push(property(keys.get("ShaderInputColorBase::colorValuePropertyKey"), V::Color(motion::pack_wgsl_color_default(*d))));
                                }
                                keys.get("ShaderInputColorBase")
                            }
                            crate::checked::ShaderInputKind::Vec2 => {
                                if let Some(d) = default {
                                    input_props.push(property(keys.get("ShaderInputVec2Base::xPropertyKey"), V::Double(d[0])));
                                    input_props.push(property(keys.get("ShaderInputVec2Base::yPropertyKey"), V::Double(d[1])));
                                }
                                keys.get("ShaderInputVec2Base")
                            }
                            crate::checked::ShaderInputKind::Vec3 => {
                                if let Some(d) = default {
                                    input_props.push(property(keys.get("ShaderInputVec3Base::xPropertyKey"), V::Double(d[0])));
                                    input_props.push(property(keys.get("ShaderInputVec3Base::yPropertyKey"), V::Double(d[1])));
                                    input_props.push(property(keys.get("ShaderInputVec3Base::zPropertyKey"), V::Double(d[2])));
                                }
                                keys.get("ShaderInputVec3Base")
                            }
                            crate::checked::ShaderInputKind::Vec4 => {
                                if let Some(d) = default {
                                    input_props.push(property(keys.get("ShaderInputVec4Base::xPropertyKey"), V::Double(d[0])));
                                    input_props.push(property(keys.get("ShaderInputVec4Base::yPropertyKey"), V::Double(d[1])));
                                    input_props.push(property(keys.get("ShaderInputVec4Base::zPropertyKey"), V::Double(d[2])));
                                    input_props.push(property(keys.get("ShaderInputVec4Base::wPropertyKey"), V::Double(d[3])));
                                }
                                keys.get("ShaderInputVec4Base")
                            }
                            crate::checked::ShaderInputKind::Bool
                            | crate::checked::ShaderInputKind::Image
                            | crate::checked::ShaderInputKind::Video => continue,
                        };
                        let input_node = writing.push(type_key, input_props);
                        graphics_drawn.shader_inputs.insert(name.clone(), (input_node, *kind));
                    }
                }
            }
        }
        // Declarative `shader-effect` subtree post-passes (`ShaderEffect` + `ShaderInput*`).
        for effect in self.m().each(&element.shader_effects) {
            let effect_name = effect.id.as_ref().map_or(crate::library::SHADER_EFFECT, |id| id.text.as_str());
            let mut props = vec![
                property(parent_id, V::Uint(at)),
                property(keys.get("ComponentBase::namePropertyKey"), V::String(effect_name.to_owned())),
            ];
            if let crate::checked::ShaderGeometry::Grid { columns, rows } = effect.geometry {
                props.push(property(keys.get("ShaderEffectBase::geometryKindPropertyKey"), V::Uint(1)));
                props.push(property(keys.get("ShaderEffectBase::gridColumnsPropertyKey"), V::Uint(columns)));
                props.push(property(keys.get("ShaderEffectBase::gridRowsPropertyKey"), V::Uint(rows)));
            }
            let node = writing.push(keys.get("ShaderEffectBase"), props);
            writing.drew_shader_effect(node, &effect.path);
            for (attr_key, opt, prop_name, vkind) in [
                (SHADER_EFFECT_ENABLED_KEY, &effect.enabled, "ShaderEffectBase::enabledPropertyKey", ValueKind::Bool),
                (SHADER_EFFECT_MAX_SAMPLE_OFFSET_KEY, &effect.max_sample_offset, "ShaderEffectBase::maxSampleOffsetPropertyKey", ValueKind::Number),
                (SHADER_EFFECT_PAUSED_KEY, &effect.paused, "ShaderEffectBase::pausedPropertyKey", ValueKind::Bool),
                (SHADER_EFFECT_TIME_SCALE_KEY, &effect.time_scale, "ShaderEffectBase::timeScalePropertyKey", ValueKind::Number),
                (SHADER_EFFECT_RESOLUTION_SCALE_KEY, &effect.resolution_scale, "ShaderEffectBase::resolutionScalePropertyKey", ValueKind::Number),
            ] {
                if let Some(shown) = opt {
                    let prop_key = keys.get(prop_name);
                    if let Some(val) = look::shown_fixed(self.m(), shown).and_then(|v| vkind.written(&v)) {
                        writing.set(node, prop_key, record_value(val));
                    } else {
                        canvas_bound.push((attr_key, vec![(Target { local_id: node, property: prop_key, kind: vkind }, false)]));
                    }
                }
            }
            self.emit_shader_inputs(&mut writing, keys, parent_id, node, &effect.inputs, inherits, &mut canvas_bound, None);
        }
        // Native `model3d` (`Model3d`).
        if let Some(model) = &element.model3d
            && let crate::checked::Model3dSource::One(path) = &model.source
        {
            let model_name = element.scene_name();
            let model_name = if model_name.is_empty() { crate::library::MODEL3D } else { model_name };
            let mut props = vec![
                property(parent_id, V::Uint(at)),
                property(keys.get("ComponentBase::namePropertyKey"), V::String(model_name.to_owned())),
            ];
            if model.environment != 0 {
                props.push(property(keys.get("Model3dBase::environmentPresetPropertyKey"), V::Uint(model.environment)));
            }
            if model.tone_mapping != 0 {
                props.push(property(keys.get("Model3dBase::toneMappingPropertyKey"), V::Uint(model.tone_mapping)));
            }
            let node = writing.push(keys.get("Model3dBase"), props);
            graphics_drawn.model3d = Some(node);
            writing.drew_model3d(node, path);
            for (attr_key, opt, prop_name, vkind) in [
                (words::MODEL3D_YAW, &model.yaw, "Model3dBase::yawPropertyKey", ValueKind::Number),
                (words::MODEL3D_PITCH, &model.pitch, "Model3dBase::pitchPropertyKey", ValueKind::Number),
                (words::MODEL3D_DISTANCE, &model.distance, "Model3dBase::distancePropertyKey", ValueKind::Number),
                (words::MODEL3D_FOV, &model.fov, "Model3dBase::fovPropertyKey", ValueKind::Number),
                (words::MODEL3D_ORBIT, &model.orbit, "Model3dBase::orbitEnabledPropertyKey", ValueKind::Bool),
                (words::MODEL3D_AUTO_ROTATE, &model.auto_rotate, "Model3dBase::autoRotateSpeedPropertyKey", ValueKind::Number),
                (words::MODEL3D_EXPOSURE, &model.exposure, "Model3dBase::exposurePropertyKey", ValueKind::Number),
                (words::MODEL3D_CLIP, &model.clip, "Model3dBase::animationClipPropertyKey", ValueKind::Text),
                (words::MODEL3D_CLIP_TIME, &model.clip_time, "Model3dBase::animationTimePropertyKey", ValueKind::Number),
                (words::PAUSED, &model.paused, "Model3dBase::pausedPropertyKey", ValueKind::Bool),
                (words::MODEL3D_SHADOW, &model.shadow, "Model3dBase::shadowPropertyKey", ValueKind::Bool),
            ] {
                if let Some(shown) = opt {
                    let prop_key = keys.get(prop_name);
                    if let Some(val) = look::shown_fixed(self.m(), shown).and_then(|v| vkind.written(&v)) {
                        writing.set(node, prop_key, record_value(val));
                    } else {
                        canvas_bound.push((attr_key, vec![(Target { local_id: node, property: prop_key, kind: vkind }, false)]));
                    }
                }
            }
        }
        // Procedural Luau 3D scene (`Scene3d` + `Scene3dEventSlot` + `ScriptInput*`).
        if let Some(scene3d) = element.scene3d.as_deref() {
            let scene3d_name = element.scene_name();
            let scene3d_name = if scene3d_name.is_empty() { crate::library::SCENE3D } else { scene3d_name };
            let mut props = vec![
                property(parent_id, V::Uint(at)),
                property(keys.get("ComponentBase::namePropertyKey"), V::String(scene3d_name.to_owned())),
            ];
            if let Some(crate::checked::Scene3dEnvironment::Fixed(preset)) = scene3d.environment
                && preset != 0
            {
                props.push(property(keys.get("Scene3dBase::environmentPresetPropertyKey"), V::Uint(preset)));
            }
            if scene3d.tone_mapping != 0 {
                props.push(property(keys.get("Scene3dBase::toneMappingPropertyKey"), V::Uint(scene3d.tone_mapping)));
            }
            if scene3d.shadow != 0 {
                props.push(property(keys.get("Scene3dBase::shadowModePropertyKey"), V::Uint(scene3d.shadow)));
            }
            if scene3d.reduce_motion != 0 {
                props.push(property(keys.get("Scene3dBase::reduceMotionPolicyPropertyKey"), V::Uint(scene3d.reduce_motion)));
            }
            let node = writing.push(keys.get("Scene3dBase"), props);
            graphics_drawn.scene3d = Some(node);
            writing.drew_scene3d(node, scene3d);
            if matches!(scene3d.environment, Some(crate::checked::Scene3dEnvironment::Bound(_))) {
                canvas_bound.push((
                    words::MODEL3D_ENVIRONMENT,
                    vec![(
                        Target {
                            local_id: node,
                            property: keys.get("Scene3dBase::environmentPresetPropertyKey"),
                            kind: ValueKind::Unsigned,
                        },
                        false,
                    )],
                ));
            }
            for (attr_key, opt, prop_name, vkind) in [ // unmetered: fixed four scene3d settings
                (words::PAUSED, &scene3d.paused, "Scene3dBase::pausedPropertyKey", ValueKind::Bool),
                (words::SHADER_TIME_SCALE, &scene3d.time_scale, "Scene3dBase::timeScalePropertyKey", ValueKind::Number),
                (words::MODEL3D_EXPOSURE, &scene3d.exposure, "Scene3dBase::exposurePropertyKey", ValueKind::Number),
                (words::SHADER_RESOLUTION_SCALE, &scene3d.resolution_scale, "Scene3dBase::resolutionScalePropertyKey", ValueKind::Number),
            ] {
                if let Some(shown) = opt {
                    let prop_key = keys.get(prop_name);
                    if let Some(val) = look::shown_fixed(self.m(), shown).and_then(|v| vkind.written(&v)) {
                        writing.set(node, prop_key, record_value(val));
                    } else {
                        canvas_bound.push((attr_key, vec![(Target { local_id: node, property: prop_key, kind: vkind }, false)]));
                    }
                }
            }
            for ev in self.m().each(&scene3d.events) {
                writing.push(
                    keys.get("Scene3dEventSlotBase"),
                    vec![
                        property(parent_id, V::Uint(node)),
                        property(keys.get("ComponentBase::namePropertyKey"), V::String(ev.name.clone())),
                        property(keys.get("Scene3dEventSlotBase::payloadKindPropertyKey"), V::Uint(ev.kind.payload_kind())),
                    ],
                );
            }
            for input in self.m().each(&scene3d.inputs) {
                match &input.value {
                    crate::checked::Scene3dInputValue::Image(picture) => {
                        let input_node = writing.push(
                            keys.get("ScriptInputImageBase"),
                            vec![
                                property(parent_id, V::Uint(node)),
                                property(keys.get("ComponentBase::namePropertyKey"), V::String(input.name.text.clone())),
                            ],
                        );
                        writing.drew_canvas_image(input_node, picture);
                    }
                    crate::checked::Scene3dInputValue::Video(video) => {
                        let input_node = writing.push(
                            keys.get("ScriptInputVideoBase"),
                            vec![
                                property(parent_id, V::Uint(node)),
                                property(keys.get("ComponentBase::namePropertyKey"), V::String(input.name.text.clone())),
                            ],
                        );
                        writing.drew_canvas_video(input_node, video);
                    }
                    crate::checked::Scene3dInputValue::Model3d(path) => {
                        let input_node = writing.push(
                            keys.get("ScriptInputModel3dBase"),
                            vec![
                                property(parent_id, V::Uint(node)),
                                property(keys.get("ComponentBase::namePropertyKey"), V::String(input.name.text.clone())),
                            ],
                        );
                        writing.drew_script_model3d(input_node, path);
                    }
                    crate::checked::Scene3dInputValue::Material3d(path) => {
                        let input_node = writing.push(
                            keys.get("ScriptInputMaterial3dBase"),
                            vec![
                                property(parent_id, V::Uint(node)),
                                property(keys.get("ComponentBase::namePropertyKey"), V::String(input.name.text.clone())),
                            ],
                        );
                        writing.drew_script_material3d(input_node, path);
                    }
                    crate::checked::Scene3dInputValue::Value(_) => {
                        let (type_key_name, prop_key_name, value_kind) = match input.kind {
                            crate::checked::Scene3dInputKind::Number => (
                                "ScriptInputNumberBase",
                                "CustomPropertyNumberBase::propertyValuePropertyKey",
                                ValueKind::Number,
                            ),
                            crate::checked::Scene3dInputKind::Boolean => (
                                "ScriptInputBooleanBase",
                                "CustomPropertyBooleanBase::propertyValuePropertyKey",
                                ValueKind::Bool,
                            ),
                            crate::checked::Scene3dInputKind::String
                            | crate::checked::Scene3dInputKind::Audio => (
                                "ScriptInputStringBase",
                                "CustomPropertyStringBase::propertyValuePropertyKey",
                                ValueKind::Text,
                            ),
                            crate::checked::Scene3dInputKind::Color => (
                                "ScriptInputColorBase",
                                "CustomPropertyColorBase::propertyValuePropertyKey",
                                ValueKind::Color,
                            ),
                            crate::checked::Scene3dInputKind::Trigger => (
                                "ScriptInputTriggerBase",
                                "CustomPropertyTriggerBase::propertyValuePropertyKey",
                                ValueKind::Unsigned,
                            ),
                            crate::checked::Scene3dInputKind::Image
                            | crate::checked::Scene3dInputKind::Video
                            | crate::checked::Scene3dInputKind::Model3d
                            | crate::checked::Scene3dInputKind::Material3d => continue,
                        };
                        let prop_key = keys.get(prop_key_name);
                        let mut input_props = vec![
                            property(parent_id, V::Uint(node)),
                            property(keys.get("ComponentBase::namePropertyKey"), V::String(input.name.text.clone())),
                        ];
                        let fixed = look::scene3d_input_fixed(self.m(), &self.program.tokens, input, inherits);
                        if let Some(value) = fixed.as_ref().and_then(|value| value_kind.written(value)) {
                            input_props.push(property(prop_key, record_value(value)));
                        }
                        let input_node = writing.push(keys.get(type_key_name), input_props);
                        graphics_drawn.scene3d_inputs.insert(input.name.text.clone(), (input_node, input.kind));
                        if fixed.is_none() {
                            canvas_bound.push((
                                input.name.text.as_str(),
                                vec![(Target { local_id: input_node, property: prop_key, kind: value_kind }, false)],
                            ));
                        }
                    }
                }
            }
            // Auto-emit missing `ScriptInput*` child records for `scene3d`
            // inputs keyed solely in `keyframes`.
            let name_key = keys.get("ComponentBase::namePropertyKey");
            for join in self.m().each(&element.graphics_keys) {
                for frame in self.m().each(&join.frames) {
                    for key in self.m().each(&frame.keys) {
                        let crate::checked::GraphicsKeyTarget::Scene3dInput { name, kind } = &key.target else {
                            continue;
                        };
                        if graphics_drawn.scene3d_inputs.contains_key(name.as_str()) {
                            continue;
                        }
                        let type_key = match kind {
                            crate::checked::Scene3dInputKind::Number => keys.get("ScriptInputNumberBase"),
                            crate::checked::Scene3dInputKind::Color => keys.get("ScriptInputColorBase"),
                            _ => continue,
                        };
                        let input_node = writing.push(
                            type_key,
                            vec![
                                property(parent_id, V::Uint(node)),
                                property(name_key, V::String(name.clone())),
                            ],
                        );
                        graphics_drawn.scene3d_inputs.insert(name.clone(), (input_node, *kind));
                    }
                }
            }
            // Carry Luau-only `scene:model(...)` / `scene:material(...)` / `scene:image(...)`
            // dependencies in the element's plan object table as unnamed dependency slots
            // so plan-only consumers (`primer-web-dom` manifests) bundle them alongside
            // explicit `ScriptInput*` bindings while the runtime ignores unnamed slots.
            let mut covered_models = std::collections::BTreeSet::<&str>::new();
            let mut covered_materials = std::collections::BTreeSet::<&str>::new();
            let mut covered_images = std::collections::BTreeSet::<&str>::new();
            for input in self.m().each(&scene3d.inputs) {
                match &input.value {
                    crate::checked::Scene3dInputValue::Model3d(p) => {
                        covered_models.insert(p.as_str());
                    }
                    crate::checked::Scene3dInputValue::Material3d(p) => {
                        covered_materials.insert(p.as_str());
                    }
                    crate::checked::Scene3dInputValue::Image(pic) => {
                        covered_images.insert(pic.path.as_str());
                    }
                    _ => {}
                }
            }
            for model_path in self.m().each(scene3d.models.iter()) {
                if covered_models.insert(model_path.as_str()) {
                    let dep_node = writing.push(
                        keys.get("ScriptInputModel3dBase"),
                        vec![property(parent_id, V::Uint(node))],
                    );
                    writing.drew_script_model3d(dep_node, model_path);
                }
            }
            for mat_path in self.m().each(scene3d.materials.iter()) {
                if covered_materials.insert(mat_path.as_str()) {
                    let dep_node = writing.push(
                        keys.get("ScriptInputMaterial3dBase"),
                        vec![property(parent_id, V::Uint(node))],
                    );
                    writing.drew_script_material3d(dep_node, mat_path);
                }
            }
            for picture in self.m().each(&scene3d.images) {
                if covered_images.insert(picture.path.as_str()) {
                    let dep_node = writing.push(
                        keys.get("ScriptInputImageBase"),
                        vec![property(parent_id, V::Uint(node))],
                    );
                    writing.drew_canvas_image(dep_node, picture);
                }
            }
        }
        // App-profile (`profile = "app"`) metadata: escape hatch, native popover/invoker
        // attributes on `Layout`, optional host module marker child (`TYPE_HOST_MODULE`),
        // and `TYPE_DATA_ATTR` children for static/reactive `data-*` and module props.
        {
            use primer_plan::property::app_keys;
            if matches!(
                tag,
                words::INPUT | words::BUTTON | words::TOGGLE | words::SLIDER | words::SELECT
            ) {
                writing.set(at, app_keys::PROP_CONTROL_FOCUSABLE, V::Bool(true));
            }
            if element.focus.is_some() {
                control_bound.push((
                    primer_plan::FOCUS_KEY,
                    vec![(
                        Target {
                            local_id: at,
                            property: app_keys::PROP_CONTROL_FOCUS,
                            kind: ValueKind::Bool,
                        },
                        false,
                    )],
                ));
            }
            if let Some(ov) = &element.overlay {
                writing.set(at, app_keys::PROP_OVERLAY_PLACEMENT, V::Uint(ov.placement.as_u32()));
                writing.set(at, app_keys::PROP_OVERLAY_OFFSET, V::Double(ov.offset));
                writing.set(at, app_keys::PROP_OVERLAY_FLIP, V::Bool(ov.flip));
                writing.set(at, app_keys::PROP_OVERLAY_TRAP_FOCUS, V::Bool(ov.trap_focus));
                writing.set(at, app_keys::PROP_OVERLAY_HAS_DISMISS, V::Bool(ov.dismiss.is_some()));
            }
        }
        if let Some(app) = element.app.as_deref() {
            use primer_plan::property::app_keys;
            if let Some(hatch) = &app.hatch {
                writing.set(layout, app_keys::PROP_HATCH_NAME, V::String(hatch.clone()));
            }
            if let Some(popover) = &app.popover {
                writing.set(layout, app_keys::PROP_POPOVER_MODE, V::String(popover.clone()));
            }
            if let Some(target) = &app.popover_target {
                writing.set(layout, app_keys::PROP_POPOVER_TARGET, V::String(target.clone()));
            }
            if let Some(command_for) = &app.command_for {
                writing.set(layout, app_keys::PROP_COMMAND_FOR, V::String(command_for.clone()));
            }
            if let Some(command) = &app.command {
                writing.set(layout, app_keys::PROP_COMMAND_NAME, V::String(command.clone()));
            }
            if let Some(tag_name) = &app.host_module_tag {
                let mut props = vec![
                    property(parent_id, V::Uint(at)),
                    property(app_keys::PROP_HOST_MODULE_TAG, V::String(tag_name.clone())),
                ];
                if app.host_module_is_widget {
                    props.push(property(
                        app_keys::PROP_HOST_MODULE_KIND,
                        V::Uint(app_keys::HOST_MODULE_KIND_LIBRARY_WIDGET),
                    ));
                }
                writing.push(app_keys::TYPE_HOST_MODULE, props);
            }
            for attr in self.m().each(&app.data_attrs) {
                let mut props = vec![
                    property(parent_id, V::Uint(at)),
                    property(app_keys::PROP_DATA_ATTR_NAME, V::String(attr.name.text.clone())),
                    property(app_keys::PROP_DATA_ATTR_KIND, V::Uint(attr.kind_tag)),
                ];
                let fixed = look::app_data_attr_fixed(self.m(), attr);
                let is_fixed = fixed.is_some();
                if let Some(val) = fixed {
                    props.push(property(app_keys::PROP_DATA_ATTR_VALUE, record_value(val)));
                }
                let node = writing.push(app_keys::TYPE_DATA_ATTR, props);
                if !is_fixed {
                    canvas_bound.push((
                        attr.binding_key.as_str(),
                        vec![(Target { local_id: node, property: app_keys::PROP_DATA_ATTR_VALUE, kind: attr.kind }, false)],
                    ));
                }
            }
        }
        // A `symbol`'s icon, under its box ([`Self::symbol_records`]).
        let paints = element.symbol.as_ref().map(|symbol| Self::symbol_records(&mut writing, keys, at, symbol));
        // An `svg`'s drawing, under its box ([`Self::svg_records`]).
        // The color a paint left to `currentColor` rests at, where a key
        // reaches it: the element's own `color`, when it is written out.
        let current = element.svg.as_ref().and_then(|_| inherits.own.written(self.m())).and_then(|value| match ValueKind::Color.written(&value) {
            Some(Written::Color(color)) => Some(color),
            _ => None,
        });
        let mut parted = None;
        let paints = paints.or_else(|| {
            element.svg.as_ref().map(|svg| {
                let (paints, records) = Self::svg_records(&mut writing, keys, at, svg, current);
                parted = Some(records);
                paints
            })
        });
        // Declarative `shader-paint` (`ShaderPaint` + `ShaderInput*`).
        // On a `text` element, parent directly under `TextBase` so `nux-engine`
        // shades its glyphs with per-glyph `NuxPaint` metadata; on an `svg`
        // element, parent under emitted `ShapeBase` nodes (restricted to
        // stroked shapes when the paint reads `p.stroke_uv` so fill-only
        // geometry never gets a synthesized stroke ribbon); otherwise parent
        // under the element's box (`at`).
        if let Some(paint) = &element.shader_paint {
            let paint_name = paint.id.as_ref().map_or(crate::library::SHADER_PAINT, |id| id.text.as_str());
            let paint_owners: Vec<u32> = if element.tag.text == words::TEXT {
                vec![text.as_ref().map(|(_, texted)| texted.text).or(paragraph_text).unwrap_or(at)]
            } else if let Some(records) = parted.as_ref().filter(|records| !records.shape_nodes.is_empty()) {
                if paint.uses_stroke_uv {
                    self.m().each(&records.shape_nodes).filter_map(|&(shape, has_stroke)| has_stroke.then_some(shape)).collect()
                } else {
                    self.m().each(&records.shape_nodes).map(|&(shape, _)| shape).collect()
                }
            } else {
                vec![at]
            };
            for paint_owner in self.m().each(paint_owners) {
                let node = writing.push(
                    keys.get("ShaderPaintBase"),
                    vec![
                        property(parent_id, V::Uint(paint_owner)),
                        property(keys.get("ComponentBase::namePropertyKey"), V::String(paint_name.to_owned())),
                    ],
                );
                writing.drew_shader_paint(node, &paint.path);
                for (attr_key, opt, prop_name, vkind) in [
                    (SHADER_PAINT_OPACITY_KEY, &paint.opacity, "ShaderPaintBase::opacityPropertyKey", ValueKind::Number),
                    (SHADER_PAINT_PAUSED_KEY, &paint.paused, "ShaderPaintBase::pausedPropertyKey", ValueKind::Bool),
                    (SHADER_PAINT_TIME_SCALE_KEY, &paint.time_scale, "ShaderPaintBase::timeScalePropertyKey", ValueKind::Number),
                ] {
                    if let Some(shown) = opt {
                        let prop_key = keys.get(prop_name);
                        if let Some(val) = look::shown_fixed(self.m(), shown).and_then(|v| vkind.written(&v)) {
                            writing.set(node, prop_key, record_value(val));
                        } else {
                            self.push_bound(
                                &mut canvas_bound,
                                attr_key,
                                (Target { local_id: node, property: prop_key, kind: vkind }, false),
                            );
                        }
                    }
                }
                self.emit_shader_inputs(&mut writing, keys, parent_id, node, &paint.inputs, inherits, &mut canvas_bound, None);
            }
        }
        let mut records = None;
        if let Some(input) = &element.input {
            let drawn_records = self.input_field(&mut writing, keys, element, input, at, made_at.is_some())?;
            records = Some(drawn_records);
            if made_at.is_none() {
                if let Some(object) = object {
                    self.meter.charge(super::code::find(board.field_of.len(), 1));
                    board.field_of.insert(object, FieldAddress { object, field: drawn_records.field.text, placeholder: drawn_records.hint.map(|(texted, _, _)| texted.text) });
                }
                board.fields.push((drawn_records.field.text, input.change.is_some(), input.submit.is_some()));
            }
        }
        let texted = text.map(|(_, texted)| texted).or(records.map(|records| records.field)).or(control_texted);
        // unmetered: an element's attributes, each read once
        let hint_colored = element.attributes.iter().any(|attribute| attribute.name.text == words::PLACEHOLDER_COLOR);
        let drawn = Drawn {
            at,
            layout,
            content_layout: content_layout_local,
            background,
            shadow,
            box_filter,
            border,
            text: texted,
            paragraph: paragraph_text,
            run: false,
            field: records.is_some(),
            hint: records.and_then(|records| records.hint).map(|(texted, _, _)| texted),
            hint_colored,
            marks: records.map(|records| (records.caret, records.selection)),
            paints,
        };
        let read = semantics::read(element);
        let Some(heard) = viewed.heard.row(place) else {
            return Err(self.fault("an element of the view with no reading worked out"));
        };
        // A made component whose placed site may hide it from a screen reader
        // needs a `SemanticDataBase` child under each root box (both static
        // roots and top-level `if`/`match` arm roots) so site constants,
        // targets, or the synthetic `inherited.hidden` prop can hide it.
        let is_component_root = matches!(made_at, Some(MadeAt::Top { holder, .. }) if holder == ObjectId(0))
            || (matches!(made_at, Some(MadeAt::Arm(_))) && board.made_above.is_none() && parent == board.top);
        let mut read_bound = self.semantic_records(&mut writing, keys, viewed, element, &read, heard, drawn, is_component_root && board.inherited_hidden)?;
        if board.needs_root_semantic && read.record.is_none() && is_component_root {
            let record = writing.push(keys.get("SemanticDataBase"), vec![property(parent_id, V::Uint(at))]);
            if board.inherited_hidden {
                let hidden_key = keys.get("SemanticDataBase::isHiddenPropertyKey");
                read_bound.push((semantics::HIDDEN_KEY, vec![(Target { local_id: record, property: hidden_key, kind: ValueKind::Bool }, false)]));
            }
        }
        if is_component_root && board.inherited_stack {
            let pos_key = keys.get("LayoutCssStyleBase::positionPropertyKey");
            read_bound.push((super::INHERITED_STACK_KEY, vec![(Target { local_id: layout, property: pos_key, kind: ValueKind::Unsigned }, false)]));
        }
        let element_static_shared = element.shared_element.as_ref().and_then(moves::static_shared_key);
        let element_dynamic_shared = element.shared_element.as_ref().is_some_and(moves::is_dynamic_shared_key);
        let element_suppressed_flight = board.inherited_suppress_flight && element_static_shared.and_then(|s| board.flight_key(s)).is_some();
        let element_flight_key = element_static_shared.map(primer_plan::property::flight_key_hash);
        if element_suppressed_flight {
            let flight_key = keys.get("LayoutCssStyleBase::flightKeyPropertyKey");
            read_bound.push((super::INHERITED_FLIGHT_KEY, vec![(Target { local_id: layout, property: flight_key, kind: ValueKind::Unsigned }, false)]));
        } else if element_dynamic_shared {
            let flight_key = keys.get("LayoutCssStyleBase::flightKeyPropertyKey");
            read_bound.push((words::SHARED_ELEMENT, vec![(Target { local_id: layout, property: flight_key, kind: ValueKind::FlightKey }, false)]));
        }
        // The engine's copy of a field, hidden while the host places the
        // platform's own: its words, its placeholder and its focus. A focus
        // a `disabled=` the machine works out also refuses is its own
        // binding, so that `disabled`'s writes only the record's state,
        // which the host reads for the platform's field; one written out
        // as disabled is refused in the record already.
        if let Some(records) = records {
            let is_platform_input = element.input.as_ref().is_none_or(|i| i.appearance == primer_plan::field::Appearance::Platform);
            let focus = (Target { local_id: records.focus, property: keys.get("FocusDataBase::focusFlagsPropertyKey"), kind: ValueKind::FocusFlags }, false);
            if read_bound.iter().any(|(key, _)| *key == words::DISABLED) { // unmetered: seven at most
                read_bound.push((FIELD_FOCUS_KEY, vec![focus]));
            }
            if is_platform_input {
                let mut platform = Vec::new();
                if !self.m().each(&read_bound).any(|(key, _)| *key == words::DISABLED) && !written_disabled(self.m(), element) {
                    platform.push(focus);
                }
                let opacity = keys.get("WorldTransformComponentBase::opacityPropertyKey");
                platform.push((Target { local_id: records.words, property: opacity, kind: ValueKind::PlatformOpacity }, false));
                if let Some((_, _, holder)) = records.hint {
                    let display = keys.get("LayoutCssStyleBase::displayPropertyKey");
                    platform.push((Target { local_id: holder, property: display, kind: ValueKind::PlatformDisplay }, false));
                }
                read_bound.push((PLATFORM_KEY, platform));
            }
        }
        if !control_bound.is_empty() {
            read_bound.extend(self.m().each(control_bound));
        }

        if !picture_choice_bound.is_empty() {
            read_bound.extend(self.m().each(picture_choice_bound));
        }
        if let Some(bound) = runtime_picture_bound {
            read_bound.push(bound);
        }
        if !video_bound.is_empty() {
            read_bound.extend(self.m().each(video_bound));
        }

        let (follows, sized, mut bound, uneased) = self.write_looks(&mut writing, board, keys, viewed, element, above, scrolls, drawn, inherits, looks, &gradient, made_at.is_some())?;
        // Each property of a record the machine writes: an animation
        // reads no resting value back from these ([`motion`]).
        let mut worked: Vec<Target> = self
            .m()
            .each(bound.iter().chain(&read_bound).map(|(_, targets)| targets).chain(follows.iter().map(|(_, targets)| targets)).chain(sized.iter().map(|(_, targets)| targets)))
            .flat_map(|targets| self.m().each(targets).map(|(target, _)| *target))
            .collect();
        // Each text and border that follows a `color` the machine works
        // out is one more target of its address: its own, written below,
        // or one above it, written already ([`element::Bound::Color`]).
        let mut bindings: Vec<(element::Bound<'p>, Vec<(Target, bool)>)> = Vec::new();
        for (source, targets) in self.m().each(follows) {
            if source == look::ColorSource::Element(place) {
                let Some((_, own)) = bound.iter_mut().find(|(name, _)| *name == "color") else { // unmetered: one for each property it gives
                    return Err(self.fault("a border that follows a `color` with no address"));
                };
                own.extend(targets); // unmetered: one border's target, charged as it was written
                continue;
            }
            bindings.push((element::Bound::Color(source), targets));
        }
        // A text with no size targets the component's unconditional `1rem`
        // sizer binding ([`element::Bound::Size`]).
        if let Some((_, targets)) = sized {
            bindings.push((element::Bound::Size, targets));
        }
        // Each bound key, in the order of its address.
        bound.extend(canvas_bound); // unmetered: one for each dynamic canvas input, charged above
        bound.extend(read_bound); // unmetered: seven at most
        if let (true, Some((run, _))) = (content_bound, text) {
            let property = keys.get("TextValueRunBase::textPropertyKey");
            bound.insert(0, (words::CONTENT_KEY, vec![(Target { local_id: run, property, kind: ValueKind::Text }, false)]));
        }
        if let Some(records) = records {
            let property = keys.get("TextInputBase::textPropertyKey");
            let mut targets = vec![(Target { local_id: records.field.text, property, kind: ValueKind::Text }, false)];
            // The text a screen reader reads, when its record has one
            // ([`Self::semantic_records`]).
            if let Some(read) = bound.iter().position(|(name, _)| *name == primer_plan::property::words::VALUE) { // unmetered: seven at most
                targets.extend(bound.remove(read).1); // unmetered: one target
            }
            bound.insert(0, (primer_plan::property::words::VALUE, targets));
        }
        if let Some((_, run, _)) = records.and_then(|records| records.hint) {
            let property = keys.get("TextValueRunBase::textPropertyKey");
            bound.insert(0, (words::PLACEHOLDER, vec![(Target { local_id: run, property, kind: ValueKind::Text }, false)]));
        }
        bindings.extend(self.m().each(bound).map(|(name, targets)| (element::Bound::Key(name), targets)));
        // What it holds is inside it when it is a side.
        let around = made_at.is_none() && side && object.is_some();
        // A paragraph's runs live inside its one `TextBase`, in written
        // order, each with its own style, color and optional press.
        let mut paragraph_runs = Vec::new();
        let mut run_objects = Vec::new();
        if let Some(shows) = paragraph_text {
            if around {
                board.sides_around.push(at);
            }
            let decoration_keyed = has(words::TEXT_DECORATION).keyed;
            for child in self.m().each(&element.children) {
                if let ViewNode::Element(run) = child {
                    let run_text = self.drawn_run(
                        &mut writing,
                        board,
                        keys,
                        viewed,
                        run,
                        shows,
                        base,
                        decoration_keyed,
                        &mut bindings,
                        &mut worked,
                        made_at.is_some().then_some(&mut run_objects),
                    )?;
                    paragraph_runs.push(run_text);
                }
            }
            if around {
                board.sides_around.pop();
            }
        }
        // Its flight key, when it flies, in its layout record (unless bound via
        // `inherited.suppress_flight` or dynamically bound via `shared-element=`).
        let flight = (!element_suppressed_flight).then_some(element_flight_key).flatten().map(|key| (layout, key));

        let scroll_pos = scroll_constraint_local.and_then(|constraint| writing.position(constraint));
        let drag_pos = drag_source.and_then(|drag| writing.position(drag));
        // The element whole: its description, written into the artboard.
        let (description, written) = match writing.close(keys, flight, bindings) {
            Ok(closed) => closed,
            Err(detail) => return Err(self.fault(detail)),
        };
        if let Some(made_at) = made_at {
            let content_object = match content_object {
                Some(oid) => {
                    let Some(pos) = scroll_content_local.and_then(|local| local.checked_sub(base)) else {
                        return Err(self.fault("a scroll content box outside its element"));
                    };
                    Some((pos, oid))
                }
                None => None,
            };
            let made_idx = board.made.len();
            if let Some(static_key) = element_static_shared {
                self.meter.charge(static_key.len());
                let key_str = self.b.string(static_key);
                let meta = moves::element_shared_meta(self.m(), self.program, element);
                board.pending_shared_elements.push(PendingSharedElement {
                    component: viewed.component,
                    target: PendingSharedTarget::Made(made_idx),
                    key: PendingSharedKey::Static(key_str),
                    meta,
                });
            } else if element_dynamic_shared {
                let Some(oid) = object else {
                    return Err(self.fault("a made element with dynamic `shared-element=` has no object"));
                };
                let meta = moves::element_shared_meta(self.m(), self.program, element);
                board.pending_shared_elements.push(PendingSharedElement {
                    component: viewed.component,
                    target: PendingSharedTarget::Made(made_idx),
                    key: PendingSharedKey::Bound(oid),
                    meta,
                });
            }
            if let Some(position) = scroll_pos {
                board.made_follow_sources.insert(element.span, (made_idx, u32::try_from(position).unwrap_or(u32::MAX)));
            }
            if let Some(position) = drag_pos {
                board.made_follow_sources.insert(element.span, (made_idx, u32::try_from(position).unwrap_or(u32::MAX)));
            }
            let arm = self.made_arm(board, made_at);
            self.animated_made(board, keys, viewed, element, made_idx, arm, base, &description, drawn, &graphics_drawn, &paragraph_runs, object, inherits, &worked)?;
            if !element.graphics_keys.is_empty() {
                self.graphics_joins_animated_made(board, keys, viewed, element, made_idx, base, &description, drawn, &graphics_drawn, &paragraph_runs, inherits, &worked)?;
            }
            if !tagged.is_empty() {
                self.tags_animated_made(board, element, &tagged, made_idx, base)?;
            }
            let part_objects = if let (Some(svg), Some(records)) = (&element.svg, &parted) {
                self.parts_animated_made(board, keys, viewed, element, svg, records, made_idx, arm, base, current, inherits)?
            } else {
                Vec::new()
            };
            let (exit_motion, mut exit_joined) = self.made_exit(board, keys, viewed, element, drawn, &graphics_drawn, &description, base, parted.as_ref(), current, inherits, &worked)?;
            if !element.graphics_keys.is_empty() {
                self.graphics_joins_exit_made(board, keys, viewed, element, drawn, &graphics_drawn, &description, base, inherits, &worked, &mut exit_joined)?;
            }
            if !tagged.is_empty() {
                self.tags_exit_made(element, &tagged, base, &mut exit_joined)?;
            }
            if let (Some(svg), Some(records)) = (&element.svg, &parted) {
                self.parts_exit_made(keys, viewed, svg, records, made_idx, base, current, inherits, &mut exit_joined)?;
            }
            return self.drawn_made(
                board,
                keys,
                viewed,
                Made {
                    component: viewed.component,
                    decl: Some(element),
                    at: made_at,
                    parent,
                    made_parent: board.made_above,
                    object,
                    run_objects,
                    text_object: made_text_object,
                    content_object,
                    part_objects,
                    base,
                    description,
                    bound: Vec::new(),
                    exit_motion,
                    exit_joined,
                    root_transitions: Vec::new(),
                    site_transitions: BTreeMap::new(),
                },
                place,
                inherits,
                &uneased,
                holder,
            );
        }
        board.written = board.written.saturating_add(written);
        let placed = self.written_element(board, keys, parent, description)?;

        // Its animation, written once the artboard's records are.
        self.animated(board, keys, viewed, element, drawn, &graphics_drawn, &paragraph_runs, object, inherits, &worked)?;
        if !element.graphics_keys.is_empty() {
            self.graphics_joins_animated(board, keys, viewed, element, drawn, &graphics_drawn, &paragraph_runs, inherits, &worked)?;
        }
        if !tagged.is_empty() {
            self.tags_animated(board, element, &tagged)?;
        }
        // Its drawing's: each part's, and the paints the `svg`'s own keys.
        if let (Some(svg), Some(records)) = (&element.svg, &parted) {
            self.parts_animated(board, keys, viewed, element, svg, records, current, inherits)?;
        }

        // The address of each bound key and each color or size follower,
        // in order: a paragraph's `color` is registered before its runs'
        // followers, and the first run's `font-size` before later runs'.
        let bindings = board.placed.get(placed).map(element::Placed::bindings).unwrap_or_default();
        let transitions = transitions_of(self.m(), &element.attributes);
        let mut own_color_eased: Option<(look::ColorSource, &'p Eased, words::Reduced)> = None;
        for (to, targets) in self.m().each(bindings) {
            match to {
                element::Bound::Color(source) => {
                    let address = match source {
                        look::ColorSource::Element(source) => {
                            self.meter.charge(super::code::find(board.inked.len(), 1));
                            let Some(address) = board.inked.get(&source).copied().filter(|address| *address < board.properties.len()) else {
                                return Err(self.fault("a color that follows a `color` with no address"));
                            };
                            address
                        }
                        look::ColorSource::Inherited => match board.inherited_ink {
                            Some(address) => address,
                            None => {
                                let Some(object) = viewed.file_ink else {
                                    return Err(self.fault("a color that follows an inherited `color` with no address"));
                                };
                                let key = self.known("color")?;
                                let address = board.properties.len();
                                board.properties.push(PropertyAddress { object, key, targets: Vec::new() });
                                board.inherited_ink = Some(address);
                                address
                            }
                        },
                    };
                    let rows = board.follow(address, targets, at);
                    board.follows_eased(transitions, "color", Some(source), address, rows);
                }
                element::Bound::Size => {
                    let address = match board.sized {
                        Some(address) => address,
                        None => {
                            let Some(object) = viewed.file_sizer else {
                                return Err(self.fault("a text with no size and no address of the view's text size"));
                            };
                            let key = self.known(look::TEXT_SIZE)?;
                            let address = board.properties.len();
                            board.properties.push(PropertyAddress { object, key, targets: Vec::new() });
                            board.sized = Some(address);
                            address
                        }
                    };
                    let rows = board.follow(address, targets, at);
                    board.follows_eased(transitions, look::TEXT_SIZE, None, address, rows);
                }
                element::Bound::Key(name) => {
                    let Some(object) = object else { continue };
                    let key = self.known(name)?;
                    let address = board.properties.len();
                    // unmetered: at most the few length or line-height attributes of one element
                    let eased = if uneased.contains(&name) { None } else { board.eases(transitions, name, Eases::Rows { address, from: 0, to: targets.len() }) };
                    if name == "color" {
                        self.meter.charge(super::code::find(board.inked.len(), 1));
                        board.inked.insert(place, address);
                        own_color_eased = eased.map(|(eased, reduced)| (look::ColorSource::Element(place), eased, reduced));
                    }
                    for (pos, (_, styled)) in self.m().each(targets.iter().enumerate()) {
                        if *styled {
                            board.restyled.push((address, pos, at));
                        }
                    }
                    let targets = self.m().each(targets).map(|(target, _)| target).collect();
                    board.properties.push(PropertyAddress { object, key, targets });
                }
                element::Bound::Run { place: run_place, object: run_object, key: name } => {
                    let key = self.known(name)?;
                    let address = board.properties.len();
                    if name == "color" {
                        self.meter.charge(super::code::find(board.inked.len(), 1));
                        board.inked.insert(run_place, address);
                    }
                    let targets = self.m().each(targets).map(|(target, _)| target).collect();
                    board.properties.push(PropertyAddress { object: run_object, key, targets });
                }
            }
        }

        // A swipeable element springs back by its own `PropertyTransition` on
        // its drag axis (`NodeBase::xPropertyKey` or `NodeBase::yPropertyKey`),
        // even when `translate` is not bound.
        if made_at.is_none() && (element.swiperight.is_some() || element.swipeleft.is_some() || element.swipeup.is_some() || element.swipedown.is_some()) {
            let is_y = element.swipeup.is_some()
                || element.swipedown.is_some()
                || matches!(element.drag_timeline.as_ref().map(|t| t.axis), Some(crate::checked::FollowAxis::Y));
            let axis_key = if is_y { keys.get("NodeBase::yPropertyKey") } else { keys.get("NodeBase::xPropertyKey") };
            board.eases(
                transitions,
                words::TRANSLATE,
                Eases::Target(Target { local_id: at, property: axis_key, kind: ValueKind::Number }),
            );
        }
        // The `color` transition inherited by children: a new `color` here
        // starts its own chain (with its own transition, or none); otherwise
        // an intermediate `transition` covering `color` overrides any above
        // it up to the `color` source.
        let sets_color = self.m().each(&element.attributes).any(|attribute| attribute.name.text == "color");
        let next_color_eased = if sets_color {
            own_color_eased
        } else if let Ink::Worked(source) = inherits.own {
            transitions
                .and_then(|transitions| Eased::of(transitions, "color"))
                .and_then(|eased| words::eased("color").map(|reduced| (source, eased, reduced)))
                .or_else(|| board.color_eased.filter(|&(active, _, _)| active == source))
        } else {
            None
        };
        let prev_color_eased = core::mem::replace(&mut board.color_eased, next_color_eased);
        if around {
            board.sides_around.push(at);
        }
        Ok(DrawnChildren::Element { holder, around, prev_color_eased })
    }

    /// An element made with its instance, its description `made` whole:
    /// the binding each of its bound properties is a target of, its own
    /// key's, the `color` it follows or the view's text size
    /// ([`element::Bound`]), each named by its object and key; each
    /// transition's parentless interpolator and child `PropertyTransition`
    /// appended after its layout styles; then leaves what it holds for
    /// [`Self::drawn`] to draw under `holder`. Nothing of it is in the
    /// artboard, and nothing addresses it there: the plan's element rows hold
    /// it ([`Self::made_rows`]).
    #[allow(clippy::too_many_arguments)]
    fn drawn_made(
        &mut self,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        mut made: Made<'p>,
        place: usize,
        inherits: look::Inherits<'_>,
        uneased: &[&'p str],
        holder: u32,
    ) -> Result<DrawnChildren<'p>, super::Stop> {
        let Some(decl) = made.decl else {
            return Err(self.fault("a made element with no declaration"));
        };
        let object_at = |place: usize| viewed.objects.get(place).copied().flatten();
        let transitions = transitions_of(self.m(), &decl.attributes);
        let mut own_color_eased: Option<(look::ColorSource, &'p Eased, words::Reduced)> = None;
        let mut eased_targets: Vec<(element::Aim, &'p Eased, words::Reduced, bool)> = Vec::new();
        for binding in self.m().each(&made.description.bindings) {
            let (object, key, eased, placed_by_use) = match binding.to {
                element::Bound::Key(key) => {
                    // unmetered: at most the few length or line-height attributes of one element
                    let eased = if uneased.contains(&key) {
                        None
                    } else {
                        transitions
                            .and_then(|transitions| Eased::of(transitions, key))
                            .and_then(|eased| words::eased(key).map(|reduced| (eased, reduced)))
                    };
                    if key == "color" {
                        own_color_eased = eased.map(|(eased, reduced)| (look::ColorSource::Element(place), eased, reduced));
                    }
                    (made.object, key, eased, look::placed_by_use(key))
                }
                element::Bound::Color(source) => {
                    let eased = transitions
                        .and_then(|transitions| Eased::of(transitions, "color"))
                        .and_then(|eased| words::eased("color").map(|reduced| (eased, reduced)))
                        .or_else(|| {
                            board
                                .color_eased
                                .filter(|&(active, _, _)| active == source)
                                .map(|(_, eased, reduced)| (eased, reduced))
                        });
                    let object = match source {
                        look::ColorSource::Element(source) => object_at(source),
                        look::ColorSource::Inherited => Some(ObjectId(0)),
                    };
                    (object, "color", eased, false)
                }
                element::Bound::Size => {
                    let eased = transitions
                        .and_then(|transitions| Eased::of(transitions, look::TEXT_SIZE))
                        .and_then(|eased| words::eased(look::TEXT_SIZE).map(|reduced| (eased, reduced)));
                    (Some(ObjectId(0)), look::TEXT_SIZE, eased, false)
                }
                element::Bound::Run { object, key, .. } => (Some(object), key, None, false),
            };
            let Some(object) = object else {
                return Err(self.fault("a binding of an element made with its instance with no object"));
            };
            for aim in self.m().each(&binding.targets) {
                made.bound.push((object, key, *aim));
                if let Some((eased, reduced)) = eased {
                    eased_targets.push((*aim, eased, reduced, placed_by_use));
                }
            }
        }
        // A swipeable element springs back by its own `PropertyTransition` on
        // its drag axis (`NodeBase::xPropertyKey` or `NodeBase::yPropertyKey`),
        // even when `translate` is not bound.
        if (decl.swiperight.is_some() || decl.swipeleft.is_some() || decl.swipeup.is_some() || decl.swipedown.is_some())
            && let Some(eased) = transitions.and_then(|transitions| Eased::of(transitions, words::TRANSLATE))
            && let Some(reduced) = words::eased(words::TRANSLATE)
        {
            let is_y = decl.swipeup.is_some()
                || decl.swipedown.is_some()
                || matches!(decl.drag_timeline.as_ref().map(|t| t.axis), Some(crate::checked::FollowAxis::Y));
            let axis_key = if is_y { keys.get("NodeBase::yPropertyKey") } else { keys.get("NodeBase::xPropertyKey") };
            eased_targets.push((element::Aim { position: 0, property: axis_key, kind: ValueKind::Number }, eased, reduced, false));
        }
        // Append each parentless interpolator (deduplicated by `EaseKey`) and
        // child `PropertyTransition` after `made.description.styles` so every
        // target position and interpolator position sits earlier than the
        // transition referencing it, without shifting any earlier object index.
        let is_single_root = matches!(made.at, MadeAt::Top { holder, .. } if holder == ObjectId(0))
            && alone(&viewed.decl.view).is_some_and(|root| core::ptr::eq(root, decl));
        let mut interp_by_ease: BTreeMap<EaseKey, usize> = BTreeMap::new();
        let mut done: BTreeSet<(usize, u16)> = BTreeSet::new();
        let end_event = if decl.transitionend.is_some() {
            made.object.map(motion::transition_ended_event)
        } else {
            None
        };
        for (aim, eased, reduced, placed_by_use) in self.m().each(eased_targets) {
            self.meter.charge(super::code::find(done.len(), 1));
            if !eases_kind(aim.kind) || !done.insert((aim.position, aim.property)) {
                continue;
            }
            let ease_key = EaseKey::of(eased.ease);
            self.meter.charge(super::code::find(interp_by_ease.len(), 1));
            let interpolator = if let Some(&pos) = interp_by_ease.get(&ease_key) {
                Some(pos)
            } else if let Some(object) = self.made_interpolator(keys, eased.ease) {
                let pos = made.description.objects.len();
                made.description.objects.push(object);
                interp_by_ease.insert(ease_key, pos);
                Some(pos)
            } else {
                None
            };
            let pt_pos = made.description.objects.len();
            made.description.objects.push(self.made_property_transition(
                keys,
                aim.position,
                Some(aim.property),
                eased,
                reduced,
                interpolator,
                end_event.clone(),
            ));
            if is_single_root {
                made.root_transitions.push(RootTransition {
                    target_pos: u32::try_from(aim.position).unwrap_or(u32::MAX),
                    prop_key: aim.property,
                    pt_pos: u32::try_from(pt_pos).unwrap_or(u32::MAX),
                    placed_by_use,
                });
            }
        }
        if is_single_root && !board.site_transition_specs.is_empty() {
            let Some(layout_pos) = made.description.layout_position(keys, self.m()) else {
                return Err(self.fault("a made component's root element has no layout record"));
            };
            let specs = core::mem::take(&mut board.site_transition_specs);
            for (key, eased, reduced) in self.m().each(specs) {
                let target_pos = if key.on_layout { layout_pos as usize } else { 0 };
                let ease_key = EaseKey::of(eased.ease);
                self.meter.charge(super::code::find(interp_by_ease.len(), 1));
                let interpolator = if let Some(&pos) = interp_by_ease.get(&ease_key) {
                    Some(pos)
                } else if let Some(object) = self.made_interpolator(keys, eased.ease) {
                    let pos = made.description.objects.len();
                    made.description.objects.push(object);
                    interp_by_ease.insert(ease_key, pos);
                    Some(pos)
                } else {
                    None
                };
                let pt_pos = made.description.objects.len();
                made.description.objects.push(self.made_property_transition(keys, target_pos, None, eased, reduced, interpolator, end_event.clone()));
                self.meter.charge(super::code::find(made.site_transitions.len(), 1));
                made.site_transitions.insert(key, u32::try_from(pt_pos).unwrap_or(u32::MAX));
            }
        }
        let sets_color = self.m().each(&decl.attributes).any(|attribute| attribute.name.text == "color");
        let next_color_eased = if sets_color {
            own_color_eased
        } else if let Ink::Worked(source) = inherits.own {
            transitions
                .and_then(|transitions| Eased::of(transitions, "color"))
                .and_then(|eased| words::eased("color").map(|reduced| (source, eased, reduced)))
                .or_else(|| board.color_eased.filter(|&(active, _, _)| active == source))
        } else {
            None
        };
        let prev_color_eased = core::mem::replace(&mut board.color_eased, next_color_eased);
        board.made.push(made);
        let around = board.made_above.replace(board.made.len().saturating_sub(1));
        Ok(DrawnChildren::Made { holder, around, prev_color_eased })
    }

    /// A parentless `CubicEaseInterpolatorBase` or `SpringInterpolatorBase`
    /// object for `ease`, or `None` for `linear` / `hold`.
    fn made_interpolator(&mut self, keys: &Keys, ease: Ease) -> Option<element::Object> {
        let constant = |key: &str, value: V| element::Constant { key: keys.get(key), value: element::Held::Value(value) };
        let (type_key, constants) = match ease {
            Ease::Curve(Curve::Linear | Curve::Hold) => return None,
            Ease::Curve(Curve::Cubic { x1, y1, x2, y2 }) => (
                keys.get("CubicEaseInterpolatorBase"),
                vec![
                    constant("CubicInterpolatorBase::x1PropertyKey", V::Double(x1)),
                    constant("CubicInterpolatorBase::y1PropertyKey", V::Double(y1)),
                    constant("CubicInterpolatorBase::x2PropertyKey", V::Double(x2)),
                    constant("CubicInterpolatorBase::y2PropertyKey", V::Double(y2)),
                ],
            ),
            Ease::Curve(Curve::SpringBounce(bounce)) | Ease::Bounce(bounce) => (
                keys.get("SpringInterpolatorBase"),
                vec![constant("SpringInterpolatorBase::bouncePropertyKey", V::Double(bounce))],
            ),
            Ease::Physics { stiffness, damping, mass } => (
                keys.get("SpringInterpolatorBase"),
                vec![
                    constant("SpringInterpolatorBase::stiffnessPropertyKey", V::Double(stiffness)),
                    constant("SpringInterpolatorBase::dampingPropertyKey", V::Double(damping)),
                    constant("SpringInterpolatorBase::massPropertyKey", V::Double(mass)),
                ],
            ),
        };
        self.meter.charge(constants.len().saturating_add(1));
        Some(element::Object { type_key, parent: None, constants })
    }

    /// A `PropertyTransitionBase` object under `target_position`, easing
    /// `property` (or inert `0` when `property` is `None`, to be activated per
    /// placed use site via `site_constants`) with `eased`, `reduced`, and
    /// optional `interpolator`.
    fn made_property_transition(
        &mut self,
        keys: &Keys,
        target_position: usize,
        property: Option<u16>,
        eased: &Eased,
        reduced: words::Reduced,
        interpolator: Option<usize>,
        end_event: Option<String>,
    ) -> element::Object {
        let mut constants = vec![element::Constant {
            key: keys.get("PropertyTransitionBase::propertyKeyPropertyKey"),
            value: element::Held::Value(V::Uint(u32::from(property.unwrap_or(0)))),
        }];
        constants.push(element::Constant {
            key: keys.get("PropertyTransitionBase::durationPropertyKey"),
            value: element::Held::Value(V::Double(transition_seconds(eased.duration))),
        });
        if eased.delay != 0.0 {
            constants.push(element::Constant {
                key: keys.get("PropertyTransitionBase::delayPropertyKey"),
                value: element::Held::Value(V::Double(transition_seconds(eased.delay))),
            });
        }
        if let Some(interpolator) = interpolator {
            constants.push(element::Constant {
                key: keys.get("PropertyTransitionBase::interpolatorIdPropertyKey"),
                value: element::Held::Object(interpolator),
            });
        }
        if reduced == words::Reduced::Lands {
            constants.push(element::Constant {
                key: keys.get("PropertyTransitionBase::reduciblePropertyKey"),
                value: element::Held::Value(V::Bool(true)),
            });
        }
        if let Some(ev) = end_event {
            constants.push(element::Constant {
                key: PROP_PROP_TRANSITION_END_EVENT,
                value: element::Held::Value(V::String(ev)),
            });
        }
        self.meter.charge(constants.len().saturating_add(1));
        element::Object {
            type_key: keys.get("PropertyTransitionBase"),
            parent: Some(target_position),
            constants,
        }
    }

    /// The enclosing created arm of a made element, or `None` when it is made
    /// with its instance (`MadeAt::Top`, directly or through `MadeAt::Under`).
    fn made_arm(&self, board: &Board<'_>, at: MadeAt) -> Option<primer_plan::ArmId> {
        let mut cur = at;
        loop { // unmetered: bounded by view depth, charged below
            self.meter.charge(1);
            match cur {
                MadeAt::Arm(arm) => return Some(arm),
                MadeAt::Top { .. } => return None,
                MadeAt::Under { made, .. } => cur = board.made.get(made)?.at,
            }
        }
    }

    /// The plan's element rows of every element made with its instance
    /// ([`Board::made`]), in the order of their components' rows and, in
    /// one, the order drawn: each object with every constant, in the
    /// engine's values ([`Self::engine_value`]), the first named by the
    /// element's object; then each bound property, a target of its
    /// binding; then each command-route follow motion of that component.
    #[allow(clippy::type_complexity)]
    fn made_rows(&mut self, keys: &Keys, made: Vec<(Vec<Made<'p>>, Vec<PendingFollow>, Vec<PendingMotion>, Vec<PendingSharedElement>)>) -> Gen {
        let mut made: Vec<(Vec<Made<'p>>, Vec<PendingFollow>, Vec<PendingMotion>, Vec<PendingSharedElement>)> = self
            .m()
            .each(made)
            .filter(|(elements, follows, motions, shared)| !elements.is_empty() || !follows.is_empty() || !motions.is_empty() || !shared.is_empty())
            .collect();
        self.meter.charge(sorting(made.len()));
        made.sort_by_key(|(elements, follows, motions, shared)| {
            elements
                .first()
                .map(|first| first.component)
                .or_else(|| follows.first().map(|first| first.component))
                .or_else(|| motions.first().map(|first| first.component))
                .or_else(|| shared.first().map(|first| first.component))
        });
        for (board, follows, motions, shared_elements) in self.m().each(made) {
            let mut elements: Vec<primer_plan::ElementId> = Vec::new();
            let mut roots: Vec<usize> = Vec::new();
            for (index, one) in self.m().each(board.iter().enumerate()) {
                let mut constants: Vec<Vec<(u16, primer_plan::EngineValue)>> = Vec::new();
                for object in self.m().each(&one.description.objects) {
                    let values = self.m().each(&object.constants).map(|constant| (constant.key, self.engine_value(constant.key, &constant.value))).collect();
                    constants.push(values);
                }
                let mut run_at = 0usize;
                let objects: Vec<primer_plan::MadeObject> = self
                    .m()
                    .each(one.description.objects.iter().zip(&constants).enumerate())
                    .map(|(position, (object, constants))| {
                        let named = if position == 0 {
                            one.object
                        } else if one.text_object.is_some_and(|(at, _)| at == position) {
                            one.text_object.map(|(_, id)| id)
                        } else if one.content_object.is_some_and(|(pos, _)| pos as usize == position) {
                            one.content_object.map(|(_, oid)| oid)
                        } else if let Some(&(pos, oid)) = one.run_objects.get(run_at)
                            && pos as usize == position
                        {
                            run_at = run_at.saturating_add(1);
                            Some(oid)
                        } else if !one.part_objects.is_empty() {
                            self.m().each(&one.part_objects).find_map(|&(pos, oid)| (pos as usize == position).then_some(oid))
                        } else {
                            None
                        };
                        primer_plan::MadeObject {
                            kind: object.type_key,
                            parent: object.parent.map(|parent| u32::try_from(parent).unwrap_or(u32::MAX)),
                            object: named,
                            constants,
                        }
                    })
                    .collect();
                let (at, root) = match one.at {
                    MadeAt::Top { holder, seat } => (primer_plan::ElementAt::Instance { holder, seat }, index),
                    MadeAt::Arm(arm) => (primer_plan::ElementAt::Arm(arm), index),
                    MadeAt::Under { made, position } => {
                        let Some(element) = elements.get(made).copied() else {
                            return Err(self.fault("an element made with its instance under one not made before it"));
                        };
                        let root = roots.get(made).copied().unwrap_or(index);
                        (primer_plan::ElementAt::Under { element, position }, root)
                    }
                };
                let element = self.b.element(one.component, at, &objects);
                elements.push(element);
                roots.push(root);
                for (object, key, aim) in self.m().each(&one.bound) {
                    let target = primer_plan::MadeTarget { element, position: u32::try_from(aim.position).unwrap_or(u32::MAX), property: aim.property, kind: aim.kind };
                    if !self.b.made_targets(one.component, *object, key, &[target]) {
                        return Err(self.fault("a property of an element made with its instance that no binding writes"));
                    }
                }
            }
            for root_idx in self.m().each(0..board.len()) {
                if roots.get(root_idx).copied() != Some(root_idx) {
                    continue;
                }
                let Some(root_el) = elements.get(root_idx).copied() else { continue };
                let mut group: Vec<(primer_plan::ElementId, &motion::MadeExitMotion, Vec<(primer_plan::ElementId, &motion::MadeExitTrack)>)> = Vec::new();
                for (owner_idx, owner) in self.m().each(board.iter().enumerate()) {
                    if roots.get(owner_idx).copied() != Some(root_idx) {
                        continue;
                    }
                    let Some(motion) = owner.exit_motion.as_ref() else { continue };
                    let Some(owner_el) = elements.get(owner_idx).copied() else { continue };
                    let mut motion_tracks: Vec<(primer_plan::ElementId, &motion::MadeExitTrack)> =
                        self.m().each(&motion.tracks).map(|track| (owner_el, track)).collect();
                    for (j, one) in self.m().each(board.iter().enumerate()) {
                        if roots.get(j).copied() != Some(root_idx) {
                            continue;
                        }
                        let Some(el_id) = elements.get(j).copied() else { continue };
                        for (clock, tracks) in self.m().each(&one.exit_joined) {
                            if *clock == motion.clock {
                                motion_tracks.extend(self.m().each(tracks).map(|track| (el_id, track)));
                            }
                        }
                    }
                    if !motion_tracks.is_empty() || !motion.haptics.is_empty() {
                        group.push((owner_el, motion, motion_tracks));
                    }
                }
                if !group.is_empty() {
                    self.emit_made_exits(keys, root_el, &group)?;
                }
            }
            for follow in self.m().each(follows) {
                let resolve = |reference: PendingFollowRef| -> Option<primer_plan::FollowRef> {
                    match reference {
                        PendingFollowRef::File(object) => Some(primer_plan::FollowRef::File(object)),
                        PendingFollowRef::Made { made, position } => {
                            let element = elements.get(made).copied()?;
                            Some(primer_plan::FollowRef::Made { element, position })
                        }
                        PendingFollowRef::Presentation => Some(primer_plan::FollowRef::Presentation),
                    }
                };
                let Some(source) = resolve(follow.source) else {
                    return Err(self.fault("a follow motion naming a source not made in its component"));
                };
                let mut targets = Vec::new();
                for target in self.m().each(follow.targets) {
                    let Some(resolved) = resolve(target) else {
                        return Err(self.fault("a follow motion naming a target not made in its component"));
                    };
                    targets.push(resolved);
                }
                let mut part_constants: Vec<Vec<(u16, primer_plan::EngineValue)>> = Vec::new();
                for part in self.m().each(&follow.parts) {
                    let values = self.m().each(&part.constants).map(|(key, value)| (*key, self.engine_value(*key, value))).collect();
                    part_constants.push(values);
                }
                let parts: Vec<primer_plan::MadeFollowPart<'_>> = self
                    .m()
                    .each(follow.parts.iter().zip(&part_constants))
                    .map(|(part, constants)| primer_plan::MadeFollowPart { kind: part.kind, constants })
                    .collect();
                self.b.follow(follow.component, follow.arm, &parts, follow.animation, &targets, source);
            }
            for motion in self.m().each(motions) {
                let mut targets = Vec::new();
                for target in self.m().each(motion.targets) {
                    let resolved = match target {
                        PendingMotionTarget::File(object) => primer_plan::MotionTarget::File(object),
                        PendingMotionTarget::Made { made, position } => {
                            let Some(element) = elements.get(made).copied() else {
                                return Err(self.fault("a motion naming a target not made in its component"));
                            };
                            primer_plan::MotionTarget::Made { element, position }
                        }
                        PendingMotionTarget::Part(position) => primer_plan::MotionTarget::Part(position),
                    };
                    targets.push(resolved);
                }
                let mut part_constants: Vec<Vec<(u16, primer_plan::EngineValue)>> = Vec::new();
                for part in self.m().each(&motion.parts) {
                    let values = self.m().each(&part.constants).map(|(key, value)| (*key, self.engine_value(*key, value))).collect();
                    part_constants.push(values);
                }
                let parts: Vec<primer_plan::MadeMotionPart<'_>> = self
                    .m()
                    .each(motion.parts.iter().zip(&part_constants))
                    .map(|(part, constants)| primer_plan::MadeMotionPart { kind: part.kind, constants })
                    .collect();
                let inputs: Vec<(&str, u32)> = self.m().each(&motion.inputs).map(|(name, pos)| (name.as_str(), *pos)).collect();
                if motion.triggers.is_empty() {
                    self.b.motion(motion.component, motion.arm, &parts, motion.definition, &targets, &inputs, motion.has_events);
                } else {
                    let triggers: Vec<(ObjectId, &str, u32)> = self.m().each(&motion.triggers).map(|(name, pos)| (ObjectId(0), name.as_str(), *pos)).collect();
                    self.b.motion_with_triggers(motion.component, motion.arm, &parts, motion.definition, &targets, &inputs, &triggers, motion.has_events);
                }
            }
            for shared in self.m().each(shared_elements) {
                let target = match shared.target {
                    PendingSharedTarget::Made(made_idx) => {
                        let Some(element) = elements.get(made_idx).copied() else {
                            return Err(self.fault("a `shared-element=` naming an element not made in its component"));
                        };
                        SharedElementTarget::Element(element)
                    }
                    PendingSharedTarget::Use(arm) => SharedElementTarget::Use(arm),
                };
                let transferable = shared
                    .meta
                    .transferable
                    .and_then(|checked| self.components.get(checked.0).copied().flatten());
                match shared.key {
                    PendingSharedKey::Static(key_str) => {
                        let row = SharedElementRow {
                            component: shared.component,
                            target,
                            key: SharedElementKey::Static(key_str),
                            size_mode: shared.meta.size_mode,
                            solid: shared.meta.solid,
                            plain_corners: shared.meta.plain_corners,
                            rest_pose: shared.meta.rest_pose,
                            transferable,
                        };
                        if !self.b.shared_element_static(row) {
                            return Err(self.fault("a static `shared-element=` on an unknown component"));
                        }
                    }
                    PendingSharedKey::Bound(object) => {
                        let row = SharedElementRow {
                            component: shared.component,
                            target,
                            key: SharedElementKey::Binding(BindingId(0)),
                            size_mode: shared.meta.size_mode,
                            solid: shared.meta.solid,
                            plain_corners: shared.meta.plain_corners,
                            rest_pose: shared.meta.rest_pose,
                            transferable,
                        };
                        if !self.b.shared_element_bound(shared.component, object, words::SHARED_ELEMENT, row) {
                            return Err(self.fault("a dynamic `shared-element=` with no binding"));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// A constant of an element made with its instance, as the engine
    /// takes it from a command: a value as its record holds it, a whole
    /// number the engine reads as a bool as a bool, an object of the same
    /// element by its position, and an asset by the name its record
    /// carries.
    fn engine_value(&mut self, key: u16, held: &element::Held) -> primer_plan::EngineValue {
        use primer_plan::EngineValue as E;
        let bool_field = || super::engine_keys::property_field_type(key) == Some(super::engine_keys::CoreFieldType::Bool);
        match held {
            element::Held::Value(V::Uint(value)) if bool_field() => E::Bool(*value != 0),
            element::Held::Value(V::Uint(value)) => E::Unsigned(*value),
            element::Held::Value(V::Double(value)) => E::Number(*value),
            element::Held::Value(V::Color(value)) => E::Color(*value),
            element::Held::Value(V::Bool(value)) => E::Bool(*value),
            element::Held::Value(V::Bytes(bytes)) => {
                self.meter.charge(bytes.len());
                E::Bytes(bytes.clone())
            }
            element::Held::Value(V::String(text)) => {
                self.meter.charge(text.len());
                E::Text(self.b.string(text))
            }
            element::Held::Object(position) => E::Object(u32::try_from(*position).unwrap_or(u32::MAX)),
            element::Held::Asset(
                element::Asset::Font(name)
                | element::Asset::Picture(name)
                | element::Asset::Video(name)
                | element::Asset::Script(name)
                | element::Asset::Shader(name)
                | element::Asset::Model3d(name)
                | element::Asset::Audio(name),
            ) => {
                self.meter.charge(name.len());
                E::Asset(self.b.string(name))
            }
            element::Held::Asset(element::Asset::Component(component)) => {
                let name = format!("nux:component:{}", component.0);
                self.meter.charge(name.len());
                E::Asset(self.b.string(&name))
            }
        }
    }

    /// Writes the initial values, authored looks and switching face of
    /// `element` (an element or a run of a paragraph) into `writing`.
    /// Gives its color followers, its sizer targets when it has no
    /// `font-size`, and its own bound keys.
    #[inline(never)]
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn write_looks(
        &mut self,
        writing: &mut element::Writing<'p>,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        above: Option<&'p ElementDecl>,
        scrolls: bool,
        drawn: Drawn,
        inherits: look::Inherits<'_>,
        looks: Vec<(&'p crate::checked::AttributeDecl, &'static Property, Writer<'p>)>,
        gradient: &[(Target, bool)],
        made: bool,
    ) -> Result<(Vec<(look::ColorSource, Vec<(Target, bool)>)>, Option<(&'static str, Vec<(Target, bool)>)>, Vec<(&'p str, Vec<(Target, bool)>)>, Vec<&'p str>), super::Stop> {
        let tag = element.tag.text.as_str();
        let (meter, program) = (self.m(), self.program);
        let has = |name: &str| look::has(meter, element, &program.keyframes, name);
        let mut follows: Vec<(look::ColorSource, Vec<(Target, bool)>)> = Vec::new();
        let mut sized = None;
        for property in self.m().each(look::PROPERTIES) {
            if property.name == words::TEXT_OVERFLOW || property.name == words::WHITE_SPACE {
                continue;
            }
            let unwritten = self.m().each(property.aims).any(|aim| !aim.record.starts_initial() && drawn.lands(aim.record));
            if unwritten && !has(property.name).given {
                match property.initial(self.m(), tag, inherits) {
                    Some(value) => {
                        self.aimed(writing, keys, viewed, drawn, property, element.span, &value)?;
                    }
                    None => {
                        let targets = self.aimed(writing, keys, viewed, drawn, property, element.span, &property.start(tag))?;
                        let source = match property.initial {
                            look::Initial::Rem(_) => {
                                sized = Some((property.name, targets));
                                continue;
                            }
                            look::Initial::CurrentColor => inherits.own,
                            _ => inherits.above,
                        };
                        let Ink::Worked(source) = source else {
                            return Err(self.fault("a color the machine works out with no element that gives it"));
                        };
                        follows.push((source, targets));
                    }
                }
            }
        }
        if !drawn.run {
            // A `spacer` is a `box` whose look starts with a grow: written as a
            // written `flex-grow` is, where it gives no grow or main size of
            // its own ([`look::starting`]).
            if look::starting(self.m(), element, above, "flex-grow").is_some() {
                self.grown(writing, keys, viewed, drawn, element.span)?;
            }
            // A `symbol`'s box: each side not written is the drawing's box
            // beneath it and the padding and border around that, it does not
            // shrink unless its look says so, and it centers the drawing's box.
            if let Some(symbol) = &element.symbol {
                Self::symbol_sized(writing, keys, drawn, symbol.least, symbol.written, look::starting(self.m(), element, above, "flex-shrink").is_none());
            }
            // An `svg`'s box: statically-sized `svg`s match `symbol`;
            // responsive `svg`s size via CSS/Taffy and preserve `viewBox`
            // aspect ratio unless the author wrote `aspect-ratio`.
            if let Some(svg) = &element.svg {
                if !svg.responsive {
                    Self::symbol_sized(writing, keys, drawn, svg.least, svg.written, look::starting(self.m(), element, above, "flex-shrink").is_none());
                } else if !svg.has_aspect_ratio && svg.view_box.2 > 0.0 && svg.view_box.3 > 0.0 {
                    writing.put(drawn.layout, keys.get("LayoutCssStyleBase::aspectRatioPropertyKey"), V::Double(stored(svg.view_box.2 / svg.view_box.3)));
                }
            }
        }
        let mut bound: Vec<(&'p str, Vec<(Target, bool)>)> = Vec::new();
        let mut uneased: Vec<&'p str> = Vec::new();
        for (attribute, property, writer) in self.m().each(looks) {
            if !drawn.run
                && (element.symbol.is_some() || element.svg.as_ref().is_some_and(|svg| !svg.responsive))
                && matches!(attribute.name.text.as_str(), "min-width" | "min-height")
            {
                continue;
            }
            // A `scroll` and an `input` own their overflow (refused as `overflow.own`).
            if !drawn.run
                && (scrolls || element.input.is_some())
                && matches!(attribute.name.text.as_str(), words::OVERFLOW | "overflow-x" | "overflow-y")
            {
                continue;
            }
            let (value, machine) = match writer {
                Writer::Records(value) => (value, false),
                Writer::Machine(worked) => {
                    if let look::Worked::Look { value, disabled } = worked
                        && !values_ease(self.m(), property, value, disabled)
                    {
                        uneased.push(attribute.name.text.as_str());
                    }
                    (property.start(tag), true)
                }
                Writer::Unmeant => continue,
            };
            let mut targets = self.aimed(writing, keys, viewed, drawn, property, attribute.span, &value)?;
            // A gradient's stops, written above, are its targets.
            if !drawn.run && attribute.name.text == words::BACKGROUND_IMAGE {
                targets.extend(gradient.iter().copied()); // unmetered: its stops, charged as each was written
            }
            if machine {
                bound.push((attribute.name.text.as_str(), targets));
            }
        }
        // A face worked out as the view runs: the address of its weight and
        // slant ([`words::FACE_KEY`]).
        let switched = self.switched(board, keys, drawn, &element.face, made);
        if !switched.is_empty() {
            bound.push((words::FACE_KEY, switched));
        }
        Ok((follows, sized, bound, uneased))
    }

    /// One run of a paragraph under `paragraph_text`, written into the
    /// paragraph's `writing`: its `TextValueRunBase`, `TextStylePaintBase`,
    /// fill, color and axes, its look and bindings, and its press listener.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn drawn_run(
        &mut self,
        writing: &mut element::Writing<'p>,
        board: &mut Board<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        run: &'p ElementDecl,
        paragraph_text: u32,
        base: u32,
        paragraph_decoration_keyed: bool,
        bindings: &mut Vec<(element::Bound<'p>, Vec<(Target, bool)>)>,
        worked: &mut Vec<Target>,
        mut run_objects: Option<&mut Vec<(u32, ObjectId)>>,
    ) -> Result<Texted, super::Stop> {
        let place = board.cursor;
        let object = viewed.objects.get(place).copied().flatten();
        board.cursor = board.cursor.saturating_add(1);
        let Some(inherits) = viewed.inks.of(place) else {
            return Err(self.fault("a run of a paragraph with no color worked out"));
        };
        let (meter, program) = (self.m(), self.program);
        let looks: Vec<(&'p crate::checked::AttributeDecl, &'static Property, Writer<'p>)> = meter
            .each(&run.attributes)
            .filter_map(|attribute| Some((attribute, look::property(&attribute.name.text)?, look::attribute(meter, &program.tokens, run, attribute, inherits))))
            .collect();
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let mut content_bound = false;
        let shown = match &run.content {
            Some(content) => match look::content(self.m(), content) {
                Some(value) => self.held(viewed, run.span, words::CONTENT_KEY, ValueKind::Text, &value)?,
                None => {
                    content_bound = true;
                    V::String(String::new())
                }
            },
            None => V::String(String::new()),
        };
        let style = writing.next().saturating_add(1);
        let style_key = keys.get("TextValueRunBase::styleIdPropertyKey");
        let mut run_props = vec![
            property(parent_id, V::Uint(paragraph_text)),
            property(style_key, V::Uint(style)),
            property(keys.get("TextValueRunBase::textPropertyKey"), shown),
        ];
        if run.press.is_some() {
            run_props.push(property(keys.get("TextValueRunBase::pressablePropertyKey"), V::Bool(true)));
        }
        let run_id = writing.push(keys.get("TextValueRunBase"), run_props);
        writing.refers(run_id, style_key);
        let paint = Self::paint(writing, keys, paragraph_text, style, &run.face);
        writing.push(keys.get("TextStylePaintBase"), paint);
        let fill = writing.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(style))]);
        let color = writing.push(keys.get("SolidColorBase"), vec![property(parent_id, V::Uint(fill))]);
        let tag_key = keys.get("TextStyleAxisBase::tagPropertyKey");
        let axis = |writing: &mut element::Writing<'p>, tag: u32| {
            writing.push(keys.get("TextStyleAxisBase"), vec![property(parent_id, V::Uint(style)), property(tag_key, V::Uint(tag))])
        };
        let weight = axis(writing, look::WEIGHT_AXIS);
        let optical = axis(writing, look::OPTICAL_AXIS);
        let decoration_drawn = paragraph_decoration_keyed
            || looks.iter().any(|(attribute, _, writer)| { // unmetered: an element's attributes, each read once
                attribute.name.text == words::TEXT_DECORATION
                    && !matches!(writer, Writer::Unmeant)
                    && !matches!(writer, Writer::Records(Value::Text(text)) if text == words::NONE)
            });
        let decoration = decoration_drawn.then(|| writing.push(keys.get("TextStyleDecorationBase"), vec![property(parent_id, V::Uint(style))]));
        let white_space_drawn = looks.iter().any(|(attribute, _, writer)| { // unmetered: an element's attributes, each read once
            attribute.name.text == words::WHITE_SPACE && !matches!(writer, Writer::Unmeant)
        });
        let transform_drawn = looks.iter().any(|(attribute, _, writer)| { // unmetered: an element's attributes, each read once
            attribute.name.text == words::TEXT_TRANSFORM
                && !matches!(writer, Writer::Unmeant)
                && !matches!(writer, Writer::Records(Value::Text(text)) if text == words::NONE)
        });
        let css_text = (white_space_drawn || transform_drawn)
            .then(|| writing.push(keys.get("TextStyleCssTextBase"), vec![property(parent_id, V::Uint(style))]));
        if let Some(object) = object {
            if let Some(run_objects) = run_objects.as_deref_mut() {
                let Some(pos) = run_id.checked_sub(base) else {
                    return Err(self.fault("a run outside its paragraph"));
                };
                run_objects.push((pos, object));
            } else {
                board.objects.push(ObjectAddress { object, local_id: run_id });
                board.drawn_inside(run_id);
            }
        }
        if let Some(id) = &run.id {
            board.ided.insert(id.text.as_str());
        }
        let texted = Texted { text: paragraph_text, style, color, weight, optical, decoration, css_text };
        let drawn = Drawn {
            at: run_id,
            layout: run_id,
            content_layout: None,
            background: None,
            shadow: None,
            box_filter: None,
            border: DrawnBorder::None,
            text: Some(texted),
            paragraph: None,
            run: true,
            field: false,
            hint: None,
            hint_colored: false,
            marks: None,
            paints: None,
        };
        let (follows, sized, mut bound, _) = self.write_looks(writing, board, keys, viewed, run, None, false, drawn, inherits, looks, &[], run_objects.is_some())?;
        let meter = self.m();
        for targets in meter.each(bound.iter().map(|(_, targets)| targets).chain(follows.iter().map(|(_, targets)| targets)).chain(sized.iter().map(|(_, targets)| targets))) {
            for (target, _) in meter.each(targets) {
                worked.push(*target);
            }
        }
        for (source, targets) in self.m().each(follows) {
            bindings.push((element::Bound::Color(source), targets));
        }
        if let Some((_, targets)) = sized {
            bindings.push((element::Bound::Size, targets));
        }
        if content_bound {
            let property = keys.get("TextValueRunBase::textPropertyKey");
            bound.insert(0, (words::CONTENT_KEY, vec![(Target { local_id: run_id, property, kind: ValueKind::Text }, false)]));
        }
        if !bound.is_empty() {
            let Some(object) = object else {
                return Err(self.fault("a run with bindings and no object"));
            };
            bindings.extend(self.m().each(bound).map(|(key, targets)| (element::Bound::Run { place, object, key }, targets)));
        }
        Ok(texted)
    }

    /// The targets of a text's face as the machine writes its weight and
    /// slant, where it is worked out as the view runs
    /// ([`FaceDecl::Running`]): its paint's font, and an `input`
    /// placeholder's, each read through the table of the faces it may
    /// switch to ([`ValueKind::Face`]). On the scene-file route the table
    /// lives in `board.running` (`ComponentAddresses::faces`); on the command
    /// route (`made`), it lives in the plan's `faces`/`face_slots` tables
    /// naming each font asset by its file-asset name. None for a face fixed
    /// where the view is written.
    fn switched(&mut self, board: &mut Board<'p>, keys: &Keys, drawn: Drawn, face: &'p FaceDecl, made: bool) -> Vec<(Target, bool)> {
        let FaceDecl::Running { files, .. } = face else {
            return Vec::new();
        };
        let kind = if made {
            let mut slots = Vec::new();
            for file in self.m().each(files) {
                let name = match &file.path {
                    Some(path) => path.as_str(),
                    None if file.italic => look::PLATFORM_ITALIC,
                    None => look::PLATFORM_FONT,
                };
                self.meter.charge(name.len());
                slots.push(primer_plan::FaceSlot {
                    weights: file.weights,
                    italic: file.italic,
                    asset: self.b.string(name),
                });
            }
            ValueKind::Face(self.b.face(&slots))
        } else {
            let kind = ValueKind::Face(u32::try_from(board.running.len()).unwrap_or(u32::MAX));
            board.running.push(face);
            kind
        };
        let property = keys.get("TextStyleBase::fontAssetIdPropertyKey");
        // unmetered: two records at most
        [drawn.local(Record::TextStyle), drawn.hinted(Record::TextStyle)].into_iter().flatten().map(|local_id| (Target { local_id, property, kind }, false)).collect()
    }

    /// The position among `assets` of `file`, a face a text may switch to:
    /// the phone's own face of its slant, listed before any other, or the
    /// face of a font at its path ([`Self::font_listed`]).
    fn face_listed(&self, keys: &Keys, assets: &mut Vec<SceneAsset>, records: &mut Vec<RuntimeObjectRecord>, file: &FaceFile) -> Option<usize> {
        match &file.path {
            Some(path) => Some(self.font_listed(keys, assets, records, path)),
            None => {
                self.meter.charge(assets.len());
                let listed = |asset: &SceneAsset| *asset == SceneAsset::PlatformFont { italic: file.italic };
                assets.iter().position(listed) // unmetered: charged above, one for each asset
            }
        }
    }

    /// The position among `assets` of the face of a font at `path`, listed
    /// there, and its record among `records`, where it is not yet. Each
    /// asset record is named by `AssetBase`'s name, by its path.
    fn font_listed(&self, keys: &Keys, assets: &mut Vec<SceneAsset>, records: &mut Vec<RuntimeObjectRecord>, path: &str) -> usize {
        self.meter.charge(assets.len());
        let listed = |asset: &SceneAsset| matches!(asset, SceneAsset::Font { path: listed } if listed == path);
        if let Some(position) = assets.iter().position(listed) { // unmetered: charged above, one for each asset
            return position;
        }
        let position = assets.len();
        self.meter.charge(path.len());
        assets.push(SceneAsset::Font { path: path.to_owned() });
        records.push(RuntimeObjectRecord {
            type_key: keys.get("FontAssetBase"),
            properties: vec![
                property(keys.get("AssetBase::namePropertyKey"), V::String(path.to_owned())),
                property(keys.get("FileAssetBase::assetIdPropertyKey"), V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
            ],
        });
        position
    }

    /// Lists `picture` once among `assets` and appends its `ImageAssetBase`
    /// record when it is not yet listed.
    fn picture_listed(
        &self,
        keys: &Keys,
        asset_name_key: u16,
        asset_key: u16,
        assets: &mut Vec<SceneAsset>,
        records: &mut Vec<RuntimeObjectRecord>,
        picture: &crate::checked::Picture,
    ) {
        self.meter.charge(assets.len());
        let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Picture { path, .. } if *path == picture.path);
        if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
            let position = assets.len();
            self.meter.charge(picture.path.len());
            assets.push(SceneAsset::Picture { path: picture.path.clone(), width: picture.width, height: picture.height });
            records.push(RuntimeObjectRecord {
                type_key: keys.get("ImageAssetBase"),
                properties: vec![
                    property(asset_name_key, V::String(picture.path.clone())),
                    property(asset_key, V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
                    property(keys.get("DrawableAssetBase::widthPropertyKey"), V::Double(picture_side(picture.width))),
                    property(keys.get("DrawableAssetBase::heightPropertyKey"), V::Double(picture_side(picture.height))),
                ],
            });
        }
    }

    /// Lists `video` once among `assets` and appends its `VideoAssetBase`
    /// record when it is not yet listed.
    #[allow(clippy::too_many_arguments)]
    fn video_listed(
        &self,
        keys: &Keys,
        asset_name_key: u16,
        asset_key: u16,
        source_key: u16,
        content_type_key: u16,
        assets: &mut Vec<SceneAsset>,
        records: &mut Vec<RuntimeObjectRecord>,
        video: &crate::checked::VideoAsset,
    ) {
        self.meter.charge(assets.len());
        let shown = |asset: &SceneAsset| matches!(asset, SceneAsset::Video { path, .. } if *path == video.path);
        if !assets.iter().any(shown) { // unmetered: charged above, one for each asset
            let position = assets.len();
            self.meter.charge(video.path.len());
            assets.push(SceneAsset::Video { path: video.path.clone(), width: video.width, height: video.height });
            records.push(RuntimeObjectRecord {
                type_key: keys.get("VideoAssetBase"),
                properties: vec![
                    property(asset_name_key, V::String(video.path.clone())),
                    property(asset_key, V::Uint(u32::try_from(position).unwrap_or(u32::MAX))),
                    property(keys.get("DrawableAssetBase::widthPropertyKey"), V::Double(picture_side(video.width))),
                    property(keys.get("DrawableAssetBase::heightPropertyKey"), V::Double(picture_side(video.height))),
                    property(source_key, V::String(video.path.clone())),
                    property(content_type_key, V::String(look::video_content_type(&video.path).to_owned())),
                ],
            });
        }
    }

    /// The properties of the text style `style`, the paint of the text
    /// `parent`, which draws in `face`, kept in its element's description:
    /// the phone's upright face is named where the style is written, its
    /// first asset where any text draws in it, and any other face after
    /// the style's own properties; each names its asset's position once
    /// every artboard is written ([`Scene::assets`], [`element::Asset`]).
    fn paint(board: &mut element::Writing<'p>, keys: &Keys, parent: u32, style: u32, face: &'p FaceDecl) -> Vec<RuntimeProperty> {
        board.drew_face(style, face);
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        if *face == FaceDecl::UPRIGHT {
            return vec![property(parent_id, V::Uint(parent)), property(keys.get("TextStyleBase::fontAssetIdPropertyKey"), V::Uint(0))];
        }
        vec![property(parent_id, V::Uint(parent))]
    }

    /// The records of an `input`'s field under its box `at`: the field,
    /// which takes focus and typing and holds the value as it is typed,
    /// its focus, its text's style and axes, and the paint of its text.
    /// Under the box too, its placeholder when it has one: a text placed
    /// over the field, the field's look but its own color. The field's
    /// records ([`FieldRecords`]).
    fn input_field(&mut self, board: &mut element::Writing<'p>, keys: &Keys, element: &'p ElementDecl, input: &'p InputDecl, at: u32, made: bool) -> Result<FieldRecords, super::Stop> {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let tag_key = keys.get("TextStyleAxisBase::tagPropertyKey");
        let axes = |board: &mut element::Writing<'p>, style: u32| {
            let weight = board.push(keys.get("TextStyleAxisBase"), vec![property(parent_id, V::Uint(style)), property(tag_key, V::Uint(look::WEIGHT_AXIS))]);
            let optical = board.push(keys.get("TextStyleAxisBase"), vec![property(parent_id, V::Uint(style)), property(tag_key, V::Uint(look::OPTICAL_AXIS))]);
            (weight, optical)
        };
        // The value and the placeholder draw in the element's face, as a
        // text does.
        let paint = |board: &mut element::Writing<'p>, parent: u32| {
            let style = board.next();
            let properties = Self::paint(board, keys, parent, style, &element.face);
            board.push(keys.get("TextStylePaintBase"), properties)
        };
        // The placeholder first, so the field draws over it.
        let hint = match &input.placeholder {
            None => None,
            Some(_) => {
                let holder = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(at)), property(keys.get("ComponentBase::namePropertyKey"), V::String(words::PLACEHOLDER.to_owned()))]);
                // A box like any other, floating over the field as what
                // floats in a `stack` does.
                board.boxed(holder);
                let layout = board.push(
                    keys.get("LayoutCssStyleBase"),
                    vec![
                        property(parent_id, V::Uint(holder)),
                        property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
                        property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
                        property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(look::POSITION_ABSOLUTE)),
                    ],
                );
                let shows = board.push(keys.get("TextBase"), vec![property(parent_id, V::Uint(holder))]);
                let style = board.next().saturating_add(1);
                let style_key = keys.get("TextValueRunBase::styleIdPropertyKey");
                // Empty until the machine writes it.
                let run = board.push(
                    keys.get("TextValueRunBase"),
                    vec![
                        property(parent_id, V::Uint(shows)),
                        property(style_key, V::Uint(style)),
                        property(keys.get("TextValueRunBase::textPropertyKey"), V::String(String::new())),
                    ],
                );
                board.refers(run, style_key);
                paint(board, shows);
                let fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(style))]);
                // Its color is written with the text's, at a third, or
                // from its `::placeholder` ([`Drawn::hinted`]).
                let color = board.push(keys.get("SolidColorBase"), vec![property(parent_id, V::Uint(fill))]);
                let (weight, optical) = axes(board, style);
                Some((Texted { text: shows, style, color, weight, optical, decoration: None, css_text: None }, run, layout))
            }
        };
        // The field as Rive lays one out: in a box of its own, in a content
        // box that the `input` scrolls sideways. The engine finds that
        // scroll two boxes up, keeps the caret in view with it, and takes
        // a press anywhere in the `input` as one on the field.
        let (content, _) = Self::scroll_content(board, keys, at, look::SCROLL_HORIZONTAL, true, made);
        let words = Self::words_box(board, keys, content, true);
        // Empty until the machine writes it, one line, and at most as many
        // UTF-16 code units as its `maxlength`; a field that hides its text
        // is obscured.
        let mut fielded = vec![
            property(parent_id, V::Uint(words)),
            property(keys.get("TextInputBase::textPropertyKey"), V::String(String::new())),
            property(keys.get("TextInputBase::multilinePropertyKey"), V::Bool(false)),
            property(keys.get("TextInputBase::maxCharactersPropertyKey"), V::Uint(input.maxlength)),
        ];
        if input.kind.hides_text() {
            fielded.push(property(keys.get("TextInputBase::obscuredPropertyKey"), V::Bool(true)));
        }
        let field = board.push(keys.get("TextInputBase"), fielded);
        // A command-made `input` with a `change=` or `submit=` handler has no
        // file-baked state machine listener; marking its `TextInput` pressable
        // via a child `LayoutCssStyle` makes the engine report `PressKind::Change`
        // and `PressKind::Submit` by its created object id.
        if made && (input.change.is_some() || input.submit.is_some()) {
            board.push(
                keys.get("LayoutCssStyleBase"),
                vec![
                    property(parent_id, V::Uint(field)),
                    property(keys.get("LayoutCssStyleBase::pressablePropertyKey"), V::Uint(1)),
                ],
            );
        }
        // A field written out as disabled takes no focus; one the machine
        // works out is written with its record's state.
        let mut focus = vec![property(parent_id, V::Uint(field))];
        if written_disabled(self.m(), element) {
            focus.push(property(keys.get("FocusDataBase::focusFlagsPropertyKey"), V::Uint(primer_plan::property::look::focus_flags(true))));
        }
        let focus = board.push(keys.get("FocusDataBase"), focus);
        let style = paint(board, field);
        let (weight, optical) = axes(board, style);
        let drawn = board.push(keys.get("TextInputTextBase"), vec![property(parent_id, V::Uint(field))]);
        let fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(drawn))]);
        let color = board.push(keys.get("SolidColorBase"), vec![property(parent_id, V::Uint(fill))]);
        // Over the text, its selection, then its caret, each in the text's
        // color as the look writes it ([`Drawn::marks`]).
        let mut mark = |drawable: &str| {
            let drawn = board.push(keys.get(drawable), vec![property(parent_id, V::Uint(field))]);
            let fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(drawn))]);
            board.push(keys.get("SolidColorBase"), vec![property(parent_id, V::Uint(fill))])
        };
        let selection = mark("TextInputSelectionBase");
        let caret = mark("TextInputCursorBase");
        Ok(FieldRecords { field: Texted { text: field, style, color, weight, optical, decoration: None, css_text: None }, focus, caret, selection, words, hint })
    }

    fn set_pill_radius(board: &mut element::Writing<'p>, keys: &Keys, box_id: u32, radius: f32) {
        board.put_style(box_id, keys.get("LayoutComponentStyleBase::cornerRadiusTLPropertyKey"), V::Double(radius));
        board.put_style(box_id, keys.get("LayoutComponentStyleBase::cornerRadiusTRPropertyKey"), V::Double(radius));
        board.put_style(box_id, keys.get("LayoutComponentStyleBase::cornerRadiusBRPropertyKey"), V::Double(radius));
        board.put_style(box_id, keys.get("LayoutComponentStyleBase::cornerRadiusBLPropertyKey"), V::Double(radius));
    }

    /// Inner visual wrapper for `button appearance="platform"` so `PLATFORM_KEY`
    /// hides engine children while leaving the outer island box's frame untouched.
    fn platform_visual_wrapper(board: &mut element::Writing<'p>, keys: &Keys, at: u32, direction: Option<&'static str>) -> u32 {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let wrapper = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(at))]);
        board.boxed(wrapper);
        let mut props = vec![
            property(parent_id, V::Uint(wrapper)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
            property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
            property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(100.0)),
            property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
            property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(100.0)),
        ];
        if let Some(dir) = direction.and_then(|word| Keywords::Direction.value(word)) {
            props.push(property(keys.get("LayoutCssStyleBase::flexDirectionPropertyKey"), V::Uint(dir)));
        }
        board.push(keys.get("LayoutCssStyleBase"), props);
        wrapper
    }

    /// Engine-drawn `toggle` pill track + white circular thumb under `at`.
    fn toggle_records(board: &mut element::Writing<'p>, keys: &Keys, at: u32, default_bg: bool) -> (u32, u32, Option<u32>) {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let track = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(at))]);
        board.boxed(track);
        Self::set_pill_radius(board, keys, track, 999.0);
        let mut track_css = vec![
            property(parent_id, V::Uint(track)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
            property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
            property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(100.0)),
            property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
            property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(100.0)),
            property(keys.get("LayoutCssStyleBase::paddingTopPropertyKey"), V::Double(2.0)),
            property(keys.get("LayoutCssStyleBase::paddingRightPropertyKey"), V::Double(2.0)),
            property(keys.get("LayoutCssStyleBase::paddingBottomPropertyKey"), V::Double(2.0)),
            property(keys.get("LayoutCssStyleBase::paddingLeftPropertyKey"), V::Double(2.0)),
        ];
        if let Some(row) = Keywords::Direction.value("row") {
            track_css.push(property(keys.get("LayoutCssStyleBase::flexDirectionPropertyKey"), V::Uint(row)));
        }
        if let Some(center) = Keywords::Align.value("center") {
            track_css.push(property(keys.get("LayoutCssStyleBase::alignItemsPropertyKey"), V::Uint(center)));
        }
        let track_layout = board.push(keys.get("LayoutCssStyleBase"), track_css);
        let track_color = default_bg.then(|| {
            let fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(track))]);
            board.push(
                keys.get("SolidColorBase"),
                vec![
                    property(parent_id, V::Uint(fill)),
                    property(keys.get("SolidColorBase::colorValuePropertyKey"), V::Color(0xFFE5E5EA)),
                ],
            )
        });
        let thumb = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(track))]);
        board.boxed(thumb);
        Self::set_pill_radius(board, keys, thumb, 999.0);
        board.push(
            keys.get("LayoutCssStyleBase"),
            vec![
                property(parent_id, V::Uint(thumb)),
                property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
                property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
                property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(look::SIZE_POINTS)),
                property(keys.get("LayoutCssStyleBase::widthPropertyKey"), V::Double(27.0)),
                property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_POINTS)),
                property(keys.get("LayoutCssStyleBase::heightPropertyKey"), V::Double(27.0)),
            ],
        );
        let thumb_fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(thumb))]);
        board.push(
            keys.get("SolidColorBase"),
            vec![
                property(parent_id, V::Uint(thumb_fill)),
                property(keys.get("SolidColorBase::colorValuePropertyKey"), V::Color(0xFFFFFFFF)),
            ],
        );
        (track, track_layout, track_color)
    }

    /// Engine-drawn `progress` track and fill bar under `at`.
    fn progress_records(board: &mut element::Writing<'p>, keys: &Keys, at: u32) -> u32 {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let rail = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(at))]);
        board.boxed(rail);
        Self::set_pill_radius(board, keys, rail, 999.0);
        board.push(
            keys.get("LayoutCssStyleBase"),
            vec![
                property(parent_id, V::Uint(rail)),
                property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
                property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
                property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(look::POSITION_RELATIVE)),
                property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
                property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(100.0)),
                property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
                property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(100.0)),
            ],
        );
        let rail_fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(rail))]);
        board.push(
            keys.get("SolidColorBase"),
            vec![
                property(parent_id, V::Uint(rail_fill)),
                property(keys.get("SolidColorBase::colorValuePropertyKey"), V::Color(0xFFE5E5EA)),
            ],
        );
        let active = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(rail))]);
        board.boxed(active);
        Self::set_pill_radius(board, keys, active, 999.0);
        let fill_layout = board.push(
            keys.get("LayoutCssStyleBase"),
            vec![
                property(parent_id, V::Uint(active)),
                property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
                property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
                property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(look::POSITION_ABSOLUTE)),
                property(keys.get("LayoutCssStyleBase::insetLeftKindPropertyKey"), V::Uint(look::INSET_LENGTH)),
                property(keys.get("LayoutCssStyleBase::insetLeftPropertyKey"), V::Double(0.0)),
                property(keys.get("LayoutCssStyleBase::insetTopKindPropertyKey"), V::Uint(look::INSET_LENGTH)),
                property(keys.get("LayoutCssStyleBase::insetTopPropertyKey"), V::Double(0.0)),
                property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
                property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(100.0)),
                property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
                property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(0.0)),
            ],
        );
        let active_fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(active))]);
        board.push(
            keys.get("SolidColorBase"),
            vec![
                property(parent_id, V::Uint(active_fill)),
                property(keys.get("SolidColorBase::colorValuePropertyKey"), V::Color(0xFF007AFF)),
            ],
        );
        fill_layout
    }

    /// Engine-drawn `slider` rail, active fill bar, and circular thumb under `at`.
    fn slider_records(board: &mut element::Writing<'p>, keys: &Keys, at: u32) -> (u32, u32, u32) {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let visual = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(at))]);
        board.boxed(visual);
        let mut visual_css = vec![
            property(parent_id, V::Uint(visual)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
            property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(look::POSITION_RELATIVE)),
            property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
            property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(100.0)),
            property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
            property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(100.0)),
        ];
        if let Some(center) = Keywords::Align.value("center") {
            visual_css.push(property(keys.get("LayoutCssStyleBase::alignItemsPropertyKey"), V::Uint(center)));
        }
        board.push(keys.get("LayoutCssStyleBase"), visual_css);

        let rail = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(visual))]);
        board.boxed(rail);
        Self::set_pill_radius(board, keys, rail, 999.0);
        board.push(
            keys.get("LayoutCssStyleBase"),
            vec![
                property(parent_id, V::Uint(rail)),
                property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
                property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
                property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(look::POSITION_RELATIVE)),
                property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
                property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(100.0)),
                property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_POINTS)),
                property(keys.get("LayoutCssStyleBase::heightPropertyKey"), V::Double(4.0)),
            ],
        );
        let rail_fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(rail))]);
        board.push(
            keys.get("SolidColorBase"),
            vec![
                property(parent_id, V::Uint(rail_fill)),
                property(keys.get("SolidColorBase::colorValuePropertyKey"), V::Color(0xFFE5E5EA)),
            ],
        );

        let active = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(rail))]);
        board.boxed(active);
        Self::set_pill_radius(board, keys, active, 999.0);
        let fill_layout = board.push(
            keys.get("LayoutCssStyleBase"),
            vec![
                property(parent_id, V::Uint(active)),
                property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
                property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
                property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(look::POSITION_ABSOLUTE)),
                property(keys.get("LayoutCssStyleBase::insetLeftKindPropertyKey"), V::Uint(look::INSET_LENGTH)),
                property(keys.get("LayoutCssStyleBase::insetLeftPropertyKey"), V::Double(0.0)),
                property(keys.get("LayoutCssStyleBase::insetTopKindPropertyKey"), V::Uint(look::INSET_LENGTH)),
                property(keys.get("LayoutCssStyleBase::insetTopPropertyKey"), V::Double(0.0)),
                property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
                property(keys.get("LayoutCssStyleBase::heightPercentPropertyKey"), V::Double(100.0)),
                property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
                property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(0.0)),
            ],
        );
        let active_fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(active))]);
        board.push(
            keys.get("SolidColorBase"),
            vec![
                property(parent_id, V::Uint(active_fill)),
                property(keys.get("SolidColorBase::colorValuePropertyKey"), V::Color(0xFF007AFF)),
            ],
        );

        let thumb = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(visual))]);
        board.boxed(thumb);
        Self::set_pill_radius(board, keys, thumb, 999.0);
        let thumb_layout = board.push(
            keys.get("LayoutCssStyleBase"),
            vec![
                property(parent_id, V::Uint(thumb)),
                property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
                property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
                property(keys.get("LayoutCssStyleBase::positionPropertyKey"), V::Uint(look::POSITION_ABSOLUTE)),
                property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(look::SIZE_POINTS)),
                property(keys.get("LayoutCssStyleBase::widthPropertyKey"), V::Double(24.0)),
                property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(look::SIZE_POINTS)),
                property(keys.get("LayoutCssStyleBase::heightPropertyKey"), V::Double(24.0)),
                property(keys.get("LayoutCssStyleBase::insetLeftKindPropertyKey"), V::Uint(look::INSET_LENGTH)),
                property(keys.get("LayoutCssStyleBase::insetLeftPercentPropertyKey"), V::Double(0.0)),
                property(keys.get("LayoutCssStyleBase::marginLeftPropertyKey"), V::Double(-12.0)),
            ],
        );
        let thumb_fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(thumb))]);
        board.push(
            keys.get("SolidColorBase"),
            vec![
                property(parent_id, V::Uint(thumb_fill)),
                property(keys.get("SolidColorBase::colorValuePropertyKey"), V::Color(0xFFFFFFFF)),
            ],
        );
        (visual, fill_layout, thumb_layout)
    }

    /// Helper creating a single `TextBase` + `TextValueRunBase` + `TextStylePaintBase`
    /// under `parent` in `element`'s font face.
    fn control_text(board: &mut element::Writing<'p>, keys: &Keys, element: &'p ElementDecl, parent: u32, initial: &str) -> (Texted, u32) {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let tag_key = keys.get("TextStyleAxisBase::tagPropertyKey");
        let shows = board.push(keys.get("TextBase"), vec![property(parent_id, V::Uint(parent))]);
        let style = board.next().saturating_add(1);
        let style_key = keys.get("TextValueRunBase::styleIdPropertyKey");
        let run = board.push(
            keys.get("TextValueRunBase"),
            vec![
                property(parent_id, V::Uint(shows)),
                property(style_key, V::Uint(style)),
                property(keys.get("TextValueRunBase::textPropertyKey"), V::String(initial.to_owned())),
            ],
        );
        board.refers(run, style_key);
        let properties = Self::paint(board, keys, shows, style, &element.face);
        board.push(keys.get("TextStylePaintBase"), properties);
        let fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(style))]);
        let color = board.push(keys.get("SolidColorBase"), vec![property(parent_id, V::Uint(fill))]);
        let weight = board.push(keys.get("TextStyleAxisBase"), vec![property(parent_id, V::Uint(style)), property(tag_key, V::Uint(look::WEIGHT_AXIS))]);
        let optical = board.push(keys.get("TextStyleAxisBase"), vec![property(parent_id, V::Uint(style)), property(tag_key, V::Uint(look::OPTICAL_AXIS))]);
        (Texted { text: shows, style, color, weight, optical, decoration: None, css_text: None }, run)
    }

    /// Engine-drawn `select`: visual wrapper holding trigger row (display label + chevron `▾`)
    /// and initially hidden dropdown menu container (`__select_menu`) holding `option` children.
    fn select_records(board: &mut element::Writing<'p>, keys: &Keys, element: &'p ElementDecl, at: u32) -> (u32, Texted, u32, u32) {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let visual = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(at))]);
        board.boxed(visual);
        let mut visual_css = vec![
            property(parent_id, V::Uint(visual)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
            property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(look::SIZE_PERCENT)),
            property(keys.get("LayoutCssStyleBase::widthPercentPropertyKey"), V::Double(100.0)),
        ];
        if let Some(col) = Keywords::Direction.value("column") {
            visual_css.push(property(keys.get("LayoutCssStyleBase::flexDirectionPropertyKey"), V::Uint(col)));
        }
        board.push(keys.get("LayoutCssStyleBase"), visual_css);

        let trigger = board.push(
            keys.get("LayoutComponentBase"),
            vec![
                property(parent_id, V::Uint(visual)),
                property(keys.get("ComponentBase::namePropertyKey"), V::String("__select_trigger".to_owned())),
            ],
        );
        board.boxed(trigger);
        Self::set_pill_radius(board, keys, trigger, 8.0);
        let mut trigger_css = vec![
            property(parent_id, V::Uint(trigger)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_FLEX)),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
            property(keys.get("LayoutCssStyleBase::pressablePropertyKey"), V::Uint(1)),
            property(keys.get("LayoutCssStyleBase::minHeightKindPropertyKey"), V::Uint(look::LIMIT_POINTS)),
            property(keys.get("LayoutCssStyleBase::minHeightPropertyKey"), V::Double(40.0)),
            property(keys.get("LayoutCssStyleBase::paddingTopPropertyKey"), V::Double(8.0)),
            property(keys.get("LayoutCssStyleBase::paddingBottomPropertyKey"), V::Double(8.0)),
            property(keys.get("LayoutCssStyleBase::paddingLeftPropertyKey"), V::Double(12.0)),
            property(keys.get("LayoutCssStyleBase::paddingRightPropertyKey"), V::Double(12.0)),
        ];
        if let Some(row) = Keywords::Direction.value("row") {
            trigger_css.push(property(keys.get("LayoutCssStyleBase::flexDirectionPropertyKey"), V::Uint(row)));
        }
        if let Some(center) = Keywords::Align.value("center") {
            trigger_css.push(property(keys.get("LayoutCssStyleBase::alignItemsPropertyKey"), V::Uint(center)));
        }
        if let Some(between) = Keywords::Justify.value("space-between") {
            trigger_css.push(property(keys.get("LayoutCssStyleBase::justifyContentPropertyKey"), V::Uint(between)));
        }
        board.push(keys.get("LayoutCssStyleBase"), trigger_css);
        let (trigger_texted, trigger_run) = Self::control_text(board, keys, element, trigger, "");
        let (_chevron_texted, _) = Self::control_text(board, keys, element, trigger, "▾");

        let menu = board.push(
            keys.get("LayoutComponentBase"),
            vec![
                property(parent_id, V::Uint(visual)),
                property(keys.get("ComponentBase::namePropertyKey"), V::String("__select_menu".to_owned())),
            ],
        );
        board.boxed(menu);
        Self::set_pill_radius(board, keys, menu, 8.0);
        let mut menu_css = vec![
            property(parent_id, V::Uint(menu)),
            property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_NONE)),
            property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
        ];
        if let Some(col) = Keywords::Direction.value("column") {
            menu_css.push(property(keys.get("LayoutCssStyleBase::flexDirectionPropertyKey"), V::Uint(col)));
        }
        board.push(keys.get("LayoutCssStyleBase"), menu_css);
        let menu_fill = board.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(menu))]);
        board.push(
            keys.get("SolidColorBase"),
            vec![
                property(parent_id, V::Uint(menu_fill)),
                property(keys.get("SolidColorBase::colorValuePropertyKey"), V::Color(0xFFFFFFFF)),
            ],
        );
        (visual, trigger_texted, trigger_run, menu)
    }

    /// Engine-drawn `option` label text inside its row box `at`.
    fn option_records(board: &mut element::Writing<'p>, keys: &Keys, element: &'p ElementDecl, at: u32) -> (Texted, u32) {
        Self::control_text(board, keys, element, at, "")
    }

    /// The records of what a screen reader is told of `element`
    /// ([`semantics`]), drawn as `drawn`: one under its text, and one under
    /// its box when it has a role, each hidden as `heard` says, written in
    /// the record when that is fixed and the machine's to write when it is
    /// not ([`semantics::Hidden`]). Each label, role, `disabled=`,
    /// `checked=` and hidden state the machine works out, and its targets.
    #[allow(clippy::too_many_arguments)]
    fn semantic_records(
        &mut self,
        board: &mut element::Writing<'p>,
        keys: &Keys,
        viewed: &Viewed<'p>,
        element: &'p ElementDecl,
        read: &Read<'p>,
        heard: &Row<'p>,
        drawn: Drawn,
        inherited_hidden: bool,
    ) -> Result<Vec<(&'p str, Vec<(Target, bool)>)>, super::Stop> {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let label_key = keys.get("SemanticDataBase::labelPropertyKey");
        let role_key = keys.get("SemanticDataBase::rolePropertyKey");
        let hidden_key = keys.get("SemanticDataBase::isHiddenPropertyKey");
        let state_key = keys.get("SemanticDataBase::stateFlagsPropertyKey");
        let mut bound = Vec::new();
        // A label: written out, in the record; worked out, the machine's.
        let labelled = |emit: &mut Self, properties: &mut Vec<RuntimeProperty>, label: &'p Expr| -> Result<bool, super::Stop> {
            match semantics::written(emit.m(), label) {
                Some(value) => {
                    properties.push(property(label_key, emit.held(viewed, element.span, words::LABEL, ValueKind::Text, &value)?));
                    Ok(false)
                }
                None => Ok(true),
            }
        };
        if let (Some(label), Some(text_id), Some(hidden)) = (read.text, drawn.local(Record::Text), heard.text_hidden.as_ref()) {
            let mut properties = vec![property(parent_id, V::Uint(text_id))];
            let mut worked = false;
            // Its label written out is its role and label; written by the
            // machine, the label else its words is both, and until then the
            // engine reads its words ([`semantics::spoken`]).
            if let Some(label) = label {
                worked = labelled(self, &mut properties, label)?;
                if !worked {
                    properties.push(property(role_key, V::Uint(primer_plan::property::semantics::ROLE_TEXT)));
                }
            }
            if hidden.fixed() == Some(true) {
                properties.push(property(state_key, V::Uint(semantics::HIDDEN)));
            }
            let record = board.push(keys.get("SemanticDataBase"), properties);
            if worked {
                let label = Target { local_id: record, property: label_key, kind: ValueKind::Text };
                let role = Target { local_id: record, property: role_key, kind: ValueKind::TextRole };
                bound.push((words::LABEL, vec![(label, false), (role, false)]));
            }
            if hidden.fixed().is_none() {
                bound.push((semantics::TEXT_HIDDEN_KEY, vec![(Target { local_id: record, property: hidden_key, kind: ValueKind::Bool }, false)]));
            }
        }
        if let Some(read) = read.record {
            let mut properties = vec![property(parent_id, V::Uint(drawn.at))];
            let (mut traits, mut state) = (0, 0);
            if let Role::Written(role) = read.role {
                properties.push(property(role_key, V::Uint(role)));
                // A role worked out is a button's while it is one
                // ([`ValueKind::Enablable`]).
                if read.names
                    || role == primer_plan::property::semantics::ROLE_TEXT_FIELD
                    || role == primer_plan::property::semantics::ROLE_SWITCH
                    || role == primer_plan::property::semantics::ROLE_SLIDER
                    || element.select.is_some()
                {
                    traits |= primer_plan::property::semantics::ENABLABLE;
                }
                if role == primer_plan::property::semantics::ROLE_RADIO || role == primer_plan::property::semantics::ROLE_SWITCH {
                    traits |= semantics::CHECKABLE;
                }
            }
            let worked_label = match read.label {
                Some(label) => labelled(self, &mut properties, label)?,
                None => false,
            };
            let worked_disabled = match read.disabled.map(|disabled| semantics::written(self.m(), disabled)) {
                Some(Some(Value::Bool(true))) => {
                    state |= semantics::DISABLED;
                    false
                }
                Some(None) => true,
                _ => false,
            };
            let worked_checked = match read.checked.map(|checked| semantics::written(self.m(), checked)) {
                Some(Some(Value::Bool(true))) => {
                    state |= semantics::CHECKED;
                    false
                }
                Some(None) => true,
                _ => false,
            };
            if heard.hidden.fixed() == Some(true) {
                state |= semantics::HIDDEN;
            }
            // A field's text is read as its value, but never a field's
            // that hides it: that one's record is obscured and has none.
            let field_value = match &element.input {
                Some(input) if input.kind.hides_text() => {
                    state |= semantics::OBSCURED;
                    false
                }
                Some(_) => true,
                None => false,
            };
            if traits != 0 {
                properties.push(property(keys.get("SemanticDataBase::traitFlagsPropertyKey"), V::Uint(traits)));
            }
            if state != 0 {
                properties.push(property(state_key, V::Uint(state)));
            }
            let record = board.push(keys.get("SemanticDataBase"), properties);
            if worked_label {
                bound.push((words::LABEL, vec![(Target { local_id: record, property: label_key, kind: ValueKind::Text }, false)]));
            }
            if field_value {
                let property = keys.get("SemanticDataBase::valuePropertyKey");
                bound.push((primer_plan::property::words::VALUE, vec![(Target { local_id: record, property, kind: ValueKind::Text }, false)]));
            } else if element.slider.is_some() {
                let property = keys.get("SemanticDataBase::valuePropertyKey");
                bound.push((primer_plan::property::words::CONTROL_VALUE, vec![(Target { local_id: record, property, kind: ValueKind::Text }, false)]));
            } else if element.select.is_some() {
                let property = keys.get("SemanticDataBase::valuePropertyKey");
                bound.push((primer_plan::property::words::CONTROL_SELECT_DISPLAY, vec![(Target { local_id: record, property, kind: ValueKind::Text }, false)]));
            } else if element.progress.is_some() {
                let property = keys.get("SemanticDataBase::valuePropertyKey");
                bound.push((primer_plan::property::words::CONTROL_PROGRESS_VALUE, vec![(Target { local_id: record, property, kind: ValueKind::Text }, false)]));
            }
            if let Role::Worked = read.role {
                let role = Target { local_id: record, property: role_key, kind: ValueKind::Role };
                let traits = read.names.then(|| Target { local_id: record, property: keys.get("SemanticDataBase::traitFlagsPropertyKey"), kind: ValueKind::Enablable });
                bound.push((words::ROLE, [Some(role), traits].into_iter().flatten().map(|target| (target, false)).collect())); // unmetered: two at most
            }
            if heard.hidden.fixed().is_none() || (inherited_hidden && heard.hidden.fixed() != Some(true)) {
                bound.push((semantics::HIDDEN_KEY, vec![(Target { local_id: record, property: hidden_key, kind: ValueKind::Bool }, false)]));
            }
            if worked_disabled {
                let property = keys.get("SemanticDataBase::isDisabledPropertyKey");
                bound.push((words::DISABLED, vec![(Target { local_id: record, property, kind: ValueKind::Bool }, false)]));
            }
            if worked_checked {
                let property = keys.get("SemanticDataBase::isCheckedPropertyKey");
                bound.push((words::CHECKED, vec![(Target { local_id: record, property, kind: ValueKind::CheckState }, false)]));
            }
        }
        Ok(bound)
    }

    /// A `spacer`'s starting grow, [`look::SPACER_GROW`], written at `span`
    /// in the layout record of `drawn` through the one path a written
    /// `flex-grow` takes ([`Self::aimed`]).
    fn grown(&mut self, board: &mut impl Records, keys: &Keys, viewed: &Viewed<'p>, drawn: Drawn, span: Span) -> Gen {
        let (Some(grow), Some(value)) = (look::property("flex-grow"), Value::number(look::SPACER_GROW)) else {
            return Err(self.fault("a spacer's grow the look does not hold"));
        };
        self.aimed(board, keys, viewed, drawn, grow, span, &value)?;
        Ok(())
    }

    /// The sides of `symbol`'s box that are not written on its element
    /// ([`Symbol::written`]), each `max-content` in its layout record: the
    /// engine sizes the box to the drawing's box of the compiler's own
    /// beneath it ([`Self::symbol_records`]) and the padding and border
    /// around that, whatever they hold as the view runs, as a picture
    /// sizes an `image`'s box. A side left `auto` would be stretched
    /// across its parent. The drawing is scaled into its box when the
    /// plan is made, so a box made smaller than it would clip it: its
    /// least size each way ([`Symbol::least`]) is its `min-width` and
    /// `min-height`, which a `min-` of its look is in already, so no
    /// `flex`, `flex-shrink` or `flex-basis` makes it smaller. On a side
    /// whose padding or border is worked out as the view runs it has
    /// none, and none is written: the engine's automatic minimum of a
    /// flex item that clips, which is no scroll container, is the box's
    /// content, the drawing and them as they then are. Unless
    /// `shrink_given` (a `flex-shrink` or a `flex` of its look), its flex
    /// shrink is 0 too, so a tight row leaves the box its own size. The
    /// box, a flex box ([`look::layout`]), centers the
    /// drawing's box both ways in its content box, so a box grown past
    /// the drawing (`flex-grow`, `flex`, a larger `flex-basis`) keeps the
    /// icon in its middle, as a side written larger than the drawing's
    /// shape does; a `justify-content` or `align-items` of its look,
    /// written after, moves it. Where it is placed ([`Self::symbol_placed`])
    /// is its own here, and its host's when it is a component's root.
    fn symbol_sized(board: &mut element::Writing<'p>, keys: &Keys, drawn: Drawn, least: (Option<f64>, Option<f64>), written: (bool, bool), shrink_given: bool) {
        Self::symbol_placed(board, keys, drawn.layout, least, written, shrink_given);
        for (key, keywords) in [("LayoutCssStyleBase::justifyContentPropertyKey", Keywords::Justify), ("LayoutCssStyleBase::alignItemsPropertyKey", Keywords::Align)] { // unmetered: two
            if let Some(center) = keywords.value("center") {
                board.put(drawn.layout, keys.get(key), V::Uint(center));
            }
        }
    }

    /// Where `symbol`'s box is placed, in the layout record `layout`: its
    /// own, or its host's when it is a component's root, which owns its
    /// outer box ([`Fit`]): each side not `written` `max-content`, its
    /// least size ([`Symbol::least`]) its `min-width` and `min-height` on
    /// each side that has one, and, unless `shrink_given`, a flex shrink
    /// of 0 ([`Self::symbol_sized`]).
    fn symbol_placed(board: &mut impl Records, keys: &Keys, layout: u32, least: (Option<f64>, Option<f64>), written: (bool, bool), shrink_given: bool) {
        let (across, down) = written;
        for (written, kind) in [(across, "LayoutCssStyleBase::widthKindPropertyKey"), (down, "LayoutCssStyleBase::heightKindPropertyKey")] { // unmetered: two
            if !written {
                board.set(layout, keys.get(kind), V::Uint(SIZE_MAX_CONTENT));
            }
        }
        let (wide, tall) = least;
        for (kind, key, least) in [ // unmetered: two
            ("LayoutCssStyleBase::minWidthKindPropertyKey", "LayoutCssStyleBase::minWidthPropertyKey", wide),
            ("LayoutCssStyleBase::minHeightKindPropertyKey", "LayoutCssStyleBase::minHeightPropertyKey", tall),
        ] {
            let Some(least) = least else { continue };
            board.put(layout, keys.get(kind), V::Uint(LIMIT_POINTS));
            board.put(layout, keys.get(key), V::Double(stored(least)));
        }
        if !shrink_given {
            board.set(layout, keys.get("LayoutCssStyleBase::flexShrinkPropertyKey"), V::Double(0.0));
        }
    }

    /// The objects of the tags a library brings in that name `element`
    /// ([`ElementDecl::tags`]), each the engine's object of the kind its
    /// library's `engine=` names, with each property its settings give
    /// and the flags those properties need ([`ENGINE_FLAGS`]), and each tag
    /// beneath it an object under its own. A tag's object goes under the
    /// element's record its kind belongs under: a text modifier under the
    /// element's text, `text`, and any other under its box, `at`.
    fn tag_records(&mut self, writing: &mut element::Writing<'p>, keys: &Keys, element: &'p ElementDecl, text: Option<u32>, at: u32, tagged: &mut Vec<(u32, &'p TagDecl)>) -> Gen {
        for tag in self.m().each(&element.tags) {
            let under = if TEXT_KINDS.contains(&tag.engine.as_str()) { // unmetered: a fixed list of kinds
                match text {
                    Some(text) => text,
                    None => return Err(self.fault("a text modifier on an element that shows no text")),
                }
            } else {
                at
            };
            self.tag_record(writing, keys, tag, under, tagged)?;
        }
        Ok(())
    }

    /// One tag's object under the record `parent`, and the objects of the
    /// tags beneath it under its own ([`Self::tag_records`]).
    fn tag_record(&mut self, writing: &mut element::Writing<'p>, keys: &Keys, tag: &'p TagDecl, parent: u32, tagged: &mut Vec<(u32, &'p TagDecl)>) -> Gen {
        self.deeper()?;
        let engine = tag.engine.as_str();
        let key = |emit: &mut Self, symbol: String| {
            emit.meter.charge(symbol.len());
            Keys::engine(&symbol).ok_or_else(|| emit.fault(&format!("the engine has no `{symbol}`")))
        };
        let kind = key(self, format!("{engine}Base"))?;
        let mut properties = vec![property(keys.get("ComponentBase::parentIdPropertyKey"), V::Uint(parent))];
        if let Some(id) = &tag.id {
            self.meter.charge(id.text.len());
            properties.push(property(keys.get("ComponentBase::namePropertyKey"), V::String(id.text.clone())));
        }
        // unmetered: a fixed table
        let flagged = ENGINE_FLAGS.iter().find(|(kind, _, _)| *kind == engine);
        let mut bits = 0u32;
        for (name, value) in self.m().each(&tag.settings) {
            let property_key = key(self, format!("{engine}Base::{name}PropertyKey"))?;
            properties.push(property(
                property_key,
                match *value {
                    TagValue::Number(number) => V::Double(stored(number)),
                    TagValue::Choice(chosen) => V::Uint(chosen),
                },
            ));
            if let Some((_, _, set)) = flagged {
                // unmetered: a fixed table
                bits |= set.iter().filter(|(property, _)| property == name).fold(0, |bits, (_, bit)| bits | bit);
            }
        }
        if let Some((_, _, set)) = flagged {
            for join in self.m().each(&tag.joins) {
                for frame in self.m().each(&join.frames) {
                    for keyed in self.m().each(&frame.keys) {
                        // unmetered: a fixed table
                        bits |= set.iter().filter(|(property, _)| *property == keyed.property.as_str()).fold(0, |bits, (_, bit)| bits | bit);
                    }
                }
            }
        }
        if let Some((_, flag_name, _)) = flagged {
            properties.push(property(key(self, format!("{engine}Base::{flag_name}PropertyKey"))?, V::Uint(bits)));
        }
        let record = writing.push(kind, properties);
        if !tag.joins.is_empty() {
            tagged.push((record, tag));
        }
        for child in self.m().each(&tag.children) {
            self.tag_record(writing, keys, child, record, tagged)?;
        }
        self.shallower();
        Ok(())
    }

    /// The records of `symbol`'s icon under its box `at`, the editor's
    /// stage icon in the engine's records: a box of the compiler's own in
    /// the box's content box, the drawing's box ([`Symbol::size`]), which
    /// the engine places inside the padding and border whatever they hold
    /// as the view runs, as it places an `image`'s picture; under it one
    /// node that places the drawing's view box whole and centered there,
    /// by one scale for both sides and a move, and beneath it each shape
    /// as the
    /// drawing's own numbers, its paths, its paints and its clips. Each
    /// clip is the engine's clip over the shape it cuts, naming a shape of
    /// its contours that draws nothing. A stroke scales with the drawing.
    ///
    /// The engine draws a host's shapes as they are written, the first on
    /// top, so the drawing's last shape is written first, and a shape's
    /// stroke drawn apart from its fill before the fill. A paint left to
    /// the current color is drawn in the element's `color`, at the
    /// paint's own opacity, which is its shape's: a shape's stroke is
    /// drawn apart when its opacity is not its fill's, or when it strokes
    /// contours of its own (a dash). Every other paint keeps its color.
    /// The colors that follow `color`, by their local ids, are pushed to
    /// [`Board::paints`], and their place there is given.
    fn push_bound(
        &self,
        bound_out: &mut Vec<(&'p str, Vec<(Target, bool)>)>,
        key: &'p str,
        target: (Target, bool),
    ) {
        self.meter.charge(bound_out.len());
        if let Some((_, targets)) = bound_out.iter_mut().find(|(existing, _)| *existing == key) { // unmetered: charged above
            targets.push(target);
        } else {
            bound_out.push((key, vec![target]));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_shader_inputs(
        &self,
        writing: &mut element::Writing<'p>,
        keys: &Keys,
        parent_id: u16,
        shader_node: u32,
        inputs: &'p [crate::checked::ShaderInput],
        inherits: look::Inherits<'_>,
        bound_out: &mut Vec<(&'p str, Vec<(Target, bool)>)>,
        mut recorded: Option<&mut HashMap<String, (u32, crate::checked::ShaderInputKind)>>,
    ) {
        let name_key = keys.get("ComponentBase::namePropertyKey");
        for input in self.m().each(inputs) {
            match &input.value {
                crate::checked::ShaderInputValue::Image(picture) => {
                    let input_node = writing.push(
                        keys.get("ShaderInputImageBase"),
                        vec![
                            property(parent_id, V::Uint(shader_node)),
                            property(name_key, V::String(input.name.text.clone())),
                        ],
                    );
                    writing.drew_shader_image(input_node, picture);
                }
                crate::checked::ShaderInputValue::ImageChoices(_, pictures) => {
                    let input_node = writing.push(
                        keys.get("ShaderInputImageBase"),
                        vec![
                            property(parent_id, V::Uint(shader_node)),
                            property(name_key, V::String(input.name.text.clone())),
                        ],
                    );
                    for picture in self.m().each(pictures) {
                        writing.drew_shader_image_choice(picture);
                    }
                    self.push_bound(
                        bound_out,
                        input.binding_key.as_str(),
                        (
                            Target {
                                local_id: input_node,
                                property: keys.get("ShaderInputImageBase::assetIdPropertyKey"),
                                kind: ValueKind::ImageAsset,
                            },
                            false,
                        ),
                    );
                }
                crate::checked::ShaderInputValue::Video(video) => {
                    let input_node = writing.push(
                        keys.get("ShaderInputVideoBase"),
                        vec![
                            property(parent_id, V::Uint(shader_node)),
                            property(name_key, V::String(input.name.text.clone())),
                        ],
                    );
                    writing.drew_shader_video(input_node, video);
                }
                crate::checked::ShaderInputValue::VideoChoices(_, videos) => {
                    let input_node = writing.push(
                        keys.get("ShaderInputVideoBase"),
                        vec![
                            property(parent_id, V::Uint(shader_node)),
                            property(name_key, V::String(input.name.text.clone())),
                        ],
                    );
                    for video in self.m().each(videos) {
                        writing.drew_shader_video_choice(video);
                    }
                    self.push_bound(
                        bound_out,
                        input.binding_key.as_str(),
                        (
                            Target {
                                local_id: input_node,
                                property: keys.get("ShaderInputVideoBase::assetIdPropertyKey"),
                                kind: ValueKind::VideoAsset,
                            },
                            false,
                        ),
                    );
                }
                crate::checked::ShaderInputValue::Vec(vals) => {
                    let mut props = vec![
                        property(parent_id, V::Uint(shader_node)),
                        property(name_key, V::String(input.name.text.clone())),
                    ];
                    let input_node = match input.kind {
                        crate::checked::ShaderInputKind::Vec2 => {
                            if let Some(&x) = vals.first() {
                                props.push(property(keys.get("ShaderInputVec2Base::xPropertyKey"), V::Double(x)));
                            }
                            if let Some(&y) = vals.get(1) {
                                props.push(property(keys.get("ShaderInputVec2Base::yPropertyKey"), V::Double(y)));
                            }
                            writing.push(keys.get("ShaderInputVec2Base"), props)
                        }
                        crate::checked::ShaderInputKind::Vec3 => {
                            if let Some(&x) = vals.first() {
                                props.push(property(keys.get("ShaderInputVec3Base::xPropertyKey"), V::Double(x)));
                            }
                            if let Some(&y) = vals.get(1) {
                                props.push(property(keys.get("ShaderInputVec3Base::yPropertyKey"), V::Double(y)));
                            }
                            if let Some(&z) = vals.get(2) {
                                props.push(property(keys.get("ShaderInputVec3Base::zPropertyKey"), V::Double(z)));
                            }
                            writing.push(keys.get("ShaderInputVec3Base"), props)
                        }
                        _ => {
                            if let Some(&x) = vals.first() {
                                props.push(property(keys.get("ShaderInputVec4Base::xPropertyKey"), V::Double(x)));
                            }
                            if let Some(&y) = vals.get(1) {
                                props.push(property(keys.get("ShaderInputVec4Base::yPropertyKey"), V::Double(y)));
                            }
                            if let Some(&z) = vals.get(2) {
                                props.push(property(keys.get("ShaderInputVec4Base::zPropertyKey"), V::Double(z)));
                            }
                            if let Some(&w) = vals.get(3) {
                                props.push(property(keys.get("ShaderInputVec4Base::wPropertyKey"), V::Double(w)));
                            }
                            writing.push(keys.get("ShaderInputVec4Base"), props)
                        }
                    };
                    if let Some(map) = recorded.as_deref_mut() {
                        map.insert(input.name.text.clone(), (input_node, input.kind));
                    }
                }
                crate::checked::ShaderInputValue::Value(_) => {
                    let (type_key_name, prop_key_name, value_kind) = match input.kind {
                        crate::checked::ShaderInputKind::Float => (
                            "ShaderInputFloatBase",
                            "ShaderInputFloatBase::valuePropertyKey",
                            ValueKind::Number,
                        ),
                        crate::checked::ShaderInputKind::Color => (
                            "ShaderInputColorBase",
                            "ShaderInputColorBase::colorValuePropertyKey",
                            ValueKind::Color,
                        ),
                        crate::checked::ShaderInputKind::Bool => (
                            "ShaderInputBoolBase",
                            "ShaderInputBoolBase::valuePropertyKey",
                            ValueKind::Bool,
                        ),
                        // `ShaderInputIntBase::valuePropertyKey` (63042) is `FieldKind::Double`
                        // in the engine schema, so `nux-engine` requires `BorrowedValue::Number`
                        // (exact for integers in `-16_777_216..=16_777_216`; see `nux-engine/src/shader.rs`).
                        crate::checked::ShaderInputKind::Int
                        | crate::checked::ShaderInputKind::Uint => (
                            "ShaderInputIntBase",
                            "ShaderInputIntBase::valuePropertyKey",
                            ValueKind::Number,
                        ),
                        crate::checked::ShaderInputKind::Vec2
                        | crate::checked::ShaderInputKind::Vec3
                        | crate::checked::ShaderInputKind::Vec4
                        | crate::checked::ShaderInputKind::Image
                        | crate::checked::ShaderInputKind::Video => continue,
                    };
                    let prop_key = keys.get(prop_key_name);
                    let mut props = vec![
                        property(parent_id, V::Uint(shader_node)),
                        property(name_key, V::String(input.name.text.clone())),
                    ];
                    let fixed = look::shader_input_fixed(self.m(), &self.program.tokens, input, inherits);
                    if let Some(value) = fixed.as_ref().and_then(|value| value_kind.written(value)) {
                        props.push(property(prop_key, record_value(value)));
                    }
                    let input_node = writing.push(keys.get(type_key_name), props);
                    if let Some(map) = recorded.as_deref_mut() {
                        map.insert(input.name.text.clone(), (input_node, input.kind));
                    }
                    if fixed.is_none() {
                        self.push_bound(
                            bound_out,
                            input.binding_key.as_str(),
                            (Target { local_id: input_node, property: prop_key, kind: value_kind }, false),
                        );
                    }
                }
            }
        }
    }

    fn symbol_records(board: &mut element::Writing<'p>, keys: &Keys, at: u32, symbol: &Symbol) -> (usize, usize) {
        let (across, down) = symbol.view;
        let (width, height) = symbol.size;
        let scale = (width / across).min(height / down);
        let placed = ((width - across * scale) / 2.0, (height - down * scale) / 2.0);
        let node = Self::drawing_box(board, keys, at, symbol.size, placed, (scale, scale));
        let from = board.paints.len();
        Self::shape_records(board, keys, node, &symbol.shapes, &[]);
        (from, board.paints.len())
    }

    /// The records of `svg`'s drawing under its box `at`, as a `symbol`'s
    /// icon is ([`Self::symbol_records`]): the drawing's box, a node that
    /// fits its `viewBox` there as its `preserveAspectRatio` says
    /// ([`Svg::placed`]), and
    /// beneath that a node for each part, named by its `id`, or by its tag
    /// with none, each part's shapes under its node. The engine draws the
    /// first written on top, so the last part is written first, each
    /// part's own parts and shapes last first too. A part's node is where
    /// its parent's is: its moves are in its shapes' points, which are the
    /// drawing's own numbers (`check::svg::drawn_in`), so the node that
    /// fits the `viewBox` alone places its origin.
    ///
    /// A part its animation moves (UNIV-7827) has its move on its node: the
    /// plain nodes of the moves above it first ([`SvgMoved::above`]), then
    /// its own at its origin, moved, turned and scaled as it rests. A paint
    /// a key reaches is written in its own color, `current` giving the
    /// color a paint left to `currentColor` rests at, so the key has a
    /// record of its own to land in; with none, it keeps following the
    /// `svg`'s `color`, and its animation is refused ([`Self::parts_animated`]).
    /// The records a key lands in are given, by part.
    fn svg_records(board: &mut element::Writing<'p>, keys: &Keys, at: u32, svg: &'p Svg, current: Option<u32>) -> ((usize, usize), PartRecords) {
        use primer_plan::property::app_keys;
        let (vb_x, vb_y, vb_w, vb_h) = svg.view_box;
        let (fit_mode, align_x, align_y) = match svg.fit {
            crate::checked::SvgFit::Fill => (app_keys::SVG_FIT_MODE_FILL, 0.5, 0.5),
            crate::checked::SvgFit::Scaled { x, y, slice } => (
                if slice { app_keys::SVG_FIT_MODE_SLICE } else { app_keys::SVG_FIT_MODE_MEET },
                x,
                y,
            ),
        };
        let node = if svg.responsive {
            let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
            board.push(
                keys.get("NodeBase"),
                vec![
                    property(parent_id, V::Uint(at)),
                    property(app_keys::PROP_SVG_VIEWBOX_X, V::Double(stored(vb_x))),
                    property(app_keys::PROP_SVG_VIEWBOX_Y, V::Double(stored(vb_y))),
                    property(app_keys::PROP_SVG_VIEWBOX_W, V::Double(stored(vb_w))),
                    property(app_keys::PROP_SVG_VIEWBOX_H, V::Double(stored(vb_h))),
                    property(app_keys::PROP_SVG_FIT_MODE, V::Uint(fit_mode)),
                    property(app_keys::PROP_SVG_ALIGN_X, V::Double(stored(align_x))),
                    property(app_keys::PROP_SVG_ALIGN_Y, V::Double(stored(align_y))),
                    property(app_keys::PROP_SVG_FIT_RUNTIME, V::Bool(true)),
                ],
            )
        } else {
            // Worked out and held to a 32-bit float's range by the checker
            // (`check::svg`), and written as it is.
            let placed = svg.placed;
            let node = Self::drawing_box(board, keys, at, svg.size, (f64::from(placed.x), f64::from(placed.y)), (f64::from(placed.scale_x), f64::from(placed.scale_y)));
            board.set(node, app_keys::PROP_SVG_VIEWBOX_X, V::Double(stored(vb_x)));
            board.set(node, app_keys::PROP_SVG_VIEWBOX_Y, V::Double(stored(vb_y)));
            board.set(node, app_keys::PROP_SVG_VIEWBOX_W, V::Double(stored(vb_w)));
            board.set(node, app_keys::PROP_SVG_VIEWBOX_H, V::Double(stored(vb_h)));
            board.set(node, app_keys::PROP_SVG_FIT_MODE, V::Uint(fit_mode));
            board.set(node, app_keys::PROP_SVG_ALIGN_X, V::Double(stored(align_x)));
            board.set(node, app_keys::PROP_SVG_ALIGN_Y, V::Double(stored(align_y)));
            node
        };
        let from = board.paints.len();
        // Each paint a key reaches, by its part.
        let mut keyed: HashMap<Span, Vec<&'p str>> = HashMap::new();
        fn reached<'k>(meter: &Meter, paints: &'k [KeyedPaint], keyed: &mut HashMap<Span, Vec<&'k str>>) {
            for paint in meter.each(paints) {
                for target in meter.each(&paint.shapes) {
                    keyed.entry(target.part).or_default().push(paint.property.as_str());
                }
            }
        }
        fn each<'k>(meter: &Meter, parts: &'k [ElementDecl], keyed: &mut HashMap<Span, Vec<&'k str>>) {
            for part in meter.each(parts).filter_map(|part| part.part.as_ref()) {
                reached(meter, &part.keyed, keyed);
                each(meter, &part.parts, keyed);
            }
        }
        reached(board.meter, &svg.keyed, &mut keyed);
        each(board.meter, &svg.parts, &mut keyed);
        let mut records = PartRecords::default();
        for part in board.meter.each(svg.parts.iter().rev()) {
            Self::part_records(board, keys, node, part, current, &keyed, &mut records);
        }
        ((from, board.paints.len()), records)
    }

    /// `element`'s node, a part's, under `parent`, and beneath it its
    /// shapes and its own parts, last first ([`Self::svg_records`]).
    fn part_records(board: &mut element::Writing<'p>, keys: &Keys, parent: u32, element: &ElementDecl, current: Option<u32>, keyed: &HashMap<Span, Vec<&str>>, records: &mut PartRecords) {
        let Some(part) = &element.part else { return };
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let mut parent = parent;
        let mut properties = vec![property(keys.get("ComponentBase::namePropertyKey"), V::String(element.part_name().to_owned()))];
        let mut origin_nodes = OriginNodes::default();
        if let Some(moved) = &part.moved {
            for (nth, above) in board.meter.each(moved.above.iter().enumerate()) {
                let mut moves = vec![property(parent_id, V::Uint(parent))];
                Self::node_move(keys, &mut moves, (above.x, above.y), above.rotation, (above.scale_x, above.scale_y));
                parent = board.push(keys.get("NodeBase"), moves);
                if nth == 0 && moved.keyed_origin.as_ref().is_some_and(|keyed| keyed.keys_above) {
                    origin_nodes.above = Some(parent);
                }
            }
            let at = match &moved.keyed_origin {
                Some(keyed) if keyed.keys_origin => {
                    let mut origin_props = vec![property(parent_id, V::Uint(parent))];
                    Self::node_move(keys, &mut origin_props, keyed.rest_origin, 0.0, (1.0, 1.0));
                    parent = board.push(keys.get("NodeBase"), origin_props);
                    origin_nodes.origin = Some(parent);
                    if keyed.translate_keyed { moved.translate } else { (0.0, 0.0) }
                }
                _ if moved.separate_origin => {
                    let mut origin_props = vec![property(parent_id, V::Uint(parent))];
                    Self::node_move(keys, &mut origin_props, moved.at, 0.0, (1.0, 1.0));
                    parent = board.push(keys.get("NodeBase"), origin_props);
                    moved.translate
                }
                _ => (moved.at.0 + moved.translate.0, moved.at.1 + moved.translate.1),
            };
            Self::node_move(keys, &mut properties, at, moved.rotate.to_radians(), moved.scale);
        }
        properties.insert(0, property(parent_id, V::Uint(parent)));
        if part.opacity.to_bits() != 1.0_f64.to_bits() {
            properties.push(property(keys.get("WorldTransformComponentBase::opacityPropertyKey"), V::Double(stored(part.opacity))));
        }
        let node = board.push(keys.get("NodeBase"), properties);
        records.nodes.insert(element.span, node);
        let mut child_parent = node;
        if let Some(moved) = &part.moved
            && moved.keyed_origin.as_ref().is_some_and(|keyed| keyed.keys_inverse)
        {
            let inverse = board.push(keys.get("NodeBase"), vec![property(parent_id, V::Uint(node))]);
            origin_nodes.inverse = Some(inverse);
            child_parent = inverse;
        }
        if origin_nodes.above.is_some() || origin_nodes.origin.is_some() || origin_nodes.inverse.is_some() {
            records.origins.insert(element.span, origin_nodes);
        }
        // A paint a key lands in keeps a color of its own.
        let reached = keyed.get(&element.span);
        let own = |paint: SymbolPaint| match current {
            Some(color) if paint.current => SymbolPaint { color: faded(color, alpha(color) * alpha(paint.color)), current: false },
            _ => paint,
        };
        let shapes: Vec<SymbolShape> = board
            .meter
            .each(&part.shapes)
            .map(|shape| {
                let mut shape = shape.clone();
                if reached.is_some_and(|reached| reached.contains(&"fill")) {
                    shape.fill = shape.fill.map(own);
                }
                if reached.is_some_and(|reached| reached.contains(&"stroke")) {
                    shape.stroke = shape.stroke.map(|stroke| SymbolStroke { paint: own(stroke.paint), ..stroke });
                }
                shape
            })
            .collect();
        // A `path` whose `d` is keyed writes a vertex with handles wherever
        // any `d` it is keyed to has one there, so each key has its record.
        let curved = part.shaped.as_ref().map(|shaped| keyed_curves(board.meter, &shapes, shaped)).unwrap_or_default();
        let written = Self::shape_records(board, keys, child_parent, &shapes, &curved);
        for ids in board.meter.each(&written) {
            for &shape_node in board.meter.each(&ids.shapes) {
                records.shape_nodes.push(shape_node);
            }
        }
        records.shapes.insert(element.span, written);
        for child in board.meter.each(part.parts.iter().rev()) {
            Self::part_records(board, keys, child_parent, child, current, keyed, records);
        }
    }

    /// A node's move, turn and scale in `properties`, each where it is not
    /// the engine's own starting value.
    fn node_move(keys: &Keys, properties: &mut Vec<RuntimeProperty>, at: (f64, f64), rotation: f64, scale: (f64, f64)) {
        let numbers = [
            ("NodeBase::xPropertyKey", at.0, 0.0),
            ("NodeBase::yPropertyKey", at.1, 0.0),
            ("TransformComponentBase::rotationPropertyKey", rotation, 0.0),
            ("TransformComponentBase::scaleXPropertyKey", scale.0, 1.0),
            ("TransformComponentBase::scaleYPropertyKey", scale.1, 1.0),
        ];
        for (name, number, starting) in numbers { // unmetered: five
            if number.to_bits() != f64::to_bits(starting) {
                properties.push(property(keys.get(name), V::Double(stored(number))));
            }
        }
    }

    /// The drawing's box under `at`, `size` points, and in it the node a
    /// drawing's numbers are placed by, at `placed` and by `scale`: its
    /// local id.
    fn drawing_box(board: &mut element::Writing<'p>, keys: &Keys, at: u32, size: (f64, f64), placed: (f64, f64), scale: (f64, f64)) -> u32 {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let (width, height) = size;
        // The drawing's box: a block, as a `text`'s words' box is, of the
        // drawing's size in points, which never shrinks in the symbol's
        // box. No element of the view, no object, no address.
        let held = board.push(keys.get("LayoutComponentBase"), vec![property(parent_id, V::Uint(at))]);
        board.boxed(held);
        board.push(
            keys.get("LayoutCssStyleBase"),
            vec![
                property(parent_id, V::Uint(held)),
                property(keys.get("LayoutCssStyleBase::displayPropertyKey"), V::Uint(DISPLAY_BLOCK)),
                property(keys.get("LayoutCssStyleBase::boxSizingPropertyKey"), V::Uint(look::BORDER_BOX)),
                property(keys.get("LayoutCssStyleBase::widthKindPropertyKey"), V::Uint(SIZE_POINTS)),
                property(keys.get("LayoutCssStyleBase::widthPropertyKey"), V::Double(stored(width))),
                property(keys.get("LayoutCssStyleBase::heightKindPropertyKey"), V::Uint(SIZE_POINTS)),
                property(keys.get("LayoutCssStyleBase::heightPropertyKey"), V::Double(stored(height))),
                property(keys.get("LayoutCssStyleBase::flexShrinkPropertyKey"), V::Double(0.0)),
            ],
        );
        board.push(
            keys.get("NodeBase"),
            vec![
                property(parent_id, V::Uint(held)),
                property(keys.get("NodeBase::xPropertyKey"), V::Double(stored(placed.0))),
                property(keys.get("NodeBase::yPropertyKey"), V::Double(stored(placed.1))),
                property(keys.get("TransformComponentBase::scaleXPropertyKey"), V::Double(stored(scale.0))),
                property(keys.get("TransformComponentBase::scaleYPropertyKey"), V::Double(stored(scale.1))),
            ],
        )
    }

    /// Each of `shapes` under `node`, the last written first, so the first
    /// written draws beneath: its paths, its paints and its clips
    /// ([`Self::symbol_records`]). The records a key lands in are given,
    /// for each shape in its written order.
    /// `curved` says, vertex by vertex of a shape's own contours, which is
    /// written with handles whatever their lengths; empty names none.
    fn shape_records(board: &mut element::Writing<'p>, keys: &Keys, node: u32, shapes: &[SymbolShape], curved: &[bool]) -> Vec<ShapeIds> {
        let meter = board.meter;
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let mut written = Vec::new();
        for shape in meter.each(shapes.iter().rev()) {
            let mut ids = ShapeIds::default();
            // Each clip's own shape, which draws nothing, once for the
            // shape it cuts and its stroke drawn apart.
            let mut sources = Vec::new();
            for clip in meter.each(&shape.clips) {
                let source = board.push(keys.get("ShapeBase"), vec![property(parent_id, V::Uint(node))]);
                Self::symbol_paths(board, keys, source, &clip.contours, &[]);
                sources.push((source, clip.fill_rule));
            }
            let fill = shape.fill.map(|paint| (paint, opacity(paint)));
            let stroke = shape.stroke.map(|stroke| (stroke, opacity(stroke.paint)));
            let apart = stroke.is_some_and(|(_, alone)| shape.stroke_contours.is_some() || fill.is_some_and(|(_, filled)| filled.to_bits() != alone.to_bits()));
            if let Some((drawn, alone)) = stroke.filter(|_| apart) {
                let (contours, own) = match shape.stroke_contours.as_deref() {
                    Some(contours) => (contours, false),
                    None => (shape.contours.as_slice(), true),
                };
                let (held, vertices) = Self::symbol_shape(board, keys, node, alone, &sources, contours, if own { curved } else { &[] });
                ids.shapes.push((held, true));
                if own {
                    ids.vertices.push(vertices);
                }
                ids.stroke = Some(Self::symbol_stroke(board, keys, held, drawn));
                ids.dashes = Self::shape_dashes(board, keys, ids.stroke, shape);
                ids.trim = Self::shape_trim(board, keys, ids.stroke, shape);
            }
            let held = match (fill, stroke) {
                (Some((_, filled)), _) => filled,
                (None, Some((_, alone))) if !apart => alone,
                // Only its stroke draws, apart, or nothing does.
                _ => {
                    written.push(ids);
                    continue;
                }
            };
            let (held, vertices) = Self::symbol_shape(board, keys, node, held, &sources, &shape.contours, curved);
            ids.shapes.push((held, stroke.filter(|_| !apart).is_some()));
            ids.vertices.push(vertices);
            if let Some((paint, _)) = fill {
                let mut properties = vec![property(parent_id, V::Uint(held))];
                if shape.fill_rule != 0 {
                    properties.push(property(keys.get("FillBase::fillRulePropertyKey"), V::Uint(shape.fill_rule)));
                }
                let filled = board.push(keys.get("FillBase"), properties);
                ids.fill = Some(Self::symbol_paint(board, keys, filled, paint));
            }
            if let Some((drawn, _)) = stroke.filter(|_| !apart) {
                ids.stroke = Some(Self::symbol_stroke(board, keys, held, drawn));
                ids.dashes = Self::shape_dashes(board, keys, ids.stroke, shape);
                ids.trim = Self::shape_trim(board, keys, ids.stroke, shape);
            }
            written.push(ids);
        }
        written.reverse();
        written
    }

    /// The engine's dash object under `stroke`, the stroke of `shape`:
    /// - When its dashes are keyed ([`SymbolShape::dash_keyed`]): offset 0,
    ///   and two dashes, the dash and the gap, returning their local ids.
    /// - When a statically dashed stroke is also trimmed ([`SymbolShape::trim`]):
    ///   runtime `DashPathBase` + `DashBase` children on the unbaked contours so
    ///   trim-then-dash ordering matches keyed dashes.
    fn shape_dashes(board: &mut element::Writing<'p>, keys: &Keys, stroke: Option<(u32, u32)>, shape: &SymbolShape) -> Option<(u32, u32)> {
        let (stroke, _) = stroke?;
        let dash_spec = shape.dash.as_ref()?;
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let length = keys.get("DashBase::lengthPropertyKey");
        if shape.dash_keyed {
            let [dash, gap] = dash_lengths(dash_spec)?;
            let dashes = board.push(keys.get("DashPathBase"), vec![property(parent_id, V::Uint(stroke))]);
            let dash = board.push(keys.get("DashBase"), vec![property(parent_id, V::Uint(dashes)), property(length, V::Double(stored(dash)))]);
            let gap = board.push(keys.get("DashBase"), vec![property(parent_id, V::Uint(dashes)), property(length, V::Double(stored(gap)))]);
            return Some((dash, gap));
        }
        if shape.trim.is_some() && !dash_spec.lengths.is_empty() {
            let mut props = vec![property(parent_id, V::Uint(stroke))];
            if dash_spec.offset != 0.0 {
                props.push(property(keys.get("DashPathBase::offsetPropertyKey"), V::Double(stored(dash_spec.offset))));
            }
            let dashes = board.push(keys.get("DashPathBase"), props);
            for &segment in board.meter.each(&dash_spec.lengths) {
                board.push(keys.get("DashBase"), vec![property(parent_id, V::Uint(dashes)), property(length, V::Double(stored(segment)))]);
            }
        }
        None
    }

    /// The engine's `TrimPathBase` object under `stroke` when `shape` sets
    /// `trim-start`, `trim-end`, or `trim-offset` (authored or keyed).
    fn shape_trim(board: &mut element::Writing<'p>, keys: &Keys, stroke: Option<(u32, u32)>, shape: &SymbolShape) -> Option<u32> {
        let ((stroke, _), Some(trim)) = (stroke?, shape.trim) else {
            return None;
        };
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let start = keys.get("TrimPathBase::startPropertyKey");
        let end = keys.get("TrimPathBase::endPropertyKey");
        let offset = keys.get("TrimPathBase::offsetPropertyKey");
        let mode = keys.get("TrimPathBase::modeValuePropertyKey");
        let id = board.push(
            keys.get("TrimPathBase"),
            vec![
                property(parent_id, V::Uint(stroke)),
                property(start, V::Double(stored(trim.start))),
                property(end, V::Double(stored(trim.end))),
                property(offset, V::Double(stored(trim.offset))),
                property(mode, V::Uint(1)),
            ],
        );
        Some(id)
    }

    /// A shape of a `symbol` under `node` at `opacity`, cut by each of the
    /// clip shapes of `sources` with its rule, drawing `contours`: its
    /// local id.
    /// Its vertices' local ids follow ([`Self::symbol_paths`]).
    #[allow(clippy::too_many_arguments)]
    fn symbol_shape(board: &mut element::Writing<'p>, keys: &Keys, node: u32, opacity: f64, sources: &[(u32, u32)], contours: &[SymbolContour], curved: &[bool]) -> (u32, Vec<u32>) {
        let meter = board.meter;
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let mut properties = vec![property(parent_id, V::Uint(node))];
        if opacity.to_bits() != 1.0_f64.to_bits() {
            properties.push(property(keys.get("WorldTransformComponentBase::opacityPropertyKey"), V::Double(stored(opacity))));
        }
        let shape = board.push(keys.get("ShapeBase"), properties);
        let source_key = keys.get("ClippingShapeBase::sourceIdPropertyKey");
        for (source, rule) in meter.each(sources) {
            let clip = board.push(
                keys.get("ClippingShapeBase"),
                vec![property(parent_id, V::Uint(shape)), property(source_key, V::Uint(*source)), property(keys.get("ClippingShapeBase::fillRulePropertyKey"), V::Uint(*rule))],
            );
            board.refers(clip, source_key);
        }
        let vertices = Self::symbol_paths(board, keys, shape, contours, curved);
        (shape, vertices)
    }

    /// Each of `contours` a path under `shape`, its vertices beneath it: a
    /// straight vertex where neither handle has a length, else one with
    /// both handles, each its angle and length.
    /// A vertex `curved` names, by its place among all the contours', has
    /// both handles whatever their lengths. Each vertex's local id, in
    /// order.
    fn symbol_paths(board: &mut element::Writing<'p>, keys: &Keys, shape: u32, contours: &[SymbolContour], curved: &[bool]) -> Vec<u32> {
        let meter = board.meter;
        let mut written = Vec::new();
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        for contour in meter.each(contours) {
            let mut properties = vec![property(parent_id, V::Uint(shape))];
            if contour.closed {
                properties.push(property(keys.get("PointsCommonPathBase::isClosedPropertyKey"), V::Bool(true)));
            }
            if contour.path_flags != 0 {
                properties.push(property(keys.get("PathBase::pathFlagsPropertyKey"), V::Uint(contour.path_flags)));
            }
            if contour.is_hole {
                properties.push(property(keys.get("PathBase::isHolePropertyKey"), V::Bool(true)));
            }
            let path = board.push(keys.get("PointsPathBase"), properties);
            for vertex in meter.each(&contour.vertices) {
                let mut properties = vec![
                    property(parent_id, V::Uint(path)),
                    property(keys.get("VertexBase::xPropertyKey"), V::Double(stored(vertex.x))),
                    property(keys.get("VertexBase::yPropertyKey"), V::Double(stored(vertex.y))),
                ];
                let forced = curved.get(written.len()).copied().unwrap_or(false);
                let curved = forced || vertex.in_distance.abs() > f64::EPSILON || vertex.out_distance.abs() > f64::EPSILON;
                let kind = if curved {
                    properties.extend([ // unmetered: four
                        property(keys.get("CubicDetachedVertexBase::inRotationPropertyKey"), V::Double(stored(vertex.in_rotation))),
                        property(keys.get("CubicDetachedVertexBase::inDistancePropertyKey"), V::Double(stored(vertex.in_distance))),
                        property(keys.get("CubicDetachedVertexBase::outRotationPropertyKey"), V::Double(stored(vertex.out_rotation))),
                        property(keys.get("CubicDetachedVertexBase::outDistancePropertyKey"), V::Double(stored(vertex.out_distance))),
                    ]);
                    "CubicDetachedVertexBase"
                } else {
                    "StraightVertexBase"
                };
                written.push(board.push(keys.get(kind), properties));
            }
        }
        written
    }

    /// `stroke` of a `symbol` on `shape`: its width in the drawing's
    /// units, which the node's scale scales, its cap and join, and its
    /// paint.
    /// Its stroke's local id and its color's.
    fn symbol_stroke(board: &mut element::Writing<'p>, keys: &Keys, shape: u32, stroke: SymbolStroke) -> (u32, u32) {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let mut properties = vec![
            property(parent_id, V::Uint(shape)),
            property(keys.get("StrokeBase::thicknessPropertyKey"), V::Double(stored(stroke.width))),
            property(keys.get("StrokeBase::transformAffectsStrokePropertyKey"), V::Bool(true)),
        ];
        if stroke.cap != 0 {
            properties.push(property(keys.get("StrokeBase::capPropertyKey"), V::Uint(stroke.cap)));
        }
        if stroke.join != 0 {
            properties.push(property(keys.get("StrokeBase::joinPropertyKey"), V::Uint(stroke.join)));
        }
        let stroked = board.push(keys.get("StrokeBase"), properties);
        (stroked, Self::symbol_paint(board, keys, stroked, stroke.paint))
    }

    /// The color of `paint`, a fill's or a stroke's, under `painted`: its
    /// own, or, left to the current color, one that follows the element's
    /// `color`, written when the look is ([`Self::aimed`]) and pushed to
    /// [`Board::paints`].
    /// Its local id.
    fn symbol_paint(board: &mut element::Writing<'p>, keys: &Keys, painted: u32, paint: SymbolPaint) -> u32 {
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let mut properties = vec![property(parent_id, V::Uint(painted))];
        if !paint.current {
            properties.push(property(keys.get("SolidColorBase::colorValuePropertyKey"), V::Color(paint.color)));
        }
        let color = board.push(keys.get("SolidColorBase"), properties);
        if paint.current {
            board.paints.push(color);
        }
        color
    }

    /// The records of `attribute`, an element's `background-image`, which
    /// `writer` writes, under its box `at`: a fill, drawn over the
    /// background's color and under the border, its linear or radial
    /// gradient, a record for each stop the engine draws
    /// ([`primer_plan::property::gradient::drawn`]), two where the stop's color differs
    /// on its two sides in light or in dark, and the `BoxGradient` that
    /// places the gradient over the box's padding box at each layout. The
    /// text is read once, and each stop's color taken from what it draws
    /// by the one reading the machine's writes take
    /// ([`primer_plan::property::gradient::stop_color`], [`ValueKind::GradientStop`]):
    /// how many stops there are and where depends on the stops' places
    /// alone, the same in light and in dark. The targets of the stops'
    /// colors, for a gradient the machine writes as the scheme changes;
    /// none for one written out.
    fn gradient(&mut self, writing: &mut element::Writing<'p>, keys: &Keys, viewed: &Viewed<'p>, at: u32, attribute: &'p crate::checked::AttributeDecl, writer: &Writer<'p>) -> Result<Vec<(Target, bool)>, super::Stop> {
        use primer_plan::property::gradient::{Direction, Length, Shape, Size};
        self.at = (viewed.decl.file, attribute.span);
        // What the writer writes: the value its `disabled=`, or a part's
        // `checked=`, chose, which is no gradient where that part gives
        // none (`none`, `background-image`'s initial value).
        let (light, dark, machine) = match writer {
            Writer::Records(Value::Text(text)) if text == "none" => return Ok(Vec::new()),
            Writer::Records(Value::Text(text)) => (text.clone(), text.clone(), false),
            Writer::Machine(look::Worked::Look { value: Shown::Gradient(colors), .. }) => (colors.light.clone(), colors.of(crate::checked::Scheme::Dark).to_string(), true),
            Writer::Unmeant => return Ok(Vec::new()),
            _ => return Err(self.fault("a `background-image` that is no gradient")),
        };
        self.meter.charge(light.len().saturating_add(dark.len()));
        let read = primer_plan::property::gradient::read(&light, |color, _| primer_plan::property::look::color(color).ok_or(()));
        let (Ok(read), Some(lit), Some(darkened)) = (read, primer_plan::property::gradient::drawn_from(&light), primer_plan::property::gradient::drawn_from(&dark)) else {
            return Err(self.fault("a `background-image` whose text does not read as a gradient"));
        };
        if lit.len() != darkened.len() {
            return Err(self.fault("a `background-image` with other stops in light than in dark"));
        }
        let parent_id = keys.get("ComponentBase::parentIdPropertyKey");
        let fill = writing.push(keys.get("FillBase"), vec![property(parent_id, V::Uint(at))]);
        let kind = match read.shape {
            Shape::Linear(_) => "LinearGradientBase",
            Shape::Radial(_) => "RadialGradientBase",
        };
        let gradient = writing.push(keys.get(kind), vec![property(parent_id, V::Uint(fill))]);
        let (color_key, position_key) = (keys.get("GradientStopBase::colorValuePropertyKey"), keys.get("GradientStopBase::positionPropertyKey"));
        // The records start in light; the machine writes the scheme's.
        let mut targets = Vec::new();
        for (index, (one, other)) in self.m().each(lit.iter().zip(&darkened)).enumerate() {
            let stop = u32::try_from(index).unwrap_or(u32::MAX);
            let split = one.before != one.after || other.before != other.after;
            let sides: &[bool] = if split { &[false, true] } else { &[true] };
            for &after in sides { // unmetered: two at most
                let kind = ValueKind::GradientStop { stop, after };
                let Some(color) = primer_plan::property::gradient::stop_color(&lit, stop, after) else {
                    return Err(self.fault("a gradient stop past those its text draws"));
                };
                let record = writing.push(
                    keys.get("GradientStopBase"),
                    vec![property(parent_id, V::Uint(gradient)), property(color_key, V::Color(color)), property(position_key, V::Double(one.position))],
                );
                if machine {
                    targets.push((Target { local_id: record, property: color_key, kind }, false));
                }
            }
        }
        let mut placed = vec![property(parent_id, V::Uint(gradient))];
        // A length of the gradient's shape or center: its percent, or its
        // points and a percent of 0, which the engine reads as none.
        let mut length = |points: &str, percent: &str, length: Length| match length {
            Length::Percent(share) => placed.push(property(keys.get(percent), V::Double(stored(share)))),
            Length::Points(points_of) => {
                placed.push(property(keys.get(points), V::Double(stored(points_of))));
                placed.push(property(keys.get(percent), V::Double(0.0)));
            }
        };
        match read.shape {
            Shape::Linear(Direction::Angle(degrees)) => placed.push(property(keys.get("BoxGradientBase::anglePropertyKey"), V::Double(stored(degrees)))),
            Shape::Linear(Direction::Corner(corner)) => placed.push(property(keys.get("BoxGradientBase::toCornerPropertyKey"), V::Uint(corner.engine()))),
            Shape::Radial(radial) => {
                length("BoxGradientBase::centerXPropertyKey", "BoxGradientBase::centerXPercentPropertyKey", radial.x);
                length("BoxGradientBase::centerYPropertyKey", "BoxGradientBase::centerYPercentPropertyKey", radial.y);
                if let Size::Radii(across, down) = radial.size {
                    length("BoxGradientBase::radiusXPropertyKey", "BoxGradientBase::radiusXPercentPropertyKey", across);
                    length("BoxGradientBase::radiusYPropertyKey", "BoxGradientBase::radiusYPercentPropertyKey", down);
                }
                placed.push(property(keys.get("BoxGradientBase::shapePropertyKey"), V::Uint(u32::from(radial.circle))));
                placed.push(property(keys.get("BoxGradientBase::sizePropertyKey"), V::Uint(radial.size.engine())));
            }
        }
        writing.push(keys.get("BoxGradientBase"), placed);
        Ok(targets)
    }

    /// `value` of `property`, written at `span`, set in each record it
    /// lands in through the one conversion ([`Self::held`]); each target,
    /// and whether it is in the box's layout style, written later. A record
    /// the element does not have (a text's, on an element that shows no
    /// text) is none of its targets.
    #[allow(clippy::too_many_arguments)]
    fn aimed(
        &mut self,
        board: &mut impl Records,
        keys: &Keys,
        viewed: &Viewed<'p>,
        drawn: Drawn,
        property: &'static Property,
        span: Span,
        value: &Value,
    ) -> Result<Vec<(Target, bool)>, super::Stop> {
        let mut targets = Vec::new();
        for aim in self.m().each(property.aims) {
            let key = keys.get(aim.key);
            let held = self.held(viewed, span, property.name, aim.kind, value)?;
            if aim.record == Record::Style {
                board.put_style(drawn.at, key, held);
                targets.push((Target { local_id: drawn.at, property: key, kind: aim.kind }, true));
            } else {
                for local_id in drawn.locals_for_property(aim.record, property.name).into_iter().flatten() { // unmetered: at most four border sides
                    board.put(local_id, key, held.clone());
                    targets.push((Target { local_id, property: key, kind: aim.kind }, false));
                }
            }
            if let Some(local_id) = drawn.hinted(aim.record) {
                // A placeholder with no `::placeholder` draws in its
                // text's color at a third.
                let kind = if aim.record == Record::TextColor { ValueKind::Faded } else { aim.kind };
                let held = self.held(viewed, span, property.name, kind, value)?;
                board.put(local_id, key, held);
                targets.push((Target { local_id, property: key, kind }, false));
            }
            // An `input`'s caret and selection follow its text's color,
            // however it is written.
            if let (Record::TextColor, Some((caret, selection))) = (aim.record, drawn.marks) {
                for (local_id, kind) in [(caret, aim.kind), (selection, ValueKind::Faded)] { // unmetered: two
                    let held = self.held(viewed, span, property.name, kind, value)?;
                    board.put(local_id, key, held);
                    targets.push((Target { local_id, property: key, kind }, false));
                }
            }
            // Each paint of a `symbol` left to the current color draws in
            // its color, however it is written.
            if let (Record::TextColor, Some((from, past))) = (aim.record, drawn.paints) {
                let paints = board.paints(from, past); // unmetered: charged as each was written
                for local_id in self.m().each(paints) {
                    let held = self.held(viewed, span, property.name, aim.kind, value)?;
                    board.put(local_id, key, held);
                    targets.push((Target { local_id, property: key, kind: aim.kind }, false));
                }
            }
        }
        Ok(targets)
    }
}

/// Whether a `box-shadow` value carries an `inset` shadow (static or inside a
/// `class=` choice).
fn shown_has_inset_shadow(shown: &Shown) -> bool {
    match shown {
        Shown::InsetShadow(colors) => colors.light != primer_plan::property::shadow::NONE,
        Shown::Chosen { then, otherwise, .. } => shown_has_inset_shadow(then) || shown_has_inset_shadow(otherwise),
        _ => false,
    }
}

/// A view's one element, when that is all the view is.
pub(super) fn alone(view: &[ViewNode]) -> Option<&ElementDecl> {
    match view {
        [ViewNode::Element(element)] => Some(element),
        _ => None,
    }
}

/// Each engine key a use's `attributes` give where it is placed: the keys
/// whose writer is the use, over its root's. A key is decided once, by
/// the keys each property sets, so `margin-top` on a use takes the top
/// margin from a root's `margin` and leaves it the rest.
fn placed_by(meter: &Meter, keys: &Keys, attributes: &[crate::checked::AttributeDecl]) -> Vec<u16> {
    let mut given = Vec::new();
    for attribute in meter.each(attributes) {
        let Some(property) = look::property(&attribute.name.text) else { continue };
        given.extend(meter.each(property.aims).map(|aim| keys.get(aim.key)));
    }
    given
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use primer_plan::SceneAsset;

    use crate::{Header, compile, compile_with_scene};

    const FILES: [(&str, &str); 2] = [
        ("main.pr", include_str!("../../fixtures/views-slice-1/main.pr")),
        ("counter.pr", include_str!("../../fixtures/views-slice-1/counter.pr")),
    ];
    const HEADER: Header<'static> = Header { app: "app", experience: "tally", version: 1 };

    /// A root that presents `Counter` from `counter.pr`.
    const MAIN: &str = "use Counter from \"counter\"\n\nroutes nav\n  counter \"/\"\n\nevent client opened()\n\ncomponent Tally\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"counter\"))\n\n  action close\n    exit\n\n  view\n    for e in stack(nav) key=e.id\n      Counter(close=close)  presentation=\"cover\"\n";

    /// The work the whole emitter spends, plan and records, on a counter
    /// whose view is one column holding `count` copies of `line`, beside
    /// `declared`, on a meter with no budget; then the program compiles
    /// within the budget its own size gives it, with nothing refused.
    #[allow(clippy::arithmetic_side_effects)]
    fn spent(count: usize, declared: &str, line: &str) -> u64 {
        use super::super::Emit;
        use crate::check::meter::Meter;

        let view = line.repeat(count);
        let counter = format!("component Counter\n  props\n    close: action\n\n{declared}\n  view\n    column\n{view}");
        let files = [("main.pr", MAIN), ("counter.pr", counter.as_str())];
        let program = crate::check(&files, "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        let meter = Meter::new(u64::MAX);
        let mut emit = Emit::new(&program, &HEADER, &meter);
        emit.program_rows();
        let scene = emit.scene();
        assert!(!emit.stopped() && scene.file.is_empty(), "wholly command-made scenes emit no .riv bytes");
        let spent = meter.work().spent;
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
        spent
    }

    /// Four times the lines cost about four times the work: a lookup for
    /// each line in a table that grows with the lines costs sixteen.
    #[allow(clippy::arithmetic_side_effects)]
    fn linear(declared: &str, line: &str, small: usize) {
        let (few, many) = (spent(small, declared, line), spent(4 * small, declared, line));
        assert!(many < 6 * few, "{small} lines: {few} units; {} lines: {many}", 4 * small);
    }

    /// Objects and handlers have no limit of the plan's for one artboard.
    #[test]
    fn many_pressed_elements_cost_linear_work() {
        linear("  state n = 0\n\n  action tap\n    n = n + 1\n", "      button press=tap label=\"Tap\"\n", 500);
    }

    /// Six bindings a line, a padding's four sides among them, to 240 at
    /// forty lines: the plan holds at most 256 bindings a component.
    #[test]
    fn many_bound_attributes_cost_linear_work() {
        linear("  state p = 1\n", "      box padding=p gap=p background-color=\"#0d1214\"\n", 10);
    }

    /// Texts with no size, each one more target of the address of the
    /// first's, which is held, not looked for among the others.
    #[test]
    fn many_texts_with_no_size_cost_linear_work() {
        linear("", "      text \"x\"\n", 100);
    }

    /// To 60 regions: the plan holds at most 64 a component.
    #[test]
    fn many_if_regions_cost_linear_work() {
        linear("  state on = true\n", "      if on\n        box padding=4\n", 15);
    }

    /// A number written out past what a property holds (a length or a
    /// size in points is held as an `f32`) is held at the largest of its
    /// sign, never refused (UNIV-7902): the records are written, and a
    /// value the checker accepts never stops them.
    #[test]
    fn a_literal_past_what_its_property_holds_is_held() {
        let huge = format!("1{}", "0".repeat(39));
        for (view, attribute) in [
            (format!("    column padding={huge}\n      text \"Hi\"\n"), "padding"),
            (format!("    column\n      text \"Hi\" font-size={huge}\n"), "font-size"),
        ] {
            let counter = format!("component Counter\n  props\n    close: action\n\n  view\n{view}");
            let files = [("main.pr", MAIN), ("counter.pr", counter.as_str())];
            let (plan, _, scene) = compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{attribute}: {}", refused.text(&files)));
            assert!(!plan.tables().constants.is_empty(), "{attribute}: command constants are written");
            assert!(scene.file.is_empty(), "{attribute}: wholly command-made scene emits no .riv bytes");
        }
    }

    /// Writing the scene leaves the plan exactly as it is written alone,
    /// emitting zero `.riv` bytes on the command route.
    #[test]
    fn the_records_leave_the_plan_as_it_is() {
        let plan = compile(&FILES, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&FILES)));
        let (with, _, scene) = compile_with_scene(&FILES, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&FILES)));
        assert_eq!(with, plan);
        assert!(scene.file.is_empty());
    }

    /// Each handler, bound key and `if` side of the counter lands in the
    /// command-route tables, with empty `.riv` bytes and the platform font as
    /// the scene's one asset.
    #[test]
    fn every_row_of_the_view_has_an_address() {
        let (plan, _, cmd_scene) = compile_with_scene(&FILES, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&FILES)));
        let t = plan.tables();
        let made_objects: std::collections::HashSet<_> = t.element_objects.iter().filter_map(|one| one.object).collect();
        assert_eq!(t.handlers.iter().filter(|handler| made_objects.contains(&handler.object)).count(), t.handlers.len());
        let created_bindings: std::collections::HashSet<_> = t.binding_targets.iter().map(|target| target.binding).collect();
        assert_eq!(created_bindings.len(), t.bindings.len());
        assert_eq!(
            t.arms.iter().filter(|arm| arm.route == primer_plan::ArmRoute::Created).count(),
            1,
            "the `if` has one side"
        );
        assert!(cmd_scene.file.is_empty());
        assert_eq!(cmd_scene.addresses, super::Addresses::default());
        assert_eq!(cmd_scene.assets, [SceneAsset::PlatformFont { italic: false }]);
    }

    /// Lifting `SceneFileGate::Video` routes `video` elements in created `if`
    /// arms, unartboarded made components, and instance-made elements onto the
    /// command route, emitting `VideoBase` with `EngineValue::Asset` references
    /// and registering both `VideoAssetBase` and poster `ImageAssetBase` in the
    /// scene file.
    #[test]
    fn video_routes_to_commands_with_assets_and_settings() {
        use crate::{Asset, AssetKind, compile_with_scene_in};
        use primer_plan::{ArmRoute, EngineValue, RowId};

        let assets = [
            Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 640, height: 360 }, bytes: 1024 },
            Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 4096 },
        ];
        let main = "\
use Page from \"page\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page
";
        let page = "\
use Clip from \"clip\"

component Page
  state open = true
  view
    column
      if open
        video \"assets/intro.mp4\" id=\"arm_video\" poster=\"assets/hero.png\" autoplay=true muted=true loop=true fit=\"cover\" width=320 height=180
      Clip
";
        let clip = "\
component Clip
  view
    video \"assets/intro.mp4\" id=\"clip_video\" poster=\"assets/hero.png\" width=160 height=90
";
        let files = [("main.pr", main), ("page.pr", page), ("clip.pr", clip)];

        // 1. Created `if` arm holding a `video`.
        let (plan, _, scene) = compile_with_scene_in(&files, &assets, &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let t = plan.tables();
        assert!(
            t.arms.iter().any(|arm| arm.route == ArmRoute::Created && matches!(arm.shows, primer_plan::Shows::Object(_))),
            "video in `if` arm takes Created route: {:?}",
            t.arms
        );
        let is_prop = |prop: u16, sym: &str| crate::engine_keys::property_symbol_for_key(prop) == Some(sym);
        assert!(
            t.element_objects.iter().any(|obj| crate::engine_keys::type_symbol_for_key(obj.kind) == Some("VideoBase")),
            "VideoBase emitted on command route"
        );
        assert!(
            t.constants.iter().any(|c| is_prop(c.property, "ImageBase::assetIdPropertyKey") && matches!(c.value, EngineValue::Asset(s) if t.string(s) == Some("assets/intro.mp4"))),
            "VideoBase assetId names assets/intro.mp4"
        );
        assert!(
            t.constants.iter().any(|c| is_prop(c.property, "VideoBase::posterAssetIdPropertyKey") && matches!(c.value, EngineValue::Asset(s) if t.string(s) == Some("assets/hero.png"))),
            "VideoBase posterAssetId names assets/hero.png"
        );
        assert!(t.constants.iter().any(|c| is_prop(c.property, "VideoBase::autoplayPropertyKey") && c.value == EngineValue::Unsigned(1)));
        assert!(t.constants.iter().any(|c| is_prop(c.property, "VideoBase::loopPropertyKey") && c.value == EngineValue::Bool(true)));
        assert!(t.constants.iter().any(|c| is_prop(c.property, "VideoBase::mutedPropertyKey") && c.value == EngineValue::Bool(true)));
        assert!(scene.assets.contains(&SceneAsset::Video { path: "assets/intro.mp4".to_owned(), width: 320, height: 180 }));
        assert!(scene.assets.contains(&SceneAsset::Picture { path: "assets/hero.png".to_owned(), width: 640, height: 360 }));

        // 2. Unartboarded made component holding a `video` (no scene-file video exists).
        let page_only_clip = "\
use Clip from \"clip\"

component Page
  view
    column
      Clip
";
        let made_files = [("main.pr", main), ("page.pr", page_only_clip), ("clip.pr", clip)];
        let (m_plan, _, m_scene) = compile_with_scene_in(&made_files, &assets, &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&made_files)));
        let mt = m_plan.tables();
        let clip_id = (0..mt.components.len())
            .map(|i| primer_plan::ComponentId(u32::try_from(i).unwrap()))
            .find(|c| mt.string(mt.components[c.index()].name) == Some("Clip"))
            .expect("Clip component");
        assert!(m_scene.file.is_empty(), "wholly command-made video Experience emits no .riv bytes");
        assert!(m_scene.addresses.components().is_empty(), "empty-surface build carries no artboard addresses");
        assert!(
            mt.arms.iter().any(|arm| arm.is_placed() && matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == clip_id)),
            "Clip use arm is placed"
        );
        assert!(m_scene.assets.contains(&SceneAsset::Video { path: "assets/intro.mp4".to_owned(), width: 320, height: 180 }));
        assert!(m_scene.assets.contains(&SceneAsset::Picture { path: "assets/hero.png".to_owned(), width: 640, height: 360 }));
    }

    /// A `scroll` carrying `scroll-timeline=` takes the command route cleanly
    /// (emitting its `follows` definition).
    #[test]
    fn scroll_with_scroll_timeline_takes_command_route() {
        use crate::compile_with_scene_in;
        use primer_plan::ElementAt;

        let main = "\
use Page from \"page\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page
";
        let page = "\
keyframes fade
  0% opacity=1
  100% opacity=0.2

component Page
  view
    column height=300
      box animation=\"fade linear\" animation-timeline=\"--feed\" animation-range=\"0 100\"
        text \"Header\" font-size=14
      scroll id=\"s\" height=160 scroll-timeline=\"--feed y\"
        box height=400
";
        let files = [("main.pr", main), ("page.pr", page)];
        let (plan, _, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
        assert!(scene.file.is_empty(), "scroll-timeline Experience emits zero .riv bytes");
        assert!(
            plan.tables().elements.iter().any(|el| matches!(el.at, ElementAt::Instance { .. })),
            "scroll with scroll-timeline= takes the command route"
        );
        assert!(
            !plan.tables().follows.is_empty(),
            "scroll with scroll-timeline= emits command-route follow definition"
        );
    }
}
