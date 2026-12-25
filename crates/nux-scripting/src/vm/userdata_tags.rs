//! Central userdata tag registry and shared `HostCtx` userdata helpers for
//! `nux-scripting`.
//!
//! `nux_luau_vm::UTAG_LIMIT` is 128 (tags `0..=127`, with tag `0` reserved
//! for untagged userdata and tags `1..FIRST_BUILTIN_USERDATA_TAG` (`1..=63`)
//! reserved for external host extensions). Every built-in userdata type in
//! `nux-scripting` claims a unique tag in
//! `FIRST_BUILTIN_USERDATA_TAG..UTAG_LIMIT` (`64..128`), with the Wave 1 tags
//! pinned to their original upstream `LUA_T_COUNT + 61..=69` (`75..=83`)
//! assignments.

use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

use crate::luau::FIRST_BUILTIN_USERDATA_TAG;
use crate::luau::vm::{self, HostCtx, HostError};

pub(crate) type HostFn = fn(&mut HostCtx<'_>) -> std::result::Result<usize, HostError>;

const MARKER_EMPTY_INDEX_KEY: &str = "nuxie.marker.empty_index";

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UserdataTag {
    // Batch A: Core Render, 2D Canvas, Artboards & Input (7 types: 64..=70)
    Renderer = FIRST_BUILTIN_USERDATA_TAG,
    Canvas,
    Animation,
    Artboard,
    Node,
    PointerEvent,
    ScrollEvent,

    // Batch B: Context, DataValue & Promise (3 types: 71..=73)
    Context,
    DataValue,
    Promise,

    // Batch C (first slot: 74)
    Font,

    // Wave 1 (9 types: 75..=83 — pinned to upstream `LUA_T_COUNT + 61..=69`
    // assignments for exact compatibility with existing host tag usage)
    Mat2D = 14 + 61,
    Mat4 = 14 + 62,
    Path = 14 + 63,
    Paint = 14 + 64,
    PaintData = 14 + 65,
    PathCommand = 14 + 66,
    Gradient = 14 + 67,
    ContourMeasure = 14 + 68,
    PathMeasure = 14 + 69,

    // Batch C: Image, Mesh, Blob, Video & Audio Processors (13 types: 84..=96)
    Image,
    ImageSampler,
    VertexBuffer,
    TriangleBuffer,
    ImageMeshInstances,
    Blob,
    VideoController,
    AudioProcessor,
    AudioRing,
    AudioSnapshot,
    AudioBlob,
    AudioRegionView,
    AudioRegion,

    // Batch D: GPU Canvas ORE (11 types: 101..=111)
    OreCanvas,
    OrePass,
    OrePipeline,
    OreBindGroup,
    OreBuffer,
    OreTextureView,
    OreSampler,
    OreTexture,
    OreShader,
    OreLayout,
    OreTarget,

    // Batch D: GPU Canvas (13 types: 112..=124)
    GpuBuffer,
    GpuTextureView,
    GpuSampler,
    GpuTexture,
    GpuShader,
    GpuPipeline,
    GpuBindGroupLayout,
    GpuBindGroup,
    GpuCanvas,
    GpuCanvasImage,
    GpuSnapshotImage,
    GpuCanvasContextBindings,
    GpuRenderPass,

    // Sentinel for compile-time bounds assertion (not used as a tag).
    EndSentinel,
}

const _: () = {
    assert!((UserdataTag::Renderer as u8) == FIRST_BUILTIN_USERDATA_TAG);
    assert!((UserdataTag::Font as u8) < (UserdataTag::Mat2D as u8));
    assert!((UserdataTag::Mat2D as u8) == 75);
    assert!((UserdataTag::PathMeasure as u8) == 83);
    assert!((UserdataTag::Image as u8) == 84);
    assert!((UserdataTag::EndSentinel as u8) <= vm::UTAG_LIMIT);
};

// Wave 1
pub(crate) const MAT2D: u8 = UserdataTag::Mat2D as u8;
pub(crate) const MAT4: u8 = UserdataTag::Mat4 as u8;
pub(crate) const PATH: u8 = UserdataTag::Path as u8;
pub(crate) const PAINT: u8 = UserdataTag::Paint as u8;
pub(crate) const PAINT_DATA: u8 = UserdataTag::PaintData as u8;
pub(crate) const PATH_COMMAND: u8 = UserdataTag::PathCommand as u8;
pub(crate) const GRADIENT: u8 = UserdataTag::Gradient as u8;
pub(crate) const CONTOUR_MEASURE: u8 = UserdataTag::ContourMeasure as u8;
pub(crate) const PATH_MEASURE: u8 = UserdataTag::PathMeasure as u8;

// Batch A
pub(crate) const RENDERER: u8 = UserdataTag::Renderer as u8;
pub(crate) const CANVAS: u8 = UserdataTag::Canvas as u8;
pub(crate) const ANIMATION: u8 = UserdataTag::Animation as u8;
pub(crate) const ARTBOARD: u8 = UserdataTag::Artboard as u8;
pub(crate) const NODE: u8 = UserdataTag::Node as u8;
pub(crate) const POINTER_EVENT: u8 = UserdataTag::PointerEvent as u8;
pub(crate) const SCROLL_EVENT: u8 = UserdataTag::ScrollEvent as u8;

// Batch B
pub(crate) const CONTEXT: u8 = UserdataTag::Context as u8;
pub(crate) const DATA_VALUE: u8 = UserdataTag::DataValue as u8;
pub(crate) const PROMISE: u8 = UserdataTag::Promise as u8;

// Batch C
pub(crate) const FONT: u8 = UserdataTag::Font as u8;
pub(crate) const IMAGE: u8 = UserdataTag::Image as u8;
pub(crate) const IMAGE_SAMPLER: u8 = UserdataTag::ImageSampler as u8;
pub(crate) const VERTEX_BUFFER: u8 = UserdataTag::VertexBuffer as u8;
pub(crate) const TRIANGLE_BUFFER: u8 = UserdataTag::TriangleBuffer as u8;
pub(crate) const IMAGE_MESH_INSTANCES: u8 = UserdataTag::ImageMeshInstances as u8;
pub(crate) const BLOB: u8 = UserdataTag::Blob as u8;
pub(crate) const VIDEO_CONTROLLER: u8 = UserdataTag::VideoController as u8;
pub(crate) const AUDIO_PROCESSOR: u8 = UserdataTag::AudioProcessor as u8;
pub(crate) const AUDIO_RING: u8 = UserdataTag::AudioRing as u8;
pub(crate) const AUDIO_SNAPSHOT: u8 = UserdataTag::AudioSnapshot as u8;
pub(crate) const AUDIO_BLOB: u8 = UserdataTag::AudioBlob as u8;
pub(crate) const AUDIO_REGION_VIEW: u8 = UserdataTag::AudioRegionView as u8;
pub(crate) const AUDIO_REGION: u8 = UserdataTag::AudioRegion as u8;

// Batch D: GPU Canvas ORE
pub(crate) const ORE_CANVAS: u8 = UserdataTag::OreCanvas as u8;
pub(crate) const ORE_PASS: u8 = UserdataTag::OrePass as u8;
pub(crate) const ORE_PIPELINE: u8 = UserdataTag::OrePipeline as u8;
pub(crate) const ORE_BIND_GROUP: u8 = UserdataTag::OreBindGroup as u8;
pub(crate) const ORE_BUFFER: u8 = UserdataTag::OreBuffer as u8;
pub(crate) const ORE_TEXTURE_VIEW: u8 = UserdataTag::OreTextureView as u8;
pub(crate) const ORE_SAMPLER: u8 = UserdataTag::OreSampler as u8;
pub(crate) const ORE_TEXTURE: u8 = UserdataTag::OreTexture as u8;
pub(crate) const ORE_SHADER: u8 = UserdataTag::OreShader as u8;
pub(crate) const ORE_LAYOUT: u8 = UserdataTag::OreLayout as u8;
pub(crate) const ORE_TARGET: u8 = UserdataTag::OreTarget as u8;

// Batch D: GPU Canvas
pub(crate) const GPU_BUFFER: u8 = UserdataTag::GpuBuffer as u8;
pub(crate) const GPU_TEXTURE_VIEW: u8 = UserdataTag::GpuTextureView as u8;
pub(crate) const GPU_SAMPLER: u8 = UserdataTag::GpuSampler as u8;
pub(crate) const GPU_TEXTURE: u8 = UserdataTag::GpuTexture as u8;
pub(crate) const GPU_SHADER: u8 = UserdataTag::GpuShader as u8;
pub(crate) const GPU_PIPELINE: u8 = UserdataTag::GpuPipeline as u8;
pub(crate) const GPU_BIND_GROUP_LAYOUT: u8 = UserdataTag::GpuBindGroupLayout as u8;
pub(crate) const GPU_BIND_GROUP: u8 = UserdataTag::GpuBindGroup as u8;
pub(crate) const GPU_CANVAS: u8 = UserdataTag::GpuCanvas as u8;
pub(crate) const GPU_CANVAS_IMAGE: u8 = UserdataTag::GpuCanvasImage as u8;
pub(crate) const GPU_SNAPSHOT_IMAGE: u8 = UserdataTag::GpuSnapshotImage as u8;
pub(crate) const GPU_CANVAS_CONTEXT_BINDINGS: u8 = UserdataTag::GpuCanvasContextBindings as u8;
pub(crate) const GPU_RENDER_PASS: u8 = UserdataTag::GpuRenderPass as u8;

#[inline(never)]
fn create_tagged_userdata_vm_erased(
    vm: &mut vm::Vm,
    data: vm::ErasedUserData,
    tag: u8,
) -> std::result::Result<vm::AnyUserData, HostError> {
    crate::luau::run_in_script_boundary(|| Ok(vm.create_userdata_tagged_erased(data, tag)?))
}

/// Allocates a tagged userdata inside the script panic boundary so any host
/// payload dropped during GC `settle()` -> `drain_freed()` cannot unwind past
/// the interpreter frame.
#[inline]
pub(crate) fn create_tagged_userdata_vm<T: 'static>(
    vm: &mut vm::Vm,
    data: T,
    tag: u8,
) -> std::result::Result<vm::AnyUserData, HostError> {
    create_tagged_userdata_vm_erased(vm, vm::ErasedUserData::new(data), tag)
}

