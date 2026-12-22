//! Live `src/lua/renderer/lua_gpu.cpp` owners at e949498e.
//! These userdata issue ORE operations; the separate direct-host plan collector
//! is not used to execute imported script GPU work.
use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{
    AnyUserData, Buffer as LuaBuffer, Error, Loan, Lua, Result, Table, Value, reborrow_loan,
    with_lent_lua_result, with_lent_vm_result,
};
use crate::vm::RendererBindings;
use crate::vm::host_memory_budget::HostMemoryCharge;
use crate::vm::userdata_tags::{
    self, HostFn, borrow_tagged, borrow_tagged_mut, check_tagged_userdata, get_arg,
    install_marker_tag, install_method_table_tag, install_methods_and_meta_tag, push_cached_method,
};
use nux_ore_metal::{context::ContextApi, gpu_resource::AnyResourceHandle, types::*};
use nux_render_api::OreContextHandle;
use std::{cell::RefCell, rc::Rc};

struct OreTagsInstalled;

pub(super) fn ensure_ore_tags(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<OreTagsInstalled>().is_some() {
        return Ok(());
    }
    canvas::install_tag(vm)?;
    pass::install_tag(vm)?;
    pipeline::install_tags(vm)?;
    resources::install_tags(vm)?;
    shader::install_tags(vm)?;
    target::install_tag(vm)?;
    vm.set_app_data(OreTagsInstalled);
    Ok(())
}

#[inline(never)]
fn ensure_ore_tags_lua(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| ensure_ore_tags(vm).map_err(Error::from))
}

#[inline]
pub(super) fn create_ore_userdata<T: 'static>(lua: &Lua, value: T, tag: u8) -> Result<AnyUserData> {
    ensure_ore_tags_lua(lua)?;
    lua.create_tagged_userdata(value, tag)
}

pub(crate) fn create_texture_view(lua: &Lua, view: TextureView) -> Result<AnyUserData> {
    create_ore_userdata(lua, view, userdata_tags::ORE_TEXTURE_VIEW)
}

mod canvas;
mod enums;
mod pass;
mod pipeline;
mod resources;
pub(super) mod shader;
mod target;
pub(crate) use target::target_userdata;
#[cfg(all(test, feature = "compiler"))]
mod tests;
pub(super) use canvas::Canvas;
use enums::*;
pub(crate) use resources::TextureView;
use resources::*;
use shader::*;

#[cfg(test)]
pub(crate) fn view_aspect(value: AnyUserData) -> Result<i32> {
    Ok(value
        .borrow::<TextureView>()?
        .resource
        .textureViewBase()
        .expect("texture view")
        .aspect() as i32)
}

// The direct-host plan collector shares the live Lua enum mapping and ORE
// descriptor validation without manufacturing a backend resource.
pub(super) fn texture_format_for_host(value: &str) -> Result<TextureFormat> {
    ore_unbox(texture_format(value))
}
pub(super) fn texture_type_for_host(value: &str) -> Result<TextureType> {
    ore_unbox(texture_type(value))
}
pub(super) fn compare_for_host(value: &str) -> Result<CompareFunction> {
    ore_unbox(compare(value))
}

/// Largest width or height of a canvas or texture a script creates: the
/// image decoder's per-side limit (`nux_image_codec::MAX_IMAGE_DIMENSION`).
pub(crate) const MAX_SCRIPT_GPU_DIMENSION: u32 = 8_192;

/// Most pixels in one canvas or texture a script creates (width x height x
/// layers): the image decoder's 64 MiB RGBA ceiling
/// (`nux_image_codec::MAX_DECODED_IMAGE_BYTES`) at 4 bytes per pixel.
pub(crate) const MAX_SCRIPT_GPU_PIXELS: u64 = 16_777_216;

/// Refuses a canvas or texture size over the fixed caps, before anything is
/// charged or allocated.
#[inline(never)]
pub(crate) fn check_gpu_size(caller: &str, width: u32, height: u32, layers: u32) -> Result<()> {
    if width > MAX_SCRIPT_GPU_DIMENSION || height > MAX_SCRIPT_GPU_DIMENSION {
        return Err(Error::runtime(format!(
            "{caller}: width and height must be at most {MAX_SCRIPT_GPU_DIMENSION} (got {width}x{height})"
        )));
    }
    let pixels = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(u64::from(layers.max(1)));
    if pixels > MAX_SCRIPT_GPU_PIXELS {
        return Err(Error::runtime(format!(
            "{caller}: {width}x{height}x{layers} is more than {MAX_SCRIPT_GPU_PIXELS} pixels"
        )));
    }
    Ok(())
}

