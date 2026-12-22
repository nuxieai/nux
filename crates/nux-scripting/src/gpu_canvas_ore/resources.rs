//! Buffer, texture, texture-view and sampler userdata from lua_gpu.cpp.
use super::*;

#[derive(Clone)]
pub(super) struct Buffer {
    pub resource: AnyResourceHandle,
    pub immutable: bool,
    /// `size` bytes.
    pub charge: GpuCharge,
}
const ORE_BUFFER_METHODS_KEY: &str = "nuxie.ore.buffer.methods";
const ORE_TEXTURE_METHODS_KEY: &str = "nuxie.ore.texture.methods";
const ORE_BUFFER_METHODS: &[(&str, HostFn)] = &[("write", ore_buffer_write)];
const ORE_TEXTURE_METHODS: &[(&str, HostFn)] = &[
    ("view", ore_texture_view),
    ("upload", ore_texture_upload),
];

pub(super) fn install_tags(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    install_methods_and_meta_tag(
        vm,
        userdata_tags::ORE_BUFFER,
        ORE_BUFFER_METHODS_KEY,
        ORE_BUFFER_METHODS,
        &[
            ("__index", ore_buffer_index as HostFn),
            ("__namecall", ore_buffer_namecall),
        ],
    )?;
    let tv_mt = vm.create_table()?;
    let tv_index = userdata_tags::create_guarded_host_function(
        vm,
        "GPUTextureView.__index",
        ore_texture_view_index,
    )?;
    tv_mt.raw_set(vm, "__index", tv_index)?;
    tv_mt.set_readonly(vm, true)?;
    userdata_tags::install_builtin_tag_metatable(vm, userdata_tags::ORE_TEXTURE_VIEW, &tv_mt)?;
    install_marker_tag(vm, userdata_tags::ORE_SAMPLER)?;
    install_methods_and_meta_tag(
        vm,
        userdata_tags::ORE_TEXTURE,
        ORE_TEXTURE_METHODS_KEY,
        ORE_TEXTURE_METHODS,
        &[
            ("__index", ore_texture_index as HostFn),
            ("__namecall", ore_texture_namecall),
        ],
    )?;
    vm.register_direct_fields::<Texture>(
        userdata_tags::ORE_TEXTURE,
        &[
            ("width", |texture| f64::from(texture.desc.width)),
            ("height", |texture| f64::from(texture.desc.height)),
        ],
    )?;
    Ok(())
}

fn check_buffer(ctx: &mut HostCtx<'_>) -> std::result::Result<Rc<RefCell<Buffer>>, HostError> {
    check_tagged_userdata::<Buffer>(ctx, 1, userdata_tags::ORE_BUFFER, "GPUBuffer")
}

fn ore_buffer_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_buffer(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"size".len())? else {
        return push_cached_method(ctx, ORE_BUFFER_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"size" => {
            let size = borrow_tagged(&cell, "GPUBuffer")?.resource.size().unwrap_or(0);
            ctx.push(f64::from(size))?;
            Ok(1)
        }
        _ => push_cached_method(ctx, ORE_BUFFER_METHODS_KEY, key),
    }
}

fn ore_buffer_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    userdata_tags::dispatch_namecall(ctx, "GPUBuffer", ORE_BUFFER_METHODS)
}

