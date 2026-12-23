//! Slim non-legacy scripting host seam (replaces `scripting.rs` when
//! `legacy-runtime` is disabled in shipping `nux-capi` builds).

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::{error::Error, fmt};

use nux_render_api::{
    BlendMode, Factory as RenderFactory, RawPath, RenderPaintStyle, Renderer, StrokeCap, StrokeJoin,
};

#[derive(Debug, Clone, PartialEq)]
pub enum HostValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    List(Vec<HostValue>),
    Object(BTreeMap<String, HostValue>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct HostCommand {
    pub name: String,
    pub payload: HostValue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptError {
    message: String,
    resource_code: Option<String>,
}

impl ScriptError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            resource_code: None,
        }
    }

    pub fn with_resource_code(
        message: impl Into<String>,
        resource_code: impl Into<String>,
    ) -> Self {
        Self {
            message: message.into(),
            resource_code: Some(resource_code.into()),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn resource_code(&self) -> Option<&str> {
        self.resource_code.as_deref()
    }

    pub fn with_context(mut self, context: impl fmt::Display) -> Self {
        self.message = format!("{context}: {}", self.message);
        self
    }
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for ScriptError {}

#[derive(Debug, Clone, Copy)]
pub struct ScriptModule<'a> {
    pub name: &'a str,
    pub payload: &'a [u8],
}

impl<'a> ScriptModule<'a> {
    pub fn new(name: &'a str, payload: &'a [u8]) -> Self {
        Self { name, payload }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptModuleFailure {
    pub name: String,
    pub error: ScriptError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScriptMethod {
    Init,
    Measure,
    Resize,
    Advance,
    Update,
    Draw,
    Evaluate,
    Transform,
    TransformValue,
    Interpolate,
    PointerDown,
    PointerMove,
    PointerUp,
    PointerCancel,
    PointerEnter,
    PointerExit,
    PointerScroll,
    KeyboardEvent,
    TextEvent,
    GamepadConnected,
    GamepadEvent,
    GamepadDisconnected,
    PerformAction,
    Perform,
}

impl ScriptMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            ScriptMethod::Init => "init",
            ScriptMethod::Measure => "measure",
            ScriptMethod::Resize => "resize",
            ScriptMethod::Advance => "advance",
            ScriptMethod::Update => "update",
            ScriptMethod::Draw => "draw",
            ScriptMethod::Evaluate => "evaluate",
            ScriptMethod::Transform => "transform",
            ScriptMethod::TransformValue => "transformValue",
            ScriptMethod::Interpolate => "interpolate",
            ScriptMethod::PointerDown => "pointerDown",
            ScriptMethod::PointerMove => "pointerMove",
            ScriptMethod::PointerUp => "pointerUp",
            ScriptMethod::PointerCancel => "pointerCancel",
            ScriptMethod::PointerEnter => "pointerEnter",
            ScriptMethod::PointerExit => "pointerExit",
            ScriptMethod::PointerScroll => "pointerScroll",
            ScriptMethod::KeyboardEvent => "keyboardEvent",
            ScriptMethod::TextEvent => "textEvent",
            ScriptMethod::GamepadConnected => "gamepadConnected",
            ScriptMethod::GamepadEvent => "gamepadEvent",
            ScriptMethod::GamepadDisconnected => "gamepadDisconnected",
            ScriptMethod::PerformAction => "performAction",
            ScriptMethod::Perform => "perform",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptListenerActionMethod {
    PerformAction,
    Perform,
}

impl ScriptListenerActionMethod {
    pub fn as_script_method(self) -> ScriptMethod {
        match self {
            Self::PerformAction => ScriptMethod::PerformAction,
            Self::Perform => ScriptMethod::Perform,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScriptedDrawableInputResult {
    pub invoked: bool,
    pub handled: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScriptedDrawablePointerHit {
    #[default]
    None,
    Hit,
    HitOpaque,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScriptedDrawablePointerResult {
    pub invoked: bool,
    pub hit: ScriptedDrawablePointerHit,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct ScriptCoreString(Vec<u8>);

impl ScriptCoreString {
    pub fn from_bytes(bytes: impl Into<Vec<u8>>) -> Self {
        Self(bytes.into())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn as_c_str_bytes(&self) -> &[u8] {
        let end = self
            .0
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(self.0.len());
        self.0.get(..end).unwrap_or(&self.0)
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

impl From<String> for ScriptCoreString {
    fn from(value: String) -> Self {
        Self(value.into_bytes())
    }
}

impl From<&str> for ScriptCoreString {
    fn from(value: &str) -> Self {
        Self(value.as_bytes().to_vec())
    }
}

impl PartialEq<str> for ScriptCoreString {
    fn eq(&self, other: &str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl PartialEq<&str> for ScriptCoreString {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

/// Maximum number of pulses accepted in a single Luau `context:haptic(...)` call.
pub const MAX_SCRIPT_HAPTIC_PULSES_PER_CALL: usize = 64;

/// Maximum relative onset timestamp (`at`, in milliseconds) for a Luau haptic pulse.
pub const MAX_SCRIPT_HAPTIC_AT_MS: u32 = 30_000;

/// Minimum physical pulse duration in milliseconds.
pub const MIN_SCRIPT_HAPTIC_DURATION_MS: u32 = 1;

/// Maximum physical pulse duration in milliseconds.
pub const MAX_SCRIPT_HAPTIC_DURATION_MS: u32 = 10_000;

/// Closed set of 11 built-in perceptual haptic preset names.
pub const SCRIPT_HAPTIC_PRESET_NAMES: [&str; 11] = [
    "selection",
    "light",
    "medium",
    "heavy",
    "soft",
    "rigid",
    "success",
    "warning",
    "error",
    "nudge",
    "buzz",
];

/// Returns the canonical `&'static str` for a built-in haptic preset name, if valid.
pub fn canonical_script_haptic_preset(name: &str) -> Option<&'static str> {
    SCRIPT_HAPTIC_PRESET_NAMES
        .iter()
        .copied()
        .find(|&p| p == name)
}

/// One custom haptic pulse requested by a Luau script (`context:haptic(...)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScriptHapticPulse {
    pub at_ms: f32,
    pub duration_ms: u32,
    pub intensity: f32,
}

/// Outbound haptic request queued by a Luau script instance.
#[derive(Debug, Clone, PartialEq)]
pub enum ScriptHapticRequest {
    Preset {
        preset: &'static str,
        intensity: f32,
    },
    Pulses(Vec<ScriptHapticPulse>),
    Stop,
}

/// Coalesce a per-instance pending [`ScriptHapticRequest`] queue in O(1) time
/// and bounded space (`len <= 2`):
/// - `Stop` drops any prior unpublished plays and keeps a single leading `Stop`.
/// - `Preset` / `Pulses` replaces any trailing unpublished play while preserving
///   a leading `Stop`.
pub fn push_coalesced_script_haptic(
    queue: &mut Vec<ScriptHapticRequest>,
    req: ScriptHapticRequest,
) {
    match req {
        ScriptHapticRequest::Stop => {
            queue.clear();
            queue.push(ScriptHapticRequest::Stop);
        }
        play => {
            if matches!(
                queue.last(),
                Some(ScriptHapticRequest::Preset { .. } | ScriptHapticRequest::Pulses(_))
            ) {
                queue.pop();
            }
            queue.push(play);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ScriptValue {
    Nil,
    Bool(bool),
    Number(f64),
    String(String),
    CoreString(ScriptCoreString),
    Color(u32),
    Vec2 { x: f32, y: f32 },
    Vec3 { x: f32, y: f32, z: f32 },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ScriptOptionalMethodResult {
    Missing,
    Returned(ScriptValue),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptInterpolatorMethod {
    Transform,
    TransformValue,
    Interpolate,
}

impl ScriptInterpolatorMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Transform => "transform",
            Self::TransformValue => "transformValue",
            Self::Interpolate => "interpolate",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScriptOptionalNumberResult {
    Missing,
    Returned(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptDataConverterMethod {
    Convert,
    ReverseConvert,
}

impl ScriptDataConverterMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Convert => "convert",
            Self::ReverseConvert => "reverseConvert",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ScriptDataConverterOptionalCall {
    Missing,
    UnsupportedInput,
    Returned(ScriptValue),
}

#[derive(Debug, Clone, Default)]
pub struct ScriptNode {
    pub path: Option<RawPath>,
}

impl ScriptNode {
    pub fn position(&self) -> (f32, f32) {
        (0.0, 0.0)
    }
    pub fn set_position(&self, _x: f32, _y: f32) {}
    pub fn x(&self) -> f32 {
        0.0
    }
    pub fn set_x(&self, _v: f32) {}
    pub fn y(&self) -> f32 {
        0.0
    }
    pub fn set_y(&self, _v: f32) {}
    pub fn rotation(&self) -> f32 {
        0.0
    }
    pub fn set_rotation(&self, _v: f32) {}
    pub fn scale_x(&self) -> f32 {
        1.0
    }
    pub fn set_scale_x(&self, _v: f32) {}
    pub fn scale_y(&self) -> f32 {
        1.0
    }
    pub fn set_scale_y(&self, _v: f32) {}
    pub fn world_transform(&self) -> nux_render_api::Mat2D {
        nux_render_api::Mat2D::IDENTITY
    }
    pub fn set_world_transform(&self, _m: nux_render_api::Mat2D) {}
    pub fn parent(&self) -> Option<ScriptNode> {
        None
    }
    pub fn children(&self) -> Vec<ScriptNode> {
        Vec::new()
    }
    pub fn as_path(&self) -> Option<RawPath> {
        self.path.clone()
    }
    pub fn path(&self) -> Option<RawPath> {
        self.path.clone()
    }
    pub fn as_paint(&self) -> Option<ScriptPaint> {
        None
    }
    pub fn paint(&self) -> Option<ScriptPaint> {
        None
    }
    pub fn decompose(&self, _m: nux_render_api::Mat2D) {}
}

#[derive(Debug, Clone, Copy)]
pub struct ScriptPaint {
    pub style: RenderPaintStyle,
    pub color: u32,
    pub thickness: f32,
    pub join: StrokeJoin,
    pub cap: StrokeCap,
    pub feather: f32,
    pub blend_mode: u8,
}

impl ScriptPaint {
    pub fn blend_mode(&self) -> BlendMode {
        match self.blend_mode {
            3 => BlendMode::SrcOver,
            14 => BlendMode::Screen,
            15 => BlendMode::Overlay,
            16 => BlendMode::Darken,
            17 => BlendMode::Lighten,
            18 => BlendMode::ColorDodge,
            19 => BlendMode::ColorBurn,
            20 => BlendMode::HardLight,
            21 => BlendMode::SoftLight,
            22 => BlendMode::Difference,
            23 => BlendMode::Exclusion,
            24 => BlendMode::Multiply,
            25 => BlendMode::Hue,
            26 => BlendMode::Saturation,
            27 => BlendMode::Color,
            28 => BlendMode::Luminosity,
            _ => BlendMode::SrcOver,
        }
    }
}

/// Retired legacy `.riv` ViewModel handle placeholder when `legacy-runtime` is off.
#[derive(Debug, Clone, Default)]
pub struct ScriptViewModel {
    _private: (),
}

/// Retired legacy `.riv` ScriptedContextSource placeholder when `legacy-runtime` is off.
#[derive(Debug, Clone, Default)]
pub struct ScriptedContextSource {
    _private: (),
}

impl ScriptedContextSource {
    pub fn retain_failed_script_cleanup(&self, _cleanup: Rc<dyn Fn()>) -> bool {
        false
    }
}

/// Retired legacy `.riv` ScriptListenerInvocation placeholder when `legacy-runtime` is off.
#[derive(Debug, Clone, Default)]
pub struct ScriptListenerInvocation {
    _private: (),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptImage {
    file_asset_index: u64,
    asset_global_id: u32,
}

impl ScriptImage {
    pub fn file_asset_index(self) -> u64 {
        self.file_asset_index
    }

    #[doc(hidden)]
    pub fn asset_global_id(self) -> u32 {
        self.asset_global_id
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScriptImageAssets {}

impl ScriptImageAssets {
    pub fn named(&self, _name: &str) -> Option<ScriptImage> {
        None
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::empty()
    }
}

#[derive(Clone, Default)]
pub struct ScriptFont {
    asset_global_id: Option<u32>,
    live_font_bytes: Option<Arc<[u8]>>,
    native_font: Option<nux_kernels::text::text_engine::FontRef>,
}

impl fmt::Debug for ScriptFont {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptFont")
            .field("asset_global_id", &self.asset_global_id)
            .field("live_font_bytes", &self.live_font_bytes)
            .field("native_font", &self.native_font.is_some())
            .finish()
    }
}

impl ScriptFont {
    #[doc(hidden)]
    pub fn from_native_font(font: nux_kernels::text::text_engine::FontRef) -> Self {
        Self {
            asset_global_id: None,
            live_font_bytes: None,
            native_font: Some(font),
        }
    }
    #[doc(hidden)]
    pub fn native_font(&self) -> Option<nux_kernels::text::text_engine::FontRef> {
        self.native_font.clone()
    }
    #[doc(hidden)]
    pub fn with_native_font(mut self, font: nux_kernels::text::text_engine::FontRef) -> Self {
        self.native_font = Some(font);
        self
    }
    #[doc(hidden)]
    pub fn with_resolved_font_bytes(mut self, bytes: Arc<[u8]>) -> Self {
        self.live_font_bytes = Some(bytes);
        self
    }
    #[doc(hidden)]
    pub fn asset_global_id(&self) -> Option<u32> {
        self.asset_global_id
    }
    #[doc(hidden)]
    pub fn live_font_bytes_arc(&self) -> Option<&Arc<[u8]>> {
        self.live_font_bytes.as_ref()
    }
}

pub trait ScriptHost {
    fn mark_script_update(&mut self) {}
    fn requires_atomic_script_callbacks(&self) -> bool {
        false
    }
}

#[derive(Debug, Default)]
pub struct NoopScriptHost;

impl ScriptHost for NoopScriptHost {}

#[derive(Clone, Debug, Default)]
pub struct ScriptAnimation;

impl ScriptAnimation {
    pub fn duration(&self) -> f32 {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptAnimationTime {
    Seconds,
    Frames,
    Percentage,
}

pub trait ScriptArtboard {
    fn retained_handle(&self) -> Box<dyn ScriptArtboard>;
    fn width(&self) -> f32;
    fn height(&self) -> f32;
    fn frame_origin(&self) -> bool;
    fn set_width(&mut self, width: f32);
    fn set_height(&mut self, height: f32);
    fn set_frame_origin(&mut self, frame_origin: bool);
    fn bounds(&self) -> nux_render_api::Aabb;
    fn add_to_path(
        &mut self,
        path: &mut RawPath,
        transform: Option<nux_render_api::Mat2D>,
    ) -> Result<(), ScriptError>;
    fn dispatch_input(
        &mut self,
        method: ScriptMethod,
        invocation: &ScriptListenerInvocation,
    ) -> Result<u32, ScriptError>;
    fn dispatch_scroll(
        &mut self,
        pointer_id: i32,
        x: f32,
        y: f32,
        event: nux_kernels::scroll_event::ScrollEvent,
        timestamp_seconds: f32,
    ) -> Result<u32, ScriptError>;
    fn data(&self) -> Option<ScriptViewModel> {
        None
    }
    fn instance(
        &self,
        view_model: Option<ScriptViewModel>,
    ) -> Result<Box<dyn ScriptArtboard>, ScriptError>;
    fn instance_with_factory(
        &self,
        view_model: Option<ScriptViewModel>,
        _factory: &mut dyn RenderFactory,
    ) -> Result<Box<dyn ScriptArtboard>, ScriptError> {
        self.instance(view_model)
    }
    fn advance(&mut self, _seconds: f32) -> Result<bool, ScriptError> {
        Ok(false)
    }
    fn animation(&self, _name: &str) -> Result<Option<ScriptAnimation>, ScriptError> {
        Ok(None)
    }
    fn advance_animation(
        &mut self,
        _animation: &mut ScriptAnimation,
        _seconds: f32,
    ) -> Result<bool, ScriptError> {
        Ok(false)
    }
    fn set_animation_time(
        &mut self,
        _animation: &mut ScriptAnimation,
        _value: f32,
        _mode: ScriptAnimationTime,
    ) -> Result<(), ScriptError> {
        Ok(())
    }
    fn node(&self, _name: &str) -> Result<Option<ScriptNode>, ScriptError> {
        Ok(None)
    }
    fn draw(
        &mut self,
        factory: &mut dyn RenderFactory,
        renderer: &mut dyn Renderer,
    ) -> Result<(), ScriptError>;
    fn property_key(&self, _name: &[u8]) -> u32 {
        u32::MAX
    }
    fn draw_modulated(
        &mut self,
        _factory: &mut dyn RenderFactory,
        _renderer: &mut dyn Renderer,
        _key: u32,
    ) -> Result<(), ScriptError> {
        Err(ScriptError::new(
            "artboard does not support color modulation",
        ))
    }
}

pub trait PreparedScriptArtboard: fmt::Debug {
    fn construct(self: Box<Self>) -> Result<Box<dyn ScriptArtboard>, ScriptError>;
}

#[derive(Clone)]
pub struct ScriptTransitionChildRef {
    pub transform: nux_render_api::Mat2D,
}

pub trait ScriptInstance {
    fn poll_async_work(&mut self) -> Result<bool, ScriptError> {
        Ok(false)
    }
    fn advance_scripted_data_binds(
        &mut self,
        _elapsed_seconds: f32,
        _host: &mut dyn ScriptHost,
    ) -> bool {
        false
    }
    fn set_context_view_model(
        &mut self,
        _view_model: Option<ScriptViewModel>,
    ) -> Result<(), ScriptError> {
        Ok(())
    }
    fn set_context_view_model_chain(
        &mut self,
        view_model: Option<ScriptViewModel>,
        _parents: Vec<Option<ScriptViewModel>>,
    ) -> Result<(), ScriptError> {
        self.set_context_view_model(view_model)
    }
    fn set_context_source(
        &mut self,
        _source: Option<ScriptedContextSource>,
    ) -> Result<(), ScriptError> {
        Ok(())
    }
    fn clear_unresolved_context_view_model(&mut self) -> Result<(), ScriptError> {
        self.set_context_view_model(None)
    }
    fn has_method(&self, _method: ScriptMethod) -> Result<bool, ScriptError> {
        Ok(true)
    }
    fn call_method(
        &mut self,
        method: ScriptMethod,
        args: &[ScriptValue],
        host: &mut dyn ScriptHost,
    ) -> Result<ScriptValue, ScriptError>;
    fn call_optional_method(
        &mut self,
        method: ScriptMethod,
        args: &[ScriptValue],
        host: &mut dyn ScriptHost,
    ) -> Result<ScriptOptionalMethodResult, ScriptError> {
        if !self.has_method(method)? {
            return Ok(ScriptOptionalMethodResult::Missing);
        }
        self.call_method(method, args, host)
            .map(ScriptOptionalMethodResult::Returned)
    }
    /// Invoke optional `measure(self, maxW, maxH)` and accept either a `Vector`
    /// return value or a numeric `(width, height)` return pair.
    fn call_layout_measure(
        &mut self,
        max_w: f32,
        max_h: f32,
        host: &mut dyn ScriptHost,
    ) -> Result<Option<(f32, f32)>, ScriptError> {
        let args = [
            ScriptValue::Number(f64::from(max_w)),
            ScriptValue::Number(f64::from(max_h)),
        ];
        match self.call_optional_method(ScriptMethod::Measure, &args, host)? {
            ScriptOptionalMethodResult::Returned(
                ScriptValue::Vec2 { x, y } | ScriptValue::Vec3 { x, y, .. },
            ) => Ok(Some((
                if x.is_finite() { x.max(0.0) } else { 0.0 },
                if y.is_finite() { y.max(0.0) } else { 0.0 },
            ))),
            _ => Ok(None),
        }
    }
    fn call_interpolator(
        &mut self,
        method: ScriptInterpolatorMethod,
        args: &[f32],
        host: &mut dyn ScriptHost,
    ) -> Result<ScriptOptionalNumberResult, ScriptError> {
        let script_method = match method {
            ScriptInterpolatorMethod::Transform => ScriptMethod::Transform,
            ScriptInterpolatorMethod::TransformValue => ScriptMethod::TransformValue,
            ScriptInterpolatorMethod::Interpolate => ScriptMethod::Interpolate,
        };
        let args = args
            .iter()
            .map(|value| ScriptValue::Number(f64::from(*value)))
            .collect::<Vec<_>>();
        Ok(
            match self.call_optional_method(script_method, &args, host)? {
                ScriptOptionalMethodResult::Missing => ScriptOptionalNumberResult::Missing,
                ScriptOptionalMethodResult::Returned(ScriptValue::Number(value)) => {
                    ScriptOptionalNumberResult::Returned(value as f32)
                }
                ScriptOptionalMethodResult::Returned(_) => {
                    ScriptOptionalNumberResult::Returned(0.0)
                }
            },
        )
    }
    fn call_advance_truthy(
        &mut self,
        elapsed_seconds: f32,
        host: &mut dyn ScriptHost,
    ) -> Result<bool, ScriptError> {
        let value = self.call_method(
            ScriptMethod::Advance,
            &[ScriptValue::Number(f64::from(elapsed_seconds))],
            host,
        )?;
        Ok(!matches!(
            value,
            ScriptValue::Nil | ScriptValue::Bool(false)
        ))
    }
    fn call_method_with_factory(
        &mut self,
        method: ScriptMethod,
        args: &[ScriptValue],
        host: &mut dyn ScriptHost,
        factory: &mut dyn RenderFactory,
    ) -> Result<ScriptValue, ScriptError> {
        let _ = factory;
        self.call_method(method, args, host)
    }
    fn call_listener_action(
        &mut self,
        method: ScriptListenerActionMethod,
        invocation: &ScriptListenerInvocation,
        host: &mut dyn ScriptHost,
    ) -> Result<(), ScriptError> {
        let _ = invocation;
        self.call_method(method.as_script_method(), &[], host)
            .map(|_| ())
    }
    fn call_preferred_listener_action(
        &mut self,
        _invocation: &ScriptListenerInvocation,
        _host: &mut dyn ScriptHost,
    ) -> Result<bool, ScriptError> {
        Ok(false)
    }
    fn call_scripted_drawable_input(
        &mut self,
        _invocation: &ScriptListenerInvocation,
        _host: &mut dyn ScriptHost,
    ) -> Result<ScriptedDrawableInputResult, ScriptError> {
        Ok(ScriptedDrawableInputResult::default())
    }
    fn call_scripted_drawable_scroll(
        &mut self,
        _pointer_id: i32,
        _local_x: f32,
        _local_y: f32,
        _event: nux_kernels::scroll_event::ScrollEvent,
        _timestamp: f32,
        _host: &mut dyn ScriptHost,
    ) -> Result<ScriptedDrawablePointerResult, ScriptError> {
        Ok(ScriptedDrawablePointerResult::default())
    }
    /// Update keyboard modifier bitmask (`SHIFT=1, CTRL=2, ALT=4, META=8`)
    /// delivered on subsequent `call_scripted_drawable_pointer` calls.
    fn set_pointer_modifiers(&mut self, _modifiers: u8) {}

    fn call_scripted_drawable_pointer(
        &mut self,
        _method: ScriptMethod,
        _pointer_id: i32,
        _local_x: f32,
        _local_y: f32,
        _dx: f32,
        _dy: f32,
        _host: &mut dyn ScriptHost,
    ) -> Result<ScriptedDrawablePointerResult, ScriptError> {
        Ok(ScriptedDrawablePointerResult::default())
    }
    fn call_input_trigger(
        &mut self,
        _name: &str,
        _host: &mut dyn ScriptHost,
    ) -> Result<(), ScriptError> {
        Ok(())
    }
    fn call_input_trigger_core(
        &mut self,
        name: &ScriptCoreString,
        host: &mut dyn ScriptHost,
    ) -> Result<(), ScriptError> {
        let name = std::str::from_utf8(name.as_c_str_bytes()).map_err(|_| {
            ScriptError::new("script backend does not support non-UTF-8 authored input names")
        })?;
        self.call_input_trigger(name, host)
    }
    fn call_init(&mut self, host: &mut dyn ScriptHost) -> Result<bool, ScriptError> {
        let value = self.call_method(ScriptMethod::Init, &[], host)?;
        Ok(!matches!(
            value,
            ScriptValue::Nil | ScriptValue::Bool(false)
        ))
    }
    fn call_init_with_factory(
        &mut self,
        host: &mut dyn ScriptHost,
        factory: &mut dyn RenderFactory,
    ) -> Result<bool, ScriptError> {
        let value = self.call_method_with_factory(ScriptMethod::Init, &[], host, factory)?;
        Ok(!matches!(
            value,
            ScriptValue::Nil | ScriptValue::Bool(false)
        ))
    }
    fn user_init_pending(&mut self) -> Result<bool, ScriptError> {
        Ok(false)
    }
    fn script_lifetime_valid(&self) -> bool {
        true
    }
    fn invalidate_for_init_retry(&mut self) {}
    fn prepare_init_retry(&mut self) -> Result<(), ScriptError> {
        Ok(())
    }
    fn prepare_init_retry_with_factory(
        &mut self,
        _factory: &mut dyn RenderFactory,
    ) -> Result<(), ScriptError> {
        Ok(())
    }
    fn call_path_effect_update(
        &mut self,
        _source: RawPath,
        _node: ScriptNode,
        _host: &mut dyn ScriptHost,
    ) -> Result<Option<RawPath>, ScriptError> {
        Err(ScriptError::new(
            "script path effects require backend path userdata support",
        ))
    }
    fn call_draw(
        &mut self,
        _factory: &mut dyn RenderFactory,
        _renderer: &mut dyn Renderer,
        _host: &mut dyn ScriptHost,
    ) -> Result<(), ScriptError> {
        Err(ScriptError::new(
            "script draw requires a backend renderer binding",
        ))
    }
    /// Drain outbound `context:emit(name, payload?)` events queued by this instance.
    /// Payload values are `ScriptValue::Nil`, `Number`, `Bool`, or `String`.
    fn drain_emitted_events(&mut self) -> Vec<(String, ScriptValue)> {
        Vec::new()
    }
    /// Drain outbound `context:haptic(...)` / `context:stopHaptics()` requests
    /// queued by this instance.
    fn drain_haptic_requests(&mut self) -> Vec<ScriptHapticRequest> {
        Vec::new()
    }
    /// Returns `true` (and clears the flag) if a script callback faulted since
    /// the previous check — including non-resource Luau errors caught internally
    /// by the VM — so host adapters can abort auxiliary side effects (such as
    /// nested artboard haptics).
    fn take_callback_faulted(&mut self) -> bool {
        false
    }
    /// Take any pending desktop cursor override requested via `context:setCursor(keyword?)`.
    /// `Some(Some(keyword))` sets an explicit cursor; `Some(None)` clears back to CSS resolution;
    /// `None` means the script did not change the cursor since the last drain.
    fn take_cursor_override(&mut self) -> Option<Option<String>> {
        None
    }
    /// Update the logical box dimensions reported by `context:size()`.
    fn set_context_size(&mut self, _width: f32, _height: f32) {}
    fn transition_manages_to(&self) -> bool {
        true
    }
    fn call_transition_changed(
        &mut self,
        _from: &ScriptTransitionChildRef,
        _to: &ScriptTransitionChildRef,
        _direction: i32,
        _host: &mut dyn ScriptHost,
    ) -> Result<(), ScriptError> {
        Err(ScriptError::new(
            "transition changed requires backend child userdata support",
        ))
    }
    fn call_transition_draw(
        &mut self,
        _factory: &mut dyn RenderFactory,
        _renderer: &mut dyn Renderer,
        _from: &ScriptTransitionChildRef,
        _to: &ScriptTransitionChildRef,
        _host: &mut dyn ScriptHost,
    ) -> Result<(), ScriptError> {
        Err(ScriptError::new(
            "transition draw requires backend child userdata support",
        ))
    }
    fn call_data_converter(
        &mut self,
        _method: ScriptDataConverterMethod,
        _value: ScriptValue,
    ) -> Result<ScriptValue, ScriptError> {
        Err(ScriptError::new(
            "scripted data conversion requires backend data-value support",
        ))
    }
    fn call_data_converter_if_present(
        &mut self,
        method: ScriptDataConverterMethod,
        value: ScriptValue,
    ) -> Result<Option<ScriptValue>, ScriptError> {
        self.call_data_converter(method, value).map(Some)
    }
    fn call_optional_data_converter(
        &mut self,
        method: ScriptDataConverterMethod,
        value: Option<ScriptValue>,
    ) -> Result<ScriptDataConverterOptionalCall, ScriptError> {
        let Some(value) = value else {
            return if self.has_data_converter_method(method)? {
                Ok(ScriptDataConverterOptionalCall::UnsupportedInput)
            } else {
                Ok(ScriptDataConverterOptionalCall::Missing)
            };
        };
        Ok(match self.call_data_converter_if_present(method, value)? {
            Some(value) => ScriptDataConverterOptionalCall::Returned(value),
            None => ScriptDataConverterOptionalCall::Missing,
        })
    }
    fn has_data_converter_method(
        &self,
        _method: ScriptDataConverterMethod,
    ) -> Result<bool, ScriptError> {
        Ok(true)
    }
    fn get_input(&self, name: &str) -> Result<ScriptValue, ScriptError>;
    fn set_input(&mut self, name: &str, value: ScriptValue) -> Result<(), ScriptError>;
    fn set_input_core(
        &mut self,
        name: &ScriptCoreString,
        value: ScriptValue,
    ) -> Result<(), ScriptError> {
        let name = std::str::from_utf8(name.as_c_str_bytes()).map_err(|_| {
            ScriptError::new("script backend does not support non-UTF-8 authored input names")
        })?;
        self.set_input(name, value)
    }
    fn set_artboard_input(
        &mut self,
        _name: &str,
        _artboard: Box<dyn ScriptArtboard>,
    ) -> Result<(), ScriptError> {
        Err(ScriptError::new(
            "script artboard inputs require backend userdata support",
        ))
    }
    fn set_artboard_input_core(
        &mut self,
        name: &ScriptCoreString,
        artboard: Box<dyn ScriptArtboard>,
    ) -> Result<(), ScriptError> {
        let name = std::str::from_utf8(name.as_c_str_bytes()).map_err(|_| {
            ScriptError::new("script backend does not support non-UTF-8 authored input names")
        })?;
        self.set_artboard_input(name, artboard)
    }
    fn set_prepared_artboard_input_core(
        &mut self,
        name: &ScriptCoreString,
        recipe: Box<dyn PreparedScriptArtboard>,
    ) -> Result<(), ScriptError> {
        if !self.script_artboard_input_context_live() {
            return Ok(());
        }
        self.set_artboard_input_core(name, recipe.construct()?)
    }
    fn script_artboard_input_context_live(&self) -> bool {
        self.script_lifetime_valid()
    }
    fn set_view_model_input(
        &mut self,
        _name: &str,
        _view_model: ScriptViewModel,
    ) -> Result<(), ScriptError> {
        Err(ScriptError::new(
            "script view-model inputs require backend userdata support",
        ))
    }
    fn set_view_model_input_core(
        &mut self,
        name: &ScriptCoreString,
        view_model: ScriptViewModel,
    ) -> Result<(), ScriptError> {
        let name = std::str::from_utf8(name.as_c_str_bytes()).map_err(|_| {
            ScriptError::new("script backend does not support non-UTF-8 authored input names")
        })?;
        self.set_view_model_input(name, view_model)
    }
    fn set_image_input(
        &mut self,
        _name: &str,
        _image: Option<Rc<dyn nux_render_api::RenderImage>>,
    ) -> Result<(), ScriptError> {
        Err(ScriptError::new(
            "script image inputs require backend userdata support",
        ))
    }
    fn set_image_input_core(
        &mut self,
        name: &ScriptCoreString,
        image: Option<Rc<dyn nux_render_api::RenderImage>>,
    ) -> Result<(), ScriptError> {
        let name = std::str::from_utf8(name.as_c_str_bytes()).map_err(|_| {
            ScriptError::new("script backend does not support non-UTF-8 authored input names")
        })?;
        self.set_image_input(name, image)
    }
    fn set_video_controller(
        &mut self,
        name: &str,
        video: Option<Rc<dyn ScriptVideoController>>,
    ) -> Result<(), ScriptError> {
        let _ = (name, video);
        Err(ScriptError::new(
            "script video controller inputs require backend userdata support",
        ))
    }
}

/// Engine-agnostic video occurrence controller exposed to Luau `Input<Video>` scripts.
pub trait ScriptVideoController {
    fn is_alive(&self) -> bool;
    fn duration(&self) -> f64;
    fn position(&self) -> f64;
    fn state(&self) -> f64;
    fn caption(&self) -> String;
    fn is_resource_limited(&self) -> bool;
    fn wants_play(&self) -> bool;
    fn next_event(&self) -> Option<&'static str>;
    fn render_image(&self) -> Option<Rc<dyn nux_render_api::RenderImage>>;
    fn play(&self);
    fn pause(&self);
    fn seek(&self, seconds: f64);
    fn set_rate(&self, rate: f32);
    fn set_volume(&self, volume: f32);
    fn set_muted(&self, muted: bool);
    fn set_looping(&self, enabled: bool);
    fn set_loop_range(&self, start: f64, end: f64);
}

#[derive(Clone)]
pub struct RuntimeScriptProgram(Rc<dyn std::any::Any>);

impl RuntimeScriptProgram {
    pub fn from_backend<T: 'static>(program: T) -> Self {
        Self(Rc::new(program))
    }
    pub fn backend<T: 'static>(&self) -> Option<&T> {
        self.0.downcast_ref()
    }
}

pub struct ScriptAssetRegistration<'a> {
    pub name: &'a str,
    pub bytecode: &'a [u8],
    pub is_protocol: bool,
    pub missing_dependencies: Vec<String>,
}

#[derive(Default)]
pub struct ScriptAssetRegistrationResult {
    pub completed: bool,
    pub program: Option<RuntimeScriptProgram>,
    pub missing_dependencies: Vec<String>,
    pub blocking_dependency: Option<String>,
    pub error: Option<ScriptError>,
}

pub trait ScriptProgramAdapter: fmt::Debug {
    fn register_script_asset(
        &self,
        registration: &ScriptAssetRegistration<'_>,
    ) -> Option<ScriptAssetRegistrationResult>;

    fn instantiate_program(
        &self,
        program: &RuntimeScriptProgram,
        context_present: bool,
        context_source: Option<ScriptedContextSource>,
        view_model: Option<ScriptViewModel>,
        parent_view_models: Vec<Option<ScriptViewModel>>,
        host: &mut dyn ScriptHost,
    ) -> Option<Result<Box<dyn ScriptInstance>, ScriptError>>;
}

pub trait ScriptingVm {
    fn route_to_import_factory(&self, _factory: &mut dyn RenderFactory) {}
    fn initializes_data_global_externally(&self) -> bool {
        false
    }
    fn initialize_data_global(
        &self,
        models: BTreeMap<String, ScriptViewModel>,
    ) -> Result<(), ScriptError>;
    fn install_render_factory(&self, factory: &mut dyn RenderFactory) -> Result<(), ScriptError>;
    fn install_rive_globals(&self) -> Result<(), ScriptError>;
    fn register_module(&self, name: &str, payload: &[u8]) -> Result<(), ScriptError>;
    fn clear_cached_module(&self, _name: &str) -> Option<Box<dyn std::any::Any>> {
        None
    }
    fn restore_cached_module(&self, _name: &str, _previous: Box<dyn std::any::Any>) {}
    fn register_script_assets(
        &self,
        scripts: &[ScriptAssetRegistration<'_>],
    ) -> Vec<ScriptAssetRegistrationResult>;
    fn instantiate_program(
        &self,
        program: &RuntimeScriptProgram,
        context_present: bool,
        context_source: Option<ScriptedContextSource>,
        view_model: Option<ScriptViewModel>,
        parent_view_models: Vec<Option<ScriptViewModel>>,
        host: &mut dyn ScriptHost,
    ) -> Result<Box<dyn ScriptInstance>, ScriptError>;
    fn instantiate_script(
        &self,
        name: &str,
        payload: &[u8],
        host: &mut dyn ScriptHost,
    ) -> Result<Box<dyn ScriptInstance>, ScriptError>;
    fn poll_async_work(&self) -> Result<bool, ScriptError> {
        Ok(false)
    }
    fn pending_async_work_sequence(&self) -> Option<u64> {
        None
    }
    fn poll_next_async_work(&self) -> Result<bool, ScriptError> {
        self.poll_async_work()
    }
    fn has_pending_async_work(&self) -> bool {
        false
    }
    fn perform_registration(&self, modules: &[ScriptModule<'_>]) -> Vec<ScriptModuleFailure> {
        let mut pending: Vec<usize> = (0..modules.len()).collect();
        loop {
            let before = pending.len();
            let mut failures = Vec::new();
            for index in pending {
                let Some(&module) = modules.get(index) else {
                    continue;
                };
                match self.register_module(module.name, module.payload) {
                    Ok(()) => {}
                    Err(error) => failures.push((index, error)),
                }
            }
            if failures.is_empty() {
                return Vec::new();
            }
            if failures.len() == before {
                return failures
                    .into_iter()
                    .map(|(index, error)| ScriptModuleFailure {
                        name: modules
                            .get(index)
                            .map(|module| module.name.to_owned())
                            .unwrap_or_default(),
                        error,
                    })
                    .collect();
            }
            pending = failures.into_iter().map(|(index, _)| index).collect();
        }
    }
}

impl<T: ScriptingVm + ?Sized> ScriptingVm for Rc<T> {
    fn route_to_import_factory(&self, factory: &mut dyn RenderFactory) {
        (**self).route_to_import_factory(factory)
    }
    fn initializes_data_global_externally(&self) -> bool {
        (**self).initializes_data_global_externally()
    }
    fn initialize_data_global(
        &self,
        models: BTreeMap<String, ScriptViewModel>,
    ) -> Result<(), ScriptError> {
        (**self).initialize_data_global(models)
    }
    fn install_render_factory(&self, factory: &mut dyn RenderFactory) -> Result<(), ScriptError> {
        (**self).install_render_factory(factory)
    }
    fn install_rive_globals(&self) -> Result<(), ScriptError> {
        (**self).install_rive_globals()
    }
    fn register_module(&self, name: &str, payload: &[u8]) -> Result<(), ScriptError> {
        (**self).register_module(name, payload)
    }
    fn clear_cached_module(&self, name: &str) -> Option<Box<dyn std::any::Any>> {
        (**self).clear_cached_module(name)
    }
    fn restore_cached_module(&self, name: &str, previous: Box<dyn std::any::Any>) {
        (**self).restore_cached_module(name, previous)
    }
    fn register_script_assets(
        &self,
        scripts: &[ScriptAssetRegistration<'_>],
    ) -> Vec<ScriptAssetRegistrationResult> {
        (**self).register_script_assets(scripts)
    }
    fn instantiate_program(
        &self,
        program: &RuntimeScriptProgram,
        present: bool,
        source: Option<ScriptedContextSource>,
        model: Option<ScriptViewModel>,
        parents: Vec<Option<ScriptViewModel>>,
        host: &mut dyn ScriptHost,
    ) -> Result<Box<dyn ScriptInstance>, ScriptError> {
        (**self).instantiate_program(program, present, source, model, parents, host)
    }
    fn instantiate_script(
        &self,
        name: &str,
        payload: &[u8],
        host: &mut dyn ScriptHost,
    ) -> Result<Box<dyn ScriptInstance>, ScriptError> {
        (**self).instantiate_script(name, payload, host)
    }
    fn poll_async_work(&self) -> Result<bool, ScriptError> {
        (**self).poll_async_work()
    }
    fn pending_async_work_sequence(&self) -> Option<u64> {
        (**self).pending_async_work_sequence()
    }
    fn poll_next_async_work(&self) -> Result<bool, ScriptError> {
        (**self).poll_next_async_work()
    }
    fn has_pending_async_work(&self) -> bool {
        (**self).has_pending_async_work()
    }
    fn perform_registration(&self, modules: &[ScriptModule<'_>]) -> Vec<ScriptModuleFailure> {
        (**self).perform_registration(modules)
    }
}