/// The VM's host-memory charge for one GPU allocation. GPU memory and host
/// memory share the VM's one budget. Every script-visible owner of the
/// allocation (its userdata, the views and bind groups made from it, a
/// canvas's image) holds a clone, so the bytes are refunded when the last of
/// them is collected.
pub(crate) type GpuCharge = Rc<HostMemoryCharge>;

/// Charges `bytes` of GPU memory to the VM's budget, before the backend is
/// asked for them.
#[inline(never)]
pub(crate) fn charge_gpu_bytes(lua: &Lua, bytes: u64) -> Result<GpuCharge> {
    let bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
    HostMemoryCharge::for_lua(lua, bytes).map(Rc::new)
}

/// Direct `vm::Vm` counterpart of [`charge_gpu_bytes`] for `HostCtx` bindings.
#[inline(never)]
pub(crate) fn charge_gpu_bytes_vm(vm: &mut crate::luau::vm::Vm, bytes: u64) -> Result<GpuCharge> {
    let bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
    HostMemoryCharge::for_vm(vm, bytes).map(Rc::new)
}

/// Hands `charge` to the context's frame recording, which keeps it for as
/// long as it holds what it has captured so far: on the deferred recorder,
/// the resource handles and the blob copies of data and uploads, until the
/// frame is reset. A script can then not refund a charge by dropping its
/// handles while the frame still holds the memory. Contexts that keep
/// nothing drop the clone at once.
pub(crate) fn keep_with_recording(ctx: &dyn ContextApi, charge: &GpuCharge) {
    ctx.keepWithRecording(Rc::clone(charge) as Rc<dyn std::any::Any>);
}

/// Bytes a canvas's backing takes: one RGBA8 color texture.
pub(crate) fn canvas_bytes(width: u32, height: u32) -> u64 {
    u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4)
}

/// The images a texture holds at each level: a cube's six faces at least.
pub(super) fn texture_layers(desc: &TextureDesc<'_>) -> u32 {
    match desc.r#type {
        TextureType::cube => desc.depthOrArrayLayers.max(6),
        _ => desc.depthOrArrayLayers.max(1),
    }
}

/// An upper bound of the bytes the backend allocates for `desc`: every mip
/// level of every layer and sample. A 3D texture's depth is charged at every
/// level as if it did not shrink.
#[inline(never)]
pub(super) fn texture_bytes(desc: &TextureDesc<'_>) -> u64 {
    // (block width, block height, bytes per block)
    let (block_width, block_height, block_bytes) = match desc.format {
        TextureFormat::bc1unorm | TextureFormat::etc2rgb8 => (4, 4, 8),
        TextureFormat::bc3unorm
        | TextureFormat::bc7unorm
        | TextureFormat::etc2rgba8
        | TextureFormat::astc4x4 => (4, 4, 16),
        TextureFormat::astc6x6 => (6, 6, 16),
        TextureFormat::astc8x8 => (8, 8, 16),
        // Metal on Apple GPUs stores this as Depth32Float_Stencil8.
        TextureFormat::depth24plusStencil8 => (1, 1, 8),
        format => (1, 1, u64::from(textureFormatBytesPerTexel(format))),
    };
    let layers = texture_layers(desc);
    let levels = desc.numMipmaps.max(1);
    let mut level_bytes_sum: u64 = 0;
    for level in 0..levels {
        let width = (desc.width >> level.min(31)).max(1);
        let height = (desc.height >> level.min(31)).max(1);
        let blocks = u64::from(width.div_ceil(block_width))
            .saturating_mul(u64::from(height.div_ceil(block_height)));
        level_bytes_sum = level_bytes_sum.saturating_add(blocks.saturating_mul(block_bytes));
        if width == 1 && height == 1 {
            // Every later level is one block too.
            let rest = u64::from(levels.saturating_sub(level).saturating_sub(1));
            level_bytes_sum = level_bytes_sum.saturating_add(rest.saturating_mul(block_bytes));
            break;
        }
    }
    level_bytes_sum
        .saturating_mul(u64::from(layers))
        .saturating_mul(u64::from(desc.sampleCount.max(1)))
}

