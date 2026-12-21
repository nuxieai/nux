//! Pure-Rust execution boundary for editor-authored GPU-canvas Luau.
//!
//! The classes installed here are Rust userdata, not a second Lua
//! implementation of the GPU contract. Luau owns authored control flow while
//! Rust owns buffer bounds, pipeline layout, binding identity, pass lifecycle,
//! and the typed renderer handoff.

#[path = "gpu_canvas_ore/mod.rs"]
pub(crate) mod ore;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{
    AnyUserData, Buffer as LuaBuffer, Function, Lua, MultiValue, Table, Value, VmState,
    with_lent_lua_result, with_lent_vm_result,
};
use crate::vm::userdata_tags::{
    self, HostFn, borrow_tagged, borrow_tagged_mut, check_tagged_userdata, from_vm_arg, get_arg,
    get_optional_string_arg, get_string_arg, install_marker_tag, install_method_table_tag,
    install_methods_and_meta_tag, push_cached_method,
};
use nux_render_api::authored_ore_shader::{ExactGpuCanvasShaderOccurrence, profile_for_target};
pub use nux_render_api::{
    GpuCanvasAttachmentView, GpuCanvasBlendState, GpuCanvasColorAttachment, GpuCanvasColorTarget,
    GpuCanvasDepthStencilAttachment, GpuCanvasDepthStencilState, GpuCanvasDrawCommand,
    GpuCanvasIndexBuffer, GpuCanvasIndexedDraw, GpuCanvasPassState, GpuCanvasPipelinePlan,
    GpuCanvasPipelineState, GpuCanvasRenderPass, GpuCanvasResourceLifetime,
    GpuCanvasSamplerBinding, GpuCanvasStencilFace, GpuCanvasTextureBinding, GpuCanvasTextureUpload,
    GpuCanvasUniformBuffer, GpuCanvasVertexAttribute, GpuCanvasVertexBuffer, GpuCanvasVertexLayout,
};
use nux_render_api::{
    GpuCanvasPlan, GpuCanvasShaderArtifact, GpuCanvasShaderEntry, GpuCanvasShaderEntrySelection,
    GpuCanvasShaderProfile, GpuCanvasShaderProvenance, GpuCanvasShaderStage, RenderGpuCanvasShader,
    RenderImage,
};

use crate::shader_asset::ShaderAsset;
use crate::vm::{Error, RendererBindings, Result, ScriptVm};

/// Product GPU-canvas resource fences. These are deliberately below WebGPU's
/// portable minimum limits so malformed authored scripts fail in Rust before
/// reaching a backend allocation or validation path.
pub const MAX_GPU_CANVAS_DIMENSION: u32 = 2_048;
pub const MAX_CPU_BUFFER_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_UNIFORM_BUFFER_BYTES: usize = 64 * 1024;
pub const MAX_VERTEX_BUFFER_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_TOTAL_BUFFER_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_LUAU_VM_MEMORY_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_LUAU_INTERRUPTS_PER_CALL: u32 = 50_000;
pub const MAX_GPU_CANVAS_DRAW_INVOCATIONS: u64 = 1_000_000;
pub const MAX_GPU_CANVAS_VERTEX_BUFFERS: usize = 8;
pub const MAX_GPU_CANVAS_VERTEX_ATTRIBUTES: usize = 16;
pub const MAX_GPU_CANVAS_BIND_GROUPS: u32 = 4;
pub const MAX_GPU_CANVAS_UNIFORM_BINDINGS_PER_GROUP: usize = 8;
pub const MAX_GPU_CANVAS_BINDING_INDEX: u32 = 7;
static NEXT_GPU_TEXTURE_RESOURCE_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Default)]
struct GpuCanvasResourceBudget {
    allocated_buffer_bytes: usize,
}

impl GpuCanvasResourceBudget {
    fn reserve(&mut self, bytes: usize) -> Result<()> {
        let total = self
            .allocated_buffer_bytes
            .checked_add(bytes)
            .ok_or_else(|| Error::runtime("GPU-canvas buffer budget overflow"))?;
        if total > MAX_TOTAL_BUFFER_BYTES {
            return Err(Error::runtime(format!(
                "GPU-canvas scripts may allocate at most {MAX_TOTAL_BUFFER_BYTES} buffer bytes"
            )));
        }
        self.allocated_buffer_bytes = total;
        Ok(())
    }
}

/// Backwards-compatible name for the backend-neutral plan now owned by the
/// renderer API seam.
pub type GpuCanvasDrawPlan = GpuCanvasPlan;

#[derive(Clone)]
struct GpuBuffer {
    usage: GpuBufferUsage,
    immutable: bool,
    bytes: Rc<RefCell<Vec<u8>>>,
    _charge: ore::GpuCharge,
}

impl std::fmt::Debug for GpuBuffer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuBuffer")
            .field("usage", &self.usage)
            .field("immutable", &self.immutable)
            .field("len", &self.bytes.try_borrow().map(|b| b.len()).ok())
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GpuBufferUsage {
    Uniform,
    Vertex,
    Index,
}

struct GpuCanvasTagsInstalled;

const GPU_BUFFER_METHODS_KEY: &str = "nuxie.gpu.buffer.methods";
const GPU_TEXTURE_METHODS_KEY: &str = "nuxie.gpu.texture.methods";
const GPU_CANVAS_METHODS_KEY: &str = "nuxie.gpu.canvas.methods";
const GPU_SNAPSHOT_IMAGE_METHODS_KEY: &str = "nuxie.gpu.snapshot_image.methods";

fn ensure_gpu_canvas_tags(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<GpuCanvasTagsInstalled>().is_some() {
        return Ok(());
    }
    install_methods_and_meta_tag(
        vm,
        userdata_tags::GPU_BUFFER,
        GPU_BUFFER_METHODS_KEY,
        &[("write", gpu_buffer_write as HostFn)],
        &[
            ("__index", gpu_buffer_index as HostFn),
            ("__namecall", gpu_buffer_namecall),
        ],
    )?;
    let tv_mt = vm.create_table()?;
    let tv_index = userdata_tags::create_guarded_host_function(
        vm,
        "GPUTextureView.__index",
        gpu_texture_view_index,
    )?;
    tv_mt.raw_set(vm, "__index", tv_index)?;
    tv_mt.set_readonly(vm, true)?;
    userdata_tags::install_builtin_tag_metatable(vm, userdata_tags::GPU_TEXTURE_VIEW, &tv_mt)?;
    install_marker_tag(vm, userdata_tags::GPU_SAMPLER)?;
    install_methods_and_meta_tag(
        vm,
        userdata_tags::GPU_TEXTURE,
        GPU_TEXTURE_METHODS_KEY,
        &[
            ("view", gpu_texture_view_method as HostFn),
            ("upload", gpu_texture_upload),
        ],
        &[
            ("__index", gpu_texture_index as HostFn),
            ("__namecall", gpu_texture_namecall),
        ],
    )?;
    vm.register_direct_fields::<GpuTexture>(
        userdata_tags::GPU_TEXTURE,
        &[
            ("width", |texture| f64::from(texture.width)),
            ("height", |texture| f64::from(texture.height)),
        ],
    )?;
    install_marker_tag(vm, userdata_tags::GPU_SHADER)?;
    install_method_table_tag(
        vm,
        userdata_tags::GPU_PIPELINE,
        &[(
            "getBindGroupLayout",
            gpu_pipeline_get_bind_group_layout as HostFn,
        )],
        &[("__namecall", gpu_pipeline_namecall)],
    )?;
    install_marker_tag(vm, userdata_tags::GPU_BIND_GROUP_LAYOUT)?;
    install_marker_tag(vm, userdata_tags::GPU_BIND_GROUP)?;
    install_methods_and_meta_tag(
        vm,
        userdata_tags::GPU_CANVAS,
        GPU_CANVAS_METHODS_KEY,
        &[
            ("resize", gpu_canvas_resize as HostFn),
            ("colorView", gpu_canvas_color_view),
            ("beginRenderPass", gpu_canvas_begin_render_pass),
        ],
        &[
            ("__index", gpu_canvas_index as HostFn),
            ("__namecall", gpu_canvas_namecall),
        ],
    )?;
    install_marker_tag(vm, userdata_tags::GPU_CANVAS_IMAGE)?;
    install_methods_and_meta_tag(
        vm,
        userdata_tags::GPU_SNAPSHOT_IMAGE,
        GPU_SNAPSHOT_IMAGE_METHODS_KEY,
        &[("view", snapshot_image_view as HostFn)],
        &[
            ("__index", snapshot_image_index as HostFn),
            ("__namecall", snapshot_image_namecall),
        ],
    )?;
    vm.register_direct_fields::<SnapshotImage>(
        userdata_tags::GPU_SNAPSHOT_IMAGE,
        &[
            ("width", |image| f64::from(image.width)),
            ("height", |image| f64::from(image.height)),
        ],
    )?;
    install_method_table_tag(
        vm,
        userdata_tags::GPU_CANVAS_CONTEXT_BINDINGS,
        &[
            ("gpuCanvas", gpu_context_bindings_canvas as HostFn),
            ("pixelRatio", gpu_context_bindings_pixel_ratio),
            ("image", gpu_context_bindings_image),
            ("shader", gpu_context_bindings_shader),
        ],
        &[("__namecall", gpu_context_bindings_namecall)],
    )?;
    install_method_table_tag(
        vm,
        userdata_tags::GPU_RENDER_PASS,
        &[
            ("setPipeline", gpu_render_pass_set_pipeline as HostFn),
            ("setBindGroup", gpu_render_pass_set_bind_group),
            ("setIndexBuffer", gpu_render_pass_set_index_buffer),
            ("setViewport", gpu_render_pass_set_viewport),
            ("setScissorRect", gpu_render_pass_set_scissor_rect),
            ("setStencilReference", gpu_render_pass_set_stencil_reference),
            ("setBlendColor", gpu_render_pass_set_blend_color),
            ("setVertexBuffer", gpu_render_pass_set_vertex_buffer),
            ("draw", gpu_render_pass_draw),
            ("drawIndexed", gpu_render_pass_draw_indexed),
            ("finish", gpu_render_pass_finish),
        ],
        &[("__namecall", gpu_render_pass_namecall)],
    )?;
    vm.set_app_data(GpuCanvasTagsInstalled);
    Ok(())
}

#[inline(never)]
fn ensure_gpu_canvas_tags_lua(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| ensure_gpu_canvas_tags(vm).map_err(Error::from))
}

#[inline]
fn create_gpu_userdata<T: 'static>(lua: &Lua, value: T, tag: u8) -> Result<AnyUserData> {
    ensure_gpu_canvas_tags_lua(lua)?;
    lua.create_tagged_userdata(value, tag)
}

fn check_gpu_buffer(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<GpuBuffer>>, HostError> {
    check_tagged_userdata::<GpuBuffer>(ctx, 1, userdata_tags::GPU_BUFFER, "GPUBuffer")
}

fn gpu_buffer_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_buffer(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"size".len())? else {
        return push_cached_method(ctx, GPU_BUFFER_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"size" => {
            let bytes = Rc::clone(&borrow_tagged(&cell, "GPUBuffer")?.bytes);
            let size = crate::SafeRefCell::safe_borrow(&*bytes)
                .map_err(Error::into_host)?
                .len();
            ctx.push(size as f64)?;
            Ok(1)
        }
        _ => push_cached_method(ctx, GPU_BUFFER_METHODS_KEY, key),
    }
}

fn gpu_buffer_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"write" => gpu_buffer_write(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of GPUBuffer",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn gpu_buffer_write(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_buffer(ctx)?;
    let source = ctx.get::<vm::Buffer>(2)?;
    let destination_offset = get_arg::<Option<usize>>(ctx, 3)?.unwrap_or(0);
    let source_offset = get_arg::<Option<usize>>(ctx, 4)?.unwrap_or(0);
    let byte_length_arg = get_arg::<Option<usize>>(ctx, 5)?;
    let (immutable, dest_bytes) = {
        let this = borrow_tagged_mut(&cell, "GPUBuffer")?;
        (this.immutable, Rc::clone(&this.bytes))
    };
    if immutable {
        return Err(HostError::new(
            "GPUBuffer:write: buffer was created with immutable=true",
        ));
    }
    let source_len = source.len(ctx)?;
    let Some(source_available) = source_len.checked_sub(source_offset) else {
        return Err(HostError::new(format!(
            "GPUBuffer:write srcOffset {source_offset} exceeds {source_len} source bytes"
        )));
    };
    let byte_length = byte_length_arg.unwrap_or(source_available);
    let source_end = source_offset
        .checked_add(byte_length)
        .ok_or_else(|| HostError::new("GPUBuffer:write source range overflow"))?;
    if source_end > source_len {
        return Err(HostError::new(format!(
            "GPUBuffer:write source range {source_offset}..{source_end} exceeds {source_len} bytes"
        )));
    }
    let destination_len = crate::SafeRefCell::safe_borrow(&*dest_bytes)
        .map_err(Error::into_host)?
        .len();
    let (destination_offset, destination_end) =
        checked_gpu_buffer_write_range(byte_length, destination_offset, destination_len)
            .map_err(Error::into_host)?;
    let mut destination = dest_bytes
        .try_borrow_mut()
        .map_err(|_| HostError::new("GPUBuffer:write: buffer is already borrowed"))?;
    let Some(destination_slice) = destination.get_mut(destination_offset..destination_end) else {
        return Err(HostError::new(format!(
            "GPUBuffer:write range {destination_offset}..{destination_end} exceeds {} bytes",
            destination.len()
        )));
    };
    source.copy_range(ctx, source_offset, destination_slice)?;
    Ok(0)
}

#[derive(Clone)]
struct GpuTexture {
    resource_id: u64,
    lifetime: GpuCanvasResourceLifetime,
    width: u32,
    height: u32,
    depth_or_array_layers: u32,
    format: String,
    texture_type: String,
    render_target: bool,
    sample_count: u32,
    mip_level_count: u32,
    uploads: Rc<RefCell<Vec<GpuCanvasTextureUpload>>>,
    upload_charges: Rc<RefCell<Vec<ore::GpuCharge>>>,
    upload_in_progress: Rc<Cell<bool>>,
    view_in_progress: Rc<Cell<usize>>,
    external_image: Option<Rc<dyn RenderImage>>,
}

impl std::fmt::Debug for GpuTexture {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuTexture")
            .field("resource_id", &self.resource_id)
            .field("lifetime", &self.lifetime)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("depth_or_array_layers", &self.depth_or_array_layers)
            .field("format", &self.format)
            .field("texture_type", &self.texture_type)
            .field("render_target", &self.render_target)
            .field("sample_count", &self.sample_count)
            .field("mip_level_count", &self.mip_level_count)
            .field("uploads", &self.uploads)
            .field("has_external_image", &self.external_image.is_some())
            .finish()
    }
}

#[derive(Debug, Clone)]
struct GpuTextureView {
    texture: Option<GpuTexture>,
    canvas: Option<Rc<RefCell<GpuCanvasState>>>,
    dimension: String,
    base_mip_level: u32,
    mip_level_count: u32,
    base_array_layer: u32,
    array_layer_count: u32,
}

impl GpuTextureView {
    fn format(&self) -> String {
        self.texture
            .as_ref()
            .map(|texture| texture.format.clone())
            .unwrap_or_else(|| "rgba8unorm".into())
    }

    fn to_binding(&self, group: u32, binding: u32) -> Result<GpuCanvasTextureBinding> {
        let texture = self
            .texture
            .as_ref()
            .ok_or_else(|| Error::runtime("the GPU canvas presentation view cannot be sampled"))?;
        Ok(GpuCanvasTextureBinding {
            resource_id: texture.resource_id,
            lifetime: texture.lifetime.clone(),
            group,
            binding,
            width: texture.width,
            height: texture.height,
            depth_or_array_layers: texture.depth_or_array_layers,
            format: texture.format.clone(),
            texture_type: texture.texture_type.clone(),
            render_target: texture.render_target,
            sample_count: texture.sample_count,
            mip_level_count: texture.mip_level_count,
            view_dimension: self.dimension.clone(),
            base_mip_level: self.base_mip_level,
            mip_level_count_in_view: self.mip_level_count,
            base_array_layer: self.base_array_layer,
            array_layer_count: self.array_layer_count,
            uploads: crate::SafeRefCell::safe_borrow(&*texture.uploads)?.clone(),
            external_image: texture.external_image.clone(),
        })
    }

    fn upload_bytes(&self) -> Result<u64> {
        let Some(texture) = self.texture.as_ref() else {
            return Ok(0);
        };
        let uploads = crate::SafeRefCell::safe_borrow(&*texture.uploads)?;
        Ok(uploads.iter().fold(0u64, |acc, upload| {
            acc.saturating_add(upload.bytes.len() as u64)
        }))
    }

    fn to_attachment_view_charged(
        &self,
        lua: &crate::luau::Lua,
        charges: &mut Vec<ore::GpuCharge>,
    ) -> Result<GpuCanvasAttachmentView> {
        if self.canvas.is_some() {
            Ok(GpuCanvasAttachmentView::Canvas)
        } else {
            let upload_bytes = self.upload_bytes()?;
            if upload_bytes > 0 {
                charges.push(ore::charge_gpu_bytes(lua, upload_bytes)?);
            }
            self.to_binding(0, 0).map(GpuCanvasAttachmentView::Texture)
        }
    }

    fn sample_count(&self) -> u32 {
        self.texture
            .as_ref()
            .map_or(1, |texture| texture.sample_count)
    }
}

fn gpu_texture_view_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_tagged_userdata::<GpuTextureView>(
        ctx,
        1,
        userdata_tags::GPU_TEXTURE_VIEW,
        "GPUTextureView",
    )?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"format".len())? else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    match key_bytes.as_slice() {
        b"format" => {
            let format = borrow_tagged(&cell, "GPUTextureView")?.format();
            let s = ctx.create_string(format.as_bytes())?;
            ctx.push(s)?;
            Ok(1)
        }
        _ => {
            ctx.push(vm::Value::Nil)?;
            Ok(1)
        }
    }
}

/// Cached renderer-backed texture occurrence used by pinned `Image:view`.
/// Each property access creates a fresh Lua view userdata while all views keep
/// the same resource identity and retain the exact renderer image.
#[derive(Debug, Clone)]
pub(crate) struct GpuImageView {
    texture: GpuTexture,
}

impl GpuImageView {
    /// A sampleable RGBA8 texture whose one upload is the decoded image, for
    /// direct hosts that have pixels but no renderer image.
    fn from_rgba(width: u32, height: u32, bytes_per_row: u32, rgba: Vec<u8>) -> Self {
        Self {
            texture: GpuTexture {
                resource_id: NEXT_GPU_TEXTURE_RESOURCE_ID.fetch_add(1, Ordering::Relaxed),
                lifetime: GpuCanvasResourceLifetime::new(),
                width,
                height,
                depth_or_array_layers: 1,
                format: "rgba8unorm".into(),
                texture_type: "2d".into(),
                render_target: false,
                sample_count: 1,
                mip_level_count: 1,
                uploads: Rc::new(RefCell::new(vec![GpuCanvasTextureUpload {
                    bytes: rgba,
                    width,
                    height,
                    depth: 1,
                    x: 0,
                    y: 0,
                    z: 0,
                    mip_level: 0,
                    array_layer: 0,
                    bytes_per_row,
                    rows_per_image: height,
                }])),
                upload_charges: Rc::new(RefCell::new(Vec::new())),
                upload_in_progress: Rc::new(Cell::new(false)),
                view_in_progress: Rc::new(Cell::new(0)),
                external_image: None,
            },
        }
    }

    pub(crate) fn create_userdata(&self, lua: &crate::luau::Lua) -> Result<AnyUserData> {
        create_gpu_userdata(
            lua,
            GpuTextureView {
                texture: Some(self.texture.clone()),
                canvas: None,
                dimension: "2d".into(),
                base_mip_level: 0,
                mip_level_count: 1,
                base_array_layer: 0,
                array_layer_count: 1,
            },
            userdata_tags::GPU_TEXTURE_VIEW,
        )
    }
}

fn validate_attachment_canvas(
    view: &GpuTextureView,
    canvas_state: &Rc<RefCell<GpuCanvasState>>,
) -> Result<()> {
    if let Some(state) = &view.canvas {
        if !Rc::ptr_eq(state, canvas_state) {
            return Err(Error::runtime(
                "GPU render-pass canvas view belongs to another GPUCanvas",
            ));
        }
    } else if view
        .texture
        .as_ref()
        .is_none_or(|texture| !texture.render_target)
    {
        return Err(Error::runtime(
            "GPU render-pass external views require renderTarget=true",
        ));
    }
    Ok(())
}

fn record_attachment_sample_count(current: &mut Option<u32>, sample_count: u32) -> Result<()> {
    if current.is_some_and(|current| current != sample_count) {
        return Err(Error::runtime(
            "all GPU render-pass attachments must share one sampleCount",
        ));
    }
    *current = Some(sample_count);
    Ok(())
}

fn decode_clear_color(clear: Option<Table>) -> Result<[f64; 4]> {
    let Some(clear) = clear else {
        return Ok([0.0; 4]);
    };
    if clear.raw_len() != 4 {
        return Err(Error::runtime(
            "GPU clearColor must contain exactly four components",
        ));
    }
    Ok([clear.get(1)?, clear.get(2)?, clear.get(3)?, clear.get(4)?])
}

