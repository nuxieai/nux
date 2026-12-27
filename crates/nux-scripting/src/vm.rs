//! Luau VM boot + execution on `luaur` (pure-Rust Luau).
//!
//! Mirrors the shape of C++ `nux::ScriptingVM`
//! (`include/rive/lua/scripting_vm.hpp`, `src/lua/rive_lua_libs.cpp`):
//! the runtime never compiles Luau source — the editor ships precompiled
//! Luau bytecode inside `ScriptAsset`, and `ScriptingVM::loadModule` feeds
//! it straight to `luau_load`. [`ScriptVm::load_bytecode`] is the Rust
//! equivalent, on the safe Luau VM (`crates/nux-luau-vm`) through the
//! handle facade in `crate::luau`.
//!
//! Source compilation is deliberately owned by editor tooling. This baseline
//! surface accepts the precompiled Luau bytecode carried by `.riv` files.

mod buffer_ext;
mod bytecode;
mod command_server;
mod embedded_chunk;
mod host_dispatch;
pub(crate) mod host_memory_budget;
#[path = "vm/listener_invocation_slim.rs"]
mod listener_invocation;
mod logging_scripting_context;
pub(crate) mod lua_blob;
pub(crate) mod lua_canvas;
mod lua_color;
mod lua_data_value;
mod lua_font;
pub(crate) mod lua_image;
mod lua_image_decode;
mod lua_input;
mod lua_mat4;
mod lua_math;
mod lua_mesh;
mod lua_promise;
mod lua_rive_base;
mod lua_vec2d;
mod native_registration;
mod renderer;
#[cfg(all(test, feature = "compiler"))]
pub(crate) mod upstream_scripting_gpu_features;
#[cfg(all(test, feature = "compiler"))]
mod upstream_scripting_gpu_target;
#[cfg(all(test, feature = "compiler", not(target_arch = "wasm32")))]
mod upstream_scripting_module_bound_test;

mod lua_artboards;
pub(crate) mod lua_audio_processors;
mod lua_mat2d;
mod lua_paint;
mod lua_path;
mod lua_renderer;
mod lua_renderer_library;
pub(crate) mod lua_video;
pub(crate) mod luau_audio_processor_engine;
pub(crate) mod luau_audio_shared;
mod non_finite;
pub use luau_audio_processor_engine::{
    AudioProcessorMixer, ProcessorFormat as AudioProcessorFormat,
    ProcessorHandle as AudioProcessorHandle,
};
use nux_kernels::engine_now_micros;
mod resource_limits;
pub(crate) mod userdata_tags;
#[path = "vm/view_model_slim.rs"]
mod view_model;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

const NO_RANDOM_SEED: i64 = i64::MAX;
static DEFAULT_RANDOM_SEED: AtomicI64 = AtomicI64::new(NO_RANDOM_SEED);

/// The host's seed for newly initialized script VMs in this process or Wasm module.
pub fn default_random_seed() -> Option<i32> {
    match DEFAULT_RANDOM_SEED.load(Ordering::Relaxed) {
        NO_RANDOM_SEED => None,
        seed => Some(seed as i32),
    }
}

/// Selects the initial `math.random` sequence of subsequently initialized VMs.
/// Existing VMs keep their own sequence. Hosts rendering concurrent jobs must
/// isolate their processes or Wasm modules rather than sharing this setting.
/// `None` restores the VM's ordinary initialization.
pub fn set_default_random_seed(seed: Option<i32>) {
    DEFAULT_RANDOM_SEED.store(seed.map_or(NO_RANDOM_SEED, i64::from), Ordering::Relaxed);
}

use crate::luau::{
    AnyUserData, FromLuaMulti, Function, IntoLuaMulti, Lua, MultiValue, Table, Thread, Value,
    Vector as LuaVector, VmState,
};
pub use bytecode::BytecodeValidationError;
use bytecode::validate_luau_bytecode;
use logging_scripting_context::{LoggingScriptingContext, LoggingScriptingContextLua};
#[cfg(test)]
use lua_math::install_math_globals;
use lua_rive_base::install_host_print;
use nux_render_api::{Factory as RenderFactory, Renderer};
use crate::{
    PreparedScriptArtboard, RuntimeScriptProgram, ScriptArtboard, ScriptAssetRegistration,
    ScriptAssetRegistrationResult, ScriptCoreString, ScriptDataConverterMethod,
    ScriptDataConverterOptionalCall, ScriptError, ScriptHost, ScriptInstance,
    ScriptInterpolatorMethod, ScriptListenerActionMethod, ScriptListenerInvocation, ScriptMethod,
    ScriptOptionalMethodResult, ScriptOptionalNumberResult, ScriptValue, ScriptViewModel,
    ScriptedContextSource, ScriptingVm as RuntimeScriptingVm,
};
pub(crate) use renderer::RendererBindings;
use view_model::{
    ScriptViewModelFrameContext, ScriptedContext, ScriptedPropertyListenerOwner,
    create_scripted_view_model,
};

use crate::envelope::SignedContent;
use crate::gpu_canvas::{
    ImportedGpuCanvasInstance, ImportedGpuCanvasShaderAssetEntry, ImportedGpuCanvasShaderAssets,
    RegisteredGpuCanvasShaderAsset,
};

pub use crate::luau::{Error, Result};
pub use logging_scripting_context::{ScriptingLogLevel, ScriptingLogSink};
pub use lua_image_decode::{ScriptImageDecodeHandle, ScriptImageDecoder};
pub use nux_image_codec::DecodedImageRgba;
pub use resource_limits::{ScriptResourceGuard, ScriptResourceLimit};

/// The view model behind a script's view-model table, such as the one
/// `context:viewModel()` returns, for host modules that take one as an
/// argument. Any other value gives `None`.
pub fn script_view_model(value: &Value) -> Option<ScriptViewModel> {
    view_model::model_from_table(value.as_table()?).ok()
}

#[cfg(test)]
pub(crate) struct RoutedTestFactory<F> {
    pub inner: F,
    pub ore: Option<nux_render_api::OreContextHandle>,
    pub canvas_host: Option<nux_render_api::DeferredCanvasHostHandle>,
}

#[cfg(test)]
impl<F: RenderFactory> RenderFactory for RoutedTestFactory<F> {
    fn make_image_mesh_instances(
        &mut self,
        count: usize,
    ) -> nux_render_api::ImageMeshInstancesHandle {
        self.inner.make_image_mesh_instances(count)
    }
    fn is_render_context(&self) -> bool {
        self.inner.is_render_context()
    }
    fn ore(&mut self) -> Option<nux_render_api::OreContextHandle> {
        self.ore.clone().or_else(|| self.inner.ore())
    }
    fn deferred_canvas_host(&mut self) -> Option<nux_render_api::DeferredCanvasHostHandle> {
        self.canvas_host
            .clone()
            .or_else(|| self.inner.deferred_canvas_host())
    }
    fn canvas_content_host(&mut self) -> Option<nux_render_api::DeferredCanvasHostHandle> {
        self.canvas_host
            .clone()
            .or_else(|| self.inner.canvas_content_host())
    }
    fn make_render_buffer(
        &mut self,
        kind: nux_render_api::RenderBufferType,
        flags: nux_render_api::RenderBufferFlags,
        size: usize,
    ) -> Box<dyn nux_render_api::RenderBuffer> {
        self.inner.make_render_buffer(kind, flags, size)
    }
    fn make_linear_gradient(
        &mut self,
        sx: f32,
        sy: f32,
        ex: f32,
        ey: f32,
        colors: &[nux_render_api::ColorInt],
        stops: &[f32],
    ) -> Box<dyn nux_render_api::RenderShader> {
        self.inner
            .make_linear_gradient(sx, sy, ex, ey, colors, stops)
    }
    fn make_radial_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        colors: &[nux_render_api::ColorInt],
        stops: &[f32],
    ) -> Box<dyn nux_render_api::RenderShader> {
        self.inner
            .make_radial_gradient(cx, cy, radius, colors, stops)
    }
    fn make_angular_gradient(
        &mut self,
        colors: &[nux_render_api::ColorInt],
        stops: &[f32],
    ) -> Box<dyn nux_render_api::RenderShader> {
        self.inner.make_angular_gradient(colors, stops)
    }
    fn make_render_path(
        &mut self,
        path: nux_render_api::RawPath,
        rule: nux_render_api::FillRule,
    ) -> Box<dyn nux_render_api::RenderPath> {
        self.inner.make_render_path(path, rule)
    }
    fn make_empty_render_path(&mut self) -> Box<dyn nux_render_api::RenderPath> {
        self.inner.make_empty_render_path()
    }
    fn make_render_paint(&mut self) -> Box<dyn nux_render_api::RenderPaint> {
        self.inner.make_render_paint()
    }
    fn decode_image(
        &mut self,
        bytes: &[u8],
    ) -> std::result::Result<Box<dyn nux_render_api::RenderImage>, nux_render_api::ImageDecodeError>
    {
        self.inner.decode_image(bytes)
    }
    fn make_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> std::result::Result<Box<dyn nux_render_api::RenderCanvas>, nux_render_api::RenderCanvasError>
    {
        self.inner.make_render_canvas(width, height)
    }
}

/// Registry key for the require cache (C++: `registeredCacheTableKey` in
/// `src/lua/rive_lua_libs.cpp`).
const MODULE_CACHE_KEY: &str = "_MODULES";

/// `lua_require_registered_module` on the safe VM (seam row R2): the same
/// lookup through the safe VM's stack inspection, registry and positioned
/// `luaL_error`, so errors keep the authored caller's location. Same debug
/// name as the C function the vendored VM registered.
fn require_registered_module(
    ctx: &mut crate::luau::vm::HostCtx<'_>,
) -> std::result::Result<usize, crate::luau::vm::HostError> {
    use crate::luau::vm;
    let mut level = 1;
    let requiring = loop {
        let Some(frame) = ctx.inspect_stack(level) else {
            return Err(ctx.error("require is not supported in this context"));
        };
        level = level.saturating_add(1);
        if !frame.is_native {
            break frame.source;
        }
    };
    ctx.set_top(1)?;
    let path = ctx.check_string(1)?;
    // Both names are read as C strings (up to the first NUL), as upstream does.
    let path = path.split(|&b| b == 0).next().unwrap_or_default().to_vec();
    let requiring = requiring
        .split(|&b| b == 0)
        .next()
        .unwrap_or_default()
        .to_vec();
    let modules: vm::Table = ctx.named_registry_value("_MODULES")?;
    let module: vm::Value = modules.get(ctx, path.as_slice())?;
    if module.is_nil() {
        // Installed only for File's registration pass; indexed by the
        // requiring chunk, matching recordMissingDependency.
        let dependencies: vm::Value =
            ctx.named_registry_value("_RIVE_REGISTRATION_DEPENDENCIES")?;
        if let vm::Value::Table(dependencies) = dependencies {
            let entry: vm::Value = dependencies.get(ctx, requiring.as_slice())?;
            if let vm::Value::Table(entry) = entry {
                entry.set(ctx, path.as_slice(), true)?;
            }
        }
        return Err(ctx.error(format!(
            "require could not find a script named {}",
            String::from_utf8_lossy(&path)
        )));
    }
    ctx.push(module)?;
    Ok(1)
}

/// Whether a script of this VM is running up the stack, so a host entry is
/// nested in a host callback. Read from the VM's call stack: no state to
/// keep in step, nothing to restore when the nested entry fails. A VM that
/// cannot be reached counts as running (no reset).
fn script_running(lua: &Lua) -> bool {
    lua.with_vm(|vm| Ok(vm.has_active_frames())).unwrap_or(true)
}

const SCRIPT_VM_MEMORY_LIMIT_BYTES: usize = 16 * 1024 * 1024;
const SCRIPT_SAFEPOINTS_PER_CYCLE: usize = 100_000;

// Direct port of the compile-time atom table in
// `src/lua/lua_atoms.cpp`. The numeric values are the corresponding
// `LuaAtoms` discriminants from `rive_lua_libs.hpp`.
#[cfg(test)]
const RIVE_LUA_ATOMS: &[(&[u8], i16)] = &[
    (b"length", 0),
    (b"lengthSquared", 1),
    (b"normalized", 2),
    (b"distance", 3),
    (b"distanceSquared", 4),
    (b"dot", 5),
    (b"lerp", 6),
    (b"moveTo", 7),
    (b"lineTo", 8),
    (b"quadTo", 9),
    (b"cubicTo", 10),
    (b"close", 11),
    (b"type", 16),
    (b"reset", 12),
    (b"add", 13),
    (b"contours", 14),
    (b"measure", 15),
    (b"invert", 18),
    (b"isIdentity", 19),
    (b"width", 20),
    (b"height", 21),
    (b"clamp", 22),
    (b"repeat", 23),
    (b"mirror", 24),
    (b"bilinear", 25),
    (b"nearest", 26),
    (b"style", 27),
    (b"join", 28),
    (b"cap", 29),
    (b"thickness", 30),
    (b"blendMode", 31),
    (b"feather", 32),
    (b"gradient", 33),
    (b"color", 34),
    (b"stroke", 35),
    (b"fill", 36),
    (b"miter", 37),
    (b"round", 38),
    (b"bevel", 39),
    (b"butt", 40),
    (b"square", 41),
    (b"srcOver", 42),
    (b"additive", 43),
    (b"screen", 44),
    (b"overlay", 45),
    (b"darken", 46),
    (b"lighten", 47),
    (b"colorDodge", 48),
    (b"colorBurn", 49),
    (b"hardLight", 50),
    (b"softLight", 51),
    (b"difference", 52),
    (b"exclusion", 53),
    (b"multiply", 54),
    (b"hue", 55),
    (b"saturation", 56),
    (b"luminosity", 57),
    (b"copy", 58),
    (b"drawPath", 59),
    (b"drawImage", 60),
    (b"drawImageMesh", 61),
    (b"drawImageMeshInstanced", 62),
    (b"clipPath", 63),
    (b"save", 64),
    (b"restore", 65),
    (b"transform", 66),
    (b"value", 67),
    (b"red", 68),
    (b"green", 69),
    (b"blue", 70),
    (b"alpha", 71),
    (b"getNumber", 72),
    (b"getTrigger", 73),
    (b"getString", 74),
    (b"getBoolean", 75),
    (b"getColor", 76),
    (b"getList", 77),
    (b"getViewModel", 78),
    (b"getEnum", 79),
    (b"getIndex", 80),
    (b"getImage", 81),
    (b"getFont", 82),
    (b"getBlob", 83),
    (b"values", 84),
    (b"addListener", 85),
    (b"removeListener", 86),
    (b"fire", 87),
    (b"push", 88),
    (b"insert", 89),
    (b"pop", 91),
    (b"swap", 92),
    (b"shift", 90),
    (b"clear", 93),
    (b"draw", 94),
    (b"modulateOpacity", 95),
    (b"advance", 96),
    (b"frameOrigin", 97),
    (b"data", 98),
    (b"instance", 99),
    (b"animation", 100),
    (b"new", 101),
    (b"bounds", 102),
    (b"pointerDown", 103),
    (b"pointerUp", 105),
    (b"pointerMove", 104),
    (b"pointerExit", 106),
    (b"isNumber", 109),
    (b"isString", 110),
    (b"isBoolean", 111),
    (b"isColor", 112),
    (b"hit", 113),
    (b"id", 114),
    (b"position", 115),
    (b"rotation", 116),
    (b"scale", 117),
    (b"worldTransform", 118),
    (b"scaleX", 119),
    (b"scaleY", 120),
    (b"decompose", 121),
    (b"children", 122),
    (b"parent", 123),
    (b"node", 124),
    (b"paint", 125),
    (b"asPath", 127),
    (b"asPaint", 126),
    (b"addToPath", 107),
    (b"positionAndTangent", 128),
    (b"warp", 129),
    (b"extract", 130),
    (b"next", 131),
    (b"isClosed", 132),
    (b"markNeedsUpdate", 133),
    (b"viewModel", 134),
    (b"rootViewModel", 135),
    (b"globalViewModel", 136),
    (b"globalViewModelNames", 137),
    (b"dataContext", 141),
    (b"image", 138),
    (b"blob", 139),
    (b"size", 140),
    (b"name", 108),
    (b"duration", 158),
    (b"setTime", 159),
    (b"setTimeFrames", 160),
    (b"setTimePercentage", 161),
    (b"isPointerEvent", 164),
    (b"isKeyboardEvent", 165),
    (b"isTextInput", 166),
    (b"previousPosition", 162),
    (b"timeStamp", 163),
    (b"isFocus", 167),
    (b"isReportedEvent", 168),
    (b"isViewModelChange", 169),
    (b"isNone", 170),
    (b"isGamepadConnected", 171),
    (b"isGamepadEvent", 172),
    (b"isGamepadDisconnected", 173),
    (b"asPointerEvent", 174),
    (b"asKeyboardEvent", 175),
    (b"asTextInput", 176),
    (b"asFocus", 177),
    (b"asReportedEvent", 178),
    (b"asViewModelChange", 179),
    (b"asGamepadConnected", 180),
    (b"asGamepadEvent", 181),
    (b"asGamepadDisconnected", 182),
    (b"gamepadEvent", 183),
    (b"gamepadConnected", 184),
    (b"gamepadDisconnected", 185),
    (b"asNone", 186),
    (b"key", 187),
    (b"shift", 90),
    (b"alt", 188),
    (b"control", 189),
    (b"meta", 190),
    (b"text", 191),
    (b"phase", 192),
    (b"delaySeconds", 193),
    (b"deviceId", 194),
    (b"buttonMask", 195),
    (b"remove", 196),
    (b"removeAt", 197),
    (b"removeAllOf", 198),
    (b"axes", 239),
    (b"gamepadMapping", 240),
    (b"mapping", 241),
    (b"isStandardMapping", 242),
    (b"buttons", 243),
    (b"buttonPressed", 244),
    (b"buttonValue", 245),
    (b"axis", 246),
    (b"west", 247),
    (b"south", 248),
    (b"north", 249),
    (b"east", 250),
    (b"leftShoulder", 251),
    (b"rightShoulder", 252),
    (b"back", 253),
    (b"forward", 254),
    (b"leftStickButton", 255),
    (b"rightStickButton", 256),
    (b"dpadUp", 257),
    (b"dpadDown", 258),
    (b"dpadLeft", 259),
    (b"dpadRight", 260),
    (b"start", 263),
    (b"leftStick", 261),
    (b"rightStick", 262),
    (b"leftTrigger", 264),
    (b"rightTrigger", 265),
    (b"leftTriggerPressed", 266),
    (b"rightTriggerPressed", 267),
    (b"changeKind", 268),
    (b"changeIndex", 269),
    (b"changeValue", 270),
    (b"hasStandardButtonIntent", 271),
    (b"hasStandardAxisIntent", 272),
    (b"intentButton", 273),
    (b"intentAxis", 274),
    (b"audio", 142),
    (b"play", 143),
    (b"playAtTime", 144),
    (b"playInTime", 145),
    (b"playAtFrame", 146),
    (b"playInFrame", 147),
    (b"stop", 148),
    (b"pause", 149),
    (b"resume", 150),
    (b"seek", 151),
    (b"seekFrame", 152),
    (b"volume", 153),
    (b"completed", 154),
    (b"time", 155),
    (b"timeFrame", 156),
    (b"sampleRate", 157),
    (b"write", 199),
    (b"upload", 200),
    (b"view", 201),
    (b"setPipeline", 202),
    (b"setVertexBuffer", 203),
    (b"setIndexBuffer", 204),
    (b"setBindGroup", 205),
    (b"setViewport", 206),
    (b"setScissorRect", 207),
    (b"setStencilReference", 208),
    (b"drawIndexed", 210),
    (b"finish", 211),
    (b"beginRenderPass", 212),
    (b"beginFrame", 213),
    (b"endFrame", 214),
    (b"colorView", 215),
    (b"depthView", 216),
    (b"setBlendColor", 209),
    (b"resize", 217),
    (b"set", 218),
    (b"canvas", 219),
    (b"gpuCanvas", 220),
    (b"features", 221),
    (b"shader", 222),
    (b"format", 223),
    (b"gpuTarget", 224),
    (b"sampleCount", 225),
    (b"andThen", 226),
    (b"catch", 227),
    (b"finally", 228),
    (b"cancel", 229),
    (b"onCancel", 230),
    (b"getStatus", 231),
    (b"decodeImage", 232),
    (b"transpose", 233),
    (b"transformPoint", 234),
    (b"transformVec4", 235),
    (b"writeToBuffer", 236),
    (b"invertAffine", 237),
    (b"writeVec4", 238),
    (b"modulateColor", 275),
    (b"setColorModulation", 276),
    (b"propertyKey", 277),
    (b"drawModulated", 278),
    (b"number", 279),
    (b"boolean", 280),
    (b"string", 281),
    (b"properties", 282),
    (b"append", 283),
    (b"line", 284),
    (b"lines", 285),
    (b"hitTest", 286),
    (b"caret", 287),
    (b"selectionRects", 288),
    (b"glyph", 289),
    (b"glyphs", 290),
    (b"path", 291),
    (b"glyphPath", 292),
    (b"withOptions", 293),
    (b"hasGlyph", 294),
    (b"axisValue", 295),
    (b"lineHeight", 296),
    (b"decode", 297),
    (b"font", 298),
    (b"ascent", 299),
    (b"descent", 300),
    (b"capHeight", 301),
    (b"xHeight", 302),
    (b"weight", 303),
    (b"isItalic", 304),
    (b"sizing", 305),
    (b"overflow", 306),
    (b"align", 307),
    (b"wrap", 308),
    (b"wordBreak", 309),
    (b"origin", 310),
    (b"direction", 311),
    (b"maxWidth", 312),
    (b"maxHeight", 313),
    (b"paragraphSpacing", 314),
    (b"lineCount", 315),
    (b"glyphCount", 316),
    (b"baseline", 317),
    (b"bottom", 318),
    (b"top", 319),
    (b"textIndex", 320),
    (b"firstIndex", 321),
    (b"lastIndex", 322),
    (b"x", 323),
    (b"y", 324),
    (b"isEmpty", 325),
    (b"index", 326),
    (b"ltr", 327),
    (b"rtl", 328),
    (b"auto", 329),
    (b"left", 330),
    (b"right", 331),
    (b"center", 332),
    (b"end", 333),
    (b"autoWidth", 334),
    (b"autoHeight", 335),
    (b"fixed", 336),
    (b"visible", 337),
    (b"hidden", 338),
    (b"clipped", 339),
    (b"ellipsis", 340),
    (b"noWrap", 341),
    (b"breakWord", 342),
    (b"normal", 343),
    (b"breakAll", 344),
    (b"letterSpacing", 345),
    (b"foregroundColor", 346),
    (b"min", 347),
    (b"max", 348),
    (b"default", 349),
    (b"status", 350),
    (b"statusText", 351),
    (b"ok", 352),
    (b"url", 353),
    (b"headers", 354),
    (b"arrayBuffer", 355),
    (b"header", 356),
    (b"decodeFile", 357),
    (b"artboardNames", 358),
    (b"bindableArtboard", 359),
    (b"getArtboard", 360),
    (b"delta", 361),
    (b"precise", 362),
    (b"pointerScroll", 363),
];

#[cfg(test)]
const fn has_rive_lua_atom_range(first: i16, last: i16) -> bool {
    let mut atom = first;
    while atom <= last {
        let mut index = 0;
        let mut found = false;
        while index < RIVE_LUA_ATOMS.len() {
            if RIVE_LUA_ATOMS[index].1 == atom {
                found = true;
                break;
            }
            index += 1;
        }
        if !found {
            return false;
        }
        atom += 1;
    }
    true
}

#[cfg(test)]
const _: () = assert!(
    has_rive_lua_atom_range(283, 363),
    "text and scroll atoms must register in every build"
);

#[cfg(test)]
const RIVE_LUA_ATOM_SLOT_COUNT: usize = 1024;

#[cfg(test)]
const fn hash_rive_lua_atom(name: &[u8]) -> u32 {
    let mut hash = 2_166_136_261_u32;
    let mut index = 0;
    while index < name.len() {
        hash = (hash ^ name[index] as u32).wrapping_mul(16_777_619);
        index += 1;
    }
    hash
}

#[cfg(test)]
const fn rive_lua_atom_names_equal(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg(test)]
const fn longest_rive_lua_atom_name() -> usize {
    let mut longest = 0;
    let mut index = 0;
    while index < RIVE_LUA_ATOMS.len() {
        let length = RIVE_LUA_ATOMS[index].0.len();
        if length > longest {
            longest = length;
        }
        index += 1;
    }
    longest
}

#[cfg(test)]
const RIVE_LUA_MAX_ATOM_NAME_LENGTH: usize = longest_rive_lua_atom_name();

#[cfg(test)]
const fn build_rive_lua_atom_slots() -> [u16; RIVE_LUA_ATOM_SLOT_COUNT] {
    let mut slots = [0; RIVE_LUA_ATOM_SLOT_COUNT];
    let mut index = 0;
    while index < RIVE_LUA_ATOMS.len() {
        let name = RIVE_LUA_ATOMS[index].0;
        let mut slot = hash_rive_lua_atom(name) as usize & (RIVE_LUA_ATOM_SLOT_COUNT - 1);
        while slots[slot] != 0
            && !rive_lua_atom_names_equal(RIVE_LUA_ATOMS[slots[slot] as usize - 1].0, name)
        {
            slot = (slot + 1) & (RIVE_LUA_ATOM_SLOT_COUNT - 1);
        }
        if slots[slot] == 0 {
            slots[slot] = index as u16 + 1;
        }
        index += 1;
    }
    slots
}

#[cfg(test)]
const RIVE_LUA_ATOM_SLOTS: [u16; RIVE_LUA_ATOM_SLOT_COUNT] = build_rive_lua_atom_slots();

// The safe VM has no atom hook (seam row R4); the lookup the vendored VM's
// hook used stays with its test, which pins the table's slots. Nothing in a
// shipped build reads the table, so it and its lookup exist in tests only.
#[cfg(test)]
fn find_rive_lua_atom(name: &[u8]) -> i16 {
    if name.len() > RIVE_LUA_MAX_ATOM_NAME_LENGTH {
        return -1;
    }
    let mut slot = hash_rive_lua_atom(name) as usize & (RIVE_LUA_ATOM_SLOT_COUNT - 1);
    loop {
        let biased_index = RIVE_LUA_ATOM_SLOTS[slot];
        if biased_index == 0 {
            return -1;
        }
        let (candidate, atom) = RIVE_LUA_ATOMS[biased_index as usize - 1];
        if candidate == name {
            return atom;
        }
        slot = (slot + 1) & (RIVE_LUA_ATOM_SLOT_COUNT - 1);
    }
}

/// Library version a script or module belongs to. `(0, 0)` is the host file.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScopeKey {
    pub library_id: u64,
    pub library_version_id: u64,
}

impl ScopeKey {
    pub const ROOT: Self = Self::new(0, 0);

    pub const fn new(library_id: u64, library_version_id: u64) -> Self {
        Self {
            library_id,
            library_version_id,
        }
    }

    pub const fn is_root(self) -> bool {
        self.library_id == 0 && self.library_version_id == 0
    }
}

/// Upstream's minimum wall-clock allowance for a module top level.
pub const MODULE_EXECUTION_TIMEOUT_MS: i32 = 1000;

struct ModuleExecutionTiming {
    timeout_ms: Cell<i32>,
    deadline: Cell<Option<i64>>,
    budget_exceeded: Cell<bool>,
}
impl Default for ModuleExecutionTiming {
    fn default() -> Self {
        Self {
            timeout_ms: Cell::new(200),
            deadline: Cell::new(None),
            budget_exceeded: Cell::new(false),
        }
    }
}
impl ModuleExecutionTiming {
    fn check(&self) -> Result<()> {
        // C++ truncates elapsed time to whole milliseconds before comparing
        // strictly greater than the timeout.
        if self
            .deadline
            .get()
            .is_some_and(|deadline| engine_now_micros() >= deadline.saturating_add(1_000))
        {
            self.budget_exceeded.set(true);
            let timeout_ms = self.timeout_ms.get();
            let message = if timeout_ms >= 1_000 {
                let seconds = f64::from(timeout_ms) / 1_000.0;
                format!(
                    "execution exceeded {seconds:.1} second{} timeout",
                    if seconds == 1.0 { "" } else { "s" }
                )
            } else {
                format!(
                    "execution exceeded {timeout_ms} millisecond{} timeout",
                    if timeout_ms == 1 { "" } else { "s" }
                )
            };
            return Err(Error::runtime(message));
        }
        Ok(())
    }
}
/// Restores the host's timeout and any enclosing deadline, including on errors.
pub struct ModuleExecutionGuard {
    timing: Rc<ModuleExecutionTiming>,
    timeout_before: i32,
    deadline_before: Option<i64>,
    interrupt: Option<crate::luau::InterruptGuard>,
}
impl Drop for ModuleExecutionGuard {
    fn drop(&mut self) {
        drop(self.interrupt.take());
        self.timing.deadline.set(self.deadline_before);
        self.timing.timeout_ms.set(self.timeout_before);
    }
}

/// Default ceiling for one trusted imported File's Luau VM.
pub const DEFAULT_SCRIPT_VM_MEMORY_BYTES: usize = 64 * 1024 * 1024;
/// Default interrupt safepoints available to each trusted callback.
pub const DEFAULT_SCRIPT_INTERRUPTS_PER_CALLBACK: u32 = 50_000;
pub use host_memory_budget::DEFAULT_SCRIPT_HOST_MEMORY_BYTES;

/// Resource limits applied to one explicitly trusted imported script VM.
///
/// Every host-to-Luau callback receives a fresh interrupt budget. The memory
/// ceiling covers the entire File-owned VM, including module/protocol setup
/// and every retained occurrence table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptExecutionLimits {
    max_memory_bytes: usize,
    max_host_memory_bytes: usize,
    max_interrupts_per_callback: u32,
}

impl ScriptExecutionLimits {
    pub const fn new() -> Self {
        Self {
            max_memory_bytes: DEFAULT_SCRIPT_VM_MEMORY_BYTES,
            max_host_memory_bytes: DEFAULT_SCRIPT_HOST_MEMORY_BYTES,
            max_interrupts_per_callback: DEFAULT_SCRIPT_INTERRUPTS_PER_CALLBACK,
        }
    }

    pub const fn with_max_memory_bytes(mut self, maximum: usize) -> Self {
        self.max_memory_bytes = maximum;
        self
    }

