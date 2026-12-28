//! The machine's `scene` writes as plain engine operations, and the
//! engine's reports as the machine's `scene` events, for command-built
//! empty surfaces.
//!
//! No engine type is in it: a host that holds the engine applies each
//! [`Operation`] with its own setters and hands each report in as a
//! [`Report`]. A write or report it cannot carry is an [`Uncarried`]
//! value, never a panic, and never dropped: a batch is carried whole or
//! not at all.
//!
//! **Rows.** A `for`'s rows are keyed by bytes ([`key_bytes`], read back by
//! [`key_value`]), the same on every platform.
//!
//! **The page.** Every presented instance is drawn onto the empty surface
//! through command buffers (`NXCB` v1) carrying the machine's writes.
//!
//! **A row's step.** A component a `fade` or a `move` row presents plays
//! each half of a step from the plan's transition metadata
//! ([`primer_plan::ComponentTransition`]), driving fades and Magic Move
//! flights directly in command space.
//! step it played. Which step is written, when, and what a host waits
//! for, is the host's.
//!
//! **An engine event.** A report with no listener is an event a machine
//! of the scene fired on its own, such as a layer's when its animation
//! ends. [`heard`] hears one by its name, from the `engine_events` rows of
//! the component whose artboard it came from, as the machine's
//! [`Heard::Engine`].
//!
//! **A carried instance.** A `move` step that carries one living instance
//! of a `transferable` component between two rows leaves the use it came
//! from empty until it lands, when the engine gives that use a fresh
//! instance of its own. [`emptied`] says the engine path through that use,
//! which a write must not take until then, and the operations that start
//! the fresh instance as a use's occurrence is started; [`Fields::carried`]
//! moves the fields the instance holds to the use it went into.
//!
//! **Made content.** An arm on the created route has its content made,
//! set and dropped by command, by ids the machine gives. The writes of one
//! `scene` effect into one artboard instance are one command buffer
//! ([`commands`]), one [`Operation::Commands`] in the place of the first of
//! them, which the engine checks and applies whole or not at all.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

pub mod commands;

use primer_plan::compact_map::{CompactMap, CompactSet, EncodedMap, EncodedSet, SortedVecMap};
use primer_plan::property::{ValueKind, Written, words};
use primer_plan::{FlightSizeMode, SceneAsset, SharedElementKey, SharedElementTarget, field};
use nux_machine::{CommandValue, ComponentView, EventKind, Heard, Instance, InstanceView, Key, ObjectRef, OnStack, Presented, Shown, Step, View, Write};
use primer_plan::limits::{MAX_EVENT_SIZE, MAX_VIEW_DEPTH};
use primer_plan::{ArmRoute, ComponentId, ElementAt, EngineEventId, EngineValue, HandlerId, IslandRow, MotionPartId, Number, ObjectId, Plan, RegionId, RegionKind, RowId, Shows, SlotFill, StrId, TAP_EVENT, Tables, Value};

/// The runtime `AssetBase::name` for the platform's upright font face on an
/// empty command-built surface (matches `primer-compile`).
pub const PLATFORM_FONT: &str = "System";

/// The runtime `AssetBase::name` for the platform's italic font face on an
/// empty command-built surface (matches `primer-compile`).
pub const PLATFORM_ITALIC: &str = "System Italic";

/// Which host registration API registers a [`SceneAsset`] on an empty
/// command-built surface (`File::new_empty_surface` / `nux_file_new_empty`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceAssetKind {
    Font,
    Image,
    Video,
    Script,
    Shader,
    Model3d,
    Audio,
}

/// One asset descriptor for host registration on an empty command-built
/// surface, pairing its host registration [`SurfaceAssetKind`] with the exact
/// runtime `AssetBase::name` that command-created objects reference and any
/// declared intrinsic dimensions in pixels (`0` when unset).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceAsset<'a> {
    pub kind: SurfaceAssetKind,
    pub name: &'a str,
    pub width: u32,
    pub height: u32,
}

/// The runtime `AssetBase::name` that command-created objects use for `asset`.
pub fn asset_name(asset: &SceneAsset) -> &str {
    match asset {
        SceneAsset::PlatformFont { italic: false } => PLATFORM_FONT,
        SceneAsset::PlatformFont { italic: true } => PLATFORM_ITALIC,
        SceneAsset::Font { path }
        | SceneAsset::Picture { path, .. }
        | SceneAsset::Video { path, .. }
        | SceneAsset::Script { path }
        | SceneAsset::Shader { path }
        | SceneAsset::Model3d { path }
        | SceneAsset::Audio { path } => path.as_str(),
    }
}

/// The empty-surface registration descriptor for `asset`.
pub fn surface_asset(asset: &SceneAsset) -> SurfaceAsset<'_> {
    let (kind, width, height) = match asset {
        SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => (SurfaceAssetKind::Font, 0, 0),
        SceneAsset::Picture { width, height, .. } => (SurfaceAssetKind::Image, *width, *height),
        SceneAsset::Video { width, height, .. } => (SurfaceAssetKind::Video, *width, *height),
        SceneAsset::Script { .. } => (SurfaceAssetKind::Script, 0, 0),
        SceneAsset::Shader { .. } => (SurfaceAssetKind::Shader, 0, 0),
        SceneAsset::Model3d { .. } => (SurfaceAssetKind::Model3d, 0, 0),
        SceneAsset::Audio { .. } => (SurfaceAssetKind::Audio, 0, 0),
    };
    SurfaceAsset { kind, name: asset_name(asset), width, height }
}

/// The empty-surface registration descriptors for `assets`, preserving their
/// deterministic build order 1-to-1.
pub fn surface_assets(assets: &[SceneAsset]) -> Vec<SurfaceAsset<'_>> {
    assets.iter().map(surface_asset).collect()
}

/// Engine property key for `Image.assetId` (`ImageBase::assetIdPropertyKey`).
pub const IMAGE_ASSET_ID_PROPERTY: u16 = 206;

/// Engine type key for `Video` (`VideoBase`).
pub const VIDEO_TYPE_KEY: u16 = 60001;

/// Engine type key for `ScriptedDrawable` (`ScriptedDrawableBase`, 2D `canvas`).
pub const SCRIPTED_DRAWABLE_TYPE_KEY: u16 = 603;

/// Engine type key for `Scene3d` (`Scene3dBase`).
pub const SCENE3D_TYPE_KEY: u16 = 63100;
pub const SCENE3D_EVENT_SLOT_TYPE_KEY: u16 = 63101;
const SCENE3D_EVENT_NAME_PROP: u16 = 4;

/// Engine property key for `Video.posterAssetId` (`VideoBase::posterAssetIdPropertyKey`).
pub const VIDEO_POSTER_ASSET_ID_PROPERTY: u16 = 60009;

/// Armed bitmask flags for `video` events (returned by [`video_events_armed`]
/// and [`surface_video_events_armed`]). Hosts only arm/poll `timeupdate` when
/// `VIDEO_EVENT_TIMEUPDATE` is set.
pub const VIDEO_EVENT_ENDED: u32 = 1 << 0;
pub const VIDEO_EVENT_PAUSE: u32 = 1 << 1;
pub const VIDEO_EVENT_PLAYING: u32 = 1 << 2;
pub const VIDEO_EVENT_TIMEUPDATE: u32 = 1 << 3;
pub const VIDEO_EVENT_DURATIONCHANGE: u32 = 1 << 4;

/// One playback event reported by a host for a live `Video` occurrence.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VideoEvent {
    Ended,
    Pause,
    Playing,
    TimeUpdate(f64),
    DurationChange(f64),
}

impl VideoEvent {
    /// The handler event name in the plan for this video event.
    pub fn name(self) -> &'static str {
        match self {
            VideoEvent::Ended => words::VIDEO_ENDED,
            VideoEvent::Pause => words::VIDEO_PAUSE,
            VideoEvent::Playing => words::VIDEO_PLAYING,
            VideoEvent::TimeUpdate(_) => words::VIDEO_TIMEUPDATE,
            VideoEvent::DurationChange(_) => words::VIDEO_DURATIONCHANGE,
        }
    }

    /// The armed-event bitmask flag for this video event.
    pub fn flag(self) -> u32 {
        match self {
            VideoEvent::Ended => VIDEO_EVENT_ENDED,
            VideoEvent::Pause => VIDEO_EVENT_PAUSE,
            VideoEvent::Playing => VIDEO_EVENT_PLAYING,
            VideoEvent::TimeUpdate(_) => VIDEO_EVENT_TIMEUPDATE,
            VideoEvent::DurationChange(_) => VIDEO_EVENT_DURATIONCHANGE,
        }
    }
}

/// Engine type key for `ScriptInputArtboard` (`ScriptInputArtboardBase`).
pub const SCRIPT_INPUT_ARTBOARD_KIND: u16 = 621;

/// Engine property key for `ScriptInputArtboard.artboardId`
/// (`ScriptInputArtboardBase::artboardIdPropertyKey`).
pub const SCRIPT_INPUT_ARTBOARD_ID_PROPERTY: u16 = 876;

/// Engine type key for `LinearAnimation` (`LinearAnimationBase`).
const LINEAR_ANIMATION_KIND: u16 = 31;

/// Engine property key for `AnimationBase::namePropertyKey`.
const ANIMATION_NAME_PROPERTY: u16 = 55;

/// Engine type key for `LayerMask` (`LayerMaskBase`).
pub const LAYER_MASK_TYPE_KEY: u16 = 154;

/// A standalone command-built `LinearAnimation` definition created on a
/// surface, paired with its ordered target object command IDs (matching
/// `KeyedObject::objectId` slots `0..N`), ready to scrub via
/// `nux_engine::EnginePlayer::apply_linear_animation_def_at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceLinearAnimation {
    pub name: String,
    pub definition_id: u64,
    pub targets: Vec<Option<u64>>,
}

/// Every standalone command-built `LinearAnimation` currently live on
/// `component` in `state` (such as a recording component's root `keyframes`
/// timeline), preserving table order.
pub fn surface_linear_animations(plan: &Plan, component: ComponentId, state: &ComponentView) -> Vec<SurfaceLinearAnimation> {
    let t = plan.tables();
    let motions = t.motions_of(component);
    let mut out = Vec::new();
    for (idx, motion) in motions.iter().enumerate() {
        let Some(live) = state.live_motions.get(idx).and_then(Option::as_ref) else {
            continue;
        };
        let Some(def_part_idx) = motion.parts.start.checked_add(motion.definition) else {
            continue;
        };
        let Some(def_part) = t.motion_parts.get(def_part_idx as usize) else {
            continue;
        };
        if def_part.kind != LINEAR_ANIMATION_KIND {
            continue;
        }
        let Some(definition_id) = live.def_base.checked_add(u64::from(motion.definition)) else {
            continue;
        };
        let name = t
            .motion_constants_of(MotionPartId(def_part_idx))
            .and_then(|constants| {
                constants.iter().find_map(|c| {
                    if c.property == ANIMATION_NAME_PROPERTY
                        && let EngineValue::Text(str_id) = c.value
                    {
                        t.string(str_id)
                    } else {
                        None
                    }
                })
            })
            .unwrap_or("")
            .to_owned();
        let targets = live
            .targets
            .iter()
            .map(|target| match target {
                Some(ObjectRef::Id(id)) => Some(*id),
                _ => None,
            })
            .collect();
        out.push(SurfaceLinearAnimation { name, definition_id, targets });
    }
    out
}

/// Looks up one standalone command-built `LinearAnimation` on `component` by
/// authored `name`.
pub fn surface_linear_animation(
    plan: &Plan,
    component: ComponentId,
    state: &ComponentView,
    name: &str,
) -> Option<SurfaceLinearAnimation> {
    surface_linear_animations(plan, component, state)
        .into_iter()
        .find(|anim| anim.name == name)
}

/// Command IDs of parent objects that own a command-created `LayerMask`
/// (`kind == LAYER_MASK_TYPE_KEY`) in `writes`, deduplicated in first-seen
/// order.
pub fn surface_layer_mask_parents(writes: &[Write]) -> Vec<u64> {
    let mut out = Vec::new();
    for write in writes {
        if let Write::Create {
            kind,
            parent: Some(ObjectRef::Id(parent_id)),
            ..
        } = write
            && *kind == LAYER_MASK_TYPE_KEY
            && !out.contains(parent_id)
        {
            out.push(*parent_id);
        }
    }
    out
}

/// Engine type key for `LayoutComponent` (`LayoutComponentBase`).
const LAYOUT_COMPONENT_KIND: u16 = 409;

/// Engine type key for `LayoutCssStyle` (`LayoutCssStyleBase`).
const LAYOUT_CSS_STYLE_KIND: u16 = 61000;
const LAYOUT_CSS_POSITION_PROPERTY: u16 = 61002;
const LAYOUT_CSS_WIDTH_KIND_PROPERTY: u16 = 61021;
const LAYOUT_CSS_WIDTH_PROPERTY: u16 = 61022;
const LAYOUT_CSS_WIDTH_PERCENT_PROPERTY: u16 = 61023;
const LAYOUT_CSS_HEIGHT_KIND_PROPERTY: u16 = 61024;
const LAYOUT_CSS_HEIGHT_PROPERTY: u16 = 61025;
const LAYOUT_CSS_HEIGHT_PERCENT_PROPERTY: u16 = 61026;
const LAYOUT_CSS_INSET_TOP_KIND_PROPERTY: u16 = 61051;
const LAYOUT_CSS_INSET_TOP_PROPERTY: u16 = 61052;
const LAYOUT_CSS_INSET_RIGHT_KIND_PROPERTY: u16 = 61054;
const LAYOUT_CSS_INSET_RIGHT_PROPERTY: u16 = 61055;
const LAYOUT_CSS_INSET_LEFT_KIND_PROPERTY: u16 = 61060;
const LAYOUT_CSS_INSET_LEFT_PROPERTY: u16 = 61061;
const LAYOUT_CSS_Z_INDEX_KIND_PROPERTY: u16 = 61099;
const LAYOUT_CSS_Z_INDEX_PROPERTY: u16 = 61100;
const CSS_POSITION_ABSOLUTE: u32 = 2;
const CSS_INSET_KIND_LENGTH: u32 = 1;
const CSS_Z_INDEX_KIND_NUMBER: u32 = 1;
const CSS_SIZE_KIND_LENGTH_PERCENTAGE: u32 = 1;
const DEFAULT_COMPONENT_ARTBOARD_WIDTH: f32 = 320.0;
const DEFAULT_COMPONENT_ARTBOARD_HEIGHT: f32 = 240.0;

/// Prefix of runtime artboard names emitted for `canvas` `Input<Component>`
/// bindings on command-built empty surfaces.
pub const COMPONENT_ARTBOARD_PREFIX: &str = "nux:component:";

/// The runtime artboard name for `component` on an empty command-built surface
/// (matches `primer-compile`).
pub fn component_artboard_name(component: ComponentId) -> String {
    format!("{COMPONENT_ARTBOARD_PREFIX}{}", component.0)
}

/// Parses a `nux:component:<id>` runtime artboard name emitted for
/// `ScriptInputArtboard` back to its plan [`ComponentId`].
pub fn parse_component_artboard_name(name: &str) -> Option<ComponentId> {
    let raw = name.strip_prefix(COMPONENT_ARTBOARD_PREFIX)?;
    let id: u32 = raw.parse().ok()?;
    Some(ComponentId(id))
}

/// Distinct `(ComponentId, artboard_name)` pairs referenced by
/// `ScriptInputArtboard` (`Input<Component>`) bindings in `plan`, returned in
/// deterministic topological dependency order (nested component inputs before
/// the components whose `canvas` or placed children reference them).
pub fn referenced_component_artboards(plan: &Plan) -> Vec<(ComponentId, String)> {
    let t = plan.tables();
    let mut roots: Vec<ComponentId> = Vec::new();
    let mut referenced: EncodedSet<ComponentId> = EncodedSet::new();
    let mut deps: EncodedMap<ComponentId, Vec<ComponentId>> = EncodedMap::new();

    for element in &t.elements {
        let start = element.objects.start as usize;
        let end = start.saturating_add(element.objects.len as usize);
        let Some(objects) = t.element_objects.get(start..end) else {
            continue;
        };
        for object in objects {
            if object.kind != SCRIPT_INPUT_ARTBOARD_KIND {
                continue;
            }
            let c_start = object.constants.start as usize;
            let c_end = c_start.saturating_add(object.constants.len as usize);
            let Some(constants) = t.constants.get(c_start..c_end) else {
                continue;
            };
            for constant in constants {
                if constant.property != SCRIPT_INPUT_ARTBOARD_ID_PROPERTY {
                    continue;
                }
                let EngineValue::Asset(str_id) = constant.value else {
                    continue;
                };
                let Some(name) = t.string(str_id) else {
                    continue;
                };
                let Some(target) = parse_component_artboard_name(name) else {
                    continue;
                };
                if t.components.get(target.index()).is_none() {
                    continue;
                }
                if referenced.insert(target) {
                    roots.push(target);
                }
                if let Some(list) = deps.get_or_default(element.component) {
                    list.push(target);
                }
            }
        }
    }

    if roots.is_empty() {
        return Vec::new();
    }

    // Include child component edges (placed uses, `for` rows, and slot fills)
    // so a component whose child contains a `canvas` referencing another
    // `Input<Component>` is materialized after that inner target.
    for region in &t.regions {
        let a_start = region.arms.start as usize;
        let a_end = a_start.saturating_add(region.arms.len as usize);
        let Some(arms) = t.arms.get(a_start..a_end) else {
            continue;
        };
        for arm in arms {
            if let Shows::Component { component: child, .. } = arm.shows
                && let Some(list) = deps.get_or_default(region.component)
            {
                list.push(child);
            }
            if let Some(SlotFill { component: slot_comp, .. }) = arm.slot
                && let Some(list) = deps.get_or_default(region.component)
            {
                list.push(slot_comp);
            }
        }
    }

    let mut visited: EncodedSet<ComponentId> = EncodedSet::new();
    let mut out: Vec<(ComponentId, String)> = Vec::new();
    for root in roots {
        if visited.contains(&root) {
            continue;
        }
        // Iterative post-order DFS: `(node, next_child_index)`.
        let mut stack: Vec<(ComponentId, usize)> = vec![(root, 0)];
        visited.insert(root);
        while let Some((node, child_idx)) = stack.last_mut() {
            let current = *node;
            let next_child = deps.get(&current).and_then(|list| list.get(*child_idx)).copied();
            if let Some(child) = next_child {
                *child_idx = child_idx.saturating_add(1);
                if visited.insert(child) {
                    stack.push((child, 0));
                }
            } else {
                stack.pop();
                if referenced.contains(&current) {
                    out.push((current, component_artboard_name(current)));
                }
            }
        }
    }
    out
}

/// Initial `(width, height)` for a standalone component artboard registered on
/// an empty command-built surface. Uses explicit point `width` / `height` from
/// `component`'s first root `LayoutCssStyle` when authored, falling back to
/// `(fallback_width, fallback_height)` (or `320x240` when a fallback is `<= 0`).
pub fn component_artboard_size(plan: &Plan, component: ComponentId, fallback_width: f32, fallback_height: f32) -> (f32, f32) {
    let default_w = if fallback_width.is_finite() && fallback_width > 0.0 {
        fallback_width
    } else {
        DEFAULT_COMPONENT_ARTBOARD_WIDTH
    };
    let default_h = if fallback_height.is_finite() && fallback_height > 0.0 {
        fallback_height
    } else {
        DEFAULT_COMPONENT_ARTBOARD_HEIGHT
    };
    let t = plan.tables();
    let Some(root_element) = t.elements.iter().find(|el| {
        el.component == component
            && matches!(el.at, ElementAt::Instance { holder, .. } if holder == ObjectId(0))
    }) else {
        return (default_w, default_h);
    };
    let start = root_element.objects.start as usize;
    let end = start.saturating_add(root_element.objects.len as usize);
    let Some(objects) = t.element_objects.get(start..end) else {
        return (default_w, default_h);
    };
    let Some(css) = objects.iter().find(|obj| obj.kind == LAYOUT_CSS_STYLE_KIND && obj.parent == Some(0)) else {
        return (default_w, default_h);
    };
    let c_start = css.constants.start as usize;
    let c_end = c_start.saturating_add(css.constants.len as usize);
    let Some(constants) = t.constants.get(c_start..c_end) else {
        return (default_w, default_h);
    };
    let mut width_kind: Option<u32> = None;
    let mut width_pts: Option<f32> = None;
    let mut width_pct: f32 = 0.0;
    let mut height_kind: Option<u32> = None;
    let mut height_pts: Option<f32> = None;
    let mut height_pct: f32 = 0.0;
    for constant in constants {
        match (constant.property, &constant.value) {
            (LAYOUT_CSS_WIDTH_KIND_PROPERTY, EngineValue::Unsigned(v)) => width_kind = Some(*v),
            (LAYOUT_CSS_WIDTH_PROPERTY, EngineValue::Number(v)) => width_pts = Some(*v),
            (LAYOUT_CSS_WIDTH_PERCENT_PROPERTY, EngineValue::Number(v)) => width_pct = *v,
            (LAYOUT_CSS_HEIGHT_KIND_PROPERTY, EngineValue::Unsigned(v)) => height_kind = Some(*v),
            (LAYOUT_CSS_HEIGHT_PROPERTY, EngineValue::Number(v)) => height_pts = Some(*v),
            (LAYOUT_CSS_HEIGHT_PERCENT_PROPERTY, EngineValue::Number(v)) => height_pct = *v,
            _ => {}
        }
    }
    let width = match (width_kind, width_pts) {
        (Some(CSS_SIZE_KIND_LENGTH_PERCENTAGE), Some(pts)) if pts.is_finite() && pts > 0.0 && width_pct == 0.0 => pts,
        _ => default_w,
    };
    let height = match (height_kind, height_pts) {
        (Some(CSS_SIZE_KIND_LENGTH_PERCENTAGE), Some(pts)) if pts.is_finite() && pts > 0.0 && height_pct == 0.0 => pts,
        _ => default_h,
    };
    (width, height)
}

pub use commands::{
    CommandBufferMediaAssets, command_buffer_image_assets, command_buffer_media_assets,
    command_buffer_media_assets_compact, command_buffer_video_assets,
};

/// Distinct non-empty image asset names referenced by `Image.assetId`
/// (`IMAGE_ASSET_ID_PROPERTY`, excluding objects created as `Video` in
/// `writes`) or `Video.posterAssetId` (`VIDEO_POSTER_ASSET_ID_PROPERTY`) writes
/// in `writes`, in deterministic first-seen order.
pub fn referenced_image_assets(writes: &[Write]) -> Vec<&str> {
    let mut created_videos: CompactSet<u64> = CompactSet::new();
    for write in writes {
        if let Write::Create { id, kind, .. } = write
            && *kind == VIDEO_TYPE_KEY
        {
            created_videos.insert(*id);
        }
    }
    referenced_image_assets_with_videos_compact(writes, &created_videos)
}

/// Distinct non-empty image asset names referenced in `writes`, given the set
/// of live command-created `Video` object ids (`known_video_ids`) so later
/// rounds' `Video.assetId` writes are excluded from image assets while
/// `Video.posterAssetId` writes are included.
pub fn referenced_image_assets_with_videos<'a>(
    writes: &'a [Write],
    known_video_ids: &std::collections::BTreeSet<u64>,
) -> Vec<&'a str> {
    referenced_image_assets_with_predicate(writes, &|id| known_video_ids.contains(&id))
}

/// Companion to [`referenced_image_assets_with_videos`] backed by [`CompactSet<u64>`].
pub fn referenced_image_assets_with_videos_compact<'a>(
    writes: &'a [Write],
    known_video_ids: &CompactSet<u64>,
) -> Vec<&'a str> {
    referenced_image_assets_with_predicate(writes, &|id| known_video_ids.contains(&id))
}

fn referenced_image_assets_with_predicate<'a>(
    writes: &'a [Write],
    is_known_video: &dyn Fn(u64) -> bool,
) -> Vec<&'a str> {
    let mut seen: CompactSet<String> = CompactSet::new();
    let mut out: Vec<&str> = Vec::new();
    for write in writes {
        if let Write::SetId { id, property, value: CommandValue::Asset(name), .. } = write
            && !name.is_empty()
        {
            let is_image = *property == VIDEO_POSTER_ASSET_ID_PROPERTY
                || (*property == IMAGE_ASSET_ID_PROPERTY && !is_known_video(*id));
            if is_image && !seen.contains(name.as_str()) {
                seen.insert(name.clone());
                out.push(name.as_str());
            }
        }
    }
    out
}

/// Distinct non-empty video asset names referenced by `Video.assetId`
/// (`IMAGE_ASSET_ID_PROPERTY` on an object in `known_video_ids`) writes in
/// `writes`, in deterministic first-seen order.
pub fn referenced_video_assets<'a>(
    writes: &'a [Write],
    known_video_ids: &std::collections::BTreeSet<u64>,
) -> Vec<&'a str> {
    referenced_video_assets_with_predicate(writes, &|id| known_video_ids.contains(&id))
}

/// Companion to [`referenced_video_assets`] backed by [`CompactSet<u64>`].
pub fn referenced_video_assets_compact<'a>(
    writes: &'a [Write],
    known_video_ids: &CompactSet<u64>,
) -> Vec<&'a str> {
    referenced_video_assets_with_predicate(writes, &|id| known_video_ids.contains(&id))
}

fn referenced_video_assets_with_predicate<'a>(
    writes: &'a [Write],
    is_known_video: &dyn Fn(u64) -> bool,
) -> Vec<&'a str> {
    let mut seen: CompactSet<String> = CompactSet::new();
    let mut out: Vec<&str> = Vec::new();
    for write in writes {
        if let Write::SetId { id, property, value: CommandValue::Asset(name), .. } = write
            && *property == IMAGE_ASSET_ID_PROPERTY
            && is_known_video(*id)
            && !name.is_empty()
            && !seen.contains(name.as_str())
        {
            seen.insert(name.clone());
            out.push(name.as_str());
        }
    }
    out
}

/// One nested artboard on the way from the page to an object: the host's
/// local id in the artboard reached so far, and that artboard's id in the
/// file ([`ComponentAddresses::global`]); the first is always the page's
/// row ([`Drawn::row`]). The
/// engine's path segment, field for field, and, when the host is a keyed
/// list, the key of the row the path goes through ([`key_bytes`]): the
/// engine's row key beside its path, in path order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub artboard: u32,
    pub host: u32,
    pub key: Option<Vec<u8>>,
}

/// One engine operation on an object of the page, or of an artboard nested
/// in it: the object by the path of hosts to its artboard (none for the
/// page's own) and its local id there, a property by the engine's key. A row of a keyed list
/// by the list and the row's key ([`key_bytes`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Operation {
    /// Set a property to a value of its kind.
    Set { path: Vec<Segment>, local_id: u32, property: u16, value: Written },
    /// Set a property of a command-created object by its created id
    /// (`SceneObject::created`), routing through the player's value writer so
    /// live moves and `PropertyTransition` records ease it.
    SetCreated { path: Vec<Segment>, id: u64, property: u16, value: Written },
    /// Reset what the engine holds under an object, the object included.
    Reset { path: Vec<Segment>, local_id: u32 },
    /// Mount a fresh row `key` at the end of the keyed list `local_id`.
    Mount { path: Vec<Segment>, local_id: u32, key: Vec<u8> },
    /// Remove the row `key` of the keyed list `local_id`, discarding it.
    Remove { path: Vec<Segment>, local_id: u32, key: Vec<u8> },
    /// Move the row `key` of the keyed list `local_id` to `place` among
    /// its rows, keeping its instance.
    Move { path: Vec<Segment>, local_id: u32, key: Vec<u8>, place: u32 },
    /// Mount a fresh row `key` at the end of the keyed list `local_id`,
    /// made from the artboard at `artboard` among the file's artboards,
    /// one the list declares: the page's row of a presented instance.
    MountFrom { path: Vec<Segment>, local_id: u32, key: Vec<u8>, artboard: u32 },
    /// Set the number input `input` of the machine the row `key` of the
    /// keyed list `local_id` plays to `value`.
    RowInputNumber { path: Vec<Segment>, local_id: u32, key: Vec<u8>, input: String, value: f32 },
    /// Apply a command buffer ([`commands`]) to the artboard instance
    /// `path` leads to (the page's own with none), whole or not at all.
    Commands { path: Vec<Segment>, buffer: Vec<u8> },
}

/// Why a write or report was not carried.
#[derive(Debug, Clone, PartialEq)]
pub enum Uncarried {
    /// A path the records hold no host for: a write's step through a row
    /// where the host is no keyed list, or through an arm where it is one,
    /// or deeper than a view nests; a report's segment through an artboard
    /// or a host that is not the next on its way, or with a row key where
    /// the host is no keyed list or none where it is one.
    Path,
    /// A row's key that is no key: a value of a kind no key is, or bytes
    /// that spell none ([`key_value`]).
    Key,
    /// A kind of write the records do not carry yet, by its name.
    Write(&'static str),
    /// No such instance is presented.
    NotPresented(Instance),
    /// The instance's component has no artboard: it has no view, or the
    /// page does not declare it.
    NoArtboard(ComponentId),
    /// No address for this key of this object: an attribute with no
    /// meaning yet.
    NoProperty { object: ObjectId, key: StrId },
    /// No address for this side of this region.
    NoArm { region: RegionId, arm: u32 },
    /// No host for the instance this arm of this region shows.
    NoHost { region: RegionId, arm: u32 },
    /// No handler is heard from this listener raising this event.
    NoHandler { listener_target: u32, event: String },
    /// No `engine_events` row of the component reported from names this
    /// event, which no listener raised.
    NoEngineEvent { event: String },
    /// No input of the machine reached, or no record of its host that
    /// sets it, has the plan's name `input`.
    NoInput { input: StrId },
    /// A value the property's kind cannot hold, where the driver writes it
    /// itself: a page row's size ([`sized`]). A machine's write of one is
    /// passed over ([`operations`]).
    Value { kind: ValueKind, value: Value },
    /// A `change` report that carries no field text.
    NoText,
    /// A text field of an `input` the plan has no island for.
    NoIsland(ObjectId),
    /// No `input`'s field has this local id in the artboard reached.
    NoField(u32),
    /// No live command-created `input`'s field has this id in the artboard reached.
    NoCreatedField(u64),
    /// A command names an object of the scene file the artboard reached
    /// holds no record of.
    NoObject(ObjectId),
    /// A text, bytes or asset name longer than a command buffer's record
    /// holds (4 GiB).
    TooLong,
}

/// The key of the page's row `instance` is drawn in: its number's
/// ([`key_bytes`]). An instance no number holds exactly is
/// [`Uncarried::Key`].
pub fn row_key(instance: Instance) -> Result<[u8; 9], Uncarried> {
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (number, back) = {
        let number = instance.0 as f64;
        // 2^64, past every instance: a number there reads back as `u64::MAX`.
        (number, if number < 18_446_744_073_709_551_616.0 { Some(number as u64) } else { None })
    };
    if back != Some(instance.0) {
        return Err(Uncarried::Key);
    }
    let number = Number::new(number).ok_or(Uncarried::Key)?;
    <[u8; 9]>::try_from(key_bytes(&Value::Number(number))?.as_slice()).map_err(|_| Uncarried::Key)
}

/// The instance whose row of the page `key` is ([`row_key`] read back),
/// or [`Uncarried::Key`] for bytes no instance's row is keyed by.
pub fn row_instance(key: &[u8]) -> Result<Instance, Uncarried> {
    let Value::Number(number) = key_value(key)? else {
        return Err(Uncarried::Key);
    };
    let number = number.get();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let instance = Instance(number as u64);
    if row_key(instance)?.as_slice() != key {
        return Err(Uncarried::Key);
    }
    Ok(instance)
}

/// One instance of the stack as [`component`] reads it: a presented route
/// (`Record::presented`), or an instance of either kind of plan
/// (`Record::stack`), whose component is its route's or, in a plan with a
/// router, its entry's row's.
pub trait Stacked {
    fn instance(&self) -> Instance;
    fn component(&self, t: &Tables) -> Option<ComponentId>;
}

impl Stacked for Presented {
    fn instance(&self) -> Instance {
        self.instance
    }

    fn component(&self, t: &Tables) -> Option<ComponentId> {
        t.routes.get(self.route.index()).map(|row| row.component)
    }
}

impl Stacked for OnStack {
    fn instance(&self) -> Instance {
        self.instance
    }