fn ore_buffer_write(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_buffer(ctx)?;
    let data = ctx.get::<vm::Buffer>(2)?;
    let (resource, immutable) = {
        let this = borrow_tagged(&cell, "GPUBuffer")?;
        (this.resource.clone(), this.immutable)
    };
    if immutable {
        return Err(userdata_tags::runtime_host_err(
            "GPUBuffer:write: buffer was created with immutable=true; its contents are fixed at construction",
        ));
    }
    let dst = userdata_tags::coerce_num_default_ctx(ctx, 3, 0.0)? as u32;
    let src = userdata_tags::coerce_num_default_ctx(ctx, 4, 0.0)? as u32;
    let data_len = data.len(ctx)?;
    let Some(available) = data_len.checked_sub(src as usize) else {
        return Err(userdata_tags::runtime_host_err_display(&format_args!(
            "GPUBuffer:write: srcOffset({src}) exceeds source buffer size({data_len})"
        )));
    };
    let length = userdata_tags::coerce_num_default_ctx(ctx, 5, available as f64)? as u32;
    if u64::from(length) > available as u64 {
        return Err(userdata_tags::runtime_host_err(
            "GPUBuffer:write: source range exceeds source buffer size",
        ));
    }
    let size = resource.size().unwrap_or(0);
    // Both operands are widened u32s, so the sum cannot overflow u64.
    if u64::from(dst).saturating_add(u64::from(length)) > u64::from(size) {
        return Err(userdata_tags::runtime_host_err(
            "GPUBuffer:write: destination range exceeds buffer size",
        ));
    }
    // A recorder keeps a copy of the written bytes until its frame is reset.
    let copy = charge_gpu_bytes_vm(ctx, u64::from(length)).map_err(Error::into_host)?;
    data.with_bytes(ctx, |bytes| {
        let Some(source) = bytes.get(src as usize..) else {
            return Err(userdata_tags::runtime_host_err_display(&format_args!(
                "GPUBuffer:write: srcOffset({src}) exceeds source buffer size({})",
                bytes.len()
            )));
        };
        resource.update(source, length, dst).map_err(|error| {
            userdata_tags::runtime_host_err_display(&format_args!("GPUBuffer:write: {error:?}"))
        })
    })??;
    let ore_ctx = context_vm(ctx)?;
    let ore_ctx = ore_ctx
        .try_borrow()
        .map_err(|_| userdata_tags::runtime_host_err("GPUBuffer:write: GPU context is busy"))?;
    keep_with_recording(&*ore_ctx, &copy);
    Ok(0)
}
#[derive(Clone)]
pub(super) struct Texture {
    pub resource: AnyResourceHandle,
    pub desc: TextureDesc<'static>,
    /// [`texture_bytes`] of `desc`.
    pub charge: GpuCharge,
}
#[derive(Clone)]
pub(crate) struct TextureView {
    pub resource: AnyResourceHandle,
    pub retained_image: Option<Rc<dyn nux_render_api::RenderImage>>,
    /// A view of a video's picture follows the video: the picture's shared cell
    /// and the frame this view was made from.
    pub follows: Option<(Rc<RefCell<crate::vm::lua_image::ScriptedImage>>, usize)>,
    /// The charge of the texture or canvas viewed, when the script made it:
    /// a view keeps its texture alive.
    pub charge: Option<GpuCharge>,
}
impl TextureView {
    /// Move a view of a video's picture to the frame on show. True when it moved.
    pub(crate) fn follow_cell(lua: &Lua, view: &Rc<RefCell<TextureView>>) -> Result<bool> {
        let Some((image, frame)) = crate::SafeRefCell::safe_borrow(&**view)?.follows.clone() else {
            return Ok(false);
        };
        let image_ref = crate::SafeRefCell::safe_borrow(&*image)?;
        if image_ref.frame_identity() == Some(frame) {
            return Ok(false);
        }
        let Some((fresh, frame)) = image_ref.video_texture_view(lua)? else {
            return Ok(false);
        };
        drop(image_ref);
        let mut current = crate::SafeRefCell::safe_borrow_mut(&**view)?;
        current.resource = fresh.resource;
        current.retained_image = fresh.retained_image;
        current.follows = Some((image, frame));
        Ok(true)
    }

    pub(super) fn format_ore(&self) -> OreResult<TextureFormat> {
        view_format(&self.resource)
    }
    pub(super) fn sample_count_ore(&self) -> OreResult<u32> {
        viewed_texture(&self.resource)?
            .sampleCount()
            .ok_or_else(texture_unavailable)
    }
}