    /// The host memory the VM's bindings may hold for its scripts (path
    /// commands, vertex data, text, decoded images, copied strings), which
    /// the VM's own memory ceiling does not cover.
    pub const fn with_max_host_memory_bytes(mut self, maximum: usize) -> Self {
        self.max_host_memory_bytes = maximum;
        self
    }

    pub const fn with_max_interrupts_per_callback(mut self, maximum: u32) -> Self {
        self.max_interrupts_per_callback = maximum;
        self
    }

    pub const fn max_memory_bytes(self) -> usize {
        self.max_memory_bytes
    }

    pub const fn max_host_memory_bytes(self) -> usize {
        self.max_host_memory_bytes
    }

    pub const fn max_interrupts_per_callback(self) -> u32 {
        self.max_interrupts_per_callback
    }

    pub fn validate(self) -> Result<()> {
        if self.max_memory_bytes == 0 {
            return Err(Error::runtime(
                "trusted script VM memory limit must be greater than zero",
            ));
        }
        if self.max_interrupts_per_callback == 0 {
            return Err(Error::runtime(
                "trusted script callback interrupt limit must be greater than zero",
            ));
        }
        Ok(())
    }
}

impl Default for ScriptExecutionLimits {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone)]
struct ScriptExecutionBudget {
    remaining: Rc<Cell<u32>>,
    maximum: u32,
}

impl ScriptExecutionBudget {
    fn reset(&self) {
        self.remaining.set(self.maximum);
    }

    /// Spend one interrupt safepoint of this host callback's budget, or fail
    /// once it is spent.
    fn spend(&self, resources: &resource_limits::ResourceLimitTracker) -> Result<()> {
        let Some(remaining) = self.remaining.get().checked_sub(1) else {
            return Err(resources.fail_with_message(
                ScriptResourceLimit::Safepoints,
                format!(
                    "trusted Luau callback exceeded {} interrupt safepoints",
                    self.maximum
                ),
            ));
        };
        self.remaining.set(remaining);
        Ok(())
    }
}

/// Count one script safepoint of the cycle, or fail once the cycle has used
/// [`SCRIPT_SAFEPOINTS_PER_CYCLE`].
fn count_script_safepoint(
    safepoints: &Cell<usize>,
    resources: &resource_limits::ResourceLimitTracker,
) -> Result<()> {
    let used = safepoints.get();
    if used >= SCRIPT_SAFEPOINTS_PER_CYCLE {
        return Err(resources.fail(ScriptResourceLimit::Safepoints));
    }
    // Below the cap, so the sum is exact.
    safepoints.set(used.saturating_add(1));
    Ok(())
}

/// Device pixels per artboard unit for `context:pixelRatio()`; see
/// [`ScriptVm::set_pixel_ratio`]. Stored in one shared `Rc<Cell<f32>>` so
/// updates take effect immediately even while an unrelated host `app_data_mut`
/// borrow is active and never revert when that borrow ends.
#[derive(Clone)]
struct ScriptPixelRatio(Rc<Cell<f32>>);

/// Value globals (`Color`, `Mat2D`) for a direct host that has no renderer
/// library, so scripts that build transforms and colors run unchanged.
pub(crate) fn install_value_globals(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| {
        lua_color::install_vm(vm).map_err(Error::from)?;
        lua_mat2d::install_vm(vm).map_err(Error::from)
    })
}

pub(crate) fn script_pixel_ratio_vm(vm: &crate::luau::vm::Vm) -> f32 {
    crate::luau::facade_app_data::<ScriptPixelRatio>(vm).map_or(1.0, |ratio| ratio.0.get())
}

/// Module lifecycle hooks corresponding to ScriptingContext's default no-ops.
/// The loaded closure or normalized error is still on the supplied thread's
/// stack. Hosts may retain a closure and inspect the thread's live frames.
pub trait ModuleHooks {
    fn on_module_loaded(&self, _module_thread: &Thread, _chunk_name: &str) {}
    fn on_module_error(&self, _module_thread: &Thread) {}
}

/// Batch script asset entry carrying an optional 64-byte signed-content
/// signature so hosts using [`BytecodeTrustPolicy::RequireVerified`] can
/// register verified protocol and utility `ScriptAsset` batches without
/// breaking the unsigned [`ScriptAssetRegistration`] contract.
pub struct SignedScriptAssetRegistration<'a> {
    pub name: &'a str,
    pub bytecode: &'a [u8],
    pub signature: Option<&'a [u8; crate::envelope::SIGNATURE_SIZE]>,
    pub is_protocol: bool,
    pub missing_dependencies: Vec<String>,
}

impl<'a> SignedScriptAssetRegistration<'a> {
    /// Parse a raw `.riv` `ScriptAsset` signed-content payload into a batch
    /// registration entry preserving its optional signature for verification.
    pub fn from_payload(
        name: &'a str,
        payload: &'a [u8],
        is_protocol: bool,
        missing_dependencies: Vec<String>,
    ) -> std::result::Result<Self, crate::envelope::EnvelopeError> {
        let envelope = SignedContent::parse(payload)?;
        Ok(Self {
            name,
            bytecode: envelope.content,
            signature: envelope.signature,
            is_protocol,
            missing_dependencies,
        })
    }
}

/// Callback verifying `(signature, bytecode)` for [`BytecodeTrustPolicy::RequireVerified`].
pub type BytecodeSignatureVerifier =
    Arc<dyn Fn(&[u8; crate::envelope::SIGNATURE_SIZE], &[u8]) -> bool + Send + Sync>;

/// Signature-verification policy enforced when loading `ScriptAsset` payloads
/// through [`ScriptVm::load_script_asset_payload`] and [`ScriptVm::register_module`].
#[derive(Clone, Default)]
pub enum BytecodeTrustPolicy {
    /// Accept both signed and unsigned `SignedContent` envelopes (legacy default
    /// for local/editor development and corpus tests).
    #[default]
    UnsignedAllowed,
    /// Require a cryptographically verified signature on every `ScriptAsset`
    /// envelope before bytecode validation or loading. The verifier callback
    /// receives `(signature, bytecode)` and returns `true` iff authentic.
    RequireVerified(BytecodeSignatureVerifier),
}

impl BytecodeTrustPolicy {
    /// Require a valid libhydrogen signature under `public_key` and `context`
    /// (for example `*b"RiveCode"`), verified via the pure-Rust
    /// `nux-script-signature` verifier on every target.
    pub fn verified_with_public_key(
        public_key: [u8; nux_script_signature::PUBLIC_KEY_BYTES],
        context: [u8; nux_script_signature::CONTEXT_BYTES],
    ) -> Self {
        Self::RequireVerified(Arc::new(move |signature, bytecode| {
            nux_script_signature::verify(signature, bytecode, &context, &public_key)
        }))
    }
}

/// A booted Luau VM.
///
/// Thin wrapper over [`crate::luau::Lua`] with the Rive-specific entry points;
/// [`ScriptVm::lua`] exposes the full mlua-style API for binding work.
pub struct ScriptVm {
    display_scale: Cell<f32>,
    pixel_ratio: ScriptPixelRatio,
    runtime_identity: Rc<()>,
    initializes_data_global_externally: Cell<bool>,
    lua: Lua,
    initialization_error: Option<String>,
    execution_budget: Option<ScriptExecutionBudget>,
    module_execution_timing: Rc<ModuleExecutionTiming>,
    rive_globals_installed: Cell<bool>,
    view_model_frame_context: ScriptViewModelFrameContext,
    renderer_bindings: RendererBindings,
    view_models: BTreeMap<String, ScriptViewModel>,
    default_context_view_model: Option<ScriptViewModel>,
    default_context_parent_view_models: Vec<Option<ScriptViewModel>>,
    script_safepoints: Rc<Cell<usize>>,
    script_cycle_active: Rc<Cell<bool>>,
    resource_limits: resource_limits::ResourceLimitTracker,
    blob_assets: lua_blob::ScriptedBlobAssets,
    gpu_canvas_shaders: ImportedGpuCanvasShaderAssets,
    native_shader_authorities:
        RefCell<Vec<(Arc<[u8]>, nux_render_api::GpuCanvasShaderProvenance)>>,
    logging: LoggingScriptingContext,
    module_hooks: RefCell<Option<Rc<dyn ModuleHooks>>>,
    trust_policy: RefCell<BytecodeTrustPolicy>,
    modules_admitted: Cell<bool>,
    // The image decode registry once found in this VM's app data; async
    // polling runs every frame and skips the app-data lookup after that.
    image_decode: std::cell::OnceCell<Rc<lua_image_decode::ImageDecodeRegistry>>,
    // A lookup found no registry; cleared whenever this VM installs one.
    image_decode_absent: Cell<bool>,
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;

    #[test]
    #[cfg(feature = "compiler")]
    fn exercised_globals_release_their_lua_state() -> Result<()> {
        let vm = ScriptVm::new();
        vm.install_rive_globals()?;
        vm.lua
            .load(
                r#"
            local ok, length = pcall(function() return Vector.xy(3, 4):length() end)
            assert(ok and length == 5)
            local ok, message = xpcall(function() error("expected") end,
                function() return "handled" end)
            assert(not ok and message == "handled")
            local thread = coroutine.create(function() return 7 end)
            local ok, value = coroutine.resume(thread)
            assert(ok and value == 7)
        "#,
            )
            .exec()?;
        let weak = vm.lua.weak();
        drop(vm);
        assert!(
            weak.try_upgrade().is_none(),
            "exercised globals retained Lua"
        );
        Ok(())
    }

    #[test]
    #[cfg(feature = "compiler")]
    fn sandbox_recursively_freezes_subtables_and_vector_metatable() -> Result<()> {
        let vm = ScriptVm::new();
        vm.install_rive_globals()?;
        vm.lua
            .load(
                r#"
                assert(table.isfrozen(Audio), "Audio must be frozen")
                assert(table.isfrozen(Audio.Region), "Audio.Region subtable must be frozen")
                assert(not pcall(function() Audio.Region.create = function() end end))
                assert(table.isfrozen(Vector), "Vector must be frozen")
                assert(not pcall(function() Vector.xy = function() end end))
                local v = Vector.xy(1, 2)
                local mt = getmetatable(v)
                if type(mt) == "table" then
                    assert(table.isfrozen(mt), "Vector metatable must be frozen")
                end
            "#,
            )
            .exec()?;
        Ok(())
    }

    #[test]
    #[cfg(feature = "compiler")]
    fn deterministic_clock_pins_os_time_and_os_clock() -> Result<()> {
        let vm = ScriptVm::new();
        vm.install_rive_globals()?;
        vm.set_deterministic_clock(Some((1_700_000_000, 12_345_678)))?;
        let (t, c): (f64, f64) = vm.lua.load("return os.time(), os.clock()").eval()?;
        assert_eq!(t, 1_700_000_000.0);
        assert!((c - 12.345_678).abs() < 1e-6);
        Ok(())
    }

    #[test]
    #[cfg(feature = "compiler")]
    fn bytecode_trust_policy_enforces_signed_envelopes() -> Result<()> {
        let vm = ScriptVm::new();
        vm.install_rive_globals()?;
        let bytecode = crate::luau::compile(b"return { answer = 42 }")?;
        let mut unsigned_payload = vec![0u8];
        unsigned_payload.extend_from_slice(&bytecode);

        let expected_sig = [0xABu8; crate::envelope::SIGNATURE_SIZE];
        let mut signed_payload = vec![0x80u8];
        signed_payload.extend_from_slice(&expected_sig);
        signed_payload.extend_from_slice(&bytecode);

        let mut bad_signed_payload = vec![0x80u8];
        bad_signed_payload.extend_from_slice(&[0xCDu8; crate::envelope::SIGNATURE_SIZE]);
        bad_signed_payload.extend_from_slice(&bytecode);

        vm.set_trust_policy(BytecodeTrustPolicy::RequireVerified(Arc::new(
            move |sig, content| sig == &expected_sig && !content.is_empty(),
        )))?;

        assert!(
            vm.load_script_asset_payload("unsigned", &unsigned_payload)
                .is_err(),
            "unsigned payload must be rejected when RequireVerified is active"
        );
        assert!(
            vm.register_audio_processor_module("raw_audio", &bytecode)
                .is_err(),
            "raw unsigned audio processor bytecode must be rejected when RequireVerified is active"
        );
        assert!(
            vm.load_script_asset_payload("bad_sig", &bad_signed_payload)
                .is_err(),
            "bad signature must be rejected when RequireVerified is active"
        );
        let thread = vm.load_script_asset_payload("valid_sig", &signed_payload)?;
        let table: Table = vm.execute_module("valid_sig", thread)?;
        assert_eq!(table.get::<i64>("answer")?, 42);

        // Once any module has been admitted, changing trust policy must be rejected
        // so previously cached unsigned modules cannot remain reachable.
        let vm_late = ScriptVm::new();
        vm_late.install_rive_globals()?;
        vm_late.register_module("pre_cached", &unsigned_payload)?;
        assert!(
            vm_late
                .set_trust_policy(BytecodeTrustPolicy::RequireVerified(Arc::new(|_, _| false)))
                .is_err(),
            "enabling RequireVerified after admitting unsigned modules must fail"
        );

        let vm_ctor = ScriptVm::new_with_trust_policy(BytecodeTrustPolicy::RequireVerified(
            Arc::new(move |sig, content| sig == &expected_sig && !content.is_empty()),
        ));
        assert!(
            vm_ctor
                .register_module("unsigned_ctor", &unsigned_payload)
                .is_err(),
            "new_with_trust_policy must enforce verification from the first module"
        );
        let batch = RuntimeScriptingVm::register_script_assets(
            &vm_ctor,
            &[crate::ScriptAssetRegistration {
                name: "batch_unsigned",
                bytecode: &bytecode,
                is_protocol: false,
                missing_dependencies: Vec::new(),
            }],
        );
        assert!(
            !batch[0].completed && batch[0].error.is_some(),
            "register_script_assets must reject raw unverified bytecode when RequireVerified is active"
        );
        assert!(
            lua_audio_processors::module_bytecode(vm_ctor.lua(), "batch_unsigned").is_none(),
            "rejected batch script must not be retained for audio processors"
        );

        let bad_sig = [0xCDu8; crate::envelope::SIGNATURE_SIZE];
        let bad_batch = vm_ctor.register_signed_script_assets(&[SignedScriptAssetRegistration {
            name: "batch_bad_sig",
            bytecode: &bytecode,
            signature: Some(&bad_sig),
            is_protocol: false,
            missing_dependencies: Vec::new(),
        }]);
        assert!(
            !bad_batch[0].completed && bad_batch[0].error.is_some(),
            "register_signed_script_assets must reject forged signatures under RequireVerified"
        );

        let protocol_bytecode = crate::luau::compile(b"return function() return {} end")?;
        let mut signed_protocol_payload = vec![0x80u8];
        signed_protocol_payload.extend_from_slice(&expected_sig);
        signed_protocol_payload.extend_from_slice(&protocol_bytecode);
        let signed_batch = vm_ctor.register_signed_script_assets(&[
            SignedScriptAssetRegistration::from_payload(
                "batch_signed_util",
                &signed_payload,
                false,
                Vec::new(),
            )
            .expect("valid signed utility envelope"),
            SignedScriptAssetRegistration::from_payload(
                "batch_signed_proto",
                &signed_protocol_payload,
                true,
                Vec::new(),
            )
            .expect("valid signed protocol envelope"),
        ]);
        assert!(
            signed_batch[0].completed && signed_batch[0].error.is_none(),
            "signed utility module must register under RequireVerified: {:?}",
            signed_batch[0].error
        );
        assert_eq!(
            lua_audio_processors::module_bytecode(vm_ctor.lua(), "batch_signed_util").as_deref(),
            Some(bytecode.as_slice()),
            "verified utility module must be retained for audio processors"
        );
        assert!(
            signed_batch[1].completed
                && signed_batch[1].program.is_some()
                && signed_batch[1].error.is_none(),
            "signed protocol module must return RuntimeScriptProgram under RequireVerified: {:?}",
            signed_batch[1].error
        );

        // Resubmitting an already-cached module name with an unsigned or
        // invalidly signed payload must still fail under RequireVerified rather
        // than returning a silent cache hit.
        vm_ctor.register_module("cached_mod", &signed_payload)?;
        assert!(
            vm_ctor
                .register_module("cached_mod", &unsigned_payload)
                .is_err(),
            "register_module must verify submitted payload before returning a cache hit"
        );
        assert!(
            vm_ctor
                .register_module("cached_mod", &bad_signed_payload)
                .is_err(),
            "register_module must reject forged signatures even when module name is cached"
        );
        vm_ctor.register_module("cached_mod", &signed_payload)?;

        let cached_unsigned_batch = RuntimeScriptingVm::register_script_assets(
            &vm_ctor,
            &[crate::ScriptAssetRegistration {
                name: "batch_signed_util",
                bytecode: &bytecode,
                is_protocol: false,
                missing_dependencies: Vec::new(),
            }],
        );
        assert!(
            !cached_unsigned_batch[0].completed && cached_unsigned_batch[0].error.is_some(),
            "register_script_assets must reject unsigned resubmission of a cached name under RequireVerified"
        );
        let cached_bad_batch =
            vm_ctor.register_signed_script_assets(&[SignedScriptAssetRegistration {
                name: "batch_signed_util",
                bytecode: &bytecode,
                signature: Some(&bad_sig),
                is_protocol: false,
                missing_dependencies: Vec::new(),
            }]);
        assert!(
            !cached_bad_batch[0].completed && cached_bad_batch[0].error.is_some(),
            "register_signed_script_assets must reject forged resubmission of a cached name under RequireVerified"
        );

        // Isolated audio-processor payload registration must verify signatures
        // under RequireVerified without executing top-level code on the main VM.
        let main_ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let main_ran_hook = Arc::clone(&main_ran);
        vm_ctor.lua().globals().set(
            "mark_main_executed",
            vm_ctor.lua().create_function(move |_, ()| {
                main_ran_hook.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            })?,
        )?;
        let isolated_bytecode = crate::luau::compile(b"mark_main_executed(); return {}")?;
        let mut isolated_unsigned = vec![0u8];
        isolated_unsigned.extend_from_slice(&isolated_bytecode);
        let mut isolated_bad = vec![0x80u8];
        isolated_bad.extend_from_slice(&bad_sig);
        isolated_bad.extend_from_slice(&isolated_bytecode);
        let mut isolated_signed = vec![0x80u8];
        isolated_signed.extend_from_slice(&expected_sig);
        isolated_signed.extend_from_slice(&isolated_bytecode);

        assert!(
            vm_ctor
                .register_audio_processor_payload("iso_unsigned", &isolated_unsigned)
                .is_err(),
            "register_audio_processor_payload must reject unsigned payloads under RequireVerified"
        );
        assert!(
            vm_ctor
                .register_audio_processor_payload("iso_bad", &isolated_bad)
                .is_err(),
            "register_audio_processor_payload must reject forged signatures under RequireVerified"
        );
        vm_ctor.register_audio_processor_payload("iso_signed", &isolated_signed)?;
        assert_eq!(
            lua_audio_processors::module_bytecode(vm_ctor.lua(), "iso_signed").as_deref(),
            Some(isolated_bytecode.as_slice()),
            "verified isolated audio payload must be stored for processor VMs"
        );
        assert!(
            !main_ran.load(std::sync::atomic::Ordering::SeqCst),
            "register_audio_processor_payload must not execute module code on the main VM"
        );
        vm_ctor.register_module("iso_main_control", &isolated_signed)?;
        assert!(
            main_ran.load(std::sync::atomic::Ordering::SeqCst),
            "control check: ordinary register_module runs top-level code on the main VM"
        );

        // Oversized payloads must be rejected by `max_bytecode_bytes` before
        // hashing/verifying their signature.
        let verifier_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let verifier_called_hook = Arc::clone(&verifier_called);
        let vm_oversize = ScriptVm::new_with_trust_policy(BytecodeTrustPolicy::RequireVerified(
            Arc::new(move |_, _| {
                verifier_called_hook.store(true, std::sync::atomic::Ordering::SeqCst);
                true
            }),
        ));
        let max_bytes = vm_oversize
            .lua()
            .with_vm(|vm| Ok(vm.limits().max_bytecode_bytes))?;
        let mut oversized_payload = vec![0u8; 1 + crate::envelope::SIGNATURE_SIZE + max_bytes + 1];
        oversized_payload[0] = 0x80;
        assert!(
            vm_oversize
                .load_script_asset_payload("oversized", &oversized_payload)
                .is_err(),
            "oversized signed payload must be rejected before signature verification"
        );
        assert!(
            !verifier_called.load(std::sync::atomic::Ordering::SeqCst),
            "signature verifier must not run on payloads exceeding max_bytecode_bytes"
        );
        Ok(())
    }

    #[test]
    #[cfg(all(feature = "compiler", not(target_arch = "wasm32")))]
    fn bytecode_trust_policy_verified_with_public_key_checks_libhydrogen_signatures() -> Result<()>
    {
        libhydrogen::init().expect("libhydrogen init");
        let keypair = libhydrogen::sign::KeyPair::gen_deterministic(
            &libhydrogen::sign::Seed::from([0x24; 32]),
        );
        let public_key: [u8; nux_script_signature::PUBLIC_KEY_BYTES] = keypair.public_key.into();
        let context = *b"RiveCode";

        let vm = ScriptVm::new();
        vm.install_rive_globals()?;
        vm.set_trust_policy(BytecodeTrustPolicy::verified_with_public_key(
            public_key, context,
        ))?;

        let bytecode = crate::luau::compile(b"return { verified = 99 }")?;
        let signature: [u8; crate::envelope::SIGNATURE_SIZE] = libhydrogen::sign::create(
            &bytecode,
            &libhydrogen::sign::Context::from(context),
            &keypair.secret_key,
        )
        .expect("sign bytecode")
        .into();

        let mut signed_payload = Vec::with_capacity(1 + signature.len() + bytecode.len());
        signed_payload.push(0x80);
        signed_payload.extend_from_slice(&signature);
        signed_payload.extend_from_slice(&bytecode);

        let mut tampered_sig = signed_payload.clone();
        tampered_sig[1] ^= 1;
        assert!(
            vm.load_script_asset_payload("tampered_sig", &tampered_sig)
                .is_err(),
            "single-bit signature tamper must be rejected"
        );

        let mut tampered_body = signed_payload.clone();
        if let Some(last) = tampered_body.last_mut() {
            *last ^= 1;
        }
        assert!(
            vm.load_script_asset_payload("tampered_body", &tampered_body)
                .is_err(),
            "single-bit bytecode tamper must be rejected"
        );

        let thread = vm.load_script_asset_payload("signed_ok", &signed_payload)?;
        let table: Table = vm.execute_module("signed_ok", thread)?;
        assert_eq!(table.get::<i64>("verified")?, 99);
        Ok(())
    }

    #[test]
    fn global_installers_release_their_lua_state() -> Result<()> {
        let installers: &[(&str, fn(&ScriptVm) -> Result<()>)] = &[
            ("print", |vm| {
                install_host_print(&vm.lua, vm.logging.clone())
            }),
            ("math", |vm| install_math_globals(&vm.lua)),
            ("pointer", |vm| {
                listener_invocation::install_pointer_event_global(&vm.lua)
            }),
            ("data value", |vm| {
                lua_data_value::install_data_value_global(&vm.lua)
            }),
            ("buffer", |vm| {
                buffer_ext::install_buffer_extensions(&vm.lua)
            }),
            ("promise", |vm| {
                lua_promise::install_promise_globals(&vm.lua)
            }),
            ("image", |vm| {
                lua_image_decode::install(&vm.lua);
                Ok(())
            }),
            ("audio", |vm| {
                lua_audio_processors::install_audio_global(&vm.lua)
            }),
            ("property", |vm| {
                view_model::install_property_binding_support(&vm.lua)
            }),
            ("require", |vm| {
                vm.install_require_global(vm.ensure_module_cache()?)
            }),
            ("renderer", |vm| vm.renderer_bindings.install(&vm.lua)),
            ("gpu", |vm| {
                crate::gpu_canvas::install_gpu_canvas_globals(vm)
            }),
            ("data", |vm| {
                view_model::install_data_global(&vm.lua, &vm.view_models)
            }),
            ("guards", |vm| {
                resource_limits::install_protected_call_guards(&vm.lua, vm.resource_limits.clone())
            }),
        ];
        let mut retained = Vec::new();
        for (name, install) in installers {
            let vm = ScriptVm::new();
            install(&vm)?;
            let weak = vm.lua.weak();
            drop(vm);
            if weak.try_upgrade().is_some() {
                retained.push(*name);
            }
        }
        assert!(
            retained.is_empty(),
            "installers retaining Lua: {retained:?}"
        );
        Ok(())
    }
}

/// Upstream rive_lua_pcall cleanup occurs after every protected return.
trait ProtectedScriptCall {
    fn protected_call<R: FromLuaMulti>(&self, args: impl IntoLuaMulti) -> Result<R> {
        self.protected_call_with(None, args)
    }

    /// `protected_call` lending `loan` to the call.
    fn protected_call_with<R: FromLuaMulti>(
        &self,
        loan: crate::luau::Loan<'_>,
        args: impl IntoLuaMulti,
    ) -> Result<R>;
}

impl ProtectedScriptCall for Function {
    fn protected_call_with<R: FromLuaMulti>(
        &self,
        loan: crate::luau::Loan<'_>,
        args: impl IntoLuaMulti,
    ) -> Result<R> {
        let lua = self.lua();
        let scope = enter_fast_gpu_scope(&lua);
        let result = self.call_with(loan, args);
        exit_fast_gpu_scope(&lua, &scope);
        result
    }
}

pub(super) struct FastGpuScope {
    bindings: Option<RendererBindings>,
    open_canvas_frame_token: u64,
    open_render_pass_token: u64,
}

fn enter_fast_gpu_scope_with_bindings(bindings: RendererBindings) -> FastGpuScope {
    let open_canvas_frame_token = bindings.next_open_canvas_frame_token();
    let open_render_pass_token = bindings.ore_context().map_or(0, |context| {
        context
            .try_borrow()
            .map_or(0, |context| context.nextRenderPassToken())
    });
    FastGpuScope {
        bindings: Some(bindings),
        open_canvas_frame_token,
        open_render_pass_token,
    }
}

pub(super) fn enter_fast_gpu_scope(lua: &Lua) -> FastGpuScope {
    let Some(bindings) = RendererBindings::for_lua(lua) else {
        return FastGpuScope {
            bindings: None,
            open_canvas_frame_token: 0,
            open_render_pass_token: 0,
        };
    };
    enter_fast_gpu_scope_with_bindings(bindings)
}

pub(super) fn exit_fast_gpu_scope(lua: &Lua, scope: &FastGpuScope) {
    let fallback;
    let bindings = match &scope.bindings {
        Some(bindings) => bindings,
        None => {
            fallback = RendererBindings::for_lua(lua);
            let Some(bindings) = &fallback else {
                return;
            };
            bindings
        }
    };
    // The logging context is read only when there is something to report.
    let logging = || LoggingScriptingContext::for_lua(lua).unwrap_or_default();
    let report = |closed: Result<bool>, warning: &str| match closed {
        Ok(true) => logging().print_error(Some(warning.as_bytes())),
        Ok(false) => {}
        Err(error) => logging().log_error(&error),
    };
    report(
        crate::gpu_canvas::close_orphan_render_pass(bindings, scope.open_render_pass_token),
        "GPU render pass left open at script return. Call :finish() on render passes before returning.",
    );
    report(
        lua_canvas::close_orphan_canvas_frames(bindings, scope.open_canvas_frame_token),
        "Canvas frame left open at script return. Call canvas:endFrame() before returning.",
    );
}

fn exit_script_call_gpu_scope(lua: &Lua, scope: &crate::gpu_canvas::ScriptCallGpuScope) {
    if let Some(bindings) = RendererBindings::for_lua(lua) {
        // The logging context is read only when there is something to report.
        let logging = || LoggingScriptingContext::for_lua(lua).unwrap_or_default();
        let report = |closed: Result<bool>, warning: &str| match closed {
            Ok(true) => logging().print_error(Some(warning.as_bytes())),
            Ok(false) => {}
            Err(error) => logging().log_error(&error),
        };
        report(
            crate::gpu_canvas::close_orphan_render_pass(&bindings, scope.open_render_pass_token),
            "GPU render pass left open at script return. Call :finish() on render passes before returning.",
        );
        report(
            lua_canvas::close_orphan_canvas_frames(&bindings, scope.open_canvas_frame_token),
            "Canvas frame left open at script return. Call canvas:endFrame() before returning.",
        );
    }
}

/// File-registered protocol generator. The script chunk has already executed;
/// each drawable occurrence calls this generator to create a fresh table.
#[derive(Clone)]
pub struct ScriptProgram {
    generator: Function,
}

#[cfg(test)]
impl ScriptProgram {
    /// Read a numeric getter from the script chunk's own private environment.
    ///
    /// This exists only for literal upstream ports whose assertions use Lua's
    /// module globals. It observes the script-owned value without mirroring it
    /// in the Rust host or exposing the environment to runtime consumers.
    #[doc(hidden)]
    pub fn upstream_test_module_i32_getter(&self, getter: &str) -> Result<i32> {
        let environment = self
            .generator
            .environment()
            .ok_or_else(|| Error::runtime("script generator has no Lua environment"))?;
        let getter: Function = environment.get(getter)?;
        getter.protected_call(())
    }

    #[doc(hidden)]
    pub fn upstream_test_module_f32_getter(&self, getter: &str) -> Result<f32> {
        let environment = self
            .generator
            .environment()
            .ok_or_else(|| Error::runtime("script generator has no Lua environment"))?;
        let getter: Function = environment.get(getter)?;
        getter.protected_call(())
    }

    #[doc(hidden)]
    pub fn upstream_test_module_string_getter(&self, getter: &str) -> Result<String> {
        let environment = self
            .generator
            .environment()
            .ok_or_else(|| Error::runtime("script generator has no Lua environment"))?;
        let getter: Function = environment.get(getter)?;
        getter.protected_call(())
    }

    #[doc(hidden)]
    pub fn upstream_test_module_bool_setter(&self, setter: &str, value: bool) -> Result<()> {
        let environment = self
            .generator
            .environment()
            .ok_or_else(|| Error::runtime("script generator has no Lua environment"))?;
        let setter: Function = environment.get(setter)?;
        setter.protected_call(value)
    }
}

impl std::fmt::Debug for ScriptProgram {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ScriptProgram")
            .finish_non_exhaustive()
    }
}

