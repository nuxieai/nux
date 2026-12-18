//! Per-screen and per-component scene asset discovery over a loaded plan's
//! tables, allowing clients to gate Screen 1 strictly on the subset of
//! [`SceneAsset`] ordinals referenced by that screen rather than waiting for
//! experience-wide assets.

use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, VecDeque};
use std::rc::Rc;

use crate::flow::{
    ArmPropFill, Does, ElementAt, EngineValue, Fill, PropType, RegionKind, Shows, When,
};
use crate::ids::{
    ActionId, ArmId, ComponentActionId, ComponentId, DeriveId, ElementId, EngineEventId, HandlerId,
    ObjectId, RegionId, RouteId, RowId, SlotId, StackRouteId, TypeId,
};
use crate::instr::{Builtin, Code, Instr, RouterOp};
use crate::limits::{APP_MAX_VIEW_DEPTH, MAX_NESTING, MAX_VALUE_DEPTH, MAX_VALUE_SIZE};
use crate::property::ValueKind;
use crate::scene::{SceneAsset, SharedElementKey, SharedElementTarget};
use crate::tables::{Tables, TypeKind};
use crate::value::Value;

/// Engine object kind for `ScriptedDrawable` (`canvas`), which may load shaders
/// dynamically via `context:shader(...)` but never loads 3D models or audio.
const SCRIPTED_DRAWABLE_KIND: u16 = 603;
/// Property key for `ScriptInputArtboard`, which references a child component
/// via `"nux:component:<index>"` on property `876` (accepted on any
/// `NodeKind::ScriptInput` object by `nux-engine/src/script.rs` & `scene3d.rs`).
const SCRIPT_INPUT_ARTBOARD_ID_PROPERTY: u16 = 876;
const COMPONENT_ARTBOARD_PREFIX: &str = "nux:component:";
/// Engine object kind for `Scene3d`, whose models, materials, and images are
/// emitted explicitly as `ScriptInput*` element constants while `scene:audio`
/// triggers declared `SceneAsset::Audio` assets by path.
const SCENE3D_KIND: u16 = 63100;
/// Engine object kinds and property keys that accept `EngineValue::Text` and/or
/// numeric `EngineValue::Unsigned` asset ordinals in `nux-engine`.
const IMAGE_KIND: u16 = 100;
const TEXT_STYLE_PAINT_KIND: u16 = 137;
const TEXT_STYLE_KIND: u16 = 573;

fn is_text_style_kind(obj_kind: Option<u16>) -> bool {
    matches!(obj_kind, Some(TEXT_STYLE_KIND | TEXT_STYLE_PAINT_KIND))
}

/// Every object type key mapped to `NodeKind::ScriptInput` in
/// `nux-engine/src/tree.rs:123-124`.
fn is_script_input_kind(obj_kind: Option<u16>) -> bool {
    matches!(
        obj_kind,
        Some(611 | 618 | 621 | 626 | 627 | 631 | 60008 | 60009 | 63102 | 63103)
    )
}

/// Every object type key mapped to `NodeKind::ShaderInput` in
/// `nux-engine/src/tree.rs:149`.
fn is_shader_input_kind(obj_kind: Option<u16>) -> bool {
    matches!(obj_kind, Some(63003..=63011))
}

const SCRIPTED_LAYOUT_KIND: u16 = 637;
const SCRIPTED_PATH_EFFECT_KIND: u16 = 640;
const SCRIPTED_TRANSITION_KIND: u16 = 647;
const SCRIPTED_INTERPOLATOR_KIND: u16 = 972;
const VIDEO_KIND: u16 = 60001;
const SHADER_DRAWABLE_KIND: u16 = 63000;
const SHADER_EFFECT_KIND: u16 = 63001;
const SHADER_PAINT_KIND: u16 = 63002;
const SHADER_PASS_KIND: u16 = 63012;
const MODEL3D_KIND: u16 = 63014;

const PROP_IMAGE_ASSET_ID: u16 = 206;
const PROP_TEXT_STYLE_FONT_ASSET_ID: u16 = 279;
const PROP_SCRIPTED_DRAWABLE_ASSET_ID: u16 = 848;
const PROP_SCRIPTED_PATH_EFFECT_ASSET_ID: u16 = 912;
const PROP_SCRIPTED_TRANSITION_ASSET_ID: u16 = 931;
const PROP_SCRIPTED_INTERPOLATOR_ASSET_ID: u16 = 1015;
const PROP_VIDEO_POSTER_ASSET_ID: u16 = 60009;
const PROP_SCRIPT_INPUT_IMAGE_ASSET_ID: u16 = 60048;
const PROP_SCRIPT_INPUT_VIDEO_ASSET_ID: u16 = 60049;
const PROP_SHADER_DRAWABLE_ASSET_ID: u16 = 63000;
const PROP_SHADER_EFFECT_ASSET_ID: u16 = 63010;
const PROP_SHADER_PAINT_ASSET_ID: u16 = 63020;
const PROP_SHADER_INPUT_IMAGE_ASSET_ID: u16 = 63043;
const PROP_SHADER_INPUT_VIDEO_ASSET_ID: u16 = 63044;
const PROP_SHADER_PASS_ASSET_ID: u16 = 63050;
const PROP_MODEL3D_ASSET_ID: u16 = 63060;
const PROP_SCENE3D_SCRIPT_ASSET_ID: u16 = 63100;
const PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID: u16 = 63111;
const PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID: u16 = 63112;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum AssetPropTarget {
    Image,
    Video,
    ImageOrVideo,
    Font,
    Shader,
    Model3d,
    Script,
    Any,
}

impl AssetPropTarget {
    const MASK_IMAGE: u8 = 1 << 0;
    const MASK_VIDEO: u8 = 1 << 1;
    const MASK_FONT: u8 = 1 << 2;
    const MASK_SHADER: u8 = 1 << 3;
    const MASK_MODEL3D: u8 = 1 << 4;
    const MASK_SCRIPT: u8 = 1 << 5;
    const MASK_ANY: u8 = 1 << 6;

    fn to_mask(self) -> u8 {
        match self {
            Self::Image => Self::MASK_IMAGE,
            Self::Video => Self::MASK_VIDEO,
            Self::ImageOrVideo => Self::MASK_IMAGE | Self::MASK_VIDEO,
            Self::Font => Self::MASK_FONT,
            Self::Shader => Self::MASK_SHADER,
            Self::Model3d => Self::MASK_MODEL3D,
            Self::Script => Self::MASK_SCRIPT,
            Self::Any => Self::MASK_ANY,
        }
    }

    fn matches_asset(self, asset: &SceneAsset) -> bool {
        match self {
            Self::Image => matches!(asset, SceneAsset::Picture { .. }),
            Self::Video => matches!(asset, SceneAsset::Video { .. }),
            Self::ImageOrVideo => {
                matches!(asset, SceneAsset::Picture { .. } | SceneAsset::Video { .. })
            }
            Self::Font => {
                matches!(asset, SceneAsset::Font { .. } | SceneAsset::PlatformFont { .. })
            }
            Self::Shader => matches!(asset, SceneAsset::Shader { .. }),
            Self::Model3d => matches!(asset, SceneAsset::Model3d { .. }),
            Self::Script => matches!(asset, SceneAsset::Script { .. }),
            Self::Any => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConstantAssetRef {
    Named(crate::ids::StrId, AssetPropTarget),
    Numeric(u32, AssetPropTarget),
}

fn engine_text_asset_target(obj_kind: Option<u16>, property: u16) -> Option<AssetPropTarget> {
    match property {
        PROP_IMAGE_ASSET_ID if matches!(obj_kind, None | Some(VIDEO_KIND)) => {
            Some(AssetPropTarget::Video)
        }
        PROP_SCRIPT_INPUT_IMAGE_ASSET_ID if obj_kind.is_none() || is_script_input_kind(obj_kind) => {
            Some(AssetPropTarget::Image)
        }
        PROP_SCRIPT_INPUT_VIDEO_ASSET_ID if obj_kind.is_none() || is_script_input_kind(obj_kind) => {
            Some(AssetPropTarget::Video)
        }
        PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID
            if obj_kind.is_none() || is_script_input_kind(obj_kind) =>
        {
            Some(AssetPropTarget::Model3d)
        }
        PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID
            if obj_kind.is_none() || is_script_input_kind(obj_kind) =>
        {
            Some(AssetPropTarget::Shader)
        }
        PROP_SHADER_INPUT_IMAGE_ASSET_ID if obj_kind.is_none() || is_shader_input_kind(obj_kind) => {
            Some(AssetPropTarget::Image)
        }
        PROP_SHADER_INPUT_VIDEO_ASSET_ID if obj_kind.is_none() || is_shader_input_kind(obj_kind) => {
            Some(AssetPropTarget::Video)
        }
        PROP_SHADER_DRAWABLE_ASSET_ID
        | PROP_SHADER_EFFECT_ASSET_ID
        | PROP_SHADER_PAINT_ASSET_ID
            if matches!(
                obj_kind,
                None | Some(SHADER_DRAWABLE_KIND | SHADER_EFFECT_KIND | SHADER_PAINT_KIND)
            ) =>
        {
            Some(AssetPropTarget::Shader)
        }
        PROP_SHADER_PASS_ASSET_ID if matches!(obj_kind, None | Some(SHADER_PASS_KIND)) => {
            Some(AssetPropTarget::Shader)
        }
        PROP_MODEL3D_ASSET_ID if matches!(obj_kind, None | Some(MODEL3D_KIND)) => {
            Some(AssetPropTarget::Model3d)
        }
        PROP_SCENE3D_SCRIPT_ASSET_ID if matches!(obj_kind, None | Some(SCENE3D_KIND)) => {
            Some(AssetPropTarget::Script)
        }
        _ => None,
    }
}

fn engine_unsigned_asset_target(obj_kind: Option<u16>, property: u16) -> Option<AssetPropTarget> {
    match property {
        PROP_IMAGE_ASSET_ID => match obj_kind {
            Some(IMAGE_KIND) => Some(AssetPropTarget::Image),
            Some(VIDEO_KIND) => Some(AssetPropTarget::Video),
            None => Some(AssetPropTarget::ImageOrVideo),
            Some(_) => None,
        },
        PROP_VIDEO_POSTER_ASSET_ID if matches!(obj_kind, None | Some(VIDEO_KIND)) => {
            Some(AssetPropTarget::Image)
        }
        PROP_TEXT_STYLE_FONT_ASSET_ID
            if obj_kind.is_none() || is_text_style_kind(obj_kind) =>
        {
            Some(AssetPropTarget::Font)
        }
        PROP_SCRIPTED_DRAWABLE_ASSET_ID
        | PROP_SCRIPTED_PATH_EFFECT_ASSET_ID
        | PROP_SCRIPTED_TRANSITION_ASSET_ID
        | PROP_SCRIPTED_INTERPOLATOR_ASSET_ID
            if matches!(
                obj_kind,
                None | Some(
                    SCRIPTED_DRAWABLE_KIND
                        | SCRIPTED_LAYOUT_KIND
                        | SCRIPTED_PATH_EFFECT_KIND
                        | SCRIPTED_TRANSITION_KIND
                        | SCRIPTED_INTERPOLATOR_KIND
                )
            ) =>
        {
            Some(AssetPropTarget::Script)
        }
        _ => engine_text_asset_target(obj_kind, property),
    }
}

/// Returns `true` for every `ValueKind` whose [`ValueKind::written`] conversion
/// can emit `Written::Unsigned(...)` (accepted as a numeric asset ordinal on
/// engine asset-ID properties such as `PROP_IMAGE_ASSET_ID`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum UnsignedWriteKind {
    Unsigned,
    TextRole,
    Role,
    Enablable,
    CheckState,
    FocusFlags,
    PlatformDisplay,
    SizeKind,
    BasisKind,
    LimitKind,
    InsetKind,
    FlightKey,
    Keyword(u8),
}

fn unsigned_write_kind(kind: ValueKind) -> Option<UnsignedWriteKind> {
    use crate::property::Keywords;
    match kind {
        ValueKind::Unsigned => Some(UnsignedWriteKind::Unsigned),
        ValueKind::TextRole => Some(UnsignedWriteKind::TextRole),
        ValueKind::Role => Some(UnsignedWriteKind::Role),
        ValueKind::Enablable => Some(UnsignedWriteKind::Enablable),
        ValueKind::CheckState => Some(UnsignedWriteKind::CheckState),
        ValueKind::FocusFlags => Some(UnsignedWriteKind::FocusFlags),
        ValueKind::PlatformDisplay => Some(UnsignedWriteKind::PlatformDisplay),
        ValueKind::SizeKind => Some(UnsignedWriteKind::SizeKind),
        ValueKind::BasisKind => Some(UnsignedWriteKind::BasisKind),
        ValueKind::LimitKind => Some(UnsignedWriteKind::LimitKind),
        ValueKind::InsetKind => Some(UnsignedWriteKind::InsetKind),
        ValueKind::FlightKey => Some(UnsignedWriteKind::FlightKey),
        ValueKind::Keyword(kw) => {
            let tag = match kw {
                Keywords::Direction => 0,
                Keywords::Justify => 1,
                Keywords::Align => 2,
                Keywords::AlignSelf => 3,
                Keywords::TextAlign => 4,
                Keywords::Visibility => 5,
                Keywords::BorderStyle => 6,
                Keywords::Overflow => 7,
                Keywords::TextDecoration => 8,
                Keywords::TextOverflow => 9,
                Keywords::WhiteSpaceWrap => 10,
                Keywords::WhiteSpace => 11,
                Keywords::TextTransform => 12,
            };
            Some(UnsignedWriteKind::Keyword(tag))
        }
        _ => None,
    }
}

fn value_kind_may_write_unsigned(kind: ValueKind) -> bool {
    unsigned_write_kind(kind).is_some()
}

fn constant_asset_ref(
    obj_kind: Option<u16>,
    property: u16,
    value: &EngineValue,
) -> Option<ConstantAssetRef> {
    match *value {
        EngineValue::Asset(str_id) => {
            let target = engine_unsigned_asset_target(obj_kind, property)
                .unwrap_or(AssetPropTarget::Any);
            Some(ConstantAssetRef::Named(str_id, target))
        }
        EngineValue::Text(str_id) => engine_text_asset_target(obj_kind, property)
            .map(|target| ConstantAssetRef::Named(str_id, target)),
        EngineValue::Unsigned(ord) if ord != u32::MAX => {
            engine_unsigned_asset_target(obj_kind, property)
                .map(|target| ConstantAssetRef::Numeric(ord, target))
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum SlotKeyBucket {
    Static(u32),
    Dynamic,
}

/// Maximum structural nesting depth tracked in [`AbsVal`] (records/lists)
/// before flattening deeper values soundly.
const MAX_ABS_DEPTH: usize = 8;
/// Maximum total structural nodes allowed inside a single [`AbsVal`] before
/// monotonically flattening it, preventing exponential width^depth blowup across
/// chained records and derives.
const MAX_ABS_NODES: usize = 64;
/// Maximum number of abstract type nodes expanded per [`MediaAnalyzer::abs_from_type`]
/// call before falling back to an O(|types|) flattened type summary.
const MAX_TYPE_ABS_NODES: usize = 256;
/// Maximum cumulative media-ID propagation work (string reads + writes across
/// abstract nodes) before falling back conservatively to dynamic media,
/// bounding both CPU time and memory on long derive chains that each introduce
/// new candidate paths.
const MAX_MEDIA_PROPAGATION_WORK: usize = 32_768;
/// Maximum cumulative analyzer work steps (unit evaluations, bytecode
/// instructions, and action/prop graph edge expansions) before falling back
/// conservatively to dynamic media, preventing quadratic slowdowns even on
/// non-media or zero-string literal fan-in plans.
const MAX_ANALYZER_WORK_STEPS: usize = 131_072;
/// Maximum number of distinct receiving actions reaching one `(component, prop)`
/// before collapsing per-target action-caller scoping into a shared per-prop
/// summary, keeping high-fan-in plans strictly linear while preserving full
/// per-action isolation on normal plans.
const MAX_SCOPED_ACTION_TARGETS: usize = 16;
/// Maximum number of distinct isolated action-caller carry domains before
/// additional action callers share a single `CarryDomain::ActionMerged` bucket
/// (still strictly isolated from `CarryDomain::Display`).
const MAX_ACTION_CARRY_DOMAINS: usize = 16;

/// Reusable cache for [`Tables::resolve_site_target_kind`], sharing the
/// exact site-root resolution logic used by static screen-asset analysis.
#[derive(Debug, Default)]
pub struct SiteTargetKindCache {
    direct_roots: HashMap<ComponentId, Vec<ElementId>>,
    resolved_site_roots: HashMap<ComponentId, Vec<ElementId>>,
}

/// One live mounted component instance's own-slot slice together with the
/// presenting view identity and mount-tree coordinates it belongs to.
#[derive(Clone, Copy, Debug)]
pub struct LiveComponentSlots<'a> {
    pub view_index: usize,
    /// Unique node index within the presenting view (`0` for the route root,
    /// `1..=nested.len()` for nested mounted component instances).
    pub node_id: usize,
    /// Logical caller node within the same view (`None` for the route root;
    /// for `RegionKind::Children`, the node whose `arm.slot` supplied this slot).
    pub parent_node_id: Option<usize>,
    /// Physical enclosing mount node within the same view (`None` for the route
    /// root; for `RegionKind::Children`, the slot receiver component that
    /// physically contains this slotted instance).
    pub physical_parent_node_id: Option<usize>,
    /// Mount arm that instantiated this node (`None` for the route root;
    /// `Some(arm_id)` for both `arm.shows` and `arm.slot` mounts).
    pub mount_arm: Option<ArmId>,
    pub route: Option<RouteId>,
    pub stack_route: Option<StackRouteId>,
    pub view_root: ComponentId,
    pub component: ComponentId,
    /// When this instance is mounted inside a `transferable` arm, records
    /// `(arm_id, external_slot_component)` so carry-mode live seeding filters
    /// by compatible shared-element arms and matching slot chains.
    pub transferable_context: Option<(ArmId, Option<ComponentId>)>,
    pub slots: &'a [Value],
}

#[derive(Clone, Copy)]
enum ScreenTarget {
    Route(RouteId),
    StackRoute(StackRouteId),
    Component,
    DynamicArtboard,
}

enum BindingArtboardTargets {
    Exact(Vec<ComponentId>),
    Dynamic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PropOrigin {
    caller: Option<ComponentId>,
    /// Placed `arm.shows` mount arm supplying this prop fill, when any. Used by
    /// placement-scoped binding evaluation (`Node::BindingProp`) to exclude prop
    /// fills whose target engine property is overridden at that specific arm.
    source_arm: Option<ArmId>,
    for_region: Option<RegionId>,
    code: Code,
    /// When `true`, `code` originates from an external supplier/ancestor
    /// outside the queried screen/component subtree and must be evaluated in
    /// `PropMode::Ancestor` rather than `PropMode::Normal`.
    from_ancestor: bool,
}

#[derive(Default)]
struct PropFillState {
    origins: Vec<PropOrigin>,
    seen: HashSet<PropOrigin>,
    unconstrained: bool,
}

impl PropFillState {
    fn push_origin(&mut self, origin: PropOrigin) -> bool {
        if self.seen.insert(origin) {
            self.origins.push(origin);
            true
        } else {
            false
        }
    }
}

struct CarryState {
    carry_prop_fills: BTreeMap<(ComponentId, u16), PropFillState>,
    carry_ancestor_prop_fills: BTreeMap<(ComponentId, u16), PropFillState>,
    carried_subtrees: BTreeSet<ComponentId>,
    carry_source_ancestors: BTreeSet<ComponentId>,
    compatible_transferable_arms: BTreeSet<ArmId>,
    compatible_transferable_slot_comps: BTreeSet<(ArmId, ComponentId)>,
    prop_ancestors_visited: Vec<bool>,
    covered_dest_arms: BTreeSet<ArmId>,
    covered_dest_slots: BTreeSet<(ComponentId, usize, SlotKeyBucket, ComponentId)>,
    expanded_carry_artboard_faces: HashSet<u32>,
    dynamic_artboards_expanded: bool,
}

impl CarryState {
    fn new(component_count: usize) -> Self {
        Self {
            carry_prop_fills: BTreeMap::new(),
            carry_ancestor_prop_fills: BTreeMap::new(),
            carried_subtrees: BTreeSet::new(),
            carry_source_ancestors: BTreeSet::new(),
            compatible_transferable_arms: BTreeSet::new(),
            compatible_transferable_slot_comps: BTreeSet::new(),
            prop_ancestors_visited: vec![false; component_count],
            covered_dest_arms: BTreeSet::new(),
            covered_dest_slots: BTreeSet::new(),
            expanded_carry_artboard_faces: HashSet::new(),
            dynamic_artboards_expanded: false,
        }
    }
}

#[derive(Default)]
struct CarryDelta {
    changed_prop_fills: Vec<(ComponentId, u16)>,
    changed_ancestor_prop_fills: Vec<(ComponentId, u16)>,
    new_carried_subtrees: Vec<ComponentId>,
    new_compatible_arms: BTreeSet<ArmId>,
    new_compatible_slot_comps: BTreeSet<(ArmId, ComponentId)>,
    new_carry_ancestors: BTreeSet<ComponentId>,
}

impl CarryDelta {
    fn is_empty(&self) -> bool {
        self.changed_prop_fills.is_empty()
            && self.changed_ancestor_prop_fills.is_empty()
            && self.new_carried_subtrees.is_empty()
            && self.new_compatible_arms.is_empty()
            && self.new_compatible_slot_comps.is_empty()
            && self.new_carry_ancestors.is_empty()
    }
}

#[derive(Default)]
struct ActionCallerFillState {
    origins: Vec<(PropOrigin, PropMode)>,
    seen: HashSet<(PropOrigin, PropMode)>,
    unconstrained: bool,
}

impl ActionCallerFillState {
    fn push_origin(&mut self, origin: PropOrigin, mode: PropMode) -> bool {
        if self.seen.insert((origin, mode)) {
            self.origins.push((origin, mode));
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ActionMount {
    Route(RouteId),
    StackRoute(StackRouteId),
    Arm {
        arm_id: ArmId,
        caller: ComponentId,
        for_region: Option<RegionId>,
    },
    SlotArm {
        arm_id: ArmId,
        caller: ComponentId,
        for_region: Option<RegionId>,
    },
}

#[derive(Clone, Copy)]
struct ActionPropBinding {
    mount: ActionMount,
    child_comp: ComponentId,
    child_prop: u16,
    offset: u16,
}

#[derive(Clone, Copy)]
enum ActionArgOrigin {
    Handler {
        component: ComponentId,
        values_ty: TypeId,
        body: Code,
    },
    EngineEvent {
        component: ComponentId,
        values_ty: TypeId,
        body: Code,
    },
    ArmHanded {
        caller: ComponentId,
        for_region: Option<RegionId>,
        body: Code,
    },
}

#[derive(Default)]
struct DirectActionCallSites {
    arg_origins: BTreeMap<u16, Vec<ActionArgOrigin>>,
    /// Any parameter at index `>= unconstrained_from` may receive runtime values
    /// not statically supplied by direct call sites.
    unconstrained_from: Option<u16>,
}

impl DirectActionCallSites {
    fn mark_unconstrained_from(&mut self, start: u16) {
        self.unconstrained_from = Some(match self.unconstrained_from {
            Some(prev) => prev.min(start),
            None => start,
        });
    }
}

#[derive(Clone, Copy)]
struct ActionPropForward {
    mount: ActionMount,
    child_comp: ComponentId,
    child_prop: u16,
    caller: ComponentId,
    for_region: Option<RegionId>,
    values: crate::ids::Rows<crate::ids::HandedId>,
}

#[derive(Clone, Copy)]
enum PropCallSite {
    Handler {
        handler_idx: u32,
        component: ComponentId,
        values_ty: TypeId,
    },
    EngineEvent {
        event_idx: u32,
        component: ComponentId,
        values_ty: TypeId,
    },
    CallProp {
        component: ComponentId,
    },
}

const MAX_NESTED_COMP_ACTION_CHAIN: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum OuterActionOrigin {
    Normal,
    Ancestor,
    Carry(CarryDomain),
    CarryAncestor(CarryDomain),
    RootAction(ActionId, u16),
    OtherCaller(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct CompActionChain {
    origin: OuterActionOrigin,
    len: u8,
    frames: [(ComponentId, ComponentActionId, u16); MAX_NESTED_COMP_ACTION_CHAIN],
}

impl CompActionChain {
    fn single(
        origin: OuterActionOrigin,
        owner: ComponentId,
        action: ComponentActionId,
        prop_pos: u16,
    ) -> Self {
        let mut frames = [(ComponentId(0), ComponentActionId(0), 0); MAX_NESTED_COMP_ACTION_CHAIN];
        if let Some(first) = frames.first_mut() {
            *first = (owner, action, prop_pos);
        }
        Self {
            origin,
            len: 1,
            frames,
        }
    }

    fn push(mut self, owner: ComponentId, action: ComponentActionId, prop_pos: u16) -> Self {
        let count = usize::from(self.len).min(MAX_NESTED_COMP_ACTION_CHAIN);
        let frame = (owner, action, prop_pos);
        // Keep recursive component-action cycles idempotent.
        if self
            .frames
            .get(..count)
            .is_some_and(|slice| slice.contains(&frame))
        {
            return self;
        }
        if count < MAX_NESTED_COMP_ACTION_CHAIN {
            if let Some(slot) = self.frames.get_mut(count) {
                *slot = frame;
            }
            self.len = u8::try_from(count.saturating_add(1)).unwrap_or(self.len);
        } else {
            // Beyond `MAX_NESTED_COMP_ACTION_CHAIN`, retain the outermost frame
            // (`frames[0]`) and shift the inner suffix so the newest receiver
            // stays distinct.
            for idx in 1..MAX_NESTED_COMP_ACTION_CHAIN.saturating_sub(1) {
                if let Some(&next) = self.frames.get(idx.saturating_add(1))
                    && let Some(dst) = self.frames.get_mut(idx)
                {
                    *dst = next;
                }
            }
            if let Some(last) = self.frames.last_mut() {
                *last = frame;
            }
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum CompActionContext {
    Normal,
    Ancestor,
    Carry(CarryDomain),
    CarryAncestor(CarryDomain),
    RootAction(ActionId, u16),
    /// Preserves the bounded chain of receiving component actions and their
    /// receiving action-prop positions along with their outer caller origin
    /// across nested wrapper component callbacks so sibling wrappers or
    /// distinct action props on the same wrapper stay isolated.
    CompAction(CompActionChain),
    OtherCaller(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ActionTarget {
    Root(ActionId),
    Comp(ComponentId, ComponentActionId, CompActionContext),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ActionCallerScope {
    /// Scoped to a single receiving action and action-prop index when at most
    /// `MAX_SCOPED_ACTION_TARGETS` distinct actions reach the action prop.
    Target(ActionTarget, u16),
    /// Shared across all receiving actions on high-fan-in action props so
    /// fan-in stays strictly O(actions + handlers).
    Merged(u16),
}

impl ActionCallerScope {
    fn prop_pos(self) -> u16 {
        match self {
            Self::Target(_, pos) | Self::Merged(pos) => pos,
        }
    }

    fn target(self) -> Option<ActionTarget> {
        match self {
            Self::Target(target, _) => Some(target),
            Self::Merged(_) => None,
        }
    }
}

#[derive(Default)]
struct RootPropBindingsByOffset {
    mounts: Vec<ActionPropBinding>,
    targets: Vec<(ComponentId, u16)>,
}

/// Strictly O(|Plan|) indexed action-call graph.
///
/// Action-prop call sites and `Does::Prop` forwarding chains are evaluated via
/// bounded-context [`Node::ActionPropArg`] dataflow nodes rather than expanded
/// per bound action, keeping fan-in strictly linear O(actions + handlers) while
/// preserving full per-action isolation for up to `MAX_SCOPED_ACTION_TARGETS`
/// distinct targets per action prop.
struct ActionCallGraph {
    slot_writers: Vec<Vec<ActionId>>,
    own_writers: BTreeMap<(ComponentId, u16), Vec<ComponentActionId>>,
    call_prop_actions: BTreeMap<(ComponentId, u16), Vec<ComponentActionId>>,
    root_unconstrained: BTreeSet<ActionId>,
    /// Deduplicated `Tables::data` leading-argument ranges per root action,
    /// indexed by range length (`action -> len -> starts`) so demanded
    /// parameter positions only visit ranges with `len > pos`.
    root_direct_leading_ranges: BTreeMap<ActionId, BTreeMap<u32, Vec<u32>>>,
    comp_direct_args: BTreeMap<(ComponentId, ComponentActionId), DirectActionCallSites>,
    root_prop_bindings: BTreeMap<ActionId, BTreeMap<u16, RootPropBindingsByOffset>>,
    comp_prop_bindings: BTreeMap<(ComponentId, ComponentActionId), Vec<ActionPropBinding>>,
    prop_forwards: BTreeMap<(ComponentId, u16), Vec<ActionPropForward>>,
    prop_call_sites: BTreeMap<(ComponentId, u16), Vec<PropCallSite>>,
    high_fan_in_props: BTreeSet<(ComponentId, u16)>,
}

/// Pre-indexed view of `Tables::shared_elements` built once per screen query
/// so per-action carry expansion never rescans the full shared-element table
/// and unreachable dynamic-key mounts never pollute transfer matching.
struct SharedElementIndex {
    /// Indices into `Tables::shared_elements` for each `SharedElementTarget::Use(arm_id)`.
    by_arm: BTreeMap<ArmId, Vec<usize>>,
    /// Indices into `Tables::shared_elements` for each `se.transferable == Some(comp)`.
    by_transferable: BTreeMap<ComponentId, Vec<usize>>,
    /// Transferable components that have at least one LIVE `Use(_)` mount with a
    /// dynamic `SharedElementKey::Binding(_)` key.
    has_live_dynamic_key: BTreeSet<ComponentId>,
    /// Canonical key ID per static `StrId`, interned once per distinct `StrId`
    /// while mapping distinct `StrId`s with identical text to the same ID.
    canonical_static_key: HashMap<crate::ids::StrId, u32>,
}

impl SharedElementIndex {
    fn build(t: &Tables, live_components: &[bool]) -> Self {
        let mut by_arm: BTreeMap<ArmId, Vec<usize>> = BTreeMap::new();
        let mut by_transferable: BTreeMap<ComponentId, Vec<usize>> = BTreeMap::new();
        let mut has_live_dynamic_key: BTreeSet<ComponentId> = BTreeSet::new();
        let mut canonical_static_key: HashMap<crate::ids::StrId, u32> = HashMap::new();
        let mut text_to_key_id: HashMap<&str, u32> = HashMap::new();
        let mut next_key_id: u32 = 0;
        for (idx, se) in t.shared_elements.iter().enumerate() {
            if let SharedElementKey::Static(str_id) = se.key
                && !canonical_static_key.contains_key(&str_id)
                && let Some(text) = t.string(str_id)
            {
                let key_id = match text_to_key_id.get(text) {
                    Some(&existing) => existing,
                    None => {
                        let id = next_key_id;
                        next_key_id = next_key_id.saturating_add(1);
                        text_to_key_id.insert(text, id);
                        id
                    }
                };
                canonical_static_key.insert(str_id, key_id);
            }
            let SharedElementTarget::Use(arm_id) = se.target else {
                continue;
            };
            let Some(trans_comp) = se.transferable else {
                continue;
            };
            by_arm.entry(arm_id).or_default().push(idx);
            by_transferable.entry(trans_comp).or_default().push(idx);
            if matches!(se.key, SharedElementKey::Binding(_))
                && live_components
                    .get(se.component.index())
                    .copied()
                    .unwrap_or(false)
            {
                has_live_dynamic_key.insert(trans_comp);
            }
        }
        Self {
            by_arm,
            by_transferable,
            has_live_dynamic_key,
            canonical_static_key,
        }
    }

    fn canonical_key(&self, str_id: crate::ids::StrId) -> Option<u32> {
        self.canonical_static_key.get(&str_id).copied()
    }

    fn slot_key_bucket(&self, trans_comp: ComponentId, key: SharedElementKey) -> SlotKeyBucket {
        if self.has_live_dynamic_key.contains(&trans_comp) {
            return SlotKeyBucket::Dynamic;
        }
        match key {
            SharedElementKey::Static(s) => match self.canonical_key(s) {
                Some(id) => SlotKeyBucket::Static(id),
                None => SlotKeyBucket::Dynamic,
            },
            SharedElementKey::Binding(_) => SlotKeyBucket::Dynamic,
        }
    }
}

/// Identifies an isolated transferable-carry domain so display-side carry on
/// the queried screen never merges with action-caller carry under another key,
/// and distinct action callers stay isolated up to `MAX_ACTION_CARRY_DOMAINS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum CarryDomain {
    Display,
    Action(u8),
    ActionMerged,
}

type ActivatedPropForwardEdges =
    BTreeMap<(ComponentId, ActionCallerScope), BTreeSet<(ComponentId, ActionCallerScope, ArmId)>>;
type ActivatedMountsByScope = BTreeMap<
    (ComponentId, ActionCallerScope),
    Vec<(ActionMount, PropMode, Option<ActionCallerScope>)>,
>;
type ActivatedActionMountKey = (
    ComponentId,
    ActionCallerScope,
    ActionMount,
    PropMode,
    Option<ActionCallerScope>,
);
type LiveSlotByArmAndComp<'a> = BTreeMap<(ArmId, ComponentId), Vec<(ComponentId, &'a [Value])>>;

fn target_to_comp_context(target: ActionTarget, prop_pos: u16) -> CompActionContext {
    match target {
        ActionTarget::Root(root_id) => CompActionContext::RootAction(root_id, prop_pos),
        ActionTarget::Comp(owner, action, outer_ctx) => match outer_ctx {
            CompActionContext::Normal => CompActionContext::CompAction(CompActionChain::single(
                OuterActionOrigin::Normal,
                owner,
                action,
                prop_pos,
            )),
            CompActionContext::Ancestor => CompActionContext::CompAction(CompActionChain::single(
                OuterActionOrigin::Ancestor,
                owner,
                action,
                prop_pos,
            )),
            CompActionContext::Carry(domain) => CompActionContext::CompAction(
                CompActionChain::single(OuterActionOrigin::Carry(domain), owner, action, prop_pos),
            ),
            CompActionContext::CarryAncestor(domain) => {
                CompActionContext::CompAction(CompActionChain::single(
                    OuterActionOrigin::CarryAncestor(domain),
                    owner,
                    action,
                    prop_pos,
                ))
            }
            CompActionContext::RootAction(root_id, outer_prop_pos) => {
                CompActionContext::CompAction(CompActionChain::single(
                    OuterActionOrigin::RootAction(root_id, outer_prop_pos),
                    owner,
                    action,
                    prop_pos,
                ))
            }
            CompActionContext::OtherCaller(outer_prop_pos) => {
                CompActionContext::CompAction(CompActionChain::single(
                    OuterActionOrigin::OtherCaller(outer_prop_pos),
                    owner,
                    action,
                    prop_pos,
                ))
            }
            CompActionContext::CompAction(chain) => {
                CompActionContext::CompAction(chain.push(owner, action, prop_pos))
            }
        },
    }
}

fn comp_action_context(mode: PropMode) -> CompActionContext {
    match mode {
        PropMode::Normal => CompActionContext::Normal,
        PropMode::Ancestor => CompActionContext::Ancestor,
        PropMode::Carry(domain) => CompActionContext::Carry(domain),
        PropMode::CarryAncestor(domain) => CompActionContext::CarryAncestor(domain),
        PropMode::ActionCaller(scope) => match scope {
            ActionCallerScope::Target(target, prop_pos) => target_to_comp_context(target, prop_pos),
            ActionCallerScope::Merged(prop_pos) => CompActionContext::OtherCaller(prop_pos),
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum PropMode {
    Normal,
    /// External ancestor / slot-supplier context used exclusively for prop-fill
    /// expressions supplied by callers outside the queried screen/component so
    /// a component occupying both supplier and rendered-descendant roles never
    /// merges supplier-only values into rendered display bindings.
    Ancestor,
    Carry(CarryDomain),
    /// External ancestor context supplying props to a transferable mount in
    /// `Carry(domain)`, isolated from `Carry(domain)` so ancestor fills for an
    /// outer component carrying a differently keyed inner transferable never
    /// leak into the outer component's own carried state.
    CarryAncestor(CarryDomain),
    /// Action-caller context scoped to a receiving action (or merged high-fan-in
    /// bucket) and action-prop index on the receiving component.
    ActionCaller(ActionCallerScope),
}

struct ReverseMountIndex {
    routes_by_comp: Vec<Vec<RouteId>>,
    stack_routes_by_comp: Vec<Vec<StackRouteId>>,
    /// Arms whose `arm.shows` mounts `comp`: `(arm_id, owner_comp, for_region)`.
    shows_arms_by_comp: Vec<Vec<(ArmId, ComponentId, Option<RegionId>)>>,
    /// Arms whose `arm.slot` mounts `comp`: `(arm_id, owner_comp, for_region)`.
    slot_arms_by_comp: Vec<Vec<(ArmId, ComponentId, Option<RegionId>)>>,
}

#[derive(Default)]
struct TransferableKeys {
    has_dynamic: bool,
    static_keys: HashSet<u32>,
}

impl TransferableKeys {
    fn record(&mut self, se_index: &SharedElementIndex, key: SharedElementKey) {
        match key {
            SharedElementKey::Static(s) => {
                if let Some(id) = se_index.canonical_key(s) {
                    self.static_keys.insert(id);
                } else {
                    self.has_dynamic = true;
                }
            }
            SharedElementKey::Binding(_) => {
                self.has_dynamic = true;
            }
        }
    }

    fn matches(&self, se_index: &SharedElementIndex, key: SharedElementKey) -> bool {
        match key {
            SharedElementKey::Binding(_) => true,
            SharedElementKey::Static(s) => {
                if self.has_dynamic {
                    return true;
                }
                match se_index.canonical_key(s) {
                    Some(id) => self.static_keys.contains(&id),
                    None => true,
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Node {
    Slot(SlotId),
    Derive(DeriveId),
    Own(ComponentId, u16, PropMode),
    BindingOwn(usize, ComponentId, u16, PropMode),
    Prop(ComponentId, u16, PropMode),
    BindingProp(usize, ComponentId, u16, PropMode),
    RootActionParam(ActionId, u16),
    CompActionParam(ComponentId, ComponentActionId, u16, PropMode),
    BindingCompActionParam(usize, ComponentId, ComponentActionId, u16, PropMode),
    ActionPropArg(ComponentId, ActionCallerScope, u16),
    BindingActionPropArg(usize, ComponentId, ActionCallerScope, u16),
    ActionPropCall(ComponentId, u16, PropMode),
    BindingActionPropCall(usize, ComponentId, u16, PropMode),
    ForItem(RegionId, PropMode),
    BindingForItem(usize, RegionId, PropMode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum EvalUnit {
    SlotStart(SlotId),
    Action(ActionId),
    RootActionParam(ActionId, u16),
    Derive(DeriveId),
    OwnStart(ComponentId, u16, PropMode),
    BindingOwnStart(usize, ComponentId, u16, PropMode),
    CompAction(ComponentId, ComponentActionId, PropMode),
    BindingCompAction(usize, ComponentId, ComponentActionId, PropMode),
    CompActionParam(ComponentId, ComponentActionId, u16, PropMode),
    BindingCompActionParam(usize, ComponentId, ComponentActionId, u16, PropMode),
    ActionPropArg(ComponentId, ActionCallerScope, u16),
    BindingActionPropArg(usize, ComponentId, ActionCallerScope, u16),
    Prop(ComponentId, u16, PropMode),
    BindingProp(usize, ComponentId, u16, PropMode),
    ForItem(RegionId, PropMode),
    BindingForItem(usize, RegionId, PropMode),
    CarryOwn(ComponentId, u16),
    CarryActionOwn(ComponentId, u16, ActionCallerScope, CarryDomain),
    CarryBindingActionOwn(usize, ComponentId, u16, ActionCallerScope, CarryDomain),
    Binding(usize),
}

#[derive(Clone, Copy, Debug)]
enum ParamEnv {
    None,
    ForRegion(RegionId),
    Shape(TypeId),
    RootAction(ActionId),
    CompAction(ComponentId, ComponentActionId),
}

/// Abstract approximation of media-relevant text content flowing through
/// Primer bytecode.
///
/// Only strings matching declared `Picture` or `Video` paths are interned into
/// `strings` (as compact IDs `0..K`), while `list_elem` and `record_fields`
/// preserve structural precision across `Instr::Field`, `Instr::Item`,
/// `Instr::Map`, `Instr::Filter`, and `for` regions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct AbsVal {
    strings: BTreeSet<u32>,
    dynamic: bool,
    /// Once flattened (due to depth clamp or node-count cap), stays flattened
    /// monotonically under joins so fixed-point iteration never oscillates.
    flattened: bool,
    /// `true` when at least one reachable path can yield a value that does NOT
    /// replace `Image.assetId` (e.g. non-text primitive, container, `None`, or
    /// a non-empty string not naming a declared picture).
    may_omit_image: bool,
    /// `true` when a path explicitly produces `""` (which sets `Image.assetId`
    /// to `u32::MAX` rather than keeping the engine-initialized default `0`).
    clears_image: bool,
    some_val: Option<Rc<AbsVal>>,
    list_elem: Option<Rc<AbsVal>>,
    map_val: Option<Rc<AbsVal>>,
    record_fields: Option<Vec<Rc<AbsVal>>>,
}

impl AbsVal {
    fn empty() -> Self {
        Self::default()
    }

    fn omit_image() -> Self {
        Self {
            may_omit_image: true,
            ..Self::default()
        }
    }

    fn clear_image() -> Self {
        Self {
            clears_image: true,
            ..Self::default()
        }
    }

    fn dynamic() -> Self {
        Self {
            dynamic: true,
            may_omit_image: true,
            ..Self::default()
        }
    }

    fn single_media(id: u32, is_picture: bool, track_default_image: bool) -> Self {
        let mut strings = BTreeSet::new();
        strings.insert(id);
        Self {
            strings,
            may_omit_image: track_default_image && !is_picture,
            ..Self::default()
        }
    }

    fn is_empty(&self) -> bool {
        self.strings.is_empty()
            && !self.dynamic
            && !self.flattened
            && !self.may_omit_image
            && !self.clears_image
            && self.some_val.is_none()
            && self.list_elem.is_none()
            && self.map_val.is_none()
            && self.record_fields.is_none()
    }

    fn has_structured_media(&self) -> bool {
        !self.strings.is_empty()
            || self.dynamic
            || self.may_omit_image
            || self.clears_image
            || self.some_val.is_some()
            || self.list_elem.is_some()
            || self.map_val.is_some()
            || self.record_fields.is_some()
    }

    fn string_count(&self) -> usize {
        if self.some_val.is_none()
            && self.list_elem.is_none()
            && self.map_val.is_none()
            && self.record_fields.is_none()
        {
            return self.strings.len();
        }
        let mut seen = HashSet::new();
        self.string_count_inner(&mut seen)
    }

    fn string_count_inner(&self, seen: &mut HashSet<usize>) -> usize {
        let ptr = core::ptr::from_ref(self) as usize;
        if !seen.insert(ptr) {
            return 0;
        }
        let mut count = self.strings.len();
        if let Some(inner) = self.some_val.as_deref() {
            count = count.saturating_add(inner.string_count_inner(seen));
        }
        if let Some(elem) = self.list_elem.as_deref() {
            count = count.saturating_add(elem.string_count_inner(seen));
        }
        if let Some(val) = self.map_val.as_deref() {
            count = count.saturating_add(val.string_count_inner(seen));
        }
        if let Some(fields) = self.record_fields.as_ref() {
            for field in fields {
                count = count.saturating_add(field.string_count_inner(seen));
            }
        }
        count
    }

    fn node_count(&self) -> usize {
        let mut count = 1usize;
        if let Some(inner) = self.some_val.as_deref() {
            count = count.saturating_add(inner.node_count());
        }
        if let Some(elem) = self.list_elem.as_deref() {
            count = count.saturating_add(elem.node_count());
        }
        if let Some(val) = self.map_val.as_deref() {
            count = count.saturating_add(val.node_count());
        }
        if let Some(fields) = self.record_fields.as_ref() {
            for field in fields {
                count = count.saturating_add(field.node_count());
                if count > MAX_ABS_NODES {
                    return count;
                }
            }
        }
        count
    }

    fn flatten_budgeted(&self, budget: &mut usize) -> Self {
        let mut strings = BTreeSet::new();
        let mut dynamic = false;
        let mut may_omit = self.may_omit_image;
        let mut clears = self.clears_image;
        let mut seen = HashSet::new();
        let mut rem = Some(&mut *budget);
        if !self.collect_all_inner(
            &mut seen,
            &mut strings,
            &mut dynamic,
            &mut may_omit,
            &mut clears,
            &mut rem,
        ) {
            return Self {
                strings: BTreeSet::new(),
                dynamic: true,
                flattened: true,
                may_omit_image: true,
                clears_image: clears,
                some_val: None,
                list_elem: None,
                map_val: None,
                record_fields: None,
            };
        }
        Self {
            strings,
            dynamic,
            flattened: true,
            may_omit_image: may_omit || dynamic,
            clears_image: clears,
            some_val: None,
            list_elem: None,
            map_val: None,
            record_fields: None,
        }
    }

    fn bound_nodes_budgeted(self, budget: &mut usize) -> Self {
        if self.node_count() > MAX_ABS_NODES {
            self.flatten_budgeted(budget)
        } else {
            self
        }
    }

    fn exceeds_depth(&self, max_depth: usize) -> bool {
        if self.flattened {
            return false;
        }
        if max_depth == 0 {
            return self.some_val.is_some()
                || self.list_elem.is_some()
                || self.map_val.is_some()
                || self.record_fields.is_some();
        }
        let child_depth = max_depth.saturating_sub(1);
        if let Some(inner) = self.some_val.as_deref()
            && inner.exceeds_depth(child_depth)
        {
            return true;
        }
        if let Some(elem) = self.list_elem.as_deref()
            && elem.exceeds_depth(child_depth)
        {
            return true;
        }
        if let Some(val) = self.map_val.as_deref()
            && val.exceeds_depth(child_depth)
        {
            return true;
        }
        if let Some(fields) = self.record_fields.as_ref()
            && fields.iter().any(|field| field.exceeds_depth(child_depth))
        {
            return true;
        }
        false
    }

    fn clamp_rc_budgeted(val: Rc<Self>, max_depth: usize, budget: &mut usize) -> Rc<Self> {
        if !val.exceeds_depth(max_depth) && val.node_count() <= MAX_ABS_NODES {
            return val;
        }
        let mut memo = HashMap::new();
        Self::clamp_rc_inner(val, max_depth, budget, &mut memo)
    }

    fn clamp_rc_inner(
        val: Rc<Self>,
        max_depth: usize,
        budget: &mut usize,
        memo: &mut HashMap<(usize, usize), Rc<Self>>,
    ) -> Rc<Self> {
        if !val.exceeds_depth(max_depth) && val.node_count() <= MAX_ABS_NODES {
            return val;
        }
        let key = (Rc::as_ptr(&val) as usize, max_depth);
        if let Some(cached) = memo.get(&key) {
            return Rc::clone(cached);
        }
        if val.flattened || max_depth == 0 {
            let flat = Rc::new(val.flatten_budgeted(budget));
            memo.insert(key, Rc::clone(&flat));
            return flat;
        }
        if *budget == 0 {
            return Rc::new(Self {
                strings: BTreeSet::new(),
                dynamic: true,
                flattened: true,
                may_omit_image: true,
                clears_image: false,
                some_val: None,
                list_elem: None,
                map_val: None,
                record_fields: None,
            });
        }
        *budget = budget.saturating_sub(1);
        if val.strings.len() > *budget {
            *budget = 0;
            return Rc::new(Self {
                strings: BTreeSet::new(),
                dynamic: true,
                flattened: true,
                may_omit_image: true,
                clears_image: false,
                some_val: None,
                list_elem: None,
                map_val: None,
                record_fields: None,
            });
        }
        *budget = budget.saturating_sub(val.strings.len());
        let child_depth = max_depth.saturating_sub(1);
        let clamped = Rc::new(
            Self {
                strings: val.strings.clone(),
                dynamic: val.dynamic,
                flattened: false,
                may_omit_image: val.may_omit_image,
                clears_image: val.clears_image,
                some_val: val
                    .some_val
                    .as_ref()
                    .map(|inner| Self::clamp_rc_inner(Rc::clone(inner), child_depth, budget, memo)),
                list_elem: val
                    .list_elem
                    .as_ref()
                    .map(|elem| Self::clamp_rc_inner(Rc::clone(elem), child_depth, budget, memo)),
                map_val: val
                    .map_val
                    .as_ref()
                    .map(|v| Self::clamp_rc_inner(Rc::clone(v), child_depth, budget, memo)),
                record_fields: val.record_fields.as_ref().map(|fields| {
                    fields
                        .iter()
                        .map(|field| {
                            Self::clamp_rc_inner(Rc::clone(field), child_depth, budget, memo)
                        })
                        .collect()
                }),
            }
            .bound_nodes_budgeted(budget),
        );
        memo.insert(key, Rc::clone(&clamped));
        clamped
    }

    fn some_budgeted(inner: Rc<AbsVal>, track_default_image: bool, budget: &mut usize) -> Self {
        if !track_default_image && !inner.has_structured_media() {
            return Self::empty();
        }
        let inner_clamped = if inner.has_structured_media() {
            Self::clamp_rc_budgeted(inner, MAX_ABS_DEPTH.saturating_sub(1), budget)
        } else {
            inner
        };
        Self {
            may_omit_image: track_default_image,
            some_val: Some(inner_clamped),
            ..Self::default()
        }
        .bound_nodes_budgeted(budget)
    }

    fn list_budgeted(elem: Rc<AbsVal>, track_default_image: bool, budget: &mut usize) -> Self {
        if !track_default_image && !elem.has_structured_media() {
            return Self::empty();
        }
        let elem_clamped = if elem.has_structured_media() {
            Self::clamp_rc_budgeted(elem, MAX_ABS_DEPTH.saturating_sub(1), budget)
        } else {
            elem
        };
        Self {
            may_omit_image: track_default_image,
            list_elem: Some(elem_clamped),
            ..Self::default()
        }
        .bound_nodes_budgeted(budget)
    }

    fn map_budgeted(val: Rc<AbsVal>, track_default_image: bool, budget: &mut usize) -> Self {
        if !track_default_image && !val.has_structured_media() {
            return Self::empty();
        }
        let val_clamped = if val.has_structured_media() {
            Self::clamp_rc_budgeted(val, MAX_ABS_DEPTH.saturating_sub(1), budget)
        } else {
            val
        };
        Self {
            may_omit_image: track_default_image,
            map_val: Some(val_clamped),
            ..Self::default()
        }
        .bound_nodes_budgeted(budget)
    }

    fn record_budgeted(
        fields: Vec<Rc<AbsVal>>,
        track_default_image: bool,
        budget: &mut usize,
    ) -> Self {
        let has_any = fields.iter().any(|f| f.has_structured_media());
        if !track_default_image && !has_any {
            return Self::empty();
        }
        let clamped_fields = if has_any {
            let mut memo = HashMap::new();
            let child_depth = MAX_ABS_DEPTH.saturating_sub(1);
            fields
                .into_iter()
                .map(|f| Self::clamp_rc_inner(f, child_depth, budget, &mut memo))
                .collect()
        } else {
            fields
        };
        Self {
            may_omit_image: track_default_image,
            record_fields: Some(clamped_fields),
            ..Self::default()
        }
        .bound_nodes_budgeted(budget)
    }

    /// Projects field `idx` as a shared `Rc<AbsVal>`, returning `(val, copied)`
    /// where `copied == false` means zero-copy O(1) `Rc::clone` of the field.
    fn project_field_rc(
        &self,
        idx: usize,
        empty_abs: &Rc<Self>,
        omit_image_abs: &Rc<Self>,
    ) -> (Rc<Self>, bool) {
        if self.map_val.is_none() && !self.dynamic && self.strings.is_empty() && !self.flattened {
            return match self.record_fields.as_ref() {
                Some(fields) => match fields.get(idx) {
                    Some(field) => (Rc::clone(field), false),
                    None => (Rc::clone(omit_image_abs), false),
                },
                None => {
                    if self.may_omit_image {
                        (Rc::clone(omit_image_abs), false)
                    } else {
                        (Rc::clone(empty_abs), false)
                    }
                }
            };
        }
        (Rc::new(self.project_field(idx)), true)
    }

    /// Projects list element as a shared `Rc<AbsVal>`, returning `(val, copied)`
    /// where `copied == false` means zero-copy O(1) `Rc::clone` of the element.
    fn project_element_rc(&self, empty_abs: &Rc<Self>) -> (Rc<Self>, bool) {
        if !self.dynamic && self.strings.is_empty() && !self.flattened {
            return match self.list_elem.as_ref() {
                Some(elem) => (Rc::clone(elem), false),
                None => (Rc::clone(empty_abs), false),
            };
        }
        (Rc::new(self.project_element()), true)
    }

    fn project_field(&self, idx: usize) -> Self {
        let mut out = self
            .record_fields
            .as_ref()
            .and_then(|fields| fields.get(idx))
            .map(|field| (**field).clone())
            .unwrap_or_else(|| {
                if self.map_val.is_some() {
                    Self::empty()
                } else if self.may_omit_image {
                    Self::omit_image()
                } else {
                    Self::empty()
                }
            });
        if let Some(map_val) = self.map_val.as_deref() {
            out.join_from(map_val);
        }
        if self.dynamic {
            out.dynamic = true;
            out.may_omit_image = true;
        }
        if self.flattened {
            out.flattened = true;
            out.may_omit_image |= self.may_omit_image;
            out.clears_image |= self.clears_image;
        }
        // Always preserve flattened candidates in `self.strings` even when
        // `record_fields` or `map_val` is also populated (e.g. from joining a
        // depth-clamped deep record with a shallower structured record).
        if !self.strings.is_empty() {
            out.strings.extend(self.strings.iter().copied());
        }
        out
    }

    fn project_element(&self) -> Self {
        let mut out = self.list_elem.as_deref().cloned().unwrap_or_else(Self::empty);
        if self.dynamic {
            out.dynamic = true;
            out.may_omit_image = true;
        }
        if self.flattened {
            out.flattened = true;
            out.may_omit_image |= self.may_omit_image;
            out.clears_image |= self.clears_image;
        }
        // Always preserve flattened candidates in `self.strings` even when
        // `list_elem` is also populated.
        if !self.strings.is_empty() {
            out.strings.extend(self.strings.iter().copied());
        }
        out
    }

    /// Projects optional payload as a shared `Rc<AbsVal>`, returning `(val, copied)`
    /// where `copied == false` means zero-copy O(1) `Rc::clone` of the payload.
    fn project_some_rc(&self, empty_abs: &Rc<Self>) -> (Rc<Self>, bool) {
        if !self.dynamic && self.strings.is_empty() && !self.flattened {
            return match self.some_val.as_ref() {
                Some(inner) => (Rc::clone(inner), false),
                None => (Rc::clone(empty_abs), false),
            };
        }
        (Rc::new(self.project_some()), true)
    }

    fn project_some(&self) -> Self {
        let mut out = self.some_val.as_deref().cloned().unwrap_or_else(Self::empty);
        if self.dynamic {
            out.dynamic = true;
            out.may_omit_image = true;
        }
        if self.flattened {
            out.flattened = true;
            out.may_omit_image |= self.may_omit_image;
            out.clears_image |= self.clears_image;
        }
        if !self.strings.is_empty() {
            out.strings.extend(self.strings.iter().copied());
        }
        out
    }

    fn collect_all(&self, out_strings: &mut BTreeSet<u32>, out_dynamic: &mut bool) {
        if self.some_val.is_none()
            && self.list_elem.is_none()
            && self.map_val.is_none()
            && self.record_fields.is_none()
        {
            if self.dynamic {
                *out_dynamic = true;
                out_strings.clear();
            } else if !*out_dynamic {
                out_strings.extend(self.strings.iter().copied());
            }
            return;
        }
        let mut seen = HashSet::new();
        let mut may_omit = false;
        let mut clears = false;
        let mut no_budget = None;
        let _ = self.collect_all_inner(
            &mut seen,
            out_strings,
            out_dynamic,
            &mut may_omit,
            &mut clears,
            &mut no_budget,
        );
    }

    fn collect_all_inner(
        &self,
        seen: &mut HashSet<usize>,
        out_strings: &mut BTreeSet<u32>,
        out_dynamic: &mut bool,
        out_may_omit: &mut bool,
        out_clears: &mut bool,
        budget: &mut Option<&mut usize>,
    ) -> bool {
        let ptr = core::ptr::from_ref(self) as usize;
        if !seen.insert(ptr) {
            return true;
        }
        *out_may_omit |= self.may_omit_image;
        *out_clears |= self.clears_image;
        if let Some(rem) = budget.as_deref_mut() {
            if *rem == 0 {
                *out_dynamic = true;
                *out_may_omit = true;
                out_strings.clear();
                return false;
            }
            *rem = rem.saturating_sub(1);
        }
        if self.dynamic {
            *out_dynamic = true;
            *out_may_omit = true;
            out_strings.clear();
            return true;
        }
        if !*out_dynamic && !self.strings.is_empty() {
            if let Some(rem) = budget.as_deref_mut() {
                if self.strings.len() > *rem {
                    *rem = 0;
                    *out_dynamic = true;
                    *out_may_omit = true;
                    out_strings.clear();
                    return false;
                }
                *rem = rem.saturating_sub(self.strings.len());
            }
            out_strings.extend(self.strings.iter().copied());
        }
        if let Some(inner) = self.some_val.as_deref()
            && !inner.collect_all_inner(
                seen,
                out_strings,
                out_dynamic,
                out_may_omit,
                out_clears,
                budget,
            )
        {
            return false;
        }
        if *out_dynamic {
            out_strings.clear();
            return true;
        }
        if let Some(elem) = self.list_elem.as_deref()
            && !elem.collect_all_inner(
                seen,
                out_strings,
                out_dynamic,
                out_may_omit,
                out_clears,
                budget,
            )
        {
            return false;
        }
        if *out_dynamic {
            out_strings.clear();
            return true;
        }
        if let Some(val) = self.map_val.as_deref()
            && !val.collect_all_inner(
                seen,
                out_strings,
                out_dynamic,
                out_may_omit,
                out_clears,
                budget,
            )
        {
            return false;
        }
        if *out_dynamic {
            out_strings.clear();
            return true;
        }
        if let Some(fields) = self.record_fields.as_ref() {
            for field in fields {
                if !field.collect_all_inner(
                    seen,
                    out_strings,
                    out_dynamic,
                    out_may_omit,
                    out_clears,
                    budget,
                ) {
                    return false;
                }
                if *out_dynamic {
                    out_strings.clear();
                    return true;
                }
            }
        }
        true
    }

    /// Monotonically joins `other` into `self`. Returns `true` iff `self` grew.
    fn join_from(&mut self, other: &Self) -> bool {
        let mut unlimited = usize::MAX;
        self.join_from_budgeted(other, &mut unlimited)
    }

    fn join_from_budgeted(&mut self, other: &Self, budget: &mut usize) -> bool {
        if other.is_empty() {
            return false;
        }
        let mut changed = false;
        if other.flattened && !self.flattened {
            *self = self.flatten_budgeted(budget);
            changed = true;
        }
        if self.flattened {
            let mut other_strings = BTreeSet::new();
            let mut other_dynamic = false;
            let mut other_may_omit = other.may_omit_image;
            let mut other_clears = other.clears_image;
            let mut seen = HashSet::new();
            let mut rem = Some(&mut *budget);
            let ok = other.collect_all_inner(
                &mut seen,
                &mut other_strings,
                &mut other_dynamic,
                &mut other_may_omit,
                &mut other_clears,
                &mut rem,
            );
            if (!ok || other_dynamic) && !self.dynamic {
                self.dynamic = true;
                self.may_omit_image = true;
                self.strings.clear();
                changed = true;
            }
            if other_may_omit && !self.may_omit_image {
                self.may_omit_image = true;
                changed = true;
            }
            if other_clears && !self.clears_image {
                self.clears_image = true;
                changed = true;
            }
            if !self.dynamic {
                for id in other_strings {
                    if self.strings.insert(id) {
                        changed = true;
                    }
                }
            }
            return changed;
        }
        if other.may_omit_image && !self.may_omit_image {
            self.may_omit_image = true;
            changed = true;
        }
        if other.clears_image && !self.clears_image {
            self.clears_image = true;
            changed = true;
        }
        if other.dynamic && !self.dynamic {
            self.dynamic = true;
            self.may_omit_image = true;
            self.strings.clear();
            changed = true;
        }
        if !self.dynamic {
            for &id in &other.strings {
                if self.strings.insert(id) {
                    changed = true;
                }
            }
        }
        if let Some(other_some) = other.some_val.as_ref() {
            match self.some_val.as_mut() {
                None => {
                    self.some_val = Some(Rc::clone(other_some));
                    changed = true;
                }
                Some(self_some) => {
                    if !Rc::ptr_eq(self_some, other_some)
                        && Rc::make_mut(self_some).join_from_budgeted(other_some, budget)
                    {
                        changed = true;
                    }
                }
            }
        }
        if let Some(other_elem) = other.list_elem.as_ref() {
            match self.list_elem.as_mut() {
                None => {
                    self.list_elem = Some(Rc::clone(other_elem));
                    changed = true;
                }
                Some(self_elem) => {
                    if !Rc::ptr_eq(self_elem, other_elem)
                        && Rc::make_mut(self_elem).join_from_budgeted(other_elem, budget)
                    {
                        changed = true;
                    }
                }
            }
        }
        if let Some(other_val) = other.map_val.as_ref() {
            match self.map_val.as_mut() {
                None => {
                    self.map_val = Some(Rc::clone(other_val));
                    changed = true;
                }
                Some(self_val) => {
                    if !Rc::ptr_eq(self_val, other_val)
                        && Rc::make_mut(self_val).join_from_budgeted(other_val, budget)
                    {
                        changed = true;
                    }
                }
            }
        }
        if let Some(other_fields) = other.record_fields.as_ref() {
            match self.record_fields.as_mut() {
                None => {
                    self.record_fields = Some(other_fields.clone());
                    changed = true;
                }
                Some(self_fields) => {
                    if self_fields.len() < other_fields.len() {
                        let empty = Rc::new(Self::empty());
                        self_fields.resize_with(other_fields.len(), || Rc::clone(&empty));
                        changed = true;
                    }
                    for (dst, src) in self_fields.iter_mut().zip(other_fields.iter()) {
                        if !Rc::ptr_eq(dst, src)
                            && Rc::make_mut(dst).join_from_budgeted(src, budget)
                        {
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed && self.node_count() > MAX_ABS_NODES {
            *self = self.flatten_budgeted(budget);
        }
        changed
    }
}

#[derive(Clone)]
struct BlockState {
    stack: Vec<Rc<AbsVal>>,
    locals: Vec<Rc<AbsVal>>,
}

fn join_rc_abs(
    dst: &mut Rc<AbsVal>,
    src: &Rc<AbsVal>,
    work_steps: &mut usize,
    media_work: &mut usize,
) -> bool {
    if Rc::ptr_eq(dst, src) || src.is_empty() {
        return false;
    }
    if dst.is_empty() {
        *dst = Rc::clone(src);
        return true;
    }
    *work_steps = work_steps.saturating_add(src.node_count().max(1));
    *media_work = media_work.saturating_add(src.string_count());
    if Rc::strong_count(dst) > 1 {
        *work_steps = work_steps.saturating_add(dst.node_count().max(1));
        *media_work = media_work.saturating_add(dst.string_count());
    }
    if *work_steps > MAX_ANALYZER_WORK_STEPS || *media_work > MAX_MEDIA_PROPAGATION_WORK {
        return false;
    }
    let initial = MAX_MEDIA_PROPAGATION_WORK
        .saturating_sub(*media_work)
        .min(MAX_ANALYZER_WORK_STEPS.saturating_sub(*work_steps))
        .saturating_add(1);
    let mut rem = initial;
    let changed = Rc::make_mut(dst).join_from_budgeted(src, &mut rem);
    let spent = initial.saturating_sub(rem);
    *media_work = media_work.saturating_add(spent);
    *work_steps = work_steps.saturating_add(spent);
    changed
}

fn record_store(
    stores: &mut BTreeMap<Node, Rc<AbsVal>>,
    target: Node,
    val: Rc<AbsVal>,
    work_steps: &mut usize,
    media_work: &mut usize,
) -> bool {
    match stores.get_mut(&target) {
        Some(existing) => {
            let _ = join_rc_abs(existing, &val, work_steps, media_work);
        }
        None => {
            *work_steps = work_steps.saturating_add(1);
            *media_work = media_work.saturating_add(val.string_count());
            if *work_steps > MAX_ANALYZER_WORK_STEPS || *media_work > MAX_MEDIA_PROPAGATION_WORK {
                return false;
            }
            stores.insert(target, val);
        }
    }
    *work_steps <= MAX_ANALYZER_WORK_STEPS && *media_work <= MAX_MEDIA_PROPAGATION_WORK
}

impl BlockState {
    fn join_from(
        &mut self,
        other: &Self,
        work_steps: &mut usize,
        media_work: &mut usize,
    ) -> bool {
        if self.stack.len() != other.stack.len() || self.locals.len() != other.locals.len() {
            return false;
        }
        *work_steps = work_steps.saturating_add(
            self.stack
                .len()
                .saturating_add(self.locals.len())
                .max(1),
        );
        for (dst, src) in self.stack.iter_mut().zip(other.stack.iter()) {
            let _ = join_rc_abs(dst, src, work_steps, media_work);
        }
        for (dst, src) in self.locals.iter_mut().zip(other.locals.iter()) {
            let _ = join_rc_abs(dst, src, work_steps, media_work);
        }
        true
    }
}

type SitePropKey = (u32, u32, u16);
type ExcludedArmsMap = BTreeMap<ComponentId, BTreeSet<ArmId>>;

struct DynamicArtboardParentIndex {
    direct_parents: HashMap<ComponentId, Vec<ComponentId>>,
    face_parents: HashMap<u32, Vec<ComponentId>>,
    target_faces: HashMap<ComponentId, Vec<u32>>,
    wildcard_parents: Vec<ComponentId>,
}

enum BindingArtboardEdges {
    Exact {
        direct: Vec<ComponentId>,
        faces: Vec<u32>,
    },
    Dynamic,
}

#[derive(Default)]
struct TargetAssetFlags {
    is_image: bool,
    is_video: bool,
    is_font: bool,
    is_shader: bool,
    is_model3d: bool,
    is_script: bool,
    is_any_asset: bool,
    is_artboard: bool,
    check_default_image: bool,
}

impl TargetAssetFlags {
    fn any(&self) -> bool {
        self.is_image
            || self.is_video
            || self.is_font
            || self.is_shader
            || self.is_model3d
            || self.is_script
            || self.is_any_asset
            || self.is_artboard
            || self.check_default_image
    }
}

struct MediaBinding {
    component: ComponentId,
    code: Code,
    /// When `true`, this binding lives on an external parent placement arm for
    /// a direct component query (`ScreenTarget::Component`) and evaluates in
    /// `PropMode::Ancestor`.
    from_ancestor: bool,
    for_region: Option<RegionId>,
    /// Interned index into `MediaAnalyzer::excluded_arms_pool` (`0` = empty).
    excluded_arms_id: usize,
    is_image: bool,
    is_video: bool,
    is_font: bool,
    is_shader: bool,
    is_model3d: bool,
    is_script: bool,
    is_any_asset: bool,
    is_artboard: bool,
    check_default_image: bool,
}

impl ActionCallGraph {
    fn build(
        t: &Tables,
        accepts_children: &[bool],
        live_components: &[bool],
        dynamic_artboard_targets: &BTreeSet<ComponentId>,
    ) -> Self {
        let mut callable_root_actions: BTreeSet<ActionId> = BTreeSet::new();
        let mut root_unconstrained: BTreeSet<ActionId> = BTreeSet::new();
        let mut root_direct_leading_ranges: BTreeMap<ActionId, BTreeMap<u32, Vec<u32>>> =
            BTreeMap::new();
        let mut callable_comp_actions: BTreeSet<(ComponentId, ComponentActionId)> = BTreeSet::new();
        let mut comp_direct_args: BTreeMap<(ComponentId, ComponentActionId), DirectActionCallSites> =
            BTreeMap::new();
        let mut raw_root_prop_bindings: BTreeMap<
            ActionId,
            Vec<(ActionPropBinding, crate::ids::Rows<crate::ids::DataId>)>,
        > = BTreeMap::new();
        struct RawCompPropBinding {
            binding: ActionPropBinding,
            owner_comp: ComponentId,
            for_region: Option<RegionId>,
            values: crate::ids::Rows<crate::ids::HandedId>,
        }
        let mut raw_comp_prop_bindings: BTreeMap<
            (ComponentId, ComponentActionId),
            Vec<RawCompPropBinding>,
        > = BTreeMap::new();
        let mut prop_forwards: BTreeMap<(ComponentId, u16), Vec<ActionPropForward>> =
            BTreeMap::new();
        let mut reverse_forwards: BTreeMap<(ComponentId, u16), Vec<(ComponentId, u16)>> =
            BTreeMap::new();
        let mut prop_bound_roots: BTreeMap<(ComponentId, u16), Vec<ActionId>> = BTreeMap::new();
        let mut prop_bound_comps: BTreeMap<(ComponentId, u16), Vec<(ComponentId, ComponentActionId)>> =
            BTreeMap::new();
        let mut prop_call_sites: BTreeMap<(ComponentId, u16), Vec<PropCallSite>> = BTreeMap::new();
        let mut invocable_props: BTreeSet<(ComponentId, u16)> = BTreeSet::new();
        let mut prop_worklist: VecDeque<(ComponentId, u16)> = VecDeque::new();
        let mut comp_action_worklist: VecDeque<(ComponentId, ComponentActionId)> = VecDeque::new();

        let mark_prop_invocable =
            |key: (ComponentId, u16),
             invocable: &mut BTreeSet<(ComponentId, u16)>,
             queue: &mut VecDeque<(ComponentId, u16)>| {
                if invocable.insert(key) {
                    queue.push_back(key);
                }
            };
        let mark_comp_action_callable =
            |key: (ComponentId, ComponentActionId),
             callable: &mut BTreeSet<(ComponentId, ComponentActionId)>,
             queue: &mut VecDeque<(ComponentId, ComponentActionId)>| {
                if callable.insert(key) {
                    queue.push_back(key);
                }
            };

        let resolve_comp_action =
            |comp: ComponentId, pos: u16| -> Option<(ComponentActionId, usize)> {
                let comp_row = t.components.get(comp.index())?;
                let action_id = comp_row.actions.nth(u32::from(pos))?;
                let action_row = t.component_actions.get(action_id.index())?;
                let param_count = t.fields_of(action_row.params).map_or(0, <[ _ ]>::len);
                Some((action_id, param_count))
            };

        for &dyn_comp in dynamic_artboard_targets {
            if let Some(props) = t.props_of(dyn_comp) {
                for (pos, prop) in props.iter().enumerate() {
                    if matches!(prop.ty, PropType::Action(_))
                        && let Ok(pos_u16) = u16::try_from(pos)
                    {
                        mark_prop_invocable(
                            (dyn_comp, pos_u16),
                            &mut invocable_props,
                            &mut prop_worklist,
                        );
                    }
                }
            }
        }

        for entry in &t.entries {
            callable_root_actions.insert(entry.action);
            root_unconstrained.insert(entry.action);
            if let Some(else_action) = entry.else_ {
                callable_root_actions.insert(else_action);
                root_unconstrained.insert(else_action);
            }
        }
        for route in &t.routes {
            if let Some(close) = route.close {
                callable_root_actions.insert(close);
                root_unconstrained.insert(close);
            }
        }
        for route in &t.stack_routes {
            if let Some(end_action) = route.presentationend {
                callable_root_actions.insert(end_action);
                root_unconstrained.insert(end_action);
            }
        }
        for task in &t.tasks {
            callable_root_actions.insert(task.action);
            root_unconstrained.insert(task.action);
        }
        for mutation in &t.mutations {
            if let Some(then_action) = mutation.then {
                callable_root_actions.insert(then_action);
                root_unconstrained.insert(then_action);
            }
        }

        let mut bind_route_action_fill =
            |mount: ActionMount,
             comp: ComponentId,
             prop_pos: u16,
             action: ActionId,
             leading: crate::ids::Rows<crate::ids::DataId>| {
                prop_bound_roots
                    .entry((comp, prop_pos))
                    .or_default()
                    .push(action);
                let offset = t
                    .leading(leading)
                    .map_or(0, |vals| u16::try_from(vals.len()).unwrap_or(u16::MAX));
                raw_root_prop_bindings.entry(action).or_default().push((
                    ActionPropBinding {
                        mount,
                        child_comp: comp,
                        child_prop: prop_pos,
                        offset,
                    },
                    leading,
                ));
            };

        for (route_idx, route) in t.routes.iter().enumerate() {
            if let Ok(route_u32) = u32::try_from(route_idx) {
                let route_id = RouteId(route_u32);
                if let Some(props) = t.route_props_of(route_id) {
                    for (pos, prop) in props.iter().enumerate() {
                        if let Fill::Action { action, leading } = prop.fill
                            && let Ok(pos_u16) = u16::try_from(pos)
                        {
                            bind_route_action_fill(
                                ActionMount::Route(route_id),
                                route.component,
                                pos_u16,
                                action,
                                leading,
                            );
                        }
                    }
                }
            }
        }
        for (route_idx, route) in t.stack_routes.iter().enumerate() {
            if let Ok(route_u32) = u32::try_from(route_idx) {
                let route_id = StackRouteId(route_u32);
                if let Some(props) = t.stack_props_of(route_id) {
                    for (pos, prop) in props.iter().enumerate() {
                        if let Fill::Action { action, leading } = prop.fill
                            && let Ok(pos_u16) = u16::try_from(pos)
                        {
                            bind_route_action_fill(
                                ActionMount::StackRoute(route_id),
                                route.component,
                                pos_u16,
                                action,
                                leading,
                            );
                        }
                    }
                }
            }
        }

        let mut inspect_arm_action_props =
            |mount: ActionMount,
             child_comp: ComponentId,
             owner_comp: ComponentId,
             for_region: Option<RegionId>,
             props: &[crate::flow::ArmPropRow]| {
                for (pos, prop) in props.iter().enumerate() {
                    let ArmPropFill::Action { does, values } = prop.fill else {
                        continue;
                    };
                    let Ok(child_prop) = u16::try_from(pos) else {
                        continue;
                    };
                    match does {
                        Does::Action(action_pos) => {
                            if let Some((action_id, _)) = resolve_comp_action(owner_comp, action_pos)
                            {
                                prop_bound_comps
                                    .entry((child_comp, child_prop))
                                    .or_default()
                                    .push((owner_comp, action_id));
                                let handed_slice = values.end().and_then(|end| {
                                    t.handed.get(values.start as usize..end as usize)
                                });
                                let next_offset = handed_slice.map_or(0, |rows| {
                                    u16::try_from(rows.len()).unwrap_or(u16::MAX)
                                });
                                raw_comp_prop_bindings
                                    .entry((owner_comp, action_id))
                                    .or_default()
                                    .push(RawCompPropBinding {
                                        binding: ActionPropBinding {
                                            mount,
                                            child_comp,
                                            child_prop,
                                            offset: next_offset,
                                        },
                                        owner_comp,
                                        for_region,
                                        values,
                                    });
                            }
                        }
                        Does::Prop(parent_prop) => {
                            reverse_forwards
                                .entry((child_comp, child_prop))
                                .or_default()
                                .push((owner_comp, parent_prop));
                            prop_forwards
                                .entry((owner_comp, parent_prop))
                                .or_default()
                                .push(ActionPropForward {
                                    mount,
                                    child_comp,
                                    child_prop,
                                    caller: owner_comp,
                                    for_region,
                                    values,
                                });
                        }
                    }
                }
            };

        for (arm_idx, arm) in t.arms.iter().enumerate() {
            let Ok(arm_u32) = u32::try_from(arm_idx) else {
                continue;
            };
            let arm_id = ArmId(arm_u32);
            let Some(region) = t.regions.get(arm.region.index()) else {
                continue;
            };
            let owner_comp = region.component;
            if !live_components
                .get(owner_comp.index())
                .copied()
                .unwrap_or(false)
            {
                continue;
            }
            let for_region = if region.kind == RegionKind::For {
                Some(arm.region)
            } else {
                None
            };
            if let Shows::Component { component, .. } = arm.shows
                && let Some(props) = t.arm_props_of(arm_id)
            {
                inspect_arm_action_props(
                    ActionMount::Arm {
                        arm_id,
                        caller: owner_comp,
                        for_region,
                    },
                    component,
                    owner_comp,
                    for_region,
                    props,
                );
            }
            if let Some(slot) = arm.slot {
                let receiver_accepts = match arm.shows {
                    Shows::Component { component, .. } => accepts_children
                        .get(component.index())
                        .copied()
                        .unwrap_or(false),
                    Shows::Object(_) => false,
                };
                if receiver_accepts && let Some(props) = t.slot_props_of(arm_id) {
                    inspect_arm_action_props(
                        ActionMount::SlotArm {
                            arm_id,
                            caller: owner_comp,
                            for_region,
                        },
                        slot.component,
                        owner_comp,
                        for_region,
                        props,
                    );
                }
            }
        }

        for (handler_idx, handler) in t.handlers.iter().enumerate() {
            let Ok(handler_u32) = u32::try_from(handler_idx) else {
                continue;
            };
            if !live_components
                .get(handler.component.index())
                .copied()
                .unwrap_or(false)
            {
                continue;
            }
            match handler.does {
                Does::Action(pos) => {
                    if let Some((action_id, param_count)) =
                        resolve_comp_action(handler.component, pos)
                    {
                        mark_comp_action_callable(
                            (handler.component, action_id),
                            &mut callable_comp_actions,
                            &mut comp_action_worklist,
                        );
                        let sites = comp_direct_args
                            .entry((handler.component, action_id))
                            .or_default();
                        if let Some(arg_rows) = t.arguments_of(HandlerId(handler_u32)) {
                            for (arg_idx, arg_row) in arg_rows.iter().enumerate() {
                                if let Ok(arg_u16) = u16::try_from(arg_idx) {
                                    sites.arg_origins.entry(arg_u16).or_default().push(
                                        ActionArgOrigin::Handler {
                                            component: handler.component,
                                            values_ty: handler.values,
                                            body: arg_row.body,
                                        },
                                    );
                                }
                            }
                            if arg_rows.len() < param_count {
                                let start = u16::try_from(arg_rows.len()).unwrap_or(u16::MAX);
                                sites.mark_unconstrained_from(start);
                            }
                        } else if param_count > 0 {
                            sites.mark_unconstrained_from(0);
                        }
                    }
                }
                Does::Prop(prop_pos) => {
                    mark_prop_invocable(
                        (handler.component, prop_pos),
                        &mut invocable_props,
                        &mut prop_worklist,
                    );
                    prop_call_sites
                        .entry((handler.component, prop_pos))
                        .or_default()
                        .push(PropCallSite::Handler {
                            handler_idx: handler_u32,
                            component: handler.component,
                            values_ty: handler.values,
                        });
                }
            }
        }
        for (event_idx, event) in t.engine_events.iter().enumerate() {
            let Ok(event_u32) = u32::try_from(event_idx) else {
                continue;
            };
            if !live_components
                .get(event.component.index())
                .copied()
                .unwrap_or(false)
            {
                continue;
            }
            match event.does {
                Does::Action(pos) => {
                    if let Some((action_id, param_count)) =
                        resolve_comp_action(event.component, pos)
                    {
                        mark_comp_action_callable(
                            (event.component, action_id),
                            &mut callable_comp_actions,
                            &mut comp_action_worklist,
                        );
                        let sites = comp_direct_args
                            .entry((event.component, action_id))
                            .or_default();
                        if let Some(arg_rows) = t.event_arguments_of(EngineEventId(event_u32)) {
                            for (arg_idx, arg_row) in arg_rows.iter().enumerate() {
                                if let Ok(arg_u16) = u16::try_from(arg_idx) {
                                    sites.arg_origins.entry(arg_u16).or_default().push(
                                        ActionArgOrigin::EngineEvent {
                                            component: event.component,
                                            values_ty: event.values,
                                            body: arg_row.body,
                                        },
                                    );
                                }
                            }
                            if arg_rows.len() < param_count {
                                let start = u16::try_from(arg_rows.len()).unwrap_or(u16::MAX);
                                sites.mark_unconstrained_from(start);
                            }
                        } else if param_count > 0 {
                            sites.mark_unconstrained_from(0);
                        }
                    }
                }
                Does::Prop(prop_pos) => {
                    mark_prop_invocable(
                        (event.component, prop_pos),
                        &mut invocable_props,
                        &mut prop_worklist,
                    );
                    prop_call_sites
                        .entry((event.component, prop_pos))
                        .or_default()
                        .push(PropCallSite::EngineEvent {
                            event_idx: event_u32,
                            component: event.component,
                            values_ty: event.values,
                        });
                }
            }
        }

        // Cache per-body `CallProp` and `StoreOwn` summaries keyed by `(start, len)`
        // so plans where many component actions share one `Code` body scan each
        // distinct body at most once across both callability and writer passes.
        struct ActionBodySummary {
            call_props: Vec<u16>,
            store_owns: Vec<u16>,
            missing: bool,
        }
        fn summarize_body<'b>(
            t: &Tables,
            code: Code,
            cache: &'b mut BTreeMap<(u32, u32), ActionBodySummary>,
        ) -> &'b ActionBodySummary {
            cache.entry((code.start, code.len)).or_insert_with(|| {
                let Some(body) = t.body(code) else {
                    return ActionBodySummary {
                        call_props: Vec::new(),
                        store_owns: Vec::new(),
                        missing: true,
                    };
                };
                let mut call_props = BTreeSet::new();
                let mut store_owns = BTreeSet::new();
                for instr in body {
                    match *instr {
                        Instr::CallProp(prop_pos) => {
                            call_props.insert(prop_pos);
                        }
                        Instr::StoreOwn(pos) => {
                            store_owns.insert(pos);
                        }
                        _ => {}
                    }
                }
                ActionBodySummary {
                    call_props: call_props.into_iter().collect(),
                    store_owns: store_owns.into_iter().collect(),
                    missing: false,
                }
            })
        }
        let mut body_summaries: BTreeMap<(u32, u32), ActionBodySummary> = BTreeMap::new();

        // Propagate true callability backward from actual invocation sites
        // (handlers, engine events, reachable `Instr::CallProp`, dynamic
        // artboard targets, and `Does::Prop` forwarding chains) so unused
        // action-prop bindings never pollute slot or own-slot writer sets.
        while !comp_action_worklist.is_empty() || !prop_worklist.is_empty() {
            while let Some((comp_id, action_id)) = comp_action_worklist.pop_front() {
                let Some(action) = t.component_actions.get(action_id.index()) else {
                    continue;
                };
                let summary = summarize_body(t, action.body, &mut body_summaries);
                if !summary.missing {
                    for &prop_pos in &summary.call_props {
                        mark_prop_invocable(
                            (comp_id, prop_pos),
                            &mut invocable_props,
                            &mut prop_worklist,
                        );
                    }
                } else if let Some(props) = t.props_of(comp_id) {
                    for (pos, prop) in props.iter().enumerate() {
                        if matches!(prop.ty, PropType::Action(_))
                            && let Ok(pos_u16) = u16::try_from(pos)
                        {
                            mark_prop_invocable(
                                (comp_id, pos_u16),
                                &mut invocable_props,
                                &mut prop_worklist,
                            );
                        }
                    }
                }
            }
            while let Some(prop_key) = prop_worklist.pop_front() {
                if let Some(parents) = reverse_forwards.get(&prop_key) {
                    for &parent_key in parents {
                        mark_prop_invocable(parent_key, &mut invocable_props, &mut prop_worklist);
                    }
                }
                if let Some(roots) = prop_bound_roots.get(&prop_key) {
                    for &action_id in roots {
                        callable_root_actions.insert(action_id);
                    }
                }
                if let Some(comps) = prop_bound_comps.get(&prop_key) {
                    for &comp_act in comps {
                        mark_comp_action_callable(
                            comp_act,
                            &mut callable_comp_actions,
                            &mut comp_action_worklist,
                        );
                    }
                }
            }
        }

        // Retain only bindings targeting invocable props (discarding dead
        // bindings and their leading/handed arguments that can never run),
        // deduplicating shared leading ranges and grouping bindings by offset.
        let mut root_prop_bindings: BTreeMap<ActionId, BTreeMap<u16, RootPropBindingsByOffset>> =
            BTreeMap::new();
        for (action_id, bindings) in raw_root_prop_bindings {
            if !callable_root_actions.contains(&action_id) {
                continue;
            }
            let param_count = t.params(action_id).map_or(0, <[ _ ]>::len);
            let mut seen_ranges: BTreeSet<(u32, u32)> = BTreeSet::new();
            let mut by_offset: BTreeMap<u16, RootPropBindingsByOffset> = BTreeMap::new();
            let mut seen_targets: BTreeSet<(u16, ComponentId, u16)> = BTreeSet::new();
            for (binding, leading) in bindings {
                if !invocable_props.contains(&(binding.child_comp, binding.child_prop)) {
                    continue;
                }
                if t.leading(leading).is_some() {
                    if leading.len > 0 && seen_ranges.insert((leading.start, leading.len)) {
                        root_direct_leading_ranges
                            .entry(action_id)
                            .or_default()
                            .entry(leading.len)
                            .or_default()
                            .push(leading.start);
                    }
                } else if param_count > 0 {
                    root_unconstrained.insert(action_id);
                }
                let bucket = by_offset.entry(binding.offset).or_default();
                if seen_targets.insert((binding.offset, binding.child_comp, binding.child_prop)) {
                    bucket.targets.push((binding.child_comp, binding.child_prop));
                }
                bucket.mounts.push(binding);
            }
            if !by_offset.is_empty() {
                root_prop_bindings.insert(action_id, by_offset);
            }
        }
        let mut comp_prop_bindings: BTreeMap<
            (ComponentId, ComponentActionId),
            Vec<ActionPropBinding>,
        > = BTreeMap::new();
        for (key, bindings) in raw_comp_prop_bindings {
            if !callable_comp_actions.contains(&key) {
                continue;
            }
            let mut live: Vec<ActionPropBinding> = Vec::new();
            for RawCompPropBinding {
                binding,
                owner_comp,
                for_region,
                values,
            } in bindings
            {
                if !invocable_props.contains(&(binding.child_comp, binding.child_prop)) {
                    continue;
                }
                let sites = comp_direct_args.entry(key).or_default();
                let handed_slice = values
                    .end()
                    .and_then(|end| t.handed.get(values.start as usize..end as usize));
                if let Some(handed_rows) = handed_slice {
                    for (arg_idx, handed_row) in handed_rows.iter().enumerate() {
                        if let Ok(arg_u16) = u16::try_from(arg_idx) {
                            sites.arg_origins.entry(arg_u16).or_default().push(
                                ActionArgOrigin::ArmHanded {
                                    caller: owner_comp,
                                    for_region,
                                    body: handed_row.body,
                                },
                            );
                        }
                    }
                } else {
                    sites.mark_unconstrained_from(0);
                }
                live.push(binding);
            }
            if !live.is_empty() {
                comp_prop_bindings.insert(key, live);
            }
        }

        let mut slot_writers: Vec<Vec<ActionId>> = vec![Vec::new(); t.slots.len()];
        for write in &t.writes {
            if callable_root_actions.contains(&write.action)
                && let Some(list) = slot_writers.get_mut(write.slot.index())
            {
                list.push(write.action);
            }
        }

        // Iterating `callable_comp_actions` (`BTreeSet`) guarantees strictly
        // sorted, deterministic producer order and O(1) deduplication via
        // `last()` instead of linear scans.
        let mut own_writers: BTreeMap<(ComponentId, u16), Vec<ComponentActionId>> = BTreeMap::new();
        let mut call_prop_actions: BTreeMap<(ComponentId, u16), Vec<ComponentActionId>> =
            BTreeMap::new();
        for &(comp_id, action_id) in &callable_comp_actions {
            let Some(action) = t.component_actions.get(action_id.index()) else {
                continue;
            };
            let summary = summarize_body(t, action.body, &mut body_summaries);
            if summary.missing {
                if let Some(own_slots) = t.component_slots_of(comp_id) {
                    for pos in 0..own_slots.len() {
                        if let Ok(pos_u16) = u16::try_from(pos) {
                            let list = own_writers.entry((comp_id, pos_u16)).or_default();
                            if list.last() != Some(&action_id) {
                                list.push(action_id);
                            }
                        }
                    }
                }
                if let Some(props) = t.props_of(comp_id) {
                    for (pos, prop) in props.iter().enumerate() {
                        if matches!(prop.ty, PropType::Action(_))
                            && let Ok(pos_u16) = u16::try_from(pos)
                        {
                            let list = call_prop_actions.entry((comp_id, pos_u16)).or_default();
                            let was_empty = list.is_empty();
                            if list.last() != Some(&action_id) {
                                list.push(action_id);
                            }
                            if was_empty {
                                prop_call_sites
                                    .entry((comp_id, pos_u16))
                                    .or_default()
                                    .push(PropCallSite::CallProp { component: comp_id });
                            }
                        }
                    }
                }
                continue;
            }
            for &pos in &summary.store_owns {
                let list = own_writers.entry((comp_id, pos)).or_default();
                if list.last() != Some(&action_id) {
                    list.push(action_id);
                }
            }
            for &prop_pos in &summary.call_props {
                let list = call_prop_actions.entry((comp_id, prop_pos)).or_default();
                let was_empty = list.is_empty();
                if list.last() != Some(&action_id) {
                    list.push(action_id);
                }
                if was_empty {
                    prop_call_sites
                        .entry((comp_id, prop_pos))
                        .or_default()
                        .push(PropCallSite::CallProp { component: comp_id });
                }
            }
        }

        let mut live_prop_forwards: BTreeMap<(ComponentId, u16), Vec<ActionPropForward>> =
            BTreeMap::new();
        for (key, edges) in prop_forwards {
            if !invocable_props.contains(&key) {
                continue;
            }
            let live: Vec<ActionPropForward> = edges
                .into_iter()
                .filter(|edge| invocable_props.contains(&(edge.child_comp, edge.child_prop)))
                .collect();
            if !live.is_empty() {
                live_prop_forwards.insert(key, live);
            }
        }

        // Bounded k-target fan-in classification (O(|Plan| * MAX_SCOPED_ACTION_TARGETS)):
        // any `(comp, prop)` reached by more than `MAX_SCOPED_ACTION_TARGETS`
        // distinct callable actions uses a shared `Merged` scope so fan-in stays
        // strictly linear, while props with <= 16 targets keep full per-action
        // caller isolation.
        let mut prop_targets: BTreeMap<(ComponentId, u16), BTreeSet<ActionTarget>> =
            BTreeMap::new();
        let mut high_fan_in_props: BTreeSet<(ComponentId, u16)> = BTreeSet::new();
        let mut fan_queue: VecDeque<((ComponentId, u16), Option<ActionTarget>)> = VecDeque::new();
        let push_target = |key: (ComponentId, u16),
                           target: Option<ActionTarget>,
                           prop_targets: &mut BTreeMap<(ComponentId, u16), BTreeSet<ActionTarget>>,
                           high_fan_in: &mut BTreeSet<(ComponentId, u16)>,
                           fan_queue: &mut VecDeque<((ComponentId, u16), Option<ActionTarget>)>| {
            if high_fan_in.contains(&key) {
                return;
            }
            match target {
                None => {
                    high_fan_in.insert(key);
                    prop_targets.remove(&key);
                    fan_queue.push_back((key, None));
                }
                Some(t_id) => {
                    let set = prop_targets.entry(key).or_default();
                    if set.insert(t_id) {
                        if set.len() > MAX_SCOPED_ACTION_TARGETS {
                            high_fan_in.insert(key);
                            prop_targets.remove(&key);
                            fan_queue.push_back((key, None));
                        } else {
                            fan_queue.push_back((key, Some(t_id)));
                        }
                    }
                }
            }
        };
        for (&action_id, by_offset) in &root_prop_bindings {
            for bucket in by_offset.values() {
                for &(child_comp, child_prop) in &bucket.targets {
                    push_target(
                        (child_comp, child_prop),
                        Some(ActionTarget::Root(action_id)),
                        &mut prop_targets,
                        &mut high_fan_in_props,
                        &mut fan_queue,
                    );
                }
            }
        }
        for (&(owner_comp, action_id), bindings) in &comp_prop_bindings {
            for b in bindings {
                push_target(
                    (b.child_comp, b.child_prop),
                    Some(ActionTarget::Comp(
                        owner_comp,
                        action_id,
                        CompActionContext::Normal,
                    )),
                    &mut prop_targets,
                    &mut high_fan_in_props,
                    &mut fan_queue,
                );
            }
        }
        // Propagate root-action, nested-component-action, and high-fan-in
        // caller contexts through `live_prop_forwards` and `comp_prop_bindings`
        // to a bounded fixed point so `scope_for(..., Comp(..., ctx))` stays
        // strictly bounded by `MAX_SCOPED_ACTION_TARGETS` at every nesting
        // depth in O(MAX_SCOPED_ACTION_TARGETS * |Plan|).
        let mut comp_bindings_by_owner: BTreeMap<
            ComponentId,
            Vec<(ComponentActionId, ComponentId, u16)>,
        > = BTreeMap::new();
        for (&(owner_comp, action_id), bindings) in &comp_prop_bindings {
            let entry = comp_bindings_by_owner.entry(owner_comp).or_default();
            for b in bindings {
                entry.push((action_id, b.child_comp, b.child_prop));
            }
        }
        let mut comp_contexts: BTreeMap<ComponentId, BTreeSet<CompActionContext>> = BTreeMap::new();
        let mut high_fan_in_comp_contexts: BTreeSet<ComponentId> = BTreeSet::new();
        let push_comp_context = |comp_id: ComponentId,
                                     ctx: Option<CompActionContext>,
                                     comp_contexts: &mut BTreeMap<
            ComponentId,
            BTreeSet<CompActionContext>,
        >,
                                     high_fan_in_comp_contexts: &mut BTreeSet<ComponentId>,
                                     prop_targets: &mut BTreeMap<
            (ComponentId, u16),
            BTreeSet<ActionTarget>,
        >,
                                     high_fan_in_props: &mut BTreeSet<(ComponentId, u16)>,
                                     fan_queue: &mut VecDeque<(
            (ComponentId, u16),
            Option<ActionTarget>,
        )>| {
            let Some(owner_bindings) = comp_bindings_by_owner.get(&comp_id) else {
                return;
            };
            match ctx {
                Some(ctx) if !high_fan_in_comp_contexts.contains(&comp_id) => {
                    let set = comp_contexts.entry(comp_id).or_default();
                    if set.insert(ctx) {
                        if set.len() > MAX_SCOPED_ACTION_TARGETS {
                            high_fan_in_comp_contexts.insert(comp_id);
                            for &(_, child_comp, child_prop) in owner_bindings {
                                push_target(
                                    (child_comp, child_prop),
                                    None,
                                    prop_targets,
                                    high_fan_in_props,
                                    fan_queue,
                                );
                            }
                        } else {
                            for &(action_id, child_comp, child_prop) in owner_bindings {
                                push_target(
                                    (child_comp, child_prop),
                                    Some(ActionTarget::Comp(comp_id, action_id, ctx)),
                                    prop_targets,
                                    high_fan_in_props,
                                    fan_queue,
                                );
                            }
                        }
                    }
                }
                _ => {
                    if high_fan_in_comp_contexts.insert(comp_id) {
                        for &(_, child_comp, child_prop) in owner_bindings {
                            push_target(
                                (child_comp, child_prop),
                                None,
                                prop_targets,
                                high_fan_in_props,
                                fan_queue,
                            );
                        }
                    }
                }
            }
        };

        while let Some((key, target)) = fan_queue.pop_front() {
            let (comp_id, prop_pos) = key;
            let derived_ctx = target.map(|t| target_to_comp_context(t, prop_pos));
            push_comp_context(
                comp_id,
                derived_ctx,
                &mut comp_contexts,
                &mut high_fan_in_comp_contexts,
                &mut prop_targets,
                &mut high_fan_in_props,
                &mut fan_queue,
            );
            if let Some(edges) = live_prop_forwards.get(&key) {
                for edge in edges {
                    push_target(
                        (edge.child_comp, edge.child_prop),
                        target,
                        &mut prop_targets,
                        &mut high_fan_in_props,
                        &mut fan_queue,
                    );
                }
            }
        }

        Self {
            slot_writers,
            own_writers,
            call_prop_actions,
            root_unconstrained,
            root_direct_leading_ranges,
            comp_direct_args,
            root_prop_bindings,
            comp_prop_bindings,
            prop_forwards: live_prop_forwards,
            prop_call_sites,
            high_fan_in_props,
        }
    }

    fn scope_for(
        &self,
        comp: ComponentId,
        prop_pos: u16,
        target: Option<ActionTarget>,
    ) -> ActionCallerScope {
        if self.high_fan_in_props.contains(&(comp, prop_pos)) {
            ActionCallerScope::Merged(prop_pos)
        } else {
            match target {
                Some(t) => ActionCallerScope::Target(t, prop_pos),
                None => ActionCallerScope::Merged(prop_pos),
            }
        }
    }
}

#[derive(Clone, Copy)]
enum StrMediaLookup {
    EmptyStr,
    Media(u32),
    Other,
}

struct MediaAnalyzer<'a> {
    t: &'a Tables,
    media_id_by_name: &'a HashMap<&'a str, u32>,
    pictures_by_media_id: &'a [Vec<u32>],
    track_default_image: bool,
    max_media_name_len: usize,
    /// `true` when at least one declared asset has a name matching a formatted
    /// number (`Value::Number::text()`), enabling number-to-text tracking for
    /// `ValueKind::Text` asset sinks without penalizing normal plans.
    has_numeric_media_name: bool,
    str_media_cache: HashMap<crate::ids::StrId, StrMediaLookup>,
    prop_fills: &'a BTreeMap<(ComponentId, u16), PropFillState>,
    ancestor_prop_fills: &'a BTreeMap<(ComponentId, u16), PropFillState>,
    carry_domains: BTreeMap<CarryDomain, CarryState>,
    action_carry_domain: BTreeMap<(ComponentId, ActionCallerScope), CarryDomain>,
    action_carry_domain_owners: Vec<(ComponentId, ActionCallerScope)>,
    /// Component-indexed scopes assigned to `CarryDomain::ActionMerged` so
    /// carry-domain notifications never scan every discovered action caller.
    merged_action_caller_scopes_by_comp: BTreeMap<ComponentId, Vec<ActionCallerScope>>,
    /// Domain-indexed `EvalUnit::CompActionParam(..., PropMode::Carry(domain))`
    /// unit IDs so carry admission updates never scan all evaluation units.
    carry_param_units_by_domain: BTreeMap<CarryDomain, Vec<usize>>,
    se_index: &'a SharedElementIndex,
    rev_mounts: &'a ReverseMountIndex,
    query_matches_route: bool,
    query_routes: BTreeSet<RouteId>,
    query_stack_routes: BTreeSet<StackRouteId>,
    query_visited: &'a [bool],
    query_ancestors: &'a [bool],
    /// For component-name queries (`!query_matches_route`), live
    /// `(local_view_idx, node_id)` instances inside a queried root component
    /// (the queried root and its physical descendants) used for `PropMode::Normal`.
    query_descendant_live_nodes: BTreeSet<(usize, usize)>,
    /// For component-name queries (`!query_matches_route`), live
    /// `(local_view_idx, node_id)` instances of enclosing ancestors / potential
    /// suppliers outside the queried root used exclusively for `PropMode::Ancestor`.
    query_ancestor_live_nodes: BTreeSet<(usize, usize)>,
    accepts_children: &'a [bool],
    live_components: &'a [bool],
    dynamic_artboard_targets: &'a BTreeSet<ComponentId>,
    live_slots: &'a [Value],
    live_own_slots: BTreeMap<ComponentId, Vec<&'a [Value]>>,
    live_ancestor_own_slots: BTreeMap<ComponentId, Vec<&'a [Value]>>,
    unscoped_live_own: BTreeMap<ComponentId, Vec<&'a [Value]>>,
    /// Pre-indexed live transferable own slots for O(affected) incremental carry
    /// deltas rather than rescanning all live entries on every delta.
    live_trans_by_arm: BTreeMap<ArmId, Vec<(ComponentId, &'a [Value])>>,
    live_trans_by_slot_comp: LiveSlotByArmAndComp<'a>,
    /// Pre-indexed live view own slots by transferable context and by
    /// `(view_root, component)` for O(affected) incremental carry deltas.
    live_view_by_trans_arm: BTreeMap<ArmId, Vec<(ComponentId, &'a [Value])>>,
    live_view_by_trans_slot: LiveSlotByArmAndComp<'a>,
    live_view_by_root_comps: BTreeMap<ComponentId, Vec<ComponentId>>,
    live_view_by_comp_roots: BTreeMap<ComponentId, Vec<ComponentId>>,
    live_view_by_root_and_comp: BTreeMap<(ComponentId, ComponentId), Vec<&'a [Value]>>,
    live_transferable_own_slots: BTreeMap<(CarryDomain, ComponentId), Vec<&'a [Value]>>,
    live_carry_own_slots: BTreeMap<(CarryDomain, ComponentId), Vec<&'a [Value]>>,
    live_carry_ancestor_own_slots: BTreeMap<(CarryDomain, ComponentId), Vec<&'a [Value]>>,
    /// Live own-slot slice per `(local_view_idx, node_id)` for exact instance scoping.
    live_node_slots: BTreeMap<(usize, usize), (ComponentId, &'a [Value])>,
    /// Component ID per `(local_view_idx, node_id)` for every live view node.
    live_node_comp: BTreeMap<(usize, usize), ComponentId>,
    /// Mount arm per `(local_view_idx, node_id)` when mounted inside a region arm.
    live_node_mount_arm: BTreeMap<(usize, usize), ArmId>,
    /// Logical parent node ID per `(local_view_idx, node_id)`.
    live_parent_by_node: BTreeMap<(usize, usize), usize>,
    /// Physical parent node ID per `(local_view_idx, node_id)` for wrapper ancestry checks.
    live_physical_parent_by_node: BTreeMap<(usize, usize), usize>,
    /// Live views matching a route/stack-route query (including route-less views rooted at a queried component).
    query_live_views: BTreeSet<usize>,
    /// Live transferable mount context per `(local_view_idx, node_id)` when the
    /// instance is mounted inside a `shared-element` transferable arm.
    live_node_transferable: BTreeMap<(usize, usize), (ArmId, Option<ComponentId>)>,
    /// Live child node indices per `(local_view_idx, parent_node_id, mount_arm)`.
    live_children_by_arm: BTreeMap<(usize, usize, ArmId), Vec<usize>>,
    /// Live node indices per `(local_view_idx, component)`.
    live_nodes_by_view_and_comp: BTreeMap<(usize, ComponentId), Vec<usize>>,
    /// All live `(local_view_idx, node_id)` instances per component.
    live_nodes_by_comp: BTreeMap<ComponentId, Vec<(usize, usize)>>,
    live_view_roots: Vec<ComponentId>,
    live_views_by_route: BTreeMap<RouteId, Vec<usize>>,
    live_views_by_stack_route: BTreeMap<StackRouteId, Vec<usize>>,
    /// Activated live `(local_view_idx, node_id)` instances scoped to `(component, scope)`.
    activated_prop_live_instances: BTreeMap<(ComponentId, ActionCallerScope), BTreeSet<(usize, usize)>>,
    /// Activated forwarding edges `(parent_comp, parent_scope) -> (child_comp, child_scope, mount_arm)`
    /// so live instances activated later step along exact mount arms.
    activated_prop_forward_edges: ActivatedPropForwardEdges,
    /// Activated caller mounts per `(component, scope)` paired with the parent
    /// `ActionCallerScope` (if forwarded from an active parent scope) for exact
    /// enclosing transferable discovery.
    activated_mounts_by_scope: ActivatedMountsByScope,
    discovered_action_caller_own: BTreeMap<(ComponentId, ActionCallerScope), Vec<u16>>,
    discovered_binding_action_caller_own:
        BTreeMap<(ComponentId, ActionCallerScope), Vec<(usize, u16)>>,
    binding_prop_units_by_key: BTreeMap<(ComponentId, u16, PropMode), Vec<usize>>,
    discovered_normal_own: BTreeMap<ComponentId, Vec<u16>>,
    discovered_carry_own: BTreeMap<(CarryDomain, ComponentId), Vec<u16>>,
    discovered_carry_ancestor_own: BTreeMap<(CarryDomain, ComponentId), Vec<u16>>,
    activated_action_mounts: BTreeSet<ActivatedActionMountKey>,
    activated_root_binding_offsets: BTreeSet<(ActionId, u16)>,
    action_caller_fills: BTreeMap<(ComponentId, ActionCallerScope, u16), ActionCallerFillState>,
    dynamic_artboard_parents: Option<DynamicArtboardParentIndex>,
    artboard_ref_cache: HashMap<crate::ids::StrId, Option<ComponentId>>,
    face_artboards_cache: HashMap<u32, Vec<ComponentId>>,
    action_graph: Option<ActionCallGraph>,
    excluded_arms_pool: Vec<Rc<ExcludedArmsMap>>,
    filtered_prop_origins: HashMap<(usize, ComponentId, u16, PropMode), Vec<PropOrigin>>,
    bindings: Vec<MediaBinding>,
    binding_results: Vec<AbsVal>,
    active_excluded_arms_id: Option<usize>,
    values: BTreeMap<Node, AbsVal>,
    media_work: usize,
    work_steps: usize,
    discovered_nodes: BTreeSet<Node>,
    units: Vec<EvalUnit>,
    unit_ids: BTreeMap<EvalUnit, usize>,
    evaluated: Vec<bool>,
    fresh_queue: VecDeque<usize>,
    in_dirty: Vec<bool>,
    dirty_count: usize,
    dirty_heap: BinaryHeap<(usize, usize)>,
    unit_rank: Vec<usize>,
    ranks_stale: bool,
    node_producers: BTreeMap<Node, Vec<usize>>,
    producer_edges: BTreeSet<(Node, usize)>,
    node_consumers: BTreeMap<Node, Vec<usize>>,
    consumer_edges: BTreeSet<(Node, usize)>,
    /// Nodes whose currently registered consumers have already been marked dirty
    /// since the last consumer read, coalescing repeated writer updates into O(1).
    node_notified: BTreeSet<Node>,
    type_media_cache: HashMap<usize, bool>,
    type_abs_cache: HashMap<usize, Rc<AbsVal>>,
    type_visit_scratch: HashSet<usize>,
    type_flat_scratch: HashSet<usize>,
    const_abs_cache: Vec<Option<Rc<AbsVal>>>,
    empty_abs: Rc<AbsVal>,
    omit_image_abs: Rc<AbsVal>,
    flat_omit_image_abs: Rc<AbsVal>,
    clear_image_abs: Rc<AbsVal>,
    dynamic_abs: Rc<AbsVal>,
}

impl<'a> MediaAnalyzer<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        t: &'a Tables,
        media_id_by_name: &'a HashMap<&'a str, u32>,
        pictures_by_media_id: &'a [Vec<u32>],
        track_default_image: bool,
        roots: &[(ComponentId, ScreenTarget)],
        prop_fills: &'a BTreeMap<(ComponentId, u16), PropFillState>,
        ancestor_prop_fills: &'a BTreeMap<(ComponentId, u16), PropFillState>,
        display_carry: CarryState,
        se_index: &'a SharedElementIndex,
        rev_mounts: &'a ReverseMountIndex,
        query_visited: &'a [bool],
        query_ancestors: &'a [bool],
        accepts_children: &'a [bool],
        live_components: &'a [bool],
        dynamic_artboard_targets: &'a BTreeSet<ComponentId>,
        live_slots: &'a [Value],
        live_own_entries: &[(ComponentId, &'a [Value])],
        raw_live_transferable_own: &'a [(ArmId, Option<ComponentId>, ComponentId, &'a [Value])],
        live_view_own_entries: &'a [LiveComponentSlots<'a>],
        excluded_arms_pool: Vec<Rc<ExcludedArmsMap>>,
        bindings: Vec<MediaBinding>,
        initial_work_steps: usize,
        artboard_ref_cache: HashMap<crate::ids::StrId, Option<ComponentId>>,
        face_artboards_cache: HashMap<u32, Vec<ComponentId>>,
    ) -> Self {
        let mut query_routes = BTreeSet::new();
        let mut query_stack_routes = BTreeSet::new();
        let mut query_root_comps = BTreeSet::new();
        let mut query_matches_route = false;
        for &(comp_id, target) in roots {
            query_root_comps.insert(comp_id);
            match target {
                ScreenTarget::Route(id) => {
                    query_matches_route = true;
                    query_routes.insert(id);
                }
                ScreenTarget::StackRoute(id) => {
                    query_matches_route = true;
                    query_stack_routes.insert(id);
                }
                ScreenTarget::Component | ScreenTarget::DynamicArtboard => {}
            }
        }

        let mut live_own_slots: BTreeMap<ComponentId, Vec<&'a [Value]>> = BTreeMap::new();
        for &(comp_id, slots) in live_own_entries {
            if !slots.is_empty() {
                live_own_slots.entry(comp_id).or_default().push(slots);
            }
        }
        let mut live_trans_by_arm: BTreeMap<ArmId, Vec<(ComponentId, &'a [Value])>> =
            BTreeMap::new();
        let mut live_trans_by_slot_comp: LiveSlotByArmAndComp<'a> = BTreeMap::new();
        let mut live_transferable_own_slots: BTreeMap<(CarryDomain, ComponentId), Vec<&'a [Value]>> =
            BTreeMap::new();
        for &(arm_id, external_slot, comp_id, slots) in raw_live_transferable_own {
            if slots.is_empty() {
                continue;
            }
            let admitted = match external_slot {
                None => {
                    live_trans_by_arm
                        .entry(arm_id)
                        .or_default()
                        .push((comp_id, slots));
                    display_carry.compatible_transferable_arms.contains(&arm_id)
                }
                Some(slot_comp) => {
                    live_trans_by_slot_comp
                        .entry((arm_id, slot_comp))
                        .or_default()
                        .push((comp_id, slots));
                    display_carry
                        .compatible_transferable_slot_comps
                        .contains(&(arm_id, slot_comp))
                }
            };
            if admitted {
                live_transferable_own_slots
                    .entry((CarryDomain::Display, comp_id))
                    .or_default()
                    .push(slots);
            }
        }

        let mut unscoped_live_own: BTreeMap<ComponentId, Vec<&'a [Value]>> = BTreeMap::new();
        let mut live_view_by_trans_arm: BTreeMap<ArmId, Vec<(ComponentId, &'a [Value])>> =
            BTreeMap::new();
        let mut live_view_by_trans_slot: LiveSlotByArmAndComp<'a> = BTreeMap::new();
        let mut live_view_by_root_comps: BTreeMap<ComponentId, Vec<ComponentId>> = BTreeMap::new();
        let mut live_view_by_comp_roots: BTreeMap<ComponentId, Vec<ComponentId>> = BTreeMap::new();
        let mut live_view_by_root_and_comp: BTreeMap<(ComponentId, ComponentId), Vec<&'a [Value]>> =
            BTreeMap::new();
        let mut live_carry_own_slots: BTreeMap<(CarryDomain, ComponentId), Vec<&'a [Value]>> =
            BTreeMap::new();
        let mut live_carry_ancestor_own_slots: BTreeMap<
            (CarryDomain, ComponentId),
            Vec<&'a [Value]>,
        > = BTreeMap::new();
        let mut live_node_slots: BTreeMap<(usize, usize), (ComponentId, &'a [Value])> =
            BTreeMap::new();
        let mut live_node_comp: BTreeMap<(usize, usize), ComponentId> = BTreeMap::new();
        let mut live_node_mount_arm: BTreeMap<(usize, usize), ArmId> = BTreeMap::new();
        let mut query_live_views: BTreeSet<usize> = BTreeSet::new();
        let mut live_node_transferable: BTreeMap<(usize, usize), (ArmId, Option<ComponentId>)> =
            BTreeMap::new();
        let mut live_children_by_arm: BTreeMap<(usize, usize, ArmId), Vec<usize>> = BTreeMap::new();
        let mut live_physical_children_by_parent: BTreeMap<(usize, usize), Vec<usize>> =
            BTreeMap::new();
        let mut live_physical_parent_by_node: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        let mut live_parent_by_node: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        let mut live_nodes_by_view_and_comp: BTreeMap<(usize, ComponentId), Vec<usize>> =
            BTreeMap::new();
        let mut live_nodes_by_comp: BTreeMap<ComponentId, Vec<(usize, usize)>> = BTreeMap::new();
        let mut live_query_root_instances: Vec<(usize, usize)> = Vec::new();
        let mut live_query_ancestor_instances: Vec<(usize, usize)> = Vec::new();
        let mut live_view_roots: Vec<ComponentId> = Vec::new();
        let mut live_views_by_route: BTreeMap<RouteId, Vec<usize>> = BTreeMap::new();
        let mut live_views_by_stack_route: BTreeMap<StackRouteId, Vec<usize>> = BTreeMap::new();
        let mut view_idx_map: BTreeMap<usize, usize> = BTreeMap::new();

        for entry in live_view_own_entries {
            if !entry.slots.is_empty() {
                if entry.route.is_none() && entry.stack_route.is_none() {
                    unscoped_live_own
                        .entry(entry.component)
                        .or_default()
                        .push(entry.slots);
                }
                let pair_bucket = live_view_by_root_and_comp
                    .entry((entry.view_root, entry.component))
                    .or_default();
                if pair_bucket.is_empty() {
                    live_view_by_root_comps
                        .entry(entry.view_root)
                        .or_default()
                        .push(entry.component);
                    live_view_by_comp_roots
                        .entry(entry.component)
                        .or_default()
                        .push(entry.view_root);
                }
                pair_bucket.push(entry.slots);
                match entry.transferable_context {
                    Some((arm_id, None)) => {
                        live_view_by_trans_arm
                            .entry(arm_id)
                            .or_default()
                            .push((entry.component, entry.slots));
                        if display_carry.compatible_transferable_arms.contains(&arm_id) {
                            live_carry_own_slots
                                .entry((CarryDomain::Display, entry.component))
                                .or_default()
                                .push(entry.slots);
                        }
                    }
                    Some((arm_id, Some(slot_comp))) => {
                        live_view_by_trans_slot
                            .entry((arm_id, slot_comp))
                            .or_default()
                            .push((entry.component, entry.slots));
                        if display_carry
                            .compatible_transferable_slot_comps
                            .contains(&(arm_id, slot_comp))
                        {
                            live_carry_own_slots
                                .entry((CarryDomain::Display, entry.component))
                                .or_default()
                                .push(entry.slots);
                        }
                    }
                    None => {}
                }
                // Admit compatible carry-source ancestors strictly into
                // `PropMode::CarryAncestor` so ancestor own slots never leak
                // into the carried component's key-filtered `PropMode::Carry`.
                let is_carry_ancestor = display_carry
                    .carry_source_ancestors
                    .contains(&entry.view_root)
                    && display_carry
                        .carry_source_ancestors
                        .contains(&entry.component);
                if is_carry_ancestor {
                    live_carry_ancestor_own_slots
                        .entry((CarryDomain::Display, entry.component))
                        .or_default()
                        .push(entry.slots);
                }
            }
            let local_idx = if let Some(&idx) = view_idx_map.get(&entry.view_index) {
                idx
            } else {
                let idx = live_view_roots.len();
                view_idx_map.insert(entry.view_index, idx);
                live_view_roots.push(entry.view_root);
                if let Some(route_id) = entry.route {
                    live_views_by_route.entry(route_id).or_default().push(idx);
                    if query_routes.contains(&route_id) {
                        query_live_views.insert(idx);
                    }
                }
                if let Some(stack_route_id) = entry.stack_route {
                    live_views_by_stack_route
                        .entry(stack_route_id)
                        .or_default()
                        .push(idx);
                    if query_stack_routes.contains(&stack_route_id) {
                        query_live_views.insert(idx);
                    }
                }
                if entry.route.is_none()
                    && entry.stack_route.is_none()
                    && query_root_comps.contains(&entry.view_root)
                {
                    query_live_views.insert(idx);
                }
                idx
            };
            live_node_comp.insert((local_idx, entry.node_id), entry.component);
            if let Some(arm_id) = entry.mount_arm {
                live_node_mount_arm.insert((local_idx, entry.node_id), arm_id);
            }
            live_nodes_by_view_and_comp
                .entry((local_idx, entry.component))
                .or_default()
                .push(entry.node_id);
            live_nodes_by_comp
                .entry(entry.component)
                .or_default()
                .push((local_idx, entry.node_id));
            if !query_matches_route {
                if query_root_comps.contains(&entry.component) {
                    live_query_root_instances.push((local_idx, entry.node_id));
                } else if query_ancestors
                    .get(entry.component.index())
                    .copied()
                    .unwrap_or(false)
                {
                    live_query_ancestor_instances.push((local_idx, entry.node_id));
                }
            }
            if let Some(parent_node_id) = entry.parent_node_id {
                live_parent_by_node.insert((local_idx, entry.node_id), parent_node_id);
                if let Some(arm_id) = entry.mount_arm {
                    live_children_by_arm
                        .entry((local_idx, parent_node_id, arm_id))
                        .or_default()
                        .push(entry.node_id);
                }
            }
            if let Some(physical_parent_id) = entry.physical_parent_node_id.or(entry.parent_node_id)
            {
                live_physical_children_by_parent
                    .entry((local_idx, physical_parent_id))
                    .or_default()
                    .push(entry.node_id);
                live_physical_parent_by_node
                    .insert((local_idx, entry.node_id), physical_parent_id);
            }
            if !entry.slots.is_empty() {
                live_node_slots.insert((local_idx, entry.node_id), (entry.component, entry.slots));
            }
            if let Some(trans_ctx) = entry.transferable_context {
                live_node_transferable.insert((local_idx, entry.node_id), trans_ctx);
            }
        }

        let mut query_descendant_live_nodes: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut query_ancestor_live_nodes: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut live_ancestor_own_slots: BTreeMap<ComponentId, Vec<&'a [Value]>> = BTreeMap::new();
        if !query_matches_route {
            let mut down_queue: VecDeque<(usize, usize)> = VecDeque::new();
            let mut up_queue: VecDeque<(usize, usize)> = VecDeque::new();
            for inst in live_query_root_instances {
                if query_descendant_live_nodes.insert(inst) {
                    down_queue.push_back(inst);
                }
                if let Some(&parent_id) = live_physical_parent_by_node.get(&inst) {
                    let parent = (inst.0, parent_id);
                    if query_ancestor_live_nodes.insert(parent) {
                        up_queue.push_back(parent);
                    }
                }
                if let Some(&parent_id) = live_parent_by_node.get(&inst) {
                    let parent = (inst.0, parent_id);
                    if query_ancestor_live_nodes.insert(parent) {
                        up_queue.push_back(parent);
                    }
                }
            }
            // Include live instances of strict potential ancestors (components
            // that can mount or enclose the queried component even when it is
            // currently unmounted) in the separate ancestor set so supplier
            // expressions can read them via `PropMode::Ancestor` without
            // merging supplier-only state into rendered descendants.
            for inst in live_query_ancestor_instances {
                if query_ancestor_live_nodes.insert(inst) {
                    up_queue.push_back(inst);
                }
            }
            while let Some((view_idx, node_id)) = down_queue.pop_front() {
                if let Some(children) = live_physical_children_by_parent.get(&(view_idx, node_id)) {
                    for &child_id in children {
                        let child = (view_idx, child_id);
                        if query_descendant_live_nodes.insert(child) {
                            down_queue.push_back(child);
                        }
                    }
                }
            }
            while let Some((view_idx, node_id)) = up_queue.pop_front() {
                if let Some(&parent_id) = live_physical_parent_by_node.get(&(view_idx, node_id)) {
                    let parent = (view_idx, parent_id);
                    if query_ancestor_live_nodes.insert(parent) {
                        up_queue.push_back(parent);
                    }
                }
                if let Some(&parent_id) = live_parent_by_node.get(&(view_idx, node_id)) {
                    let parent = (view_idx, parent_id);
                    if query_ancestor_live_nodes.insert(parent) {
                        up_queue.push_back(parent);
                    }
                }
            }
            for &anc_inst in &query_ancestor_live_nodes {
                if let Some(&(comp_id, slots)) = live_node_slots.get(&anc_inst)
                    && !slots.is_empty()
                {
                    live_ancestor_own_slots
                        .entry(comp_id)
                        .or_default()
                        .push(slots);
                }
            }
        }

        let mut carry_domains = BTreeMap::new();
        carry_domains.insert(CarryDomain::Display, display_carry);

        let max_media_name_len = media_id_by_name
            .keys()
            .map(|name| name.len())
            .max()
            .unwrap_or(0);
        let has_numeric_media_name = media_id_by_name
            .keys()
            .any(|name| !name.is_empty() && name.parse::<f64>().is_ok_and(f64::is_finite));
        let binding_results = vec![AbsVal::empty(); bindings.len()];
        let const_abs_cache = vec![None; t.data.len()];
        let empty_abs = Rc::new(AbsVal::empty());
        let omit_image_abs = if track_default_image {
            Rc::new(AbsVal::omit_image())
        } else {
            Rc::clone(&empty_abs)
        };
        let flat_omit_image_abs = if track_default_image {
            Rc::new(AbsVal {
                may_omit_image: true,
                flattened: true,
                ..AbsVal::default()
            })
        } else {
            Rc::clone(&empty_abs)
        };
        let clear_image_abs = if track_default_image {
            Rc::new(AbsVal::clear_image())
        } else {
            Rc::clone(&empty_abs)
        };
        Self {
            t,
            media_id_by_name,
            pictures_by_media_id,
            track_default_image,
            max_media_name_len,
            has_numeric_media_name,
            str_media_cache: HashMap::new(),
            prop_fills,
            ancestor_prop_fills,
            carry_domains,
            action_carry_domain: BTreeMap::new(),
            action_carry_domain_owners: Vec::new(),
            merged_action_caller_scopes_by_comp: BTreeMap::new(),
            carry_param_units_by_domain: BTreeMap::new(),
            se_index,
            rev_mounts,
            query_matches_route,
            query_routes,
            query_stack_routes,
            query_visited,
            query_ancestors,
            query_descendant_live_nodes,
            query_ancestor_live_nodes,
            accepts_children,
            live_components,
            dynamic_artboard_targets,
            live_slots,
            live_own_slots,
            live_ancestor_own_slots,
            unscoped_live_own,
            live_trans_by_arm,
            live_trans_by_slot_comp,
            live_view_by_trans_arm,
            live_view_by_trans_slot,
            live_view_by_root_comps,
            live_view_by_comp_roots,
            live_view_by_root_and_comp,
            live_transferable_own_slots,
            live_carry_own_slots,
            live_carry_ancestor_own_slots,
            live_node_slots,
            live_node_comp,
            live_node_mount_arm,
            live_parent_by_node,
            live_physical_parent_by_node,
            query_live_views,
            live_node_transferable,
            live_children_by_arm,
            live_nodes_by_view_and_comp,
            live_nodes_by_comp,
            live_view_roots,
            live_views_by_route,
            live_views_by_stack_route,
            activated_prop_live_instances: BTreeMap::new(),
            activated_prop_forward_edges: BTreeMap::new(),
            activated_mounts_by_scope: BTreeMap::new(),
            discovered_action_caller_own: BTreeMap::new(),
            discovered_binding_action_caller_own: BTreeMap::new(),
            binding_prop_units_by_key: BTreeMap::new(),
            discovered_normal_own: BTreeMap::new(),
            discovered_carry_own: BTreeMap::new(),
            discovered_carry_ancestor_own: BTreeMap::new(),
            activated_action_mounts: BTreeSet::new(),
            activated_root_binding_offsets: BTreeSet::new(),
            action_caller_fills: BTreeMap::new(),
            dynamic_artboard_parents: None,
            artboard_ref_cache,
            face_artboards_cache,
            action_graph: None,
            excluded_arms_pool,
            filtered_prop_origins: HashMap::new(),
            bindings,
            binding_results,
            active_excluded_arms_id: None,
            values: BTreeMap::new(),
            media_work: 0,
            work_steps: initial_work_steps,
            discovered_nodes: BTreeSet::new(),
            units: Vec::new(),
            unit_ids: BTreeMap::new(),
            evaluated: Vec::new(),
            fresh_queue: VecDeque::new(),
            in_dirty: Vec::new(),
            dirty_count: 0,
            dirty_heap: BinaryHeap::new(),
            unit_rank: Vec::new(),
            ranks_stale: false,
            node_producers: BTreeMap::new(),
            producer_edges: BTreeSet::new(),
            node_consumers: BTreeMap::new(),
            consumer_edges: BTreeSet::new(),
            node_notified: BTreeSet::new(),
            type_media_cache: HashMap::new(),
            type_abs_cache: HashMap::new(),
            type_visit_scratch: HashSet::new(),
            type_flat_scratch: HashSet::new(),
            const_abs_cache,
            empty_abs,
            omit_image_abs,
            flat_omit_image_abs,
            clear_image_abs,
            dynamic_abs: Rc::new(AbsVal::dynamic()),
        }
    }

    fn is_picture_media_id(&self, id: u32) -> bool {
        self.pictures_by_media_id
            .get(id as usize)
            .is_some_and(|ords| !ords.is_empty())
    }

    fn seed_non_media_node(&mut self, node: Node) {
        if self.track_default_image {
            let omit = (*self.flat_omit_image_abs).clone();
            self.seed_node(node, &omit);
        }
    }

    fn budget_exhausted(&self) -> bool {
        self.media_work > MAX_MEDIA_PROPAGATION_WORK || self.work_steps > MAX_ANALYZER_WORK_STEPS
    }

    fn charge_step(&mut self, steps: usize) -> bool {
        self.work_steps = self.work_steps.saturating_add(steps);
        !self.budget_exhausted()
    }

    fn remaining_media_budget(&self) -> usize {
        if self.budget_exhausted() {
            return 0;
        }
        MAX_MEDIA_PROPAGATION_WORK
            .saturating_sub(self.media_work)
            .min(MAX_ANALYZER_WORK_STEPS.saturating_sub(self.work_steps))
            .saturating_add(1)
    }

    fn charge_media_budget(&mut self, initial: usize, remaining: usize) -> bool {
        let spent = initial.saturating_sub(remaining);
        self.media_work = self.media_work.saturating_add(spent);
        self.work_steps = self.work_steps.saturating_add(spent);
        if remaining == 0 {
            self.media_work = self
                .media_work
                .max(MAX_MEDIA_PROPAGATION_WORK.saturating_add(1));
        }
        !self.budget_exhausted()
    }

    fn eval_abs_value(&mut self, val: &Value) -> AbsVal {
        if self.budget_exhausted() {
            return AbsVal::dynamic();
        }
        let remaining = MAX_ANALYZER_WORK_STEPS
            .saturating_sub(self.work_steps)
            .saturating_add(1);
        let limit = u32::try_from(remaining)
            .unwrap_or(u32::MAX)
            .min(MAX_VALUE_SIZE);
        let mut steps = 0u32;
        let abs = self.abs_from_value(val, 0, 0, &mut steps, limit);
        if !self.charge_step(steps as usize) {
            return AbsVal::dynamic();
        }
        self.media_work = self.media_work.saturating_add(abs.string_count());
        if self.budget_exhausted() {
            return AbsVal::dynamic();
        }
        abs
    }

    fn ensure_action_graph(&mut self) -> &mut ActionCallGraph {
        let t = self.t;
        let accepts = self.accepts_children;
        let live = self.live_components;
        let dyn_targets = self.dynamic_artboard_targets;
        self.action_graph
            .get_or_insert_with(|| ActionCallGraph::build(t, accepts, live, dyn_targets))
    }

    fn propagate_live_instance_to_prop(
        &mut self,
        comp: ComponentId,
        scope: ActionCallerScope,
        local_idx: usize,
        node_id: usize,
    ) {
        let mut queue: VecDeque<(ComponentId, ActionCallerScope, usize, usize)> = VecDeque::new();
        queue.push_back((comp, scope, local_idx, node_id));
        while let Some((cur_comp, cur_scope, cur_view, cur_node)) = queue.pop_front() {
            if !self
                .activated_prop_live_instances
                .entry((cur_comp, cur_scope))
                .or_default()
                .insert((cur_view, cur_node))
            {
                continue;
            }
            if !self.charge_step(1) {
                return;
            }
            if let Some(positions) = self
                .discovered_action_caller_own
                .get(&(cur_comp, cur_scope))
                .cloned()
                && let Some(&(entry_comp, slots)) = self.live_node_slots.get(&(cur_view, cur_node))
                && entry_comp == cur_comp
            {
                for pos in &positions {
                    if let Some(val) = slots.get(usize::from(*pos)) {
                        let live_abs = self.eval_abs_value(val);
                        self.seed_node_and_notify(
                            Node::Own(cur_comp, *pos, PropMode::ActionCaller(cur_scope)),
                            &live_abs,
                        );
                    }
                }
            }
            if let Some(entries) = self
                .discovered_binding_action_caller_own
                .get(&(cur_comp, cur_scope))
                .cloned()
                && let Some(&(entry_comp, slots)) = self.live_node_slots.get(&(cur_view, cur_node))
                && entry_comp == cur_comp
            {
                for (excl_id, pos) in entries {
                    let excluded = self
                        .excluded_arms_pool
                        .get(excl_id)
                        .cloned()
                        .is_some_and(|excl| self.live_node_is_excluded(&excl, (cur_view, cur_node)));
                    if excluded {
                        continue;
                    }
                    if let Some(val) = slots.get(usize::from(pos)) {
                        let live_abs = self.eval_abs_value(val);
                        self.seed_node_and_notify(
                            Node::BindingOwn(
                                excl_id,
                                cur_comp,
                                pos,
                                PropMode::ActionCaller(cur_scope),
                            ),
                            &live_abs,
                        );
                    }
                }
            }
            if let Some(edges) = self
                .activated_prop_forward_edges
                .get(&(cur_comp, cur_scope))
                .cloned()
            {
                for (child_comp, child_scope, arm_id) in edges {
                    if let Some(child_nodes) = self
                        .live_children_by_arm
                        .get(&(cur_view, cur_node, arm_id))
                        .cloned()
                    {
                        for child_node in child_nodes {
                            queue.push_back((child_comp, child_scope, cur_view, child_node));
                        }
                    }
                }
            }
        }
    }

    fn activate_live_views_for_comp_action(
        &mut self,
        owner_comp: ComponentId,
        mode: PropMode,
        child_comp: ComponentId,
        child_scope: ActionCallerScope,
        mount: ActionMount,
    ) {
        let arm_id = match mount {
            ActionMount::Arm { arm_id, .. } | ActionMount::SlotArm { arm_id, .. } => arm_id,
            ActionMount::Route(_) | ActionMount::StackRoute(_) => return,
        };
        match mode {
            PropMode::Normal => {
                let mut parent_instances: Vec<(usize, usize)> = Vec::new();
                if self.query_matches_route {
                    for &route_id in &self.query_routes {
                        if let Some(views) = self.live_views_by_route.get(&route_id) {
                            for &view_idx in views {
                                if let Some(nodes) =
                                    self.live_nodes_by_view_and_comp.get(&(view_idx, owner_comp))
                                {
                                    for &node_id in nodes {
                                        parent_instances.push((view_idx, node_id));
                                    }
                                }
                            }
                        }
                    }
                    for &route_id in &self.query_stack_routes {
                        if let Some(views) = self.live_views_by_stack_route.get(&route_id) {
                            for &view_idx in views {
                                if let Some(nodes) =
                                    self.live_nodes_by_view_and_comp.get(&(view_idx, owner_comp))
                                {
                                    for &node_id in nodes {
                                        parent_instances.push((view_idx, node_id));
                                    }
                                }
                            }
                        }
                    }
                } else if let Some(nodes) = self.live_nodes_by_comp.get(&owner_comp) {
                    for &(view_idx, node_id) in nodes {
                        if self.query_descendant_live_nodes.contains(&(view_idx, node_id)) {
                            parent_instances.push((view_idx, node_id));
                        }
                    }
                }
                for (view_idx, parent_node) in parent_instances {
                    if let Some(child_nodes) = self
                        .live_children_by_arm
                        .get(&(view_idx, parent_node, arm_id))
                        .cloned()
                    {
                        for child_node in child_nodes {
                            self.propagate_live_instance_to_prop(
                                child_comp,
                                child_scope,
                                view_idx,
                                child_node,
                            );
                        }
                    }
                }
            }
            PropMode::Ancestor => {
                let parent_instances: Vec<(usize, usize)> = self
                    .live_nodes_by_comp
                    .get(&owner_comp)
                    .map(|nodes| {
                        nodes
                            .iter()
                            .copied()
                            .filter(|inst| self.query_ancestor_live_nodes.contains(inst))
                            .collect()
                    })
                    .unwrap_or_default();
                for (view_idx, parent_node) in parent_instances {
                    if let Some(child_nodes) = self
                        .live_children_by_arm
                        .get(&(view_idx, parent_node, arm_id))
                        .cloned()
                    {
                        for child_node in child_nodes {
                            self.propagate_live_instance_to_prop(
                                child_comp,
                                child_scope,
                                view_idx,
                                child_node,
                            );
                        }
                    }
                }
            }
            PropMode::Carry(domain) => {
                let parent_instances: Vec<(usize, usize)> = self
                    .live_nodes_by_comp
                    .get(&owner_comp)
                    .map(|nodes| {
                        nodes
                            .iter()
                            .copied()
                            .filter(|&(view_idx, node_id)| {
                                self.carry_domains.get(&domain).is_some_and(|c| {
                                    match self
                                        .live_node_transferable
                                        .get(&(view_idx, node_id))
                                        .copied()
                                    {
                                        Some((trans_arm, None)) => {
                                            c.compatible_transferable_arms.contains(&trans_arm)
                                        }
                                        Some((trans_arm, Some(slot_comp))) => c
                                            .compatible_transferable_slot_comps
                                            .contains(&(trans_arm, slot_comp)),
                                        None => false,
                                    }
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                for (view_idx, parent_node) in parent_instances {
                    if let Some(child_nodes) = self
                        .live_children_by_arm
                        .get(&(view_idx, parent_node, arm_id))
                        .cloned()
                    {
                        for child_node in child_nodes {
                            self.propagate_live_instance_to_prop(
                                child_comp,
                                child_scope,
                                view_idx,
                                child_node,
                            );
                        }
                    }
                }
            }
            PropMode::CarryAncestor(domain) => {
                let parent_instances: Vec<(usize, usize)> = self
                    .live_nodes_by_comp
                    .get(&owner_comp)
                    .map(|nodes| {
                        nodes
                            .iter()
                            .copied()
                            .filter(|&(view_idx, _)| {
                                self.carry_domains.get(&domain).is_some_and(|c| {
                                    self.live_view_roots
                                        .get(view_idx)
                                        .is_some_and(|root| {
                                            c.carry_source_ancestors.contains(root)
                                        })
                                        && c.carry_source_ancestors.contains(&owner_comp)
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                for (view_idx, parent_node) in parent_instances {
                    if let Some(child_nodes) = self
                        .live_children_by_arm
                        .get(&(view_idx, parent_node, arm_id))
                        .cloned()
                    {
                        for child_node in child_nodes {
                            self.propagate_live_instance_to_prop(
                                child_comp,
                                child_scope,
                                view_idx,
                                child_node,
                            );
                        }
                    }
                }
            }
            PropMode::ActionCaller(owner_scope) => {
                if self
                    .activated_prop_forward_edges
                    .entry((owner_comp, owner_scope))
                    .or_default()
                    .insert((child_comp, child_scope, arm_id))
                    && let Some(instances) = self
                        .activated_prop_live_instances
                        .get(&(owner_comp, owner_scope))
                        .cloned()
                {
                    for (view_idx, parent_node) in instances {
                        if let Some(child_nodes) = self
                            .live_children_by_arm
                            .get(&(view_idx, parent_node, arm_id))
                            .cloned()
                        {
                            for child_node in child_nodes {
                                self.propagate_live_instance_to_prop(
                                    child_comp,
                                    child_scope,
                                    view_idx,
                                    child_node,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    fn activate_action_mount(
        &mut self,
        child_comp: ComponentId,
        via_scope: ActionCallerScope,
        mount: ActionMount,
        origin_mode: PropMode,
        parent_scope: Option<ActionCallerScope>,
    ) {
        if !self.activated_action_mounts.insert((
            child_comp,
            via_scope,
            mount,
            origin_mode,
            parent_scope,
        )) {
            return;
        }
        if !self.charge_step(1) {
            return;
        }
        self.activated_mounts_by_scope
            .entry((child_comp, via_scope))
            .or_default()
            .push((mount, origin_mode, parent_scope));
        match mount {
            ActionMount::Route(route_id) => {
                if let Some(views) = self.live_views_by_route.get(&route_id).cloned() {
                    for idx in views {
                        self.propagate_live_instance_to_prop(child_comp, via_scope, idx, 0);
                    }
                }
            }
            ActionMount::StackRoute(stack_route_id) => {
                if let Some(views) = self.live_views_by_stack_route.get(&stack_route_id).cloned() {
                    for idx in views {
                        self.propagate_live_instance_to_prop(child_comp, via_scope, idx, 0);
                    }
                }
            }
            ActionMount::Arm { arm_id, caller, .. } | ActionMount::SlotArm { arm_id, caller, .. } => {
                if let Some(parent_scope) = parent_scope
                    && self
                        .activated_prop_forward_edges
                        .entry((caller, parent_scope))
                        .or_default()
                        .insert((child_comp, via_scope, arm_id))
                    && let Some(instances) = self
                        .activated_prop_live_instances
                        .get(&(caller, parent_scope))
                        .cloned()
                {
                    for (view_idx, parent_node) in instances {
                        if let Some(child_nodes) = self
                            .live_children_by_arm
                            .get(&(view_idx, parent_node, arm_id))
                            .cloned()
                        {
                            for child_node in child_nodes {
                                self.propagate_live_instance_to_prop(
                                    child_comp, via_scope, view_idx, child_node,
                                );
                            }
                        }
                    }
                }
            }
        }
        // Re-expand transferable carry for `(child_comp, via_scope)` and any
        // already-discovered downstream action callers reachable via forwarding
        // edges whenever a new enclosing mount is activated.
        if !self.se_index.by_arm.is_empty() {
            let mut down_queue: VecDeque<(ComponentId, ActionCallerScope)> = VecDeque::new();
            let mut down_seen: BTreeSet<(ComponentId, ActionCallerScope)> = BTreeSet::new();
            down_seen.insert((child_comp, via_scope));
            down_queue.push_back((child_comp, via_scope));
            let mut to_expand: Vec<(ComponentId, ActionCallerScope)> = Vec::new();
            while let Some(cur) = down_queue.pop_front() {
                if !self.charge_step(1) {
                    break;
                }
                if self.discovered_action_caller_own.contains_key(&cur)
                    || self.discovered_binding_action_caller_own.contains_key(&cur)
                {
                    to_expand.push(cur);
                }
                if let Some(edges) = self.activated_prop_forward_edges.get(&cur) {
                    for &(next_comp, next_scope, _) in edges {
                        if down_seen.insert((next_comp, next_scope)) {
                            down_queue.push_back((next_comp, next_scope));
                        }
                    }
                }
            }
            for (c, sc) in to_expand {
                self.expand_carry_for_action_caller(c, sc);
            }
        }
        let Some(prop_defs) = self.t.props_of(child_comp) else {
            return;
        };
        for (pos, prop_def) in prop_defs.iter().enumerate() {
            let PropType::Value(val_ty) = prop_def.ty else {
                continue;
            };
            if !self.type_may_contain_media(val_ty) {
                continue;
            }
            if !self.charge_step(1) {
                break;
            }
            let Ok(pos_u16) = u16::try_from(pos) else {
                continue;
            };
            let fill_opt: Option<(PropOrigin, PropMode)> = match mount {
                ActionMount::Route(route_id) => self
                    .t
                    .route_props_of(route_id)
                    .and_then(|rows| rows.get(pos))
                    .and_then(|row| match row.fill {
                        Fill::Value(code) => Some((
                            PropOrigin {
                                caller: None,
                                source_arm: None,
                                for_region: None,
                                code,
                                from_ancestor: false,
                            },
                            PropMode::ActionCaller(via_scope),
                        )),
                        Fill::Action { .. } => None,
                    }),
                ActionMount::StackRoute(route_id) => self
                    .t
                    .stack_props_of(route_id)
                    .and_then(|rows| rows.get(pos))
                    .and_then(|row| match row.fill {
                        Fill::Value(code) => Some((
                            PropOrigin {
                                caller: None,
                                source_arm: None,
                                for_region: None,
                                code,
                                from_ancestor: false,
                            },
                            PropMode::ActionCaller(via_scope),
                        )),
                        Fill::Action { .. } => None,
                    }),
                ActionMount::Arm {
                    arm_id,
                    caller,
                    for_region,
                } => self
                    .t
                    .arm_props_of(arm_id)
                    .and_then(|rows| rows.get(pos))
                    .and_then(|row| match row.fill {
                        ArmPropFill::Value(code) => Some((
                            PropOrigin {
                                caller: Some(caller),
                                source_arm: None,
                                for_region,
                                code,
                                from_ancestor: false,
                            },
                            origin_mode,
                        )),
                        ArmPropFill::Action { .. } => None,
                    }),
                ActionMount::SlotArm {
                    arm_id,
                    caller,
                    for_region,
                } => self
                    .t
                    .slot_props_of(arm_id)
                    .and_then(|rows| rows.get(pos))
                    .and_then(|row| match row.fill {
                        ArmPropFill::Value(code) => Some((
                            PropOrigin {
                                caller: Some(caller),
                                source_arm: None,
                                for_region,
                                code,
                                from_ancestor: false,
                            },
                            origin_mode,
                        )),
                        ArmPropFill::Action { .. } => None,
                    }),
            };
            let state = self
                .action_caller_fills
                .entry((child_comp, via_scope, pos_u16))
                .or_default();
            let changed = match fill_opt {
                Some((origin, fill_mode)) => state.push_origin(origin, fill_mode),
                None => {
                    let prev = state.unconstrained;
                    state.unconstrained = true;
                    !prev
                }
            };
            if changed {
                let key = (child_comp, pos_u16, PropMode::ActionCaller(via_scope));
                if let Some(&prop_uid) = self.unit_ids.get(&EvalUnit::Prop(key.0, key.1, key.2)) {
                    self.mark_dirty(prop_uid);
                }
                if let Some(uids) = self.binding_prop_units_by_key.get(&key).cloned() {
                    for b_uid in uids {
                        self.mark_dirty(b_uid);
                    }
                }
            }
        }
    }

    fn ensure_dynamic_artboard_parents(&mut self) -> &DynamicArtboardParentIndex {
        let t = self.t;
        let live_components = self.live_components;
        let artboard_ref_cache = &mut self.artboard_ref_cache;
        let face_artboards_cache = &mut self.face_artboards_cache;
        self.dynamic_artboard_parents.get_or_insert_with(|| {
            t.build_dynamic_artboard_parent_index(
                live_components,
                artboard_ref_cache,
                face_artboards_cache,
            )
        })
    }

    /// Locates the exact set of enclosing `shared-element` destination arms
    /// (and the visited ancestor/forwarding component mask) for an activated
    /// action caller `(comp_id, scope)`.
    ///
    /// - Follows exact activated prop-forwarding chains (`parent_scope == Some`)
    ///   without leaking into unrelated keyed mounts of an unkeyed caller.
    /// - Walks upward from non-forwarded boundary callers over live `rev_mounts`
    ///   and dynamic artboard parents.
    /// - Traverses BOTH sides (`child` AND `slot.component`) of `children`-forwarding
    ///   slot arms so wrappers like `Frame { SlotHero shared-element="hero" { children } }`
    ///   discover `SlotHero`'s enclosing shared-element arm.
    fn find_enclosing_shared_element_arms(
        &mut self,
        comp_id: ComponentId,
        scope: ActionCallerScope,
    ) -> (BTreeSet<ArmId>, Vec<bool>) {
        let mut enclosing_arms: BTreeSet<ArmId> = BTreeSet::new();
        let mut dest_visited = vec![false; self.t.components.len()];
        if self.se_index.by_arm.is_empty() || self.budget_exhausted() {
            return (enclosing_arms, dest_visited);
        }
        if !self.dynamic_artboard_targets.is_empty() {
            let _ = self.ensure_dynamic_artboard_parents();
        }
        let mark_dest = |visited: &mut [bool], c: ComponentId| {
            if let Some(flag) = visited.get_mut(c.index()) {
                *flag = true;
            }
        };
        mark_dest(&mut dest_visited, comp_id);

        let mut scope_queue: VecDeque<(ComponentId, ActionCallerScope)> = VecDeque::new();
        let mut scope_seen: BTreeSet<(ComponentId, ActionCallerScope)> = BTreeSet::new();
        scope_seen.insert((comp_id, scope));
        scope_queue.push_back((comp_id, scope));

        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        enum UpFilter {
            QueryDisplay,
            Carry(CarryDomain),
            GlobalLive,
        }
        let up_filter_for = |origin_mode: PropMode| match origin_mode {
            PropMode::Normal => UpFilter::QueryDisplay,
            PropMode::Carry(domain) => UpFilter::Carry(domain),
            PropMode::Ancestor | PropMode::CarryAncestor(_) | PropMode::ActionCaller(_) => {
                UpFilter::GlobalLive
            }
        };
        let mut up_queue: VecDeque<(ComponentId, UpFilter)> = VecDeque::new();
        let mut up_visited: BTreeSet<(ComponentId, UpFilter)> = BTreeSet::new();
        let mut up_visited_faces: BTreeSet<(u32, UpFilter)> = BTreeSet::new();
        let mut up_wildcards_visited: BTreeSet<UpFilter> = BTreeSet::new();
        let mut slot_host_queue: VecDeque<ComponentId> = VecDeque::new();
        let mut slot_hosts_seen: BTreeSet<ComponentId> = BTreeSet::new();

        while let Some(key) = scope_queue.pop_front() {
            if !self.charge_step(1) {
                return (BTreeSet::new(), dest_visited);
            }
            mark_dest(&mut dest_visited, key.0);
            let mounts = self
                .activated_mounts_by_scope
                .get(&key)
                .cloned()
                .unwrap_or_default();
            for (mount, origin_mode, parent_scope) in mounts {
                if !self.charge_step(1) {
                    return (BTreeSet::new(), dest_visited);
                }
                match mount {
                    ActionMount::Route(route_id) => {
                        if let Some(route) = self.t.routes.get(route_id.index()) {
                            mark_dest(&mut dest_visited, route.component);
                        }
                    }
                    ActionMount::StackRoute(route_id) => {
                        if let Some(route) = self.t.stack_routes.get(route_id.index()) {
                            mark_dest(&mut dest_visited, route.component);
                        }
                    }
                    ActionMount::Arm { arm_id, caller, .. } => {
                        mark_dest(&mut dest_visited, caller);
                        if self.se_index.by_arm.contains_key(&arm_id) {
                            enclosing_arms.insert(arm_id);
                        }
                        match parent_scope {
                            Some(ps) => {
                                if scope_seen.insert((caller, ps)) {
                                    scope_queue.push_back((caller, ps));
                                }
                            }
                            None => {
                                let filter = up_filter_for(origin_mode);
                                if up_visited.insert((caller, filter)) {
                                    up_queue.push_back((caller, filter));
                                }
                            }
                        }
                    }
                    ActionMount::SlotArm { arm_id, caller, .. } => {
                        mark_dest(&mut dest_visited, caller);
                        if self.se_index.by_arm.contains_key(&arm_id) {
                            enclosing_arms.insert(arm_id);
                        }
                        if let Some(arm) = self.t.arms.get(arm_id.index())
                            && let Shows::Component { component: host, .. } = arm.shows
                            && self
                                .accepts_children
                                .get(host.index())
                                .copied()
                                .unwrap_or(false)
                        {
                            mark_dest(&mut dest_visited, host);
                            if slot_hosts_seen.insert(host) {
                                slot_host_queue.push_back(host);
                            }
                        }
                        match parent_scope {
                            Some(ps) => {
                                if scope_seen.insert((caller, ps)) {
                                    scope_queue.push_back((caller, ps));
                                }
                            }
                            None => {
                                let filter = up_filter_for(origin_mode);
                                if up_visited.insert((caller, filter)) {
                                    up_queue.push_back((caller, filter));
                                }
                            }
                        }
                    }
                }
            }
        }

        // Walk upward from non-forwarded boundary callers restricted strictly to
        // mounts reachable in their active display/carry context so unkeyed or
        // differently keyed mounts on other routes never leak carry sources.
        let owner_allowed = |analyzer: &Self, filter: UpFilter, owner: ComponentId| -> bool {
            match filter {
                UpFilter::QueryDisplay => {
                    if analyzer.query_matches_route {
                        analyzer
                            .query_visited
                            .get(owner.index())
                            .copied()
                            .unwrap_or(false)
                    } else {
                        analyzer
                            .query_visited
                            .get(owner.index())
                            .copied()
                            .unwrap_or(false)
                            || analyzer
                                .query_ancestors
                                .get(owner.index())
                                .copied()
                                .unwrap_or(false)
                    }
                }
                UpFilter::Carry(domain) => analyzer.carry_domains.get(&domain).is_some_and(|c| {
                    c.carried_subtrees.contains(&owner) || c.carry_source_ancestors.contains(&owner)
                }),
                UpFilter::GlobalLive => analyzer
                    .live_components
                    .get(owner.index())
                    .copied()
                    .unwrap_or(false),
            }
        };
        let arm_allowed = |analyzer: &Self, filter: UpFilter, arm_id: ArmId, owner: ComponentId| -> bool {
            if !owner_allowed(analyzer, filter, owner) {
                return false;
            }
            match filter {
                UpFilter::Carry(domain) => {
                    if !analyzer.se_index.by_arm.contains_key(&arm_id) {
                        return true;
                    }
                    analyzer.carry_domains.get(&domain).is_some_and(|c| {
                        c.compatible_transferable_arms.contains(&arm_id)
                            || c.carried_subtrees.contains(&owner)
                    })
                }
                UpFilter::QueryDisplay | UpFilter::GlobalLive => true,
            }
        };
        while let Some((cur, filter)) = up_queue.pop_front() {
            if !self.charge_step(1) {
                return (BTreeSet::new(), dest_visited);
            }
            mark_dest(&mut dest_visited, cur);
            if let Some(shows) = self.rev_mounts.shows_arms_by_comp.get(cur.index()) {
                for &(arm_id, owner, _) in shows {
                    if !self.charge_step(1) {
                        return (BTreeSet::new(), dest_visited);
                    }
                    if !arm_allowed(self, filter, arm_id, owner) {
                        continue;
                    }
                    mark_dest(&mut dest_visited, owner);
                    if self.se_index.by_arm.contains_key(&arm_id) {
                        enclosing_arms.insert(arm_id);
                    }
                    if up_visited.insert((owner, filter)) {
                        up_queue.push_back((owner, filter));
                    }
                }
            }
            if let Some(slots) = self.rev_mounts.slot_arms_by_comp.get(cur.index()) {
                for &(arm_id, owner, _) in slots {
                    if !self.charge_step(1) {
                        return (BTreeSet::new(), dest_visited);
                    }
                    if !arm_allowed(self, filter, arm_id, owner) {
                        continue;
                    }
                    let Some(arm) = self.t.arms.get(arm_id.index()) else {
                        continue;
                    };
                    if let Shows::Component { component: host, .. } = arm.shows
                        && self
                            .accepts_children
                            .get(host.index())
                            .copied()
                            .unwrap_or(false)
                    {
                        mark_dest(&mut dest_visited, owner);
                        mark_dest(&mut dest_visited, host);
                        if self.se_index.by_arm.contains_key(&arm_id) {
                            enclosing_arms.insert(arm_id);
                        }
                        if slot_hosts_seen.insert(host) {
                            slot_host_queue.push_back(host);
                        }
                        if up_visited.insert((owner, filter)) {
                            up_queue.push_back((owner, filter));
                        }
                    }
                }
            }
            if let Some(artboard_parents) = self
                .dynamic_artboard_parents
                .as_ref()
                .and_then(|idx| idx.direct_parents.get(&cur))
                .cloned()
            {
                for parent in artboard_parents {
                    if !self.charge_step(1) {
                        return (BTreeSet::new(), dest_visited);
                    }
                    if owner_allowed(self, filter, parent) && up_visited.insert((parent, filter)) {
                        mark_dest(&mut dest_visited, parent);
                        up_queue.push_back((parent, filter));
                    }
                }
            }
            if let Some(faces) = self
                .dynamic_artboard_parents
                .as_ref()
                .and_then(|idx| idx.target_faces.get(&cur))
                .cloned()
            {
                for face_idx in faces {
                    if !up_visited_faces.insert((face_idx, filter)) {
                        continue;
                    }
                    if let Some(face_parents) = self
                        .dynamic_artboard_parents
                        .as_ref()
                        .and_then(|idx| idx.face_parents.get(&face_idx))
                        .cloned()
                    {
                        for parent in face_parents {
                            if !self.charge_step(1) {
                                return (BTreeSet::new(), dest_visited);
                            }
                            if owner_allowed(self, filter, parent)
                                && up_visited.insert((parent, filter))
                            {
                                mark_dest(&mut dest_visited, parent);
                                up_queue.push_back((parent, filter));
                            }
                        }
                    }
                }
            }
            if up_wildcards_visited.insert(filter)
                && let Some(wildcard_parents) = self
                    .dynamic_artboard_parents
                    .as_ref()
                    .filter(|idx| !idx.wildcard_parents.is_empty())
                    .map(|idx| idx.wildcard_parents.clone())
            {
                for parent in wildcard_parents {
                    if !self.charge_step(1) {
                        return (BTreeSet::new(), dest_visited);
                    }
                    if owner_allowed(self, filter, parent) && up_visited.insert((parent, filter)) {
                        mark_dest(&mut dest_visited, parent);
                        up_queue.push_back((parent, filter));
                    }
                }
            }
        }

        // Follow BOTH sides (`child` AND `slot.component`) of `children`-forwarding
        // arms so wrappers such as `Frame { SlotHero shared-element="hero" { children } }`
        // locate `SlotHero`'s enclosing shared-element arm.
        while let Some(host) = slot_host_queue.pop_front() {
            if !self.charge_step(1) {
                return (BTreeSet::new(), dest_visited);
            }
            mark_dest(&mut dest_visited, host);
            if let Some(regions) = self.t.regions_of(host) {
                for region in regions {
                    for arm_id in region.arms.iter() {
                        if !self.charge_step(1) {
                            return (BTreeSet::new(), dest_visited);
                        }
                        let Some(arm) = self.t.arms.get(arm_id.index()) else {
                            continue;
                        };
                        if let Shows::Component { component: child, .. } = arm.shows
                            && let Some(slot) = arm.slot
                            && self
                                .accepts_children
                                .get(child.index())
                                .copied()
                                .unwrap_or(false)
                            && self
                                .accepts_children
                                .get(slot.component.index())
                                .copied()
                                .unwrap_or(false)
                        {
                            mark_dest(&mut dest_visited, child);
                            mark_dest(&mut dest_visited, slot.component);
                            if self.se_index.by_arm.contains_key(&arm_id) {
                                enclosing_arms.insert(arm_id);
                            }
                            if slot_hosts_seen.insert(child) {
                                slot_host_queue.push_back(child);
                            }
                            if slot_hosts_seen.insert(slot.component) {
                                slot_host_queue.push_back(slot.component);
                            }
                        }
                    }
                }
            }
        }

        (enclosing_arms, dest_visited)
    }

    fn domain_for_action_caller(
        &mut self,
        comp_id: ComponentId,
        scope: ActionCallerScope,
    ) -> CarryDomain {
        if let Some(&existing) = self.action_carry_domain.get(&(comp_id, scope)) {
            return existing;
        }
        let domain = if self.action_carry_domain_owners.len() < MAX_ACTION_CARRY_DOMAINS
            && let Ok(slot) = u8::try_from(self.action_carry_domain_owners.len())
        {
            self.action_carry_domain_owners.push((comp_id, scope));
            CarryDomain::Action(slot)
        } else {
            self.merged_action_caller_scopes_by_comp
                .entry(comp_id)
                .or_default()
                .push(scope);
            CarryDomain::ActionMerged
        };
        self.action_carry_domain.insert((comp_id, scope), domain);
        domain
    }

    /// Expands transferable carry state on demand into an isolated `CarryDomain`
    /// when an activated action caller reads an `own` slot enclosed by one or
    /// more `shared-element` destination arms.
    fn expand_carry_for_action_caller(
        &mut self,
        comp_id: ComponentId,
        scope: ActionCallerScope,
    ) {
        if self.se_index.by_arm.is_empty() || self.budget_exhausted() {
            return;
        }
        let (enclosing_arms, dest_visited) = self.find_enclosing_shared_element_arms(comp_id, scope);
        if enclosing_arms.is_empty() || self.budget_exhausted() {
            return;
        }
        let domain = self.domain_for_action_caller(comp_id, scope);
        let comp_count = self.t.components.len();
        let state = self
            .carry_domains
            .entry(domain)
            .or_insert_with(|| CarryState::new(comp_count));
        let delta = self.t.expand_transferable_carry(
            self.se_index,
            self.rev_mounts,
            self.accepts_children,
            self.live_components,
            self.dynamic_artboard_targets,
            Some(&enclosing_arms),
            &dest_visited,
            None,
            state,
            &mut self.work_steps,
            &mut self.artboard_ref_cache,
            &mut self.face_artboards_cache,
        );
        if !delta.is_empty() && !self.budget_exhausted() {
            self.apply_carry_delta(domain, delta);
        }
    }

    fn apply_carry_delta(&mut self, domain: CarryDomain, delta: CarryDelta) {
        // 1. Mark already-created carry and carry-ancestor Prop units dirty
        //    only within `domain`.
        for (comp, pos) in delta.changed_prop_fills {
            if !self.charge_step(1) {
                return;
            }
            let key = (comp, pos, PropMode::Carry(domain));
            if let Some(&prop_uid) = self.unit_ids.get(&EvalUnit::Prop(key.0, key.1, key.2)) {
                self.mark_dirty(prop_uid);
            }
            if let Some(uids) = self.binding_prop_units_by_key.get(&key).cloned() {
                for b_uid in uids {
                    self.mark_dirty(b_uid);
                }
            }
        }
        for (comp, pos) in delta.changed_ancestor_prop_fills {
            if !self.charge_step(1) {
                return;
            }
            let key = (comp, pos, PropMode::CarryAncestor(domain));
            if let Some(&prop_uid) = self.unit_ids.get(&EvalUnit::Prop(key.0, key.1, key.2)) {
                self.mark_dirty(prop_uid);
            }
            if let Some(uids) = self.binding_prop_units_by_key.get(&key).cloned() {
                for b_uid in uids {
                    self.mark_dirty(b_uid);
                }
            }
        }
        // 2. Refresh newly admitted live transferable own slots for `domain`
        //    using pre-indexed arm/slot tables in O(affected entries).
        let mut newly_seeded_trans: BTreeMap<ComponentId, Vec<&'a [Value]>> = BTreeMap::new();
        for &arm_id in &delta.new_compatible_arms {
            if let Some(entries) = self.live_trans_by_arm.get(&arm_id) {
                for &(comp_id, slots) in entries {
                    self.work_steps = self.work_steps.saturating_add(1);
                    if self.work_steps > MAX_ANALYZER_WORK_STEPS {
                        return;
                    }
                    self.live_transferable_own_slots
                        .entry((domain, comp_id))
                        .or_default()
                        .push(slots);
                    newly_seeded_trans.entry(comp_id).or_default().push(slots);
                }
            }
        }
        for &(arm_id, slot_comp) in &delta.new_compatible_slot_comps {
            if let Some(entries) = self.live_trans_by_slot_comp.get(&(arm_id, slot_comp)) {
                for &(comp_id, slots) in entries {
                    self.work_steps = self.work_steps.saturating_add(1);
                    if self.work_steps > MAX_ANALYZER_WORK_STEPS {
                        return;
                    }
                    self.live_transferable_own_slots
                        .entry((domain, comp_id))
                        .or_default()
                        .push(slots);
                    newly_seeded_trans.entry(comp_id).or_default().push(slots);
                }
            }
        }
        // 3a. Refresh newly admitted live carry own slots (`PropMode::Carry(domain)`)
        //     from pre-indexed transferable view entries.
        let mut newly_seeded_carry: BTreeMap<ComponentId, Vec<&'a [Value]>> = BTreeMap::new();
        for &arm_id in &delta.new_compatible_arms {
            if let Some(entries) = self.live_view_by_trans_arm.get(&arm_id) {
                for &(comp_id, slots) in entries {
                    self.work_steps = self.work_steps.saturating_add(1);
                    if self.work_steps > MAX_ANALYZER_WORK_STEPS {
                        return;
                    }
                    self.live_carry_own_slots
                        .entry((domain, comp_id))
                        .or_default()
                        .push(slots);
                    newly_seeded_carry.entry(comp_id).or_default().push(slots);
                }
            }
        }
        for &(arm_id, slot_comp) in &delta.new_compatible_slot_comps {
            if let Some(entries) = self.live_view_by_trans_slot.get(&(arm_id, slot_comp)) {
                for &(comp_id, slots) in entries {
                    self.work_steps = self.work_steps.saturating_add(1);
                    if self.work_steps > MAX_ANALYZER_WORK_STEPS {
                        return;
                    }
                    self.live_carry_own_slots
                        .entry((domain, comp_id))
                        .or_default()
                        .push(slots);
                    newly_seeded_carry.entry(comp_id).or_default().push(slots);
                }
            }
        }
        // 3b. Refresh newly admitted carry-source ancestor own slots
        //     (`PropMode::CarryAncestor(domain)`) via `(view_root, component)`
        //     indices without scanning unrelated live instances.
        let mut newly_seeded_carry_anc: BTreeMap<ComponentId, Vec<&'a [Value]>> = BTreeMap::new();
        if !delta.new_carry_ancestors.is_empty() {
            let mut admitted_pairs: Vec<(ComponentId, ComponentId)> = Vec::new();
            for &root in &delta.new_carry_ancestors {
                self.work_steps = self.work_steps.saturating_add(1);
                if self.work_steps > MAX_ANALYZER_WORK_STEPS {
                    return;
                }
                let Some(comps) = self.live_view_by_root_comps.get(&root) else {
                    continue;
                };
                for &comp in comps {
                    self.work_steps = self.work_steps.saturating_add(1);
                    if self.work_steps > MAX_ANALYZER_WORK_STEPS {
                        return;
                    }
                    if self
                        .carry_domains
                        .get(&domain)
                        .is_some_and(|c| c.carry_source_ancestors.contains(&comp))
                    {
                        admitted_pairs.push((root, comp));
                    }
                }
            }
            for &comp in &delta.new_carry_ancestors {
                self.work_steps = self.work_steps.saturating_add(1);
                if self.work_steps > MAX_ANALYZER_WORK_STEPS {
                    return;
                }
                let Some(roots) = self.live_view_by_comp_roots.get(&comp) else {
                    continue;
                };
                for &root in roots {
                    self.work_steps = self.work_steps.saturating_add(1);
                    if self.work_steps > MAX_ANALYZER_WORK_STEPS {
                        return;
                    }
                    if !delta.new_carry_ancestors.contains(&root)
                        && self
                            .carry_domains
                            .get(&domain)
                            .is_some_and(|c| c.carry_source_ancestors.contains(&root))
                    {
                        admitted_pairs.push((root, comp));
                    }
                }
            }
            for (root, comp) in admitted_pairs {
                if let Some(entries) = self.live_view_by_root_and_comp.get(&(root, comp)) {
                    for &slots in entries {
                        self.work_steps = self.work_steps.saturating_add(1);
                        if self.work_steps > MAX_ANALYZER_WORK_STEPS {
                            return;
                        }
                        self.live_carry_ancestor_own_slots
                            .entry((domain, comp))
                            .or_default()
                            .push(slots);
                        newly_seeded_carry_anc.entry(comp).or_default().push(slots);
                    }
                }
            }
        }
        // 4. Seed already-discovered `PropMode::Carry(domain)` and
        //    `PropMode::CarryAncestor(domain)` own nodes.
        for (comp_id, instances) in newly_seeded_carry {
            if let Some(positions) = self.discovered_carry_own.get(&(domain, comp_id)).cloned() {
                for pos in positions {
                    let mut live_abs = AbsVal::empty();
                    for &slots in &instances {
                        if !self.charge_step(1) {
                            return;
                        }
                        if let Some(val) = slots.get(usize::from(pos)) {
                            let val_abs = self.eval_abs_value(val);
                            live_abs.join_from(&val_abs);
                        }
                    }
                    self.seed_node_and_notify(
                        Node::Own(comp_id, pos, PropMode::Carry(domain)),
                        &live_abs,
                    );
                }
            }
        }
        for (comp_id, instances) in newly_seeded_carry_anc {
            if let Some(positions) = self
                .discovered_carry_ancestor_own
                .get(&(domain, comp_id))
                .cloned()
            {
                for pos in positions {
                    let mut live_abs = AbsVal::empty();
                    for &slots in &instances {
                        if !self.charge_step(1) {
                            return;
                        }
                        if let Some(val) = slots.get(usize::from(pos)) {
                            let val_abs = self.eval_abs_value(val);
                            live_abs.join_from(&val_abs);
                        }
                    }
                    self.seed_node_and_notify(
                        Node::Own(comp_id, pos, PropMode::CarryAncestor(domain)),
                        &live_abs,
                    );
                }
            }
        }
        // 5. Wire `CarryOwn` (Display only) or `CarryActionOwn` (Action domains only)
        //    and seed live transferable values strictly within `domain`.
        let new_carried_set: BTreeSet<ComponentId> =
            delta.new_carried_subtrees.into_iter().collect();
        let mut notify_comps: BTreeSet<ComponentId> = new_carried_set.clone();
        notify_comps.extend(newly_seeded_trans.keys().copied());
        for comp_id in notify_comps {
            let instances = if new_carried_set.contains(&comp_id) {
                self.live_transferable_own_slots
                    .get(&(domain, comp_id))
                    .cloned()
                    .unwrap_or_default()
            } else {
                newly_seeded_trans
                    .get(&comp_id)
                    .cloned()
                    .unwrap_or_default()
            };
            match domain {
                CarryDomain::Display => {
                    if let Some(positions) = self.discovered_normal_own.get(&comp_id).cloned() {
                        for pos in positions {
                            if !instances.is_empty() {
                                let mut live_abs = AbsVal::empty();
                                for &slots in &instances {
                                    if let Some(val) = slots.get(usize::from(pos)) {
                                        let val_abs = self.eval_abs_value(val);
                                        live_abs.join_from(&val_abs);
                                    }
                                }
                                self.seed_node_and_notify(
                                    Node::Own(comp_id, pos, PropMode::Normal),
                                    &live_abs,
                                );
                            }
                            if new_carried_set.contains(&comp_id) {
                                let carry_uid =
                                    self.discover_unit(EvalUnit::CarryOwn(comp_id, pos));
                                self.record_producer(
                                    Node::Own(comp_id, pos, PropMode::Normal),
                                    carry_uid,
                                );
                            }
                        }
                    }
                }
                CarryDomain::Action(slot) => {
                    if let Some(&(target_comp, target_scope)) =
                        self.action_carry_domain_owners.get(usize::from(slot))
                        && target_comp == comp_id
                    {
                        if let Some(positions) = self
                            .discovered_action_caller_own
                            .get(&(target_comp, target_scope))
                            .cloned()
                        {
                            for pos in positions {
                                if !instances.is_empty() {
                                    let mut live_abs = AbsVal::empty();
                                    for &slots in &instances {
                                        if let Some(val) = slots.get(usize::from(pos)) {
                                            let val_abs = self.eval_abs_value(val);
                                            live_abs.join_from(&val_abs);
                                        }
                                    }
                                    self.seed_node_and_notify(
                                        Node::Own(
                                            comp_id,
                                            pos,
                                            PropMode::ActionCaller(target_scope),
                                        ),
                                        &live_abs,
                                    );
                                }
                                if new_carried_set.contains(&comp_id) {
                                    let carry_uid = self.discover_unit(EvalUnit::CarryActionOwn(
                                        comp_id,
                                        pos,
                                        target_scope,
                                        domain,
                                    ));
                                    self.record_producer(
                                        Node::Own(
                                            comp_id,
                                            pos,
                                            PropMode::ActionCaller(target_scope),
                                        ),
                                        carry_uid,
                                    );
                                }
                            }
                        }
                        if let Some(entries) = self
                            .discovered_binding_action_caller_own
                            .get(&(target_comp, target_scope))
                            .cloned()
                        {
                            for (excl_id, pos) in entries {
                                let target_node = Node::BindingOwn(
                                    excl_id,
                                    comp_id,
                                    pos,
                                    PropMode::ActionCaller(target_scope),
                                );
                                if !instances.is_empty() {
                                    let mut live_abs = AbsVal::empty();
                                    for &slots in &instances {
                                        if let Some(val) = slots.get(usize::from(pos)) {
                                            let val_abs = self.eval_abs_value(val);
                                            live_abs.join_from(&val_abs);
                                        }
                                    }
                                    self.seed_node_and_notify(target_node, &live_abs);
                                }
                                if new_carried_set.contains(&comp_id) {
                                    let carry_uid = self.discover_unit(
                                        EvalUnit::CarryBindingActionOwn(
                                            excl_id,
                                            comp_id,
                                            pos,
                                            target_scope,
                                            domain,
                                        ),
                                    );
                                    self.record_producer(target_node, carry_uid);
                                }
                            }
                        }
                    }
                }
                CarryDomain::ActionMerged => {
                    let scopes = self
                        .merged_action_caller_scopes_by_comp
                        .get(&comp_id)
                        .cloned()
                        .unwrap_or_default();
                    for sc in scopes {
                        if !self.charge_step(1) {
                            return;
                        }
                        if let Some(positions) = self
                            .discovered_action_caller_own
                            .get(&(comp_id, sc))
                            .cloned()
                        {
                            for pos in positions {
                                if !self.charge_step(1) {
                                    return;
                                }
                                if !instances.is_empty() {
                                    let mut live_abs = AbsVal::empty();
                                    for &slots in &instances {
                                        if let Some(val) = slots.get(usize::from(pos)) {
                                            let val_abs = self.eval_abs_value(val);
                                            live_abs.join_from(&val_abs);
                                        }
                                    }
                                    self.seed_node_and_notify(
                                        Node::Own(comp_id, pos, PropMode::ActionCaller(sc)),
                                        &live_abs,
                                    );
                                }
                                if new_carried_set.contains(&comp_id) {
                                    let carry_uid = self.discover_unit(EvalUnit::CarryActionOwn(
                                        comp_id, pos, sc, domain,
                                    ));
                                    self.record_producer(
                                        Node::Own(comp_id, pos, PropMode::ActionCaller(sc)),
                                        carry_uid,
                                    );
                                }
                            }
                        }
                        if let Some(entries) = self
                            .discovered_binding_action_caller_own
                            .get(&(comp_id, sc))
                            .cloned()
                        {
                            for (excl_id, pos) in entries {
                                if !self.charge_step(1) {
                                    return;
                                }
                                let target_node = Node::BindingOwn(
                                    excl_id,
                                    comp_id,
                                    pos,
                                    PropMode::ActionCaller(sc),
                                );
                                if !instances.is_empty() {
                                    let mut live_abs = AbsVal::empty();
                                    for &slots in &instances {
                                        if let Some(val) = slots.get(usize::from(pos)) {
                                            let val_abs = self.eval_abs_value(val);
                                            live_abs.join_from(&val_abs);
                                        }
                                    }
                                    self.seed_node_and_notify(target_node, &live_abs);
                                }
                                if new_carried_set.contains(&comp_id) {
                                    let carry_uid = self.discover_unit(
                                        EvalUnit::CarryBindingActionOwn(
                                            excl_id, comp_id, pos, sc, domain,
                                        ),
                                    );
                                    self.record_producer(target_node, carry_uid);
                                }
                            }
                        }
                    }
                }
            }
        }
        // 6. If carry admission grew in `domain`, re-run any already-evaluated
        //    `CompActionParam` units in `PropMode::Carry(domain)`.
        if !delta.new_carry_ancestors.is_empty()
            || !delta.new_compatible_arms.is_empty()
            || !delta.new_compatible_slot_comps.is_empty()
        {
            let carry_param_uids = self
                .carry_param_units_by_domain
                .get(&domain)
                .cloned()
                .unwrap_or_default();
            for uid in carry_param_uids {
                if !self.charge_step(1) {
                    return;
                }
                self.mark_dirty(uid);
            }
        }
    }

    fn seed_node_and_notify(&mut self, node: Node, val: &AbsVal) {
        if val.is_empty() || self.budget_exhausted() {
            return;
        }
        self.media_work = self.media_work.saturating_add(val.string_count());
        if self.budget_exhausted() {
            return;
        }
        let changed = self
            .values
            .entry(node)
            .or_insert_with(AbsVal::empty)
            .join_from(val);
        if changed
            && self.node_notified.insert(node)
            && let Some(deps) = self.node_consumers.get(&node).cloned()
        {
            if !self.charge_step(deps.len()) {
                return;
            }
            for dep in deps {
                self.mark_dirty(dep);
            }
        }
    }

    fn run(&mut self) {
        for idx in 0..self.bindings.len() {
            self.discover_unit(EvalUnit::Binding(idx));
        }

        let max_evals = self
            .t
            .code
            .len()
            .saturating_add(self.t.slots.len())
            .saturating_add(self.t.derives.len())
            .saturating_add(self.t.components.len())
            .saturating_add(1024)
            .saturating_mul(16)
            .max(65_536);
        let mut evals: usize = 0;

        while !self.fresh_queue.is_empty() || self.dirty_count > 0 {
            let uid = if let Some(uid) = self.fresh_queue.pop_front() {
                uid
            } else {
                if self.ranks_stale {
                    self.recompute_ranks();
                    if self.budget_exhausted() {
                        for res in &mut self.binding_results {
                            res.dynamic = true;
                        }
                        break;
                    }
                }
                let mut next_uid = None;
                while let Some((_, cand)) = self.dirty_heap.pop() {
                    if let Some(flag) = self.in_dirty.get_mut(cand)
                        && *flag
                    {
                        *flag = false;
                        self.dirty_count = self.dirty_count.saturating_sub(1);
                        next_uid = Some(cand);
                        break;
                    }
                }
                let Some(uid) = next_uid else {
                    break;
                };
                uid
            };
            if let Some(flag) = self.evaluated.get_mut(uid) {
                *flag = true;
            }
            evals = evals.saturating_add(1);
            if evals > max_evals || !self.charge_step(1) {
                for res in &mut self.binding_results {
                    res.dynamic = true;
                }
                break;
            }
            self.eval_unit(uid);
            if self.budget_exhausted() {
                for res in &mut self.binding_results {
                    res.dynamic = true;
                }
                break;
            }
        }
    }

    fn discover_unit(&mut self, unit: EvalUnit) -> usize {
        if let Some(&uid) = self.unit_ids.get(&unit) {
            return uid;
        }
        let uid = self.units.len();
        self.units.push(unit);
        self.unit_ids.insert(unit, uid);
        if let EvalUnit::CompActionParam(
            _,
            _,
            _,
            PropMode::Carry(domain) | PropMode::CarryAncestor(domain),
        ) = unit
        {
            self.carry_param_units_by_domain
                .entry(domain)
                .or_default()
                .push(uid);
        }
        self.evaluated.push(false);
        self.in_dirty.push(false);
        self.unit_rank.push(0);
        self.fresh_queue.push_back(uid);
        self.ranks_stale = true;
        uid
    }

    fn record_producer(&mut self, node: Node, producer_uid: usize) {
        if self.producer_edges.insert((node, producer_uid)) {
            self.node_producers.entry(node).or_default().push(producer_uid);
            self.ranks_stale = true;
        }
    }

    fn mark_dirty(&mut self, uid: usize) {
        if !self.evaluated.get(uid).copied().unwrap_or(false) {
            return;
        }
        if let Some(flag) = self.in_dirty.get_mut(uid)
            && !*flag
        {
            *flag = true;
            self.dirty_count = self.dirty_count.saturating_add(1);
            if !self.ranks_stale {
                let rank = self.unit_rank.get(uid).copied().unwrap_or(0);
                self.dirty_heap.push((rank, uid));
            }
        }
    }

    /// Computes DFS post-order ranks over the bipartite `unit -> node -> unit`
    /// dependency graph so producers receive higher ranks than their consumers
    /// in strictly O(|V| + |E|) memory and time (never materializing the
    /// Cartesian product of producers and consumers on a shared slot).
    fn recompute_ranks(&mut self) {
        let n_units = self.units.len();
        let mut node_to_idx: BTreeMap<Node, usize> = BTreeMap::new();
        let mut next_node_idx: usize = 0;
        for &node in self.node_producers.keys().chain(self.node_consumers.keys()) {
            node_to_idx.entry(node).or_insert_with(|| {
                let id = next_node_idx;
                next_node_idx = next_node_idx.saturating_add(1);
                id
            });
        }
        let total_verts = n_units.saturating_add(next_node_idx);
        if !self.charge_step(total_verts) {
            return;
        }
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); total_verts];
        for (node, producers) in &self.node_producers {
            let Some(&node_idx) = node_to_idx.get(node) else {
                continue;
            };
            let node_vert = n_units.saturating_add(node_idx);
            for &prod in producers {
                if let Some(out) = adj.get_mut(prod) {
                    out.push(node_vert);
                }
            }
        }
        for (node, consumers) in &self.node_consumers {
            let Some(&node_idx) = node_to_idx.get(node) else {
                continue;
            };
            let node_vert = n_units.saturating_add(node_idx);
            if let Some(out) = adj.get_mut(node_vert) {
                out.extend(consumers.iter().copied());
            }
        }
        let mut state: Vec<u8> = vec![0; total_verts];
        let mut stack: Vec<(usize, usize)> = Vec::new();
        let mut postorder: usize = 0;
        for start in 0..total_verts {
            if state.get(start).copied().unwrap_or(2) != 0 {
                continue;
            }
            if let Some(st) = state.get_mut(start) {
                *st = 1;
            }
            stack.push((start, 0));
            while let Some((u, idx)) = stack.pop() {
                let neighbors = adj.get(u).map_or(&[][..], Vec::as_slice);
                if let Some(&v) = neighbors.get(idx) {
                    stack.push((u, idx.saturating_add(1)));
                    if state.get(v).copied().unwrap_or(2) == 0 {
                        if let Some(st) = state.get_mut(v) {
                            *st = 1;
                        }
                        stack.push((v, 0));
                    }
                } else {
                    if let Some(st) = state.get_mut(u) {
                        *st = 2;
                    }
                    if u < n_units
                        && let Some(rank_slot) = self.unit_rank.get_mut(u)
                    {
                        *rank_slot = postorder;
                    }
                    postorder = postorder.saturating_add(1);
                }
            }
        }
        self.dirty_heap.clear();
        for (uid, &dirty) in self.in_dirty.iter().enumerate() {
            if dirty {
                let rank = self.unit_rank.get(uid).copied().unwrap_or(0);
                self.dirty_heap.push((rank, uid));
            }
        }
        self.ranks_stale = false;
    }

    fn seed_node(&mut self, node: Node, val: &AbsVal) {
        if val.is_empty() || self.budget_exhausted() {
            return;
        }
        self.media_work = self.media_work.saturating_add(val.string_count());
        if self.budget_exhausted() {
            return;
        }
        self.values
            .entry(node)
            .or_insert_with(AbsVal::empty)
            .join_from(val);
    }

    fn update_node(&mut self, producer_uid: usize, node: Node, val: &AbsVal) {
        self.record_producer(node, producer_uid);
        if val.is_empty() || self.budget_exhausted() {
            return;
        }
        self.media_work = self.media_work.saturating_add(val.string_count());
        if self.budget_exhausted() {
            return;
        }
        let changed = self
            .values
            .entry(node)
            .or_insert_with(AbsVal::empty)
            .join_from(val);
        if changed
            && self.node_notified.insert(node)
            && let Some(deps) = self.node_consumers.get(&node).cloned()
        {
            if !self.charge_step(deps.len()) {
                return;
            }
            for dep in deps {
                self.mark_dirty(dep);
            }
        }
    }

    fn read_node(&mut self, consumer_uid: usize, node: Node) -> AbsVal {
        self.node_notified.remove(&node);
        if self.consumer_edges.insert((node, consumer_uid)) {
            self.node_consumers
                .entry(node)
                .or_default()
                .push(consumer_uid);
            self.ranks_stale = true;
        }
        self.demand_node(node);
        if self.budget_exhausted() {
            return AbsVal::dynamic();
        }
        let Some(val) = self.values.get(&node) else {
            return AbsVal::empty();
        };
        self.media_work = self.media_work.saturating_add(val.string_count());
        if self.budget_exhausted() {
            return AbsVal::dynamic();
        }
        val.clone()
    }

    fn demand_node(&mut self, node: Node) {
        if !self.discovered_nodes.insert(node) {
            return;
        }
        match node {
            Node::Slot(slot_id) => {
                let Some(row) = self.t.slots.get(slot_id.index()) else {
                    self.seed_node(node, &AbsVal::dynamic());
                    return;
                };
                if !self.type_may_contain_media(row.ty) {
                    self.seed_non_media_node(node);
                    return;
                }
                if row.persist || row.saved {
                    // Both explicitly persisted slots and compiler-saved slots
                    // (accepted externally via `given_kept` / `Delivery::copy`)
                    // may carry values written by an earlier session or host.
                    let persisted = self.abs_from_type(row.ty);
                    self.seed_node(node, &persisted);
                }
                if let Some(live_val) = self.live_slots.get(slot_id.index()) {
                    let live_abs = self.eval_abs_value(live_val);
                    self.seed_node(node, &live_abs);
                }
                let start_uid = self.discover_unit(EvalUnit::SlotStart(slot_id));
                self.record_producer(node, start_uid);
                let writers = self
                    .ensure_action_graph()
                    .slot_writers
                    .get(slot_id.index())
                    .cloned()
                    .unwrap_or_default();
                for action_id in writers {
                    if !self.charge_step(1) {
                        break;
                    }
                    let writer_uid = self.discover_unit(EvalUnit::Action(action_id));
                    self.record_producer(node, writer_uid);
                }
            }
            Node::Derive(derive_id) => {
                let Some(row) = self.t.derives.get(derive_id.index()) else {
                    self.seed_node(node, &AbsVal::dynamic());
                    return;
                };
                if !self.type_may_contain_media(row.ty) {
                    self.seed_non_media_node(node);
                    return;
                }
                let uid = self.discover_unit(EvalUnit::Derive(derive_id));
                self.record_producer(node, uid);
            }
            Node::Own(comp_id, pos, mode) => {
                let Some(own_row) = self
                    .t
                    .component_slots_of(comp_id)
                    .and_then(|rows| rows.get(usize::from(pos)))
                else {
                    self.seed_node(node, &AbsVal::dynamic());
                    return;
                };
                if !self.type_may_contain_media(own_row.ty) {
                    self.seed_non_media_node(node);
                    return;
                }
                match mode {
                    PropMode::Normal => {
                        self.discovered_normal_own
                            .entry(comp_id)
                            .or_default()
                            .push(pos);
                        if let Some(instances) = self.live_own_slots.get(&comp_id).cloned() {
                            let mut live_abs = AbsVal::empty();
                            for slots in instances {
                                if let Some(val) = slots.get(usize::from(pos)) {
                                    let val_abs = self.eval_abs_value(val);
                                    live_abs.join_from(&val_abs);
                                }
                            }
                            self.seed_node(node, &live_abs);
                        }
                        if self
                            .carry_domains
                            .get(&CarryDomain::Display)
                            .is_some_and(|c| c.carried_subtrees.contains(&comp_id))
                        {
                            if let Some(instances) = self
                                .live_transferable_own_slots
                                .get(&(CarryDomain::Display, comp_id))
                                .cloned()
                            {
                                let mut live_abs = AbsVal::empty();
                                for slots in instances {
                                    if let Some(val) = slots.get(usize::from(pos)) {
                                        let val_abs = self.eval_abs_value(val);
                                        live_abs.join_from(&val_abs);
                                    }
                                }
                                self.seed_node(node, &live_abs);
                            }
                            let carry_uid = self.discover_unit(EvalUnit::CarryOwn(comp_id, pos));
                            self.record_producer(node, carry_uid);
                        }
                    }
                    PropMode::Ancestor => {
                        if let Some(instances) = self.live_ancestor_own_slots.get(&comp_id).cloned()
                        {
                            let mut live_abs = AbsVal::empty();
                            for slots in instances {
                                if let Some(val) = slots.get(usize::from(pos)) {
                                    let val_abs = self.eval_abs_value(val);
                                    live_abs.join_from(&val_abs);
                                }
                            }
                            self.seed_node(node, &live_abs);
                        }
                    }
                    PropMode::Carry(domain) => {
                        self.discovered_carry_own
                            .entry((domain, comp_id))
                            .or_default()
                            .push(pos);
                        if let Some(instances) =
                            self.live_carry_own_slots.get(&(domain, comp_id)).cloned()
                        {
                            let mut live_abs = AbsVal::empty();
                            for slots in instances {
                                if let Some(val) = slots.get(usize::from(pos)) {
                                    let val_abs = self.eval_abs_value(val);
                                    live_abs.join_from(&val_abs);
                                }
                            }
                            self.seed_node(node, &live_abs);
                        }
                    }
                    PropMode::CarryAncestor(domain) => {
                        self.discovered_carry_ancestor_own
                            .entry((domain, comp_id))
                            .or_default()
                            .push(pos);
                        if let Some(instances) = self
                            .live_carry_ancestor_own_slots
                            .get(&(domain, comp_id))
                            .cloned()
                        {
                            let mut live_abs = AbsVal::empty();
                            for slots in instances {
                                if let Some(val) = slots.get(usize::from(pos)) {
                                    let val_abs = self.eval_abs_value(val);
                                    live_abs.join_from(&val_abs);
                                }
                            }
                            self.seed_node(node, &live_abs);
                        }
                    }
                    PropMode::ActionCaller(scope) => {
                        self.discovered_action_caller_own
                            .entry((comp_id, scope))
                            .or_default()
                            .push(pos);
                        if let Some(instances) = self
                            .activated_prop_live_instances
                            .get(&(comp_id, scope))
                            .cloned()
                        {
                            let mut live_abs = AbsVal::empty();
                            for (view_idx, node_id) in instances {
                                if let Some(&(entry_comp, slots)) =
                                    self.live_node_slots.get(&(view_idx, node_id))
                                    && entry_comp == comp_id
                                    && let Some(val) = slots.get(usize::from(pos))
                                {
                                    let val_abs = self.eval_abs_value(val);
                                    live_abs.join_from(&val_abs);
                                }
                            }
                            self.seed_node(node, &live_abs);
                        }
                        if let Some(instances) = self.unscoped_live_own.get(&comp_id).cloned() {
                            let mut live_abs = AbsVal::empty();
                            for slots in instances {
                                if let Some(val) = slots.get(usize::from(pos)) {
                                    let val_abs = self.eval_abs_value(val);
                                    live_abs.join_from(&val_abs);
                                }
                            }
                            self.seed_node(node, &live_abs);
                        }
                        if !self.se_index.by_arm.is_empty() {
                            self.expand_carry_for_action_caller(comp_id, scope);
                        }
                        if let Some(&domain) = self.action_carry_domain.get(&(comp_id, scope))
                            && self
                                .carry_domains
                                .get(&domain)
                                .is_some_and(|c| c.carried_subtrees.contains(&comp_id))
                        {
                            if let Some(instances) = self
                                .live_transferable_own_slots
                                .get(&(domain, comp_id))
                                .cloned()
                            {
                                let mut live_abs = AbsVal::empty();
                                for slots in instances {
                                    if let Some(val) = slots.get(usize::from(pos)) {
                                        let val_abs = self.eval_abs_value(val);
                                        live_abs.join_from(&val_abs);
                                    }
                                }
                                self.seed_node(node, &live_abs);
                            }
                            let carry_uid = self.discover_unit(EvalUnit::CarryActionOwn(
                                comp_id, pos, scope, domain,
                            ));
                            self.record_producer(node, carry_uid);
                        }
                    }
                }
                let start_uid = self.discover_unit(EvalUnit::OwnStart(comp_id, pos, mode));
                self.record_producer(node, start_uid);
                let writers = self
                    .ensure_action_graph()
                    .own_writers
                    .get(&(comp_id, pos))
                    .cloned()
                    .unwrap_or_default();
                for action_id in writers {
                    if !self.charge_step(1) {
                        break;
                    }
                    let writer_uid =
                        self.discover_unit(EvalUnit::CompAction(comp_id, action_id, mode));
                    self.record_producer(node, writer_uid);
                }
            }
            Node::BindingOwn(excl_id, comp_id, pos, mode) => {
                let Some(own_row) = self
                    .t
                    .component_slots_of(comp_id)
                    .and_then(|rows| rows.get(usize::from(pos)))
                else {
                    self.seed_node(node, &AbsVal::dynamic());
                    return;
                };
                if !self.type_may_contain_media(own_row.ty) {
                    self.seed_non_media_node(node);
                    return;
                }
                let excluded_arms = self.excluded_arms_pool.get(excl_id).cloned();
                if let PropMode::ActionCaller(scope) = mode {
                    self.discovered_binding_action_caller_own
                        .entry((comp_id, scope))
                        .or_default()
                        .push((excl_id, pos));
                    if let Some(instances) = self
                        .activated_prop_live_instances
                        .get(&(comp_id, scope))
                        .cloned()
                    {
                        let mut live_abs = AbsVal::empty();
                        for inst in instances {
                            if excluded_arms
                                .as_deref()
                                .is_some_and(|excl| self.live_node_is_excluded(excl, inst))
                            {
                                continue;
                            }
                            if let Some(&(entry_comp, slots)) = self.live_node_slots.get(&inst)
                                && entry_comp == comp_id
                                && let Some(val) = slots.get(usize::from(pos))
                            {
                                let val_abs = self.eval_abs_value(val);
                                live_abs.join_from(&val_abs);
                            }
                        }
                        self.seed_node(node, &live_abs);
                    }
                    if let Some(instances) = self.unscoped_live_own.get(&comp_id).cloned() {
                        let mut live_abs = AbsVal::empty();
                        for slots in instances {
                            if let Some(val) = slots.get(usize::from(pos)) {
                                let val_abs = self.eval_abs_value(val);
                                live_abs.join_from(&val_abs);
                            }
                        }
                        self.seed_node(node, &live_abs);
                    }
                    if !self.se_index.by_arm.is_empty() {
                        self.expand_carry_for_action_caller(comp_id, scope);
                    }
                    if let Some(&domain) = self.action_carry_domain.get(&(comp_id, scope))
                        && self
                            .carry_domains
                            .get(&domain)
                            .is_some_and(|c| c.carried_subtrees.contains(&comp_id))
                    {
                        if let Some(instances) = self
                            .live_transferable_own_slots
                            .get(&(domain, comp_id))
                            .cloned()
                        {
                            let mut live_abs = AbsVal::empty();
                            for slots in instances {
                                if let Some(val) = slots.get(usize::from(pos)) {
                                    let val_abs = self.eval_abs_value(val);
                                    live_abs.join_from(&val_abs);
                                }
                            }
                            self.seed_node(node, &live_abs);
                        }
                        let carry_uid = self.discover_unit(EvalUnit::CarryBindingActionOwn(
                            excl_id, comp_id, pos, scope, domain,
                        ));
                        self.record_producer(node, carry_uid);
                    }
                } else {
                    let mut has_in_scope_node = false;
                    if let Some(nodes) = self.live_nodes_by_comp.get(&comp_id).cloned() {
                        let mut live_abs = AbsVal::empty();
                        for inst in nodes {
                            let in_mode_scope = match mode {
                                PropMode::Normal => {
                                    if self.query_matches_route {
                                        self.query_live_views.contains(&inst.0)
                                    } else {
                                        self.query_descendant_live_nodes.contains(&inst)
                                    }
                                }
                                PropMode::Ancestor => {
                                    !self.query_matches_route
                                        && self.query_ancestor_live_nodes.contains(&inst)
                                }
                                _ => false,
                            };
                            if !in_mode_scope {
                                continue;
                            }
                            has_in_scope_node = true;
                            if excluded_arms
                                .as_deref()
                                .is_some_and(|excl| self.live_node_is_excluded(excl, inst))
                            {
                                continue;
                            }
                            if let Some(&(_, slots)) = self.live_node_slots.get(&inst)
                                && let Some(val) = slots.get(usize::from(pos))
                            {
                                let val_abs = self.eval_abs_value(val);
                                live_abs.join_from(&val_abs);
                            }
                        }
                        if has_in_scope_node {
                            self.seed_node(node, &live_abs);
                        }
                    }
                    if !has_in_scope_node {
                        let bare_instances = match mode {
                            PropMode::Normal => self.live_own_slots.get(&comp_id).cloned(),
                            PropMode::Ancestor => {
                                self.live_ancestor_own_slots.get(&comp_id).cloned()
                            }
                            _ => None,
                        };
                        if let Some(instances) = bare_instances {
                            let mut live_abs = AbsVal::empty();
                            for slots in instances {
                                if let Some(val) = slots.get(usize::from(pos)) {
                                    let val_abs = self.eval_abs_value(val);
                                    live_abs.join_from(&val_abs);
                                }
                            }
                            self.seed_node(node, &live_abs);
                        }
                    }
                }
                let start_uid =
                    self.discover_unit(EvalUnit::BindingOwnStart(excl_id, comp_id, pos, mode));
                self.record_producer(node, start_uid);
                let writers = self
                    .ensure_action_graph()
                    .own_writers
                    .get(&(comp_id, pos))
                    .cloned()
                    .unwrap_or_default();
                for action_id in writers {
                    if !self.charge_step(1) {
                        break;
                    }
                    let writer_uid = self.discover_unit(EvalUnit::BindingCompAction(
                        excl_id, comp_id, action_id, mode,
                    ));
                    self.record_producer(node, writer_uid);
                }
            }
            Node::Prop(comp_id, pos, mode) => {
                let prop_ty = self
                    .t
                    .props_of(comp_id)
                    .and_then(|rows| rows.get(usize::from(pos)))
                    .map(|row| row.ty);
                match prop_ty {
                    Some(PropType::Action(_)) => {
                        self.seed_non_media_node(node);
                        return;
                    }
                    Some(PropType::Value(ty)) => {
                        if !self.type_may_contain_media(ty) {
                            self.seed_non_media_node(node);
                            return;
                        }
                    }
                    None => {
                        self.seed_node(node, &AbsVal::dynamic());
                        return;
                    }
                }
                let uid = self.discover_unit(EvalUnit::Prop(comp_id, pos, mode));
                self.record_producer(node, uid);
            }
            Node::BindingProp(excl_id, comp_id, pos, mode) => {
                let prop_ty = self
                    .t
                    .props_of(comp_id)
                    .and_then(|rows| rows.get(usize::from(pos)))
                    .map(|row| row.ty);
                match prop_ty {
                    Some(PropType::Action(_)) => {
                        self.seed_non_media_node(node);
                        return;
                    }
                    Some(PropType::Value(ty)) => {
                        if !self.type_may_contain_media(ty) {
                            self.seed_non_media_node(node);
                            return;
                        }
                    }
                    None => {
                        self.seed_node(node, &AbsVal::dynamic());
                        return;
                    }
                }
                let uid = self.discover_unit(EvalUnit::BindingProp(excl_id, comp_id, pos, mode));
                let units = self
                    .binding_prop_units_by_key
                    .entry((comp_id, pos, mode))
                    .or_default();
                if !units.contains(&uid) {
                    units.push(uid);
                }
                self.record_producer(node, uid);
            }
            Node::RootActionParam(action_id, pos) => {
                let param_ty = self
                    .t
                    .params(action_id)
                    .and_then(|fields| fields.get(usize::from(pos)))
                    .map(|field| field.ty);
                match param_ty {
                    Some(ty) => {
                        if !self.type_may_contain_media(ty) {
                            self.seed_non_media_node(node);
                            return;
                        }
                    }
                    None => {
                        self.seed_node(node, &AbsVal::dynamic());
                        return;
                    }
                }
                let uid = self.discover_unit(EvalUnit::RootActionParam(action_id, pos));
                self.record_producer(node, uid);
            }
            Node::CompActionParam(comp_id, action_id, pos, mode) => {
                let param_ty = self
                    .t
                    .component_actions
                    .get(action_id.index())
                    .and_then(|action| self.t.fields_of(action.params))
                    .and_then(|fields| fields.get(usize::from(pos)))
                    .map(|field| field.ty);
                match param_ty {
                    Some(ty) => {
                        if !self.type_may_contain_media(ty) {
                            self.seed_non_media_node(node);
                            return;
                        }
                    }
                    None => {
                        self.seed_node(node, &AbsVal::dynamic());
                        return;
                    }
                }
                let uid = self.discover_unit(EvalUnit::CompActionParam(
                    comp_id, action_id, pos, mode,
                ));
                self.record_producer(node, uid);
            }
            Node::BindingCompActionParam(excl_id, comp_id, action_id, pos, mode) => {
                let param_ty = self
                    .t
                    .component_actions
                    .get(action_id.index())
                    .and_then(|action| self.t.fields_of(action.params))
                    .and_then(|fields| fields.get(usize::from(pos)))
                    .map(|field| field.ty);
                match param_ty {
                    Some(ty) => {
                        if !self.type_may_contain_media(ty) {
                            self.seed_non_media_node(node);
                            return;
                        }
                    }
                    None => {
                        self.seed_node(node, &AbsVal::dynamic());
                        return;
                    }
                }
                let uid = self.discover_unit(EvalUnit::BindingCompActionParam(
                    excl_id, comp_id, action_id, pos, mode,
                ));
                self.record_producer(node, uid);
            }
            Node::ActionPropArg(comp_id, scope, arg_pos) => {
                let prop_pos = scope.prop_pos();
                let prop_param_ty = self
                    .t
                    .props_of(comp_id)
                    .and_then(|rows| rows.get(usize::from(prop_pos)))
                    .and_then(|row| match row.ty {
                        PropType::Action(shape) => self
                            .t
                            .fields_of(shape)
                            .and_then(|fields| fields.get(usize::from(arg_pos)))
                            .map(|field| field.ty),
                        PropType::Value(_) => None,
                    });
                match prop_param_ty {
                    Some(ty) => {
                        if !self.type_may_contain_media(ty) {
                            self.seed_non_media_node(node);
                            return;
                        }
                    }
                    None => {
                        self.seed_node(node, &AbsVal::dynamic());
                        return;
                    }
                }
                let uid = self.discover_unit(EvalUnit::ActionPropArg(comp_id, scope, arg_pos));
                self.record_producer(node, uid);
            }
            Node::BindingActionPropArg(excl_id, comp_id, scope, arg_pos) => {
                let prop_pos = scope.prop_pos();
                let prop_param_ty = self
                    .t
                    .props_of(comp_id)
                    .and_then(|rows| rows.get(usize::from(prop_pos)))
                    .and_then(|row| match row.ty {
                        PropType::Action(shape) => self
                            .t
                            .fields_of(shape)
                            .and_then(|fields| fields.get(usize::from(arg_pos)))
                            .map(|field| field.ty),
                        PropType::Value(_) => None,
                    });
                match prop_param_ty {
                    Some(ty) => {
                        if !self.type_may_contain_media(ty) {
                            self.seed_non_media_node(node);
                            return;
                        }
                    }
                    None => {
                        self.seed_node(node, &AbsVal::dynamic());
                        return;
                    }
                }
                let uid = self.discover_unit(EvalUnit::BindingActionPropArg(
                    excl_id, comp_id, scope, arg_pos,
                ));
                self.record_producer(node, uid);
            }
            Node::ActionPropCall(comp_id, prop_pos, mode) => {
                let callers = self
                    .ensure_action_graph()
                    .call_prop_actions
                    .get(&(comp_id, prop_pos))
                    .cloned()
                    .unwrap_or_default();
                for action_id in callers {
                    if !self.charge_step(1) {
                        break;
                    }
                    let caller_uid =
                        self.discover_unit(EvalUnit::CompAction(comp_id, action_id, mode));
                    self.record_producer(node, caller_uid);
                }
            }
            Node::BindingActionPropCall(excl_id, comp_id, prop_pos, mode) => {
                let callers = self
                    .ensure_action_graph()
                    .call_prop_actions
                    .get(&(comp_id, prop_pos))
                    .cloned()
                    .unwrap_or_default();
                for action_id in callers {
                    if !self.charge_step(1) {
                        break;
                    }
                    let caller_uid = self.discover_unit(EvalUnit::BindingCompAction(
                        excl_id, comp_id, action_id, mode,
                    ));
                    self.record_producer(node, caller_uid);
                }
            }
            Node::ForItem(region_id, mode) => {
                let uid = self.discover_unit(EvalUnit::ForItem(region_id, mode));
                self.record_producer(node, uid);
            }
            Node::BindingForItem(excl_id, region_id, mode) => {
                let uid = self.discover_unit(EvalUnit::BindingForItem(excl_id, region_id, mode));
                self.record_producer(node, uid);
            }
        }
    }

    fn eval_action_arg_origins(
        &mut self,
        uid: usize,
        origins: Vec<ActionArgOrigin>,
        mode: PropMode,
        excl_id: Option<usize>,
    ) -> AbsVal {
        let mut combined = AbsVal::empty();
        for origin in origins {
            if !self.charge_step(1) {
                return AbsVal::dynamic();
            }
            match origin {
                ActionArgOrigin::Handler {
                    component,
                    values_ty,
                    body,
                }
                | ActionArgOrigin::EngineEvent {
                    component,
                    values_ty,
                    body,
                } => {
                    let prev_filter = self.active_excluded_arms_id;
                    self.active_excluded_arms_id = excl_id.filter(|&id| {
                        self.excluded_arms_pool
                            .get(id)
                            .is_some_and(|m| m.contains_key(&component))
                    });
                    let (val, _) =
                        self.eval_code(uid, body, Some(component), mode, ParamEnv::Shape(values_ty));
                    self.active_excluded_arms_id = prev_filter;
                    combined.join_from(&val);
                }
                ActionArgOrigin::ArmHanded {
                    caller,
                    for_region,
                    body,
                } => {
                    let param_env = for_region.map_or(ParamEnv::None, ParamEnv::ForRegion);
                    let prev_filter = self.active_excluded_arms_id;
                    self.active_excluded_arms_id = excl_id.filter(|&id| {
                        self.excluded_arms_pool
                            .get(id)
                            .is_some_and(|m| m.contains_key(&caller))
                    });
                    let (val, _) = self.eval_code(uid, body, Some(caller), mode, param_env);
                    self.active_excluded_arms_id = prev_filter;
                    combined.join_from(&val);
                }
            }
        }
        combined
    }

    fn action_prop_arity(&self, comp_id: ComponentId, prop_pos: u16) -> Option<usize> {
        self.t
            .props_of(comp_id)
            .and_then(|props| props.get(usize::from(prop_pos)))
            .and_then(|prop| match prop.ty {
                PropType::Action(shape) => self.t.fields_of(shape).map(<[ _ ]>::len),
                PropType::Value(_) => None,
            })
    }

    fn live_node_is_excluded(
        &self,
        excluded_arms: &ExcludedArmsMap,
        mut cur: (usize, usize),
    ) -> bool {
        if excluded_arms.is_empty() {
            return false;
        }
        for _ in 0..APP_MAX_VIEW_DEPTH {
            // Slot content (`RegionKind::Children`) has a distinct logical caller
            // parent and physical host parent; its `mount_arm` names the receiver's
            // arm and must never subject slot content to receiver site overrides.
            if self.live_physical_parent_by_node.get(&cur) != self.live_parent_by_node.get(&cur) {
                return false;
            }
            if let Some(&comp) = self.live_node_comp.get(&cur)
                && let Some(&arm) = self.live_node_mount_arm.get(&cur)
                && self.t.arms.get(arm.index()).is_some_and(|a| {
                    a.is_placed()
                        && matches!(a.shows, Shows::Component { component, .. } if component == comp)
                })
                && excluded_arms
                    .get(&comp)
                    .is_some_and(|set| set.contains(&arm))
            {
                return true;
            }
            let Some(&parent_id) = self.live_physical_parent_by_node.get(&cur) else {
                break;
            };
            let parent = (cur.0, parent_id);
            let Some(&parent_comp) = self.live_node_comp.get(&parent) else {
                break;
            };
            let parent_is_wrapper = self.t.components.get(parent_comp.index()).is_some_and(|row| {
                row.regions.len == 1
                    && self.t.elements_of(parent_comp).is_none_or(<[_]>::is_empty)
                    && self.t.regions.get(row.regions.start as usize).is_some_and(|r| {
                        r.kind == RegionKind::Use
                            && r.object == ObjectId(0)
                            && r.arms.len == 1
                    })
            });
            if !parent_is_wrapper {
                break;
            }
            cur = parent;
        }
        false
    }

    fn eval_unit(&mut self, uid: usize) {
        let Some(&unit) = self.units.get(uid) else {
            return;
        };
        match unit {
            EvalUnit::SlotStart(slot_id) => {
                let Some(row) = self.t.slots.get(slot_id.index()) else {
                    self.update_node(uid, Node::Slot(slot_id), &AbsVal::dynamic());
                    return;
                };
                let (val, _) =
                    self.eval_code(uid, row.start, None, PropMode::Normal, ParamEnv::None);
                self.update_node(uid, Node::Slot(slot_id), &val);
            }
            EvalUnit::Action(action_id) => {
                let Some(action) = self.t.actions.get(action_id.index()) else {
                    return;
                };
                let (_, stores) = self.eval_code(
                    uid,
                    action.body,
                    None,
                    PropMode::Normal,
                    ParamEnv::RootAction(action_id),
                );
                for (target, val) in stores {
                    self.update_node(uid, target, &val);
                }
            }
            EvalUnit::RootActionParam(action_id, pos) => {
                let node = Node::RootActionParam(action_id, pos);
                let param_count = self.t.params(action_id).map_or(0, <[ _ ]>::len);
                let fallback_val = |analyzer: &mut Self| -> Rc<AbsVal> {
                    match analyzer
                        .t
                        .params(action_id)
                        .and_then(|fields| fields.get(usize::from(pos)))
                        .map(|field| field.ty)
                    {
                        Some(ty) => analyzer.abs_from_type(ty),
                        None => Rc::clone(&analyzer.dynamic_abs),
                    }
                };
                let remaining_budget = MAX_ANALYZER_WORK_STEPS
                    .saturating_sub(self.work_steps)
                    .saturating_add(1);
                let min_len = u32::from(pos).saturating_add(1);
                let (unconstrained, leading_starts, active_offsets) = {
                    let graph = self.ensure_action_graph();
                    let unconstrained = graph.root_unconstrained.contains(&action_id);
                    let leading_starts: Vec<u32> = graph
                        .root_direct_leading_ranges
                        .get(&action_id)
                        .map(|by_len| {
                            by_len
                                .range(min_len..)
                                .flat_map(|(_, starts)| starts.iter().copied())
                                .take(remaining_budget)
                                .collect()
                        })
                        .unwrap_or_default();
                    let active_offsets: Vec<(u16, Vec<(ComponentId, u16)>)> = graph
                        .root_prop_bindings
                        .get(&action_id)
                        .map(|by_offset| {
                            by_offset
                                .range(..=pos)
                                .map(|(&offset, bucket)| (offset, bucket.targets.clone()))
                                .collect()
                        })
                        .unwrap_or_default();
                    (unconstrained, leading_starts, active_offsets)
                };
                if unconstrained {
                    let fb = fallback_val(self);
                    self.update_node(uid, node, &fb);
                    return;
                }
                let mut combined = AbsVal::empty();
                let mut seen_data_indices: Option<HashSet<usize>> =
                    (leading_starts.len() > 1).then(HashSet::new);
                for start in leading_starts {
                    if !self.charge_step(1) {
                        return;
                    }
                    let data_idx = (start as usize).saturating_add(usize::from(pos));
                    if let Some(seen) = seen_data_indices.as_mut()
                        && !seen.insert(data_idx)
                    {
                        continue;
                    }
                    let val_abs = if let Some(Some(cached)) = self.const_abs_cache.get(data_idx) {
                        let cached = Rc::clone(cached);
                        if !self.charge_step(cached.node_count().max(1)) {
                            return;
                        }
                        cached
                    } else if let Some(raw_val) = self.t.data.get(data_idx) {
                        let computed = Rc::new(self.eval_abs_value(raw_val));
                        if self.budget_exhausted() {
                            return;
                        }
                        if let Some(slot) = self.const_abs_cache.get_mut(data_idx) {
                            *slot = Some(Rc::clone(&computed));
                        }
                        computed
                    } else {
                        Rc::clone(&self.dynamic_abs)
                    };
                    combined.join_from(&val_abs);
                }
                for (offset, targets) in active_offsets {
                    if self.activated_root_binding_offsets.insert((action_id, offset)) {
                        let mounts = self
                            .ensure_action_graph()
                            .root_prop_bindings
                            .get(&action_id)
                            .and_then(|by_offset| by_offset.get(&offset))
                            .map(|bucket| bucket.mounts.clone())
                            .unwrap_or_default();
                        for binding in mounts {
                            if !self.charge_step(1) {
                                return;
                            }
                            let child_scope = self.ensure_action_graph().scope_for(
                                binding.child_comp,
                                binding.child_prop,
                                Some(ActionTarget::Root(action_id)),
                            );
                            self.activate_action_mount(
                                binding.child_comp,
                                child_scope,
                                binding.mount,
                                PropMode::ActionCaller(child_scope),
                                None,
                            );
                        }
                    }
                    let arg_pos = pos.saturating_sub(offset);
                    for (child_comp, child_prop) in targets {
                        if !self.charge_step(1) {
                            return;
                        }
                        let child_scope = self.ensure_action_graph().scope_for(
                            child_comp,
                            child_prop,
                            Some(ActionTarget::Root(action_id)),
                        );
                        match self.action_prop_arity(child_comp, child_prop) {
                            Some(arity) if usize::from(arg_pos) < arity => {
                                let val = self.read_node(
                                    uid,
                                    Node::ActionPropArg(child_comp, child_scope, arg_pos),
                                );
                                combined.join_from(&val);
                            }
                            _ if usize::from(pos) < param_count => {
                                let fb = fallback_val(self);
                                combined.join_from(&fb);
                            }
                            _ => {}
                        }
                    }
                }
                self.update_node(uid, node, &combined);
            }
            EvalUnit::Derive(derive_id) => {
                let Some(row) = self.t.derives.get(derive_id.index()) else {
                    self.update_node(uid, Node::Derive(derive_id), &AbsVal::dynamic());
                    return;
                };
                let (val, _) =
                    self.eval_code(uid, row.body, None, PropMode::Normal, ParamEnv::None);
                self.update_node(uid, Node::Derive(derive_id), &val);
            }
            EvalUnit::OwnStart(comp_id, pos, mode) => {
                let Some(own_row) = self
                    .t
                    .component_slots_of(comp_id)
                    .and_then(|rows| rows.get(usize::from(pos)))
                else {
                    self.update_node(uid, Node::Own(comp_id, pos, mode), &AbsVal::dynamic());
                    return;
                };
                let (val, _) =
                    self.eval_code(uid, own_row.start, Some(comp_id), mode, ParamEnv::None);
                self.update_node(uid, Node::Own(comp_id, pos, mode), &val);
            }
            EvalUnit::BindingOwnStart(excl_id, comp_id, pos, mode) => {
                let node = Node::BindingOwn(excl_id, comp_id, pos, mode);
                let Some(own_row) = self
                    .t
                    .component_slots_of(comp_id)
                    .and_then(|rows| rows.get(usize::from(pos)))
                else {
                    self.update_node(uid, node, &AbsVal::dynamic());
                    return;
                };
                let prev_filter = self.active_excluded_arms_id;
                self.active_excluded_arms_id = Some(excl_id);
                let (val, _) =
                    self.eval_code(uid, own_row.start, Some(comp_id), mode, ParamEnv::None);
                self.active_excluded_arms_id = prev_filter;
                self.update_node(uid, node, &val);
            }
            EvalUnit::CompAction(comp_id, action_id, mode) => {
                let Some(action) = self.t.component_actions.get(action_id.index()) else {
                    return;
                };
                let (_, stores) = self.eval_code(
                    uid,
                    action.body,
                    Some(comp_id),
                    mode,
                    ParamEnv::CompAction(comp_id, action_id),
                );
                for (target, val) in stores {
                    self.update_node(uid, target, &val);
                }
            }
            EvalUnit::BindingCompAction(excl_id, comp_id, action_id, mode) => {
                let Some(action) = self.t.component_actions.get(action_id.index()) else {
                    return;
                };
                let prev_filter = self.active_excluded_arms_id;
                self.active_excluded_arms_id = Some(excl_id);
                let (_, stores) = self.eval_code(
                    uid,
                    action.body,
                    Some(comp_id),
                    mode,
                    ParamEnv::CompAction(comp_id, action_id),
                );
                self.active_excluded_arms_id = prev_filter;
                for (target, val) in stores {
                    match target {
                        Node::Own(store_comp, store_pos, store_mode) if store_comp == comp_id => {
                            self.update_node(
                                uid,
                                Node::BindingOwn(excl_id, store_comp, store_pos, store_mode),
                                &val,
                            );
                        }
                        Node::ActionPropCall(store_comp, store_prop, store_mode)
                            if store_comp == comp_id =>
                        {
                            self.update_node(
                                uid,
                                Node::BindingActionPropCall(
                                    excl_id, store_comp, store_prop, store_mode,
                                ),
                                &val,
                            );
                        }
                        _ => {}
                    }
                }
            }
            EvalUnit::CompActionParam(comp_id, action_id, pos, mode)
            | EvalUnit::BindingCompActionParam(_, comp_id, action_id, pos, mode) => {
                let excl_id = match unit {
                    EvalUnit::BindingCompActionParam(id, ..) => Some(id),
                    _ => None,
                };
                let node = match excl_id {
                    Some(id) => Node::BindingCompActionParam(id, comp_id, action_id, pos, mode),
                    None => Node::CompActionParam(comp_id, action_id, pos, mode),
                };
                let param_count = self
                    .t
                    .component_actions
                    .get(action_id.index())
                    .and_then(|action| self.t.fields_of(action.params))
                    .map_or(0, <[ _ ]>::len);
                let fallback_val = |analyzer: &mut Self| -> Rc<AbsVal> {
                    match analyzer
                        .t
                        .component_actions
                        .get(action_id.index())
                        .and_then(|action| analyzer.t.fields_of(action.params))
                        .and_then(|fields| fields.get(usize::from(pos)))
                        .map(|field| field.ty)
                    {
                        Some(ty) => analyzer.abs_from_type(ty),
                        None => Rc::clone(&analyzer.dynamic_abs),
                    }
                };
                let (unconstrained, origins, bindings) = {
                    let graph = self.ensure_action_graph();
                    let (unconstrained, origins) = match graph.comp_direct_args.get(&(comp_id, action_id)) {
                        Some(direct) => (
                            direct.unconstrained_from.is_some_and(|start| pos >= start),
                            direct.arg_origins.get(&pos).cloned().unwrap_or_default(),
                        ),
                        None => (false, Vec::new()),
                    };
                    let bindings = graph
                        .comp_prop_bindings
                        .get(&(comp_id, action_id))
                        .cloned()
                        .unwrap_or_default();
                    (unconstrained, origins, bindings)
                };
                if unconstrained {
                    let fb = fallback_val(self);
                    self.update_node(uid, node, &fb);
                    return;
                }
                let mut combined = if origins.is_empty() {
                    AbsVal::empty()
                } else {
                    self.eval_action_arg_origins(uid, origins, mode, excl_id)
                };
                for binding in bindings {
                    if !self.charge_step(1) {
                        return;
                    }
                    if pos < binding.offset {
                        continue;
                    }
                    let child_scope = self.ensure_action_graph().scope_for(
                        binding.child_comp,
                        binding.child_prop,
                        Some(ActionTarget::Comp(
                            comp_id,
                            action_id,
                            comp_action_context(mode),
                        )),
                    );
                    self.activate_live_views_for_comp_action(
                        comp_id,
                        mode,
                        binding.child_comp,
                        child_scope,
                        binding.mount,
                    );
                    let parent_scope = match mode {
                        PropMode::ActionCaller(sc) => Some(sc),
                        PropMode::Normal
                        | PropMode::Ancestor
                        | PropMode::Carry(_)
                        | PropMode::CarryAncestor(_) => None,
                    };
                    self.activate_action_mount(
                        binding.child_comp,
                        child_scope,
                        binding.mount,
                        mode,
                        parent_scope,
                    );
                    let arg_pos = pos.saturating_sub(binding.offset);
                    match self.action_prop_arity(binding.child_comp, binding.child_prop) {
                        Some(arity) if usize::from(arg_pos) < arity => {
                            let arg_node = match excl_id {
                                Some(id) => Node::BindingActionPropArg(
                                    id,
                                    binding.child_comp,
                                    child_scope,
                                    arg_pos,
                                ),
                                None => Node::ActionPropArg(
                                    binding.child_comp,
                                    child_scope,
                                    arg_pos,
                                ),
                            };
                            let val = self.read_node(uid, arg_node);
                            combined.join_from(&val);
                        }
                        _ if usize::from(pos) < param_count => {
                            let fb = fallback_val(self);
                            combined.join_from(&fb);
                        }
                        _ => {}
                    }
                }
                self.update_node(uid, node, &combined);
            }
            EvalUnit::ActionPropArg(comp_id, scope, arg_pos)
            | EvalUnit::BindingActionPropArg(_, comp_id, scope, arg_pos) => {
                let excl_id = match unit {
                    EvalUnit::BindingActionPropArg(id, ..) => Some(id),
                    _ => None,
                };
                let prop_pos = scope.prop_pos();
                let node = match excl_id {
                    Some(id) => Node::BindingActionPropArg(id, comp_id, scope, arg_pos),
                    None => Node::ActionPropArg(comp_id, scope, arg_pos),
                };
                let fallback_val = |analyzer: &mut Self| -> Rc<AbsVal> {
                    match analyzer
                        .t
                        .props_of(comp_id)
                        .and_then(|rows| rows.get(usize::from(prop_pos)))
                        .and_then(|row| match row.ty {
                            PropType::Action(shape) => analyzer
                                .t
                                .fields_of(shape)
                                .and_then(|fields| fields.get(usize::from(arg_pos)))
                                .map(|field| field.ty),
                            PropType::Value(_) => None,
                        }) {
                        Some(ty) => analyzer.abs_from_type(ty),
                        None => Rc::clone(&analyzer.dynamic_abs),
                    }
                };
                if self.dynamic_artboard_targets.contains(&comp_id) {
                    let fb = fallback_val(self);
                    self.update_node(uid, node, &fb);
                    return;
                }
                let (calls, forwards) = {
                    let graph = self.ensure_action_graph();
                    (
                        graph
                            .prop_call_sites
                            .get(&(comp_id, prop_pos))
                            .cloned()
                            .unwrap_or_default(),
                        graph
                            .prop_forwards
                            .get(&(comp_id, prop_pos))
                            .cloned()
                            .unwrap_or_default(),
                    )
                };
                let mut combined = AbsVal::empty();
                for call in calls {
                    if !self.charge_step(1) {
                        return;
                    }
                    match call {
                        PropCallSite::Handler {
                            handler_idx,
                            component,
                            values_ty,
                        } => {
                            if let Some(arg_row) = self
                                .t
                                .arguments_of(HandlerId(handler_idx))
                                .and_then(|rows| rows.get(usize::from(arg_pos)))
                            {
                                let prev_filter = self.active_excluded_arms_id;
                                self.active_excluded_arms_id = excl_id;
                                let (val, _) = self.eval_code(
                                    uid,
                                    arg_row.body,
                                    Some(component),
                                    PropMode::ActionCaller(scope),
                                    ParamEnv::Shape(values_ty),
                                );
                                self.active_excluded_arms_id = prev_filter;
                                combined.join_from(&val);
                            } else {
                                let fb = fallback_val(self);
                                combined.join_from(&fb);
                            }
                        }
                        PropCallSite::EngineEvent {
                            event_idx,
                            component,
                            values_ty,
                        } => {
                            if let Some(arg_row) = self
                                .t
                                .event_arguments_of(EngineEventId(event_idx))
                                .and_then(|rows| rows.get(usize::from(arg_pos)))
                            {
                                let prev_filter = self.active_excluded_arms_id;
                                self.active_excluded_arms_id = excl_id;
                                let (val, _) = self.eval_code(
                                    uid,
                                    arg_row.body,
                                    Some(component),
                                    PropMode::ActionCaller(scope),
                                    ParamEnv::Shape(values_ty),
                                );
                                self.active_excluded_arms_id = prev_filter;
                                combined.join_from(&val);
                            } else {
                                let fb = fallback_val(self);
                                combined.join_from(&fb);
                            }
                        }
                        PropCallSite::CallProp { component } => {
                            let call_node = match excl_id {
                                Some(id) => Node::BindingActionPropCall(
                                    id,
                                    component,
                                    prop_pos,
                                    PropMode::ActionCaller(scope),
                                ),
                                None => Node::ActionPropCall(
                                    component,
                                    prop_pos,
                                    PropMode::ActionCaller(scope),
                                ),
                            };
                            let arg_record = self.read_node(uid, call_node);
                            combined.join_from(&arg_record.project_field(usize::from(arg_pos)));
                        }
                    }
                }
                for edge in forwards {
                    if !self.charge_step(1) {
                        return;
                    }
                    let handed_slice = edge
                        .values
                        .end()
                        .and_then(|end| self.t.handed.get(edge.values.start as usize..end as usize));
                    let Some(handed_rows) = handed_slice else {
                        let fb = fallback_val(self);
                        combined.join_from(&fb);
                        continue;
                    };
                    if let Some(handed_row) = handed_rows.get(usize::from(arg_pos)) {
                        let param_env = edge.for_region.map_or(ParamEnv::None, ParamEnv::ForRegion);
                        let prev_filter = self.active_excluded_arms_id;
                        self.active_excluded_arms_id = excl_id;
                        let (val, _) = self.eval_code(
                            uid,
                            handed_row.body,
                            Some(edge.caller),
                            PropMode::ActionCaller(scope),
                            param_env,
                        );
                        self.active_excluded_arms_id = prev_filter;
                        combined.join_from(&val);
                    } else {
                        let handed_len = u16::try_from(handed_rows.len()).unwrap_or(u16::MAX);
                        let next_arg_pos = arg_pos.saturating_sub(handed_len);
                        let child_scope = self.ensure_action_graph().scope_for(
                            edge.child_comp,
                            edge.child_prop,
                            scope.target(),
                        );
                        self.activate_action_mount(
                            edge.child_comp,
                            child_scope,
                            edge.mount,
                            PropMode::ActionCaller(scope),
                            Some(scope),
                        );
                        match self.action_prop_arity(edge.child_comp, edge.child_prop) {
                            Some(arity) if usize::from(next_arg_pos) < arity => {
                                let arg_node = match excl_id {
                                    Some(id) => Node::BindingActionPropArg(
                                        id,
                                        edge.child_comp,
                                        child_scope,
                                        next_arg_pos,
                                    ),
                                    None => Node::ActionPropArg(
                                        edge.child_comp,
                                        child_scope,
                                        next_arg_pos,
                                    ),
                                };
                                let val = self.read_node(uid, arg_node);
                                combined.join_from(&val);
                            }
                            _ => {
                                let fb = fallback_val(self);
                                combined.join_from(&fb);
                            }
                        }
                    }
                }
                self.update_node(uid, node, &combined);
            }
            EvalUnit::Prop(comp_id, pos, mode) => {
                let node = Node::Prop(comp_id, pos, mode);
                let fallback = |analyzer: &mut Self| -> Rc<AbsVal> {
                    match analyzer
                        .t
                        .props_of(comp_id)
                        .and_then(|rows| rows.get(usize::from(pos)))
                        .map(|row| row.ty)
                    {
                        Some(PropType::Value(ty)) => analyzer.abs_from_type(ty),
                        Some(PropType::Action(_)) => Rc::clone(&analyzer.empty_abs),
                        None => Rc::clone(&analyzer.dynamic_abs),
                    }
                };
                if let PropMode::ActionCaller(scope) = mode {
                    if self.dynamic_artboard_targets.contains(&comp_id) {
                        let fb = fallback(self);
                        self.update_node(uid, node, &fb);
                        return;
                    }
                    let (unconstrained, origins) =
                        match self.action_caller_fills.get(&(comp_id, scope, pos)) {
                            Some(state) => (state.unconstrained, state.origins.clone()),
                            None => (false, Vec::new()),
                        };
                    if unconstrained {
                        let fb = fallback(self);
                        self.update_node(uid, node, &fb);
                        return;
                    }
                    let mut combined = AbsVal::empty();
                    for (origin, origin_mode) in origins {
                        if !self.charge_step(1) {
                            return;
                        }
                        let param_env = match origin.for_region {
                            Some(region_id) => ParamEnv::ForRegion(region_id),
                            None => ParamEnv::None,
                        };
                        let (val, _) = self.eval_code(
                            uid,
                            origin.code,
                            origin.caller,
                            origin_mode,
                            param_env,
                        );
                        combined.join_from(&val);
                    }
                    self.update_node(uid, node, &combined);
                    return;
                }
                let fill_snapshot = match mode {
                    PropMode::Normal => self.prop_fills.get(&(comp_id, pos)),
                    PropMode::Ancestor => self.ancestor_prop_fills.get(&(comp_id, pos)),
                    PropMode::Carry(domain) => self
                        .carry_domains
                        .get(&domain)
                        .and_then(|c| c.carry_prop_fills.get(&(comp_id, pos))),
                    PropMode::CarryAncestor(domain) => self
                        .carry_domains
                        .get(&domain)
                        .and_then(|c| c.carry_ancestor_prop_fills.get(&(comp_id, pos))),
                    PropMode::ActionCaller(_) => return,
                }
                .and_then(|state| {
                    (!state.unconstrained && !state.origins.is_empty())
                        .then(|| state.origins.clone())
                });
                match fill_snapshot {
                    Some(origins) => {
                        let mut combined = AbsVal::empty();
                        for origin in origins {
                            if !self.charge_step(1) {
                                return;
                            }
                            let param_env = match origin.for_region {
                                Some(region_id) => ParamEnv::ForRegion(region_id),
                                None => ParamEnv::None,
                            };
                            let eval_mode = match mode {
                                PropMode::Normal if origin.from_ancestor => PropMode::Ancestor,
                                PropMode::Carry(domain) if origin.from_ancestor => {
                                    PropMode::CarryAncestor(domain)
                                }
                                other => other,
                            };
                            let (val, _) = self.eval_code(
                                uid,
                                origin.code,
                                origin.caller,
                                eval_mode,
                                param_env,
                            );
                            combined.join_from(&val);
                        }
                        self.update_node(uid, node, &combined);
                    }
                    None => {
                        let fb = fallback(self);
                        self.update_node(uid, node, &fb);
                    }
                }
            }
            EvalUnit::ForItem(region_id, mode)
            | EvalUnit::BindingForItem(_, region_id, mode) => {
                let excl_id = match unit {
                    EvalUnit::BindingForItem(id, ..) => Some(id),
                    _ => None,
                };
                let node = match excl_id {
                    Some(id) => Node::BindingForItem(id, region_id, mode),
                    None => Node::ForItem(region_id, mode),
                };
                let Some(region) = self.t.regions.get(region_id.index()) else {
                    self.update_node(uid, node, &AbsVal::dynamic());
                    return;
                };
                let Some(subject) = region.subject else {
                    self.update_node(uid, node, &AbsVal::dynamic());
                    return;
                };
                let prev_filter = self.active_excluded_arms_id;
                self.active_excluded_arms_id = excl_id;
                let (list_val, _) =
                    self.eval_code(uid, subject, Some(region.component), mode, ParamEnv::None);
                self.active_excluded_arms_id = prev_filter;
                self.update_node(uid, node, &list_val.project_element());
            }
            EvalUnit::CarryOwn(comp_id, pos) => {
                let carried = self.read_node(
                    uid,
                    Node::Own(comp_id, pos, PropMode::Carry(CarryDomain::Display)),
                );
                self.update_node(uid, Node::Own(comp_id, pos, PropMode::Normal), &carried);
            }
            EvalUnit::CarryActionOwn(comp_id, pos, scope, domain) => {
                let carried =
                    self.read_node(uid, Node::Own(comp_id, pos, PropMode::Carry(domain)));
                self.update_node(
                    uid,
                    Node::Own(comp_id, pos, PropMode::ActionCaller(scope)),
                    &carried,
                );
            }
            EvalUnit::CarryBindingActionOwn(excl_id, comp_id, pos, scope, domain) => {
                let carried =
                    self.read_node(uid, Node::Own(comp_id, pos, PropMode::Carry(domain)));
                self.update_node(
                    uid,
                    Node::BindingOwn(excl_id, comp_id, pos, PropMode::ActionCaller(scope)),
                    &carried,
                );
            }
            EvalUnit::BindingProp(excl_id, comp_id, pos, mode) => {
                let node = Node::BindingProp(excl_id, comp_id, pos, mode);
                let fallback = |this: &mut Self| -> AbsVal {
                    match this
                        .t
                        .props_of(comp_id)
                        .and_then(|rows| rows.get(usize::from(pos)))
                        .map(|row| row.ty)
                    {
                        Some(PropType::Value(ty)) => (*this.abs_from_type(ty)).clone(),
                        Some(PropType::Action(_)) => AbsVal::empty(),
                        None => AbsVal::dynamic(),
                    }
                };
                if let PropMode::ActionCaller(scope) = mode {
                    if self.dynamic_artboard_targets.contains(&comp_id) {
                        let fb = fallback(self);
                        self.update_node(uid, node, &fb);
                        return;
                    }
                    let (unconstrained, origin_len) =
                        match self.action_caller_fills.get(&(comp_id, scope, pos)) {
                            Some(state) => (state.unconstrained, state.origins.len()),
                            None => (false, 0),
                        };
                    if unconstrained {
                        let fb = fallback(self);
                        self.update_node(uid, node, &fb);
                        return;
                    }
                    if origin_len > 0 && !self.charge_step(origin_len) {
                        return;
                    }
                    let excluded_for_comp = self
                        .excluded_arms_pool
                        .get(excl_id)
                        .and_then(|m| m.get(&comp_id));
                    let filtered: Vec<(PropOrigin, PropMode)> = self
                        .action_caller_fills
                        .get(&(comp_id, scope, pos))
                        .map(|state| {
                            state
                                .origins
                                .iter()
                                .filter(|(origin, _)| {
                                    !origin.source_arm.is_some_and(|arm| {
                                        excluded_for_comp.is_some_and(|set| set.contains(&arm))
                                    })
                                })
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut combined = AbsVal::empty();
                    for (origin, origin_mode) in filtered {
                        if !self.charge_step(1) {
                            return;
                        }
                        let param_env = match origin.for_region {
                            Some(region_id) => ParamEnv::ForRegion(region_id),
                            None => ParamEnv::None,
                        };
                        let keep_filter = matches!(origin_mode, PropMode::ActionCaller(_))
                            || origin.caller.is_some_and(|caller| {
                                self.excluded_arms_pool
                                    .get(excl_id)
                                    .is_some_and(|m| m.contains_key(&caller))
                            });
                        let prev_filter = self.active_excluded_arms_id;
                        self.active_excluded_arms_id = keep_filter.then_some(excl_id);
                        let (val, _) = self.eval_code(
                            uid,
                            origin.code,
                            origin.caller,
                            origin_mode,
                            param_env,
                        );
                        self.active_excluded_arms_id = prev_filter;
                        combined.join_from(&val);
                    }
                    self.update_node(uid, node, &combined);
                    return;
                }
                let cache_key = (excl_id, comp_id, pos, mode);
                let cacheable = matches!(mode, PropMode::Normal | PropMode::Ancestor);
                let filtered_origins = if cacheable
                    && let Some(cached) = self.filtered_prop_origins.get(&cache_key).cloned()
                {
                    Some(cached)
                } else {
                    let origin_len = match mode {
                        PropMode::Normal => self.prop_fills.get(&(comp_id, pos)),
                        PropMode::Ancestor => self.ancestor_prop_fills.get(&(comp_id, pos)),
                        PropMode::Carry(domain) => self
                            .carry_domains
                            .get(&domain)
                            .and_then(|c| c.carry_prop_fills.get(&(comp_id, pos))),
                        PropMode::CarryAncestor(domain) => self
                            .carry_domains
                            .get(&domain)
                            .and_then(|c| c.carry_ancestor_prop_fills.get(&(comp_id, pos))),
                        PropMode::ActionCaller(_) => return,
                    }
                    .and_then(|state| {
                        (!state.unconstrained && !state.origins.is_empty())
                            .then_some(state.origins.len())
                    });
                    if let Some(len) = origin_len {
                        // Charge the full origin scan upfront BEFORE filtering
                        // or cloning so many excluded placements can never
                        // bypass the analyzer work budget.
                        if !self.charge_step(len) {
                            return;
                        }
                        let excluded_for_comp = self
                            .excluded_arms_pool
                            .get(excl_id)
                            .and_then(|m| m.get(&comp_id));
                        let state_opt = match mode {
                            PropMode::Normal => self.prop_fills.get(&(comp_id, pos)),
                            PropMode::Ancestor => self.ancestor_prop_fills.get(&(comp_id, pos)),
                            PropMode::Carry(domain) => self
                                .carry_domains
                                .get(&domain)
                                .and_then(|c| c.carry_prop_fills.get(&(comp_id, pos))),
                            PropMode::CarryAncestor(domain) => self
                                .carry_domains
                                .get(&domain)
                                .and_then(|c| c.carry_ancestor_prop_fills.get(&(comp_id, pos))),
                            PropMode::ActionCaller(_) => return,
                        };
                        let filtered: Vec<PropOrigin> = state_opt
                            .map(|state| {
                                state
                                    .origins
                                    .iter()
                                    .filter(|origin| {
                                        !origin.source_arm.is_some_and(|arm| {
                                            excluded_for_comp.is_some_and(|set| set.contains(&arm))
                                        })
                                    })
                                    .cloned()
                                    .collect()
                            })
                            .unwrap_or_default();
                        if cacheable {
                            self.filtered_prop_origins.insert(cache_key, filtered.clone());
                        }
                        Some(filtered)
                    } else {
                        None
                    }
                };
                match filtered_origins {
                    Some(origins) => {
                        let mut combined = AbsVal::empty();
                        for origin in origins {
                            if !self.charge_step(1) {
                                return;
                            }
                            let param_env = match origin.for_region {
                                Some(region_id) => ParamEnv::ForRegion(region_id),
                                None => ParamEnv::None,
                            };
                            let eval_mode = match mode {
                                PropMode::Normal if origin.from_ancestor => PropMode::Ancestor,
                                PropMode::Carry(domain) if origin.from_ancestor => {
                                    PropMode::CarryAncestor(domain)
                                }
                                other => other,
                            };
                            let next_filter = origin.caller.and_then(|caller| {
                                self.excluded_arms_pool
                                    .get(excl_id)
                                    .is_some_and(|m| m.contains_key(&caller))
                                    .then_some(excl_id)
                            });
                            let prev_filter = self.active_excluded_arms_id;
                            self.active_excluded_arms_id = next_filter;
                            let (val, _) = self.eval_code(
                                uid,
                                origin.code,
                                origin.caller,
                                eval_mode,
                                param_env,
                            );
                            self.active_excluded_arms_id = prev_filter;
                            combined.join_from(&val);
                        }
                        self.update_node(uid, node, &combined);
                    }
                    None => {
                        let fb = fallback(self);
                        self.update_node(uid, node, &fb);
                    }
                }
            }
            EvalUnit::Binding(binding_idx) => {
                let Some((comp_id, code, from_ancestor, for_region, excl_id)) = self
                    .bindings
                    .get(binding_idx)
                    .map(|b| {
                        (
                            b.component,
                            b.code,
                            b.from_ancestor,
                            b.for_region,
                            b.excluded_arms_id,
                        )
                    })
                else {
                    return;
                };
                let mode = if from_ancestor {
                    PropMode::Ancestor
                } else {
                    PropMode::Normal
                };
                let param_env = for_region.map_or(ParamEnv::None, ParamEnv::ForRegion);
                let prev_filter = self.active_excluded_arms_id;
                self.active_excluded_arms_id = (excl_id != 0).then_some(excl_id);
                let (val, _) = self.eval_code(uid, code, Some(comp_id), mode, param_env);
                self.active_excluded_arms_id = prev_filter;
                if let Some(res) = self.binding_results.get_mut(binding_idx) {
                    res.join_from(&val);
                }
            }
        }
    }

    fn eval_code(
        &mut self,
        consumer: usize,
        code: Code,
        scope: Option<ComponentId>,
        mode: PropMode,
        param_env: ParamEnv,
    ) -> (AbsVal, BTreeMap<Node, Rc<AbsVal>>) {
        let Some(body) = self.t.body(code) else {
            return (AbsVal::dynamic(), BTreeMap::new());
        };
        if body.is_empty() {
            return (AbsVal::empty(), BTreeMap::new());
        }
        let locals = vec![Rc::clone(&self.empty_abs); usize::from(code.locals)];
        let mut stores: BTreeMap<Node, Rc<AbsVal>> = BTreeMap::new();
        let (val, _, ok) = self.eval_block(
            consumer,
            body,
            0,
            body.len(),
            locals,
            scope,
            mode,
            param_env,
            0,
            false,
            &mut stores,
        );
        if ok {
            (val, stores)
        } else {
            (AbsVal::dynamic(), stores)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_block(
        &mut self,
        consumer: usize,
        body: &[Instr],
        lo: usize,
        hi: usize,
        initial_locals: Vec<Rc<AbsVal>>,
        scope: Option<ComponentId>,
        mode: PropMode,
        param_env: ParamEnv,
        nesting: u32,
        is_region: bool,
        stores: &mut BTreeMap<Node, Rc<AbsVal>>,
    ) -> (AbsVal, Option<Vec<Rc<AbsVal>>>, bool) {
        if lo >= hi || hi > body.len() || nesting > MAX_NESTING {
            return (AbsVal::dynamic(), None, false);
        }
        let mut states: BTreeMap<usize, BlockState> = BTreeMap::new();
        states.insert(
            lo,
            BlockState {
                stack: Vec::new(),
                locals: initial_locals,
            },
        );
        let mut returned = AbsVal::empty();
        let mut exit_locals: Option<Vec<Rc<AbsVal>>> = None;

        while let Some((pc, mut state)) = states.pop_first() {
            if !self.charge_step(1) {
                return (AbsVal::dynamic(), None, false);
            }
            let Some(&instr) = body.get(pc) else {
                return (AbsVal::dynamic(), None, false);
            };
            let next = pc.saturating_add(1);

            let mut propagate =
                |target: usize, st: BlockState, work_steps: &mut usize, media_work: &mut usize| -> bool {
                    if target <= pc || target >= hi {
                        return false;
                    }
                    match states.entry(target) {
                        std::collections::btree_map::Entry::Vacant(slot) => {
                            slot.insert(st);
                            true
                        }
                        std::collections::btree_map::Entry::Occupied(mut slot) => {
                            slot.get_mut().join_from(&st, work_steps, media_work)
                        }
                    }
                };

            match instr {
                Instr::Return => {
                    if is_region {
                        return (AbsVal::dynamic(), None, false);
                    }
                    let Some(val) = state.stack.pop() else {
                        return (AbsVal::dynamic(), None, false);
                    };
                    self.media_work = self.media_work.saturating_add(val.string_count());
                    if self.budget_exhausted() {
                        return (AbsVal::dynamic(), None, false);
                    }
                    returned.join_from(&val);
                    match &mut exit_locals {
                        None => exit_locals = Some(state.locals),
                        Some(acc) => {
                            if !self.charge_step(acc.len().max(1)) {
                                return (AbsVal::dynamic(), None, false);
                            }
                            for (dst, src) in acc.iter_mut().zip(state.locals.iter()) {
                                let _ = join_rc_abs(
                                    dst,
                                    src,
                                    &mut self.work_steps,
                                    &mut self.media_work,
                                );
                            }
                            if self.budget_exhausted() {
                                return (AbsVal::dynamic(), None, false);
                            }
                        }
                    }
                }
                Instr::EndRegion => {
                    if !is_region {
                        return (AbsVal::dynamic(), None, false);
                    }
                    let Some(val) = state.stack.pop() else {
                        return (AbsVal::dynamic(), None, false);
                    };
                    self.media_work = self.media_work.saturating_add(val.string_count());
                    if self.budget_exhausted() {
                        return (AbsVal::dynamic(), None, false);
                    }
                    returned.join_from(&val);
                    match &mut exit_locals {
                        None => exit_locals = Some(state.locals),
                        Some(acc) => {
                            if !self.charge_step(acc.len().max(1)) {
                                return (AbsVal::dynamic(), None, false);
                            }
                            for (dst, src) in acc.iter_mut().zip(state.locals.iter()) {
                                let _ = join_rc_abs(
                                    dst,
                                    src,
                                    &mut self.work_steps,
                                    &mut self.media_work,
                                );
                            }
                            if self.budget_exhausted() {
                                return (AbsVal::dynamic(), None, false);
                            }
                        }
                    }
                }
                Instr::Jump(target) => {
                    if !propagate(target as usize, state, &mut self.work_steps, &mut self.media_work)
                        || self.budget_exhausted()
                    {
                        return (AbsVal::dynamic(), None, false);
                    }
                }
                Instr::JumpIfFalse(target) => {
                    if state.stack.pop().is_none() {
                        return (AbsVal::dynamic(), None, false);
                    }
                    let branch_slots = state.stack.len().saturating_add(state.locals.len()).max(1);
                    if !self.charge_step(branch_slots) {
                        return (AbsVal::dynamic(), None, false);
                    }
                    let jump_state = state.clone();
                    if !propagate(
                        target as usize,
                        jump_state,
                        &mut self.work_steps,
                        &mut self.media_work,
                    ) || !propagate(next, state, &mut self.work_steps, &mut self.media_work)
                        || self.budget_exhausted()
                    {
                        return (AbsVal::dynamic(), None, false);
                    }
                }
                Instr::JumpIfNone(target) => {
                    let Some(opt_val) = state.stack.pop() else {
                        return (AbsVal::dynamic(), None, false);
                    };
                    let branch_slots = state.stack.len().saturating_add(state.locals.len()).max(1);
                    if !self.charge_step(branch_slots) {
                        return (AbsVal::dynamic(), None, false);
                    }
                    let jump_state = state.clone();
                    let (unwrapped, copied) = opt_val.project_some_rc(&self.empty_abs);
                    if copied {
                        self.media_work = self.media_work.saturating_add(unwrapped.string_count());
                        if self.budget_exhausted() {
                            return (AbsVal::dynamic(), None, false);
                        }
                    }
                    state.stack.push(unwrapped);
                    if !propagate(
                        target as usize,
                        jump_state,
                        &mut self.work_steps,
                        &mut self.media_work,
                    ) || !propagate(next, state, &mut self.work_steps, &mut self.media_work)
                        || self.budget_exhausted()
                    {
                        return (AbsVal::dynamic(), None, false);
                    }
                }
                Instr::Map { item, len } | Instr::Filter { item, len } => {
                    let is_filter = matches!(instr, Instr::Filter { .. });
                    let Some(list_val) = state.stack.pop() else {
                        return (AbsVal::dynamic(), None, false);
                    };
                    let Some(region_end) = next.checked_add(len as usize) else {
                        return (AbsVal::dynamic(), None, false);
                    };
                    let item_idx = usize::from(item);
                    if len == 0 || region_end >= hi || item_idx >= state.locals.len() {
                        return (AbsVal::dynamic(), None, false);
                    }
                    let (elem_val, copied) = list_val.project_element_rc(&self.empty_abs);
                    if copied {
                        self.media_work = self.media_work.saturating_add(elem_val.string_count());
                        if self.budget_exhausted() {
                            return (AbsVal::dynamic(), None, false);
                        }
                    }
                    // `Map` and `Filter` regions share the enclosing `locals`
                    // array across iterations and retain writes to non-item
                    // locals after the region finishes. Iterate to a bounded
                    // local fixed point (widening any still-growing local to
                    // `Dynamic`) and join the result back into `state.locals`.
                    if !self.charge_step(state.locals.len().max(1)) {
                        return (AbsVal::dynamic(), None, false);
                    }
                    let mut loop_locals = state.locals.clone();
                    let mut item_exit = Rc::clone(&elem_val);
                    let mut region_val = AbsVal::empty();
                    const MAX_REGION_FIXPOINT_ITERS: usize = 4;
                    let mut widened = false;
                    for iter in 0..=MAX_REGION_FIXPOINT_ITERS {
                        if !self.charge_step(loop_locals.len().max(1)) {
                            return (AbsVal::dynamic(), None, false);
                        }
                        let mut iter_locals = loop_locals.clone();
                        let Some(item_slot) = iter_locals.get_mut(item_idx) else {
                            return (AbsVal::dynamic(), None, false);
                        };
                        *item_slot = Rc::clone(&elem_val);
                        let (iter_val, iter_exit_locals, region_ok) = self.eval_block(
                            consumer,
                            body,
                            next,
                            region_end,
                            iter_locals,
                            scope,
                            mode,
                            param_env,
                            nesting.saturating_add(1),
                            true,
                            stores,
                        );
                        if !region_ok {
                            return (AbsVal::dynamic(), None, false);
                        }
                        region_val.join_from(&iter_val);
                        let mut changed_any = false;
                        if let Some(exits) = iter_exit_locals {
                            for (idx, (dst, src)) in
                                loop_locals.iter_mut().zip(exits.iter()).enumerate()
                            {
                                if idx == item_idx {
                                    let _ = join_rc_abs(
                                        &mut item_exit,
                                        src,
                                        &mut self.work_steps,
                                        &mut self.media_work,
                                    );
                                    continue;
                                }
                                if join_rc_abs(dst, src, &mut self.work_steps, &mut self.media_work)
                                {
                                    changed_any = true;
                                    if iter == MAX_REGION_FIXPOINT_ITERS {
                                        *dst = Rc::clone(&self.dynamic_abs);
                                        widened = true;
                                    }
                                }
                            }
                            if self.budget_exhausted() {
                                return (AbsVal::dynamic(), None, false);
                            }
                        }
                        if !changed_any {
                            break;
                        }
                    }
                    if widened {
                        if let Some(region_slice) = body.get(next..region_end) {
                            for &region_instr in region_slice {
                                if let Instr::SetLocal(local_slot) = region_instr {
                                    let idx = usize::from(local_slot);
                                    if idx != item_idx
                                        && let Some(dst) = loop_locals.get_mut(idx)
                                    {
                                        *dst = Rc::clone(&self.dynamic_abs);
                                    }
                                }
                            }
                        }
                        let mut final_locals = loop_locals.clone();
                        if let Some(item_slot) = final_locals.get_mut(item_idx) {
                            *item_slot = Rc::clone(&elem_val);
                        }
                        let (iter_val, final_exits, region_ok) = self.eval_block(
                            consumer,
                            body,
                            next,
                            region_end,
                            final_locals,
                            scope,
                            mode,
                            param_env,
                            nesting.saturating_add(1),
                            true,
                            stores,
                        );
                        if !region_ok {
                            return (AbsVal::dynamic(), None, false);
                        }
                        region_val.join_from(&iter_val);
                        if let Some(exits) = final_exits {
                            for (idx, (dst, src)) in
                                loop_locals.iter_mut().zip(exits.iter()).enumerate()
                            {
                                if idx == item_idx {
                                    let _ = join_rc_abs(
                                        &mut item_exit,
                                        src,
                                        &mut self.work_steps,
                                        &mut self.media_work,
                                    );
                                } else {
                                    let _ = join_rc_abs(
                                        dst,
                                        src,
                                        &mut self.work_steps,
                                        &mut self.media_work,
                                    );
                                }
                            }
                            if self.budget_exhausted() {
                                return (AbsVal::dynamic(), None, false);
                            }
                        }
                    }
                    for (idx, (dst, src)) in
                        state.locals.iter_mut().zip(loop_locals.iter()).enumerate()
                    {
                        if idx == item_idx {
                            let _ = join_rc_abs(
                                dst,
                                &item_exit,
                                &mut self.work_steps,
                                &mut self.media_work,
                            );
                        } else {
                            let _ = join_rc_abs(
                                dst,
                                src,
                                &mut self.work_steps,
                                &mut self.media_work,
                            );
                        }
                    }
                    if self.budget_exhausted() {
                        return (AbsVal::dynamic(), None, false);
                    }
                    if is_filter {
                        state.stack.push(list_val);
                    } else {
                        let initial = self.remaining_media_budget();
                        let mut rem = initial;
                        let list = AbsVal::list_budgeted(
                            Rc::new(region_val),
                            self.track_default_image,
                            &mut rem,
                        );
                        if !self.charge_media_budget(initial, rem) {
                            return (AbsVal::dynamic(), None, false);
                        }
                        state.stack.push(Rc::new(list));
                    }
                    if !propagate(
                        region_end,
                        state,
                        &mut self.work_steps,
                        &mut self.media_work,
                    ) || self.budget_exhausted()
                    {
                        return (AbsVal::dynamic(), None, false);
                    }
                }
                _ => {
                    if !self.step_plain_instr(
                        consumer,
                        instr,
                        &mut state,
                        scope,
                        mode,
                        param_env,
                        stores,
                    ) {
                        return (AbsVal::dynamic(), None, false);
                    }
                    if !propagate(next, state, &mut self.work_steps, &mut self.media_work)
                        || self.budget_exhausted()
                    {
                        return (AbsVal::dynamic(), None, false);
                    }
                }
            }
        }

        (returned, exit_locals, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn step_plain_instr(
        &mut self,
        consumer: usize,
        instr: Instr,
        state: &mut BlockState,
        scope: Option<ComponentId>,
        mode: PropMode,
        param_env: ParamEnv,
        stores: &mut BTreeMap<Node, Rc<AbsVal>>,
    ) -> bool {
        match instr {
            Instr::Number(n) => {
                let val = if self.has_numeric_media_name {
                    crate::value::Number::new(n)
                        .map(crate::value::Number::text)
                        .filter(|s| s.len() <= self.max_media_name_len)
                        .and_then(|s| self.media_id_by_name.get(s.as_str()).copied())
                        .map_or_else(
                            || Rc::clone(&self.omit_image_abs),
                            |id| {
                                Rc::new(AbsVal::single_media(
                                    id,
                                    false,
                                    self.track_default_image,
                                ))
                            },
                        )
                } else {
                    Rc::clone(&self.omit_image_abs)
                };
                state.stack.push(val);
            }
            Instr::SinceFact(_) => {
                state.stack.push(if self.has_numeric_media_name {
                    Rc::clone(&self.dynamic_abs)
                } else {
                    Rc::clone(&self.omit_image_abs)
                });
            }
            // Non-text primitives (0 pops, 1 push).
            Instr::Bool(_)
            | Instr::None
            | Instr::Duration(_)
            | Instr::Moment(_)
            | Instr::Now
            | Instr::Here
            | Instr::Clear
            | Instr::MutationPending(_)
            | Instr::MutationFailed(_)
            | Instr::ReadPending(_)
            | Instr::ReadFailed(_)
            | Instr::ReadCurrent(_)
            | Instr::Router(RouterOp::New) => {
                state.stack.push(Rc::clone(&self.omit_image_abs));
            }

            Instr::Text(str_id) => {
                let val = match self.lookup_str_media(str_id) {
                    StrMediaLookup::EmptyStr => Rc::clone(&self.clear_image_abs),
                    StrMediaLookup::Media(id) => {
                        let is_pic = self.is_picture_media_id(id);
                        Rc::new(AbsVal::single_media(id, is_pic, self.track_default_image))
                    }
                    StrMediaLookup::Other => Rc::clone(&self.omit_image_abs),
                };
                state.stack.push(val);
            }

            Instr::Const(data_id) => {
                let val = if let Some(Some(cached)) = self.const_abs_cache.get(data_id.index()) {
                    let cached = Rc::clone(cached);
                    if !self.charge_step(cached.node_count().max(1)) {
                        return false;
                    }
                    cached
                } else if let Some(v) = self.t.data.get(data_id.index()) {
                    let computed = Rc::new(self.eval_abs_value(v));
                    if self.budget_exhausted() {
                        return false;
                    }
                    if let Some(slot) = self.const_abs_cache.get_mut(data_id.index()) {
                        *slot = Some(Rc::clone(&computed));
                    }
                    computed
                } else {
                    Rc::clone(&self.dynamic_abs)
                };
                state.stack.push(val);
            }

            Instr::Slot(slot_id) => {
                let val = self.read_node(consumer, Node::Slot(slot_id));
                state.stack.push(Rc::new(val));
            }
            Instr::Derive(derive_id) => {
                let val = self.read_node(consumer, Node::Derive(derive_id));
                state.stack.push(Rc::new(val));
            }
            Instr::Own(pos) => {
                let val = match scope {
                    Some(comp_id) => {
                        let use_filtered = self.active_excluded_arms_id.is_some_and(|excl_id| {
                            matches!(mode, PropMode::ActionCaller(_))
                                || (matches!(mode, PropMode::Normal | PropMode::Ancestor)
                                    && self
                                        .excluded_arms_pool
                                        .get(excl_id)
                                        .is_some_and(|m| m.contains_key(&comp_id))
                                    && !self
                                        .carry_domains
                                        .get(&CarryDomain::Display)
                                        .is_some_and(|c| c.carried_subtrees.contains(&comp_id)))
                        });
                        let node = if use_filtered
                            && let Some(excl_id) = self.active_excluded_arms_id
                        {
                            Node::BindingOwn(excl_id, comp_id, pos, mode)
                        } else {
                            Node::Own(comp_id, pos, mode)
                        };
                        Rc::new(self.read_node(consumer, node))
                    }
                    None => Rc::clone(&self.dynamic_abs),
                };
                state.stack.push(val);
            }
            Instr::Prop(pos) => {
                let val = match scope {
                    Some(comp_id) => {
                        let node = if let Some(excl_id) = self.active_excluded_arms_id
                            && (matches!(mode, PropMode::ActionCaller(_))
                                || self
                                    .excluded_arms_pool
                                    .get(excl_id)
                                    .is_some_and(|m| m.contains_key(&comp_id)))
                        {
                            Node::BindingProp(excl_id, comp_id, pos, mode)
                        } else {
                            Node::Prop(comp_id, pos, mode)
                        };
                        Rc::new(self.read_node(consumer, node))
                    }
                    None => Rc::clone(&self.dynamic_abs),
                };
                state.stack.push(val);
            }
            Instr::Local(idx) => {
                let Some(val) = state.locals.get(usize::from(idx)).cloned() else {
                    return false;
                };
                state.stack.push(val);
            }
            Instr::SetLocal(idx) => {
                let Some(val) = state.stack.pop() else {
                    return false;
                };
                let Some(slot) = state.locals.get_mut(usize::from(idx)) else {
                    return false;
                };
                *slot = val;
            }
            Instr::Param(idx) => {
                let val = match param_env {
                    ParamEnv::ForRegion(region_id) => match idx {
                        0 => {
                            let node = match self.active_excluded_arms_id {
                                Some(excl_id) => Node::BindingForItem(excl_id, region_id, mode),
                                None => Node::ForItem(region_id, mode),
                            };
                            Rc::new(self.read_node(consumer, node))
                        }
                        1 => {
                            if self.has_numeric_media_name {
                                Rc::clone(&self.dynamic_abs)
                            } else {
                                Rc::clone(&self.omit_image_abs)
                            }
                        }
                        _ => Rc::clone(&self.dynamic_abs),
                    },
                    ParamEnv::Shape(params_ty) => match self
                        .t
                        .fields_of(params_ty)
                        .and_then(|fields| fields.get(usize::from(idx)))
                    {
                        Some(field) => {
                            let val = self.abs_from_type(field.ty);
                            if self.budget_exhausted() {
                                return false;
                            }
                            val
                        }
                        None => Rc::clone(&self.dynamic_abs),
                    },
                    ParamEnv::RootAction(action_id) => {
                        Rc::new(self.read_node(consumer, Node::RootActionParam(action_id, idx)))
                    }
                    ParamEnv::CompAction(comp_id, action_id) => {
                        let node = if let Some(excl_id) = self.active_excluded_arms_id
                            && (matches!(mode, PropMode::ActionCaller(_))
                                || self
                                    .excluded_arms_pool
                                    .get(excl_id)
                                    .is_some_and(|m| m.contains_key(&comp_id)))
                        {
                            Node::BindingCompActionParam(excl_id, comp_id, action_id, idx, mode)
                        } else {
                            Node::CompActionParam(comp_id, action_id, idx, mode)
                        };
                        Rc::new(self.read_node(consumer, node))
                    }
                    ParamEnv::None => Rc::clone(&self.dynamic_abs),
                };
                state.stack.push(val);
            }

            Instr::Mutation(id) => {
                let inner = match self.t.mutations.get(id.index()) {
                    Some(row) => {
                        let val = self.abs_from_type(row.ty);
                        if self.budget_exhausted() {
                            return false;
                        }
                        val
                    }
                    None => Rc::clone(&self.dynamic_abs),
                };
                let Some(wrapped) = self.wrap_some(inner) else {
                    return false;
                };
                state.stack.push(wrapped);
            }
            Instr::MutationFailure { ty, .. } | Instr::ReadFailure { ty, .. } => {
                let inner = self.abs_from_type(ty);
                if self.budget_exhausted() {
                    return false;
                }
                let Some(wrapped) = self.wrap_some(inner) else {
                    return false;
                };
                state.stack.push(wrapped);
            }
            Instr::ReadValue(id) => {
                let inner = match self.t.read_answer(id) {
                    Some(ty) => {
                        let val = self.abs_from_type(ty);
                        if self.budget_exhausted() {
                            return false;
                        }
                        val
                    }
                    None => Rc::clone(&self.dynamic_abs),
                };
                let Some(wrapped) = self.wrap_some(inner) else {
                    return false;
                };
                state.stack.push(wrapped);
            }
            Instr::Resource(id) => {
                let inner = match self.t.resources.get(id.index()) {
                    Some(row) => {
                        let val = self.abs_from_type(row.ty);
                        if self.budget_exhausted() {
                            return false;
                        }
                        val
                    }
                    None => Rc::clone(&self.dynamic_abs),
                };
                let Some(wrapped) = self.wrap_some(inner) else {
                    return false;
                };
                state.stack.push(wrapped);
            }
            Instr::ResourceState { ty, .. } => {
                let val = self.abs_from_type(ty);
                if self.budget_exhausted() {
                    return false;
                }
                state.stack.push(val);
            }
            Instr::Fact(id) => {
                let val = match self.t.facts.get(id.index()) {
                    Some(row) => {
                        let val = self.abs_from_type(row.ty);
                        if self.budget_exhausted() {
                            return false;
                        }
                        val
                    }
                    None => Rc::clone(&self.dynamic_abs),
                };
                state.stack.push(val);
            }
            Instr::Env(field) => {
                state.stack.push(if field.is_text() || self.has_numeric_media_name {
                    Rc::clone(&self.dynamic_abs)
                } else {
                    Rc::clone(&self.omit_image_abs)
                });
            }

            Instr::Record(count) => {
                let n = usize::from(count);
                let Some(split_at) = state.stack.len().checked_sub(n) else {
                    return false;
                };
                let raw_fields = state.stack.split_off(split_at);
                if !self.charge_step(raw_fields.len().max(1)) {
                    return false;
                }
                let initial = self.remaining_media_budget();
                let mut rem = initial;
                let rec =
                    AbsVal::record_budgeted(raw_fields, self.track_default_image, &mut rem);
                if !self.charge_media_budget(initial, rem) {
                    return false;
                }
                state.stack.push(Rc::new(rec));
            }
            Instr::List(count) => {
                let n = usize::from(count);
                let Some(split_at) = state.stack.len().checked_sub(n) else {
                    return false;
                };
                let items = state.stack.split_off(split_at);
                let mut elem = AbsVal::empty();
                for item in &items {
                    self.media_work = self.media_work.saturating_add(item.string_count());
                    if self.budget_exhausted() {
                        return false;
                    }
                    let initial = self.remaining_media_budget();
                    let mut rem = initial;
                    elem.join_from_budgeted(item, &mut rem);
                    if !self.charge_media_budget(initial, rem) {
                        return false;
                    }
                }
                let initial = self.remaining_media_budget();
                let mut rem = initial;
                let list =
                    AbsVal::list_budgeted(Rc::new(elem), self.track_default_image, &mut rem);
                if !self.charge_media_budget(initial, rem) {
                    return false;
                }
                state.stack.push(Rc::new(list));
            }
            Instr::Some => {
                let Some(inner) = state.stack.pop() else {
                    return false;
                };
                let Some(wrapped) = self.wrap_some(inner) else {
                    return false;
                };
                state.stack.push(wrapped);
            }
            Instr::Unwrap => {
                let Some(opt_val) = state.stack.pop() else {
                    return false;
                };
                let (unwrapped, copied) = opt_val.project_some_rc(&self.empty_abs);
                if copied {
                    self.media_work = self.media_work.saturating_add(unwrapped.string_count());
                    if self.budget_exhausted() {
                        return false;
                    }
                }
                state.stack.push(unwrapped);
            }
            Instr::Field(idx) => {
                let Some(record) = state.stack.pop() else {
                    return false;
                };
                let (projected, copied) = record.project_field_rc(
                    usize::from(idx),
                    &self.empty_abs,
                    &self.omit_image_abs,
                );
                if copied {
                    self.media_work = self.media_work.saturating_add(projected.string_count());
                    if self.budget_exhausted() {
                        return false;
                    }
                }
                state.stack.push(projected);
            }
            Instr::Item => {
                // `nux-machine::eval` pops `index` first, then `list`, and
                // pushes `Value::Some(item)` or `Value::None`.
                if state.stack.pop().is_none() {
                    return false;
                }
                let Some(list) = state.stack.pop() else {
                    return false;
                };
                let (projected, copied) = list.project_element_rc(&self.empty_abs);
                if copied {
                    self.media_work = self.media_work.saturating_add(projected.string_count());
                    if self.budget_exhausted() {
                        return false;
                    }
                }
                let Some(wrapped) = self.wrap_some(projected) else {
                    return false;
                };
                state.stack.push(wrapped);
            }

            Instr::Negate
            | Instr::Since
            | Instr::Router(RouterOp::Depth | RouterOp::EntryId) => {
                if state.stack.pop().is_none() {
                    return false;
                }
                state.stack.push(if self.has_numeric_media_name {
                    Rc::clone(&self.dynamic_abs)
                } else {
                    Rc::clone(&self.omit_image_abs)
                });
            }
            Instr::Valid(_)
            | Instr::Not
            | Instr::Router(RouterOp::Back | RouterOp::Empty | RouterOp::Top) => {
                if state.stack.pop().is_none() {
                    return false;
                }
                state.stack.push(Rc::clone(&self.omit_image_abs));
            }
            Instr::Problem(_)
            | Instr::Router(RouterOp::EntryRoute | RouterOp::EntryParam(_) | RouterOp::Query(_)) => {
                if state.stack.pop().is_none() {
                    return false;
                }
                state.stack.push(Rc::clone(&self.dynamic_abs));
            }
            Instr::Router(RouterOp::Path { count, .. }) => {
                let n = usize::from(count);
                let Some(new_len) = state.stack.len().checked_sub(n) else {
                    return false;
                };
                state.stack.truncate(new_len);
                state.stack.push(Rc::clone(&self.omit_image_abs));
            }
            Instr::Router(RouterOp::Push | RouterOp::Replace | RouterOp::Go | RouterOp::Open) => {
                let Some(new_len) = state.stack.len().checked_sub(2) else {
                    return false;
                };
                state.stack.truncate(new_len);
                state.stack.push(Rc::clone(&self.omit_image_abs));
            }

            Instr::Add
            | Instr::Subtract
            | Instr::Multiply
            | Instr::Divide
            | Instr::Remainder => {
                let Some(new_len) = state.stack.len().checked_sub(2) else {
                    return false;
                };
                state.stack.truncate(new_len);
                state.stack.push(if self.has_numeric_media_name {
                    Rc::clone(&self.dynamic_abs)
                } else {
                    Rc::clone(&self.omit_image_abs)
                });
            }
            Instr::Equal
            | Instr::NotEqual
            | Instr::Less
            | Instr::LessOrEqual
            | Instr::Greater
            | Instr::GreaterOrEqual => {
                let Some(new_len) = state.stack.len().checked_sub(2) else {
                    return false;
                };
                state.stack.truncate(new_len);
                state.stack.push(Rc::clone(&self.omit_image_abs));
            }
            Instr::Concat => {
                let Some(new_len) = state.stack.len().checked_sub(2) else {
                    return false;
                };
                state.stack.truncate(new_len);
                state.stack.push(Rc::clone(&self.dynamic_abs));
            }

            Instr::Call(builtin_num) => {
                let Some(builtin) = Builtin::from_number(builtin_num) else {
                    return false;
                };
                let arity = builtin.arity() as usize;
                let Some(new_len) = state.stack.len().checked_sub(arity) else {
                    return false;
                };
                state.stack.truncate(new_len);
                let out = match builtin {
                    Builtin::Length | Builtin::Abs => {
                        if self.has_numeric_media_name {
                            Rc::clone(&self.dynamic_abs)
                        } else {
                            Rc::clone(&self.omit_image_abs)
                        }
                    }
                    Builtin::NumberText => Rc::clone(&self.dynamic_abs),
                };
                state.stack.push(out);
            }

            Instr::StoreSlot(slot_id) => {
                let Some(val) = state.stack.pop() else {
                    return false;
                };
                if !record_store(
                    stores,
                    Node::Slot(slot_id),
                    val,
                    &mut self.work_steps,
                    &mut self.media_work,
                ) {
                    return false;
                }
            }
            Instr::StoreOwn(pos) => {
                let Some(val) = state.stack.pop() else {
                    return false;
                };
                if let Some(comp_id) = scope
                    && !record_store(
                        stores,
                        Node::Own(comp_id, pos, mode),
                        val,
                        &mut self.work_steps,
                        &mut self.media_work,
                    )
                {
                    return false;
                }
            }

            Instr::CallProp(prop_pos) => {
                let Some(arg_record) = state.stack.pop() else {
                    return false;
                };
                if let Some(comp_id) = scope
                    && !record_store(
                        stores,
                        Node::ActionPropCall(comp_id, prop_pos, mode),
                        arg_record,
                        &mut self.work_steps,
                        &mut self.media_work,
                    )
                {
                    return false;
                }
            }

            Instr::Dismiss
            | Instr::Send(_)
            | Instr::SendInto { .. }
            | Instr::Answer => {
                if state.stack.pop().is_none() {
                    return false;
                }
            }

            Instr::Go { .. }
            | Instr::Back
            | Instr::Exit
            | Instr::Fire { .. }
            | Instr::ClearMutation(_)
            | Instr::Refresh(_) => {}

            Instr::Jump(_)
            | Instr::JumpIfFalse(_)
            | Instr::JumpIfNone(_)
            | Instr::Return
            | Instr::Map { .. }
            | Instr::Filter { .. }
            | Instr::EndRegion => return false,
        }
        true
    }

    fn wrap_some(&mut self, inner: Rc<AbsVal>) -> Option<Rc<AbsVal>> {
        let initial = self.remaining_media_budget();
        let mut rem = initial;
        let opt = AbsVal::some_budgeted(inner, self.track_default_image, &mut rem);
        if !self.charge_media_budget(initial, rem) {
            return None;
        }
        Some(Rc::new(opt))
    }

    fn abs_from_value(
        &mut self,
        val: &Value,
        depth: usize,
        walk_depth: usize,
        steps: &mut u32,
        step_limit: u32,
    ) -> AbsVal {
        *steps = steps.saturating_add(1);
        if *steps > step_limit || walk_depth > MAX_VALUE_DEPTH as usize {
            return AbsVal::dynamic();
        }
        let next_walk = walk_depth.saturating_add(1);
        match val {
            Value::Text(text) => {
                if text.is_empty() {
                    (*self.clear_image_abs).clone()
                } else if text.len() > self.max_media_name_len {
                    (*self.omit_image_abs).clone()
                } else {
                    self.media_id_by_name.get(text.as_str()).copied().map_or_else(
                        || (*self.omit_image_abs).clone(),
                        |id| {
                            let is_pic = self.is_picture_media_id(id);
                            AbsVal::single_media(id, is_pic, self.track_default_image)
                        },
                    )
                }
            }
            Value::Some(inner) => {
                let next_depth = depth.saturating_add(1);
                let inner_abs =
                    self.abs_from_value(inner.as_ref(), next_depth, next_walk, steps, step_limit);
                let initial = self.remaining_media_budget();
                let mut rem = initial;
                let out = if depth >= MAX_ABS_DEPTH {
                    let mut flat = inner_abs.flatten_budgeted(&mut rem);
                    if self.track_default_image {
                        flat.may_omit_image = true;
                    }
                    flat
                } else {
                    AbsVal::some_budgeted(Rc::new(inner_abs), self.track_default_image, &mut rem)
                };
                if !self.charge_media_budget(initial, rem) || *steps > step_limit {
                    return AbsVal::dynamic();
                }
                out
            }
            Value::Record(items) => {
                let next_depth = depth.saturating_add(1);
                if depth >= MAX_ABS_DEPTH {
                    let mut flat = (*self.flat_omit_image_abs).clone();
                    for item in items {
                        let initial = self.remaining_media_budget();
                        let mut rem = initial;
                        let item_val = self
                            .abs_from_value(item, next_depth, next_walk, steps, step_limit)
                            .flatten_budgeted(&mut rem);
                        flat.join_from_budgeted(&item_val, &mut rem);
                        if !self.charge_media_budget(initial, rem) || *steps > step_limit {
                            return AbsVal::dynamic();
                        }
                    }
                    flat
                } else {
                    let mut fields = Vec::with_capacity(items.len());
                    for item in items {
                        fields.push(Rc::new(self.abs_from_value(
                            item,
                            next_depth,
                            next_walk,
                            steps,
                            step_limit,
                        )));
                        if *steps > step_limit || self.budget_exhausted() {
                            return AbsVal::dynamic();
                        }
                    }
                    let initial = self.remaining_media_budget();
                    let mut rem = initial;
                    let rec = AbsVal::record_budgeted(fields, self.track_default_image, &mut rem);
                    if !self.charge_media_budget(initial, rem) {
                        return AbsVal::dynamic();
                    }
                    rec
                }
            }
            Value::List(items) => {
                let next_depth = depth.saturating_add(1);
                let mut elem = AbsVal::empty();
                for item in items {
                    let item_val =
                        self.abs_from_value(item, next_depth, next_walk, steps, step_limit);
                    let initial = self.remaining_media_budget();
                    let mut rem = initial;
                    elem.join_from_budgeted(&item_val, &mut rem);
                    if !self.charge_media_budget(initial, rem) || *steps > step_limit {
                        return AbsVal::dynamic();
                    }
                }
                let initial = self.remaining_media_budget();
                let mut rem = initial;
                let out = if depth >= MAX_ABS_DEPTH {
                    let mut flat = elem.flatten_budgeted(&mut rem);
                    if self.track_default_image {
                        flat.may_omit_image = true;
                    }
                    flat
                } else {
                    AbsVal::list_budgeted(Rc::new(elem), self.track_default_image, &mut rem)
                };
                if !self.charge_media_budget(initial, rem) {
                    return AbsVal::dynamic();
                }
                out
            }
            Value::Number(n) => {
                if self.has_numeric_media_name {
                    let formatted = n.text();
                    if formatted.len() > self.max_media_name_len {
                        (*self.omit_image_abs).clone()
                    } else {
                        self.media_id_by_name
                            .get(formatted.as_str())
                            .copied()
                            .map_or_else(
                                || (*self.omit_image_abs).clone(),
                                |id| AbsVal::single_media(id, false, self.track_default_image),
                            )
                    }
                } else {
                    (*self.omit_image_abs).clone()
                }
            }
            Value::Bool(_) | Value::None | Value::Duration(_) | Value::Moment(_) => {
                (*self.omit_image_abs).clone()
            }
        }
    }

    fn lookup_str_media(&mut self, str_id: crate::ids::StrId) -> StrMediaLookup {
        if let Some(&cached) = self.str_media_cache.get(&str_id) {
            return cached;
        }
        let found = match self.t.string(str_id) {
            Some("") => StrMediaLookup::EmptyStr,
            Some(text) if text.len() <= self.max_media_name_len => self
                .media_id_by_name
                .get(text)
                .copied()
                .map_or(StrMediaLookup::Other, StrMediaLookup::Media),
            _ => StrMediaLookup::Other,
        };
        self.str_media_cache.insert(str_id, found);
        found
    }

    fn abs_from_type(&mut self, root: TypeId) -> Rc<AbsVal> {
        if let Some(cached) = self.type_abs_cache.get(&root.index()) {
            let cached = Rc::clone(cached);
            let _ = self.charge_step(cached.node_count().max(1));
            return cached;
        }
        match self.t.type_kind(root) {
            Some(TypeKind::Text) | None => {
                let _ = self.charge_step(1);
                let result = Rc::clone(&self.dynamic_abs);
                if !self.budget_exhausted() && root.index() < self.t.types.len() {
                    self.type_abs_cache.insert(root.index(), Rc::clone(&result));
                }
                return result;
            }
            Some(TypeKind::Number) if self.has_numeric_media_name => {
                let _ = self.charge_step(1);
                let result = Rc::clone(&self.dynamic_abs);
                if !self.budget_exhausted() && root.index() < self.t.types.len() {
                    self.type_abs_cache.insert(root.index(), Rc::clone(&result));
                }
                return result;
            }
            Some(
                TypeKind::Number | TypeKind::Boolean | TypeKind::Duration | TypeKind::Moment,
            ) => {
                let _ = self.charge_step(1);
                let result = Rc::clone(&self.omit_image_abs);
                if !self.budget_exhausted() && root.index() < self.t.types.len() {
                    self.type_abs_cache.insert(root.index(), Rc::clone(&result));
                }
                return result;
            }
            Some(TypeKind::Enum { values }) => {
                let values = *values;
                return self.abs_from_enum_type(root, values);
            }
            Some(
                TypeKind::Optional(_)
                | TypeKind::List(_)
                | TypeKind::Map { .. }
                | TypeKind::Shape { .. },
            ) => {}
        }
        let mut visiting = core::mem::take(&mut self.type_visit_scratch);
        visiting.clear();
        let mut budget = MAX_TYPE_ABS_NODES;
        let mut clamped = false;
        let result = self.abs_from_type_inner(root, 0, &mut visiting, &mut budget, &mut clamped);
        visiting.clear();
        self.type_visit_scratch = visiting;
        if !self.budget_exhausted() && root.index() < self.t.types.len() {
            self.type_abs_cache
                .entry(root.index())
                .or_insert_with(|| Rc::clone(&result));
        }
        result
    }

    fn abs_from_enum_type(
        &mut self,
        ty: TypeId,
        values: crate::ids::Rows<crate::ids::EnumValueId>,
    ) -> Rc<AbsVal> {
        if let Some(cached) = self.type_abs_cache.get(&ty.index()) {
            let cached = Rc::clone(cached);
            let _ = self.charge_step(1);
            return cached;
        }
        let mut strings = BTreeSet::new();
        let mut may_omit_image = false;
        let mut clears_image = false;
        if let Some(end) = values.end()
            && let Some(rows) = self.t.enum_values.get(values.start as usize..end as usize)
        {
            if !self.charge_step(rows.len().max(1)) {
                return Rc::clone(&self.dynamic_abs);
            }
            if rows.is_empty() && self.track_default_image {
                may_omit_image = true;
            }
            for row in rows {
                match self.lookup_str_media(row.name) {
                    StrMediaLookup::EmptyStr => clears_image = true,
                    StrMediaLookup::Media(media_id) => {
                        strings.insert(media_id);
                        if self.track_default_image && !self.is_picture_media_id(media_id) {
                            may_omit_image = true;
                        }
                    }
                    StrMediaLookup::Other => {
                        if self.track_default_image {
                            may_omit_image = true;
                        }
                    }
                }
            }
            self.media_work = self.media_work.saturating_add(strings.len());
            if self.budget_exhausted() {
                return Rc::clone(&self.dynamic_abs);
            }
        } else {
            return Rc::clone(&self.dynamic_abs);
        }
        let result = if strings.is_empty() && !may_omit_image && !clears_image {
            Rc::clone(&self.empty_abs)
        } else if strings.is_empty() && may_omit_image && !clears_image {
            Rc::clone(&self.omit_image_abs)
        } else {
            Rc::new(AbsVal {
                strings,
                may_omit_image,
                clears_image,
                ..AbsVal::default()
            })
        };
        if ty.index() < self.t.types.len() {
            self.type_abs_cache.insert(ty.index(), Rc::clone(&result));
        }
        result
    }

    /// O(|reachable types|) flattened summary used whenever structural type
    /// expansion reaches `MAX_ABS_DEPTH` or exhausts `MAX_TYPE_ABS_NODES`,
    /// preventing exponential blowup on deeply nested shared shape DAGs.
    fn flat_abs_from_type(&mut self, root: TypeId) -> Rc<AbsVal> {
        let mut visited = core::mem::take(&mut self.type_flat_scratch);
        visited.clear();
        let mut stack: Vec<TypeId> = vec![root];
        let mut strings = BTreeSet::new();
        let mut dynamic = false;
        let mut may_omit_image = false;
        let mut clears_image = false;
        while let Some(ty) = stack.pop() {
            if !self.charge_step(1) {
                visited.clear();
                self.type_flat_scratch = visited;
                return Rc::clone(&self.dynamic_abs);
            }
            let ty_idx = ty.index();
            if ty_idx >= self.t.types.len() {
                dynamic = true;
                continue;
            }
            if !visited.insert(ty_idx) {
                continue;
            }
            match self.t.type_kind(ty) {
                Some(TypeKind::Text) | None => dynamic = true,
                Some(TypeKind::Number) if self.has_numeric_media_name => dynamic = true,
                Some(
                    TypeKind::Number | TypeKind::Boolean | TypeKind::Duration | TypeKind::Moment,
                ) => {
                    may_omit_image |= self.track_default_image;
                }
                Some(TypeKind::Enum { values }) => {
                    let enum_abs = self.abs_from_enum_type(ty, *values);
                    if self.budget_exhausted() || enum_abs.dynamic {
                        dynamic = true;
                    } else {
                        may_omit_image |= enum_abs.may_omit_image;
                        clears_image |= enum_abs.clears_image;
                        if !enum_abs.strings.is_empty() {
                            self.media_work =
                                self.media_work.saturating_add(enum_abs.strings.len());
                            if !self.charge_step(enum_abs.strings.len()) || self.budget_exhausted()
                            {
                                visited.clear();
                                self.type_flat_scratch = visited;
                                return Rc::clone(&self.dynamic_abs);
                            }
                            strings.extend(enum_abs.strings.iter().copied());
                        }
                    }
                }
                Some(TypeKind::Optional(inner) | TypeKind::List(inner)) => {
                    may_omit_image |= self.track_default_image;
                    stack.push(*inner);
                }
                Some(TypeKind::Map { value, .. }) => {
                    may_omit_image |= self.track_default_image;
                    stack.push(*value);
                }
                Some(TypeKind::Shape { .. }) => {
                    may_omit_image |= self.track_default_image;
                    if let Some(fields) = self.t.fields_of(ty) {
                        stack.extend(fields.iter().map(|f| f.ty));
                    } else {
                        dynamic = true;
                    }
                }
            }
        }
        visited.clear();
        self.type_flat_scratch = visited;
        if dynamic {
            return Rc::clone(&self.dynamic_abs);
        }
        if strings.is_empty() && !may_omit_image && !clears_image {
            return Rc::clone(&self.empty_abs);
        }
        if strings.is_empty() && may_omit_image && !clears_image {
            return Rc::clone(&self.flat_omit_image_abs);
        }
        Rc::new(AbsVal {
            strings,
            dynamic: false,
            flattened: true,
            may_omit_image,
            clears_image,
            ..AbsVal::default()
        })
    }

    fn abs_from_type_inner(
        &mut self,
        ty: TypeId,
        depth: usize,
        visiting: &mut HashSet<usize>,
        budget: &mut usize,
        clamped: &mut bool,
    ) -> Rc<AbsVal> {
        if self.budget_exhausted() {
            *clamped = true;
            return Rc::clone(&self.dynamic_abs);
        }
        if let Some(cached) = self.type_abs_cache.get(&ty.index()) {
            let cached = Rc::clone(cached);
            let _ = self.charge_step(cached.node_count().max(1));
            let remaining = MAX_ABS_DEPTH.saturating_sub(depth);
            if cached.exceeds_depth(remaining) {
                *clamped = true;
            }
            let initial = self.remaining_media_budget();
            let mut rem = initial;
            let out = AbsVal::clamp_rc_budgeted(cached, remaining, &mut rem);
            if !self.charge_media_budget(initial, rem) {
                *clamped = true;
                return Rc::clone(&self.dynamic_abs);
            }
            return out;
        }
        if *budget == 0 || depth >= MAX_ABS_DEPTH {
            *clamped = true;
            return self.flat_abs_from_type(ty);
        }
        *budget = budget.saturating_sub(1);
        if !self.charge_step(1) {
            *clamped = true;
            return Rc::clone(&self.dynamic_abs);
        }
        let ty_idx = ty.index();
        if ty_idx >= self.t.types.len() {
            *clamped = true;
            return Rc::clone(&self.dynamic_abs);
        }
        if !visiting.insert(ty_idx) {
            *clamped = true;
            return self.flat_abs_from_type(ty);
        }
        let mut sub_clamped = false;
        let result = match self.t.type_kind(ty) {
            Some(TypeKind::Text) | None => Rc::clone(&self.dynamic_abs),
            Some(TypeKind::Number) if self.has_numeric_media_name => Rc::clone(&self.dynamic_abs),
            Some(
                TypeKind::Number | TypeKind::Boolean | TypeKind::Duration | TypeKind::Moment,
            ) => Rc::clone(&self.omit_image_abs),
            Some(TypeKind::Enum { values }) => self.abs_from_enum_type(ty, *values),
            Some(TypeKind::Optional(inner)) => {
                let inner_abs = self.abs_from_type_inner(
                    *inner,
                    depth.saturating_add(1),
                    visiting,
                    budget,
                    &mut sub_clamped,
                );
                let initial = self.remaining_media_budget();
                let mut rem = initial;
                let opt = AbsVal::some_budgeted(inner_abs, self.track_default_image, &mut rem);
                if !self.charge_media_budget(initial, rem) {
                    sub_clamped = true;
                    Rc::clone(&self.dynamic_abs)
                } else {
                    if opt.flattened {
                        sub_clamped = true;
                    }
                    Rc::new(opt)
                }
            }
            Some(TypeKind::List(inner)) => {
                let elem = self.abs_from_type_inner(
                    *inner,
                    depth.saturating_add(1),
                    visiting,
                    budget,
                    &mut sub_clamped,
                );
                let initial = self.remaining_media_budget();
                let mut rem = initial;
                let list = AbsVal::list_budgeted(elem, self.track_default_image, &mut rem);
                if !self.charge_media_budget(initial, rem) {
                    sub_clamped = true;
                    Rc::clone(&self.dynamic_abs)
                } else {
                    if list.flattened {
                        sub_clamped = true;
                    }
                    Rc::new(list)
                }
            }
            Some(TypeKind::Shape { .. }) => {
                if let Some(fields) = self.t.fields_of(ty) {
                    if fields.len() > *budget {
                        sub_clamped = true;
                        self.flat_abs_from_type(ty)
                    } else {
                        let next_depth = depth.saturating_add(1);
                        let mut field_vals = Vec::with_capacity(fields.len());
                        for field in fields {
                            field_vals.push(self.abs_from_type_inner(
                                field.ty,
                                next_depth,
                                visiting,
                                budget,
                                &mut sub_clamped,
                            ));
                            if self.budget_exhausted() {
                                sub_clamped = true;
                                break;
                            }
                        }
                        if self.budget_exhausted() {
                            Rc::clone(&self.dynamic_abs)
                        } else {
                            let initial = self.remaining_media_budget();
                            let mut rem = initial;
                            let rec = AbsVal::record_budgeted(
                                field_vals,
                                self.track_default_image,
                                &mut rem,
                            );
                            if !self.charge_media_budget(initial, rem) {
                                sub_clamped = true;
                                Rc::clone(&self.dynamic_abs)
                            } else {
                                if rec.flattened {
                                    sub_clamped = true;
                                }
                                Rc::new(rec)
                            }
                        }
                    }
                } else {
                    Rc::clone(&self.dynamic_abs)
                }
            }
            Some(TypeKind::Map { value, .. }) => {
                let val_abs = self.abs_from_type_inner(
                    *value,
                    depth.saturating_add(1),
                    visiting,
                    budget,
                    &mut sub_clamped,
                );
                let initial = self.remaining_media_budget();
                let mut rem = initial;
                let map = AbsVal::map_budgeted(val_abs, self.track_default_image, &mut rem);
                if !self.charge_media_budget(initial, rem) {
                    sub_clamped = true;
                    Rc::clone(&self.dynamic_abs)
                } else {
                    if map.flattened {
                        sub_clamped = true;
                    }
                    Rc::new(map)
                }
            }
        };
        visiting.remove(&ty_idx);
        if sub_clamped {
            *clamped = true;
        } else if !self.budget_exhausted() {
            self.type_abs_cache
                .entry(ty_idx)
                .or_insert_with(|| Rc::clone(&result));
        }
        result
    }

    fn type_may_contain_media(&mut self, root: TypeId) -> bool {
        if let Some(&cached) = self.type_media_cache.get(&root.index()) {
            return cached;
        }
        if self.budget_exhausted() {
            return true;
        }
        match self.t.type_kind(root) {
            Some(TypeKind::Text) | None => {
                if !self.charge_step(1) {
                    return true;
                }
                if root.index() < self.t.types.len() {
                    self.type_media_cache.insert(root.index(), true);
                }
                return true;
            }
            Some(TypeKind::Number) if self.has_numeric_media_name => {
                if !self.charge_step(1) {
                    return true;
                }
                if root.index() < self.t.types.len() {
                    self.type_media_cache.insert(root.index(), true);
                }
                return true;
            }
            Some(
                TypeKind::Number | TypeKind::Boolean | TypeKind::Duration | TypeKind::Moment,
            ) => {
                if !self.charge_step(1) {
                    return true;
                }
                if root.index() < self.t.types.len() {
                    self.type_media_cache.insert(root.index(), false);
                }
                return false;
            }
            Some(
                TypeKind::Enum { .. }
                | TypeKind::Optional(_)
                | TypeKind::List(_)
                | TypeKind::Map { .. }
                | TypeKind::Shape { .. },
            ) => {}
        }

        // Iterative on-demand Tarjan SCC over types reachable from `root`.
        // Every completed SCC caches its exact `bool` result in
        // `type_media_cache` so repeated wrapper types sharing one large enum
        // scan that enum at most once, while respecting `work_steps` budget.
        struct Frame {
            ty_idx: usize,
            children: Vec<TypeId>,
            next_child: usize,
            has_media: bool,
        }

        struct TarjanState {
            next_index: u32,
            indices: HashMap<usize, u32>,
            lowlinks: HashMap<usize, u32>,
            on_stack: HashSet<usize>,
            tarjan_stack: Vec<usize>,
            scc_local_media: HashMap<usize, bool>,
        }

        impl TarjanState {
            fn init_frame(
                &mut self,
                analyzer: &mut MediaAnalyzer<'_>,
                ty: TypeId,
            ) -> Result<Frame, ()> {
                let ty_idx = ty.index();
                if !analyzer.charge_step(1) {
                    return Err(());
                }
                let mut has_media = false;
                let mut children = Vec::new();
                match analyzer.t.type_kind(ty) {
                    Some(TypeKind::Text) | None => {
                        has_media = true;
                    }
                    Some(TypeKind::Number) if analyzer.has_numeric_media_name => {
                        has_media = true;
                    }
                    Some(TypeKind::Enum { values }) => {
                        if let Some(end) = values.end()
                            && let Some(rows) =
                                analyzer.t.enum_values.get(values.start as usize..end as usize)
                        {
                            for row in rows {
                                if !analyzer.charge_step(1) {
                                    return Err(());
                                }
                                if !matches!(
                                    analyzer.lookup_str_media(row.name),
                                    StrMediaLookup::Other
                                ) {
                                    has_media = true;
                                    break;
                                }
                            }
                        } else {
                            has_media = true;
                        }
                    }
                    Some(TypeKind::Optional(inner) | TypeKind::List(inner)) => {
                        children.push(*inner);
                    }
                    Some(TypeKind::Map { value, .. }) => {
                        children.push(*value);
                    }
                    Some(TypeKind::Shape { .. }) => {
                        if let Some(fields) = analyzer.t.fields_of(ty) {
                            if !analyzer.charge_step(fields.len()) {
                                return Err(());
                            }
                            children.extend(fields.iter().map(|f| f.ty));
                        } else {
                            has_media = true;
                        }
                    }
                    Some(
                        TypeKind::Number
                        | TypeKind::Boolean
                        | TypeKind::Duration
                        | TypeKind::Moment,
                    ) => {}
                }
                let idx = self.next_index;
                self.next_index = self.next_index.saturating_add(1);
                self.indices.insert(ty_idx, idx);
                self.lowlinks.insert(ty_idx, idx);
                self.on_stack.insert(ty_idx);
                self.tarjan_stack.push(ty_idx);
                self.scc_local_media.insert(ty_idx, has_media);
                Ok(Frame {
                    ty_idx,
                    children,
                    next_child: 0,
                    has_media,
                })
            }
        }

        let mut tarjan = TarjanState {
            next_index: 0,
            indices: HashMap::new(),
            lowlinks: HashMap::new(),
            on_stack: HashSet::new(),
            tarjan_stack: Vec::new(),
            scc_local_media: HashMap::new(),
        };
        let mut dfs: Vec<Frame> = Vec::new();

        let Ok(first) = tarjan.init_frame(self, root) else {
            return true;
        };
        dfs.push(first);

        while let Some(frame) = dfs.last_mut() {
            if let Some(&child) = frame.children.get(frame.next_child) {
                frame.next_child = frame.next_child.saturating_add(1);
                let child_idx = child.index();
                if child_idx >= self.t.types.len() {
                    frame.has_media = true;
                    continue;
                }
                if let Some(&cached) = self.type_media_cache.get(&child_idx) {
                    if cached {
                        frame.has_media = true;
                    }
                    continue;
                }
                if let Some(&child_dfs_idx) = tarjan.indices.get(&child_idx) {
                    if tarjan.on_stack.contains(&child_idx) {
                        let cur_low = tarjan
                            .lowlinks
                            .get(&frame.ty_idx)
                            .copied()
                            .unwrap_or(u32::MAX);
                        if child_dfs_idx < cur_low {
                            tarjan.lowlinks.insert(frame.ty_idx, child_dfs_idx);
                        }
                    }
                    continue;
                }
                let Ok(child_frame) = tarjan.init_frame(self, child) else {
                    return true;
                };
                dfs.push(child_frame);
            } else {
                let Some(finished) = dfs.pop() else {
                    break;
                };
                if finished.has_media {
                    tarjan.scc_local_media.insert(finished.ty_idx, true);
                }
                let finished_low = tarjan
                    .lowlinks
                    .get(&finished.ty_idx)
                    .copied()
                    .unwrap_or(u32::MAX);
                let finished_idx = tarjan
                    .indices
                    .get(&finished.ty_idx)
                    .copied()
                    .unwrap_or(u32::MAX);
                if let Some(parent) = dfs.last_mut() {
                    let parent_low = tarjan
                        .lowlinks
                        .get(&parent.ty_idx)
                        .copied()
                        .unwrap_or(u32::MAX);
                    if finished_low < parent_low {
                        tarjan.lowlinks.insert(parent.ty_idx, finished_low);
                    }
                    if finished.has_media {
                        parent.has_media = true;
                    }
                }
                if finished_low == finished_idx {
                    let mut scc_nodes = Vec::new();
                    let mut scc_has_media = false;
                    while let Some(w) = tarjan.tarjan_stack.pop() {
                        tarjan.on_stack.remove(&w);
                        if tarjan.scc_local_media.get(&w).copied().unwrap_or(false) {
                            scc_has_media = true;
                        }
                        scc_nodes.push(w);
                        if w == finished.ty_idx {
                            break;
                        }
                    }
                    for w in scc_nodes {
                        if w < self.t.types.len() {
                            self.type_media_cache.insert(w, scc_has_media);
                        }
                    }
                    if let Some(parent) = dfs.last_mut()
                        && scc_has_media
                    {
                        parent.has_media = true;
                    }
                }
            }
        }

        self.type_media_cache
            .get(&root.index())
            .copied()
            .unwrap_or(true)
    }
}

impl Tables {
    /// Returns `true` iff writing numeric asset `ordinal` to `property` on an
    /// object of kind `obj_kind` (when known) resolves to a matching asset kind
    /// in [`Tables::assets`].
    pub fn numeric_asset_property_matches(
        &self,
        obj_kind: Option<u16>,
        property: u16,
        ordinal: u32,
    ) -> bool {
        let Some(asset) = self.assets.get(ordinal as usize) else {
            return false;
        };
        engine_unsigned_asset_target(obj_kind, property)
            .is_some_and(|target| target.matches_asset(asset))
    }

    /// Returns `true` iff `obj_kind` is one of the engine's `NodeKind::ScriptInput`
    /// type keys (`nux-engine/src/tree.rs:123-124`).
    pub fn is_script_input_kind(obj_kind: Option<u16>) -> bool {
        is_script_input_kind(obj_kind)
    }

    /// Returns the asset-kind bitmask accepted by `(obj_kind, property)` for a
    /// named asset write (`is_text == false` for `Asset` values, `is_text == true`
    /// for `Text` values), or `0` if that property does not accept named assets.
    pub fn named_asset_target_mask(obj_kind: Option<u16>, property: u16, is_text: bool) -> u8 {
        if is_text {
            engine_text_asset_target(obj_kind, property).map_or(0, AssetPropTarget::to_mask)
        } else {
            engine_unsigned_asset_target(obj_kind, property).map_or(0, AssetPropTarget::to_mask)
        }
    }

    /// Returns the asset-kind bitmask matching any declared asset kind.
    pub const fn any_asset_target_mask() -> u8 {
        AssetPropTarget::MASK_ANY
    }

    /// Returns the asset-kind bitmask matching `SceneAsset::Picture`.
    pub const fn picture_asset_target_mask() -> u8 {
        AssetPropTarget::MASK_IMAGE
    }

    /// Returns the asset-kind bitmask matching `SceneAsset::Video`.
    pub const fn video_asset_target_mask() -> u8 {
        AssetPropTarget::MASK_VIDEO
    }

    /// Returns the asset-kind bitmask matching `SceneAsset::Font` / `PlatformFont`.
    pub const fn font_asset_target_mask() -> u8 {
        AssetPropTarget::MASK_FONT
    }

    /// Returns the exact single-kind asset bitmask matching `asset`.
    pub fn asset_kind_target_mask(asset: &SceneAsset) -> u8 {
        match asset {
            SceneAsset::Picture { .. } => AssetPropTarget::MASK_IMAGE,
            SceneAsset::Video { .. } => AssetPropTarget::MASK_VIDEO,
            SceneAsset::Font { .. } | SceneAsset::PlatformFont { .. } => {
                AssetPropTarget::MASK_FONT
            }
            SceneAsset::Shader { .. } => AssetPropTarget::MASK_SHADER,
            SceneAsset::Model3d { .. } => AssetPropTarget::MASK_MODEL3D,
            SceneAsset::Script { .. } => AssetPropTarget::MASK_SCRIPT,
            SceneAsset::Audio { .. } => 0,
        }
    }

    /// Returns `true` iff `asset` belongs to any asset kind enabled in `mask`.
    pub fn asset_matches_target_mask(asset: &SceneAsset, mask: u8) -> bool {
        if (mask & AssetPropTarget::MASK_ANY) != 0 {
            return true;
        }
        match asset {
            SceneAsset::Picture { .. } => (mask & AssetPropTarget::MASK_IMAGE) != 0,
            SceneAsset::Video { .. } => (mask & AssetPropTarget::MASK_VIDEO) != 0,
            SceneAsset::Font { .. } | SceneAsset::PlatformFont { .. } => {
                (mask & AssetPropTarget::MASK_FONT) != 0
            }
            SceneAsset::Shader { .. } => (mask & AssetPropTarget::MASK_SHADER) != 0,
            SceneAsset::Model3d { .. } => (mask & AssetPropTarget::MASK_MODEL3D) != 0,
            SceneAsset::Script { .. } => (mask & AssetPropTarget::MASK_SCRIPT) != 0,
            SceneAsset::Audio { .. } => false,
        }
    }

    /// Returns the sorted, deduplicated ordinals into [`Tables::assets`]
    /// referenced by `component` and all components it transitively mounts.
    ///
    /// Returns `None` when `component` is not in [`Tables::components`].
    pub fn component_assets(&self, component: ComponentId) -> Option<Vec<u32>> {
        if component.index() >= self.components.len() {
            return None;
        }
        Some(self.collect_screen_assets(&[(component, ScreenTarget::Component)], &[], &[], &[], &[]))
    }

    /// Returns the sorted, deduplicated ordinals into [`Tables::assets`]
    /// referenced by the route, stack route, or component(s) named
    /// `screen_or_route` (including all transitively mounted child components
    /// and slot fills).
    ///
    /// Lookup checks `routes`, then `stack_routes`, then `components` by exact
    /// name. When no route matches and multiple components share the same name
    /// (for example private components declared in separate source files),
    /// their asset sets are unioned. Returns `None` if no route or component
    /// has that name.
    pub fn screen_assets(&self, screen_or_route: &str) -> Option<Vec<u32>> {
        let roots = self.resolve_screen_targets(screen_or_route)?;
        Some(self.collect_screen_assets(&roots, &[], &[], &[], &[]))
    }

    /// Same as [`Tables::screen_assets`], additionally seeding dataflow
    /// analysis with live root slot values, live component own-slot values
    /// belonging to the queried screen, and live own-slot values from other
    /// screens' potentially carried `transferable` subtrees (filtered by
    /// compatible `shared-element` keys and matching slot chains).
    pub fn screen_assets_with_live_state(
        &self,
        screen_or_route: &str,
        live_slots: &[Value],
        live_own_slots: &[(ComponentId, &[Value])],
        live_transferable_own: &[(ArmId, Option<ComponentId>, ComponentId, &[Value])],
    ) -> Option<Vec<u32>> {
        let live_view_own: Vec<LiveComponentSlots<'_>> = live_own_slots
            .iter()
            .enumerate()
            .map(|(view_index, &(comp, slots))| LiveComponentSlots {
                view_index,
                node_id: 0,
                parent_node_id: None,
                physical_parent_node_id: None,
                mount_arm: None,
                route: None,
                stack_route: None,
                view_root: comp,
                component: comp,
                transferable_context: None,
                slots,
            })
            .collect();
        self.screen_assets_with_all_live_state(
            screen_or_route,
            live_slots,
            live_own_slots,
            live_transferable_own,
            &live_view_own,
        )
    }

    /// Full live-state entrypoint used by `Session::scene_screen_assets`:
    /// distinguishes external slot fills inside transferable subtrees (so
    /// detached slot fills never leak into carried state) and supplies live own
    /// slots tagged with their presenting view for carry-source ancestor and
    /// scoped action-caller evaluation.
    pub fn screen_assets_with_all_live_state(
        &self,
        screen_or_route: &str,
        live_slots: &[Value],
        live_own_slots: &[(ComponentId, &[Value])],
        live_transferable_own: &[(ArmId, Option<ComponentId>, ComponentId, &[Value])],
        live_view_own: &[LiveComponentSlots<'_>],
    ) -> Option<Vec<u32>> {
        let roots = self.resolve_screen_targets(screen_or_route)?;
        Some(self.collect_screen_assets(
            &roots,
            live_slots,
            live_own_slots,
            live_transferable_own,
            live_view_own,
        ))
    }

    /// Full live-state entrypoint with batched additional dynamic component
    /// artboard roots (for example pending or departing `ScriptInputArtboard`
    /// writes), evaluated in a single asset analysis pass.
    pub fn screen_assets_with_all_live_state_and_artboards(
        &self,
        screen_or_route: &str,
        extra_artboards: &[ComponentId],
        live_slots: &[Value],
        live_own_slots: &[(ComponentId, &[Value])],
        live_transferable_own: &[(ArmId, Option<ComponentId>, ComponentId, &[Value])],
        live_view_own: &[LiveComponentSlots<'_>],
    ) -> Option<Vec<u32>> {
        let mut roots = self.resolve_screen_targets(screen_or_route)?;
        let mut seen_extra: BTreeSet<ComponentId> = BTreeSet::new();
        for &comp in extra_artboards {
            if comp.index() < self.components.len() && seen_extra.insert(comp) {
                roots.push((comp, ScreenTarget::DynamicArtboard));
            }
        }
        Some(self.collect_screen_assets(
            &roots,
            live_slots,
            live_own_slots,
            live_transferable_own,
            live_view_own,
        ))
    }

    /// Resolves `screen_or_route` into its sorted matching `(routes,
    /// stack_routes, components)` using `StrId`-cached name comparisons so
    /// callers such as `nux-machine-session` can reuse the exact same lookup
    /// without re-scanning string bytes.
    pub fn resolve_screen_target_ids(
        &self,
        screen_or_route: &str,
    ) -> Option<(Vec<RouteId>, Vec<StackRouteId>, Vec<ComponentId>)> {
        let roots = self.resolve_screen_targets(screen_or_route)?;
        let mut routes = Vec::new();
        let mut stack_routes = Vec::new();
        let mut components = Vec::new();
        for (comp_id, target) in roots {
            match target {
                ScreenTarget::Route(id) => routes.push(id),
                ScreenTarget::StackRoute(id) => stack_routes.push(id),
                ScreenTarget::Component | ScreenTarget::DynamicArtboard => {
                    components.push(comp_id);
                }
            }
        }
        Some((routes, stack_routes, components))
    }

    fn resolve_screen_targets(&self, screen_or_route: &str) -> Option<Vec<(ComponentId, ScreenTarget)>> {
        let mut str_matches: HashMap<crate::ids::StrId, bool> = HashMap::new();
        let mut name_matches = |str_id: crate::ids::StrId| -> bool {
            if let Some(&matched) = str_matches.get(&str_id) {
                return matched;
            }
            let matched = self.string(str_id) == Some(screen_or_route);
            str_matches.insert(str_id, matched);
            matched
        };

        let mut matching_routes = Vec::new();
        for (idx, route) in self.routes.iter().enumerate() {
            if name_matches(route.name) {
                let id = RouteId(u32::try_from(idx).ok()?);
                matching_routes.push((route.component, ScreenTarget::Route(id)));
            }
        }
        if !matching_routes.is_empty() {
            return Some(matching_routes);
        }
        let mut matching_stack_routes = Vec::new();
        for (idx, route) in self.stack_routes.iter().enumerate() {
            if name_matches(route.name) {
                let id = StackRouteId(u32::try_from(idx).ok()?);
                matching_stack_routes.push((route.component, ScreenTarget::StackRoute(id)));
            }
        }
        if !matching_stack_routes.is_empty() {
            return Some(matching_stack_routes);
        }
        let mut matching_components = Vec::new();
        for (idx, component) in self.components.iter().enumerate() {
            if name_matches(component.name) {
                let id = ComponentId(u32::try_from(idx).ok()?);
                matching_components.push((id, ScreenTarget::Component));
            }
        }
        if matching_components.is_empty() {
            None
        } else {
            Some(matching_components)
        }
    }

    fn collect_screen_assets<'a>(
        &self,
        roots: &[(ComponentId, ScreenTarget)],
        live_slots: &'a [Value],
        live_own_slots: &[(ComponentId, &'a [Value])],
        live_transferable_own: &[(ArmId, Option<ComponentId>, ComponentId, &'a [Value])],
        live_view_own: &[LiveComponentSlots<'a>],
    ) -> Vec<u32> {
        if self.assets.is_empty() || roots.is_empty() {
            return Vec::new();
        }
        const MAX_COMPUTED_ARTBOARD_PASSES: usize = 8;
        let mut effective_roots: Vec<(ComponentId, ScreenTarget)> = roots.to_vec();
        let mut added_artboard_roots: BTreeSet<ComponentId> = BTreeSet::new();
        for &(comp, target) in roots {
            if matches!(target, ScreenTarget::DynamicArtboard) {
                added_artboard_roots.insert(comp);
            }
        }
        let mut cumulative_work_steps: usize = 0;
        let mut pass: usize = 0;
        loop {
            let (used, discovered_artboards) = self.collect_screen_assets_pass(
                &effective_roots,
                live_slots,
                live_own_slots,
                live_transferable_own,
                live_view_own,
                &mut cumulative_work_steps,
            );
            let mut grew = false;
            for comp in discovered_artboards {
                if self.components.get(comp.index()).is_some() && added_artboard_roots.insert(comp) {
                    effective_roots.push((comp, ScreenTarget::DynamicArtboard));
                    grew = true;
                }
            }
            if !grew {
                return used;
            }
            pass = pass.saturating_add(1);
            if pass >= MAX_COMPUTED_ARTBOARD_PASSES
                || cumulative_work_steps >= MAX_ANALYZER_WORK_STEPS
            {
                return (0..self.assets.len())
                    .filter_map(|i| u32::try_from(i).ok())
                    .collect();
            }
        }
    }

    fn collect_screen_assets_pass<'a>(
        &self,
        roots: &[(ComponentId, ScreenTarget)],
        live_slots: &'a [Value],
        live_own_slots: &[(ComponentId, &'a [Value])],
        live_transferable_own: &[(ArmId, Option<ComponentId>, ComponentId, &'a [Value])],
        live_view_own: &[LiveComponentSlots<'a>],
        cumulative_work_steps: &mut usize,
    ) -> (Vec<u32>, BTreeSet<ComponentId>) {
        if self.assets.is_empty() || roots.is_empty() {
            return (Vec::new(), BTreeSet::new());
        }

        // Index declared assets by canonical engine name once, and assign
        // compact media IDs to declared Picture / Video paths.
        let mut owned_artboard_names: Vec<(ComponentId, String)> = Vec::new();
        let mut by_name: HashMap<&str, Vec<u32>> = HashMap::with_capacity(self.assets.len());
        let mut media_id_by_name: HashMap<&str, u32> = HashMap::new();
        let mut pictures_by_media_id: Vec<Vec<u32>> = Vec::new();
        let mut videos_by_media_id: Vec<Vec<u32>> = Vec::new();

        fn intern_media<'a>(
            name: &'a str,
            media_id_by_name: &mut HashMap<&'a str, u32>,
            pictures: &mut Vec<Vec<u32>>,
            videos: &mut Vec<Vec<u32>>,
        ) -> Option<u32> {
            if let Some(&id) = media_id_by_name.get(name) {
                return Some(id);
            }
            let id = u32::try_from(pictures.len()).ok()?;
            media_id_by_name.insert(name, id);
            pictures.push(Vec::new());
            videos.push(Vec::new());
            Some(id)
        }

        for (idx, asset) in self.assets.iter().enumerate() {
            let Ok(ord) = u32::try_from(idx) else {
                continue;
            };
            by_name.entry(asset.name()).or_default().push(ord);
            match asset {
                SceneAsset::Picture { path, .. } => {
                    if let Some(id) = intern_media(
                        path.as_str(),
                        &mut media_id_by_name,
                        &mut pictures_by_media_id,
                        &mut videos_by_media_id,
                    ) && let Some(ords) = pictures_by_media_id.get_mut(id as usize)
                    {
                        ords.push(ord);
                    }
                }
                SceneAsset::Video { path, .. } => {
                    if let Some(id) = intern_media(
                        path.as_str(),
                        &mut media_id_by_name,
                        &mut pictures_by_media_id,
                        &mut videos_by_media_id,
                    ) && let Some(ords) = videos_by_media_id.get_mut(id as usize)
                    {
                        ords.push(ord);
                    }
                }
                SceneAsset::Script { .. }
                | SceneAsset::PlatformFont { .. }
                | SceneAsset::Font { .. }
                | SceneAsset::Shader { .. }
                | SceneAsset::Model3d { .. }
                | SceneAsset::Audio { .. } => {}
            }
        }

        // 1. Walk transitive component reachability from `roots`, recording
        //    every reachable prop fill (including enclosing `for` region for
        //    `Param(0)` loop items). For direct component queries
        //    (`ScreenTarget::Component`), also resolve incoming `arm.slot`
        //    fills targeting components that accept `children` (and transitively
        //    forwarded `children` slots) without pulling unrelated caller
        //    content into `components`.
        let mut prop_fills: BTreeMap<(ComponentId, u16), PropFillState> = BTreeMap::new();
        let mut ancestor_prop_fills: BTreeMap<(ComponentId, u16), PropFillState> = BTreeMap::new();
        let mut worklist: Vec<ComponentId> = Vec::with_capacity(roots.len());
        let mut component_roots: Vec<ComponentId> = Vec::new();
        let mut slot_receiver_queue: Vec<ComponentId> = Vec::new();
        let mut slot_receivers_seen: Vec<bool> = vec![false; self.components.len()];
        let mut incoming_prop_queue: Vec<ComponentId> = Vec::new();
        let mut incoming_prop_seen: Vec<bool> = vec![false; self.components.len()];
        for &(root_component, target) in roots {
            match target {
                ScreenTarget::Route(route_id) => {
                    if let Some(props) = self.route_props_of(route_id) {
                        for (pos, prop) in props.iter().enumerate() {
                            if let Fill::Value(code) = prop.fill
                                && let Ok(pos_u16) = u16::try_from(pos)
                            {
                                prop_fills
                                    .entry((root_component, pos_u16))
                                    .or_default()
                                    .push_origin(PropOrigin {
                                        caller: None,
                                        source_arm: None,
                                        for_region: None,
                                        code,
                                        from_ancestor: false,
                                    });
                            }
                        }
                    }
                }
                ScreenTarget::StackRoute(route_id) => {
                    if let Some(props) = self.stack_props_of(route_id) {
                        for (pos, prop) in props.iter().enumerate() {
                            if let Fill::Value(code) = prop.fill
                                && let Ok(pos_u16) = u16::try_from(pos)
                            {
                                prop_fills
                                    .entry((root_component, pos_u16))
                                    .or_default()
                                    .push_origin(PropOrigin {
                                        caller: None,
                                        source_arm: None,
                                        for_region: None,
                                        code,
                                        from_ancestor: false,
                                    });
                            }
                        }
                    }
                }
                ScreenTarget::Component => {
                    // Direct callers of a queried component root fill its props
                    // in `prop_fills` with `from_ancestor: true` (so caller
                    // expressions evaluate in `PropMode::Ancestor`), while
                    // transitive ancestor fills go into `ancestor_prop_fills`.
                    component_roots.push(root_component);
                    if let Some(seen) = slot_receivers_seen.get_mut(root_component.index())
                        && !*seen
                    {
                        *seen = true;
                        slot_receiver_queue.push(root_component);
                    }
                }
                ScreenTarget::DynamicArtboard => {
                    self.mark_value_props_unconstrained(root_component, &mut prop_fills, None);
                }
            }
            worklist.push(root_component);
        }

        let mut artboard_ref_cache: HashMap<crate::ids::StrId, Option<ComponentId>> =
            HashMap::new();
        let mut face_artboards_cache: HashMap<u32, Vec<ComponentId>> = HashMap::new();
        let rev_mounts = self.build_reverse_mount_index();
        let accepts_children = self.compute_components_accepting_children(&rev_mounts);
        let (live_components, dynamic_artboard_targets) = self.compute_live_components(
            &rev_mounts,
            &accepts_children,
            roots,
            &mut artboard_ref_cache,
            &mut face_artboards_cache,
        );
        for &root_component in &component_roots {
            self.collect_direct_incoming_prop_fills(
                root_component,
                &rev_mounts,
                &accepts_children,
                &live_components,
                &dynamic_artboard_targets,
                &mut incoming_prop_queue,
                &mut incoming_prop_seen,
                &mut prop_fills,
                None,
            );
        }

        // Precompute per-arm site override sets (`site_constants` ∪ `site_targets`)
        // and transferable components so Step 1 can jointly resolve effective
        // `ScriptInputArtboard` site overrides, incoming placement overrides on
        // direct component queries, and `must_overridden` in one monotone fixpoint.
        let mut direct_roots_cache: HashMap<ComponentId, Vec<ElementId>> = HashMap::new();
        let mut resolved_site_roots_cache: HashMap<ComponentId, Vec<ElementId>> = HashMap::new();
        let mut expanded_step1_artboard_faces: HashSet<u32> = HashSet::new();
        let mut single_use_wrapper_cache: HashMap<ComponentId, Option<(ArmId, ComponentId)>> =
            HashMap::new();
        let mut arm_site_overrides: HashMap<ArmId, HashSet<(u32, u32, u16)>> = HashMap::new();
        for (idx, arm) in self.arms.iter().enumerate() {
            if arm.site.len == 0 {
                continue;
            }
            let Ok(idx_u32) = u32::try_from(idx) else {
                continue;
            };
            let arm_id = ArmId(idx_u32);
            if let Some(site_constants) = self.site_constants_of(arm_id)
                && !site_constants.is_empty()
            {
                let entry = arm_site_overrides.entry(arm_id).or_default();
                for c in site_constants {
                    entry.insert((c.root, c.position, c.property));
                }
            }
        }
        for row in &self.site_targets {
            arm_site_overrides
                .entry(row.arm)
                .or_default()
                .insert((row.root, row.position, row.property));
        }

        let mut transferable_arms: HashSet<ArmId> = HashSet::new();
        for se in &self.shared_elements {
            if let SharedElementTarget::Use(arm_id) = se.target
                && se.transferable.is_some()
            {
                transferable_arms.insert(arm_id);
            }
        }

        // For direct component queries (`ScreenTarget::Component`), collect
        // live incoming placed `shows` arms targeting the queried root (and
        // climbing through rootless single-use wrapper ancestors) so placement
        // overrides from callers are included without pulling unrelated parent
        // assets into `components`.
        let mut incoming_placement_arms: Vec<(ArmId, ComponentId, Option<RegionId>)> = Vec::new();
        let mut incoming_placement_arm_set: HashSet<ArmId> = HashSet::new();
        let mut wrapper_ancestors_of_roots: HashSet<ComponentId> = HashSet::new();
        let mut unplaced_components: HashSet<ComponentId> = HashSet::new();
        for &(root_comp, target) in roots {
            if !matches!(target, ScreenTarget::Component) {
                unplaced_components.insert(root_comp);
            }
        }
        if !component_roots.is_empty() {
            let mut climb: Vec<ComponentId> = component_roots.clone();
            let mut climbed: HashSet<ComponentId> = component_roots.iter().copied().collect();
            while let Some(cur) = climb.pop() {
                let is_route_or_dynamic = rev_mounts
                    .routes_by_comp
                    .get(cur.index())
                    .is_some_and(|v| !v.is_empty())
                    || rev_mounts
                        .stack_routes_by_comp
                        .get(cur.index())
                        .is_some_and(|v| !v.is_empty())
                    || dynamic_artboard_targets.contains(&cur);
                let has_live_slot_mount = rev_mounts
                    .slot_arms_by_comp
                    .get(cur.index())
                    .is_some_and(|slots| {
                        slots.iter().any(|&(arm_id, owner, _)| {
                            live_components.get(owner.index()).copied().unwrap_or(false)
                                && self.arms.get(arm_id.index()).is_some_and(|arm| match arm.shows {
                                    Shows::Component { component: host, .. } => accepts_children
                                        .get(host.index())
                                        .copied()
                                        .unwrap_or(false),
                                    Shows::Object(_) => false,
                                })
                        })
                    });
                let mut has_live_placed_show = false;
                let mut has_live_unplaced_show = false;
                if let Some(shows) = rev_mounts.shows_arms_by_comp.get(cur.index()) {
                    for &(arm_id, parent_comp, for_region) in shows {
                        if !live_components
                            .get(parent_comp.index())
                            .copied()
                            .unwrap_or(false)
                        {
                            continue;
                        }
                        let Some(arm) = self.arms.get(arm_id.index()) else {
                            continue;
                        };
                        if !arm.is_placed() {
                            has_live_unplaced_show = true;
                            continue;
                        }
                        if transferable_arms.contains(&arm_id) {
                            // Keep the component conservatively unplaced so a
                            // transferred instance's own defaults are preserved,
                            // while still collecting the placed arm so direct
                            // component queries discover its site overrides.
                            has_live_unplaced_show = true;
                        } else {
                            has_live_placed_show = true;
                        }
                        if incoming_placement_arm_set.insert(arm_id) {
                            incoming_placement_arms.push((arm_id, parent_comp, for_region));
                        }
                        if let Some(seen) = incoming_prop_seen.get_mut(parent_comp.index())
                            && !*seen
                        {
                            *seen = true;
                            incoming_prop_queue.push(parent_comp);
                        }
                        let parent_wrapper = *single_use_wrapper_cache
                            .entry(parent_comp)
                            .or_insert_with(|| {
                                self.single_use_wrapper_arm_of(parent_comp, &mut direct_roots_cache)
                            });
                        if parent_wrapper == Some((arm_id, cur)) {
                            wrapper_ancestors_of_roots.insert(parent_comp);
                            if climbed.insert(parent_comp) {
                                climb.push(parent_comp);
                            }
                        }
                    }
                }
                if is_route_or_dynamic
                    || has_live_slot_mount
                    || has_live_unplaced_show
                    || !has_live_placed_show
                {
                    unplaced_components.insert(cur);
                }
            }
        }

        struct ComponentQueue {
            queue: VecDeque<ComponentId>,
            pending: Vec<bool>,
        }
        impl ComponentQueue {
            fn new(len: usize) -> Self {
                Self { queue: VecDeque::new(), pending: vec![false; len] }
            }
            fn push(&mut self, comp: ComponentId) {
                if let Some(flag) = self.pending.get_mut(comp.index())
                    && !*flag
                {
                    *flag = true;
                    self.queue.push_back(comp);
                }
            }
            fn pop(&mut self) -> Option<ComponentId> {
                let comp = self.queue.pop_front()?;
                if let Some(flag) = self.pending.get_mut(comp.index()) {
                    *flag = false;
                }
                Some(comp)
            }
            fn is_empty(&self) -> bool {
                self.queue.is_empty()
            }
        }

        let mut visited = vec![false; self.components.len()];
        let mut components: Vec<ComponentId> = Vec::new();
        let mut allowed_incoming_slot_arms: HashSet<ArmId> = HashSet::new();
        let mut must_overridden: HashMap<ComponentId, HashSet<(u32, u32, u16)>> = HashMap::new();
        let mut override_queue = ComponentQueue::new(self.components.len());
        let mut artboard_check_queue = ComponentQueue::new(self.components.len());

        let mark_unplaced = |comp: ComponentId,
                             unplaced: &mut HashSet<ComponentId>,
                             must_overridden: &mut HashMap<ComponentId, HashSet<(u32, u32, u16)>>,
                             override_queue: &mut ComponentQueue,
                             artboard_check_queue: &mut ComponentQueue| {
            unplaced.insert(comp);
            let changed = match must_overridden.get_mut(&comp) {
                None => {
                    must_overridden.insert(comp, HashSet::new());
                    true
                }
                Some(existing) if !existing.is_empty() => {
                    existing.clear();
                    true
                }
                Some(_) => false,
            };
            if changed {
                override_queue.push(comp);
                artboard_check_queue.push(comp);
            }
        };

        let propagate_placement_edge =
            |child: ComponentId,
             arm_overrides: Option<&HashSet<(u32, u32, u16)>>,
             inherited_overrides: Option<&HashSet<(u32, u32, u16)>>,
             unplaced: &HashSet<ComponentId>,
             must_overridden: &mut HashMap<ComponentId, HashSet<(u32, u32, u16)>>,
             override_queue: &mut ComponentQueue,
             artboard_check_queue: &mut ComponentQueue| {
                if unplaced.contains(&child) {
                    if let std::collections::hash_map::Entry::Vacant(e) =
                        must_overridden.entry(child)
                    {
                        e.insert(HashSet::new());
                        override_queue.push(child);
                        artboard_check_queue.push(child);
                    }
                    return;
                }
                match must_overridden.get_mut(&child) {
                    None => {
                        let cap = arm_overrides
                            .map_or(0, HashSet::len)
                            .saturating_add(inherited_overrides.map_or(0, HashSet::len));
                        let mut initial = HashSet::with_capacity(cap);
                        if let Some(arm_set) = arm_overrides {
                            initial.extend(arm_set.iter().copied());
                        }
                        if let Some(inh_set) = inherited_overrides {
                            initial.extend(inh_set.iter().copied());
                        }
                        must_overridden.insert(child, initial);
                        override_queue.push(child);
                        artboard_check_queue.push(child);
                    }
                    Some(existing) => {
                        if existing.is_empty() {
                            return;
                        }
                        let incoming_upper = arm_overrides
                            .map_or(0, HashSet::len)
                            .saturating_add(inherited_overrides.map_or(0, HashSet::len));
                        if incoming_upper == 0 {
                            *existing = HashSet::new();
                            override_queue.push(child);
                            artboard_check_queue.push(child);
                            return;
                        }
                        let before_len = existing.len();
                        let compact_cap = before_len.saturating_mul(4).max(16);
                        if before_len <= incoming_upper && existing.capacity() <= compact_cap {
                            existing.retain(|k| {
                                arm_overrides.is_some_and(|s| s.contains(k))
                                    || inherited_overrides.is_some_and(|s| s.contains(k))
                            });
                            let after_len = existing.len();
                            if after_len < before_len {
                                if existing.capacity() > after_len.saturating_mul(4).max(16) {
                                    let compacted: HashSet<(u32, u32, u16)> =
                                        existing.iter().copied().collect();
                                    *existing = compacted;
                                }
                                override_queue.push(child);
                                artboard_check_queue.push(child);
                            }
                        } else {
                            let mut next = HashSet::with_capacity(before_len.min(incoming_upper));
                            if incoming_upper < before_len {
                                if let Some(arm_set) = arm_overrides {
                                    for &k in arm_set {
                                        if existing.contains(&k) {
                                            next.insert(k);
                                        }
                                    }
                                }
                                if let Some(inh_set) = inherited_overrides {
                                    for &k in inh_set {
                                        if existing.contains(&k) {
                                            next.insert(k);
                                        }
                                    }
                                }
                            } else {
                                for &k in existing.iter() {
                                    if arm_overrides.is_some_and(|s| s.contains(&k))
                                        || inherited_overrides.is_some_and(|s| s.contains(&k))
                                    {
                                        next.insert(k);
                                    }
                                }
                            }
                            let shrunk = next.len() < before_len;
                            *existing = next;
                            if shrunk {
                                override_queue.push(child);
                                artboard_check_queue.push(child);
                            }
                        }
                    }
                }
            };

        let initial_unplaced: Vec<ComponentId> = unplaced_components.iter().copied().collect();
        for comp in initial_unplaced {
            must_overridden.insert(comp, HashSet::new());
            override_queue.push(comp);
        }
        // Seed placement overrides and artboard targets from external (non-wrapper)
        // incoming placement arms on direct component queries.
        for &(arm_id, parent_comp, _) in &incoming_placement_arms {
            if wrapper_ancestors_of_roots.contains(&parent_comp) {
                continue;
            }
            if let Some(arm) = self.arms.get(arm_id.index())
                && let Shows::Component { component: child, .. } = arm.shows
            {
                propagate_placement_edge(
                    child,
                    arm_site_overrides.get(&arm_id),
                    None,
                    &unplaced_components,
                    &mut must_overridden,
                    &mut override_queue,
                    &mut artboard_check_queue,
                );
            }
            if let Some(site_constants) = self.site_constants_of(arm_id) {
                for constant in site_constants {
                    if constant.property == SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                        && let Some(target) = self.component_artboard_id_cached(
                            &constant.value,
                            &mut artboard_ref_cache,
                        )
                        && is_script_input_kind(self.resolve_site_target_obj_kind(
                            arm_id,
                            constant.root,
                            constant.position,
                            &mut direct_roots_cache,
                            &mut resolved_site_roots_cache,
                        ))
                    {
                        self.mark_value_props_unconstrained(target, &mut prop_fills, None);
                        worklist.push(target);
                        mark_unplaced(
                            target,
                            &mut unplaced_components,
                            &mut must_overridden,
                            &mut override_queue,
                            &mut artboard_check_queue,
                        );
                    }
                }
            }
        }
        for &wrapper_comp in &wrapper_ancestors_of_roots {
            artboard_check_queue.push(wrapper_comp);
        }

        while !worklist.is_empty()
            || !slot_receiver_queue.is_empty()
            || !override_queue.is_empty()
            || !artboard_check_queue.is_empty()
        {
            while let Some(comp_id) = worklist.pop() {
                let Some(seen) = visited.get_mut(comp_id.index()) else {
                    continue;
                };
                if *seen {
                    continue;
                }
                *seen = true;
                components.push(comp_id);
                let comp_wrapper = *single_use_wrapper_cache
                    .entry(comp_id)
                    .or_insert_with(|| {
                        self.single_use_wrapper_arm_of(comp_id, &mut direct_roots_cache)
                    });
                let comp_wrapper_arm = comp_wrapper.map(|(arm_id, _)| arm_id);
                if must_overridden.contains_key(&comp_id) {
                    override_queue.push(comp_id);
                }

                if let Some(comp_row) = self.components.get(comp_id.index())
                    && let Some(regions) = self.regions_of(comp_id)
                {
                    for (region_offset, region) in regions.iter().enumerate() {
                        let for_region = if region.kind == RegionKind::For {
                            u32::try_from(region_offset)
                                .ok()
                                .and_then(|off| comp_row.regions.nth(off))
                        } else {
                            None
                        };
                        for arm_id in region.arms.iter() {
                            let Some(arm) = self.arms.get(arm_id.index()) else {
                                continue;
                            };
                            if let Shows::Component { component, .. } = arm.shows {
                                if let Some(props) = self.arm_props_of(arm_id) {
                                    for (pos, prop) in props.iter().enumerate() {
                                        if let ArmPropFill::Value(code) = prop.fill
                                            && let Ok(pos_u16) = u16::try_from(pos)
                                        {
                                            prop_fills
                                                .entry((component, pos_u16))
                                                .or_default()
                                                .push_origin(PropOrigin {
                                                    caller: Some(comp_id),
                                                    source_arm: arm.is_placed().then_some(arm_id),
                                                    for_region,
                                                    code,
                                                    from_ancestor: false,
                                                });
                                        }
                                    }
                                }
                                worklist.push(component);
                                if !arm.is_placed() || transferable_arms.contains(&arm_id) {
                                    mark_unplaced(
                                        component,
                                        &mut unplaced_components,
                                        &mut must_overridden,
                                        &mut override_queue,
                                        &mut artboard_check_queue,
                                    );
                                }
                            }
                            if let Some(slot) = arm.slot {
                                let receiver_accepts_children = match arm.shows {
                                    Shows::Component { component, .. } => accepts_children
                                        .get(component.index())
                                        .copied()
                                        .unwrap_or(false),
                                    Shows::Object(_) => false,
                                };
                                if receiver_accepts_children {
                                    if let Some(props) = self.slot_props_of(arm_id) {
                                        for (pos, prop) in props.iter().enumerate() {
                                            if let ArmPropFill::Value(code) = prop.fill
                                                && let Ok(pos_u16) = u16::try_from(pos)
                                            {
                                                prop_fills
                                                    .entry((slot.component, pos_u16))
                                                    .or_default()
                                                    .push_origin(PropOrigin {
                                                        caller: Some(comp_id),
                                                        source_arm: None,
                                                        for_region,
                                                        code,
                                                        from_ancestor: false,
                                                    });
                                            }
                                        }
                                    }
                                    worklist.push(slot.component);
                                    mark_unplaced(
                                        slot.component,
                                        &mut unplaced_components,
                                        &mut must_overridden,
                                        &mut override_queue,
                                        &mut artboard_check_queue,
                                    );
                                }
                            }
                            // Follow `ScriptInputArtboard` site-constant overrides on
                            // non-wrapper arms immediately (outer placements cannot
                            // override them); wrapper arms are checked once
                            // `must_overridden` converges in `artboard_check_queue`.
                            if comp_wrapper_arm != Some(arm_id)
                                && let Some(site_constants) = self.site_constants_of(arm_id)
                            {
                                for constant in site_constants {
                                    if constant.property == SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                                        && let Some(target) = self.component_artboard_id_cached(
                                            &constant.value,
                                            &mut artboard_ref_cache,
                                        )
                                        && is_script_input_kind(self.resolve_site_target_obj_kind(
                                            arm_id,
                                            constant.root,
                                            constant.position,
                                            &mut direct_roots_cache,
                                            &mut resolved_site_roots_cache,
                                        ))
                                    {
                                        self.mark_value_props_unconstrained(
                                            target,
                                            &mut prop_fills,
                                            None,
                                        );
                                        worklist.push(target);
                                        mark_unplaced(
                                            target,
                                            &mut unplaced_components,
                                            &mut must_overridden,
                                            &mut override_queue,
                                            &mut artboard_check_queue,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                artboard_check_queue.push(comp_id);
            }

            while let Some(receiver) = slot_receiver_queue.pop() {
                if !accepts_children.get(receiver.index()).copied().unwrap_or(false) {
                    continue;
                }
                // 1. Direct mounts (`arm.shows == receiver`) that supply a
                //    `slot` for `receiver`'s `children`.
                if let Some(incoming_shows) = rev_mounts.shows_arms_by_comp.get(receiver.index()) {
                    for &(arm_id, owner_comp, for_region) in incoming_shows {
                        if !live_components
                            .get(owner_comp.index())
                            .copied()
                            .unwrap_or(false)
                        {
                            continue;
                        }
                        let Some(arm) = self.arms.get(arm_id.index()) else {
                            continue;
                        };
                        let Some(slot) = arm.slot else {
                            continue;
                        };
                        allowed_incoming_slot_arms.insert(arm_id);
                        if let Some(props) = self.slot_props_of(arm_id) {
                            for (pos, prop) in props.iter().enumerate() {
                                if let ArmPropFill::Value(code) = prop.fill
                                    && let Ok(pos_u16) = u16::try_from(pos)
                                {
                                    prop_fills
                                        .entry((slot.component, pos_u16))
                                        .or_default()
                                        .push_origin(PropOrigin {
                                            caller: Some(owner_comp),
                                            source_arm: None,
                                            for_region,
                                            code,
                                            from_ancestor: true,
                                        });
                                }
                            }
                        }
                        worklist.push(slot.component);
                        mark_unplaced(
                            slot.component,
                            &mut unplaced_components,
                            &mut must_overridden,
                            &mut override_queue,
                            &mut artboard_check_queue,
                        );
                        if let Some(seen) = incoming_prop_seen.get_mut(owner_comp.index())
                            && !*seen
                        {
                            *seen = true;
                            incoming_prop_queue.push(owner_comp);
                        }
                        if accepts_children
                            .get(slot.component.index())
                            .copied()
                            .unwrap_or(false)
                            && let Some(seen) = slot_receivers_seen.get_mut(owner_comp.index())
                            && !*seen
                        {
                            *seen = true;
                            slot_receiver_queue.push(owner_comp);
                        }
                    }
                }
                // 2. Slot-fill mounts (`arm.slot == receiver`) where the host
                //    `arm.shows` accepts children: at runtime `receiver`
                //    inherits `owner_comp`'s own `children` slot, so forwarded
                //    `children` inside `receiver` resolve to `owner_comp`'s
                //    incoming slots.
                if let Some(incoming_slots) = rev_mounts.slot_arms_by_comp.get(receiver.index()) {
                    for &(arm_id, owner_comp, _for_region) in incoming_slots {
                        if !live_components
                            .get(owner_comp.index())
                            .copied()
                            .unwrap_or(false)
                        {
                            continue;
                        }
                        let Some(arm) = self.arms.get(arm_id.index()) else {
                            continue;
                        };
                        let host_accepts = match arm.shows {
                            Shows::Component { component: host, .. } => {
                                accepts_children.get(host.index()).copied().unwrap_or(false)
                            }
                            Shows::Object(_) => false,
                        };
                        if !host_accepts {
                            continue;
                        }
                        allowed_incoming_slot_arms.insert(arm_id);
                        if let Some(seen) = incoming_prop_seen.get_mut(owner_comp.index())
                            && !*seen
                        {
                            *seen = true;
                            incoming_prop_queue.push(owner_comp);
                        }
                        if let Some(seen) = slot_receivers_seen.get_mut(owner_comp.index())
                            && !*seen
                        {
                            *seen = true;
                            slot_receiver_queue.push(owner_comp);
                        }
                    }
                }
            }

            while let Some(parent_comp) = override_queue.pop() {
                let is_visited = visited.get(parent_comp.index()).copied().unwrap_or(false);
                let is_wrapper_anc = wrapper_ancestors_of_roots.contains(&parent_comp);
                if !is_visited && !is_wrapper_anc {
                    continue;
                }
                let wrapper_arm = *single_use_wrapper_cache
                    .entry(parent_comp)
                    .or_insert_with(|| {
                        self.single_use_wrapper_arm_of(parent_comp, &mut direct_roots_cache)
                    });
                let parent_overrides = if wrapper_arm.is_some() {
                    must_overridden.get(&parent_comp).cloned()
                } else {
                    None
                };
                if is_visited {
                    let Some(regions) = self.regions_of(parent_comp) else {
                        continue;
                    };
                    for region in regions {
                        for arm_id in region.arms.iter() {
                            let Some(arm) = self.arms.get(arm_id.index()) else {
                                continue;
                            };
                            let Shows::Component { component: child, .. } = arm.shows else {
                                continue;
                            };
                            if !arm.is_placed() {
                                continue;
                            }
                            let inherited = if wrapper_arm.map(|(w, _)| w) == Some(arm_id) {
                                parent_overrides.as_ref()
                            } else {
                                None
                            };
                            propagate_placement_edge(
                                child,
                                arm_site_overrides.get(&arm_id),
                                inherited,
                                &unplaced_components,
                                &mut must_overridden,
                                &mut override_queue,
                                &mut artboard_check_queue,
                            );
                        }
                    }
                } else if let Some((arm_id, child)) = wrapper_arm {
                    propagate_placement_edge(
                        child,
                        arm_site_overrides.get(&arm_id),
                        parent_overrides.as_ref(),
                        &unplaced_components,
                        &mut must_overridden,
                        &mut override_queue,
                        &mut artboard_check_queue,
                    );
                }
            }

            if !worklist.is_empty() || !slot_receiver_queue.is_empty() || !override_queue.is_empty()
            {
                continue;
            }

            // Once `must_overridden` has converged for all currently reachable
            // components, follow only non-overridden `ScriptInputArtboard`
            // default constants (and wrapper site constants).
            while let Some(comp_id) = artboard_check_queue.pop() {
                let is_visited = visited.get(comp_id.index()).copied().unwrap_or(false);
                let is_wrapper_anc = wrapper_ancestors_of_roots.contains(&comp_id);
                if !is_visited && !is_wrapper_anc {
                    continue;
                }
                let comp_overrides = must_overridden.get(&comp_id).cloned();
                let wrapper_arm = *single_use_wrapper_cache
                    .entry(comp_id)
                    .or_insert_with(|| {
                        self.single_use_wrapper_arm_of(comp_id, &mut direct_roots_cache)
                    });
                if let Some((arm_id, _)) = wrapper_arm
                    && let Some(site_constants) = self.site_constants_of(arm_id)
                {
                    for constant in site_constants {
                        if constant.property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY {
                            continue;
                        }
                        if comp_overrides.as_ref().is_some_and(|ov| {
                            ov.contains(&(constant.root, constant.position, constant.property))
                        }) {
                            continue;
                        }
                        if let Some(target) = self.component_artboard_id_cached(
                            &constant.value,
                            &mut artboard_ref_cache,
                        )
                            && is_script_input_kind(self.resolve_site_target_obj_kind(
                                arm_id,
                                constant.root,
                                constant.position,
                                &mut direct_roots_cache,
                                &mut resolved_site_roots_cache,
                            ))
                        {
                            self.mark_value_props_unconstrained(target, &mut prop_fills, None);
                            worklist.push(target);
                            mark_unplaced(
                                target,
                                &mut unplaced_components,
                                &mut must_overridden,
                                &mut override_queue,
                                &mut artboard_check_queue,
                            );
                        }
                    }
                }
                if !is_visited {
                    continue;
                }
                let has_overrides = comp_overrides.as_ref().is_some_and(|ov| !ov.is_empty());
                let mut direct_roots: Option<Vec<ElementId>> = None;
                let first_el = self.elements.partition_point(|e| e.component < comp_id);
                let end_el = self.elements.partition_point(|e| e.component <= comp_id);
                if let Some(elements) = self.elements.get(first_el..end_el) {
                    for (el_offset, element) in elements.iter().enumerate() {
                        for (pos_idx, obj_id) in element.objects.iter().enumerate() {
                            let Some(obj) = self.element_objects.get(obj_id.index()) else {
                                continue;
                            };
                            if !is_script_input_kind(Some(obj.kind)) {
                                continue;
                            }
                            let position = u32::try_from(pos_idx).ok();
                            let Some(constants) = self.constants_of(obj_id.0) else {
                                continue;
                            };
                            let root_idx = if has_overrides {
                                let roots = direct_roots.get_or_insert_with(|| {
                                    self.direct_roots_of_cached(comp_id, &mut direct_roots_cache)
                                });
                                u32::try_from(first_el.saturating_add(el_offset))
                                    .ok()
                                    .and_then(|id| roots.binary_search(&ElementId(id)).ok())
                                    .and_then(|i| u32::try_from(i).ok())
                            } else {
                                None
                            };
                            for constant in constants {
                                if constant.property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY {
                                    continue;
                                }
                                if let (Some(r_idx), Some(pos), Some(ov)) =
                                    (root_idx, position, comp_overrides.as_ref())
                                    && ov.contains(&(r_idx, pos, constant.property))
                                {
                                    continue;
                                }
                                if let Some(child) = self.component_artboard_id_cached(
                                    &constant.value,
                                    &mut artboard_ref_cache,
                                ) {
                                    self.mark_value_props_unconstrained(
                                        child,
                                        &mut prop_fills,
                                        None,
                                    );
                                    worklist.push(child);
                                    mark_unplaced(
                                        child,
                                        &mut unplaced_components,
                                        &mut must_overridden,
                                        &mut override_queue,
                                        &mut artboard_check_queue,
                                    );
                                }
                            }
                        }
                    }
                }
                // Follow static literal and `Face` bindings targeting
                // `SCRIPT_INPUT_ARTBOARD_ID_PROPERTY` directly in Step 1 so
                // chains of literal `"nux:component:<id>"` bindings converge
                // in a single linear pass instead of rerunning the analysis.
                if let Some(comp_row) = self.components.get(comp_id.index())
                    && let Some(bindings) = self.bindings_of(comp_id)
                {
                    let mut direct_roots_for_bindings: Option<Vec<ElementId>> = None;
                    for (offset, binding) in bindings.iter().enumerate() {
                        let Ok(offset_u32) = u32::try_from(offset) else {
                            continue;
                        };
                        let Some(binding_id) = comp_row.bindings.nth(offset_u32) else {
                            continue;
                        };
                        let literal_target = match self.body(binding.value) {
                            Some(
                                [Instr::Text(text_id)] | [Instr::Text(text_id), Instr::Return],
                            ) => self.component_artboard_id_cached(
                                &EngineValue::Asset(*text_id),
                                &mut artboard_ref_cache,
                            ),
                            _ => None,
                        };
                        for row in self.binding_targets_of(binding_id) {
                            if row.property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY {
                                continue;
                            }
                            if has_overrides {
                                let roots = direct_roots_for_bindings.get_or_insert_with(|| {
                                    self.direct_roots_of_cached(comp_id, &mut direct_roots_cache)
                                });
                                if let Ok(r_idx) = roots.binary_search(&row.element)
                                    && let Ok(r_u32) = u32::try_from(r_idx)
                                    && comp_overrides.as_ref().is_some_and(|ov| {
                                        ov.contains(&(r_u32, row.position, row.property))
                                    })
                                {
                                    continue;
                                }
                            }
                            let obj_kind = self
                                .elements
                                .get(row.element.index())
                                .filter(|el| el.component == comp_id)
                                .and_then(|el| el.objects.nth(row.position))
                                .and_then(|oid| self.element_objects.get(oid.index()))
                                .map(|o| o.kind);
                            if !is_script_input_kind(obj_kind) {
                                continue;
                            }
                            match row.kind {
                                ValueKind::Face(face_idx) => {
                                    if expanded_step1_artboard_faces.insert(face_idx) {
                                        let targets = self.face_artboards_cached(
                                            face_idx,
                                            &mut artboard_ref_cache,
                                            &mut face_artboards_cache,
                                        );
                                        for child in targets {
                                            self.mark_value_props_unconstrained(
                                                child,
                                                &mut prop_fills,
                                                None,
                                            );
                                            if !visited.get(child.index()).copied().unwrap_or(true)
                                            {
                                                worklist.push(child);
                                            }
                                            mark_unplaced(
                                                child,
                                                &mut unplaced_components,
                                                &mut must_overridden,
                                                &mut override_queue,
                                                &mut artboard_check_queue,
                                            );
                                        }
                                    }
                                }
                                ValueKind::ImageAsset | ValueKind::VideoAsset => {
                                    if let Some(child) = literal_target
                                        && child.index() < self.components.len()
                                    {
                                        self.mark_value_props_unconstrained(
                                            child,
                                            &mut prop_fills,
                                            None,
                                        );
                                        worklist.push(child);
                                        mark_unplaced(
                                            child,
                                            &mut unplaced_components,
                                            &mut must_overridden,
                                            &mut override_queue,
                                            &mut artboard_check_queue,
                                        );
                                    }
                                }
                                _ => {}
                            }
                        }
                        for row in self.site_targets_of(binding_id) {
                            if row.property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY {
                                continue;
                            }
                            if wrapper_arm.map(|(w, _)| w) == Some(row.arm)
                                && comp_overrides.as_ref().is_some_and(|ov| {
                                    ov.contains(&(row.root, row.position, row.property))
                                })
                            {
                                continue;
                            }
                            let obj_kind = self.resolve_site_target_obj_kind(
                                row.arm,
                                row.root,
                                row.position,
                                &mut direct_roots_cache,
                                &mut resolved_site_roots_cache,
                            );
                            if !(obj_kind.is_none() || is_script_input_kind(obj_kind)) {
                                continue;
                            }
                            match row.kind {
                                ValueKind::Face(face_idx) => {
                                    if expanded_step1_artboard_faces.insert(face_idx) {
                                        let targets = self.face_artboards_cached(
                                            face_idx,
                                            &mut artboard_ref_cache,
                                            &mut face_artboards_cache,
                                        );
                                        for child in targets {
                                            self.mark_value_props_unconstrained(
                                                child,
                                                &mut prop_fills,
                                                None,
                                            );
                                            if !visited.get(child.index()).copied().unwrap_or(true)
                                            {
                                                worklist.push(child);
                                            }
                                            mark_unplaced(
                                                child,
                                                &mut unplaced_components,
                                                &mut must_overridden,
                                                &mut override_queue,
                                                &mut artboard_check_queue,
                                            );
                                        }
                                    }
                                }
                                ValueKind::ImageAsset | ValueKind::VideoAsset => {
                                    if let Some(child) = literal_target
                                        && child.index() < self.components.len()
                                    {
                                        self.mark_value_props_unconstrained(
                                            child,
                                            &mut prop_fills,
                                            None,
                                        );
                                        worklist.push(child);
                                        mark_unplaced(
                                            child,
                                            &mut unplaced_components,
                                            &mut must_overridden,
                                            &mut override_queue,
                                            &mut artboard_check_queue,
                                        );
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }

        if !incoming_prop_queue.is_empty() {
            self.collect_ancestor_prop_fills(
                &rev_mounts,
                &accepts_children,
                &live_components,
                &dynamic_artboard_targets,
                &mut incoming_prop_queue,
                &mut incoming_prop_seen,
                &mut ancestor_prop_fills,
                None,
            );
        }

        // 1b. Account for `transferable` components carried between screens via
        //     `nux_machine::view::carry` (including forwarded slot chains such
        //     as `Wrapper { Photo } -> Hero { Frame { children } }`).
        let query_matches_route = roots
            .iter()
            .any(|&(_, target)| matches!(target, ScreenTarget::Route(_) | ScreenTarget::StackRoute(_)));
        let se_index = SharedElementIndex::build(self, &live_components);
        let mut carry_state = CarryState::new(self.components.len());
        let mut display_carry_work_steps: usize = 0;
        if !se_index.by_arm.is_empty() {
            let _ = self.expand_transferable_carry(
                &se_index,
                &rev_mounts,
                &accepts_children,
                &live_components,
                &dynamic_artboard_targets,
                None,
                &visited,
                Some(&allowed_incoming_slot_arms),
                &mut carry_state,
                &mut display_carry_work_steps,
                &mut artboard_ref_cache,
                &mut face_artboards_cache,
            );
        }
        for &comp in &carry_state.carried_subtrees {
            must_overridden.entry(comp).and_modify(HashSet::clear);
        }

        // 2. Collect static asset references and queue media bindings for
        //    shared dataflow evaluation.
        let mut used: BTreeSet<u32> = BTreeSet::new();
        let mut recorded_asset_names: HashMap<(&str, AssetPropTarget), bool> = HashMap::new();
        let mut visited_faces: BTreeSet<(u32, AssetPropTarget)> = BTreeSet::new();
        let mut expanded_step2_artboard_faces: HashSet<u32> = HashSet::new();
        let mut has_canvas_script = false;
        let mut has_scene3d = false;
        let mut media_bindings: Vec<MediaBinding> = Vec::new();

        // Cache static asset & script classification per `(StrId, AssetPropTarget)` so
        // repeating a large asset/non-asset string across thousands of constants hashes
        // its bytes at most once, skips oversized strings in O(1), and resolves known
        // target properties strictly against matching asset kinds.
        let max_asset_name_len = by_name.keys().map(|name| name.len()).max().unwrap_or(0);
        let mut seen_str_is_script: HashMap<(crate::ids::StrId, AssetPropTarget), bool> =
            HashMap::new();
        let mut record_str_id = |str_id: crate::ids::StrId,
                                 target: AssetPropTarget,
                                 used: &mut BTreeSet<u32>|
         -> bool {
            if let Some(&is_script) = seen_str_is_script.get(&(str_id, target)) {
                return is_script;
            }
            let is_script = if let Some(name) = self.string(str_id)
                && name.len() <= max_asset_name_len
            {
                if let Some(&cached_is_script) = recorded_asset_names.get(&(name, target)) {
                    cached_is_script
                } else if let Some((&canonical, ords)) = by_name.get_key_value(name) {
                    let mut matched_script = false;
                    for &ord in ords {
                        if let Some(asset) = self.assets.get(ord as usize)
                            && target.matches_asset(asset)
                        {
                            used.insert(ord);
                            if matches!(asset, SceneAsset::Script { .. }) {
                                matched_script = true;
                            }
                        }
                    }
                    recorded_asset_names.insert((canonical, target), matched_script);
                    matched_script
                } else {
                    false
                }
            } else {
                false
            };
            seen_str_is_script.insert((str_id, target), is_script);
            is_script
        };

        // Build O(1) inverted indices for partial placement override lookup:
        // - `overriding_arms_by_comp_key`: `(target_comp, (root, pos, prop)) -> overriding arms`
        //   (populated ONLY for arms that actually carry site overrides!).
        // - `wrapper_parents_by_comp`: `child -> rootless single-use wrapper parents`
        //   (used to climb outer wrapper overrides without scanning unrelated placements).
        let mut overriding_arms_by_comp_key: HashMap<(ComponentId, SitePropKey), Vec<ArmId>> =
            HashMap::new();
        let mut seen_placed_incoming: HashSet<ArmId> = HashSet::new();
        let mut index_placed_arm = |arm_id: ArmId,
                                    owner_comp: ComponentId,
                                    direct_roots_cache: &mut HashMap<ComponentId, Vec<ElementId>>,
                                    single_use_wrapper_cache: &mut HashMap<
            ComponentId,
            Option<(ArmId, ComponentId)>,
        >| {
            if let Some(arm) = self.arms.get(arm_id.index())
                && arm.is_placed()
                && !transferable_arms.contains(&arm_id)
                && let Shows::Component { component: child, .. } = arm.shows
                && seen_placed_incoming.insert(arm_id)
            {
                if let Some(ov) = arm_site_overrides.get(&arm_id) {
                    for &key in ov {
                        overriding_arms_by_comp_key
                            .entry((child, key))
                            .or_default()
                            .push(arm_id);
                    }
                }
                single_use_wrapper_cache
                    .entry(owner_comp)
                    .or_insert_with(|| {
                        self.single_use_wrapper_arm_of(owner_comp, direct_roots_cache)
                    });
            }
        };
        for &comp_id in &components {
            if let Some(regions) = self.regions_of(comp_id) {
                for region in regions {
                    for arm_id in region.arms.iter() {
                        index_placed_arm(
                            arm_id,
                            comp_id,
                            &mut direct_roots_cache,
                            &mut single_use_wrapper_cache,
                        );
                    }
                }
            }
        }
        for &(arm_id, parent_comp, _) in &incoming_placement_arms {
            index_placed_arm(
                arm_id,
                parent_comp,
                &mut direct_roots_cache,
                &mut single_use_wrapper_cache,
            );
        }

        // Propagate each `(comp, key)` override DOWN through rootless single-use
        // wrappers (out-degree <= 1) once so `compute_excluded_arms` skips all
        // un-overridden targets and un-overridden wrappers in O(1).
        let mut reachable_override_keys: HashSet<(ComponentId, SitePropKey)> = HashSet::new();
        let mut overriding_wrappers_by_child_key: HashMap<
            (ComponentId, SitePropKey),
            Vec<ComponentId>,
        > = HashMap::new();
        let mut seen_wrapper_edge: HashSet<(ComponentId, ComponentId, SitePropKey)> = HashSet::new();
        for &(start_comp, key) in overriding_arms_by_comp_key.keys() {
            reachable_override_keys.insert((start_comp, key));
            let mut cur = start_comp;
            for _ in 0..APP_MAX_VIEW_DEPTH {
                if carry_state.carried_subtrees.contains(&cur) {
                    break;
                }
                let wrapper_arm = *single_use_wrapper_cache
                    .entry(cur)
                    .or_insert_with(|| {
                        self.single_use_wrapper_arm_of(cur, &mut direct_roots_cache)
                    });
                let Some((arm_id, child)) = wrapper_arm else {
                    break;
                };
                if arm_site_overrides
                    .get(&arm_id)
                    .is_some_and(|ov| ov.contains(&key))
                {
                    break;
                }
                if seen_wrapper_edge.insert((child, cur, key)) {
                    overriding_wrappers_by_child_key
                        .entry((child, key))
                        .or_default()
                        .push(cur);
                }
                reachable_override_keys.insert((child, key));
                if cur == child {
                    break;
                }
                cur = child;
            }
        }

        let comp_has_site_overrides: HashSet<ComponentId> = reachable_override_keys
            .iter()
            .map(|&(comp, _)| comp)
            .collect();
        let comp_root_indices_by_comp: HashMap<ComponentId, HashMap<ElementId, u32>> = components
            .iter()
            .filter(|comp_id| {
                comp_has_site_overrides.contains(comp_id)
                    || must_overridden
                        .get(comp_id)
                        .is_some_and(|set| !set.is_empty())
            })
            .map(|&comp_id| {
                let map = self
                    .direct_roots_of_cached(comp_id, &mut direct_roots_cache)
                    .into_iter()
                    .enumerate()
                    .filter_map(|(r_idx, el_id)| {
                        u32::try_from(r_idx).ok().map(|idx_u32| (el_id, idx_u32))
                    })
                    .collect();
                (comp_id, map)
            })
            .collect();

        // O(1) cached, interned lookup of per-component placed arms overriding
        // `target_key` for `start_comp` (including through rootless single-use
        // wrapper ancestors). Returns a compact pool ID (`0` = empty) so media
        // target grouping never clones or compares full maps.
        let empty_excluded_arms: Rc<ExcludedArmsMap> = Rc::new(BTreeMap::new());
        let mut excluded_arms_pool: Vec<Rc<ExcludedArmsMap>> =
            vec![Rc::clone(&empty_excluded_arms)];
        let mut excluded_arms_id_by_map: HashMap<Rc<ExcludedArmsMap>, usize> = HashMap::new();
        excluded_arms_id_by_map.insert(Rc::clone(&empty_excluded_arms), 0);
        let mut excluded_arms_cache: HashMap<(ComponentId, SitePropKey), usize> = HashMap::new();
        let mut compute_excluded_arms =
            |start_comp: ComponentId,
             target_key: (u32, u32, u16),
             excluded_arms_pool: &mut Vec<Rc<ExcludedArmsMap>>|
             -> usize {
                if carry_state.carried_subtrees.contains(&start_comp)
                    || !reachable_override_keys.contains(&(start_comp, target_key))
                {
                    return 0;
                }
                if let Some(&cached_id) = excluded_arms_cache.get(&(start_comp, target_key)) {
                    return cached_id;
                }
                let mut result: ExcludedArmsMap = BTreeMap::new();
                let mut parent_chain: Vec<(ComponentId, ComponentId)> = Vec::new();
                let mut seen_comps: HashSet<ComponentId> = HashSet::new();
                let mut queue: VecDeque<(ComponentId, u32)> = VecDeque::new();
                seen_comps.insert(start_comp);
                queue.push_back((start_comp, 0));
                while let Some((cur, depth)) = queue.pop_front() {
                    if depth >= APP_MAX_VIEW_DEPTH || carry_state.carried_subtrees.contains(&cur) {
                        continue;
                    }
                    if let Some(arms) = overriding_arms_by_comp_key.get(&(cur, target_key)) {
                        result.entry(cur).or_default().extend(arms.iter().copied());
                    }
                    if let Some(wrappers) =
                        overriding_wrappers_by_child_key.get(&(cur, target_key))
                    {
                        for &owner_comp in wrappers {
                            parent_chain.push((cur, owner_comp));
                            if seen_comps.insert(owner_comp) {
                                queue.push_back((owner_comp, depth.saturating_add(1)));
                            }
                        }
                    }
                }
                if result.is_empty() {
                    excluded_arms_cache.insert((start_comp, target_key), 0);
                    return 0;
                }
                // Ensure every intermediate child along a wrapper chain whose
                // wrapper ancestor has excluded arms is present as a key in
                // `result` so `Instr::Prop` enters `Node::BindingProp` and
                // forwards the filter up to the wrapper ancestor.
                let mut changed = true;
                while changed {
                    changed = false;
                    for &(child, parent) in &parent_chain {
                        if result.contains_key(&parent) && !result.contains_key(&child) {
                            result.insert(child, BTreeSet::new());
                            changed = true;
                        }
                    }
                }
                let rc = Rc::new(result);
                let id = if let Some(&existing) = excluded_arms_id_by_map.get(&rc) {
                    existing
                } else {
                    let new_id = excluded_arms_pool.len();
                    excluded_arms_pool.push(Rc::clone(&rc));
                    excluded_arms_id_by_map.insert(rc, new_id);
                    new_id
                };
                excluded_arms_cache.insert((start_comp, target_key), id);
                id
            };

        let first_asset_is_picture =
            matches!(self.assets.first(), Some(SceneAsset::Picture { .. }));
        let first_asset_is_font = matches!(
            self.assets.first(),
            Some(SceneAsset::Font { .. } | SceneAsset::PlatformFont { .. })
        );
        let picture_names: HashSet<&str> = if first_asset_is_picture {
            self.assets
                .iter()
                .filter_map(|a| match a {
                    SceneAsset::Picture { path, .. } => Some(path.as_str()),
                    _ => None,
                })
                .collect()
        } else {
            HashSet::new()
        };
        let font_names: HashSet<&str> = if first_asset_is_font {
            self.assets
                .iter()
                .filter_map(|a| match a {
                    SceneAsset::Font { .. } | SceneAsset::PlatformFont { .. } => Some(a.name()),
                    _ => None,
                })
                .collect()
        } else {
            HashSet::new()
        };
        let max_picture_name_len = picture_names.iter().map(|s| s.len()).max().unwrap_or(0);
        let max_font_name_len = font_names.iter().map(|s| s.len()).max().unwrap_or(0);
        let mut str_assigns_picture_cache: HashMap<crate::ids::StrId, bool> = HashMap::new();
        let mut str_assigns_font_cache: HashMap<crate::ids::StrId, bool> = HashMap::new();
        let mut str_assigns_picture = |str_id: crate::ids::StrId| -> bool {
            if let Some(&cached) = str_assigns_picture_cache.get(&str_id) {
                return cached;
            }
            let assigns = self.string(str_id).is_some_and(|s| {
                s.is_empty() || (s.len() <= max_picture_name_len && picture_names.contains(s))
            });
            str_assigns_picture_cache.insert(str_id, assigns);
            assigns
        };
        let str_assigns_font =
            |str_id: crate::ids::StrId,
             cache: &mut HashMap<crate::ids::StrId, bool>|
             -> bool {
                if let Some(&cached) = cache.get(&str_id) {
                    return cached;
                }
                let assigns = self
                    .string(str_id)
                    .is_some_and(|s| s.len() <= max_font_name_len && font_names.contains(s));
                cache.insert(str_id, assigns);
                assigns
            };
        enum FaceSlantIndex {
            Empty,
            AllValid,
            NoneValid,
            SortedMixed {
                start: usize,
                end: usize,
                valid: Vec<bool>,
            },
            UnsortedMixed {
                start: usize,
                end: usize,
            },
        }
        struct FaceGuaranteeIndex {
            upright: FaceSlantIndex,
            slanted: FaceSlantIndex,
        }
        let build_slant_index = |slots: &[crate::flow::FaceSlotRow],
                                 start: usize,
                                 end: usize,
                                 font_cache: &mut HashMap<crate::ids::StrId, bool>|
         -> FaceSlantIndex {
            let Some(slice) = slots.get(start..end) else {
                return FaceSlantIndex::Empty;
            };
            if slice.is_empty() {
                return FaceSlantIndex::Empty;
            }
            let mut valid = Vec::with_capacity(slice.len());
            let mut all_valid = true;
            let mut any_valid = false;
            let mut sorted_disjoint = true;
            let mut prev_max: Option<f64> = None;
            for slot in slice {
                let (lo, hi) = slot.weights;
                if lo.is_nan() || hi.is_nan() || lo > hi || prev_max.is_some_and(|p| p >= lo) {
                    sorted_disjoint = false;
                }
                prev_max = Some(hi);
                let ok = str_assigns_font(slot.asset, font_cache);
                all_valid &= ok;
                any_valid |= ok;
                valid.push(ok);
            }
            if all_valid {
                FaceSlantIndex::AllValid
            } else if !any_valid {
                FaceSlantIndex::NoneValid
            } else if sorted_disjoint {
                FaceSlantIndex::SortedMixed { start, end, valid }
            } else {
                FaceSlantIndex::UnsortedMixed { start, end }
            }
        };
        let mut face_index_cache: HashMap<u32, Option<FaceGuaranteeIndex>> = HashMap::new();
        let mut face_text_resolves_cache: HashMap<(u32, crate::ids::StrId), bool> = HashMap::new();
        let mut face_unsorted_scan_steps: usize = 0;
        let mut face_binding_guarantees_font =
            |code: Code,
             face_idx: u32,
             font_cache: &mut HashMap<crate::ids::StrId, bool>|
             -> bool {
                let Some(instrs) = self.body(code) else {
                    return false;
                };
                let text_id = match instrs {
                    [Instr::Text(id)] | [Instr::Text(id), Instr::Return] => *id,
                    _ => return false,
                };
                if let Some(&cached) = face_text_resolves_cache.get(&(face_idx, text_id)) {
                    return cached;
                }
                let face_entry = face_index_cache.entry(face_idx).or_insert_with(|| {
                    let slots = self.face_slots_of(face_idx)?;
                    let split = slots.iter().position(|s| s.italic).unwrap_or(slots.len());
                    Some(FaceGuaranteeIndex {
                        upright: build_slant_index(slots, 0, split, font_cache),
                        slanted: build_slant_index(slots, split, slots.len(), font_cache),
                    })
                });
            let resolves = if let Some(index) = face_entry.as_ref()
                && let Some(face_text) = self.string(text_id)
                && let Some((weight_str, slant_str)) = face_text.split_once(' ')
                && let Some(weight) =
                    crate::property::look::weight_written(&Value::text(weight_str))
                && let Some(slots) = self.face_slots_of(face_idx)
            {
                let italic = slant_str == crate::property::words::ITALIC;
                let chosen = match (
                    italic,
                    matches!(index.upright, FaceSlantIndex::Empty),
                    matches!(index.slanted, FaceSlantIndex::Empty),
                ) {
                    (true, _, false) | (false, true, _) => &index.slanted,
                    _ => &index.upright,
                };
                match chosen {
                    FaceSlantIndex::Empty | FaceSlantIndex::NoneValid => false,
                    FaceSlantIndex::AllValid => true,
                    FaceSlantIndex::SortedMixed { start, end, valid } => {
                        if let Some(drawn) = slots.get(*start..*end) {
                            let pos = drawn.partition_point(|slot| slot.weights.1 < weight);
                            let selected = if drawn
                                .get(pos)
                                .is_some_and(|slot| slot.weights.0 <= weight && weight <= slot.weights.1)
                            {
                                Some(pos)
                            } else {
                                let lighter = pos.checked_sub(1);
                                let heavier = (pos < drawn.len()).then_some(pos);
                                const MEDIUM_WEIGHT: f64 = 500.0;
                                if (crate::property::words::NORMAL_WEIGHT..=MEDIUM_WEIGHT)
                                    .contains(&weight)
                                {
                                    let up_to_medium = heavier.filter(|&h| {
                                        drawn
                                            .get(h)
                                            .is_some_and(|slot| slot.weights.0 <= MEDIUM_WEIGHT)
                                    });
                                    up_to_medium.or(lighter).or(heavier)
                                } else if weight < crate::property::words::NORMAL_WEIGHT {
                                    lighter.or(heavier)
                                } else {
                                    heavier.or(lighter)
                                }
                            };
                            selected
                                .and_then(|at| valid.get(at).copied())
                                .unwrap_or(false)
                        } else {
                            false
                        }
                    }
                    FaceSlantIndex::UnsortedMixed { start, end } => {
                        let span = end.saturating_sub(*start);
                        face_unsorted_scan_steps = face_unsorted_scan_steps.saturating_add(span);
                        if face_unsorted_scan_steps > MAX_ANALYZER_WORK_STEPS {
                            false
                        } else {
                            self.face_asset(face_idx, &Value::text(face_text))
                                .is_some_and(|name| {
                                    name.len() <= max_font_name_len && font_names.contains(name)
                                })
                        }
                    }
                }
            } else {
                false
            };
            face_text_resolves_cache.insert((face_idx, text_id), resolves);
            resolves
        };
        let unsigned_binding_guarantees_write = |code: Code| -> bool {
            matches!(
                self.body(code),
                Some([Instr::Number(n)] | [Instr::Number(n), Instr::Return]) if n.is_finite()
            )
        };
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        enum StaticLiteralKey {
            Number(u64),
            Bool(bool),
            Text(crate::ids::StrId),
        }
        let mut static_literal_unsigned_cache: HashMap<
            (StaticLiteralKey, UnsignedWriteKind),
            Option<u32>,
        > = HashMap::new();
        let mut resolve_static_literal_unsigned =
            |code: Code, kind: ValueKind| -> Option<Option<u32>> {
                let uk = unsigned_write_kind(kind)?;
                let key = match self.body(code)? {
                    [Instr::Number(n)] | [Instr::Number(n), Instr::Return] if n.is_finite() => {
                        StaticLiteralKey::Number(n.to_bits())
                    }
                    [Instr::Bool(b)] | [Instr::Bool(b), Instr::Return] => {
                        StaticLiteralKey::Bool(*b)
                    }
                    [Instr::Text(id)] | [Instr::Text(id), Instr::Return] => {
                        self.string(*id)?;
                        StaticLiteralKey::Text(*id)
                    }
                    _ => return None,
                };
                if let Some(&cached) = static_literal_unsigned_cache.get(&(key, uk)) {
                    return Some(cached);
                }
                let val = match key {
                    StaticLiteralKey::Number(bits) => {
                        crate::value::Number::new(f64::from_bits(bits)).map(Value::Number)?
                    }
                    StaticLiteralKey::Bool(b) => Value::Bool(b),
                    StaticLiteralKey::Text(id) => Value::text(self.string(id)?),
                };
                let written = match kind.written(&val) {
                    Some(crate::property::Written::Unsigned(ord)) => Some(ord),
                    _ => None,
                };
                static_literal_unsigned_cache.insert((key, uk), written);
                Some(written)
            };
        #[derive(Default)]
        struct LiteralCompatCache {
            gradients: HashMap<crate::StrId, Option<Vec<crate::property::gradient::DrawnStop>>>,
            text_kinds: HashMap<crate::StrId, Vec<(ValueKind, bool)>>,
        }
        let mut literal_compat_cache = LiteralCompatCache::default();

        // Precompute once-per-binding sibling compatibility in O(|targets|)
        // rather than re-scanning the target group for every target (O(|targets|^2)).
        enum GroupWriteCompat {
            Single,
            Number { all_accept: bool },
            Text { non_face_ok: bool, unique_face: Option<Option<u32>> },
            DynamicText { all_accept: bool },
            None,
        }
        impl GroupWriteCompat {
            fn compute(
                t: &Tables,
                code: Code,
                kinds: impl Iterator<Item = ValueKind>,
                cache: &mut LiteralCompatCache,
            ) -> Self {
                let mut iter = kinds.peekable();
                let Some(first) = iter.next() else {
                    return Self::Single;
                };
                if iter.peek().is_none() {
                    return Self::Single;
                }
                let all_kinds = std::iter::once(first).chain(iter);
                match t.body(code) {
                    Some([Instr::Number(n)] | [Instr::Number(n), Instr::Return]) if n.is_finite() => {
                        let Some(num) = crate::value::Number::new(*n) else {
                            return Self::None;
                        };
                        let val = Value::Number(num);
                        let mut checked: Vec<ValueKind> = Vec::new();
                        let mut all_accept = true;
                        for k in all_kinds {
                            match k {
                                ValueKind::ImageAsset | ValueKind::VideoAsset | ValueKind::Face(_) => {
                                    all_accept = false;
                                    break;
                                }
                                ValueKind::Unsigned | ValueKind::Text | ValueKind::TextRole => {}
                                other => {
                                    if !checked.contains(&other) {
                                        if other.written(&val).is_none() {
                                            all_accept = false;
                                            break;
                                        }
                                        checked.push(other);
                                    }
                                }
                            }
                        }
                        Self::Number { all_accept }
                    }
                    Some([Instr::Text(text_id)] | [Instr::Text(text_id), Instr::Return]) => {
                        let Some(text) = t.string(*text_id) else {
                            return Self::None;
                        };
                        let mut text_val: Option<Value> = None;
                        let mut checked: Vec<ValueKind> = Vec::new();
                        let mut non_face_ok = true;
                        let mut unique_face: Option<Option<u32>> = None;
                        for k in all_kinds {
                            match k {
                                ValueKind::Face(f) => {
                                    unique_face = match unique_face {
                                        None => Some(Some(f)),
                                        Some(Some(prev)) if prev == f => Some(Some(f)),
                                        _ => Some(None),
                                    };
                                }
                                ValueKind::ImageAsset
                                | ValueKind::VideoAsset
                                | ValueKind::Text
                                | ValueKind::TextRole
                                | ValueKind::Enablable
                                | ValueKind::FlightKey => {}
                                ValueKind::GradientStop { stop, after } => {
                                    let drawn = cache.gradients.entry(*text_id).or_insert_with(|| {
                                        crate::property::gradient::drawn_from(text)
                                    });
                                    if drawn
                                        .as_ref()
                                        .and_then(|g| {
                                            crate::property::gradient::stop_color(g, stop, after)
                                        })
                                        .is_none()
                                    {
                                        non_face_ok = false;
                                        break;
                                    }
                                }
                                other => {
                                    if !checked.contains(&other) {
                                        let entries =
                                            cache.text_kinds.entry(*text_id).or_default();
                                        let ok = if let Some(&(_, cached)) =
                                            entries.iter().find(|&&(kind, _)| kind == other)
                                        {
                                            cached
                                        } else {
                                            let val =
                                                text_val.get_or_insert_with(|| Value::text(text));
                                            let res = other.written(val).is_some();
                                            entries.push((other, res));
                                            res
                                        };
                                        if !ok {
                                            non_face_ok = false;
                                            break;
                                        }
                                        checked.push(other);
                                    }
                                }
                            }
                        }
                        Self::Text { non_face_ok, unique_face }
                    }
                    _ => {
                        let all_accept = all_kinds.into_iter().all(|k| {
                            matches!(
                                k,
                                ValueKind::ImageAsset
                                    | ValueKind::VideoAsset
                                    | ValueKind::Text
                                    | ValueKind::TextRole
                                    | ValueKind::Enablable
                                    | ValueKind::FlightKey
                            )
                        });
                        Self::DynamicText { all_accept }
                    }
                }
            }

            fn allows(&self, primary_kind: ValueKind) -> bool {
                match *self {
                    Self::Single => true,
                    Self::Number { all_accept } => all_accept,
                    Self::Text { non_face_ok, unique_face } => {
                        if !non_face_ok {
                            return false;
                        }
                        match primary_kind {
                            ValueKind::ImageAsset | ValueKind::VideoAsset => unique_face.is_none(),
                            ValueKind::Face(f) => unique_face == Some(Some(f)),
                            _ => false,
                        }
                    }
                    Self::DynamicText { all_accept } => {
                        all_accept
                            && matches!(
                                primary_kind,
                                ValueKind::ImageAsset | ValueKind::VideoAsset
                            )
                    }
                    Self::None => false,
                }
            }
        }
        // Mirror `primer_plan::load_view::object_arms` so bindings skipped by
        // `nux-machine/src/view.rs` (`When::EveryFrame`, or sitting beneath an
        // arm that may be hidden while the target element/site arm is made)
        // never suppress implicit engine default asset ordinal `0`.
        let file_object_arm = |comp_id: ComponentId, obj_id: ObjectId| -> Option<ArmId> {
            self.object_arms
                .binary_search_by(|one| (one.component, one.object).cmp(&(comp_id, obj_id)))
                .ok()
                .and_then(|at| self.object_arms.get(at))
                .map(|one| one.arm)
        };
        let mut element_arms: Vec<Option<ArmId>> = Vec::new();
        let mut element_of_object: HashMap<(ComponentId, ObjectId), ElementId> = HashMap::new();
        if first_asset_is_picture || first_asset_is_font {
            element_arms.reserve(self.elements.len());
            for (idx, element) in self.elements.iter().enumerate() {
                let arm = match element.at {
                    ElementAt::Arm(arm) => Some(arm),
                    ElementAt::Instance { holder, .. } => file_object_arm(element.component, holder),
                    ElementAt::Under { element: above, .. } => {
                        element_arms.get(above.index()).copied().flatten()
                    }
                };
                element_arms.push(arm);
                if let Ok(el_u32) = u32::try_from(idx) {
                    let el_id = ElementId(el_u32);
                    for obj_id in element.objects.iter() {
                        if let Some(Some(named)) =
                            self.element_objects.get(obj_id.index()).map(|o| o.object)
                        {
                            element_of_object.insert((element.component, named), el_id);
                        }
                    }
                }
            }
        }
        let binding_arm_of = |comp_id: ComponentId, obj_id: ObjectId| -> Option<ArmId> {
            if let Some(&el_id) = element_of_object.get(&(comp_id, obj_id)) {
                element_arms.get(el_id.index()).copied().flatten()
            } else {
                file_object_arm(comp_id, obj_id)
            }
        };
        let mut bound_image_targets: HashSet<(ElementId, u32)> = HashSet::new();
        let mut bound_font_targets: HashSet<(ElementId, u32)> = HashSet::new();
        if first_asset_is_picture || first_asset_is_font {
            for &comp_id in &components {
                if let Some(comp_row) = self.components.get(comp_id.index())
                    && let Some(bindings) = self.bindings_of(comp_id)
                {
                    for (offset, binding) in bindings.iter().enumerate() {
                        if binding.when == When::EveryFrame {
                            continue;
                        }
                        let Ok(offset_u32) = u32::try_from(offset) else {
                            continue;
                        };
                        let Some(binding_id) = comp_row.bindings.nth(offset_u32) else {
                            continue;
                        };
                        let targets = self.binding_targets_of(binding_id);
                        if targets.is_empty() {
                            continue;
                        }
                        let b_arm = binding_arm_of(comp_id, binding.object);
                        let mut group_compat: Option<GroupWriteCompat> = None;
                        for row in targets {
                            if let Some(arm) = b_arm
                                && element_arms.get(row.element.index()).copied().flatten()
                                    != Some(arm)
                            {
                                continue;
                            }
                            if first_asset_is_picture
                                && row.property == PROP_IMAGE_ASSET_ID
                                && match row.kind {
                                    ValueKind::Unsigned => {
                                        unsigned_binding_guarantees_write(binding.value)
                                    }
                                    ValueKind::ImageAsset | ValueKind::VideoAsset => true,
                                    _ => false,
                                }
                                && group_compat
                                    .get_or_insert_with(|| {
                                        GroupWriteCompat::compute(
                                            self,
                                            binding.value,
                                            targets.iter().map(|t| t.kind),
                                            &mut literal_compat_cache,
                                        )
                                    })
                                    .allows(row.kind)
                            {
                                bound_image_targets.insert((row.element, row.position));
                            } else if first_asset_is_font
                                && row.property == PROP_TEXT_STYLE_FONT_ASSET_ID
                                && match row.kind {
                                    ValueKind::Unsigned => {
                                        unsigned_binding_guarantees_write(binding.value)
                                    }
                                    ValueKind::Face(face_idx) => face_binding_guarantees_font(
                                        binding.value,
                                        face_idx,
                                        &mut str_assigns_font_cache,
                                    ),
                                    _ => false,
                                }
                                && group_compat
                                    .get_or_insert_with(|| {
                                        GroupWriteCompat::compute(
                                            self,
                                            binding.value,
                                            targets.iter().map(|t| t.kind),
                                            &mut literal_compat_cache,
                                        )
                                    })
                                    .allows(row.kind)
                            {
                                bound_font_targets.insert((row.element, row.position));
                            }
                        }
                    }
                }
            }
        }

        let mut record_asset_ref =
            |asset_ref: ConstantAssetRef, used: &mut BTreeSet<u32>| -> bool {
                match asset_ref {
                    ConstantAssetRef::Named(str_id, target) => record_str_id(str_id, target, used),
                    ConstantAssetRef::Numeric(ord, target) => {
                        if let Some(asset) = self.assets.get(ord as usize)
                            && target.matches_asset(asset)
                        {
                            used.insert(ord);
                            matches!(asset, SceneAsset::Script { .. })
                        } else {
                            false
                        }
                    }
                }
            };

        let mut has_dynamic_picture = false;
        let mut has_dynamic_video = false;
        let mut has_dynamic_font = false;
        let mut has_dynamic_shader = false;
        let mut has_dynamic_model3d = false;
        let mut has_dynamic_script = false;
        let mut has_dynamic_any_asset = false;
        let mut discovered_artboard_targets: BTreeSet<ComponentId> = BTreeSet::new();

        let empty_root_indices: HashMap<ElementId, u32> = HashMap::new();
        for &comp_id in &components {
            let comp_overrides = must_overridden.get(&comp_id);
            let comp_wrapper_arm = single_use_wrapper_cache
                .get(&comp_id)
                .copied()
                .flatten()
                .map(|(arm_id, _)| arm_id);
            let comp_root_indices = comp_root_indices_by_comp
                .get(&comp_id)
                .unwrap_or(&empty_root_indices);

            // 2a. Element object constants & exit animations.
            let mut assigned_image_objects: HashSet<(ElementId, u32)> = HashSet::new();
            let first_el = self.elements.partition_point(|e| e.component < comp_id);
            let end_el = self.elements.partition_point(|e| e.component <= comp_id);
            if let Some(elements) = self.elements.get(first_el..end_el) {
                for (el_offset, element) in elements.iter().enumerate() {
                    let el_id = u32::try_from(first_el.saturating_add(el_offset))
                        .ok()
                        .map(ElementId);
                    let root_idx = el_id.and_then(|id| comp_root_indices.get(&id).copied());
                    for (pos_idx, obj_id) in element.objects.iter().enumerate() {
                        let position = u32::try_from(pos_idx).ok();
                        let obj_kind = self.element_objects.get(obj_id.index()).map(|o| o.kind);
                        if obj_kind == Some(SCENE3D_KIND) {
                            has_scene3d = true;
                        }
                        let mut image_asset_assigned = false;
                        let mut font_asset_assigned = false;
                        if let Some(constants) = self.constants_of(obj_id.0) {
                            for constant in constants {
                                if let (Some(r_idx), Some(pos), Some(overrides)) =
                                    (root_idx, position, comp_overrides)
                                    && overrides.contains(&(r_idx, pos, constant.property))
                                {
                                    continue;
                                }
                                if obj_kind == Some(IMAGE_KIND)
                                    && constant.property == PROP_IMAGE_ASSET_ID
                                {
                                    match constant.value {
                                        EngineValue::Unsigned(_) => image_asset_assigned = true,
                                        EngineValue::Asset(str_id)
                                            if str_assigns_picture(str_id) =>
                                        {
                                            image_asset_assigned = true;
                                        }
                                        _ => {}
                                    }
                                } else if is_text_style_kind(obj_kind)
                                    && constant.property == PROP_TEXT_STYLE_FONT_ASSET_ID
                                {
                                    match constant.value {
                                        EngineValue::Unsigned(_) => font_asset_assigned = true,
                                        EngineValue::Asset(str_id)
                                            if str_assigns_font(
                                                str_id,
                                                &mut str_assigns_font_cache,
                                            ) =>
                                        {
                                            font_asset_assigned = true;
                                        }
                                        _ => {}
                                    }
                                }
                                if let Some(asset_ref) = constant_asset_ref(
                                    obj_kind,
                                    constant.property,
                                    &constant.value,
                                ) {
                                    let is_script = record_asset_ref(asset_ref, &mut used);
                                    if !has_canvas_script
                                        && is_script
                                        && (obj_kind == Some(SCRIPTED_DRAWABLE_KIND)
                                            || (obj_kind != Some(SCENE3D_KIND)
                                                && matches!(
                                                    constant.value,
                                                    EngineValue::Asset(_) | EngineValue::Unsigned(_)
                                                )))
                                    {
                                        has_canvas_script = true;
                                    }
                                }
                            }
                        }
                        // `nux-engine/src/media.rs::alloc_image` and
                        // `text.rs::alloc_style` initialize `asset_id` /
                        // `font_asset_id` to ordinal `0`. When no constant,
                        // binding, or site override replaces it, ordinal `0` is
                        // resolved directly by the engine if its kind matches.
                        if first_asset_is_picture && obj_kind == Some(IMAGE_KIND) {
                            if image_asset_assigned {
                                if let (Some(eid), Some(pos)) = (el_id, position) {
                                    assigned_image_objects.insert((eid, pos));
                                }
                            } else {
                                let overridden = matches!(
                                    (root_idx, position, comp_overrides),
                                    (Some(r_idx), Some(pos), Some(ov))
                                        if ov.contains(&(r_idx, pos, PROP_IMAGE_ASSET_ID))
                                );
                                let bound = matches!(
                                    (el_id, position),
                                    (Some(eid), Some(pos))
                                        if bound_image_targets.contains(&(eid, pos))
                                );
                                if !overridden && !bound {
                                    used.insert(0);
                                }
                            }
                        } else if first_asset_is_font
                            && is_text_style_kind(obj_kind)
                            && !font_asset_assigned
                        {
                            let overridden = matches!(
                                (root_idx, position, comp_overrides),
                                (Some(r_idx), Some(pos), Some(ov))
                                    if ov.contains(&(r_idx, pos, PROP_TEXT_STYLE_FONT_ASSET_ID))
                            );
                            let bound = matches!(
                                (el_id, position),
                                (Some(eid), Some(pos))
                                    if bound_font_targets.contains(&(eid, pos))
                            );
                            if !overridden && !bound {
                                used.insert(0);
                            }
                        }
                    }
                }
                if let (Ok(first_el_u32), Ok(end_el_u32)) =
                    (u32::try_from(first_el), u32::try_from(end_el))
                {
                    let first_exit = self
                        .exit_animations
                        .partition_point(|row| row.element < ElementId(first_el_u32));
                    let end_exit = self
                        .exit_animations
                        .partition_point(|row| row.element < ElementId(end_el_u32));
                    if let Some(exits) = self.exit_animations.get(first_exit..end_exit) {
                        for exit in exits {
                            for obj_id in exit.objects.iter() {
                                let obj_kind =
                                    self.exit_objects.get(obj_id.index()).map(|o| o.kind);
                                if let Some(constants) = self.exit_constants_of(obj_id.0) {
                                    for constant in constants {
                                        if let Some(asset_ref) = constant_asset_ref(
                                            obj_kind,
                                            constant.property,
                                            &constant.value,
                                        ) {
                                            let _ = record_asset_ref(asset_ref, &mut used);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 2b. Site constants on regions/arms.
            let mut assigned_site_images: HashSet<(ArmId, u32, u32)> = HashSet::new();
            if let Some(regions) = self.regions_of(comp_id) {
                for region in regions {
                    for arm_id in region.arms.iter() {
                        if let Some(site_constants) = self.site_constants_of(arm_id) {
                            for constant in site_constants {
                                if comp_wrapper_arm == Some(arm_id)
                                    && comp_overrides.is_some_and(|overrides| {
                                        overrides.contains(&(
                                            constant.root,
                                            constant.position,
                                            constant.property,
                                        ))
                                    })
                                {
                                    continue;
                                }
                                let obj_kind = match constant.value {
                                    EngineValue::Asset(_)
                                    | EngineValue::Text(_)
                                    | EngineValue::Unsigned(_) => self.resolve_site_target_obj_kind(
                                        arm_id,
                                        constant.root,
                                        constant.position,
                                        &mut direct_roots_cache,
                                        &mut resolved_site_roots_cache,
                                    ),
                                    _ if (first_asset_is_picture
                                        && constant.property == PROP_IMAGE_ASSET_ID)
                                        || (first_asset_is_font
                                            && constant.property
                                                == PROP_TEXT_STYLE_FONT_ASSET_ID) =>
                                    {
                                        self.resolve_site_target_obj_kind(
                                            arm_id,
                                            constant.root,
                                            constant.position,
                                            &mut direct_roots_cache,
                                            &mut resolved_site_roots_cache,
                                        )
                                    }
                                    _ => None,
                                };
                                let site_assigns_image = first_asset_is_picture
                                    && obj_kind == Some(IMAGE_KIND)
                                    && constant.property == PROP_IMAGE_ASSET_ID
                                    && (matches!(constant.value, EngineValue::Unsigned(_))
                                        || matches!(
                                            constant.value,
                                            EngineValue::Asset(str_id) if str_assigns_picture(str_id)
                                        ));
                                if site_assigns_image {
                                    assigned_site_images.insert((
                                        arm_id,
                                        constant.root,
                                        constant.position,
                                    ));
                                }
                                if (first_asset_is_picture
                                    && obj_kind == Some(IMAGE_KIND)
                                    && constant.property == PROP_IMAGE_ASSET_ID
                                    && !site_assigns_image)
                                    || (first_asset_is_font
                                        && is_text_style_kind(obj_kind)
                                        && constant.property == PROP_TEXT_STYLE_FONT_ASSET_ID
                                        && !matches!(constant.value, EngineValue::Unsigned(_))
                                        && !matches!(
                                            constant.value,
                                            EngineValue::Asset(str_id) if str_assigns_font(str_id, &mut str_assigns_font_cache)
                                        ))
                                {
                                    used.insert(0);
                                }
                                if let Some(asset_ref) = constant_asset_ref(
                                    obj_kind,
                                    constant.property,
                                    &constant.value,
                                ) {
                                    let is_script = record_asset_ref(asset_ref, &mut used);
                                    if !has_canvas_script
                                        && is_script
                                        && (obj_kind == Some(SCRIPTED_DRAWABLE_KIND)
                                            || (obj_kind != Some(SCENE3D_KIND)
                                                && matches!(
                                                    constant.value,
                                                    EngineValue::Asset(_) | EngineValue::Unsigned(_)
                                                )))
                                    {
                                        has_canvas_script = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 2c. Command-route follow motions.
            for follow in self.follows_of(comp_id) {
                for part_id in follow.parts.iter() {
                    let obj_kind = self.follow_parts.get(part_id.index()).map(|p| p.kind);
                    if let Some(constants) = self.follow_constants_of(part_id) {
                        for constant in constants {
                            if let Some(asset_ref) = constant_asset_ref(
                                obj_kind,
                                constant.property,
                                &constant.value,
                            ) {
                                let _ = record_asset_ref(asset_ref, &mut used);
                            }
                        }
                    }
                }
            }

            // 2d. Command-route time-based motions.
            for motion in self.motions_of(comp_id) {
                for part_id in motion.parts.iter() {
                    let obj_kind = self.motion_parts.get(part_id.index()).map(|p| p.kind);
                    if let Some(constants) = self.motion_constants_of(part_id) {
                        for constant in constants {
                            if let Some(asset_ref) = constant_asset_ref(
                                obj_kind,
                                constant.property,
                                &constant.value,
                            ) {
                                let _ = record_asset_ref(asset_ref, &mut used);
                            }
                        }
                    }
                }
            }

            // 2e. Bindings (ValueKind::Face, ValueKind::ImageAsset, ValueKind::VideoAsset,
            //     ValueKind::Text on engine text-valued asset properties, and
            //     ValueKind::Unsigned on numeric asset-ID properties).
            if let Some(comp_row) = self.components.get(comp_id.index())
                && let Some(bindings) = self.bindings_of(comp_id)
            {
                for (offset, binding) in bindings.iter().enumerate() {
                    let Ok(offset_u32) = u32::try_from(offset) else {
                        continue;
                    };
                    let Some(binding_id) = comp_row.bindings.nth(offset_u32) else {
                        continue;
                    };
                    // Group asset-bearing targets by their interned placement
                    // exclusion ID so masked placements drop only the targets
                    // they override without cloning exclusion maps.
                    let mut grouped_targets: BTreeMap<usize, TargetAssetFlags> = BTreeMap::new();
                    let mut needs_default_font = false;
                    let mut needs_default_image = false;
                    let mut record_target =
                        |kind: ValueKind,
                         obj_kind: Option<u16>,
                         property: u16,
                         excluded_id: usize,
                         image_already_assigned: bool| match kind {
                            ValueKind::Face(face_idx) => {
                                let is_artboard_target = property
                                    == SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                                    && (obj_kind.is_none() || is_script_input_kind(obj_kind));
                                let target = engine_unsigned_asset_target(obj_kind, property)
                                    .unwrap_or(AssetPropTarget::Font);
                                if is_artboard_target
                                    && expanded_step2_artboard_faces.insert(face_idx)
                                {
                                    let targets = self.face_artboards_cached(
                                        face_idx,
                                        &mut artboard_ref_cache,
                                        &mut face_artboards_cache,
                                    );
                                    for comp_target in targets {
                                        if !visited
                                            .get(comp_target.index())
                                            .copied()
                                            .unwrap_or(false)
                                            || !unplaced_components.contains(&comp_target)
                                        {
                                            discovered_artboard_targets.insert(comp_target);
                                        }
                                    }
                                }
                                if visited_faces.insert((face_idx, target))
                                    && let Some(slots) = self.face_slots_of(face_idx)
                                {
                                    for slot in slots {
                                        let is_script = record_asset_ref(
                                            ConstantAssetRef::Named(slot.asset, target),
                                            &mut used,
                                        );
                                        if !has_canvas_script
                                            && is_script
                                            && (obj_kind == Some(SCRIPTED_DRAWABLE_KIND)
                                                || obj_kind != Some(SCENE3D_KIND))
                                        {
                                            has_canvas_script = true;
                                        }
                                    }
                                }
                            }
                            ValueKind::ImageAsset | ValueKind::VideoAsset => {
                                if property == SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                                    && (obj_kind.is_none() || is_script_input_kind(obj_kind))
                                {
                                    // Static literal `"nux:component:<id>"` bindings were
                                    // already expanded transitively in Step 1's worklist.
                                    let handled_in_step1 = matches!(
                                        self.body(binding.value),
                                        Some(
                                            [Instr::Text(_)]
                                                | [Instr::Text(_), Instr::Return]
                                        )
                                    );
                                    if !handled_in_step1 {
                                        let flags = grouped_targets.entry(excluded_id).or_default();
                                        flags.is_artboard = true;
                                    }
                                    if is_script_input_kind(obj_kind) {
                                        return;
                                    }
                                }
                                let target = match (obj_kind, property) {
                                    (None, PROP_IMAGE_ASSET_ID) => match kind {
                                        ValueKind::ImageAsset => AssetPropTarget::Image,
                                        ValueKind::VideoAsset => AssetPropTarget::Video,
                                        _ => AssetPropTarget::Any,
                                    },
                                    _ => engine_unsigned_asset_target(obj_kind, property)
                                        .unwrap_or(match kind {
                                            ValueKind::ImageAsset => AssetPropTarget::Image,
                                            ValueKind::VideoAsset => AssetPropTarget::Video,
                                            _ => AssetPropTarget::Any,
                                        }),
                                };
                                let flags = grouped_targets.entry(excluded_id).or_default();
                                if first_asset_is_picture
                                    && obj_kind == Some(IMAGE_KIND)
                                    && property == PROP_IMAGE_ASSET_ID
                                    && !image_already_assigned
                                {
                                    flags.check_default_image = true;
                                }
                                match target {
                                    AssetPropTarget::Image => flags.is_image = true,
                                    AssetPropTarget::Video => flags.is_video = true,
                                    AssetPropTarget::ImageOrVideo => {
                                        flags.is_image = true;
                                        flags.is_video = true;
                                    }
                                    AssetPropTarget::Font => flags.is_font = true,
                                    AssetPropTarget::Shader => flags.is_shader = true,
                                    AssetPropTarget::Model3d => flags.is_model3d = true,
                                    AssetPropTarget::Script => {
                                        flags.is_script = true;
                                        if obj_kind == Some(SCRIPTED_DRAWABLE_KIND)
                                            || obj_kind != Some(SCENE3D_KIND)
                                        {
                                            has_canvas_script = true;
                                        }
                                    }
                                    AssetPropTarget::Any => flags.is_any_asset = true,
                                }
                            }
                            ValueKind::Text => {
                                if let Some(target) = engine_text_asset_target(obj_kind, property) {
                                    let flags = grouped_targets.entry(excluded_id).or_default();
                                    match target {
                                        AssetPropTarget::Image => flags.is_image = true,
                                        AssetPropTarget::Video => flags.is_video = true,
                                        AssetPropTarget::ImageOrVideo => {
                                            flags.is_image = true;
                                            flags.is_video = true;
                                        }
                                        AssetPropTarget::Font => {}
                                        AssetPropTarget::Shader => flags.is_shader = true,
                                        AssetPropTarget::Model3d => flags.is_model3d = true,
                                        AssetPropTarget::Script => flags.is_script = true,
                                        AssetPropTarget::Any => flags.is_any_asset = true,
                                    }
                                }
                            }
                            other if value_kind_may_write_unsigned(other) => {
                                if let Some(target) =
                                    engine_unsigned_asset_target(obj_kind, property)
                                {
                                    if let Some(maybe_ord) =
                                        resolve_static_literal_unsigned(binding.value, other)
                                    {
                                        if let Some(ord) = maybe_ord {
                                            let is_script = record_asset_ref(
                                                ConstantAssetRef::Numeric(ord, target),
                                                &mut used,
                                            );
                                            if !has_canvas_script
                                                && is_script
                                                && (obj_kind == Some(SCRIPTED_DRAWABLE_KIND)
                                                    || obj_kind != Some(SCENE3D_KIND))
                                            {
                                                has_canvas_script = true;
                                            }
                                        }
                                    } else {
                                        match target {
                                            AssetPropTarget::Image => has_dynamic_picture = true,
                                            AssetPropTarget::Video => has_dynamic_video = true,
                                            AssetPropTarget::ImageOrVideo => {
                                                has_dynamic_picture = true;
                                                has_dynamic_video = true;
                                            }
                                            AssetPropTarget::Font => has_dynamic_font = true,
                                            AssetPropTarget::Shader => has_dynamic_shader = true,
                                            AssetPropTarget::Model3d => has_dynamic_model3d = true,
                                            AssetPropTarget::Script => {
                                                has_dynamic_script = true;
                                                if obj_kind == Some(SCRIPTED_DRAWABLE_KIND)
                                                    || obj_kind != Some(SCENE3D_KIND)
                                                {
                                                    has_canvas_script = true;
                                                }
                                            }
                                            AssetPropTarget::Any => has_dynamic_any_asset = true,
                                        }
                                    }
                                }
                            }
                            _ => {}
                        };
                    for row in self.binding_targets_of(binding_id) {
                        let root_idx = comp_root_indices.get(&row.element).copied();
                        if let (Some(r_idx), Some(overrides)) = (root_idx, comp_overrides)
                            && overrides.contains(&(r_idx, row.position, row.property))
                        {
                            continue;
                        }
                        if !matches!(
                            row.kind,
                            ValueKind::Face(_)
                                | ValueKind::ImageAsset
                                | ValueKind::VideoAsset
                                | ValueKind::Text
                        ) && !value_kind_may_write_unsigned(row.kind)
                        {
                            continue;
                        }
                        let obj_kind = if matches!(
                            row.kind,
                            ValueKind::Face(_)
                                | ValueKind::ImageAsset
                                | ValueKind::VideoAsset
                                | ValueKind::Text
                        ) || value_kind_may_write_unsigned(row.kind)
                        {
                            self.elements
                                .get(row.element.index())
                                .filter(|el| el.component == comp_id)
                                .and_then(|el| el.objects.nth(row.position))
                                .and_then(|oid| self.element_objects.get(oid.index()))
                                .map(|o| o.kind)
                        } else {
                            None
                        };
                        let is_media_binding = matches!(
                            row.kind,
                            ValueKind::ImageAsset | ValueKind::VideoAsset
                        ) || (matches!(row.kind, ValueKind::Text)
                            && engine_text_asset_target(obj_kind, row.property).is_some());
                        let excluded_id = if is_media_binding
                            && let Some(r_idx) = root_idx
                        {
                            compute_excluded_arms(
                                comp_id,
                                (r_idx, row.position, row.property),
                                &mut excluded_arms_pool,
                            )
                        } else {
                            0
                        };
                        let image_already_assigned = first_asset_is_picture
                            && row.property == PROP_IMAGE_ASSET_ID
                            && assigned_image_objects.contains(&(row.element, row.position));
                        record_target(
                            row.kind,
                            obj_kind,
                            row.property,
                            excluded_id,
                            image_already_assigned,
                        );
                    }
                    let site_targets = self.site_targets_of(binding_id);
                    let site_b_arm = if !site_targets.is_empty()
                        && (first_asset_is_picture || first_asset_is_font)
                    {
                        binding_arm_of(comp_id, binding.object)
                    } else {
                        None
                    };
                    let mut site_group_compat: Option<GroupWriteCompat> = None;
                    for row in site_targets {
                        if comp_wrapper_arm == Some(row.arm)
                            && comp_overrides.is_some_and(|overrides| {
                                overrides.contains(&(row.root, row.position, row.property))
                            })
                        {
                            continue;
                        }
                        let check_default_font = first_asset_is_font
                            && row.property == PROP_TEXT_STYLE_FONT_ASSET_ID;
                        let check_default_image = first_asset_is_picture
                            && row.property == PROP_IMAGE_ASSET_ID;
                        let may_write_asset = matches!(
                            row.kind,
                            ValueKind::Face(_)
                                | ValueKind::ImageAsset
                                | ValueKind::VideoAsset
                                | ValueKind::Text
                        ) || value_kind_may_write_unsigned(row.kind);
                        if !check_default_font && !check_default_image && !may_write_asset {
                            continue;
                        }
                        let obj_kind = if check_default_font
                            || check_default_image
                            || matches!(
                                row.kind,
                                ValueKind::Face(_)
                                    | ValueKind::ImageAsset
                                    | ValueKind::VideoAsset
                                    | ValueKind::Text
                            )
                            || value_kind_may_write_unsigned(row.kind)
                        {
                            self.resolve_site_target_obj_kind(
                                row.arm,
                                row.root,
                                row.position,
                                &mut direct_roots_cache,
                                &mut resolved_site_roots_cache,
                            )
                        } else {
                            None
                        };
                        let binding_runs_for_site_arm = binding.when != When::EveryFrame
                            && site_b_arm.is_none_or(|arm| arm == row.arm);
                        if check_default_font
                            && is_text_style_kind(obj_kind)
                            && !(binding_runs_for_site_arm
                                && match row.kind {
                                    ValueKind::Unsigned => {
                                        unsigned_binding_guarantees_write(binding.value)
                                    }
                                    ValueKind::Face(face_idx) => face_binding_guarantees_font(
                                        binding.value,
                                        face_idx,
                                        &mut str_assigns_font_cache,
                                    ),
                                    _ => false,
                                }
                                && site_group_compat
                                    .get_or_insert_with(|| {
                                        GroupWriteCompat::compute(
                                            self,
                                            binding.value,
                                            site_targets.iter().map(|t| t.kind),
                                            &mut literal_compat_cache,
                                        )
                                    })
                                    .allows(row.kind))
                        {
                            needs_default_font = true;
                        }
                        let site_image_assigned = check_default_image
                            && assigned_site_images.contains(&(
                                row.arm,
                                row.root,
                                row.position,
                            ));
                        if check_default_image
                            && obj_kind == Some(IMAGE_KIND)
                            && !site_image_assigned
                            && !(binding_runs_for_site_arm
                                && match row.kind {
                                    ValueKind::Unsigned => {
                                        unsigned_binding_guarantees_write(binding.value)
                                    }
                                    ValueKind::ImageAsset | ValueKind::VideoAsset => true,
                                    _ => false,
                                }
                                && site_group_compat
                                    .get_or_insert_with(|| {
                                        GroupWriteCompat::compute(
                                            self,
                                            binding.value,
                                            site_targets.iter().map(|t| t.kind),
                                            &mut literal_compat_cache,
                                        )
                                    })
                                    .allows(row.kind))
                        {
                            needs_default_image = true;
                        }
                        let is_media_binding = matches!(
                            row.kind,
                            ValueKind::ImageAsset | ValueKind::VideoAsset
                        ) || (matches!(row.kind, ValueKind::Text)
                            && engine_text_asset_target(obj_kind, row.property).is_some());
                        let excluded_id = if is_media_binding && comp_wrapper_arm == Some(row.arm) {
                            compute_excluded_arms(
                                comp_id,
                                (row.root, row.position, row.property),
                                &mut excluded_arms_pool,
                            )
                        } else {
                            0
                        };
                        record_target(
                            row.kind,
                            obj_kind,
                            row.property,
                            excluded_id,
                            site_image_assigned,
                        );
                    }
                    if needs_default_font || needs_default_image {
                        used.insert(0);
                    }
                    for (excluded_id, flags) in grouped_targets {
                        if flags.any() {
                            media_bindings.push(MediaBinding {
                                component: comp_id,
                                code: binding.value,
                                from_ancestor: false,
                                for_region: None,
                                excluded_arms_id: excluded_id,
                                is_image: flags.is_image,
                                is_video: flags.is_video,
                                is_font: flags.is_font,
                                is_shader: flags.is_shader,
                                is_model3d: flags.is_model3d,
                                is_script: flags.is_script,
                                is_any_asset: flags.is_any_asset,
                                is_artboard: flags.is_artboard,
                                check_default_image: flags.check_default_image,
                            });
                        }
                    }
                }
            }
        }

        // 2e-ext. For direct component queries (`ScreenTarget::Component`), scan
        // site constants and site-target bindings on external incoming placement
        // arms (whose owners are outside `components`) so caller-supplied
        // placement overrides are included without pulling unrelated parent assets.
        if !incoming_placement_arms.is_empty() {
            let mut external_arms_by_owner: BTreeMap<
                ComponentId,
                Vec<(ArmId, Option<RegionId>)>,
            > = BTreeMap::new();
            for &(arm_id, owner_comp, for_region) in &incoming_placement_arms {
                if visited.get(owner_comp.index()).copied().unwrap_or(false) {
                    continue;
                }
                external_arms_by_owner
                    .entry(owner_comp)
                    .or_default()
                    .push((arm_id, for_region));
            }
            for (owner_comp, arms) in external_arms_by_owner {
                let owner_overrides = must_overridden.get(&owner_comp);
                let owner_wrapper_arm = single_use_wrapper_cache
                    .get(&owner_comp)
                    .copied()
                    .flatten()
                    .map(|(arm_id, _)| arm_id);
                let arm_for_region: HashMap<ArmId, Option<RegionId>> =
                    arms.iter().copied().collect();
                let mut assigned_anc_site_images: HashSet<(ArmId, u32, u32)> = HashSet::new();
                for &(arm_id, _) in &arms {
                    if let Some(site_constants) = self.site_constants_of(arm_id) {
                        for constant in site_constants {
                            if owner_wrapper_arm == Some(arm_id)
                                && owner_overrides.is_some_and(|ov| {
                                    ov.contains(&(
                                        constant.root,
                                        constant.position,
                                        constant.property,
                                    ))
                                })
                            {
                                continue;
                            }
                            let obj_kind = match constant.value {
                                EngineValue::Asset(_)
                                | EngineValue::Text(_)
                                | EngineValue::Unsigned(_) => self.resolve_site_target_obj_kind(
                                    arm_id,
                                    constant.root,
                                    constant.position,
                                    &mut direct_roots_cache,
                                    &mut resolved_site_roots_cache,
                                ),
                                _ if (first_asset_is_picture
                                    && constant.property == PROP_IMAGE_ASSET_ID)
                                    || (first_asset_is_font
                                        && constant.property == PROP_TEXT_STYLE_FONT_ASSET_ID) =>
                                {
                                    self.resolve_site_target_obj_kind(
                                        arm_id,
                                        constant.root,
                                        constant.position,
                                        &mut direct_roots_cache,
                                        &mut resolved_site_roots_cache,
                                    )
                                }
                                _ => None,
                            };
                            if first_asset_is_picture
                                && obj_kind == Some(IMAGE_KIND)
                                && constant.property == PROP_IMAGE_ASSET_ID
                                && (matches!(constant.value, EngineValue::Unsigned(_))
                                    || matches!(
                                        constant.value,
                                        EngineValue::Asset(str_id) if str_assigns_picture(str_id)
                                    ))
                            {
                                assigned_anc_site_images.insert((
                                    arm_id,
                                    constant.root,
                                    constant.position,
                                ));
                            }
                            if (first_asset_is_picture
                                && obj_kind == Some(IMAGE_KIND)
                                && constant.property == PROP_IMAGE_ASSET_ID
                                && !matches!(constant.value, EngineValue::Unsigned(_))
                                && !matches!(
                                    constant.value,
                                    EngineValue::Asset(str_id) if str_assigns_picture(str_id)
                                ))
                                || (first_asset_is_font
                                    && is_text_style_kind(obj_kind)
                                    && constant.property == PROP_TEXT_STYLE_FONT_ASSET_ID
                                    && !matches!(constant.value, EngineValue::Unsigned(_))
                                    && !matches!(
                                        constant.value,
                                        EngineValue::Asset(str_id) if str_assigns_font(str_id, &mut str_assigns_font_cache)
                                    ))
                            {
                                used.insert(0);
                            }
                            if let Some(asset_ref) =
                                constant_asset_ref(obj_kind, constant.property, &constant.value)
                            {
                                let is_script = record_asset_ref(asset_ref, &mut used);
                                if !has_canvas_script
                                    && is_script
                                    && (obj_kind == Some(SCRIPTED_DRAWABLE_KIND)
                                        || (obj_kind != Some(SCENE3D_KIND)
                                            && matches!(
                                                constant.value,
                                                EngineValue::Asset(_) | EngineValue::Unsigned(_)
                                            )))
                                {
                                    has_canvas_script = true;
                                }
                            }
                        }
                    }
                }
                if let Some(comp_row) = self.components.get(owner_comp.index())
                    && let Some(bindings) = self.bindings_of(owner_comp)
                {
                    for (offset, binding) in bindings.iter().enumerate() {
                        let Ok(offset_u32) = u32::try_from(offset) else {
                            continue;
                        };
                        let Some(binding_id) = comp_row.bindings.nth(offset_u32) else {
                            continue;
                        };
                        let mut grouped_targets: BTreeMap<
                            (Option<RegionId>, usize),
                            TargetAssetFlags,
                        > = BTreeMap::new();
                        let site_targets = self.site_targets_of(binding_id);
                        let site_b_arm = if !site_targets.is_empty()
                            && (first_asset_is_picture || first_asset_is_font)
                        {
                            binding_arm_of(owner_comp, binding.object)
                        } else {
                            None
                        };
                        let mut site_group_compat: Option<GroupWriteCompat> = None;
                        for row in site_targets {
                            let Some(&for_region) = arm_for_region.get(&row.arm) else {
                                continue;
                            };
                            if owner_wrapper_arm == Some(row.arm)
                                && owner_overrides.is_some_and(|ov| {
                                    ov.contains(&(row.root, row.position, row.property))
                                })
                            {
                                continue;
                            }
                            let check_default_font = first_asset_is_font
                                && row.property == PROP_TEXT_STYLE_FONT_ASSET_ID;
                            let check_default_image = first_asset_is_picture
                                && row.property == PROP_IMAGE_ASSET_ID;
                            let obj_kind = if check_default_font
                                || check_default_image
                                || matches!(
                                    row.kind,
                                    ValueKind::Face(_)
                                        | ValueKind::ImageAsset
                                        | ValueKind::VideoAsset
                                        | ValueKind::Text
                                )
                                || value_kind_may_write_unsigned(row.kind)
                            {
                                self.resolve_site_target_obj_kind(
                                    row.arm,
                                    row.root,
                                    row.position,
                                    &mut direct_roots_cache,
                                    &mut resolved_site_roots_cache,
                                )
                            } else {
                                None
                            };
                            let binding_runs_for_site_arm = binding.when != When::EveryFrame
                                && site_b_arm.is_none_or(|arm| arm == row.arm);
                            if check_default_font
                                && is_text_style_kind(obj_kind)
                                && !(binding_runs_for_site_arm
                                    && match row.kind {
                                        ValueKind::Unsigned => {
                                            unsigned_binding_guarantees_write(binding.value)
                                        }
                                        ValueKind::Face(face_idx) => face_binding_guarantees_font(
                                            binding.value,
                                            face_idx,
                                            &mut str_assigns_font_cache,
                                        ),
                                        _ => false,
                                    }
                                    && site_group_compat
                                        .get_or_insert_with(|| {
                                            GroupWriteCompat::compute(
                                                self,
                                                binding.value,
                                                site_targets.iter().map(|t| t.kind),
                                                &mut literal_compat_cache,
                                            )
                                        })
                                        .allows(row.kind))
                            {
                                used.insert(0);
                            }
                            let anc_site_image_assigned = check_default_image
                                && obj_kind == Some(IMAGE_KIND)
                                && assigned_anc_site_images
                                    .contains(&(row.arm, row.root, row.position));
                            if check_default_image
                                && obj_kind == Some(IMAGE_KIND)
                                && !anc_site_image_assigned
                                && !(binding_runs_for_site_arm
                                    && match row.kind {
                                        ValueKind::Unsigned => {
                                            unsigned_binding_guarantees_write(binding.value)
                                        }
                                        ValueKind::ImageAsset | ValueKind::VideoAsset => true,
                                        _ => false,
                                    }
                                    && site_group_compat
                                        .get_or_insert_with(|| {
                                            GroupWriteCompat::compute(
                                                self,
                                                binding.value,
                                                site_targets.iter().map(|t| t.kind),
                                                &mut literal_compat_cache,
                                            )
                                        })
                                        .allows(row.kind))
                            {
                                used.insert(0);
                            }
                            let is_media_binding = matches!(
                                row.kind,
                                ValueKind::ImageAsset | ValueKind::VideoAsset
                            ) || (matches!(row.kind, ValueKind::Text)
                                && engine_text_asset_target(obj_kind, row.property).is_some());
                            let excluded_id =
                                if is_media_binding && owner_wrapper_arm == Some(row.arm) {
                                    compute_excluded_arms(
                                        owner_comp,
                                        (row.root, row.position, row.property),
                                        &mut excluded_arms_pool,
                                    )
                                } else {
                                    0
                                };
                            match row.kind {
                                ValueKind::Face(face_idx) => {
                                    let is_artboard_target = row.property
                                        == SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                                        && (obj_kind.is_none() || is_script_input_kind(obj_kind));
                                    let target =
                                        engine_unsigned_asset_target(obj_kind, row.property)
                                            .unwrap_or(AssetPropTarget::Font);
                                    if is_artboard_target
                                        && expanded_step2_artboard_faces.insert(face_idx)
                                    {
                                        let targets = self.face_artboards_cached(
                                            face_idx,
                                            &mut artboard_ref_cache,
                                            &mut face_artboards_cache,
                                        );
                                        for comp_target in targets {
                                            if !visited
                                                .get(comp_target.index())
                                                .copied()
                                                .unwrap_or(false)
                                                || !unplaced_components.contains(&comp_target)
                                            {
                                                discovered_artboard_targets.insert(comp_target);
                                            }
                                        }
                                    }
                                    if visited_faces.insert((face_idx, target))
                                        && let Some(slots) = self.face_slots_of(face_idx)
                                    {
                                        for slot in slots {
                                            let is_script = record_asset_ref(
                                                ConstantAssetRef::Named(slot.asset, target),
                                                &mut used,
                                            );
                                            if !has_canvas_script
                                                && is_script
                                                && (obj_kind == Some(SCRIPTED_DRAWABLE_KIND)
                                                    || obj_kind != Some(SCENE3D_KIND))
                                            {
                                                has_canvas_script = true;
                                            }
                                        }
                                    }
                                }
                                ValueKind::ImageAsset | ValueKind::VideoAsset => {
                                    if row.property == SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                                        && (obj_kind.is_none() || is_script_input_kind(obj_kind))
                                    {
                                        if let Some(
                                            [Instr::Text(text_id)]
                                            | [Instr::Text(text_id), Instr::Return],
                                        ) = self.body(binding.value)
                                        {
                                            if let Some(comp_target) = self
                                                .component_artboard_id_cached(
                                                    &EngineValue::Asset(*text_id),
                                                    &mut artboard_ref_cache,
                                                )
                                                && (!visited
                                                    .get(comp_target.index())
                                                    .copied()
                                                    .unwrap_or(false)
                                                    || !unplaced_components.contains(&comp_target))
                                            {
                                                discovered_artboard_targets.insert(comp_target);
                                            }
                                        } else {
                                            let flags = grouped_targets
                                                .entry((for_region, excluded_id))
                                                .or_default();
                                            flags.is_artboard = true;
                                        }
                                        if is_script_input_kind(obj_kind) {
                                            continue;
                                        }
                                    }
                                    let target = match (obj_kind, row.property) {
                                        (None, PROP_IMAGE_ASSET_ID) => match row.kind {
                                            ValueKind::ImageAsset => AssetPropTarget::Image,
                                            ValueKind::VideoAsset => AssetPropTarget::Video,
                                            _ => AssetPropTarget::Any,
                                        },
                                        _ => engine_unsigned_asset_target(obj_kind, row.property)
                                            .unwrap_or(match row.kind {
                                                ValueKind::ImageAsset => AssetPropTarget::Image,
                                                ValueKind::VideoAsset => AssetPropTarget::Video,
                                                _ => AssetPropTarget::Any,
                                            }),
                                    };
                                    let flags = grouped_targets
                                        .entry((for_region, excluded_id))
                                        .or_default();
                                    if check_default_image
                                        && obj_kind == Some(IMAGE_KIND)
                                        && !anc_site_image_assigned
                                    {
                                        flags.check_default_image = true;
                                    }
                                    match target {
                                        AssetPropTarget::Image => flags.is_image = true,
                                        AssetPropTarget::Video => flags.is_video = true,
                                        AssetPropTarget::ImageOrVideo => {
                                            flags.is_image = true;
                                            flags.is_video = true;
                                        }
                                        AssetPropTarget::Font => flags.is_font = true,
                                        AssetPropTarget::Shader => flags.is_shader = true,
                                        AssetPropTarget::Model3d => flags.is_model3d = true,
                                        AssetPropTarget::Script => {
                                            flags.is_script = true;
                                            if obj_kind == Some(SCRIPTED_DRAWABLE_KIND)
                                                || obj_kind != Some(SCENE3D_KIND)
                                            {
                                                has_canvas_script = true;
                                            }
                                        }
                                        AssetPropTarget::Any => flags.is_any_asset = true,
                                    }
                                }
                                ValueKind::Text => {
                                    if let Some(target) =
                                        engine_text_asset_target(obj_kind, row.property)
                                    {
                                        let flags = grouped_targets
                                            .entry((for_region, excluded_id))
                                            .or_default();
                                        match target {
                                            AssetPropTarget::Image => flags.is_image = true,
                                            AssetPropTarget::Video => flags.is_video = true,
                                            AssetPropTarget::ImageOrVideo => {
                                                flags.is_image = true;
                                                flags.is_video = true;
                                            }
                                            AssetPropTarget::Font => {}
                                            AssetPropTarget::Shader => flags.is_shader = true,
                                            AssetPropTarget::Model3d => flags.is_model3d = true,
                                            AssetPropTarget::Script => flags.is_script = true,
                                            AssetPropTarget::Any => flags.is_any_asset = true,
                                        }
                                    }
                                }
                                other if value_kind_may_write_unsigned(other) => {
                                    if let Some(target) =
                                        engine_unsigned_asset_target(obj_kind, row.property)
                                    {
                                        if let Some(maybe_ord) =
                                            resolve_static_literal_unsigned(binding.value, other)
                                        {
                                            if let Some(ord) = maybe_ord {
                                                let is_script = record_asset_ref(
                                                    ConstantAssetRef::Numeric(ord, target),
                                                    &mut used,
                                                );
                                                if !has_canvas_script
                                                    && is_script
                                                    && (obj_kind == Some(SCRIPTED_DRAWABLE_KIND)
                                                        || obj_kind != Some(SCENE3D_KIND))
                                                {
                                                    has_canvas_script = true;
                                                }
                                            }
                                        } else {
                                            match target {
                                                AssetPropTarget::Image => {
                                                    has_dynamic_picture = true;
                                                }
                                                AssetPropTarget::Video => has_dynamic_video = true,
                                                AssetPropTarget::ImageOrVideo => {
                                                    has_dynamic_picture = true;
                                                    has_dynamic_video = true;
                                                }
                                                AssetPropTarget::Font => has_dynamic_font = true,
                                                AssetPropTarget::Shader => {
                                                    has_dynamic_shader = true;
                                                }
                                                AssetPropTarget::Model3d => {
                                                    has_dynamic_model3d = true;
                                                }
                                                AssetPropTarget::Script => {
                                                    has_dynamic_script = true;
                                                    if obj_kind == Some(SCRIPTED_DRAWABLE_KIND)
                                                        || obj_kind != Some(SCENE3D_KIND)
                                                    {
                                                        has_canvas_script = true;
                                                    }
                                                }
                                                AssetPropTarget::Any => {
                                                    has_dynamic_any_asset = true;
                                                }
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        for ((for_region, excluded_id), flags) in grouped_targets {
                            if flags.any() {
                                media_bindings.push(MediaBinding {
                                    component: owner_comp,
                                    code: binding.value,
                                    from_ancestor: true,
                                    for_region,
                                    excluded_arms_id: excluded_id,
                                    is_image: flags.is_image,
                                    is_video: flags.is_video,
                                    is_font: flags.is_font,
                                    is_shader: flags.is_shader,
                                    is_model3d: flags.is_model3d,
                                    is_script: flags.is_script,
                                    is_any_asset: flags.is_any_asset,
                                    is_artboard: flags.is_artboard,
                                    check_default_image: flags.check_default_image,
                                });
                            }
                        }
                    }
                }
            }
        }

        // 2f. Evaluate all reachable media/text-asset bindings in one shared fixed-point pass.
        let has_extra_text_asset_binding = media_bindings.iter().any(|b| {
            b.is_font || b.is_shader || b.is_model3d || b.is_script || b.is_any_asset
        });
        let has_artboard_binding = media_bindings.iter().any(|b| b.is_artboard);
        let mut fonts_by_media_id: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut shaders_by_media_id: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut models_by_media_id: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut scripts_by_media_id: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut any_assets_by_media_id: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut artboard_by_media_id: HashMap<u32, ComponentId> = HashMap::new();
        if has_extra_text_asset_binding {
            for (idx, asset) in self.assets.iter().enumerate() {
                let Ok(ord) = u32::try_from(idx) else {
                    continue;
                };
                let name = asset.name();
                let Some(id) = intern_media(
                    name,
                    &mut media_id_by_name,
                    &mut pictures_by_media_id,
                    &mut videos_by_media_id,
                ) else {
                    continue;
                };
                any_assets_by_media_id.entry(id).or_default().push(ord);
                match asset {
                    SceneAsset::Font { .. } | SceneAsset::PlatformFont { .. } => {
                        fonts_by_media_id.entry(id).or_default().push(ord);
                    }
                    SceneAsset::Shader { .. } => {
                        shaders_by_media_id.entry(id).or_default().push(ord);
                    }
                    SceneAsset::Model3d { .. } => {
                        models_by_media_id.entry(id).or_default().push(ord);
                    }
                    SceneAsset::Script { .. } => {
                        scripts_by_media_id.entry(id).or_default().push(ord);
                    }
                    _ => {}
                }
            }
        }
        if has_artboard_binding {
            for idx in 0..self.components.len() {
                if let Ok(idx_u32) = u32::try_from(idx) {
                    owned_artboard_names.push((
                        ComponentId(idx_u32),
                        format!("{COMPONENT_ARTBOARD_PREFIX}{idx_u32}"),
                    ));
                }
            }
            for (comp_id, name) in &owned_artboard_names {
                if let Some(id) = intern_media(
                    name.as_str(),
                    &mut media_id_by_name,
                    &mut pictures_by_media_id,
                    &mut videos_by_media_id,
                ) {
                    artboard_by_media_id.insert(id, *comp_id);
                }
            }
        }
        if !media_bindings.is_empty()
            && media_id_by_name.is_empty()
            && media_bindings.iter().any(|b| b.check_default_image)
        {
            used.insert(0);
        }
        *cumulative_work_steps = cumulative_work_steps
            .saturating_add(display_carry_work_steps)
            .saturating_add(components.len());
        if !media_bindings.is_empty() && !media_id_by_name.is_empty() {
            let query_ancestors = if query_matches_route {
                Vec::new()
            } else {
                self.compute_query_ancestors(
                    &rev_mounts,
                    &accepts_children,
                    &live_components,
                    &dynamic_artboard_targets,
                    roots,
                    &mut artboard_ref_cache,
                    &mut face_artboards_cache,
                )
            };
            let mut analyzer = MediaAnalyzer::new(
                self,
                &media_id_by_name,
                &pictures_by_media_id,
                first_asset_is_picture,
                roots,
                &prop_fills,
                &ancestor_prop_fills,
                carry_state,
                &se_index,
                &rev_mounts,
                &visited,
                &query_ancestors,
                &accepts_children,
                &live_components,
                &dynamic_artboard_targets,
                live_slots,
                live_own_slots,
                live_transferable_own,
                live_view_own,
                excluded_arms_pool,
                media_bindings,
                *cumulative_work_steps,
                artboard_ref_cache,
                face_artboards_cache,
            );
            analyzer.run();
            *cumulative_work_steps = analyzer.work_steps;
            let mut strings = BTreeSet::new();
            let mut picture_media_ids = BTreeSet::new();
            let mut video_media_ids = BTreeSet::new();
            let mut font_media_ids = BTreeSet::new();
            let mut shader_media_ids = BTreeSet::new();
            let mut model_media_ids = BTreeSet::new();
            let mut script_media_ids = BTreeSet::new();
            let mut any_media_ids = BTreeSet::new();
            for (binding, result) in analyzer.bindings.iter().zip(analyzer.binding_results.iter()) {
                strings.clear();
                let mut dynamic = false;
                result.collect_all(&mut strings, &mut dynamic);
                if binding.check_default_image
                    && (dynamic
                        || result.may_omit_image
                        || (!result.is_empty()
                            && !result.clears_image
                            && !strings.iter().any(|&id| {
                                pictures_by_media_id
                                    .get(id as usize)
                                    .is_some_and(|ords| !ords.is_empty())
                            })))
                {
                    used.insert(0);
                }
                if binding.is_image {
                    if dynamic {
                        has_dynamic_picture = true;
                    } else if !has_dynamic_picture {
                        picture_media_ids.extend(strings.iter().copied());
                    }
                }
                if binding.is_video {
                    if dynamic {
                        has_dynamic_video = true;
                    } else if !has_dynamic_video {
                        video_media_ids.extend(strings.iter().copied());
                    }
                }
                if binding.is_font {
                    if dynamic {
                        has_dynamic_font = true;
                    } else if !has_dynamic_font {
                        font_media_ids.extend(strings.iter().copied());
                    }
                }
                if binding.is_shader {
                    if dynamic {
                        has_dynamic_shader = true;
                    } else if !has_dynamic_shader {
                        shader_media_ids.extend(strings.iter().copied());
                    }
                }
                if binding.is_model3d {
                    if dynamic {
                        has_dynamic_model3d = true;
                    } else if !has_dynamic_model3d {
                        model_media_ids.extend(strings.iter().copied());
                    }
                }
                if binding.is_script {
                    if dynamic {
                        has_dynamic_script = true;
                    } else if !has_dynamic_script {
                        script_media_ids.extend(strings.iter().copied());
                    }
                }
                if binding.is_any_asset {
                    if dynamic {
                        has_dynamic_any_asset = true;
                    } else if !has_dynamic_any_asset {
                        any_media_ids.extend(strings.iter().copied());
                    }
                }
                if binding.is_artboard {
                    if dynamic {
                        has_dynamic_any_asset = true;
                    } else {
                        for &media_id in &strings {
                            if let Some(&comp_id) = artboard_by_media_id.get(&media_id)
                                && (!visited.get(comp_id.index()).copied().unwrap_or(false)
                                    || !unplaced_components.contains(&comp_id))
                            {
                                discovered_artboard_targets.insert(comp_id);
                            }
                        }
                    }
                }
            }
            if !has_dynamic_picture {
                for media_id in picture_media_ids {
                    if let Some(ords) = pictures_by_media_id.get(media_id as usize) {
                        used.extend(ords.iter().copied());
                    }
                }
            }
            if !has_dynamic_video {
                for media_id in video_media_ids {
                    if let Some(ords) = videos_by_media_id.get(media_id as usize) {
                        used.extend(ords.iter().copied());
                    }
                }
            }
            if !has_dynamic_font {
                for media_id in font_media_ids {
                    if let Some(ords) = fonts_by_media_id.get(&media_id) {
                        used.extend(ords.iter().copied());
                    }
                }
            }
            if !has_dynamic_shader {
                for media_id in shader_media_ids {
                    if let Some(ords) = shaders_by_media_id.get(&media_id) {
                        used.extend(ords.iter().copied());
                    }
                }
            }
            if !has_dynamic_model3d {
                for media_id in model_media_ids {
                    if let Some(ords) = models_by_media_id.get(&media_id) {
                        used.extend(ords.iter().copied());
                    }
                }
            }
            if !has_dynamic_script {
                for media_id in script_media_ids {
                    if let Some(ords) = scripts_by_media_id.get(&media_id) {
                        used.extend(ords.iter().copied());
                    }
                }
            }
            if !has_dynamic_any_asset {
                for media_id in any_media_ids {
                    if let Some(ords) = any_assets_by_media_id.get(&media_id) {
                        used.extend(ords.iter().copied());
                    }
                }
            }
        }

        // 3. Narrow soundness fallbacks:
        //    - Canvas scripts (`ScriptedDrawable`) may reference `SceneAsset::Shader`
        //      from Luau source (`context:shader(...)`), but never load `Model3d`
        //      or `Audio`.
        //    - `Scene3d` Luau scripts can look up `Model3d`, `Shader` (material),
        //      `Picture` (`scene.image` / `Material3D:setTexture`), and `Audio`
        //      directly through runtime registry calls (including dot-calls such as
        //      `scene.model(scene, "...")` or dynamic paths that do not emit static
        //      `ScriptInput*` constants), so include those four kinds whenever a
        //      reachable `Scene3d` element is present.
        //    - Dynamic `ImageAsset` / `VideoAsset` / text-asset bindings that depend
        //      on external or computed text may select any declared asset of that kind.
        if has_canvas_script
            || has_scene3d
            || has_dynamic_picture
            || has_dynamic_video
            || has_dynamic_font
            || has_dynamic_shader
            || has_dynamic_model3d
            || has_dynamic_script
            || has_dynamic_any_asset
        {
            for (idx, asset) in self.assets.iter().enumerate() {
                let Ok(ord) = u32::try_from(idx) else {
                    continue;
                };
                let include = has_dynamic_any_asset
                    || match asset {
                        SceneAsset::Shader { .. } => {
                            has_canvas_script || has_scene3d || has_dynamic_shader
                        }
                        SceneAsset::Audio { .. } => has_scene3d,
                        SceneAsset::Picture { .. } => has_scene3d || has_dynamic_picture,
                        SceneAsset::Video { .. } => has_dynamic_video,
                        SceneAsset::Model3d { .. } => has_scene3d || has_dynamic_model3d,
                        SceneAsset::Script { .. } => has_dynamic_script,
                        SceneAsset::Font { .. } | SceneAsset::PlatformFont { .. } => {
                            has_dynamic_font
                        }
                    };
                if include {
                    used.insert(ord);
                }
            }
        }

        if has_dynamic_any_asset {
            discovered_artboard_targets.clear();
        }
        (used.into_iter().collect(), discovered_artboard_targets)
    }

    #[allow(clippy::too_many_arguments)]
    fn expand_transferable_carry(
        &self,
        se_index: &SharedElementIndex,
        rev_mounts: &ReverseMountIndex,
        accepts_children: &[bool],
        live_components: &[bool],
        dynamic_artboard_targets: &BTreeSet<ComponentId>,
        dest_arms: Option<&BTreeSet<ArmId>>,
        dest_visited: &[bool],
        allowed_incoming_slot_arms: Option<&HashSet<ArmId>>,
        state: &mut CarryState,
        work_steps: &mut usize,
        artboard_ref_cache: &mut HashMap<crate::ids::StrId, Option<ComponentId>>,
        face_artboards_cache: &mut HashMap<u32, Vec<ComponentId>>,
    ) -> CarryDelta {
        const MAX_SLOT_DEPTH_BUCKET: usize = 16;
        let mut delta = CarryDelta::default();
        let mut reachable_transferable: BTreeMap<ComponentId, TransferableKeys> = BTreeMap::new();
        let mut reachable_transferable_slots: BTreeMap<
            (ComponentId, usize, SlotKeyBucket),
            BTreeSet<ComponentId>,
        > = BTreeMap::new();
        let mut any_new_coverage = false;

        let mut dest_se_indices: Vec<usize> = Vec::new();
        match dest_arms {
            Some(arms) => {
                for &arm_id in arms {
                    *work_steps = work_steps.saturating_add(1);
                    if *work_steps > MAX_ANALYZER_WORK_STEPS {
                        return delta;
                    }
                    if let Some(indices) = se_index.by_arm.get(&arm_id) {
                        dest_se_indices.extend(indices.iter().copied());
                    }
                }
            }
            None => {
                for (idx, se) in self.shared_elements.iter().enumerate() {
                    *work_steps = work_steps.saturating_add(1);
                    if *work_steps > MAX_ANALYZER_WORK_STEPS {
                        return delta;
                    }
                    if matches!(se.target, SharedElementTarget::Use(_))
                        && let Some(trans_comp) = se.transferable
                        && dest_visited.get(se.component.index()).copied().unwrap_or(false)
                        && dest_visited.get(trans_comp.index()).copied().unwrap_or(false)
                    {
                        dest_se_indices.push(idx);
                    }
                }
            }
        }

        for se_idx in dest_se_indices {
            *work_steps = work_steps.saturating_add(1);
            if *work_steps > MAX_ANALYZER_WORK_STEPS {
                return delta;
            }
            let Some(se) = self.shared_elements.get(se_idx) else {
                continue;
            };
            let SharedElementTarget::Use(dest_arm_id) = se.target else {
                continue;
            };
            let Some(trans_comp) = se.transferable else {
                continue;
            };
            if state.covered_dest_arms.insert(dest_arm_id) {
                any_new_coverage = true;
            }
            reachable_transferable
                .entry(trans_comp)
                .or_default()
                .record(se_index, se.key);

            let dest_key_bucket = se_index.slot_key_bucket(trans_comp, se.key);
            if let Some(slot) = self.arms.get(dest_arm_id.index()).and_then(|arm| arm.slot) {
                reachable_transferable_slots
                    .entry((trans_comp, 0, dest_key_bucket))
                    .or_default()
                    .insert(slot.component);
                if state
                    .covered_dest_slots
                    .insert((trans_comp, 0, dest_key_bucket, slot.component))
                {
                    any_new_coverage = true;
                }
                if accepts_children
                    .get(slot.component.index())
                    .copied()
                    .unwrap_or(false)
                {
                    let mut dest_queue: VecDeque<(ComponentId, usize)> = VecDeque::new();
                    let mut dest_seen: BTreeSet<(ComponentId, usize)> = BTreeSet::new();
                    dest_seen.insert((se.component, 1));
                    dest_queue.push_back((se.component, 1));
                    while let Some((receiver, depth)) = dest_queue.pop_front() {
                        *work_steps = work_steps.saturating_add(1);
                        if *work_steps > MAX_ANALYZER_WORK_STEPS {
                            return delta;
                        }
                        let bucket = depth.min(MAX_SLOT_DEPTH_BUCKET);
                        if let Some(shows) = rev_mounts.shows_arms_by_comp.get(receiver.index()) {
                            for &(outer_arm_id, outer_owner, _) in shows {
                                *work_steps = work_steps.saturating_add(1);
                                if *work_steps > MAX_ANALYZER_WORK_STEPS {
                                    return delta;
                                }
                                let in_scope_owner = dest_visited
                                    .get(outer_owner.index())
                                    .copied()
                                    .unwrap_or(false)
                                    || allowed_incoming_slot_arms
                                        .is_some_and(|arms| arms.contains(&outer_arm_id));
                                if !in_scope_owner {
                                    continue;
                                }
                                if let Some(outer_slot) = self
                                    .arms
                                    .get(outer_arm_id.index())
                                    .and_then(|arm| arm.slot)
                                {
                                    reachable_transferable_slots
                                        .entry((trans_comp, bucket, dest_key_bucket))
                                        .or_default()
                                        .insert(outer_slot.component);
                                    if state.covered_dest_slots.insert((
                                        trans_comp,
                                        bucket,
                                        dest_key_bucket,
                                        outer_slot.component,
                                    )) {
                                        any_new_coverage = true;
                                    }
                                    if accepts_children
                                        .get(outer_slot.component.index())
                                        .copied()
                                        .unwrap_or(false)
                                    {
                                        let next_depth =
                                            depth.saturating_add(1).min(MAX_SLOT_DEPTH_BUCKET);
                                        if dest_seen.insert((outer_owner, next_depth)) {
                                            dest_queue.push_back((outer_owner, next_depth));
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(slots) = rev_mounts.slot_arms_by_comp.get(receiver.index()) {
                            for &(outer_arm_id, outer_owner, _) in slots {
                                *work_steps = work_steps.saturating_add(1);
                                if *work_steps > MAX_ANALYZER_WORK_STEPS {
                                    return delta;
                                }
                                let in_scope_owner = dest_visited
                                    .get(outer_owner.index())
                                    .copied()
                                    .unwrap_or(false)
                                    || allowed_incoming_slot_arms
                                        .is_some_and(|arms| arms.contains(&outer_arm_id));
                                if !in_scope_owner {
                                    continue;
                                }
                                let host_accepts = self.arms.get(outer_arm_id.index()).is_some_and(
                                    |arm| match arm.shows {
                                        Shows::Component { component, .. } => accepts_children
                                            .get(component.index())
                                            .copied()
                                            .unwrap_or(false),
                                        Shows::Object(_) => false,
                                    },
                                );
                                if host_accepts && dest_seen.insert((outer_owner, bucket)) {
                                    dest_queue.push_back((outer_owner, bucket));
                                }
                            }
                        }
                    }
                }
            }
        }

        if reachable_transferable.is_empty() || !any_new_coverage {
            return delta;
        }

        // Transitive closure: if any LIVE mount site of a reachable transferable
        // component uses a dynamic key, state can hop `static-a -> dynamic -> static-b`,
        // making all live mount sites of that component compatible carry sources.
        // Dead/unreachable dynamic mounts are excluded by `se_index.has_live_dynamic_key`.
        for (&trans_comp, keys) in &mut reachable_transferable {
            *work_steps = work_steps.saturating_add(1);
            if *work_steps > MAX_ANALYZER_WORK_STEPS {
                return delta;
            }
            if se_index.has_live_dynamic_key.contains(&trans_comp) {
                keys.has_dynamic = true;
            }
        }

        let mut carry_sub_worklist: Vec<ComponentId> =
            reachable_transferable.keys().copied().collect();
        let mut prop_ancestor_queue: Vec<ComponentId> = Vec::new();
        let mut full_anc_queue: Vec<ComponentId> = Vec::new();

        let dest_slot_matches = |trans_comp: ComponentId,
                                 src_key: SlotKeyBucket,
                                 bucket: usize,
                                 slot_comp: ComponentId|
         -> bool {
            match src_key {
                SlotKeyBucket::Static(_) => {
                    reachable_transferable_slots
                        .get(&(trans_comp, bucket, src_key))
                        .is_some_and(|dest_slots| dest_slots.contains(&slot_comp))
                        || reachable_transferable_slots
                            .get(&(trans_comp, bucket, SlotKeyBucket::Dynamic))
                            .is_some_and(|dest_slots| dest_slots.contains(&slot_comp))
                }
                SlotKeyBucket::Dynamic => reachable_transferable_slots
                    .range(
                        (trans_comp, bucket, SlotKeyBucket::Static(0))
                            ..=(trans_comp, bucket, SlotKeyBucket::Dynamic),
                    )
                    .any(|(_, dest_slots)| dest_slots.contains(&slot_comp)),
            }
        };

        for (&trans_comp, keys) in &reachable_transferable {
            let Some(se_indices) = se_index.by_transferable.get(&trans_comp) else {
                continue;
            };
            for &se_idx in se_indices {
                *work_steps = work_steps.saturating_add(1);
                if *work_steps > MAX_ANALYZER_WORK_STEPS {
                    return delta;
                }
                let Some(se) = self.shared_elements.get(se_idx) else {
                    continue;
                };
                let SharedElementTarget::Use(arm_id) = se.target else {
                    continue;
                };
                if !live_components
                    .get(se.component.index())
                    .copied()
                    .unwrap_or(false)
                {
                    continue;
                }
                if !keys.matches(se_index, se.key) {
                    continue;
                }
                if state.compatible_transferable_arms.insert(arm_id) {
                    delta.new_compatible_arms.insert(arm_id);
                }
                let Some(arm) = self.arms.get(arm_id.index()) else {
                    continue;
                };
                let Some(region) = self.regions.get(arm.region.index()) else {
                    continue;
                };
                let owner_comp = region.component;
                let for_region = if region.kind == RegionKind::For {
                    Some(arm.region)
                } else {
                    None
                };
                if let Some(props) = self.arm_props_of(arm_id) {
                    for (pos, prop) in props.iter().enumerate() {
                        if let ArmPropFill::Value(code) = prop.fill
                            && let Ok(pos_u16) = u16::try_from(pos)
                            && state
                                .carry_prop_fills
                                .entry((trans_comp, pos_u16))
                                .or_default()
                                .push_origin(PropOrigin {
                                    caller: Some(owner_comp),
                                    source_arm: None,
                                    for_region,
                                    code,
                                    from_ancestor: true,
                                })
                        {
                            delta.changed_prop_fills.push((trans_comp, pos_u16));
                        }
                    }
                }
                if let Some(slot) = arm.slot {
                    let src_key_bucket = se_index.slot_key_bucket(trans_comp, se.key);
                    let receiver_accepts_children = match arm.shows {
                        Shows::Component { component, .. } => accepts_children
                            .get(component.index())
                            .copied()
                            .unwrap_or(false),
                        Shows::Object(_) => false,
                    };
                    // `nux_machine::view::carry` detaches slot subtrees whenever
                    // the source and destination mount sites supply different
                    // slot-fill component identities at any forwarding depth, or
                    // when the matching slot only exists under a different
                    // shared-element key.
                    let slot_matches_destination =
                        dest_slot_matches(trans_comp, src_key_bucket, 0, slot.component);
                    if receiver_accepts_children && slot_matches_destination {
                        if state
                            .compatible_transferable_slot_comps
                            .insert((arm_id, slot.component))
                        {
                            delta
                                .new_compatible_slot_comps
                                .insert((arm_id, slot.component));
                        }
                        if let Some(props) = self.slot_props_of(arm_id) {
                            for (pos, prop) in props.iter().enumerate() {
                                if let ArmPropFill::Value(code) = prop.fill
                                    && let Ok(pos_u16) = u16::try_from(pos)
                                    && state
                                        .carry_prop_fills
                                        .entry((slot.component, pos_u16))
                                        .or_default()
                                        .push_origin(PropOrigin {
                                            caller: Some(owner_comp),
                                            source_arm: None,
                                            for_region,
                                            code,
                                            from_ancestor: true,
                                        })
                                {
                                    delta.changed_prop_fills.push((slot.component, pos_u16));
                                }
                            }
                        }
                        carry_sub_worklist.push(slot.component);

                        if accepts_children
                            .get(slot.component.index())
                            .copied()
                            .unwrap_or(false)
                        {
                            let mut src_queue: VecDeque<(ComponentId, usize)> = VecDeque::new();
                            let mut src_seen: BTreeSet<(ComponentId, usize)> = BTreeSet::new();
                            src_seen.insert((owner_comp, 1));
                            src_queue.push_back((owner_comp, 1));
                            while let Some((receiver, depth)) = src_queue.pop_front() {
                                *work_steps = work_steps.saturating_add(1);
                                if *work_steps > MAX_ANALYZER_WORK_STEPS {
                                    return delta;
                                }
                                let bucket = depth.min(MAX_SLOT_DEPTH_BUCKET);
                                if let Some(shows) =
                                    rev_mounts.shows_arms_by_comp.get(receiver.index())
                                {
                                    for &(outer_arm_id, outer_owner, outer_for_region) in shows {
                                        *work_steps = work_steps.saturating_add(1);
                                        if *work_steps > MAX_ANALYZER_WORK_STEPS {
                                            return delta;
                                        }
                                        if !live_components
                                            .get(outer_owner.index())
                                            .copied()
                                            .unwrap_or(false)
                                        {
                                            continue;
                                        }
                                        if let Some(outer_slot) = self
                                            .arms
                                            .get(outer_arm_id.index())
                                            .and_then(|a| a.slot)
                                            && dest_slot_matches(
                                                trans_comp,
                                                src_key_bucket,
                                                bucket,
                                                outer_slot.component,
                                            )
                                        {
                                            if state
                                                .compatible_transferable_slot_comps
                                                .insert((arm_id, outer_slot.component))
                                            {
                                                delta
                                                    .new_compatible_slot_comps
                                                    .insert((arm_id, outer_slot.component));
                                            }
                                            if let Some(props) = self.slot_props_of(outer_arm_id) {
                                                for (pos, prop) in props.iter().enumerate() {
                                                    if let ArmPropFill::Value(code) = prop.fill
                                                        && let Ok(pos_u16) = u16::try_from(pos)
                                                        && state
                                                            .carry_prop_fills
                                                            .entry((outer_slot.component, pos_u16))
                                                            .or_default()
                                                            .push_origin(PropOrigin {
                                                                caller: Some(outer_owner),
                                                                source_arm: None,
                                                                for_region: outer_for_region,
                                                                code,
                                                                from_ancestor: true,
                                                            })
                                                    {
                                                        delta.changed_prop_fills.push((
                                                            outer_slot.component,
                                                            pos_u16,
                                                        ));
                                                    }
                                                }
                                            }
                                            carry_sub_worklist.push(outer_slot.component);
                                            if let Some(seen) = state
                                                .prop_ancestors_visited
                                                .get_mut(outer_owner.index())
                                                && !*seen
                                            {
                                                *seen = true;
                                                prop_ancestor_queue.push(outer_owner);
                                            }
                                            if state.carry_source_ancestors.insert(outer_owner) {
                                                delta.new_carry_ancestors.insert(outer_owner);
                                                full_anc_queue.push(outer_owner);
                                            }
                                            if accepts_children
                                                .get(outer_slot.component.index())
                                                .copied()
                                                .unwrap_or(false)
                                            {
                                                let next_depth = depth
                                                    .saturating_add(1)
                                                    .min(MAX_SLOT_DEPTH_BUCKET);
                                                if src_seen.insert((outer_owner, next_depth)) {
                                                    src_queue.push_back((outer_owner, next_depth));
                                                }
                                            }
                                        }
                                    }
                                }
                                if let Some(slots) =
                                    rev_mounts.slot_arms_by_comp.get(receiver.index())
                                {
                                    for &(outer_arm_id, outer_owner, _) in slots {
                                        *work_steps = work_steps.saturating_add(1);
                                        if *work_steps > MAX_ANALYZER_WORK_STEPS {
                                            return delta;
                                        }
                                        if !live_components
                                            .get(outer_owner.index())
                                            .copied()
                                            .unwrap_or(false)
                                        {
                                            continue;
                                        }
                                        let host_accepts = self
                                            .arms
                                            .get(outer_arm_id.index())
                                            .is_some_and(|a| match a.shows {
                                                Shows::Component { component, .. } => {
                                                    accepts_children
                                                        .get(component.index())
                                                        .copied()
                                                        .unwrap_or(false)
                                                }
                                                Shows::Object(_) => false,
                                            });
                                        if host_accepts {
                                            if let Some(seen) = state
                                                .prop_ancestors_visited
                                                .get_mut(outer_owner.index())
                                                && !*seen
                                            {
                                                *seen = true;
                                                prop_ancestor_queue.push(outer_owner);
                                            }
                                            if state.carry_source_ancestors.insert(outer_owner) {
                                                delta.new_carry_ancestors.insert(outer_owner);
                                                full_anc_queue.push(outer_owner);
                                            }
                                            if src_seen.insert((outer_owner, bucket)) {
                                                src_queue.push_back((outer_owner, bucket));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(seen) = state.prop_ancestors_visited.get_mut(owner_comp.index())
                    && !*seen
                {
                    *seen = true;
                    prop_ancestor_queue.push(owner_comp);
                }
                if state.carry_source_ancestors.insert(owner_comp) {
                    delta.new_carry_ancestors.insert(owner_comp);
                    full_anc_queue.push(owner_comp);
                }
            }
        }

        // Populate `carried_subtrees` and internal `carry_prop_fills` for
        // every component nested inside a reachable transferable component.
        while let Some(comp_id) = carry_sub_worklist.pop() {
            *work_steps = work_steps.saturating_add(1);
            if *work_steps > MAX_ANALYZER_WORK_STEPS {
                return delta;
            }
            if !state.carried_subtrees.insert(comp_id) {
                continue;
            }
            delta.new_carried_subtrees.push(comp_id);
            if let Some(comp_row) = self.components.get(comp_id.index())
                && let Some(regions) = self.regions_of(comp_id)
            {
                for (region_offset, region) in regions.iter().enumerate() {
                    let for_region = if region.kind == RegionKind::For {
                        u32::try_from(region_offset)
                            .ok()
                            .and_then(|off| comp_row.regions.nth(off))
                    } else {
                        None
                    };
                    for arm_id in region.arms.iter() {
                        let Some(arm) = self.arms.get(arm_id.index()) else {
                            continue;
                        };
                        if let Shows::Component { component, .. } = arm.shows {
                            if let Some(props) = self.arm_props_of(arm_id) {
                                for (pos, prop) in props.iter().enumerate() {
                                    if let ArmPropFill::Value(code) = prop.fill
                                        && let Ok(pos_u16) = u16::try_from(pos)
                                        && state
                                            .carry_prop_fills
                                            .entry((component, pos_u16))
                                            .or_default()
                                            .push_origin(PropOrigin {
                                                caller: Some(comp_id),
                                                source_arm: None,
                                                for_region,
                                                code,
                                                from_ancestor: false,
                                            })
                                    {
                                        delta.changed_prop_fills.push((component, pos_u16));
                                    }
                                }
                            }
                            carry_sub_worklist.push(component);
                        }
                        if let Some(slot) = arm.slot {
                            let receiver_accepts_children = match arm.shows {
                                Shows::Component { component, .. } => accepts_children
                                    .get(component.index())
                                    .copied()
                                    .unwrap_or(false),
                                Shows::Object(_) => false,
                            };
                            if receiver_accepts_children {
                                if let Some(props) = self.slot_props_of(arm_id) {
                                    for (pos, prop) in props.iter().enumerate() {
                                        if let ArmPropFill::Value(code) = prop.fill
                                            && let Ok(pos_u16) = u16::try_from(pos)
                                            && state
                                                .carry_prop_fills
                                                .entry((slot.component, pos_u16))
                                                .or_default()
                                                .push_origin(PropOrigin {
                                                    caller: Some(comp_id),
                                                    source_arm: None,
                                                    for_region,
                                                    code,
                                                    from_ancestor: false,
                                                })
                                        {
                                            delta
                                                .changed_prop_fills
                                                .push((slot.component, pos_u16));
                                        }
                                    }
                                }
                                carry_sub_worklist.push(slot.component);
                            }
                        }
                    }
                }
            }
            if let Some(elements) = self.elements_of(comp_id) {
                for element in elements {
                    for obj_id in element.objects.iter() {
                        let Some(obj) = self.element_objects.get(obj_id.index()) else {
                            continue;
                        };
                        if !is_script_input_kind(Some(obj.kind)) {
                            continue;
                        }
                        let Some(constants) = self.constants_of(obj_id.0) else {
                            continue;
                        };
                        for constant in constants {
                            if constant.property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY {
                                continue;
                            }
                            if let Some(child) = self.component_artboard_id_cached(
                                &constant.value,
                                artboard_ref_cache,
                            ) {
                                self.mark_value_props_unconstrained(
                                    child,
                                    &mut state.carry_prop_fills,
                                    Some(&mut delta.changed_prop_fills),
                                );
                                carry_sub_worklist.push(child);
                            }
                        }
                    }
                }
            }
            let mut direct_roots_cache: HashMap<ComponentId, Vec<ElementId>> = HashMap::new();
            let mut resolved_site_roots_cache: HashMap<ComponentId, Vec<ElementId>> =
                HashMap::new();
            if let Some(regions) = self.regions_of(comp_id) {
                for region in regions {
                    for arm_id in region.arms.iter() {
                        let Some(site_constants) = self.site_constants_of(arm_id) else {
                            continue;
                        };
                        for constant in site_constants {
                            if constant.property == SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                                && let Some(child) = self.component_artboard_id_cached(
                                    &constant.value,
                                    artboard_ref_cache,
                                )
                                && is_script_input_kind(self.resolve_site_target_obj_kind(
                                    arm_id,
                                    constant.root,
                                    constant.position,
                                    &mut direct_roots_cache,
                                    &mut resolved_site_roots_cache,
                                ))
                            {
                                self.mark_value_props_unconstrained(
                                    child,
                                    &mut state.carry_prop_fills,
                                    Some(&mut delta.changed_prop_fills),
                                );
                                carry_sub_worklist.push(child);
                            }
                        }
                    }
                }
            }
            match self.component_binding_artboard_targets(
                comp_id,
                artboard_ref_cache,
                face_artboards_cache,
                Some(&mut state.expanded_carry_artboard_faces),
                &mut direct_roots_cache,
                &mut resolved_site_roots_cache,
            ) {
                BindingArtboardTargets::Exact(targets) => {
                    for child in targets {
                        self.mark_value_props_unconstrained(
                            child,
                            &mut state.carry_prop_fills,
                            Some(&mut delta.changed_prop_fills),
                        );
                        if !state.carried_subtrees.contains(&child) {
                            carry_sub_worklist.push(child);
                        }
                    }
                }
                BindingArtboardTargets::Dynamic => {
                    if !state.dynamic_artboards_expanded {
                        state.dynamic_artboards_expanded = true;
                        for idx in 0..self.components.len() {
                            if let Ok(idx_u32) = u32::try_from(idx) {
                                let child = ComponentId(idx_u32);
                                self.mark_value_props_unconstrained(
                                    child,
                                    &mut state.carry_prop_fills,
                                    Some(&mut delta.changed_prop_fills),
                                );
                                if !state.carried_subtrees.contains(&child) {
                                    carry_sub_worklist.push(child);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Compute all static ancestors of compatible carry-source mounts
        // independently of `collect_ancestor_prop_fills`'s zero-value-prop
        // shortcut, so live own slots retained on a nested source component
        // with only action props (wrapped by another screen component) are
        // still seeded into `PropMode::Carry`.
        while let Some(anc) = full_anc_queue.pop() {
            *work_steps = work_steps.saturating_add(1);
            if *work_steps > MAX_ANALYZER_WORK_STEPS {
                return delta;
            }
            if let Some(arms) = rev_mounts.shows_arms_by_comp.get(anc.index()) {
                for &(_, owner_comp, _) in arms {
                    if live_components
                        .get(owner_comp.index())
                        .copied()
                        .unwrap_or(false)
                        && state.carry_source_ancestors.insert(owner_comp)
                    {
                        delta.new_carry_ancestors.insert(owner_comp);
                        full_anc_queue.push(owner_comp);
                    }
                }
            }
            if let Some(arms) = rev_mounts.slot_arms_by_comp.get(anc.index()) {
                for &(arm_id, owner_comp, _) in arms {
                    let host_accepts = self.arms.get(arm_id.index()).is_some_and(|arm| match arm.shows {
                        Shows::Component { component, .. } => accepts_children
                            .get(component.index())
                            .copied()
                            .unwrap_or(false),
                        Shows::Object(_) => false,
                    });
                    if host_accepts
                        && live_components
                            .get(owner_comp.index())
                            .copied()
                            .unwrap_or(false)
                        && state.carry_source_ancestors.insert(owner_comp)
                    {
                        delta.new_carry_ancestors.insert(owner_comp);
                        full_anc_queue.push(owner_comp);
                    }
                }
            }
        }
        self.collect_ancestor_prop_fills(
            rev_mounts,
            accepts_children,
            live_components,
            dynamic_artboard_targets,
            &mut prop_ancestor_queue,
            &mut state.prop_ancestors_visited,
            &mut state.carry_ancestor_prop_fills,
            Some(&mut delta.changed_ancestor_prop_fills),
        );
        delta
    }

    fn build_reverse_mount_index(&self) -> ReverseMountIndex {
        let n = self.components.len();
        let mut routes_by_comp: Vec<Vec<RouteId>> = vec![Vec::new(); n];
        for (route_idx, route) in self.routes.iter().enumerate() {
            if let Ok(route_u32) = u32::try_from(route_idx)
                && let Some(slot) = routes_by_comp.get_mut(route.component.index())
            {
                slot.push(RouteId(route_u32));
            }
        }
        let mut stack_routes_by_comp: Vec<Vec<StackRouteId>> = vec![Vec::new(); n];
        for (route_idx, route) in self.stack_routes.iter().enumerate() {
            if let Ok(route_u32) = u32::try_from(route_idx)
                && let Some(slot) = stack_routes_by_comp.get_mut(route.component.index())
            {
                slot.push(StackRouteId(route_u32));
            }
        }
        let mut shows_arms_by_comp: Vec<Vec<(ArmId, ComponentId, Option<RegionId>)>> =
            vec![Vec::new(); n];
        let mut slot_arms_by_comp: Vec<Vec<(ArmId, ComponentId, Option<RegionId>)>> =
            vec![Vec::new(); n];
        for (arm_idx, arm) in self.arms.iter().enumerate() {
            let Ok(arm_u32) = u32::try_from(arm_idx) else {
                continue;
            };
            let arm_id = ArmId(arm_u32);
            let Some(region) = self.regions.get(arm.region.index()) else {
                continue;
            };
            let owner_comp = region.component;
            let for_region = if region.kind == RegionKind::For {
                Some(arm.region)
            } else {
                None
            };
            if let Shows::Component { component, .. } = arm.shows
                && let Some(list) = shows_arms_by_comp.get_mut(component.index())
            {
                list.push((arm_id, owner_comp, for_region));
            }
            if let Some(slot) = arm.slot
                && let Some(list) = slot_arms_by_comp.get_mut(slot.component.index())
            {
                list.push((arm_id, owner_comp, for_region));
            }
        }
        ReverseMountIndex {
            routes_by_comp,
            stack_routes_by_comp,
            shows_arms_by_comp,
            slot_arms_by_comp,
        }
    }

    fn has_value_props(&self, comp_id: ComponentId) -> bool {
        self.props_of(comp_id)
            .is_some_and(|props| props.iter().any(|p| matches!(p.ty, PropType::Value(_))))
    }

    fn compute_components_accepting_children(&self, rev: &ReverseMountIndex) -> Vec<bool> {
        let mut accepts = vec![false; self.components.len()];
        let mut queue: Vec<ComponentId> = Vec::new();
        for (idx, _) in self.components.iter().enumerate() {
            let Ok(comp_u32) = u32::try_from(idx) else {
                continue;
            };
            let comp_id = ComponentId(comp_u32);
            if self
                .regions_of(comp_id)
                .is_some_and(|regions| regions.iter().any(|r| r.kind == RegionKind::Children))
                && let Some(flag) = accepts.get_mut(idx)
            {
                *flag = true;
                queue.push(comp_id);
            }
        }
        // Propagate forwarded `children` slots in O(|V| + |E|): a component
        // accepts children if one of its arms passes a `slot` that accepts
        // children to a child component that also accepts children.
        while let Some(comp) = queue.pop() {
            if let Some(incoming_shows) = rev.shows_arms_by_comp.get(comp.index()) {
                for &(arm_id, owner, _) in incoming_shows {
                    if let Some(arm) = self.arms.get(arm_id.index())
                        && let Some(slot) = arm.slot
                        && accepts.get(slot.component.index()).copied().unwrap_or(false)
                        && let Some(flag) = accepts.get_mut(owner.index())
                        && !*flag
                    {
                        *flag = true;
                        queue.push(owner);
                    }
                }
            }
            if let Some(incoming_slots) = rev.slot_arms_by_comp.get(comp.index()) {
                for &(arm_id, owner, _) in incoming_slots {
                    if let Some(arm) = self.arms.get(arm_id.index())
                        && let Shows::Component { component: child, .. } = arm.shows
                        && accepts.get(child.index()).copied().unwrap_or(false)
                        && let Some(flag) = accepts.get_mut(owner.index())
                        && !*flag
                    {
                        *flag = true;
                        queue.push(owner);
                    }
                }
            }
        }
        accepts
    }

    /// Computes which components are genuinely renderable by walking forward
    /// from entry roots (routes, stack routes, the queried roots, and—for
    /// route-less component plans—top-level zero-incoming-mount components)
    /// while discovering `ScriptInputArtboard` targets incrementally from live
    /// components and discarding `arm.slot` edges whose receiver never renders
    /// `children`.
    fn compute_live_components(
        &self,
        rev: &ReverseMountIndex,
        accepts_children: &[bool],
        roots: &[(ComponentId, ScreenTarget)],
        artboard_ref_cache: &mut HashMap<crate::ids::StrId, Option<ComponentId>>,
        face_artboards_cache: &mut HashMap<u32, Vec<ComponentId>>,
    ) -> (Vec<bool>, BTreeSet<ComponentId>) {
        let mut live = vec![false; self.components.len()];
        let mut dynamic_artboard_targets: BTreeSet<ComponentId> = BTreeSet::new();
        let mut stack: Vec<ComponentId> = Vec::new();
        for route in &self.routes {
            stack.push(route.component);
        }
        for route in &self.stack_routes {
            stack.push(route.component);
        }
        for &(comp, _) in roots {
            stack.push(comp);
        }
        if self.routes.is_empty() && self.stack_routes.is_empty() {
            for idx in 0..self.components.len() {
                let has_incoming_shows = rev
                    .shows_arms_by_comp
                    .get(idx)
                    .is_some_and(|v| !v.is_empty());
                let has_incoming_slots = rev
                    .slot_arms_by_comp
                    .get(idx)
                    .is_some_and(|v| !v.is_empty());
                if !has_incoming_shows
                    && !has_incoming_slots
                    && let Ok(u) = u32::try_from(idx)
                {
                    stack.push(ComponentId(u));
                }
            }
        }
        let mut direct_roots_cache: HashMap<ComponentId, Vec<ElementId>> = HashMap::new();
        let mut resolved_site_roots_cache: HashMap<ComponentId, Vec<ElementId>> = HashMap::new();
        let mut expanded_live_artboard_faces: HashSet<u32> = HashSet::new();
        while let Some(comp) = stack.pop() {
            let Some(flag) = live.get_mut(comp.index()) else {
                continue;
            };
            if *flag {
                continue;
            }
            *flag = true;
            if let Some(regions) = self.regions_of(comp) {
                for region in regions {
                    for arm_id in region.arms.iter() {
                        let Some(arm) = self.arms.get(arm_id.index()) else {
                            continue;
                        };
                        if let Shows::Component { component, .. } = arm.shows {
                            stack.push(component);
                        }
                        if let Some(slot) = arm.slot {
                            let host_accepts = match arm.shows {
                                Shows::Component { component, .. } => accepts_children
                                    .get(component.index())
                                    .copied()
                                    .unwrap_or(false),
                                Shows::Object(_) => false,
                            };
                            if host_accepts {
                                stack.push(slot.component);
                            }
                        }
                        if let Some(site_constants) = self.site_constants_of(arm_id) {
                            for constant in site_constants {
                                if constant.property == SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                                    && let Some(target) = self.component_artboard_id_cached(
                                        &constant.value,
                                        artboard_ref_cache,
                                    )
                                    && is_script_input_kind(self.resolve_site_target_obj_kind(
                                        arm_id,
                                        constant.root,
                                        constant.position,
                                        &mut direct_roots_cache,
                                        &mut resolved_site_roots_cache,
                                    ))
                                {
                                    dynamic_artboard_targets.insert(target);
                                    stack.push(target);
                                }
                            }
                        }
                    }
                }
            }
            if let Some(elements) = self.elements_of(comp) {
                for element in elements {
                    for obj_id in element.objects.iter() {
                        let Some(obj) = self.element_objects.get(obj_id.index()) else {
                            continue;
                        };
                        if !is_script_input_kind(Some(obj.kind)) {
                            continue;
                        }
                        let Some(constants) = self.constants_of(obj_id.0) else {
                            continue;
                        };
                        for constant in constants {
                            if constant.property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY {
                                continue;
                            }
                            if let Some(target) = self.component_artboard_id_cached(
                                &constant.value,
                                artboard_ref_cache,
                            ) {
                                dynamic_artboard_targets.insert(target);
                                stack.push(target);
                            }
                        }
                    }
                }
            }
            match self.component_binding_artboard_targets(
                comp,
                artboard_ref_cache,
                face_artboards_cache,
                Some(&mut expanded_live_artboard_faces),
                &mut direct_roots_cache,
                &mut resolved_site_roots_cache,
            ) {
                BindingArtboardTargets::Exact(targets) => {
                    for target in targets {
                        dynamic_artboard_targets.insert(target);
                        if !live.get(target.index()).copied().unwrap_or(true) {
                            stack.push(target);
                        }
                    }
                }
                BindingArtboardTargets::Dynamic => {
                    if dynamic_artboard_targets.len() < self.components.len() {
                        for idx in 0..self.components.len() {
                            if let Ok(idx_u32) = u32::try_from(idx) {
                                let target = ComponentId(idx_u32);
                                dynamic_artboard_targets.insert(target);
                                if !live.get(idx).copied().unwrap_or(true) {
                                    stack.push(target);
                                }
                            }
                        }
                    }
                }
            }
        }
        (live, dynamic_artboard_targets)
    }

    fn face_artboards_cached(
        &self,
        face_idx: u32,
        artboard_ref_cache: &mut HashMap<crate::ids::StrId, Option<ComponentId>>,
        face_artboards_cache: &mut HashMap<u32, Vec<ComponentId>>,
    ) -> Vec<ComponentId> {
        if let Some(cached) = face_artboards_cache.get(&face_idx) {
            return cached.clone();
        }
        let mut out = Vec::new();
        if let Some(slots) = self.face_slots_of(face_idx) {
            for slot in slots {
                if let Some(target) = self.component_artboard_id_cached(
                    &EngineValue::Asset(slot.asset),
                    artboard_ref_cache,
                ) && target.index() < self.components.len()
                {
                    out.push(target);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        face_artboards_cache.insert(face_idx, out.clone());
        out
    }

    fn component_binding_artboard_edges(
        &self,
        comp_id: ComponentId,
        artboard_ref_cache: &mut HashMap<crate::ids::StrId, Option<ComponentId>>,
        direct_roots_cache: &mut HashMap<ComponentId, Vec<ElementId>>,
        resolved_site_roots_cache: &mut HashMap<ComponentId, Vec<ElementId>>,
    ) -> BindingArtboardEdges {
        let mut direct = Vec::new();
        let mut seen_direct: HashSet<ComponentId> = HashSet::new();
        let mut faces = Vec::new();
        let mut seen_faces: HashSet<u32> = HashSet::new();
        let Some(comp_row) = self.components.get(comp_id.index()) else {
            return BindingArtboardEdges::Exact { direct, faces };
        };
        let Some(bindings) = self.bindings_of(comp_id) else {
            return BindingArtboardEdges::Exact { direct, faces };
        };
        for (offset, binding) in bindings.iter().enumerate() {
            let Ok(offset_u32) = u32::try_from(offset) else {
                continue;
            };
            let Some(binding_id) = comp_row.bindings.nth(offset_u32) else {
                continue;
            };
            let mut handle_target =
                |kind: ValueKind, obj_kind: Option<u16>, property: u16| -> bool {
                    if property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                        || !(obj_kind.is_none() || is_script_input_kind(obj_kind))
                    {
                        return false;
                    }
                    match kind {
                        ValueKind::Face(face_idx) => {
                            if seen_faces.insert(face_idx) {
                                faces.push(face_idx);
                            }
                            false
                        }
                        ValueKind::ImageAsset | ValueKind::VideoAsset => {
                            match self.body(binding.value) {
                                Some(
                                    [Instr::Text(text_id)]
                                    | [Instr::Text(text_id), Instr::Return],
                                ) => {
                                    if let Some(target) = self.component_artboard_id_cached(
                                        &EngineValue::Asset(*text_id),
                                        artboard_ref_cache,
                                    ) && self.components.get(target.index()).is_some()
                                        && seen_direct.insert(target)
                                    {
                                        direct.push(target);
                                    }
                                    false
                                }
                                _ => true,
                            }
                        }
                        _ => false,
                    }
                };
            for row in self.binding_targets_of(binding_id) {
                if row.property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY {
                    continue;
                }
                let obj_kind = self
                    .elements
                    .get(row.element.index())
                    .filter(|el| el.component == comp_id)
                    .and_then(|el| el.objects.nth(row.position))
                    .and_then(|oid| self.element_objects.get(oid.index()))
                    .map(|o| o.kind);
                if handle_target(row.kind, obj_kind, row.property) {
                    return BindingArtboardEdges::Dynamic;
                }
            }
            for row in self.site_targets_of(binding_id) {
                if row.property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY {
                    continue;
                }
                let obj_kind = self.resolve_site_target_obj_kind(
                    row.arm,
                    row.root,
                    row.position,
                    direct_roots_cache,
                    resolved_site_roots_cache,
                );
                if handle_target(row.kind, obj_kind, row.property) {
                    return BindingArtboardEdges::Dynamic;
                }
            }
        }
        BindingArtboardEdges::Exact { direct, faces }
    }

    fn build_dynamic_artboard_parent_index(
        &self,
        live_components: &[bool],
        artboard_ref_cache: &mut HashMap<crate::ids::StrId, Option<ComponentId>>,
        face_artboards_cache: &mut HashMap<u32, Vec<ComponentId>>,
    ) -> DynamicArtboardParentIndex {
        let mut direct_parents: HashMap<ComponentId, Vec<ComponentId>> = HashMap::new();
        let mut face_parents: HashMap<u32, Vec<ComponentId>> = HashMap::new();
        let mut target_faces: HashMap<ComponentId, Vec<u32>> = HashMap::new();
        let mut wildcard_parents: Vec<ComponentId> = Vec::new();
        for element in &self.elements {
            if !live_components
                .get(element.component.index())
                .copied()
                .unwrap_or(false)
            {
                continue;
            }
            for obj_id in element.objects.iter() {
                let Some(obj) = self.element_objects.get(obj_id.index()) else {
                    continue;
                };
                if !is_script_input_kind(Some(obj.kind)) {
                    continue;
                }
                if let Some(constants) = self.constants_of(obj_id.0) {
                    for constant in constants {
                        if constant.property == SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                            && let Some(target) = self.component_artboard_id_cached(
                                &constant.value,
                                artboard_ref_cache,
                            )
                        {
                            let list = direct_parents.entry(target).or_default();
                            if list.last() != Some(&element.component) {
                                list.push(element.component);
                            }
                        }
                    }
                }
            }
        }
        let mut direct_roots_cache: HashMap<ComponentId, Vec<ElementId>> = HashMap::new();
        let mut resolved_site_roots_cache: HashMap<ComponentId, Vec<ElementId>> = HashMap::new();
        for (comp_idx, &is_live) in live_components.iter().enumerate() {
            if !is_live {
                continue;
            }
            let Ok(comp_u32) = u32::try_from(comp_idx) else {
                continue;
            };
            let comp_id = ComponentId(comp_u32);
            if let Some(regions) = self.regions_of(comp_id) {
                for region in regions {
                    for arm_id in region.arms.iter() {
                        let Some(site_constants) = self.site_constants_of(arm_id) else {
                            continue;
                        };
                        for constant in site_constants {
                            if constant.property == SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                                && let Some(target) = self.component_artboard_id_cached(
                                    &constant.value,
                                    artboard_ref_cache,
                                )
                                && is_script_input_kind(self.resolve_site_target_obj_kind(
                                    arm_id,
                                    constant.root,
                                    constant.position,
                                    &mut direct_roots_cache,
                                    &mut resolved_site_roots_cache,
                                ))
                            {
                                let list = direct_parents.entry(target).or_default();
                                if list.last() != Some(&comp_id) {
                                    list.push(comp_id);
                                }
                            }
                        }
                    }
                }
            }
            match self.component_binding_artboard_edges(
                comp_id,
                artboard_ref_cache,
                &mut direct_roots_cache,
                &mut resolved_site_roots_cache,
            ) {
                BindingArtboardEdges::Exact { direct, faces } => {
                    for target in direct {
                        let list = direct_parents.entry(target).or_default();
                        if list.last() != Some(&comp_id) {
                            list.push(comp_id);
                        }
                    }
                    for face_idx in faces {
                        let list = face_parents.entry(face_idx).or_default();
                        if list.last() != Some(&comp_id) {
                            list.push(comp_id);
                        }
                    }
                }
                BindingArtboardEdges::Dynamic => {
                    wildcard_parents.push(comp_id);
                }
            }
        }
        for parents in direct_parents.values_mut() {
            parents.sort_unstable();
            parents.dedup();
        }
        for &face_idx in face_parents.keys() {
            let targets =
                self.face_artboards_cached(face_idx, artboard_ref_cache, face_artboards_cache);
            for target in targets {
                target_faces.entry(target).or_default().push(face_idx);
            }
        }
        DynamicArtboardParentIndex {
            direct_parents,
            face_parents,
            target_faces,
            wildcard_parents,
        }
    }

    fn component_binding_artboard_targets(
        &self,
        comp_id: ComponentId,
        artboard_ref_cache: &mut HashMap<crate::ids::StrId, Option<ComponentId>>,
        face_artboards_cache: &mut HashMap<u32, Vec<ComponentId>>,
        mut shared_expanded_faces: Option<&mut HashSet<u32>>,
        direct_roots_cache: &mut HashMap<ComponentId, Vec<ElementId>>,
        resolved_site_roots_cache: &mut HashMap<ComponentId, Vec<ElementId>>,
    ) -> BindingArtboardTargets {
        let mut exact = Vec::new();
        let mut seen_exact: HashSet<ComponentId> = HashSet::new();
        let mut local_seen_faces: HashSet<u32> = HashSet::new();
        let Some(comp_row) = self.components.get(comp_id.index()) else {
            return BindingArtboardTargets::Exact(exact);
        };
        let Some(bindings) = self.bindings_of(comp_id) else {
            return BindingArtboardTargets::Exact(exact);
        };
        for (offset, binding) in bindings.iter().enumerate() {
            let Ok(offset_u32) = u32::try_from(offset) else {
                continue;
            };
            let Some(binding_id) = comp_row.bindings.nth(offset_u32) else {
                continue;
            };
            let mut handle_target =
                |kind: ValueKind, obj_kind: Option<u16>, property: u16| -> bool {
                    if property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY
                        || !(obj_kind.is_none() || is_script_input_kind(obj_kind))
                    {
                        return false;
                    }
                    match kind {
                        ValueKind::Face(face_idx) => {
                            let should_expand = match shared_expanded_faces.as_deref_mut() {
                                Some(shared) => shared.insert(face_idx),
                                None => local_seen_faces.insert(face_idx),
                            };
                            if should_expand {
                                let targets = self.face_artboards_cached(
                                    face_idx,
                                    artboard_ref_cache,
                                    face_artboards_cache,
                                );
                                for target in targets {
                                    if seen_exact.insert(target) {
                                        exact.push(target);
                                    }
                                }
                            }
                            false
                        }
                        ValueKind::ImageAsset | ValueKind::VideoAsset => match self.body(binding.value) {
                            Some([Instr::Text(text_id)] | [Instr::Text(text_id), Instr::Return]) => {
                                if let Some(target) = self.component_artboard_id_cached(
                                    &EngineValue::Asset(*text_id),
                                    artboard_ref_cache,
                                ) && self.components.get(target.index()).is_some()
                                    && seen_exact.insert(target)
                                {
                                    exact.push(target);
                                }
                                false
                            }
                            _ => true,
                        },
                        _ => false,
                    }
                };
            for row in self.binding_targets_of(binding_id) {
                if row.property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY {
                    continue;
                }
                let obj_kind = self
                    .elements
                    .get(row.element.index())
                    .filter(|el| el.component == comp_id)
                    .and_then(|el| el.objects.nth(row.position))
                    .and_then(|oid| self.element_objects.get(oid.index()))
                    .map(|o| o.kind);
                if handle_target(row.kind, obj_kind, row.property) {
                    return BindingArtboardTargets::Dynamic;
                }
            }
            for row in self.site_targets_of(binding_id) {
                if row.property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY {
                    continue;
                }
                let obj_kind = self.resolve_site_target_obj_kind(
                    row.arm,
                    row.root,
                    row.position,
                    direct_roots_cache,
                    resolved_site_roots_cache,
                );
                if handle_target(row.kind, obj_kind, row.property) {
                    return BindingArtboardTargets::Dynamic;
                }
            }
        }
        exact.sort_unstable();
        exact.dedup();
        BindingArtboardTargets::Exact(exact)
    }

    fn component_artboard_id_cached(
        &self,
        value: &EngineValue,
        cache: &mut HashMap<crate::ids::StrId, Option<ComponentId>>,
    ) -> Option<ComponentId> {
        let EngineValue::Asset(str_id) = *value else {
            return None;
        };
        if let Some(&cached) = cache.get(&str_id) {
            return cached;
        }
        let parsed = self
            .string(str_id)
            .and_then(|raw| raw.strip_prefix(COMPONENT_ARTBOARD_PREFIX))
            .and_then(|rest| rest.parse::<u32>().ok())
            .map(ComponentId);
        cache.insert(str_id, parsed);
        parsed
    }

    fn direct_roots_of_cached(
        &self,
        comp: ComponentId,
        cache: &mut HashMap<ComponentId, Vec<ElementId>>,
    ) -> Vec<ElementId> {
        cache
            .entry(comp)
            .or_insert_with(|| {
                let first = self.elements.partition_point(|e| e.component < comp);
                let end = self.elements.partition_point(|e| e.component <= comp);
                let mut out = Vec::new();
                if let Some(els) = self.elements.get(first..end) {
                    for (idx, el) in els.iter().enumerate() {
                        let is_root = match el.at {
                            ElementAt::Instance { .. } => true,
                            ElementAt::Arm(el_arm) => self
                                .arms
                                .get(el_arm.index())
                                .and_then(|a| self.regions.get(a.region.index()))
                                .is_some_and(|r| r.object == ObjectId(0)),
                            ElementAt::Under { .. } => false,
                        };
                        if is_root
                            && let Ok(el_id) = u32::try_from(first.saturating_add(idx))
                        {
                            out.push(ElementId(el_id));
                        }
                    }
                }
                out
            })
            .clone()
    }

    fn single_use_wrapper_arm_of(
        &self,
        comp: ComponentId,
        direct_roots_cache: &mut HashMap<ComponentId, Vec<ElementId>>,
    ) -> Option<(ArmId, ComponentId)> {
        if !self.direct_roots_of_cached(comp, direct_roots_cache).is_empty() {
            return None;
        }
        let comp_row = self.components.get(comp.index())?;
        if comp_row.regions.len != 1 {
            return None;
        }
        let region = self.regions.get(comp_row.regions.start as usize)?;
        if region.kind != RegionKind::Use
            || region.object != ObjectId(0)
            || region.arms.len != 1
        {
            return None;
        }
        let arm = self.arms.get(region.arms.start as usize)?;
        if !arm.is_placed() {
            return None;
        }
        let Shows::Component { component: child, .. } = arm.shows else {
            return None;
        };
        Some((ArmId(region.arms.start), child))
    }

    /// Mirrors `load_element::check_site`: resolves site targets on `target_comp`
    /// directly when it owns roots, or follows rootless single-use wrapper chains
    /// up to `APP_MAX_VIEW_DEPTH` (`PlanLimits::app().max_view_depth`).
    /// Resolves the target element object's engine kind for a site target
    /// `(arm_id, root, position)` using reusable caches.
    pub fn resolve_site_target_kind(
        &self,
        arm_id: ArmId,
        root: u32,
        position: u32,
        cache: &mut SiteTargetKindCache,
    ) -> Option<u16> {
        self.resolve_site_target_obj_kind(
            arm_id,
            root,
            position,
            &mut cache.direct_roots,
            &mut cache.resolved_site_roots,
        )
    }

    fn resolve_site_target_obj_kind(
        &self,
        arm_id: ArmId,
        root: u32,
        position: u32,
        direct_roots_cache: &mut HashMap<ComponentId, Vec<ElementId>>,
        resolved_site_roots_cache: &mut HashMap<ComponentId, Vec<ElementId>>,
    ) -> Option<u16> {
        let Shows::Component {
            component: target_comp,
            ..
        } = self.arms.get(arm_id.index())?.shows
        else {
            return None;
        };
        let roots_of_comp = resolved_site_roots_cache
            .entry(target_comp)
            .or_insert_with(|| {
                let direct = self.direct_roots_of_cached(target_comp, direct_roots_cache);
                if !direct.is_empty() {
                    return direct;
                }
                let mut cur = target_comp;
                for _ in 0..APP_MAX_VIEW_DEPTH {
                    let Some((_, next)) = self.single_use_wrapper_arm_of(cur, direct_roots_cache)
                    else {
                        return Vec::new();
                    };
                    cur = next;
                    let roots = self.direct_roots_of_cached(cur, direct_roots_cache);
                    if !roots.is_empty() {
                        return if roots.len() == 1 { roots } else { Vec::new() };
                    }
                }
                Vec::new()
            });
        let root_el = *roots_of_comp.get(root as usize)?;
        let obj_id = self.elements.get(root_el.index())?.objects.nth(position)?;
        self.element_objects.get(obj_id.index()).map(|o| o.kind)
    }

    /// Computes live components that can transitively mount or enclose any
    /// queried component root, so component-name queries restrict enclosing
    /// shared-element discovery to the queried subtree and its actual callers
    /// rather than unrelated sibling pages.
    #[allow(clippy::too_many_arguments)]
    fn compute_query_ancestors(
        &self,
        rev: &ReverseMountIndex,
        accepts_children: &[bool],
        live_components: &[bool],
        dynamic_artboard_targets: &BTreeSet<ComponentId>,
        roots: &[(ComponentId, ScreenTarget)],
        artboard_ref_cache: &mut HashMap<crate::ids::StrId, Option<ComponentId>>,
        face_artboards_cache: &mut HashMap<u32, Vec<ComponentId>>,
    ) -> Vec<bool> {
        let mut ancestors = vec![false; self.components.len()];
        let parent_index = (!dynamic_artboard_targets.is_empty()).then(|| {
            self.build_dynamic_artboard_parent_index(
                live_components,
                artboard_ref_cache,
                face_artboards_cache,
            )
        });
        let mut stack: Vec<ComponentId> = Vec::with_capacity(roots.len());
        for &(comp, _) in roots {
            if let Some(slot) = ancestors.get_mut(comp.index())
                && !*slot
            {
                *slot = true;
                stack.push(comp);
            }
        }
        let mut visited_faces: HashSet<u32> = HashSet::new();
        let mut wildcards_visited = false;
        while let Some(cur) = stack.pop() {
            if let Some(shows) = rev.shows_arms_by_comp.get(cur.index()) {
                for &(_, owner, _) in shows {
                    if live_components.get(owner.index()).copied().unwrap_or(false)
                        && let Some(slot) = ancestors.get_mut(owner.index())
                        && !*slot
                    {
                        *slot = true;
                        stack.push(owner);
                    }
                }
            }
            if let Some(slots) = rev.slot_arms_by_comp.get(cur.index()) {
                for &(arm_id, owner, _) in slots {
                    if !live_components.get(owner.index()).copied().unwrap_or(false) {
                        continue;
                    }
                    let host_accepts = self.arms.get(arm_id.index()).is_some_and(|arm| match arm.shows {
                        Shows::Component { component: host, .. } => {
                            accepts_children.get(host.index()).copied().unwrap_or(false)
                        }
                        Shows::Object(_) => false,
                    });
                    if host_accepts
                        && let Some(slot) = ancestors.get_mut(owner.index())
                        && !*slot
                    {
                        *slot = true;
                        stack.push(owner);
                    }
                }
            }
            if let Some(idx) = parent_index.as_ref() {
                if let Some(parents) = idx.direct_parents.get(&cur) {
                    for &parent in parents {
                        if let Some(slot) = ancestors.get_mut(parent.index())
                            && !*slot
                        {
                            *slot = true;
                            stack.push(parent);
                        }
                    }
                }
                if let Some(faces) = idx.target_faces.get(&cur) {
                    for &face_idx in faces {
                        if !visited_faces.insert(face_idx) {
                            continue;
                        }
                        if let Some(parents) = idx.face_parents.get(&face_idx) {
                            for &parent in parents {
                                if let Some(slot) = ancestors.get_mut(parent.index())
                                    && !*slot
                                {
                                    *slot = true;
                                    stack.push(parent);
                                }
                            }
                        }
                    }
                }
                if !wildcards_visited {
                    wildcards_visited = true;
                    for &parent in &idx.wildcard_parents {
                        if let Some(slot) = ancestors.get_mut(parent.index())
                            && !*slot
                        {
                            *slot = true;
                            stack.push(parent);
                        }
                    }
                }
            }
        }
        ancestors
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_direct_incoming_prop_fills(
        &self,
        anc: ComponentId,
        rev: &ReverseMountIndex,
        accepts_children: &[bool],
        live_components: &[bool],
        dynamic_artboard_targets: &BTreeSet<ComponentId>,
        queue: &mut Vec<ComponentId>,
        ancestors_visited: &mut [bool],
        target_prop_fills: &mut BTreeMap<(ComponentId, u16), PropFillState>,
        mut changed: Option<&mut Vec<(ComponentId, u16)>>,
    ) {
        // Components with no value props cannot depend on any caller's
        // prop fills, so we do not need to scan or climb their callers.
        if !self.has_value_props(anc) {
            return;
        }
        if dynamic_artboard_targets.contains(&anc) {
            self.mark_value_props_unconstrained(anc, target_prop_fills, changed.as_deref_mut());
        }
        if let Some(routes) = rev.routes_by_comp.get(anc.index()) {
            for &route_id in routes {
                if let Some(props) = self.route_props_of(route_id) {
                    for (pos, prop) in props.iter().enumerate() {
                        if let Fill::Value(code) = prop.fill
                            && let Ok(pos_u16) = u16::try_from(pos)
                            && target_prop_fills
                                .entry((anc, pos_u16))
                                .or_default()
                                .push_origin(PropOrigin {
                                    caller: None,
                                    source_arm: None,
                                    for_region: None,
                                    code,
                                    from_ancestor: true,
                                })
                            && let Some(out) = changed.as_deref_mut()
                        {
                            out.push((anc, pos_u16));
                        }
                    }
                }
            }
        }
        if let Some(stack_routes) = rev.stack_routes_by_comp.get(anc.index()) {
            for &route_id in stack_routes {
                if let Some(props) = self.stack_props_of(route_id) {
                    for (pos, prop) in props.iter().enumerate() {
                        if let Fill::Value(code) = prop.fill
                            && let Ok(pos_u16) = u16::try_from(pos)
                            && target_prop_fills
                                .entry((anc, pos_u16))
                                .or_default()
                                .push_origin(PropOrigin {
                                    caller: None,
                                    source_arm: None,
                                    for_region: None,
                                    code,
                                    from_ancestor: true,
                                })
                            && let Some(out) = changed.as_deref_mut()
                        {
                            out.push((anc, pos_u16));
                        }
                    }
                }
            }
        }
        if let Some(shows_arms) = rev.shows_arms_by_comp.get(anc.index()) {
            for &(arm_id, parent_comp, for_region) in shows_arms {
                if !live_components
                    .get(parent_comp.index())
                    .copied()
                    .unwrap_or(false)
                {
                    continue;
                }
                let is_placed = self
                    .arms
                    .get(arm_id.index())
                    .is_some_and(|arm| arm.is_placed());
                if let Some(props) = self.arm_props_of(arm_id) {
                    for (pos, prop) in props.iter().enumerate() {
                        if let ArmPropFill::Value(code) = prop.fill
                            && let Ok(pos_u16) = u16::try_from(pos)
                            && target_prop_fills
                                .entry((anc, pos_u16))
                                .or_default()
                                .push_origin(PropOrigin {
                                    caller: Some(parent_comp),
                                    source_arm: is_placed.then_some(arm_id),
                                    for_region,
                                    code,
                                    from_ancestor: true,
                                })
                            && let Some(out) = changed.as_deref_mut()
                        {
                            out.push((anc, pos_u16));
                        }
                    }
                }
                if let Some(seen) = ancestors_visited.get_mut(parent_comp.index())
                    && !*seen
                {
                    *seen = true;
                    queue.push(parent_comp);
                }
            }
        }
        if let Some(slot_arms) = rev.slot_arms_by_comp.get(anc.index()) {
            for &(arm_id, parent_comp, for_region) in slot_arms {
                if !live_components
                    .get(parent_comp.index())
                    .copied()
                    .unwrap_or(false)
                {
                    continue;
                }
                let host_accepts = self.arms.get(arm_id.index()).is_some_and(|arm| match arm.shows {
                    Shows::Component { component, .. } => accepts_children
                        .get(component.index())
                        .copied()
                        .unwrap_or(false),
                    Shows::Object(_) => false,
                });
                if !host_accepts {
                    continue;
                }
                if let Some(props) = self.slot_props_of(arm_id) {
                    for (pos, prop) in props.iter().enumerate() {
                        if let ArmPropFill::Value(code) = prop.fill
                            && let Ok(pos_u16) = u16::try_from(pos)
                            && target_prop_fills
                                .entry((anc, pos_u16))
                                .or_default()
                                .push_origin(PropOrigin {
                                    caller: Some(parent_comp),
                                    source_arm: None,
                                    for_region,
                                    code,
                                    from_ancestor: true,
                                })
                            && let Some(out) = changed.as_deref_mut()
                        {
                            out.push((anc, pos_u16));
                        }
                    }
                }
                if let Some(seen) = ancestors_visited.get_mut(parent_comp.index())
                    && !*seen
                {
                    *seen = true;
                    queue.push(parent_comp);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_ancestor_prop_fills(
        &self,
        rev: &ReverseMountIndex,
        accepts_children: &[bool],
        live_components: &[bool],
        dynamic_artboard_targets: &BTreeSet<ComponentId>,
        queue: &mut Vec<ComponentId>,
        ancestors_visited: &mut [bool],
        target_prop_fills: &mut BTreeMap<(ComponentId, u16), PropFillState>,
        mut changed: Option<&mut Vec<(ComponentId, u16)>>,
    ) {
        while let Some(anc) = queue.pop() {
            self.collect_direct_incoming_prop_fills(
                anc,
                rev,
                accepts_children,
                live_components,
                dynamic_artboard_targets,
                queue,
                ancestors_visited,
                target_prop_fills,
                changed.as_deref_mut(),
            );
        }
    }

    fn mark_value_props_unconstrained(
        &self,
        comp_id: ComponentId,
        prop_fills: &mut BTreeMap<(ComponentId, u16), PropFillState>,
        mut changed: Option<&mut Vec<(ComponentId, u16)>>,
    ) {
        let Some(props) = self.props_of(comp_id) else {
            return;
        };
        for (pos, prop) in props.iter().enumerate() {
            if matches!(prop.ty, PropType::Value(_))
                && let Ok(pos_u16) = u16::try_from(pos)
            {
                let state = prop_fills.entry((comp_id, pos_u16)).or_default();
                if !state.unconstrained {
                    state.unconstrained = true;
                    if let Some(out) = changed.as_deref_mut() {
                        out.push((comp_id, pos_u16));
                    }
                }
            }
        }
    }
}