    fn component(&self, t: &Tables) -> Option<ComponentId> {
        match self.shown {
            Shown::Route(route) => t.routes.get(route.index()).map(|row| row.component),
            Shown::Entry(route) => t.stack_routes.get(route.index()).map(|row| row.component),
        }
    }
}

/// Lower command writes of a wholly command-made component directly onto an
/// empty command-built surface (`File::new_empty_surface` /
/// `nux_file_new_empty`, zero `.riv` scene bytes, no `PageAddress` or
/// `ComponentAddresses`): root artboard at `Reference::Loaded(0)` and engine
/// path `[]`.
///
/// Any non-empty machine path (`!write.at().is_empty()`), non-command scene
/// write, or non-zero file object reference (`ObjectRef::File(id)` with
/// `id != ObjectId(0)`) is refused rather than silently dropped.
pub fn surface_operations(writes: &[Write]) -> Result<Vec<Operation>, Uncarried> {
    surface_row_operations(writes, None)
}

/// Like [`surface_operations`], optionally layering an in-page overlay row
/// (`overlay_z = Some(z)`) out of normal block flow directly over the page's
/// bottom row on a shared empty command-built surface.
///
/// Each root `LayoutComponent` created directly under the empty surface root
/// (`ObjectId(0)`) gets `position: absolute; top: 0; right: 0; left: 0; z-index: z`
/// on its child `LayoutCssStyle` (unless its final `position` write is already
/// `absolute` or `z-index` is explicitly set), so arriving and leaving rows
/// overlap at `(0, 0)` without pushing the lower row off-screen while still
/// preserving intrinsic auto-height for fit-content sheets.
pub fn surface_row_operations(writes: &[Write], overlay_z: Option<u32>) -> Result<Vec<Operation>, Uncarried> {
    surface_row_operations_with_roots(writes, overlay_z, &[], &[])
}

/// Like [`surface_row_operations`], additionally supplying pre-existing
/// engine-space overlay root `LayoutComponent` IDs (`existing_root_boxes`) and
/// their `LayoutCssStyle` IDs (`existing_root_styles`).
///
/// - A `LayoutCssStyle` newly created under an existing overlay root box (for
///   example during `adopt` diffing) still receives overlay `position: absolute`,
///   insets, and `z-index`.
/// - Any subsequent non-absolute `position` write (`Static`/`Relative`) targeting
///   a known overlay root style is rewritten to `position: absolute` so
///   `<stack>` roots and `inherited_stack` updates never drop an overlay row
///   back into normal block flow.
/// - Any style whose own ID or parent box ID is dropped in the same `writes`
///   slice is skipped so no trailing `Set` targets a dropped node.
pub fn surface_row_operations_with_roots(
    writes: &[Write],
    overlay_z: Option<u32>,
    existing_root_boxes: &[u64],
    existing_root_styles: &[u64],
) -> Result<Vec<Operation>, Uncarried> {
    if writes.is_empty() {
        return Ok(Vec::new());
    }
    let mut overlay_root_boxes: CompactSet<u64> = existing_root_boxes.iter().copied().collect();
    let mut overlay_root_styles: Vec<(u64, u64)> = Vec::new();
    let mut known_overlay_styles: CompactSet<u64> = existing_root_styles.iter().copied().collect();
    let mut final_position: CompactMap<u64, Option<u32>> = CompactMap::new();
    let mut explicit_z_index: CompactSet<u64> = CompactSet::new();
    let mut dropped_ids: CompactSet<u64> = CompactSet::new();
    if overlay_z.is_some() {
        for write in writes {
            match write {
                Write::Create { id, kind, parent: Some(ObjectRef::File(ObjectId(0))), .. } if *kind == LAYOUT_COMPONENT_KIND => {
                    overlay_root_boxes.insert(*id);
                }
                Write::Create { id, kind, parent: Some(ObjectRef::Id(parent_id)), .. }
                    if *kind == LAYOUT_CSS_STYLE_KIND && overlay_root_boxes.contains(parent_id) =>
                {
                    overlay_root_styles.push((*id, *parent_id));
                    known_overlay_styles.insert(*id);
                }
                Write::SetId { id, property, value, .. } => {
                    if *property == LAYOUT_CSS_POSITION_PROPERTY {
                        let pos = match value {
                            CommandValue::Unsigned(v) => Some(*v),
                            _ => None,
                        };
                        final_position.insert(*id, pos);
                    } else if *property == LAYOUT_CSS_Z_INDEX_KIND_PROPERTY {
                        explicit_z_index.insert(*id);
                    }
                }
                Write::Drop { id, .. } => {
                    dropped_ids.insert(*id);
                }
                _ => {}
            }
        }
    }
    let mut carried = Vec::with_capacity(writes.len());
    let mut batch: Vec<commands::Command> = Vec::with_capacity(writes.len());
    let mut batch_at: Option<usize> = None;
    let mut created_in_batch: CompactSet<u64> = CompactSet::new();
    for write in writes {
        if !write.at().is_empty() {
            return Err(Uncarried::Path);
        }
        if !write.is_command() {
            let kind = match write {
                Write::Hide { .. } => "hide",
                Write::Show { .. } => "show",
                Write::Reset { .. } => "reset",
                Write::Set { .. } => "set",
                Write::Mount { .. } => "mount",
                Write::Remove { .. } => "remove",
                Write::Move { .. } => "move",
                Write::Input { .. } => "input",
                Write::Fire { .. } | Write::FireId { .. } => "fire",
                Write::Create { .. }
                | Write::MoveId { .. }
                | Write::SetId { .. }
                | Write::Drop { .. }
                | Write::Play { .. }
                | Write::PlayFollow { .. }
                | Write::Bind { .. }
                | Write::BindSource { .. }
                | Write::MotionInput { .. }
                | Write::MotionFire { .. }
                | Write::End { .. }
                | Write::Sleep { .. } => "command",
            };
            return Err(Uncarried::Write(kind));
        }
        if let Write::SetId { id, property, value, .. } = write
            && !created_in_batch.contains(id)
        {
            let written = match value {
                CommandValue::Number(n) => Some(Written::Number(*n)),
                CommandValue::Color(c) => Some(Written::Color(*c)),
                _ => None,
            };
            if let Some(value) = written {
                carried.push(Operation::SetCreated { path: Vec::new(), id: *id, property: *property, value });
                continue;
            }
        }
        let command = if overlay_z.is_some()
            && let Write::SetId { id, property, value, .. } = write
            && *property == LAYOUT_CSS_POSITION_PROPERTY
            && known_overlay_styles.contains(id)
            && !created_in_batch.contains(id)
            && !matches!(value, CommandValue::Unsigned(CSS_POSITION_ABSOLUTE))
        {
            commands::Command::Set {
                object: commands::Reference::Id(*id),
                property: LAYOUT_CSS_POSITION_PROPERTY,
                value: commands::Value::Unsigned(CSS_POSITION_ABSOLUTE),
            }
        } else {
            surface_command(write)?
        };
        if batch_at.is_none() {
            batch_at = Some(carried.len());
            carried.push(Operation::Commands { path: Vec::new(), buffer: Vec::new() });
        }
        batch.push(command);
        if let Write::Create { id, .. } = write {
            created_in_batch.insert(*id);
        }
    }
    if let Some(z) = overlay_z
        && !overlay_root_styles.is_empty()
    {
        for (css_id, parent_box_id) in overlay_root_styles {
            if dropped_ids.contains(&css_id) || dropped_ids.contains(&parent_box_id) {
                continue;
            }
            let needs_position = final_position.get(&css_id) != Some(&Some(CSS_POSITION_ABSOLUTE));
            let needs_z = !explicit_z_index.contains(&css_id);
            if !needs_position && !needs_z {
                continue;
            }
            if batch_at.is_none() {
                batch_at = Some(carried.len());
                carried.push(Operation::Commands { path: Vec::new(), buffer: Vec::new() });
            }
            if needs_position {
                batch.push(commands::Command::Set {
                    object: commands::Reference::Id(css_id),
                    property: LAYOUT_CSS_POSITION_PROPERTY,
                    value: commands::Value::Unsigned(CSS_POSITION_ABSOLUTE),
                });
                batch.push(commands::Command::Set {
                    object: commands::Reference::Id(css_id),
                    property: LAYOUT_CSS_INSET_TOP_KIND_PROPERTY,
                    value: commands::Value::Unsigned(CSS_INSET_KIND_LENGTH),
                });
                batch.push(commands::Command::Set {
                    object: commands::Reference::Id(css_id),
                    property: LAYOUT_CSS_INSET_TOP_PROPERTY,
                    value: commands::Value::Number(0.0),
                });
                batch.push(commands::Command::Set {
                    object: commands::Reference::Id(css_id),
                    property: LAYOUT_CSS_INSET_RIGHT_KIND_PROPERTY,
                    value: commands::Value::Unsigned(CSS_INSET_KIND_LENGTH),
                });
                batch.push(commands::Command::Set {
                    object: commands::Reference::Id(css_id),
                    property: LAYOUT_CSS_INSET_RIGHT_PROPERTY,
                    value: commands::Value::Number(0.0),
                });
                batch.push(commands::Command::Set {
                    object: commands::Reference::Id(css_id),
                    property: LAYOUT_CSS_INSET_LEFT_KIND_PROPERTY,
                    value: commands::Value::Unsigned(CSS_INSET_KIND_LENGTH),
                });
                batch.push(commands::Command::Set {
                    object: commands::Reference::Id(css_id),
                    property: LAYOUT_CSS_INSET_LEFT_PROPERTY,
                    value: commands::Value::Number(0.0),
                });
            }
            if needs_z {
                batch.push(commands::Command::Set {
                    object: commands::Reference::Id(css_id),
                    property: LAYOUT_CSS_Z_INDEX_KIND_PROPERTY,
                    value: commands::Value::Unsigned(CSS_Z_INDEX_KIND_NUMBER),
                });
                batch.push(commands::Command::Set {
                    object: commands::Reference::Id(css_id),
                    property: LAYOUT_CSS_Z_INDEX_PROPERTY,
                    value: commands::Value::Number(z as f32),
                });
            }
        }
    }
    if let Some(at) = batch_at {
        let buffer = commands::encode(&batch)?;
        if let Some(Operation::Commands { buffer: slot, .. }) = carried.get_mut(at) {
            *slot = buffer;
        }
    }
    Ok(carried)
}

fn surface_command(write: &Write) -> Result<commands::Command, Uncarried> {
    command_with(write, |object| match object {
        ObjectRef::File(ObjectId(0)) => Ok(commands::Reference::Loaded(0)),
        ObjectRef::File(object) => Err(Uncarried::NoObject(*object)),
        ObjectRef::Id(id) => Ok(commands::Reference::Id(*id)),
    })
}

fn command_with<F>(write: &Write, object: F) -> Result<commands::Command, Uncarried>
where
    F: Fn(&ObjectRef) -> Result<commands::Reference, Uncarried>,
{
    use commands::{Command, Reference, Value};
    let command_value = |value: &CommandValue| match value {
        CommandValue::Number(n) => Value::Number(*n),
        CommandValue::Unsigned(n) => Value::Unsigned(*n),
        CommandValue::Bool(b) => Value::Bool(*b),
        CommandValue::Color(c) => Value::Color(*c),
        CommandValue::Text(text) => Value::Text(text.clone()),
        CommandValue::Bytes(bytes) => Value::Bytes(bytes.clone()),
        CommandValue::Id(id) => Value::Object(Reference::Id(*id)),
        CommandValue::Asset(name) => Value::Asset(name.clone()),
    };
    Ok(match write {
        Write::Create { id, kind, parent, after, .. } => Command::Create {
            id: *id,
            kind: *kind,
            parent: parent.as_ref().map(&object).transpose()?,
            after: after.as_ref().map(&object).transpose()?,
        },
        Write::SetId { id, property, value, .. } => Command::Set {
            object: Reference::Id(*id),
            property: *property,
            value: command_value(value),
        },
        Write::Drop { id, exit, .. } => Command::Drop {
            element: Reference::Id(*id),
            exit: exit.as_ref().map(|exit| {
                (
                    Reference::Id(exit.definition),
                    exit.targets.iter().map(|target| Some(Reference::Id(*target))).collect(),
                )
            }),
        },
        Write::MoveId { id, parent, after, .. } => Command::Move {
            id: Reference::Id(*id),
            parent: object(parent)?,
            after: after.as_ref().map(&object).transpose()?,
        },
        Write::Play { motion, definition, targets, .. } => Command::Play {
            motion: *motion,
            definition: Reference::Id(*definition),
            targets: targets.iter().map(|one| one.as_ref().map(&object).transpose()).collect::<Result<Vec<_>, _>>()?,
        },
        Write::PlayFollow { motion, definition, targets, source, .. } => Command::PlayFollow {
            motion: *motion,
            definition: Reference::Id(*definition),
            targets: targets.iter().map(|one| object(one).map(Some)).collect::<Result<Vec<_>, _>>()?,
            source: source.as_ref().map(&object).transpose()?,
        },
        Write::Bind { motion, slot, object: target, .. } => Command::Bind {
            motion: *motion,
            slot: *slot,
            object: object(target)?,
        },
        Write::BindSource { motion, source, .. } => Command::BindSource {
            motion: *motion,
            source: source.as_ref().map(&object).transpose()?,
        },
        Write::MotionInput { motion, input, value, .. } => Command::Input {
            motion: *motion,
            input: *input,
            value: command_value(value),
        },
        Write::MotionFire { motion, input, .. } => Command::Fire {
            motion: *motion,
            input: *input,
        },
        Write::End { motion, .. } => Command::End { motion: *motion },
        Write::Sleep { root, asleep, motions, .. } => {
            let mut ids = Vec::with_capacity(motions.len().saturating_add(1));
            ids.push(object(root)?);
            for motion in motions {
                ids.push(Reference::Id(*motion));
            }
            Command::Sleep { ids, asleep: *asleep }
        }
        _ => return Err(Uncarried::Write("command")),
    })
}

/// Collect the machine-space root `LayoutComponent` IDs and their direct child
/// `LayoutCssStyle` IDs owned directly under `ObjectId(0)` by `instance_view`
/// of `component` on an empty command-built surface.
pub fn surface_row_root_box_and_style_ids(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
) -> (Vec<u64>, Vec<u64>) {
    let t = plan.tables();
    let mut boxes = Vec::new();
    let mut styles = Vec::new();
    let push_element = |element: primer_plan::ElementId, root_id: u64, boxes: &mut Vec<u64>, styles: &mut Vec<u64>| {
        let Some(objs) = t.element_objects_of(element) else {
            return;
        };
        if !objs.first().is_some_and(|o| o.kind == LAYOUT_COMPONENT_KIND) {
            return;
        }
        boxes.push(root_id);
        for (css_pos, obj) in objs.iter().enumerate() {
            if obj.kind == LAYOUT_CSS_STYLE_KIND
                && obj.parent == Some(0)
                && let Ok(offset) = u64::try_from(css_pos)
                && let Some(style_id) = root_id.checked_add(offset)
            {
                styles.push(style_id);
            }
        }
    };
    if let Some(state) = instance_view.state.as_ref() {
        if let Some(base) = state.made_with {
            for &element in plan.instance_content(component) {
                if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Instance { holder, .. }) if holder == ObjectId(0))
                    && let Some(id) = plan.instance_place(element).and_then(|before| base.checked_add(before))
                {
                    push_element(element, id, &mut boxes, &mut styles);
                }
            }
        }
        if let Some(regions) = t.regions_of(component) {
            for ((region, made_id), showing) in regions.iter().zip(&state.made).zip(&state.showing) {
                if region.object != ObjectId(0) {
                    continue;
                }
                let Some(&arm_base) = made_id.as_ref() else {
                    continue;
                };
                if let Some(arm_id) = showing.and_then(|arm| region.arms.nth(arm)) {
                    for &element in plan.arm_content(arm_id) {
                        if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Arm(_)))
                            && let Some((_, before)) = plan.element_place(element)
                            && let Some(id) = arm_base.checked_add(before)
                        {
                            push_element(element, id, &mut boxes, &mut styles);
                        }
                    }
                }
            }
        }
    }
    (boxes, styles)
}

/// Lower teardown commands (`Command::End` for every live motion and
/// `Command::Drop` for every top-level command-built layout root) when an
/// in-scene row `instance_view` of `component` leaves a still-open empty
/// command-built surface.
///
/// Parentless definition objects (`shared_defs`, `follow_defs`, `motion_defs`,
/// `exit_defs`) are never dropped (`nux-runtime` rejects `Command::Drop` on
/// non-layout objects with `BatchProblem::DropNotLayoutBox`) and are instead
/// pooled on the native page's bottom row by `nux-machine` so repeated
/// push/pop cycles reuse them with zero leaks.
pub fn surface_drop_operations(plan: &Plan, component: ComponentId, instance_view: &InstanceView) -> Result<Vec<Operation>, Uncarried> {
    surface_drop_operations_with_live(plan, component, instance_view, core::iter::empty())
}

/// Like [`surface_drop_operations`], additionally excluding any layout roots
/// or live motions still owned by a surviving row in `live_view` (such as a
/// `transferable` component carried out of the leaving row during a
/// `presentation="move"` navigation).
pub fn surface_drop_operations_excluding(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    live_view: &View,
) -> Result<Vec<Operation>, Uncarried> {
    surface_drop_operations_with_live(plan, component, instance_view, live_view.instances.iter())
}

/// Like [`surface_drop_operations`], excluding any layout roots or live motions
/// owned by the caller-supplied `surviving` views (strictly scoped to the same
/// native page / shared artboard, since command IDs are allocated independently
/// per native page).
pub fn surface_drop_operations_excluding_views<'a>(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    surviving: impl IntoIterator<Item = &'a InstanceView>,
) -> Result<Vec<Operation>, Uncarried> {
    surface_drop_operations_with_live(plan, component, instance_view, surviving)
}

/// Collect every top-level (`ObjectId(0)`) command-built layout root owned
/// directly by `(comp, state)` — matching `nux_machine::made::push_own_surface_roots`
/// 1-to-1: `ElementAt::Instance` roots with `holder == ObjectId(0)` and all
/// `ElementAt::Arm` roots of showing `region.object == ObjectId(0)` inline
/// created arms. When `keep_bases` is `Some`, bases present in `keep_bases`
/// (e.g. a transferable subtree carried to a surviving row) are skipped.
fn push_own_surface_roots(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    keep_bases: Option<&CompactSet<u64>>,
    out: &mut Vec<u64>,
) {
    let t = plan.tables();
    let kept = |base: u64| keep_bases.is_some_and(|set| set.contains(&base));
    if let Some(base) = state.made_with
        && !kept(base)
    {
        for &element in plan.instance_content(comp) {
            if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Instance { holder, .. }) if holder == ObjectId(0))
                && let Some(id) = plan.instance_place(element).and_then(|before| base.checked_add(before))
            {
                out.push(id);
            }
        }
    }
    if let Some(regions) = t.regions_of(comp) {
        for ((region, made_id), showing) in regions.iter().zip(&state.made).zip(&state.showing) {
            if region.object != ObjectId(0) {
                continue;
            }
            let Some(&arm_base) = made_id.as_ref() else {
                continue;
            };
            if kept(arm_base) {
                continue;
            }
            if let Some(arm_id) = showing.and_then(|arm| region.arms.nth(arm)) {
                let mut pushed = false;
                for &element in plan.arm_content(arm_id) {
                    if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Arm(_)))
                        && let Some((_, before)) = plan.element_place(element)
                        && let Some(id) = arm_base.checked_add(before)
                    {
                        out.push(id);
                        pushed = true;
                    }
                }
                if !pushed {
                    out.push(arm_base);
                }
            } else {
                out.push(arm_base);
            }
        }
    }
}

fn surface_drop_operations_with_live<'a>(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    surviving: impl IntoIterator<Item = &'a InstanceView>,
) -> Result<Vec<Operation>, Uncarried> {
    let mut iter = surviving.into_iter();
    surface_drop_operations_with_live_dyn(plan, component, instance_view, &mut iter)
}

#[inline(never)]
fn surface_drop_operations_with_live_dyn<'a>(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    surviving: &mut dyn Iterator<Item = &'a InstanceView>,
) -> Result<Vec<Operation>, Uncarried> {
    let t = plan.tables();
    let mut keep_bases: CompactSet<u64> = CompactSet::new();
    let mut keep_motions: CompactSet<u64> = CompactSet::new();
    let mut record_state = |state: &ComponentView| {
        if let Some(base) = state.made_with {
            keep_bases.insert(base);
        }
        for base in state.made.iter().flatten() {
            keep_bases.insert(*base);
        }
        for &(motion, _) in state.follow_motions.iter().flatten() {
            keep_motions.insert(motion);
        }
        for live in state.live_motions.iter().flatten() {
            keep_motions.insert(live.motion);
        }
        if let Some(ce) = &state.carry_easing
            && ce.motion != 0
        {
            keep_motions.insert(ce.motion);
        }
    };
    for inst in surviving {
        if inst.instance == instance_view.instance {
            continue;
        }
        if let Some(state) = inst.state.as_ref() {
            record_state(state);
        }
        for nested in &inst.nested {
            record_state(&nested.state);
        }
    }
    let mut ends: Vec<Write> = Vec::new();
    let mut drops: Vec<Write> = Vec::new();

    let collect_state = |comp: ComponentId, state: &ComponentView, drop_roots: bool, ends: &mut Vec<Write>, drops: &mut Vec<Write>| {
        for &(motion, _) in state.follow_motions.iter().flatten() {
            if !keep_motions.contains(&motion) {
                ends.push(Write::End { at: Vec::new(), motion });
            }
        }
        for live in state.live_motions.iter().flatten() {
            if !keep_motions.contains(&live.motion) {
                ends.push(Write::End { at: Vec::new(), motion: live.motion });
            }
        }
        if let Some(ce) = &state.carry_easing
            && ce.motion != 0
            && !keep_motions.contains(&ce.motion)
        {
            ends.push(Write::End { at: Vec::new(), motion: ce.motion });
        }
        if !drop_roots {
            return;
        }
        let mut own_roots = Vec::new();
        push_own_surface_roots(plan, comp, state, Some(&keep_bases), &mut own_roots);
        for id in own_roots {
            drops.push(Write::Drop { at: Vec::new(), id, exit: None });
        }
    };

    if let Some(state) = instance_view.state.as_ref() {
        collect_state(component, state, true, &mut ends, &mut drops);
    }

    type NodeMeta = (ComponentId, Option<(ComponentId, Option<u32>)>, bool);
    let mut nodes: Vec<Option<NodeMeta>> = Vec::with_capacity(instance_view.nested.len());
    for nested in &instance_view.nested {
        let parent_info = match nested.parent {
            None => Some((component, None, true)),
            Some(index) => nodes.get(index as usize).copied().flatten(),
        };
        let Some((_parent_comp, parent_slot, parent_drops)) = parent_info else {
            nodes.push(None);
            continue;
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (child_comp, my_slot) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller.and_then(|c| nodes.get(c as usize).copied().flatten().and_then(|(_, s, _)| s));
            (slot_comp, next_slot)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_row = region.arms.nth(arm_pos).and_then(|arm| t.arms.get(arm.index()));
            let Some(child_comp) = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            }) else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            (child_comp, next_slot)
        };
        let child_drops = parent_drops && region.object == ObjectId(0);
        collect_state(child_comp, &nested.state, child_drops, &mut ends, &mut drops);
        nodes.push(Some((child_comp, my_slot, child_drops)));
    }

    ends.extend(drops);
    surface_operations(&ends)
}

const WORLD_OPACITY_PROPERTY_KEY: u16 = 18;
const PROPERTY_TRANSITION_TYPE_KEY: u16 = 60005;
const KEYED_PROPERTY_TYPE_KEY: u16 = 26;
const KEYED_PROPERTY_KEY_PROPERTY_KEY: u16 = 53;
const COMPONENT_NAME_PROPERTY_KEY: u16 = 4;
const LAYOUT_CSS_DISPLAY_PROPERTY_KEY: u16 = 61000;
const LAYOUT_CSS_FLIGHT_KEY_PROPERTY_KEY: u16 = 61108;
const LAYOUT_CSS_VISIBILITY_PROPERTY_KEY: u16 = 61109;
const LAYOUT_CSS_DISPLAY_NONE: u32 = 3;
const LAYOUT_CSS_VISIBILITY_HIDDEN: u32 = 1;
const LIVE_FLIGHT_TYPE_KEY: u16 = 62003;
const LIVE_FLIGHT_KEY_PROPERTY_KEY: u16 = 62031;
const LIVE_FLIGHT_SIZE_MODE_PROPERTY_KEY: u16 = 62032;
const LIVE_FLIGHT_PROGRESS_PROPERTY_KEY: u16 = 62033;
const LIVE_FLIGHT_FADE_PROPERTY_KEY: u16 = 62036;
const LIVE_FLIGHT_CORNER_KEYS: [u16; 4] = [62037, 62038, 62039, 62040];
/// Fork-band schema key for presentation progress `0.0..1.0` (unclamped for
/// spring overshoot) on a presented route's primary root box.
pub const PROP_PRESENTATION_PROGRESS: u16 = 62050;
/// Fork-band schema key for interactive transition drag mode bitmask.
pub const PROP_TRANSITION_DRAG_MODE: u16 = 62051;
/// Fork-band schema key for interactive transition drag travel in points.
pub const PROP_TRANSITION_DRAG_TRAVEL: u16 = 62052;
/// Fork-band schema key for covered-route presentation progress `0.0..1.0`
/// (`0.0` uncovered -> `1.0` covered) on an underlying route's primary root box (UNIV-8924).
pub const PROP_PRESENTATION_COVER_PROGRESS: u16 = 62053;
/// Fork-band schema key for route presentation fade multiplier (`0.0..=1.0`),
/// composed multiplicatively with `PROP_OPACITY` on roots with cover opacity follows (UNIV-8924).
pub const PROP_PRESENTATION_FADE_FACTOR: u16 = 62054;
const ANIMATION_FOLLOW_TYPE_KEY: u16 = 60006;
const FOLLOW_AXIS_PROPERTY_KEY: u16 = 60040;
const FOLLOW_AXIS_PRESENTATION_COVER_VALUE: u32 = 3;
const KEYED_OBJECT_TYPE_KEY: u16 = 25;
const KEYED_OBJECT_ID_PROPERTY_KEY: u16 = 51;

fn element_has_live_motion_on(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    element: primer_plan::ElementId,
    property_key: u16,
    root_only: bool,
) -> bool {
    let t = plan.tables();
    let motion_first = t.motions.partition_point(|motion| motion.component < comp);
    for (idx, live) in state.live_motions.iter().enumerate() {
        if live.is_none() {
            continue;
        }
        let Some(motion_idx) = motion_first.checked_add(idx).and_then(|i| u32::try_from(i).ok()) else {
            continue;
        };
        let motion_id = primer_plan::MotionId(motion_idx);
        let Some(motion_row) = t.motions.get(motion_id.index()) else {
            continue;
        };
        if motion_row.component != comp {
            break;
        }
        let targets_el = t.motion_targets_of(motion_id).is_some_and(|targets| {
            targets.iter().any(|target| match target.target {
                primer_plan::MotionTarget::Made { element: target_el, position } => {
                    target_el == element && (!root_only || position == 0)
                }
                _ => false,
            })
        });
        if !targets_el {
            continue;
        }
        let has_track = t.motion_parts_of(motion_id).is_some_and(|parts| {
            parts.iter().enumerate().any(|(part_pos, part)| {
                part.kind == KEYED_PROPERTY_TYPE_KEY
                    && u32::try_from(part_pos)
                        .ok()
                        .and_then(|pos| motion_row.parts.nth(pos))
                        .and_then(|part_id| t.motion_constants_of(part_id))
                        .is_some_and(|consts| {
                            consts.iter().any(|c| {
                                c.property == KEYED_PROPERTY_KEY_PROPERTY_KEY
                                    && matches!(c.value, primer_plan::EngineValue::Unsigned(v) if v == u32::from(property_key))
                            })
                        })
            })
        });
        if has_track {
            return true;
        }
    }
    let follow_first = t.follows.partition_point(|follow| follow.component < comp);
    for (idx, live) in state.follow_motions.iter().enumerate() {
        if live.is_none() {
            continue;
        }
        let Some(follow_idx) = follow_first.checked_add(idx).and_then(|i| u32::try_from(i).ok()) else {
            continue;
        };
        let follow_id = primer_plan::FollowId(follow_idx);
        let Some(follow_row) = t.follows.get(follow_id.index()) else {
            continue;
        };
        if follow_row.component != comp {
            break;
        }
        let targets_el = t.follow_targets_of(follow_id).is_some_and(|targets| {
            targets.iter().any(|target| match target.target {
                primer_plan::FollowRef::Made { element: target_el, position } => {
                    target_el == element && (!root_only || position == 0)
                }
                _ => false,
            })
        });
        if !targets_el {
            continue;
        }
        let has_track = t.follow_parts_of(follow_id).is_some_and(|parts| {
            parts.iter().enumerate().any(|(part_pos, part)| {
                part.kind == KEYED_PROPERTY_TYPE_KEY
                    && u32::try_from(part_pos)
                        .ok()
                        .and_then(|pos| follow_row.parts.nth(pos))
                        .and_then(|part_id| t.follow_constants_of(part_id))
                        .is_some_and(|consts| {
                            consts.iter().any(|c| {
                                c.property == KEYED_PROPERTY_KEY_PROPERTY_KEY
                                    && matches!(c.value, primer_plan::EngineValue::Unsigned(v) if v == u32::from(property_key))
                            })
                        })
            })
        });
        if has_track {
            return true;
        }
    }
    false
}

fn root_has_live_opacity_motion(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    element: primer_plan::ElementId,
) -> bool {
    element_has_live_motion_on(plan, comp, state, element, WORLD_OPACITY_PROPERTY_KEY, true)
}

fn root_has_cover_opacity_follow(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    element: primer_plan::ElementId,
) -> bool {
    let t = plan.tables();
    let follow_first = t.follows.partition_point(|follow| follow.component < comp);
    for (idx, live) in state.follow_motions.iter().enumerate() {
        if live.is_none() {
            continue;
        }
        let Some(follow_idx) = follow_first.checked_add(idx).and_then(|i| u32::try_from(i).ok()) else {
            continue;
        };
        let follow_id = primer_plan::FollowId(follow_idx);
        let Some(follow_row) = t.follows.get(follow_id.index()) else {
            continue;
        };
        if follow_row.component != comp {
            break;
        }
        if !matches!(follow_row.source, primer_plan::FollowRef::Presentation) {
            continue;
        }
        let Some(targets) = t.follow_targets_of(follow_id) else {
            continue;
        };
        let has_root_target = targets.iter().any(|target| {
            matches!(
                target.target,
                primer_plan::FollowRef::Made { element: target_el, position: 0 } if target_el == element
            )
        });
        if !has_root_target {
            continue;
        }
        let Some(parts) = t.follow_parts_of(follow_id) else {
            continue;
        };
        let mut is_cover = false;
        let mut current_slot: Option<u32> = None;
        let mut keys_root_opacity = false;
        for (part_pos, part) in parts.iter().enumerate() {
            let Some(consts) = u32::try_from(part_pos)
                .ok()
                .and_then(|pos| follow_row.parts.nth(pos))
                .and_then(|part_id| t.follow_constants_of(part_id))
            else {
                continue;
            };
            match part.kind {
                ANIMATION_FOLLOW_TYPE_KEY => {
                    if consts.iter().any(|c| {
                        c.property == FOLLOW_AXIS_PROPERTY_KEY
                            && matches!(c.value, primer_plan::EngineValue::Unsigned(v) if v == FOLLOW_AXIS_PRESENTATION_COVER_VALUE)
                    }) {
                        is_cover = true;
                    }
                }
                KEYED_OBJECT_TYPE_KEY => {
                    current_slot = consts.iter().find_map(|c| {
                        (c.property == KEYED_OBJECT_ID_PROPERTY_KEY)
                            .then_some(&c.value)
                            .and_then(|v| match *v {
                                primer_plan::EngineValue::Unsigned(id) => Some(id),
                                _ => None,
                            })
                    });
                }
                KEYED_PROPERTY_TYPE_KEY => {
                    if let Some(slot) = current_slot
                        && let Some(target) = targets.get(slot as usize)
                        && matches!(
                            target.target,
                            primer_plan::FollowRef::Made { element: target_el, position: 0 } if target_el == element
                        )
                        && consts.iter().any(|c| {
                            c.property == KEYED_PROPERTY_KEY_PROPERTY_KEY
                                && matches!(c.value, primer_plan::EngineValue::Unsigned(v) if v == u32::from(WORLD_OPACITY_PROPERTY_KEY))
                        })
                    {
                        keys_root_opacity = true;
                    }
                }
                _ => {}
            }
        }
        if is_cover && keys_root_opacity {
            return true;
        }
    }
    false
}

/// Resolve a root element's live resting opacity (static constant overridden by
/// any evaluated dynamic binding in `state.written` and any placed use-site
/// constant/binding override), plus whether an active animation/follow drives
/// its `opacity` property.
fn live_root_opacity(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    element: primer_plan::ElementId,
    site: Option<(ComponentId, &ComponentView, primer_plan::ArmId, u32)>,
) -> (f32, bool) {
    let t = plan.tables();
    let mut opacity = t
        .elements
        .get(element.index())
        .and_then(|row| t.constants_of(row.objects.start))
        .and_then(|constants| {
            constants.iter().find_map(|c| match (c.property, &c.value) {
                (WORLD_OPACITY_PROPERTY_KEY, primer_plan::EngineValue::Number(v)) if v.is_finite() => Some(*v),
                _ => None,
            })
        })
        .unwrap_or(1.0);

    if let Some(comp_row) = t.components.get(comp.index()) {
        for (idx, value) in state.written.iter().enumerate() {
            let Some(Value::Number(num)) = value else {
                continue;
            };
            let Some(binding_id) = u32::try_from(idx).ok().and_then(|i| comp_row.bindings.nth(i)) else {
                continue;
            };
            if t.binding_targets_of(binding_id)
                .iter()
                .any(|target| target.element == element && target.position == 0 && target.property == WORLD_OPACITY_PROPERTY_KEY)
            {
                let v = num.get() as f32;
                if v.is_finite() {
                    opacity = v;
                }
            }
        }
    }

    if let Some((parent_comp, parent_state, arm_id, root_idx)) = site {
        if let Some(site_consts) = t.site_constants_of(arm_id) {
            for sc in site_consts {
                if sc.root == root_idx && sc.position == 0 && sc.property == WORLD_OPACITY_PROPERTY_KEY
                    && let primer_plan::EngineValue::Number(v) = sc.value
                    && v.is_finite()
                {
                    opacity = v;
                }
            }
        }
        if let Some(parent_row) = t.components.get(parent_comp.index()) {
            for (idx, value) in parent_state.written.iter().enumerate() {
                let Some(Value::Number(num)) = value else {
                    continue;
                };
                let Some(binding_id) = u32::try_from(idx).ok().and_then(|i| parent_row.bindings.nth(i)) else {
                    continue;
                };
                if t.site_targets_of(binding_id).iter().any(|st| {
                    st.arm == arm_id && st.root == root_idx && st.position == 0 && st.property == WORLD_OPACITY_PROPERTY_KEY
                }) {
                    let v = num.get() as f32;
                    if v.is_finite() {
                        opacity = v;
                    }
                }
            }
        }
    }

    let animated = root_has_live_opacity_motion(plan, comp, state, element);
    (opacity.clamp(0.0, 1.0), animated)
}

#[derive(Clone, Copy)]
struct SurfaceRootOpacity {
    id: u64,
    base_opacity: f32,
    animated: bool,
    has_cover_opacity_follow: bool,
    has_transition: bool,
}

fn root_has_property_transition(plan: &Plan, element: primer_plan::ElementId) -> bool {
    plan.tables().element_objects_of(element).is_none_or(|objs| {
        objs.iter()
            .any(|obj| obj.kind == PROPERTY_TRANSITION_TYPE_KEY && obj.parent == Some(0))
    })
}

fn push_own_surface_roots_with_opacity(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    site: Option<(ComponentId, &ComponentView, primer_plan::ArmId)>,
    keep_bases: Option<&CompactSet<u64>>,
    out: &mut Vec<SurfaceRootOpacity>,
) {
    let t = plan.tables();
    let kept = |base: u64| keep_bases.is_some_and(|set| set.contains(&base));
    let mut root_idx: u32 = 0;
    if let Some(base) = state.made_with {
        for &element in plan.instance_content(comp) {
            if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Instance { holder, .. }) if holder == ObjectId(0)) {
                if !kept(base)
                    && let Some(id) = plan.instance_place(element).and_then(|before| base.checked_add(before))
                {
                    let (base_opacity, animated) = live_root_opacity(
                        plan,
                        comp,
                        state,
                        element,
                        site.map(|(pc, ps, arm)| (pc, ps, arm, root_idx)),
                    );
                    out.push(SurfaceRootOpacity {
                        id,
                        base_opacity,
                        animated,
                        has_cover_opacity_follow: root_has_cover_opacity_follow(plan, comp, state, element),
                        has_transition: root_has_property_transition(plan, element),
                    });
                }
                root_idx = root_idx.saturating_add(1);
            }
        }
    }
    if let Some(regions) = t.regions_of(comp) {
        for ((region, made_id), showing) in regions.iter().zip(&state.made).zip(&state.showing) {
            if region.object != ObjectId(0) {
                continue;
            }
            let Some(&arm_base) = made_id.as_ref() else {
                continue;
            };
            if let Some(arm_id) = showing.and_then(|arm| region.arms.nth(arm)) {
                let mut pushed = false;
                for &element in plan.arm_content(arm_id) {
                    if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Arm(_))) {
                        if !kept(arm_base)
                            && let Some((_, before)) = plan.element_place(element)
                            && let Some(id) = arm_base.checked_add(before)
                        {
                            let (base_opacity, animated) = live_root_opacity(
                                plan,
                                comp,
                                state,
                                element,
                                site.map(|(pc, ps, arm)| (pc, ps, arm, root_idx)),
                            );
                            out.push(SurfaceRootOpacity {
                                id,
                                base_opacity,
                                animated,
                                has_cover_opacity_follow: root_has_cover_opacity_follow(plan, comp, state, element),
                                has_transition: root_has_property_transition(plan, element),
                            });
                            pushed = true;
                        }
                        root_idx = root_idx.saturating_add(1);
                    }
                }
                if !pushed && !kept(arm_base) {
                    out.push(SurfaceRootOpacity {
                        id: arm_base,
                        base_opacity: 1.0,
                        animated: false,
                        has_cover_opacity_follow: false,
                        has_transition: true,
                    });
                }
            } else if !kept(arm_base) {
                out.push(SurfaceRootOpacity {
                    id: arm_base,
                    base_opacity: 1.0,
                    animated: false,
                    has_cover_opacity_follow: false,
                    has_transition: true,
                });
            }
        }
    }
}

fn live_owned_bases_from<'a>(
    surviving: impl IntoIterator<Item = &'a InstanceView>,
    exclude_instance: Instance,
) -> CompactSet<u64> {
    let mut iter = surviving.into_iter();
    live_owned_bases_from_dyn(&mut iter, exclude_instance)
}

#[inline(never)]
fn live_owned_bases_from_dyn<'a>(
    surviving: &mut dyn Iterator<Item = &'a InstanceView>,
    exclude_instance: Instance,
) -> CompactSet<u64> {
    let mut keep_bases = CompactSet::new();
    let mut record = |state: &ComponentView| {
        if let Some(base) = state.made_with {
            keep_bases.insert(base);
        }
        for base in state.made.iter().flatten() {
            keep_bases.insert(*base);
        }
    };
    for inst in surviving {
        if inst.instance == exclude_instance {
            continue;
        }
        if let Some(state) = inst.state.as_ref() {
            record(state);
        }
        for nested in &inst.nested {
            record(&nested.state);
        }
    }
    keep_bases
}