/// A luaur-backed scripted object instance table.
pub struct LuaScriptInstance {
    /// Rust's initialized equivalent of C++ `ScriptedObject::m_self`.
    ///
    /// `None` is the literal `m_self == 0` state after generator/init failure
    /// or disposal. Keeping this optional is important: retaining a failed
    /// table would keep all of its captured Lua values alive after pinned C++
    /// has already `lua_unref`'d the occurrence.
    table: Option<Table>,
    execution_budget: Option<ScriptExecutionBudget>,
    script_safepoints: Option<Rc<Cell<usize>>>,
    script_cycle_active: Option<Rc<Cell<bool>>>,
    view_model_frame_context: ScriptViewModelFrameContext,
    renderer_bindings: RendererBindings,
    vm_owned_renderer_bindings: bool,
    context_view_model: Rc<RefCell<Option<ScriptViewModel>>>,
    context_present: Rc<Cell<bool>>,
    context_source: Rc<RefCell<Option<ScriptedContextSource>>>,
    context: Option<AnyUserData>,
    context_alive: Option<Rc<Cell<bool>>>,
    context_missing_requested_data: Rc<Cell<bool>>,
    context_mark_needs_update_requested: Rc<Cell<bool>>,
    context_emitted_events: Rc<RefCell<Vec<(String, ScriptValue)>>>,
    context_pending_cursor: Rc<RefCell<Option<Option<String>>>>,
    context_pending_haptics: Rc<RefCell<Vec<crate::ScriptHapticRequest>>>,
    callback_faulted: Cell<bool>,
    context_logical_size: Rc<Cell<(f32, f32)>>,
    context_view_model_is_resolved: bool,
    context_parent_view_models: Vec<Option<ScriptViewModel>>,
    generator: Option<Function>,
    user_init_done: bool,
    init_retry_requires_recreation: bool,
    resource_limits: resource_limits::ResourceLimitTracker,
    gpu_canvas_context: Option<crate::gpu_canvas::GpuCanvasContextBindings>,
    logging: LoggingScriptingContext,
    property_listener_owner: ScriptedPropertyListenerOwner,
    pointer_modifiers: u8,
}

struct LuaScriptInstanceInit {
    table: Table,
    view_model_frame_context: ScriptViewModelFrameContext,
    renderer_bindings: RendererBindings,
    context_view_model: Rc<RefCell<Option<ScriptViewModel>>>,
    context_present: Rc<Cell<bool>>,
    context: Option<AnyUserData>,
    context_alive: Option<Rc<Cell<bool>>>,
    context_missing_requested_data: Rc<Cell<bool>>,
    context_parent_view_models: Vec<Option<ScriptViewModel>>,
    generator: Option<Function>,
    resource_limits: resource_limits::ResourceLimitTracker,
    gpu_canvas_context: Option<crate::gpu_canvas::GpuCanvasContextBindings>,
    execution_budget: Option<ScriptExecutionBudget>,
    script_safepoints: Option<Rc<Cell<usize>>>,
    script_cycle_active: Option<Rc<Cell<bool>>>,
    logging: LoggingScriptingContext,
}

struct InstantiateScriptOptions<'a> {
    factory: Option<&'a mut dyn RenderFactory>,
    context_view_model_value: Option<ScriptViewModel>,
    context_parent_view_models: Vec<Option<ScriptViewModel>>,
    context_source_value: Option<ScriptedContextSource>,
    explicit_context_present: Option<bool>,
    host: Option<&'a mut dyn ScriptHost>,
    initial_size: (f32, f32),
}

impl LuaScriptInstance {
    pub fn new(table: Table) -> Self {
        let frame_context = ScriptViewModelFrameContext::for_lua(&table.lua());
        Self {
            table: Some(table),
            execution_budget: None,
            script_safepoints: None,
            script_cycle_active: None,
            view_model_frame_context: frame_context.clone(),
            renderer_bindings: RendererBindings::new(frame_context),
            vm_owned_renderer_bindings: false,
            context_view_model: Rc::new(RefCell::new(None)),
            context_present: Rc::new(Cell::new(false)),
            context_source: Rc::new(RefCell::new(None)),
            context: None,
            context_alive: None,
            context_missing_requested_data: Rc::new(Cell::new(false)),
            context_mark_needs_update_requested: Rc::new(Cell::new(false)),
            context_emitted_events: Rc::new(RefCell::new(Vec::new())),
            context_pending_cursor: Rc::new(RefCell::new(None)),
            context_pending_haptics: Rc::new(RefCell::new(Vec::new())),
            callback_faulted: Cell::new(false),
            context_logical_size: Rc::new(Cell::new((0.0, 0.0))),
            context_view_model_is_resolved: false,
            context_parent_view_models: Vec::new(),
            generator: None,
            user_init_done: false,
            init_retry_requires_recreation: false,
            resource_limits: resource_limits::ResourceLimitTracker::default(),
            gpu_canvas_context: None,
            logging: LoggingScriptingContext::default(),
            property_listener_owner: ScriptedPropertyListenerOwner::default(),
            pointer_modifiers: 0,
        }
    }

    fn with_renderer_bindings(init: LuaScriptInstanceInit) -> Self {
        let LuaScriptInstanceInit {
            table,
            view_model_frame_context,
            renderer_bindings,
            context_view_model,
            context_present,
            context,
            context_alive,
            context_missing_requested_data,
            context_parent_view_models,
            generator,
            resource_limits,
            gpu_canvas_context,
            execution_budget,
            script_safepoints,
            script_cycle_active,
            logging,
        } = init;
        let context_mark_needs_update_requested = context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.mark_needs_update_requested())
            .unwrap_or_else(|| Rc::new(Cell::new(false)));
        let context_emitted_events = context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.emitted_events())
            .unwrap_or_else(|| Rc::new(RefCell::new(Vec::new())));
        let context_pending_cursor = context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.pending_cursor())
            .unwrap_or_else(|| Rc::new(RefCell::new(None)));
        let context_pending_haptics = context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.pending_haptics())
            .unwrap_or_else(|| Rc::new(RefCell::new(Vec::new())));
        let context_logical_size = context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.logical_size())
            .unwrap_or_else(|| Rc::new(Cell::new((0.0, 0.0))));
        let property_listener_owner = context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.listener_owner())
            .unwrap_or_default();
        let context_source = context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.source())
            .unwrap_or_else(|| Rc::new(RefCell::new(None)));
        Self {
            table: Some(table),
            execution_budget,
            script_safepoints,
            script_cycle_active,
            view_model_frame_context,
            renderer_bindings,
            vm_owned_renderer_bindings: true,
            context_view_model,
            context_present,
            context_source,
            context,
            context_alive,
            context_missing_requested_data,
            context_mark_needs_update_requested,
            context_emitted_events,
            context_pending_cursor,
            context_pending_haptics,
            callback_faulted: Cell::new(false),
            context_logical_size,
            context_view_model_is_resolved: false,
            context_parent_view_models,
            generator,
            user_init_done: false,
            init_retry_requires_recreation: false,
            resource_limits,
            gpu_canvas_context,
            logging,
            property_listener_owner,
            pointer_modifiers: 0,
        }
    }

    /// The instance's live `m_self` table; an error once the instance has
    /// been disposed or was never given one.
    pub fn table(&self) -> std::result::Result<&Table, ScriptError> {
        self.table
            .as_ref()
            .ok_or_else(|| ScriptError::new("scripted object has no live Lua table"))
    }

    fn live_table(&self) -> std::result::Result<Table, ScriptError> {
        self.table
            .clone()
            .ok_or_else(|| ScriptError::new("scripted object has no live Lua table"))
    }

    fn script_error(&self, error: Error) -> ScriptError {
        self.logging.log_error(&error);
        self.resource_limits.observe_callback_failure(&error);
        tracked_script_error(error, &self.resource_limits)
    }

    /// Start a host entry's budget. Only the outermost entry resets it: a
    /// nested entry (a script re-entering this VM through a host call)
    /// continues the running one's budget and keeps a tripped limit.
    fn reset_execution_budget(&self) {
        let mut nested = false;
        if let Some(table) = &self.table {
            let lua = table.lua();
            nested = script_running(&lua);
            lua_audio_processors::poll(&lua);
        }
        self.reset_execution_budget_if_outer(nested);
    }

    fn reset_execution_budget_in_vm(&self, vm: &crate::luau::vm::Vm) {
        self.reset_execution_budget_if_outer(vm.has_active_frames());
    }

    fn reset_execution_budget_if_outer(&self, nested: bool) {
        if nested {
            return;
        }
        if self
            .script_cycle_active
            .as_ref()
            .is_some_and(|active| !active.get())
        {
            self.resource_limits.begin_cycle();
            if let Some(script_safepoints) = self.script_safepoints.as_ref() {
                script_safepoints.set(0);
            }
        }
        if let Some(budget) = self.execution_budget.as_ref() {
            budget.reset();
        }
    }

    fn enter_instance_gpu_scope(&self, lua: &Lua) -> FastGpuScope {
        if self.vm_owned_renderer_bindings {
            enter_fast_gpu_scope_with_bindings(self.renderer_bindings.clone())
        } else {
            enter_fast_gpu_scope(lua)
        }
    }

    fn call_method_value(
        &mut self,
        method: ScriptMethod,
        args: &[ScriptValue],
    ) -> std::result::Result<Value, ScriptError> {
        self.reset_execution_budget();
        self.call_method_value_with_current_budget(method, args)
    }

    fn enter_property_owner(&self, lua: &Lua) -> view_model::ScriptedPropertyOwnerScope {
        if self.vm_owned_renderer_bindings {
            self.view_model_frame_context
                .enter_owner(self.property_listener_owner.clone())
        } else {
            ScriptViewModelFrameContext::for_lua(lua)
                .enter_owner(self.property_listener_owner.clone())
        }
    }

    fn call_method_value_with_current_budget(
        &mut self,
        method: ScriptMethod,
        args: &[ScriptValue],
    ) -> std::result::Result<Value, ScriptError> {
        let Some(table) = self.table.clone() else {
            return Ok(Value::Nil);
        };
        let value: Value = match table
            .get_field(method.as_str())
            .map_err(|error| self.script_error(error))?
        {
            Value::Function(f) => Value::Function(f),
            _ if method == ScriptMethod::PointerCancel => table
                .get_field(ScriptMethod::PointerExit.as_str())
                .map_err(|error| self.script_error(error))?,
            _ if method == ScriptMethod::PointerScroll => table
                .get_field("pointerWheel")
                .map_err(|error| self.script_error(error))?,
            other => other,
        };
        let Value::Function(function) = value else {
            return match value {
                Value::Nil => Ok(Value::Nil),
                other => Err(ScriptError::new(format!(
                    "script method '{}' is {}, not function",
                    method.as_str(),
                    other.type_name()
                ))),
            };
        };

        let lua = table.lua();
        let mut call_args = MultiValue::with_capacity(args.len().saturating_add(1));
        call_args.push_back(Value::Table(table));
        for arg in args {
            call_args.push_back(script_value_to_lua(&lua, arg));
        }
        if method == ScriptMethod::Init
            && let Some(context) = self.context.as_ref()
        {
            call_args.push_back(Value::UserData(context.clone()));
        }
        let _property_owner = self.enter_property_owner(&lua);
        function
            .protected_call(call_args)
            .map_err(|error| self.script_error(error))
    }

    /// Resolve and invoke `ScriptedObject::scriptAdvance` as one VM operation.
    ///
    /// The pinned owner accepts every Lua truthy result, treats a missing or
    /// non-function `advance` field as false, and consumes an ordinary
    /// protected-call failure as false (`scripted_object.cpp:178-203`). Keep
    /// those semantics out of the narrower [`ScriptValue`] bridge, which
    /// cannot represent every truthy Lua value.
    fn call_scripted_object_advance_truthy(
        &mut self,
        args: &[ScriptValue],
    ) -> std::result::Result<bool, ScriptError> {
        let Some(table) = self.table.as_ref() else {
            self.reset_execution_budget();
            return Ok(false);
        };
        let lua = table.lua();
        let raw_table = table
            .raw()
            .map_err(|error| self.script_error(error))?
            .clone();
        let _property_owner = self.enter_property_owner(&lua);
        let gpu_scope = self.enter_instance_gpu_scope(&lua);
        let result = lua.with_vm(|vm| {
            self.reset_execution_budget_in_vm(vm);
            let outcome = match args {
                [] => raw_table.call_method_one(vm, ScriptMethod::Advance.as_str(), &[]),
                [arg] => {
                    let arg = script_value_to_vm(vm, arg)?;
                    raw_table.call_method_one(vm, ScriptMethod::Advance.as_str(), &[arg])
                }
                many => {
                    let mut vm_args = Vec::with_capacity(many.len());
                    for arg in many {
                        vm_args.push(script_value_to_vm(vm, arg)?);
                    }
                    raw_table.call_method_one(vm, ScriptMethod::Advance.as_str(), &vm_args)
                }
            }
            .map_err(Error::from)?;
            Ok(outcome.is_some_and(|value| {
                !matches!(
                    value,
                    crate::luau::vm::Value::Nil | crate::luau::vm::Value::Boolean(false)
                )
            }))
        });
        exit_fast_gpu_scope(&lua, &gpu_scope);
        result.map_err(|error| self.script_error(error))
    }

    fn dispose_script_lifetime(&mut self) {
        // Pinned `ScriptedObject::scriptDispose` disposes tracked properties
        // in their registration order before releasing `m_self` and Context.
        self.property_listener_owner.dispose();
        // Pinned `tryLuaUserInit` drops `m_self` before disposing the Context
        // (`scripted_object.cpp:277-303`). Taking the registry-backed Table
        // here immediately releases the failed occurrence and its captures.
        self.table.take();
        if let Some(context_alive) = self.context_alive.take() {
            context_alive.set(false);
        }
        if let Some(context) = &self.context
            && let Ok(context) = context.borrow::<ScriptedContext>()
        {
            context.clear_scripted_object();
        }
        self.context = None;
    }

    fn call_init_with_optional_factory(
        &mut self,
        factory: Option<&mut dyn RenderFactory>,
    ) -> std::result::Result<bool, ScriptError> {
        let bindings = self.renderer_bindings.clone();
        let call_init = || {
            let missing_before = self.context_missing_requested_data.replace(false);
            self.reset_execution_budget();
            let table = self.live_table()?;
            let value: Value = table
                .get_field(ScriptMethod::Init.as_str())
                .map_err(|error| self.script_error(error))?;
            let Value::Function(function) = value else {
                // `tryLuaUserInit` treats a missing/non-function field as a
                // completed initialization. Resolve the field only once:
                // a metatable may return a different value on a second read
                // (`scripted_object.cpp:259-278`).
                self.context_missing_requested_data.set(false);
                return Ok(true);
            };
            let mut args = MultiValue::with_capacity(2);
            args.push_back(Value::Table(table));
            if let Some(context) = self.context.as_ref() {
                args.push_back(Value::UserData(context.clone()));
            }
            let _property_owner = self.enter_property_owner(&function.lua());
            let value = function
                .protected_call(args)
                .map_err(|error| self.script_error(error));
            let missing_during = self.context_missing_requested_data.replace(false);
            let value = value?;
            let missing_requested_data = missing_before || missing_during;
            Ok(!missing_requested_data && !matches!(value, Value::Nil | Value::Boolean(false)))
        };
        if let Some(factory) = factory {
            bindings
                .verify_render_context(factory)
                .map_err(|error| self.script_error(error))?;
        }
        let result = call_init();
        match result {
            Ok(initialized) => {
                self.user_init_done = initialized;
                self.init_retry_requires_recreation = !initialized && self.generator.is_some();
                if !initialized {
                    self.abort_pending_haptics_with_stop();
                    self.release_failed_user_init();
                }
                Ok(initialized)
            }
            Err(error) => {
                self.user_init_done = false;
                self.init_retry_requires_recreation = self.generator.is_some();
                self.abort_pending_haptics_with_stop();
                self.release_failed_user_init();
                Err(error)
            }
        }
    }

    fn abort_pending_haptics_with_stop(&self) {
        self.callback_faulted.set(true);
        if let Ok(mut pending) = self.context_pending_haptics.try_borrow_mut() {
            crate::push_coalesced_script_haptic(
                &mut pending,
                crate::ScriptHapticRequest::Stop,
            );
        }
    }

    fn release_failed_user_init(&mut self) {
        // Processor playback must stop immediately when this attempt fails,
        // even when upstream property cleanup is retained until object disposal.
        self.property_listener_owner.audio_processors.dispose();
        // tryUserInit releases self/context and detaches the VM, but leaves
        // tracked properties on the actual ScriptedObject until its teardown.
        let owner = std::mem::take(&mut self.property_listener_owner);
        let cleanup_owner = owner.clone();
        let retained = self
            .context_source
            .try_borrow()
            .ok()
            .and_then(|source| source.clone())
            .is_some_and(|source| {
                source.retain_failed_script_cleanup(Rc::new(move || cleanup_owner.dispose()))
            });
        if !retained {
            owner.dispose();
        }
        // The owner was transferred above. Later Drop/invalidation must not
        // accidentally dispose that failed attempt's properties a second time.
        self.dispose_script_lifetime();
    }

    fn prepare_init_retry_with_optional_factory(
        &mut self,
        factory: Option<&mut dyn RenderFactory>,
    ) -> std::result::Result<(), ScriptError> {
        if !self.init_retry_requires_recreation {
            return Ok(());
        }
        let Some(generator) = self.generator.clone() else {
            self.context_missing_requested_data.set(false);
            self.init_retry_requires_recreation = false;
            return Ok(());
        };

        let lua = generator.lua();
        let context_view_model = Rc::clone(&self.context_view_model);
        let context_present = Rc::clone(&self.context_present);
        let context_parent_view_models = self.context_parent_view_models.clone();
        let context_source = Rc::clone(&self.context_source);
        let bindings = self.renderer_bindings.clone();
        let context_alive = Rc::new(Cell::new(true));
        let recreate = || {
            let missing_requested_data = Rc::new(Cell::new(false));
            let context = view_model::create_scripted_context(
                &lua,
                ScriptedContext::new_with_lifetime_and_source(
                    &lua,
                    context_view_model,
                    context_present,
                    context_parent_view_models,
                    context_source,
                    Rc::clone(&missing_requested_data),
                    self.gpu_canvas_context.clone(),
                    Rc::clone(&context_alive),
                ),
            )
            .map_err(|error| self.script_error(error))?;
            self.reset_execution_budget();
            let _property_owner = ScriptViewModelFrameContext::for_lua(&lua).enter_owner(
                context
                    .borrow::<ScriptedContext>()
                    .map_err(|error| self.script_error(error))?
                    .listener_owner(),
            );
            let table = generator.protected_call(context.clone()).map_err(|error| {
                if let Ok(context) = context.borrow::<ScriptedContext>() {
                    context.failed_generator();
                }
                self.script_error(error)
            })?;
            Ok((table, context, missing_requested_data))
        };
        if let Some(factory) = factory {
            bindings
                .verify_render_context(factory)
                .map_err(|error| self.script_error(error))?;
        }
        let result = recreate();
        let (table, context, missing_requested_data) = match result {
            Ok(result) => result,
            Err(error) => {
                context_alive.set(false);
                return Err(error);
            }
        };

        self.table = Some(table);
        self.context = Some(context);
        let prev_size = self.context_logical_size.get();
        self.context_mark_needs_update_requested = self
            .context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.mark_needs_update_requested())
            .unwrap_or_else(|| Rc::new(Cell::new(false)));
        self.context_emitted_events = self
            .context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.emitted_events())
            .unwrap_or_else(|| Rc::new(RefCell::new(Vec::new())));
        self.context_pending_cursor = self
            .context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.pending_cursor())
            .unwrap_or_else(|| Rc::new(RefCell::new(None)));
        self.context_pending_haptics = self
            .context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.pending_haptics())
            .unwrap_or_else(|| Rc::new(RefCell::new(Vec::new())));
        self.context_logical_size = self
            .context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.logical_size())
            .unwrap_or_else(|| Rc::new(Cell::new((0.0, 0.0))));
        self.context_logical_size.set(prev_size);
        self.property_listener_owner = self
            .context
            .as_ref()
            .and_then(|context| context.borrow::<ScriptedContext>().ok())
            .map(|context| context.listener_owner())
            .unwrap_or_default();
        self.context_alive = Some(context_alive);
        self.context_missing_requested_data = missing_requested_data;
        self.user_init_done = false;
        self.init_retry_requires_recreation = false;
        Ok(())
    }

    fn call_data_converter_once(
        &mut self,
        method: ScriptDataConverterMethod,
        value: ScriptValue,
    ) -> std::result::Result<Option<ScriptValue>, ScriptError> {
        Ok(
            match self.call_optional_data_converter_once(method, Some(value))? {
                ScriptDataConverterOptionalCall::Missing
                | ScriptDataConverterOptionalCall::UnsupportedInput => None,
                ScriptDataConverterOptionalCall::Returned(value) => Some(value),
            },
        )
    }

    fn call_optional_data_converter_once(
        &mut self,
        method: ScriptDataConverterMethod,
        value: Option<ScriptValue>,
    ) -> std::result::Result<ScriptDataConverterOptionalCall, ScriptError> {
        let host_commands_before = Cell::new(self.resource_limits.host_command_count());
        let conversion_error = |error: Error| {
            // C++ ScriptedDataConverter::applyConversion consumes protected
            // failures and keeps its cached value. Do not escalate a pure
            // conversion failure into a fatal host transaction failure.
            self.logging.log_error(&error);
            self.resource_limits.observe_callback_diagnostic(&error);
            let error_result = tracked_script_error(error.clone(), &self.resource_limits);
            // Host effects are an embedding extension, not part of upstream
            // conversion. Preserve atomic rollback if this failed call emitted
            // any, and never recover from resource exhaustion.
            if error_result.resource_code().is_some()
                || self.resource_limits.host_command_count() != host_commands_before.get()
            {
                self.resource_limits.observe_callback_failure(&error);
            }
            error_result
        };
        let Some(table) = self.table.as_ref() else {
            self.reset_execution_budget();
            return Ok(ScriptDataConverterOptionalCall::Missing);
        };
        let lua = table.lua();
        let raw_table = table.raw().map_err(&conversion_error)?.clone();
        let _property_owner = self.enter_property_owner(&lua);
        let gpu_scope = self.enter_instance_gpu_scope(&lua);
        let result = lua.with_vm(|vm| {
            self.reset_execution_budget_in_vm(vm);
            host_commands_before.set(self.resource_limits.host_command_count());
            let field: crate::luau::vm::Value = raw_table
                .get_field(vm, method.as_str())
                .map_err(Error::from)?;
            let crate::luau::vm::Value::Function(raw_fn) = field else {
                return Ok(ScriptDataConverterOptionalCall::Missing);
            };
            let Some(value) = value else {
                return Ok(ScriptDataConverterOptionalCall::UnsupportedInput);
            };
            let input = lua_data_value::create_data_value_vm(vm, value)?;
            let output = raw_fn
                .call_one(
                    vm,
                    &[
                        crate::luau::vm::Value::Table(raw_table),
                        crate::luau::vm::Value::UserData(input),
                    ],
                )
                .map_err(Error::from)?;
            let output = lua_data_value::lua_todatavalue_vm(vm, &output)?;
            Ok(ScriptDataConverterOptionalCall::Returned(
                output.unwrap_or(ScriptValue::Nil),
            ))
        });
        exit_fast_gpu_scope(&lua, &gpu_scope);
        result.map_err(&conversion_error)
    }
}

impl Default for ScriptVm {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ScriptVm {
    fn drop(&mut self) {
        lua_audio_processors::shutdown(&self.lua);
    }
}

fn normalize_chunk_source(source: &str) -> &str {
    source
        .strip_prefix('=')
        .or_else(|| source.strip_prefix('@'))
        .unwrap_or(source)
}

fn caller_chunk_source(lua: &Lua) -> Option<String> {
    // Level zero is this Rust callback. The immediate Lua caller is normally
    // level one; keep walking through native helper frames (for example pcall)
    // until the actual defining Lua chunk is found.
    for level in 1..=32 {
        let frame = lua.inspect_stack(level)?;
        let Some(source) = frame.source() else {
            continue;
        };
        let source = normalize_chunk_source(source);
        if source != "[C]" {
            return Some(source.to_owned());
        }
    }
    None
}

impl ScriptVm {
    pub fn display_scale(&self) -> f32 {
        self.display_scale.get()
    }
    pub fn set_display_scale(&self, scale: f32) {
        self.display_scale.set(scale);
    }
    fn script_error(&self, error: Error) -> ScriptError {
        tracked_script_error(error, &self.resource_limits)
    }

    /// Attach the VM's one C++-lifetime render context before file import.
    ///
    /// The first factory establishes identity for the VM. Repeating the call
    /// with that same factory is harmless; attempting to switch factories is
    /// rejected.
    pub fn install_render_factory(
        &self,
        factory: &mut dyn RenderFactory,
    ) -> std::result::Result<(), ScriptError> {
        self.renderer_bindings
            .bootstrap_render_context(factory)
            .map_err(|error| self.script_error(error))
    }

    pub fn set_render_context(&self, context: Option<nux_render_api::PersistentFactoryContext>) {
        self.renderer_bindings.set_render_context(context);
    }
    pub fn render_context(&self) -> Option<nux_render_api::PersistentFactoryContext> {
        self.renderer_bindings.render_context()
    }
    pub fn render_context_is_late_bound(&self) -> bool {
        self.renderer_bindings.render_context_is_late_bound()
    }
    pub fn ore_context(&self) -> Option<nux_render_api::OreContextHandle> {
        self.renderer_bindings.ore_context()
    }
    pub fn deferred_canvas_host(&self) -> Option<nux_render_api::DeferredCanvasHostHandle> {
        self.renderer_bindings.deferred_canvas_host()
    }

    /// Advance the VM's monotonic render-frame counter once per top-level frame.
    pub fn advance_render_frame(&self) -> u64 {
        self.renderer_bindings.advance_render_frame()
    }

    /// Current render-frame counter observed by `Path` rebuilds and `Paint` reuse
    /// (`None` when the installed factory's submission frame ID is unavailable).
    pub fn render_frame_id(&self) -> Option<u64> {
        self.renderer_bindings.render_frame_id()
    }

    pub fn instantiate_script_with_factory(
        &mut self,
        name: &str,
        payload: &[u8],
        host: &mut dyn ScriptHost,
        factory: &mut dyn RenderFactory,
    ) -> std::result::Result<Box<dyn ScriptInstance>, ScriptError> {
        let program = self.register_protocol_script_with_factory(name, payload, factory)?;
        self.instantiate_registered_script_with_factory(&program, host, factory)
    }

    /// Execute one protocol ScriptAsset chunk and return the generator it
    /// produces. FileAsset-identity caching belongs to the caller because a
    /// name and library scope are not unique protocol-script identities.
    pub fn register_protocol_script_with_factory(
        &self,
        name: &str,
        payload: &[u8],
        factory: &mut dyn RenderFactory,
    ) -> std::result::Result<ScriptProgram, ScriptError> {
        self.install_render_factory(factory)?;
        self.install_rive_globals()
            .map_err(|error| self.script_error(error))?;
        let chunk = self
            .load_script_asset_payload(name, payload)
            .map_err(|error| self.script_error(error))?;
        self.reset_execution_budget();
        let generator = self
            .execute_module(name, chunk)
            .map_err(|error| self.script_error(error))?;
        Ok(ScriptProgram { generator })
    }

    /// Invoke a File-registered protocol generator for one concrete drawable
    /// occurrence, verifying the caller still supplies the VM's retained
    /// renderer-factory identity.
    pub fn instantiate_registered_script_with_factory(
        &self,
        program: &ScriptProgram,
        host: &mut dyn ScriptHost,
        factory: &mut dyn RenderFactory,
    ) -> std::result::Result<Box<dyn ScriptInstance>, ScriptError> {
        self.instantiate_registered_script_with_factory_and_size(program, host, factory, 0.0, 0.0)
    }

    /// Invoke a registered protocol generator with initial logical box dimensions
    /// already populated on `context:size()` before the factory runs.
    pub fn instantiate_registered_script_with_factory_and_size(
        &self,
        program: &ScriptProgram,
        _host: &mut dyn ScriptHost,
        factory: &mut dyn RenderFactory,
        width: f32,
        height: f32,
    ) -> std::result::Result<Box<dyn ScriptInstance>, ScriptError> {
        self.instantiate_registered_script_with_optional_factory_and_context(
            program,
            InstantiateScriptOptions {
                factory: Some(factory),
                context_view_model_value: self.default_context_view_model.clone(),
                context_parent_view_models: self.default_context_parent_view_models.clone(),
                context_source_value: None,
                explicit_context_present: None,
                host: None,
                initial_size: (width, height),
            },
        )
    }

    /// Invoke a registered protocol generator with the live occurrence
    /// DataContext already installed.
    ///
    /// C++ assigns `ScriptedObject::m_dataContext` before
    /// `ScriptedDataConverter::reinit`, so the generator itself (not only
    /// later hydration/init) can resolve `context:viewModel()`
    /// (`scripted_data_converter.cpp:170-176`;
    /// `lua_scripted_context.cpp:125-185`).
    pub fn instantiate_registered_script_with_factory_and_context(
        &self,
        program: &ScriptProgram,
        _host: &mut dyn ScriptHost,
        factory: &mut dyn RenderFactory,
        context_view_model_value: Option<ScriptViewModel>,
        context_parent_view_models: Vec<Option<ScriptViewModel>>,
    ) -> std::result::Result<Box<dyn ScriptInstance>, ScriptError> {
        self.instantiate_registered_script_with_optional_factory_and_context(
            program,
            InstantiateScriptOptions {
                factory: Some(factory),
                context_view_model_value,
                context_parent_view_models,
                context_source_value: None,
                explicit_context_present: None,
                host: None,
                initial_size: (0.0, 0.0),
            },
        )
    }

    /// Browser counterpart of the pinned synchronous generator call. WebGPU
    /// validates physical shader modules asynchronously, so this path prepares
    /// the registered shader catalog first and then invokes the same concrete
    /// ScriptedContext userdata and synchronous generator used by native hosts.
    pub async fn instantiate_registered_script_with_factory_async(
        &self,
        program: &ScriptProgram,
        factory: &mut dyn RenderFactory,
    ) -> std::result::Result<Box<dyn ScriptInstance>, ScriptError> {
        self.instantiate_registered_script_with_factory_and_context_async(
            program,
            factory,
            self.default_context_view_model.clone(),
            self.default_context_parent_view_models.clone(),
        )
        .await
    }