/// The texture a texture-view resource views. ORE answers `None` when the
/// handle is not a texture view or is read off its recording thread; both are
/// an ordinary script error.
pub(super) fn viewed_texture(view: &AnyResourceHandle) -> OreResult<&AnyResourceHandle> {
    view.textureViewBase()
        .map(|base| base.texture())
        .ok_or_else(|| ore_runtime("GPU texture view is unavailable"))
}
pub(super) fn view_format(view: &AnyResourceHandle) -> OreResult<TextureFormat> {
    viewed_texture(view)?
        .format()
        .ok_or_else(texture_unavailable)
}
#[cold]
#[inline(never)]
fn texture_unavailable() -> Box<Error> {
    ore_runtime("GPU texture is unavailable")
}
#[inline(never)]
pub(super) fn push_texture_view_ud(
    ctx: &mut HostCtx<'_>,
    resource: AnyResourceHandle,
    charge: Option<GpuCharge>,
) -> std::result::Result<usize, HostError> {
    super::ensure_ore_tags(ctx)?;
    let ud = userdata_tags::create_tagged_userdata(
        ctx,
        TextureView {
            resource,
            retained_image: None,
            follows: None,
            charge,
        },
        userdata_tags::ORE_TEXTURE_VIEW,
    )?;
    ctx.push(ud)?;
    Ok(1)
}

#[inline(never)]
pub(super) fn push_view_property(
    ctx: &mut HostCtx<'_>,
    key_slice: &[u8],
    view: Option<&AnyResourceHandle>,
    charge: Option<GpuCharge>,
    strict_format: bool,
) -> std::result::Result<usize, HostError> {
    if key_slice == b"view" {
        return match view {
            Some(resource) => push_texture_view_ud(ctx, resource.clone(), charge),
            None => {
                ctx.push(vm::Value::Nil)?;
                Ok(1)
            }
        };
    }
    let tex = view
        .map(|v| viewed_texture(v).map_err(|e| (*e).into_host()))
        .transpose()?;
    match key_slice {
        b"width" => ctx.push(f64::from(tex.and_then(|t| t.width()).unwrap_or(0)))?,
        b"height" => ctx.push(f64::from(tex.and_then(|t| t.height()).unwrap_or(0)))?,
        b"sampleCount" => ctx.push(f64::from(tex.and_then(|t| t.sampleCount()).unwrap_or(1)))?,
        _ => {
            let fmt = match tex {
                Some(t) if strict_format => t
                    .format()
                    .ok_or_else(texture_unavailable)
                    .map_err(|e| (*e).into_host())?,
                Some(t) => t.format().unwrap_or(TextureFormat::rgba8unorm),
                None => TextureFormat::rgba8unorm,
            };
            let s = ctx.create_string(format_string(fmt).as_bytes())?;
            ctx.push(s)?;
        }
    }
    Ok(1)
}

fn ore_texture_view_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_tagged_userdata::<TextureView>(
        ctx,
        1,
        userdata_tags::ORE_TEXTURE_VIEW,
        "GPUTextureView",
    )?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"height".len())? else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    let key_slice = key_bytes.as_slice();
    if !matches!(key_slice, b"width" | b"height" | b"format") {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    }
    let resource = borrow_tagged(&cell, "GPUTextureView")?.resource.clone();
    push_view_property(ctx, key_slice, Some(&resource), None, true)
}

#[derive(Clone)]
pub(super) struct Sampler {
    pub resource: AnyResourceHandle,
}

fn check_texture(ctx: &mut HostCtx<'_>) -> std::result::Result<Rc<RefCell<Texture>>, HostError> {
    check_tagged_userdata::<Texture>(ctx, 1, userdata_tags::ORE_TEXTURE, "GPUTexture")
}

fn ore_texture_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_texture(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"height".len())? else {
        return push_cached_method(ctx, ORE_TEXTURE_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"width" => {
            let width = borrow_tagged(&cell, "GPUTexture")?.desc.width;
            ctx.push(f64::from(width))?;
            Ok(1)
        }
        b"height" => {
            let height = borrow_tagged(&cell, "GPUTexture")?.desc.height;
            ctx.push(f64::from(height))?;
            Ok(1)
        }
        b"format" => {
            let fmt = format_string(borrow_tagged(&cell, "GPUTexture")?.desc.format);
            let s = ctx.create_string(fmt.as_bytes())?;
            ctx.push(s)?;
            Ok(1)
        }
        _ => push_cached_method(ctx, ORE_TEXTURE_METHODS_KEY, key),
    }
}