fn collect_surface_roots_and_motions(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    keep_bases: Option<&CompactSet<u64>>,
) -> (Vec<SurfaceRootOpacity>, Vec<u64>) {
    let t = plan.tables();
    let mut roots: Vec<SurfaceRootOpacity> = Vec::new();
    let mut motions: Vec<u64> = Vec::new();

    let collect_state = |comp: ComponentId,
                         state: &ComponentView,
                         site: Option<(ComponentId, &ComponentView, primer_plan::ArmId)>,
                         collect_roots: bool,
                         roots: &mut Vec<SurfaceRootOpacity>,
                         motions: &mut Vec<u64>| {
        for &(motion, _) in state.follow_motions.iter().flatten() {
            motions.push(motion);
        }
        for live in state.live_motions.iter().flatten() {
            motions.push(live.motion);
        }
        if let Some(ce) = &state.carry_easing
            && ce.motion != 0
        {
            motions.push(ce.motion);
        }
        if collect_roots {
            push_own_surface_roots_with_opacity(plan, comp, state, site, keep_bases, roots);
        }
    };

    if let Some(state) = instance_view.state.as_ref() {
        collect_state(component, state, None, true, &mut roots, &mut motions);
    }

    type NodeMeta = (ComponentId, Option<(ComponentId, Option<u32>)>, bool, bool);
    let mut nodes: Vec<Option<NodeMeta>> = Vec::with_capacity(instance_view.nested.len());
    for nested in &instance_view.nested {
        let parent_info = match nested.parent {
            None => Some((component, None, true, true)),
            Some(index) => nodes.get(index as usize).copied().flatten(),
        };
        let Some((parent_comp, parent_slot, parent_on_surface, parent_at_root)) = parent_info else {
            nodes.push(None);
            continue;
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (child_comp, my_slot, placed_on_surface, placed_arm) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller.and_then(|c| nodes.get(c as usize).copied().flatten().and_then(|(_, s, _, _)| s));
            (slot_comp, next_slot, true, None)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_id = region.arms.nth(arm_pos);
            let arm_row = arm_id.and_then(|arm| t.arms.get(arm.index()));
            let Some(child_comp) = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            }) else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            let placed = arm_row.is_some_and(|arm| arm.route == ArmRoute::Created);
            (child_comp, next_slot, placed, arm_id)
        };
        let on_surface = parent_on_surface && placed_on_surface;
        let child_at_root = on_surface && parent_at_root && region.object == ObjectId(0);
        if on_surface {
            let parent_state = match nested.parent {
                None => instance_view.state.as_ref(),
                Some(index) => instance_view.nested.get(index as usize).map(|n| &n.state),
            };
            let site = placed_arm.and_then(|arm| parent_state.map(|ps| (parent_comp, ps, arm)));
            collect_state(child_comp, &nested.state, site, child_at_root, &mut roots, &mut motions);
        }
        nodes.push(Some((child_comp, my_slot, on_surface, child_at_root)));
    }
    (roots, motions)
}

/// Emit `Write::Sleep` operations for every top-level command-built root and
/// live surface motion of `instance_view` on an empty surface, putting a
/// pre-flushed waiting row to sleep (`asleep = true`) or waking it when its
/// `write_phase` releases it (`asleep = false`).
pub fn surface_sleep_operations(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    asleep: bool,
) -> Result<Vec<Operation>, Uncarried> {
    let (roots, mut motions) = collect_surface_roots_and_motions(plan, component, instance_view, None);
    let mut writes: Vec<Write> = Vec::new();
    if roots.is_empty() {
        if let Some((&first_motion, rest_motions)) = motions.split_first() {
            writes.push(Write::Sleep {
                at: Vec::new(),
                root: ObjectRef::Id(first_motion),
                asleep,
                motions: rest_motions.to_vec(),
            });
        }
    } else {
        for root in roots {
            writes.push(Write::Sleep {
                at: Vec::new(),
                root: ObjectRef::Id(root.id),
                asleep,
                motions: std::mem::take(&mut motions),
            });
        }
    }
    surface_operations(&writes)
}

/// Emit direct `Command::Set` opacity updates (`WorldTransformComponentBase::opacity`
/// = property 18) for every top-level command-built root of `instance_view` on
/// an empty surface, scaling each root's live resting opacity by `factor` in
/// `[0.0, 1.0]`.
pub fn surface_opacity_operations(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    factor: f32,
) -> Result<Vec<Operation>, Uncarried> {
    surface_opacity_operations_with_keep(plan, component, instance_view, None, factor)
}

/// Like [`surface_opacity_operations`], additionally excluding any layout roots
/// still owned by a surviving row in `live_view` (such as a `transferable`
/// component back-carried out of a leaving row during `presentation="move"`).
pub fn surface_opacity_operations_excluding(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    live_view: &View,
    factor: f32,
) -> Result<Vec<Operation>, Uncarried> {
    surface_opacity_operations_excluding_views(plan, component, instance_view, live_view.instances.iter(), factor)
}

/// Like [`surface_opacity_operations`], excluding any layout roots owned by the
/// caller-supplied `surviving` views (strictly scoped to the same native page /
/// shared artboard so independent pages' command IDs never collide).
pub fn surface_opacity_operations_excluding_views<'a>(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    surviving: impl IntoIterator<Item = &'a InstanceView>,
    factor: f32,
) -> Result<Vec<Operation>, Uncarried> {
    let keep_bases = live_owned_bases_from(surviving, instance_view.instance);
    surface_opacity_operations_with_keep(plan, component, instance_view, Some(&keep_bases), factor)
}

fn surface_opacity_operations_with_keep(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    keep_bases: Option<&CompactSet<u64>>,
    factor: f32,
) -> Result<Vec<Operation>, Uncarried> {
    let (roots, _) = collect_surface_roots_and_motions(plan, component, instance_view, keep_bases);
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    let factor = factor.clamp(0.0, 1.0);
    let mut ops = Vec::with_capacity(roots.len());
    let mut fallback_batch: Vec<commands::Command> = Vec::new();
    for root in roots {
        if root.has_cover_opacity_follow {
            // Compose route fade multiplicatively via `PROP_PRESENTATION_FADE_FACTOR`
            // so a resting or active `-primer-presentation-cover` follow keying
            // root `opacity` never overwrites this route's own entrance/exit fade.
            ops.push(Operation::SetCreated {
                path: Vec::new(),
                id: root.id,
                property: PROP_PRESENTATION_FADE_FACTOR,
                value: Written::Number(factor),
            });
            continue;
        }
        if root.animated && factor >= 1.0 {
            continue;
        }
        let opacity = (root.base_opacity * factor).clamp(0.0, 1.0);
        if root.has_transition {
            fallback_batch.push(commands::Command::Set {
                object: commands::Reference::Id(root.id),
                property: WORLD_OPACITY_PROPERTY_KEY,
                value: commands::Value::Number(opacity),
            });
        } else {
            ops.push(Operation::SetCreated {
                path: Vec::new(),
                id: root.id,
                property: WORLD_OPACITY_PROPERTY_KEY,
                value: Written::Number(opacity),
            });
        }
    }
    if !fallback_batch.is_empty() {
        let buffer = commands::encode(&fallback_batch)?;
        ops.push(Operation::Commands { path: Vec::new(), buffer });
    }
    Ok(ops)
}

fn live_element_flight_key(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    element: primer_plan::ElementId,
    site: Option<(ComponentId, &ComponentView, primer_plan::ArmId, u32)>,
) -> u32 {
    let t = plan.tables();
    let mut key: u32 = t
        .elements
        .get(element.index())
        .and_then(|row| {
            (0..row.objects.len).find_map(|pos| {
                let obj_id = row.objects.nth(pos)?;
                t.constants_of(obj_id.0)?.iter().find_map(|c| match (c.property, &c.value) {
                    (LAYOUT_CSS_FLIGHT_KEY_PROPERTY_KEY, primer_plan::EngineValue::Unsigned(v)) => Some(*v),
                    _ => None,
                })
            })
        })
        .unwrap_or(0);

    if let Some(comp_row) = t.components.get(comp.index()) {
        for (idx, value) in state.written.iter().enumerate() {
            let Some(Value::Number(num)) = value else {
                continue;
            };
            let Some(binding_id) = u32::try_from(idx).ok().and_then(|i| comp_row.bindings.nth(i)) else {
                continue;
            };
            if t.binding_targets_of(binding_id)
                .iter()
                .any(|target| target.element == element && target.property == LAYOUT_CSS_FLIGHT_KEY_PROPERTY_KEY)
            {
                let v = num.get();
                key = if v.is_finite() && v >= 0.0 { v as u32 } else { 0 };
            }
        }
    }

    if let Some((parent_comp, parent_state, arm_id, root_idx)) = site {
        if let Some(site_consts) = t.site_constants_of(arm_id) {
            for sc in site_consts {
                if sc.root == root_idx && sc.property == LAYOUT_CSS_FLIGHT_KEY_PROPERTY_KEY
                    && let primer_plan::EngineValue::Unsigned(v) = sc.value
                {
                    key = v;
                }
            }
        }
        if let Some(parent_row) = t.components.get(parent_comp.index()) {
            for (idx, value) in parent_state.written.iter().enumerate() {
                let Some(Value::Number(num)) = value else {
                    continue;
                };
                let Some(binding_id) = u32::try_from(idx).ok().and_then(|i| parent_row.bindings.nth(i)) else {
                    continue;
                };
                if t.site_targets_of(binding_id).iter().any(|st| {
                    st.arm == arm_id && st.root == root_idx && st.property == LAYOUT_CSS_FLIGHT_KEY_PROPERTY_KEY
                }) {
                    let v = num.get();
                    key = if v.is_finite() && v >= 0.0 { v as u32 } else { 0 };
                }
            }
        }
    }

    key
}

fn live_element_name(
    plan: &Plan,
    element: primer_plan::ElementId,
    site: Option<(primer_plan::ArmId, u32)>,
) -> Option<String> {
    let t = plan.tables();
    let mut name: Option<String> = t
        .elements
        .get(element.index())
        .and_then(|row| t.constants_of(row.objects.start))
        .and_then(|constants| {
            constants.iter().find_map(|c| match (c.property, &c.value) {
                (COMPONENT_NAME_PROPERTY_KEY, primer_plan::EngineValue::Text(s)) => t.string(*s).map(str::to_owned),
                _ => None,
            })
        });
    if let Some((arm_id, root_idx)) = site
        && let Some(site_consts) = t.site_constants_of(arm_id)
    {
        for sc in site_consts {
            if sc.root == root_idx && sc.position == 0 && sc.property == COMPONENT_NAME_PROPERTY_KEY
                && let primer_plan::EngineValue::Text(s) = sc.value
                && let Some(text) = t.string(s)
            {
                name = Some(text.to_owned());
            }
        }
    }
    name.filter(|s| !s.is_empty())
}

fn live_element_unsigned_property(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    element: primer_plan::ElementId,
    site: Option<(ComponentId, &ComponentView, primer_plan::ArmId, u32)>,
    property_key: u16,
) -> Option<u32> {
    let t = plan.tables();
    let mut val = t.elements.get(element.index()).and_then(|row| {
        (0..row.objects.len).find_map(|pos| {
            let obj_id = row.objects.nth(pos)?;
            t.constants_of(obj_id.0)?.iter().find_map(|c| match (c.property, &c.value) {
                (prop, primer_plan::EngineValue::Unsigned(v)) if prop == property_key => Some(*v),
                _ => None,
            })
        })
    });

    if let Some(comp_row) = t.components.get(comp.index()) {
        for (idx, value) in state.written.iter().enumerate() {
            let Some(value) = value else {
                continue;
            };
            let Some(binding_id) = u32::try_from(idx).ok().and_then(|i| comp_row.bindings.nth(i)) else {
                continue;
            };
            for target in t.binding_targets_of(binding_id) {
                if target.element == element && target.property == property_key
                    && let Some(Written::Unsigned(v)) = target.kind.written(value)
                {
                    val = Some(v);
                }
            }
        }
    }

    if let Some((parent_comp, parent_state, arm_id, root_idx)) = site {
        if let Some(site_consts) = t.site_constants_of(arm_id) {
            for sc in site_consts {
                if sc.root == root_idx && sc.property == property_key
                    && let primer_plan::EngineValue::Unsigned(v) = sc.value
                {
                    val = Some(v);
                }
            }
        }
        if let Some(parent_row) = t.components.get(parent_comp.index()) {
            for (idx, value) in parent_state.written.iter().enumerate() {
                let Some(value) = value else {
                    continue;
                };
                let Some(binding_id) = u32::try_from(idx).ok().and_then(|i| parent_row.bindings.nth(i)) else {
                    continue;
                };
                for st in t.site_targets_of(binding_id) {
                    if st.arm == arm_id && st.root == root_idx && st.property == property_key
                        && let Some(Written::Unsigned(v)) = st.kind.written(value)
                    {
                        val = Some(v);
                    }
                }
            }
        }
    }

    val
}

/// Parent element inside `comp` for `element`, traversing both direct
/// `ElementAt::Under` edges and conditional `ElementAt::Arm` holders.
fn element_parent_in_comp(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    element: primer_plan::ElementId,
) -> Option<primer_plan::ElementId> {
    let t = plan.tables();
    match t.elements.get(element.index()).map(|row| row.at) {
        Some(ElementAt::Under { element: parent_el, .. }) => Some(parent_el),
        Some(ElementAt::Arm(arm_id)) => {
            let region = t.arms.get(arm_id.index())?.region;
            let holder = t.regions.get(region.index())?.object;
            if holder == ObjectId(0) {
                None
            } else {
                object_element_in_comp(plan, comp, state, holder)
            }
        }
        _ => None,
    }
}

/// Whether `element` participates in layout (not `display: none` on itself or
/// any ancestor inside `comp`).
fn live_element_has_layout(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    element: primer_plan::ElementId,
    comp_site: Option<(ComponentId, &ComponentView, primer_plan::ArmId)>,
    el_site: Option<(ComponentId, &ComponentView, primer_plan::ArmId, u32)>,
) -> bool {
    let max_steps = plan.tables().elements.len().max(1);
    let mut current = element;
    let mut current_site = el_site;
    let mut depth = 0usize;
    loop {
        if live_element_unsigned_property(plan, comp, state, current, current_site, LAYOUT_CSS_DISPLAY_PROPERTY_KEY)
            == Some(LAYOUT_CSS_DISPLAY_NONE)
        {
            return false;
        }
        depth = depth.saturating_add(1);
        if depth > max_steps {
            return false;
        }
        match element_parent_in_comp(plan, comp, state, current) {
            Some(parent_el) => {
                current = parent_el;
                current_site = comp_site.and_then(|(pc, ps, arm)| {
                    component_root_index_of(plan, comp, state, current).map(|r| (pc, ps, arm, r))
                });
            }
            None => break,
        }
    }
    true
}

/// Whether `element` is visible in layout/paint (not `display: none` and not
/// `visibility: hidden` on itself or an un-overridden ancestor). Translucent
/// elements (`opacity < 1.0`) remain visible and eligible to fly.
fn live_element_is_visible(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    element: primer_plan::ElementId,
    comp_site: Option<(ComponentId, &ComponentView, primer_plan::ArmId)>,
    el_site: Option<(ComponentId, &ComponentView, primer_plan::ArmId, u32)>,
) -> bool {
    let own_visibility = live_element_unsigned_property(plan, comp, state, element, el_site, LAYOUT_CSS_VISIBILITY_PROPERTY_KEY);
    if own_visibility == Some(LAYOUT_CSS_VISIBILITY_HIDDEN) {
        return false;
    }
    let explicit_visible = own_visibility == Some(0);
    let max_steps = plan.tables().elements.len().max(1);
    let mut current = element;
    let mut current_site = el_site;
    let mut depth = 0usize;
    loop {
        if live_element_unsigned_property(plan, comp, state, current, current_site, LAYOUT_CSS_DISPLAY_PROPERTY_KEY)
            == Some(LAYOUT_CSS_DISPLAY_NONE)
        {
            return false;
        }
        if current != element
            && !explicit_visible
            && live_element_unsigned_property(plan, comp, state, current, current_site, LAYOUT_CSS_VISIBILITY_PROPERTY_KEY)
                == Some(LAYOUT_CSS_VISIBILITY_HIDDEN)
        {
            return false;
        }
        depth = depth.saturating_add(1);
        if depth > max_steps {
            return false;
        }
        match element_parent_in_comp(plan, comp, state, current) {
            Some(parent_el) => {
                current = parent_el;
                current_site = comp_site.and_then(|(pc, ps, arm)| {
                    component_root_index_of(plan, comp, state, current).map(|r| (pc, ps, arm, r))
                });
            }
            None => break,
        }
    }
    true
}

fn component_root_index_of(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    target: primer_plan::ElementId,
) -> Option<u32> {
    let t = plan.tables();
    let mut root_idx: u32 = 0;
    if state.made_with.is_some() {
        for &element in plan.instance_content(comp) {
            if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Instance { holder, .. }) if holder == ObjectId(0)) {
                if element == target {
                    return Some(root_idx);
                }
                root_idx = root_idx.saturating_add(1);
            }
        }
    }
    if let Some(regions) = t.regions_of(comp) {
        for ((region, made_id), showing) in regions.iter().zip(&state.made).zip(&state.showing) {
            if made_id.is_none() || region.object != ObjectId(0) {
                continue;
            }
            let Some(arm_id) = showing.and_then(|arm| region.arms.nth(arm)) else {
                continue;
            };
            for &element in plan.arm_content(arm_id) {
                if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Arm(_))) {
                    if element == target {
                        return Some(root_idx);
                    }
                    root_idx = root_idx.saturating_add(1);
                }
            }
        }
    }
    None
}

/// Whether a flight endpoint (`element`) currently paints opaque at its own
/// level (not `visibility: hidden`, not `display: none`, own opacity `>= 1.0`,
/// no active opacity/visibility motion, and no intermediate ancestor strictly
/// below the row root that hides or dims it). Used to guard
/// [`SurfaceFlightCopy::held_under_upper_fade`] so a non-painting upper copy
/// never attenuates the held lower copy to `0.0`.
fn live_element_paints_opaque(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    element: primer_plan::ElementId,
    comp_site: Option<(ComponentId, &ComponentView, primer_plan::ArmId)>,
    el_site: Option<(ComponentId, &ComponentView, primer_plan::ArmId, u32)>,
    is_row_component: bool,
) -> bool {
    let t = plan.tables();
    let own_visibility = live_element_unsigned_property(plan, comp, state, element, el_site, LAYOUT_CSS_VISIBILITY_PROPERTY_KEY);
    if own_visibility == Some(LAYOUT_CSS_VISIBILITY_HIDDEN) {
        return false;
    }
    if element_has_live_motion_on(plan, comp, state, element, LAYOUT_CSS_VISIBILITY_PROPERTY_KEY, false) {
        return false;
    }
    let explicit_visible = own_visibility == Some(0);
    let mut current = element;
    let mut current_site = el_site;
    let mut depth = 0u32;
    loop {
        if live_element_unsigned_property(plan, comp, state, current, current_site, LAYOUT_CSS_DISPLAY_PROPERTY_KEY)
            == Some(LAYOUT_CSS_DISPLAY_NONE)
        {
            return false;
        }
        if current != element
            && !explicit_visible
            && current_site.is_some()
            && live_element_unsigned_property(plan, comp, state, current, current_site, LAYOUT_CSS_VISIBILITY_PROPERTY_KEY)
                == Some(LAYOUT_CSS_VISIBILITY_HIDDEN)
        {
            return false;
        }
        let is_row_top_root = is_row_component
            && current != element
            && matches!(
                t.elements.get(current.index()).map(|row| row.at),
                Some(ElementAt::Instance { holder, .. }) if holder == ObjectId(0)
            );
        if !is_row_top_root {
            let (opacity, animated) = live_root_opacity(plan, comp, state, current, current_site);
            if animated || opacity < 1.0 {
                return false;
            }
        }
        depth = depth.saturating_add(1);
        if depth > MAX_VIEW_DEPTH {
            return false;
        }
        match t.elements.get(current.index()).map(|row| row.at) {
            Some(ElementAt::Under { element: parent_el, .. }) => {
                current = parent_el;
                current_site = comp_site.and_then(|(pc, ps, arm)| {
                    component_root_index_of(plan, comp, state, current).map(|r| (pc, ps, arm, r))
                });
            }
            _ => break,
        }
    }
    true
}

/// Collect `(authored_id, box_command_id, paints_opaque)` for every live
/// command-created element owned by `(component, instance_view)` on an empty
/// surface whose resolved `LayoutCssStyle::flightKey` is nonzero.
///
/// Pairing across two screens MUST use `authored_id` (not the per-component
/// `flightKey` index, which is numbered independently in each component's own
/// view order), while gating on `flightKey != 0` preserves `moves::of`
/// ownership/suppression rules. `paints_opaque` is `false` when the element is
/// hidden (`visibility="hidden"` / `display="none"`), dimmed (`opacity < 1`),
/// or has an active opacity/visibility motion.
pub fn surface_flight_boxes_with_paint(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
) -> Vec<(String, u64, bool)> {
    let t = plan.tables();
    let mut out = Vec::new();
    let push_state = |comp: ComponentId,
                      state: &ComponentView,
                      site: Option<(ComponentId, &ComponentView, primer_plan::ArmId)>,
                      is_row_component: bool,
                      out: &mut Vec<(String, u64, bool)>| {
        let mut root_idx: u32 = 0;
        if let Some(base) = state.made_with {
            for &element in plan.instance_content(comp) {
                let is_root = matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Instance { holder, .. }) if holder == ObjectId(0));
                let el_site = is_root.then(|| site.map(|(pc, ps, arm)| (pc, ps, arm, root_idx))).flatten();
                if is_root {
                    root_idx = root_idx.saturating_add(1);
                }
                if let Some(id) = plan.instance_place(element).and_then(|before| base.checked_add(before)) {
                    let key = live_element_flight_key(plan, comp, state, element, el_site);
                    if key != 0
                        && let Some(name) = live_element_name(plan, element, el_site.map(|(_, _, arm, r)| (arm, r)))
                    {
                        let paints_opaque = live_element_paints_opaque(plan, comp, state, element, site, el_site, is_row_component);
                        out.push((name, id, paints_opaque));
                    }
                }
            }
        }
        if let Some(regions) = t.regions_of(comp) {
            for ((region, made_id), showing) in regions.iter().zip(&state.made).zip(&state.showing) {
                let Some(&arm_base) = made_id.as_ref() else {
                    continue;
                };
                let Some(arm_id) = showing.and_then(|arm| region.arms.nth(arm)) else {
                    continue;
                };
                let at_root = region.object == ObjectId(0);
                for &element in plan.arm_content(arm_id) {
                    let is_root = at_root && matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Arm(_)));
                    let el_site = is_root.then(|| site.map(|(pc, ps, arm)| (pc, ps, arm, root_idx))).flatten();
                    if is_root {
                        root_idx = root_idx.saturating_add(1);
                    }
                    if let Some((_, before)) = plan.element_place(element)
                        && let Some(id) = arm_base.checked_add(before)
                    {
                        let key = live_element_flight_key(plan, comp, state, element, el_site);
                        if key != 0
                            && let Some(name) = live_element_name(plan, element, el_site.map(|(_, _, arm, r)| (arm, r)))
                        {
                            let paints_opaque = live_element_paints_opaque(plan, comp, state, element, site, el_site, is_row_component);
                            out.push((name, id, paints_opaque));
                        }
                    }
                }
            }
        }
    };
    if let Some(state) = instance_view.state.as_ref() {
        push_state(component, state, None, true, &mut out);
    }
    type NodeMeta = (ComponentId, Option<(ComponentId, Option<u32>)>, bool);
    let mut nodes: Vec<Option<NodeMeta>> = Vec::with_capacity(instance_view.nested.len());
    for nested in &instance_view.nested {
        let parent_info = match nested.parent {
            None => Some((component, None, true)),
            Some(index) => nodes.get(index as usize).copied().flatten(),
        };
        let Some((parent_comp, parent_slot, parent_on_surface)) = parent_info else {
            nodes.push(None);
            continue;
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (child_comp, my_slot, placed_on_surface, placed_arm) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller.and_then(|c| nodes.get(c as usize).copied().flatten().and_then(|(_, s, _)| s));
            (slot_comp, next_slot, true, None)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_id = region.arms.nth(arm_pos);
            let arm_row = arm_id.and_then(|arm| t.arms.get(arm.index()));
            let Some(child_comp) = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            }) else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            let placed = arm_row.is_some_and(|arm| arm.route == ArmRoute::Created);
            (child_comp, next_slot, placed, arm_id)
        };
        let on_surface = parent_on_surface && placed_on_surface;
        if on_surface {
            let parent_state = match nested.parent {
                None => instance_view.state.as_ref(),
                Some(index) => instance_view.nested.get(index as usize).map(|n| &n.state),
            };
            let site = placed_arm.and_then(|arm| parent_state.map(|ps| (parent_comp, ps, arm)));
            push_state(child_comp, &nested.state, site, false, &mut out);
        }
        nodes.push(Some((child_comp, my_slot, on_surface)));
    }
    out
}

/// One live mounted `shared-element=` declaration resolved on a presented
/// screen instance (including inside `if`, `match`, `for`, and nested placed
/// components).
#[derive(Clone, Debug, PartialEq)]
pub struct LiveSharedElement {
    /// Resolved non-empty string key (`SharedElementKey::Static` or live
    /// `Value::Text` from `SharedElementKey::Binding`).
    pub key: String,
    /// Machine-space command ID of the element's `LayoutComponent` box (or for
    /// a `Use(region)`, the placed child's single root `LayoutComponent` box).
    pub box_id: u64,
    /// Ancestor `box_id`s inside the same screen instance (outermost to parent)
    /// used for runtime ancestor-rider suppression.
    pub ancestors: Vec<u64>,
    /// Whether this element and all its ancestors up to the row root are
    /// visible and opaque (`paints_opaque`).
    pub paints_opaque: bool,
    /// Whether this element is visible (not `visibility: hidden`); when
    /// multiple mounted elements share a key on one screen, visible elements
    /// take priority over `visibility: hidden` ones.
    pub visible: bool,
    /// Size mode (`FlightSizeMode::Scale` or `FlightSizeMode::Layout`).
    pub size_mode: FlightSizeMode,
    /// Output of `flight_rules::solid` for this copy.
    pub solid: bool,
    /// Plain corner radii `[tl, tr, br, bl]` in points when `size_mode == Layout`
    /// and corners are plain.
    pub plain_corners: Option<[f32; 4]>,
    /// Static rest pose `[translate, rotate, scale]`, or `None` when dynamic/animated.
    pub rest_pose: Option<[[f32; 2]; 3]>,
    /// When this `shared-element=` is on a `use` of a `transferable` component,
    /// its component id and full `Vec<Step>` path from the route root.
    pub transferable: Option<(ComponentId, Vec<Step>)>,
}

/// One matched non-carried shared-element flight pair resolved dynamically
/// between a lower and upper screen instance.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedFlightPair {
    pub key: String,
    pub lower_box_id: u64,
    pub upper_box_id: u64,
    pub lower_size_mode: FlightSizeMode,
    pub upper_size_mode: FlightSizeMode,
    pub lower_paints_opaque: bool,
    pub upper_paints_opaque: bool,
    /// Whether the lower copy holds opaque under the fading upper copy
    /// (`lower.solid && upper.solid`).
    pub holds: bool,
    /// Shared interpolated corner radii `[lower, upper]` when both ends are
    /// `Layout`, both have plain corners, and the corners differ.
    pub outline: Option<[[f32; 4]; 2]>,
}

/// One matched carried `transferable` component use pair resolved dynamically
/// between a lower and upper screen instance (including inside `for` loops and
/// nested components).
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedCarryPair {
    pub key: String,
    pub lower_box_id: u64,
    pub upper_box_id: u64,
    pub lower_path: Vec<Step>,
    pub upper_path: Vec<Step>,
    pub lower_size_mode: FlightSizeMode,
    pub upper_size_mode: FlightSizeMode,
}

/// Result of pairing live `shared-element=` declarations across a lower and
/// upper screen instance.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolvedSharedPairs {
    pub flights: Vec<ResolvedFlightPair>,
    pub carried: Vec<ResolvedCarryPair>,
}

fn live_made_element_id(plan: &Plan, comp: ComponentId, state: &ComponentView, element: primer_plan::ElementId) -> Option<u64> {
    if let Some(before) = plan.instance_place(element) {
        return state.made_with?.checked_add(before);
    }
    let t = plan.tables();
    let (arm, before) = plan.element_place(element)?;
    let region = t.arms.get(arm.index())?.region;
    let row = t.regions.get(region.index())?;
    let comp_row = t.components.get(comp.index())?;
    let k = region.0.checked_sub(comp_row.regions.start)? as usize;
    let position = arm.0.checked_sub(row.arms.start)?;
    if state.showing.get(k).copied().flatten() != Some(position) {
        return None;
    }
    state.made.get(k).copied().flatten()?.checked_add(before)
}

fn element_ancestors_in_comp(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    element: primer_plan::ElementId,
) -> Vec<u64> {
    let max_steps = plan.tables().elements.len().max(1);
    let mut rev = Vec::new();
    let mut cur = element;
    let mut depth: usize = 0;
    while depth < max_steps {
        depth = depth.saturating_add(1);
        match element_parent_in_comp(plan, comp, state, cur) {
            Some(parent_el) => {
                if let Some(id) = live_made_element_id(plan, comp, state, parent_el) {
                    rev.push(id);
                }
                cur = parent_el;
            }
            None => break,
        }
    }
    rev.reverse();
    rev
}

fn object_element_in_comp(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    target_object: ObjectId,
) -> Option<primer_plan::ElementId> {
    if target_object == ObjectId(0) {
        return None;
    }
    let t = plan.tables();
    if state.made_with.is_some() {
        for &element in plan.instance_content(comp) {
            if t.element_objects_of(element).is_some_and(|objs| objs.iter().any(|o| o.object == Some(target_object))) {
                return Some(element);
            }
        }
    }
    if let Some(regions) = t.regions_of(comp) {
        for ((region, made_id), showing) in regions.iter().zip(&state.made).zip(&state.showing) {
            if made_id.is_none() {
                continue;
            }
            if let Some(arm_id) = showing.and_then(|arm| region.arms.nth(arm)) {
                for &element in plan.arm_content(arm_id) {
                    if t.element_objects_of(element).is_some_and(|objs| objs.iter().any(|o| o.object == Some(target_object))) {
                        return Some(element);
                    }
                }
            }
        }
    }
    None
}

/// Resolve the single live root `LayoutComponent` box command ID for a nested
/// node subtree rooted at `start_idx` (or `None` if absent/multi-root).
fn nested_subtree_single_root(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    start_idx: usize,
) -> Option<(u64, bool, bool, bool)> {
    let t = plan.tables();
    type Meta = (ComponentId, Option<(ComponentId, Option<u32>)>, bool, bool);
    let mut nodes: Vec<Option<Meta>> = Vec::with_capacity(instance_view.nested.len());
    let mut found: Vec<(u64, bool, bool, bool)> = Vec::new();
    for (idx, nested) in instance_view.nested.iter().enumerate() {
        let parent_info = match nested.parent {
            None => Some((component, None, true, false)),
            Some(p) => nodes.get(p as usize).copied().flatten(),
        };
        let Some((parent_comp, parent_slot, parent_on_surface, parent_in_target)) = parent_info else {
            nodes.push(None);
            continue;
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (child_comp, my_slot, placed_on_surface, placed_arm) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller.and_then(|c| nodes.get(c as usize).copied().flatten().and_then(|(_, s, _, _)| s));
            (slot_comp, next_slot, true, None)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_id = region.arms.nth(arm_pos);
            let arm_row = arm_id.and_then(|arm| t.arms.get(arm.index()));
            let Some(child_comp) = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            }) else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            let placed = arm_row.is_some_and(|arm| arm.route == ArmRoute::Created);
            (child_comp, next_slot, placed, arm_id)
        };
        let on_surface = parent_on_surface && placed_on_surface;
        let in_target = idx == start_idx || (parent_in_target && region.object == ObjectId(0));
        if on_surface && in_target {
            let parent_state = match nested.parent {
                None => instance_view.state.as_ref(),
                Some(p) => instance_view.nested.get(p as usize).map(|n| &n.state),
            };
            let site = placed_arm.and_then(|arm| parent_state.map(|ps| (parent_comp, ps, arm)));
            let mut root_idx: u32 = 0;
            if let Some(base) = nested.state.made_with {
                for &element in plan.instance_content(child_comp) {
                    if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Instance { holder, .. }) if holder == ObjectId(0)) {
                        let el_site = site.map(|(pc, ps, arm)| (pc, ps, arm, root_idx));
                        root_idx = root_idx.saturating_add(1);
                        if t.element_objects_of(element).and_then(|objs| objs.first()).is_some_and(|o| o.kind == LAYOUT_COMPONENT_KIND)
                            && let Some(id) = plan.instance_place(element).and_then(|before| base.checked_add(before))
                        {
                            let opaque = live_element_paints_opaque(plan, child_comp, &nested.state, element, site, el_site, false);
                            let eligible = live_element_has_layout(plan, child_comp, &nested.state, element, site, el_site);
                            let visible = live_element_is_visible(plan, child_comp, &nested.state, element, site, el_site);
                            found.push((id, opaque, eligible, visible));
                        }
                    }
                }
            }
            if let Some(regions) = t.regions_of(child_comp) {
                for ((r, made_id), showing) in regions.iter().zip(&nested.state.made).zip(&nested.state.showing) {
                    if r.object != ObjectId(0) {
                        continue;
                    }
                    let Some(&arm_base) = made_id.as_ref() else {
                        continue;
                    };
                    let Some(arm_id) = showing.and_then(|arm| r.arms.nth(arm)) else {
                        continue;
                    };
                    for &element in plan.arm_content(arm_id) {
                        if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Arm(_))) {
                            let el_site = site.map(|(pc, ps, arm)| (pc, ps, arm, root_idx));
                            root_idx = root_idx.saturating_add(1);
                            if t.element_objects_of(element).and_then(|objs| objs.first()).is_some_and(|o| o.kind == LAYOUT_COMPONENT_KIND)
                                && let Some((_, before)) = plan.element_place(element)
                                && let Some(id) = arm_base.checked_add(before)
                            {
                                let opaque = live_element_paints_opaque(plan, child_comp, &nested.state, element, site, el_site, false);
                                let eligible = live_element_has_layout(plan, child_comp, &nested.state, element, site, el_site);
                                let visible = live_element_is_visible(plan, child_comp, &nested.state, element, site, el_site);
                                found.push((id, opaque, eligible, visible));
                            }
                        }
                    }
                }
            }
        }
        nodes.push(Some((child_comp, my_slot, on_surface, in_target)));
    }
    match found.as_slice() {
        &[single] => Some(single),
        _ => None,
    }
}