    /// Asynchronous renderer preparation followed by generator invocation
    /// with the concrete occurrence DataContext already installed.
    pub async fn instantiate_registered_script_with_factory_and_context_async(
        &self,
        program: &ScriptProgram,
        factory: &mut dyn RenderFactory,
        context_view_model_value: Option<ScriptViewModel>,
        context_parent_view_models: Vec<Option<ScriptViewModel>>,
    ) -> std::result::Result<Box<dyn ScriptInstance>, ScriptError> {
        let bindings = self.renderer_bindings.clone();
        bindings
            .verify_render_context(factory)
            .map_err(|error| self.script_error(error))?;
        let context_alive = Rc::new(Cell::new(true));
        let context_present = Rc::new(Cell::new(
            context_view_model_value.is_some() || !context_parent_view_models.is_empty(),
        ));
        let context_view_model = Rc::new(RefCell::new(context_view_model_value));
        let context_missing_requested_data = Rc::new(Cell::new(false));
        let (_gpu_canvas, gpu_canvas_context) = ImportedGpuCanvasInstance::new(
            Rc::clone(&self.gpu_canvas_shaders),
            self.renderer_bindings.clone(),
        );
        gpu_canvas_context
            .prepare_imported_shaders_async()
            .await
            .map_err(|error| self.script_error(error))?;
        let context = view_model::create_scripted_context(
            &self.lua,
            ScriptedContext::new_with_lifetime(
                &self.lua,
                Rc::clone(&context_view_model),
                Rc::clone(&context_present),
                context_parent_view_models.clone(),
                Rc::clone(&context_missing_requested_data),
                Some(gpu_canvas_context.clone()),
                Rc::clone(&context_alive),
            ),
        )
        .map_err(|error| self.script_error(error))?;
        self.reset_execution_budget();
        let _property_owner = ScriptViewModelFrameContext::for_lua(&self.lua).enter_owner(
            context
                .borrow::<ScriptedContext>()
                .map_err(|error| self.script_error(error))?
                .listener_owner(),
        );
        let instance: Table =
            match self.track_resource_result(program.generator.protected_call(context.clone())) {
                Ok(instance) => instance,
                Err(error) => {
                    context_alive.set(false);
                    if let Ok(context) = context.borrow::<ScriptedContext>() {
                        context.failed_generator();
                    }
                    return Err(self.script_error(error));
                }
            };
        Ok(Box::new(LuaScriptInstance::with_renderer_bindings(
            LuaScriptInstanceInit {
                table: instance,
                view_model_frame_context: self.view_model_frame_context.clone(),
                renderer_bindings: self.renderer_bindings.clone(),
                context_view_model,
                context_present,
                context: Some(context),
                context_alive: Some(context_alive),
                context_missing_requested_data,
                context_parent_view_models,
                generator: Some(program.generator.clone()),
                resource_limits: self.resource_limits.clone(),
                gpu_canvas_context: Some(gpu_canvas_context),
                execution_budget: self.execution_budget.clone(),
                script_safepoints: Some(Rc::clone(&self.script_safepoints)),
                script_cycle_active: Some(Rc::clone(&self.script_cycle_active)),
                logging: self.logging.clone(),
            },
        )))
    }

    /// Invoke a registered protocol generator without a callback-local factory
    /// argument. A render context installed on the VM before import remains
    /// available, matching pinned C++; a headless VM remains headless.
    pub fn instantiate_registered_script_with_context(
        &self,
        program: &ScriptProgram,
        context_view_model_value: Option<ScriptViewModel>,
        context_parent_view_models: Vec<Option<ScriptViewModel>>,
    ) -> std::result::Result<Box<dyn ScriptInstance>, ScriptError> {
        self.instantiate_registered_script_with_optional_factory_and_context(
            program,
            InstantiateScriptOptions {
                factory: None,
                context_view_model_value,
                context_parent_view_models,
                context_source_value: None,
                explicit_context_present: None,
                host: None,
                initial_size: (0.0, 0.0),
            },
        )
    }

    /// Invoke a registered protocol generator with the VM's retained default
    /// DataContext and render bindings. Stateful keyframe interpolators use
    /// this after file bootstrap, when evaluation no longer owns the caller's
    /// mutable render-factory borrow.
    pub fn instantiate_registered_script(
        &self,
        program: &ScriptProgram,
    ) -> std::result::Result<Box<dyn ScriptInstance>, ScriptError> {
        self.instantiate_registered_script_with_optional_factory_and_context(
            program,
            InstantiateScriptOptions {
                factory: None,
                context_view_model_value: self.default_context_view_model.clone(),
                context_parent_view_models: self.default_context_parent_view_models.clone(),
                context_source_value: None,
                explicit_context_present: None,
                host: None,
                initial_size: (0.0, 0.0),
            },
        )
    }

    fn instantiate_registered_script_with_optional_factory_and_context(
        &self,
        program: &ScriptProgram,
        options: InstantiateScriptOptions<'_>,
    ) -> std::result::Result<Box<dyn ScriptInstance>, ScriptError> {
        let InstantiateScriptOptions {
            factory,
            context_view_model_value,
            context_parent_view_models,
            context_source_value,
            explicit_context_present,
            host,
            initial_size,
        } = options;
        let bindings = self.renderer_bindings.clone();
        let context_alive = Rc::new(Cell::new(true));
        let context_source = Rc::new(RefCell::new(context_source_value));
        let instantiate = || {
            // A retained parent slot proves that the DataContext exists even
            // when its own main ViewModel is null. Pinned C++ pushes the
            // DataContext userdata independently from mainViewModelInstance.
            let context_present = Rc::new(Cell::new(explicit_context_present.unwrap_or(
                context_view_model_value.is_some() || !context_parent_view_models.is_empty(),
            )));
            let context_view_model = Rc::new(RefCell::new(context_view_model_value));
            let context_missing_requested_data = Rc::new(Cell::new(false));
            let (_gpu_canvas, gpu_canvas_context) = ImportedGpuCanvasInstance::new(
                Rc::clone(&self.gpu_canvas_shaders),
                self.renderer_bindings.clone(),
            );
            let context = view_model::create_scripted_context(
                &self.lua,
                ScriptedContext::new_with_lifetime_and_source(
                    &self.lua,
                    Rc::clone(&context_view_model),
                    Rc::clone(&context_present),
                    context_parent_view_models.clone(),
                    Rc::clone(&context_source),
                    Rc::clone(&context_missing_requested_data),
                    Some(gpu_canvas_context.clone()),
                    Rc::clone(&context_alive),
                ),
            )
            .map_err(|error| self.script_error(error))?;
            if let Ok(ctx_ref) = context.borrow::<ScriptedContext>() {
                ctx_ref.logical_size().set(initial_size);
            }
            self.reset_execution_budget();
            let _property_owner = ScriptViewModelFrameContext::for_lua(&self.lua).enter_owner(
                context
                    .borrow::<ScriptedContext>()
                    .map_err(|error| self.script_error(error))?
                    .listener_owner(),
            );
            let generated = self
                .track_resource_result(program.generator.protected_call::<Table>(context.clone()));
            let requested = context
                .borrow::<ScriptedContext>()
                .map_err(|error| self.script_error(error))?
                .mark_needs_update_requested()
                .replace(false);
            if requested && let Some(host) = host {
                host.mark_script_update();
            }
            let instance = generated.map_err(|error| {
                if let Ok(context) = context.borrow::<ScriptedContext>() {
                    context.failed_generator();
                }
                self.script_error(error)
            })?;
            Ok(Box::new(LuaScriptInstance::with_renderer_bindings(
                LuaScriptInstanceInit {
                    table: instance,
                    view_model_frame_context: self.view_model_frame_context.clone(),
                    renderer_bindings: self.renderer_bindings.clone(),
                    context_view_model,
                    context_present,
                    context: Some(context),
                    context_alive: Some(Rc::clone(&context_alive)),
                    context_missing_requested_data,
                    context_parent_view_models,
                    generator: Some(program.generator.clone()),
                    resource_limits: self.resource_limits.clone(),
                    gpu_canvas_context: Some(gpu_canvas_context),
                    execution_budget: self.execution_budget.clone(),
                    script_safepoints: Some(Rc::clone(&self.script_safepoints)),
                    script_cycle_active: Some(Rc::clone(&self.script_cycle_active)),
                    logging: self.logging.clone(),
                },
            )) as Box<dyn ScriptInstance>)
        };
        if let Some(factory) = factory {
            bindings
                .verify_render_context(factory)
                .map_err(|error| self.script_error(error))?;
        }
        let result = instantiate();
        if result.is_err() {
            context_alive.set(false);
        }
        result
    }

    /// Boot a VM with the Luau standard libraries open.
    pub fn new() -> Self {
        let lua = Lua::new();
        lua_audio_processors::set_memory_limit(&lua, SCRIPT_VM_MEMORY_LIMIT_BYTES);
        let view_model_frame_context = ScriptViewModelFrameContext::default();
        lua.set_app_data(view_model_frame_context.clone());
        let pixel_ratio = ScriptPixelRatio(Rc::new(Cell::new(1.0)));
        lua.set_app_data(pixel_ratio.clone());
        let _ = lua.with_vm(|vm| {
            vm.set_app_data(view_model_frame_context.clone());
            vm.set_app_data(pixel_ratio.clone());
            Ok(())
        });
        let host_memory_error =
            host_memory_budget::HostMemoryBudget::install(&lua, DEFAULT_SCRIPT_HOST_MEMORY_BYTES)
                .err()
                .map(|error| {
                    format!("failed to configure the script VM host memory budget: {error}")
                });
        let blob_assets = lua_blob::ScriptedBlobAssets::install(&lua);
        let initialization_error = lua
            .set_memory_limit(SCRIPT_VM_MEMORY_LIMIT_BYTES)
            .err()
            .map(|error| format!("failed to configure the script VM memory ceiling: {error}"))
            .or(host_memory_error);
        let resource_limits = resource_limits::ResourceLimitTracker::default();
        let script_safepoints = Rc::new(Cell::new(0));
        let script_cycle_active = Rc::new(Cell::new(false));
        let module_execution_timing = Rc::new(ModuleExecutionTiming::default());
        let interrupt_timing = module_execution_timing.clone();
        let interrupt_safepoints = Rc::clone(&script_safepoints);
        let interrupt_resource_limits = resource_limits.clone();
        lua.set_interrupt(move |_| {
            interrupt_timing.check()?;
            count_script_safepoint(&interrupt_safepoints, &interrupt_resource_limits)?;
            Ok(crate::luau::VmState::Continue)
        });
        Self {
            lua,
            display_scale: Cell::new(1.0),
            pixel_ratio,
            runtime_identity: Rc::new(()),
            initializes_data_global_externally: Cell::new(false),
            initialization_error,
            execution_budget: None,
            module_execution_timing,
            rive_globals_installed: Cell::new(false),
            view_model_frame_context: view_model_frame_context.clone(),
            renderer_bindings: RendererBindings::new(view_model_frame_context),
            view_models: BTreeMap::new(),
            default_context_view_model: None,
            default_context_parent_view_models: Vec::new(),
            script_safepoints,
            script_cycle_active,
            resource_limits,
            blob_assets,
            gpu_canvas_shaders: Rc::new(RefCell::new(Vec::new())),
            native_shader_authorities: RefCell::new(Vec::new()),
            logging: LoggingScriptingContext::default(),
            module_hooks: RefCell::new(None),
            trust_policy: RefCell::new(BytecodeTrustPolicy::default()),
            modules_admitted: Cell::new(false),
            image_decode: std::cell::OnceCell::new(),
            image_decode_absent: Cell::new(false),
        }
    }

    /// Boot a VM with the Luau standard libraries open and an initial
    /// [`BytecodeTrustPolicy`] installed before any modules can be admitted.
    pub fn new_with_trust_policy(policy: BytecodeTrustPolicy) -> Self {
        let mut vm = Self::new();
        vm.trust_policy = RefCell::new(policy);
        vm
    }

    /// Configure the bytecode signature trust policy enforced on `ScriptAsset` payloads.
    ///
    /// Must be called before any script modules or bytecode are admitted into this VM
    /// so previously cached unsigned modules cannot remain reachable under a stricter policy.
    pub fn set_trust_policy(&self, policy: BytecodeTrustPolicy) -> Result<()> {
        if self.modules_admitted.get() {
            return Err(Error::runtime(
                "cannot change bytecode trust policy after modules or bytecode have been admitted",
            ));
        }
        let mut slot = crate::SafeRefCell::safe_borrow_mut(&self.trust_policy)?;
        *slot = policy;
        Ok(())
    }

    /// Configure deterministic fixed `os.time()` / `os.clock()` values for replay
    /// and headless testing (`None` restores the host platform clock).
    pub fn set_deterministic_clock(&self, fixed: Option<(i64, u64)>) -> Result<()> {
        let mode = match fixed {
            Some((unix_seconds, clock_micros)) => nux_luau_vm::ClockMode::Fixed {
                unix_seconds,
                clock_micros,
            },
            None => nux_luau_vm::ClockMode::Host,
        };
        self.lua.set_clock_mode(mode)
    }

    /// Boot a VM whose script console and Lua errors are routed to `sink`.
    pub fn new_with_log_sink(sink: impl Fn(ScriptingLogLevel, &[u8]) + 'static) -> Self {
        let vm = Self::new();
        vm.set_log_sink(sink);
        vm
    }

    /// Route future complete script log lines to a host-provided sink.
    ///
    /// This may be called before or after [`Self::install_rive_globals`].
    pub fn set_log_sink(&self, sink: impl Fn(ScriptingLogLevel, &[u8]) + 'static) {
        self.logging.set_sink(Rc::new(sink));
    }

    /// Stop routing script log lines to the currently configured sink.
    pub fn clear_log_sink(&self) {
        self.logging.clear_sink();
    }

    pub fn timeout_ms(&self) -> i32 {
        self.module_execution_timing.timeout_ms.get()
    }
    pub fn set_timeout_ms(&self, value: i32) {
        self.module_execution_timing.timeout_ms.set(value);
    }
    pub fn budget_exceeded(&self) -> bool {
        self.module_execution_timing.budget_exceeded.get()
    }
    pub fn start_module_execution(&self) -> Result<ModuleExecutionGuard> {
        self.module_execution_timing.budget_exceeded.set(false);
        let timeout_before = self.timeout_ms();
        let timeout = timeout_before.max(MODULE_EXECUTION_TIMEOUT_MS);
        // Obtain the clock before changing state: import-free Wasm embedders
        // must install their existing engine clock before executing modules.
        let deadline = engine_now_micros().saturating_add(i64::from(timeout).saturating_mul(1_000));
        self.module_execution_timing.timeout_ms.set(timeout);
        let deadline_before = self
            .module_execution_timing
            .deadline
            .replace(Some(deadline));
        let timing = self.module_execution_timing.clone();
        let safepoints = self.script_safepoints.clone();
        let resources = self.resource_limits.clone();
        let budget = self.execution_budget.clone();
        let interrupt = self.lua.scoped_interrupt(move |_| {
            timing.check()?;
            count_script_safepoint(&safepoints, &resources)?;
            if let Some(budget) = &budget {
                budget.spend(&resources)?;
            }
            Ok(VmState::Continue)
        });
        Ok(ModuleExecutionGuard {
            interrupt: Some(interrupt),
            timing: self.module_execution_timing.clone(),
            timeout_before,
            deadline_before,
        })
    }

    /// Boot a VM whose total memory and each host-to-Luau callback are
    /// explicitly bounded.
    pub fn new_with_execution_limits(limits: ScriptExecutionLimits) -> Result<Self> {
        limits.validate()?;
        let mut vm = Self::new();
        vm.lua.set_memory_limit(limits.max_memory_bytes())?;
        lua_audio_processors::set_memory_limit(&vm.lua, limits.max_memory_bytes());
        host_memory_budget::HostMemoryBudget::install(&vm.lua, limits.max_host_memory_bytes())?;
        let budget = ScriptExecutionBudget {
            remaining: Rc::new(Cell::new(limits.max_interrupts_per_callback())),
            maximum: limits.max_interrupts_per_callback(),
        };
        let interrupt_budget = budget.clone();
        let interrupt_safepoints = Rc::clone(&vm.script_safepoints);
        let interrupt_resource_limits = vm.resource_limits.clone();
        let interrupt_timing = vm.module_execution_timing.clone();
        vm.lua.set_interrupt(move |_| {
            interrupt_timing.check()?;
            count_script_safepoint(&interrupt_safepoints, &interrupt_resource_limits)?;
            interrupt_budget.spend(&interrupt_resource_limits)?;
            Ok(VmState::Continue)
        });
        vm.execution_budget = Some(budget);
        Ok(vm)
    }

    /// Start a host entry's budget. Only the outermost entry resets it: a
    /// nested entry (a script re-entering this VM through a host call, such
    /// as `art:advance()` reaching a scripted drawable of this VM) continues
    /// the running one's budget and keeps a tripped limit.
    fn reset_execution_budget(&self) {
        let nested = script_running(&self.lua);
        if !nested {
            self.module_execution_timing.budget_exceeded.set(false);
        }
        lua_audio_processors::poll(&self.lua);
        if nested {
            return;
        }
        // File/Artboard facade callbacks do not all have an explicit flow
        // operation around them. Treat each such callback as its own bounded
        // cycle so the cumulative main-VM ceiling cannot poison an otherwise
        // healthy script after enough ordinary frames. Explicit flow cycles
        // retain their aggregate command/content/safepoint budget.
        if !self.script_cycle_active.get() {
            self.resource_limits.begin_cycle();
            self.script_safepoints.set(0);
        }
        if let Some(budget) = self.execution_budget.as_ref() {
            budget.reset();
        }
    }

    /// Retain one imported ShaderAsset before protocol generators execute.
    /// Neutral decoding/indexing is attempted once and an invalid state is
    /// retained, matching the C++ file importer that ignores the decoder
    /// boolean. Backend target selection is attempted only if this exact name
    /// is requested; any lookup failure is exposed to Luau as nil.
    pub fn register_gpu_canvas_shader_asset(
        &self,
        name: &str,
        payload: &[u8],
    ) -> std::result::Result<(), ScriptError> {
        if self
            .gpu_canvas_shaders
            .try_borrow()
            .map_err(|_| ScriptError::new("shader catalog is already borrowed"))?
            .iter()
            .any(|entry| entry.name == name)
        {
            return Err(ScriptError::new(format!(
                "ShaderAsset name '{name}' is duplicated"
            )));
        }
        self.register_gpu_canvas_shader_asset_with_short_name(name, name, payload)
    }

    /// Retain one imported ShaderAsset under its prelinked full name while
    /// preserving the authored short name used by caller-scoped lookup.
    pub fn register_gpu_canvas_shader_asset_with_short_name(
        &self,
        name: &str,
        short_name: &str,
        payload: &[u8],
    ) -> std::result::Result<(), ScriptError> {
        self.register_gpu_canvas_shader_asset_with_short_name_and_provenance(
            name, short_name, payload, None,
        )
    }

    /// Register a ShaderAsset with authority previously minted for these exact
    /// authenticated bytes. Native target 2/10 selection rejects registrations
    /// made through the baseline methods above.
    #[doc(hidden)]
    pub fn register_gpu_canvas_shader_asset_with_short_name_and_provenance(
        &self,
        name: &str,
        short_name: &str,
        payload: &[u8],
        provenance: Option<nux_render_api::GpuCanvasShaderProvenance>,
    ) -> std::result::Result<(), ScriptError> {
        let owner = Rc::new(RefCell::new(RegisteredGpuCanvasShaderAsset::new(
            name, payload, provenance,
        )));
        self.gpu_canvas_shaders
            .try_borrow_mut()
            .map_err(|_| ScriptError::new("shader catalog is already borrowed"))?
            .push(ImportedGpuCanvasShaderAssetEntry {
                name: name.to_owned(),
                short_name: short_name.to_owned(),
                owner,
            });
        Ok(())
    }

    /// Validate a neutral RSTB GPU canvas shader asset payload without mutating
    /// any VM state.
    #[doc(hidden)]
    pub fn validate_gpu_canvas_shader_asset(
        name: &str,
        payload: &[u8],
    ) -> std::result::Result<(), ScriptError> {
        crate::shader_asset::ShaderAsset::decode(name, payload)
            .map(|_| ())
            .map_err(|error| ScriptError::new(error.to_string()))
    }

    /// Validate and insert or replace a GPU canvas shader asset by exact `name`,
    /// preserving any prior entry untouched if `payload` fails neutral RSTB decode.
    #[doc(hidden)]
    pub fn upsert_gpu_canvas_shader_asset(
        &self,
        name: &str,
        payload: &[u8],
        provenance: Option<nux_render_api::GpuCanvasShaderProvenance>,
    ) -> std::result::Result<(), ScriptError> {
        // Validate neutral RSTB decode BEFORE mutating existing entries so a
        // failed replacement leaves any prior trusted shader intact.
        Self::validate_gpu_canvas_shader_asset(name, payload)?;
        let mut shaders = self
            .gpu_canvas_shaders
            .try_borrow_mut()
            .map_err(|_| ScriptError::new("shader catalog is already borrowed"))?;
        if let Some(entry) = shaders.iter_mut().find(|e| e.name == name) {
            *entry
                .owner
                .try_borrow_mut()
                .map_err(|_| ScriptError::new("shader asset owner is already borrowed"))? =
                RegisteredGpuCanvasShaderAsset::new(name, payload, provenance);
        } else {
            let owner = Rc::new(RefCell::new(RegisteredGpuCanvasShaderAsset::new(
                name, payload, provenance,
            )));
            shaders.push(ImportedGpuCanvasShaderAssetEntry {
                name: name.to_owned(),
                short_name: name.to_owned(),
                owner,
            });
        }
        Ok(())
    }

    /// Retain one imported BlobAsset for scoped `Context:blob` lookup.
    pub fn register_blob_asset(
        &self,
        name: &str,
        payload: &[u8],
    ) -> std::result::Result<(), ScriptError> {
        self.register_blob_asset_with_short_name(name, name, payload)
    }

    pub fn register_blob_asset_with_short_name(
        &self,
        name: &str,
        short_name: &str,
        payload: &[u8],
    ) -> std::result::Result<(), ScriptError> {
        self.blob_assets
            .register(name, short_name, payload)
            .map_err(|error| ScriptError::new(error.to_string()))
    }

    /// Attach the file-owned decoded ImageAsset catalog without performing or
    /// scheduling any decode work.
    pub fn set_image_asset_owners(
        &self,
        owners: std::sync::Arc<crate::RuntimeImageAssetOwners>,
    ) {
        lua_image::set_image_asset_owners(&self.lua, owners);
    }

    /// Attach the file-owned decoded FontAsset catalog. Scripted Font values
    /// retain the resolved owner so assignment survives registry replacement.
    pub fn set_font_asset_owners(
        &self,
        owners: std::sync::Arc<crate::RuntimeFontAssetOwners>,
    ) {
        lua_font::set_font_asset_owners(&self.lua, owners);
    }

    /// Retain one imported ShaderAsset owner under all of its file lookup
    /// aliases. Every alias is preflighted before the registry is changed.
    pub fn register_gpu_canvas_shader_asset_aliases(
        &self,
        aliases: &[&str],
        payload: &[u8],
    ) -> std::result::Result<(), ScriptError> {
        let Some(owner_name) = aliases.first().copied() else {
            return Err(ScriptError::new(
                "ShaderAsset registration requires at least one alias",
            ));
        };
        let shaders = self
            .gpu_canvas_shaders
            .try_borrow()
            .map_err(|_| ScriptError::new("shader catalog is already borrowed"))?;
        for (idx, alias) in aliases.iter().enumerate() {
            if aliases.get(..idx).is_some_and(|prev| prev.contains(alias))
                || shaders.iter().any(|entry| entry.name == *alias)
            {
                return Err(ScriptError::new(format!(
                    "ShaderAsset name '{alias}' is duplicated"
                )));
            }
        }
        drop(shaders);

        let owner = Rc::new(RefCell::new(RegisteredGpuCanvasShaderAsset::new(
            owner_name, payload, None,
        )));
        let mut shaders = self
            .gpu_canvas_shaders
            .try_borrow_mut()
            .map_err(|_| ScriptError::new("shader catalog is already borrowed"))?;
        for alias in aliases {
            shaders.push(ImportedGpuCanvasShaderAssetEntry {
                name: (*alias).to_owned(),
                short_name: (*alias).to_owned(),
                owner: Rc::clone(&owner),
            });
        }
        Ok(())
    }

    /// Register the file's view-model definitions and keep `Data` current even
    /// when this VM's globals were initialized before the file was attached.
    ///
    /// The definitions are kept either way; the error is the VM's when it
    /// cannot build the refreshed `Data` global (for example, a script has
    /// filled the VM to its memory ceiling).
    pub fn set_view_models(
        &mut self,
        view_models: BTreeMap<String, ScriptViewModel>,
    ) -> crate::luau::Result<()> {
        self.view_models = view_models;
        if self.rive_globals_installed.get() {
            view_model::install_data_global(&self.lua, &self.view_models)?;
        }
        Ok(())
    }

    pub fn set_initializes_data_global_externally(&self, value: bool) {
        self.initializes_data_global_externally.set(value);
    }

    /// Attach the importing file's image identities independently from its
    /// optional DataContext, matching `ScriptAsset::file()` ownership in C++.
    pub fn set_image_assets(&self, assets: crate::ScriptImageAssets) {
        lua_image::set_script_image_assets(&self.lua, assets);
    }

    /// Set the device pixels per artboard unit reported by
    /// `context:pixelRatio()`. Nuxie extension with no upstream equivalent:
    /// the drawing host knows the artboard-to-surface scale and sets it before
    /// advancing and drawing, so scripts can size offscreen canvases to match.
    /// Non-finite or non-positive values fall back to 1.
    pub fn set_pixel_ratio(&self, ratio: f32) {
        let ratio = if ratio.is_finite() && ratio > 0.0 {
            ratio
        } else {
            1.0
        };
        self.pixel_ratio.0.set(ratio);
    }

    /// Install or clear a host-provided [`ScriptImageDecoder`] for Luau
    /// `context:decodeImage(buf)` calls on this VM.
    ///
    /// Passing `None` restores the default built-in decoder
    /// (`nux_image_codec::decode_image_rgba`). May be called either before or
    /// after [`Self::install_rive_globals`]; existing in-flight decodes keep
    /// the decoder snapshot they were submitted with.
    pub fn set_image_decoder(&self, decoder: Option<Arc<dyn ScriptImageDecoder>>) {
        let resolved = decoder.unwrap_or_else(lua_image_decode::default_decoder);
        lua_image_decode::set_decoder(&self.lua, resolved);
        self.image_decode_absent.set(false);
    }

    /// Install proof for exact original bytes before native File import.
    /// The catalog never grants authority from an asset name or a trust flag.
    pub fn set_native_shader_authorities(
        &self,
        entries: impl IntoIterator<Item = (Arc<[u8]>, nux_render_api::GpuCanvasShaderProvenance)>,
    ) {
        if let Ok(mut authorities) = self.native_shader_authorities.try_borrow_mut() {
            authorities.clear();
            for (payload, provenance) in entries {
                if let Some((_, existing)) = authorities.iter_mut().find(|(k, _)| *k == payload) {
                    *existing = provenance;
                } else {
                    authorities.push((payload, provenance));
                }
            }
        }
    }

    pub fn add_native_shader_authority(
        &self,
        payload: Arc<[u8]>,
        provenance: nux_render_api::GpuCanvasShaderProvenance,
    ) {
        if let Ok(mut authorities) = self.native_shader_authorities.try_borrow_mut() {
            if let Some((_, existing)) = authorities.iter_mut().find(|(k, _)| *k == payload) {
                *existing = provenance;
            } else {
                authorities.push((payload, provenance));
            }
        }
    }

    pub fn set_default_context_view_model(&mut self, view_model: Option<ScriptViewModel>) {
        self.default_context_view_model = view_model;
        self.default_context_parent_view_models.clear();
    }

    pub fn set_default_context_view_model_chain(
        &mut self,
        view_model: Option<ScriptViewModel>,
        parents: Vec<Option<ScriptViewModel>>,
    ) {
        self.default_context_view_model = view_model;
        self.default_context_parent_view_models = parents;
    }

    /// The underlying mlua-style handle (globals, create_function, userdata).
    pub fn lua(&self) -> &Lua {
        &self.lua
    }

    /// Install the Rive globals that Luau bytecode resolves with GETIMPORT.
    ///
    /// This mirrors the relevant early part of C++ `ScriptingVM::init`:
    /// globals are installed before any script/module bytecode is loaded, then
    /// the VM applies `luaL_sandbox` and `luaL_sandboxthread` via luaur.
    pub fn install_rive_globals(&self) -> Result<()> {
        self.ensure_initialized()?;
        if self.rive_globals_installed.get() {
            return Ok(());
        }

        install_host_print(&self.lua, self.logging.clone())?;
        lua_vec2d::install_vector_global(&self.lua)?;
        self.lua.with_vm(|vm| {
            let mut install = || -> std::result::Result<(), crate::luau::vm::Error> {
                lua_math::install_mat4_and_fround_vm(vm)?;
                listener_invocation::install_pointer_event_vm(vm)?;
                lua_data_value::install_data_value_vm(vm)?;
                buffer_ext::install_buffer_extensions_vm(vm)?;
                let late = vm.create_fn("luaur-rt-callback", |ctx| {
                    ctx.push(crate::luau::vm::Value::Nil)?;
                    Ok(1)
                })?;
                vm.globals()?.set(vm, "late", late)
            };
            install().map_err(Error::from)
        })?;
        lua_promise::install_promise_globals(&self.lua)?;
        lua_image_decode::install(&self.lua);
        self.image_decode_absent.set(false);
        lua_audio_processors::install_audio_global(&self.lua)?;
        view_model::install_property_binding_support(&self.lua)?;

        // Apply the host's initial sequence before sandboxing or importing scripts.
        if let Some(seed) = default_random_seed() {
            let math: Table = self.lua.globals().get("math")?;
            let randomseed: Function = math.get("randomseed")?;
            randomseed.call::<()>(seed)?;
        }

        let cache = self.ensure_module_cache()?;
        self.install_require_global(cache)?;
        self.renderer_bindings.install(&self.lua)?;
        crate::gpu_canvas::install_gpu_canvas_globals(self)?;
        resource_limits::install_protected_call_guards(&self.lua, self.resource_limits.clone())?;

        self.lua.sandbox(true)?;
        // ScriptingVM::init sandboxes before File calls initializeLuaData.
        // Data must be created afterward: sandbox freezes existing global
        // tables, but later file imports must extend this one registry table.
        view_model::install_data_global(&self.lua, &self.view_models)?;
        self.rive_globals_installed.set(true);
        Ok(())
    }