pub(super) type OreResult<T> = std::result::Result<T, Box<Error>>;

#[cold]
#[inline(never)]
pub(super) fn ore_err(err: Error) -> Box<Error> {
    Box::new(err)
}

#[cold]
#[inline(never)]
pub(super) fn ore_runtime(msg: &str) -> Box<Error> {
    Box::new(Error::runtime(msg))
}

#[cold]
#[inline(never)]
pub(super) fn ore_runtime_fmt(args: std::fmt::Arguments<'_>) -> Box<Error> {
    Box::new(Error::runtime(args))
}

#[inline(never)]
pub(super) fn ore_unbox<T>(res: OreResult<T>) -> Result<T> {
    res.map_err(|e| *e)
}

#[inline(never)]
pub(super) fn ore_raw_get_val(table: &Table, index: usize) -> OreResult<Value> {
    table.raw_get::<Value>(index).map_err(ore_err)
}

#[inline(never)]
pub(super) fn ore_raw_get_table(table: &Table, index: usize) -> OreResult<Table> {
    table.raw_get::<Table>(index).map_err(ore_err)
}

#[inline(never)]
pub(super) fn ore_raw_get_ud(table: &Table, index: usize) -> OreResult<AnyUserData> {
    table.raw_get::<AnyUserData>(index).map_err(ore_err)
}

#[inline(never)]
pub(super) fn ore_raw_get_string(table: &Table, index: usize) -> OreResult<String> {
    table.raw_get::<String>(index).map_err(ore_err)
}