/// Allocates a tagged userdata from a `HostCtx` inside the script panic
/// boundary.
#[inline]
pub(crate) fn create_tagged_userdata<T: 'static>(
    ctx: &mut HostCtx<'_>,
    data: T,
    tag: u8,
) -> std::result::Result<vm::AnyUserData, HostError> {
    create_tagged_userdata_vm(ctx, data, tag)
}

#[inline(never)]
fn push_tagged_userdata_erased(
    ctx: &mut HostCtx<'_>,
    data: vm::ErasedUserData,
    tag: u8,
) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| ctx.push_userdata_tagged_erased(data, tag))?;
    Ok(1)
}

/// Allocates a tagged userdata inside the script panic boundary and pushes it
/// as a single return value.
#[inline]
pub(crate) fn push_tagged_userdata<T: 'static>(
    ctx: &mut HostCtx<'_>,
    data: T,
    tag: u8,
) -> std::result::Result<usize, HostError> {
    push_tagged_userdata_erased(ctx, vm::ErasedUserData::new(data), tag)
}

#[cold]
#[inline(never)]
fn type_error_cold(ctx: &mut HostCtx<'_>, n: usize, expected: &str) -> HostError {
    ctx.type_error(n, expected)
}

/// Validates and extracts a tagged userdata at 1-based argument index `n`.
pub(crate) fn check_tagged_userdata<T: 'static>(
    ctx: &mut HostCtx<'_>,
    n: usize,
    tag: u8,
    expected: &str,
) -> std::result::Result<Rc<RefCell<T>>, HostError> {
    match ctx.to_userdata_tagged::<T>(n, tag) {
        Some(cell) => Ok(cell),
        None => Err(type_error_cold(ctx, n, expected)),
    }
}

#[cold]
#[inline(never)]
fn in_use_error(name: &str) -> HostError {
    HostError::new(format!("{name} is in use"))
}

#[cold]
#[inline(never)]
pub(crate) fn missing_method_error(type_name: &str, method: &[u8]) -> HostError {
    HostError::new(format!(
        "attempt to call missing method '{}' of {type_name}",
        String::from_utf8_lossy(method)
    ))
}

#[cold]
#[inline(never)]
pub(crate) fn invalid_index_error(type_name: &str, key: &[u8]) -> HostError {
    HostError::new(format!(
        "'{}' is not a valid index of {type_name}",
        String::from_utf8_lossy(key)
    ))
}