fn ore_texture_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    userdata_tags::dispatch_namecall(ctx, "GPUTexture", ORE_TEXTURE_METHODS)
}

fn ore_texture_view(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_texture(ctx)?;
    let table_val = ctx.value(2)?;
    let (resource, texture_type, charge) = {
        let this = borrow_tagged(&cell, "GPUTexture")?;
        (
            this.resource.clone(),
            this.desc.r#type,
            Rc::clone(&this.charge),
        )
    };
    let (vm, mut loan) = ctx.vm_and_loan();
    let view = with_lent_lua_result(vm, |lua| {
        ore_unbox((|| -> OreResult<vm::AnyUserData> {
            let loan = &mut loan;
            let table = lua.from_vm_value(table_val).map_err(ore_err)?;
            let mut desc = TextureViewDesc {
                texture: Some(&resource),
                mipCount: 0,
                layerCount: 0,
                dimension: match texture_type {
                    TextureType::texture2D => TextureViewDimension::texture2D,
                    TextureType::cube => TextureViewDimension::cube,
                    TextureType::texture3D => TextureViewDimension::texture3D,
                    TextureType::array2D => TextureViewDimension::array2D,
                },
                ..TextureViewDesc::default()
            };
            if let Value::Table(table) = table {
                if let Some(value) = ore_string(&table, loan, "dimension")? {
                    desc.dimension = match value.as_str() {
                        "2d" => TextureViewDimension::texture2D,
                        "cube" => TextureViewDimension::cube,
                        "3d" => TextureViewDimension::texture3D,
                        "2d-array" => TextureViewDimension::array2D,
                        _ => desc.dimension,
                    };
                }
                let mut nums = [0u32; 4];
                read_u32_fields(
                    &table,
                    loan,
                    &[
                        ("baseMipLevel", 0.0),
                        ("mipCount", 0.0),
                        ("baseLayer", 0.0),
                        ("layerCount", 0.0),
                    ],
                    &mut nums,
                )?;
                let [base_mip, mip_count, base_layer, layer_count] = nums;
                desc.baseMipLevel = base_mip;
                desc.mipCount = mip_count;
                desc.baseLayer = base_layer;
                desc.layerCount = layer_count;
                if let Some(value) = ore_string(&table, loan, "aspect")? {
                    desc.aspect = match value.as_str() {
                        "depth-only" => TextureAspect::depthOnly,
                        "stencil-only" => TextureAspect::stencilOnly,
                        "all" => TextureAspect::all,
                        _ => desc.aspect,
                    };
                }
            }
            let context = context(lua)?;
            let mut ctx = ore_borrow_ctx_mut(&context)?;
            ctx.clearLastError();
            let result = ctx.makeTextureView(&desc);
            let view_resource =
                resource_result(&*ctx, result, "GPUTexture:view", "texture view")?;
            // Release the context before allocating in the VM: a collection step there
            // can drop other GPU userdata, which must find the context free.
            drop(ctx);
            Ok(create_texture_view(
                lua,
                TextureView {
                    resource: view_resource,
                    retained_image: None,
                    follows: None,
                    charge: Some(charge),
                },
            )
            .map_err(ore_err)?
            .raw()
            .clone())
        })())
    })?;
    ctx.push(view)?;
    Ok(1)
}