    /// Return the real-time-safe host-pull [`AudioProcessorMixer`] bound to this VM.
    pub fn audio_processor_mixer(&self) -> Arc<AudioProcessorMixer> {
        lua_audio_processors::mixer_for_lua(&self.lua)
    }

    /// Bind an explicit [`AudioProcessorMixer`] (e.g. a per-player mixer shared
    /// with `<scene3d>`) to this VM.
    pub fn set_audio_processor_mixer(&self, mixer: Arc<AudioProcessorMixer>) {
        lua_audio_processors::set_mixer_for_lua(&self.lua, mixer);
    }

    #[cfg(feature = "engine")]
    pub(crate) fn enter_audio_mixer_scope(
        &self,
        mixer: Arc<AudioProcessorMixer>,
    ) -> lua_audio_processors::AudioMixerScope {
        lua_audio_processors::AudioMixerScope::enter(&self.lua, mixer)
    }

    /// Poll and deliver audio processor logs/failures on the main thread.
    pub fn poll_audio_processors(&self) -> bool {
        lua_audio_processors::poll(&self.lua)
    }

    /// Set the host's block deadline multiplier for subsequently started audio
    /// processors. Defaults to two; zero disables block deadlines. Offline mode always uses zero.
    pub fn set_audio_processor_hard_blocks(&self, blocks: u32) {
        lua_audio_processors::set_hard_blocks(&self.lua, blocks);
    }

    /// Configure this VM's deterministic offline processor mode. Values of zero
    /// are clamped to one. Both enabling and disabling reset this VM's offline clock.
    pub fn set_audio_render_offline(&self, enabled: bool, format: AudioProcessorFormat) {
        self.audio_processor_mixer().set_offline(enabled, format);
    }

    pub fn audio_render_offline(&self) -> bool {
        self.audio_processor_mixer().is_offline()
    }

    /// Publish the frame reached after the host has pulled every offline lane on this VM.
    pub fn set_audio_offline_frame(&self, frame: u64) {
        self.audio_processor_mixer().set_offline_frame(frame);
    }

    /// Return (frame, sample rate) only while offline rendering is enabled on this VM.
    pub fn audio_offline_clock(&self) -> Option<(u64, u32)> {
        self.audio_processor_mixer().offline_clock()
    }

    #[cfg(feature = "engine")]
    pub(crate) fn set_audio_processor_modules(
        &self,
        modules: Rc<RefCell<BTreeMap<String, Arc<[u8]>>>>,
    ) {
        lua_audio_processors::set_shared_modules(&self.lua, modules);
    }

    /// Snapshot owned audio lanes for host inspection and offline rendering.
    pub fn audio_processors(&self) -> Vec<AudioProcessorHandle> {
        lua_audio_processors::processors(&self.lua)
    }

    /// Register a precompiled module for isolated audio-processor execution.
    /// No code executes here and no main-VM values cross into the processor VM.
    pub fn register_audio_processor_module(&self, name: &str, bytecode: &[u8]) -> Result<()> {
        self.install_rive_globals()?;
        self.require_unsigned_bytecode_allowed("audio module", name)?;
        validate_luau_bytecode(bytecode).map_err(|error| {
            Error::runtime(format!(
                "audio module '{name}': malformed Luau bytecode: {error}"
            ))
        })?;
        self.modules_admitted.set(true);
        lua_audio_processors::register_module(&self.lua, name, Arc::from(bytecode))
    }

    /// Register a raw `ScriptAsset` signed-content payload for isolated
    /// audio-processor execution without executing it on the main VM.
    pub fn register_audio_processor_payload(&self, name: &str, payload: &[u8]) -> Result<()> {
        self.install_rive_globals()?;
        let envelope = SignedContent::parse(payload)
            .map_err(|error| Error::runtime(format!("audio module '{name}': {error}")))?;
        self.verify_module_trust_policy(name, envelope.content, envelope.signature)?;
        validate_luau_bytecode(envelope.content).map_err(|error| {
            Error::runtime(format!(
                "audio module '{name}': malformed Luau bytecode: {error}"
            ))
        })?;
        self.modules_admitted.set(true);
        lua_audio_processors::register_module(&self.lua, name, Arc::from(envelope.content))
    }

    #[cfg(all(test, feature = "compiler"))]
    fn eval<R: FromLuaMulti>(&self, source: &str) -> Result<R> {
        self.ensure_initialized()?;
        self.reserve_parent_stack_headroom()?;
        self.reset_execution_budget();
        let scope = crate::gpu_canvas::enter_script_call_gpu_scope(&self.lua);
        let result = self.lua.load(source).eval();
        exit_script_call_gpu_scope(&self.lua, &scope);
        self.track_resource_result(result)
    }

    #[cfg(all(test, feature = "compiler"))]
    fn load(&self, name: &str, source: &str) -> Result<Function> {
        self.load_bytecode(name, &crate::luau::compile(source.as_bytes())?)
    }

    /// Load precompiled Luau *bytecode* (the payload `.riv` files carry)
    /// into an unexecuted closure for generic tooling. Runtime modules use
    /// [`Self::load_module`] to install their sandbox and lifecycle hooks.
    ///
    /// Structural bytecode errors are rejected before reaching `luau_load`.
    /// The pinned luaur loader mirrors C++ pointer-heavy deserialization, so
    /// hostile `.riv` payloads get a safe Rust preflight before the raw VM call.
    /// Refuse raw (non-envelope) bytecode when `RequireVerified` is active.
    pub(super) fn require_unsigned_bytecode_allowed(&self, kind: &str, name: &str) -> Result<()> {
        let policy = crate::SafeRefCell::safe_borrow(&self.trust_policy)?.clone();
        if matches!(policy, BytecodeTrustPolicy::RequireVerified(_)) {
            return Err(Error::runtime(format!(
                "{kind} '{name}': raw unsigned bytecode rejected by trust policy"
            )));
        }
        Ok(())
    }

    pub fn load_bytecode(&self, chunk_name: &str, bytecode: &[u8]) -> Result<Function> {
        self.require_unsigned_bytecode_allowed("ScriptAsset", chunk_name)?;
        self.load_bytecode_after_policy(chunk_name, bytecode)
    }

    fn load_bytecode_after_policy(&self, chunk_name: &str, bytecode: &[u8]) -> Result<Function> {
        self.ensure_initialized()?;
        if let Err(error) = validate_luau_bytecode(bytecode) {
            return self.track_resource_result(Err(Error::runtime(format!(
                "ScriptAsset '{chunk_name}': malformed Luau bytecode: {error}"
            ))));
        }
        // Seam row R1: the safe VM loads under the verbatim name too (a name
        // with a NUL falls back to "script", as the C string does above).
        let result = {
            let name = if chunk_name.as_bytes().contains(&0) {
                "script"
            } else {
                chunk_name
            };
            self.lua.load_bytecode_as(name.as_bytes(), bytecode)
        };
        if result.is_ok() {
            self.modules_admitted.set(true);
        }
        self.track_resource_result(result)
    }

    /// Load and *execute* a script/module payload, returning what the chunk
    /// returns (protocol scripts return their generator function; utility
    /// modules return a table) — the twin of C++ `ScriptingVM::loadModule` /
    /// `executeModule`. Every chunk executes with its own writable global proxy,
    /// so one ScriptAsset cannot overwrite another ScriptAsset's globals.
    pub fn run_bytecode<R: FromLuaMulti>(&self, chunk_name: &str, bytecode: &[u8]) -> Result<R> {
        let chunk = self.load_module(chunk_name, bytecode)?;
        self.reset_execution_budget();
        self.execute_module(chunk_name, chunk)
    }

    /// Evaluate precompiled Luau bytecode in the VM's shared global
    /// environment while preserving the baseline execution accounting used by
    /// other VM entry points.
    ///
    /// Runtime modules should use [`Self::run_bytecode`] for isolated globals.
    /// Editor tooling uses this bytecode-only seam when interactive source
    /// evaluation must define globals for later calls.
    pub fn eval_bytecode<R: FromLuaMulti>(&self, chunk_name: &str, bytecode: &[u8]) -> Result<R> {
        self.ensure_initialized()?;
        self.reserve_parent_stack_headroom()?;
        let chunk = self.load_bytecode(chunk_name, bytecode)?;
        self.reset_execution_budget();
        let result = chunk.protected_call(());
        self.track_resource_result(result)
    }

    /// Source-compilation test seam; production modules use load_module.
    #[cfg(all(test, feature = "compiler"))]
    fn execute_loaded_module<R: FromLuaMulti>(
        &self,
        display_name: &str,
        chunk: Function,
    ) -> Result<R> {
        let thread = self.prepare_module(display_name, chunk)?;
        self.execute_module(display_name, thread)
    }

    pub fn set_module_hooks(&self, hooks: Option<Rc<dyn ModuleHooks>>) {
        if let Ok(mut slot) = self.module_hooks.try_borrow_mut() {
            *slot = hooks;
        }
    }

    /// Load a sandboxed module thread without running its closure.
    pub fn load_module(&self, chunk_name: &str, bytecode: &[u8]) -> Result<Thread> {
        let chunk = self.load_bytecode(chunk_name, bytecode)?;
        self.prepare_module(chunk_name, chunk)
    }

    fn load_module_after_policy(&self, chunk_name: &str, bytecode: &[u8]) -> Result<Thread> {
        let chunk = self.load_bytecode_after_policy(chunk_name, bytecode)?;
        self.prepare_module(chunk_name, chunk)
    }

    fn prepare_module(&self, display_name: &str, chunk: Function) -> Result<Thread> {
        let environment = self.lua.create_table();
        let metatable = self.lua.create_table();
        // This metatable is fresh and private, so no __newindex behavior can
        // apply. Avoid the protected-set trampoline, which needs extra stack
        // headroom that large candidate bytecode chunks do not always leave.
        metatable.raw_set("__index", self.lua.globals())?;
        metatable.set_readonly(true);
        environment.set_metatable(Some(metatable))?;
        if !chunk.set_environment(environment)? {
            return Err(Error::runtime(format!(
                "module '{display_name}' could not install its sandbox environment"
            )));
        }
        let thread = self.lua.create_module_thread(chunk)?;
        let hooks = self
            .module_hooks
            .try_borrow()
            .ok()
            .and_then(|hooks| hooks.clone());
        if let Some(hooks) = hooks {
            hooks.on_module_loaded(&thread, display_name);
        }
        Ok(thread)
    }

    /// Execute the same thread previously returned by [`Self::load_module`].
    pub fn execute_module<R: FromLuaMulti>(&self, display_name: &str, thread: Thread) -> Result<R> {
        let hooks = self
            .module_hooks
            .try_borrow()
            .ok()
            .and_then(|hooks| hooks.clone());
        let scope = crate::gpu_canvas::enter_script_call_gpu_scope(&self.lua);
        let result = thread.resume_module(
            display_name,
            || self.start_module_execution(),
            |thread| {
                if let Some(hooks) = &hooks {
                    hooks.on_module_error(thread);
                }
            },
        );
        exit_script_call_gpu_scope(&self.lua, &scope);
        self.track_resource_result(result)
    }

    /// Register a batch of `ScriptAsset` entries that carry optional signed
    /// envelope signatures, enforcing [`BytecodeTrustPolicy`] for both utility
    /// modules and protocol generators.
    pub fn register_signed_script_assets(
        &self,
        scripts: &[SignedScriptAssetRegistration<'_>],
    ) -> Vec<ScriptAssetRegistrationResult> {
        native_registration::register_signed(self, scripts)
    }

    /// Load a raw `ScriptAsset` payload as it appears in a `.riv` file:
    /// parse the signed-content envelope, enforce [`BytecodeTrustPolicy`]
    /// when configured, validate the Luau bytecode, and load it.
    pub fn load_script_asset_payload(&self, name: &str, payload: &[u8]) -> Result<Thread> {
        let envelope = SignedContent::parse(payload)
            .map_err(|e| Error::runtime(format!("ScriptAsset '{name}': {e}")))?;
        self.load_verified_module(name, envelope.content, envelope.signature)
    }

    pub(super) fn requires_verified_bytecode(&self) -> Result<bool> {
        Ok(matches!(
            *crate::SafeRefCell::safe_borrow(&self.trust_policy)?,
            BytecodeTrustPolicy::RequireVerified(_)
        ))
    }

    pub(super) fn verify_module_trust_policy(
        &self,
        name: &str,
        bytecode: &[u8],
        signature: Option<&[u8; crate::envelope::SIGNATURE_SIZE]>,
    ) -> Result<()> {
        let max_bytecode_bytes = self.lua.with_vm(|vm| Ok(vm.limits().max_bytecode_bytes))?;
        if bytecode.len() > max_bytecode_bytes {
            return self.track_resource_result(Err(Error::runtime(format!(
                "ScriptAsset '{name}': bytecode size {} exceeds limit {max_bytecode_bytes}",
                bytecode.len()
            ))));
        }
        let policy = crate::SafeRefCell::safe_borrow(&self.trust_policy)?.clone();
        if let BytecodeTrustPolicy::RequireVerified(verify) = policy {
            let Some(signature) = signature else {
                return Err(Error::runtime(format!(
                    "ScriptAsset '{name}': unsigned bytecode rejected by trust policy"
                )));
            };
            if !verify(signature, bytecode) {
                return Err(Error::runtime(format!(
                    "ScriptAsset '{name}': bytecode signature verification failed"
                )));
            }
        }
        Ok(())
    }

    pub(super) fn load_verified_module(
        &self,
        name: &str,
        bytecode: &[u8],
        signature: Option<&[u8; crate::envelope::SIGNATURE_SIZE]>,
    ) -> Result<Thread> {
        self.verify_module_trust_policy(name, bytecode, signature)?;
        self.load_module_after_policy(name, bytecode)
    }

    /// The registered-module cache table (stored in the Lua named registry,
    /// mirroring C++ `registeredCacheTableKey`).
    fn ensure_module_cache(&self) -> Result<Table> {
        if let Ok(cache) = self.lua.named_registry_value::<Table>(MODULE_CACHE_KEY) {
            return Ok(cache);
        }
        let cache = self.lua.create_table();
        self.lua
            .set_named_registry_value(MODULE_CACHE_KEY, &cache)?;
        Ok(cache)
    }

    /// Install Rive's custom `require`. Library dependencies are prelinked by
    /// the exporter, so runtime lookup uses the requested module name verbatim.
    fn install_require_global(&self, cache: Table) -> Result<()> {
        // Keep the cache argument in the owner signature so installation can
        // only occur after the named-registry table exists, matching
        // `checkRegisteredModules` initialization order.
        let _ = cache;
        let require = {
            let raw = self.lua.with_vm(|vm| {
                vm.create_fn("luaur-rt-c-function", require_registered_module)
                    .map_err(Error::from)
            })?;
            self.lua.wrap_vm_function(raw)
        };
        self.lua.globals().set("require", require)?;
        Ok(())
    }

    fn module_cache(&self) -> Result<Table> {
        self.reserve_parent_stack_headroom()?;
        self.ensure_module_cache()
    }

    /// The point before pushing a registry/table handle where the vendored
    /// VM re-opened headroom on its parent C frame (seam row R5). The safe
    /// VM sizes its own stacks, so there is nothing to reopen.
    fn reserve_parent_stack_headroom(&self) -> Result<()> {
        self.track_resource_result(Ok(()))
    }

    /// The module previously registered under `name`, if any.
    pub fn registered_module(&self, name: &str) -> Result<Value> {
        self.module_cache()?.raw_get(name)
    }

    /// Replace the cached `_MODULES[name]` entry with `value` (or clear it when
    /// `value` is `Value::Nil`), returning the previous value.
    pub fn set_registered_module(&self, name: &str, value: Value) -> Result<Value> {
        let cache = self.module_cache()?;
        let previous = cache.raw_get::<Value>(name)?;
        if !matches!(value, Value::Nil) {
            self.modules_admitted.set(true);
        }
        cache.raw_set(name, value)?;
        Ok(previous)
    }

    /// Execute a `ScriptAsset` payload (envelope + Luau bytecode) and cache
    /// its result under `name` so scripts can `require` it — the twin of
    /// C++ `ScriptingVM::registerModule`. Idempotent per name.
    pub fn register_module(&self, name: &str, payload: &[u8]) -> Result<Value> {
        self.install_rive_globals()?;
        self.register_module_after_init(name, payload)
    }

    /// Register a module while exposing the draw call's renderer factory to
    /// module top-level code (for example a module that constructs a `Paint`).
    pub fn register_module_with_factory(
        &self,
        name: &str,
        payload: &[u8],
        factory: &mut dyn RenderFactory,
    ) -> std::result::Result<Value, ScriptError> {
        self.install_render_factory(factory)?;
        self.register_module(name, payload)
            .map_err(|error| self.script_error(error))
    }

    fn register_module_after_init(&self, name: &str, payload: &[u8]) -> Result<Value> {
        if let value @ (Value::Table(_) | Value::Function(_)) =
            self.module_cache()?.raw_get::<Value>(name)?
        {
            if self.requires_verified_bytecode()? {
                let envelope = SignedContent::parse(payload)
                    .map_err(|error| Error::runtime(format!("ScriptAsset '{name}': {error}")))?;
                self.verify_module_trust_policy(name, envelope.content, envelope.signature)?;
            }
            return Ok(value);
        }
        let chunk = self.load_script_asset_payload(name, payload)?;
        self.reset_execution_budget();
        let result = self.execute_module(name, chunk)?;
        let result = self.cache_registered_module(name, result)?;
        let envelope = SignedContent::parse(payload)
            .map_err(|error| Error::runtime(format!("ScriptAsset '{name}': {error}")))?;
        lua_audio_processors::register_module(&self.lua, name, Arc::from(envelope.content))?;
        Ok(result)
    }

    fn cache_registered_module(&self, name: &str, result: Value) -> Result<Value> {
        let cache = self.module_cache()?;
        match &result {
            Value::Table(_) | Value::Function(_) => {}
            other => {
                return self.track_resource_result(Err(Error::runtime(format!(
                    "module '{name}' must return a table or function, got {other:?}"
                ))));
            }
        }
        // The module cache is a private plain table with no metamethods. Raw
        // insertion is therefore the exact operation we want, and it avoids the
        // old binding crate's protected Table::set trampoline needing a fourth
        // stack slot after a large candidate module graph has filled the base
        // frame.
        cache.raw_set(name, result.clone())?;
        Ok(result)
    }

    #[cfg(all(test, feature = "compiler"))]
    fn register_source_module(&self, name: &str, source: &str) -> Result<Value> {
        self.install_rive_globals()?;
        if let value @ (Value::Table(_) | Value::Function(_)) =
            self.module_cache()?.raw_get::<Value>(name)?
        {
            return Ok(value);
        }
        let function = self.load(name, source)?;
        self.reset_execution_budget();
        let result: Value = self.execute_loaded_module(name, function)?;
        self.cache_registered_module(name, result)
    }

    /// Register a batch of modules, retrying until a pass makes no progress
    /// — the spike-sized twin of C++ `ScriptingContext::performRegistration`,
    /// which retries modules whose dependencies had not registered yet.
    /// Returns the names that still failed, with their last error.
    pub fn perform_registration<'a>(
        &self,
        modules: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    ) -> Vec<(&'a str, Error)> {
        let mut pending: Vec<(&str, &[u8])> = modules.into_iter().collect();
        loop {
            let mut failures = Vec::new();
            let before = pending.len();
            for (name, payload) in pending {
                if let Err(error) = self.register_module(name, payload) {
                    failures.push((name, payload, error));
                }
            }
            if failures.is_empty() {
                return Vec::new();
            }
            if failures.len() == before {
                // No progress this pass: report what is left.
                return failures
                    .into_iter()
                    .map(|(name, _, error)| (name, error))
                    .collect();
            }
            pending = failures
                .into_iter()
                .map(|(name, payload, _)| (name, payload))
                .collect();
        }
    }

    /// Call a global function by name.
    pub fn call_global<R: FromLuaMulti>(&self, name: &str, args: impl IntoLuaMulti) -> Result<R> {
        self.reset_execution_budget();
        let function: Function = self.lua.globals().get(name)?;
        let result = function.protected_call(args);
        self.track_resource_result(result)
    }

    /// Read a global value.
    pub fn global(&self, name: &str) -> Result<Value> {
        self.lua.globals().get(name)
    }

    /// Start a bounded unit of script work controlled by an embedding host.
    pub fn begin_script_cycle(&self) {
        self.script_cycle_active.set(true);
        self.resource_limits.begin_cycle();
        self.script_safepoints.set(0);
    }

    /// Resume a host-controlled unit of script work without resetting its
    /// aggregate limits. This lets a deferred phase share the originating
    /// operation's resource cycle after its effects have been drained.
    pub fn continue_script_cycle(&self) {
        self.script_cycle_active.set(true);
    }

    /// End the embedding host's bounded unit of script work.
    pub fn end_script_cycle(&self) {
        self.script_cycle_active.set(false);
    }

    /// Machine-readable resource identity retained after terminal script
    /// exhaustion and cleared only by [`Self::begin_script_cycle`].
    pub fn terminal_resource_limit(&self) -> Option<ScriptResourceLimit> {
        self.resource_limits.terminal_limit()
    }

    /// A cloneable terminal-resource side channel for an injected host module.
    pub fn resource_guard(&self) -> ScriptResourceGuard {
        ScriptResourceGuard::new(self.resource_limits.clone())
    }

    /// Register an embedding-host module for lookup through Rive `require`.
    pub fn register_host_module(&self, name: &str, module: Table) -> Result<()> {
        self.ensure_initialized()?;
        self.ensure_module_cache()?.set(name, module)
    }

    pub fn script_instance_from_table(&self, table: Table) -> LuaScriptInstance {
        LuaScriptInstance::with_renderer_bindings(LuaScriptInstanceInit {
            table,
            view_model_frame_context: self.view_model_frame_context.clone(),
            renderer_bindings: self.renderer_bindings.clone(),
            context_view_model: Rc::new(RefCell::new(None)),
            context_present: Rc::new(Cell::new(false)),
            context: None,
            context_alive: None,
            context_missing_requested_data: Rc::new(Cell::new(false)),
            context_parent_view_models: Vec::new(),
            generator: None,
            resource_limits: self.resource_limits.clone(),
            gpu_canvas_context: None,
            execution_budget: self.execution_budget.clone(),
            script_safepoints: Some(Rc::clone(&self.script_safepoints)),
            script_cycle_active: Some(Rc::clone(&self.script_cycle_active)),
            logging: self.logging.clone(),
        })
    }

    fn track_resource_result<T>(&self, result: Result<T>) -> Result<T> {
        if let Err(error) = &result {
            self.resource_limits.observe_vm_error(error);
            self.logging.log_error(error);
        }
        result
    }

    fn ensure_initialized(&self) -> Result<()> {
        match self.initialization_error.as_deref() {
            Some(message) => Err(Error::runtime(message)),
            None => Ok(()),
        }
    }
}

/// Validate executable Luau bytecode without booting a VM or executing the
/// payload, by the rules [`ScriptVm`] applies before loading. It reads no
/// Luau flag, so it neither depends on nor perturbs a caller's compiler flag
/// profile.
pub fn validate_executable_luau_bytecode(
    bytecode: &[u8],
) -> std::result::Result<(), BytecodeValidationError> {
    validate_luau_bytecode(bytecode)
}

impl ScriptVm {
    /// The image decode registry installed in this VM, kept once found.
    fn image_decode_registry(&self) -> Option<&Rc<lua_image_decode::ImageDecodeRegistry>> {
        if self.image_decode.get().is_none() && !self.image_decode_absent.get() {
            match lua_image_decode::installed_registry(&self.lua) {
                Some(registry) => {
                    let _ = self.image_decode.set(registry);
                }
                None => self.image_decode_absent.set(true),
            }
        }
        self.image_decode.get()
    }
}

impl RuntimeScriptingVm for ScriptVm {
    fn initializes_data_global_externally(&self) -> bool {
        self.initializes_data_global_externally.get()
    }
    fn initialize_data_global(
        &self,
        models: BTreeMap<String, ScriptViewModel>,
    ) -> std::result::Result<(), ScriptError> {
        self.install_rive_globals()
            .map_err(|error| self.script_error(error))?;
        view_model::install_data_global(&self.lua, &models)
            .map_err(|error| self.script_error(error))
    }
    fn install_render_factory(
        &self,
        factory: &mut dyn RenderFactory,
    ) -> std::result::Result<(), ScriptError> {
        ScriptVm::install_render_factory(self, factory)
    }

    fn route_to_import_factory(&self, factory: &mut dyn RenderFactory) {
        self.renderer_bindings.route_to_import_factory(factory);
    }

    fn install_rive_globals(&self) -> std::result::Result<(), ScriptError> {
        ScriptVm::install_rive_globals(self).map_err(|error| self.script_error(error))
    }

    fn register_module(&self, name: &str, payload: &[u8]) -> std::result::Result<(), ScriptError> {
        ScriptVm::install_rive_globals(self).map_err(|error| self.script_error(error))?;
        ScriptVm::register_module(self, name, payload)
            .map(|_| ())
            .map_err(|error| self.script_error(error))
    }

    fn clear_cached_module(&self, name: &str) -> Option<Box<dyn std::any::Any>> {
        let value = self.set_registered_module(name, Value::Nil).ok()?;
        let processor_bytecode = lua_audio_processors::replace_module(&self.lua, name, None);
        Some(Box::new((value, processor_bytecode)))
    }

    fn restore_cached_module(&self, name: &str, previous: Box<dyn std::any::Any>) {
        if let Ok(previous) = previous.downcast::<(Value, Option<Arc<[u8]>>)>() {
            let (value, processor_bytecode) = *previous;
            let _ = self.set_registered_module(name, value);
            let _ = lua_audio_processors::replace_module(&self.lua, name, processor_bytecode);
        }
    }

    fn instantiate_script(
        &self,
        name: &str,
        payload: &[u8],
        _host: &mut dyn ScriptHost,
    ) -> std::result::Result<Box<dyn ScriptInstance>, ScriptError> {
        ScriptVm::install_rive_globals(self).map_err(|error| self.script_error(error))?;
        let chunk = self
            .load_script_asset_payload(name, payload)
            .map_err(|error| self.script_error(error))?;
        self.reset_execution_budget();
        let generator: Function = self
            .execute_module(name, chunk)
            .map_err(|error| self.script_error(error))?;
        let context_view_model = Rc::new(RefCell::new(self.default_context_view_model.clone()));
        let context_present = Rc::new(Cell::new(
            self.default_context_view_model.is_some()
                || !self.default_context_parent_view_models.is_empty(),
        ));
        let context_missing_requested_data = Rc::new(Cell::new(false));
        let context_alive = Rc::new(Cell::new(true));
        let context_parent_view_models = self.default_context_parent_view_models.clone();
        let (_gpu_canvas, gpu_canvas_context) = ImportedGpuCanvasInstance::new(
            Rc::clone(&self.gpu_canvas_shaders),
            self.renderer_bindings.clone(),
        );
        let context = view_model::create_scripted_context(
            &self.lua,
            ScriptedContext::new_with_lifetime(
                &self.lua,
                Rc::clone(&context_view_model),
                Rc::clone(&context_present),
                context_parent_view_models.clone(),
                Rc::clone(&context_missing_requested_data),
                Some(gpu_canvas_context.clone()),
                Rc::clone(&context_alive),
            ),
        )
        .map_err(|error| self.script_error(error))?;
        self.reset_execution_budget();
        let _property_owner = ScriptViewModelFrameContext::for_lua(&self.lua).enter_owner(
            context
                .borrow::<ScriptedContext>()
                .map_err(|error| self.script_error(error))?
                .listener_owner(),
        );
        let instance: Table = match self
            .track_resource_result(generator.protected_call(context.clone()))
            .map_err(|error| self.script_error(error))
        {
            Ok(instance) => instance,
            Err(error) => {
                // `ensureScriptInitialized` clears the freshly-created
                // ScriptedContext on a generator error or non-table result,
                // even when the generator captured that userdata globally
                // (`scripted_object.cpp:361-388`).
                context_alive.set(false);
                if let Ok(context) = context.borrow::<ScriptedContext>() {
                    context.failed_generator();
                }
                return Err(error);
            }
        };
        Ok(Box::new(LuaScriptInstance::with_renderer_bindings(
            LuaScriptInstanceInit {
                table: instance,
                view_model_frame_context: self.view_model_frame_context.clone(),
                renderer_bindings: self.renderer_bindings.clone(),
                context_view_model,
                context_present,
                context: Some(context),
                context_alive: Some(context_alive),
                context_missing_requested_data,
                context_parent_view_models,
                generator: Some(generator),
                resource_limits: self.resource_limits.clone(),
                gpu_canvas_context: Some(gpu_canvas_context),
                execution_budget: self.execution_budget.clone(),
                script_safepoints: Some(Rc::clone(&self.script_safepoints)),
                script_cycle_active: Some(Rc::clone(&self.script_cycle_active)),
                logging: self.logging.clone(),
            },
        )))
    }

    fn has_pending_async_work(&self) -> bool {
        if lua_audio_processors::has_pending_work(&self.lua) {
            return true;
        }
        self.image_decode_registry()
            .is_some_and(|registry| lua_image_decode::registry_has_pending_work(registry))
    }

    fn poll_async_work(&self) -> std::result::Result<bool, ScriptError> {
        let audio = lua_audio_processors::poll(&self.lua);
        let Some(registry) = self.image_decode_registry().cloned() else {
            return Ok(audio);
        };
        match lua_image_decode::poll_registry_completed(&self.lua, registry, usize::MAX) {
            Ok(settled) => Ok(settled || audio),
            Err(error) => {
                self.logging.log_error(&error);
                Err(self.script_error(error))
            }
        }
    }

    fn pending_async_work_sequence(&self) -> Option<u64> {
        self.image_decode_registry()
            .and_then(|registry| lua_image_decode::registry_pending_completion_sequence(registry))
    }