#[cold]
#[inline(never)]
pub(crate) fn cannot_assign_error(type_name: &str, key: &[u8]) -> HostError {
    HostError::new(format!(
        "cannot assign to field '{}' of {type_name}",
        String::from_utf8_lossy(key)
    ))
}

#[cold]
#[inline(never)]
pub(crate) fn runtime_host_err(msg: &str) -> HostError {
    HostError::raw(format!("runtime error: {msg}"))
}

#[cold]
#[inline(never)]
pub(crate) fn runtime_host_err_display(msg: &dyn std::fmt::Display) -> HostError {
    HostError::raw(format!("runtime error: {msg}"))
}

/// Table-driven `__namecall` dispatcher shared across built-in tagged userdata
/// types so each type registers its method table once and avoids duplicating
/// name matching, missing-method formatting, and inlined method bodies.
#[inline(never)]
pub(crate) fn dispatch_namecall(
    ctx: &mut HostCtx<'_>,
    type_name: &str,
    methods: &[(&str, HostFn)],
) -> std::result::Result<usize, HostError> {
    let handler: std::result::Result<HostFn, HostError> = ctx.with_namecall_method(|method| {
        let Some(method) = method else {
            return Err(HostError::new("missing method name"));
        };
        for &(name, func) in methods {
            if name.as_bytes() == method {
                return Ok(func);
            }
        }
        Err(missing_method_error(type_name, method))
    });
    handler?(ctx)
}

/// Non-panicking shared borrow of a userdata cell.
pub(crate) fn borrow_tagged<'a, T>(
    cell: &'a RefCell<T>,
    name: &str,
) -> std::result::Result<Ref<'a, T>, HostError> {
    cell.try_borrow().map_err(|_| in_use_error(name))
}

/// Non-panicking exclusive borrow of a userdata cell.
pub(crate) fn borrow_tagged_mut<'a, T>(
    cell: &'a RefCell<T>,
    name: &str,
) -> std::result::Result<RefMut<'a, T>, HostError> {
    cell.try_borrow_mut().map_err(|_| in_use_error(name))
}

/// Returns the per-VM shared empty read-only table used as `__index` on marker
/// userdata types so `ud.missing` evaluates to `nil` instead of raising
/// `"attempt to index userdata"`.
fn shared_marker_empty_index(vm: &mut vm::Vm) -> std::result::Result<vm::Table, vm::Error> {
    if let Ok(vm::Value::Table(table)) = vm.named_registry_value(MARKER_EMPTY_INDEX_KEY) {
        return Ok(table);
    }
    let table = vm.create_table()?;
    table.set_readonly(vm, true)?;
    vm.set_named_registry_value(MARKER_EMPTY_INDEX_KEY, &table)?;
    Ok(table)
}

/// Bitmask of built-in userdata tags installed by `nux-scripting` on this VM.
///
/// Tracked per tag so if a multi-tag installer fails mid-way (for example on a
/// temporary VM memory limit), retrying after restoring memory skips built-in
/// tags already installed by `nux-scripting` while still rejecting any tag
/// preclaimed by a host extension.
#[derive(Clone, Default)]
struct InstalledBuiltinTags(Rc<std::cell::Cell<u128>>);

fn is_builtin_tag_installed(vm: &vm::Vm, tag: u8) -> bool {
    let Some(bit) = 1u128.checked_shl(u32::from(tag)) else {
        return false;
    };
    vm.app_data::<InstalledBuiltinTags>()
        .is_some_and(|installed| (installed.0.get() & bit) != 0)
}

fn mark_builtin_tag_installed(vm: &mut vm::Vm, tag: u8) {
    let Some(bit) = 1u128.checked_shl(u32::from(tag)) else {
        return;
    };
    if let Some(installed) = vm.app_data::<InstalledBuiltinTags>() {
        installed.0.set(installed.0.get() | bit);
    } else {
        vm.set_app_data(InstalledBuiltinTags(Rc::new(std::cell::Cell::new(bit))));
    }
}

/// Rejects installing a built-in userdata tag when `tag` was already claimed on
/// `vm` by a host extension (via metatable, direct-field registration, or live
/// tagged userdata), while allowing retries for tags already installed by
/// `nux-scripting` itself.
pub(crate) fn check_builtin_tag_available(
    vm: &vm::Vm,
    tag: u8,
) -> std::result::Result<(), vm::Error> {
    if is_builtin_tag_installed(vm, tag) {
        return Ok(());
    }
    if vm.is_tag_in_use(tag) {
        return Err(vm::Error::Host(format!(
            "built-in userdata tag {tag} is already in use; host extensions should reserve tags via Lua::reserve_userdata_tag() or stay below FIRST_BUILTIN_USERDATA_TAG ({FIRST_BUILTIN_USERDATA_TAG})"
        )));
    }
    Ok(())
}

/// Installs a built-in userdata tag's metatable after verifying that `tag` has
/// not already been claimed by a host extension. Idempotent for tags already
/// installed by `nux-scripting` so partial initialization can be retried.
#[inline(never)]
pub(crate) fn install_builtin_tag_metatable(
    vm: &mut vm::Vm,
    tag: u8,
    metatable: &vm::Table,
) -> std::result::Result<(), vm::Error> {
    if is_builtin_tag_installed(vm, tag) {
        return Ok(());
    }
    check_builtin_tag_available(vm, tag)?;
    vm.set_tag_metatable(tag, Some(metatable))?;
    mark_builtin_tag_installed(vm, tag);
    Ok(())
}

/// Installs a read-only metatable on `tag` whose `__index` points to the shared
/// empty read-only table.
#[inline(never)]
pub(crate) fn install_marker_tag(vm: &mut vm::Vm, tag: u8) -> std::result::Result<(), vm::Error> {
    if is_builtin_tag_installed(vm, tag) {
        return Ok(());
    }
    check_builtin_tag_available(vm, tag)?;
    let empty_index = shared_marker_empty_index(vm)?;
    let metatable = vm.create_table()?;
    metatable.set(vm, "__index", empty_index)?;
    metatable.set_readonly(vm, true)?;
    install_builtin_tag_metatable(vm, tag, &metatable)
}

