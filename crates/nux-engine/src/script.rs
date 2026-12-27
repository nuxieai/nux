//! Flat scripting table (`ScriptTable`) orchestrating host-supplied
//! [`ExternalScriptBackend`] instances (e.g. `nux-scripting::EngineScriptHost`).
//!
//! Supports `ScriptedDrawable` (603), `ScriptedLayout` (637), `ScriptedPathEffect` (640),
//! `ScriptedTransitionCondition` (647), `ScriptedInterpolator` (972), and `ScriptInput*`
//! (611/626/627/631), managing asset storage, input binding, pointer/wheel capture,
//! event emission, cursor overrides, and haptic lifecycle while delegating all Luau
//! execution to the unified host backend.

use std::cell::RefCell;
use std::rc::Rc;

use nux_kernels::math::mat2d::Mat2D;
#[cfg(feature = "scripting-luau")]
use nux_luau_vm::Limits;
use nux_render_api::{ColorInt, Factory, Mat2D as RenderMat2D, RenderImage, Renderer};

use crate::compact_map::{
    CompactStringHashMap, CompactStringU32Map, CompactU64HashMap, CompactU64HashSet,
    CompactU64Set,
};
use crate::haptic::{NestedHapticEvent, ScriptHapticRequest, push_coalesced_script_haptic};
use crate::id::{NodeIdx, ObjectRef, ScriptId, VideoId};
use crate::layout::CursorStyle;
use crate::nxcb::BorrowedValue;
use crate::scene3d::{
    MAX_PENDING_SCENE3D_EVENTS, MAX_SCENE3D_PENDING_EVENT_BYTES, PROP_SCENE3D_EVENT_PAYLOAD_KIND,
    ScriptEventPayload, ScriptEventReport, script_event_bytes,
};
use crate::tree::{NodeFlags, TreeTable};
use crate::video::ScriptVideoBridge;

pub const TYPE_SCRIPTED_DRAWABLE: u16 = 603;
pub const TYPE_SCRIPT_INPUT_NUMBER: u16 = 611;
pub const TYPE_SCRIPT_INPUT_TRIGGER: u16 = 618;
pub const TYPE_SCRIPT_INPUT_ARTBOARD: u16 = 621;
pub const TYPE_SCRIPT_INPUT_COLOR: u16 = 626;
pub const TYPE_SCRIPT_INPUT_STRING: u16 = 627;
pub const TYPE_SCRIPT_INPUT_BOOLEAN: u16 = 631;
pub const TYPE_SCRIPT_INPUT_IMAGE: u16 = 60008;
pub const TYPE_SCRIPT_INPUT_VIDEO: u16 = 60009;
pub const TYPE_SCRIPT_INPUT_MODEL3D: u16 = 63102;
pub const TYPE_SCRIPT_INPUT_MATERIAL3D: u16 = 63103;
pub const TYPE_SCRIPTED_LAYOUT: u16 = 637;
pub const TYPE_SCRIPTED_PATH_EFFECT: u16 = 640;
pub const TYPE_SCRIPTED_TRANSITION_CONDITION: u16 = 647;
pub const TYPE_SCRIPTED_INTERPOLATOR: u16 = 972;

pub const PROP_COMPONENT_NAME: u16 = 4;
pub const PROP_CUSTOM_NUMBER_VALUE: u16 = 243;
pub const PROP_CUSTOM_BOOL_VALUE: u16 = 245;
pub const PROP_CUSTOM_STRING_VALUE: u16 = 246;
pub const PROP_CUSTOM_COLOR_VALUE: u16 = 836;
pub const PROP_CUSTOM_TRIGGER_VALUE: u16 = 870;
pub const PROP_SCRIPTED_DRAWABLE_ASSET_ID: u16 = 848;
pub const PROP_SCRIPT_INPUT_ARTBOARD_ID: u16 = 876;
pub const PROP_SCRIPT_INPUT_IMAGE_ASSET_ID: u16 = 60048;
pub const PROP_SCRIPT_INPUT_VIDEO_ASSET_ID: u16 = 60049;
pub const PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID: u16 = 63111;
pub const PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID: u16 = 63112;
pub const PROP_SCRIPTED_PATH_EFFECT_ASSET_ID: u16 = 912;
pub const PROP_SCRIPTED_TRANSITION_ASSET_ID: u16 = 931;
pub const PROP_SCRIPTED_INTERPOLATOR_ASSET_ID: u16 = 1015;

/// Default instruction-budget cap per single `<scene3d>` callback invocation.
pub const DEFAULT_SCRIPT_STEP_BUDGET: u64 = 500_000;
/// Default heap memory cap per `<scene3d>` Luau VM (32 MiB).
pub const DEFAULT_SCRIPT_VM_MEMORY_BYTES: usize = 32 * 1024 * 1024;

/// Hardened `nux_luau_vm::Limits` used by `Scene3dTable`.
#[cfg(feature = "scripting-luau")]
pub fn hardened_luau_limits() -> Limits {
    Limits {
        max_calls: 10_000,
        max_reentry: 16,
        max_memory_bytes: Some(DEFAULT_SCRIPT_VM_MEMORY_BYTES),
        ..Limits::default()
    }
}

/// Phase of a pointer event dispatched to a scripted drawable or `<scene3d>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptPointerPhase {
    Down,
    Move,
    Up,
    Cancel,
}

/// Outcome of dispatching a pointer or wheel event to a script node.
/// Separates gesture capture/consumption from visual dirtying so static
/// controllers that mutate scene state without consuming an event still
/// trigger a redraw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScriptPointerDispatch {
    pub captured: Option<NodeIdx>,
    pub dirtied: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ScriptProtocol {
    Drawable = 0,
    Layout = 1,
    PathEffect = 2,
    TransitionCondition = 3,
    Interpolator = 4,
}

/// Explicit reference to a runtime asset either by numeric `asset_id` or by
/// name/path string, keeping explicit numeric IDs distinct from asset names
/// that happen to start with `#`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptAssetRef {
    Id(u32),
    Name(String),
}

impl ScriptAssetRef {
    #[inline]
    pub fn matches_asset(&self, asset_id: u32, name: &str) -> bool {
        match self {
            Self::Id(id) => *id == asset_id,
            Self::Name(n) => !name.is_empty() && n == name,
        }
    }