fn ore_texture_upload(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_texture(ctx)?;
    let table_raw = ctx.get::<vm::Table>(2)?;
    let resource = borrow_tagged(&cell, "GPUTexture")?.resource.clone();
    let (vm, mut loan) = ctx.vm_and_loan();
    with_lent_lua_result(vm, |lua| {
        ore_unbox((|| -> OreResult<()> {
            let loan = &mut loan;
            let table = Table::wrap(lua, table_raw);
            let data: LuaBuffer = table
                .get_field_with(reborrow_loan(loan), "data")
                .map_err(ore_err)?;
            // Descriptors with a metatable can mutate `data` from `__index`
            // callbacks when reading subsequent fields; snapshot upfront only
            // when a metatable is present, keeping plain descriptors zero-copy.
            let pre_snapshot = if table.metatable().is_some() {
                let copy = charge_gpu_bytes_ore(lua, data.len() as u64)?;
                Some((copy, data.to_vec()))
            } else {
                None
            };
            let mut dims = [0u32; 10];
            read_u32_fields(
                &table,
                loan,
                &[
                    ("width", 0.0),
                    ("height", 0.0),
                    ("depth", 1.0),
                    ("x", 0.0),
                    ("y", 0.0),
                    ("z", 0.0),
                    ("mipLevel", 0.0),
                    ("layer", 0.0),
                    ("bytesPerRow", 0.0),
                    ("rowsPerImage", 0.0),
                ],
                &mut dims,
            )?;
            let [
                width,
                height,
                depth,
                x,
                y,
                z,
                mip_level,
                layer,
                bytes_per_row,
                rows_per_image,
            ] = dims;
            let upload_bytes = |bytes: &[u8]| -> OreResult<()> {
                let desc = TextureDataDesc {
                    data: Some(bytes),
                    dataSize: bytes.len() as u32,
                    width,
                    height,
                    depth,
                    x,
                    y,
                    z,
                    mipLevel: mip_level,
                    layer,
                    bytesPerRow: bytes_per_row,
                    rowsPerImage: rows_per_image,
                };
                resource
                    .upload(&desc)
                    .map_err(|error| ore_runtime_fmt(format_args!("{error}")))
            };
            // A recorder keeps a copy of the uploaded bytes until its frame is reset.
            let copy = match pre_snapshot {
                Some((copy, bytes)) => {
                    upload_bytes(&bytes)?;
                    copy
                }
                None => {
                    let copy = charge_gpu_bytes_ore(lua, data.len() as u64)?;
                    data.with_bytes(upload_bytes).map_err(ore_err)??;
                    copy
                }
            };
            let ctx = context(lua)?;
            let ctx = ctx
                .try_borrow()
                .map_err(|_| ore_runtime("GPUTexture:upload: GPU context is busy"))?;
            keep_with_recording(&*ctx, &copy);
            Ok(())
        })())
    })?;
    Ok(0)
}

pub(super) fn format_string(format: TextureFormat) -> &'static str {
    match format {
        TextureFormat::r8unorm => "r8unorm",
        TextureFormat::rg8unorm => "rg8unorm",
        TextureFormat::rgba8unorm => "rgba8unorm",
        TextureFormat::bgra8unorm => "bgra8unorm",
        TextureFormat::rgba16float => "rgba16float",
        TextureFormat::rg16float => "rg16float",
        TextureFormat::r16float => "r16float",
        TextureFormat::rgba32float => "rgba32float",
        TextureFormat::rg32float => "rg32float",
        TextureFormat::r32float => "r32float",
        TextureFormat::rgb10a2unorm => "rgb10a2unorm",
        TextureFormat::r11g11b10float => "rg11b10ufloat",
        TextureFormat::depth16unorm => "depth16unorm",
        TextureFormat::depth24plusStencil8 => "depth24plus-stencil8",
        TextureFormat::depth32float => "depth32float",
        TextureFormat::depth32floatStencil8 => "depth32float-stencil8",
        _ => "rgba8unorm",
    }
}