    fn poll_next_async_work(&self) -> std::result::Result<bool, ScriptError> {
        let audio = lua_audio_processors::poll(&self.lua);
        let Some(registry) = self.image_decode_registry().cloned() else {
            return Ok(audio);
        };
        match lua_image_decode::poll_registry_completed(&self.lua, registry, 1) {
            Ok(settled) => Ok(settled || audio),
            Err(error) => {
                self.logging.log_error(&error);
                Err(self.script_error(error))
            }
        }
    }

    fn register_script_assets(
        &self,
        scripts: &[ScriptAssetRegistration<'_>],
    ) -> Vec<ScriptAssetRegistrationResult> {
        native_registration::register(self, scripts)
    }

    fn instantiate_program(
        &self,
        program: &RuntimeScriptProgram,
        context_present: bool,
        context_source: Option<ScriptedContextSource>,
        view_model: Option<ScriptViewModel>,
        parent_view_models: Vec<Option<ScriptViewModel>>,
        host: &mut dyn ScriptHost,
    ) -> std::result::Result<Box<dyn ScriptInstance>, ScriptError> {
        let program = program
            .backend::<native_registration::RegisteredProtocolProgram>()
            .ok_or_else(|| ScriptError::new("script generator belongs to a different backend"))?;
        if !Rc::ptr_eq(&program.vm, &self.runtime_identity) {
            return Err(ScriptError::new(
                "script generator belongs to a different VM",
            ));
        }
        self.instantiate_registered_script_with_optional_factory_and_context(
            &program.program,
            InstantiateScriptOptions {
                factory: None,
                context_view_model_value: view_model,
                context_parent_view_models: parent_view_models,
                context_source_value: context_source,
                explicit_context_present: Some(context_present),
                host: Some(host),
                initial_size: (0.0, 0.0),
            },
        )
    }
}

impl Drop for LuaScriptInstance {
    fn drop(&mut self) {
        self.dispose_script_lifetime();
    }
}

impl LuaScriptInstance {
    #[inline(never)]
    fn set_table_bytes(
        &self,
        table: &Table,
        key_bytes: &[u8],
        value: Value,
    ) -> std::result::Result<(), ScriptError> {
        let lua = table.lua();
        let key = Value::String(lua.create_string(key_bytes));
        table
            .set(key, value)
            .map_err(|error| self.script_error(error))
    }

    #[inline(never)]
    fn set_artboard_input_bytes(
        &mut self,
        name: &[u8],
        artboard: Box<dyn ScriptArtboard>,
    ) -> std::result::Result<(), ScriptError> {
        self.reset_execution_budget();
        if self.table.is_none() {
            return Ok(());
        }
        let table = self.live_table()?;
        let lua = table.lua();
        let artboard = self
            .renderer_bindings
            .create_scripted_artboard(&lua, artboard)
            .map_err(|error| self.script_error(error))?;
        self.set_table_bytes(&table, name, Value::UserData(artboard))
    }

    #[inline(never)]
    fn set_view_model_input_bytes(
        &mut self,
        name: &[u8],
        view_model: ScriptViewModel,
    ) -> std::result::Result<(), ScriptError> {
        self.reset_execution_budget();
        if self.table.is_none() {
            return Ok(());
        }
        let table = self.live_table()?;
        let lua = table.lua();
        let view_model = create_scripted_view_model(&lua, view_model)
            .map_err(|error| self.script_error(error))?;
        self.set_table_bytes(&table, name, Value::Table(view_model))
    }

    #[inline(never)]
    fn set_image_input_bytes(
        &mut self,
        name: &[u8],
        image: Option<std::rc::Rc<dyn nux_render_api::RenderImage>>,
    ) -> std::result::Result<(), ScriptError> {
        self.reset_execution_budget();
        if self.table.is_none() {
            return Ok(());
        }
        let table = self.live_table()?;
        let lua = table.lua();
        let value = match image {
            Some(image) => Value::UserData(
                lua_image::create_scripted_image(
                    &lua,
                    lua_image::ScriptedImage::from_render_image_rc(image),
                )
                .map_err(|error| self.script_error(error))?,
            ),
            None => Value::Nil,
        };
        self.set_table_bytes(&table, name, value)
    }

    #[inline(never)]
    fn set_input_bytes(
        &mut self,
        name: &[u8],
        value: ScriptValue,
    ) -> std::result::Result<(), ScriptError> {
        let Some(table) = self.table.as_ref() else {
            self.reset_execution_budget();
            return Ok(());
        };
        let raw_table = table.raw().map_err(|error| self.script_error(error))?;
        table
            .lua()
            .with_vm(|vm| {
                self.reset_execution_budget_in_vm(vm);
                let key = vm.create_string(name).map_err(Error::from)?;
                let vm_val = script_value_to_vm(vm, &value)?;
                raw_table.set(vm, key, vm_val).map_err(Error::from)
            })
            .map_err(|error| self.script_error(error))
    }

    #[inline(never)]
    fn call_input_trigger_bytes(
        &mut self,
        name: &[u8],
        host: &mut dyn ScriptHost,
    ) -> std::result::Result<(), ScriptError> {
        self.reset_execution_budget();
        if self.table.is_none() {
            return Ok(());
        }
        let table = self.live_table()?;
        let lua = table.lua();
        let key = Value::String(lua.create_string(name));
        let value: Value = table.get(key).map_err(|error| self.script_error(error))?;
        let Value::Function(function) = value else {
            host.mark_script_update();
            return Ok(());
        };
        let _property_owner = self.enter_property_owner(&lua);
        let result = function
            .protected_call::<()>(table)
            .map_err(|error| self.script_error(error));
        if result.is_err() {
            self.abort_pending_haptics_with_stop();
        }
        // This direct-instance seam carries ScriptedObject::trigger's dirt
        // effect as well as the backend call. Missing fields above and ordinary
        // protected-call failures both dirty, matching the owner protocol.
        host.mark_script_update();
        result
    }

    #[inline(never)]
    fn lookup_script_method_field(
        &self,
        table: &Table,
        method: ScriptMethod,
    ) -> std::result::Result<Option<Function>, ScriptError> {
        let value: Value = match table
            .get_field(method.as_str())
            .map_err(|error| self.script_error(error))?
        {
            Value::Function(f) => Value::Function(f),
            _ if method == ScriptMethod::PointerCancel => table
                .get_field(ScriptMethod::PointerExit.as_str())
                .map_err(|error| self.script_error(error))?,
            _ if method == ScriptMethod::PointerScroll => table
                .get_field("pointerWheel")
                .map_err(|error| self.script_error(error))?,
            other => other,
        };
        Ok(match value {
            Value::Function(function) => Some(function),
            _ => None,
        })
    }

    #[inline(never)]
    fn finish_drawable_event(
        &mut self,
        table: Table,
        function: Function,
        argument: AnyUserData,
        hit_result: Rc<Cell<listener_invocation::ScriptedPointerHitResult>>,
        log_scroll_failure: bool,
    ) -> std::result::Result<crate::ScriptedDrawablePointerResult, ScriptError> {
        let lua = table.lua();
        let _property_owner = self.enter_property_owner(&lua);
        let call_result = function.protected_call::<Value>((table, argument));
        let mut hit = match hit_result.get() {
            listener_invocation::ScriptedPointerHitResult::None => {
                crate::ScriptedDrawablePointerHit::None
            }
            listener_invocation::ScriptedPointerHitResult::Hit => {
                crate::ScriptedDrawablePointerHit::Hit
            }
            listener_invocation::ScriptedPointerHitResult::HitOpaque => {
                crate::ScriptedDrawablePointerHit::HitOpaque
            }
        };
        match call_result {
            Ok(Value::Boolean(true)) => {
                hit = crate::ScriptedDrawablePointerHit::HitOpaque;
            }
            Ok(_) => {}
            Err(error) => {
                self.abort_pending_haptics_with_stop();
                let error = self.script_error(error);
                if error.resource_code().is_some() {
                    return Err(error);
                }
                if log_scroll_failure {
                    eprintln!("pointerScroll failed");
                }
            }
        }
        Ok(crate::ScriptedDrawablePointerResult { invoked: true, hit })
    }

    #[inline(never)]
    fn call_advance_with_args(
        &mut self,
        args: &[ScriptValue],
        host: &mut dyn ScriptHost,
    ) -> std::result::Result<bool, ScriptError> {
        self.context_mark_needs_update_requested.set(false);
        let result = match self.call_scripted_object_advance_truthy(args) {
            Ok(value) => Ok(value),
            Err(error)
                if error.resource_code().is_none() && !host.requires_atomic_script_callbacks() =>
            {
                self.abort_pending_haptics_with_stop();
                Ok(false)
            }
            Err(error) => {
                self.abort_pending_haptics_with_stop();
                Err(error)
            }
        };
        let requested = self.context_mark_needs_update_requested.replace(false);
        if requested && (result.is_ok() || !host.requires_atomic_script_callbacks()) {
            host.mark_script_update();
        }
        result
    }

    #[inline(never)]
    fn has_function_field(
        &self,
        primary: &str,
        fallback: Option<&str>,
    ) -> std::result::Result<bool, ScriptError> {
        let Some(table) = self.table.as_ref() else {
            self.reset_execution_budget();
            return Ok(false);
        };
        let raw_table = table.raw().map_err(|error| self.script_error(error))?;
        table
            .lua()
            .with_vm(|vm| {
                self.reset_execution_budget_in_vm(vm);
                let value: crate::luau::vm::Value =
                    raw_table.get_field(vm, primary).map_err(Error::from)?;
                if matches!(value, crate::luau::vm::Value::Function(_)) {
                    return Ok(true);
                }
                if let Some(fb) = fallback {
                    let fb_val: crate::luau::vm::Value =
                        raw_table.get_field(vm, fb).map_err(Error::from)?;
                    return Ok(matches!(fb_val, crate::luau::vm::Value::Function(_)));
                }
                Ok(false)
            })
            .map_err(|error| self.script_error(error))
    }
}

impl ScriptInstance for LuaScriptInstance {
    fn script_artboard_input_context_live(&self) -> bool {
        // `table` is the concrete `m_self`/live-table owner. A retained
        // generator is the Rust occurrence's resolved ScriptAsset authority.
        // The Lua state itself is owned by either value and cannot be null
        // while both guards hold.
        self.table.is_some() && self.generator.is_some()
    }

    fn set_prepared_artboard_input_core(
        &mut self,
        name: &ScriptCoreString,
        recipe: Box<dyn PreparedScriptArtboard>,
    ) -> std::result::Result<(), ScriptError> {
        self.reset_execution_budget();
        if !self.script_artboard_input_context_live() {
            return Ok(());
        }
        let table = self.live_table()?;
        let lua = table.lua();
        let artboard = recipe.construct()?;
        let artboard = self
            .renderer_bindings
            .create_scripted_artboard(&lua, artboard)
            .map_err(|error| self.script_error(error))?;
        self.set_table_bytes(&table, name.as_c_str_bytes(), Value::UserData(artboard))
    }

    fn poll_async_work(&mut self) -> std::result::Result<bool, ScriptError> {
        let Some(lua) = self
            .table
            .as_ref()
            .map(Table::lua)
            .or_else(|| self.generator.as_ref().map(Function::lua))
        else {
            return Ok(false);
        };
        lua_image_decode::poll_completed(&lua).map_err(|error| self.script_error(error))
    }

    fn set_context_view_model(
        &mut self,
        view_model: Option<ScriptViewModel>,
    ) -> std::result::Result<(), ScriptError> {
        *self
            .context_view_model
            .try_borrow_mut()
            .map_err(|_| ScriptError::new("context view model is already borrowed"))? = view_model;
        // Attaching a DataContext and resolving its main ViewModel are
        // separate states. If this value is None and init asks for it, the
        // Context marks missingRequestedData and C++ rejects that lifetime
        // (`lua_scripted_context.cpp:126-145`;
        // `scripted_object.cpp:289-303`).
        self.context_view_model_is_resolved = true;
        self.context_present.set(true);
        Ok(())
    }

    fn set_context_source(
        &mut self,
        source: Option<ScriptedContextSource>,
    ) -> std::result::Result<(), ScriptError> {
        *self
            .context_source
            .try_borrow_mut()
            .map_err(|_| ScriptError::new("context source is already borrowed"))? = source;
        Ok(())
    }

    fn set_context_view_model_chain(
        &mut self,
        view_model: Option<ScriptViewModel>,
        parents: Vec<Option<ScriptViewModel>>,
    ) -> std::result::Result<(), ScriptError> {
        *self
            .context_view_model
            .try_borrow_mut()
            .map_err(|_| ScriptError::new("context view model is already borrowed"))? = view_model;
        self.context_parent_view_models = parents.clone();
        if let Some(context) = self.context.as_ref() {
            let mut context = context
                .borrow_mut::<ScriptedContext>()
                .map_err(|error| self.script_error(error))?;
            context.set_parents(parents);
        }
        self.context_view_model_is_resolved = true;
        self.context_present.set(true);
        Ok(())
    }

    fn clear_unresolved_context_view_model(&mut self) -> std::result::Result<(), ScriptError> {
        *self
            .context_view_model
            .try_borrow_mut()
            .map_err(|_| ScriptError::new("context view model is already borrowed"))? = None;
        self.context_view_model_is_resolved = false;
        self.context_present.set(false);
        Ok(())
    }

    fn has_method(&self, method: ScriptMethod) -> std::result::Result<bool, ScriptError> {
        // ScriptingVM::hasMethod uses lua_getfield, including __index, and
        // accepts only LUA_TFUNCTION (not merely a truthy/callable value).
        let fallback = match method {
            ScriptMethod::PointerCancel => Some(ScriptMethod::PointerExit.as_str()),
            ScriptMethod::PointerScroll => Some("pointerWheel"),
            _ => None,
        };
        self.has_function_field(method.as_str(), fallback)
    }

    fn call_method(
        &mut self,
        method: ScriptMethod,
        args: &[ScriptValue],
        host: &mut dyn ScriptHost,
    ) -> std::result::Result<ScriptValue, ScriptError> {
        if method == ScriptMethod::Advance {
            return self
                .call_advance_with_args(args, host)
                .map(ScriptValue::Bool);
        }
        self.context_mark_needs_update_requested.set(false);
        let result = {
            let res = self.call_method_value(method, args).and_then(|value| {
                script_value_from_lua(value).map_err(|error| self.script_error(error))
            });
            if res.is_err() && method != ScriptMethod::Draw {
                self.abort_pending_haptics_with_stop();
            }
            res
        };
        let requested = self.context_mark_needs_update_requested.replace(false);
        if requested && (result.is_ok() || !host.requires_atomic_script_callbacks()) {
            host.mark_script_update();
        }
        result
    }

    fn call_optional_method(
        &mut self,
        method: ScriptMethod,
        args: &[ScriptValue],
        _host: &mut dyn ScriptHost,
    ) -> std::result::Result<ScriptOptionalMethodResult, ScriptError> {
        self.reset_execution_budget();
        let Some(table) = self.table.clone() else {
            return Ok(ScriptOptionalMethodResult::Missing);
        };
        let Some(function) = self.lookup_script_method_field(&table, method)? else {
            return Ok(ScriptOptionalMethodResult::Missing);
        };
        let lua = table.lua();
        let mut call_args = MultiValue::with_capacity(args.len().saturating_add(1));
        call_args.push_back(Value::Table(table));
        for arg in args {
            call_args.push_back(script_value_to_lua(&lua, arg));
        }
        let _property_owner = self.enter_property_owner(&lua);
        let returned: Value = match function
            .protected_call(call_args)
            .map_err(|error| self.script_error(error))
        {
            Ok(v) => v,
            Err(error) => {
                if method != ScriptMethod::Draw {
                    self.abort_pending_haptics_with_stop();
                }
                return Err(error);
            }
        };
        script_value_from_lua(returned)
            .map(ScriptOptionalMethodResult::Returned)
            .map_err(|error| self.script_error(error))
    }

    fn call_layout_measure(
        &mut self,
        max_w: f32,
        max_h: f32,
        _host: &mut dyn ScriptHost,
    ) -> std::result::Result<Option<(f32, f32)>, ScriptError> {
        self.reset_execution_budget();
        let Some(table) = self.table.clone() else {
            return Ok(None);
        };
        let Some(function) = self.lookup_script_method_field(&table, ScriptMethod::Measure)? else {
            return Ok(None);
        };
        let lua = table.lua();
        let mut call_args = MultiValue::with_capacity(3);
        call_args.push_back(Value::Table(table));
        call_args.push_back(Value::Number(f64::from(max_w)));
        call_args.push_back(Value::Number(f64::from(max_h)));
        let _property_owner = self.enter_property_owner(&lua);
        let returned: MultiValue = match function
            .protected_call(call_args)
            .map_err(|error| self.script_error(error))
        {
            Ok(v) => v,
            Err(error) => {
                self.abort_pending_haptics_with_stop();
                return Err(error);
            }
        };
        let mut iter = returned.into_iter();
        let Some(first) = iter.next() else {
            return Ok(None);
        };
        let sanitize = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        match first {
            Value::Vector(v) => Ok(Some((sanitize(v.x()), sanitize(v.y())))),
            Value::Number(w) => {
                let h = match iter.next() {
                    Some(Value::Number(n)) => n as f32,
                    Some(Value::Integer(i)) => i as f32,
                    _ => 0.0,
                };
                Ok(Some((sanitize(w as f32), sanitize(h))))
            }
            Value::Integer(w) => {
                let h = match iter.next() {
                    Some(Value::Number(n)) => n as f32,
                    Some(Value::Integer(i)) => i as f32,
                    _ => 0.0,
                };
                Ok(Some((sanitize(w as f32), sanitize(h))))
            }
            _ => Ok(None),
        }
    }

    fn call_interpolator(
        &mut self,
        method: ScriptInterpolatorMethod,
        args: &[f32],
        _host: &mut dyn ScriptHost,
    ) -> std::result::Result<ScriptOptionalNumberResult, ScriptError> {
        let Some(table) = self.table.as_ref() else {
            self.reset_execution_budget();
            return Ok(ScriptOptionalNumberResult::Missing);
        };
        let lua = table.lua();
        let raw_table = table
            .raw()
            .map_err(|error| self.script_error(error))?
            .clone();
        let _property_owner = self.enter_property_owner(&lua);
        let gpu_scope = self.enter_instance_gpu_scope(&lua);
        let result = lua.with_vm(|vm| {
            use crate::luau::vm::Value as VmValue;
            self.reset_execution_budget_in_vm(vm);
            let outcome = match args {
                [] => raw_table.call_method_one(vm, method.as_str(), &[]),
                [a] => raw_table.call_method_one(
                    vm,
                    method.as_str(),
                    &[VmValue::Number(f64::from(*a))],
                ),
                [a, b] => raw_table.call_method_one(
                    vm,
                    method.as_str(),
                    &[
                        VmValue::Number(f64::from(*a)),
                        VmValue::Number(f64::from(*b)),
                    ],
                ),
                [a, b, c] => raw_table.call_method_one(
                    vm,
                    method.as_str(),
                    &[
                        VmValue::Number(f64::from(*a)),
                        VmValue::Number(f64::from(*b)),
                        VmValue::Number(f64::from(*c)),
                    ],
                ),
                many => {
                    let vm_args: Vec<VmValue> = many
                        .iter()
                        .map(|v| VmValue::Number(f64::from(*v)))
                        .collect();
                    raw_table.call_method_one(vm, method.as_str(), &vm_args)
                }
            }
            .map_err(Error::from)?;
            let Some(returned) = outcome else {
                return Ok(ScriptOptionalNumberResult::Missing);
            };
            let number = match returned {
                VmValue::Number(n) => n,
                VmValue::Integer(i) => i as f64,
                other => vm
                    .coerce_number(&other)
                    .map_err(Error::from)?
                    .unwrap_or(0.0),
            } as f32;
            Ok(ScriptOptionalNumberResult::Returned(number))
        });
        exit_fast_gpu_scope(&lua, &gpu_scope);
        result.map_err(|error| self.script_error(error))
    }

    fn call_advance_truthy(
        &mut self,
        elapsed_seconds: f32,
        host: &mut dyn ScriptHost,
    ) -> std::result::Result<bool, ScriptError> {
        self.call_advance_with_args(&[ScriptValue::Number(f64::from(elapsed_seconds))], host)
    }

    fn call_method_with_factory(
        &mut self,
        method: ScriptMethod,
        args: &[ScriptValue],
        host: &mut dyn ScriptHost,
        factory: &mut dyn RenderFactory,
    ) -> std::result::Result<ScriptValue, ScriptError> {
        self.renderer_bindings
            .verify_render_context(factory)
            .map_err(|error| self.script_error(error))?;
        self.call_method(method, args, host)
    }

    fn call_listener_action(
        &mut self,
        method: ScriptListenerActionMethod,
        invocation: &ScriptListenerInvocation,
        _host: &mut dyn ScriptHost,
    ) -> std::result::Result<(), ScriptError> {
        self.reset_execution_budget();
        if self.table.is_none() {
            return Ok(());
        }
        let table = self.live_table()?;
        let function: Function = table
            .get_field(method.as_script_method().as_str())
            .map_err(|error| self.script_error(error))?;
        let lua = table.lua();
        let invocation = listener_invocation::listener_action_argument(&lua, method, invocation)
            .map_err(|error| self.script_error(error))?;
        let _property_owner = self.enter_property_owner(&lua);
        function
            .protected_call((table, invocation))
            .map_err(|error| self.script_error(error))
    }

    fn call_preferred_listener_action(
        &mut self,
        invocation: &ScriptListenerInvocation,
        _host: &mut dyn ScriptHost,
    ) -> std::result::Result<bool, ScriptError> {
        self.reset_execution_budget();
        let Some(table) = self.table.clone() else {
            return Ok(false);
        };
        let perform_action: Value = table
            .get(
                ScriptListenerActionMethod::PerformAction
                    .as_script_method()
                    .as_str(),
            )
            .map_err(|error| self.script_error(error))?;
        let (method, function) = match perform_action {
            Value::Function(function) => (ScriptListenerActionMethod::PerformAction, function),
            _ => {
                let perform: Value = table
                    .get(
                        ScriptListenerActionMethod::Perform
                            .as_script_method()
                            .as_str(),
                    )
                    .map_err(|error| self.script_error(error))?;
                let Value::Function(function) = perform else {
                    return Ok(false);
                };
                (ScriptListenerActionMethod::Perform, function)
            }
        };
        let lua = table.lua();
        let invocation = listener_invocation::listener_action_argument(&lua, method, invocation)
            .map_err(|error| self.script_error(error))?;
        let _property_owner = self.enter_property_owner(&lua);
        function
            .protected_call::<()>((table, invocation))
            .map_err(|error| self.script_error(error))?;
        Ok(true)
    }

    fn call_scripted_drawable_scroll(
        &mut self,
        pointer_id: i32,
        local_x: f32,
        local_y: f32,
        event: nux_kernels::scroll_event::ScrollEvent,
        timestamp: f32,
        _host: &mut dyn ScriptHost,
    ) -> std::result::Result<crate::ScriptedDrawablePointerResult, ScriptError> {
        self.reset_execution_budget();
        let Some(table) = self.table.clone() else {
            return Ok(crate::ScriptedDrawablePointerResult::default());
        };
        let value: Value = match table
            .get_field("pointerWheel")
            .map_err(|error| self.script_error(error))?
        {
            Value::Function(f) => Value::Function(f),
            _ => table
                .get_field("pointerScroll")
                .map_err(|error| self.script_error(error))?,
        };
        let Value::Function(function) = value else {
            return Ok(crate::ScriptedDrawablePointerResult::default());
        };
        let lua = table.lua();
        let (argument, hit_result) = lua_input::scroll_event_argument(
            &lua,
            pointer_id,
            local_x,
            local_y,
            event,
            timestamp,
            self.pointer_modifiers,
        )
        .map_err(|error| self.script_error(error))?;
        self.finish_drawable_event(table, function, argument, hit_result, true)
    }

    fn set_pointer_modifiers(&mut self, modifiers: u8) {
        self.pointer_modifiers = modifiers;
    }

    fn call_scripted_drawable_pointer(
        &mut self,
        method: ScriptMethod,
        pointer_id: i32,
        local_x: f32,
        local_y: f32,
        dx: f32,
        dy: f32,
        _host: &mut dyn ScriptHost,
    ) -> std::result::Result<crate::ScriptedDrawablePointerResult, ScriptError> {
        self.reset_execution_budget();
        let Some(table) = self.table.clone() else {
            return Ok(crate::ScriptedDrawablePointerResult::default());
        };
        let Some(function) = self.lookup_script_method_field(&table, method)? else {
            return Ok(crate::ScriptedDrawablePointerResult::default());
        };
        let lua = table.lua();
        let (argument, hit_result) = lua_input::pointer_event_argument(
            &lua,
            pointer_id,
            local_x,
            local_y,
            dx,
            dy,
            self.pointer_modifiers,
        )
        .map_err(|error| self.script_error(error))?;
        self.finish_drawable_event(table, function, argument, hit_result, false)
    }

    fn call_input_trigger(
        &mut self,
        name: &str,
        host: &mut dyn ScriptHost,
    ) -> std::result::Result<(), ScriptError> {
        self.call_input_trigger_bytes(name.as_bytes(), host)
    }

    fn call_input_trigger_core(
        &mut self,
        name: &ScriptCoreString,
        host: &mut dyn ScriptHost,
    ) -> std::result::Result<(), ScriptError> {
        self.call_input_trigger_bytes(name.as_c_str_bytes(), host)
    }

    fn call_init(&mut self, _host: &mut dyn ScriptHost) -> std::result::Result<bool, ScriptError> {
        self.call_init_with_optional_factory(None)
    }

    fn call_init_with_factory(
        &mut self,
        _host: &mut dyn ScriptHost,
        factory: &mut dyn RenderFactory,
    ) -> std::result::Result<bool, ScriptError> {
        self.call_init_with_optional_factory(Some(factory))
    }

    fn user_init_pending(&mut self) -> std::result::Result<bool, ScriptError> {
        if self.user_init_done {
            return Ok(false);
        }
        if self.table.is_none() {
            // C++ has already set `m_self = 0`; the retained ScriptAsset
            // generator makes this occurrence pending for recreation at the
            // next explicit initialization boundary.
            return Ok(self.init_retry_requires_recreation);
        }
        // This is only the occurrence's lifecycle bit. Looking up `init`
        // here and again in `call_init` would observe a metatable twice,
        // unlike pinned `tryLuaUserInit` (`scripted_object.cpp:259-278`).
        Ok(true)
    }

    fn script_lifetime_valid(&self) -> bool {
        self.table.is_some()
    }

    fn invalidate_for_init_retry(&mut self) {
        self.user_init_done = false;
        self.init_retry_requires_recreation = self.generator.is_some();
        self.dispose_script_lifetime();
    }

    fn prepare_init_retry(&mut self) -> std::result::Result<(), ScriptError> {
        self.prepare_init_retry_with_optional_factory(None)
    }

    fn prepare_init_retry_with_factory(
        &mut self,
        factory: &mut dyn RenderFactory,
    ) -> std::result::Result<(), ScriptError> {
        self.prepare_init_retry_with_optional_factory(Some(factory))
    }

    fn call_path_effect_update(
        &mut self,
        source: nux_render_api::RawPath,
        node: crate::ScriptNode,
        _host: &mut dyn ScriptHost,
    ) -> std::result::Result<Option<nux_render_api::RawPath>, ScriptError> {
        self.reset_execution_budget();
        if self.table.is_none() {
            // ScriptedPathEffect rewinds its retained output before checking
            // for a live Lua state. A missing state therefore exposes an
            // rejected result, not the input path.
            return Ok(None);
        }
        let table = self.live_table()?;
        renderer::call_path_effect_update(
            &table,
            source,
            node,
            Some(self.property_listener_owner.clone()),
        )
        .map_err(|error| self.script_error(error))
    }

    fn call_draw(
        &mut self,
        factory: &mut dyn RenderFactory,
        renderer: &mut dyn Renderer,
        _host: &mut dyn ScriptHost,
    ) -> std::result::Result<(), ScriptError> {
        if self.table.is_none() {
            return Ok(());
        }
        let table = self.live_table()?;
        self.reset_execution_budget();
        match self.renderer_bindings.call_draw(
            &table,
            factory,
            renderer,
            Some(self.property_listener_owner.clone()),
        ) {
            Ok(()) => Ok(()),
            Err(error) => {
                let error = self.script_error(error);
                if error.resource_code().is_some() {
                    Err(error)
                } else {
                    // C++ contains an ordinary protected-call failure and
                    // continues after balancing ScriptedRenderer.
                    Ok(())
                }
            }
        }
    }

    fn transition_manages_to(&self) -> bool {
        let Some(table) = &self.table else {
            return true;
        };
        match table.get::<Value>("managesTo") {
            Ok(Value::Boolean(false)) => false,
            Ok(_) => true,
            Err(error) => {
                self.script_error(error);
                true
            }
        }
    }

    fn call_data_converter(
        &mut self,
        method: ScriptDataConverterMethod,
        value: ScriptValue,
    ) -> std::result::Result<ScriptValue, ScriptError> {
        let fallback = value.clone();
        Ok(self
            .call_data_converter_once(method, value)?
            .unwrap_or(fallback))
    }

    fn call_data_converter_if_present(
        &mut self,
        method: ScriptDataConverterMethod,
        value: ScriptValue,
    ) -> std::result::Result<Option<ScriptValue>, ScriptError> {
        self.call_data_converter_once(method, value)
    }

    fn call_optional_data_converter(
        &mut self,
        method: ScriptDataConverterMethod,
        value: Option<ScriptValue>,
    ) -> std::result::Result<ScriptDataConverterOptionalCall, ScriptError> {
        self.call_optional_data_converter_once(method, value)
    }

    fn has_data_converter_method(
        &self,
        method: ScriptDataConverterMethod,
    ) -> std::result::Result<bool, ScriptError> {
        self.has_function_field(method.as_str(), None)
    }

    fn get_input(&self, name: &str) -> std::result::Result<ScriptValue, ScriptError> {
        let Some(table) = self.table.as_ref() else {
            self.reset_execution_budget();
            return Ok(ScriptValue::Nil);
        };
        let raw_table = table.raw().map_err(|error| self.script_error(error))?;
        table
            .lua()
            .with_vm(|vm| {
                self.reset_execution_budget_in_vm(vm);
                let value: crate::luau::vm::Value =
                    raw_table.get_field(vm, name).map_err(Error::from)?;
                script_value_from_vm(vm, &value)
            })
            .map_err(|error| self.script_error(error))
    }

    fn set_input(
        &mut self,
        name: &str,
        value: ScriptValue,
    ) -> std::result::Result<(), ScriptError> {
        self.set_input_bytes(name.as_bytes(), value)
    }