#[inline(never)]
pub(super) fn ore_get_field_val(
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<Value> {
    table
        .get_field_value_with(reborrow_loan(loan), key)
        .map_err(ore_err)
}

#[inline(never)]
pub(super) fn ore_get_field_opt_buf(
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<Option<LuaBuffer>> {
    table
        .get_field_with::<Option<LuaBuffer>>(reborrow_loan(loan), key)
        .map_err(ore_err)
}

#[inline(never)]
pub(super) fn ore_borrow_ctx(
    context: &OreContextHandle,
) -> OreResult<std::cell::Ref<'_, dyn ContextApi + 'static>> {
    crate::SafeRefCell::safe_borrow(&**context).map_err(ore_err)
}

#[inline(never)]
pub(super) fn ore_borrow_ctx_mut(
    context: &OreContextHandle,
) -> OreResult<std::cell::RefMut<'_, dyn ContextApi + 'static>> {
    crate::SafeRefCell::safe_borrow_mut(&**context).map_err(ore_err)
}

#[inline(never)]
pub(super) fn create_ore_userdata_box<T: 'static>(
    lua: &Lua,
    value: T,
    tag: u8,
) -> OreResult<AnyUserData> {
    create_ore_userdata(lua, value, tag).map_err(ore_err)
}

#[inline(never)]
pub(super) fn check_gpu_size_ore(
    caller: &str,
    width: u32,
    height: u32,
    layers: u32,
) -> OreResult<()> {
    check_gpu_size(caller, width, height, layers).map_err(ore_err)
}

#[inline(never)]
pub(super) fn charge_gpu_bytes_ore(lua: &Lua, bytes: u64) -> OreResult<GpuCharge> {
    charge_gpu_bytes(lua, bytes).map_err(ore_err)
}

#[inline(never)]
fn context(lua: &Lua) -> OreResult<OreContextHandle> {
    RendererBindings::for_lua(lua)
        .and_then(|bindings| bindings.ore_context())
        .ok_or_else(|| ore_runtime("GPU context not initialized"))
}
#[inline(never)]
fn optional_context_vm(
    vm: &mut vm::Vm,
) -> std::result::Result<Option<OreContextHandle>, HostError> {
    let Some(bindings) = RendererBindings::for_vm(vm) else {
        return Ok(None);
    };
    with_lent_vm_result(vm, || Ok(bindings.ore_context()))
}
#[inline(never)]
fn context_vm(vm: &mut vm::Vm) -> std::result::Result<OreContextHandle, HostError> {
    optional_context_vm(vm)?.ok_or_else(|| HostError::new("GPU context not initialized"))
}
// Descriptor reads honor `__index`, and pass on the loan of the call that
// reads them, so a metamethod reached during a draw can still draw.
#[inline(never)]
fn number(table: &Table, loan: &mut Loan<'_>, key: &str, default: f64) -> OreResult<f64> {
    number_value(&table.lua(), ore_get_field_val(table, loan, key)?, default)
}
#[inline(never)]
fn field_u32(table: &Table, loan: &mut Loan<'_>, key: &str, default: f64) -> OreResult<u32> {
    Ok(number(table, loan, key, default)? as u32)
}
#[inline(never)]
fn field_f32(table: &Table, loan: &mut Loan<'_>, key: &str, default: f64) -> OreResult<f32> {
    Ok(number(table, loan, key, default)? as f32)
}
#[inline(never)]
fn read_u32_fields(
    table: &Table,
    loan: &mut Loan<'_>,
    specs: &[(&str, f64)],
    out: &mut [u32],
) -> OreResult<()> {
    for ((key, default), slot) in specs.iter().zip(out.iter_mut()) {
        *slot = field_u32(table, loan, key, *default)?;
    }
    Ok(())
}
#[inline(never)]
fn required_userdata_field(
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<AnyUserData> {
    let value = ore_get_field_val(table, loan, key)?;
    <AnyUserData as crate::luau::FromLua>::from_lua(value, &table.lua()).map_err(ore_err)
}
#[inline(never)]
fn optional_userdata_field(
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<Option<AnyUserData>> {
    let value = ore_get_field_val(table, loan, key)?;
    <Option<AnyUserData> as crate::luau::FromLua>::from_lua(value, &table.lua()).map_err(ore_err)
}
#[inline(never)]
fn required_table_field(table: &Table, loan: &mut Loan<'_>, key: &str) -> OreResult<Table> {
    let value = ore_get_field_val(table, loan, key)?;
    <Table as crate::luau::FromLua>::from_lua(value, &table.lua()).map_err(ore_err)
}
#[inline(never)]
fn opt_enum_index(
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
    kind: &str,
    names: &[&str],
) -> OreResult<Option<usize>> {
    let Some(value) = ore_string(table, loan, key)? else {
        return Ok(None);
    };
    lookup_enum_name(&value, kind, names).map(Some)
}
#[inline(never)]
fn opt_texture_view_field(
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
) -> OreResult<Option<TextureView>> {
    optional_userdata_field(table, loan, key)?
        .map(|value| {
            value
                .borrow::<TextureView>()
                .map(|view| view.clone())
                .map_err(ore_err)
        })
        .transpose()
}
#[inline(never)]
fn number_value(lua: &Lua, value: Value, default: f64) -> OreResult<f64> {
    // lua_isnumber/lua_tonumber accept integral numbers and Lua numeric strings.
    Ok(lua.coerce_number(value).map_err(ore_err)?.unwrap_or(default))
}
#[inline(never)]
fn optional_table(table: &Table, loan: &mut Loan<'_>, key: &str) -> OreResult<Option<Table>> {
    Ok(match ore_get_field_val(table, loan, key)? {
        Value::Table(value) => Some(value),
        _ => None,
    })
}
#[inline(never)]
fn boolean(table: &Table, loan: &mut Loan<'_>, key: &str, default: bool) -> OreResult<bool> {
    Ok(match ore_get_field_val(table, loan, key)? {
        Value::Boolean(value) => value,
        _ => default,
    })
}
#[inline(never)]
fn ore_string(table: &Table, loan: &mut Loan<'_>, key: &str) -> OreResult<Option<String>> {
    string_value(&table.lua(), ore_get_field_val(table, loan, key)?)
}
#[inline(never)]
pub(super) fn string(table: &Table, loan: &mut Loan<'_>, key: &str) -> Result<Option<String>> {
    ore_unbox(ore_string(table, loan, key))
}
#[inline(never)]
fn string_value(lua: &Lua, value: Value) -> OreResult<Option<String>> {
    if !matches!(
        value,
        Value::String(_) | Value::Integer(_) | Value::Number(_)
    ) {
        return Ok(None);
    }
    // luaur's FromLua<String> formats numbers with Rust's formatter, while the
    // source uses lua_tostring. Retain the converted Lua string as the result.
    // Seam row R31: `lua_tolstring` through the safe VM's `coerce_string`.
    let Some(value) = lua.coerce_string(value).map_err(ore_err)? else {
        return Ok(None);
    };
    let bytes = value.as_bytes();
    let bytes = bytes.split(|byte| *byte == 0).next().unwrap_or_default();
    std::str::from_utf8(bytes)
        .map(|value| Some(value.to_owned()))
        .map_err(|error| ore_runtime_fmt(format_args!("{error}")))
}
#[inline(never)]
fn checked_string(table: &Table, loan: &mut Loan<'_>, key: &str) -> OreResult<Option<String>> {
    let value = ore_get_field_val(table, loan, key)?;
    if matches!(value, Value::Nil) {
        return Ok(None);
    }
    string_value(&table.lua(), value)?
        .map(Some)
        .ok_or_else(|| ore_runtime_fmt(format_args!("{key}: expected string")))
}
#[inline(never)]
fn clear_context_last_error(context: &OreContextHandle) -> std::result::Result<(), HostError> {
    crate::SafeRefCell::safe_borrow_host(&**context)?.clearLastError();
    Ok(())
}
#[inline(never)]
fn check_context_last_error(
    context: &OreContextHandle,
    caller: &str,
) -> std::result::Result<(), HostError> {
    let error = crate::SafeRefCell::safe_borrow_host(&**context)?.lastError();
    if !error.is_empty() {
        return Err(userdata_tags::runtime_host_err_display(&format_args!(
            "{caller}: {error}"
        )));
    }
    Ok(())
}
#[inline(never)]
fn resource_result(
    ctx: &dyn ContextApi,
    value: Option<AnyResourceHandle>,
    caller: &str,
    noun: &str,
) -> OreResult<AnyResourceHandle> {
    value.ok_or_else(|| {
        let error = ctx.lastError();
        if error.is_empty() {
            ore_runtime_fmt(format_args!("{caller}: failed to create {noun}"))
        } else {
            ore_runtime_fmt(format_args!("{caller}: {error}"))
        }
    })
}
#[inline(never)]
fn check_sample_count(ctx: &dyn ContextApi, samples: u32) -> OreResult<()> {
    check_guard(|error| {
        nux_ore_metal::script_guards::validateSampleCount(Some(ctx), samples, Some(error))
    })
}
#[inline(never)]
fn check_guard_result(ok: bool, mut error: String) -> OreResult<()> {
    if !ok && !error.is_empty() {
        // The source carries at most 255 message bytes to luaL_error.
        let end = error
            .char_indices()
            .map(|(index, _)| index)
            .take_while(|index| *index <= 255)
            .last()
            .unwrap_or(0);
        if error.len() > 255 {
            error.truncate(end);
        }
        Err(ore_err(Error::runtime(error)))
    } else {
        Ok(())
    }
}
// Rust errors unwind owned strings normally; unlike luaL_error's C longjmp,
// this boundary does not require a temporary character array for destruction.
#[inline]
fn check_guard(guard: impl FnOnce(&mut String) -> bool) -> OreResult<()> {
    let mut error = String::new();
    let ok = guard(&mut error);
    check_guard_result(ok, error)
}
enum ConstructorFn {
    Table(fn(&Lua, &mut Loan<'_>, Table) -> OreResult<AnyUserData>),
    Value(fn(&Lua, &mut Loan<'_>, Value) -> OreResult<AnyUserData>),
}

#[inline(never)]
fn install_constructor_fn(lua: &Lua, name: &str, function: ConstructorFn) -> Result<()> {
    let table = lua.create_table();
    table.set(
        "new",
        lua.create_function_lent(move |lua, mut loan, descriptor: Value| {
            match function {
                ConstructorFn::Table(build) => {
                    let descriptor = <Table as crate::luau::FromLua>::from_lua(descriptor, lua)?;
                    ore_unbox(build(lua, &mut loan, descriptor))
                }
                ConstructorFn::Value(build) => ore_unbox(build(lua, &mut loan, descriptor)),
            }
        })?,
    )?;
    table.set_readonly(true);
    lua.globals().set(name, table)
}

#[inline(never)]
fn constructor(
    lua: &Lua,
    name: &str,
    function: fn(&Lua, &mut Loan<'_>, Table) -> OreResult<AnyUserData>,
) -> Result<()> {
    install_constructor_fn(lua, name, ConstructorFn::Table(function))
}

#[inline(never)]
fn constructor_value(
    lua: &Lua,
    name: &str,
    function: fn(&Lua, &mut Loan<'_>, Value) -> OreResult<AnyUserData>,
) -> Result<()> {
    install_constructor_fn(lua, name, ConstructorFn::Value(function))
}
pub(super) fn install(lua: &Lua) -> Result<()> {
    resources::install(lua)?;
    shader::install(lua)?;
    let target = lua.create_table();
    target.set_readonly(true);
    lua.globals().set("GPUTarget", target)?;
    pipeline::install(lua)
}

pub(super) fn shader_userdata(
    lua: &Lua,
    shader: crate::gpu_canvas::GpuShader,
) -> Result<Option<AnyUserData>> {
    match shader::shader_from_existing(shader) {
        Ok(shader) => create_ore_userdata(lua, shader, userdata_tags::ORE_SHADER).map(Some),
        Err(_) => Ok(None),
    }
}

pub(crate) fn image_texture_view(
    lua: &Lua,
    image: Rc<dyn nux_render_api::RenderImage>,
    source_canvas: Option<&nux_render_api::RenderCanvasHandle>,
    cached: &RefCell<Option<AnyResourceHandle>>,
) -> Result<TextureView> {
    let context =
        context(lua).map_err(|_| Error::runtime("GPU context not available for Image:view()"))?;
    let existing = cached.borrow().clone();
    let resource = if let Some(view) = existing {
        view
    } else {
        let mut ctx = context.borrow_mut();
        #[allow(unsafe_code)]
        let view = if ctx.isRecording() {
            // Canvas provenance is authoritative: canvas backings can share
            // the same renderer type as decoded images. Recording must not
            // touch the driver; foreign images resolve through the registry.
            let view = if let Some(source_canvas) = source_canvas {
                ctx.recordWrapCanvasImage(nux_render_api::canvas_texture_info(source_canvas))
            } else if let Some(id) = image.deferred_image_id() {
                ctx.recordWrapImageView(id, image.width(), image.height())
            } else {
                ctx.recordWrapForeignImageView(nux_ore_metal::context::CanvasImageInfo {
                    identity: image.image_identity(),
                    width: image.width(),
                    height: image.height(),
                    owner: Rc::new(image.clone()),
                })
            };
            view.ok_or_else(|| Error::runtime("Image:view() recording failed"))?
        } else if let Some(source_canvas) = source_canvas {
            // A canvas imports through the backend's own sampling wrap.
            unsafe { ctx.wrapCanvasSampleView(nux_render_api::canvas_texture_info(source_canvas)) }
                .ok_or_else(|| Error::runtime("Image:view() not supported on this backend"))?
        } else {
            let info = image
                .ore_texture_info()
                .ok_or_else(|| Error::runtime("Image is not a GPU-backed RiveRenderImage"))?;
            if info.texture.is_null() {
                return Err(Error::runtime("Image GPU texture not available"));
            }
            unsafe { ctx.wrapImageSampleView(info) }
                .ok_or_else(|| Error::runtime("Image:view() not supported on this backend"))?
        };
        *cached.borrow_mut() = Some(view.clone());
        view
    };
    Ok(TextureView {
        resource,
        retained_image: Some(image),
        follows: None,
        charge: None,
    })
}

pub(super) fn close_orphan_render_pass(bindings: &RendererBindings, token: u64) -> Result<bool> {
    let Some(context) = bindings.ore_context() else {
        return Ok(false);
    };
    // Finishing an inline recording replays through this same context. Release
    // its host borrow before invoking pass callbacks, as the native owner does.
    let registry = context.borrow().contextBase().openRenderPassRegistry();
    Ok(registry.finishOpenRenderPassesFrom(token) != 0)
}