/// Collect all live mounted `shared-element=` declarations across
/// `(component, instance_view)` (including dynamic keys inside `if`, `match`,
/// `for`, and nested placed components).
pub fn surface_shared_elements(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
) -> Vec<LiveSharedElement> {
    let t = plan.tables();
    let mut out = Vec::new();
    let resolve_key = |comp: ComponentId, state: &ComponentView, key: SharedElementKey| -> Option<String> {
        let s = match key {
            SharedElementKey::Static(str_id) => t.string(str_id)?,
            SharedElementKey::Binding(binding_id) => {
                let comp_row = t.components.get(comp.index())?;
                let local = binding_id.0.checked_sub(comp_row.bindings.start)? as usize;
                match state.written.get(local)?.as_ref()? {
                    Value::Text(text) => text.as_str(),
                    _ => return None,
                }
            }
        };
        (!s.is_empty()).then(|| s.to_owned())
    };

    #[allow(clippy::too_many_arguments)]
    let collect_node = |node_idx: Option<u32>,
                        comp: ComponentId,
                        state: &ComponentView,
                        site: Option<(ComponentId, &ComponentView, primer_plan::ArmId)>,
                        is_row_component: bool,
                        path: &[Step],
                        parent_ancestors: &[u64],
                        parent_opaque: bool,
                        parent_has_layout: bool,
                        parent_visible: bool,
                        out: &mut Vec<LiveSharedElement>| {
        if !parent_has_layout {
            return;
        }
        for row in t.shared_elements_of(comp) {
            let Some(key) = resolve_key(comp, state, row.key) else {
                continue;
            };
            match row.target {
                SharedElementTarget::Element(element) => {
                    let Some(box_id) = live_made_element_id(plan, comp, state, element) else {
                        continue;
                    };
                    let el_site = site.and_then(|(pc, ps, arm)| {
                        component_root_index_of(plan, comp, state, element).map(|r| (pc, ps, arm, r))
                    });
                    if !live_element_has_layout(plan, comp, state, element, site, el_site) {
                        continue;
                    }
                    let paints_opaque = parent_opaque
                        && live_element_paints_opaque(plan, comp, state, element, site, el_site, is_row_component);
                    let visible = parent_visible
                        && live_element_is_visible(plan, comp, state, element, site, el_site);
                    let mut ancestors = parent_ancestors.to_vec();
                    ancestors.extend(element_ancestors_in_comp(plan, comp, state, element));
                    out.push(LiveSharedElement {
                        key,
                        box_id,
                        ancestors,
                        paints_opaque,
                        visible,
                        size_mode: row.size_mode,
                        solid: row.solid,
                        plain_corners: row.plain_corners,
                        rest_pose: row.rest_pose,
                        transferable: None,
                    });
                }
                SharedElementTarget::Use(arm_id) => {
                    let Some(arm_row) = t.arms.get(arm_id.index()) else {
                        continue;
                    };
                    let region = arm_row.region;
                    let Some(region_row) = t.regions.get(region.index()) else {
                        continue;
                    };
                    let Some(arm_pos) = arm_id.0.checked_sub(region_row.arms.start) else {
                        continue;
                    };
                    let Some(child_idx) = instance_view.nested.iter().position(|n| {
                        n.parent == node_idx && n.step.region == region && n.step.key == Key::Arm(arm_pos)
                    }) else {
                        continue;
                    };
                    let Some((box_id, child_opaque, child_eligible, child_visible)) =
                        nested_subtree_single_root(plan, component, instance_view, child_idx)
                    else {
                        continue;
                    };
                    if !child_eligible {
                        continue;
                    }
                    let mut ancestors = parent_ancestors.to_vec();
                    let mut holder_opaque = parent_opaque;
                    let mut holder_visible = parent_visible;
                    if region_row.object != ObjectId(0)
                        && let Some(holder_el) = object_element_in_comp(plan, comp, state, region_row.object)
                    {
                        let el_site = site.and_then(|(pc, ps, arm)| {
                            component_root_index_of(plan, comp, state, holder_el).map(|r| (pc, ps, arm, r))
                        });
                        if !live_element_has_layout(plan, comp, state, holder_el, site, el_site) {
                            continue;
                        }
                        ancestors.extend(element_ancestors_in_comp(plan, comp, state, holder_el));
                        if let Some(holder_id) = live_made_element_id(plan, comp, state, holder_el) {
                            ancestors.push(holder_id);
                        }
                        holder_opaque = holder_opaque
                            && live_element_paints_opaque(plan, comp, state, holder_el, site, el_site, is_row_component);
                        holder_visible = holder_visible
                            && live_element_is_visible(plan, comp, state, holder_el, site, el_site);
                    }
                    let transferable = row.transferable.map(|tc| {
                        let mut child_path = path.to_vec();
                        child_path.push(Step { region, key: Key::Arm(arm_pos) });
                        (tc, child_path)
                    });
                    out.push(LiveSharedElement {
                        key,
                        box_id,
                        ancestors,
                        paints_opaque: holder_opaque && child_opaque,
                        visible: holder_visible && child_visible,
                        size_mode: row.size_mode,
                        solid: row.solid,
                        plain_corners: row.plain_corners,
                        rest_pose: row.rest_pose,
                        transferable,
                    });
                }
            }
        }
    };

    if let Some(state) = instance_view.state.as_ref() {
        collect_node(None, component, state, None, true, &[], &[], true, true, true, &mut out);
    }

    struct NodeWalk {
        comp: ComponentId,
        slot: Option<(ComponentId, Option<u32>)>,
        on_surface: bool,
        path: Vec<Step>,
        ancestors: Vec<u64>,
        opaque: bool,
        has_layout: bool,
        visible: bool,
    }
    let mut nodes: Vec<Option<NodeWalk>> = Vec::with_capacity(instance_view.nested.len());
    for (idx, nested) in instance_view.nested.iter().enumerate() {
        let (parent_comp, parent_slot, parent_on_surface, parent_path, parent_ancestors, parent_opaque, parent_has_layout, parent_visible) = match nested.parent {
            None => (component, None, true, &[][..], &[][..], true, true, true),
            Some(p) => match nodes.get(p as usize).and_then(Option::as_ref) {
                Some(info) => (info.comp, info.slot, info.on_surface, info.path.as_slice(), info.ancestors.as_slice(), info.opaque, info.has_layout, info.visible),
                None => {
                    nodes.push(None);
                    continue;
                }
            },
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (child_comp, my_slot, placed_on_surface, placed_arm) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller.and_then(|c| nodes.get(c as usize).and_then(Option::as_ref).and_then(|n| n.slot));
            (slot_comp, next_slot, true, None)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_id = region.arms.nth(arm_pos);
            let arm_row = arm_id.and_then(|arm| t.arms.get(arm.index()));
            let Some(child_comp) = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            }) else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            let placed = arm_row.is_some_and(|arm| arm.route == ArmRoute::Created);
            (child_comp, next_slot, placed, arm_id)
        };
        let on_surface = parent_on_surface && placed_on_surface;
        let mut child_path = parent_path.to_vec();
        child_path.push(nested.step.clone());
        let mut child_ancestors = parent_ancestors.to_vec();
        let mut child_opaque = parent_opaque;
        let mut child_has_layout = parent_has_layout;
        let mut child_visible = parent_visible;
        let parent_state = match nested.parent {
            None => instance_view.state.as_ref(),
            Some(p) => instance_view.nested.get(p as usize).map(|n| &n.state),
        };
        if on_surface
            && region.object != ObjectId(0)
            && let Some(ps) = parent_state
            && let Some(holder_el) = object_element_in_comp(plan, parent_comp, ps, region.object)
        {
            child_ancestors.extend(element_ancestors_in_comp(plan, parent_comp, ps, holder_el));
            if let Some(holder_id) = live_made_element_id(plan, parent_comp, ps, holder_el) {
                child_ancestors.push(holder_id);
            }
            child_opaque = child_opaque && live_element_paints_opaque(plan, parent_comp, ps, holder_el, None, None, nested.parent.is_none());
            child_has_layout = child_has_layout && live_element_has_layout(plan, parent_comp, ps, holder_el, None, None);
            child_visible = child_visible && live_element_is_visible(plan, parent_comp, ps, holder_el, None, None);
        }
        if on_surface && let Ok(idx_u32) = u32::try_from(idx) {
            let site = placed_arm.and_then(|arm| parent_state.map(|ps| (parent_comp, ps, arm)));
            collect_node(
                Some(idx_u32),
                child_comp,
                &nested.state,
                site,
                false,
                &child_path,
                &child_ancestors,
                child_opaque,
                child_has_layout,
                child_visible,
                &mut out,
            );
        }
        nodes.push(Some(NodeWalk {
            comp: child_comp,
            slot: my_slot,
            on_surface,
            path: child_path,
            ancestors: child_ancestors,
            opaque: child_opaque,
            has_layout: child_has_layout,
            visible: child_visible,
        }));
    }
    out
}

/// Pair live `shared-element=` declarations between a `lower` and `upper`
/// screen instance using first-visible-wins key matching (falling back to a
/// lone `visibility: hidden` box when no visible box shares the key),
/// rest-pose equality, physical box deduplication, runtime ancestor-rider
/// suppression, and `transferable` carry detection.
pub fn resolve_surface_shared_pairs(
    lower: &[LiveSharedElement],
    upper: &[LiveSharedElement],
) -> ResolvedSharedPairs {
    // Prefer the first visible element for each key; only fall back to a
    // `visibility: hidden` element if no visible element on that side claims it.
    // Reuse `HashMap<String, u32>` (shared with `nux-engine`/`nux-render-api`)
    // to keep O(1) lookup without instantiating extra `RawTable` or `slice::sort` code.
    let mut lower_by_key: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    for (idx, el) in lower.iter().enumerate() {
        if el.key.is_empty() {
            continue;
        }
        let Ok(idx_u32) = u32::try_from(idx) else {
            continue;
        };
        if let Some(prev_slot) = lower_by_key.get_mut(el.key.as_str()) {
            let prev_visible = usize::try_from(*prev_slot)
                .ok()
                .and_then(|i| lower.get(i))
                .is_some_and(|prev| prev.visible);
            if !prev_visible && el.visible {
                *prev_slot = idx_u32;
            }
        } else {
            lower_by_key.insert(el.key.clone(), idx_u32);
        }
    }
    let mut upper_by_key: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    let mut upper_key_order: Vec<&str> = Vec::new();
    for (idx, u) in upper.iter().enumerate() {
        if u.key.is_empty() {
            continue;
        }
        let Ok(idx_u32) = u32::try_from(idx) else {
            continue;
        };
        if let Some(prev_slot) = upper_by_key.get_mut(u.key.as_str()) {
            let prev_visible = usize::try_from(*prev_slot)
                .ok()
                .and_then(|i| upper.get(i))
                .is_some_and(|prev| prev.visible);
            if !prev_visible && u.visible {
                *prev_slot = idx_u32;
            }
        } else {
            upper_key_order.push(u.key.as_str());
            upper_by_key.insert(u.key.clone(), idx_u32);
        }
    }
    let mut used_lower_boxes: CompactSet<u64> = CompactSet::new();
    let mut used_upper_boxes: CompactSet<u64> = CompactSet::new();
    let mut candidates: Vec<(&LiveSharedElement, &LiveSharedElement)> = Vec::new();
    for key in upper_key_order {
        let Some(&ui) = upper_by_key.get(key) else {
            continue;
        };
        let Some(u) = usize::try_from(ui).ok().and_then(|i| upper.get(i)) else {
            continue;
        };
        let Some(&li) = lower_by_key.get(key) else {
            continue;
        };
        let Some(l) = usize::try_from(li).ok().and_then(|i| lower.get(i)) else {
            continue;
        };
        if used_lower_boxes.contains(&l.box_id) || used_upper_boxes.contains(&u.box_id) {
            continue;
        }
        let same_transferable = matches!(
            (&l.transferable, &u.transferable),
            (Some((lc, _)), Some((uc, _))) if lc == uc
        );
        // Same-component `transferable` pairs always fly even when their root
        // carries a dynamic or animated `scale`/`rotate`/`translate`, because
        // `FlightTable` preserves live local transforms and `CarryEasing` eases
        // numeric transform props smoothly across the flight. Non-transferable
        // pairs with static poses also interpolate differing transforms cleanly.
        let pose_compatible = same_transferable
            || matches!((l.rest_pose, u.rest_pose), (Some(_), Some(_)));
        if pose_compatible {
            used_lower_boxes.insert(l.box_id);
            used_upper_boxes.insert(u.box_id);
            candidates.push((l, u));
        }
    }
    let matched_lower: CompactSet<u64> = candidates.iter().map(|(l, _)| l.box_id).collect();
    let matched_upper: CompactSet<u64> = candidates.iter().map(|(_, u)| u.box_id).collect();
    let mut result = ResolvedSharedPairs::default();
    for (l, u) in candidates {
        let lower_rides = l.ancestors.iter().any(|id| matched_lower.contains(id));
        let upper_rides = u.ancestors.iter().any(|id| matched_upper.contains(id));
        if lower_rides || upper_rides {
            continue;
        }
        if let (Some((lc, lpath)), Some((uc, upath))) = (&l.transferable, &u.transferable)
            && lc == uc
        {
            result.carried.push(ResolvedCarryPair {
                key: u.key.clone(),
                lower_box_id: l.box_id,
                upper_box_id: u.box_id,
                lower_path: lpath.clone(),
                upper_path: upath.clone(),
                lower_size_mode: l.size_mode,
                upper_size_mode: u.size_mode,
            });
            continue;
        }
        let outline = if l.size_mode == FlightSizeMode::Layout && u.size_mode == FlightSizeMode::Layout {
            match (l.plain_corners, u.plain_corners) {
                (Some(a), Some(b)) if a != b => Some([a, b]),
                _ => None,
            }
        } else {
            None
        };
        result.flights.push(ResolvedFlightPair {
            key: u.key.clone(),
            lower_box_id: l.box_id,
            upper_box_id: u.box_id,
            lower_size_mode: l.size_mode,
            upper_size_mode: u.size_mode,
            lower_paints_opaque: l.paints_opaque,
            upper_paints_opaque: u.paints_opaque,
            holds: l.solid && u.solid,
            outline,
        });
    }
    result
}

/// Resolve the single live root box command ID for a carried `transferable`
/// component use at an arbitrary nested `path` on `(component, instance_view)`.
pub fn surface_carried_path_root(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    path: &[Step],
) -> Option<u64> {
    if path.is_empty() {
        return None;
    }
    let mut cur_parent: Option<u32> = None;
    let mut found_idx: Option<usize> = None;
    for step in path {
        let idx = instance_view
            .nested
            .iter()
            .position(|n| n.parent == cur_parent && n.step == *step)?;
        cur_parent = Some(u32::try_from(idx).ok()?);
        found_idx = Some(idx);
    }
    let idx = found_idx?;
    nested_subtree_single_root(plan, component, instance_view, idx).map(|(id, _, _, _)| id)
}

/// Emit `PROP_PRESENTATION_PROGRESS` (62050) on `(component, instance_view)`'s
/// primary root `LayoutComponent` box so `animation-timeline="-primer-presentation"`
/// animations track the live presentation progress (unclamped for spring overshoot).
pub fn surface_presentation_progress_operations(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    progress: f32,
) -> Vec<Operation> {
    let Some(state) = instance_view.state.as_ref() else {
        return Vec::new();
    };
    let Some(root_id) = nux_machine::presentation_source_id(plan, component, state, &instance_view.nested) else {
        return Vec::new();
    };
    let value = if progress.is_finite() { progress } else { 0.0 };
    vec![Operation::SetCreated {
        path: Vec::new(),
        id: root_id,
        property: PROP_PRESENTATION_PROGRESS,
        value: Written::Number(value),
    }]
}

/// Resolve the machine object ID that hosts presentation progress properties
/// (`PROP_PRESENTATION_PROGRESS` / `PROP_PRESENTATION_COVER_PROGRESS`) for
/// `(component, instance_view)`, including routes with multiple live root boxes.
pub fn surface_presentation_source_id(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
) -> Option<u64> {
    let state = instance_view.state.as_ref()?;
    nux_machine::presentation_source_id(plan, component, state, &instance_view.nested)
}

/// Emit `PROP_PRESENTATION_COVER_PROGRESS` (62053) on `(component, instance_view)`'s
/// primary root `LayoutComponent` box so `animation-timeline="-primer-presentation-cover"`
/// animations on an underlying covered route track live cover progress (`0.0` uncovered -> `1.0` covered).
pub fn surface_presentation_cover_progress_operations(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    progress: f32,
) -> Vec<Operation> {
    let Some(root_id) = surface_presentation_source_id(plan, component, instance_view) else {
        return Vec::new();
    };
    let value = if progress.is_finite() { progress } else { 0.0 };
    vec![Operation::SetCreated {
        path: Vec::new(),
        id: root_id,
        property: PROP_PRESENTATION_COVER_PROGRESS,
        value: Written::Number(value),
    }]
}

/// Emit `PROP_TRANSITION_DRAG_MODE` (62051) and `PROP_TRANSITION_DRAG_TRAVEL` (62052)
/// on `(component, instance_view)`'s primary root `LayoutComponent` box so the
/// engine's pointer arbiter handles interactive pop/dismiss gestures.
pub fn surface_transition_drag_operations(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    mode_bits: u32,
    travel: f32,
) -> Vec<Operation> {
    let Some(state) = instance_view.state.as_ref() else {
        return Vec::new();
    };
    let Some(root_id) = nux_machine::presentation_source_id(plan, component, state, &instance_view.nested) else {
        return Vec::new();
    };
    let travel_val = if travel.is_finite() { travel.max(0.0) } else { 0.0 };
    vec![
        Operation::SetCreated {
            path: Vec::new(),
            id: root_id,
            property: PROP_TRANSITION_DRAG_MODE,
            value: Written::Unsigned(mode_bits),
        },
        Operation::SetCreated {
            path: Vec::new(),
            id: root_id,
            property: PROP_TRANSITION_DRAG_TRAVEL,
            value: Written::Number(travel_val),
        },
    ]
}

/// Collect `(authored_id, box_command_id)` for every live command-created
/// element owned by `(component, instance_view)` on an empty surface whose
/// resolved `LayoutCssStyle::flightKey` is nonzero.
pub fn surface_flight_boxes(plan: &Plan, component: ComponentId, instance_view: &InstanceView) -> Vec<(String, u64)> {
    surface_flight_boxes_with_paint(plan, component, instance_view)
        .into_iter()
        .map(|(name, id, _)| (name, id))
        .collect()
}

/// Return the single top-level root box command ID and its live resting
/// opacity for `(component, instance_view)` on an empty surface, used as
/// `from_row_root` / `to_row_root` and `root_opacity` in native
/// [`commands::SurfaceFlight`] specs so the row's own crossfade opacity does
/// not double-multiply into lifted copies' ancestor opacity while authored row
/// root opacity is preserved.
pub fn surface_row_root(plan: &Plan, component: ComponentId, instance_view: &InstanceView) -> Option<(u64, f32)> {
    let (roots, _) = collect_surface_roots_and_motions(plan, component, instance_view, None);
    match roots.as_slice() {
        [root] => Some((root.id, root.base_opacity.clamp(0.0, 1.0))),
        _ => None,
    }
}

/// Resolve the single live root box command ID for a top-level carried
/// `transferable` component use at `target_region` on `(component, instance_view)`.
///
/// Matches the `Step { region: target_region, key: Key::Arm(0) }` top-level
/// nested node used by `EventKind::Carried`, following root-level wrapper or
/// conditional arms (`region.object == ObjectId(0)`) inside the carried
/// component. Returns `None` when the slot is absent, vacated (e.g. a leaving
/// row in `view.left` after a back-carry), not placed on the command surface,
/// or produces zero or multiple root boxes.
pub fn surface_carried_region_root(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    target_region: RegionId,
) -> Option<u64> {
    let t = plan.tables();
    let mut roots: Vec<SurfaceRootOpacity> = Vec::new();
    type NodeMeta = (ComponentId, Option<(ComponentId, Option<u32>)>, bool, bool);
    let mut nodes: Vec<Option<NodeMeta>> = Vec::with_capacity(instance_view.nested.len());
    for nested in &instance_view.nested {
        let parent_info = match nested.parent {
            None => Some((component, None, true, false)),
            Some(index) => nodes.get(index as usize).copied().flatten(),
        };
        let Some((parent_comp, parent_slot, parent_on_surface, parent_in_target)) = parent_info else {
            nodes.push(None);
            continue;
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (child_comp, my_slot, placed_on_surface, placed_arm) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller.and_then(|c| nodes.get(c as usize).copied().flatten().and_then(|(_, s, _, _)| s));
            (slot_comp, next_slot, true, None)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_id = region.arms.nth(arm_pos);
            let arm_row = arm_id.and_then(|arm| t.arms.get(arm.index()));
            let Some(child_comp) = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            }) else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            let placed = arm_row.is_some_and(|arm| arm.route == ArmRoute::Created);
            (child_comp, next_slot, placed, arm_id)
        };
        let on_surface = parent_on_surface && placed_on_surface;
        let in_target_at_root = on_surface
            && match nested.parent {
                None => nested.step.region == target_region && nested.step.key == Key::Arm(0),
                Some(_) => parent_in_target && region.object == ObjectId(0),
            };
        if in_target_at_root {
            let parent_state = match nested.parent {
                None => instance_view.state.as_ref(),
                Some(index) => instance_view.nested.get(index as usize).map(|n| &n.state),
            };
            let site = placed_arm.and_then(|arm| parent_state.map(|ps| (parent_comp, ps, arm)));
            push_own_surface_roots_with_opacity(plan, child_comp, &nested.state, site, None, &mut roots);
        }
        nodes.push(Some((child_comp, my_slot, on_surface, in_target_at_root)));
    }
    match roots.as_slice() {
        [root] => Some(root.id),
        _ => None,
    }
}

/// Collect the live resting opacity of every top-level root box on
/// `(component, instance_view)`, keyed by its command ID. Call once per row
/// per frame and look up each lifted copy's recorded `from_row_root` /
/// `to_row_root` ID instead of re-traversing the row view per copy.
pub fn surface_row_root_opacities(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
) -> std::collections::BTreeMap<u64, f32> {
    let (roots, _) = collect_surface_roots_and_motions(plan, component, instance_view, None);
    roots
        .into_iter()
        .map(|root| (root.id, root.base_opacity.clamp(0.0, 1.0)))
        .collect()
}

/// Companion to [`surface_row_root_opacities`] returning a [`CompactMap<u64, f32>`]
/// to avoid monomorphizing `BTreeMap<u64, f32>` in internal callers.
pub fn surface_row_root_opacities_compact(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
) -> CompactMap<u64, f32> {
    let (roots, _) = collect_surface_roots_and_motions(plan, component, instance_view, None);
    roots
        .into_iter()
        .map(|root| (root.id, root.base_opacity.clamp(0.0, 1.0)))
        .collect()
}

/// Return the live resting opacity of a specific top-level root box `root_id`
/// on `(component, instance_view)`. Unlike [`surface_row_root`], this stays
/// valid if a second top-level conditional sibling mounts on the row
/// mid-flight.
pub fn surface_row_root_opacity(
    plan: &Plan,
    component: ComponentId,
    instance_view: &InstanceView,
    root_id: u64,
) -> Option<f32> {
    let (roots, _) = collect_surface_roots_and_motions(plan, component, instance_view, None);
    roots
        .into_iter()
        .rev()
        .find(|root| root.id == root_id)
        .map(|root| root.base_opacity.clamp(0.0, 1.0))
}

/// One lifted copy driven by a command-created `LiveFlight` (62003) during
/// a native `InPlaceFlight` `presentation="move"` transition on an empty
/// command-built surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceFlightCopy {
    /// Unique command ID allocated for this `LiveFlight` record.
    pub record_id: u64,
    /// Nonzero key written to `LiveFlight::key`.
    pub key: u32,
    /// Size mode (`FlightSizeMode::Scale` = 0, `FlightSizeMode::Layout` = 1).
    pub size_mode: FlightSizeMode,
    /// Command ID of the lifted copy (`from_id` or `to_id`).
    pub element_id: u64,
    /// Command ID of the departing endpoint.
    pub from_id: u64,
    /// Command ID of the arriving endpoint.
    pub to_id: u64,
    /// Command ID of the paint-order anchor (the upper row's copy).
    pub anchor_id: u64,
    /// Outgoing row root box whose crossfade opacity is excluded, or `None`.
    pub from_row_root: Option<u64>,
    /// Incoming row root box whose crossfade opacity is excluded, or `None`.
    pub to_row_root: Option<u64>,
    /// Opacity fade range `(start, end)` written to `LiveFlight::fade`.
    pub fade: (f32, f32),
    /// Authored resting row-root opacity range `(from_root_alpha, to_root_alpha)`
    /// preserved across the `stop_before` boundary on lifted descendants.
    pub root_opacity: (f32, f32),
    /// When this copy is the lower opaque copy held beneath a fading upper copy
    /// (`MovePair::holds == true`), carries the upper copy's fade range
    /// `(upper_start, upper_end)` so Porter-Duff `source-over` compositing
    /// (`a_u = t * r`, `a_l = (r - a_u) / (1 - a_u)`) keeps the combined alpha
    /// equal to `r` instead of bumping to `r + r * (1 - r)` mid-flight.
    pub held_under_upper_fade: Option<(f32, f32)>,
    /// Optional shared corner radii `[start, end]` written to `LiveFlight::corner*`.
    pub corners: Option<[[f32; 4]; 2]>,
}

/// Effective `LiveFlight::fade` value at eased progress `f` in `[0.0, 1.0]`.
///
/// For a held lower copy (`held_under_upper_fade == Some(upper_fade)`), solves
/// the exact Porter-Duff `source-over` alpha `a_l = (r - a_u) / (1 - a_u)`
/// against the upper copy's `a_u = t * r` so compositing the two opaque copies
/// yields constant effective row opacity `r` (and premultiplied blend
/// `r * (t * C_1 + (1 - t) * C_0)`) with no mid-flight alpha bump or landing
/// drop.
fn copy_effective_fade(copy: &SurfaceFlightCopy, f: f32) -> f32 {
    let f = f.clamp(0.0, 1.0);
    let r = (copy.root_opacity.0 + (copy.root_opacity.1 - copy.root_opacity.0) * f).clamp(0.0, 1.0);
    if let Some((u0, u1)) = copy.held_under_upper_fade {
        if r >= 1.0 {
            return 1.0;
        }
        let t = (u0 + (u1 - u0) * f).clamp(0.0, 1.0);
        let a_u = (t * r).clamp(0.0, 1.0);
        ((r - a_u) / (1.0 - a_u)).clamp(0.0, 1.0)
    } else {
        let fade = (copy.fade.0 + (copy.fade.1 - copy.fade.0) * f).clamp(0.0, 1.0);
        (fade * r).clamp(0.0, 1.0)
    }
}

/// Create each `LiveFlight` (62003) record at its initial frame-0 controls and
/// emit [`commands::Command::BeginFlights`] atomically on the root surface
/// artboard.
///
/// If an earlier surface flight is still active on the artboard (mid-flight
/// interruption), `BeginFlights` atomically snapshots the live visual poses
/// before replacing the old lifts.
pub fn surface_begin_flights_operations(copies: &[SurfaceFlightCopy]) -> Result<Vec<Operation>, Uncarried> {
    if copies.is_empty() {
        return Ok(Vec::new());
    }
    let mut batch = Vec::with_capacity(copies.len().saturating_mul(9).saturating_add(1));
    let mut flights = Vec::with_capacity(copies.len());
    for copy in copies {
        let rec = commands::Reference::Id(copy.record_id);
        let size_mode = match copy.size_mode {
            FlightSizeMode::Scale => 0u32,
            FlightSizeMode::Layout => 1u32,
        };
        let initial_fade = copy_effective_fade(copy, 0.0);
        batch.push(commands::Command::Create {
            id: copy.record_id,
            kind: LIVE_FLIGHT_TYPE_KEY,
            parent: Some(commands::Reference::Loaded(0)),
            after: None,
        });
        batch.push(commands::Command::Set {
            object: rec,
            property: LIVE_FLIGHT_KEY_PROPERTY_KEY,
            value: commands::Value::Unsigned(copy.key),
        });
        batch.push(commands::Command::Set {
            object: rec,
            property: LIVE_FLIGHT_SIZE_MODE_PROPERTY_KEY,
            value: commands::Value::Unsigned(size_mode),
        });
        batch.push(commands::Command::Set {
            object: rec,
            property: LIVE_FLIGHT_PROGRESS_PROPERTY_KEY,
            value: commands::Value::Number(0.0),
        });
        batch.push(commands::Command::Set {
            object: rec,
            property: LIVE_FLIGHT_FADE_PROPERTY_KEY,
            value: commands::Value::Number(initial_fade),
        });
        if let Some([from, _]) = copy.corners {
            for (corner_key, value) in LIVE_FLIGHT_CORNER_KEYS.into_iter().zip(from) {
                batch.push(commands::Command::Set {
                    object: rec,
                    property: corner_key,
                    value: commands::Value::Number(value),
                });
            }
        }
        flights.push(commands::SurfaceFlight {
            record: rec,
            element: commands::Reference::Id(copy.element_id),
            from: commands::Reference::Id(copy.from_id),
            to: commands::Reference::Id(copy.to_id),
            anchor: commands::Reference::Id(copy.anchor_id),
            from_row_root: copy.from_row_root.map(commands::Reference::Id),
            to_row_root: copy.to_row_root.map(commands::Reference::Id),
        });
    }
    batch.push(commands::Command::BeginFlights { flights });
    let buffer = commands::encode(&batch)?;
    Ok(vec![Operation::Commands { path: Vec::new(), buffer }])
}

/// Update `LiveFlight::progress`, `fade`, and any shared corner radii for
/// eased progress `factor` (unclamped on `progress` so spring curves overshoot
/// naturally; clamped to `[0.0, 1.0]` on opacity and `>= 0.0` on corners)
/// directly via [`Operation::SetCreated`] without encoding an `NXCB` command buffer.
pub fn surface_step_flights_operations(copies: &[SurfaceFlightCopy], factor: f32) -> Result<Vec<Operation>, Uncarried> {
    if copies.is_empty() {
        return Ok(Vec::new());
    }
    let progress = if factor.is_finite() { factor } else { 0.0 };
    let mut ops = Vec::with_capacity(copies.len().saturating_mul(6));
    for copy in copies {
        let effective_fade = copy_effective_fade(copy, progress);
        ops.push(Operation::SetCreated {
            path: Vec::new(),
            id: copy.record_id,
            property: LIVE_FLIGHT_PROGRESS_PROPERTY_KEY,
            value: Written::Number(progress),
        });
        ops.push(Operation::SetCreated {
            path: Vec::new(),
            id: copy.record_id,
            property: LIVE_FLIGHT_FADE_PROPERTY_KEY,
            value: Written::Number(effective_fade),
        });
        if let Some([from, to]) = copy.corners {
            for (corner_key, (a, b)) in LIVE_FLIGHT_CORNER_KEYS.into_iter().zip(from.into_iter().zip(to)) {
                ops.push(Operation::SetCreated {
                    path: Vec::new(),
                    id: copy.record_id,
                    property: corner_key,
                    value: Written::Number((a + (b - a) * progress).max(0.0)),
                });
            }
        }
    }
    Ok(ops)
}

/// Land active native surface flights via [`commands::Command::EndFlights`],
/// then drop their command-created `LiveFlight` records in a subsequent batch
/// (so `EndFlights` runs before any `LiveFlight` record is dropped).
pub fn surface_end_flights_operations(record_ids: &[u64]) -> Result<Vec<Operation>, Uncarried> {
    let mut ops = Vec::with_capacity(if record_ids.is_empty() { 1 } else { 2 });
    ops.push(Operation::Commands {
        path: Vec::new(),
        buffer: commands::encode(&[commands::Command::EndFlights])?,
    });
    if !record_ids.is_empty() {
        ops.extend(surface_drop_flight_records_operations(record_ids)?);
    }
    Ok(ops)
}

/// Drop superseded command-created `LiveFlight` records (e.g. right after an
/// interrupting [`commands::Command::BeginFlights`] replaced their lifts).
pub fn surface_drop_flight_records_operations(record_ids: &[u64]) -> Result<Vec<Operation>, Uncarried> {
    if record_ids.is_empty() {
        return Ok(Vec::new());
    }
    let batch: Vec<commands::Command> = record_ids
        .iter()
        .map(|&id| commands::Command::Drop {
            element: commands::Reference::Id(id),
            exit: None,
        })
        .collect();
    let buffer = commands::encode(&batch)?;
    Ok(vec![Operation::Commands { path: Vec::new(), buffer }])
}

/// Where a row of the page is in a step of the stack: at rest, arriving
/// or leaving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Entering,
    Exiting,
}

/// One event the engine reported: the local id of the listener's target,
/// or none for an event a machine fired with no listener (a layer's at
/// the end of its animation), the name of the event, the path of hosts
/// from the page to the artboard it came from (the page's row first),
/// each through a row with its key, and, from a listener on a text field,
/// the field's whole text after the edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report<'a> {
    pub listener_target: Option<u32>,
    pub event: &'a str,
    pub path: &'a [Segment],
    pub text: Option<&'a str>,
}

/// Which direction a declared swipe gesture (`swiperight=`, `swipeleft=`)
/// committed on a CSS `DragSource`, matching the engine's `SwipeDirection`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwipeDirection {
    Right,
    Left,
    Down,
    Up,
}

impl SwipeDirection {
    /// The handler event name that a swipe in this direction is heard as.
    pub fn event(self) -> &'static str {
        match self {
            Self::Right => words::SWIPERIGHT,
            Self::Left => words::SWIPELEFT,
            Self::Down => "swipedown",
            Self::Up => "swipeup",
        }
    }

    /// The swipe direction an event name names, if any.
    pub fn from_event(event: &str) -> Option<Self> {
        match event {
            words::SWIPERIGHT => Some(Self::Right),
            words::SWIPELEFT => Some(Self::Left),
            "swipedown" => Some(Self::Down),
            "swipeup" => Some(Self::Up),
            _ => None,
        }
    }
}

/// Which element in an artboard instance an engine swipe names: one loaded
/// from the scene file by its local id, or one made by command by the id its
/// `Create` gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwipeTarget {
    Loaded(u32),
    Created(u64),
}

/// One committed swipe the engine reported on a CSS `DragSource`: the dragged
/// element's target (loaded local id or command-created id), the direction the
/// swipe ended in, and the path of hosts from the page to the artboard it came
/// from (the page's row first), each through a row with its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwipeReport<'a> {
    pub target: SwipeTarget,
    pub direction: SwipeDirection,
    pub path: &'a [Segment],
}

/// One scene object in an artboard instance: either a loaded object of the
/// scene file by its local id, or an object created by command by the id its
/// `Create` gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SceneTarget {
    Loaded(u32),
    Created(u64),
}

/// Rive core type keys and property keys used to identify command-created
/// `input` fields, their optional placeholders, and their semantic values in
/// `primer-plan`'s `element_objects` and `binding_targets`.
const TEXT_INPUT_TYPE_KEY: u16 = 569;
const TEXT_TYPE_KEY: u16 = 134;
const TEXT_INPUT_TEXT_PROPERTY_KEY: u16 = 817;
const SEMANTIC_VALUE_PROPERTY_KEY: u16 = 984;

/// Which element in an artboard instance an engine press names: one loaded
/// from the scene file by its local id, or one made by command by the id its
/// `Create` gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressTarget {
    Loaded(u32),
    Created(u64),
}

/// One press the engine reported on a pressable element: the element's
/// target (loaded local id or command-created id) and the path of hosts
/// from the page to the artboard it came from (the page's row first), each
/// through a row with its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PressReport<'a> {
    pub target: PressTarget,
    pub path: &'a [Segment],
}

/// The island row of the `input` `object` of `component`.
fn island_row(t: &Tables, component: ComponentId, object: ObjectId) -> Result<&IslandRow, Uncarried> {
    t.islands.iter().find(|island| island.component == component && island.object == object).ok_or(Uncarried::NoIsland(object))
}

/// Like [`report_heard`], for an empty command-built surface (zero `.riv`
/// scene bytes, no `PageAddress`, empty `path`): routes command-route motion
/// completion events (`#m <def_base> <event>`) and property transition end
/// events (`#t <elem_id> <event>`) through `view` to the owning root or
/// nested component.
///
/// Unprefixed motion completions (such as a raw `animationend 1`) are never
/// routed on a shared empty surface because root-component motion event names
/// are only unique within one component and a departing row's completion could
/// otherwise be misdelivered to an unrelated awakened row.
pub fn surface_report_heard(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    report: &Report<'_>,
) -> Result<EventKind, Uncarried> {
    if !report.path.is_empty() {
        return Err(Uncarried::Path);
    }
    if report.listener_target.is_some() {
        return Err(Uncarried::NoEngineEvent { event: report.event.to_owned() });
    }
    if let Some(rest) = report.event.strip_prefix("#m ")
        && let Some((base_text, orig)) = rest.split_once(' ')
        && let Ok(def_base) = base_text.parse::<u64>()
    {
        let Some((path, component)) = find_live_motion_owner(plan, view, root_component, instance, &[], def_base) else {
            return Err(Uncarried::NoEngineEvent { event: orig.to_owned() });
        };
        let event = engine_event(plan.tables(), component, orig).ok_or_else(|| Uncarried::NoEngineEvent { event: orig.to_owned() })?;
        return Ok(EventKind::Scene { instance, path, heard: Heard::Engine(event), values: Vec::new() });
    }
    if let Some(rest) = report.event.strip_prefix("#t ")
        && let Some((elem_text, orig)) = rest.split_once(' ')
        && let Ok(elem_id) = elem_text.parse::<u64>()
    {
        let Some((path, component)) = find_created_owner(plan, view, root_component, instance, &[], elem_id) else {
            return Err(Uncarried::NoEngineEvent { event: orig.to_owned() });
        };
        let event = engine_event(plan.tables(), component, orig).ok_or_else(|| Uncarried::NoEngineEvent { event: orig.to_owned() })?;
        return Ok(EventKind::Scene { instance, path, heard: Heard::Engine(event), values: Vec::new() });
    }
    Err(Uncarried::NoEngineEvent { event: report.event.to_owned() })
}