    fn set_input_core(
        &mut self,
        name: &ScriptCoreString,
        value: ScriptValue,
    ) -> std::result::Result<(), ScriptError> {
        self.set_input_bytes(name.as_c_str_bytes(), value)
    }

    fn set_artboard_input(
        &mut self,
        name: &str,
        artboard: Box<dyn ScriptArtboard>,
    ) -> std::result::Result<(), ScriptError> {
        self.set_artboard_input_bytes(name.as_bytes(), artboard)
    }

    fn set_artboard_input_core(
        &mut self,
        name: &ScriptCoreString,
        artboard: Box<dyn ScriptArtboard>,
    ) -> std::result::Result<(), ScriptError> {
        self.set_artboard_input_bytes(name.as_c_str_bytes(), artboard)
    }

    fn set_view_model_input(
        &mut self,
        name: &str,
        view_model: ScriptViewModel,
    ) -> std::result::Result<(), ScriptError> {
        self.set_view_model_input_bytes(name.as_bytes(), view_model)
    }

    fn set_view_model_input_core(
        &mut self,
        name: &ScriptCoreString,
        view_model: ScriptViewModel,
    ) -> std::result::Result<(), ScriptError> {
        self.set_view_model_input_bytes(name.as_c_str_bytes(), view_model)
    }

    fn set_image_input(
        &mut self,
        name: &str,
        image: Option<std::rc::Rc<dyn nux_render_api::RenderImage>>,
    ) -> std::result::Result<(), ScriptError> {
        self.set_image_input_bytes(name.as_bytes(), image)
    }

    fn set_image_input_core(
        &mut self,
        name: &ScriptCoreString,
        image: Option<std::rc::Rc<dyn nux_render_api::RenderImage>>,
    ) -> std::result::Result<(), ScriptError> {
        self.set_image_input_bytes(name.as_c_str_bytes(), image)
    }

    fn set_video_controller(
        &mut self,
        name: &str,
        video: Option<Rc<dyn crate::ScriptVideoController>>,
    ) -> std::result::Result<(), ScriptError> {
        self.reset_execution_budget();
        if self.table.is_none() {
            return Ok(());
        }
        let table = self.live_table()?;
        let lua = table.lua();
        let alive = self
            .context_alive
            .clone()
            .unwrap_or_else(|| Rc::new(Cell::new(true)));
        let value = match video {
            Some(controller) => Value::UserData(
                lua_video::create_video_controller_userdata(
                    &lua,
                    lua_video::ScriptVideoControllerUserData::new(
                        controller,
                        alive,
                        Rc::clone(&self.context_mark_needs_update_requested),
                    ),
                )
                .map_err(|error| self.script_error(error))?,
            ),
            None => Value::Nil,
        };
        self.set_table_bytes(&table, name.as_bytes(), value)
    }

    fn drain_emitted_events(&mut self) -> Vec<(String, ScriptValue)> {
        self.context_emitted_events
            .try_borrow_mut()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    fn drain_haptic_requests(&mut self) -> Vec<crate::ScriptHapticRequest> {
        self.context_pending_haptics
            .try_borrow_mut()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    fn take_callback_faulted(&mut self) -> bool {
        self.callback_faulted.replace(false)
    }

    fn take_cursor_override(&mut self) -> Option<Option<String>> {
        self.context_pending_cursor
            .try_borrow_mut()
            .ok()
            .and_then(|mut slot| slot.take())
    }

    fn set_context_size(&mut self, width: f32, height: f32) {
        self.context_logical_size.set((width, height));
    }
}

fn tracked_script_error(
    error: Error,
    resource_limits: &resource_limits::ResourceLimitTracker,
) -> ScriptError {
    resource_limits.observe_vm_error(&error);
    match resource_limits.terminal_limit() {
        Some(limit) => ScriptError::with_resource_code(error.to_string(), limit.code()),
        None => ScriptError::new(error.to_string()),
    }
}

fn script_value_to_vm(
    vm: &mut crate::luau::vm::Vm,
    value: &ScriptValue,
) -> Result<crate::luau::vm::Value> {
    use crate::luau::vm::Value as VmValue;
    Ok(match value {
        ScriptValue::Nil => VmValue::Nil,
        ScriptValue::Bool(value) => VmValue::Boolean(*value),
        ScriptValue::Number(value) => VmValue::Number(*value),
        ScriptValue::String(value) => {
            VmValue::String(vm.create_string(value.as_bytes()).map_err(Error::from)?)
        }
        ScriptValue::CoreString(value) => VmValue::String(
            vm.create_string(value.as_c_str_bytes())
                .map_err(Error::from)?,
        ),
        ScriptValue::Color(value) => VmValue::Number(f64::from(*value)),
        ScriptValue::Vec2 { x, y } => VmValue::Vector([*x, *y, 0.0]),
        ScriptValue::Vec3 { x, y, z } => VmValue::Vector([*x, *y, *z]),
    })
}

fn script_value_from_vm(
    vm: &crate::luau::vm::Vm,
    value: &crate::luau::vm::Value,
) -> Result<ScriptValue> {
    use crate::luau::vm::Value as VmValue;
    Ok(match value {
        VmValue::Nil => ScriptValue::Nil,
        VmValue::Boolean(value) => ScriptValue::Bool(*value),
        VmValue::Integer(value) => ScriptValue::Number(*value as f64),
        VmValue::Number(value) => ScriptValue::Number(*value),
        VmValue::String(value) => value
            .with_bytes(vm, |bytes| match std::str::from_utf8(bytes) {
                Ok(text) => ScriptValue::String(text.to_owned()),
                Err(_) => ScriptValue::CoreString(ScriptCoreString::from_bytes(bytes.to_vec())),
            })
            .map_err(Error::from)?,
        VmValue::Vector([x, y, z]) => ScriptValue::Vec3 {
            x: *x,
            y: *y,
            z: *z,
        },
        other => {
            return Err(Error::runtime(format!(
                "cannot convert Lua {} to runtime ScriptValue",
                other.type_name()
            )));
        }
    })
}

fn script_value_to_lua(lua: &Lua, value: &ScriptValue) -> Value {
    match value {
        ScriptValue::Nil => Value::Nil,
        ScriptValue::Bool(value) => Value::Boolean(*value),
        ScriptValue::Number(value) => Value::Number(*value),
        ScriptValue::String(value) => Value::String(lua.create_string(value)),
        ScriptValue::CoreString(value) => Value::String(lua.create_string(value.as_c_str_bytes())),
        ScriptValue::Color(value) => Value::Integer(i64::from(*value)),
        ScriptValue::Vec2 { x, y } => Value::Vector(LuaVector::new(*x, *y, 0.0)),
        ScriptValue::Vec3 { x, y, z } => Value::Vector(LuaVector::new(*x, *y, *z)),
    }
}

fn script_value_from_lua(value: Value) -> Result<ScriptValue> {
    Ok(match value {
        Value::Nil => ScriptValue::Nil,
        Value::Boolean(value) => ScriptValue::Bool(value),
        Value::Integer(value) => ScriptValue::Number(value as f64),
        Value::Number(value) => ScriptValue::Number(value),
        Value::String(value) => match value.to_str() {
            Ok(value) => ScriptValue::String(value),
            Err(_) => {
                ScriptValue::CoreString(ScriptCoreString::from_bytes(value.as_bytes().to_vec()))
            }
        },
        Value::Vector(value) => ScriptValue::Vec3 {
            x: value.x(),
            y: value.y(),
            z: value.z(),
        },
        other => {
            return Err(Error::runtime(format!(
                "cannot convert Lua {} to runtime ScriptValue",
                other.type_name()
            )));
        }
    })
}

#[cfg(all(test, feature = "compiler"))]
mod context_init_tests {
    use super::*;
    use nux_render_api::{NullFactory, PersistentFactory};
    use crate::NoopScriptHost;

    #[derive(Debug)]
    struct TruthyUserData;

    #[test]
    fn has_method_checks_field_function_type_including_index_lookup() {
        let lua = Lua::new();
        let table: Table = lua
            .load(
                r#"return setmetatable({
                    pointerDown = function() error("lookup must not call handler") end,
                    pointerMove = true,
                    pointerUp = setmetatable({}, {__call = function() end}),
                }, {__index = {pointerExit = function() end}})"#,
            )
            .eval()
            .unwrap();
        let instance = LuaScriptInstance::new(table);
        assert!(instance.has_method(ScriptMethod::PointerDown).unwrap());
        assert!(!instance.has_method(ScriptMethod::PointerMove).unwrap());
        assert!(!instance.has_method(ScriptMethod::PointerUp).unwrap());
        assert!(instance.has_method(ScriptMethod::PointerExit).unwrap());
        assert!(!instance.has_method(ScriptMethod::Advance).unwrap());

        let wheel_only: Table = lua
            .load("return { pointerWheel = function() return true end }")
            .eval()
            .unwrap();
        let wheel_instance = LuaScriptInstance::new(wheel_only);
        assert!(
            wheel_instance
                .has_method(ScriptMethod::PointerScroll)
                .unwrap(),
            "pointerWheel alias must satisfy ScriptMethod::PointerScroll discovery"
        );

        let failing: Table = lua
            .load("return setmetatable({}, {__index = function() error('lookup failed') end})")
            .eval()
            .unwrap();
        assert!(
            LuaScriptInstance::new(failing)
                .has_method(ScriptMethod::PointerDown)
                .unwrap_err()
                .to_string()
                .contains("lookup failed")
        );
    }

    #[test]
    fn fast_script_instance_callbacks_inputs_and_converters() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let src = r#"
            return function()
                local backing = { count = 0 }
                return setmetatable({
                    advance = function(self, dt)
                        backing.count += 1
                        if dt < 0 then
                            return false
                        end
                        return dt > 0 and {} or nil
                    end,
                    transform = function(self, f)
                        return f * f
                    end,
                    convert = function(self, input)
                        if input:isNumber() then
                            local out = DataValue.number()
                            out.value = input.value * 3
                            return out
                        end
                        return input
                    end,
                }, {
                    __index = function(_, k)
                        if k == "col_ok" then
                            return type(backing.col) == "number"
                                and backing.col == Color.rgb(0x11, 0x22, 0x33)
                        end
                        return backing[k]
                    end,
                    __newindex = function(_, k, v)
                        backing[k] = v
                    end,
                })
            end
            "#;
        let generator: Function = vm.lua.load(src).eval().unwrap();
        let prog = ScriptProgram { generator };
        let mut inst = vm.instantiate_registered_script(&prog).unwrap();
        let mut host = NoopScriptHost;

        // Advance fast path: truthy table, falsy false, falsy nil.
        assert!(inst.call_advance_truthy(0.16, &mut host).unwrap());
        assert!(!inst.call_advance_truthy(-1.0, &mut host).unwrap());
        assert!(!inst.call_advance_truthy(0.0, &mut host).unwrap());

        // Interpolator fast path.
        let t = inst
            .call_interpolator(ScriptInterpolatorMethod::Transform, &[0.5], &mut host)
            .unwrap();
        match t {
            ScriptOptionalNumberResult::Returned(v) => {
                assert!((v - 0.25).abs() < 1e-6, "expected 0.25, got {v}");
            }
            other => panic!("expected Returned(0.25), got {other:?}"),
        }

        // Data converter fast path: present convert + missing reverseConvert + unsupported input.
        assert!(
            inst.has_data_converter_method(ScriptDataConverterMethod::Convert)
                .unwrap()
        );
        assert!(
            !inst
                .has_data_converter_method(ScriptDataConverterMethod::ReverseConvert)
                .unwrap()
        );
        let conv = inst
            .call_optional_data_converter(
                ScriptDataConverterMethod::Convert,
                Some(ScriptValue::Number(4.0)),
            )
            .unwrap();
        assert_eq!(
            conv,
            ScriptDataConverterOptionalCall::Returned(ScriptValue::Number(12.0))
        );
        let missing_conv = inst
            .call_optional_data_converter(
                ScriptDataConverterMethod::ReverseConvert,
                Some(ScriptValue::Number(4.0)),
            )
            .unwrap();
        assert_eq!(missing_conv, ScriptDataConverterOptionalCall::Missing);
        let unsupported = inst
            .call_optional_data_converter(ScriptDataConverterMethod::Convert, None)
            .unwrap();
        assert_eq!(
            unsupported,
            ScriptDataConverterOptionalCall::UnsupportedInput
        );

        // get_input / set_input fast paths honor __index / __newindex metamethods.
        assert_eq!(inst.get_input("count").unwrap(), ScriptValue::Number(3.0));
        inst.set_input("tag", ScriptValue::String("ok".to_owned()))
            .unwrap();
        assert_eq!(
            inst.get_input("tag").unwrap(),
            ScriptValue::String("ok".to_owned())
        );
        inst.set_input(
            "raw",
            ScriptValue::CoreString(ScriptCoreString::from_bytes(vec![0xff, 0xfe])),
        )
        .unwrap();
        assert_eq!(
            inst.get_input("raw").unwrap(),
            ScriptValue::CoreString(ScriptCoreString::from_bytes(vec![0xff, 0xfe]))
        );
        inst.set_input(
            "pos",
            ScriptValue::Vec3 {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            },
        )
        .unwrap();
        assert_eq!(
            inst.get_input("pos").unwrap(),
            ScriptValue::Vec3 {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            }
        );

        // Packed Color inputs must remain Luau numbers (matching Color.rgb literals).
        let packed = 0xff11_2233u32;
        inst.set_input("col", ScriptValue::Color(packed)).unwrap();
        assert_eq!(
            inst.get_input("col").unwrap(),
            ScriptValue::Number(f64::from(packed))
        );
        assert_eq!(
            inst.get_input("col_ok").unwrap(),
            ScriptValue::Bool(true),
            "ScriptValue::Color must be stored as a Luau number matching Color.rgb"
        );

        // Standalone LuaScriptInstance::new picks up a later-installed ScriptViewModelFrameContext.
        let bare_lua = Lua::new();
        let bare_table: Table = bare_lua
            .load("return { advance = function() return true end }")
            .eval()
            .unwrap();
        let mut bare_inst = LuaScriptInstance::new(bare_table);
        let late_ctx = ScriptViewModelFrameContext::default();
        bare_lua.set_app_data(late_ctx.clone());
        assert!(bare_inst.call_advance_truthy(0.016, &mut host).unwrap());
    }

    #[derive(Debug)]
    struct FailingPreparedArtboard {
        constructions: Rc<Cell<usize>>,
    }

    impl PreparedScriptArtboard for FailingPreparedArtboard {
        fn construct(self: Box<Self>) -> std::result::Result<Box<dyn ScriptArtboard>, ScriptError> {
            self.constructions.set(self.constructions.get() + 1);
            Err(ScriptError::new("Artboard construction must stay guarded"))
        }
    }

    #[test]
    fn artboard_setter_checks_script_asset_before_running_prepared_constructor() {
        let lua = Lua::new();
        let table = lua.create_table();
        let mut instance = LuaScriptInstance::new(table);
        let constructions = Rc::new(Cell::new(0));

        instance
            .set_prepared_artboard_input_core(
                &ScriptCoreString::from("panel"),
                Box::new(FailingPreparedArtboard {
                    constructions: Rc::clone(&constructions),
                }),
            )
            .expect("a live table without ScriptAsset authority is inert");
        assert_eq!(constructions.get(), 0);
    }

    #[test]
    fn compile_time_atom_table_resolves_every_upstream_name_and_exact_id() {
        assert!(RIVE_LUA_ATOMS.len() < RIVE_LUA_ATOM_SLOT_COUNT);
        for &(name, atom) in RIVE_LUA_ATOMS {
            assert_eq!(
                find_rive_lua_atom(name),
                atom,
                "{}",
                String::from_utf8_lossy(name)
            );
        }
        assert_eq!(find_rive_lua_atom(b"unknownRiveAtom"), -1);
        assert_eq!(find_rive_lua_atom(b"length\0suffix"), -1);
        assert_eq!(find_rive_lua_atom(b"globalViewModel"), 136);
        assert_eq!(find_rive_lua_atom(b"globalViewModelNames"), 137);
        assert_eq!(find_rive_lua_atom(b"intentAxis"), 274);
        assert_eq!(find_rive_lua_atom(b"drawImageMeshInstanced"), 62);
        assert_eq!(find_rive_lua_atom(b"set"), 218);
        assert_eq!(
            find_rive_lua_atom(&vec![b'x'; RIVE_LUA_MAX_ATOM_NAME_LENGTH + 1]),
            -1
        );
    }

    #[test]
    fn converter_advance_uses_native_lua_truthiness_for_every_value_kind() {
        let lua = Lua::new();
        let table = lua.create_table();
        let mut instance = LuaScriptInstance::new(table.clone());
        let mut host = NoopScriptHost;

        for (label, source) in [
            ("table", "return function() return {} end"),
            ("function", "return function() return function() end end"),
            (
                "thread",
                "return function() return coroutine.create(function() end) end",
            ),
        ] {
            let advance: Function = lua.load(source).eval().expect(label);
            table.set("advance", advance).expect(label);
            assert!(
                instance.call_advance_truthy(0.25, &mut host).expect(label),
                "{label} is truthy in Luau"
            );
        }

        let userdata = lua
            .create_tagged_userdata(TruthyUserData, 0)
            .expect("truthy userdata");
        let advance = lua
            .create_function(move |_, (_self, _seconds): (Table, f64)| Ok(userdata.clone()))
            .expect("userdata-returning advance");
        table.set("advance", advance).expect("userdata advance");
        assert!(
            instance
                .call_advance_truthy(0.25, &mut host)
                .expect("userdata"),
            "userdata is truthy in Luau"
        );

        for (label, source) in [
            ("nil", "return function() return nil end"),
            ("false", "return function() return false end"),
        ] {
            let advance: Function = lua.load(source).eval().expect(label);
            table.set("advance", advance).expect(label);
            assert!(
                !instance.call_advance_truthy(0.25, &mut host).expect(label),
                "{label} is the false side of Lua truthiness"
            );
        }
    }

    #[test]
    fn scripted_object_advance_preserves_native_truthiness_and_consumes_ordinary_failures() {
        let lua = Lua::new();
        let table = lua.create_table();
        let mut instance = LuaScriptInstance::new(table.clone());
        let mut host = NoopScriptHost;

        for (label, source, expected) in [
            ("table", "return function() return {} end", true),
            ("nil", "return function() return nil end", false),
            (
                "error",
                "return function() error('advance failed') end",
                false,
            ),
        ] {
            let advance: Function = lua.load(source).eval().expect(label);
            table.set("advance", advance).expect(label);
            assert_eq!(
                instance
                    .call_method(
                        ScriptMethod::Advance,
                        &[ScriptValue::Number(0.25)],
                        &mut host,
                    )
                    .expect(label),
                ScriptValue::Bool(expected),
                "ScriptedObject::scriptAdvance applies Lua truthiness and turns an ordinary protected-call failure into false"
            );
        }

        table.set("advance", 17).expect("non-function advance");
        assert_eq!(
            instance
                .call_method(
                    ScriptMethod::Advance,
                    &[ScriptValue::Number(0.25)],
                    &mut host,
                )
                .expect("non-function advance"),
            ScriptValue::Bool(false)
        );
    }

    #[test]
    fn optional_callbacks_lookup_each_lua_field_once_before_invocation() {
        let lua = Lua::new();
        let (table, lookups): (Table, Table) = lua
            .load(
                r#"
                    local lookups = {}
                    local instance = {}
                    setmetatable(instance, {
                        __index = function(_self, key)
                            lookups[key] = (lookups[key] or 0) + 1
                            if key == "init" then
                                return function(_self, _context) return true end
                            elseif key == "convert" or key == "reverseConvert" then
                                return function(_self, value) return value end
                            elseif key == "advance" then
                                return function(_self, _seconds) return true end
                            elseif key == "performAction" then
                                return function(_self, _invocation) end
                            elseif key == "gamepadConnected" then
                                return function(_self, _event) end
                            end
                            return nil
                        end,
                    })
                    return instance, lookups
                "#,
            )
            .eval()
            .expect("build one-lookup scripted object");
        let mut instance = LuaScriptInstance::new(table);
        let mut host = NoopScriptHost;

        assert!(instance.user_init_pending().expect("init lifecycle bit"));
        assert_eq!(lookups.get::<i64>("init").unwrap_or(0), 0);
        assert!(instance.call_init(&mut host).expect("single init lookup"));
        assert_eq!(
            instance
                .call_data_converter_if_present(
                    ScriptDataConverterMethod::Convert,
                    ScriptValue::Number(3.0),
                )
                .expect("single convert lookup"),
            Some(ScriptValue::Number(3.0))
        );
        assert_eq!(
            instance
                .call_data_converter_if_present(
                    ScriptDataConverterMethod::ReverseConvert,
                    ScriptValue::Number(4.0),
                )
                .expect("single reverse lookup"),
            Some(ScriptValue::Number(4.0))
        );
        assert!(
            instance
                .call_advance_truthy(0.25, &mut host)
                .expect("single advance lookup")
        );
        assert!(
            instance
                .call_preferred_listener_action(&ScriptListenerInvocation::default(), &mut host)
                .expect("single performAction lookup")
        );
        for key in [
            "init",
            "convert",
            "reverseConvert",
            "advance",
            "performAction",
        ] {
            assert_eq!(
                lookups.get::<i64>(key).unwrap_or(0),
                1,
                "pinned C++ resolves {key} once and invokes that exact value"
            );
        }

        let (fallback, fallback_lookups): (Table, Table) = lua
            .load(
                r#"
                    local lookups = {}
                    local instance = {}
                    setmetatable(instance, {
                        __index = function(_self, key)
                            lookups[key] = (lookups[key] or 0) + 1
                            if key == "performAction" then
                                return 17
                            elseif key == "perform" then
                                return function(_self, _pointer) end
                            end
                            return nil
                        end,
                    })
                    return instance, lookups
                "#,
            )
            .eval()
            .expect("build one-lookup legacy listener");
        let mut fallback = LuaScriptInstance::new(fallback);
        assert!(
            fallback
                .call_preferred_listener_action(&ScriptListenerInvocation::default(), &mut host)
                .expect("single legacy fallback lookup")
        );
        assert_eq!(fallback_lookups.get::<i64>("performAction").unwrap_or(0), 1);
        assert_eq!(fallback_lookups.get::<i64>("perform").unwrap_or(0), 1);
    }

    #[test]
    fn optional_converter_lookup_and_call_are_one_atomic_operation() {
        let lua = Lua::new();
        let (table, lookups, calls): (Table, Table, Table) = lua
            .load(
                r#"
                    local lookups = {}
                    local calls = {}
                    local instance = {}
                    setmetatable(instance, {
                        __index = function(_self, key)
                            lookups[key] = (lookups[key] or 0) + 1
                            if lookups[key] ~= 1 then
                                return nil
                            end
                            if key == "convert" or key == "reverseConvert" then
                                return function(_self, value)
                                    calls[key] = (calls[key] or 0) + 1
                                    return value
                                end
                            end
                            return nil
                        end,
                    })
                    return instance, lookups, calls
                "#,
            )
            .eval()
            .expect("build alternating converter lookup");
        let mut instance = LuaScriptInstance::new(table);

        for method in [
            ScriptDataConverterMethod::Convert,
            ScriptDataConverterMethod::ReverseConvert,
        ] {
            assert_eq!(
                instance
                    .call_optional_data_converter(method, Some(ScriptValue::Number(3.0)))
                    .expect("atomic optional converter call"),
                ScriptDataConverterOptionalCall::Returned(ScriptValue::Number(3.0))
            );
            assert_eq!(lookups.get::<i64>(method.as_str()).unwrap_or(0), 1);
            assert_eq!(calls.get::<i64>(method.as_str()).unwrap_or(0), 1);
        }

        lookups.set("convert", 0).expect("reset lookup count");
        calls.set("convert", 0).expect("reset call count");
        assert_eq!(
            instance
                .call_optional_data_converter(ScriptDataConverterMethod::Convert, None)
                .expect("unsupported input still resolves once"),
            ScriptDataConverterOptionalCall::UnsupportedInput
        );
        assert_eq!(lookups.get::<i64>("convert").unwrap_or(0), 1);
        assert_eq!(
            calls.get::<i64>("convert").unwrap_or(0),
            0,
            "C++ resolves the function but does not call it when pushDataValue fails"
        );
    }

    #[test]
    fn protected_converter_error_does_not_fail_host_commit_and_next_edit_recovers() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let host = crate::host_commands::HostCommandHost::install(
            &vm,
            "bridge",
            crate::host_commands::HostCommandLimits::default(),
        )
        .unwrap();
        let table: Table = vm
            .lua()
            .load(
                r#"
            return { reverseConvert = function(self, value)
                if value.value == "bad" then error("Enter minutes:seconds") end
                return value
            end }
        "#,
            )
            .eval()
            .unwrap();
        let mut instance = vm.script_instance_from_table(table);
        vm.begin_script_cycle();
        let checkpoint = host.begin_cycle();
        let method = ScriptDataConverterMethod::ReverseConvert;
        assert!(
            instance
                .call_optional_data_converter(method, Some(ScriptValue::String("bad".into())))
                .is_err()
        );
        assert_eq!(
            host.callback_failure(),
            None,
            "C++ consumes converter errors inside applyConversion"
        );
        assert!(
            vm.resource_guard()
                .callback_failure()
                .unwrap()
                .contains("Enter minutes:seconds"),
            "recoverable errors still reach editor diagnostics"
        );
        assert_eq!(
            instance
                .call_optional_data_converter(method, Some(ScriptValue::String("1:30".into())))
                .unwrap(),
            ScriptDataConverterOptionalCall::Returned(ScriptValue::String("1:30".into())),
        );
        assert!(host.drain(checkpoint).is_empty());
        vm.end_script_cycle();
    }