    pub fn display_label(&self) -> String {
        match self {
            Self::Id(id) => format!("#{id}"),
            Self::Name(n) => n.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScriptInputValue {
    Number(f64),
    Bool(bool),
    String(String),
    Color(ColorInt),
    Artboard(Option<String>),
    Image(Option<ScriptAssetRef>),
    Video(Option<ScriptAssetRef>),
    Model3d(Option<ScriptAssetRef>),
    Material3d(Option<ScriptAssetRef>),
    Trigger(u32),
}

/// Frozen artboard template exposed to Luau `Input<Artboard>` (`ScriptInputArtboard`).
#[derive(Clone, Debug)]
pub struct ScriptArtboardTemplate {
    pub name: String,
    pub width: f32,
    pub height: f32,
    pub init_batches: Vec<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptError {
    VmInit(String),
    LoadFailed(String),
    Runtime(String),
    BudgetExceeded,
    MissingAsset(u32),
    Unsupported,
}

/// Host-supplied script instance (e.g. `nux-scripting::EngineScriptHost` with
/// full 2D Canvas, GPU Canvas Ore, Audio, Image, Font, and security-limit support).
pub trait ExternalScriptInstance {
    fn read_number_field(&self, _name: &str) -> Option<f64> {
        None
    }
    fn set_number(&mut self, name: &str, value: f64);
    fn set_bool(&mut self, name: &str, value: bool);
    fn set_string(&mut self, name: &str, value: &str);
    fn set_color(&mut self, name: &str, value: ColorInt);
    fn set_artboard(&mut self, name: &str, template: Option<ScriptArtboardTemplate>);
    fn set_artboard_with_init(
        &mut self,
        name: &str,
        template: Option<ScriptArtboardTemplate>,
        _init: Option<Rc<dyn Fn(&mut crate::scene::Scene)>>,
    ) {
        self.set_artboard(name, template);
    }
    fn set_image(&mut self, _name: &str, _image: Option<Rc<dyn RenderImage>>) {}
    fn set_video(&mut self, _name: &str, _video: Option<Rc<RefCell<ScriptVideoBridge>>>) {}
    fn call_trigger(&mut self, _name: &str) {}
    fn init(&mut self) -> Result<bool, ScriptError>;
    fn advance(&mut self, dt: f32) -> Result<bool, ScriptError>;
    fn evaluate_condition(&mut self) -> Result<bool, ScriptError> {
        Ok(false)
    }
    fn evaluate_interpolator(&mut self, factor: f32) -> Result<f32, ScriptError> {
        Ok(factor)
    }
    fn measure(&mut self, _max_w: f32, _max_h: f32) -> Result<(f32, f32), ScriptError> {
        Ok((0.0, 0.0))
    }
    fn resize(&mut self, _width: f32, _height: f32) {}
    /// Sync initial logical dimensions before `init()` so `context:size()` is ready immediately.
    fn set_context_size(&mut self, _width: f32, _height: f32) {}
    /// Update the display pixel ratio reported by `context:pixelRatio()`.
    fn set_pixel_ratio(&mut self, _scale: f32) {}
    /// Update the active keyboard modifier bitmask (`SHIFT=1, CTRL=2, ALT=4, META=8`)
    /// delivered on subsequent `pointer_event` calls.
    fn set_pointer_modifiers(&mut self, _modifiers: u8) {}
    /// Drain any outbound `context:emit(name, payload?)` events queued since the last drain.
    fn drain_emitted_events(&mut self) -> Vec<(String, ScriptEventPayload)> {
        Vec::new()
    }
    /// Take any pending desktop cursor override set via `context:setCursor(keyword?)`.
    fn take_cursor_override(&mut self) -> Option<Option<CursorStyle>> {
        None
    }
    /// Drain any outbound `context:haptic(...)` / `context:stopHaptics()` requests
    /// queued since the last drain.
    fn drain_haptic_requests(&mut self) -> Vec<ScriptHapticRequest> {
        Vec::new()
    }
    /// Drain any haptic commands or scope-teardown events forwarded from nested
    /// `Input<Component>` sub-scenes owned by this script instance.
    fn drain_nested_haptic_events(&mut self) -> Vec<NestedHapticEvent> {
        Vec::new()
    }
    /// Returns `true` (and resets the flag) if a script callback faulted since
    /// the last check — including non-resource Luau errors caught internally by
    /// the VM — so `ScriptTable` can abort unpublished nested haptics and stop
    /// active nested owners.
    fn take_callback_faulted(&mut self) -> bool {
        false
    }
    /// Returns `true` when this script defines an `advance(self, dt)` callback.
    fn has_advance_handler(&self) -> bool {
        false
    }
    /// Returns `true` when this script defines a `draw(self, renderer)` callback.
    fn has_draw_handler(&self) -> bool {
        true
    }
    /// Returns `true` when this script defines at least one pointer handler
    /// (`pointerDown`, `pointerMove`, `pointerUp`, or `pointerCancel`/`pointerExit`).
    fn has_pointer_handler(&self) -> bool {
        false
    }
    /// Returns `true` when this script defines a wheel/scroll handler
    /// (`pointerWheel` or `pointerScroll`).
    fn has_wheel_handler(&self) -> bool {
        false
    }
    /// Dispatch a local-space pointer event to the script. Returns `(invoked, consumed)`
    /// where `invoked` is true only when the script actually defined and ran the handler
    /// and `consumed` is true when it explicitly consumed/captured the gesture.
    fn pointer_event(
        &mut self,
        _phase: ScriptPointerPhase,
        _pointer_id: i32,
        _local_x: f32,
        _local_y: f32,
        _dx: f32,
        _dy: f32,
    ) -> (bool, bool) {
        (false, false)
    }
    /// Dispatch a local-space wheel/scroll event to the script. Returns `(invoked, handled)`.
    fn pointer_wheel(&mut self, _local_x: f32, _local_y: f32, _dx: f32, _dy: f32) -> (bool, bool) {
        (false, false)
    }
    fn draw(&mut self, renderer: &mut dyn Renderer, factory: &mut dyn Factory);
}

/// Optional host-supplied script backend attached to a [`ScriptTable`].
/// Keeps `nux-engine` free of `nux-scripting` / `mechanical_port` dependencies
/// while allowing hosts to plug in full `ScriptVm` + GPU Canvas Ore support.
pub trait ExternalScriptBackend {
    fn instantiate(
        &mut self,
        asset_id: u32,
        name: &str,
        bytecode: &[u8],
        protocol: ScriptProtocol,
    ) -> Result<Box<dyn ExternalScriptInstance>, ScriptError>;

    /// Instantiate with initial logical box dimensions and display pixel ratio already
    /// seeded into `context` before invoking the script generator factory.
    #[allow(clippy::too_many_arguments)]
    fn instantiate_with_context(
        &mut self,
        asset_id: u32,
        name: &str,
        bytecode: &[u8],
        protocol: ScriptProtocol,
        width: f32,
        height: f32,
        pixel_ratio: f32,
    ) -> Result<Box<dyn ExternalScriptInstance>, ScriptError> {
        let mut inst = self.instantiate(asset_id, name, bytecode, protocol)?;
        inst.set_pixel_ratio(pixel_ratio);
        inst.set_context_size(width, height);
        Ok(inst)
    }

    /// Optional per-player Luau audio processor installer shared with `<scene3d>`
    /// and exposed to hosts via [`crate::player::EnginePlayer::audio_processor_mixer`].
    #[cfg(feature = "scripting-luau")]
    fn audio_processor_installer(
        &self,
    ) -> Option<Rc<dyn crate::audio::ExternalAudioProcessorInstaller>> {
        None
    }

    /// Poll main-thread audio processor notifications, failure states, and
    /// retired processor VM drops (called once per scene advance even when no
    /// `<canvas>` script defines an `advance` callback).
    fn poll_audio(&mut self) {}

    /// Notify the scripting VM that a new top-level render frame has begun so
    /// cross-frame `Path:reset()` rebuilds can safely reuse their backend
    /// `RenderPath` while same-frame rebuilds still allocate a fresh path.
    fn begin_render_frame(&mut self) {}
}

struct ScriptAsset {
    name: String,
    /// Original incoming payload bytes for fast unchanged-asset short-circuiting.
    raw_bytecode: Vec<u8>,
    bytecode: Vec<u8>,
}

/// One live script node instance in [`ScriptTable`].
pub struct ScriptEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner_object_ref: Option<ObjectRef>,
    pub haptic_owner_id: u64,
    has_nested_haptics: bool,
    pub protocol: ScriptProtocol,
    pub asset_id: u32,
    pub initialized: bool,
    pub init_attempted: bool,
    pending_reinit: bool,
    pub solved_width: f32,
    pub solved_height: f32,
    staged_size: Option<(f32, f32)>,
    pub pixel_ratio_dirty: bool,
    pub last_owes_time: bool,
    pub needs_advance: bool,
    pub inputs: nux_render_api::compact_hash_map::CompactStringHashMap<ScriptInputValue>,
    video_inputs: CompactStringHashMap<Rc<RefCell<ScriptVideoBridge>>>,
    external: Option<Box<dyn ExternalScriptInstance>>,
    pub last_error: Option<ScriptError>,
}

impl ScriptEntry {
    fn new(node: NodeIdx, owner_object_ref: Option<ObjectRef>, protocol: ScriptProtocol) -> Self {
        Self {
            alive: true,
            node,
            owner_object_ref,
            haptic_owner_id: 0,
            has_nested_haptics: false,
            protocol,
            asset_id: u32::MAX,
            initialized: false,
            init_attempted: false,
            pending_reinit: false,
            solved_width: 0.0,
            solved_height: 0.0,
            staged_size: None,
            pixel_ratio_dirty: false,
            last_owes_time: false,
            needs_advance: false,
            inputs: nux_render_api::compact_hash_map::CompactStringHashMap::new(),
            video_inputs: CompactStringHashMap::new(),
            external: None,
            last_error: None,
        }
    }

    #[inline]
    fn has_any_instance(&self) -> bool {
        self.external.is_some()
    }

    #[inline]
    pub fn has_live_instance(&self) -> bool {
        self.alive && self.initialized && self.has_any_instance()
    }

    #[inline]
    fn can_advance(&self) -> bool {
        self.external
            .as_ref()
            .is_some_and(|ext| ext.has_advance_handler())
    }

    /// Returns `true` when this script is live, initialized, and exposes at
    /// least one pointer callback (`pointerDown`/`Move`/`Up`/`Cancel`/`Exit`).
    pub fn has_pointer_handler(&self) -> bool {
        if !self.alive || !self.initialized {
            return false;
        }
        self.external
            .as_ref()
            .is_some_and(|ext| ext.has_pointer_handler())
    }

    /// Returns `true` when this script is live, initialized, and exposes a
    /// wheel/scroll callback (`pointerWheel` or `pointerScroll`).
    pub fn has_wheel_handler(&self) -> bool {
        if !self.alive || !self.initialized {
            return false;
        }
        self.external
            .as_ref()
            .is_some_and(|ext| ext.has_wheel_handler())
    }
}

struct ScriptInputSlot {
    alive: bool,
    owner_script: ScriptId,
    name: String,
    value: ScriptInputValue,
    hidden_video: VideoId,
}

struct ScriptEventSlotEntry {
    alive: bool,
    owner: ScriptId,
    name: String,
    payload_kind: u8,
}

/// Statistics returned by [`ScriptTable::advance`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScriptAdvanceStats {
    pub scripts_advanced: usize,
    pub owes_time: bool,
}

/// Flat script runtime orchestrating a host-supplied [`ExternalScriptBackend`].
pub struct ScriptTable {
    external_backend: Option<Box<dyn ExternalScriptBackend>>,
    artboard_templates: Rc<RefCell<CompactStringHashMap<ScriptArtboardTemplate>>>,
    image_assets: Rc<RefCell<CompactStringHashMap<Rc<dyn RenderImage>>>>,
    image_assets_by_id: Rc<RefCell<CompactU64HashMap<u32, Rc<dyn RenderImage>>>>,
    image_name_owners: CompactStringU32Map<u32>,
    image_id_to_name: CompactU64HashMap<u32, String>,
    video_bridges: CompactU64HashMap<VideoId, Rc<RefCell<ScriptVideoBridge>>>,
    scene_initializer: Option<Rc<dyn Fn(&mut crate::scene::Scene)>>,

    assets: CompactU64HashMap<u32, ScriptAsset>,
    scripts: Vec<ScriptEntry>,
    free_scripts: Vec<ScriptId>,
    input_slots: Vec<ScriptInputSlot>,
    free_input_slots: Vec<u32>,
    event_slots: Vec<ScriptEventSlotEntry>,
    free_event_slots: Vec<u32>,
    pending_events: Vec<ScriptEventReport>,
    pending_event_bytes: usize,
    pending_cursor_override: Option<(NodeIdx, Option<CursorStyle>)>,
    pending_haptic_order: Vec<ScriptId>,
    pending_haptics: CompactU64HashMap<ScriptId, Vec<ScriptHapticRequest>>,
    stopped_haptic_owners: Vec<u64>,
    pending_nested_haptics: Vec<(ScriptId, Vec<NestedHapticEvent>)>,
    stopped_nested_scripts: CompactU64Set,
    pixel_ratio: f32,
    pointer_modifiers: u8,
    /// Active captured pointer gestures keyed by `pointer_id`:
    /// `pointer_id -> (script_id, node_idx, last_local_x, last_local_y)`.
    captured_pointers: CompactU64HashMap<i32, (ScriptId, NodeIdx, f32, f32)>,
    /// Pointer IDs currently pressed (down), used to allow `pointerMove` capture promotion
    /// without locking hover moves that have no active press.
    active_pointers: CompactU64HashSet<i32>,
    /// Last delivered local position per `(pointer_id, ScriptId)`, tracked
    /// independently of capture ownership so non-captured move/up receive real deltas.
    last_pointer_positions: CompactU64HashMap<(i32, ScriptId), (f32, f32)>,
}

impl ScriptTable {
    pub fn new() -> Self {
        Self {
            external_backend: None,
            artboard_templates: Rc::new(RefCell::new(CompactStringHashMap::new())),
            image_assets: Rc::new(RefCell::new(CompactStringHashMap::new())),
            image_assets_by_id: Rc::new(RefCell::new(CompactU64HashMap::new())),
            image_name_owners: CompactStringU32Map::new(),
            image_id_to_name: CompactU64HashMap::new(),
            video_bridges: CompactU64HashMap::new(),
            scene_initializer: None,
            assets: CompactU64HashMap::new(),
            scripts: Vec::new(),
            free_scripts: Vec::new(),
            input_slots: Vec::new(),
            free_input_slots: Vec::new(),
            event_slots: Vec::new(),
            free_event_slots: Vec::new(),
            pending_events: Vec::new(),
            pending_event_bytes: 0,
            pending_cursor_override: None,
            pending_haptic_order: Vec::new(),
            pending_haptics: CompactU64HashMap::new(),
            stopped_haptic_owners: Vec::new(),
            pending_nested_haptics: Vec::new(),
            stopped_nested_scripts: CompactU64Set::new(),
            pixel_ratio: 1.0,
            pointer_modifiers: 0,
            captured_pointers: CompactU64HashMap::new(),
            active_pointers: CompactU64HashSet::new(),
            last_pointer_positions: CompactU64HashMap::new(),
        }
    }

    /// Update keyboard modifier bitmask forwarded onto Luau `PointerEvent`s.
    pub fn set_pointer_modifiers(&mut self, modifiers: u8) {
        self.pointer_modifiers = modifiers;
    }

    /// Attach an optional external script backend (e.g. `nux-scripting::ScriptVm`).
    pub fn set_external_backend(&mut self, backend: Box<dyn ExternalScriptBackend>) {
        self.external_backend = Some(backend);
        for s in &mut self.scripts {
            if s.alive && !s.has_any_instance() {
                s.init_attempted = false;
                if matches!(s.last_error, Some(ScriptError::Unsupported)) {
                    s.last_error = None;
                }
            }
        }
        self.instantiate_pending();
    }

    /// Attach a callback that syncs owning file assets (fonts, images, videos, scripts,
    /// artboard templates) into nested `Input<Artboard>` scenes.
    pub fn set_scene_initializer(&mut self, init: Rc<dyn Fn(&mut crate::scene::Scene)>) {
        self.scene_initializer = Some(init);
    }

    /// True if any live script entry in this table has an initialized runtime instance.
    pub fn has_initialized_script(&self) -> bool {
        self.scripts.iter().any(ScriptEntry::has_live_instance)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.scripts.is_empty()
    }

    /// Advance the scripting VM's render-frame counter once per top-level frame.
    pub fn begin_render_frame(&mut self) {
        if let Some(backend) = self.external_backend.as_mut() {
            backend.begin_render_frame();
        }
    }

    /// Register or update a committed artboard template by name for `ScriptInputArtboard`,
    /// rearming any failed uninitialized scripts bound to `template.name`.
    pub fn register_artboard_template(&mut self, template: ScriptArtboardTemplate) {
        let name = template.name.clone();
        self.artboard_templates
            .borrow_mut()
            .insert(name.clone(), template);
        for s in &mut self.scripts {
            if !s.alive || s.has_any_instance() || !s.init_attempted {
                continue;
            }
            let binds_artboard = s.inputs.values().any(
                |val| matches!(val, ScriptInputValue::Artboard(Some(bound)) if bound == &name),
            );
            if binds_artboard {
                s.init_attempted = false;
            }
        }
    }

    /// Register or update a decoded image asset by name for `ScriptInputImage`,
    /// pushing it into any already-live external script instances bound to `name`
    /// and rearming failed uninitialized scripts waiting on that image.
    pub fn register_image_asset(&mut self, name: String, image: Rc<dyn RenderImage>) {
        if !name.is_empty() {
            if let Some(prev_owner) = self.image_name_owners.remove(&name)
                && self.image_id_to_name.get(&prev_owner).map(String::as_str) == Some(name.as_str())
            {
                self.image_id_to_name.remove(&prev_owner);
            }
            self.image_assets
                .borrow_mut()
                .insert(name.clone(), Rc::clone(&image));
        }
        self.notify_image_asset_registered(
            None,
            (!name.is_empty()).then_some(name.as_str()),
            &image,
        );
    }

    /// Update decoded pixels for an existing `asset_id` while preserving any
    /// previously bound name alias (matching [`crate::media::MediaTable::register_image`]).
    pub fn update_image_asset_by_id(&mut self, asset_id: u32, image: Rc<dyn RenderImage>) {
        let existing_name = self.image_id_to_name.get(&asset_id).cloned();
        self.register_image_asset_with_id(asset_id, existing_name, image);
    }

    /// Sync [`NodeFlags::INTERACTIVE_SCRIPT`] on every alive script node for
    /// pointer down/move/up/cancel hit-testing. Returns `true` if any live script
    /// node exposes a pointer handler.
    pub fn sync_interactive_flags(&self, tree: &mut TreeTable) -> bool {
        let mut any_interactive = false;
        for s in &self.scripts {
            if !s.alive || !tree.is_idx_alive(s.node) {
                continue;
            }
            let interactive = s.has_pointer_handler();
            any_interactive |= interactive;
            tree.set_flag(s.node, NodeFlags::INTERACTIVE_SCRIPT, interactive);
        }
        any_interactive
    }

    /// Sync [`NodeFlags::INTERACTIVE_SCRIPT`] on a single live script node in O(1).
    pub fn sync_interactive_flag_for(&self, id: ScriptId, tree: &mut TreeTable) -> bool {
        let Some(s) = self.scripts.get(id.as_usize()) else {
            return false;
        };
        if !s.alive || !tree.is_idx_alive(s.node) {
            return false;
        }
        let interactive = s.has_pointer_handler();
        tree.set_flag(s.node, NodeFlags::INTERACTIVE_SCRIPT, interactive);
        interactive
    }

    /// Sync [`NodeFlags::INTERACTIVE_SCRIPT`] on every alive script node for
    /// wheel/scroll hit-testing so wheel-only canvases receive scroll events
    /// without intercepting unrelated touch/mouse pointer phases.
    pub fn sync_wheel_interactive_flags(&self, tree: &mut TreeTable) -> bool {
        let mut any_wheel = false;
        for s in &self.scripts {
            if !s.alive || !tree.is_idx_alive(s.node) {
                continue;
            }
            let wheel = s.has_wheel_handler();
            any_wheel |= wheel;
            tree.set_flag(s.node, NodeFlags::INTERACTIVE_SCRIPT, wheel);
        }
        any_wheel
    }

    #[cfg(test)]
    pub(crate) fn image_identity_by_name(&self, name: &str) -> Option<usize> {
        self.image_assets
            .borrow()
            .get(name)
            .map(|i| i.image_identity())
    }

    /// Register or update a decoded image asset by numeric `asset_id` (and optional `name`)
    /// for `ScriptInputImage`, preserving distinct identities for unnamed or duplicate-name assets
    /// and removing stale name aliases in O(1) when `asset_id` is renamed.
    pub fn register_image_asset_with_id(
        &mut self,
        asset_id: u32,
        name: Option<String>,
        image: Rc<dyn RenderImage>,
    ) {
        let clean_name = name.filter(|n| !n.is_empty());
        let new_id = image.image_identity();
        let prev_name = self.image_id_to_name.get(&asset_id).map(String::as_str);
        let unchanged_id = self
            .image_assets_by_id
            .borrow()
            .get(&asset_id)
            .is_some_and(|prev| prev.image_identity() == new_id);
        let unchanged_name = match clean_name.as_deref() {
            Some(n) => {
                self.image_name_owners.get(n) == Some(asset_id)
                    && self
                        .image_assets
                        .borrow()
                        .get(n)
                        .is_some_and(|prev| prev.image_identity() == new_id)
            }
            None => true,
        };
        if unchanged_id && prev_name == clean_name.as_deref() && unchanged_name {
            return;
        }
        if let Some(old_name) = self.image_id_to_name.remove(&asset_id)
            && Some(old_name.as_str()) != clean_name.as_deref()
            && self.image_name_owners.get(&old_name) == Some(asset_id)
        {
            self.image_name_owners.remove(&old_name);
            self.image_assets.borrow_mut().remove(&old_name);
            for s in &mut self.scripts {
                if !s.alive {
                    continue;
                }
                if let Some(ext) = s.external.as_mut() {
                    for (input_name, val) in &s.inputs {
                        if matches!(
                            val,
                            ScriptInputValue::Image(Some(ScriptAssetRef::Name(bound)))
                                if bound == &old_name
                        ) {
                            ext.set_image(input_name, None);
                        }
                    }
                }
            }
        }
        self.image_assets_by_id
            .borrow_mut()
            .insert(asset_id, Rc::clone(&image));
        if let Some(ref n) = clean_name {
            if let Some(prev_owner) = self.image_name_owners.insert(n.clone(), asset_id)
                && prev_owner != asset_id
                && self.image_id_to_name.get(&prev_owner).map(String::as_str) == Some(n.as_str())
            {
                self.image_id_to_name.remove(&prev_owner);
            }
            self.image_id_to_name.insert(asset_id, n.clone());
            self.image_assets
                .borrow_mut()
                .insert(n.clone(), Rc::clone(&image));
        }
        self.notify_image_asset_registered(Some(asset_id), clean_name.as_deref(), &image);
    }

    /// Reserve a named image placeholder slot while clearing any previously
    /// decoded pixels so a subsequent ID-only [`Self::update_image_asset_by_id`]
    /// restores name-bound script inputs (matching [`crate::media::MediaTable`]).
    pub fn register_image_placeholder(&mut self, asset_id: u32, name: Option<&str>) {
        let clean_name = name.filter(|n| !n.is_empty());
        let mut cleared_names: Vec<String> = Vec::new();
        let removed_id = self
            .image_assets_by_id
            .borrow_mut()
            .remove(&asset_id)
            .is_some();
        if let Some(old_name) = self.image_id_to_name.get(&asset_id).cloned() {
            let renamed = clean_name.is_some_and(|n| n != old_name.as_str());
            if renamed {
                self.image_id_to_name.remove(&asset_id);
                if self.image_name_owners.get(&old_name) == Some(asset_id) {
                    self.image_name_owners.remove(&old_name);
                    if self.image_assets.borrow_mut().remove(&old_name).is_some() {
                        cleared_names.push(old_name);
                    }
                }
            } else if self.image_name_owners.get(&old_name) == Some(asset_id)
                && self.image_assets.borrow_mut().remove(&old_name).is_some()
            {
                cleared_names.push(old_name);
            }
        }
        if let Some(n) = clean_name {
            if let Some(prev_owner) = self.image_name_owners.insert(n.to_owned(), asset_id)
                && prev_owner != asset_id
                && self.image_id_to_name.get(&prev_owner).map(String::as_str) == Some(n)
            {
                self.image_id_to_name.remove(&prev_owner);
            }
            self.image_id_to_name.insert(asset_id, n.to_owned());
            if self.image_assets.borrow_mut().remove(n).is_some()
                && !cleared_names.iter().any(|r| r == n)
            {
                cleared_names.push(n.to_owned());
            }
        }
        if !removed_id && cleared_names.is_empty() {
            return;
        }
        for s in &mut self.scripts {
            if !s.alive {
                continue;
            }
            if let Some(ext) = s.external.as_mut() {
                for (input_name, val) in &s.inputs {
                    let cleared = match val {
                        ScriptInputValue::Image(Some(ScriptAssetRef::Id(id))) => *id == asset_id,
                        ScriptInputValue::Image(Some(ScriptAssetRef::Name(bound))) => {
                            cleared_names.iter().any(|r| r == bound)
                        }
                        _ => false,
                    };
                    if cleared {
                        ext.set_image(input_name, None);
                    }
                }
            }
        }
    }

    pub fn unregister_image_asset(&mut self, asset_id: u32, name: Option<&str>) {
        let clean_name = name.filter(|n| !n.is_empty());
        let mut removed_names: Vec<String> = Vec::new();
        let removed_id = self
            .image_assets_by_id
            .borrow_mut()
            .remove(&asset_id)
            .is_some();
        if let Some(old_name) = self.image_id_to_name.remove(&asset_id)
            && self.image_name_owners.get(&old_name) == Some(asset_id)
        {
            self.image_name_owners.remove(&old_name);
            self.image_assets.borrow_mut().remove(&old_name);
            removed_names.push(old_name);
        }
        if let Some(n) = clean_name {
            let owned_by_other = self
                .image_name_owners
                .get(n)
                .is_some_and(|owner| owner != asset_id);
            if !owned_by_other {
                self.image_name_owners.remove(n);
                if self.image_assets.borrow_mut().remove(n).is_some()
                    && !removed_names.iter().any(|r| r == n)
                {
                    removed_names.push(n.to_owned());
                }
            }
        }
        if !removed_id && removed_names.is_empty() {
            return;
        }
        for s in &mut self.scripts {
            if !s.alive {
                continue;
            }
            if let Some(ext) = s.external.as_mut() {
                for (input_name, val) in &s.inputs {
                    let cleared = match val {
                        ScriptInputValue::Image(Some(ScriptAssetRef::Id(id))) => *id == asset_id,
                        ScriptInputValue::Image(Some(ScriptAssetRef::Name(bound))) => {
                            removed_names.iter().any(|r| r == bound)
                        }
                        _ => false,
                    };
                    if cleared {
                        ext.set_image(input_name, None);
                    }
                }
            }
        }
    }

    fn notify_image_asset_registered(
        &mut self,
        asset_id: Option<u32>,
        name: Option<&str>,
        image: &Rc<dyn RenderImage>,
    ) {
        let matches_ref = |bound: &ScriptAssetRef| match bound {
            ScriptAssetRef::Id(id) => asset_id == Some(*id),
            ScriptAssetRef::Name(n) => name == Some(n.as_str()),
        };
        for s in &mut self.scripts {
            if !s.alive {
                continue;
            }
            let binds_image = s.inputs.values().any(
                |val| matches!(val, ScriptInputValue::Image(Some(bound)) if matches_ref(bound)),
            );
            if !binds_image {
                continue;
            }
            if let Some(ext) = s.external.as_mut() {
                for (input_name, val) in &s.inputs {
                    if matches!(val, ScriptInputValue::Image(Some(bound)) if matches_ref(bound)) {
                        ext.set_image(input_name, Some(Rc::clone(image)));
                    }
                }
            } else if s.init_attempted {
                s.init_attempted = false;
            }
        }
    }

    /// Re-initialize every live script that binds at least one `ScriptInputArtboard`
    /// so scripts caching `self.<slot>:instance()` in `init()` rebuild against newly
    /// committed artboard templates. Returns `true` if at least one script refreshed.
    pub fn refresh_artboard_input_scripts(&mut self) -> bool {
        let targets: Vec<ScriptId> = self
            .scripts
            .iter()
            .enumerate()
            .filter(|(i, s)| {
                let sid = ScriptId(*i as u32);
                s.alive
                    && s.asset_id != u32::MAX
                    && self.assets.contains_key(&s.asset_id)
                    && self.input_slots.iter().any(|slot| {
                        slot.alive
                            && slot.owner_script == sid
                            && matches!(slot.value, ScriptInputValue::Artboard(_))
                    })
            })
            .map(|(i, _)| ScriptId(i as u32))
            .collect();
        if targets.is_empty() {
            return false;
        }
        for sid in targets {
            let _ = self.instantiate_script(sid);
        }
        true
    }

    /// Validate Luau bytecode (either raw Luau bytecode or a `SignedContent`
    /// envelope, including nonzero/signed Scene3D envelopes) structurally within
    /// the hardened bytecode size ceiling without allocating a throwaway VM.
    ///
    /// Returns `false` when built without the `scripting-luau` feature.
    pub fn validate_bytecode(bytecode: &[u8]) -> bool {
        #[cfg(not(feature = "scripting-luau"))]
        {
            let _ = bytecode;
            false
        }
        #[cfg(feature = "scripting-luau")]
        {
            if bytecode.is_empty() {
                return false;
            }
            let decoded = crate::scene3d::Scene3dTable::decode_script_bytecode_slice(bytecode);
            crate::scene3d::Scene3dTable::can_load_raw_bytecode(decoded)
        }
    }

    /// Register or update compiled Luau bytecode for `asset_id`.
    /// Decodes `SignedContent` envelopes (including nonzero/signed envelopes)
    /// consistently with [`Self::validate_bytecode`], skipping decoding when the
    /// raw payload is unchanged.
    pub fn asset_matches(&self, asset_id: u32, name: &str, bytecode: &[u8]) -> bool {
        self.assets
            .get(&asset_id)
            .is_some_and(|a| a.name == name && a.raw_bytecode == bytecode)
    }

    pub fn register_bytecode(&mut self, asset_id: u32, name: impl Into<String>, bytecode: Vec<u8>) {
        self.register_bytecode_inner(asset_id, name, bytecode, true);
    }

    /// Stage compiled Luau bytecode for `asset_id` without immediately
    /// instantiating affected drawables so layout-aware callers can resolve
    /// sizes before `instantiate_pending_canvas_scripts_with_layout()` runs.
    pub(crate) fn stage_bytecode(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        bytecode: Vec<u8>,
    ) {
        self.register_bytecode_inner(asset_id, name, bytecode, false);
    }

    fn register_bytecode_inner(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        bytecode: Vec<u8>,
        instantiate_now: bool,
    ) {
        let name = name.into();
        let unchanged = if let Some(prev) = self.assets.get_mut(&asset_id)
            && prev.raw_bytecode == bytecode
        {
            if prev.name != name {
                prev.name = name.clone();
            }
            true
        } else {
            false
        };
        let changed = if unchanged {
            false
        } else {
            let stripped = crate::scene3d::Scene3dTable::decode_script_bytecode(&bytecode);
            let c = self
                .assets
                .get(&asset_id)
                .is_none_or(|prev| prev.bytecode != stripped);
            self.assets.insert(
                asset_id,
                ScriptAsset {
                    name,
                    raw_bytecode: bytecode,
                    bytecode: stripped,
                },
            );
            c
        };
        // Re-instantiate waiting scripts (and live scripts when bytecode changed in-place).
        let mut targets: Vec<ScriptId> = Vec::new();
        for (i, s) in self.scripts.iter_mut().enumerate() {
            if s.alive
                && s.asset_id == asset_id
                && (changed || (!s.has_any_instance() && !s.init_attempted))
            {
                if changed {
                    s.init_attempted = false;
                    if !instantiate_now {
                        s.pending_reinit = true;
                    }
                }
                targets.push(ScriptId(i as u32));
            }
        }
        if changed {
            for &sid in &targets {
                self.stop_entry_haptics(sid);
                self.captured_pointers
                    .retain(|_, (cap_id, ..)| *cap_id != sid);
                self.last_pointer_positions
                    .retain(|(_, cap_id), _| cap_id != sid);
            }
        }
        if instantiate_now {
            for sid in targets {
                let _ = self.instantiate_script(sid);
            }
        }
    }

    pub fn alloc_script(&mut self, node: NodeIdx, protocol: ScriptProtocol) -> ScriptId {
        self.alloc_script_with_object(node, None, protocol)
    }

    pub fn alloc_script_with_object(
        &mut self,
        node: NodeIdx,
        owner_object_ref: Option<ObjectRef>,
        protocol: ScriptProtocol,
    ) -> ScriptId {
        let entry = ScriptEntry::new(node, owner_object_ref, protocol);
        if let Some(reused) = self.free_scripts.pop() {
            if let Some(slot) = self.scripts.get_mut(reused.as_usize()) {
                *slot = entry;
            }
            reused
        } else {
            let id = ScriptId(self.scripts.len() as u32);
            self.scripts.push(entry);
            id
        }
    }

    pub fn retire_script(&mut self, id: ScriptId) {
        if self.scripts.get(id.as_usize()).is_some_and(|s| s.alive) {
            self.stop_entry_haptics(id);
        }
        if let Some(s) = self.scripts.get_mut(id.as_usize())
            && s.alive
        {
            let retired_node = s.node;
            s.alive = false;
            s.haptic_owner_id = 0;
            s.external = None;
            s.inputs.clear();
            s.video_inputs.clear();
            self.captured_pointers
                .retain(|_, (cap_id, ..)| *cap_id != id);
            self.last_pointer_positions.retain(|(_, sid), _| sid != id);
            if !self.pending_events.is_empty() {
                self.pending_events.retain(|ev| ev.node != retired_node);
                self.pending_event_bytes = self
                    .pending_events
                    .iter()
                    .map(|ev| script_event_bytes(&ev.name, &ev.payload))
                    .sum();
            }
            if matches!(self.pending_cursor_override, Some((node, _)) if node == retired_node) {
                self.pending_cursor_override = Some((retired_node, None));
            }
            self.free_scripts.push(id);
        }
    }

    /// Retire every live script instance immediately (dropping external
    /// instances and stopping their audio processors and haptics).
    pub fn retire_all(&mut self) {
        let count = self.scripts.len();
        for idx in 0..count {
            if let Ok(raw) = u32::try_from(idx) {
                self.retire_script(ScriptId(raw));
            }
        }
    }

    pub fn alloc_event_slot(&mut self, owner: ScriptId) -> u32 {
        let slot = ScriptEventSlotEntry {
            alive: true,
            owner,
            name: String::new(),
            payload_kind: 0,
        };
        if let Some(reused) = self.free_event_slots.pop() {
            if let Some(dst) = self.event_slots.get_mut(reused as usize) {
                *dst = slot;
            }
            reused
        } else {
            let id = self.event_slots.len() as u32;
            self.event_slots.push(slot);
            id
        }
    }

    pub fn retire_event_slot(&mut self, slot_id: u32) {
        if let Some(slot) = self.event_slots.get_mut(slot_id as usize)
            && slot.alive
        {
            slot.alive = false;
            self.free_event_slots.push(slot_id);
        }
    }

    pub fn set_event_slot_property(
        &mut self,
        slot_id: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(slot) = self.event_slots.get_mut(slot_id as usize) else {
            return false;
        };
        if !slot.alive {
            return false;
        }
        match (property, value) {
            (PROP_COMPONENT_NAME, BorrowedValue::Text(name)) => {
                if slot.name != name {
                    slot.name = name.to_owned();
                    return true;
                }
            }
            (PROP_SCENE3D_EVENT_PAYLOAD_KIND, BorrowedValue::Unsigned(k)) => {
                let k = (k & 0xFF) as u8;
                if slot.payload_kind != k {
                    slot.payload_kind = k;
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    /// Take and clear all queued outbound `context:emit` events from 2D canvas scripts.
    pub fn take_pending_events(&mut self) -> Vec<ScriptEventReport> {
        self.pending_event_bytes = 0;
        std::mem::take(&mut self.pending_events)
    }

    /// Take and clear any pending desktop cursor override set via `context:setCursor`.
    pub fn take_cursor_override(&mut self) -> Option<(NodeIdx, Option<CursorStyle>)> {
        self.pending_cursor_override.take()
    }

    /// Assign the engine-local [`crate::haptic::HapticQueue`] owner ID for a script entry.
    pub fn set_haptic_owner_id(&mut self, id: ScriptId, owner_id: u64) {
        if let Some(s) = self.scripts.get_mut(id.as_usize()).filter(|s| s.alive) {
            s.haptic_owner_id = owner_id;
        }
    }

    /// Stop haptics for `id`: discard any unpublished pending requests for `id`
    /// and queue `id`'s `haptic_owner_id` (and nested artboard scopes) for
    /// lifecycle cancellation in `HapticQueue`.
    fn stop_entry_haptics(&mut self, id: ScriptId) {
        if self.pending_haptics.remove(&id).is_some() {
            self.pending_haptic_order.retain(|&sid| sid != id);
        }
        let had_pending_nested = self
            .pending_nested_haptics
            .iter()
            .any(|(sid, _)| *sid == id);
        if had_pending_nested {
            self.pending_nested_haptics.retain(|(sid, _)| *sid != id);
        }
        if let Some(s) = self.scripts.get_mut(id.as_usize()) {
            if s.haptic_owner_id != 0 {
                self.stopped_haptic_owners.push(s.haptic_owner_id);
            }
            if s.has_nested_haptics || had_pending_nested {
                s.has_nested_haptics = false;
                self.stopped_nested_scripts.insert(u64::from(id.0));
            }
        }
    }

    fn record_haptic_requests(&mut self, sid: ScriptId, reqs: Vec<ScriptHapticRequest>) {
        if reqs.is_empty() || !self.scripts.get(sid.as_usize()).is_some_and(|s| s.alive) {
            return;
        }
        if !self.pending_haptics.contains_key(&sid) {
            self.pending_haptic_order.push(sid);
        }
        if let Some(queue) = self.pending_haptics.get_or_default(sid) {
            for req in reqs {
                push_coalesced_script_haptic(queue, req);
            }
        }
    }

    fn record_nested_haptic_events(&mut self, sid: ScriptId, events: Vec<NestedHapticEvent>) {
        if events.is_empty() {
            return;
        }
        if let Some(s) = self.scripts.get_mut(sid.as_usize()).filter(|s| s.alive) {
            s.has_nested_haptics = true;
            self.pending_nested_haptics.push((sid, events));
        }
    }

    /// Drain haptic owner IDs stopped by script lifecycle boundaries.
    pub fn take_stopped_haptic_owners(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.stopped_haptic_owners)
    }

    /// Drain parent `ScriptId`s whose nested `Input<Component>` haptic owners
    /// must be canceled due to a script lifecycle boundary.
    pub fn take_stopped_nested_scripts(&mut self) -> Vec<ScriptId> {
        std::mem::take(&mut self.stopped_nested_scripts)
            .iter()
            .filter_map(|id| u32::try_from(id).ok().map(ScriptId))
            .collect()
    }

    /// Drain pending per-script haptic request queues in call order.
    pub fn take_pending_haptics(&mut self) -> Vec<(NodeIdx, u64, Vec<ScriptHapticRequest>)> {
        let order = std::mem::take(&mut self.pending_haptic_order);
        let mut map = std::mem::take(&mut self.pending_haptics);
        let mut out = Vec::with_capacity(order.len());
        for sid in order {
            let Some(reqs) = map.remove(&sid) else {
                continue;
            };
            if let Some(s) = self.scripts.get(sid.as_usize()).filter(|s| s.alive)
                && !reqs.is_empty()
            {
                out.push((s.node, s.haptic_owner_id, reqs));
            }
        }
        out
    }

    /// Drain pending nested `Input<Component>` haptic events in call order.
    pub fn take_pending_nested_haptics(
        &mut self,
    ) -> Vec<(ScriptId, NodeIdx, Vec<NestedHapticEvent>)> {
        let raw = std::mem::take(&mut self.pending_nested_haptics);
        let mut out = Vec::with_capacity(raw.len());
        for (sid, events) in raw {
            if let Some(s) = self.scripts.get(sid.as_usize()).filter(|s| s.alive) {
                out.push((sid, s.node, events));
            } else {
                let drops: Vec<NestedHapticEvent> = events
                    .into_iter()
                    .filter(|ev| matches!(ev, NestedHapticEvent::ScopeDropped { .. }))
                    .collect();
                if !drops.is_empty() {
                    out.push((sid, NodeIdx::NONE, drops));
                }
            }
        }
        out
    }

    /// Discard unpublished haptic requests without dropping lifecycle
    /// `stopped_haptic_owners` or nested scope-teardown drops.
    pub fn discard_pending_haptics(&mut self) {
        self.pending_haptic_order.clear();
        self.pending_haptics.clear();
        for (_, events) in &mut self.pending_nested_haptics {
            events.retain(|ev| matches!(ev, NestedHapticEvent::ScopeDropped { .. }));
        }
        self.pending_nested_haptics
            .retain(|(_, events)| !events.is_empty());
    }

    /// Iterate `(node, haptic_owner_id)` for every live script entry with an assigned haptic owner.
    pub fn active_haptic_owners(&self) -> impl Iterator<Item = (NodeIdx, u64)> + '_ {
        self.scripts
            .iter()
            .filter(|s| s.alive && s.haptic_owner_id != 0)
            .map(|s| (s.node, s.haptic_owner_id))
    }

    /// Update the display scale (`pixel_ratio`) for all 2D canvas scripts.
    /// Returns `true` when the clamped scale changed.
    pub fn set_pixel_ratio(&mut self, pixel_ratio: f32) -> bool {
        let pr = if pixel_ratio.is_finite() && pixel_ratio > 0.0 {
            pixel_ratio.clamp(0.5, 4.0)
        } else {
            1.0
        };
        if (self.pixel_ratio - pr).abs() <= 1e-4 {
            return false;
        }
        self.pixel_ratio = pr;
        for s in &mut self.scripts {
            if !s.alive {
                continue;
            }
            if matches!(
                s.protocol,
                ScriptProtocol::Drawable | ScriptProtocol::Layout
            ) && let Some(ext) = s.external.as_mut()
            {
                ext.set_pixel_ratio(pr);
            }
            if s.protocol == ScriptProtocol::Drawable && s.initialized {
                s.pixel_ratio_dirty = true;
            }
        }
        true
    }

    /// Returns `true` when any live, awake `Drawable`/`Layout` script has a pending
    /// pixel-ratio resize notification.
    pub fn has_pending_pixel_ratio_resize(&self, tree: &TreeTable) -> bool {
        self.scripts.iter().any(|s| {
            s.alive
                && s.initialized
                && s.pixel_ratio_dirty
                && tree.is_idx_alive(s.node)
                && !tree.any_in_ancestry_has_flag(
                    s.node,
                    NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
                )
        })
    }

    /// Instantiate any pending non-`Drawable` scripts (`Layout`, `PathEffect`,
    /// `TransitionCondition`, `Interpolator`) that do not depend on a parent box's
    /// solved dimensions (and may themselves participate in Taffy `measure`).
    pub fn instantiate_pending_non_drawables(&mut self) -> usize {
        let pending: Vec<ScriptId> = self
            .scripts
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.alive
                    && s.protocol != ScriptProtocol::Drawable
                    && s.asset_id != u32::MAX
                    && (!s.has_any_instance() || s.pending_reinit)
                    && !s.init_attempted
                    && self.assets.contains_key(&s.asset_id)
            })
            .map(|(i, _)| ScriptId(i as u32))
            .collect();
        let count = pending.len();
        for sid in pending {
            let _ = self.instantiate_script(sid);
        }
        count
    }

    /// Returns `true` if any live `Drawable` script is ready to instantiate.
    pub fn has_pending_instantiation(&self, tree: &TreeTable) -> bool {
        self.scripts.iter().any(|s| {
            s.alive
                && s.protocol == ScriptProtocol::Drawable
                && s.asset_id != u32::MAX
                && (!s.has_any_instance() || s.pending_reinit)
                && !s.init_attempted
                && self.assets.contains_key(&s.asset_id)
                && tree.is_idx_alive(s.node)
        })
    }

    /// Returns `(ScriptId, NodeIdx)` for every live `Drawable` script awaiting init.
    pub fn pending_instantiation_nodes(&self, tree: &TreeTable) -> Vec<(ScriptId, NodeIdx)> {
        self.scripts
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                (s.alive
                    && s.protocol == ScriptProtocol::Drawable
                    && s.asset_id != u32::MAX
                    && (!s.has_any_instance() || s.pending_reinit)
                    && !s.init_attempted
                    && self.assets.contains_key(&s.asset_id)
                    && tree.is_idx_alive(s.node))
                .then_some((ScriptId(i as u32), s.node))
            })
            .collect()
    }