#[derive(Debug, Clone)]
struct GpuSampler {
    min_filter: String,
    mag_filter: String,
    mipmap_filter: String,
    address_mode_u: String,
    address_mode_v: String,
    address_mode_w: String,
    compare: Option<String>,
    lod_min_clamp: f32,
    lod_max_clamp: f32,
    max_anisotropy: u16,
}

impl GpuSampler {
    fn to_binding(&self, group: u32, binding: u32) -> GpuCanvasSamplerBinding {
        GpuCanvasSamplerBinding {
            group,
            binding,
            min_filter: self.min_filter.clone(),
            mag_filter: self.mag_filter.clone(),
            mipmap_filter: self.mipmap_filter.clone(),
            address_mode_u: self.address_mode_u.clone(),
            address_mode_v: self.address_mode_v.clone(),
            address_mode_w: self.address_mode_w.clone(),
            compare: self.compare.clone(),
            lod_min_clamp: self.lod_min_clamp,
            lod_max_clamp: self.lod_max_clamp,
            max_anisotropy: self.max_anisotropy,
        }
    }
}

fn check_gpu_texture(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<GpuTexture>>, HostError> {
    check_tagged_userdata::<GpuTexture>(ctx, 1, userdata_tags::GPU_TEXTURE, "GPUTexture")
}

fn gpu_texture_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_texture(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"height".len())? else {
        return push_cached_method(ctx, GPU_TEXTURE_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"width" => {
            let width = borrow_tagged(&cell, "GPUTexture")?.width;
            ctx.push(f64::from(width))?;
            Ok(1)
        }
        b"height" => {
            let height = borrow_tagged(&cell, "GPUTexture")?.height;
            ctx.push(f64::from(height))?;
            Ok(1)
        }
        b"format" => {
            let format = borrow_tagged(&cell, "GPUTexture")?.format.clone();
            let s = ctx.create_string(format.as_bytes())?;
            ctx.push(s)?;
            Ok(1)
        }
        _ => push_cached_method(ctx, GPU_TEXTURE_METHODS_KEY, key),
    }
}

fn gpu_texture_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"view" => gpu_texture_view_method(ctx),
        b"upload" => gpu_texture_upload(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of GPUTexture",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn gpu_texture_view_method(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_texture(ctx)?;
    let descriptor_raw = match ctx.value(2)? {
        vm::Value::Nil => None,
        vm::Value::Table(table) => Some(table),
        _ => return Err(ctx.type_error(2, "table")),
    };
    let view = with_lent_lua_result(ctx, |lua| {
        // Hold a shared borrow plus a view-in-progress guard across descriptor
        // evaluation so descriptor `__index` callbacks can still inspect
        // texture properties or create nested views, while re-entrant
        // `texture:upload()` calls are rejected.
        let texture = crate::SafeRefCell::safe_borrow(&*cell)?;
        if texture.upload_in_progress.get() {
            return Err(Error::runtime("GPUTexture is in use"));
        }
        texture
            .view_in_progress
            .set(texture.view_in_progress.get().saturating_add(1));
        struct ViewGuard(Rc<Cell<usize>>);
        impl Drop for ViewGuard {
            fn drop(&mut self) {
                self.0.set(self.0.get().saturating_sub(1));
            }
        }
        let _view_guard = ViewGuard(Rc::clone(&texture.view_in_progress));
        let default_dimension = match texture.texture_type.as_str() {
            "cube" => "cube",
            "3d" => "3d",
            "2d-array" => "2d-array",
            _ => "2d",
        };
        let (dimension, base_mip_level, mip_level_count, base_array_layer, array_layer_count) =
            if let Some(descriptor_raw) = descriptor_raw {
                let descriptor = Table::wrap(lua, descriptor_raw);
                reject_unknown_fields(
                    &descriptor,
                    &[
                        "dimension",
                        "baseMipLevel",
                        "mipCount",
                        "baseLayer",
                        "layerCount",
                    ],
                    "GPUTexture view",
                )?;
                (
                    descriptor
                        .get::<Option<String>>("dimension")?
                        .unwrap_or_else(|| default_dimension.into()),
                    descriptor.get::<Option<u32>>("baseMipLevel")?.unwrap_or(0),
                    descriptor.get::<Option<u32>>("mipCount")?.unwrap_or(0),
                    descriptor.get::<Option<u32>>("baseLayer")?.unwrap_or(0),
                    descriptor.get::<Option<u32>>("layerCount")?.unwrap_or(0),
                )
            } else {
                (default_dimension.into(), 0, 0, 0, 0)
            };
        let (mip_level_count, array_layer_count) = validate_texture_view(
            &texture,
            &dimension,
            base_mip_level,
            mip_level_count,
            base_array_layer,
            array_layer_count,
        )?;
        let cloned_texture = texture.clone();
        Ok(create_gpu_userdata(
            lua,
            GpuTextureView {
                texture: Some(cloned_texture),
                canvas: None,
                dimension,
                base_mip_level,
                mip_level_count,
                base_array_layer,
                array_layer_count,
            },
            userdata_tags::GPU_TEXTURE_VIEW,
        )?
        .raw()
        .clone())
    })?;
    ctx.push(view)?;
    Ok(1)
}

fn gpu_texture_upload(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_texture(ctx)?;
    let descriptor_raw = ctx.get::<vm::Table>(2)?;
    with_lent_lua_result(ctx, |lua| {
        // Hold a shared borrow plus an upload-in-progress guard from
        // descriptor evaluation through enqueueing so descriptor `__index`
        // callbacks can still read `texture.width`/`height`/`format` while
        // re-entrant `texture:upload()` or `texture:view()` calls are rejected.
        let texture = crate::SafeRefCell::safe_borrow(&*cell)?;
        if texture.upload_in_progress.get() || texture.view_in_progress.get() > 0 {
            return Err(Error::runtime("GPUTexture is in use"));
        }
        texture.upload_in_progress.set(true);
        struct UploadGuard(Rc<Cell<bool>>);
        impl Drop for UploadGuard {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let _upload_guard = UploadGuard(Rc::clone(&texture.upload_in_progress));
        let descriptor = Table::wrap(lua, descriptor_raw);
        reject_unknown_fields(
            &descriptor,
            &[
                "data",
                "width",
                "height",
                "depth",
                "x",
                "y",
                "z",
                "mipLevel",
                "layer",
                "bytesPerRow",
                "rowsPerImage",
            ],
            "GPUTexture upload",
        )?;
        let data: LuaBuffer = descriptor.get("data")?;
        // A descriptor with a metatable can run `__index` callbacks while
        // reading the remaining fields and mutate `data` in place; snapshot
        // the bytes upfront in that case while keeping plain descriptors
        // zero-copy through validation.
        let pre_snapshot = if descriptor.metatable().is_some() {
            let charge = ore::charge_gpu_bytes(lua, data.len() as u64)?;
            Some((charge, data.to_vec()))
        } else {
            None
        };
        let mip_level = descriptor.get::<Option<u32>>("mipLevel")?.unwrap_or(0);
        let layer = descriptor.get::<Option<u32>>("layer")?.unwrap_or(0);
        let x = descriptor.get::<Option<u32>>("x")?.unwrap_or(0);
        let y = descriptor.get::<Option<u32>>("y")?.unwrap_or(0);
        let z = descriptor.get::<Option<u32>>("z")?.unwrap_or(0);
        let width = descriptor.get::<Option<u32>>("width")?.unwrap_or(0);
        let height = descriptor.get::<Option<u32>>("height")?.unwrap_or(0);
        let depth = descriptor.get::<Option<u32>>("depth")?.unwrap_or(1);
        let bytes_per_row = descriptor.get::<Option<u32>>("bytesPerRow")?.unwrap_or(0);
        let rows_per_image = descriptor.get::<Option<u32>>("rowsPerImage")?.unwrap_or(0);
        let texture_desc = nux_ore_metal::types::TextureDesc {
            width: texture.width,
            height: texture.height,
            depthOrArrayLayers: texture.depth_or_array_layers,
            format: ore::texture_format_for_host(&texture.format)?,
            r#type: ore::texture_type_for_host(&texture.texture_type)?,
            renderTarget: texture.render_target,
            numMipmaps: texture.mip_level_count,
            sampleCount: texture.sample_count,
            label: None,
        };
        let normalize = |bytes: &[u8]| {
            let data_desc = nux_ore_metal::types::TextureDataDesc {
                data: Some(bytes),
                dataSize: bytes.len() as u32,
                mipLevel: mip_level,
                layer,
                x,
                y,
                z,
                width,
                height,
                depth,
                bytesPerRow: bytes_per_row,
                rowsPerImage: rows_per_image,
            };
            nux_ore_metal::texture::normalizeTextureUploadForDesc(&texture_desc, &data_desc)
                .map(|desc| {
                    (
                        desc.width,
                        desc.height,
                        desc.depth,
                        desc.x,
                        desc.y,
                        desc.z,
                        desc.mipLevel,
                        desc.layer,
                        desc.bytesPerRow,
                        desc.rowsPerImage,
                        bytes.len(),
                    )
                })
                .map_err(|error| Error::runtime(error.to_string()))
        };
        let (normalized, charge, bytes) = match pre_snapshot {
            Some((charge, bytes)) => (normalize(&bytes)?, charge, bytes),
            None => {
                let normalized = data.with_bytes(normalize)??;
                let charge = ore::charge_gpu_bytes(lua, normalized.10 as u64)?;
                (normalized, charge, data.to_vec())
            }
        };
        let (
            width,
            height,
            depth,
            x,
            y,
            z,
            mip_level,
            array_layer,
            bytes_per_row,
            rows_per_image,
            _,
        ) = normalized;
        let upload = GpuCanvasTextureUpload {
            width,
            height,
            depth,
            x,
            y,
            z,
            mip_level,
            array_layer,
            bytes_per_row,
            rows_per_image,
            bytes,
        };
        texture
            .uploads
            .try_borrow_mut()
            .map_err(|_| Error::runtime("GPUTexture:upload: texture uploads are busy"))?
            .push(upload);
        texture
            .upload_charges
            .try_borrow_mut()
            .map_err(|_| Error::runtime("GPUTexture:upload: texture charges are busy"))?
            .push(charge);
        Ok(())
    })?;
    Ok(0)
}

fn validate_texture_view(
    texture: &GpuTexture,
    dimension: &str,
    base_mip_level: u32,
    mip_level_count: u32,
    base_array_layer: u32,
    array_layer_count: u32,
) -> Result<(u32, u32)> {
    use nux_ore_metal::types::{TextureViewDesc, TextureViewDimension};
    let dimension = match dimension {
        "2d" => TextureViewDimension::texture2D,
        "cube" => TextureViewDimension::cube,
        "3d" => TextureViewDimension::texture3D,
        "2d-array" => TextureViewDimension::array2D,
        _ => {
            return Err(Error::runtime(format!(
                "invalid GPUTextureView dimension '{dimension}'"
            )));
        }
    };
    // This collector owns the texture metadata; actual ORE resource existence
    // is checked by ContextApi, while the range normalization is shared here.
    let desc = nux_ore_metal::context::normalizeTextureView(
        &TextureViewDesc {
            dimension,
            baseMipLevel: base_mip_level,
            mipCount: mip_level_count,
            baseLayer: base_array_layer,
            layerCount: array_layer_count,
            ..TextureViewDesc::default()
        },
        texture.mip_level_count,
        match texture.texture_type.as_str() {
            "cube" => 6,
            "2d-array" => texture.depth_or_array_layers,
            _ => 1,
        },
    )
    .map_err(Error::runtime)?;
    Ok((desc.mipCount, desc.layerCount))
}

fn checked_gpu_buffer_write_range(
    source_len: usize,
    offset: usize,
    destination_len: usize,
) -> Result<(usize, usize)> {
    let end = offset
        .checked_add(source_len)
        .ok_or_else(|| Error::runtime("GPUBuffer:write byte range overflow"))?;
    if end > destination_len {
        return Err(Error::runtime(format!(
            "GPUBuffer:write range {offset}..{end} exceeds {destination_len} bytes"
        )));
    }
    Ok((offset, end))
}

#[derive(Clone)]
struct GpuShader {
    name: String,
    entries: Vec<GpuCanvasShaderEntry>,
    module: Option<Arc<dyn RenderGpuCanvasShader>>,
}

impl std::fmt::Debug for GpuShader {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuShader")
            .field("name", &self.name)
            .field("entries", &self.entries)
            .field("has_module", &self.module.is_some())
            .finish()
    }
}

#[derive(Debug, Clone)]
struct GpuPipeline {
    vertex_shader: GpuShader,
    fragment_shader: Option<GpuShader>,
    vertex_entry: GpuCanvasShaderEntrySelection,
    fragment_entry: Option<GpuCanvasShaderEntrySelection>,
    vertex_layouts: Vec<GpuCanvasVertexLayout>,
    state: GpuCanvasPipelineState,
    bind_group_layouts: Vec<GpuBindGroupLayout>,
    explicit_bind_group_layouts: bool,
}

fn check_gpu_pipeline(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<GpuPipeline>>, HostError> {
    check_tagged_userdata::<GpuPipeline>(ctx, 1, userdata_tags::GPU_PIPELINE, "GPUPipeline")
}

fn gpu_pipeline_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"getBindGroupLayout" => gpu_pipeline_get_bind_group_layout(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of GPUPipeline",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn gpu_pipeline_get_bind_group_layout(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_pipeline(ctx)?;
    let group = get_arg::<u32>(ctx, 2)?;
    let layout = {
        let this = borrow_tagged(&cell, "GPUPipeline")?;
        if this.explicit_bind_group_layouts {
            return Err(HostError::new(
                "getBindGroupLayout: pipeline uses explicit bindGroupLayouts",
            ));
        }
        this.bind_group_layouts
            .iter()
            .find(|layout| layout.group == group)
            .cloned()
            .ok_or_else(|| {
                HostError::new(format!(
                    "getBindGroupLayout: group {group} not present in shader"
                ))
            })?
    };
    let ud =
        userdata_tags::create_tagged_userdata(ctx, layout, userdata_tags::GPU_BIND_GROUP_LAYOUT)?;
    ctx.push(ud)?;
    Ok(1)
}

#[derive(Debug, Clone)]
struct GpuBindGroupLayout {
    group: u32,
    dynamic_uniform_bindings: Vec<u32>,
}

#[derive(Debug, Clone)]
struct GpuUniformBinding {
    binding: u32,
    buffer: GpuBuffer,
    offset: usize,
    size: usize,
}

#[derive(Debug, Clone)]
struct GpuTextureBinding {
    binding: u32,
    view: GpuTextureView,
}

#[derive(Debug, Clone)]
struct GpuSamplerResourceBinding {
    binding: u32,
    sampler: GpuSampler,
}

#[derive(Debug, Clone)]
struct GpuBindGroup {
    group: u32,
    uniforms: Vec<GpuUniformBinding>,
    textures: Vec<GpuTextureBinding>,
    samplers: Vec<GpuSamplerResourceBinding>,
    dynamic_uniform_bindings: Vec<u32>,
}

struct CompletedGpuCanvasPass {
    vertex_shader: Option<GpuShader>,
    fragment_shader: Option<GpuShader>,
    pipelines: Vec<CompletedGpuCanvasPipeline>,
    plan: GpuCanvasDrawPlan,
    retained_charges: Vec<ore::GpuCharge>,
}

impl std::fmt::Debug for CompletedGpuCanvasPass {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CompletedGpuCanvasPass")
            .field("vertex_shader", &self.vertex_shader)
            .field("fragment_shader", &self.fragment_shader)
            .field("pipelines", &self.pipelines)
            .field("plan", &self.plan)
            .finish()
    }
}

#[derive(Debug)]
struct CompletedGpuCanvasPipeline {
    vertex_shader: GpuShader,
    fragment_shader: Option<GpuShader>,
    plan: GpuCanvasPipelinePlan,
}

#[derive(Default)]
struct GpuCanvasState {
    width: u32,
    height: u32,
    unfinished_passes: usize,
    completed: Option<CompletedGpuCanvasPass>,
    image: Option<Box<dyn RenderImage>>,
}

impl std::fmt::Debug for GpuCanvasState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuCanvasState")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("unfinished_passes", &self.unfinished_passes)
            .field("completed", &self.completed)
            .field("has_image", &self.image.is_some())
            .finish()
    }
}

#[derive(Debug, Clone)]
struct GpuCanvas {
    state: Rc<RefCell<GpuCanvasState>>,
}