/// Creates a direct VM host function whose body runs inside
/// `run_in_script_boundary`, matching the facade trampoline's unwind-to-error
/// containment whenever a nested call, metamethod, or GC `drain_freed()` drops
/// a collected Rust userdata or host closure whose `Drop` panics.
#[inline(never)]
pub(crate) fn create_guarded_host_function(
    vm: &mut vm::Vm,
    name: &str,
    function: HostFn,
) -> std::result::Result<vm::Function, vm::Error> {
    #[cfg(panic = "unwind")]
    {
        vm.create_host_function(name, move |ctx| {
            crate::luau::run_in_script_boundary(|| function(ctx))
        })
    }
    #[cfg(not(panic = "unwind"))]
    {
        vm.create_fn(name, function)
    }
}

#[inline(never)]
pub(crate) fn register_guarded_fns(
    vm: &mut vm::Vm,
    table: &vm::Table,
    fns: &[(&str, HostFn)],
) -> std::result::Result<(), vm::Error> {
    for &(name, function) in fns {
        let f = create_guarded_host_function(vm, name, function)?;
        table.set(vm, name, f)?;
    }
    Ok(())
}

/// Installs a global Lua table populated with direct or guarded host functions,
/// optionally marked read-only.
#[inline(never)]
pub(crate) fn install_global_table(
    vm: &mut vm::Vm,
    global_name: &str,
    fns: &[(&str, HostFn)],
    readonly: bool,
    guarded: bool,
) -> std::result::Result<(), vm::Error> {
    let table = vm.create_table()?;
    if guarded {
        register_guarded_fns(vm, &table, fns)?;
    } else {
        vm.register_fns(&table, fns)?;
    }
    if readonly {
        table.set_readonly(vm, true)?;
    }
    let globals = vm.globals()?;
    globals.set(vm, global_name, table)
}

/// Installs a read-only metatable on `tag` backed by a read-only `__index`
/// method table plus any additional metamethods.
#[inline(never)]
pub(crate) fn install_method_table_tag(
    vm: &mut vm::Vm,
    tag: u8,
    methods: &[(&str, HostFn)],
    metamethods: &[(&str, HostFn)],
) -> std::result::Result<(), vm::Error> {
    if is_builtin_tag_installed(vm, tag) {
        return Ok(());
    }
    check_builtin_tag_available(vm, tag)?;
    let method_table = vm.create_table()?;
    register_guarded_fns(vm, &method_table, methods)?;
    method_table.set_readonly(vm, true)?;

    let metatable = vm.create_table()?;
    metatable.set(vm, "__index", method_table)?;
    register_guarded_fns(vm, &metatable, metamethods)?;
    metatable.set_readonly(vm, true)?;
    install_builtin_tag_metatable(vm, tag, &metatable)
}

/// Installs a read-only metatable on `tag` with a read-only method table
/// cached in the named registry under `methods_key`, plus metamethods (typically
/// `__index`, optional `__newindex`, and `__namecall`).
#[inline(never)]
pub(crate) fn install_methods_and_meta_tag(
    vm: &mut vm::Vm,
    tag: u8,
    methods_key: &str,
    methods: &[(&str, HostFn)],
    metamethods: &[(&str, HostFn)],
) -> std::result::Result<(), vm::Error> {
    if is_builtin_tag_installed(vm, tag) {
        return Ok(());
    }
    check_builtin_tag_available(vm, tag)?;
    let method_table = vm.create_table()?;
    register_guarded_fns(vm, &method_table, methods)?;
    method_table.set_readonly(vm, true)?;
    vm.set_named_registry_value(methods_key, &method_table)?;

    let metatable = vm.create_table()?;
    register_guarded_fns(vm, &metatable, metamethods)?;
    metatable.set_readonly(vm, true)?;
    install_builtin_tag_metatable(vm, tag, &metatable)
}

#[inline(never)]
pub(crate) fn install_callable_constructor_vm(
    vm: &mut vm::Vm,
    name: &str,
    ctor: HostFn,
) -> std::result::Result<(), vm::Error> {
    let table = vm.create_table()?;
    let metatable = vm.create_table()?;
    let call_fn = create_guarded_host_function(vm, name, ctor)?;
    metatable.raw_set(vm, "__call", call_fn)?;
    metatable.set_readonly(vm, true)?;
    table.set_metatable(vm, Some(&metatable))?;
    table.set_readonly(vm, true)?;
    vm.globals()?.raw_set(vm, name, table)?;
    Ok(())
}

/// Stack-inline short Lua string key bytes (avoids a heap `Vec<u8>`
/// allocation on fixed-field `__index` / `__newindex` lookups).
pub(crate) enum ShortKey {
    Inline { buf: [u8; 32], len: u8 },
    Heap(Vec<u8>),
}

impl ShortKey {
    #[inline]
    pub(crate) fn as_slice(&self) -> &[u8] {
        match self {
            Self::Inline { buf, len } => buf.get(..usize::from(*len)).unwrap_or(&[]),
            Self::Heap(vec) => vec.as_slice(),
        }
    }
}

/// Returns the bytes of `key` only when it is a Luau string of at most
/// `max_len` bytes, avoiding copying or allocating arbitrarily long keys
/// during fixed-field `__index`/`__newindex` lookups.
#[inline(never)]
pub(crate) fn short_key_bytes(
    vm: &vm::Vm,
    key: &vm::Value,
    max_len: usize,
) -> std::result::Result<Option<ShortKey>, HostError> {
    let vm::Value::String(s) = key else {
        return Ok(None);
    };
    Ok(s.with_bytes(vm, |bytes| {
        if bytes.len() > max_len {
            return None;
        }
        let mut buf = [0u8; 32];
        if let Some(dst) = buf.get_mut(..bytes.len()) {
            dst.copy_from_slice(bytes);
            Some(ShortKey::Inline {
                buf,
                len: bytes.len() as u8,
            })
        } else {
            Some(ShortKey::Heap(bytes.to_vec()))
        }
    })?)
}

/// Pushes a method looked up by `key` from the cached read-only method table at
/// `methods_key` (or `nil` if absent or non-string).
#[inline(never)]
pub(crate) fn push_cached_method(
    ctx: &mut HostCtx<'_>,
    methods_key: &str,
    key: vm::Value,
) -> std::result::Result<usize, HostError> {
    if matches!(key, vm::Value::String(_))
        && let Ok(vm::Value::Table(methods)) = ctx.named_registry_value(methods_key)
    {
        let value: vm::Value = methods.raw_get(ctx, key)?;
        ctx.push(value)?;
    } else {
        ctx.push(vm::Value::Nil)?;
    }
    Ok(1)
}