    /// Seed the solved logical dimensions onto an uninitialized script entry so
    /// `context:size()` returns the real box dimensions inside `init(self, context)`.
    /// For live scripts undergoing a staged reload (`pending_reinit`), keep the
    /// prior `solved_width`/`solved_height` intact until replacement succeeds so
    /// a failed reload still dispatches `resize` to the surviving instance.
    pub fn sync_initial_size(&mut self, id: ScriptId, width: f32, height: f32) {
        if let Some(s) = self.scripts.get_mut(id.as_usize()).filter(|s| s.alive) {
            if s.has_any_instance() {
                s.staged_size = Some((width, height));
            } else {
                s.solved_width = width;
                s.solved_height = height;
                s.staged_size = None;
            }
        }
    }

    /// Returns `(ScriptId, NodeIdx)` for every live `ScriptedDrawable` node so `Scene`
    /// can synchronize solved parent-box dimensions into `resize(self, ...)`.
    pub fn alive_drawable_nodes(&self) -> Vec<(ScriptId, NodeIdx)> {
        self.scripts
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                (s.alive && s.protocol == ScriptProtocol::Drawable)
                    .then_some((ScriptId(i as u32), s.node))
            })
            .collect()
    }

    /// Returns `true` when `node` currently holds any captured pointer gesture.
    pub fn is_node_captured(&self, node: NodeIdx) -> bool {
        self.captured_pointers
            .values()
            .any(|&(_, cap_node, ..)| cap_node == node)
    }

    fn collect_emitted_events(
        &mut self,
        sid: ScriptId,
        raw_events: Vec<(String, ScriptEventPayload)>,
    ) {
        if raw_events.is_empty() {
            return;
        }
        let Some((node, object)) = self
            .scripts
            .get(sid.as_usize())
            .filter(|s| s.alive)
            .map(|s| (s.node, s.owner_object_ref))
        else {
            return;
        };
        let mut limit_err: Option<String> = None;
        for (name, payload) in raw_events {
            let mut matched_port = false;
            let mut kind_ok = false;
            for slot in &self.event_slots {
                if slot.alive && slot.owner == sid && slot.name == name {
                    matched_port = true;
                    let fits = matches!(
                        (slot.payload_kind, &payload),
                        (0, ScriptEventPayload::None)
                            | (1, ScriptEventPayload::Number(_))
                            | (2, ScriptEventPayload::Bool(_))
                            | (3, ScriptEventPayload::String(_))
                    );
                    if fits {
                        kind_ok = true;
                        break;
                    }
                }
            }
            if matched_port && !kind_ok {
                limit_err.get_or_insert_with(|| {
                    format!(
                        "Canvas script event '{name}' payload does not match its declared event payloadKind"
                    )
                });
                continue;
            }
            let entry_bytes = script_event_bytes(&name, &payload);
            if self.pending_events.len() >= MAX_PENDING_SCENE3D_EVENTS
                || self.pending_event_bytes.saturating_add(entry_bytes)
                    > MAX_SCENE3D_PENDING_EVENT_BYTES
            {
                limit_err.get_or_insert_with(|| {
                    format!(
                        "Canvas script event queue limit exceeded ({MAX_PENDING_SCENE3D_EVENTS} events / {MAX_SCENE3D_PENDING_EVENT_BYTES} bytes)"
                    )
                });
                break;
            }
            self.pending_event_bytes = self.pending_event_bytes.saturating_add(entry_bytes);
            self.pending_events.push(ScriptEventReport {
                node,
                object,
                name,
                payload,
            });
        }
        if let Some(msg) = limit_err
            && let Some(s) = self.scripts.get_mut(sid.as_usize())
        {
            s.last_error = Some(ScriptError::Runtime(msg));
        }
    }

    fn record_cursor_override(&mut self, sid: ScriptId, cursor: Option<CursorStyle>) {
        if let Some(node) = self
            .scripts
            .get(sid.as_usize())
            .filter(|s| s.alive)
            .map(|s| s.node)
        {
            self.pending_cursor_override = Some((node, cursor));
        }
    }

    fn drain_external_side_effects(&mut self, sid: ScriptId, ext: &mut dyn ExternalScriptInstance) {
        let faulted = ext.take_callback_faulted();
        let events = ext.drain_emitted_events();
        let cursor = ext.take_cursor_override();
        let haptics = ext.drain_haptic_requests();
        let nested_haptics = ext.drain_nested_haptic_events();
        self.collect_emitted_events(sid, events);
        if let Some(c) = cursor {
            self.record_cursor_override(sid, c);
        }
        if faulted {
            self.stop_entry_haptics(sid);
        } else {
            self.record_haptic_requests(sid, haptics);
            self.record_nested_haptic_events(sid, nested_haptics);
        }
    }

    pub fn alloc_input_slot(&mut self, owner_script: ScriptId, initial: ScriptInputValue) -> u32 {
        let slot = ScriptInputSlot {
            alive: true,
            owner_script,
            name: String::new(),
            value: initial,
            hidden_video: VideoId::NONE,
        };
        if let Some(reused) = self.free_input_slots.pop() {
            if let Some(dst) = self.input_slots.get_mut(reused as usize) {
                *dst = slot;
            }
            reused
        } else {
            let id = self.input_slots.len() as u32;
            self.input_slots.push(slot);
            id
        }
    }

    pub fn retire_input_slot(&mut self, id: u32) -> VideoId {
        if let Some(slot) = self.input_slots.get_mut(id as usize)
            && slot.alive
        {
            slot.alive = false;
            let old_video = std::mem::replace(&mut slot.hidden_video, VideoId::NONE);
            if old_video.is_some() {
                self.video_bridges.remove(&old_video);
            }
            self.free_input_slots.push(id);
            return old_video;
        }
        VideoId::NONE
    }

    pub fn slot_hidden_video(&self, slot_id: u32) -> VideoId {
        self.input_slots
            .get(slot_id as usize)
            .filter(|s| s.alive)
            .map(|s| s.hidden_video)
            .unwrap_or(VideoId::NONE)
    }

    /// Bind or clear the hidden [`VideoId`] and [`ScriptVideoBridge`] for a `ScriptInputVideo` slot.
    pub fn set_slot_hidden_video(
        &mut self,
        slot_id: u32,
        video_id: VideoId,
        bridge: Option<Rc<RefCell<ScriptVideoBridge>>>,
    ) {
        let Some((owner, name)) = self.input_slots.get_mut(slot_id as usize).and_then(|s| {
            if !s.alive {
                return None;
            }
            let prev = s.hidden_video;
            if prev.is_some() && prev != video_id {
                self.video_bridges.remove(&prev);
            }
            s.hidden_video = video_id;
            Some((s.owner_script, s.name.clone()))
        }) else {
            return;
        };
        if video_id.is_some()
            && let Some(b) = bridge.as_ref()
        {
            self.video_bridges.insert(video_id, Rc::clone(b));
        }
        if !name.is_empty()
            && let Some(s) = self.scripts.get_mut(owner.as_usize()).filter(|s| s.alive)
        {
            if let Some(b) = bridge.as_ref() {
                s.video_inputs.insert(name.clone(), Rc::clone(b));
            } else {
                s.video_inputs.remove(&name);
            }
            if let Some(ext) = s.external.as_mut() {
                ext.set_video(&name, bridge);
            }
        }
    }

    #[inline]
    pub fn script(&self, id: ScriptId) -> Option<&ScriptEntry> {
        self.scripts.get(id.as_usize()).filter(|s| s.alive)
    }

    pub fn set_script_property(
        &mut self,
        id: ScriptId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let resolved_aid = match (property, value) {
            (
                PROP_SCRIPTED_DRAWABLE_ASSET_ID
                | PROP_SCRIPTED_PATH_EFFECT_ASSET_ID
                | PROP_SCRIPTED_TRANSITION_ASSET_ID
                | PROP_SCRIPTED_INTERPOLATOR_ASSET_ID,
                BorrowedValue::Unsigned(aid),
            ) => Some(aid),
            (
                PROP_SCRIPTED_DRAWABLE_ASSET_ID
                | PROP_SCRIPTED_PATH_EFFECT_ASSET_ID
                | PROP_SCRIPTED_TRANSITION_ASSET_ID
                | PROP_SCRIPTED_INTERPOLATOR_ASSET_ID,
                BorrowedValue::Asset(name),
            ) => self
                .assets
                .iter()
                .find_map(|(aid, a)| (a.name == name).then_some(aid)),
            _ => None,
        };
        let Some(aid) = resolved_aid else {
            return false;
        };
        let Some(s) = self.scripts.get_mut(id.as_usize()).filter(|s| s.alive) else {
            return false;
        };
        if s.asset_id == aid && s.has_any_instance() {
            return false;
        }
        s.asset_id = aid;
        s.external = None;
        s.initialized = false;
        s.init_attempted = false;
        s.last_owes_time = false;
        s.needs_advance = false;
        s.last_error = None;
        self.stop_entry_haptics(id);
        self.captured_pointers
            .retain(|_, (cap_id, ..)| *cap_id != id);
        self.last_pointer_positions
            .retain(|(_, cap_id), _| cap_id != id);
        true
    }

    /// Instantiate any live scripts that have a bound `asset_id` and are not yet
    /// initialized (invoked at the end of an `NXCB` batch so all sibling
    /// `ScriptInput*` values are populated before `init(self)` runs).
    pub fn instantiate_pending(&mut self) -> usize {
        if self.external_backend.is_none() {
            let mut count = 0usize;
            let mut stopped = Vec::new();
            for (i, s) in self.scripts.iter_mut().enumerate() {
                if s.alive
                    && s.asset_id != u32::MAX
                    && (!s.has_any_instance() || s.pending_reinit)
                    && !s.init_attempted
                    && !matches!(s.last_error, Some(ScriptError::Unsupported))
                    && self.assets.contains_key(&s.asset_id)
                {
                    s.external = None;
                    s.initialized = false;
                    s.init_attempted = true;
                    s.pending_reinit = false;
                    s.last_error = Some(ScriptError::Unsupported);
                    stopped.push(ScriptId(i as u32));
                    count = count.saturating_add(1);
                }
            }
            for sid in stopped {
                self.stop_entry_haptics(sid);
            }
            return count;
        }
        let pending: Vec<ScriptId> = self
            .scripts
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.alive
                    && s.asset_id != u32::MAX
                    && (!s.has_any_instance() || s.pending_reinit)
                    && !s.init_attempted
                    && self.assets.contains_key(&s.asset_id)
            })
            .map(|(i, _)| ScriptId(i as u32))
            .collect();
        let count = pending.len();
        for sid in pending {
            let _ = self.instantiate_script(sid);
        }
        count
    }

    pub fn set_input_property(
        &mut self,
        slot_id: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(slot) = self.input_slots.get_mut(slot_id as usize) else {
            return false;
        };
        if !slot.alive {
            return false;
        }
        let changed = match (property, value) {
            (PROP_COMPONENT_NAME, BorrowedValue::Text(name)) => {
                if slot.name != name {
                    slot.name.clear();
                    slot.name.push_str(name);
                    true
                } else {
                    false
                }
            }
            (PROP_CUSTOM_NUMBER_VALUE, BorrowedValue::Number(v)) => {
                let next = ScriptInputValue::Number(f64::from(v));
                let c = slot.value != next;
                slot.value = next;
                c
            }
            (PROP_CUSTOM_BOOL_VALUE, BorrowedValue::Bool(v)) => {
                let next = ScriptInputValue::Bool(v);
                let c = slot.value != next;
                slot.value = next;
                c
            }
            (PROP_CUSTOM_STRING_VALUE, BorrowedValue::Text(s)) => {
                let next = ScriptInputValue::String(s.to_owned());
                let c = slot.value != next;
                slot.value = next;
                c
            }
            (PROP_CUSTOM_COLOR_VALUE, BorrowedValue::Color(c)) => {
                let next = ScriptInputValue::Color(c);
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_SCRIPT_INPUT_ARTBOARD_ID, BorrowedValue::Asset(name)) => {
                let next = if name.is_empty() {
                    ScriptInputValue::Artboard(None)
                } else {
                    ScriptInputValue::Artboard(Some(name.to_owned()))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (
                PROP_SCRIPT_INPUT_IMAGE_ASSET_ID,
                BorrowedValue::Asset(name) | BorrowedValue::Text(name),
            ) => {
                let next = if name.is_empty() {
                    ScriptInputValue::Image(None)
                } else {
                    ScriptInputValue::Image(Some(ScriptAssetRef::Name(name.to_owned())))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_SCRIPT_INPUT_IMAGE_ASSET_ID, BorrowedValue::Unsigned(aid)) => {
                let next = if aid == u32::MAX {
                    ScriptInputValue::Image(None)
                } else {
                    ScriptInputValue::Image(Some(ScriptAssetRef::Id(aid)))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (
                PROP_SCRIPT_INPUT_VIDEO_ASSET_ID,
                BorrowedValue::Asset(name) | BorrowedValue::Text(name),
            ) => {
                let next = if name.is_empty() {
                    ScriptInputValue::Video(None)
                } else {
                    ScriptInputValue::Video(Some(ScriptAssetRef::Name(name.to_owned())))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_SCRIPT_INPUT_VIDEO_ASSET_ID, BorrowedValue::Unsigned(aid)) => {
                let next = if aid == u32::MAX {
                    ScriptInputValue::Video(None)
                } else {
                    ScriptInputValue::Video(Some(ScriptAssetRef::Id(aid)))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (
                PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID,
                BorrowedValue::Asset(name) | BorrowedValue::Text(name),
            ) => {
                let next = if name.is_empty() {
                    ScriptInputValue::Model3d(None)
                } else {
                    ScriptInputValue::Model3d(Some(ScriptAssetRef::Name(name.to_owned())))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID, BorrowedValue::Unsigned(aid)) => {
                let next = if aid == u32::MAX {
                    ScriptInputValue::Model3d(None)
                } else {
                    ScriptInputValue::Model3d(Some(ScriptAssetRef::Id(aid)))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (
                PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID,
                BorrowedValue::Asset(name) | BorrowedValue::Text(name),
            ) => {
                let next = if name.is_empty() {
                    ScriptInputValue::Material3d(None)
                } else {
                    ScriptInputValue::Material3d(Some(ScriptAssetRef::Name(name.to_owned())))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID, BorrowedValue::Unsigned(aid)) => {
                let next = if aid == u32::MAX {
                    ScriptInputValue::Material3d(None)
                } else {
                    ScriptInputValue::Material3d(Some(ScriptAssetRef::Id(aid)))
                };
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_CUSTOM_TRIGGER_VALUE, BorrowedValue::Unsigned(v)) => {
                let next = ScriptInputValue::Trigger(v);
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            (PROP_CUSTOM_TRIGGER_VALUE, BorrowedValue::Number(v)) => {
                let next = ScriptInputValue::Trigger(v as u32);
                let ch = slot.value != next;
                slot.value = next;
                ch
            }
            _ => false,
        };
        if changed && !slot.name.is_empty() {
            let owner = slot.owner_script;
            let name = slot.name.clone();
            let val = slot.value.clone();
            let hidden_video = slot.hidden_video;
            let video_bridge = if hidden_video.is_some() {
                self.video_bridges.get(&hidden_video).cloned()
            } else {
                None
            };
            if let Some(b) = video_bridge.as_ref()
                && let Some(s) = self.scripts.get_mut(owner.as_usize()).filter(|s| s.alive)
            {
                s.video_inputs.insert(name.clone(), Rc::clone(b));
            }
            self.write_script_input(owner, &name, val);
        }
        changed
    }

    /// Return the current value stored on a live `ScriptInput` slot.
    pub fn input_slot_value(&self, slot_id: u32) -> Option<&ScriptInputValue> {
        self.input_slots
            .get(slot_id as usize)
            .filter(|s| s.alive)
            .map(|s| &s.value)
    }

    /// Write a named input value into a script's `self` table directly.
    pub fn write_script_input(&mut self, id: ScriptId, name: &str, value: ScriptInputValue) {
        let templates = Rc::clone(&self.artboard_templates);
        let images = Rc::clone(&self.image_assets);
        let images_by_id = Rc::clone(&self.image_assets_by_id);
        let scene_init = self.scene_initializer.clone();
        if let Some(s) = self.scripts.get_mut(id.as_usize()).filter(|s| s.alive) {
            if let ScriptInputValue::Trigger(v) = value {
                let prev = match s.inputs.get(name) {
                    Some(ScriptInputValue::Trigger(p)) => *p,
                    _ => 0,
                };
                s.inputs
                    .insert(name.to_owned(), ScriptInputValue::Trigger(v));
                if v != prev {
                    if s.can_advance() {
                        s.needs_advance = true;
                    }
                    if let Some(mut ext) = s.external.take() {
                        ext.call_trigger(name);
                        let faulted = ext.take_callback_faulted();
                        let events = ext.drain_emitted_events();
                        let cursor = ext.take_cursor_override();
                        let haptics = ext.drain_haptic_requests();
                        let nested_haptics = ext.drain_nested_haptic_events();
                        if let Some(s_back) = self.scripts.get_mut(id.as_usize()) {
                            s_back.external = Some(ext);
                        }
                        self.collect_emitted_events(id, events);
                        if let Some(c) = cursor {
                            self.record_cursor_override(id, c);
                        }
                        if faulted {
                            self.stop_entry_haptics(id);
                        } else {
                            self.record_haptic_requests(id, haptics);
                            self.record_nested_haptic_events(id, nested_haptics);
                        }
                    }
                }
                return;
            }
            let changed = s.inputs.get(name) != Some(&value);
            s.inputs.insert(name.to_owned(), value.clone());
            if changed && s.can_advance() {
                s.needs_advance = true;
            }
            // Allow a previously failed canvas initializer to retry once when a
            // required input is supplied or corrected in a later command batch.
            if changed && !s.has_any_instance() && s.init_attempted {
                s.init_attempted = false;
            }
            let video_bridge = s.video_inputs.get(name).cloned();
            if let Some(ext) = s.external.as_mut() {
                apply_external_input(
                    ext.as_mut(),
                    name,
                    &value,
                    &templates,
                    &images,
                    &images_by_id,
                    video_bridge,
                    scene_init.as_ref(),
                );
            }
        }
    }

    /// Read a numeric field directly from a script's `self` table (useful for state inspection).
    pub fn read_self_number(&self, id: ScriptId, field: &str) -> Option<f64> {
        self.scripts
            .get(id.as_usize())
            .filter(|s| s.alive)
            .and_then(|s| s.external.as_ref())
            .and_then(|ext| ext.read_number_field(field))
    }

    /// Instantiate a script via the host-supplied [`ExternalScriptBackend`],
    /// apply inputs, and invoke `init(self)` if present.
    pub fn instantiate_script(&mut self, id: ScriptId) -> Result<(), ScriptError> {
        if self.external_backend.is_none() {
            let Some(s) = self.scripts.get(id.as_usize()).filter(|s| s.alive) else {
                return Ok(());
            };
            let asset_id = s.asset_id;
            if asset_id == u32::MAX {
                return Ok(());
            }
            if !self.assets.contains_key(&asset_id) {
                return Err(ScriptError::MissingAsset(asset_id));
            }
            if let Some(s) = self.scripts.get_mut(id.as_usize()) {
                s.external = None;
                s.initialized = false;
                s.init_attempted = true;
                s.pending_reinit = false;
                s.staged_size = None;
                s.last_error = Some(ScriptError::Unsupported);
            }
            self.stop_entry_haptics(id);
            return Err(ScriptError::Unsupported);
        }

        let (
            asset_id,
            protocol,
            had_prior_instance,
            solved_w,
            solved_h,
            inputs_snapshot,
            video_snapshot,
        ) = {
            let Some(s) = self.scripts.get(id.as_usize()).filter(|s| s.alive) else {
                return Ok(());
            };
            let (init_w, init_h) = s.staged_size.unwrap_or((s.solved_width, s.solved_height));
            (
                s.asset_id,
                s.protocol,
                s.has_any_instance(),
                init_w,
                init_h,
                s.inputs.clone(),
                s.video_inputs.clone(),
            )
        };
        if asset_id == u32::MAX {
            return Ok(());
        }
        let Some((name, bytecode)) = self
            .assets
            .get(&asset_id)
            .map(|a| (a.name.clone(), a.bytecode.clone()))
        else {
            return Err(ScriptError::MissingAsset(asset_id));
        };

        let Some(mut backend) = self.external_backend.take() else {
            return Err(ScriptError::Unsupported);
        };
        let templates = Rc::clone(&self.artboard_templates);
        let images = Rc::clone(&self.image_assets);
        let images_by_id = Rc::clone(&self.image_assets_by_id);
        let scene_init = self.scene_initializer.clone();
        let pixel_ratio = self.pixel_ratio;
        let res = backend
            .instantiate_with_context(
                asset_id,
                &name,
                &bytecode,
                protocol,
                solved_w,
                solved_h,
                pixel_ratio,
            )
            .and_then(|mut inst| {
                for (k, v) in &inputs_snapshot {
                    apply_external_input(
                        inst.as_mut(),
                        k,
                        v,
                        &templates,
                        &images,
                        &images_by_id,
                        video_snapshot.get(k).cloned(),
                        scene_init.as_ref(),
                    );
                }
                let ok = inst.init()?;
                let faulted = inst.take_callback_faulted();
                let events = inst.drain_emitted_events();
                let cursor = inst.take_cursor_override();
                let haptics = inst.drain_haptic_requests();
                let nested_haptics = inst.drain_nested_haptic_events();
                if ok && !faulted {
                    Ok((Some(inst), events, cursor, haptics, nested_haptics))
                } else {
                    Ok((None, events, cursor, Vec::new(), Vec::new()))
                }
            });
        self.external_backend = Some(backend);
        match res {
            Ok((Some(inst), events, cursor, haptics, nested_haptics)) => {
                if had_prior_instance {
                    self.stop_entry_haptics(id);
                }
                if let Some(s) = self.scripts.get_mut(id.as_usize()) {
                    s.external = Some(inst);
                    s.initialized = true;
                    s.init_attempted = true;
                    s.pending_reinit = false;
                    s.solved_width = solved_w;
                    s.solved_height = solved_h;
                    s.staged_size = None;
                    s.pixel_ratio_dirty = false;
                    s.last_owes_time = false;
                    s.needs_advance = s.can_advance();
                    s.last_error = None;
                }
                self.collect_emitted_events(id, events);
                if let Some(c) = cursor {
                    self.record_cursor_override(id, c);
                }
                self.record_haptic_requests(id, haptics);
                self.record_nested_haptic_events(id, nested_haptics);
                Ok(())
            }
            Ok((None, events, cursor, _, _)) => {
                self.stop_entry_haptics(id);
                if let Some(s) = self.scripts.get_mut(id.as_usize()) {
                    s.external = None;
                    s.initialized = false;
                    s.init_attempted = true;
                    s.pending_reinit = false;
                    s.staged_size = None;
                    s.pixel_ratio_dirty = false;
                    s.last_owes_time = false;
                    s.needs_advance = false;
                    s.last_error = None;
                }
                self.collect_emitted_events(id, events);
                if let Some(c) = cursor {
                    self.record_cursor_override(id, c);
                }
                Ok(())
            }
            Err(err) => {
                self.stop_entry_haptics(id);
                if let Some(s) = self.scripts.get_mut(id.as_usize()) {
                    s.external = None;
                    s.initialized = false;
                    s.init_attempted = true;
                    s.pending_reinit = false;
                    s.staged_size = None;
                    s.pixel_ratio_dirty = false;
                    s.last_owes_time = false;
                    s.needs_advance = false;
                    s.last_error = Some(err.clone());
                }
                Err(err)
            }
        }
    }

    /// Advance all live awake scripts by `dt` seconds via `advance(self, dt)`.
    /// Zero cost when `scripts.is_empty()`.
    pub fn advance(&mut self, dt: f32, tree: &TreeTable) -> ScriptAdvanceStats {
        self.advance_inner(dt, tree, false, true)
    }

    /// Settle dirty (`needs_advance == true`) live awake scripts at `dt = 0.0`
    /// during driver/layout settle rounds without double-ticking untouched scripts.
    /// Untouched scripts retain their prior `last_owes_time` contribution.
    pub fn settle_dirty(&mut self, tree: &TreeTable) -> ScriptAdvanceStats {
        self.advance_inner(0.0, tree, true, true)
    }

    /// Post-layout dirty settlement pass within the same scene advance; skips
    /// `poll_audio()` so audio polling still runs at most once per scene advance.
    pub(crate) fn settle_dirty_post_layout(&mut self, tree: &TreeTable) -> ScriptAdvanceStats {
        self.advance_inner(0.0, tree, true, false)
    }

    /// Returns `true` when any live awake script with an `advance` handler has
    /// un-settled mutations (`needs_advance == true`).
    pub fn has_dirty_advance(&self, tree: &TreeTable) -> bool {
        self.scripts.iter().any(|s| {
            s.alive
                && s.needs_advance
                && tree.is_idx_alive(s.node)
                && !tree.any_in_ancestry_has_flag(
                    s.node,
                    NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
                )
                && s.can_advance()
        })
    }

    fn advance_inner(
        &mut self,
        dt: f32,
        tree: &TreeTable,
        dirty_only: bool,
        poll_audio: bool,
    ) -> ScriptAdvanceStats {
        self.release_sleeping_captures(tree);
        if let Some(backend) = self.external_backend.as_mut() {
            if poll_audio {
                backend.poll_audio();
            }
        } else {
            return ScriptAdvanceStats::default();
        }
        if self.scripts.is_empty() {
            return ScriptAdvanceStats::default();
        }
        let mut stats = ScriptAdvanceStats::default();
        for i in 0..self.scripts.len() {
            let ext_opt = {
                let Some(s) = self.scripts.get_mut(i) else {
                    continue;
                };
                if !s.alive || !tree.is_idx_alive(s.node) {
                    continue;
                }
                if tree.any_in_ancestry_has_flag(
                    s.node,
                    NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
                ) {
                    continue;
                }
                if dirty_only && !s.needs_advance {
                    if s.last_owes_time {
                        stats.owes_time = true;
                    }
                    continue;
                }
                if !s.can_advance() {
                    s.needs_advance = false;
                    s.last_owes_time = false;
                    continue;
                }
                s.external.take()
            };
            if let Some(mut ext) = ext_opt {
                let res = ext.advance(dt);
                let sid = ScriptId(i as u32);
                if res.is_ok() {
                    self.drain_external_side_effects(sid, ext.as_mut());
                } else {
                    let _ = ext.take_callback_faulted();
                    let events = ext.drain_emitted_events();
                    let cursor = ext.take_cursor_override();
                    let _ = ext.drain_haptic_requests();
                    let _ = ext.drain_nested_haptic_events();
                    self.collect_emitted_events(sid, events);
                    if let Some(c) = cursor {
                        self.record_cursor_override(sid, c);
                    }
                    self.stop_entry_haptics(sid);
                }
                if let Some(s) = self.scripts.get_mut(i)
                    && s.alive
                {
                    s.external = Some(ext);
                    s.needs_advance = false;
                    match res {
                        Ok(keep_going) => {
                            stats.scripts_advanced = stats.scripts_advanced.saturating_add(1);
                            s.last_owes_time = keep_going;
                            if keep_going {
                                stats.owes_time = true;
                            }
                            s.last_error = None;
                        }
                        Err(err) => {
                            s.last_owes_time = false;
                            s.last_error = Some(err);
                        }
                    }
                }
            }
        }
        stats
    }

    /// Call `evaluate(self) -> bool` on a `ScriptedTransitionCondition`.
    pub fn evaluate_condition(&mut self, id: ScriptId) -> Result<bool, ScriptError> {
        if let Some(ext) = self
            .scripts
            .get_mut(id.as_usize())
            .filter(|s| s.alive)
            .and_then(|s| s.external.as_mut())
        {
            return ext.evaluate_condition();
        }
        Ok(false)
    }

    /// Call `interpolate(self, factor) -> f32` on a `ScriptedInterpolator`.
    pub fn evaluate_interpolator(&mut self, id: ScriptId, factor: f32) -> Result<f32, ScriptError> {
        if let Some(ext) = self
            .scripts
            .get_mut(id.as_usize())
            .filter(|s| s.alive)
            .and_then(|s| s.external.as_mut())
        {
            return ext.evaluate_interpolator(factor);
        }
        Ok(factor)
    }

    /// Call `measure(self, max_w, max_h) -> (width, height)` on a `ScriptedLayout`.
    pub fn measure_layout(
        &mut self,
        id: ScriptId,
        max_w: f32,
        max_h: f32,
    ) -> Result<(f32, f32), ScriptError> {
        if let Some(ext) = self
            .scripts
            .get_mut(id.as_usize())
            .filter(|s| s.alive)
            .and_then(|s| s.external.as_mut())
        {
            return ext.measure(max_w, max_h);
        }
        Ok((0.0, 0.0))
    }

    /// Notify a `ScriptedLayout` or `ScriptedDrawable` of its solved box size via `resize(self, ...)`.
    pub fn notify_resize(&mut self, id: ScriptId, width: f32, height: f32) {
        let _ = self.notify_resize_with_pixel_ratio(id, width, height);
    }

    /// Notify a `ScriptedLayout` or `ScriptedDrawable` when its solved box dimensions
    /// or display `pixel_ratio` changed. Returns `true` when `resize` was dispatched.
    pub fn notify_resize_with_pixel_ratio(
        &mut self,
        id: ScriptId,
        width: f32,
        height: f32,
    ) -> bool {
        let pixel_ratio = self.pixel_ratio;
        let (ext_opt, pr_dirty) = {
            let Some(s) = self.scripts.get_mut(id.as_usize()).filter(|s| s.alive) else {
                return false;
            };
            let size_changed = s.solved_width.to_bits() != width.to_bits()
                || s.solved_height.to_bits() != height.to_bits();
            let pr_dirty = s.pixel_ratio_dirty;
            if !size_changed && !pr_dirty {
                return false;
            }
            s.solved_width = width;
            s.solved_height = height;
            s.pixel_ratio_dirty = false;
            if s.can_advance() {
                s.needs_advance = true;
            }
            (s.external.take(), pr_dirty)
        };
        if let Some(mut ext) = ext_opt {
            if pr_dirty {
                ext.set_pixel_ratio(pixel_ratio);
            }
            ext.resize(width, height);
            self.drain_external_side_effects(id, ext.as_mut());
            if let Some(s) = self.scripts.get_mut(id.as_usize()) {
                s.external = Some(ext);
            }
            return true;
        }
        false
    }

    /// Execute a `ScriptedDrawable` / `ScriptedLayout` `draw(self, renderer)` callback
    /// and emit its draw commands directly into `renderer`.
    pub fn draw_script(
        &mut self,
        id: ScriptId,
        world: Mat2D,
        opacity: f32,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> usize {
        if let Some(ext) = self
            .scripts
            .get_mut(id.as_usize())
            .filter(|s| s.alive)
            .and_then(|s| s.external.as_mut())
        {
            if !ext.has_draw_handler() {
                return 0;
            }
            renderer.save();
            renderer.transform(RenderMat2D(*world.values()));
            if opacity < 1.0 {
                renderer.modulate_opacity(opacity);
            }
            ext.draw(renderer, factory);
            // `draw` is a pure rendering pass; discard any accidental draw-time
            // emit/cursor/haptic mutations so they cannot leak across steps or recycled IDs.
            let _ = ext.take_callback_faulted();
            let _ = ext.drain_emitted_events();
            let _ = ext.take_cursor_override();
            let _ = ext.drain_haptic_requests();
            let dropped_scopes: Vec<NestedHapticEvent> = ext
                .drain_nested_haptic_events()
                .into_iter()
                .filter(|ev| matches!(ev, NestedHapticEvent::ScopeDropped { .. }))
                .collect();
            renderer.restore();
            self.record_nested_haptic_events(id, dropped_scopes);
            return 1;
        }
        0
    }

    /// Returns `true` when `pointer_id` is actively captured by a scripted drawable.
    /// Cancel and release active pointer captures and position history for any dead,
    /// sleeping, or collapsed `<canvas>` / `ScriptedLayout` node, delivering
    /// `pointerCancel` to surviving controllers before dropping their captures.
    pub fn release_sleeping_captures(&mut self, tree: &TreeTable) -> bool {
        if self.captured_pointers.is_empty() && self.last_pointer_positions.is_empty() {
            return false;
        }
        let inactive: Vec<(ScriptId, bool)> = self
            .scripts
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                if !s.alive {
                    return None;
                }
                let node_alive = tree.is_idx_alive(s.node);
                let asleep_or_dead = !node_alive
                    || tree.any_in_ancestry_has_flag(
                        s.node,
                        NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0),
                    );
                asleep_or_dead.then_some((ScriptId(i as u32), node_alive))
            })
            .collect();
        if inactive.is_empty() {
            return false;
        }
        let mut to_cancel: Vec<(i32, ScriptId, NodeIdx, f32, f32)> = Vec::new();
        for &(sid, node_alive) in &inactive {
            if !node_alive {
                continue;
            }
            for (pid, &(cap_sid, cap_node, lx, ly)) in self.captured_pointers.iter() {
                if cap_sid == sid {
                    to_cancel.push((pid, cap_sid, cap_node, lx, ly));
                }
            }
        }
        crate::compact_sort::sort_unstable_by_key(&mut to_cancel, |&(pid, ..)| pid);
        for &(pid, ..) in &to_cancel {
            self.captured_pointers.remove(&pid);
        }
        let mut dirtied = false;
        for (pid, sid, node, lx, ly) in to_cancel {
            let res =
                self.dispatch_pointer_for_node(node, sid, ScriptPointerPhase::Cancel, pid, lx, ly);
            dirtied |= res.dirtied || res.captured.is_some();
        }
        self.captured_pointers
            .retain(|_, (sid, ..)| !inactive.iter().any(|&(in_sid, _)| in_sid == *sid));
        self.last_pointer_positions
            .retain(|(_, sid), _| !inactive.iter().any(|&(in_sid, _)| in_sid == sid));
        dirtied
    }

    #[inline]
    pub fn is_captured_pointer(&self, pointer_id: i32) -> bool {
        self.captured_pointers.contains_key(&pointer_id)
    }

    /// Record that `pointer_id` began an active press gesture.
    pub fn note_pointer_down(&mut self, pointer_id: i32) {
        self.active_pointers.insert(pointer_id);
    }

    /// Clear tracked pointer position history for a completed pointer gesture across all scripts.
    pub fn clear_pointer_history(&mut self, pointer_id: i32) {
        self.active_pointers.remove(&pointer_id);
        self.last_pointer_positions
            .retain(|(pid, _), _| pid != pointer_id);
    }

    /// Cancel any active captured pointer on a script node (or matching `pointer_id`).
    /// Returns `true` if any cancelled script ran a callback or altered visual state.
    pub fn pointer_cancel(&mut self, pointer_id: Option<i32>) -> bool {
        let mut to_cancel: Vec<(i32, ScriptId, NodeIdx, f32, f32)> = match pointer_id {
            Some(pid) => self
                .captured_pointers
                .remove(&pid)
                .map(|(sid, node, lx, ly)| (pid, sid, node, lx, ly))
                .into_iter()
                .collect(),
            None => self
                .captured_pointers
                .drain_pairs()
                .into_iter()
                .map(|(pid, (sid, node, lx, ly))| (pid, sid, node, lx, ly))
                .collect(),
        };
        crate::compact_sort::sort_by_key(&mut to_cancel, |(pid, ..)| *pid);
        let mut dirtied = false;
        for (cap_pid, script_id, node, lx, ly) in to_cancel {
            let res = self.dispatch_pointer_for_node(
                node,
                script_id,
                ScriptPointerPhase::Cancel,
                cap_pid,
                lx,
                ly,
            );
            dirtied |= res.dirtied || res.captured.is_some();
        }
        match pointer_id {
            Some(pid) => {
                self.active_pointers.remove(&pid);
                self.last_pointer_positions.retain(|(p, _), _| p != pid);
            }
            None => {
                self.active_pointers.clear();
                self.last_pointer_positions.clear();
            }
        }
        dirtied
    }

    /// Dispatch a pointer event to the scripted drawable owning `node` (at node-local
    /// coordinates `(local_x, local_y)`).
    pub fn dispatch_pointer_for_node(
        &mut self,
        node: NodeIdx,
        script_id: ScriptId,
        phase: ScriptPointerPhase,
        pointer_id: i32,
        local_x: f32,
        local_y: f32,
    ) -> ScriptPointerDispatch {
        if phase == ScriptPointerPhase::Down {
            self.active_pointers.insert(pointer_id);
        }
        let (dx, dy) = match phase {
            ScriptPointerPhase::Down => (0.0, 0.0),
            ScriptPointerPhase::Move | ScriptPointerPhase::Up | ScriptPointerPhase::Cancel => {
                match self.last_pointer_positions.get(&(pointer_id, script_id)) {
                    Some(&(prev_x, prev_y)) => (local_x - prev_x, local_y - prev_y),
                    None => (0.0, 0.0),
                }
            }
        };
        let (invoked, consumed) =
            self.invoke_pointer(script_id, phase, pointer_id, local_x, local_y, dx, dy);
        match phase {
            ScriptPointerPhase::Down | ScriptPointerPhase::Move => {
                self.last_pointer_positions
                    .insert((pointer_id, script_id), (local_x, local_y));
            }
            ScriptPointerPhase::Up | ScriptPointerPhase::Cancel => {
                self.last_pointer_positions.remove(&(pointer_id, script_id));
            }
        }
        let captured = match phase {
            ScriptPointerPhase::Down => {
                if consumed {
                    self.captured_pointers
                        .insert(pointer_id, (script_id, node, local_x, local_y));
                    Some(node)
                } else {
                    None
                }
            }
            ScriptPointerPhase::Move => {
                if let Some((sid, cap_node, px, py)) = self.captured_pointers.get_mut(&pointer_id)
                    && *sid == script_id
                {
                    *px = local_x;
                    *py = local_y;
                    Some(*cap_node)
                } else if consumed {
                    if self.active_pointers.contains(&pointer_id) {
                        self.captured_pointers
                            .insert(pointer_id, (script_id, node, local_x, local_y));
                    }
                    Some(node)
                } else {
                    None
                }
            }
            ScriptPointerPhase::Up | ScriptPointerPhase::Cancel => {
                if self
                    .captured_pointers
                    .get(&pointer_id)
                    .is_some_and(|&(sid, ..)| sid == script_id)
                {
                    self.captured_pointers.remove(&pointer_id);
                    Some(node)
                } else if consumed {
                    Some(node)
                } else {
                    None
                }
            }
        };
        ScriptPointerDispatch {
            captured,
            dirtied: invoked || captured.is_some(),
        }
    }

    /// Route an already-captured pointer's `Move`, `Up`, or `Cancel` event to its owning script.
    pub fn dispatch_captured_pointer(
        &mut self,
        phase: ScriptPointerPhase,
        pointer_id: i32,
        screen_x: f32,
        screen_y: f32,
        world_fn: impl FnOnce(NodeIdx) -> Mat2D,
    ) -> ScriptPointerDispatch {
        let Some(&(script_id, node, _, _)) = self.captured_pointers.get(&pointer_id) else {
            return ScriptPointerDispatch::default();
        };
        let world = world_fn(node);
        let mut inv = Mat2D::default();
        let pt = nux_kernels::math::vec2d::Vec2D::new(screen_x, screen_y);
        let local = if world.invert(&mut inv) { inv * pt } else { pt };
        self.dispatch_pointer_for_node(node, script_id, phase, pointer_id, local.x, local.y)
    }

    /// Dispatch a wheel event at node-local `(local_x, local_y)` to `script_id`.
    /// Returns `(consumed, dirtied)`.
    pub fn dispatch_wheel_for_node(
        &mut self,
        script_id: ScriptId,
        local_x: f32,
        local_y: f32,
        dx: f32,
        dy: f32,
    ) -> (bool, bool) {
        let ext_opt = self
            .scripts
            .get_mut(script_id.as_usize())
            .filter(|s| s.alive)
            .and_then(|s| s.external.take());
        if let Some(mut ext) = ext_opt {
            ext.set_pointer_modifiers(self.pointer_modifiers);
            let (invoked, handled) = ext.pointer_wheel(local_x, local_y, dx, dy);
            self.drain_external_side_effects(script_id, ext.as_mut());
            if let Some(s) = self.scripts.get_mut(script_id.as_usize()) {
                s.external = Some(ext);
            }
            return (handled, invoked);
        }
        (false, false)
    }

    /// Invoke the pointer handler for `script_id`, returning `(invoked, consumed)`.
    fn invoke_pointer(
        &mut self,
        script_id: ScriptId,
        phase: ScriptPointerPhase,
        pointer_id: i32,
        local_x: f32,
        local_y: f32,
        dx: f32,
        dy: f32,
    ) -> (bool, bool) {
        let ext_opt = self
            .scripts
            .get_mut(script_id.as_usize())
            .filter(|s| s.alive)
            .and_then(|s| s.external.take());
        if let Some(mut ext) = ext_opt {
            ext.set_pointer_modifiers(self.pointer_modifiers);
            let (invoked, consumed) =
                ext.pointer_event(phase, pointer_id, local_x, local_y, dx, dy);
            self.drain_external_side_effects(script_id, ext.as_mut());
            if let Some(s) = self.scripts.get_mut(script_id.as_usize()) {
                s.external = Some(ext);
            }
            return (invoked, consumed);
        }
        (false, false)
    }
}

impl Default for ScriptTable {
    fn default() -> Self {
        Self::new()
    }
}

fn apply_external_input(
    ext: &mut dyn ExternalScriptInstance,
    name: &str,
    value: &ScriptInputValue,
    templates: &Rc<RefCell<CompactStringHashMap<ScriptArtboardTemplate>>>,
    images: &Rc<RefCell<CompactStringHashMap<Rc<dyn RenderImage>>>>,
    images_by_id: &Rc<RefCell<CompactU64HashMap<u32, Rc<dyn RenderImage>>>>,
    video_bridge: Option<Rc<RefCell<ScriptVideoBridge>>>,
    scene_init: Option<&Rc<dyn Fn(&mut crate::scene::Scene)>>,
) {
    match value {
        ScriptInputValue::Number(v) => ext.set_number(name, *v),
        ScriptInputValue::Bool(v) => ext.set_bool(name, *v),
        ScriptInputValue::String(s) => ext.set_string(name, s),
        ScriptInputValue::Color(c) => ext.set_color(name, *c),
        ScriptInputValue::Artboard(opt_name) => {
            let tpl = opt_name
                .as_deref()
                .and_then(|n| templates.borrow().get(n).cloned());
            ext.set_artboard_with_init(name, tpl, scene_init.cloned());
        }
        ScriptInputValue::Image(opt_ref) => {
            let img = match opt_ref {
                Some(ScriptAssetRef::Id(id)) => images_by_id.borrow().get(id).cloned(),
                Some(ScriptAssetRef::Name(n)) => images.borrow().get(n).cloned(),
                None => None,
            };
            ext.set_image(name, img);
        }
        ScriptInputValue::Video(_) => {
            ext.set_video(name, video_bridge);
        }
        ScriptInputValue::Model3d(_) | ScriptInputValue::Material3d(_) => {}
        ScriptInputValue::Trigger(_) => {}
    }
}