pub(super) fn install(lua: &Lua) -> Result<()> {
    constructor(lua, "GPUBuffer", |lua, loan, table| {
        let context = context(lua)?;
        let size = number(&table, loan, "size", 0.0)?;
        if !(size >= 1.0 && size <= u32::MAX as f64 && size == size as u32 as f64) {
            return Err(ore_runtime(
                "GPUBuffer.new: 'size' must be a positive integer number of bytes",
            ));
        }
        let usage = match ore_get_field_val(&table, loan, "usage")? {
            Value::String(value) => buffer_usage(&value.to_str().map_err(ore_err)?)?,
            Value::Table(values) => {
                if values.raw_len() != 1 {
                    return Err(ore_runtime(
                        "GPUBuffer.new: usage array must hold exactly one value; multiple usages are not yet supported",
                    ));
                }
                buffer_usage(&ore_raw_get_string(&values, 1)?)?
            }
            _ => {
                return Err(ore_runtime(
                    "GPUBuffer.new: 'usage' is required (a string or array of strings)",
                ));
            }
        };
        let immutable = boolean(&table, loan, "immutable", false)?;
        let data = ore_get_field_opt_buf(&table, loan, "data")?;
        if data
            .as_ref()
            .is_some_and(|data| data.len() != size as usize)
        {
            return Err(ore_runtime("GPUBuffer.new: data length must equal size"));
        }
        if immutable && data.is_none() {
            return Err(ore_runtime(
                "GPUBuffer.new: immutable=true requires 'data' (the GPU buffer is GPU-only after creation)",
            ));
        }
        // Snapshot initial buffer bytes before reading `label` when `table`
        // has a metatable whose `__index` callback could mutate `data`.
        let pre_snapshot = if table.metatable().is_some() {
            data.as_ref()
                .map(|buf| -> OreResult<_> {
                    let copy = charge_gpu_bytes_ore(lua, buf.len() as u64)?;
                    Ok((copy, buf.to_vec()))
                })
                .transpose()?
        } else {
            None
        };
        let label = ore_string(&table, loan, "label")?;
        let charge = charge_gpu_bytes_ore(lua, u64::from(size as u32))?;
        // A recorder keeps a copy of the initial data until its frame is reset.
        let (copy, pre_bytes) = match pre_snapshot {
            Some((copy, bytes)) => (Some(copy), Some(bytes)),
            None => (
                data.as_ref()
                    .map(|data| charge_gpu_bytes_ore(lua, data.len() as u64))
                    .transpose()?,
                None,
            ),
        };
        let mut ctx = context
            .try_borrow_mut()
            .map_err(|_| ore_runtime("GPUBuffer.new: GPU context is busy"))?;
        ctx.clearLastError();
        let mut make_buf = |bytes: Option<&[u8]>| {
            let desc = BufferDesc {
                usage,
                size: size as u32,
                data: bytes,
                immutable,
                label: label.as_deref(),
            };
            ctx.makeBuffer(&desc)
        };
        let value = match (&pre_bytes, &data) {
            (Some(bytes), _) => make_buf(Some(bytes)),
            (None, Some(data)) => data
                .with_bytes(|bytes| make_buf(Some(bytes)))
                .map_err(ore_err)?,
            (None, None) => make_buf(None),
        };
        let resource = resource_result(&*ctx, value, "GPUBuffer.new", "buffer")?;
        keep_with_recording(&*ctx, &charge);
        if let Some(copy) = &copy {
            keep_with_recording(&*ctx, copy);
        }
        // Release the context before allocating in the VM: a collection step there
        // can drop other GPU userdata, which must find the context free.
        drop(ctx);
        create_ore_userdata_box(
            lua,
            Buffer {
                resource,
                immutable,
                charge,
            },
            userdata_tags::ORE_BUFFER,
        )
    })?;
    constructor(lua, "GPUTexture", |lua, loan, table| {
        let context = context(lua)?;
        let mut wh = [0u32; 2];
        read_u32_fields(&table, loan, &[("width", 0.0), ("height", 0.0)], &mut wh)?;
        let [width, height] = wh;
        let mut desc = TextureDesc {
            width,
            height,
            ..TextureDesc::default()
        };
        if desc.width == 0 || desc.height == 0 {
            return Err(ore_runtime("GPUTexture requires width and height"));
        }
        check_gpu_size_ore("GPUTexture.new", desc.width, desc.height, 1)?;
        opt_texture_format(&mut desc.format, &table, loan, "format")?;
        {
            let ctx = ore_borrow_ctx(&context)?;
            check_guard(|error| {
                nux_ore_metal::script_guards::validateTextureFormat(
                    Some(&*ctx),
                    desc.format,
                    Some(error),
                )
            })?;
        }
        opt_texture_type(&mut desc.r#type, &table, loan, "type")?;
        desc.renderTarget = boolean(&table, loan, "renderTarget", false)?;
        desc.sampleCount = field_u32(&table, loan, "sampleCount", 1.0)?;
        check_sample_count(&*ore_borrow_ctx(&context)?, desc.sampleCount)?;
        let mut ml = [0u32; 2];
        read_u32_fields(&table, loan, &[("mipmaps", 1.0), ("layers", 1.0)], &mut ml)?;
        let [mipmaps, layers] = ml;
        desc.numMipmaps = mipmaps;
        desc.depthOrArrayLayers = layers;
        check_gpu_size_ore(
            "GPUTexture.new",
            desc.width,
            desc.height,
            texture_layers(&desc),
        )?;
        let charge = charge_gpu_bytes_ore(lua, texture_bytes(&desc))?;
        // Lua field access can invoke __index, including another ORE call.
        // Borrow the selected context only after those source field reads.
        let mut ctx = ore_borrow_ctx_mut(&context)?;
        if desc.renderTarget && ctx.featuresKnown() {
            let cap = match desc.format {
                TextureFormat::rgba16float | TextureFormat::rg16float | TextureFormat::r16float
                    if !ctx.features().colorBufferHalfFloat =>
                {
                    Some("colorBufferHalfFloat")
                }
                TextureFormat::rgba32float
                | TextureFormat::rg32float
                | TextureFormat::r32float
                | TextureFormat::r11g11b10float
                    if !ctx.features().colorBufferFloat =>
                {
                    Some("colorBufferFloat")
                }
                _ => None,
            };
            if let Some(cap) = cap {
                return Err(ore_runtime_fmt(format_args!(
                    "GPUTexture.new: float format {} as a renderTarget requires the {cap} feature, which the active backend does not support",
                    format_string(desc.format)
                )));
            }
        }
        ctx.clearLastError();
        let value = ctx.makeTexture(&desc);
        let resource = resource_result(&*ctx, value, "GPUTexture.new", "texture")?;
        keep_with_recording(&*ctx, &charge);
        // Release the context before allocating in the VM: a collection step there
        // can drop other GPU userdata, which must find the context free.
        drop(ctx);
        create_ore_userdata_box(
            lua,
            Texture {
                resource,
                desc,
                charge,
            },
            userdata_tags::ORE_TEXTURE,
        )
    })?;
    constructor_value(lua, "GPUSampler", |lua, loan, table| {
        let context = context(lua)?;
        let mut desc = SamplerDesc::default();
        if let Value::Table(table) = table {
            for (slot, key) in [
                (&mut desc.minFilter, "min"),
                (&mut desc.magFilter, "mag"),
                (&mut desc.mipmapFilter, "mipmap"),
            ] {
                opt_filter(slot, &table, loan, key)?;
            }
            for (slot, key) in [
                (&mut desc.wrapU, "wrapU"),
                (&mut desc.wrapV, "wrapV"),
                (&mut desc.wrapW, "wrapW"),
            ] {
                opt_wrap_mode(slot, &table, loan, key)?;
            }
            opt_compare(&mut desc.compare, &table, loan, "compare")?;
            desc.minLod = field_f32(&table, loan, "minLod", 0.0)?;
            desc.maxLod = field_f32(&table, loan, "maxLod", 32.0)?;
            desc.maxAnisotropy = field_u32(&table, loan, "maxAnisotropy", 1.0)?;
            let ctx = ore_borrow_ctx(&context)?;
            check_guard(|error| {
                nux_ore_metal::script_guards::validateSamplerDesc(Some(&*ctx), &desc, Some(error))
            })?;
        }
        let mut ctx = ore_borrow_ctx_mut(&context)?;
        ctx.clearLastError();
        let value = ctx.makeSampler(&desc);
        let resource = resource_result(&*ctx, value, "GPUSampler.new", "sampler")?;
        // Release the context before allocating in the VM: a collection step there
        // can drop other GPU userdata, which must find the context free.
        drop(ctx);
        create_ore_userdata_box(lua, Sampler { resource }, userdata_tags::ORE_SAMPLER)
    })
}