/// Finds the component instance inside `instance`'s `InstanceView` beneath
/// `artboard_steps` that owns a live command-route motion with `def_base`.
fn find_live_motion_owner(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    def_base: u64,
) -> Option<(Vec<Step>, ComponentId)> {
    let instance_view = view.instances.iter().find(|one| one.instance == instance)?;
    if artboard_steps.is_empty()
        && let Some(state) = instance_view.state.as_ref()
        && state.live_motions.iter().any(|lm| lm.as_ref().is_some_and(|lm| lm.def_base == def_base))
    {
        return Some((Vec::new(), root_component));
    }
    let t = plan.tables();
    let mut nodes: Vec<Option<(ComponentId, Option<(ComponentId, Option<u32>)>, Vec<Step>)>> =
        Vec::with_capacity(instance_view.nested.len());
    for nested in &instance_view.nested {
        let parent_info = match nested.parent {
            None => Some((root_component, None, Vec::new())),
            Some(index) => nodes.get(index as usize).and_then(Clone::clone),
        };
        let Some((_parent_component, parent_slot, mut path)) = parent_info else {
            nodes.push(None);
            continue;
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (component, my_slot) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller.and_then(|c| nodes.get(c as usize).and_then(|n| n.as_ref()).and_then(|(_, s, _)| *s));
            (slot_comp, next_slot)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_row = region.arms.nth(arm_pos).and_then(|arm| t.arms.get(arm.index()));
            let component = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            });
            let Some(component) = component else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            (component, next_slot)
        };
        path.push(nested.step.clone());
        if path.starts_with(artboard_steps) && nested.state.live_motions.iter().any(|lm| lm.as_ref().is_some_and(|lm| lm.def_base == def_base)) {
            return Some((path, component));
        }
        nodes.push(Some((component, my_slot, path)));
    }
    None
}

/// Whether `created_id` falls inside the range of command-created ids owned by
/// `state` (`state.made_with` or any live created arm in `state.made`).
fn state_owns_created_id(plan: &Plan, component: ComponentId, state: &ComponentView, created_id: u64) -> bool {
    if let Some(base) = state.made_with
        && let Some(offset) = created_id.checked_sub(base)
        && offset < plan.instance_size(component)
    {
        return true;
    }
    let Some(regions) = plan.tables().regions_of(component) else {
        return false;
    };
    for (k, region) in regions.iter().enumerate() {
        let Some(arm_pos) = state.showing.get(k).copied().flatten() else {
            continue;
        };
        let Some(base) = state.made.get(k).copied().flatten() else {
            continue;
        };
        let Some(arm) = region.arms.nth(arm_pos) else {
            continue;
        };
        if let Some(offset) = created_id.checked_sub(base)
            && offset < plan.content_size(arm)
        {
            return true;
        }
    }
    false
}

/// Finds the component instance inside `instance`'s `InstanceView` beneath
/// `artboard_steps` that owns the command-created element id `elem_id`.
fn find_created_owner(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    elem_id: u64,
) -> Option<(Vec<Step>, ComponentId)> {
    let instance_view = view.instances.iter().find(|one| one.instance == instance)?;
    if artboard_steps.is_empty()
        && let Some(state) = instance_view.state.as_ref()
        && state_owns_created_id(plan, root_component, state, elem_id)
    {
        return Some((Vec::new(), root_component));
    }
    let t = plan.tables();
    let mut nodes: Vec<Option<(ComponentId, Option<(ComponentId, Option<u32>)>, Vec<Step>)>> =
        Vec::with_capacity(instance_view.nested.len());
    for nested in &instance_view.nested {
        let parent_info = match nested.parent {
            None => Some((root_component, None, Vec::new())),
            Some(index) => nodes.get(index as usize).and_then(Clone::clone),
        };
        let Some((_parent_component, parent_slot, mut path)) = parent_info else {
            nodes.push(None);
            continue;
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (component, my_slot) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller.and_then(|c| nodes.get(c as usize).and_then(|n| n.as_ref()).and_then(|(_, s, _)| *s));
            (slot_comp, next_slot)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_row = region.arms.nth(arm_pos).and_then(|arm| t.arms.get(arm.index()));
            let component = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            });
            let Some(component) = component else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            (component, next_slot)
        };
        path.push(nested.step.clone());
        if path.starts_with(artboard_steps) && state_owns_created_id(plan, component, &nested.state, elem_id) {
            return Some((path, component));
        }
        nodes.push(Some((component, my_slot, path)));
    }
    None
}

/// Route a tap on a pressable command-created element directly on an empty
/// command-built surface (zero `.riv` scene bytes, no `PageAddress`, empty
/// `report.path`).
pub fn surface_press_heard(
    plan: &Plan,
    view: &View,
    component: ComponentId,
    instance: Instance,
    report: &PressReport<'_>,
) -> Result<EventKind, Uncarried> {
    if !report.path.is_empty() {
        return Err(Uncarried::Path);
    }
    match report.target {
        PressTarget::Created(created_id) => created_handler_lookup(plan, view, component, instance, &[], created_id, TAP_EVENT),
        PressTarget::Loaded(local_id) => Err(Uncarried::NoHandler { listener_target: local_id, event: TAP_EVENT.to_owned() }),
    }
}

/// Route a committed swipe on a command-created element directly on an empty
/// command-built surface (zero `.riv` scene bytes, no `PageAddress`, empty
/// `report.path`).
pub fn surface_swipe_heard(
    plan: &Plan,
    view: &View,
    component: ComponentId,
    instance: Instance,
    report: &SwipeReport<'_>,
) -> Result<EventKind, Uncarried> {
    if !report.path.is_empty() {
        return Err(Uncarried::Path);
    }
    let event = report.direction.event();
    match report.target {
        SwipeTarget::Created(created_id) => created_handler_lookup(plan, view, component, instance, &[], created_id, event),
        SwipeTarget::Loaded(local_id) => Err(Uncarried::NoHandler { listener_target: local_id, event: event.to_owned() }),
    }
}

fn created_handler_lookup(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    created_id: u64,
    event: &str,
) -> Result<EventKind, Uncarried> {
    let Some((path, component, object)) = find_created_object(plan, view, root_component, instance, artboard_steps, created_id) else {
        return Err(Uncarried::NoHandler { listener_target: 0, event: event.to_owned() });
    };
    let t = plan.tables();
    if event == TAP_EVENT {
        // Engine-drawn `toggle` tap: invoke `change(!checked)` when not disabled.
        if let Some(row) = t.islands.iter().find(|r| r.component == component && r.object == object)
            && row.control_kind == IslandRow::CONTROL_TOGGLE
        {
            let state = live_control_state(plan, view, root_component, instance, &path, object)
                .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: event.to_owned() })?;
            if state.disabled {
                return Err(Uncarried::NoHandler { listener_target: 0, event: event.to_owned() });
            }
            let handler = find_handler(t, component, object, words::CHANGE)
                .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() })?;
            return Ok(EventKind::Scene { instance, path, heard: Heard::Handler(handler), values: vec![Value::Bool(!state.checked)] });
        }
        // Engine-drawn `option` tap inside a `select`: invoke enclosing `select`'s `change(option.value)`.
        if let Some((select_path, select_comp, select_obj, opt_value, opt_disabled)) =
            find_option_tap(plan, view, root_component, instance, &path, component, object)
        {
            if opt_disabled {
                return Err(Uncarried::NoHandler { listener_target: 0, event: event.to_owned() });
            }
            let select_state = live_control_state(plan, view, root_component, instance, &select_path, select_obj)
                .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: event.to_owned() })?;
            if select_state.disabled {
                return Err(Uncarried::NoHandler { listener_target: 0, event: event.to_owned() });
            }
            let handler = find_handler(t, select_comp, select_obj, words::CHANGE)
                .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() })?;
            return Ok(EventKind::Scene { instance, path: select_path, heard: Heard::Handler(handler), values: vec![Value::text(opt_value)] });
        }
    }
    let handler = find_handler(t, component, object, event)
        .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: event.to_owned() })?;
    Ok(EventKind::Scene { instance, path, heard: Heard::Handler(handler), values: Vec::new() })
}

/// Route a 0-arg control or overlay event (such as `blur` or `dismiss`) on a
/// command-created element directly on an empty command-built surface.
pub fn surface_created_event_heard(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    created_id: u64,
    event: &str,
    path: &[Segment],
) -> Result<EventKind, Uncarried> {
    if !path.is_empty() {
        return Err(Uncarried::Path);
    }
    match created_handler_lookup(plan, view, root_component, instance, &[], created_id, event) {
        Ok(kind) => Ok(kind),
        Err(Uncarried::NoHandler { .. }) => {
            if let Some((machine_path, component, object, _)) =
                find_created_field_in(plan, view, root_component, instance, &[], created_id)
                && let Some(handler) = find_handler(plan.tables(), component, object, event)
            {
                return Ok(EventKind::Scene {
                    instance,
                    path: machine_path,
                    heard: Heard::Handler(handler),
                    values: Vec::new(),
                });
            }
            Err(Uncarried::NoHandler { listener_target: 0, event: event.to_owned() })
        }
        Err(err) => Err(err),
    }
}

/// Finds a handler row on `(component, object)` for `event`.
pub fn find_handler(t: &Tables, component: ComponentId, object: ObjectId, event: &str) -> Option<HandlerId> {
    t.handlers.iter().enumerate().find_map(|(at, row)| {
        (row.component == component && row.object == object && t.string(row.event) == Some(event))
            .then(|| u32::try_from(at).ok().map(HandlerId))
            .flatten()
    })
}

/// Route a slider drag (`normalized` in `0.0..=1.0`) on an empty command-built
/// surface directly to its `change(number)` handler.
pub fn surface_slide_heard(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    report: &PressReport<'_>,
    normalized: f64,
) -> Result<EventKind, Uncarried> {
    if !report.path.is_empty() {
        return Err(Uncarried::Path);
    }
    let PressTarget::Created(created_id) = report.target else {
        return Err(Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() });
    };
    slide_lookup(plan, view, root_component, instance, &[], created_id, normalized)
}

#[allow(clippy::arithmetic_side_effects)]
fn slide_lookup(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    created_id: u64,
    normalized: f64,
) -> Result<EventKind, Uncarried> {
    let Some((path, component, object)) = find_created_object(plan, view, root_component, instance, artboard_steps, created_id) else {
        return Err(Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() });
    };
    let t = plan.tables();
    let Some(row) = t.islands.iter().find(|r| r.component == component && r.object == object) else {
        return Err(Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() });
    };
    if row.control_kind != IslandRow::CONTROL_SLIDER {
        return Err(Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() });
    }
    let state = live_control_state(plan, view, root_component, instance, &path, object)
        .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() })?;
    if state.disabled {
        return Err(Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() });
    }
    if !normalized.is_finite() {
        return Err(Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() });
    }
    let frac = normalized.clamp(0.0, 1.0);
    let raw = state.slider_min + frac * (state.slider_max - state.slider_min);
    let snapped = field::snap_slider(raw, state.slider_min, state.slider_max, state.slider_step);
    let handler = find_handler(t, component, object, words::CHANGE)
        .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() })?;
    let number = Number::new(snapped).ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() })?;
    Ok(EventKind::Scene { instance, path, heard: Heard::Handler(handler), values: vec![Value::Number(number)] })
}

/// Route a snapped `<scroll>` index change (`index`, 0-based) on an empty
/// command-built surface directly to its `change(number)` handler.
pub fn surface_scroll_snap_heard(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    report: &PressReport<'_>,
    index: u32,
) -> Result<EventKind, Uncarried> {
    if !report.path.is_empty() {
        return Err(Uncarried::Path);
    }
    let PressTarget::Created(created_id) = report.target else {
        return Err(Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() });
    };
    scroll_snap_lookup(plan, view, root_component, instance, &[], created_id, index)
}

/// After stepping a snapped `<scroll>`'s `change(number)` handler (or when an
/// uncontrolled swipe lands on a read-only controlled `index=` scroller), check
/// whether Primer's live `index=` binding differs from `reported_index`. When
/// Primer rejected or redirected the index without changing state from its
/// pre-step value, the machine emits no dirty write; this returns an explicit
/// `PROP_SCROLL_TARGET_INDEX` write-back targeting the scroll's `ScrollConstraint`
/// so the engine springs back to Primer's authoritative index.
pub fn surface_scroll_snap_writeback(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    report: &PressReport<'_>,
    reported_index: u32,
) -> Option<nux_machine::Write> {
    if !report.path.is_empty() {
        return None;
    }
    let PressTarget::Created(created_id) = report.target else {
        return None;
    };
    let (machine_path, component, object, constraint_created_id) =
        find_created_scroll_constraint(plan, view, root_component, instance, &[], created_id)?;
    let t = plan.tables();
    let (comp, state, _) = component_state_at(plan, view, root_component, instance, &machine_path)?;
    if comp != component {
        return None;
    }
    let Some(Value::Number(n)) = written_binding(t, component, state, object, words::SCROLL_INDEX) else {
        return None;
    };
    let raw = n.get();
    if !raw.is_finite() {
        return None;
    }
    let authoritative = raw.max(0.0).round() as u32;
    if authoritative == reported_index {
        return None;
    }
    Some(nux_machine::Write::SetId {
        at: Vec::new(),
        id: constraint_created_id,
        property: primer_plan::property::app_keys::PROP_SCROLL_TARGET_INDEX,
        value: nux_machine::CommandValue::Number(authoritative as f32),
    })
}

fn scroll_snap_lookup(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    created_id: u64,
    index: u32,
) -> Result<EventKind, Uncarried> {
    let Some((path, component, object, _constraint_created_id)) =
        find_created_scroll_constraint(plan, view, root_component, instance, artboard_steps, created_id)
    else {
        return Err(Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() });
    };
    let t = plan.tables();
    let handler = find_handler(t, component, object, words::CHANGE)
        .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() })?;
    let number = Number::new(f64::from(index))
        .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: words::CHANGE.to_owned() })?;
    Ok(EventKind::Scene { instance, path, heard: Heard::Handler(handler), values: vec![Value::Number(number)] })
}

/// Route a field report (`change` or `submit`) on a command-created `input`
/// element directly on an empty command-built surface (zero `.riv` scene bytes,
/// no `PageAddress`, empty `path`).
#[allow(clippy::too_many_arguments)]
pub fn surface_field_heard(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    field: SceneTarget,
    event: &str,
    path: &[Segment],
    text: Option<&str>,
) -> Result<EventKind, Uncarried> {
    if !path.is_empty() {
        return Err(Uncarried::Path);
    }
    match field {
        SceneTarget::Loaded(local_id) => Err(Uncarried::NoHandler { listener_target: local_id, event: event.to_owned() }),
        SceneTarget::Created(created_id) => {
            let Some((machine_path, component, object, _)) =
                find_created_field_in(plan, view, root_component, instance, &[], created_id)
            else {
                return Err(Uncarried::NoHandler { listener_target: 0, event: event.to_owned() });
            };
            created_field_event(plan.tables(), instance, machine_path, component, object, event, text)
        }
    }
}

/// Route a `video` playback event directly on an empty command-built surface
/// (zero `.riv` scene bytes, no `PageAddress`, empty `path`).
pub fn surface_video_heard(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    video: SceneTarget,
    event: VideoEvent,
    path: &[Segment],
) -> Result<EventKind, Uncarried> {
    if !path.is_empty() {
        return Err(Uncarried::Path);
    }
    let name = event.name();
    match video {
        SceneTarget::Loaded(local_id) => Err(Uncarried::NoHandler { listener_target: local_id, event: name.to_owned() }),
        SceneTarget::Created(created_id) => {
            let Some((machine_path, component, object)) =
                find_created_video(plan, view, root_component, instance, &[], created_id)
            else {
                return Err(Uncarried::NoHandler { listener_target: 0, event: name.to_owned() });
            };
            created_video_event(plan.tables(), instance, machine_path, component, object, event)
        }
    }
}

/// Route an outbound script event emitted by a live command-created `<scene3d>`
/// (accepting either the `Scene3d` node's `created_id` or its enclosing layout
/// box's `created_id`) directly on an empty command-built surface.
pub fn surface_script_event_heard(
    plan: &Plan,
    view: &View,
    component: ComponentId,
    instance: Instance,
    created_id: u64,
    event: &str,
    payload: Option<primer_plan::Value>,
) -> Result<EventKind, Uncarried> {
    // Reject built-in UI/input/animation event names reserved by `primer-compile`
    // (`is_reserved_scene3d_attr`), while allowing declared `<scene3d>` events
    // that happen to share names with `<video>` events (`pause`, `playing`,
    // `timeupdate`, `durationchange`), since `find_created_typed_element` +
    // `element_declares_scene3d_event` exclusively target `Scene3d` nodes.
    if matches!(
        event,
        "tap"
            | "swiperight"
            | "swipeleft"
            | "swipeup"
            | "swipedown"
            | "change"
            | "submit"
            | "ended"
    ) {
        return Err(Uncarried::NoHandler { listener_target: 0, event: event.to_owned() });
    }
    let Some((path, owner_component, object, element)) =
        find_created_typed_element(plan, view, component, instance, &[], created_id, SCENE3D_TYPE_KEY)
            .or_else(|| find_created_typed_element(plan, view, component, instance, &[], created_id, SCRIPTED_DRAWABLE_TYPE_KEY))
    else {
        return Err(Uncarried::NoHandler { listener_target: 0, event: event.to_owned() });
    };
    let t = plan.tables();
    if !element_declares_scene3d_event(t, element, event) {
        return Err(Uncarried::NoHandler { listener_target: 0, event: event.to_owned() });
    }
    let handler = t
        .handlers
        .iter()
        .enumerate()
        .find_map(|(at, row)| {
            (row.component == owner_component && row.object == object && t.string(row.event) == Some(event))
                .then(|| u32::try_from(at).ok().map(HandlerId))
                .flatten()
        })
        .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: event.to_owned() })?;
    Ok(EventKind::Scene {
        instance,
        path,
        heard: Heard::Handler(handler),
        values: payload.into_iter().collect(),
    })
}

fn element_declares_scene3d_event(t: &Tables, element: primer_plan::ElementId, event: &str) -> bool {
    let Some(objects) = t.element_objects_of(element) else {
        return false;
    };
    objects.iter().any(|obj| {
        if obj.kind != SCENE3D_EVENT_SLOT_TYPE_KEY {
            return false;
        }
        let start = obj.constants.start as usize;
        let end = start.saturating_add(obj.constants.len as usize);
        t.constants.get(start..end).unwrap_or(&[]).iter().any(|c| {
            c.property == SCENE3D_EVENT_NAME_PROP
                && matches!(c.value, EngineValue::Text(s) if t.string(s) == Some(event))
        })
    })
}
/// Bitmask of `VIDEO_EVENT_*` handlers armed on `video` on an empty
/// command-built surface.
pub fn surface_video_events_armed(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    video: SceneTarget,
    path: &[Segment],
) -> Result<u32, Uncarried> {
    if !path.is_empty() {
        return Err(Uncarried::Path);
    }
    match video {
        SceneTarget::Loaded(_) => Ok(0),
        SceneTarget::Created(created_id) => {
            let Some((_, component, object)) =
                find_created_video(plan, view, root_component, instance, &[], created_id)
            else {
                return Ok(0);
            };
            Ok(object_video_event_flags(plan.tables(), component, object))
        }
    }
}

const VIDEO_EVENT_FLAGS: [(&str, u32); 5] = [
    (words::VIDEO_ENDED, VIDEO_EVENT_ENDED),
    (words::VIDEO_PAUSE, VIDEO_EVENT_PAUSE),
    (words::VIDEO_PLAYING, VIDEO_EVENT_PLAYING),
    (words::VIDEO_TIMEUPDATE, VIDEO_EVENT_TIMEUPDATE),
    (words::VIDEO_DURATIONCHANGE, VIDEO_EVENT_DURATIONCHANGE),
];

fn object_video_event_flags(t: &Tables, component: ComponentId, object: ObjectId) -> u32 {
    let mut flags = 0u32;
    for row in &t.handlers {
        if row.component == component && row.object == object {
            if let Some(ev) = t.string(row.event) {
                for (name, flag) in VIDEO_EVENT_FLAGS {
                    if ev == name {
                        flags |= flag;
                    }
                }
            }
        }
    }
    flags
}

fn video_event_values(event: VideoEvent) -> Result<Vec<Value>, Uncarried> {
    match event {
        VideoEvent::Ended | VideoEvent::Pause | VideoEvent::Playing => Ok(Vec::new()),
        VideoEvent::TimeUpdate(secs) | VideoEvent::DurationChange(secs) => {
            let secs = if secs.is_finite() { secs.max(0.0) } else { 0.0 };
            let number = Number::new(secs).ok_or_else(|| Uncarried::NoHandler {
                listener_target: 0,
                event: event.name().to_owned(),
            })?;
            Ok(vec![Value::Number(number)])
        }
    }
}

fn created_video_event(
    t: &Tables,
    instance: Instance,
    machine_path: Vec<Step>,
    component: ComponentId,
    object: ObjectId,
    event: VideoEvent,
) -> Result<EventKind, Uncarried> {
    let name = event.name();
    let handler = t
        .handlers
        .iter()
        .enumerate()
        .find_map(|(at, row)| {
            (row.component == component && row.object == object && t.string(row.event) == Some(name))
                .then(|| u32::try_from(at).ok().map(HandlerId))
                .flatten()
        })
        .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: name.to_owned() })?;
    let values = video_event_values(event)?;
    Ok(EventKind::Scene { instance, path: machine_path, heard: Heard::Handler(handler), values })
}

/// Finds the live command-created `video` element whose `VideoBase` node (or
/// enclosing box) has `created_id` inside `instance`'s `InstanceView`.
fn find_created_video(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    created_id: u64,
) -> Option<(Vec<Step>, ComponentId, ObjectId)> {
    find_created_typed_node(plan, view, root_component, instance, artboard_steps, created_id, VIDEO_TYPE_KEY)
}

/// Finds the live command-created element containing a node of `type_key` whose
/// typed node (or enclosing box) has `created_id` inside `instance`'s
/// `InstanceView`.
fn find_created_typed_node(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    created_id: u64,
    type_key: u16,
) -> Option<(Vec<Step>, ComponentId, ObjectId)> {
    find_created_typed_element(plan, view, root_component, instance, artboard_steps, created_id, type_key)
        .map(|(path, comp, object, _)| (path, comp, object))
}

fn find_created_typed_element(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    created_id: u64,
    type_key: u16,
) -> Option<(Vec<Step>, ComponentId, ObjectId, primer_plan::ElementId)> {
    let instance_view = view.instances.iter().find(|one| one.instance == instance)?;
    if artboard_steps.is_empty()
        && let Some(state) = instance_view.state.as_ref()
        && let Some((object, element)) =
            created_typed_node_in_state(plan, root_component, state, created_id, type_key)
    {
        return Some((Vec::new(), root_component, object, element));
    }
    let t = plan.tables();
    let mut nodes: Vec<Option<(ComponentId, Option<(ComponentId, Option<u32>)>, Vec<Step>)>> =
        Vec::with_capacity(instance_view.nested.len());
    for nested in &instance_view.nested {
        let parent_info = match nested.parent {
            None => Some((root_component, None, Vec::new())),
            Some(index) => nodes.get(index as usize).and_then(Clone::clone),
        };
        let Some((_parent_component, parent_slot, mut path)) = parent_info else {
            nodes.push(None);
            continue;
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (component, my_slot) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller.and_then(|c| nodes.get(c as usize).and_then(|n| n.as_ref()).and_then(|(_, s, _)| *s));
            (slot_comp, next_slot)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_row = region.arms.nth(arm_pos).and_then(|arm| t.arms.get(arm.index()));
            let component = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            });
            let Some(component) = component else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            (component, next_slot)
        };
        path.push(nested.step.clone());
        if path.starts_with(artboard_steps)
            && let Some((object, element)) =
                created_typed_node_in_state(plan, component, &nested.state, created_id, type_key)
        {
            return Some((path, component, object, element));
        }
        nodes.push(Some((component, my_slot, path)));
    }
    None
}

fn created_typed_node_in_state(
    plan: &Plan,
    component: ComponentId,
    state: &ComponentView,
    created_id: u64,
    type_key: u16,
) -> Option<(ObjectId, primer_plan::ElementId)> {
    let t = plan.tables();
    let check_element =
        |element: primer_plan::ElementId, offset: u64, before: u64| -> Option<(ObjectId, primer_plan::ElementId)> {
            let objects = t.element_objects_of(element)?;
            let len = u64::try_from(objects.len()).ok()?;
            let pos = offset.checked_sub(before)?;
            if pos >= len {
                return None;
            }
            let pos = usize::try_from(pos).ok()?;
            let matches_kind = objects.get(pos)?.kind == type_key
                || (pos == 0 && objects.iter().any(|one| one.kind == type_key));
            matches_kind
                .then(|| objects.first().and_then(|first| first.object).map(|obj| (obj, element)))
                .flatten()
        };
    if let Some(base) = state.made_with
        && let Some(offset) = created_id.checked_sub(base)
        && offset < plan.instance_size(component)
    {
        for &element in plan.instance_content(component) {
            let before = plan.instance_place(element)?;
            if let Some(object) = check_element(element, offset, before) {
                return Some(object);
            }
        }
    }
    let regions = t.regions_of(component)?;
    for (k, region) in regions.iter().enumerate() {
        let Some(arm_pos) = state.showing.get(k).copied().flatten() else {
            continue;
        };
        let Some(base) = state.made.get(k).copied().flatten() else {
            continue;
        };
        let Some(arm) = region.arms.nth(arm_pos) else {
            continue;
        };
        let Some(offset) = created_id.checked_sub(base) else {
            continue;
        };
        if offset >= plan.content_size(arm) {
            continue;
        }
        for &element in plan.arm_content(arm) {
            let (_, before) = plan.element_place(element)?;
            if let Some(object) = check_element(element, offset, before) {
                return Some(object);
            }
        }
    }
    None
}

fn created_field_event(
    t: &Tables,
    instance: Instance,
    machine_path: Vec<Step>,
    component: ComponentId,
    object: ObjectId,
    event: &str,
    text: Option<&str>,
) -> Result<EventKind, Uncarried> {
    let handler = t
        .handlers
        .iter()
        .enumerate()
        .find_map(|(at, row)| {
            (row.component == component && row.object == object && t.string(row.event) == Some(event))
                .then(|| u32::try_from(at).ok().map(HandlerId))
                .flatten()
        })
        .ok_or_else(|| Uncarried::NoHandler { listener_target: 0, event: event.to_owned() })?;
    let values = if event == words::CHANGE {
        let text = text.ok_or(Uncarried::NoText)?;
        let most = island_row(t, component, object)?.maxlength;
        vec![Value::text(field::kept(text, most))]
    } else {
        Vec::new()
    };
    Ok(EventKind::Scene { instance, path: machine_path, heard: Heard::Handler(handler), values })
}

/// Coordinates of one live command-created `input` element inside its
/// artboard instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CreatedFieldIds {
    r#box: u64,
    field: u64,
    placeholder: Option<u64>,
    semantic_value: Option<u64>,
}

/// Per-component index mapping `(object, element)` to the element-local record
/// position of `SEMANTIC_VALUE_PROPERTY_KEY` for `words::VALUE` bindings, built
/// at most once per visited component during [`CreatedFieldIndex::build`].
type ComponentSemanticTargets = EncodedMap<(ObjectId, primer_plan::ElementId), u32>;

fn semantic_targets_for_component(plan: &Plan, component: ComponentId) -> ComponentSemanticTargets {
    let t = plan.tables();
    let mut targets = ComponentSemanticTargets::new();
    let Some(comp) = t.components.get(component.index()) else {
        return targets;
    };
    let Some(bindings) = t.bindings_of(component) else {
        return targets;
    };
    for (offset, binding) in bindings.iter().enumerate() {
        if t.string(binding.key) != Some(words::VALUE) {
            continue;
        }
        let Ok(offset_u32) = u32::try_from(offset) else { continue };
        let Some(binding_idx) = comp.bindings.start.checked_add(offset_u32) else { continue };
        let binding_id = primer_plan::BindingId(binding_idx);
        for target in t.binding_targets_of(binding_id) {
            if target.property == SEMANTIC_VALUE_PROPERTY_KEY {
                let _ = targets.get_or_insert((binding.object, target.element), target.position);
            }
        }
    }
    targets
}

/// Extracts one command-created `input` element's coordinates if `element`
/// contains a `TextInputBase` record.
fn created_field_for_element(
    plan: &Plan,
    component: ComponentId,
    element: primer_plan::ElementId,
    first: u64,
    semantic_cache: &mut EncodedMap<ComponentId, ComponentSemanticTargets>,
) -> Option<(ObjectId, CreatedFieldIds)> {
    let t = plan.tables();
    let objects = t.element_objects_of(element)?;
    let object = objects.first()?.object?;
    let field_pos = objects.iter().position(|one| one.kind == TEXT_INPUT_TYPE_KEY)?;
    let field_id = first.checked_add(u64::try_from(field_pos).ok()?)?;
    let placeholder = objects
        .iter()
        .position(|one| one.kind == TEXT_TYPE_KEY)
        .and_then(|pos| u64::try_from(pos).ok().and_then(|pos| first.checked_add(pos)));
    let targets = semantic_cache.get_or_insert_with(component, || semantic_targets_for_component(plan, component));
    let semantic_value = targets
        .and_then(|t| t.get(&(object, element)))
        .and_then(|&pos| first.checked_add(u64::from(pos)));
    Some((object, CreatedFieldIds { r#box: first, field: field_id, placeholder, semantic_value }))
}

/// Collects every live command-created `input` element inside `state` for
/// `component`.
fn collect_created_fields_in_state(
    plan: &Plan,
    component: ComponentId,
    state: &ComponentView,
    semantic_cache: &mut EncodedMap<ComponentId, ComponentSemanticTargets>,
    out: &mut Vec<(ObjectId, CreatedFieldIds)>,
) {
    let t = plan.tables();
    if let Some(base) = state.made_with {
        for &element in plan.instance_content(component) {
            let Some(before) = plan.instance_place(element) else { continue };
            let Some(first) = base.checked_add(before) else { continue };
            if let Some(found) = created_field_for_element(plan, component, element, first, semantic_cache) {
                out.push(found);
            }
        }
    }
    let Some(regions) = t.regions_of(component) else {
        return;
    };
    for (k, region) in regions.iter().enumerate() {
        let Some(arm_pos) = state.showing.get(k).copied().flatten() else {
            continue;
        };
        let Some(base) = state.made.get(k).copied().flatten() else {
            continue;
        };
        let Some(arm) = region.arms.nth(arm_pos) else {
            continue;
        };
        for &element in plan.arm_content(arm) {
            let Some((_, before)) = plan.element_place(element) else { continue };
            let Some(first) = base.checked_add(before) else { continue };
            if let Some(found) = created_field_for_element(plan, component, element, first, semantic_cache) {
                out.push(found);
            }
        }
    }
}

/// One live command-created `input` resolved during a single linear pass over
/// an `InstanceView`.
#[derive(Debug, Clone)]
struct LiveCreatedField {
    machine_path: Vec<Step>,
    engine_path: Vec<Step>,
    component: ComponentId,
    object: ObjectId,
    ids: CreatedFieldIds,
}

/// Ordered lookup key for a [`Step`], used by [`CreatedFieldIndex`] maps
/// because [`nux_machine::Step`] holds a [`Value`] (which is `PartialEq` only).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct StepKey {
    region: RegionId,
    key: KeyOrd,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum KeyOrd {
    Arm(u32),
    Row(Vec<u8>),
    Other(String),
}

fn step_keys(steps: &[Step]) -> Vec<StepKey> {
    steps
        .iter()
        .map(|step| StepKey {
            region: step.region,
            key: match &step.key {
                Key::Arm(arm) => KeyOrd::Arm(*arm),
                Key::Row(value) => match key_bytes(value) {
                    Ok(bytes) => KeyOrd::Row(bytes),
                    Err(_) => KeyOrd::Other(format!("{value:?}")),
                },
            },
        })
        .collect()
}

fn step_path_token(steps: &[Step]) -> String {
    use core::fmt::Write as _;
    let mut out = String::new();
    for step in steps {
        match &step.key {
            Key::Arm(arm) => {
                let _ = write!(out, "{}:A:{arm};", step.region.0);
            }
            Key::Row(value) => match key_bytes(value) {
                Ok(bytes) => {
                    let _ = write!(out, "{}:R:{}:", step.region.0, bytes.len());
                    for byte in bytes {
                        let _ = write!(out, "{byte:02x}");
                    }
                    out.push(';');
                }
                Err(_) => {
                    let text = format!("{value:?}");
                    let _ = write!(out, "{}:O:{}:{text};", step.region.0, text.len());
                }
            },
        }
    }
    out
}

/// Single-pass `O(N)` index of every live command-created `input` inside one
/// `InstanceView` (including `input` elements inside `RegionKind::Children`
/// slot fills and on empty command-built surfaces where `drawn` is `None`),
/// supporting `O(log F)` lookups by `(machine_path, object)` or
/// `(engine_path, field_id)`.
#[derive(Debug, Default)]
struct CreatedFieldIndex {
    entries: Vec<LiveCreatedField>,
    by_object: SortedVecMap<(Vec<StepKey>, u64), usize>,
    by_field_id: SortedVecMap<(Vec<StepKey>, u64), usize>,
}

impl CreatedFieldIndex {
    fn build(plan: &Plan, view: &View, root_component: ComponentId, instance: Instance) -> Self {
        let mut entries = Vec::new();
        let mut by_object_raw: Vec<((Vec<StepKey>, u64), usize)> = Vec::new();
        let mut by_field_id_raw: Vec<((Vec<StepKey>, u64), usize)> = Vec::new();
        let Some(instance_view) = view.instances.iter().find(|one| one.instance == instance) else {
            return Self::default();
        };
        let mut semantic_cache: EncodedMap<ComponentId, ComponentSemanticTargets> = EncodedMap::new();
        let mut scratch = Vec::new();
        let mut push_entry = |machine_path: Vec<Step>,
                              engine_path: Vec<Step>,
                              component: ComponentId,
                              object: ObjectId,
                              ids: CreatedFieldIds| {
            let entry_idx = entries.len();
            by_object_raw.push(((step_keys(&machine_path), u64::from(object.0)), entry_idx));
            by_field_id_raw.push(((step_keys(&engine_path), ids.field), entry_idx));
            entries.push(LiveCreatedField { machine_path, engine_path, component, object, ids });
        };
        if let Some(state) = instance_view.state.as_ref() {
            collect_created_fields_in_state(plan, root_component, state, &mut semantic_cache, &mut scratch);
            for (object, ids) in scratch.drain(..) {
                push_entry(Vec::new(), Vec::new(), root_component, object, ids);
            }
        }
        struct NodeMeta<'a> {
            slot: Option<(ComponentId, Option<u32>)>,
            parent: Option<usize>,
            step: &'a Step,
        }
        let t = plan.tables();
        let mut nodes: Vec<Option<NodeMeta<'_>>> = Vec::with_capacity(instance_view.nested.len());
        let build_paths = |nodes: &[Option<NodeMeta<'_>>], idx: usize| -> (Vec<Step>, Vec<Step>) {
            let mut machine_rev = Vec::new();
            let mut cursor = Some(idx);
            while let Some(at) = cursor {
                let Some(Some(meta)) = nodes.get(at) else { break };
                machine_rev.push(meta.step.clone());
                cursor = meta.parent;
            }
            machine_rev.reverse();
            (machine_rev, Vec::new())
        };
        for nested in &instance_view.nested {
            let (parent_slot, parent_idx) = match nested.parent {
                None => (None, None),
                Some(idx) => match nodes.get(idx as usize).and_then(Option::as_ref) {
                    Some(meta) => (meta.slot, Some(idx as usize)),
                    None => {
                        nodes.push(None);
                        continue;
                    }
                },
            };
            let Some(region) = t.regions.get(nested.step.region.index()) else {
                nodes.push(None);
                continue;
            };
            let (component, my_slot) = if region.kind == RegionKind::Children {
                let Some((slot_comp, caller)) = parent_slot else {
                    nodes.push(None);
                    continue;
                };
                let next_slot = caller
                    .and_then(|c| nodes.get(c as usize).and_then(Option::as_ref))
                    .and_then(|meta| meta.slot);
                (slot_comp, next_slot)
            } else {
                let arm_pos = match nested.step.key {
                    Key::Arm(arm) => arm,
                    Key::Row(_) => 0,
                };
                let arm_row = region.arms.nth(arm_pos).and_then(|arm| t.arms.get(arm.index()));
                let component = arm_row.and_then(|arm| match arm.shows {
                    Shows::Component { component, .. } => Some(component),
                    Shows::Object(_) => None,
                });
                let Some(component) = component else {
                    nodes.push(None);
                    continue;
                };
                let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
                (component, next_slot)
            };
            let my_idx = nodes.len();
            nodes.push(Some(NodeMeta {
                slot: my_slot,
                parent: parent_idx,
                step: &nested.step,
            }));
            collect_created_fields_in_state(plan, component, &nested.state, &mut semantic_cache, &mut scratch);
            if !scratch.is_empty() {
                let (machine_path, engine_path) = build_paths(&nodes, my_idx);
                for (object, ids) in scratch.drain(..) {
                    push_entry(machine_path.clone(), engine_path.clone(), component, object, ids);
                }
            }
        }
        Self {
            entries,
            by_object: SortedVecMap::from_unsorted_vec(by_object_raw),
            by_field_id: SortedVecMap::from_unsorted_vec(by_field_id_raw),
        }
    }

    fn by_object(&self, machine_path: &[Step], object: ObjectId) -> Option<&LiveCreatedField> {
        let &idx = self.by_object.get(&(step_keys(machine_path), u64::from(object.0)))?;
        self.entries.get(idx).filter(|entry| entry.machine_path == machine_path)
    }

    fn by_field_id(&self, engine_path: &[Step], field_id: u64) -> Option<&LiveCreatedField> {
        let &idx = self.by_field_id.get(&(step_keys(engine_path), field_id))?;
        self.entries.get(idx).filter(|entry| entry.engine_path == engine_path)
    }
}

/// Finds the live command-created `input` whose `TextInput` has created id
/// `field_id` in the artboard at `artboard_steps` (including inside
/// `RegionKind::Children` slot fills and on empty command-built surfaces).
fn find_created_field_in(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    field_id: u64,
) -> Option<(Vec<Step>, ComponentId, ObjectId, CreatedFieldIds)> {
    let index = CreatedFieldIndex::build(plan, view, root_component, instance);
    let found = index.by_field_id(artboard_steps, field_id)?;
    Some((found.machine_path.clone(), found.component, found.object, found.ids))
}

const SCROLL_CONSTRAINT_CORE_TYPE: u16 = 521;

/// Finds a live command-created `<scroll>` element matching `created_id`
/// (either its viewport root or any inner object such as its `ScrollConstraint`),
/// verifying the element owns a `ScrollConstraint` (`kind == 521`) and returning
/// `(machine_path, component, viewport_object_id, scroll_constraint_created_id)`.
fn find_created_scroll_constraint(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    created_id: u64,
) -> Option<(Vec<Step>, ComponentId, ObjectId, u64)> {
    let instance_view = view.instances.iter().find(|one| one.instance == instance)?;
    if artboard_steps.is_empty()
        && let Some(state) = instance_view.state.as_ref()
        && let Some((object, constraint_id)) = created_scroll_in_state(plan, root_component, state, created_id)
    {
        return Some((Vec::new(), root_component, object, constraint_id));
    }
    let t = plan.tables();
    let mut nodes: Vec<Option<(ComponentId, Option<(ComponentId, Option<u32>)>, Vec<Step>)>> =
        Vec::with_capacity(instance_view.nested.len());
    for nested in &instance_view.nested {
        let parent_info = match nested.parent {
            None => Some((root_component, None, Vec::new())),
            Some(index) => nodes.get(index as usize).and_then(Clone::clone),
        };
        let Some((_parent_component, parent_slot, mut path)) = parent_info else {
            nodes.push(None);
            continue;
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (component, my_slot) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller.and_then(|c| nodes.get(c as usize).and_then(|n| n.as_ref()).and_then(|(_, s, _)| *s));
            (slot_comp, next_slot)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_row = region.arms.nth(arm_pos).and_then(|arm| t.arms.get(arm.index()));
            let component = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            });
            let Some(component) = component else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            (component, next_slot)
        };
        path.push(nested.step.clone());
        if path.starts_with(artboard_steps)
            && let Some((object, constraint_id)) = created_scroll_in_state(plan, component, &nested.state, created_id)
        {
            return Some((path, component, object, constraint_id));
        }
        nodes.push(Some((component, my_slot, path)));
    }
    None
}