fn check_gpu_canvas(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<GpuCanvas>>, HostError> {
    check_tagged_userdata::<GpuCanvas>(ctx, 1, userdata_tags::GPU_CANVAS, "GPUCanvas")
}

fn gpu_canvas_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_canvas(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"height".len())? else {
        return push_cached_method(ctx, GPU_CANVAS_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"image" => {
            let state = Rc::clone(&borrow_tagged(&cell, "GPUCanvas")?.state);
            let has_image = crate::SafeRefCell::safe_borrow(&*state)
                .map_err(Error::into_host)?
                .image
                .is_some();
            if !has_image {
                ctx.push(vm::Value::Nil)?;
                return Ok(1);
            }
            let ud = userdata_tags::create_tagged_userdata(
                ctx,
                GpuCanvasImage { state },
                userdata_tags::GPU_CANVAS_IMAGE,
            )?;
            ctx.push(ud)?;
            Ok(1)
        }
        b"width" => {
            let state = Rc::clone(&borrow_tagged(&cell, "GPUCanvas")?.state);
            let width = crate::SafeRefCell::safe_borrow(&*state)
                .map_err(Error::into_host)?
                .width;
            ctx.push(f64::from(width))?;
            Ok(1)
        }
        b"height" => {
            let state = Rc::clone(&borrow_tagged(&cell, "GPUCanvas")?.state);
            let height = crate::SafeRefCell::safe_borrow(&*state)
                .map_err(Error::into_host)?
                .height;
            ctx.push(f64::from(height))?;
            Ok(1)
        }
        b"format" => {
            let s = ctx.create_string(b"rgba8unorm")?;
            ctx.push(s)?;
            Ok(1)
        }
        _ => push_cached_method(ctx, GPU_CANVAS_METHODS_KEY, key),
    }
}

fn gpu_canvas_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"resize" => gpu_canvas_resize(ctx),
        b"colorView" => gpu_canvas_color_view(ctx),
        b"beginRenderPass" => gpu_canvas_begin_render_pass(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of GPUCanvas",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn gpu_canvas_resize(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_canvas(ctx)?;
    let width = get_arg::<u32>(ctx, 2)?;
    let height = get_arg::<u32>(ctx, 3)?;
    if width > MAX_GPU_CANVAS_DIMENSION || height > MAX_GPU_CANVAS_DIMENSION {
        return Err(HostError::new(format!(
            "GPUCanvas:resize dimensions must be at most {MAX_GPU_CANVAS_DIMENSION}"
        )));
    }
    let this = borrow_tagged_mut(&cell, "GPUCanvas")?;
    let state_rc = Rc::clone(&this.state);
    let mut state = crate::SafeRefCell::safe_borrow_mut(&*state_rc).map_err(Error::into_host)?;
    state.width = width;
    state.height = height;
    let dropped_image = if width == 0 || height == 0 {
        state.image.take()
    } else {
        None
    };
    if let Some(image) = dropped_image {
        with_lent_vm_result(ctx, move || {
            drop(image);
            Ok(())
        })?;
    }
    Ok(0)
}

fn gpu_canvas_color_view(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_canvas(ctx)?;
    let state_rc = Rc::clone(&borrow_tagged(&cell, "GPUCanvas")?.state);
    {
        let state = crate::SafeRefCell::safe_borrow(&*state_rc).map_err(Error::into_host)?;
        if state.width == 0 || state.height == 0 {
            return Err(HostError::new(
                "GPUCanvas:colorView requires a non-zero canvas size",
            ));
        }
    }
    let ud = userdata_tags::create_tagged_userdata(
        ctx,
        GpuTextureView {
            texture: None,
            canvas: Some(state_rc),
            dimension: "2d".into(),
            base_mip_level: 0,
            mip_level_count: 1,
            base_array_layer: 0,
            array_layer_count: 1,
        },
        userdata_tags::GPU_TEXTURE_VIEW,
    )?;
    ctx.push(ud)?;
    Ok(1)
}

fn gpu_canvas_begin_render_pass(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_canvas(ctx)?;
    let descriptor_raw = ctx.get::<vm::Table>(2)?;
    let (pass, state_rc) = with_lent_lua_result(ctx, |lua| {
        // Hold a shared borrow of the canvas while evaluating the pass
        // descriptor so a re-entrant `__index` cannot resize it before the
        // pass binds the canvas state.
        let this = crate::SafeRefCell::safe_borrow(&*cell)?;
        let state_rc = Rc::clone(&this.state);
        let descriptor = Table::wrap(lua, descriptor_raw);
        reject_unknown_fields(
            &descriptor,
            &["color", "depthStencil", "label"],
            "GPU render-pass descriptor",
        )?;
        // The direct path has no renderer loan to pass on.
        let label = ore::string(&descriptor, &mut None, "label")?;
        let mut sample_count = None;
        let mut color_attachments = Vec::new();
        let mut attachment_charges = Vec::new();
        if let Some(colors) = descriptor.get::<Option<Table>>("color")? {
            if colors.raw_len() > 4 {
                return Err(Error::runtime(
                    "GPU render pass supports at most four color attachments",
                ));
            }
            for color in colors.sequence_values::<Table>() {
                let color = color?;
                reject_unknown_fields(
                    &color,
                    &["view", "resolveTarget", "loadOp", "storeOp", "clearColor"],
                    "GPU color attachment",
                )?;
                let view = match color.get::<Option<AnyUserData>>("view")? {
                    Some(view) => view.borrow::<GpuTextureView>()?.clone(),
                    None => GpuTextureView {
                        texture: None,
                        canvas: Some(Rc::clone(&state_rc)),
                        dimension: "2d".into(),
                        base_mip_level: 0,
                        mip_level_count: 1,
                        base_array_layer: 0,
                        array_layer_count: 1,
                    },
                };
                validate_attachment_canvas(&view, &state_rc)?;
                record_attachment_sample_count(&mut sample_count, view.sample_count())?;
                let resolve_target = color
                    .get::<Option<AnyUserData>>("resolveTarget")?
                    .map(|target| {
                        let target = target.borrow::<GpuTextureView>()?;
                        validate_attachment_canvas(&target, &state_rc)?;
                        if view.sample_count() == 1 {
                            return Err(Error::runtime(
                                "GPU color resolveTarget requires a multisampled source view",
                            ));
                        }
                        if target.sample_count() != 1 {
                            return Err(Error::runtime(
                                "GPU color resolveTarget must have sampleCount=1",
                            ));
                        }
                        if target.format() != view.format() {
                            return Err(Error::runtime(
                                "GPU color resolveTarget format must match its source view",
                            ));
                        }
                        target.to_attachment_view_charged(lua, &mut attachment_charges)
                    })
                    .transpose()?;
                let load_op = optional_enum(&color, "loadOp", "clear", &["clear", "load"])?;
                let store_op = optional_enum(&color, "storeOp", "", &["store", "discard"])?;
                let clear_color = decode_clear_color(color.get::<Option<Table>>("clearColor")?)?;
                color_attachments.push(GpuCanvasColorAttachment {
                    view: view.to_attachment_view_charged(lua, &mut attachment_charges)?,
                    resolve_target,
                    load_op,
                    store_op,
                    clear_color,
                });
            }
        }
        let depth_stencil_attachment = descriptor
            .get::<Option<Table>>("depthStencil")?
            .map(|depth| {
                reject_unknown_fields(
                    &depth,
                    &["view", "depthLoadOp", "depthStoreOp", "depthClearValue"],
                    "GPU depth/stencil attachment",
                )?;
                let view: AnyUserData = depth.get("view")?;
                let view = view.borrow::<GpuTextureView>()?;
                validate_attachment_canvas(&view, &state_rc)?;
                if !view.format().starts_with("depth") {
                    return Err(Error::runtime(
                        "GPU depth/stencil attachment requires a depth texture view",
                    ));
                }
                record_attachment_sample_count(&mut sample_count, view.sample_count())?;
                let attachment_view =
                    view.to_attachment_view_charged(lua, &mut attachment_charges)?;
                let depth_load_op =
                    optional_enum(&depth, "depthLoadOp", "clear", &["clear", "load"])?;
                let depth_store_op =
                    optional_enum(&depth, "depthStoreOp", "", &["store", "discard"])?;
                let depth_clear_value = depth.get::<Option<f32>>("depthClearValue")?.unwrap_or(1.0);
                Ok(GpuCanvasDepthStencilAttachment {
                    view: attachment_view,
                    depth_load_op,
                    depth_store_op,
                    depth_clear_value,
                })
            })
            .transpose()?;
        if color_attachments.is_empty() && depth_stencil_attachment.is_none() {
            return Err(Error::runtime(
                "GPU render pass requires at least one color or depth/stencil attachment",
            ));
        }
        let next_unfinished = crate::SafeRefCell::safe_borrow(&*state_rc)?
            .unfinished_passes
            .checked_add(1)
            .ok_or_else(|| Error::runtime("GPU render-pass count overflow"))?;
        drop(this);
        let pass_ud = create_gpu_userdata(
            lua,
            GpuRenderPass {
                label,
                state: Rc::clone(&state_rc),
                color_attachments,
                depth_stencil_attachment,
                attachment_charges,
                sample_count: sample_count.unwrap_or(1),
                pipeline: None,
                bind_groups: BTreeMap::new(),
                dynamic_offsets: BTreeMap::new(),
                vertex_buffers: BTreeMap::new(),
                index_buffer: None,
                draws: Vec::new(),
                pass_state: GpuCanvasPassState::default(),
                finished: false,
            },
            userdata_tags::GPU_RENDER_PASS,
        )?
        .raw()
        .clone();
        crate::SafeRefCell::safe_borrow_mut(&*state_rc)?.unfinished_passes = next_unfinished;
        Ok((pass_ud, state_rc))
    })?;
    if let Err(err) = ctx.push(pass) {
        if let Ok(mut state) = state_rc.try_borrow_mut() {
            state.unfinished_passes = state.unfinished_passes.saturating_sub(1);
        }
        return Err(err);
    }
    Ok(1)
}

#[derive(Debug, Clone)]
pub(crate) struct GpuCanvasImage {
    state: Rc<RefCell<GpuCanvasState>>,
}

pub(crate) struct RegisteredGpuCanvasShaderAsset {
    asset: RegisteredGpuCanvasShaderAssetState,
    provenance: Option<GpuCanvasShaderProvenance>,
    decoded: Option<(GpuCanvasShaderProfile, GpuCanvasShaderArtifact)>,
    prepared_module: Option<PreparedGpuCanvasShader>,
}

struct PreparedGpuCanvasShader {
    // Retaining the context also prevents its allocation identity being reused
    // while the prepared module still names that device.
    context: nux_render_api::OreContextHandle,
    profile: GpuCanvasShaderProfile,
    module: Arc<dyn RenderGpuCanvasShader>,
}

struct SelectedShaderContext {
    context: nux_render_api::OreContextHandle,
    profile: GpuCanvasShaderProfile,
    factory_matches: bool,
}

impl SelectedShaderContext {
    fn new(bindings: &RendererBindings) -> Option<Self> {
        // lua_gpu.cpp obtains both the shader target and modules from the
        // selected ORE context, which may override the construction factory.
        let context = bindings.ore_context()?;
        let profile = profile_for_target(context.try_borrow().ok()?.shaderTarget());
        let factory_matches = bindings
            .with_factory(|factory| {
                Ok(factory.ore().is_some_and(|factory_context| {
                    Rc::ptr_eq(&context, &factory_context)
                        && factory.gpu_canvas_shader_profile() == profile
                }))
            })
            .unwrap_or(false);
        Some(Self {
            context,
            profile,
            factory_matches,
        })
    }

    fn matches(&self, prepared: &PreparedGpuCanvasShader) -> bool {
        self.factory_matches
            && self.profile == prepared.profile
            && Rc::ptr_eq(&self.context, &prepared.context)
    }
}

impl std::fmt::Debug for RegisteredGpuCanvasShaderAsset {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RegisteredGpuCanvasShaderAsset")
            .field("asset", &self.asset)
            .field("decoded", &self.decoded)
            .field("module_prepared", &self.prepared_module.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
enum RegisteredGpuCanvasShaderAssetState {
    Valid(ShaderAsset),
    Invalid(String),
}

impl RegisteredGpuCanvasShaderAsset {
    fn decoded_payload_identity(&self) -> Option<&[u8]> {
        None
    }

    fn resolved_payload_matches(
        &mut self,
        name: &str,
        profile: GpuCanvasShaderProfile,
        payload: Option<&[u8]>,
    ) -> bool {
        self.resolve(name, profile).is_ok() && self.decoded_payload_identity() == payload
    }

    pub(crate) fn new(
        name: &str,
        payload: &[u8],
        provenance: Option<GpuCanvasShaderProvenance>,
    ) -> Self {
        let asset = match ShaderAsset::decode(name, payload) {
            Ok(asset) => RegisteredGpuCanvasShaderAssetState::Valid(asset),
            Err(error) => RegisteredGpuCanvasShaderAssetState::Invalid(format!(
                "ShaderAsset '{name}' neutral decode failed: {error}"
            )),
        };
        Self {
            asset,
            provenance,
            decoded: None,
            prepared_module: None,
        }
    }

    fn resolve(
        &mut self,
        name: &str,
        profile: GpuCanvasShaderProfile,
    ) -> Result<&GpuCanvasShaderArtifact> {
        let cached = self
            .decoded
            .as_ref()
            .is_some_and(|(decoded, _)| *decoded == profile);
        match &mut self.asset {
            RegisteredGpuCanvasShaderAssetState::Valid(asset) => {
                if !cached {
                    self.decoded = Some((
                        profile,
                        asset.decode_for_profile(name, profile, self.provenance.clone())?,
                    ));
                    self.prepared_module = None;
                }
            }
            RegisteredGpuCanvasShaderAssetState::Invalid(error) => {
                if !cached {
                    return Err(Error::runtime(error.clone()));
                }
            }
        }
        self.decoded
            .as_ref()
            .map(|(_, shader)| shader)
            .ok_or_else(|| {
                Error::runtime(format!(
                    "GPU-canvas shader '{name}' resolved without a decoded shader"
                ))
            })
    }
}

/// An error's own words, without the VM's "runtime error: " prefix.
fn reason_of(error: &Error) -> String {
    match error {
        Error::RuntimeError(message) => message.clone(),
        other => other.to_string(),
    }
}

pub(crate) type ImportedGpuCanvasShaderAssetOwner = Rc<RefCell<RegisteredGpuCanvasShaderAsset>>;

#[derive(Debug, Clone)]
pub(crate) struct ImportedGpuCanvasShaderAssetEntry {
    pub(crate) name: String,
    pub(crate) short_name: String,
    pub(crate) owner: ImportedGpuCanvasShaderAssetOwner,
}

pub(crate) type ImportedGpuCanvasShaderAssets = Rc<RefCell<Vec<ImportedGpuCanvasShaderAssetEntry>>>;

/// The one shader a direct snapshot program is given. It takes the name of
/// the first `context:shader(name)` request, so a script asks for its shader
/// by the name it is linked under; any other name finds no shader.
#[derive(Debug, Default)]
struct DirectGpuCanvasShader {
    entries: Vec<GpuCanvasShaderEntry>,
    name: RefCell<Option<String>>,
}

#[derive(Debug, Clone)]
enum GpuCanvasShaderCatalog {
    Direct(Rc<DirectGpuCanvasShader>),
    Imported(ImportedGpuCanvasShaderAssets),
}

impl GpuCanvasShaderCatalog {
    /// The shader `context:shader(name)` returns, or why it returns nil.
    fn shader(
        &self,
        lua: &crate::luau::Lua,
        name: &str,
        renderer_bindings: Option<&RendererBindings>,
    ) -> std::result::Result<GpuShader, String> {
        match self {
            Self::Direct(shader) => {
                if shader.entries.is_empty() {
                    return Err("this program was given no shader".to_owned());
                }
                let mut bound = shader
                    .name
                    .try_borrow_mut()
                    .map_err(|_| "shader name is already borrowed".to_owned())?;
                let bound = bound.get_or_insert_with(|| name.to_owned());
                if bound != name {
                    return Err(format!("this program's shader is linked as \"{bound}\""));
                }
                Ok(GpuShader {
                    name: name.to_owned(),
                    entries: shader.entries.clone(),
                    module: None,
                })
            }
            Self::Imported(shaders) => {
                let reference = crate::vm::lua_blob::ScopedAssetReference::new(lua, name);
                let mut best_rank = 0;
                let mut selected = None;
                for entry in shaders
                    .try_borrow()
                    .map_err(|_| "shader catalog is already borrowed".to_owned())?
                    .iter()
                {
                    let rank = reference.rank(&entry.name, &entry.short_name);
                    if rank > best_rank {
                        best_rank = rank;
                        selected = Some((entry.name.clone(), Rc::clone(&entry.owner)));
                    }
                }
                let Some((registered_name, owner)) = selected else {
                    let names = shaders
                        .try_borrow()
                        .map_err(|_| "shader catalog is already borrowed".to_owned())?
                        .iter()
                        .map(|entry| format!("\"{}\"", entry.name))
                        .collect::<Vec<_>>();
                    return Err(if names.is_empty() {
                        "found no shader; this file has no shaders".to_owned()
                    } else {
                        format!(
                            "found no shader with that name; available: {}",
                            names.join(", ")
                        )
                    });
                };
                let no_device = || "this renderer has no GPU device for shaders".to_owned();
                let bindings = renderer_bindings.ok_or_else(no_device)?;
                let selected = SelectedShaderContext::new(bindings).ok_or_else(no_device)?;
                let mut owner = owner
                    .try_borrow_mut()
                    .map_err(|_| "shader asset owner is already borrowed".to_owned())?;
                let shader = owner
                    .resolve(&registered_name, selected.profile)
                    .map_err(|error| reason_of(&error))?
                    .clone();
                if shader.entries().is_empty() {
                    return Err(format!(
                        "it has no entry points for this renderer's {:?} backend",
                        selected.profile
                    ));
                }
                if owner
                    .prepared_module
                    .as_ref()
                    .is_some_and(|prepared| !selected.matches(prepared))
                {
                    owner.prepared_module = None;
                }
                let prepared_module = owner
                    .prepared_module
                    .as_ref()
                    .map(|prepared| prepared.module.clone());
                drop(owner);
                let failed = |error: Error| format!("it did not compile: {}", reason_of(&error));
                let module: Arc<dyn RenderGpuCanvasShader> = if !selected.factory_matches {
                    let anchor: Rc<dyn std::any::Any> = Rc::new(selected.context.clone());
                    // `RenderGpuCanvasShader` is returned behind `Arc` by the renderer API
                    // while `ExactGpuCanvasShaderOccurrence` stays single-threaded on the VM thread.
                    #[allow(clippy::arc_with_non_send_sync)]
                    Arc::new(
                        ExactGpuCanvasShaderOccurrence::compile(
                            &mut *selected
                                .context
                                .try_borrow_mut()
                                .map_err(|_| "GPU context is already borrowed".to_owned())?,
                            selected.profile,
                            &shader,
                            anchor,
                        )
                        .map_err(|error| failed(Error::runtime(error)))?,
                    )
                } else if let Some(prepared_module) = prepared_module {
                    bindings
                        .with_factory(|factory| {
                            factory
                                .make_gpu_canvas_shader_occurrence(&prepared_module)
                                .map_err(|error| Error::runtime(error.to_string()))
                        })
                        .map_err(failed)?
                } else {
                    bindings
                        .with_factory(|factory| {
                            factory
                                .make_gpu_canvas_shader_artifact(&shader)
                                .map_err(|error| Error::runtime(error.to_string()))
                        })
                        .map_err(failed)?
                };
                Ok(GpuShader {
                    name: name.to_owned(),
                    entries: shader.entries().to_vec(),
                    module: Some(module),
                })
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct GpuCanvasContextBindings {
    canvases: Rc<RefCell<Vec<Rc<RefCell<GpuCanvasState>>>>>,
    shaders: GpuCanvasShaderCatalog,
    renderer_bindings: Option<RendererBindings>,
    /// Decoded images a direct host supplies for `context:image(name)`.
    /// Imported files resolve images through their view-model context.
    snapshot_images: Option<Rc<SnapshotImages>>,
}

/// Decoded RGBA8 pixels for one image a direct-host program can sample.
#[derive(Clone, Debug)]
pub struct GpuCanvasSnapshotImage {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Default)]
struct SnapshotImages {
    by_name: BTreeMap<String, (u32, u32, GpuImageView)>,
    missed: RefCell<BTreeSet<String>>,
}

/// `context:image(name)` in a direct-host program: `width`, `height`, and
/// `view()` bound as a texture in a GPU pass. The draw renderer there records
/// nothing, so `renderer:drawImage` with it is a no-op.
struct SnapshotImage {
    width: u32,
    height: u32,
    view: GpuImageView,
}

fn check_snapshot_image(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<SnapshotImage>>, HostError> {
    check_tagged_userdata::<SnapshotImage>(
        ctx,
        1,
        userdata_tags::GPU_SNAPSHOT_IMAGE,
        "SnapshotImage",
    )
}

fn snapshot_image_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_snapshot_image(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"height".len())? else {
        return push_cached_method(ctx, GPU_SNAPSHOT_IMAGE_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"width" => {
            let width = borrow_tagged(&cell, "SnapshotImage")?.width;
            ctx.push(f64::from(width))?;
            Ok(1)
        }
        b"height" => {
            let height = borrow_tagged(&cell, "SnapshotImage")?.height;
            ctx.push(f64::from(height))?;
            Ok(1)
        }
        _ => push_cached_method(ctx, GPU_SNAPSHOT_IMAGE_METHODS_KEY, key),
    }
}

fn snapshot_image_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"view" => snapshot_image_view(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of SnapshotImage",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn snapshot_image_view(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_snapshot_image(ctx)?;
    let view = borrow_tagged(&cell, "SnapshotImage")?.view.clone();
    let ud = with_lent_lua_result(ctx, |lua| Ok(view.create_userdata(lua)?.raw().clone()))?;
    ctx.push(ud)?;
    Ok(1)
}

impl GpuCanvasContextBindings {
    /// Resolve every imported physical shader module before browser script
    /// execution enters the synchronous C++-shaped generator/draw lifecycle.
    pub(crate) async fn prepare_imported_shaders_async(&self) -> Result<()> {
        let GpuCanvasShaderCatalog::Imported(shaders) = &self.shaders else {
            return Ok(());
        };
        let Some(bindings) = self.renderer_bindings.as_ref() else {
            return Ok(());
        };
        let entries = crate::SafeRefCell::safe_borrow(&**shaders)?.clone();
        for entry in entries {
            let Some(selected) = SelectedShaderContext::new(bindings) else {
                continue;
            };
            // Async preparation belongs to the selected factory/device only.
            // Recorder overrides compile directly on that recorder at lookup.
            if !selected.factory_matches {
                continue;
            }
            let (shader, payload_identity) = {
                let mut owner = crate::SafeRefCell::safe_borrow_mut(&*entry.owner)?;
                // Resolve first: a cached device module cannot hide a later
                // asset refusal or replacement.
                let shader = match owner.resolve(&entry.name, selected.profile) {
                    Ok(shader) => shader.clone(),
                    Err(_) => continue,
                };
                if owner
                    .prepared_module
                    .as_ref()
                    .is_some_and(|prepared| selected.matches(prepared))
                {
                    continue;
                }
                // A resolved asset is Native or Valid, both of which have a
                // handle; an asset without one is skipped like a failed resolve.
                owner.prepared_module = None;
                let payload_identity = owner.decoded_payload_identity().map(<[u8]>::to_vec);
                drop(owner);
                (shader, payload_identity)
            };
            let load = bindings
                .with_factory(|factory| Ok(factory.load_gpu_canvas_shader_artifact(&shader)))?;
            if let Ok(module) = load.resolve().await {
                let prepared = PreparedGpuCanvasShader {
                    context: selected.context,
                    profile: selected.profile,
                    module,
                };
                // A device/recorder can be replaced while the browser awaits
                // validation. Never publish a module into the new route.
                if !SelectedShaderContext::new(bindings)
                    .is_some_and(|current| current.matches(&prepared))
                {
                    continue;
                }
                let mut owner = crate::SafeRefCell::safe_borrow_mut(&*entry.owner)?;
                // A late asset decode can complete while compilation awaits.
                // Never attach A's module to B's currently decoded metadata.
                if owner.resolved_payload_matches(
                    &entry.name,
                    prepared.profile,
                    payload_identity.as_deref(),
                ) {
                    owner.prepared_module = Some(prepared);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn canvas_userdata(&self, lua: &crate::luau::Lua) -> Result<AnyUserData> {
        self.canvas_userdata_with_size(lua, 0, 0)
    }

    pub(crate) fn canvas_userdata_with_size(
        &self,
        lua: &crate::luau::Lua,
        width: u32,
        height: u32,
    ) -> Result<AnyUserData> {
        if let Some(bindings) = self.renderer_bindings.as_ref() {
            return ore::Canvas::create(lua, bindings.clone(), width, height);
        }
        if width > MAX_GPU_CANVAS_DIMENSION || height > MAX_GPU_CANVAS_DIMENSION {
            return Err(Error::runtime(format!(
                "GPUCanvas:resize dimensions must be at most {MAX_GPU_CANVAS_DIMENSION}"
            )));
        }
        let state = Rc::new(RefCell::new(GpuCanvasState {
            width,
            height,
            ..GpuCanvasState::default()
        }));
        crate::SafeRefCell::safe_borrow_mut(&*self.canvases)?.push(Rc::clone(&state));
        create_gpu_userdata(lua, GpuCanvas { state }, userdata_tags::GPU_CANVAS)
    }

    pub(crate) fn shader_userdata(
        &self,
        lua: &crate::luau::Lua,
        name: String,
    ) -> Result<MultiValue> {
        let shader = match self
            .shaders
            .shader(lua, &name, self.renderer_bindings.as_ref())
        {
            Ok(shader) => shader,
            Err(reason) => {
                crate::vm::lua_image::report_shader_lookup_miss(lua, &name, &reason);
                return Ok(MultiValue::new());
            }
        };
        if self.renderer_bindings.is_some() {
            let Some(shader) = ore::shader_userdata(lua, shader)? else {
                crate::vm::lua_image::report_shader_lookup_miss(
                    lua,
                    &name,
                    "this renderer's GPU device could not use it",
                );
                return Ok(MultiValue::new());
            };
            return Ok(MultiValue::from_vec(vec![Value::UserData(shader)]));
        }
        create_gpu_userdata(lua, shader, userdata_tags::GPU_SHADER)
            .map(|shader| MultiValue::from_vec(vec![Value::UserData(shader)]))
    }
}

fn check_gpu_context_bindings(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<GpuCanvasContextBindings>>, HostError> {
    check_tagged_userdata::<GpuCanvasContextBindings>(
        ctx,
        1,
        userdata_tags::GPU_CANVAS_CONTEXT_BINDINGS,
        "Context",
    )
}

fn gpu_context_bindings_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"gpuCanvas" => gpu_context_bindings_canvas(ctx),
        b"pixelRatio" => gpu_context_bindings_pixel_ratio(ctx),
        b"image" => gpu_context_bindings_image(ctx),
        b"shader" => gpu_context_bindings_shader(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of Context",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn gpu_context_bindings_canvas(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_context_bindings(ctx)?;
    let bindings = borrow_tagged(&cell, "Context")?.clone();
    let canvas = with_lent_lua_result(ctx, |lua| Ok(bindings.canvas_userdata(lua)?.raw().clone()))?;
    ctx.push(canvas)?;
    Ok(1)
}

// Direct hosts render at one pixel per point unless the VM says
// otherwise, so scripts that size canvases by the ratio run unchanged.
fn gpu_context_bindings_pixel_ratio(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<usize, HostError> {
    let _cell = check_gpu_context_bindings(ctx)?;
    let ratio = crate::vm::script_pixel_ratio_vm(ctx);
    ctx.push(f64::from(ratio))?;
    Ok(1)
}

fn gpu_context_bindings_image(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_context_bindings(ctx)?;
    let name = get_string_arg(ctx, 2)?;
    let images = borrow_tagged(&cell, "Context")?.snapshot_images.clone();
    let Some(images) = images else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    match images.by_name.get(&name) {
        Some((width, height, view)) => {
            let ud = userdata_tags::create_tagged_userdata(
                ctx,
                SnapshotImage {
                    width: *width,
                    height: *height,
                    view: view.clone(),
                },
                userdata_tags::GPU_SNAPSHOT_IMAGE,
            )?;
            ctx.push(ud)?;
            Ok(1)
        }
        None => {
            crate::SafeRefCell::safe_borrow_mut(&images.missed)
                .map_err(Error::into_host)?
                .insert(name);
            ctx.push(vm::Value::Nil)?;
            Ok(1)
        }
    }
}

fn gpu_context_bindings_shader(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_context_bindings(ctx)?;
    let name = get_string_arg(ctx, 2)?;
    let bindings = borrow_tagged(&cell, "Context")?.clone();
    let values = with_lent_lua_result(ctx, |lua| {
        let results = bindings.shader_userdata(lua, name)?;
        let mut out = Vec::with_capacity(results.len());
        for value in results {
            out.push(lua.to_vm_value(&value)?);
        }
        Ok(out)
    })?;
    let count = values.len();
    for value in values {
        ctx.push(value)?;
    }
    Ok(count)
}

/// Per-script retained GPU-canvas occurrences. The Lua context creates each
/// state independently and image userdata retains its occurrence, while
/// canonical shader bytes remain VM-owned.
pub(crate) struct ImportedGpuCanvasInstance;

impl ImportedGpuCanvasInstance {
    pub(crate) fn new(
        shaders: ImportedGpuCanvasShaderAssets,
        renderer_bindings: RendererBindings,
    ) -> (Self, GpuCanvasContextBindings) {
        let canvases = Rc::new(RefCell::new(Vec::new()));
        let bindings = GpuCanvasContextBindings {
            canvases,
            shaders: GpuCanvasShaderCatalog::Imported(Rc::clone(&shaders)),
            renderer_bindings: Some(renderer_bindings),
            snapshot_images: None,
        };
        (Self, bindings)
    }
}

pub(crate) fn with_gpu_canvas_image<R>(
    image: &GpuCanvasImage,
    callback: impl FnOnce(&dyn RenderImage) -> R,
) -> Result<R> {
    let state = crate::SafeRefCell::safe_borrow(&*image.state)?;
    let image = state
        .image
        .as_deref()
        .ok_or_else(|| Error::runtime("GPU-canvas image is unavailable before draw"))?;
    Ok(callback(image))
}

#[derive(Debug, Clone, Copy)]
enum GpuDrawCall {
    NonIndexed {
        vertex_count: u32,
        instance_count: u32,
        first_vertex: u32,
        first_instance: u32,
    },
    Indexed {
        index_count: u32,
        instance_count: u32,
        first_index: u32,
        base_vertex: i32,
        first_instance: u32,
    },
}

struct GpuRenderPass {
    label: Option<String>,
    state: Rc<RefCell<GpuCanvasState>>,
    color_attachments: Vec<GpuCanvasColorAttachment>,
    depth_stencil_attachment: Option<GpuCanvasDepthStencilAttachment>,
    attachment_charges: Vec<ore::GpuCharge>,
    sample_count: u32,
    pipeline: Option<GpuPipeline>,
    bind_groups: BTreeMap<u32, GpuBindGroup>,
    dynamic_offsets: BTreeMap<u32, Vec<u32>>,
    vertex_buffers: BTreeMap<u32, GpuBuffer>,
    index_buffer: Option<(GpuBuffer, String)>,
    draws: Vec<(GpuDrawCall, GpuCanvasPassState)>,
    pass_state: GpuCanvasPassState,
    finished: bool,
}

impl std::fmt::Debug for GpuRenderPass {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuRenderPass")
            .field("label", &self.label)
            .field("sample_count", &self.sample_count)
            .field("finished", &self.finished)
            .finish()
    }
}

fn check_gpu_render_pass(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<GpuRenderPass>>, HostError> {
    check_tagged_userdata::<GpuRenderPass>(ctx, 1, userdata_tags::GPU_RENDER_PASS, "GPURenderPass")
}

fn gpu_render_pass_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"setPipeline" => gpu_render_pass_set_pipeline(ctx),
        b"setBindGroup" => gpu_render_pass_set_bind_group(ctx),
        b"setIndexBuffer" => gpu_render_pass_set_index_buffer(ctx),
        b"setViewport" => gpu_render_pass_set_viewport(ctx),
        b"setScissorRect" => gpu_render_pass_set_scissor_rect(ctx),
        b"setStencilReference" => gpu_render_pass_set_stencil_reference(ctx),
        b"setBlendColor" => gpu_render_pass_set_blend_color(ctx),
        b"setVertexBuffer" => gpu_render_pass_set_vertex_buffer(ctx),
        b"draw" => gpu_render_pass_draw(ctx),
        b"drawIndexed" => gpu_render_pass_draw_indexed(ctx),
        b"finish" => gpu_render_pass_finish(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of GPURenderPass",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn gpu_render_pass_set_pipeline(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_render_pass(ctx)?;
    let pipeline_cell =
        check_tagged_userdata::<GpuPipeline>(ctx, 2, userdata_tags::GPU_PIPELINE, "GPUPipeline")?;
    let pipeline = borrow_tagged(&pipeline_cell, "GPUPipeline")?.clone();
    let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
    this.ensure_open().map_err(Error::into_host)?;
    if !this.draws.is_empty() {
        return Err(HostError::new(
            "GPU render pass supports exactly one draw call",
        ));
    }
    if this.pipeline.is_some() {
        return Err(HostError::new(
            "GPU render pass pipeline has already been set",
        ));
    }
    this.pipeline = Some(pipeline);
    Ok(0)
}

fn gpu_render_pass_set_bind_group(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_render_pass(ctx)?;
    let index = get_arg::<u32>(ctx, 2)?;
    let bg_cell = check_tagged_userdata::<GpuBindGroup>(
        ctx,
        3,
        userdata_tags::GPU_BIND_GROUP,
        "GPUBindGroup",
    )?;
    let dynamic_offsets_raw = match ctx.value(4)? {
        vm::Value::Nil => None,
        vm::Value::Table(table) => Some(table),
        _ => return Err(ctx.type_error(4, "table")),
    };
    let bind_group = borrow_tagged(&bg_cell, "GPUBindGroup")?.clone();
    {
        let this = borrow_tagged(&cell, "GPURenderPass")?;
        this.ensure_open().map_err(Error::into_host)?;
        if !this.draws.is_empty() {
            return Err(HostError::new(
                "GPU render pass supports exactly one draw call",
            ));
        }
        if index >= MAX_GPU_CANVAS_BIND_GROUPS {
            return Err(HostError::new(format!(
                "setBindGroup index must be less than {MAX_GPU_CANVAS_BIND_GROUPS}"
            )));
        }
        if this.bind_groups.contains_key(&index) {
            return Err(HostError::new(format!(
                "setBindGroup index {index} is already bound"
            )));
        }
        if index != bind_group.group {
            return Err(HostError::new(format!(
                "setBindGroup index {index} does not match layout group {}",
                bind_group.group
            )));
        }
    }
    let expected = bind_group.dynamic_uniform_bindings.len();
    let mut decoded_offsets = Vec::with_capacity(expected);
    if let Some(offsets_table) = dynamic_offsets_raw {
        for slot in 1_i64.. {
            let raw: vm::Value = offsets_table.raw_get(ctx, slot)?;
            if matches!(raw, vm::Value::Nil) {
                break;
            }
            if decoded_offsets.len() == expected {
                let total = offsets_table
                    .raw_len(ctx)?
                    .max(decoded_offsets.len().saturating_add(1));
                return Err(HostError::new(format!(
                    "setBindGroup received {total} dynamic offsets for {expected} dynamic UBOs"
                )));
            }
            let offset = from_vm_arg::<u32>(ctx, raw)?;
            if offset % 256 != 0 {
                return Err(HostError::new(
                    "setBindGroup dynamic offsets must be 256-byte aligned",
                ));
            }
            decoded_offsets.push(offset);
        }
    }
    if decoded_offsets.len() != expected {
        return Err(HostError::new(format!(
            "setBindGroup received {} dynamic offsets for {expected} dynamic UBOs",
            decoded_offsets.len(),
        )));
    }
    let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
    this.ensure_open().map_err(Error::into_host)?;
    this.dynamic_offsets.insert(index, decoded_offsets);
    this.bind_groups.insert(index, bind_group);
    Ok(0)
}

fn gpu_render_pass_set_index_buffer(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_render_pass(ctx)?;
    let buffer_cell =
        check_tagged_userdata::<GpuBuffer>(ctx, 2, userdata_tags::GPU_BUFFER, "GPUBuffer")?;
    let format = get_optional_string_arg(ctx, 3)?;
    let buffer = borrow_tagged(&buffer_cell, "GPUBuffer")?.clone();
    let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
    this.ensure_open().map_err(Error::into_host)?;
    if buffer.usage != GpuBufferUsage::Index {
        return Err(HostError::new("setIndexBuffer requires an index GPUBuffer"));
    }
    let format = format.unwrap_or_else(|| "uint16".into());
    if !matches!(format.as_str(), "uint16" | "uint32") {
        return Err(HostError::new(format!(
            "unsupported GPU index format '{format}'"
        )));
    }
    this.index_buffer = Some((buffer, format));
    Ok(0)
}

fn gpu_render_pass_set_viewport(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_render_pass(ctx)?;
    let x = get_arg::<f32>(ctx, 2)?;
    let y = get_arg::<f32>(ctx, 3)?;
    let width = get_arg::<f32>(ctx, 4)?;
    let height = get_arg::<f32>(ctx, 5)?;
    let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
    this.ensure_open().map_err(Error::into_host)?;
    if ![x, y, width, height].iter().all(|value| value.is_finite()) || width <= 0.0 || height <= 0.0
    {
        return Err(HostError::new(
            "setViewport requires finite coordinates and positive dimensions",
        ));
    }
    this.pass_state.viewport = Some([x, y, width, height]);
    Ok(0)
}

fn gpu_render_pass_set_scissor_rect(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_render_pass(ctx)?;
    let x = get_arg::<u32>(ctx, 2)?;
    let y = get_arg::<u32>(ctx, 3)?;
    let width = get_arg::<u32>(ctx, 4)?;
    let height = get_arg::<u32>(ctx, 5)?;
    let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
    this.ensure_open().map_err(Error::into_host)?;
    if width == 0 || height == 0 {
        return Err(HostError::new(
            "setScissorRect requires positive dimensions",
        ));
    }
    this.pass_state.scissor_rect = Some([x, y, width, height]);
    Ok(0)
}

fn gpu_render_pass_set_stencil_reference(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_render_pass(ctx)?;
    let reference = get_arg::<u32>(ctx, 2)?;
    let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
    this.ensure_open().map_err(Error::into_host)?;
    this.pass_state.stencil_reference = reference;
    Ok(0)
}

fn gpu_render_pass_set_blend_color(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_render_pass(ctx)?;
    let color = [
        get_arg::<f64>(ctx, 2)?,
        get_arg::<f64>(ctx, 3)?,
        get_arg::<f64>(ctx, 4)?,
        get_arg::<f64>(ctx, 5)?,
    ];
    let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
    this.ensure_open().map_err(Error::into_host)?;
    if color.iter().any(|value| !value.is_finite()) {
        return Err(HostError::new("setBlendColor requires finite components"));
    }
    this.pass_state.blend_color = color;
    Ok(0)
}

fn gpu_render_pass_set_vertex_buffer(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_render_pass(ctx)?;
    let slot = get_arg::<u32>(ctx, 2)?;
    let buffer_cell =
        check_tagged_userdata::<GpuBuffer>(ctx, 3, userdata_tags::GPU_BUFFER, "GPUBuffer")?;
    let buffer = borrow_tagged(&buffer_cell, "GPUBuffer")?.clone();
    let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
    this.ensure_open().map_err(Error::into_host)?;
    if !this.draws.is_empty() {
        return Err(HostError::new(
            "GPU render pass supports exactly one draw call",
        ));
    }
    if usize::try_from(slot).unwrap_or(usize::MAX) >= MAX_GPU_CANVAS_VERTEX_BUFFERS {
        return Err(HostError::new(format!(
            "setVertexBuffer slot must be less than {MAX_GPU_CANVAS_VERTEX_BUFFERS}"
        )));
    }
    if this.vertex_buffers.contains_key(&slot) {
        return Err(HostError::new(format!(
            "setVertexBuffer slot {slot} is already bound"
        )));
    }
    if buffer.usage != GpuBufferUsage::Vertex {
        return Err(HostError::new(
            "setVertexBuffer requires a vertex GPUBuffer",
        ));
    }
    this.vertex_buffers.insert(slot, buffer);
    Ok(0)
}

fn gpu_render_pass_draw(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_render_pass(ctx)?;
    let vertex_count = get_arg::<u32>(ctx, 2)?;
    let instance_count = get_arg::<Option<u32>>(ctx, 3)?.unwrap_or(1);
    let first_vertex = get_arg::<Option<u32>>(ctx, 4)?.unwrap_or(0);
    let first_instance = get_arg::<Option<u32>>(ctx, 5)?.unwrap_or(0);
    let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
    this.ensure_open().map_err(Error::into_host)?;
    if this.pipeline.is_none() {
        return Err(HostError::new(
            "GPU render pass must set a pipeline before draw",
        ));
    }
    let vertex_end = first_vertex
        .checked_add(vertex_count)
        .ok_or_else(|| HostError::new("GPU draw vertex range overflow"))?;
    let instance_end = first_instance
        .checked_add(instance_count)
        .ok_or_else(|| HostError::new("GPU draw instance range overflow"))?;
    let invocation_count = u64::from(vertex_count)
        .checked_mul(u64::from(instance_count))
        .ok_or_else(|| HostError::new("GPU draw invocation count overflow"))?;
    if vertex_count == 0 || instance_count == 0 {
        return Err(HostError::new(
            "GPU render pass vertex and instance counts must be positive",
        ));
    }
    if invocation_count > MAX_GPU_CANVAS_DRAW_INVOCATIONS
        || u64::from(vertex_end) > MAX_GPU_CANVAS_DRAW_INVOCATIONS
        || u64::from(instance_end) > MAX_GPU_CANVAS_DRAW_INVOCATIONS
    {
        return Err(HostError::new(format!(
            "GPU render pass draw ranges may cover at most {MAX_GPU_CANVAS_DRAW_INVOCATIONS} invocations"
        )));
    }
    let pass_state = this.pass_state.clone();
    this.draws.push((
        GpuDrawCall::NonIndexed {
            vertex_count,
            instance_count,
            first_vertex,
            first_instance,
        },
        pass_state,
    ));
    Ok(0)
}

fn gpu_render_pass_draw_indexed(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_render_pass(ctx)?;
    let index_count = get_arg::<u32>(ctx, 2)?;
    let instance_count = get_arg::<Option<u32>>(ctx, 3)?.unwrap_or(1);
    let first_index = get_arg::<Option<u32>>(ctx, 4)?.unwrap_or(0);
    let base_vertex = get_arg::<Option<i32>>(ctx, 5)?.unwrap_or(0);
    let first_instance = get_arg::<Option<u32>>(ctx, 6)?.unwrap_or(0);
    let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
    this.ensure_open().map_err(Error::into_host)?;
    if this.pipeline.is_none() {
        return Err(HostError::new(
            "GPU render pass must set a pipeline before drawIndexed",
        ));
    }
    if this.index_buffer.is_none() {
        return Err(HostError::new(
            "GPU render pass must set an index buffer before drawIndexed",
        ));
    }
    let index_end = first_index
        .checked_add(index_count)
        .ok_or_else(|| HostError::new("GPU indexed draw range overflow"))?;
    let instance_end = first_instance
        .checked_add(instance_count)
        .ok_or_else(|| HostError::new("GPU indexed instance range overflow"))?;
    let invocation_count = u64::from(index_count)
        .checked_mul(u64::from(instance_count))
        .ok_or_else(|| HostError::new("GPU indexed invocation count overflow"))?;
    if index_count == 0 || instance_count == 0 {
        return Err(HostError::new("GPU indexed draw counts must be positive"));
    }
    if invocation_count > MAX_GPU_CANVAS_DRAW_INVOCATIONS
        || u64::from(index_end) > MAX_GPU_CANVAS_DRAW_INVOCATIONS
        || u64::from(instance_end) > MAX_GPU_CANVAS_DRAW_INVOCATIONS
    {
        return Err(HostError::new(format!(
            "GPU render pass draw ranges may cover at most {MAX_GPU_CANVAS_DRAW_INVOCATIONS} invocations"
        )));
    }
    let pass_state = this.pass_state.clone();
    this.draws.push((
        GpuDrawCall::Indexed {
            index_count,
            instance_count,
            first_index,
            base_vertex,
            first_instance,
        },
        pass_state,
    ));
    Ok(0)
}

fn gpu_render_pass_finish(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_gpu_render_pass(ctx)?;
    with_lent_lua_result(ctx, |lua| {
        let mut this = crate::SafeRefCell::safe_borrow_mut(&*cell)?;
        let this = &mut *this;
        this.ensure_open()?;
        if this.draws.is_empty() {
            let mut state = crate::SafeRefCell::safe_borrow_mut(&*this.state)?;
            if state.width == 0 || state.height == 0 {
                return Err(Error::runtime(
                    "GPU canvas must be resized before its first render pass",
                ));
            }
            let clear_color = this
                .color_attachments
                .first()
                .map_or([0.0; 4], |attachment| attachment.clear_color);
            let render_pass = GpuCanvasRenderPass {
                label: this.label.clone(),
                color_attachments: std::mem::take(&mut this.color_attachments),
                depth_stencil_attachment: this.depth_stencil_attachment.take(),
                draws: Vec::new(),
            };
            let attachment_charges = std::mem::take(&mut this.attachment_charges);
            if let Some(completed) = state.completed.as_mut() {
                completed.plan.render_passes.push(render_pass);
                completed.retained_charges.extend(attachment_charges);
            } else {
                state.completed = Some(CompletedGpuCanvasPass {
                    vertex_shader: None,
                    fragment_shader: None,
                    pipelines: Vec::new(),
                    plan: GpuCanvasDrawPlan {
                        vertex_entry: None,
                        fragment_entry: None,
                        width: state.width,
                        height: state.height,
                        clear_color,
                        vertex_count: 0,
                        instance_count: 0,
                        first_vertex: 0,
                        first_instance: 0,
                        uniform_buffers: Vec::new(),
                        vertex_layouts: Vec::new(),
                        vertex_buffers: Vec::new(),
                        index_buffer: None,
                        indexed_draw: None,
                        texture_bindings: Vec::new(),
                        sampler_bindings: Vec::new(),
                        pipeline_state: GpuCanvasPipelineState::default(),
                        pass_state: GpuCanvasPassState::default(),
                        pipelines: Vec::new(),
                        render_passes: vec![render_pass],
                    },
                    retained_charges: attachment_charges,
                });
            }
            state.unfinished_passes = state.unfinished_passes.saturating_sub(1);
            this.finished = true;
            return Ok(());
        }
        let pipeline = this
            .pipeline
            .as_ref()
            .ok_or_else(|| Error::runtime("GPU render pass must set a pipeline before finish"))?;
        validate_pipeline_attachments(
            pipeline,
            &this.color_attachments,
            this.depth_stencil_attachment.as_ref(),
            this.sample_count,
        )?;
        if pipeline.vertex_layouts.len() != this.vertex_buffers.len() {
            return Err(Error::runtime(format!(
                "GPU render pass has {} vertex layouts but {} bound vertex buffers",
                pipeline.vertex_layouts.len(),
                this.vertex_buffers.len()
            )));
        }
        for (slot, layout) in pipeline.vertex_layouts.iter().enumerate() {
            let slot = u32::try_from(slot)
                .map_err(|_| Error::runtime("GPU vertex slot conversion overflow"))?;
            let buffer = this.vertex_buffers.get(&slot).ok_or_else(|| {
                Error::runtime(format!("GPU vertex buffer slot {slot} is not bound"))
            })?;
            for (draw, _) in &this.draws {
                let GpuDrawCall::NonIndexed {
                    vertex_count,
                    first_vertex,
                    ..
                } = draw
                else {
                    continue;
                };
                let vertex_end = u64::from(*first_vertex)
                    .checked_add(u64::from(*vertex_count))
                    .ok_or_else(|| Error::runtime("GPU vertex byte range overflow"))?;
                let required_bytes = vertex_end
                    .checked_mul(layout.stride)
                    .ok_or_else(|| Error::runtime("GPU vertex byte range overflow"))?;
                if required_bytes > crate::SafeRefCell::safe_borrow(&*buffer.bytes)?.len() as u64 {
                    return Err(Error::runtime(format!(
                        "GPU vertex buffer slot {slot} requires {required_bytes} bytes"
                    )));
                }
            }
        }
        let mut state = crate::SafeRefCell::safe_borrow_mut(&*this.state)?;
        if state.width == 0 || state.height == 0 {
            return Err(Error::runtime(
                "GPU canvas must be resized before its first render pass",
            ));
        }
        // Validate uniform ranges and charge every retained copy of texture
        // uploads and bound buffers *before* cloning any payload into the
        // draw plan, so an over-budget pass fails without spiking host RAM.
        let mut validated_uniforms = Vec::new();
        let mut per_copy_bytes = 0u64;
        for bind_group in this.bind_groups.values() {
            let dynamic_offsets = this
                .dynamic_offsets
                .get(&bind_group.group)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            for uniform in &bind_group.uniforms {
                let dynamic_offset = bind_group
                    .dynamic_uniform_bindings
                    .iter()
                    .position(|binding| *binding == uniform.binding)
                    .and_then(|index| dynamic_offsets.get(index))
                    .copied()
                    .unwrap_or(0) as usize;
                let start = uniform
                    .offset
                    .checked_add(dynamic_offset)
                    .ok_or_else(|| Error::runtime("GPU uniform offset overflow"))?;
                let end = start
                    .checked_add(uniform.size)
                    .ok_or_else(|| Error::runtime("GPU uniform range overflow"))?;
                let bytes = crate::SafeRefCell::safe_borrow(&*uniform.buffer.bytes)?;
                if bytes.get(start..end).is_none() {
                    return Err(Error::runtime(format!(
                        "GPU uniform binding {} range {start}..{end} exceeds {} bytes",
                        uniform.binding,
                        bytes.len()
                    )));
                }
                per_copy_bytes = per_copy_bytes.saturating_add(uniform.size as u64);
                validated_uniforms.push((
                    bind_group.group,
                    uniform.binding,
                    &uniform.buffer,
                    start,
                    end,
                ));
            }
            for texture in &bind_group.textures {
                per_copy_bytes = per_copy_bytes.saturating_add(texture.view.upload_bytes()?);
            }
        }
        for buffer in this.vertex_buffers.values() {
            per_copy_bytes = per_copy_bytes
                .saturating_add(crate::SafeRefCell::safe_borrow(&*buffer.bytes)?.len() as u64);
        }
        if let Some((buffer, _)) = &this.index_buffer {
            per_copy_bytes = per_copy_bytes
                .saturating_add(crate::SafeRefCell::safe_borrow(&*buffer.bytes)?.len() as u64);
        }
        let initial_copies: usize = if state
            .completed
            .as_ref()
            .is_none_or(|completed| completed.pipelines.is_empty())
        {
            3
        } else {
            // Only one temporary candidate copy is needed until the
            // deduplication check misses and requires a second retained copy.
            1
        };
        let mut copy_charges = Vec::with_capacity(initial_copies.max(2));
        if per_copy_bytes > 0 {
            for _ in 0..initial_copies {
                copy_charges.push(ore::charge_gpu_bytes(lua, per_copy_bytes)?);
            }
        }
        let mut uniform_buffers = Vec::with_capacity(validated_uniforms.len());
        for (group, binding, buffer, start, end) in validated_uniforms {
            let bytes = crate::SafeRefCell::safe_borrow(&*buffer.bytes)?;
            let Some(range) = bytes.get(start..end) else {
                return Err(Error::runtime(format!(
                    "GPU uniform binding {binding} range {start}..{end} exceeds {} bytes",
                    bytes.len()
                )));
            };
            uniform_buffers.push(GpuCanvasUniformBuffer {
                group,
                binding,
                bytes: range.to_vec(),
            });
        }
        let mut texture_bindings = Vec::new();
        let mut sampler_bindings = Vec::new();
        for bind_group in this.bind_groups.values() {
            for texture in &bind_group.textures {
                texture_bindings.push(texture.view.to_binding(bind_group.group, texture.binding)?);
            }
            for sampler in &bind_group.samplers {
                sampler_bindings.push(
                    sampler
                        .sampler
                        .to_binding(bind_group.group, sampler.binding),
                );
            }
        }
        let vertex_buffers = this
            .vertex_buffers
            .iter()
            .map(|(slot, buffer)| {
                Ok(GpuCanvasVertexBuffer {
                    slot: *slot,
                    bytes: crate::SafeRefCell::safe_borrow(&*buffer.bytes)?.clone(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut draws = this
            .draws
            .iter()
            .map(|(draw, pass_state)| match *draw {
                GpuDrawCall::NonIndexed {
                    vertex_count,
                    instance_count,
                    first_vertex,
                    first_instance,
                } => GpuCanvasDrawCommand {
                    pipeline_index: 0,
                    vertex_count,
                    instance_count,
                    first_vertex,
                    first_instance,
                    indexed_draw: None,
                    pass_state: pass_state.clone(),
                },
                GpuDrawCall::Indexed {
                    index_count,
                    instance_count,
                    first_index,
                    base_vertex,
                    first_instance,
                } => GpuCanvasDrawCommand {
                    pipeline_index: 0,
                    vertex_count: 0,
                    instance_count,
                    first_vertex: 0,
                    first_instance,
                    indexed_draw: Some(GpuCanvasIndexedDraw {
                        index_count,
                        instance_count,
                        first_index,
                        base_vertex,
                        first_instance,
                    }),
                    pass_state: pass_state.clone(),
                },
            })
            .collect::<Vec<_>>();
        let first_draw = draws
            .first()
            .cloned()
            .ok_or_else(|| Error::runtime("GPU render pass must issue a draw before finish"))?;
        let index_buffer = this
            .index_buffer
            .as_ref()
            .map(|(buffer, format)| {
                Result::Ok(GpuCanvasIndexBuffer {
                    bytes: crate::SafeRefCell::safe_borrow(&*buffer.bytes)?.clone(),
                    format: format.clone(),
                })
            })
            .transpose()?;
        let clear_color = this
            .color_attachments
            .first()
            .map_or([0.0; 4], |attachment| attachment.clear_color);
        let pipeline_plan = GpuCanvasPipelinePlan {
            vertex_entry: Some(pipeline.vertex_entry.clone()),
            fragment_entry: pipeline.fragment_entry.clone(),
            uniform_buffers,
            vertex_layouts: pipeline.vertex_layouts.clone(),
            vertex_buffers,
            index_buffer,
            texture_bindings,
            sampler_bindings,
            pipeline_state: pipeline.state.clone(),
        };
        if let Some(completed) = state.completed.as_mut() {
            let existing_index = completed.pipelines.iter().position(|candidate| {
                same_shader(&candidate.vertex_shader, &pipeline.vertex_shader)
                    && same_optional_shader(
                        candidate.fragment_shader.as_ref(),
                        pipeline.fragment_shader.as_ref(),
                    )
                    && candidate.plan == pipeline_plan
            });
            let target_index = existing_index.unwrap_or(completed.pipelines.len());
            let pipeline_index = u32::try_from(target_index)
                .map_err(|_| Error::runtime("GPU pipeline index overflow"))?;
            if existing_index.is_none() && !completed.pipelines.is_empty() && per_copy_bytes > 0 {
                // Deduplication missed: charge the second retained copy
                // before cloning `pipeline_plan` or consuming pass state.
                copy_charges.push(ore::charge_gpu_bytes(lua, per_copy_bytes)?);
            }
            for draw in &mut draws {
                draw.pipeline_index = pipeline_index;
            }
            let render_pass = GpuCanvasRenderPass {
                label: this.label.clone(),
                color_attachments: std::mem::take(&mut this.color_attachments),
                depth_stencil_attachment: this.depth_stencil_attachment.take(),
                draws,
            };
            if completed.pipelines.is_empty() {
                completed.vertex_shader = Some(pipeline.vertex_shader.clone());
                completed.fragment_shader = pipeline.fragment_shader.clone();
                completed.plan.vertex_entry = pipeline_plan.vertex_entry.clone();
                completed.plan.fragment_entry = pipeline_plan.fragment_entry.clone();
                completed.plan.clear_color = clear_color;
                completed.plan.vertex_count = first_draw.vertex_count;
                completed.plan.instance_count = first_draw.instance_count;
                completed.plan.first_vertex = first_draw.first_vertex;
                completed.plan.first_instance = first_draw.first_instance;
                completed.plan.uniform_buffers = pipeline_plan.uniform_buffers.clone();
                completed.plan.vertex_layouts = pipeline_plan.vertex_layouts.clone();
                completed.plan.vertex_buffers = pipeline_plan.vertex_buffers.clone();
                completed.plan.index_buffer = pipeline_plan.index_buffer.clone();
                completed.plan.indexed_draw = first_draw.indexed_draw.clone();
                completed.plan.texture_bindings = pipeline_plan.texture_bindings.clone();
                completed.plan.sampler_bindings = pipeline_plan.sampler_bindings.clone();
                completed.plan.pipeline_state = pipeline_plan.pipeline_state.clone();
                completed.plan.pass_state = first_draw.pass_state.clone();
            }
            if existing_index.is_some() {
                // Deduplicated pipeline retains zero new payload copies;
                // drop the upfront reservations so the budget reflects live
                // allocations accurately.
                copy_charges.clear();
            } else {
                completed.pipelines.push(CompletedGpuCanvasPipeline {
                    vertex_shader: pipeline.vertex_shader.clone(),
                    fragment_shader: pipeline.fragment_shader.clone(),
                    plan: pipeline_plan.clone(),
                });
                completed.plan.pipelines.push(pipeline_plan);
            }
            completed.plan.render_passes.push(render_pass);
            completed
                .retained_charges
                .extend(std::mem::take(&mut this.attachment_charges));
            completed.retained_charges.extend(copy_charges);
        } else {
            let render_pass = GpuCanvasRenderPass {
                label: this.label.clone(),
                color_attachments: std::mem::take(&mut this.color_attachments),
                depth_stencil_attachment: this.depth_stencil_attachment.take(),
                draws,
            };
            let mut retained_charges = std::mem::take(&mut this.attachment_charges);
            retained_charges.extend(copy_charges);
            let plan = GpuCanvasDrawPlan {
                vertex_entry: pipeline_plan.vertex_entry.clone(),
                fragment_entry: pipeline_plan.fragment_entry.clone(),
                width: state.width,
                height: state.height,
                clear_color,
                vertex_count: first_draw.vertex_count,
                instance_count: first_draw.instance_count,
                first_vertex: first_draw.first_vertex,
                first_instance: first_draw.first_instance,
                uniform_buffers: pipeline_plan.uniform_buffers.clone(),
                vertex_layouts: pipeline_plan.vertex_layouts.clone(),
                vertex_buffers: pipeline_plan.vertex_buffers.clone(),
                index_buffer: pipeline_plan.index_buffer.clone(),
                indexed_draw: first_draw.indexed_draw.clone(),
                texture_bindings: pipeline_plan.texture_bindings.clone(),
                sampler_bindings: pipeline_plan.sampler_bindings.clone(),
                pipeline_state: pipeline_plan.pipeline_state.clone(),
                pass_state: first_draw.pass_state.clone(),
                pipelines: vec![pipeline_plan.clone()],
                render_passes: vec![render_pass],
            };
            state.completed = Some(CompletedGpuCanvasPass {
                vertex_shader: Some(pipeline.vertex_shader.clone()),
                fragment_shader: pipeline.fragment_shader.clone(),
                pipelines: vec![CompletedGpuCanvasPipeline {
                    vertex_shader: pipeline.vertex_shader.clone(),
                    fragment_shader: pipeline.fragment_shader.clone(),
                    plan: pipeline_plan,
                }],
                plan,
                retained_charges,
            });
        }
        state.unfinished_passes = state.unfinished_passes.saturating_sub(1);
        this.finished = true;
        Ok(())
    })?;
    Ok(0)
}

impl GpuRenderPass {
    fn ensure_open(&self) -> Result<()> {
        if self.finished {
            Err(Error::runtime("GPU render pass has already finished"))
        } else {
            Ok(())
        }
    }
}

fn attachment_format(view: &GpuCanvasAttachmentView) -> &str {
    match view {
        GpuCanvasAttachmentView::Canvas => "rgba8unorm",
        GpuCanvasAttachmentView::Texture(texture) => &texture.format,
    }
}

fn validate_pipeline_attachments(
    pipeline: &GpuPipeline,
    colors: &[GpuCanvasColorAttachment],
    depth: Option<&GpuCanvasDepthStencilAttachment>,
    sample_count: u32,
) -> Result<()> {
    if pipeline.state.sample_count != sample_count {
        return Err(Error::runtime(format!(
            "pipeline sampleCount ({}) does not match render pass sampleCount ({sample_count})",
            pipeline.state.sample_count
        )));
    }
    if pipeline.state.color_targets.len() != colors.len() {
        return Err(Error::runtime(format!(
            "pipeline has {} color targets but render pass has {} attachments",
            pipeline.state.color_targets.len(),
            colors.len()
        )));
    }
    for (number, (target, attachment)) in
        (1usize..).zip(pipeline.state.color_targets.iter().zip(colors))
    {
        if target.format != attachment_format(&attachment.view) {
            return Err(Error::runtime(format!(
                "pipeline color target {} format '{}' does not match attachment format '{}'",
                number,
                target.format,
                attachment_format(&attachment.view)
            )));
        }
    }
    match (&pipeline.state.depth_stencil, depth) {
        (None, None) => {}
        (Some(pipeline_depth), Some(attachment))
            if pipeline_depth.format == attachment_format(&attachment.view) => {}
        (Some(pipeline_depth), Some(attachment)) => {
            return Err(Error::runtime(format!(
                "pipeline depth format '{}' does not match attachment format '{}'",
                pipeline_depth.format,
                attachment_format(&attachment.view)
            )));
        }
        (Some(_), None) => {
            return Err(Error::runtime(
                "pipeline depth/stencil state requires a render-pass depth attachment",
            ));
        }
        (None, Some(_)) => {
            return Err(Error::runtime(
                "render-pass depth attachment requires pipeline depth/stencil state",
            ));
        }
    }
    Ok(())
}

fn same_shader(left: &GpuShader, right: &GpuShader) -> bool {
    left.name == right.name
        && left.entries == right.entries
        && match (&left.module, &right.module) {
            (Some(left), Some(right)) => Arc::ptr_eq(left, right),
            (None, None) => true,
            _ => false,
        }
}

fn same_optional_shader(left: Option<&GpuShader>, right: Option<&GpuShader>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => same_shader(left, right),
        (None, None) => true,
        _ => false,
    }
}

/// Retained bytecode-backed GPU-canvas instance.
///
/// Source compilation and temporal sampling policy belong to editor tooling;
/// the baseline owns only execution of already compiled Luau and the imported
/// GPUCanvas userdata/plan contract.
pub struct GpuCanvasBytecodeProgram {
    vm: ScriptVm,
    instance: Table,
    renderer: Table,
    state: Rc<RefCell<GpuCanvasState>>,
    execution_budget: Rc<Cell<u32>>,
    images: Rc<SnapshotImages>,
}

impl std::fmt::Debug for GpuCanvasBytecodeProgram {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuCanvasBytecodeProgram")
            .finish_non_exhaustive()
    }
}

impl GpuCanvasBytecodeProgram {
    /// Load precompiled Luau bytecode, run its protocol generator, and retain
    /// the returned script instance.
    pub fn load(bytecode: &[u8]) -> Result<Self> {
        Self::load_with_images(bytecode, Vec::new())
    }

    /// Load bytecode with decoded images the script reads through
    /// `context:image(name)`.
    pub fn load_with_images(bytecode: &[u8], images: Vec<GpuCanvasSnapshotImage>) -> Result<Self> {
        let mut snapshot_images = SnapshotImages::default();
        for image in images {
            let expected = (image.width as usize)
                .checked_mul(image.height as usize)
                .and_then(|pixels| pixels.checked_mul(4));
            let valid = image.width != 0 && image.height != 0 && expected == Some(image.rgba.len());
            let Some(bytes_per_row) = image.width.checked_mul(4).filter(|_| valid) else {
                return Err(Error::runtime(format!(
                    "snapshot image '{}' must be {}x{} RGBA8 pixels",
                    image.name, image.width, image.height
                )));
            };
            let view =
                GpuImageView::from_rgba(image.width, image.height, bytes_per_row, image.rgba);
            snapshot_images
                .by_name
                .insert(image.name, (image.width, image.height, view));
        }
        let images = Rc::new(snapshot_images);
        let vm = ScriptVm::new();
        vm.lua().set_memory_limit(MAX_LUAU_VM_MEMORY_BYTES)?;
        let execution_budget = Rc::new(Cell::new(MAX_LUAU_INTERRUPTS_PER_CALL));
        let interrupt_budget = Rc::clone(&execution_budget);
        vm.lua().set_interrupt(move |_| {
            let Some(remaining) = interrupt_budget.get().checked_sub(1) else {
                return Err(Error::runtime(format!(
                    "GPU-canvas Luau execution exceeded {MAX_LUAU_INTERRUPTS_PER_CALL} interrupt safepoints"
                )));
            };
            interrupt_budget.set(remaining);
            Ok(VmState::Continue)
        });
        let resource_budget = Rc::new(RefCell::new(GpuCanvasResourceBudget::default()));
        install_gpu_canvas_globals_with_budget(&vm, resource_budget)?;
        crate::vm::lua_image::install_image_globals(vm.lua())?;
        crate::vm::install_value_globals(vm.lua())?;
        let renderer = vm.lua().create_table();
        for method in [
            "save",
            "restore",
            "transform",
            "clipPath",
            "drawPath",
            "drawImage",
            "drawImageMesh",
            "drawImageMeshInstanced",
        ] {
            let raw = vm.lua().with_vm(|raw_vm| {
                raw_vm
                    .create_fn("luaur-rt-callback", |_| Ok(0))
                    .map_err(Error::from)
            })?;
            renderer.set(method, vm.lua().wrap_vm_function(raw))?;
        }
        let canvases = Rc::new(RefCell::new(Vec::new()));
        let bindings = GpuCanvasContextBindings {
            canvases: Rc::clone(&canvases),
            shaders: GpuCanvasShaderCatalog::Direct(Rc::new(DirectGpuCanvasShader {
                entries: vec![
                    GpuCanvasShaderEntry {
                        stage: GpuCanvasShaderStage::Vertex,
                        logical_entry_point: "vs_main".into(),
                        physical_entry_point: "vs_main".into(),
                    },
                    GpuCanvasShaderEntry {
                        stage: GpuCanvasShaderStage::Fragment,
                        logical_entry_point: "fs_main".into(),
                        physical_entry_point: "fs_main".into(),
                    },
                ],
                name: RefCell::new(None),
            })),
            renderer_bindings: None,
            snapshot_images: Some(Rc::clone(&images)),
        };
        let context = create_gpu_userdata(
            vm.lua(),
            bindings,
            userdata_tags::GPU_CANVAS_CONTEXT_BINDINGS,
        )?;
        let chunk = vm.load_bytecode("gpu-canvas", bytecode)?;
        execution_budget.set(MAX_LUAU_INTERRUPTS_PER_CALL);
        let generator: Function = chunk.call(()).map_err(|error| {
            Error::runtime(format!(
                "gpu-canvas script must return a generator: {error}"
            ))
        })?;
        execution_budget.set(MAX_LUAU_INTERRUPTS_PER_CALL);
        let instance: Table = generator
            .call(context)
            .map_err(|error| Error::runtime(format!("gpu-canvas generator failed: {error}")))?;
        let state = crate::SafeRefCell::safe_borrow(&*canvases)?
            .first()
            .cloned()
            .ok_or_else(|| {
                Error::runtime("gpu-canvas generator did not create a GPUCanvas occurrence")
            })?;
        Ok(Self {
            vm,
            instance,
            renderer,
            state,
            execution_budget,
            images,
        })
    }

    /// Names the script asked `context:image` for that were not supplied.
    pub fn missing_images(&self) -> Vec<String> {
        self.images
            .missed
            .try_borrow()
            .map(|missed| missed.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Advance the retained script by an exact fixed-step delta. A missing
    /// `advance` method represents a static scene and is accepted.
    pub fn advance(&mut self, elapsed_seconds: f64) -> Result<bool> {
        let method: Value = self.instance.get("advance")?;
        let Value::Function(method) = method else {
            return Ok(false);
        };
        self.execution_budget.set(MAX_LUAU_INTERRUPTS_PER_CALL);
        let value: Value = method.call((self.instance.clone(), elapsed_seconds))?;
        Ok(matches!(value, Value::Boolean(true)))
    }

    /// Assign one numeric script input on the retained instance.
    ///
    /// This is the direct-execution counterpart of C++
    /// `ScriptedObject::setNumberInput`: it projects an authored `float` into
    /// the Lua table without imposing host schema policy. The caller drives
    /// the next direct draw, so there is no component dirt graph to mark here.
    pub fn set_number_input(&mut self, key: &str, value: f32) -> Result<()> {
        self.instance.set(cpp_c_string_prefix(key), value)
    }

    /// Assign one integer script input, matching C++
    /// `ScriptedObject::setIntegerInput`. Rive passes the signed `int`
    /// through `lua_pushunsigned`, so preserve the same 32-bit bit pattern
    /// before projecting the value into Luau's numeric domain.
    pub fn set_integer_input(&mut self, key: &str, value: i32) -> Result<()> {
        self.instance
            .set(cpp_c_string_prefix(key), value as u32 as f64)
    }

    /// Assign one boolean script input, matching C++
    /// `ScriptedObject::setBooleanInput` table-write semantics.
    pub fn set_boolean_input(&mut self, key: &str, value: bool) -> Result<()> {
        self.instance.set(cpp_c_string_prefix(key), value)
    }

    /// Assign one string script input, matching C++
    /// `ScriptedObject::setStringInput` table-write semantics.
    pub fn set_string_input(&mut self, key: &str, value: &str) -> Result<()> {
        self.instance
            .set(cpp_c_string_prefix(key), cpp_c_string_prefix(value))
    }

    /// Execute the direct-host `draw` callback and return its completed plan.
    pub fn draw(&mut self) -> Result<GpuCanvasDrawPlan> {
        {
            let mut state = crate::SafeRefCell::safe_borrow_mut(&*self.state)?;
            state.completed = None;
            state.unfinished_passes = 0;
        }
        let method: Value = self.instance.get("draw")?;
        let Value::Function(method) = method else {
            return Err(Error::runtime(
                "gpu-canvas script instance has no draw function",
            ));
        };
        self.execution_budget.set(MAX_LUAU_INTERRUPTS_PER_CALL);
        method.call::<()>((self.instance.clone(), self.renderer.clone()))?;
        if crate::SafeRefCell::safe_borrow(&*self.state)?.unfinished_passes != 0 {
            crate::SafeRefCell::safe_borrow_mut(&*self.state)?.completed = None;
            return Err(Error::runtime(
                "GPU render pass left open at script return; call finish() on every pass",
            ));
        }
        crate::SafeRefCell::safe_borrow_mut(&*self.state)?
            .completed
            .take()
            .map(|completed| completed.plan)
            .ok_or_else(|| Error::runtime("gpu-canvas draw did not finish a render pass"))
    }

    pub fn vm(&self) -> &ScriptVm {
        &self.vm
    }
}

fn cpp_c_string_prefix(value: &str) -> &str {
    value.split('\0').next().unwrap_or_default()
}

pub(crate) fn install_gpu_canvas_globals(vm: &ScriptVm) -> Result<()> {
    ore::install(vm.lua())
}

#[derive(Default)]
pub(crate) struct ScriptCallGpuScope {
    pub(crate) open_canvas_frame_token: u64,
    pub(crate) open_render_pass_token: u64,
}

pub(crate) fn enter_script_call_gpu_scope(lua: &crate::luau::Lua) -> ScriptCallGpuScope {
    let Some(bindings) = RendererBindings::for_lua(lua) else {
        return ScriptCallGpuScope::default();
    };
    ScriptCallGpuScope {
        open_canvas_frame_token: bindings.next_open_canvas_frame_token(),
        open_render_pass_token: bindings.ore_context().map_or(0, |context| {
            context
                .try_borrow()
                .map_or(0, |context| context.nextRenderPassToken())
        }),
    }
}

pub(crate) fn close_orphan_render_pass(bindings: &RendererBindings, token: u64) -> Result<bool> {
    ore::close_orphan_render_pass(bindings, token)
}

fn resolve_shader_entry(
    shader: &GpuShader,
    stage: GpuCanvasShaderStage,
    requested_logical: Option<&str>,
    stage_name: &str,
) -> Result<GpuCanvasShaderEntrySelection> {
    let requested_logical = requested_logical.filter(|name| !name.is_empty());
    let entry = match requested_logical {
        Some(logical) => shader
            .entries
            .iter()
            .find(|entry| entry.stage == stage && entry.logical_entry_point == logical),
        None => shader.entries.iter().find(|entry| entry.stage == stage),
    };
    let entry = entry.ok_or_else(|| {
        let available = shader
            .entries
            .iter()
            .filter(|entry| entry.stage == stage)
            .map(|entry| entry.logical_entry_point.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        match requested_logical {
            Some(logical) => Error::runtime(format!(
                "GPUPipeline {stage_name} entry point '{logical}' not found (available: {})",
                if available.is_empty() {
                    "<none>"
                } else {
                    available.as_str()
                }
            )),
            None => Error::runtime(format!(
                "GPUPipeline shader has no {stage_name} entry point"
            )),
        }
    })?;
    Ok(GpuCanvasShaderEntrySelection {
        logical_entry_point: entry.logical_entry_point.clone(),
        physical_entry_point: entry.physical_entry_point.clone(),
    })
}

fn decode_pipeline_stage(
    value: Value,
    stage: GpuCanvasShaderStage,
    stage_name: &str,
) -> Result<(GpuShader, GpuCanvasShaderEntrySelection)> {
    let (shader, requested_logical) = match value {
        Value::UserData(shader) => (shader.borrow::<GpuShader>()?.clone(), None),
        Value::Table(descriptor) => {
            reject_unknown_fields(
                &descriptor,
                &["module", "entryPoint"],
                "GPU pipeline stage descriptor",
            )?;
            let module: AnyUserData = descriptor.get("module")?;
            let shader = module.borrow::<GpuShader>()?.clone();
            let requested: Option<String> = descriptor.get("entryPoint")?;
            (shader, requested)
        }
        _ => {
            return Err(Error::runtime(format!(
                "GPUPipeline {stage_name} must be a Shader or {{ module = Shader, entryPoint = string? }}"
            )));
        }
    };
    let selection = resolve_shader_entry(&shader, stage, requested_logical.as_deref(), stage_name)?;
    Ok((shader, selection))
}

fn install_gpu_canvas_globals_with_budget(
    vm: &ScriptVm,
    resource_budget: Rc<RefCell<GpuCanvasResourceBudget>>,
) -> Result<()> {
    let lua = vm.lua();
    let standard_buffer: Option<Table> = lua.globals().get("buffer")?;
    let buffer = lua.create_table();
    if let Some(standard_buffer) = standard_buffer {
        for pair in standard_buffer.pairs::<Value, Value>() {
            let (key, value) = pair?;
            buffer.raw_set(key, value)?;
        }
    }
    let cpu_buffer_budget = Rc::clone(&resource_budget);
    buffer.set(
        "create",
        lua.create_function(move |lua, size: usize| {
            if size == 0 || size > MAX_CPU_BUFFER_BYTES {
                return Err(Error::runtime(format!(
                    "buffer.create size must be between 1 and {MAX_CPU_BUFFER_BYTES} bytes"
                )));
            }
            crate::SafeRefCell::safe_borrow_mut(&*cpu_buffer_budget)?.reserve(size)?;
            lua.create_buffer_with_capacity(size)
        })?,
    )?;
    buffer.set(
        "writef32",
        lua.create_function(|_, (target, offset, value): (LuaBuffer, usize, f64)| {
            let end = offset
                .checked_add(4)
                .ok_or_else(|| Error::runtime("buffer.writef32 byte range overflow"))?;
            if offset % 4 != 0 || end > target.len() {
                return Err(Error::runtime(format!(
                    "buffer.writef32 offset {offset} is outside {} bytes",
                    target.len()
                )));
            }
            target.write_bytes(offset, &(value as f32).to_le_bytes());
            Ok(())
        })?,
    )?;
    lua.globals().set("buffer", buffer)?;

    let gpu_buffer_budget = Rc::clone(&resource_budget);
    install_constructor_table(
        lua,
        "GPUBuffer",
        lua.create_function(move |lua, descriptor: Table| {
            reject_unknown_fields(
                &descriptor,
                &["size", "usage", "data", "immutable", "label"],
                "GPUBuffer",
            )?;
            let size: usize = descriptor.get("size")?;
            let usage_name = decode_buffer_usage(&descriptor)?;
            let usage = match usage_name.as_str() {
                "uniform" => GpuBufferUsage::Uniform,
                "vertex" => GpuBufferUsage::Vertex,
                "index" => GpuBufferUsage::Index,
                usage => {
                    return Err(Error::runtime(format!(
                        "unsupported GPUBuffer usage '{usage}'"
                    )));
                }
            };
            let max_size = match usage {
                GpuBufferUsage::Uniform => MAX_UNIFORM_BUFFER_BYTES,
                GpuBufferUsage::Vertex | GpuBufferUsage::Index => MAX_VERTEX_BUFFER_BYTES,
            };
            if size == 0 || size > max_size {
                return Err(Error::runtime(format!(
                    "GPUBuffer {usage:?} size must be between 1 and {max_size} bytes"
                )));
            }
            let immutable = descriptor
                .get::<Option<bool>>("immutable")?
                .unwrap_or(false);
            let source: Option<LuaBuffer> = descriptor.get("data")?;
            if immutable && source.is_none() {
                return Err(Error::runtime(
                    "GPUBuffer immutable=true requires initial data",
                ));
            }
            if let Some(source) = &source
                && source.len() != size
            {
                return Err(Error::runtime(format!(
                    "GPUBuffer size {size} does not match {} source bytes",
                    source.len()
                )));
            }
            let charge = ore::charge_gpu_bytes(lua, size as u64)?;
            gpu_buffer_budget
                .try_borrow_mut()
                .map_err(|_| Error::runtime("GPUBuffer: buffer budget is busy"))?
                .reserve(size)?;
            // Validate both the descriptor and aggregate budget before copying
            // Luau-owned bytes into the retained host buffer.
            let source = source.map_or_else(|| vec![0; size], |source| source.to_vec());
            create_gpu_userdata(
                lua,
                GpuBuffer {
                    usage,
                    immutable,
                    bytes: Rc::new(RefCell::new(source)),
                    _charge: charge,
                },
                userdata_tags::GPU_BUFFER,
            )
        })?,
    )?;
    install_constructor(lua, "GPUTexture", |lua, descriptor| {
        reject_unknown_fields(
            &descriptor,
            &[
                "width",
                "height",
                "format",
                "type",
                "renderTarget",
                "sampleCount",
                "mipmaps",
                "layers",
                "label",
            ],
            "GPUTexture",
        )?;
        let width: u32 = descriptor.get("width")?;
        let height: u32 = descriptor.get("height")?;
        if width == 0
            || height == 0
            || width > MAX_GPU_CANVAS_DIMENSION
            || height > MAX_GPU_CANVAS_DIMENSION
        {
            return Err(Error::runtime(format!(
                "GPUTexture dimensions must be between 1 and {MAX_GPU_CANVAS_DIMENSION}"
            )));
        }
        let format = descriptor
            .get::<Option<String>>("format")?
            .unwrap_or_else(|| "rgba8unorm".into());
        validate_texture_format(&format)?;
        let texture_type = descriptor
            .get::<Option<String>>("type")?
            .unwrap_or_else(|| "2d".into());
        if !matches!(texture_type.as_str(), "2d" | "cube" | "3d" | "2d-array") {
            return Err(Error::runtime(format!(
                "invalid GPUTexture type '{texture_type}'"
            )));
        }
        let render_target = descriptor
            .get::<Option<bool>>("renderTarget")?
            .unwrap_or(false);
        let sample_count = descriptor.get::<Option<u32>>("sampleCount")?.unwrap_or(1);
        if sample_count == 0 || !sample_count.is_power_of_two() || sample_count > 16 {
            return Err(Error::runtime(
                "GPUTexture sampleCount must be a power of two from 1 through 16",
            ));
        }
        if sample_count > 1 && !render_target {
            return Err(Error::runtime(
                "multisampled GPUTexture resources must be render targets",
            ));
        }
        let mip_level_count = descriptor.get::<Option<u32>>("mipmaps")?.unwrap_or(1);
        let depth_or_array_layers = descriptor
            .get::<Option<u32>>("layers")?
            .unwrap_or_else(|| if texture_type == "cube" { 6 } else { 1 });
        if mip_level_count == 0 || depth_or_array_layers == 0 {
            return Err(Error::runtime(
                "GPUTexture mipmaps and layers must be positive",
            ));
        }
        create_gpu_userdata(
            lua,
            GpuTexture {
                resource_id: NEXT_GPU_TEXTURE_RESOURCE_ID.fetch_add(1, Ordering::Relaxed),
                lifetime: GpuCanvasResourceLifetime::new(),
                width,
                height,
                depth_or_array_layers,
                format,
                texture_type,
                render_target,
                sample_count,
                mip_level_count,
                uploads: Rc::new(RefCell::new(Vec::new())),
                upload_charges: Rc::new(RefCell::new(Vec::new())),
                upload_in_progress: Rc::new(Cell::new(false)),
                view_in_progress: Rc::new(Cell::new(0)),
                external_image: None,
            },
            userdata_tags::GPU_TEXTURE,
        )
    })?;
    install_constructor(lua, "GPUSampler", |lua, descriptor| {
        reject_unknown_fields(
            &descriptor,
            &[
                "min",
                "mag",
                "mipmap",
                "wrapU",
                "wrapV",
                "wrapW",
                "compare",
                "minLod",
                "maxLod",
                "maxAnisotropy",
                "label",
            ],
            "GPUSampler",
        )?;
        let min_filter = optional_enum(&descriptor, "min", "nearest", &["nearest", "linear"])?;
        let mag_filter = optional_enum(&descriptor, "mag", "nearest", &["nearest", "linear"])?;
        let mipmap_filter =
            optional_enum(&descriptor, "mipmap", "nearest", &["nearest", "linear"])?;
        let wraps = &["repeat", "mirror-repeat", "clamp-to-edge"];
        let address_mode_u = optional_enum(&descriptor, "wrapU", "clamp-to-edge", wraps)?;
        let address_mode_v = optional_enum(&descriptor, "wrapV", "clamp-to-edge", wraps)?;
        let address_mode_w = optional_enum(&descriptor, "wrapW", "clamp-to-edge", wraps)?;
        let compare = descriptor.get::<Option<String>>("compare")?;
        if let Some(compare) = compare.as_deref() {
            validate_compare(compare)?;
        }
        let lod_min_clamp = descriptor.get::<Option<f32>>("minLod")?.unwrap_or(0.0);
        let lod_max_clamp = descriptor.get::<Option<f32>>("maxLod")?.unwrap_or(32.0);
        if !lod_min_clamp.is_finite() || !lod_max_clamp.is_finite() || lod_min_clamp > lod_max_clamp
        {
            return Err(Error::runtime("GPUSampler minLod must not exceed maxLod"));
        }
        let max_anisotropy = descriptor.get::<Option<u16>>("maxAnisotropy")?.unwrap_or(1);
        if !(1..=16).contains(&max_anisotropy) || !max_anisotropy.is_power_of_two() {
            return Err(Error::runtime(
                "GPUSampler maxAnisotropy must be a power of two in [1, 16]",
            ));
        }
        create_gpu_userdata(
            lua,
            GpuSampler {
                min_filter,
                mag_filter,
                mipmap_filter,
                address_mode_u,
                address_mode_v,
                address_mode_w,
                compare,
                lod_min_clamp,
                lod_max_clamp,
                max_anisotropy,
            },
            userdata_tags::GPU_SAMPLER,
        )
    })?;
    install_constructor(lua, "GPUPipeline", |lua, descriptor| {
        reject_unknown_fields(
            &descriptor,
            &[
                "vertex",
                "fragment",
                "vertexLayout",
                "colorTargets",
                "depthStencil",
                "stencilFront",
                "stencilBack",
                "stencilReadMask",
                "stencilWriteMask",
                "bindGroupLayouts",
                "cullMode",
                "winding",
                "topology",
                "sampleCount",
                "label",
            ],
            "GPUPipeline",
        )?;
        let (vertex, vertex_entry) = decode_pipeline_stage(
            descriptor.get("vertex")?,
            GpuCanvasShaderStage::Vertex,
            "vertex",
        )?;
        let targets = descriptor.get::<Option<Table>>("colorTargets")?;
        let mut decoded_targets = Vec::new();
        if let Some(targets) = targets {
            if targets.raw_len() > 4 {
                return Err(Error::runtime(
                    "GPUPipeline colorTargets supports at most four entries",
                ));
            }
            for target in targets.sequence_values::<Table>() {
                let target = target?;
                reject_unknown_fields(
                    &target,
                    &["format", "writeMask", "blend"],
                    "GPU color target",
                )?;
                decoded_targets.push(decode_color_target(&target)?);
            }
        }
        let fragment_value: Value = descriptor.get("fragment")?;
        let (fragment, fragment_entry) = if matches!(fragment_value, Value::Nil) {
            if decoded_targets.is_empty() {
                (None, None)
            } else {
                let fragment_entry = resolve_shader_entry(
                    &vertex,
                    GpuCanvasShaderStage::Fragment,
                    None,
                    "fragment",
                )?;
                (Some(vertex.clone()), Some(fragment_entry))
            }
        } else {
            let (fragment, fragment_entry) =
                decode_pipeline_stage(fragment_value, GpuCanvasShaderStage::Fragment, "fragment")?;
            (Some(fragment), Some(fragment_entry))
        };
        let state = decode_pipeline_state(&descriptor, decoded_targets)?;
        let explicit_layouts: Option<Table> = descriptor.get("bindGroupLayouts")?;
        let explicit_bind_group_layouts = explicit_layouts.is_some();
        let mut bind_group_layouts = Vec::new();
        if let Some(layouts) = explicit_layouts {
            for layout in layouts.sequence_values::<AnyUserData>() {
                bind_group_layouts.push(layout?.borrow::<GpuBindGroupLayout>()?.clone());
            }
        } else {
            bind_group_layouts.push(GpuBindGroupLayout {
                group: 0,
                dynamic_uniform_bindings: Vec::new(),
            });
        }
        create_gpu_userdata(
            lua,
            GpuPipeline {
                vertex_shader: vertex,
                fragment_shader: fragment,
                vertex_entry,
                fragment_entry,
                vertex_layouts: decode_vertex_layouts(&descriptor)?,
                state,
                bind_group_layouts,
                explicit_bind_group_layouts,
            },
            userdata_tags::GPU_PIPELINE,
        )
    })?;
    install_constructor(lua, "GPUBindGroupLayout", |lua, descriptor| {
        reject_unknown_fields(
            &descriptor,
            &["groupIndex", "shader", "dynamicUBOs"],
            "GPUBindGroupLayout",
        )?;
        let shader: AnyUserData = descriptor.get("shader")?;
        let _shader = shader.borrow::<GpuShader>()?;
        let group: u32 = descriptor.get("groupIndex")?;
        if group >= MAX_GPU_CANVAS_BIND_GROUPS {
            return Err(Error::runtime(format!(
                "GPUBindGroupLayout groupIndex must be less than {MAX_GPU_CANVAS_BIND_GROUPS}"
            )));
        }
        let mut dynamic_uniform_bindings = Vec::new();
        if let Some(dynamic) = descriptor.get::<Option<Table>>("dynamicUBOs")? {
            for binding in dynamic.sequence_values::<u32>() {
                let binding = binding?;
                if !dynamic_uniform_bindings.contains(&binding) {
                    dynamic_uniform_bindings.push(binding);
                }
            }
            dynamic_uniform_bindings.sort_unstable();
        }
        create_gpu_userdata(
            lua,
            GpuBindGroupLayout {
                group,
                dynamic_uniform_bindings,
            },
            userdata_tags::GPU_BIND_GROUP_LAYOUT,
        )
    })?;
    install_constructor(lua, "GPUBindGroup", |lua, descriptor| {
        reject_unknown_fields(
            &descriptor,
            &["layout", "ubos", "textures", "samplers"],
            "GPUBindGroup",
        )?;
        let layout: AnyUserData = descriptor.get("layout")?;
        let layout = layout.borrow::<GpuBindGroupLayout>()?;
        let ubos = descriptor.get::<Option<Table>>("ubos")?;
        let mut uniforms = Vec::new();
        let mut bindings = BTreeSet::new();
        for entry in ubos
            .into_iter()
            .flat_map(|table| table.sequence_values::<Table>())
        {
            if uniforms.len() >= MAX_GPU_CANVAS_UNIFORM_BINDINGS_PER_GROUP {
                return Err(Error::runtime(format!(
                    "GPUBindGroup supports at most {MAX_GPU_CANVAS_UNIFORM_BINDINGS_PER_GROUP} uniform bindings"
                )));
            }
            let entry = entry?;
            reject_unknown_fields(
                &entry,
                &["slot", "buffer", "offset", "size"],
                "GPUBindGroup UBO",
            )?;
            let binding: u32 = entry.get("slot")?;
            if binding > MAX_GPU_CANVAS_BINDING_INDEX {
                return Err(Error::runtime(format!(
                    "GPUBindGroup binding must be at most {MAX_GPU_CANVAS_BINDING_INDEX}"
                )));
            }
            if !bindings.insert(binding) {
                return Err(Error::runtime(format!(
                    "GPUBindGroup binding {binding} is duplicated"
                )));
            }
            let buffer: AnyUserData = entry.get("buffer")?;
            let buffer = buffer.borrow::<GpuBuffer>()?.clone();
            if buffer.usage != GpuBufferUsage::Uniform {
                return Err(Error::runtime(
                    "GPUBindGroup UBO entry requires a uniform GPUBuffer",
                ));
            }
            let buffer_len = crate::SafeRefCell::safe_borrow(&*buffer.bytes)?.len();
            let offset = entry.get::<Option<usize>>("offset")?.unwrap_or(0);
            let size = entry
                .get::<Option<usize>>("size")?
                .unwrap_or_else(|| buffer_len.saturating_sub(offset));
            if size == 0 || offset.checked_add(size).is_none_or(|end| end > buffer_len) {
                return Err(Error::runtime(format!(
                    "GPUBindGroup UBO binding {binding} range is out of bounds"
                )));
            }
            uniforms.push(GpuUniformBinding {
                binding,
                buffer,
                offset,
                size,
            });
        }
        let mut textures = Vec::new();
        if let Some(entries) = descriptor.get::<Option<Table>>("textures")? {
            for entry in entries.sequence_values::<Table>() {
                if textures.len() >= 8 {
                    return Err(Error::runtime(
                        "GPUBindGroup supports at most 8 texture bindings",
                    ));
                }
                let entry = entry?;
                reject_unknown_fields(&entry, &["slot", "view"], "GPUBindGroup texture")?;
                let binding: u32 = entry.get("slot")?;
                if binding > MAX_GPU_CANVAS_BINDING_INDEX {
                    return Err(Error::runtime("GPUBindGroup texture slot must be 0-7"));
                }
                if !bindings.insert(binding) {
                    return Err(Error::runtime(format!(
                        "GPUBindGroup binding {binding} is duplicated"
                    )));
                }
                let view: AnyUserData = entry.get("view")?;
                textures.push(GpuTextureBinding {
                    binding,
                    view: view.borrow::<GpuTextureView>()?.clone(),
                });
            }
        }
        let mut samplers = Vec::new();
        if let Some(entries) = descriptor.get::<Option<Table>>("samplers")? {
            for entry in entries.sequence_values::<Table>() {
                if samplers.len() >= 8 {
                    return Err(Error::runtime(
                        "GPUBindGroup supports at most 8 sampler bindings",
                    ));
                }
                let entry = entry?;
                reject_unknown_fields(&entry, &["slot", "sampler"], "GPUBindGroup sampler")?;
                let binding: u32 = entry.get("slot")?;
                if binding > MAX_GPU_CANVAS_BINDING_INDEX {
                    return Err(Error::runtime("GPUBindGroup sampler slot must be 0-7"));
                }
                if !bindings.insert(binding) {
                    return Err(Error::runtime(format!(
                        "GPUBindGroup binding {binding} is duplicated"
                    )));
                }
                let sampler: AnyUserData = entry.get("sampler")?;
                samplers.push(GpuSamplerResourceBinding {
                    binding,
                    sampler: sampler.borrow::<GpuSampler>()?.clone(),
                });
            }
        }
        create_gpu_userdata(
            lua,
            GpuBindGroup {
                group: layout.group,
                uniforms,
                textures,
                samplers,
                dynamic_uniform_bindings: layout.dynamic_uniform_bindings.clone(),
            },
            userdata_tags::GPU_BIND_GROUP,
        )
    })?;
    Ok(())
}

#[inline(never)]
fn install_constructor_table(
    lua: &crate::luau::Lua,
    name: &str,
    constructor: crate::luau::Function,
) -> Result<()> {
    let table = lua.create_table();
    table.set("new", constructor)?;
    lua.globals().set(name, table)
}

#[inline(never)]
fn install_constructor(
    lua: &crate::luau::Lua,
    name: &str,
    constructor: fn(&crate::luau::Lua, Table) -> Result<AnyUserData>,
) -> Result<()> {
    install_constructor_table(
        lua,
        name,
        lua.create_function(move |lua, descriptor: Table| constructor(lua, descriptor))?,
    )
}

fn decode_buffer_usage(descriptor: &Table) -> Result<String> {
    match descriptor.get::<Value>("usage")? {
        Value::String(value) => Ok(value.to_str()?.to_owned()),
        Value::Table(values) if values.raw_len() == 1 => values.get(1),
        Value::Table(_) => Err(Error::runtime(
            "GPUBuffer usage array must contain exactly one string",
        )),
        _ => Err(Error::runtime(
            "GPUBuffer usage must be a string or one-element string array",
        )),
    }
}

fn validate_texture_format(format: &str) -> Result<()> {
    if matches!(
        format,
        "r8unorm"
            | "rg8unorm"
            | "rgba8unorm"
            | "bgra8unorm"
            | "rgba16float"
            | "rg16float"
            | "r16float"
            | "rgba32float"
            | "rg32float"
            | "r32float"
            | "rgb10a2unorm"
            | "rg11b10ufloat"
            | "depth16unorm"
            | "depth24plus-stencil8"
            | "depth32float"
            | "depth32float-stencil8"
            | "bc1-rgba-unorm"
            | "bc3-rgba-unorm"
            | "bc7-rgba-unorm"
            | "etc2-rgb8unorm"
            | "etc2-rgba8unorm"
            | "astc-4x4-unorm"
            | "astc-6x6-unorm"
            | "astc-8x8-unorm"
    ) {
        Ok(())
    } else {
        Err(Error::runtime(format!(
            "invalid GPU texture format '{format}'"
        )))
    }
}

fn optional_enum(
    descriptor: &Table,
    field: &str,
    default: &str,
    allowed: &[&str],
) -> Result<String> {
    let value = descriptor
        .get::<Option<String>>(field)?
        .unwrap_or_else(|| default.into());
    if allowed.contains(&value.as_str()) {
        Ok(value)
    } else {
        Err(Error::runtime(format!("invalid {field} value '{value}'")))
    }
}

fn validate_compare(value: &str) -> Result<()> {
    if matches!(
        value,
        "never"
            | "less"
            | "equal"
            | "less-equal"
            | "greater"
            | "not-equal"
            | "greater-equal"
            | "always"
    ) {
        Ok(())
    } else {
        Err(Error::runtime(format!(
            "invalid GPU compare function '{value}'"
        )))
    }
}

fn decode_color_target(target: &Table) -> Result<GpuCanvasColorTarget> {
    let format = target
        .get::<Option<String>>("format")?
        .unwrap_or_else(|| "rgba8unorm".into());
    validate_texture_format(&format)?;
    let write_mask = target
        .get::<Option<String>>("writeMask")?
        .unwrap_or_else(|| "rgba".into());
    if !matches!(write_mask.as_str(), "" | "none" | "all" | "rgba")
        && write_mask
            .chars()
            .any(|channel| !matches!(channel.to_ascii_lowercase(), 'r' | 'g' | 'b' | 'a'))
    {
        return Err(Error::runtime(format!(
            "invalid GPU color writeMask '{write_mask}'"
        )));
    }
    let blend = target
        .get::<Option<Table>>("blend")?
        .map(|blend| decode_blend_state(&blend))
        .transpose()?;
    Ok(GpuCanvasColorTarget {
        format,
        write_mask,
        blend,
    })
}

fn decode_pipeline_state(
    descriptor: &Table,
    color_targets: Vec<GpuCanvasColorTarget>,
) -> Result<GpuCanvasPipelineState> {
    let depth_stencil = descriptor
        .get::<Option<Table>>("depthStencil")?
        .map(|depth| decode_depth_stencil(descriptor, &depth))
        .transpose()?;
    let cull_mode = optional_enum(descriptor, "cullMode", "none", &["none", "front", "back"])?;
    let winding = optional_enum(descriptor, "winding", "ccw", &["cw", "ccw"])?;
    let topology = optional_enum(
        descriptor,
        "topology",
        "triangle-list",
        &[
            "triangle-list",
            "triangle-strip",
            "line-list",
            "line-strip",
            "point-list",
        ],
    )?;
    let sample_count = descriptor.get::<Option<u32>>("sampleCount")?.unwrap_or(1);
    if sample_count == 0 || !sample_count.is_power_of_two() || sample_count > 16 {
        return Err(Error::runtime(
            "GPUPipeline sampleCount must be a power of two from 1 through 16",
        ));
    }
    Ok(GpuCanvasPipelineState {
        color_targets,
        depth_stencil,
        cull_mode,
        winding,
        topology,
        sample_count,
    })
}

fn decode_blend_state(descriptor: &Table) -> Result<GpuCanvasBlendState> {
    reject_unknown_fields(
        descriptor,
        &[
            "srcColor", "dstColor", "colorOp", "srcAlpha", "dstAlpha", "alphaOp",
        ],
        "GPU blend",
    )?;
    let factors = &[
        "zero",
        "one",
        "src",
        "one-minus-src",
        "src-alpha",
        "one-minus-src-alpha",
        "dst",
        "one-minus-dst",
        "dst-alpha",
        "one-minus-dst-alpha",
        "src-alpha-saturated",
        "constant",
        "one-minus-constant",
    ];
    let operations = &["add", "subtract", "reverse-subtract", "min", "max"];
    Ok(GpuCanvasBlendState {
        src_color: optional_enum(descriptor, "srcColor", "one", factors)?,
        dst_color: optional_enum(descriptor, "dstColor", "zero", factors)?,
        color_op: optional_enum(descriptor, "colorOp", "add", operations)?,
        src_alpha: optional_enum(descriptor, "srcAlpha", "one", factors)?,
        dst_alpha: optional_enum(descriptor, "dstAlpha", "zero", factors)?,
        alpha_op: optional_enum(descriptor, "alphaOp", "add", operations)?,
    })
}

fn decode_depth_stencil(
    pipeline: &Table,
    descriptor: &Table,
) -> Result<GpuCanvasDepthStencilState> {
    reject_unknown_fields(
        descriptor,
        &[
            "format",
            "compare",
            "write",
            "depthBias",
            "depthBiasSlopeScale",
            "depthBiasClamp",
        ],
        "GPU depthStencil",
    )?;
    let format = descriptor
        .get::<Option<String>>("format")?
        .unwrap_or_else(|| "depth32float".into());
    if !matches!(
        format.as_str(),
        "depth16unorm" | "depth24plus-stencil8" | "depth32float" | "depth32float-stencil8"
    ) {
        return Err(Error::runtime(format!(
            "invalid depth/stencil format '{format}'"
        )));
    }
    let depth_compare = descriptor
        .get::<Option<String>>("compare")?
        .unwrap_or_else(|| "always".into());
    validate_compare(&depth_compare)?;
    Ok(GpuCanvasDepthStencilState {
        format,
        depth_compare,
        depth_write_enabled: descriptor.get::<Option<bool>>("write")?.unwrap_or(false),
        depth_bias: descriptor.get::<Option<i32>>("depthBias")?.unwrap_or(0),
        depth_bias_slope_scale: descriptor
            .get::<Option<f32>>("depthBiasSlopeScale")?
            .unwrap_or(0.0),
        depth_bias_clamp: descriptor
            .get::<Option<f32>>("depthBiasClamp")?
            .unwrap_or(0.0),
        stencil_front: decode_stencil_face(pipeline.get::<Option<Table>>("stencilFront")?)?,
        stencil_back: decode_stencil_face(pipeline.get::<Option<Table>>("stencilBack")?)?,
        stencil_read_mask: pipeline
            .get::<Option<u32>>("stencilReadMask")?
            .unwrap_or(0xff),
        stencil_write_mask: pipeline
            .get::<Option<u32>>("stencilWriteMask")?
            .unwrap_or(0xff),
    })
}

fn decode_stencil_face(descriptor: Option<Table>) -> Result<GpuCanvasStencilFace> {
    let Some(descriptor) = descriptor else {
        return Ok(GpuCanvasStencilFace {
            compare: "always".into(),
            fail_op: "keep".into(),
            depth_fail_op: "keep".into(),
            pass_op: "keep".into(),
        });
    };
    reject_unknown_fields(
        &descriptor,
        &["compare", "failOp", "depthFailOp", "passOp"],
        "GPU stencil face",
    )?;
    let compare = descriptor
        .get::<Option<String>>("compare")?
        .unwrap_or_else(|| "always".into());
    validate_compare(&compare)?;
    let operations = &[
        "keep",
        "zero",
        "replace",
        "increment-clamp",
        "decrement-clamp",
        "invert",
        "increment-wrap",
        "decrement-wrap",
    ];
    Ok(GpuCanvasStencilFace {
        compare,
        fail_op: optional_enum(&descriptor, "failOp", "keep", operations)?,
        depth_fail_op: optional_enum(&descriptor, "depthFailOp", "keep", operations)?,
        pass_op: optional_enum(&descriptor, "passOp", "keep", operations)?,
    })
}

fn reject_unknown_fields(table: &Table, allowed: &[&str], label: &str) -> Result<()> {
    for pair in table.clone().pairs::<String, Value>() {
        let (key, _) = pair?;
        if !allowed.contains(&key.as_str()) {
            return Err(Error::runtime(format!(
                "{label} field '{key}' is unsupported"
            )));
        }
    }
    Ok(())
}

fn decode_vertex_layouts(descriptor: &Table) -> Result<Vec<GpuCanvasVertexLayout>> {
    let layouts: Table = descriptor.get("vertexLayout")?;
    let mut decoded = Vec::new();
    let mut shader_locations = BTreeSet::new();
    let mut attribute_count: usize = 0;
    for layout in layouts.sequence_values::<Table>() {
        if decoded.len() >= MAX_GPU_CANVAS_VERTEX_BUFFERS {
            return Err(Error::runtime(format!(
                "GPU pipeline supports at most {MAX_GPU_CANVAS_VERTEX_BUFFERS} vertex layouts"
            )));
        }
        let layout = layout?;
        reject_unknown_fields(
            &layout,
            &["stride", "stepMode", "attributes"],
            "GPU vertex layout",
        )?;
        let stride: u64 = layout.get("stride")?;
        if stride == 0 || stride > 2_048 {
            return Err(Error::runtime(
                "GPU vertex layout stride must be between 1 and 2048 bytes",
            ));
        }
        let source_attributes: Table = layout.get("attributes")?;
        let mut attributes = Vec::new();
        for attribute in source_attributes.sequence_values::<Table>() {
            attribute_count = attribute_count
                .checked_add(1)
                .filter(|count| *count <= MAX_GPU_CANVAS_VERTEX_ATTRIBUTES)
                .ok_or_else(|| {
                    Error::runtime(format!(
                        "GPU pipeline supports at most {MAX_GPU_CANVAS_VERTEX_ATTRIBUTES} vertex attributes"
                    ))
                })?;
            let attribute = attribute?;
            reject_unknown_fields(
                &attribute,
                &["format", "slot", "offset"],
                "GPU vertex attribute",
            )?;
            let format: String = attribute.get("format")?;
            let format_size = match format.as_str() {
                "float32" => 4,
                "float32x2" => 8,
                "float32x3" => 12,
                "float32x4" => 16,
                "uint8x4" | "unorm8x4" | "snorm8x4" | "float16x2" => 4,
                "float16x4" => 8,
                _ => {
                    return Err(Error::runtime(format!(
                        "unsupported GPU vertex format '{format}'"
                    )));
                }
            };
            let shader_location: u32 = attribute.get("slot")?;
            if shader_location >= MAX_GPU_CANVAS_VERTEX_ATTRIBUTES as u32 {
                return Err(Error::runtime(format!(
                    "GPU vertex attribute slot must be less than {MAX_GPU_CANVAS_VERTEX_ATTRIBUTES}"
                )));
            }
            if !shader_locations.insert(shader_location) {
                return Err(Error::runtime(format!(
                    "GPU vertex attribute slot {shader_location} is duplicated"
                )));
            }
            let offset: u64 = attribute.get("offset")?;
            if offset
                .checked_add(format_size)
                .is_none_or(|end| end > stride)
            {
                return Err(Error::runtime(format!(
                    "GPU vertex attribute at offset {offset} exceeds stride {stride}"
                )));
            }
            attributes.push(GpuCanvasVertexAttribute {
                shader_location,
                offset,
                format,
            });
        }
        if attributes.is_empty() {
            return Err(Error::runtime(
                "GPU vertex layouts must contain at least one attribute",
            ));
        }
        let step_mode = optional_enum(&layout, "stepMode", "vertex", &["vertex", "instance"])?;
        decoded.push(GpuCanvasVertexLayout {
            stride,
            step_mode,
            attributes,
        });
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::{
        GpuCanvasShaderEntry, GpuCanvasShaderStage, GpuShader, checked_gpu_buffer_write_range,
        resolve_shader_entry,
    };
    #[cfg(feature = "compiler")]
    use super::{Rc, RefCell, RendererBindings, ore};
    use crate::vm::{RoutedTestFactory, ScriptVm};

    #[cfg(feature = "compiler")]
    fn compile_source(source: &str) -> Vec<u8> {
        crate::luau::compile_raw(source.as_bytes())
    }

    #[test]
    #[cfg(feature = "compiler")]
    fn begin_render_pass_requires_a_recording_context() {
        let vm = ScriptVm::new();
        let mut factory = nux_render_api::PersistentFactory::new(RoutedTestFactory {
            inner: nux_render_api::RecordingFactory::new(),
            ore: Some(Rc::new(RefCell::new(
                crate::vm::upstream_scripting_gpu_features::FakeDeviceContext::new(
                    nux_ore_metal::types::Features::default(),
                ),
            ))),
            canvas_host: None,
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let canvas =
            ore::Canvas::create(vm.lua(), RendererBindings::for_lua(vm.lua()).unwrap(), 0, 0)
                .unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();

        let error = vm
            .eval_bytecode::<()>(
                "requires_deferred_recorder",
                &compile_source("canvas:beginRenderPass({})"),
            )
            .expect_err("beginRenderPass must be gated by the recording context");
        assert!(
            error
                .to_string()
                .contains("GPUCanvas:beginRenderPass() requires the deferred recorder"),
            "{error}",
        );
    }

    #[test]
    #[cfg(feature = "compiler")]
    fn direct_script_pass_context_allows_gpu_canvas_and_target_without_recording() {
        struct DirectScriptOreContext {
            inner: crate::vm::upstream_scripting_gpu_features::FakeDeviceContext,
        }

        #[allow(non_snake_case)]
        impl nux_ore_metal::context::ContextApi for DirectScriptOreContext {
            fn contextBase(&self) -> &nux_ore_metal::context::Context {
                self.inner.contextBase()
            }
            fn features(&self) -> nux_ore_metal::types::Features {
                self.inner.features()
            }
            fn lastError(&self) -> String {
                self.inner.lastError()
            }
            fn clearLastError(&self) {
                self.inner.clearLastError();
            }
            fn setLastError(&self, message: &str) {
                self.inner.setLastError(message);
            }
            fn isRecording(&self) -> bool {
                false
            }
            fn supportsDirectScriptPasses(&self) -> bool {
                true
            }
            fn validateRecordedRenderPass(
                &self,
                desc: &nux_ore_metal::types::RenderPassDesc<'_>,
            ) -> Result<(), String> {
                if desc.label == Some("reject_target") {
                    return Err("stale target view".to_owned());
                }
                Ok(())
            }
            fn exposesTarget(&self) -> bool {
                true
            }
            fn targetView(&mut self) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                use nux_ore_metal::gpu_resource::ResourceHandle;
                use nux_ore_metal::ore_cmd::ore_deferred_resource::{
                    DeferredTexture, DeferredTextureView,
                };
                let tex_desc = nux_ore_metal::types::TextureDesc {
                    width: 8,
                    height: 8,
                    format: nux_ore_metal::types::TextureFormat::rgba8unorm,
                    r#type: nux_ore_metal::types::TextureType::texture2D,
                    renderTarget: true,
                    numMipmaps: 1,
                    sampleCount: 1,
                    ..Default::default()
                };
                let tex = ResourceHandle::new_texture(
                    None,
                    DeferredTexture::new(0, 0, None, None, &tex_desc),
                )
                .erase();
                let view_desc = nux_ore_metal::types::TextureViewDesc {
                    texture: Some(&tex),
                    ..Default::default()
                };
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(0, 0, None, None, Some(tex.clone()), &view_desc),
                    )
                    .erase(),
                )
            }
            fn makeBuffer(
                &mut self,
                desc: &nux_ore_metal::types::BufferDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                self.inner.makeBuffer(desc)
            }
            fn makeTexture(
                &mut self,
                desc: &nux_ore_metal::types::TextureDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                self.inner.makeTexture(desc)
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &nux_ore_metal::types::TextureViewDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                self.inner.makeTextureViewImpl(desc)
            }
            fn makeSampler(
                &mut self,
                desc: &nux_ore_metal::types::SamplerDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                self.inner.makeSampler(desc)
            }
            fn makeShaderModule(
                &mut self,
                desc: &nux_ore_metal::types::ShaderModuleDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                self.inner.makeShaderModule(desc)
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &nux_ore_metal::types::BindGroupLayoutDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                self.inner.makeBindGroupLayout(desc)
            }
            fn makePipeline(
                &mut self,
                desc: &nux_ore_metal::types::PipelineDesc<'_>,
                out_error: Option<&mut String>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                self.inner.makePipeline(desc, out_error)
            }
            fn makeBindGroup(
                &mut self,
                desc: &nux_ore_metal::types::BindGroupDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                self.inner.makeBindGroup(desc)
            }
            fn beginRenderPass(
                &mut self,
                desc: &nux_ore_metal::types::RenderPassDesc<'_>,
                out_error: Option<&mut String>,
            ) -> Option<Box<dyn nux_ore_metal::render_pass::RenderPassApi>> {
                self.inner.beginRenderPass(desc, out_error)
            }
            fn beginFrame(&mut self, desc: &nux_ore_metal::context::FrameDescriptor) {
                self.inner.beginFrame(desc);
            }
            fn endFrame(&mut self) {
                self.inner.endFrame();
            }
            fn waitForGPU(&mut self) {
                self.inner.waitForGPU();
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTexture(
                &mut self,
                canvas: *mut std::ffi::c_void,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                unsafe { self.inner.wrapCanvasTexture(canvas) }
            }
            #[allow(unsafe_code)]
            unsafe fn wrapRiveTexture(
                &mut self,
                texture: *mut std::ffi::c_void,
                width: u32,
                height: u32,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                unsafe { self.inner.wrapRiveTexture(texture, width, height) }
            }
            fn shaderTarget(&self) -> nux_ore_metal::context::ShaderTarget {
                self.inner.shaderTarget()
            }
        }

        let vm = ScriptVm::new();
        let mut factory = nux_render_api::PersistentFactory::new(RoutedTestFactory {
            inner: nux_render_api::RecordingFactory::new(),
            ore: Some(Rc::new(RefCell::new(DirectScriptOreContext {
                inner: crate::vm::upstream_scripting_gpu_features::FakeDeviceContext::new(
                    nux_ore_metal::types::Features::default(),
                ),
            }))),
            canvas_host: None,
        });
        vm.install_render_factory(&mut factory).unwrap();
        vm.install_rive_globals().unwrap();
        let canvas =
            ore::Canvas::create(vm.lua(), RendererBindings::for_lua(vm.lua()).unwrap(), 0, 0)
                .unwrap();
        vm.lua().globals().set("canvas", canvas).unwrap();

        // Direct pass context passes the recorder gate and reaches descriptor validation.
        let error = vm
            .eval_bytecode::<()>(
                "direct_pass_reaches_descriptor_validation",
                &compile_source("canvas:beginRenderPass({})"),
            )
            .expect_err("empty descriptor still fails validation");
        assert!(
            error
                .to_string()
                .contains("beginRenderPass: descriptor must include at least one color attachment"),
            "{error}",
        );

        // context.target is exposed when supportsDirectScriptPasses() && exposesTarget().
        let target = ore::target_userdata(vm.lua()).unwrap().unwrap();
        vm.lua().globals().set("target", target).unwrap();

        // validateRecordedRenderPass rejects invalid passes eagerly as Lua runtime errors.
        let rejected = vm
            .eval_bytecode::<()>(
                "direct_pass_validate_rejected",
                &compile_source(
                    "target:beginRenderPass({ label = 'reject_target', color = {{ loadOp = 'load', storeOp = 'store' }} })",
                ),
            )
            .expect_err("validateRecordedRenderPass rejection must raise a Lua error");
        assert!(
            rejected
                .to_string()
                .contains("beginRenderPass: stale target view"),
            "{rejected}",
        );
    }

    #[test]
    fn gpu_buffer_write_range_is_validated_before_source_copy() {
        assert_eq!(
            checked_gpu_buffer_write_range(4, 12, 16).expect("exact range"),
            (12, 16)
        );

        let error = checked_gpu_buffer_write_range(16 * 1024 * 1024, 0, 64 * 1024)
            .expect_err("large rejected sources must fail before to_vec");
        assert!(error.to_string().contains("exceeds 65536 bytes"), "{error}");

        let error = checked_gpu_buffer_write_range(1, usize::MAX, usize::MAX)
            .expect_err("range arithmetic must be checked before to_vec");
        assert!(error.to_string().contains("range overflow"), "{error}");
    }

    #[test]
    #[cfg(feature = "compiler")]
    fn render_pass_charges_texture_uploads_before_cloning_and_refunds_on_dedup() {
        use super::{
            GpuCanvas, GpuCanvasResourceBudget, GpuCanvasState,
            install_gpu_canvas_globals_with_budget,
        };
        use crate::vm::ScriptExecutionLimits;
        use crate::vm::host_memory_budget::HostMemoryBudget;

        let make_vm = |host_limit: usize| {
            let vm = ScriptVm::new_with_execution_limits(
                ScriptExecutionLimits::new().with_max_host_memory_bytes(host_limit),
            )
            .expect("script vm");
            install_gpu_canvas_globals_with_budget(
                &vm,
                Rc::new(RefCell::new(GpuCanvasResourceBudget::default())),
            )
            .expect("install gpu globals");
            let state = Rc::new(RefCell::new(GpuCanvasState {
                width: 64,
                height: 64,
                ..GpuCanvasState::default()
            }));
            let canvas = super::create_gpu_userdata(
                vm.lua(),
                GpuCanvas { state },
                super::userdata_tags::GPU_CANVAS,
            )
            .expect("gpu canvas");
            vm.lua()
                .globals()
                .set("canvas", canvas)
                .expect("set canvas");
            let shader = super::create_gpu_userdata(
                vm.lua(),
                GpuShader {
                    name: "scene".into(),
                    entries: vec![
                        GpuCanvasShaderEntry {
                            stage: GpuCanvasShaderStage::Vertex,
                            logical_entry_point: "vs".into(),
                            physical_entry_point: "vs".into(),
                        },
                        GpuCanvasShaderEntry {
                            stage: GpuCanvasShaderStage::Fragment,
                            logical_entry_point: "fs".into(),
                            physical_entry_point: "fs".into(),
                        },
                    ],
                    module: None,
                },
                super::userdata_tags::GPU_SHADER,
            )
            .expect("shader");
            vm.lua()
                .globals()
                .set("shader", shader)
                .expect("set shader");
            vm
        };

        let used_bytes =
            |vm: &ScriptVm| HostMemoryBudget::for_lua(vm.lua()).expect("budget").used();

        // Upload is 16 * 16 * 4 = 1024 bytes. Limit = 1536 allows the initial
        // GPUTexture:upload (1024 bytes), but must reject beginRenderPass's
        // attachment copy (+1024 bytes) before cloning and leave budget intact.
        let vm = make_vm(1536);
        let setup = r#"
            tex = GPUTexture.new({ width = 16, height = 16, renderTarget = true })
            tex:upload({ data = buffer.create(1024) })
        "#;
        vm.eval_bytecode::<()>("setup_attach", &compile_source(setup))
            .expect("upload fits within 1536-byte host budget");
        let used_after_upload = used_bytes(&vm);
        assert_eq!(used_after_upload, 1024);

        let err = vm
            .eval_bytecode::<()>(
                "over_budget_attach",
                &compile_source(
                    "canvas:beginRenderPass({ color = { { view = tex:view(), storeOp = 'store' } } })",
                ),
            )
            .expect_err("over-budget attachment upload copy must fail");
        assert!(err.to_string().contains("budget"), "{err}");
        assert_eq!(
            used_bytes(&vm),
            used_after_upload,
            "failed beginRenderPass must not leak budget charges"
        );

        // Now test `finish()`: upload = 1024 bytes; first draw pass retains 3
        // copies (3072 bytes) -> needs 4096 total. With a 3584-byte limit,
        // `finish()` must fail upfront before cloning and leave budget intact.
        let vm = make_vm(3584);
        let build_pass = r#"
            tex = GPUTexture.new({ width = 16, height = 16 })
            tex:upload({ data = buffer.create(1024) })
            layout = GPUBindGroupLayout.new({ groupIndex = 0, shader = shader })
            bg = GPUBindGroup.new({ layout = layout, textures = { { slot = 0, view = tex:view() } } })
            pipe = GPUPipeline.new({
                vertex = { module = shader, entryPoint = "vs" },
                fragment = { module = shader, entryPoint = "fs" },
                vertexLayout = {},
                colorTargets = { { format = "rgba8unorm" } },
                bindGroupLayouts = { layout },
            })
            pass = canvas:beginRenderPass({ color = { { storeOp = "store" } } })
            pass:setPipeline(pipe)
            pass:setBindGroup(0, bg)
            pass:draw(3)
        "#;
        vm.eval_bytecode::<()>("setup_finish", &compile_source(build_pass))
            .expect("setup fits within 3584-byte host budget");
        let used_before_finish = used_bytes(&vm);
        assert_eq!(used_before_finish, 1024);

        let err = vm
            .eval_bytecode::<()>("over_budget_finish", &compile_source("pass:finish()"))
            .expect_err("over-budget finish must reject before cloning retained copies");
        assert!(err.to_string().contains("budget"), "{err}");
        assert_eq!(
            used_bytes(&vm),
            used_before_finish,
            "failed finish must roll back upfront copy reservations"
        );

        // With 5120 bytes (1024 texture + 3072 retained first pass + 1024
        // temporary candidate), an identical second pass must succeed without
        // requiring a second copy reservation and refund back to 4096 bytes.
        // A distinct second pass (requiring 4096 + 2048 = 6144 bytes) must fail
        // on the deduplication miss and roll back cleanly to 4096 bytes.
        let vm = make_vm(5120);
        vm.eval_bytecode::<()>("setup_dedup", &compile_source(build_pass))
            .expect("setup fits");
        vm.eval_bytecode::<()>("finish_first", &compile_source("pass:finish()"))
            .expect("first pass fits within 5120-byte budget");
        assert_eq!(used_bytes(&vm), 4096);

        let second_pass = r#"
            local p2 = canvas:beginRenderPass({ color = { { storeOp = "store" } } })
            p2:setPipeline(pipe)
            p2:setBindGroup(0, bg)
            p2:draw(3)
            p2:finish()
        "#;
        vm.eval_bytecode::<()>("finish_dedup", &compile_source(second_pass))
            .expect("deduplicated second pass fits under 5120-byte budget and refunds candidate");
        assert_eq!(
            used_bytes(&vm),
            4096,
            "deduplicated pipeline must refund candidate reservation"
        );

        let distinct_pass = r#"
            local pipe2 = GPUPipeline.new({
                vertex = { module = shader, entryPoint = "vs" },
                fragment = { module = shader, entryPoint = "fs" },
                vertexLayout = {},
                colorTargets = { { format = "rgba8unorm" } },
                bindGroupLayouts = { layout },
                cullMode = "back",
            })
            local p3 = canvas:beginRenderPass({ color = { { storeOp = "store" } } })
            p3:setPipeline(pipe2)
            p3:setBindGroup(0, bg)
            p3:draw(3)
            p3:finish()
        "#;
        let err = vm
            .eval_bytecode::<()>(
                "finish_distinct_over_budget",
                &compile_source(distinct_pass),
            )
            .expect_err("distinct second pass needs two retained copies and must fail under 5120");
        assert!(err.to_string().contains("budget"), "{err}");
        assert_eq!(
            used_bytes(&vm),
            4096,
            "failed deduplication miss must roll back candidate reservation"
        );
    }

    #[test]
    fn shader_entries_use_declaration_order_defaults_and_named_logical_selection() {
        let shader = GpuShader {
            name: "scene".into(),
            entries: vec![
                GpuCanvasShaderEntry {
                    stage: GpuCanvasShaderStage::Vertex,
                    logical_entry_point: "first_vertex".into(),
                    physical_entry_point: "physical_vertex_0".into(),
                },
                GpuCanvasShaderEntry {
                    stage: GpuCanvasShaderStage::Vertex,
                    logical_entry_point: "chosen_vertex".into(),
                    physical_entry_point: "physical_vertex_1".into(),
                },
                GpuCanvasShaderEntry {
                    stage: GpuCanvasShaderStage::Fragment,
                    logical_entry_point: "first_fragment".into(),
                    physical_entry_point: "physical_fragment_0".into(),
                },
                GpuCanvasShaderEntry {
                    stage: GpuCanvasShaderStage::Fragment,
                    logical_entry_point: "chosen_fragment".into(),
                    physical_entry_point: "physical_fragment_1".into(),
                },
            ],
            module: None,
        };

        let default = resolve_shader_entry(&shader, GpuCanvasShaderStage::Vertex, None, "vertex")
            .expect("bare shader selects the first declaration of its stage");
        assert_eq!(default.logical_entry_point, "first_vertex");
        assert_eq!(default.physical_entry_point, "physical_vertex_0");
        assert_eq!(
            resolve_shader_entry(&shader, GpuCanvasShaderStage::Vertex, Some(""), "vertex",)
                .expect("an empty entryPoint selects the first declaration like C++"),
            default,
        );

        let chosen = resolve_shader_entry(
            &shader,
            GpuCanvasShaderStage::Fragment,
            Some("chosen_fragment"),
            "fragment",
        )
        .expect("named selection resolves logical to physical");
        assert_eq!(chosen.logical_entry_point, "chosen_fragment");
        assert_eq!(chosen.physical_entry_point, "physical_fragment_1");

        let error = resolve_shader_entry(
            &shader,
            GpuCanvasShaderStage::Fragment,
            Some("missing"),
            "fragment",
        )
        .expect_err("unknown logical entry fails before renderer allocation");
        assert!(
            error
                .to_string()
                .contains("available: first_fragment, chosen_fragment"),
            "{error}",
        );
    }

    #[cfg(feature = "compiler")]
    #[test]
    fn direct_gpu_canvas_begin_render_pass_rejects_reentrant_resize() {
        let lua = crate::luau::Lua::new();
        let state = Rc::new(RefCell::new(super::GpuCanvasState {
            width: 16,
            height: 16,
            ..super::GpuCanvasState::default()
        }));
        let canvas = super::create_gpu_userdata(
            &lua,
            super::GpuCanvas {
                state: Rc::clone(&state),
            },
            super::userdata_tags::GPU_CANVAS,
        )
        .unwrap();
        lua.globals().set("canvas", canvas).unwrap();
        let (ok, resize_ok, resize_err): (bool, bool, String) = lua
            .load(
                r#"
                local resize_ok, resize_err
                local desc = setmetatable({
                    color = {{ storeOp = "store" }},
                }, {
                    __index = function(_, key)
                        if key == "label" then
                            resize_ok, resize_err = pcall(function()
                                canvas:resize(0, 0)
                            end)
                            return "reentrant"
                        end
                        return nil
                    end,
                })
                local ok = pcall(function()
                    local pass = canvas:beginRenderPass(desc)
                    pass:finish()
                end)
                return ok, resize_ok, tostring(resize_err)
                "#,
            )
            .eval()
            .unwrap();
        assert!(ok, "pass should succeed after inner resize is rejected");
        assert!(
            !resize_ok,
            "resizing direct GPUCanvas inside beginRenderPass descriptor __index must fail"
        );
        assert!(
            resize_err.contains("in use") || resize_err.contains("borrow"),
            "expected borrow rejection error, got: {resize_err}"
        );
        assert_eq!(state.borrow().width, 16);
        assert_eq!(state.borrow().height, 16);
    }

    #[cfg(feature = "compiler")]
    #[test]
    fn direct_gpu_texture_upload_rejects_reentrant_upload_from_descriptor() {
        let lua = crate::luau::Lua::new();
        let uploads = Rc::new(RefCell::new(Vec::new()));
        let texture = super::create_gpu_userdata(
            &lua,
            super::GpuTexture {
                resource_id: 1,
                lifetime: super::GpuCanvasResourceLifetime::new(),
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
                format: "rgba8unorm".into(),
                texture_type: "2d".into(),
                render_target: false,
                sample_count: 1,
                mip_level_count: 1,
                uploads: Rc::clone(&uploads),
                upload_charges: Rc::new(RefCell::new(Vec::new())),
                upload_in_progress: Rc::new(std::cell::Cell::new(false)),
                view_in_progress: Rc::new(std::cell::Cell::new(0)),
                external_image: None,
            },
            super::userdata_tags::GPU_TEXTURE,
        )
        .unwrap();
        lua.globals().set("tex", texture).unwrap();
        let (outer_ok, inner_ok, inner_err): (bool, bool, String) = lua
            .load(
                r#"
                local data = buffer.create(16)
                local inner_ok, inner_err
                local desc = setmetatable({ data = data }, {
                    __index = function(_, key)
                        if key == "width" then
                            inner_ok, inner_err = pcall(function()
                                tex:upload({ data = data, width = 2, height = 2 })
                            end)
                            -- Cause the outer upload to fail validation too.
                            return 999
                        end
                        return nil
                    end,
                })
                local outer_ok = pcall(function()
                    tex:upload(desc)
                end)
                return outer_ok, inner_ok, tostring(inner_err)
                "#,
            )
            .eval()
            .unwrap();
        assert!(!outer_ok, "outer upload with invalid width must fail");
        assert!(
            !inner_ok,
            "re-entrant upload on same texture during descriptor evaluation must fail"
        );
        assert!(
            inner_err.contains("borrow") || inner_err.contains("in use"),
            "expected borrow rejection error, got: {inner_err}"
        );
        assert!(
            uploads.borrow().is_empty(),
            "no upload should be queued when nested upload is rejected and outer fails"
        );

        // Descriptor `__index` callbacks must still be able to read texture
        // properties (`width`, `height`, `format`) during `upload()`.
        let ok: bool = lua
            .load(
                r#"
                local data = buffer.create(16)
                local desc = setmetatable({ data = data }, {
                    __index = function(_, key)
                        if key == "width" then return tex.width end
                        if key == "height" then return tex.height end
                        if key == "bytesPerRow" then
                            assert(tex.format == "rgba8unorm")
                            return tex.width * 4
                        end
                        return nil
                    end,
                })
                tex:upload(desc)
                return true
                "#,
            )
            .eval()
            .unwrap();
        assert!(ok);
        assert_eq!(uploads.borrow().len(), 1);

        // `view()` descriptor `__index` callbacks can read texture properties
        // and create nested views, but must NOT be able to queue an upload.
        let (view_outer_ok, view_upload_ok, view_upload_err, upload_view_ok): (
            bool,
            bool,
            String,
            bool,
        ) = lua
            .load(
                r#"
                local data = buffer.create(16)
                local view_upload_ok, view_upload_err
                local view_desc = setmetatable({}, {
                    __index = function(_, key)
                        if key == "dimension" then
                            assert(tex.width == 2 and tex.height == 2 and tex.format == "rgba8unorm")
                            local nested = tex:view()
                            assert(nested ~= nil)
                            view_upload_ok, view_upload_err = pcall(function()
                                tex:upload({ data = data, width = 2, height = 2 })
                            end)
                            return "invalid-dimension"
                        end
                        return nil
                    end,
                })
                local view_outer_ok = pcall(function()
                    return tex:view(view_desc)
                end)

                local upload_view_ok
                local upload_desc = setmetatable({ data = data }, {
                    __index = function(_, key)
                        if key == "width" then
                            upload_view_ok = pcall(function()
                                return tex:view()
                            end)
                            return 999
                        end
                        return nil
                    end,
                })
                pcall(function()
                    tex:upload(upload_desc)
                end)
                return view_outer_ok, view_upload_ok, tostring(view_upload_err), upload_view_ok
                "#,
            )
            .eval()
            .unwrap();
        assert!(!view_outer_ok);
        assert!(
            !view_upload_ok,
            "re-entrant upload from view() descriptor must fail"
        );
        assert!(
            view_upload_err.contains("in use"),
            "expected in-use error, got: {view_upload_err}"
        );
        assert!(
            !upload_view_ok,
            "re-entrant view() from upload() descriptor must fail"
        );
        assert_eq!(
            uploads.borrow().len(),
            1,
            "failed view()/upload() must not enqueue additional uploads"
        );
    }

    #[cfg(feature = "compiler")]
    #[test]
    fn context_image_accepts_native_luau_integer_name() {
        let lua = crate::luau::Lua::new();
        let mut by_name = std::collections::BTreeMap::new();
        by_name.insert(
            "42".to_owned(),
            (4, 4, super::GpuImageView::from_rgba(4, 4, 16, vec![0; 64])),
        );
        by_name.insert(
            "0".to_owned(),
            (2, 2, super::GpuImageView::from_rgba(2, 2, 8, vec![0; 16])),
        );
        let context = super::create_gpu_userdata(
            &lua,
            super::GpuCanvasContextBindings {
                canvases: Rc::new(RefCell::new(Vec::new())),
                shaders: super::GpuCanvasShaderCatalog::Direct(Rc::new(
                    super::DirectGpuCanvasShader::default(),
                )),
                renderer_bindings: None,
                snapshot_images: Some(Rc::new(super::SnapshotImages {
                    by_name,
                    missed: RefCell::new(std::collections::BTreeSet::new()),
                })),
            },
            super::userdata_tags::GPU_CANVAS_CONTEXT_BINDINGS,
        )
        .unwrap();
        lua.globals().set("context", context).unwrap();
        let (w, h, zw, zh): (u32, u32, u32, u32) = lua
            .load(
                r#"
                local b = buffer.create(8)
                buffer.writei32(b, 0, 42)
                local key = buffer.readinteger(b, 0)
                assert(typeof(key) == "integer")
                local img = context:image(key)
                assert(img ~= nil)
                local zero_img = context:image(-0.0)
                assert(zero_img ~= nil)
                return img.width, img.height, zero_img.width, zero_img.height
                "#,
            )
            .eval()
            .unwrap();
        assert_eq!((w, h, zw, zh), (4, 4, 2, 2));
    }
}