    #[test]
    fn failed_converter_with_host_effects_still_rejects_the_transaction() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let host = crate::host_commands::HostCommandHost::install(
            &vm,
            "bridge",
            crate::host_commands::HostCommandLimits::default(),
        )
        .unwrap();
        let table: Table = vm
            .lua()
            .load(
                r#"
            local bridge = require("bridge")
            return { reverseConvert = function(self, value)
                bridge.command("partial", { escaped = false })
                error("failed conversion after effect")
            end }
        "#,
            )
            .eval()
            .unwrap();
        let mut instance = vm.script_instance_from_table(table);
        vm.begin_script_cycle();
        let checkpoint = host.begin_cycle();
        assert!(
            instance
                .call_optional_data_converter(
                    ScriptDataConverterMethod::ReverseConvert,
                    Some(ScriptValue::String("bad".into())),
                )
                .is_err()
        );
        assert!(
            host.callback_failure()
                .unwrap()
                .contains("failed conversion after effect")
        );
        host.rollback_cycle(checkpoint);
        assert!(host.drain_effects().is_empty());
        vm.end_script_cycle();
    }

    #[test]
    fn converter_error_outside_cycle_snapshots_host_commands_after_budget_reset() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let host = crate::host_commands::HostCommandHost::install(
            &vm,
            "bridge",
            crate::host_commands::HostCommandLimits::default(),
        )
        .unwrap();
        let table: Table = vm
            .lua()
            .load(
                r#"
            local bridge = require("bridge")
            return {
                advance = function(self)
                    bridge.command("prior", { ok = true })
                    return true
                end,
                convert = function(self, value)
                    error("pure conversion failure")
                end,
                reverseConvert = function(self, value)
                    bridge.command("partial", { escaped = false })
                    error("failed conversion after effect")
                end,
            }
        "#,
            )
            .eval()
            .unwrap();
        let mut instance = vm.script_instance_from_table(table);
        let mut script_host = NoopScriptHost;
        let _checkpoint = host.begin_cycle();

        // Prior call outside an explicit script cycle emits 1 command.
        assert!(
            instance
                .call_advance_truthy(0.016, &mut script_host)
                .unwrap()
        );
        let _ = host.drain_effects();

        // A failing converter with 0 effects must NOT escalate to callback_failure.
        assert!(
            instance
                .call_optional_data_converter(
                    ScriptDataConverterMethod::Convert,
                    Some(ScriptValue::String("bad".into())),
                )
                .is_err()
        );
        assert_eq!(
            host.callback_failure(),
            None,
            "pure converter error after a prior command must not escalate after budget reset"
        );

        // Repeat prior command (count == 1), then run a failing converter emitting 1 command.
        let _checkpoint2 = host.begin_cycle();
        assert!(
            instance
                .call_advance_truthy(0.016, &mut script_host)
                .unwrap()
        );
        assert!(
            instance
                .call_optional_data_converter(
                    ScriptDataConverterMethod::ReverseConvert,
                    Some(ScriptValue::String("bad".into())),
                )
                .is_err()
        );
        assert!(
            host.callback_failure()
                .expect("failing converter with an effect must escalate even when count matches prior cycle")
                .contains("failed conversion after effect")
        );
        let _ = host.drain_effects();
    }

    #[test]
    fn missing_or_non_function_converter_advance_is_not_callable() {
        for (label, non_function) in [("missing", None), ("number", Some(17_i64))] {
            let lua = Lua::new();
            let table = lua.create_table();
            if let Some(non_function) = non_function {
                table.set("advance", non_function).expect(label);
            }
            let instance = LuaScriptInstance::new(table);
            assert!(
                !instance.has_method(ScriptMethod::Advance).expect(label),
                "{label} advance must stay inert when the authored method bit is enabled"
            );
        }
    }

    #[test]
    fn missing_or_non_function_init_latches_complete_without_blocking_dispatch() {
        for (label, initial_init) in [("missing", None), ("non-function", Some(17_i64))] {
            let lua = Lua::new();
            lua.globals().set("lateInitCalls", 0).expect(label);
            lua.globals().set("actionCalls", 0).expect(label);
            lua.globals().set("converterCalls", 0).expect(label);
            let table = lua.create_table();
            if let Some(initial_init) = initial_init {
                table.set("init", initial_init).expect(label);
            }
            let perform: Function = lua
                .load(
                    "return function(_self, _event)
                        actionCalls += 1
                    end",
                )
                .eval()
                .expect(label);
            table.set("performAction", perform).expect(label);
            let convert: Function = lua
                .load(
                    "return function(_self, value)
                        converterCalls += 1
                        return value
                    end",
                )
                .eval()
                .expect(label);
            table.set("convert", convert).expect(label);
            let mut instance = LuaScriptInstance::new(table.clone());
            let mut host = NoopScriptHost;

            assert!(
                instance.user_init_pending().expect(label),
                "{label} init remains a lifecycle operation until its one field lookup"
            );
            assert!(
                instance.call_init(&mut host).expect(label),
                "{label} init completes successfully without invoking a callback"
            );
            assert!(
                !instance.user_init_pending().expect(label),
                "{label} init completion is latched exactly once"
            );

            let late_init: Function = lua
                .load(
                    "return function(_self)
                        lateInitCalls += 1
                        return true
                    end",
                )
                .eval()
                .expect(label);
            table.set("init", late_init).expect(label);
            assert!(
                !instance.user_init_pending().expect(label),
                "{label} init stays latched after the table is mutated"
            );

            instance
                .call_listener_action(
                    ScriptListenerActionMethod::PerformAction,
                    &ScriptListenerInvocation::default(),
                    &mut host,
                )
                .expect(label);
            assert_eq!(
                instance
                    .call_data_converter(
                        ScriptDataConverterMethod::Convert,
                        ScriptValue::Number(3.5),
                    )
                    .expect(label),
                ScriptValue::Number(3.5)
            );
            assert_eq!(lua.globals().get::<i64>("lateInitCalls").unwrap(), 0);
            assert_eq!(lua.globals().get::<i64>("actionCalls").unwrap(), 1);
            assert_eq!(lua.globals().get::<i64>("converterCalls").unwrap(), 1);
        }
    }

    #[test]
    fn failed_init_replaces_and_poison_disposes_each_captured_context() {
        let lua = Lua::new();
        let frame_context = ScriptViewModelFrameContext::default();
        lua.set_app_data(frame_context.clone());
        lua.globals()
            .set("savedContexts", lua.create_table())
            .expect("saved contexts");
        lua.globals().set("generation", 0).expect("generation");
        let generator: Function = lua
            .load(
                r#"
                return function(context)
                    generation += 1
                    savedContexts[generation] = context
                    local thisGeneration = generation
                    return {
                        init = function()
                            return thisGeneration > 1
                        end,
                    }
                end
                "#,
            )
            .eval()
            .expect("script generator");
        let context_view_model = Rc::new(RefCell::new(None));
        let context_present = Rc::new(Cell::new(false));
        let missing_requested_data = Rc::new(Cell::new(false));
        let first_context_alive = Rc::new(Cell::new(true));
        let first_context = view_model::create_scripted_context(
            &lua,
            ScriptedContext::new_with_lifetime(
                &lua,
                Rc::clone(&context_view_model),
                Rc::clone(&context_present),
                Vec::new(),
                Rc::clone(&missing_requested_data),
                None,
                Rc::clone(&first_context_alive),
            ),
        )
        .expect("first context");
        let first_table: Table = generator
            .call(first_context.clone())
            .expect("first script table");
        let bindings = RendererBindings::new(frame_context.clone());
        let mut factory = PersistentFactory::new(NullFactory::new());
        bindings
            .bootstrap_render_context(&mut factory)
            .expect("pre-import render context");
        let mut instance = LuaScriptInstance::with_renderer_bindings(LuaScriptInstanceInit {
            table: first_table,
            view_model_frame_context: frame_context,
            renderer_bindings: bindings,
            context_view_model,
            context_present,
            context: Some(first_context),
            context_alive: Some(first_context_alive),
            context_missing_requested_data: missing_requested_data,
            context_parent_view_models: Vec::new(),
            generator: Some(generator),
            resource_limits: resource_limits::ResourceLimitTracker::default(),
            gpu_canvas_context: None,
            execution_budget: None,
            script_safepoints: None,
            script_cycle_active: None,
            logging: LoggingScriptingContext::default(),
        });
        assert!(
            !instance
                .call_init_with_factory(&mut NoopScriptHost, &mut factory)
                .expect("first init returns false")
        );
        let first_context_live: bool = lua
            .load(
                "local ok = pcall(function() savedContexts[1]:viewModel() end)
                 return ok",
            )
            .eval()
            .expect("probe first context");
        assert!(!first_context_live, "failed init poisons its Context");

        instance
            .prepare_init_retry_with_factory(&mut factory)
            .expect("recreate script lifetime");
        assert!(
            instance
                .call_init_with_factory(&mut NoopScriptHost, &mut factory)
                .expect("second init succeeds")
        );
        let second_context_live: bool = lua
            .load(
                "local ok = pcall(function() savedContexts[2]:viewModel() end)
                 return ok",
            )
            .eval()
            .expect("probe second context");
        assert!(second_context_live, "replacement Context is live");

        drop(instance);
        let second_context_live_after_drop: bool = lua
            .load(
                "local ok = pcall(function() savedContexts[2]:viewModel() end)
                 return ok",
            )
            .eval()
            .expect("probe dropped context");
        assert!(
            !second_context_live_after_drop,
            "dropping the occurrence poisons its captured Context"
        );
    }

    #[test]
    fn failed_init_immediately_releases_the_lua_table_before_retry() {
        let lua = Lua::new();
        let frame_context = ScriptViewModelFrameContext::default();
        lua.set_app_data(frame_context.clone());
        lua.globals().set("generation", 0).expect("generation");
        lua.globals()
            .set(
                "weakTables",
                lua.load("return setmetatable({}, { __mode = 'v' })")
                    .eval::<Table>()
                    .expect("weak-value table"),
            )
            .expect("weak table global");
        let generator: Function = lua
            .load(
                r#"
                return function(_context)
                    generation += 1
                    local thisGeneration = generation
                    local occurrence = {
                        generation = thisGeneration,
                        init = function()
                            return thisGeneration > 1
                        end,
                    }
                    weakTables[thisGeneration] = occurrence
                    return occurrence
                end
                "#,
            )
            .eval()
            .expect("script generator");
        let context_view_model = Rc::new(RefCell::new(None));
        let context_present = Rc::new(Cell::new(false));
        let missing_requested_data = Rc::new(Cell::new(false));
        let first_context_alive = Rc::new(Cell::new(true));
        let first_context = view_model::create_scripted_context(
            &lua,
            ScriptedContext::new_with_lifetime(
                &lua,
                Rc::clone(&context_view_model),
                Rc::clone(&context_present),
                Vec::new(),
                Rc::clone(&missing_requested_data),
                None,
                Rc::clone(&first_context_alive),
            ),
        )
        .expect("first context");
        let first_table: Table = generator
            .call(first_context.clone())
            .expect("first script table");
        let bindings = RendererBindings::new(frame_context.clone());
        let mut factory = PersistentFactory::new(NullFactory::new());
        bindings
            .bootstrap_render_context(&mut factory)
            .expect("pre-import render context");
        let mut instance = LuaScriptInstance::with_renderer_bindings(LuaScriptInstanceInit {
            table: first_table,
            view_model_frame_context: frame_context,
            renderer_bindings: bindings,
            context_view_model,
            context_present,
            context: Some(first_context),
            context_alive: Some(first_context_alive),
            context_missing_requested_data: missing_requested_data,
            context_parent_view_models: Vec::new(),
            generator: Some(generator),
            resource_limits: resource_limits::ResourceLimitTracker::default(),
            gpu_canvas_context: None,
            execution_budget: None,
            script_safepoints: None,
            script_cycle_active: None,
            logging: LoggingScriptingContext::default(),
        });
        assert!(
            !instance
                .call_init_with_factory(&mut NoopScriptHost, &mut factory)
                .expect("first init returns false")
        );
        assert!(
            instance.table.is_none(),
            "failed init is the Rust representation of C++ m_self == 0"
        );
        lua.gc_collect().expect("collect failed lifetime");
        assert!(
            lua.load("return weakTables[1] == nil")
                .eval::<bool>()
                .expect("probe failed table"),
            "the failed table must be collectible before any retry boundary"
        );
        let mut host = NoopScriptHost;
        assert!(
            !instance
                .has_method(ScriptMethod::Advance)
                .expect("dead method lookup")
        );
        assert_eq!(
            instance
                .call_method(ScriptMethod::Update, &[], &mut host)
                .expect("dead generic callback"),
            ScriptValue::Nil
        );
        assert!(
            !instance
                .call_advance_truthy(0.25, &mut host)
                .expect("dead advance")
        );
        instance
            .call_listener_action(
                ScriptListenerActionMethod::PerformAction,
                &ScriptListenerInvocation::default(),
                &mut host,
            )
            .expect("dead listener callback");
        assert_eq!(
            instance
                .call_scripted_drawable_input(&ScriptListenerInvocation::default(), &mut host,)
                .expect("dead direct input"),
            crate::ScriptedDrawableInputResult::default(),
            "a dead C++ state() is not an invoked keyboard/text target"
        );
        assert_eq!(
            instance
                .call_data_converter(ScriptDataConverterMethod::Convert, ScriptValue::Number(7.5),)
                .expect("dead converter"),
            ScriptValue::Number(7.5)
        );
        instance
            .set_input("ignored", ScriptValue::Number(1.0))
            .expect("dead scalar setter");
        instance
            .call_input_trigger("ignored", &mut host)
            .expect("dead trigger");

        instance
            .prepare_init_retry_with_factory(&mut factory)
            .expect("recreate script lifetime");
        assert_eq!(
            instance.table().unwrap().get::<i64>("generation").unwrap(),
            2
        );
        lua.gc_collect().expect("collect with live replacement");
        assert!(
            lua.load("return weakTables[2] ~= nil")
                .eval::<bool>()
                .expect("probe live replacement"),
            "the recreated occurrence owns its replacement table"
        );
        assert!(
            instance
                .call_init_with_factory(&mut NoopScriptHost, &mut factory)
                .expect("second init succeeds")
        );

        drop(instance);
        lua.gc_collect().expect("collect dropped replacement");
        assert!(
            lua.load("return weakTables[2] == nil")
                .eval::<bool>()
                .expect("probe dropped replacement"),
            "final occurrence drop releases the replacement table exactly once"
        );
    }

    #[test]
    fn generator_failure_or_non_table_result_poisons_captured_context() {
        for (label, generator_body) in [
            ("error", "error('expected generator failure')"),
            ("non-table", "return 17"),
        ] {
            let vm = ScriptVm::new();
            vm.lua
                .globals()
                .set("savedContext", Value::Nil)
                .expect(label);
            let source = format!(
                "return function(context)
                    savedContext = context
                    {generator_body}
                end"
            );
            let generator: Function = vm.lua.load(&source).eval().expect(label);
            let program = ScriptProgram { generator };
            let error = match vm.instantiate_registered_script_with_factory_and_context(
                &program,
                &mut NoopScriptHost,
                &mut PersistentFactory::new(NullFactory::new()),
                None,
                Vec::new(),
            ) {
                Ok(_) => panic!("{label} unexpectedly produced a script instance"),
                Err(error) => error,
            };
            assert!(!error.message().is_empty());
            let context_live: bool = vm
                .lua
                .load(
                    "local ok = pcall(function() savedContext:viewModel() end)
                     return ok",
                )
                .eval()
                .expect(label);
            assert!(!context_live, "{label} must poison its captured Context");
        }
    }

    #[test]
    fn authored_core_strings_keep_bytes_until_the_lua_c_string_boundary() {
        let lua = Lua::new();
        let table = lua.create_table();
        let probe = table.clone();
        let mut instance = LuaScriptInstance::new(table);
        let name = ScriptCoreString::from_bytes(vec![0xff, b'k', 0, b't']);
        let value = ScriptCoreString::from_bytes(vec![0xfe, b'v', 0, b'x']);

        instance
            .set_input_core(&name, ScriptValue::CoreString(value.clone()))
            .expect("set raw authored input");
        let stored: Value = probe
            .get(lua.create_string(&[0xff, b'k']))
            .expect("read raw Lua key");
        let Value::String(stored) = stored else {
            panic!("raw authored input was not a Lua string");
        };
        assert_eq!(stored.as_bytes(), &[0xfe, b'v']);
        assert_eq!(
            value.as_bytes(),
            &[0xfe, b'v', 0, b'x'],
            "the owned CoreString keeps its suffix after Lua projection"
        );

        let fired = Rc::new(Cell::new(false));
        let fired_from_lua = Rc::clone(&fired);
        probe
            .set(
                lua.create_string(&[0xff, b'k']),
                lua.create_function(move |_, _self: Table| {
                    fired_from_lua.set(true);
                    Ok(())
                })
                .expect("trigger callback"),
            )
            .expect("install raw-name trigger");
        instance
            .call_input_trigger_core(&name, &mut NoopScriptHost)
            .expect("call raw-name trigger");
        assert!(fired.get());
    }

    #[test]
    fn throwing_trigger_callbacks_still_mark_the_scripted_owner_dirty() {
        #[derive(Default)]
        struct RecordingHost {
            updates: usize,
        }

        impl ScriptHost for RecordingHost {
            fn mark_script_update(&mut self) {
                self.updates += 1;
            }
        }

        let lua = Lua::new();
        let table = lua.create_table();
        table
            .set(
                "pulse",
                lua.load("return function() error('expected trigger failure') end")
                    .eval::<Function>()
                    .expect("throwing trigger"),
            )
            .expect("install throwing trigger");
        let mut instance = LuaScriptInstance::new(table);
        let mut host = RecordingHost::default();

        let error = instance
            .call_input_trigger("pulse", &mut host)
            .expect_err("throwing trigger must report its protected-call failure");
        assert!(error.resource_code().is_none());
        assert_eq!(
            host.updates, 1,
            "C++ addScriptedDirt runs after invoking a present trigger function even when it throws"
        );

        instance
            .call_input_trigger("missing", &mut host)
            .expect("missing trigger has no callback");
        assert_eq!(
            host.updates, 2,
            "ScriptedObject::trigger dirties after the backend call even when the field is missing"
        );
    }

    #[test]
    fn scripted_data_value_preserves_unchanged_core_string_but_assignment_truncates() {
        let lua = Lua::new();
        let table = lua.create_table();
        let unchanged: Function = lua
            .load("return function(_self, value) return value end")
            .eval()
            .expect("unchanged converter");
        table.set("convert", unchanged).expect("converter method");
        let mut instance = LuaScriptInstance::new(table.clone());
        let full = ScriptValue::CoreString(ScriptCoreString::from_bytes(vec![0xfe, b'A', 0, b'B']));

        assert_eq!(
            instance
                .call_data_converter(ScriptDataConverterMethod::Convert, full.clone())
                .expect("unchanged conversion"),
            full,
            "returning the wrapper unchanged retains its full DataValueString"
        );

        let assigned: Function = lua
            .load(
                "return function(_self, value)
                    value.value = value.value
                    return value
                end",
            )
            .eval()
            .expect("assigning converter");
        table.set("convert", assigned).expect("replace converter");
        assert_eq!(
            instance
                .call_data_converter(
                    ScriptDataConverterMethod::Convert,
                    ScriptValue::CoreString(ScriptCoreString::from_bytes(vec![
                        0xfe, b'A', 0, b'B',
                    ])),
                )
                .expect("assigning conversion"),
            ScriptValue::CoreString(ScriptCoreString::from_bytes(vec![0xfe, b'A'])),
            "luaL_checkstring followed by std::string(const char*) truncates at the first NUL"
        );
    }

    #[test]
    fn protected_host_callback_errors_remain_catchable() {
        let lua = Lua::new();
        let host_error = lua
            .create_function(|_, (): ()| -> Result<()> {
                Err(Error::runtime("expected host error"))
            })
            .expect("host callback");
        lua.globals()
            .set("hostError", host_error)
            .expect("host callback global");

        let (ok, message): (bool, String) = lua
            .load("return pcall(hostError)")
            .eval()
            .expect("pcall catches the host error");

        assert!(!ok);
        assert_eq!(message, "runtime error: expected host error");
    }

    #[test]
    fn registered_protocol_chunks_keep_their_writable_globals_isolated() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().expect("Rive globals");
        let first_chunk = vm
            .load(
                "first",
                r#"
                CollisionValue = "first"
                return function()
                    return { value = CollisionValue }
                end
                "#,
            )
            .expect("first chunk");
        let second_chunk = vm
            .load(
                "second",
                r#"
                CollisionValue = "second"
                return function()
                    return { value = CollisionValue }
                end
                "#,
            )
            .expect("second chunk");

        let first: Function = vm
            .execute_loaded_module("first", first_chunk)
            .expect("register first protocol");
        let second: Function = vm
            .execute_loaded_module("second", second_chunk)
            .expect("register second protocol");
        let first_instance: Table = first.call(()).expect("instantiate first protocol");
        let second_instance: Table = second.call(()).expect("instantiate second protocol");

        assert_eq!(first_instance.get::<String>("value").unwrap(), "first");
        assert_eq!(second_instance.get::<String>("value").unwrap(), "second");
        assert!(matches!(vm.global("CollisionValue").unwrap(), Value::Nil));
    }

    #[test]
    fn registered_utility_modules_keep_their_writable_globals_isolated() {
        let vm = ScriptVm::new();
        let first = vm
            .register_source_module(
                "first",
                r#"
                CollisionValue = "first"
                return { read = function() return CollisionValue end }
                "#,
            )
            .expect("register first module");
        let second = vm
            .register_source_module(
                "second",
                r#"
                CollisionValue = "second"
                return { read = function() return CollisionValue end }
                "#,
            )
            .expect("register second module");
        let Value::Table(first) = first else {
            panic!("first module did not return a table");
        };
        let Value::Table(second) = second else {
            panic!("second module did not return a table");
        };
        let first_read: Function = first.get("read").unwrap();
        let second_read: Function = second.get("read").unwrap();

        assert_eq!(first_read.call::<String>(()).unwrap(), "first");
        assert_eq!(second_read.call::<String>(()).unwrap(), "second");
    }

    #[test]
    fn scripting_require_removed_module_works() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().expect("Rive globals");
        vm.register_source_module("utilities", "return { name = 'hello' }")
            .expect("register utilities");
        let source = "local util = require('utilities')\nreturn util.name";
        let chunk = vm
            .load("test_source", source)
            .expect("load test source without executing it");

        vm.module_cache()
            .expect("module cache")
            .raw_set("utilities", Value::Nil)
            .expect("unregister utilities");
        let error = chunk.call::<String>(()).unwrap_err();

        assert_eq!(
            error.to_string(),
            "runtime error: test_source:1: require could not find a script named utilities"
        );
    }

    #[test]
    fn host_interrupt_survives_nested_protected_calls_and_caught_errors() {
        // Approved luaur host-budget boundary: the production callback remains
        // installed across nested calls without C++ callback swapping.
        let vm = ScriptVm::new();
        let interrupts = Rc::new(Cell::new(0_u32));
        let observed = interrupts.clone();
        vm.lua.set_interrupt(move |_| {
            observed.set(observed.get() + 1);
            Ok(VmState::Continue)
        });
        let nested = vm
            .lua
            .create_function(|lua, fail: bool| {
                let function: Function = lua.globals().get("nestedBody")?;
                function.protected_call::<()>(fail)
            })
            .unwrap();
        vm.lua.globals().set("nestedHostCall", nested).unwrap();
        vm.eval::<()>(
            r#"
            function nestedBody(fail)
                if fail then error("expected nested failure") end
            end
            function boundedWorkAfterNestedCall(fail)
                local ok = pcall(nestedHostCall, fail)
                assert(ok ~= fail)
                local total = 0
                for index = 1, 1000 do total += index end
                return total
            end
        "#,
        )
        .unwrap();
        for fail in [false, true] {
            let before = interrupts.get();
            let total: f64 = vm.call_global("boundedWorkAfterNestedCall", fail).unwrap();
            assert_eq!(total, 500500.0);
            // The loop executes after the nested protected return, including
            // an error swallowed by pcall; the host callback must stay armed.
            assert!(interrupts.get() > before + 100);
        }
    }

    #[test]
    fn setting_up_rive_globals_leaves_the_callback_budget_alone() {
        let vm = ScriptVm::new_with_execution_limits(
            ScriptExecutionLimits::new().with_max_interrupts_per_callback(8),
        )
        .expect("trusted limits");
        vm.install_rive_globals()
            .expect("the runtime's own setup Luau spends none of a callback's safepoints");
        vm.eval::<()>("function spin() while true do end end")
            .expect("callback installs");
        let error = vm
            .call_global::<()>("spin", ())
            .expect_err("a script callback stays bounded");
        assert!(
            error
                .to_string()
                .contains("exceeded 8 interrupt safepoints"),
            "{error}"
        );
    }

    #[test]
    fn trusted_callbacks_do_not_accumulate_safepoints_without_an_explicit_host_cycle() {
        let vm = ScriptVm::new_with_execution_limits(
            ScriptExecutionLimits::new().with_max_interrupts_per_callback(80_000),
        )
        .expect("trusted limits");
        vm.eval::<()>(
            r#"
            function boundedWork()
                local total = 0
                for index = 1, 70000 do
                    total += index
                end
                return total
            end
            "#,
        )
        .expect("bounded callback installs");

        for _ in 0..3 {
            vm.call_global::<f64>("boundedWork", ())
                .expect("each ordinary callback gets a fresh cycle budget");
        }
        assert_eq!(vm.terminal_resource_limit(), None);
    }

    #[test]
    fn trusted_callbacks_share_the_main_safepoint_ceiling_inside_an_explicit_host_cycle() {
        let vm = ScriptVm::new_with_execution_limits(
            ScriptExecutionLimits::new().with_max_interrupts_per_callback(80_000),
        )
        .expect("trusted limits");
        vm.eval::<()>(
            r#"
            function boundedCycleWork()
                local total = 0
                for index = 1, 70000 do
                    total += index
                end
                return total
            end
            "#,
        )
        .expect("bounded callback installs");

        vm.begin_script_cycle();
        vm.call_global::<f64>("boundedCycleWork", ())
            .expect("first callback stays within both ceilings");
        let error = vm
            .call_global::<f64>("boundedCycleWork", ())
            .expect_err("the explicit cycle keeps the cumulative main ceiling");

        assert!(error.to_string().contains("100000 script safepoints"));
        assert_eq!(
            vm.terminal_resource_limit(),
            Some(ScriptResourceLimit::Safepoints)
        );
    }

    #[test]
    fn failed_init_recreates_the_script_lifetime_before_retry() {
        let lua = Lua::new();
        let frame_context = ScriptViewModelFrameContext::default();
        lua.set_app_data(frame_context.clone());
        lua.globals()
            .set("generations", 0)
            .expect("generation global");
        let generator: Function = lua
            .load(
                r#"
                return function()
                    generations += 1
                    return {
                        generation = generations,
                        init = function() return true end,
                    }
                end
                "#,
            )
            .eval()
            .expect("script generator");
        let missing_requested_data = Rc::new(Cell::new(false));
        let context_alive = Rc::new(Cell::new(true));
        let context_view_model = Rc::new(RefCell::new(None));
        let context_present = Rc::new(Cell::new(false));
        let context = view_model::create_scripted_context(
            &lua,
            ScriptedContext::new_with_lifetime(
                &lua,
                Rc::clone(&context_view_model),
                Rc::clone(&context_present),
                Vec::new(),
                Rc::clone(&missing_requested_data),
                None,
                Rc::clone(&context_alive),
            ),
        )
        .expect("scripted context");
        let table: Table = generator.call(context.clone()).expect("script table");
        let bindings = RendererBindings::new(frame_context.clone());
        let mut factory = PersistentFactory::new(NullFactory::new());
        bindings
            .bootstrap_render_context(&mut factory)
            .expect("pre-import render context");
        let mut instance = LuaScriptInstance::with_renderer_bindings(LuaScriptInstanceInit {
            table,
            view_model_frame_context: frame_context,
            renderer_bindings: bindings,
            context_view_model,
            context_present,
            context: Some(context),
            context_alive: Some(context_alive),
            context_missing_requested_data: missing_requested_data,
            context_parent_view_models: Vec::new(),
            generator: Some(generator),
            resource_limits: resource_limits::ResourceLimitTracker::default(),
            gpu_canvas_context: None,
            execution_budget: None,
            script_safepoints: None,
            script_cycle_active: None,
            logging: LoggingScriptingContext::default(),
        });
        let mut host = NoopScriptHost;

        instance.context_missing_requested_data.set(true);
        instance
            .clear_unresolved_context_view_model()
            .expect("clear unresolved context");
        assert!(!instance.context_view_model_is_resolved);
        assert!(
            instance.context_missing_requested_data.get(),
            "constructor-time context misses remain sticky until cold init"
        );
        assert!(
            !instance
                .call_init_with_factory(&mut host, &mut factory)
                .expect("cold init")
        );
        assert!(instance.user_init_pending().expect("pending cold init"));
        instance
            .prepare_init_retry_with_factory(&mut factory)
            .expect("recreate script lifetime");
        assert_eq!(
            instance.table().unwrap().get::<i64>("generation").unwrap(),
            2
        );
        assert!(
            instance
                .call_init_with_factory(&mut host, &mut factory)
                .expect("bound retry")
        );
        assert!(!instance.user_init_pending().expect("completed retry"));
    }
}

#[cfg(test)]
mod bytecode_validation_tests {
    use super::*;
    use nux_luau_common::{
        FFlag, ScopedAllFlags,
        enums::luau_bytecode_tag::{LBC_TYPE_VERSION_MAX, LBC_VERSION_MAX, LBC_VERSION_MIN},
    };

    #[test]
    fn accepts_build_pinned_executable_bytecode() {
        let bytecode = embedded_chunk::EmbeddedChunk::PromiseLibrary.bytecode();
        validate_luau_bytecode(bytecode).expect("build-pinned Luau bytecode validates");
    }

    /// The validator reads no flag: v11 call-feedback bytecode validates under
    /// a compiler profile with `LuauCallFeedback` off, and the profile is left
    /// as it was.
    #[test]
    fn executable_validator_reads_no_flag_and_leaves_the_callers_profile() {
        let _compiler_flags = ScopedAllFlags::enter(false);
        let bytecode = embedded_chunk::EmbeddedChunk::PromiseLibrary.bytecode();
        assert_eq!(bytecode[0], 11, "the build pins v11 call-feedback bytecode");

        assert!(!FFlag::LuauCallFeedback.get());
        validate_executable_luau_bytecode(bytecode)
            .expect("v11 bytecode validates whatever the caller's flags");
        validate_luau_bytecode(bytecode).expect("the product validator reads no flag either");
        assert!(!FFlag::LuauCallFeedback.get());
    }

    #[test]
    fn rejects_compiler_diagnostics_and_source_text_as_bytecode() {
        let diagnostic = validate_luau_bytecode(&[0, b'e', b'r', b'r'])
            .expect_err("Luau compiler diagnostics are not executable bytecode");
        assert!(diagnostic.to_string().contains("compiler diagnostics"));

        let source = validate_luau_bytecode(b"return function() end")
            .expect_err("Luau source text cannot masquerade as bytecode");
        assert!(source.to_string().contains("outside supported range"));
    }

    #[test]
    fn rejects_unsupported_bytecode_and_type_versions() {
        let unsupported_version = (LBC_VERSION_MAX.0 as u8)
            .checked_add(1)
            .expect("the pinned maximum leaves an unsupported test version");
        let version = validate_luau_bytecode(&[unsupported_version])
            .expect_err("unsupported bytecode versions reject before VM loading");
        assert!(version.to_string().contains("outside supported range"));

        let version = LBC_VERSION_MIN.0.max(4) as u8;
        let unsupported_type_version = (LBC_TYPE_VERSION_MAX.0 as u8)
            .checked_add(1)
            .expect("the pinned maximum leaves an unsupported test type version");
        let type_version = validate_luau_bytecode(&[version, unsupported_type_version])
            .expect_err("unsupported bytecode type versions reject before VM loading");
        assert!(type_version.to_string().contains("type version"));
    }

    /// Bytecode v12 and v13 are rejected at load on the safe VM, which does
    /// not run them, with an error that names the version.
    #[test]
    fn safe_vm_rejects_bytecode_versions_twelve_and_thirteen() {
        let bytecode = embedded_chunk::EmbeddedChunk::PromiseLibrary.bytecode();
        validate_luau_bytecode(bytecode).expect("the unpatched chunk validates");
        assert_eq!(nux_luau_vm::BYTECODE_VERSION_MAX, 11);
        for (version, named) in [
            (12, "cost model"),
            (13, "double-precision vector constants"),
        ] {
            let mut patched = bytecode.to_vec();
            patched[0] = version;
            let error = validate_luau_bytecode(&patched)
                .expect_err("the safe VM's product validator rejects v12 and v13")
                .to_string();
            assert!(
                error.contains(&format!(
                    "bytecode version {version} is outside supported range 3..=11"
                )),
                "{error}"
            );
            assert!(error.contains(named), "{error}");
        }
    }
}

#[cfg(test)]
mod script_call_gpu_scope_tests;

#[cfg(all(test, feature = "compiler"))]
mod recursion_and_hang_tests;

#[cfg(test)]
mod gpu_canvas_tests {
    use super::*;

    fn put_u16(bytes: &mut Vec<u8>, value: u16) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn put_u32(bytes: &mut Vec<u8>, value: u32) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn malformed_shader_container_registration_retains_invalid_state() {
        let vm = ScriptVm::new();
        let mut payload = vec![0];
        put_u32(&mut payload, 0x5253_5442);
        put_u16(&mut payload, 4);
        payload.extend_from_slice(&[1, 0, 0]);
        payload.extend_from_slice(&[0, 0, 0]);

        vm.register_gpu_canvas_shader_asset("broken", &payload)
            .expect("the C++ file importer ignores neutral decode failure");

        assert!(
            vm.gpu_canvas_shaders
                .borrow()
                .iter()
                .any(|entry| entry.name == "broken")
        );
    }

    #[test]
    fn multi_alias_shader_registration_shares_one_owner_and_rejects_atomically() {
        let vm = ScriptVm::new();
        vm.register_gpu_canvas_shader_asset_aliases(&["scene", "effects/scene"], &[0, 1, 2, 3])
            .expect("aliases register");

        let shaders = vm.gpu_canvas_shaders.borrow();
        let scene = shaders.iter().find(|entry| entry.name == "scene").unwrap();
        let nested = shaders
            .iter()
            .find(|entry| entry.name == "effects/scene")
            .unwrap();
        assert!(Rc::ptr_eq(&scene.owner, &nested.owner,));
        drop(shaders);

        vm.register_gpu_canvas_shader_asset_aliases(&["unused/new-alias", "scene"], &[4, 5, 6, 7])
            .expect_err("a duplicate alias rejects the whole registration");
        assert!(
            !vm.gpu_canvas_shaders
                .borrow()
                .iter()
                .any(|entry| entry.name == "unused/new-alias")
        );
    }
}