/// Formats a Luau `Number` (`f64`) to string with the facade's exact rules:
/// in-range whole numbers normalize through `i64` (matching
/// `facade::value::from_vm`), and all other floats use Rust's `f64::to_string()`.
pub(crate) fn format_number_for_string(number: f64) -> String {
    if number.fract() == 0.0
        && number.is_finite()
        && number >= i64::MIN as f64
        && number <= i64::MAX as f64
    {
        (number as i64).to_string()
    } else {
        number.to_string()
    }
}

/// Facade-compatible argument conversion directly over `vm::Value`, preserving
/// exact `facade::conversion` semantics (Unicode whitespace trimming, rejecting
/// embedded NULs in numeric strings, exact decimal formatting for native Luau
/// `Integer`, `-0.0 -> "0"` normalization, and `f64::to_string()`).
pub(crate) trait FacadeArg: Sized {
    fn from_vm_arg(vm: &mut vm::Vm, value: vm::Value) -> std::result::Result<Self, HostError>;
}

pub(crate) fn get_arg<T: FacadeArg>(
    ctx: &mut HostCtx<'_>,
    index: isize,
) -> std::result::Result<T, HostError> {
    let value = ctx.value(index)?;
    T::from_vm_arg(ctx, value)
}

pub(crate) fn from_vm_arg<T: FacadeArg>(
    vm: &mut vm::Vm,
    value: vm::Value,
) -> std::result::Result<T, HostError> {
    T::from_vm_arg(vm, value)
}

impl FacadeArg for bool {
    fn from_vm_arg(_vm: &mut vm::Vm, value: vm::Value) -> std::result::Result<Self, HostError> {
        Ok(!matches!(value, vm::Value::Nil | vm::Value::Boolean(false)))
    }
}

impl FacadeArg for f64 {
    fn from_vm_arg(vm: &mut vm::Vm, value: vm::Value) -> std::result::Result<Self, HostError> {
        match value {
            vm::Value::Number(n) => Ok(if n == 0.0 { 0.0 } else { n }),
            vm::Value::Integer(i) => Ok(i as f64),
            vm::Value::String(s) => {
                let text = s.to_string_lossy(vm)?;
                text.trim()
                    .parse::<f64>()
                    .map_err(|_| conversion_host_error("string", "f64", Some("not a number")))
            }
            other => Err(conversion_host_error(other.type_name(), "f64", None)),
        }
    }
}

impl FacadeArg for f32 {
    fn from_vm_arg(vm: &mut vm::Vm, value: vm::Value) -> std::result::Result<Self, HostError> {
        f64::from_vm_arg(vm, value).map(|n| n as f32)
    }
}

#[cold]
#[inline(never)]
pub(crate) fn conversion_host_error(
    from: &'static str,
    to: &'static str,
    message: Option<&'static str>,
) -> HostError {
    let text = match message {
        Some(m) => format!("error converting Lua {from} to {to} ({m})"),
        None => format!("error converting Lua {from} to {to}"),
    };
    HostError::raw(text)
}

#[inline(never)]
fn vm_value_to_i128(
    vm: &mut vm::Vm,
    value: vm::Value,
    to: &'static str,
) -> std::result::Result<(&'static str, i128), HostError> {
    fn from_float(
        f: f64,
        from: &'static str,
        to: &'static str,
    ) -> std::result::Result<(&'static str, i128), HostError> {
        if !f.is_finite() {
            return Err(conversion_host_error(
                from,
                to,
                Some("number has no integer representation"),
            ));
        }
        let t = f.trunc();
        if t < (i128::MIN as f64) || t > (i128::MAX as f64) {
            return Err(conversion_host_error(from, to, Some("out of range")));
        }
        Ok((from, t as i128))
    }
    match value {
        vm::Value::Integer(i) => Ok(("number", i128::from(i))),
        vm::Value::Number(f) => from_float(f, "number", to),
        vm::Value::String(s) => {
            let text = s.to_string_lossy(vm)?;
            let trimmed = text.trim();
            if let Ok(i) = trimmed.parse::<i64>() {
                Ok(("string", i128::from(i)))
            } else if let Ok(f) = trimmed.parse::<f64>() {
                from_float(f, "string", to)
            } else {
                Err(conversion_host_error("string", to, Some("not a number")))
            }
        }
        other => Err(conversion_host_error(other.type_name(), to, None)),
    }
}

macro_rules! impl_facade_int_arg {
    ($($ty:ty),*) => {$(
        impl FacadeArg for $ty {
            fn from_vm_arg(
                vm: &mut vm::Vm,
                value: vm::Value,
            ) -> std::result::Result<Self, HostError> {
                let (from, v) = vm_value_to_i128(vm, value, stringify!($ty))?;
                <$ty>::try_from(v).map_err(|_| {
                    conversion_host_error(from, stringify!($ty), Some("out of range"))
                })
            }
        }
    )*};
}

impl_facade_int_arg!(i32, u32, u64, usize);

impl FacadeArg for String {
    fn from_vm_arg(vm: &mut vm::Vm, value: vm::Value) -> std::result::Result<Self, HostError> {
        match value {
            vm::Value::String(s) => Ok(s.to_str(vm)?),
            vm::Value::Integer(i) => Ok(i.to_string()),
            vm::Value::Number(n) => Ok(format_number_for_string(n)),
            other => Err(conversion_host_error(other.type_name(), "String", None)),
        }
    }
}

impl FacadeArg for Vec<u8> {
    fn from_vm_arg(vm: &mut vm::Vm, value: vm::Value) -> std::result::Result<Self, HostError> {
        match value {
            vm::Value::String(s) => Ok(s.as_bytes(vm)?),
            vm::Value::Integer(i) => Ok(i.to_string().into_bytes()),
            vm::Value::Number(n) => Ok(format_number_for_string(n).into_bytes()),
            other => Err(conversion_host_error(other.type_name(), "String", None)),
        }
    }
}

impl FacadeArg for vm::Buffer {
    fn from_vm_arg(_vm: &mut vm::Vm, value: vm::Value) -> std::result::Result<Self, HostError> {
        match value {
            vm::Value::Buffer(b) => Ok(b),
            other => Err(conversion_host_error(other.type_name(), "Buffer", None)),
        }
    }
}