fn created_scroll_in_state(
    plan: &Plan,
    component: ComponentId,
    state: &ComponentView,
    created_id: u64,
) -> Option<(ObjectId, u64)> {
    let t = plan.tables();
    let check_element = |base: u64, before: u64, objects: &[primer_plan::ElementObjectRow], offset: u64| -> Option<(ObjectId, u64)> {
        let len = u64::try_from(objects.len()).ok()?;
        let pos = offset.checked_sub(before)?;
        if pos >= len {
            return None;
        }
        let constraint_pos = objects.iter().position(|o| o.kind == SCROLL_CONSTRAINT_CORE_TYPE)?;
        let root_obj = objects.first().and_then(|o| o.object)?;
        let constraint_id = base.checked_add(before)?.checked_add(u64::try_from(constraint_pos).ok()?)?;
        Some((root_obj, constraint_id))
    };
    if let Some(base) = state.made_with
        && let Some(offset) = created_id.checked_sub(base)
        && offset < plan.instance_size(component)
    {
        for &element in plan.instance_content(component) {
            let before = plan.instance_place(element)?;
            let objects = t.element_objects_of(element)?;
            if let Some(found) = check_element(base, before, objects, offset) {
                return Some(found);
            }
        }
    }
    let regions = t.regions_of(component)?;
    for (k, region) in regions.iter().enumerate() {
        let Some(arm_pos) = state.showing.get(k).copied().flatten() else {
            continue;
        };
        let Some(base) = state.made.get(k).copied().flatten() else {
            continue;
        };
        let Some(arm) = region.arms.nth(arm_pos) else {
            continue;
        };
        let Some(offset) = created_id.checked_sub(base) else {
            continue;
        };
        if offset >= plan.content_size(arm) {
            continue;
        }
        for &element in plan.arm_content(arm) {
            let (_, before) = plan.element_place(element)?;
            let objects = t.element_objects_of(element)?;
            if let Some(found) = check_element(base, before, objects, offset) {
                return Some(found);
            }
        }
    }
    None
}

/// Finds the live command-created object `created_id` inside `instance`'s
/// `InstanceView` beneath `artboard_steps` (the machine path of the artboard
/// the engine reported the press from), returning its full machine path,
/// owning component, and plan `ObjectId`.
fn find_created_object(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    created_id: u64,
) -> Option<(Vec<Step>, ComponentId, ObjectId)> {
    find_created_object_inner(plan, view, root_component, instance, artboard_steps, created_id, false)
}

fn find_created_object_inner(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    created_id: u64,
    fallback_element_root: bool,
) -> Option<(Vec<Step>, ComponentId, ObjectId)> {
    let instance_view = view.instances.iter().find(|one| one.instance == instance)?;
    if artboard_steps.is_empty()
        && let Some(state) = instance_view.state.as_ref()
        && let Some(object) = created_object_in_state(plan, root_component, state, created_id, fallback_element_root)
    {
        return Some((Vec::new(), root_component, object));
    }
    let t = plan.tables();
    let mut nodes: Vec<Option<(ComponentId, Option<(ComponentId, Option<u32>)>, Vec<Step>)>> =
        Vec::with_capacity(instance_view.nested.len());
    for nested in &instance_view.nested {
        let parent_info = match nested.parent {
            None => Some((root_component, None, Vec::new())),
            Some(index) => nodes.get(index as usize).and_then(Clone::clone),
        };
        let Some((_parent_component, parent_slot, mut path)) = parent_info else {
            nodes.push(None);
            continue;
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (component, my_slot) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller.and_then(|c| nodes.get(c as usize).and_then(|n| n.as_ref()).and_then(|(_, s, _)| *s));
            (slot_comp, next_slot)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_row = region.arms.nth(arm_pos).and_then(|arm| t.arms.get(arm.index()));
            let component = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            });
            let Some(component) = component else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            (component, next_slot)
        };
        path.push(nested.step.clone());
        if path.starts_with(artboard_steps)
            && let Some(object) = created_object_in_state(plan, component, &nested.state, created_id, fallback_element_root)
        {
            return Some((path, component, object));
        }
        nodes.push(Some((component, my_slot, path)));
    }
    None
}

/// Resolves `created_id` within one component instance's live created
/// content (`state.made_with` and each showing created arm in `state.made`).
fn created_object_in_state(
    plan: &Plan,
    component: ComponentId,
    state: &ComponentView,
    created_id: u64,
    fallback_element_root: bool,
) -> Option<ObjectId> {
    let t = plan.tables();
    if let Some(base) = state.made_with
        && let Some(offset) = created_id.checked_sub(base)
        && offset < plan.instance_size(component)
    {
        for &element in plan.instance_content(component) {
            let before = plan.instance_place(element)?;
            let objects = t.element_objects_of(element)?;
            let len = u64::try_from(objects.len()).ok()?;
            if let Some(pos) = offset.checked_sub(before)
                && pos < len
            {
                let pos = usize::try_from(pos).ok()?;
                return objects
                    .get(pos)?
                    .object
                    .or_else(|| fallback_element_root.then(|| objects.first().and_then(|o| o.object)).flatten());
            }
        }
    }
    let regions = t.regions_of(component)?;
    for (k, region) in regions.iter().enumerate() {
        let Some(arm_pos) = state.showing.get(k).copied().flatten() else {
            continue;
        };
        let Some(base) = state.made.get(k).copied().flatten() else {
            continue;
        };
        let Some(arm) = region.arms.nth(arm_pos) else {
            continue;
        };
        let Some(offset) = created_id.checked_sub(base) else {
            continue;
        };
        if offset >= plan.content_size(arm) {
            continue;
        }
        for &element in plan.arm_content(arm) {
            let (_, before) = plan.element_place(element)?;
            let objects = t.element_objects_of(element)?;
            let len = u64::try_from(objects.len()).ok()?;
            if let Some(pos) = offset.checked_sub(before)
                && pos < len
            {
                let pos = usize::try_from(pos).ok()?;
                return objects
                    .get(pos)?
                    .object
                    .or_else(|| fallback_element_root.then(|| objects.first().and_then(|o| o.object)).flatten());
            }
        }
    }
    None
}

/// The `engine_events` row of `component` whose event is named `event`:
/// at most one, as the compiler names each event for its object.
fn engine_event(t: &Tables, component: ComponentId, event: &str) -> Option<EngineEventId> {
    let rows = t.components.get(component.index())?.engine_events;
    (0..rows.len).filter_map(|at| rows.nth(at)).find(|id| t.engine_events.get(id.index()).is_some_and(|row| t.string(row.event) == Some(event)))
}

/// Which half of a row's step ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Half {
    /// The row arrived ([`Phase::Entering`] played to its end).
    Entered,
    /// The row left ([`Phase::Exiting`] played to its end).
    Exited,
}

/// A half of a step that ended, by the instance whose row it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HalfDone {
    pub instance: Instance,
    pub half: Half,
}

/// One island of a presented instance, as a host places the platform's
/// control: the path from the page to the artboard its box is in, the
/// page's row first, the box, the engine's text input inside it (or the box
/// itself for non-input controls), the text that shows its placeholder when it
/// has one, its `input` keyboard kind (0 for non-input controls), and its
/// `control_kind` (0 Input, 1 Button, 2 Toggle, 3 Slider, 4 Select).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Island {
    pub path: Vec<Segment>,
    pub r#box: SceneTarget,
    pub field: SceneTarget,
    pub placeholder: Option<SceneTarget>,
    pub kind: u8,
    pub control_kind: u8,
    pub autofocus: bool,
    pub autocomplete: u8,
    pub return_key: u8,
}

/// One `input` with `appearance="custom"` drawn by the engine (excluded from
/// platform `islands`, exposed via `drawn_fields`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawnField {
    pub path: Vec<Segment>,
    pub r#box: SceneTarget,
    pub field: SceneTarget,
    pub placeholder: Option<SceneTarget>,
    pub kind: u8,
    pub autofocus: bool,
    pub autocomplete: u8,
    pub return_key: u8,
}

/// One live `option` of a `select` control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandOption {
    pub value: String,
    pub label: String,
    pub disabled: bool,
}

/// Live evaluated state of a control (`input`, `button`, `toggle`, `slider`, `select`).
#[derive(Debug, Clone, PartialEq)]
pub struct IslandState {
    pub control_kind: u8,
    pub disabled: bool,
    pub checked: bool,
    pub slider_value: f64,
    pub slider_min: f64,
    pub slider_max: f64,
    pub slider_step: Option<f64>,
    pub label: String,
    pub placeholder: String,
    pub select_value: String,
    pub options: Vec<IslandOption>,
    /// Declarative desired focus state (`focus=<boolean>`), or `None` when unbound.
    pub focus_desired: Option<bool>,
}

/// A live platform island paired with its component/machine coordinates and
/// live evaluated [`IslandState`].
#[derive(Debug, Clone, PartialEq)]
pub struct LocatedIsland {
    pub island: Island,
    pub component: ComponentId,
    pub machine_path: Vec<Step>,
    pub object: ObjectId,
    pub state: IslandState,
}

/// Reads the last written value for binding key `key` on `object` of `component`
/// in `state`.
fn written_binding<'a>(t: &Tables, component: ComponentId, state: &'a ComponentView, object: ObjectId, key: &str) -> Option<&'a Value> {
    let bindings = t.bindings_of(component)?;
    bindings.iter().enumerate().find_map(|(idx, row)| {
        (row.object == object && t.string(row.key) == Some(key))
            .then(|| state.written.get(idx).and_then(Option::as_ref))
            .flatten()
    })
}

/// Finds `(component, state, nested_idx)` for `machine_path` inside `instance`'s `InstanceView`.
fn component_state_at<'a>(
    plan: &Plan,
    view: &'a View,
    root_component: ComponentId,
    instance: Instance,
    machine_path: &[Step],
) -> Option<(ComponentId, &'a ComponentView, Option<usize>)> {
    let instance_view = view.instances.iter().find(|one| one.instance == instance)?;
    if machine_path.is_empty() {
        return Some((root_component, instance_view.state.as_ref()?, None));
    }
    let t = plan.tables();
    let mut nodes: Vec<Option<(ComponentId, Option<(ComponentId, Option<u32>)>, Vec<Step>)>> =
        Vec::with_capacity(instance_view.nested.len());
    for (idx, nested) in instance_view.nested.iter().enumerate() {
        let parent_info = match nested.parent {
            None => Some((root_component, None, Vec::new())),
            Some(p) => nodes.get(p as usize).and_then(Clone::clone),
        };
        let Some((_p_comp, parent_slot, mut path)) = parent_info else {
            nodes.push(None);
            continue;
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (component, my_slot) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller
                .and_then(|c| nodes.get(c as usize).and_then(Option::as_ref))
                .and_then(|(_, slot, _)| *slot);
            (slot_comp, next_slot)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_row = region.arms.nth(arm_pos).and_then(|arm| t.arms.get(arm.index()));
            let Some(component) = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            }) else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            (component, next_slot)
        };
        path.push(nested.step.clone());
        if path == machine_path {
            return Some((component, &nested.state, Some(idx)));
        }
        nodes.push(Some((component, my_slot, path)));
    }
    None
}

/// Evaluates the live [`IslandState`] of a control at `(machine_path, object)`.
pub fn live_control_state(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    machine_path: &[Step],
    object: ObjectId,
) -> Option<IslandState> {
    let t = plan.tables();
    let (component, state, node_idx) = component_state_at(plan, view, root_component, instance, machine_path)?;
    let row = t.islands.iter().find(|r| r.component == component && r.object == object)?;
    let read_bool = |key: &str| matches!(written_binding(t, component, state, object, key), Some(Value::Bool(true)));
    let read_num = |key: &str| match written_binding(t, component, state, object, key) {
        Some(Value::Number(n)) => Some(n.get()),
        _ => None,
    };
    let read_text = |key: &str| match written_binding(t, component, state, object, key) {
        Some(Value::Text(s)) => s.clone(),
        _ => String::new(),
    };
    let disabled = read_bool(words::CONTROL_DISABLED) || read_bool(primer_plan::DISABLED_KEY);
    let checked = read_bool(words::CONTROL_CHECKED);
    let (slider_value, slider_min, slider_max, slider_step) = if row.control_kind == IslandRow::CONTROL_SLIDER {
        (
            read_num(words::CONTROL_VALUE).unwrap_or(0.0),
            read_num(words::CONTROL_MIN).unwrap_or(0.0),
            read_num(words::CONTROL_MAX).unwrap_or(100.0),
            read_num(words::CONTROL_STEP),
        )
    } else {
        (0.0, 0.0, 100.0, None)
    };
    let label = read_text(words::CONTROL_LABEL);
    let placeholder = read_text(words::CONTROL_PLACEHOLDER);
    let select_value = if row.control_kind == IslandRow::CONTROL_SELECT {
        read_text(words::CONTROL_VALUE)
    } else {
        String::new()
    };
    let options = if row.control_kind == IslandRow::CONTROL_SELECT {
        let mut opts = Vec::new();
        if let Some(instance_view) = view.instances.iter().find(|one| one.instance == instance) {
            collect_live_select_options(plan, instance_view, component, state, node_idx, Some(object), &mut opts);
        }
        opts
    } else {
        Vec::new()
    };
    let focus_desired = match written_binding(t, component, state, object, primer_plan::FOCUS_KEY) {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    };
    Some(IslandState {
        control_kind: row.control_kind,
        disabled,
        checked,
        slider_value,
        slider_min,
        slider_max,
        slider_step,
        label,
        placeholder,
        select_value,
        options,
        focus_desired,
    })
}

/// Finds the `ElementId` whose first object is `object` in `component`, plus any
/// secondary `content_object` (e.g. `__select_menu`) belonging to that element.
fn select_holder_objects(plan: &Plan, component: ComponentId, select_obj: ObjectId) -> (Option<primer_plan::ElementId>, Vec<ObjectId>) {
    let t = plan.tables();
    let mut holders = vec![select_obj];
    let Some((el_id, _)) = plan.made_object(component, select_obj) else {
        return (None, holders);
    };
    if let Some(objs) = t.element_objects_of(el_id) {
        for o in objs.iter().skip(1) {
            if let Some(oid) = o.object {
                holders.push(oid);
            }
        }
    }
    (Some(el_id), holders)
}

/// Collects live `option` values/labels/disabled states under a `select` (when
/// `only_under_select == Some(select_obj)`) or within a `for`-row option component
/// (when `only_under_select == None`).
fn collect_live_select_options(
    plan: &Plan,
    instance_view: &InstanceView,
    component: ComponentId,
    state: &ComponentView,
    node_idx: Option<usize>,
    only_under_select: Option<ObjectId>,
    out: &mut Vec<IslandOption>,
) {
    let t = plan.tables();
    let (select_el, holder_objs) = match only_under_select {
        Some(sel) => select_holder_objects(plan, component, sel),
        None => (None, Vec::new()),
    };
    let under_select = |at: &ElementAt| -> bool {
        match (only_under_select, select_el) {
            (None, _) => true,
            (Some(_), Some(sel_el)) => match at {
                ElementAt::Under { element, .. } => *element == sel_el,
                ElementAt::Arm(arm) => {
                    t.arms.get(arm.index()).and_then(|a| t.regions.get(a.region.index())).is_some_and(|r| holder_objs.contains(&r.object))
                }
                ElementAt::Instance { holder, .. } => holder_objs.contains(holder),
            },
            _ => false,
        }
    };
    let push_option = |obj: ObjectId, out: &mut Vec<IslandOption>| {
        if let Some(Value::Text(val)) = written_binding(t, component, state, obj, words::CONTROL_OPTION_VALUE) {
            let label = match written_binding(t, component, state, obj, words::CONTROL_OPTION_LABEL) {
                Some(Value::Text(s)) => s.clone(),
                _ => String::new(),
            };
            let disabled = matches!(written_binding(t, component, state, obj, words::CONTROL_OPTION_DISABLED), Some(Value::Bool(true)));
            out.push(IslandOption { value: val.clone(), label, disabled });
        }
    };
    // 1. Direct instance elements (and arm elements when `select` sits inside an
    // `if`/`match` arm) that are `option`s under this select.
    if state.made_with.is_some() {
        for &el_id in plan.instance_content(component) {
            if let Some(el_row) = t.elements.get(el_id.index())
                && under_select(&el_row.at)
                && let Some(objs) = t.element_objects_of(el_id)
                && let Some(oid) = objs.first().and_then(|o| o.object)
            {
                push_option(oid, out);
            }
        }
    }
    if let Some(sel_el) = select_el
        && let Some((arm, _)) = plan.element_place(sel_el)
        && let Some(arm_row) = t.arms.get(arm.index())
        && let Some(comp_row) = t.components.get(component.index())
        && let Some(k) = arm_row.region.0.checked_sub(comp_row.regions.start).map(|n| n as usize)
        && let Some(region_row) = t.regions.get(arm_row.region.index())
        && let Some(arm_pos) = arm.0.checked_sub(region_row.arms.start)
        && state.showing.get(k).copied().flatten() == Some(arm_pos)
    {
        for &el_id in plan.arm_content(arm) {
            if let Some(el_row) = t.elements.get(el_id.index())
                && under_select(&el_row.at)
                && let Some(objs) = t.element_objects_of(el_id)
                && let Some(oid) = objs.first().and_then(|o| o.object)
            {
                push_option(oid, out);
            }
        }
    }
    // 2. Showing `if`/`match` arms and mounted `for` row components under this select.
    if let Some(regions) = t.regions_of(component)
        && let Some(comp_row) = t.components.get(component.index())
    {
        for (k, region) in regions.iter().enumerate() {
            if only_under_select.is_some() && !holder_objs.contains(&region.object) {
                continue;
            }
            let Ok(k_u32) = u32::try_from(k) else { continue };
            let region_id = RegionId(comp_row.regions.start.saturating_add(k_u32));
            match region.kind {
                RegionKind::For => {
                    let parent_match = node_idx.and_then(|i| u32::try_from(i).ok());
                    for (child_idx, nested) in instance_view.nested.iter().enumerate() {
                        if nested.parent == parent_match && nested.step.region == region_id {
                            let arm_row = region.arms.nth(0).and_then(|arm| t.arms.get(arm.index()));
                            if let Some(Shows::Component { component: row_comp, .. }) = arm_row.map(|a| a.shows) {
                                collect_live_select_options(plan, instance_view, row_comp, &nested.state, Some(child_idx), None, out);
                            }
                        }
                    }
                }
                RegionKind::If | RegionKind::Match => {
                    let Some(arm_pos) = state.showing.get(k).copied().flatten() else {
                        continue;
                    };
                    let Some(arm) = region.arms.nth(arm_pos) else {
                        continue;
                    };
                    for &el_id in plan.arm_content(arm) {
                        if let Some(objs) = t.element_objects_of(el_id)
                            && let Some(oid) = objs.first().and_then(|o| o.object)
                        {
                            push_option(oid, out);
                        }
                    }
                }
                RegionKind::Use | RegionKind::Children | RegionKind::Hidden => {}
            }
        }
    }
}

/// If `(component, object)` at `path` is a live `option` element, resolves its
/// enclosing `select` `(select_path, select_comp, select_obj)` and this option's
/// `(value, disabled)`.
fn find_option_tap(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    path: &[Step],
    component: ComponentId,
    object: ObjectId,
) -> Option<(Vec<Step>, ComponentId, ObjectId, String, bool)> {
    let t = plan.tables();
    let (_, state, node_idx) = component_state_at(plan, view, root_component, instance, path)?;
    let Value::Text(opt_value) = written_binding(t, component, state, object, words::CONTROL_OPTION_VALUE)? else {
        return None;
    };
    let opt_disabled = matches!(written_binding(t, component, state, object, words::CONTROL_OPTION_DISABLED), Some(Value::Bool(true)));
    // Direct or `if`/`match` option in the same component as its `select`:
    if let Some(sel) = find_enclosing_select_in_component(plan, component, object) {
        return Some((path.to_vec(), component, sel, opt_value.clone(), opt_disabled));
    }
    // Option inside a `for` row component mounted inside a parent component's `select`:
    if let Some(idx) = node_idx
        && let Some(instance_view) = view.instances.iter().find(|one| one.instance == instance)
        && let Some(nested) = instance_view.nested.get(idx)
    {
        let parent_path = path.get(..path.len().saturating_sub(1)).unwrap_or(&[]);
        let (parent_comp, _, _) = component_state_at(plan, view, root_component, instance, parent_path)?;
        let region_obj = t.regions.get(nested.step.region.index())?.object;
        if let Some(sel) = find_select_owning_holder(plan, parent_comp, region_obj) {
            return Some((parent_path.to_vec(), parent_comp, sel, opt_value.clone(), opt_disabled));
        }
    }
    None
}

fn find_select_owning_holder(plan: &Plan, component: ComponentId, holder_obj: ObjectId) -> Option<ObjectId> {
    let t = plan.tables();
    for island in &t.islands {
        if island.component == component && island.control_kind == IslandRow::CONTROL_SELECT {
            let (_, holders) = select_holder_objects(plan, component, island.object);
            if holders.contains(&holder_obj) {
                return Some(island.object);
            }
        }
    }
    None
}

fn find_enclosing_select_in_component(plan: &Plan, component: ComponentId, option_obj: ObjectId) -> Option<ObjectId> {
    let t = plan.tables();
    let (opt_el_id, _) = plan.made_object(component, option_obj)?;
    let opt_at = t.elements.get(opt_el_id.index())?.at;
    for island in &t.islands {
        if island.component == component && island.control_kind == IslandRow::CONTROL_SELECT {
            let (sel_el, holders) = select_holder_objects(plan, component, island.object);
            let matches = match opt_at {
                ElementAt::Under { element, .. } => sel_el == Some(element),
                ElementAt::Arm(arm) => t.arms.get(arm.index()).and_then(|a| t.regions.get(a.region.index())).is_some_and(|r| holders.contains(&r.object)),
                ElementAt::Instance { holder, .. } => holders.contains(&holder),
            };
            if matches {
                return Some(island.object);
            }
        }
    }
    None
}

/// If `created_id` is a `select` box or its `__select_trigger` child, returns
/// `(engine_path, machine_path, select_object, menu_css_created_id, disabled)`
/// so a session can toggle the engine dropdown menu (`displayPropertyKey`) open/closed.
#[allow(clippy::too_many_arguments)]
pub fn select_menu_for_press(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    path: &[Segment],
    created_id: u64,
) -> Option<(Vec<Step>, Vec<Step>, ObjectId, u64, bool)> {
    if !path.is_empty() {
        return None;
    }
    let (engine_path, machine_path, _component, object, menu_css_id) =
        find_select_trigger_menu(plan, view, root_component, instance, &[], created_id)?;
    let state = live_control_state(plan, view, root_component, instance, &machine_path, object)?;
    Some((engine_path, machine_path, object, menu_css_id, state.disabled))
}

/// Resolves the live `__select_menu` `LayoutCssStyle` created id for a `select`
/// at logical coordinates `(instance, machine_path, select_object)`. Returns
/// `None` if the component or `select` is no longer live (e.g. its `if` arm hid).
pub fn select_menu_css_id_at(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    machine_path: &[Step],
    select_object: ObjectId,
) -> Option<u64> {
    let (component, state, _) = component_state_at(plan, view, root_component, instance, machine_path)?;
    select_menu_css_id(plan, component, state, select_object)
}

/// Key identifying a live `select` element for dynamic trigger-label sync
/// (when a `select` holds `for`-generated `option` children).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SelectDisplayKey(SelectDisplayKeyInner);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum SelectDisplayKeyInner {
    /// Command-created `select` root box id (fresh on every `if`/`match` remount).
    Created(u64),
    /// File-route `select` by `(machine_path, object)`.
    File(Vec<StepKey>, ObjectId),
}

/// Monomorphization-collapsed cache for [`sync_dynamic_select_displays_cached`].
#[derive(Clone, Debug, Default)]
pub struct SelectDisplayCache(CompactMap<u64, SortedVecMap<SelectDisplayKey, (String, String)>>);

impl SelectDisplayCache {
    pub const fn new() -> Self {
        Self(CompactMap::new())
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn remove_instance(&mut self, instance: u64) {
        self.0.remove(&instance);
    }

    pub fn retain_instances(&mut self, mut keep: impl FnMut(u64) -> bool) {
        self.0.retain(|&inst, _| keep(inst));
    }
}

fn push_select_display_writes(
    t: &Tables,
    component: ComponentId,
    object: ObjectId,
    select_el: Option<primer_plan::ElementId>,
    box_id: Option<u64>,
    machine_path: &[Step],
    engine_path: &[Step],
    wanted: &str,
    writes: &mut Vec<Write>,
) {
    let Some(comp_row) = t.components.get(component.index()) else {
        return;
    };
    let Some(bindings) = t.bindings_of(component) else {
        return;
    };
    let Some(offset) = bindings
        .iter()
        .position(|b| b.object == object && t.string(b.key) == Some(words::CONTROL_SELECT_DISPLAY))
    else {
        return;
    };
    let Ok(offset_u32) = u32::try_from(offset) else {
        return;
    };
    let binding_id = primer_plan::BindingId(comp_row.bindings.start.saturating_add(offset_u32));
    let targets = t.binding_targets_of(binding_id);
    if !targets.is_empty() {
        if let (Some(sel_el), Some(base_id)) = (select_el, box_id) {
            for target in targets {
                if target.element == sel_el
                    && let Some(target_id) = base_id.checked_add(u64::from(target.position))
                {
                    writes.push(Write::SetId {
                        at: engine_path.to_vec(),
                        id: target_id,
                        property: target.property,
                        value: nux_machine::CommandValue::Text(wanted.to_owned()),
                    });
                }
            }
        }
    } else if let Some(b_row) = bindings.get(offset) {
        writes.push(Write::Set {
            at: machine_path.to_vec(),
            object,
            key: b_row.key,
            value: Value::text(wanted.to_owned()),
        });
    }
}

/// Companion to [`sync_dynamic_select_displays`] using [`SelectDisplayCache`]
/// so internal callers avoid monomorphizing `BTreeMap<(u64, SelectDisplayKey), _>`
/// and `BTreeSet<SelectDisplayKey>` while preserving O(S log S) batch sync.
pub fn sync_dynamic_select_displays_cached(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    cache: &mut SelectDisplayCache,
) -> Vec<Write> {
    let t = plan.tables();
    if !t.islands.iter().any(|r| r.control_kind == IslandRow::CONTROL_SELECT) {
        cache.0.remove(&instance.0);
        return Vec::new();
    }
    let Some(instance_view) = view.instances.iter().find(|one| one.instance == instance) else {
        cache.0.remove(&instance.0);
        return Vec::new();
    };
    let prev_for_instance = cache.0.get(&instance.0);
    let mut writes = Vec::new();
    let mut next_entries: Vec<(SelectDisplayKey, (String, String))> = Vec::new();
    let _ = visit_component_states(plan, root_component, instance_view, |component, machine_path, engine_path, state| {
        for row in t.islands.iter().filter(|r| r.component == component && r.control_kind == IslandRow::CONTROL_SELECT) {
            let (select_el, holder_objs) = select_holder_objects(plan, component, row.object);
            let has_for_options = t
                .regions_of(component)
                .is_some_and(|regions| regions.iter().any(|r| r.kind == RegionKind::For && holder_objs.contains(&r.object)));
            if !has_for_options {
                continue;
            }
            let Some(ctrl_state) = live_control_state(plan, view, root_component, instance, machine_path, row.object) else {
                continue;
            };
            let wanted = ctrl_state
                .options
                .iter()
                .find(|opt| opt.value == ctrl_state.select_value)
                .map(|opt| opt.label.as_str())
                .unwrap_or(ctrl_state.placeholder.as_str());
            let machine_written = match written_binding(t, component, state, row.object, words::CONTROL_SELECT_DISPLAY) {
                Some(Value::Text(s)) => s.as_str(),
                _ => "",
            };
            let box_id = created_box_id_in_state(plan, component, state, row.object);
            let key = match box_id {
                Some(id) => SelectDisplayKey(SelectDisplayKeyInner::Created(id)),
                None => SelectDisplayKey(SelectDisplayKeyInner::File(step_keys(machine_path), row.object)),
            };
            let currently_shown = match prev_for_instance.and_then(|map| map.get(&key)) {
                None => machine_written.to_owned(),
                Some((prev_machine, prev_shown)) => {
                    if prev_machine != machine_written {
                        machine_written.to_owned()
                    } else {
                        prev_shown.clone()
                    }
                }
            };
            next_entries.push((key, (machine_written.to_owned(), wanted.to_owned())));
            if wanted == currently_shown {
                continue;
            }
            push_select_display_writes(
                t,
                component,
                row.object,
                select_el,
                box_id,
                machine_path,
                engine_path,
                wanted,
                &mut writes,
            );
        }
        Ok(())
    });
    if next_entries.is_empty() {
        cache.0.remove(&instance.0);
    } else {
        cache.0.insert(instance.0, SortedVecMap::from_unsorted_vec(next_entries));
    }
    writes
}

/// Computes `Write::SetId` / `Write::Set` updates for any live `select` in
/// `instance` that holds `for`-generated `option` children, keeping its engine
/// trigger text run and semantic value synchronized with the chosen `for`
/// option's label (or `placeholder` when unmatched).
pub fn sync_dynamic_select_displays(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    synced: &mut std::collections::BTreeMap<(u64, SelectDisplayKey), (String, String)>,
) -> Vec<Write> {
    let t = plan.tables();
    if !t.islands.iter().any(|r| r.control_kind == IslandRow::CONTROL_SELECT) {
        synced.retain(|(inst, _), _| *inst != instance.0);
        return Vec::new();
    }
    let Some(instance_view) = view.instances.iter().find(|one| one.instance == instance) else {
        synced.retain(|(inst, _), _| *inst != instance.0);
        return Vec::new();
    };
    let mut writes = Vec::new();
    let mut live_keys = Vec::new();
    let _ = visit_component_states(plan, root_component, instance_view, |component, machine_path, engine_path, state| {
        for row in t.islands.iter().filter(|r| r.component == component && r.control_kind == IslandRow::CONTROL_SELECT) {
            let (select_el, holder_objs) = select_holder_objects(plan, component, row.object);
            let has_for_options = t
                .regions_of(component)
                .is_some_and(|regions| regions.iter().any(|r| r.kind == RegionKind::For && holder_objs.contains(&r.object)));
            if !has_for_options {
                continue;
            }
            let Some(ctrl_state) = live_control_state(plan, view, root_component, instance, machine_path, row.object) else {
                continue;
            };
            let wanted = ctrl_state
                .options
                .iter()
                .find(|opt| opt.value == ctrl_state.select_value)
                .map(|opt| opt.label.as_str())
                .unwrap_or(ctrl_state.placeholder.as_str());
            let machine_written = match written_binding(t, component, state, row.object, words::CONTROL_SELECT_DISPLAY) {
                Some(Value::Text(s)) => s.as_str(),
                _ => "",
            };
            let box_id = created_box_id_in_state(plan, component, state, row.object);
            let key = match box_id {
                Some(id) => SelectDisplayKey(SelectDisplayKeyInner::Created(id)),
                None => SelectDisplayKey(SelectDisplayKeyInner::File(step_keys(machine_path), row.object)),
            };
            live_keys.push(key.clone());
            let currently_shown = match synced.get(&(instance.0, key.clone())) {
                None => machine_written.to_owned(),
                Some((prev_machine, prev_shown)) => {
                    if prev_machine != machine_written {
                        machine_written.to_owned()
                    } else {
                        prev_shown.clone()
                    }
                }
            };
            synced.insert((instance.0, key), (machine_written.to_owned(), wanted.to_owned()));
            if wanted == currently_shown {
                continue;
            }
            push_select_display_writes(
                t,
                component,
                row.object,
                select_el,
                box_id,
                machine_path,
                engine_path,
                wanted,
                &mut writes,
            );
        }
        Ok(())
    });
    let live_keys = primer_plan::compact_map::SortedVecSet::from_unsorted_vec(live_keys);
    synced.retain(|(inst, key), _| *inst != instance.0 || live_keys.contains(key));
    writes
}

/// Finds the `__select_menu` `LayoutCssStyle` created id for a live `select`
/// `(component, select_object)` in `state`.
pub fn select_menu_css_id(plan: &Plan, component: ComponentId, state: &ComponentView, select_object: ObjectId) -> Option<u64> {
    let t = plan.tables();
    let find_in = |el_id: primer_plan::ElementId, base: u64, before: u64| -> Option<u64> {
        let el_row = t.elements.get(el_id.index())?;
        let objs = t.element_objects_of(el_id)?;
        if objs.first()?.object != Some(select_object) {
            return None;
        }
        // Find the `LayoutComponentBase` named `"__select_menu"`, then its child `LayoutCssStyleBase`.
        let menu_pos = objs.iter().enumerate().position(|(idx, _)| {
            u32::try_from(idx)
                .ok()
                .and_then(|i| el_row.objects.start.checked_add(i))
                .and_then(|obj_idx| t.constants_of(obj_idx))
                .is_some_and(|cs| {
                    cs.iter().any(|c| {
                        c.property == COMPONENT_NAME_PROPERTY_KEY
                            && matches!(c.value, EngineValue::Text(s) if t.string(s) == Some("__select_menu"))
                    })
                })
        })?;
        let menu_pos_u32 = u32::try_from(menu_pos).ok()?;
        let css_pos = objs.iter().position(|o| o.kind == LAYOUT_CSS_STYLE_KIND && o.parent == Some(menu_pos_u32))?;
        base.checked_add(before)?.checked_add(u64::try_from(css_pos).ok()?)
    };
    if let Some(base) = state.made_with {
        for &el_id in plan.instance_content(component) {
            if let Some(before) = plan.instance_place(el_id)
                && let Some(id) = find_in(el_id, base, before)
            {
                return Some(id);
            }
        }
    }
    if let Some(regions) = t.regions_of(component) {
        for (k, region) in regions.iter().enumerate() {
            let Some(arm_pos) = state.showing.get(k).copied().flatten() else { continue };
            let Some(base) = state.made.get(k).copied().flatten() else { continue };
            let Some(arm) = region.arms.nth(arm_pos) else { continue };
            for &el_id in plan.arm_content(arm) {
                if let Some((_, before)) = plan.element_place(el_id)
                    && let Some(id) = find_in(el_id, base, before)
                {
                    return Some(id);
                }
            }
        }
    }
    None
}

fn find_select_trigger_menu(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    artboard_steps: &[Step],
    created_id: u64,
) -> Option<(Vec<Step>, Vec<Step>, ComponentId, ObjectId, u64)> {
    let t = plan.tables();
    let check_state = |comp: ComponentId, state: &ComponentView| -> Option<(ObjectId, u64)> {
        let match_el = |el_id: primer_plan::ElementId, base: u64, before: u64| -> Option<(ObjectId, u64)> {
            let el_row = t.elements.get(el_id.index())?;
            let objs = t.element_objects_of(el_id)?;
            let obj = objs.first()?.object?;
            let is_select = t.islands.iter().any(|r| r.component == comp && r.object == obj && r.control_kind == IslandRow::CONTROL_SELECT);
            if !is_select {
                return None;
            }
            let offset = created_id.checked_sub(base)?.checked_sub(before)?;
            let pos = usize::try_from(offset).ok()?;
            if pos >= objs.len() {
                return None;
            }
            let is_trigger = pos == 0
                || u32::try_from(pos)
                    .ok()
                    .and_then(|i| el_row.objects.start.checked_add(i))
                    .and_then(|obj_idx| t.constants_of(obj_idx))
                    .is_some_and(|cs| {
                        cs.iter().any(|c| {
                            c.property == COMPONENT_NAME_PROPERTY_KEY
                                && matches!(c.value, EngineValue::Text(s) if t.string(s) == Some("__select_trigger"))
                        })
                    });
            if !is_trigger {
                return None;
            }
            let menu_css = select_menu_css_id(plan, comp, state, obj)?;
            Some((obj, menu_css))
        };
        if let Some(base) = state.made_with {
            for &el_id in plan.instance_content(comp) {
                if let Some(before) = plan.instance_place(el_id)
                    && let Some(hit) = match_el(el_id, base, before)
                {
                    return Some(hit);
                }
            }
        }
        if let Some(regions) = t.regions_of(comp) {
            for (k, region) in regions.iter().enumerate() {
                let Some(arm_pos) = state.showing.get(k).copied().flatten() else { continue };
                let Some(base) = state.made.get(k).copied().flatten() else { continue };
                let Some(arm) = region.arms.nth(arm_pos) else { continue };
                for &el_id in plan.arm_content(arm) {
                    if let Some((_, before)) = plan.element_place(el_id)
                        && let Some(hit) = match_el(el_id, base, before)
                    {
                        return Some(hit);
                    }
                }
            }
        }
        None
    };
    let instance_view = view.instances.iter().find(|one| one.instance == instance)?;
    let mut found = None;
    let _ = visit_component_states(plan, root_component, instance_view, |comp, machine_path, engine_path, state| {
        if found.is_none()
            && engine_path == artboard_steps
            && let Some((obj, menu_css)) = check_state(comp, state)
        {
            found = Some((engine_path.to_vec(), machine_path.to_vec(), comp, obj, menu_css));
        }
        Ok(())
    });
    found
}

/// Resolves the live box `created_id` of `object` in `state` (for non-input
/// platform controls such as `button`, `toggle`, `slider`, `select`).
fn created_box_id_in_state(plan: &Plan, component: ComponentId, state: &ComponentView, object: ObjectId) -> Option<u64> {
    let t = plan.tables();
    if let Some(base) = state.made_with {
        for &el_id in plan.instance_content(component) {
            if let Some(objs) = t.element_objects_of(el_id)
                && objs.first().and_then(|o| o.object) == Some(object)
            {
                return base.checked_add(plan.instance_place(el_id)?);
            }
        }
    }
    if let Some(regions) = t.regions_of(component) {
        for (k, region) in regions.iter().enumerate() {
            let Some(arm_pos) = state.showing.get(k).copied().flatten() else { continue };
            let Some(base) = state.made.get(k).copied().flatten() else { continue };
            let Some(arm) = region.arms.nth(arm_pos) else { continue };
            for &el_id in plan.arm_content(arm) {
                if let Some(objs) = t.element_objects_of(el_id)
                    && objs.first().and_then(|o| o.object) == Some(object)
                {
                    let (_, before) = plan.element_place(el_id)?;
                    return base.checked_add(before);
                }
            }
        }
    }
    None
}

/// Collects live non-`input` platform islands (`button`, `toggle`, `slider`, `select`
/// with `appearance="platform"`) for `instance`.
fn collect_platform_control_islands(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    out: &mut Vec<LocatedIsland>,
) -> Result<(), Uncarried> {
    let t = plan.tables();
    if !t.islands.iter().any(|r| r.control_kind != IslandRow::CONTROL_INPUT && r.is_platform()) {
        return Ok(());
    }
    let Some(instance_view) = view.instances.iter().find(|one| one.instance == instance) else {
        return Ok(());
    };
    let mut visit = |component: ComponentId, machine_path: &[Step], _engine_path: &[Step], state: &ComponentView| -> Result<(), Uncarried> {
        for row in t.islands.iter().filter(|r| r.component == component && r.control_kind != IslandRow::CONTROL_INPUT && r.is_platform()) {
            let Some(box_id) = created_box_id_in_state(plan, component, state, row.object) else {
                continue;
            };
            let target = SceneTarget::Created(box_id);
            let Some(island_state) = live_control_state(plan, view, root_component, instance, machine_path, row.object) else {
                continue;
            };
            out.push(LocatedIsland {
                island: Island {
                    path: Vec::new(),
                    r#box: target,
                    field: target,
                    placeholder: None,
                    kind: 0,
                    control_kind: row.control_kind,
                    autofocus: false,
                    autocomplete: 0,
                    return_key: 0,
                },
                component,
                machine_path: machine_path.to_vec(),
                object: row.object,
                state: island_state,
            });
        }
        Ok(())
    };
    visit_component_states(plan, root_component, instance_view, |component, machine_path, engine_path, state| {
        visit(component, machine_path, engine_path, state)
    })
}

fn visit_component_states<F>(
    plan: &Plan,
    root_component: ComponentId,
    instance_view: &InstanceView,
    mut visit: F,
) -> Result<(), Uncarried>
where
    F: FnMut(ComponentId, &[Step], &[Step], &ComponentView) -> Result<(), Uncarried>,
{
    let t = plan.tables();
    if let Some(state) = instance_view.state.as_ref() {
        visit(root_component, &[], &[], state)?;
    }
    struct NodeMeta<'a> {
        slot: Option<(ComponentId, Option<u32>)>,
        parent: Option<usize>,
        step: &'a Step,
    }
    let mut nodes: Vec<Option<NodeMeta<'_>>> = Vec::with_capacity(instance_view.nested.len());
    for nested in &instance_view.nested {
        let (parent_slot, parent_idx) = match nested.parent {
            None => (None, None),
            Some(idx) => match nodes.get(idx as usize).and_then(Option::as_ref) {
                Some(meta) => (meta.slot, Some(idx as usize)),
                None => {
                    nodes.push(None);
                    continue;
                }
            },
        };
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            nodes.push(None);
            continue;
        };
        let (component, my_slot) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                nodes.push(None);
                continue;
            };
            let next_slot = caller
                .and_then(|c| nodes.get(c as usize).and_then(Option::as_ref))
                .and_then(|meta| meta.slot);
            (slot_comp, next_slot)
        } else {
            let arm_pos = match nested.step.key {
                Key::Arm(arm) => arm,
                Key::Row(_) => 0,
            };
            let arm_row = region.arms.nth(arm_pos).and_then(|arm| t.arms.get(arm.index()));
            let Some(component) = arm_row.and_then(|arm| match arm.shows {
                Shows::Component { component, .. } => Some(component),
                Shows::Object(_) => None,
            }) else {
                nodes.push(None);
                continue;
            };
            let next_slot = arm_row.and_then(|arm| arm.slot).map(|fill| (fill.component, nested.parent));
            (component, next_slot)
        };
        let idx = nodes.len();
        nodes.push(Some(NodeMeta { slot: my_slot, parent: parent_idx, step: &nested.step }));
        let mut machine_path = Vec::new();
        let mut cursor = Some(idx);
        while let Some(at) = cursor {
            let Some(Some(meta)) = nodes.get(at) else { break };
            machine_path.push(meta.step.clone());
            cursor = meta.parent;
        }
        machine_path.reverse();
        visit(component, &machine_path, &[], &nested.state)?;
    }
    Ok(())
}

