//! ScriptedGPUCanvas backing and render-pass creation from lua_gpu.cpp.
use super::pass::Pass;
use super::*;
use crate::luau::FromLua;
use crate::vm::lua_canvas::allocate_script_render_canvas;
use crate::vm::lua_image::ScriptedImage;
use nuxie_render_api::{PersistentFactoryContext, RenderCanvasHandle};

pub(crate) struct Canvas {
    bindings: RendererBindings,
    canvas: Option<RenderCanvasHandle>,
    render_context: Option<PersistentFactoryContext>,
    color_view: Option<AnyResourceHandle>,
    image: Option<AnyUserData>,
    /// [`canvas_bytes`] of the backing, shared with its image and views.
    charge: Option<GpuCharge>,
    pending_width: u32,
    pending_height: u32,
}
impl Canvas {
    pub fn create(
        lua: &Lua,
        bindings: RendererBindings,
        width: u32,
        height: u32,
    ) -> Result<AnyUserData> {
        let mut value = Self {
            render_context: bindings.render_context(),
            bindings,
            canvas: None,
            color_view: None,
            image: None,
            charge: None,
            pending_width: 0,
            pending_height: 0,
        };
        if width != 0 && height != 0 {
            check_gpu_size("context:gpuCanvas()", width, height, 1)?;
            if value.render_context.is_none() {
                if value.bindings.deferred_canvas_host().is_none() {
                    return Err(Error::runtime(
                        "context:gpuCanvas() requires a RenderContext — call setRenderContext() first",
                    ));
                }
                value.pending_width = width;
                value.pending_height = height;
            } else {
                if value.bindings.ore_context().is_none() {
                    return Err(Error::runtime(
                        "context:gpuCanvas() requires a GPU context — call scriptingWorkspaceSetOreContext() before requestVM()",
                    ));
                }
                value.replace_backing(lua, width, height, "context:gpuCanvas()")?;
            }
        }
        lua.create_userdata(value)
    }
    fn replace_backing(&mut self, lua: &Lua, width: u32, height: u32, caller: &str) -> Result<()> {
        let context = self
            .render_context
            .as_mut()
            .ok_or_else(|| Error::runtime(format!("{caller} requires a RenderContext")))?;
        let charge = charge_gpu_bytes(lua, canvas_bytes(width, height))?;
        let canvas = allocate_script_render_canvas(&self.bindings, context, width, height)
            .map_err(|_| Error::runtime(format!("{caller} failed to create RenderCanvas")))?;
        let info = nuxie_render_api::canvas_texture_info(&canvas);
        let ore = self
            .bindings
            .ore_context()
            .ok_or_else(|| Error::runtime("GPU context not initialized"))?;
        #[allow(unsafe_code)]
        let color_view =
            unsafe { crate::SafeRefCell::safe_borrow_mut(&*ore)?.wrapCanvasTextureInfo(info) }
                .ok_or_else(|| Error::runtime(format!("{caller} failed to wrap canvas texture")))?;
        // The recorder registers the canvas with its frame when it wraps it.
        keep_with_recording(&*crate::SafeRefCell::safe_borrow(&*ore)?, &charge);
        let image = lua.create_userdata(ScriptedImage::from_render_canvas(
            Rc::clone(&canvas),
            Some(Rc::clone(&charge)),
        )?)?;
        self.canvas = Some(canvas);
        self.charge = Some(charge);
        self.color_view = Some(color_view);
        self.image = Some(image);
        self.pending_width = 0;
        self.pending_height = 0;
        Ok(())
    }
    fn satisfy_pending(&mut self, lua: &Lua) -> Result<()> {
        if self.pending_width == 0 || self.pending_height == 0 {
            return Ok(());
        }
        let Some(context) = self.bindings.render_context() else {
            return Ok(());
        };
        if self.bindings.ore_context().is_none() {
            return Ok(());
        }
        self.render_context = Some(context);
        self.replace_backing(
            lua,
            self.pending_width,
            self.pending_height,
            "GPUCanvas:resize()",
        )
    }
    fn width(&self) -> u32 {
        self.canvas.as_ref().map_or(self.pending_width, |canvas| {
            canvas
                .try_borrow()
                .map_or(self.pending_width, |canvas| canvas.width())
        })
    }
    fn height(&self) -> u32 {
        self.canvas.as_ref().map_or(self.pending_height, |canvas| {
            canvas
                .try_borrow()
                .map_or(self.pending_height, |canvas| canvas.height())
        })
    }
}
impl UserData for Canvas {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_function_get("width", |lua, data| {
            let mut this = data.borrow_mut::<Self>()?;
            this.satisfy_pending(lua)?;
            Ok(this.width())
        });
        fields.add_field_function_get("height", |lua, data| {
            let mut this = data.borrow_mut::<Self>()?;
            this.satisfy_pending(lua)?;
            Ok(this.height())
        });
        fields.add_field_function_get("image", |lua, data| {
            let mut this = data.borrow_mut::<Self>()?;
            this.satisfy_pending(lua)?;
            Ok(this.image.clone())
        });
        fields.add_field_function_get("format", |lua, data| {
            let mut this = data.borrow_mut::<Self>()?;
            this.satisfy_pending(lua)?;
            Ok(this
                .color_view
                .as_ref()
                .map(view_format)
                .transpose()?
                .map_or("rgba8unorm", format_string))
        });
        fields.add_field_function_get("sampleCount", |lua, data| {
            let mut this = data.borrow_mut::<Self>()?;
            this.satisfy_pending(lua)?;
            Ok(this
                .color_view
                .as_ref()
                .map(viewed_texture)
                .transpose()?
                .and_then(|texture| texture.sampleCount())
                .unwrap_or(1))
        });
        fields.add_field_function_get("view", |lua, data| {
            let mut this = data.borrow_mut::<Self>()?;
            this.satisfy_pending(lua)?;
            this.color_view
                .clone()
                .map(|resource| {
                    lua.create_userdata(TextureView {
                        resource,
                        retained_image: None,
                        follows: None,
                        charge: this.charge.clone(),
                    })
                })
                .transpose()
        });
    }
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("resize", |lua, this, (width, height): (u32, u32)| {
            if width == 0 || height == 0 {
                this.canvas = None;
                this.color_view = None;
                this.image = None;
                this.charge = None;
                this.pending_width = 0;
                this.pending_height = 0;
                return Ok(());
            }
            if this.canvas.as_ref().is_some_and(|canvas| {
                canvas
                    .try_borrow()
                    .is_ok_and(|canvas| canvas.width() == width && canvas.height() == height)
            }) {
                return Ok(());
            }
            check_gpu_size("GPUCanvas:resize()", width, height, 1)?;
            this.pending_width = width;
            this.pending_height = height;
            this.satisfy_pending(lua)
        });
        methods.add_method_mut("colorView",|lua,this,()| {
            this.satisfy_pending(lua)?;let resource=this.color_view.clone().ok_or_else(||Error::runtime("GPUCanvas:colorView() has no backing texture. Call resize(w, h) with non-zero dimensions first."))?;
            lua.create_userdata(TextureView {resource, retained_image:None, follows:None, charge: this.charge.clone()})
        });
        methods.add_method_lent(
            "beginRenderPass",
            |lua, this, mut loan, descriptor: Value| {
                check_begin_pass(lua, "GPUCanvas")?;
                let table = Table::from_lua(descriptor, lua)?;
                let target = this
                    .color_view
                    .as_ref()
                    .map(|view| (view, this.charge.as_ref()));
                begin_pass(lua, &mut loan, "GPUCanvas", target, false, &table)
            },
        );
    }
}
fn load_op(value: Option<String>) -> LoadOp {
    if value.as_deref() == Some("load") {
        LoadOp::load
    } else {
        LoadOp::clear
    }
}
fn store_op(value: &str) -> StoreOp {
    if value == "discard" {
        StoreOp::discard
    } else {
        StoreOp::store
    }
}
pub(super) fn check_begin_pass(lua: &Lua, type_name: &str) -> Result<OreContextHandle> {
    let context = context(lua).map_err(|_| {
        Error::runtime(format!(
            "{type_name}:beginRenderPass() requires a GPU context"
        ))
    })?;
    if !crate::SafeRefCell::safe_borrow(&*context)?.isRecording() {
        return Err(Error::runtime(format!(
            "{type_name}:beginRenderPass() requires the deferred recorder"
        )));
    }
    Ok(context)
}
pub(super) fn begin_pass(
    lua: &Lua,
    loan: &mut Loan<'_>,
    type_name: &str,
    // The receiving canvas's color view and, for a script canvas, its charge.
    target_view: Option<(&AnyResourceHandle, Option<&GpuCharge>)>,
    host_target: bool,
    table: &Table,
) -> Result<AnyUserData> {
    let context = check_begin_pass(lua, type_name)?;
    let mut dropped = false;
    // lua_isstring accepts strings and numbers, and ignores other values.
    let label = string(table, loan, "label")?;
    let mut sample_count = None;
    let mut sample_label = String::new();
    let mut record_sample = |samples: u32, label: &str| -> Result<()> {
        if let Some(current) = sample_count {
            if current != samples {
                return Err(Error::runtime(format!(
                    "beginRenderPass: {label} sampleCount ({samples}) does not match {sample_label} sampleCount ({current}). All render-pass attachments must share one sampleCount."
                )));
            }
        } else {
            sample_count = Some(samples);
            sample_label = label.to_owned();
        }
        Ok(())
    };
    let mut colors = Vec::new();
    if let Some(entries) = optional_table(table, loan, "color")? {
        for index in 1..=4 {
            let Value::Table(entry) = entries.raw_get::<Value>(index)? else {
                break;
            };
            let view = match entry.get_with::<Option<AnyUserData>>(reborrow_loan(loan), "view")? {
                Some(value) => Some(value.borrow::<TextureView>()?.clone()),
                None => match target_view {
                    Some((resource, charge)) => Some(TextureView {
                        resource: resource.clone(),
                        retained_image: None,
                        follows: None,
                        charge: charge.cloned(),
                    }),
                    None if host_target => {
                        dropped = true;
                        None
                    }
                    None => {
                        return Err(Error::runtime(format!(
                            "beginRenderPass: color[{index}].view omitted but the receiving canvas has no backing texture (zero-sized). Call canvas:resize(w, h) before drawing, or pass an explicit view."
                        )));
                    }
                },
            };
            if let Some(view) = &view {
                record_sample(view.sample_count()?, &format!("color[{index}]"))?;
            }
            let resolve = entry
                .get_with::<Option<AnyUserData>>(reborrow_loan(loan), "resolveTarget")?
                .map(|value| value.borrow::<TextureView>().map(|view| view.clone()))
                .transpose()?;
            if let Some(resolve) = &resolve {
                if let Some(view) = &view {
                    if view.sample_count()? == 1 {
                        return Err(Error::runtime(format!(
                            "beginRenderPass: color[{index}].resolveTarget is meaningless when the source `view` is single-sampled — drop it, or use an MSAA texture as `view`"
                        )));
                    }
                    let (resolve_format, view_format) = (resolve.format()?, view.format()?);
                    if resolve_format != view_format {
                        return Err(Error::runtime(format!(
                            "beginRenderPass: resolveTarget format '{}' does not match MSAA attachment format '{}' — resolve requires identical formats. Use canvas.format to match your pipeline and textures.",
                            format_string(resolve_format),
                            format_string(view_format)
                        )));
                    }
                }
                let resolve_samples = resolve.sample_count()?;
                if resolve_samples != 1 {
                    return Err(Error::runtime(format!(
                        "beginRenderPass: color[{index}].resolveTarget must have sampleCount=1 (got {resolve_samples})"
                    )));
                }
            }
            let load_operation = load_op(checked_string(&entry, loan, "loadOp")?);
            let store=checked_string(&entry, loan, "storeOp")?.ok_or_else(||Error::runtime(format!("beginRenderPass: color[{index}].storeOp is required — use 'discard' for MSAA color (after resolve) or 'store' to keep the rendered output")))?;
            let mut clear = ClearColor::default();
            if let Some(values) = optional_table(&entry, loan, "clearColor")? {
                let component = |index| -> Result<f32> {
                    Ok(number_value(lua, values.raw_get::<Value>(index)?, 0.0)? as f32)
                };
                clear = ClearColor {
                    r: component(1)?,
                    g: component(2)?,
                    b: component(3)?,
                    a: component(4)?,
                };
            }
            colors.push((view, resolve, load_operation, store_op(&store), clear));
        }
    }
    let mut depth_desc = DepthStencilAttachment::default();
    let mut depth = None;
    if let Some(entry) = optional_table(table, loan, "depthStencil")? {
        let value: Value = entry.get_with(reborrow_loan(loan), "view")?;
        if matches!(value, Value::Nil) {
            return Err(Error::runtime(
                "beginRenderPass: depthStencil.view is required — pass GPUTexture:view()",
            ));
        }
        let data = AnyUserData::from_lua(value, lua)?;
        let view = data.borrow::<TextureView>()?.clone();
        record_sample(view.sample_count()?, "depthStencil")?;
        depth_desc.depthLoadOp = load_op(checked_string(&entry, loan, "depthLoadOp")?);
        depth_desc.depthStoreOp=store_op(&checked_string(&entry, loan, "depthStoreOp")?.ok_or_else(||Error::runtime("beginRenderPass: depthStencil.depthStoreOp is required — use 'discard' for transient/MSAA depth or 'store' if you need to read it later"))?);
        depth_desc.depthClearValue =
            match entry.get_with::<Value>(reborrow_loan(loan), "depthClearValue")? {
                Value::Nil => 1.0,
                value => number_value(lua, value, 0.0)? as f32,
            };
        depth = Some(view);
    }
    if colors.is_empty() && depth.is_none() {
        return Err(Error::runtime(
            "beginRenderPass: descriptor must include at least one color attachment or a depthStencil attachment",
        ));
    }
    if dropped {
        return lua.create_userdata(Pass {
            pass: None,
            deferred_bind_groups: None,
            draw_bindings: Default::default(),
            finished: false,
            sample_count: 1,
            pipeline_set: false,
            draw_call_count: 0,
            label: String::new(),
            held: Default::default(),
        });
    }
    depth_desc.view = depth.as_ref().map(|view| &view.resource);
    let mut desc = RenderPassDesc {
        label: label.as_deref(),
        colorCount: colors.len() as u32,
        depthStencil: depth_desc,
        ..RenderPassDesc::default()
    };
    // `colors` holds at most four entries (the `1..=4` loop above), one per
    // attachment slot.
    for (slot, (view, resolve, load, store, clear)) in desc.colorAttachments.iter_mut().zip(&colors)
    {
        *slot = ColorAttachment {
            view: view.as_ref().map(|view| &view.resource),
            resolveTarget: resolve.as_ref().map(|view| &view.resource),
            loadOp: *load,
            storeOp: *store,
            clearColor: *clear,
        };
    }
    crate::SafeRefCell::safe_borrow(&*context)?.clearLastError();
    let pass = nuxie_ore_metal::ore_cmd::ore_deferred_render_pass::beginRecordedRenderPass(
        context.clone(),
        &desc,
    );
    if pass.is_none() {
        let error = crate::SafeRefCell::safe_borrow(&*context)?.lastError();
        if !error.is_empty() {
            return Err(Error::runtime(format!("beginRenderPass: {error}")));
        }
    }
    let mut pass = Pass {
        pass,
        deferred_bind_groups: None,
        draw_bindings: Default::default(),
        finished: false,
        sample_count: sample_count.unwrap_or(1).max(1),
        pipeline_set: false,
        draw_call_count: 0,
        label: label.unwrap_or_default(),
        held: Default::default(),
    };
    // The recording keeps its attachments, and so their charges.
    let attachments = colors
        .iter()
        .flat_map(|(view, resolve, ..)| [view.as_ref(), resolve.as_ref()])
        .chain([depth.as_ref()])
        .flatten();
    for charge in attachments.filter_map(|view| view.charge.as_ref()) {
        pass.hold(charge);
    }
    lua.create_userdata(pass)
}