impl<T: FacadeArg> FacadeArg for Option<T> {
    fn from_vm_arg(vm: &mut vm::Vm, value: vm::Value) -> std::result::Result<Self, HostError> {
        match value {
            vm::Value::Nil => Ok(None),
            other => T::from_vm_arg(vm, other).map(Some),
        }
    }
}

#[inline(never)]
pub(crate) fn push_val(
    ctx: &mut HostCtx<'_>,
    value: vm::Value,
) -> std::result::Result<usize, HostError> {
    ctx.push(value)?;
    Ok(1)
}

/// Coerces the stack argument at 1-based `index` to `f64` using Lua's
/// `lua_isnumber`/`lua_tonumber` semantics (numbers and numeric strings),
/// returning `default` when not convertible.
#[inline(never)]
pub(crate) fn coerce_num_default_ctx(
    ctx: &mut HostCtx<'_>,
    index: isize,
    default: f64,
) -> std::result::Result<f64, HostError> {
    let value = ctx.value(index)?;
    Ok(ctx.coerce_number(&value)?.unwrap_or(default))
}

/// Extracts a string argument at 1-based stack position `index`, matching the
/// facade's `FromLua for String` coercion (including exact decimal formatting
/// for native Luau `Integer`, `-0.0 -> "0"`, and `f64::to_string()` for `Number`).
#[inline(never)]
pub(crate) fn get_string_arg(
    ctx: &mut HostCtx<'_>,
    index: isize,
) -> std::result::Result<String, HostError> {
    get_arg::<String>(ctx, index)
}

/// Extracts an optional string argument at 1-based stack position `index`
/// (`nil` -> `None`), matching the facade's `FromLua for Option<String>`.
#[inline(never)]
pub(crate) fn get_optional_string_arg(
    ctx: &mut HostCtx<'_>,
    index: isize,
) -> std::result::Result<Option<String>, HostError> {
    get_arg::<Option<String>>(ctx, index)
}

/// Converts a `vm::Error` raised by a nested `vm::Function::call` / `call_lent`
/// or metamethod-invoking `vm::Table::get` / `get_lent` into a `HostError`,
/// preserving structured facade errors (such as `CallbackDestructed`).
#[inline(never)]
pub(crate) fn raise_vm_error(vm: &mut vm::Vm, err: vm::Error) -> HostError {
    crate::luau::Error::from_vm(err)
        .recover_error_object(vm)
        .raise(vm)
}