/// Resolves a platform control target (`field` for `input`, `box` for `button`/
/// `toggle`/`slider`/`select`) to `(machine_path, component, object, row)`.
/// Returns [`Uncarried::NoIsland`] if the target is not a platform island (e.g.
/// an `appearance="custom"` drawn field).
#[allow(clippy::too_many_arguments)]
pub fn platform_control_at<'a>(
    plan: &'a Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    path: &[Segment],
    target: SceneTarget,
) -> Result<(Vec<Step>, ComponentId, ObjectId, &'a IslandRow), Uncarried> {
    let t = plan.tables();
    // 1. Try `input` field target first.
    if let Ok((machine_path, object)) = surface_field_at(plan, view, root_component, instance, path, target) {
        let (comp, _, _) = component_state_at(plan, view, root_component, instance, &machine_path)
            .ok_or(Uncarried::NoIsland(object))?;
        let row = island_row(t, comp, object)?;
        if !row.is_platform() {
            return Err(Uncarried::NoIsland(object));
        }
        return Ok((machine_path, comp, object, row));
    }
    // 2. Try non-`input` control box target (`button`, `toggle`, `slider`, `select`).
    match target {
        SceneTarget::Created(created_id) => {
            if !path.is_empty() {
                return Err(Uncarried::Path);
            }
            let (machine_path, comp, object) = find_created_object(plan, view, root_component, instance, &[], created_id)
                .ok_or(Uncarried::NoCreatedField(created_id))?;
            let row = island_row(t, comp, object)?;
            if !row.is_platform() || row.control_kind == IslandRow::CONTROL_INPUT {
                return Err(Uncarried::NoIsland(object));
            }
            Ok((machine_path, comp, object, row))
        }
        SceneTarget::Loaded(local_id) => Err(Uncarried::NoField(local_id)),
    }
}

/// The `input` a host's report from its field `field` names on an empty
/// command-built surface (empty `path`, command-created `field`): the machine's
/// path to the instance its object is in, and its object.
pub fn surface_field_at(
    plan: &Plan,
    view: &View,
    root_component: ComponentId,
    instance: Instance,
    path: &[Segment],
    field: SceneTarget,
) -> Result<(Vec<Step>, ObjectId), Uncarried> {
    if !path.is_empty() {
        return Err(Uncarried::Path);
    }
    match field {
        SceneTarget::Loaded(local_id) => Err(Uncarried::NoField(local_id)),
        SceneTarget::Created(created_id) => {
            let (machine_path, _component, object, _) =
                find_created_field_in(plan, view, root_component, instance, &[], created_id)
                    .ok_or(Uncarried::NoCreatedField(created_id))?;
            Ok((machine_path, object))
        }
    }
}

/// What the driver knows of each text field of the presented instances,
/// so the engine and the machine agree on its text after every round. One
/// rule decides it:
///
/// 1. A `change` is an edit only when its text differs from the field's
///    baseline: the text the engine last reported for it, or the text the
///    driver wrote to it once that write is applied ([`Fields::applied`]).
///    A write still to be applied is never the baseline, so within one
///    batch each report is judged against the report before it
///    ([`Fields::heard`]).
/// 2. The field shows the machine's `value`. At the end of every round,
///    once what the round wrote is applied, the value is written to each
///    field whose baseline is not its value ([`Fields::settled`]), whatever
///    left them apart: an edit an action did not take, or a write that
///    landed before an edit in the same round.
/// 3. A reset of the side a field is on sets the engine's field back to a
///    text of the engine's own, which need not be the value, so the value
///    is written to it again after the reset, and it shows that value when
///    it is shown again ([`Fields::written`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fields(Vec<Field>);

/// Live command-created coordinates for a tracked text field.
#[derive(Debug, Clone, PartialEq)]
struct MadeField {
    engine_at: Vec<Step>,
    field_id: u64,
    semantic_value_id: Option<u64>,
}

/// One text field, by its instance, the path to the instance its object
/// is in, and the object.
#[derive(Debug, Clone, PartialEq)]
struct Field {
    instance: Instance,
    at: Vec<Step>,
    object: ObjectId,
    /// The baseline: the text the engine last reported, or the text last
    /// written to it once applied.
    reported: Option<Value>,
    /// The key and value the machine last wrote to its `value`.
    value: Option<(StrId, Value)>,
    /// Whether its value was written since the operations were last
    /// applied.
    written: bool,
    /// Present when this `input` lives on the command-created route.
    made: Option<MadeField>,
}

impl Fields {
    pub fn new() -> Fields {
        Fields::default()
    }

    fn field(&mut self, instance: Instance, at: &[Step], object: ObjectId) -> Option<&mut Field> {
        self.0.iter_mut().find(|field| field.instance == instance && field.at == at && field.object == object)
    }

    /// Track command-created `input` fields written for `instance` on an empty
    /// command-built surface (no `ComponentAddresses`), pruning any created
    /// fields whose `TextInput` created id is no longer live in `view`.
    pub fn surface_written(&mut self, plan: &Plan, view: &View, root_component: ComponentId, instance: Instance, writes: &[Write]) {
        self.written_in(plan, view, root_component, instance, writes);
    }