/// Reads `key` from `table`, forwarding `loan` if present so table `__index`
/// metamethods receive the active call's loan and preserve structured errors.
pub(crate) fn table_get_lent<K: vm::IntoLua, V: vm::FromLua>(
    table: &vm::Table,
    vm: &mut vm::Vm,
    loan: crate::luau::Loan<'_>,
    key: K,
) -> std::result::Result<V, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let result = match loan {
            Some(loan) => table.get_lent(vm, loan, key),
            None => table.get(vm, key),
        };
        result.map_err(|err| raise_vm_error(vm, err))
    })
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;
    use crate::vm::ScriptVm;

    #[test]
    fn facade_arg_coercion_preserves_unicode_trim_nul_rejection_and_integer_bytes() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        // Unicode whitespace padding accepted, embedded NUL rejected.
        let (id, nul_ok): (i32, bool) = vm
            .lua()
            .load(
                r#"
                local ev = PointerEvent.new("42\u{00A0}", Vector.xy(1, 2))
                local nul_ok = pcall(function()
                    PointerEvent.new("42\0bad", Vector.xy(1, 2))
                end)
                return ev.id, nul_ok
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!(id, 42);
        assert!(!nul_ok, "numeric string with embedded NUL must be rejected");

        // Native Luau integer converts to exact decimal bytes for Vec<u8> arguments
        // and -0.0 normalizes to "0".
        vm.lua()
            .with_vm(|vm| {
                let bytes = from_vm_arg::<Vec<u8>>(vm, vm::Value::Integer(1234)).unwrap();
                assert_eq!(bytes, b"1234");
                let neg_zero = from_vm_arg::<String>(vm, vm::Value::Number(-0.0)).unwrap();
                assert_eq!(neg_zero, "0");
                let neg_zero_bytes = from_vm_arg::<Vec<u8>>(vm, vm::Value::Number(-0.0)).unwrap();
                assert_eq!(neg_zero_bytes, b"0");
                let large_exact =
                    from_vm_arg::<String>(vm, vm::Value::Number(1000000000000000128.0)).unwrap();
                assert_eq!(large_exact, "1000000000000000128");
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn host_extension_tags_do_not_collide_with_builtin_userdata() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let lua = vm.lua();

        // Wave 1 tags keep their original upstream assignments.
        assert_eq!(MAT2D, 75);
        assert_eq!(MAT4, 76);
        assert_eq!(PATH, 77);
        assert_eq!(PAINT, 78);
        assert_eq!(PAINT_DATA, 79);
        assert_eq!(PATH_COMMAND, 80);
        assert_eq!(GRADIENT, 81);
        assert_eq!(CONTOUR_MEASURE, 82);
        assert_eq!(PATH_MEASURE, 83);

        // Register a manual host metatable on tag 1 and another on a reserved
        // host tag; neither may overwrite Mat2D or any other built-in metatable.
        let reserved = lua.reserve_userdata_tag().unwrap();
        assert!(reserved > 1 && reserved < crate::luau::FIRST_BUILTIN_USERDATA_TAG);
        lua.with_vm(|raw| {
            let empty_mt = raw.create_table()?;
            raw.set_tag_metatable(1, Some(&empty_mt))?;
            let idx = raw.create_table()?;
            idx.raw_set(raw, "kind", "host_ext")?;
            let reserved_mt = raw.create_table()?;
            reserved_mt.raw_set(raw, "__index", idx)?;
            raw.set_tag_metatable(reserved, Some(&reserved_mt))?;
            let host_ud = raw.create_userdata_tagged(42_u32, reserved)?;
            raw.globals()?.raw_set(raw, "host_ext", host_ud)?;
            Ok(())
        })
        .unwrap();

        let (is_id, ext_kind): (bool, String) = lua
            .load("return Mat2D.identity():isIdentity(), host_ext.kind")
            .eval()
            .unwrap();
        assert!(is_id, "Mat2D.identity():isIdentity() must stay intact");
        assert_eq!(ext_kind, "host_ext");
    }

    #[test]
    fn paint_and_gradient_succeed_while_unrelated_app_data_is_mutably_borrowed() {
        let vm = ScriptVm::new();
        let mut factory = nux_render_api::PersistentFactory::new(nux_render_api::NullFactory);
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let lua = vm.lua();
        lua.set_app_data(1_u32);

        let create_paint = lua.load("return Paint.new()").into_function().unwrap();
        let create_gradient = lua
            .load(
                r#"
                return Gradient.linear(
                    Vector.xy(0, 0),
                    Vector.xy(10, 0),
                    {
                        { position = 0, color = Color.rgba(255, 0, 0, 255) },
                        { position = 1, color = Color.rgba(0, 0, 255, 255) },
                    }
                )
                "#,
            )
            .into_function()
            .unwrap();

        let mut borrow = lua.app_data_mut::<u32>().unwrap();
        *borrow += 1;
        let _paint: crate::luau::AnyUserData = create_paint.call(()).unwrap();
        let _grad: crate::luau::AnyUserData = create_gradient.call(()).unwrap();
        drop(borrow);
        assert_eq!(lua.app_data_ref::<u32>().as_deref(), Some(&2));
    }

    #[test]
    fn non_finite_warnings_and_pixel_ratio_survive_unrelated_app_data_borrow() {
        let warnings = Rc::new(RefCell::new(Vec::<String>::new()));
        let sink = Rc::clone(&warnings);
        let vm = ScriptVm::new_with_log_sink(move |level, line| {
            if level == crate::vm::ScriptingLogLevel::Warn {
                sink.borrow_mut()
                    .push(String::from_utf8_lossy(line).into_owned());
            }
        });
        let mut factory = nux_render_api::PersistentFactory::new(nux_render_api::NullFactory);
        vm.install_render_factory(&mut factory).unwrap();
        vm.set_pixel_ratio(2.5);
        vm.install_rive_globals().unwrap();
        let lua = vm.lua();
        lua.set_app_data(1_u32);

        let trigger_warning = lua
            .load("local p = Paint.new(); p.thickness = 0/0")
            .into_function()
            .unwrap();

        let _borrow = lua.app_data_mut::<u32>().unwrap();
        trigger_warning.call::<()>(()).unwrap();
        let observed_ratio = lua
            .with_vm(|raw| Ok(crate::vm::script_pixel_ratio_vm(raw)))
            .unwrap();
        assert_eq!(observed_ratio, 2.5);
        // Updating pixel ratio while an unrelated app_data_mut guard is active
        // must take effect immediately AND persist after dropping the guard.
        vm.set_pixel_ratio(3.0);
        let updated_during_borrow = lua
            .with_vm(|raw| Ok(crate::vm::script_pixel_ratio_vm(raw)))
            .unwrap();
        drop(_borrow);
        let updated_after_borrow = lua
            .with_vm(|raw| Ok(crate::vm::script_pixel_ratio_vm(raw)))
            .unwrap();

        assert_eq!(updated_during_borrow, 3.0);
        assert_eq!(updated_after_borrow, 3.0);
        assert!(
            warnings
                .borrow()
                .iter()
                .any(|msg| msg.contains("paint.thickness")),
            "expected Paint.thickness non-finite warning while unrelated app_data is borrowed, got: {:?}",
            warnings.borrow()
        );
    }

    #[test]
    fn non_finite_warning_without_sink_does_not_silence_later_calls_once_sink_installed() {
        let vm = ScriptVm::new();
        let mut factory = nux_render_api::PersistentFactory::new(nux_render_api::NullFactory);
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let lua = vm.lua();

        // Remove logging context from both facade and VM, then trigger once.
        let _ = lua
            .remove_app_data::<super::super::logging_scripting_context::LoggingScriptingContext>();
        lua.with_vm(|raw| {
            let _ = raw.remove_app_data::<super::super::logging_scripting_context::LoggingScriptingContext>();
            Ok(())
        })
        .unwrap();

        let trigger_warning = lua
            .load("local p = Paint.new(); p.thickness = 0/0")
            .into_function()
            .unwrap();
        trigger_warning.call::<()>(()).unwrap();

        // Now install a logging sink and trigger the same call site again; it
        // must still emit the warning.
        let warnings = Rc::new(RefCell::new(Vec::<String>::new()));
        let sink = Rc::clone(&warnings);
        let logging = super::super::logging_scripting_context::LoggingScriptingContext::default();
        logging.set_sink(Rc::new(move |level, line| {
            if level == crate::vm::ScriptingLogLevel::Warn {
                sink.borrow_mut()
                    .push(String::from_utf8_lossy(line).into_owned());
            }
        }));
        lua.set_app_data(logging.clone());
        lua.with_vm(|raw| {
            raw.set_app_data(logging);
            Ok(())
        })
        .unwrap();

        trigger_warning.call::<()>(()).unwrap();
        assert!(
            warnings
                .borrow()
                .iter()
                .any(|msg| msg.contains("paint.thickness")),
            "expected Paint.thickness warning once sink is installed, got: {:?}",
            warnings.borrow()
        );
    }

    #[test]
    fn builtin_initialization_rejects_preclaimed_host_tag_without_overwriting_metatable() {
        // Eager built-in tag collision fails during install_rive_globals().
        let eager_vm = ScriptVm::new();
        let eager_lua = eager_vm.lua();
        eager_lua
            .with_vm(|raw| {
                let idx = raw.create_table()?;
                idx.raw_set(raw, "tag_owner", "host_extension_eager")?;
                let host_mt = raw.create_table()?;
                host_mt.raw_set(raw, "__index", idx)?;
                raw.set_tag_metatable(MAT2D, Some(&host_mt))?;
                Ok(())
            })
            .unwrap();

        let err = eager_vm
            .install_rive_globals()
            .expect_err("install_rive_globals must fail when an eager built-in tag is preclaimed")
            .to_string();
        assert!(
            err.contains(&MAT2D.to_string()) && err.contains("reserve_userdata_tag"),
            "unexpected eager collision error: {err}"
        );
        eager_lua
            .with_vm(|raw| {
                let ud = raw.create_userdata_tagged(99_u32, MAT2D)?;
                raw.globals()?.raw_set(raw, "ext", ud)?;
                Ok(())
            })
            .unwrap();
        let owner: String = eager_lua.load("return ext.tag_owner").eval().unwrap();
        assert_eq!(owner, "host_extension_eager");

        // Lazy built-in tag collision does not fail boot, fails on first use,
        // and leaves the host metatable untouched.
        let lazy_vm = ScriptVm::new();
        let lazy_lua = lazy_vm.lua();
        lazy_lua
            .with_vm(|raw| {
                let idx = raw.create_table()?;
                idx.raw_set(raw, "tag_owner", "host_extension_lazy")?;
                let host_mt = raw.create_table()?;
                host_mt.raw_set(raw, "__index", idx)?;
                raw.set_tag_metatable(POINTER_EVENT, Some(&host_mt))?;
                Ok(())
            })
            .unwrap();

        lazy_vm
            .install_rive_globals()
            .expect("lazy built-in tag must not be registered eagerly during install_rive_globals");
        let lazy_err = lazy_lua
            .load("return PointerEvent.new(1, Vector.xy(1, 2))")
            .eval::<crate::luau::Value>()
            .expect_err("first use of PointerEvent must reject preclaimed host tag")
            .to_string();
        assert!(
            lazy_err.contains(&POINTER_EVENT.to_string())
                && lazy_err.contains("reserve_userdata_tag"),
            "unexpected lazy collision error: {lazy_err}"
        );
        lazy_lua
            .with_vm(|raw| {
                let ud = raw.create_userdata_tagged(99_u32, POINTER_EVENT)?;
                raw.globals()?.raw_set(raw, "ext", ud)?;
                Ok(())
            })
            .unwrap();
        let lazy_owner: String = lazy_lua.load("return ext.tag_owner").eval().unwrap();
        assert_eq!(lazy_owner, "host_extension_lazy");
    }

    #[test]
    fn builtin_tag_installation_is_retryable_after_partial_oom() {
        let vm = ScriptVm::new();
        let lua = vm.lua();
        // Force a partial failure during built-in registration under a tight
        // memory limit, then lift the limit and verify retrying succeeds
        // without self-colliding on already-installed tags.
        let baseline = lua.used_memory();
        let mut saw_partial_failure = false;
        for extra in (512..=64 * 1024).step_by(512) {
            let attempt_vm = ScriptVm::new();
            let attempt_lua = attempt_vm.lua();
            attempt_lua.set_memory_limit(baseline + extra).unwrap();
            if attempt_vm.install_rive_globals().is_err() {
                let any_installed = attempt_lua
                    .with_vm(|raw| {
                        Ok(raw
                            .app_data::<InstalledBuiltinTags>()
                            .is_some_and(|bits| bits.0.get() != 0))
                    })
                    .unwrap();
                if any_installed {
                    saw_partial_failure = true;
                    attempt_lua.set_memory_limit(0).unwrap();
                    attempt_vm
                        .install_rive_globals()
                        .expect("retrying install_rive_globals after lifting OOM must succeed");
                    let ok: bool = attempt_lua
                        .load("return Mat2D.identity():isIdentity() and DataValue.number():isNumber()")
                        .eval()
                        .unwrap();
                    assert!(ok);
                    break;
                }
            }
        }
        assert!(
            saw_partial_failure,
            "expected at least one tight memory limit to trigger a partial tag-install failure"
        );

        // Also verify lazy multi-tag registration (`VertexBuffer` -> `ensure_mesh_tags`)
        // recovers cleanly after a mid-registration OOM.
        let mut saw_lazy_partial_failure = false;
        for extra in (128..=16 * 1024).step_by(128) {
            let attempt_vm = ScriptVm::new();
            attempt_vm.install_rive_globals().unwrap();
            let attempt_lua = attempt_vm.lua();
            let make_vb = attempt_lua
                .load("return VertexBuffer()")
                .into_function()
                .unwrap();
            let used = attempt_lua.used_memory();
            attempt_lua.set_memory_limit(used + extra).unwrap();
            if make_vb.call::<crate::luau::Value>(()).is_err() {
                let partial_mesh = attempt_lua
                    .with_vm(|raw| {
                        let bits = raw
                            .app_data::<InstalledBuiltinTags>()
                            .map_or(0, |b| b.0.get());
                        let vb_bit = 1_u128 << VERTEX_BUFFER;
                        let inst_bit = 1_u128 << IMAGE_MESH_INSTANCES;
                        Ok((bits & vb_bit) != 0 && (bits & inst_bit) == 0)
                    })
                    .unwrap();
                if partial_mesh {
                    saw_lazy_partial_failure = true;
                    attempt_lua.set_memory_limit(0).unwrap();
                    let ok: bool = attempt_lua
                        .load("local vb = VertexBuffer(); local tb = TriangleBuffer(); return vb ~= nil and tb ~= nil")
                        .eval()
                        .unwrap();
                    assert!(ok);
                    break;
                }
            }
        }
        assert!(
            saw_lazy_partial_failure,
            "expected at least one tight memory limit to trigger a partial lazy mesh tag-install failure"
        );
    }

    #[test]
    fn install_rive_globals_and_simple_script_fit_in_tight_memory_budget() {
        let vm = ScriptVm::new_with_execution_limits(
            crate::vm::ScriptExecutionLimits::new().with_max_memory_bytes(85 * 1024),
        )
        .expect("85 KiB VM creation must succeed");
        vm.install_rive_globals()
            .expect("install_rive_globals must fit within 85 KiB without eager GPU/Wave 2 tags");
        let ok: bool = vm
            .lua()
            .load("return 1 + 2 == 3")
            .eval()
            .expect("simple arithmetic script must succeed within 85 KiB");
        assert!(ok);

        // Confirm deferred ORE and Wave 2 tags were not eagerly installed at boot.
        let deferred_installed = vm
            .lua()
            .with_vm(|raw| {
                let bits = raw
                    .app_data::<InstalledBuiltinTags>()
                    .map_or(0, |b| b.0.get());
                let deferred_mask = (1_u128 << ORE_BUFFER)
                    | (1_u128 << ORE_PIPELINE)
                    | (1_u128 << ORE_CANVAS)
                    | (1_u128 << POINTER_EVENT)
                    | (1_u128 << DATA_VALUE)
                    | (1_u128 << PROMISE)
                    | (1_u128 << IMAGE)
                    | (1_u128 << VERTEX_BUFFER)
                    | (1_u128 << FONT);
                Ok((bits & deferred_mask) != 0)
            })
            .unwrap();
        assert!(
            !deferred_installed,
            "ORE and lazy Wave 2 userdata tags must remain uninstalled until first use"
        );
    }
}