    fn written_in(&mut self, plan: &Plan, view: &View, root_component: ComponentId, instance: Instance, writes: &[Write]) {
        let t = plan.tables();
        let has_made_fields = self.0.iter().any(|field| field.instance == instance && field.made.is_some());
        let has_created_text_write = writes.iter().any(|write| {
            matches!(
                write,
                Write::SetId { property, value: nux_machine::CommandValue::Text(_), .. }
                    if *property == TEXT_INPUT_TEXT_PROPERTY_KEY
            )
        });
        let created_index = (has_made_fields || has_created_text_write).then(|| CreatedFieldIndex::build(plan, view, root_component, instance));
        // Prune any command-created fields of `instance` whose `TextInput`
        // created id is no longer live in `view` (arm dropped, replaced, or
        // recreated with fresh ids).
        if let Some(index) = created_index.as_ref() {
            self.0.retain(|field| {
                if field.instance != instance {
                    return true;
                }
                let Some(made) = field.made.as_ref() else {
                    return true;
                };
                index.by_object(&field.at, field.object).is_some_and(|live| live.ids.field == made.field_id)
            });
        }
        let value_key_id = t
            .strings
            .iter()
            .position(|s| s == words::VALUE)
            .and_then(|pos| u32::try_from(pos).ok())
            .map(StrId)
            .unwrap_or(StrId(0));
        let mut tracked: Option<CompactMap<String, CompactMap<u64, usize>>> = None;
        let ensure_tracked = |fields: &[Field], tracked: &mut Option<CompactMap<String, CompactMap<u64, usize>>>| {
            tracked.get_or_insert_with(|| {
                let mut map: CompactMap<String, CompactMap<u64, usize>> = CompactMap::new();
                for (idx, field) in fields.iter().enumerate() {
                    if field.instance == instance
                        && let Some(by_obj) = map.get_or_default(step_path_token(&field.at))
                    {
                        let _ = by_obj.get_or_insert(u64::from(field.object.0), idx);
                    }
                }
                map
            });
        };
        for write in writes {
            match write {
                Write::Set { at, object, key, value } if t.string(*key) == Some(words::VALUE) => {
                    ensure_tracked(&self.0, &mut tracked);
                    let path_key = step_path_token(at);
                    let obj_key = u64::from(object.0);
                    let existing = tracked
                        .as_ref()
                        .and_then(|map| map.get(path_key.as_str()))
                        .and_then(|by_obj| by_obj.get(&obj_key).copied())
                        .filter(|&idx| self.0.get(idx).is_some_and(|f| f.instance == instance && f.at == *at && f.object == *object));
                    if let Some(field) = existing.and_then(|idx| self.0.get_mut(idx)) {
                        field.value = Some((*key, value.clone()));
                        field.written = true;
                        field.made = None;
                    } else {
                        let idx = self.0.len();
                        self.0.push(Field {
                            instance,
                            at: at.clone(),
                            object: *object,
                            reported: None,
                            value: Some((*key, value.clone())),
                            written: true,
                            made: None,
                        });
                        if let Some(map) = tracked.as_mut()
                            && let Some(by_obj) = map.get_or_default(path_key)
                        {
                            by_obj.insert(obj_key, idx);
                        }
                    }
                }
                Write::SetId { at: engine_at, id, property, value: nux_machine::CommandValue::Text(text) } if *property == TEXT_INPUT_TEXT_PROPERTY_KEY => {
                    if let Some(live) = created_index.as_ref().and_then(|index| index.by_field_id(engine_at, *id)) {
                        let machine_at = live.machine_path.clone();
                        let object = live.object;
                        let ids = live.ids;
                        let made = Some(MadeField {
                            engine_at: engine_at.clone(),
                            field_id: ids.field,
                            semantic_value_id: ids.semantic_value,
                        });
                        ensure_tracked(&self.0, &mut tracked);
                        let path_key = step_path_token(&machine_at);
                        let obj_key = u64::from(object.0);
                        let existing = tracked
                            .as_ref()
                            .and_then(|map| map.get(path_key.as_str()))
                            .and_then(|by_obj| by_obj.get(&obj_key).copied())
                            .filter(|&idx| self.0.get(idx).is_some_and(|f| f.instance == instance && f.at == machine_at && f.object == object));
                        if let Some(field) = existing.and_then(|idx| self.0.get_mut(idx)) {
                            field.value = Some((value_key_id, Value::text(text.clone())));
                            field.written = true;
                            field.made = made;
                        } else {
                            let idx = self.0.len();
                            self.0.push(Field {
                                instance,
                                at: machine_at,
                                object,
                                reported: None,
                                value: Some((value_key_id, Value::text(text.clone()))),
                                written: true,
                                made,
                            });
                            if let Some(map) = tracked.as_mut()
                                && let Some(by_obj) = map.get_or_default(path_key)
                            {
                                by_obj.insert(obj_key, idx);
                            }
                        }
                    }
                }
                Write::Remove { at, region, key } => {
                    let before_len = self.0.len();
                    let row = Step { region: *region, key: Key::Row(key.clone()) };
                    self.0.retain(|field| !(field.instance == instance && field.at.len() > at.len() && field.at.starts_with(at) && field.at.get(at.len()) == Some(&row)));
                    if self.0.len() != before_len {
                        tracked = None;
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether `event` is to be heard: every event but a `change` whose
    /// text is what its field's baseline keeps ([`heard`]'s cut, to the
    /// island's `maxlength`). The text the field shows, `shown`, the
    /// report's own before that cut, is the baseline from now: a field
    /// that shows more than it keeps is then written back at the end of
    /// the round ([`Fields::settled`]), and its action runs only when what
    /// it keeps changed.
    pub fn heard(&mut self, t: &Tables, event: &EventKind, shown: Option<&str>) -> bool {
        let EventKind::Scene { instance, path, heard: Heard::Handler(handler), values } = event else {
            return true;
        };
        let Some(row) = t.handlers.get(handler.index()) else {
            return true;
        };
        let (true, [text]) = (t.string(row.event) == Some(words::CHANGE), values.as_slice()) else {
            return true;
        };
        if !matches!(text, Value::Text(_)) {
            return true;
        }
        let most = match island_row(t, row.component, row.object) {
            Ok(island) if island.control_kind != IslandRow::CONTROL_INPUT => return true,
            Ok(island) => Some(island.maxlength),
            Err(_) => None,
        };
        let shown = shown.map_or_else(|| text.clone(), Value::text);
        let keeps = |value: Value| {
            let cut = match (&value, most) {
                (Value::Text(text), Some(most)) => Some(Value::text(field::kept(text, most))),
                _ => None,
            };
            cut.unwrap_or(value)
        };
        match self.field(*instance, path, row.object) {
            Some(field) if field.reported.as_ref() == Some(&shown) => false,
            Some(field) => field.reported.replace(shown).map(keeps).as_ref() != Some(text),
            None => {
                self.0.push(Field { instance: *instance, at: path.clone(), object: row.object, reported: Some(shown), value: None, written: false, made: None });
                true
            }
        }
    }

    /// At the end of a round of `instance`, once what it wrote is
    /// [`Fields::applied`], or as a host's report through the door leaves
    /// them: the value of each field whose baseline is not its value, as
    /// the writes to carry ([`operations`]) and apply in the same round or
    /// the next. A field whose value is written and not yet applied is
    /// left out: that write shows its value.
    pub fn settled(&mut self, instance: Instance) -> Vec<Write> {
        let mut back = Vec::new();
        for field in self.0.iter_mut().filter(|field| field.instance == instance && !field.written) {
            if let Some((key, value)) = &field.value
                && field.reported.as_ref() != Some(value)
            {
                field.written = true;
                if let Some(made) = field.made.as_ref() {
                    if let Value::Text(text) = value {
                        back.push(Write::SetId {
                            at: made.engine_at.clone(),
                            id: made.field_id,
                            property: TEXT_INPUT_TEXT_PROPERTY_KEY,
                            value: nux_machine::CommandValue::Text(text.clone()),
                        });
                        if let Some(semantic_id) = made.semantic_value_id {
                            back.push(Write::SetId {
                                at: made.engine_at.clone(),
                                id: semantic_id,
                                property: SEMANTIC_VALUE_PROPERTY_KEY,
                                value: nux_machine::CommandValue::Text(text.clone()),
                            });
                        }
                    }
                } else {
                    back.push(Write::Set { at: field.at.clone(), object: field.object, key: *key, value: value.clone() });
                }
            }
        }
        back
    }

    /// The operations carried for `instance` are applied: each field whose
    /// value was written since shows that value.
    pub fn applied(&mut self, instance: Instance) {
        for field in self.0.iter_mut().filter(|field| field.instance == instance && field.written) {
            field.written = false;
            field.reported = field.value.as_ref().map(|(_, value)| value.clone());
        }
    }

    /// Whether the field of `object`, on the instance reached by `at` of
    /// `instance`, is one the driver knows: its `input` is on the screen.
    pub fn holds(&self, instance: Instance, at: &[Step], object: ObjectId) -> bool {
        self.0.iter().any(|field| field.instance == instance && field.at == at && field.object == object)
    }

    /// Each command-created platform island of `instance` on an empty surface,
    /// paired with its coordinates and live [`IslandState`].
    pub fn surface_located_islands(
        &self,
        plan: &Plan,
        view: &View,
        root_component: ComponentId,
        instance: Instance,
    ) -> Result<Vec<LocatedIsland>, Uncarried> {
        let t = plan.tables();
        let has_fields = self.0.iter().any(|field| field.instance == instance);
        let created_index = has_fields.then(|| CreatedFieldIndex::build(plan, view, root_component, instance));
        let mut islands = Vec::new();
        for field in self.0.iter().filter(|field| field.instance == instance) {
            if field.made.is_none() {
                return Err(Uncarried::NoIsland(field.object));
            }
            let live = created_index
                .as_ref()
                .and_then(|index| index.by_object(&field.at, field.object))
                .ok_or(Uncarried::NoIsland(field.object))?;
            let row = island_row(t, live.component, field.object)?;
            if !row.is_platform() {
                continue;
            }
            let state = live_control_state(plan, view, root_component, instance, &field.at, field.object)
                .unwrap_or_else(|| IslandState {
                    control_kind: row.control_kind,
                    disabled: false,
                    checked: false,
                    slider_value: 0.0,
                    slider_min: 0.0,
                    slider_max: 100.0,
                    slider_step: None,
                    label: String::new(),
                    placeholder: String::new(),
                    select_value: String::new(),
                    options: Vec::new(),
                    focus_desired: None,
                });
            islands.push(LocatedIsland {
                island: Island {
                    path: Vec::new(),
                    r#box: SceneTarget::Created(live.ids.r#box),
                    field: SceneTarget::Created(live.ids.field),
                    placeholder: live.ids.placeholder.map(SceneTarget::Created),
                    kind: row.input_kind,
                    control_kind: row.control_kind,
                    autofocus: row.autofocus,
                    autocomplete: row.autocomplete,
                    return_key: row.return_key,
                },
                component: live.component,
                machine_path: field.at.clone(),
                object: field.object,
                state,
            });
        }
        collect_platform_control_islands(plan, view, root_component, instance, &mut islands)?;
        Ok(islands)
    }

    /// Each command-created platform island of `instance` drawn directly on an
    /// empty command-built surface.
    pub fn surface_islands(&self, plan: &Plan, view: &View, root_component: ComponentId, instance: Instance) -> Result<Vec<Island>, Uncarried> {
        Ok(self.surface_located_islands(plan, view, root_component, instance)?.into_iter().map(|loc| loc.island).collect())
    }

    /// Each command-created engine-drawn `input` (`appearance="custom"`) of
    /// `instance` on an empty command-built surface.
    pub fn surface_drawn_fields(
        &self,
        plan: &Plan,
        view: &View,
        root_component: ComponentId,
        instance: Instance,
    ) -> Result<Vec<DrawnField>, Uncarried> {
        let t = plan.tables();
        let has_fields = self.0.iter().any(|field| field.instance == instance);
        let created_index = has_fields.then(|| CreatedFieldIndex::build(plan, view, root_component, instance));
        let mut fields = Vec::new();
        for field in self.0.iter().filter(|field| field.instance == instance) {
            if field.made.is_none() {
                return Err(Uncarried::NoIsland(field.object));
            }
            let live = created_index
                .as_ref()
                .and_then(|index| index.by_object(&field.at, field.object))
                .ok_or(Uncarried::NoIsland(field.object))?;
            let row = island_row(t, live.component, field.object)?;
            if !row.is_drawn_field() {
                continue;
            }
            fields.push(DrawnField {
                path: Vec::new(),
                r#box: SceneTarget::Created(live.ids.r#box),
                field: SceneTarget::Created(live.ids.field),
                placeholder: live.ids.placeholder.map(SceneTarget::Created),
                kind: row.input_kind,
                autofocus: row.autofocus,
                autocomplete: row.autocomplete,
                return_key: row.return_key,
            });
        }
        Ok(fields)
    }

    /// Only the fields of the instances `presented` keeps.
    pub fn retain(&mut self, presented: impl Fn(Instance) -> bool) {
        self.0.retain(|field| presented(field.instance));
    }

    /// One living instance was carried from the use `from` names (an
    /// instance and the machine's path under it) to the use `into` names:
    /// the fields it holds go with it, their baselines and values, typed
    /// text among them, and the fields the use it went into held before,
    /// of the instance the carry let go, are dropped.
    pub fn carried(&mut self, from: (Instance, &[Step]), into: (Instance, &[Step])) {
        let under = |field: &Field, (instance, at): (Instance, &[Step])| field.instance == instance && field.at.starts_with(at);
        self.0.retain(|field| !under(field, into));
        for field in self.0.iter_mut().filter(|field| under(field, from)) {
            let rest = field.at.get(from.1.len()..).unwrap_or_default();
            let mut at = Vec::with_capacity(into.1.len().saturating_add(rest.len()));
            at.extend_from_slice(into.1);
            at.extend_from_slice(rest);
            field.instance = into.0;
            field.at = at;
            if let Some(made) = field.made.as_mut() {
                let engine_rest = made.engine_at.get(from.1.len()..).unwrap_or_default();
                let mut engine_at = Vec::with_capacity(into.1.len().saturating_add(engine_rest.len()));
                engine_at.extend_from_slice(into.1);
                engine_at.extend_from_slice(engine_rest);
                made.engine_at = engine_at;
            }
        }
    }
}

/// The kinds of a key, each its tag: its first byte ([`key_bytes`]). Tag 3
/// is retired and spells no key.
const NUMBER: u8 = 0;
const BOOLEAN: u8 = 1;
const TEXT: u8 = 2;
const DURATION: u8 = 4;
const MOMENT: u8 = 5;

/// A row's key, the machine's key value, as the bytes the engine names the
/// row by: a tag byte for its kind, then the value, big-endian.
///
/// - a number: tag 0, then the 8 bytes of its bits, with `-0` written as
///   `0`, since the machine holds them as one key;
/// - a boolean: tag 1, then 1 for true and 0 for false;
/// - a `string`, an enum's value among them as its word: tag 2, then its
///   UTF-8;
/// - a duration: tag 4, then its whole milliseconds' 8 bytes;
/// - a moment: tag 5, then its whole milliseconds since the Unix epoch's 8.
///
/// Two keys are one key exactly when their bytes are the same, and the
/// bytes are no longer than the value they spell and a byte. A value of
/// any other kind is no key ([`Uncarried::Key`]).
pub fn key_bytes(key: &Value) -> Result<Vec<u8>, Uncarried> {
    let tagged = |tag: u8, value: &[u8]| {
        let mut bytes = Vec::with_capacity(value.len().saturating_add(1));
        bytes.push(tag);
        bytes.extend_from_slice(value);
        bytes
    };
    Ok(match key {
        Value::Number(number) => {
            let number = number.get();
            let number = if number == 0.0 { 0.0_f64 } else { number };
            tagged(NUMBER, &number.to_bits().to_be_bytes())
        }
        Value::Bool(value) => tagged(BOOLEAN, &[u8::from(*value)]),
        Value::Text(text) => tagged(TEXT, text.as_bytes()),
        Value::Duration(ms) => tagged(DURATION, &ms.to_be_bytes()),
        Value::Moment(ms) => tagged(MOMENT, &ms.to_be_bytes()),
        Value::None | Value::Some(_) | Value::Record(_) | Value::List(_) => return Err(Uncarried::Key),
    })
}

/// The key value `bytes` spell ([`key_bytes`]): the one way back, so a
/// row's key read from a report is the key the machine mounted it by. Bytes
/// that spell no key, or more than an event holds
/// ([`primer_plan::limits::MAX_EVENT_SIZE`]), are [`Uncarried::Key`]: an empty
/// spelling, an unknown tag, a value of the wrong length, a number that is
/// not finite or is `-0` (written as `0`), a boolean byte other than 0 or
/// 1, and a `string` that is not UTF-8.
pub fn key_value(bytes: &[u8]) -> Result<Value, Uncarried> {
    if bytes.len() > MAX_EVENT_SIZE as usize {
        return Err(Uncarried::Key);
    }
    let (tag, value) = bytes.split_first().ok_or(Uncarried::Key)?;
    let eight = |value: &[u8]| <[u8; 8]>::try_from(value).map_err(|_| Uncarried::Key);
    match *tag {
        NUMBER => {
            let bits = u64::from_be_bytes(eight(value)?);
            let number = f64::from_bits(bits);
            if number == 0.0 && number.is_sign_negative() {
                return Err(Uncarried::Key);
            }
            Number::new(number).map(Value::Number).ok_or(Uncarried::Key)
        }
        BOOLEAN => match value {
            [0] => Ok(Value::Bool(false)),
            [1] => Ok(Value::Bool(true)),
            _ => Err(Uncarried::Key),
        },
        TEXT => core::str::from_utf8(value).map(Value::text).map_err(|_| Uncarried::Key),
        DURATION => Ok(Value::Duration(i64::from_be_bytes(eight(value)?))),
        MOMENT => Ok(Value::Moment(i64::from_be_bytes(eight(value)?))),
        _ => Err(Uncarried::Key),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

    use super::*;

    /// Every kind of key spells bytes that read back as the same key, and
    /// two keys are one key exactly when their bytes are the same: `-0` and
    /// `0` are one key and spell one way. Bytes that spell no key are
    /// refused, never a panic.
    ///
    /// Oracle: the spelling as [`key_bytes`] states it, byte for byte, for
    /// one value of each kind, and the machine's key equality (`-0 == 0`).
    #[test]
    fn every_kind_of_key_reads_back_as_itself() {
        let number = |value: f64| Value::number(value).expect("finite");
        let keys = [
            number(0.0),
            number(0.5),
            number(-2.25),
            number(1e300),
            number(f64::MAX),
            Value::Bool(false),
            Value::Bool(true),
            Value::text(""),
            Value::text("annual"),
            Value::text("caf\u{e9} \u{65e5}\u{672c} \u{1f469}\u{200d}\u{1f4bb}"),
            Value::Duration(-1_500),
            Value::Duration(86_400_000),
            Value::Moment(1_764_000_000_000),
            Value::Moment(0),
        ];
        let mut spelled = Vec::new();
        for key in &keys {
            let bytes = key_bytes(key).expect("a key");
            assert_eq!(key_value(&bytes), Ok(key.clone()), "{key:?} as {bytes:?}");
            assert!(!spelled.contains(&bytes), "{key:?} spells as another key does");
            spelled.push(bytes);
        }
        // `-0` is `0`.
        assert_eq!(key_bytes(&number(-0.0)), key_bytes(&number(0.0)));
        // Byte for byte.
        assert_eq!(key_bytes(&number(0.5)), Ok(vec![0, 0x3f, 0xe0, 0, 0, 0, 0, 0, 0]));
        assert_eq!(key_bytes(&Value::Bool(true)), Ok(vec![1, 1]));
        assert_eq!(key_bytes(&Value::text("\u{e9}")), Ok(vec![2, 0xc3, 0xa9]));
        assert_eq!(key_bytes(&Value::Duration(-1)), Ok(vec![4, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]));
        assert_eq!(key_bytes(&Value::Moment(256)), Ok(vec![5, 0, 0, 0, 0, 0, 0, 1, 0]));
        // Values of no key's kind.
        for value in [Value::None, Value::some(Value::Bool(true)), Value::List(vec![]), Value::Record(vec![])] {
            assert_eq!(key_bytes(&value), Err(Uncarried::Key), "{value:?}");
        }
        // Bytes that spell no key.
        let minus_zero = [&[0][..], &(-0.0_f64).to_bits().to_be_bytes()].concat();
        let infinite = [&[0][..], &f64::INFINITY.to_bits().to_be_bytes()].concat();
        let nan = [&[0][..], &f64::NAN.to_bits().to_be_bytes()].concat();
        let too_long = vec![2; MAX_EVENT_SIZE as usize + 1];
        let wrong: [&[u8]; 14] = [
            &[],
            &[6],
            &[255, 1],
            &[0, 1, 2],
            &minus_zero,
            &infinite,
            &nan,
            &[1],
            &[1, 2],
            &[1, 0, 0],
            &[2, 0xff],
            &[3, 0, 0, 0, 1],
            &[3, 1, 2, 3, 4, 0, 0, 0, 5],
            &too_long,
        ];
        for bytes in wrong {
            assert_eq!(key_value(bytes), Err(Uncarried::Key), "{:?}", bytes.get(..bytes.len().min(12)));
        }
        assert_eq!(key_value(&[4, 0, 0, 0, 0, 0, 0, 0]), Err(Uncarried::Key), "a duration one byte short");
    }

    #[test]
    fn created_field_schema_keys_match_engine() {
        assert_eq!(TEXT_INPUT_TYPE_KEY, nux::engine::input::TYPE_TEXT_INPUT);
        assert_eq!(TEXT_TYPE_KEY, nux::engine::text::TYPE_TEXT);
        assert_eq!(TEXT_INPUT_TEXT_PROPERTY_KEY, nux::engine::input::PROP_TEXT_INPUT_TEXT);
        assert_eq!(SEMANTIC_VALUE_PROPERTY_KEY, nux::engine::semantics::PROP_SEMANTIC_VALUE);
    }

    #[test]
    fn surface_assets_and_operations_contract() {
        let assets = vec![
            SceneAsset::PlatformFont { italic: false },
            SceneAsset::PlatformFont { italic: true },
            SceneAsset::Font { path: "assets/brand.ttf".to_owned() },
            SceneAsset::Picture { path: "assets/hero.png".to_owned(), width: 1200, height: 600 },
            SceneAsset::Video { path: "assets/intro.mp4".to_owned(), width: 320, height: 180 },
            SceneAsset::Script { path: "assets/draw.luau".to_owned() },
            SceneAsset::Shader { path: "assets/fx.wgsl".to_owned() },
        ];
        let mapped = surface_assets(&assets);
        assert_eq!(
            mapped,
            vec![
                SurfaceAsset { kind: SurfaceAssetKind::Font, name: PLATFORM_FONT, width: 0, height: 0 },
                SurfaceAsset { kind: SurfaceAssetKind::Font, name: PLATFORM_ITALIC, width: 0, height: 0 },
                SurfaceAsset { kind: SurfaceAssetKind::Font, name: "assets/brand.ttf", width: 0, height: 0 },
                SurfaceAsset { kind: SurfaceAssetKind::Image, name: "assets/hero.png", width: 1200, height: 600 },
                SurfaceAsset { kind: SurfaceAssetKind::Video, name: "assets/intro.mp4", width: 320, height: 180 },
                SurfaceAsset { kind: SurfaceAssetKind::Script, name: "assets/draw.luau", width: 0, height: 0 },
                SurfaceAsset { kind: SurfaceAssetKind::Shader, name: "assets/fx.wgsl", width: 0, height: 0 },
            ]
        );

        // Empty writes emit no no-op command buffer.
        assert_eq!(surface_operations(&[]), Ok(Vec::new()));

        // Valid root command writes lower into a single root-path Operations::Commands batch.
        let writes = vec![
            Write::Create {
                at: Vec::new(),
                id: 1,
                kind: 409,
                parent: Some(ObjectRef::File(ObjectId(0))),
                after: None,
            },
            Write::SetId {
                at: Vec::new(),
                id: 1,
                property: 4,
                value: CommandValue::Text("box".to_owned()),
            },
        ];
        let ops = surface_operations(&writes).expect("surface operations");
        assert_eq!(ops.len(), 1);
        assert!(matches!(&ops[0], Operation::Commands { path, buffer } if path.is_empty() && !buffer.is_empty()));

        // Live-created Number/Color writes on an empty surface route through SetCreated.
        let live_ops = surface_operations(&[
            Write::SetId { at: Vec::new(), id: 1, property: 18, value: CommandValue::Number(0.75) },
            Write::SetId { at: Vec::new(), id: 1, property: 37, value: CommandValue::Color(0xff11_2233) },
        ])
        .expect("live surface updates");
        assert_eq!(live_ops.len(), 2);
        assert!(matches!(live_ops[0], Operation::SetCreated { ref path, id: 1, property: 18, value: Written::Number(v) } if path.is_empty() && (v - 0.75).abs() < 1e-6));
        assert!(matches!(live_ops[1], Operation::SetCreated { ref path, id: 1, property: 37, value: Written::Color(0xff11_2233) } if path.is_empty()));

        // MoveId and Sleep lower into the empty-surface command buffer cleanly.
        let move_sleep_ops = surface_operations(&[
            Write::MoveId {
                at: Vec::new(),
                id: 1,
                parent: ObjectRef::File(ObjectId(0)),
                after: None,
            },
            Write::Sleep {
                at: Vec::new(),
                root: ObjectRef::Id(1),
                asleep: true,
                motions: vec![9],
            },
        ])
        .expect("MoveId and Sleep lower on empty surface");
        assert_eq!(move_sleep_ops.len(), 1);
        assert!(matches!(&move_sleep_ops[0], Operation::Commands { path, buffer } if path.is_empty() && !buffer.is_empty()));

        // Non-zero File object ref is refused on an empty surface.
        let bad_file_ref = vec![Write::Create {
            at: Vec::new(),
            id: 2,
            kind: 409,
            parent: Some(ObjectRef::File(ObjectId(1))),
            after: None,
        }];
        assert_eq!(surface_operations(&bad_file_ref), Err(Uncarried::NoObject(ObjectId(1))));

        // Non-empty path is refused on an empty surface.
        let bad_path = vec![Write::Create {
            at: vec![Step { region: RegionId(0), key: Key::Arm(0) }],
            id: 2,
            kind: 409,
            parent: Some(ObjectRef::File(ObjectId(0))),
            after: None,
        }];
        assert_eq!(surface_operations(&bad_path), Err(Uncarried::Path));

        // Non-command write is refused on an empty surface.
        let non_command = vec![Write::Show { at: Vec::new(), region: RegionId(0), arm: 0 }];
        assert_eq!(surface_operations(&non_command), Err(Uncarried::Write("show")));
    }

    #[test]
    fn referenced_image_assets_collects_distinct_non_empty_image_asset_names() {
        let writes = vec![
            Write::SetId { at: Vec::new(), id: 1, property: IMAGE_ASSET_ID_PROPERTY, value: CommandValue::Asset(String::new()) },
            Write::SetId { at: Vec::new(), id: 2, property: 279, value: CommandValue::Asset("assets/font.ttf".to_owned()) },
            Write::SetId { at: Vec::new(), id: 1, property: IMAGE_ASSET_ID_PROPERTY, value: CommandValue::Asset("https://cdn.nuxie.io/a.png".to_owned()) },
            Write::SetId { at: Vec::new(), id: 3, property: IMAGE_ASSET_ID_PROPERTY, value: CommandValue::Asset("https://cdn.nuxie.io/b.png".to_owned()) },
            Write::SetId { at: Vec::new(), id: 4, property: IMAGE_ASSET_ID_PROPERTY, value: CommandValue::Asset("https://cdn.nuxie.io/a.png".to_owned()) },
            Write::SetId { at: Vec::new(), id: 1, property: IMAGE_ASSET_ID_PROPERTY, value: CommandValue::Text("https://ignored.example/c.png".to_owned()) },
        ];
        assert_eq!(referenced_image_assets(&writes), vec!["https://cdn.nuxie.io/a.png", "https://cdn.nuxie.io/b.png"]);
    }

    #[test]
    fn surface_sleep_operations_targets_only_object_id_zero_surface_roots() {
        use primer_plan::{Builder, MadeObject, Place, Presentation, Provides, Seat};

        let mut b = Builder::new("app", "sleep-roots-filter", 1);
        let comp = b.component("Card");
        let root_obj = b.object(comp, "root");
        let file_holder = b.object(comp, "file_holder");
        let child_obj = b.object(comp, "child");
        // Surface root (`holder == ObjectId(0)`): id = base + 0.
        b.element(
            comp,
            ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } },
            &[MadeObject { kind: 409, parent: None, object: Some(root_obj), constants: &[] }],
        );
        // Non-zero-holder descendant (`holder == file_holder`): id = base + 1; must NOT be slept directly.
        b.element(
            comp,
            ElementAt::Instance { holder: file_holder, seat: Seat { after: None, order: 0 } },
            &[MadeObject { kind: 409, parent: None, object: Some(child_obj), constants: &[] }],
        );
        let route = b.route("card", comp, Presentation::Cover);
        let open = b.action("open", &[], &[], |e| {
            e.go(route, false);
        });
        let entry = b.entry(open, &[]);
        b.entry_on_event(entry, Place::Client, "go");
        let plan = nux_machine::load_plan(b.finish(), &Provides::nothing()).expect("plan loads");

        let iv = InstanceView {
            instance: Instance(1),
            place: nux_machine::Place::default(),
            state: Some(ComponentView {
                slots: Vec::new(),
                props: Vec::new(),
                item: None,
                written: Vec::new(),
                inputs: Vec::new(),
                made: Vec::new(),
                made_with: Some(10),
                exit_defs: Vec::new(),
                follow_defs: Vec::new(),
                shared_defs: Vec::new(),
                follow_motions: Vec::new(),
                motion_defs: Vec::new(),
                live_motions: Vec::new(),
                carry_easing: None,
                carry_defs: None,
                showing: Vec::new(),
                fresh: false,
            }),
            nested: Vec::new(),
            next_id: 12,
            asleep: false,
        };

        let ops = surface_sleep_operations(&plan, comp, &iv, true).expect("sleep ops");
        let expected = surface_operations(&[Write::Sleep {
            at: Vec::new(),
            root: ObjectRef::Id(10),
            asleep: true,
            motions: Vec::new(),
        }])
        .expect("expected single sleep op");
        assert_eq!(ops, expected, "only ObjectId(0) surface root (10) may be slept, never descendant (11)");
    }

    #[test]
    fn surface_row_operations_layers_overlay_rows_absolutely_with_z_index() {
        let writes = vec![
            Write::Create {
                at: Vec::new(),
                id: 10,
                kind: LAYOUT_COMPONENT_KIND,
                parent: Some(ObjectRef::File(ObjectId(0))),
                after: None,
            },
            Write::Create {
                at: Vec::new(),
                id: 11,
                kind: LAYOUT_CSS_STYLE_KIND,
                parent: Some(ObjectRef::Id(10)),
                after: None,
            },
            // Nested child box under the root must NOT be positioned absolutely.
            Write::Create {
                at: Vec::new(),
                id: 12,
                kind: LAYOUT_COMPONENT_KIND,
                parent: Some(ObjectRef::Id(10)),
                after: None,
            },
            Write::Create {
                at: Vec::new(),
                id: 13,
                kind: LAYOUT_CSS_STYLE_KIND,
                parent: Some(ObjectRef::Id(12)),
                after: None,
            },
        ];

        let bottom = surface_row_operations(&writes, None).expect("bottom row lowers");
        let overlay = surface_row_operations(&writes, Some(3)).expect("overlay row lowers");
        let Operation::Commands { buffer: bottom_buf, .. } = &bottom[0] else {
            panic!("expected commands for bottom row");
        };
        let Operation::Commands { buffer: overlay_buf, .. } = &overlay[0] else {
            panic!("expected commands for overlay row");
        };
        assert!(overlay_buf.len() > bottom_buf.len(), "overlay row must append absolute position + z-index commands");

        let expected_overlay = commands::encode(&[
            commands::Command::Create {
                id: 10,
                kind: LAYOUT_COMPONENT_KIND,
                parent: Some(commands::Reference::Loaded(0)),
                after: None,
            },
            commands::Command::Create {
                id: 11,
                kind: LAYOUT_CSS_STYLE_KIND,
                parent: Some(commands::Reference::Id(10)),
                after: None,
            },
            commands::Command::Create {
                id: 12,
                kind: LAYOUT_COMPONENT_KIND,
                parent: Some(commands::Reference::Id(10)),
                after: None,
            },
            commands::Command::Create {
                id: 13,
                kind: LAYOUT_CSS_STYLE_KIND,
                parent: Some(commands::Reference::Id(12)),
                after: None,
            },
            commands::Command::Set {
                object: commands::Reference::Id(11),
                property: LAYOUT_CSS_POSITION_PROPERTY,
                value: commands::Value::Unsigned(CSS_POSITION_ABSOLUTE),
            },
            commands::Command::Set {
                object: commands::Reference::Id(11),
                property: LAYOUT_CSS_INSET_TOP_KIND_PROPERTY,
                value: commands::Value::Unsigned(CSS_INSET_KIND_LENGTH),
            },
            commands::Command::Set {
                object: commands::Reference::Id(11),
                property: LAYOUT_CSS_INSET_TOP_PROPERTY,
                value: commands::Value::Number(0.0),
            },
            commands::Command::Set {
                object: commands::Reference::Id(11),
                property: LAYOUT_CSS_INSET_RIGHT_KIND_PROPERTY,
                value: commands::Value::Unsigned(CSS_INSET_KIND_LENGTH),
            },
            commands::Command::Set {
                object: commands::Reference::Id(11),
                property: LAYOUT_CSS_INSET_RIGHT_PROPERTY,
                value: commands::Value::Number(0.0),
            },
            commands::Command::Set {
                object: commands::Reference::Id(11),
                property: LAYOUT_CSS_INSET_LEFT_KIND_PROPERTY,
                value: commands::Value::Unsigned(CSS_INSET_KIND_LENGTH),
            },
            commands::Command::Set {
                object: commands::Reference::Id(11),
                property: LAYOUT_CSS_INSET_LEFT_PROPERTY,
                value: commands::Value::Number(0.0),
            },
            commands::Command::Set {
                object: commands::Reference::Id(11),
                property: LAYOUT_CSS_Z_INDEX_KIND_PROPERTY,
                value: commands::Value::Unsigned(CSS_Z_INDEX_KIND_NUMBER),
            },
            commands::Command::Set {
                object: commands::Reference::Id(11),
                property: LAYOUT_CSS_Z_INDEX_PROPERTY,
                value: commands::Value::Number(3.0),
            },
        ])
        .expect("encode expected overlay commands");
        assert_eq!(overlay_buf, &expected_overlay);
    }

    #[test]
    fn surface_row_operations_upgrades_relative_stack_root_and_skips_dropped_nodes() {
        // `<stack>` or form-control root emits `position = Relative (1)`; overlay
        // lowering must still override it to `position = Absolute (2)` + insets + z-index.
        let stack_root_writes = vec![
            Write::Create {
                at: Vec::new(),
                id: 20,
                kind: LAYOUT_COMPONENT_KIND,
                parent: Some(ObjectRef::File(ObjectId(0))),
                after: None,
            },
            Write::Create {
                at: Vec::new(),
                id: 21,
                kind: LAYOUT_CSS_STYLE_KIND,
                parent: Some(ObjectRef::Id(20)),
                after: None,
            },
            Write::SetId {
                at: Vec::new(),
                id: 21,
                property: LAYOUT_CSS_POSITION_PROPERTY,
                value: CommandValue::Unsigned(1),
            },
        ];
        let stack_ops = surface_row_operations(&stack_root_writes, Some(4)).expect("stack overlay lowers");
        let Operation::Commands { buffer: stack_buf, .. } = &stack_ops[0] else {
            panic!("expected commands for stack overlay");
        };
        let expected_stack = commands::encode(&[
            commands::Command::Create {
                id: 20,
                kind: LAYOUT_COMPONENT_KIND,
                parent: Some(commands::Reference::Loaded(0)),
                after: None,
            },
            commands::Command::Create {
                id: 21,
                kind: LAYOUT_CSS_STYLE_KIND,
                parent: Some(commands::Reference::Id(20)),
                after: None,
            },
            commands::Command::Set {
                object: commands::Reference::Id(21),
                property: LAYOUT_CSS_POSITION_PROPERTY,
                value: commands::Value::Unsigned(1),
            },
            commands::Command::Set {
                object: commands::Reference::Id(21),
                property: LAYOUT_CSS_POSITION_PROPERTY,
                value: commands::Value::Unsigned(CSS_POSITION_ABSOLUTE),
            },
            commands::Command::Set {
                object: commands::Reference::Id(21),
                property: LAYOUT_CSS_INSET_TOP_KIND_PROPERTY,
                value: commands::Value::Unsigned(CSS_INSET_KIND_LENGTH),
            },
            commands::Command::Set {
                object: commands::Reference::Id(21),
                property: LAYOUT_CSS_INSET_TOP_PROPERTY,
                value: commands::Value::Number(0.0),
            },
            commands::Command::Set {
                object: commands::Reference::Id(21),
                property: LAYOUT_CSS_INSET_RIGHT_KIND_PROPERTY,
                value: commands::Value::Unsigned(CSS_INSET_KIND_LENGTH),
            },
            commands::Command::Set {
                object: commands::Reference::Id(21),
                property: LAYOUT_CSS_INSET_RIGHT_PROPERTY,
                value: commands::Value::Number(0.0),
            },
            commands::Command::Set {
                object: commands::Reference::Id(21),
                property: LAYOUT_CSS_INSET_LEFT_KIND_PROPERTY,
                value: commands::Value::Unsigned(CSS_INSET_KIND_LENGTH),
            },
            commands::Command::Set {
                object: commands::Reference::Id(21),
                property: LAYOUT_CSS_INSET_LEFT_PROPERTY,
                value: commands::Value::Number(0.0),
            },
            commands::Command::Set {
                object: commands::Reference::Id(21),
                property: LAYOUT_CSS_Z_INDEX_KIND_PROPERTY,
                value: commands::Value::Unsigned(CSS_Z_INDEX_KIND_NUMBER),
            },
            commands::Command::Set {
                object: commands::Reference::Id(21),
                property: LAYOUT_CSS_Z_INDEX_PROPERTY,
                value: commands::Value::Number(4.0),
            },
        ])
        .expect("encode expected stack overlay");
        assert_eq!(stack_buf, &expected_stack);

        // Subsequent non-create batch writing `position = Static (0)` to a known
        // overlay root style ID must be rewritten to `Absolute (2)`.
        let follow_up = vec![Write::SetId {
            at: Vec::new(),
            id: 21,
            property: LAYOUT_CSS_POSITION_PROPERTY,
            value: CommandValue::Unsigned(0),
        }];
        let rewritten_ops = surface_row_operations_with_roots(&follow_up, Some(4), &[20], &[21]).expect("rewritten");
        let Operation::Commands { buffer: rewritten_buf, .. } = &rewritten_ops[0] else {
            panic!("expected commands for rewritten position");
        };
        let expected_rewritten = commands::encode(&[commands::Command::Set {
            object: commands::Reference::Id(21),
            property: LAYOUT_CSS_POSITION_PROPERTY,
            value: commands::Value::Unsigned(CSS_POSITION_ABSOLUTE),
        }])
        .expect("encode rewritten position");
        assert_eq!(rewritten_buf, &expected_rewritten);

        // A recreated `LayoutCssStyle` under an existing paired overlay root box
        // (e.g. during `adopt`) must still receive overlay positioning and z-index.
        let recreated_style = vec![Write::Create {
            at: Vec::new(),
            id: 25,
            kind: LAYOUT_CSS_STYLE_KIND,
            parent: Some(ObjectRef::Id(20)),
            after: None,
        }];
        let recreated_ops = surface_row_operations_with_roots(&recreated_style, Some(4), &[20], &[]).expect("recreated");
        let Operation::Commands { buffer: recreated_buf, .. } = &recreated_ops[0] else {
            panic!("expected commands for recreated style");
        };
        assert!(recreated_buf.len() > commands::encode(&[commands::Command::Create {
            id: 25,
            kind: LAYOUT_CSS_STYLE_KIND,
            parent: Some(commands::Reference::Id(20)),
            after: None,
        }]).unwrap().len());

        // Dropped box or style in the same batch must not get trailing `Set` writes.
        let dropped_in_batch = vec![
            Write::Create {
                at: Vec::new(),
                id: 30,
                kind: LAYOUT_COMPONENT_KIND,
                parent: Some(ObjectRef::File(ObjectId(0))),
                after: None,
            },
            Write::Create {
                at: Vec::new(),
                id: 31,
                kind: LAYOUT_CSS_STYLE_KIND,
                parent: Some(ObjectRef::Id(30)),
                after: None,
            },
            Write::Drop {
                at: Vec::new(),
                id: 30,
                exit: None,
            },
        ];
        let dropped_ops = surface_row_operations(&dropped_in_batch, Some(5)).expect("dropped lowers");
        let dropped_no_overlay = surface_row_operations(&dropped_in_batch, None).expect("dropped plain lowers");
        assert_eq!(dropped_ops, dropped_no_overlay, "dropped overlay root must not receive trailing Set writes");
    }

    #[test]
    fn surface_script_event_heard_dispatches_unit_and_typed_scene3d_events() {
        const MAIN: &str = r##"
use scene3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  state ready = false
  state score = 0
  state active = false
  state picked = "none"

  action mark_ready
    ready = true

  action add_score(points: number)
    score = score + points

  action set_active(flag: boolean)
    active = flag

  action set_picked(name: string)
    picked = name

  view
    column
      text `ready=${ready ? "yes" : "no"} score=${score} active=${active ? "yes" : "no"} picked=${picked}` id="summary"
      scene3d "scripts/arena.luau" id="arena" width=320 height=200 press=mark_ready ready=mark_ready scored=add_score active_changed=set_active selected=set_picked
"##;
        const SCRIPT: &str = r##"
type Inputs = {}
type Events = {
  ready: Event,
  scored: Event<number>,
  active_changed: Event<boolean>,
  selected: Event<string>,
  unwired: Event,
}

return function(scene: Scene3D<Inputs, Events>)
  return {}
end
"##;
        let files = [("main.pr", MAIN), ("scripts/arena.luau", SCRIPT)];
        let header = primer_compile::Header { app: "app", experience: "scene3d_events", version: 1 };
        let (plan, names, _scene) = primer_compile::compile_with_scene(&files, "main", &header).expect("compile scene3d");
        let t = plan.tables();
        let home_comp = (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some("Home"))
            .expect("Home");
        let entry = t
            .entries
            .iter()
            .position(|e| matches!(e.on, primer_plan::On::Event(name) if t.string(name) == Some("opened")))
            .map(|at| primer_plan::EntryId(u32::try_from(at).unwrap()))
            .expect("opened entry");
        let mut known = nux_machine::Known::start(t).expect("known");
        for fact in [nux_machine::KnownFact::Here, nux_machine::KnownFact::Clear] {
            known.learn(nux_machine::KnownItem::Fact {
                fact,
                value: primer_plan::Value::Bool(true),
                changed: nux_machine::Moment(0),
                became_true: Some(nux_machine::Moment(0)),
            });
        }
        let trigger = nux_machine::Trigger::Event { name: "opened".to_owned(), fields: Vec::new() };
        let begun = nux_machine::begin(
            &plan,
            &nux_machine::Counts::new(&plan),
            &known,
            &nux_machine::Held::default(),
            entry,
            &trigger,
            nux_machine::Side::Client,
            nux_machine::Moment(0),
            nux_machine::RecordId(1),
            None,
        )
        .expect("begin");
        let start_event = nux_machine::Event {
            now: nux_machine::Moment(0),
            side: nux_machine::Side::Client,
            plan: plan.name(),
            generation: begun.record.generation(),
            kind: begun.event.kind,
        };
        let stepped = nux_machine::step(&plan, begun.record, nux_machine::View::default(), start_event);
        let mut record = stepped.record;
        let mut view = stepped.view;
        let instance = record.stack().last().expect("presented").instance;
        let state = view
            .instances
            .iter()
            .find(|one| one.instance == instance)
            .and_then(|one| one.state.as_ref())
            .expect("home state");
        let base = state.made_with.expect("command-created instance base");

        // Locate both the enclosing box created_id and the `Scene3d` node's created_id.
        let mut scene3d_box_id = None;
        let mut scene3d_node_id = None;
        for &element in plan.instance_content(home_comp) {
            let before = plan.instance_place(element).expect("place");
            let objects = t.element_objects_of(element).expect("objects");
            if let Some(pos) = objects.iter().position(|one| one.kind == SCENE3D_TYPE_KEY) {
                scene3d_box_id = Some(base + before);
                scene3d_node_id = Some(base + before + u64::try_from(pos).unwrap());
                break;
            }
        }
        let box_id = scene3d_box_id.expect("scene3d box id");
        let node_id = scene3d_node_id.expect("scene3d node id");
        assert_ne!(box_id, node_id, "Scene3d node must be distinct from its enclosing layout box");

        // Helper to step one script event through `surface_script_event_heard` into `nux_machine::step`.
        let mut dispatch = |created_id: u64, name: &str, payload: Option<primer_plan::Value>| {
            let kind = surface_script_event_heard(&plan, &view, home_comp, instance, created_id, name, payload)
                .unwrap_or_else(|e| panic!("dispatch {name} failed: {e:?}"));
            let ev = nux_machine::Event {
                now: nux_machine::Moment(1),
                side: nux_machine::Side::Client,
                plan: plan.name(),
                generation: record.generation(),
                kind,
            };
            let out = nux_machine::step(&plan, record.clone(), view.clone(), ev);
            record = out.record;
            view = out.view;
        };

        // Dispatch unit + Number + Bool from the `Scene3d` node ID, and Text from the enclosing box ID.
        dispatch(node_id, "ready", None);
        dispatch(node_id, "scored", Some(primer_plan::Value::Number(primer_plan::Number::new(25.0).unwrap())));
        dispatch(node_id, "active_changed", Some(primer_plan::Value::Bool(true)));
        dispatch(box_id, "selected", Some(primer_plan::Value::text("hero")));

        // Verify the machine updated every state reflected in the `summary` text binding.
        let summary_obj = names.object(home_comp, "summary").expect("summary object");
        let home_state = view
            .instances
            .iter()
            .find(|one| one.instance == instance)
            .and_then(|one| one.state.as_ref())
            .expect("updated home state");
        let summary_binding = t
            .bindings_of(home_comp)
            .unwrap()
            .iter()
            .position(|b| b.object == summary_obj && t.string(b.key) == Some("text"))
            .expect("summary text binding");
        assert_eq!(
            home_state.written.get(summary_binding).and_then(Option::as_ref),
            Some(&primer_plan::Value::text("ready=yes score=25 active=yes picked=hero")),
        );

        // Unwired, unknown, or built-in UI events (`tap` even when `press=` is wired) must return `Uncarried::NoHandler`.
        let err = surface_script_event_heard(&plan, &view, home_comp, instance, node_id, "unwired", None);
        assert!(matches!(err, Err(Uncarried::NoHandler { ref event, .. }) if event == "unwired"));
        let tap_err = surface_script_event_heard(&plan, &view, home_comp, instance, node_id, "tap", None);
        assert!(matches!(tap_err, Err(Uncarried::NoHandler { ref event, .. }) if event == "tap"));
        let tap_box_err = surface_script_event_heard(&plan, &view, home_comp, instance, box_id, "tap", None);
        assert!(matches!(tap_box_err, Err(Uncarried::NoHandler { ref event, .. }) if event == "tap"));
        // Undeclared video-named event on a `<scene3d>` without that `Scene3dEventSlot` still returns `NoHandler`.
        let undeclared_pause = surface_script_event_heard(&plan, &view, home_comp, instance, node_id, "pause", None);
        assert!(matches!(undeclared_pause, Err(Uncarried::NoHandler { ref event, .. }) if event == "pause"));
    }

    #[test]
    fn surface_script_event_heard_dispatches_declared_video_named_scene3d_events() {
        const MAIN: &str = r##"
use scene3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  state paused_hits = 0
  state playing_hits = 0
  state last_time = 0
  state last_dur = 0

  action on_pause
    paused_hits = paused_hits + 1

  action on_playing
    playing_hits = playing_hits + 1

  action on_time(secs: number)
    last_time = secs

  action on_dur(secs: number)
    last_dur = secs

  view
    column
      text `p=${paused_hits} pl=${playing_hits} t=${last_time} d=${last_dur}` id="summary"
      scene3d "scripts/timeline.luau" id="timeline" width=320 height=200 pause=on_pause playing=on_playing timeupdate=on_time durationchange=on_dur
"##;
        const SCRIPT: &str = r##"
type Inputs = {}
type Events = {
  pause: Event,
  playing: Event,
  timeupdate: Event<number>,
  durationchange: Event<number>,
}

return function(scene: Scene3D<Inputs, Events>)
  return {}
end
"##;
        let files = [("main.pr", MAIN), ("scripts/timeline.luau", SCRIPT)];
        let header = primer_compile::Header { app: "app", experience: "scene3d_video_names", version: 1 };
        let (plan, names, _scene) = primer_compile::compile_with_scene(&files, "main", &header).expect("compile scene3d");
        let t = plan.tables();
        let home_comp = (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some("Home"))
            .expect("Home");
        let entry = t
            .entries
            .iter()
            .position(|e| matches!(e.on, primer_plan::On::Event(name) if t.string(name) == Some("opened")))
            .map(|at| primer_plan::EntryId(u32::try_from(at).unwrap()))
            .expect("opened entry");
        let mut known = nux_machine::Known::start(t).expect("known");
        for fact in [nux_machine::KnownFact::Here, nux_machine::KnownFact::Clear] {
            known.learn(nux_machine::KnownItem::Fact {
                fact,
                value: primer_plan::Value::Bool(true),
                changed: nux_machine::Moment(0),
                became_true: Some(nux_machine::Moment(0)),
            });
        }
        let trigger = nux_machine::Trigger::Event { name: "opened".to_owned(), fields: Vec::new() };
        let begun = nux_machine::begin(
            &plan,
            &nux_machine::Counts::new(&plan),
            &known,
            &nux_machine::Held::default(),
            entry,
            &trigger,
            nux_machine::Side::Client,
            nux_machine::Moment(0),
            nux_machine::RecordId(1),
            None,
        )
        .expect("begin");
        let start_event = nux_machine::Event {
            now: nux_machine::Moment(0),
            side: nux_machine::Side::Client,
            plan: plan.name(),
            generation: begun.record.generation(),
            kind: begun.event.kind,
        };
        let stepped = nux_machine::step(&plan, begun.record, nux_machine::View::default(), start_event);
        let mut record = stepped.record;
        let mut view = stepped.view;
        let instance = record.stack().last().expect("presented").instance;
        let state = view
            .instances
            .iter()
            .find(|one| one.instance == instance)
            .and_then(|one| one.state.as_ref())
            .expect("home state");
        let base = state.made_with.expect("command-created instance base");

        let mut scene3d_node_id = None;
        for &element in plan.instance_content(home_comp) {
            let before = plan.instance_place(element).expect("place");
            let objects = t.element_objects_of(element).expect("objects");
            if let Some(pos) = objects.iter().position(|one| one.kind == SCENE3D_TYPE_KEY) {
                scene3d_node_id = Some(base + before + u64::try_from(pos).unwrap());
                break;
            }
        }
        let node_id = scene3d_node_id.expect("scene3d node id");

        let mut dispatch = |name: &str, payload: Option<primer_plan::Value>| {
            let kind = surface_script_event_heard(&plan, &view, home_comp, instance, node_id, name, payload)
                .unwrap_or_else(|e| panic!("dispatch {name} failed: {e:?}"));
            let ev = nux_machine::Event {
                now: nux_machine::Moment(1),
                side: nux_machine::Side::Client,
                plan: plan.name(),
                generation: record.generation(),
                kind,
            };
            let out = nux_machine::step(&plan, record.clone(), view.clone(), ev);
            record = out.record;
            view = out.view;
        };

        dispatch("pause", None);
        dispatch("playing", None);
        dispatch("timeupdate", Some(primer_plan::Value::Number(primer_plan::Number::new(12.5).unwrap())));
        dispatch("durationchange", Some(primer_plan::Value::Number(primer_plan::Number::new(60.0).unwrap())));

        let summary_obj = names.object(home_comp, "summary").expect("summary object");
        let home_state = view
            .instances
            .iter()
            .find(|one| one.instance == instance)
            .and_then(|one| one.state.as_ref())
            .expect("updated home state");
        let summary_binding = t
            .bindings_of(home_comp)
            .unwrap()
            .iter()
            .position(|b| b.object == summary_obj && t.string(b.key) == Some("text"))
            .expect("summary text binding");
        assert_eq!(
            home_state.written.get(summary_binding).and_then(Option::as_ref),
            Some(&primer_plan::Value::text("p=1 pl=1 t=12.5 d=60")),
        );
    }

    #[test]
    fn surface_step_flights_emits_zero_nxcb() {
        let copies = [SurfaceFlightCopy {
            record_id: 77,
            key: 1,
            size_mode: FlightSizeMode::Scale,
            element_id: 10,
            from_id: 10,
            to_id: 20,
            anchor_id: 20,
            from_row_root: None,
            to_row_root: None,
            fade: (0.0, 1.0),
            root_opacity: (1.0, 1.0),
            held_under_upper_fade: None,
            corners: Some([[4.0, 8.0, 12.0, 16.0], [14.0, 18.0, 22.0, 26.0]]),
        }];
        let step_ops = surface_step_flights_operations(&copies, 0.5).expect("step flights");
        assert_eq!(step_ops.len(), 6);
        assert!(
            step_ops.iter().all(|op| matches!(op, Operation::SetCreated { id: 77, .. })),
            "flight stepping must use direct SetCreated without NXCB commands: {step_ops:?}"
        );
        assert!(matches!(
            step_ops[0],
            Operation::SetCreated {
                property: LIVE_FLIGHT_PROGRESS_PROPERTY_KEY,
                value: Written::Number(v),
                ..
            } if (v - 0.5).abs() < 1e-6
        ));
        assert!(matches!(
            step_ops[1],
            Operation::SetCreated {
                property: LIVE_FLIGHT_FADE_PROPERTY_KEY,
                value: Written::Number(v),
                ..
            } if (v - 0.5).abs() < 1e-6
        ));
        assert!(matches!(
            step_ops[2],
            Operation::SetCreated {
                property,
                value: Written::Number(v),
                ..
            } if property == LIVE_FLIGHT_CORNER_KEYS[0] && (v - 9.0).abs() < 1e-6
        ));
    }

    #[test]
    fn surface_opacity_uses_direct_set_created_unless_root_has_property_transition() {
        const SOURCE: &str = r##"
routes nav
  plain "/"
  eased "/eased"

event client opened()

component App
  on opened
    open_both
  action open_both
    nav = push(push(nav, path("plain")), path("eased"))
  view
    for e in stack(nav) key=e.id
      if e.name == "plain"
        Plain presentation="fade"
      if e.name == "eased"
        Eased presentation="fade"

component Plain
  view
    column id="plain_root" opacity=0.8 width=390 height=844
      text "Plain"

component Eased
  state dimmed = false
  action toggle
    dimmed = not dimmed
  view
    column id="eased_root" opacity=(dimmed ? 0.5 : 0.8) transition="opacity 200ms" width=390 height=844
      button press=toggle
        text "Eased"
"##;
        let files = [("main.pr", SOURCE)];
        let header = primer_compile::Header { app: "app", experience: "opacity_direct", version: 1 };
        let (plan, _names, _scene) = primer_compile::compile_with_scene(&files, "main", &header).expect("compile");
        let t = plan.tables();
        let plain_comp = (0..t.components.len())
            .map(|i| ComponentId(i as u32))
            .find(|&c| t.string(t.components[c.index()].name) == Some("Plain"))
            .expect("Plain");
        let eased_comp = (0..t.components.len())
            .map(|i| ComponentId(i as u32))
            .find(|&c| t.string(t.components[c.index()].name) == Some("Eased"))
            .expect("Eased");

        let entry = t
            .entries
            .iter()
            .position(|e| matches!(e.on, primer_plan::On::Event(name) if t.string(name) == Some("opened")))
            .map(|at| primer_plan::EntryId(u32::try_from(at).unwrap()))
            .expect("opened entry");
        let mut known = nux_machine::Known::start(t).expect("known");
        for fact in [nux_machine::KnownFact::Here, nux_machine::KnownFact::Clear] {
            known.learn(nux_machine::KnownItem::Fact {
                fact,
                value: primer_plan::Value::Bool(true),
                changed: nux_machine::Moment(0),
                became_true: Some(nux_machine::Moment(0)),
            });
        }
        let trigger = nux_machine::Trigger::Event { name: "opened".to_owned(), fields: Vec::new() };
        let begun = nux_machine::begin(
            &plan,
            &nux_machine::Counts::new(&plan),
            &known,
            &nux_machine::Held::default(),
            entry,
            &trigger,
            nux_machine::Side::Client,
            nux_machine::Moment(0),
            nux_machine::RecordId(1),
            None,
        )
        .expect("begin");
        let start_event = nux_machine::Event {
            now: nux_machine::Moment(0),
            side: nux_machine::Side::Client,
            plan: plan.name(),
            generation: begun.record.generation(),
            kind: begun.event.kind,
        };
        let stepped = nux_machine::step(&plan, begun.record, nux_machine::View::default(), start_event);
        let stack = stepped.record.stack();
        assert_eq!(stack.len(), 2);
        let plain_iv = stepped
            .view
            .instances
            .iter()
            .find(|one| one.instance == stack[0].instance)
            .expect("Plain view");
        let eased_iv = stepped
            .view
            .instances
            .iter()
            .find(|one| one.instance == stack[1].instance)
            .expect("Eased view");

        let plain_ops = surface_opacity_operations(&plan, plain_comp, plain_iv, 0.5).expect("plain opacity");
        assert_eq!(plain_ops.len(), 1);
        assert!(
            matches!(
                plain_ops[0],
                Operation::SetCreated { ref path, property: WORLD_OPACITY_PROPERTY_KEY, value: Written::Number(v), .. }
                    if path.is_empty() && (v - 0.4).abs() < 1e-6
            ),
            "non-transition root must use direct SetCreated without NXCB: {plain_ops:?}"
        );

        let eased_ops = surface_opacity_operations(&plan, eased_comp, eased_iv, 0.5).expect("eased opacity");
        assert_eq!(eased_ops.len(), 1);
        assert!(
            matches!(&eased_ops[0], Operation::Commands { path, buffer } if path.is_empty() && !buffer.is_empty()),
            "root with PropertyTransition must fall back to immediate Commands batch: {eased_ops:?}"
        );
    }
}
