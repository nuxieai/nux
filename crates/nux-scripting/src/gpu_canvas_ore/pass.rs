//! ScriptedGPURenderPass command dispatch from lua_gpu.cpp.
use super::pipeline::{BindGroup, Pipeline};
use super::*;
use nux_ore_metal::bind_group::{scriptDynamicOffsetAlignment, validateSetBindGroup};
use nux_ore_metal::deferred_bind_groups::DeferredBindGroups;
use nux_ore_metal::draw_bindings::DrawBindings;
use nux_ore_metal::render_pass::RenderPassApi;
use nux_ore_metal::script_guards::*;

pub(super) struct Pass {
    // C++ destroys the deferred groups before the underlying render pass.
    pub deferred_bind_groups: Option<DeferredBindGroups>,
    pub draw_bindings: DrawBindings,
    pub pass: Option<Box<dyn RenderPassApi>>,
    pub finished: bool,
    pub sample_count: u32,
    pub pipeline_set: bool,
    pub draw_call_count: u32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub label: String,
    pub held: HeldCharges,
}

/// The charges of everything a pass has captured: its attachments and every
/// buffer and bind group it was ever bound to. The pass itself keeps some of
/// them (its draw bindings, and bind groups deferred until a pipeline is
/// set) for as long as the script holds it, so it holds each charge, once
/// per allocation, until the pass is collected.
#[derive(Default)]
pub(super) struct HeldCharges(
    nux_render_api::compact_hash_map::CompactU64HashMap<usize, GpuCharge>,
);

impl Pass {
    /// The pass's recording keeps everything it captures (a rebound slot's
    /// old resource too) until the frame's recording is reset, and the pass
    /// keeps some of it while the script holds the pass, so both keep the
    /// charge of each: it lasts until the later of the two lets go.
    pub(super) fn hold(&mut self, charge: &GpuCharge) {
        if let Some(pass) = self.pass.as_deref_mut() {
            pass.keepWithRecording(Rc::clone(charge) as Rc<dyn std::any::Any>);
        }
        // The address identifies the allocation while this map holds it.
        let key = Rc::as_ptr(charge) as usize;
        self.held.0.get_or_insert_with(key, || Rc::clone(charge));
    }
    fn hold_group(&mut self, bind_group: &BindGroup) {
        for charge in bind_group.charges.iter() {
            self.hold(charge);
        }
    }
}
impl Pass {
    fn validate(&self) -> Result<bool> {
        if self.finished
            || self.pass.as_ref().is_some_and(|pass| {
                pass.activeToken()
                    .upgrade()
                    .is_none_or(|token| token.isFinished())
            })
        {
            return Err(Error::runtime(
                "render pass expired: it was already finished",
            ));
        }
        Ok(self.pass.is_some())
    }
    fn require_pipeline(&self) -> Result<()> {
        if !self.pipeline_set {
            return Err(Error::runtime(kGuardSetPipelineBeforeDraw));
        }
        let mut message = String::new();
        if !self.draw_bindings.validate(Some(&mut message)) {
            message.truncate(message.len().min(255));
            if !message.is_empty() {
                return Err(Error::runtime(message));
            }
        }
        Ok(())
    }
    /// The open pass. `validate` returned `false` (and the method returned
    /// early) when there is none, so callers skip the call on `None` exactly
    /// as they would have skipped it there.
    fn pass(&mut self) -> Option<&mut (dyn RenderPassApi + 'static)> {
        self.pass.as_deref_mut()
    }
}
const ORE_PASS_METHODS: &[(&str, HostFn)] = &[
    ("setPipeline", ore_pass_set_pipeline),
    ("setVertexBuffer", ore_pass_set_vertex_buffer),
    ("setIndexBuffer", ore_pass_set_index_buffer),
    ("setBindGroup", ore_pass_set_bind_group),
    ("setViewport", ore_pass_set_viewport),
    ("setScissorRect", ore_pass_set_scissor_rect),
    ("setStencilReference", ore_pass_set_stencil_reference),
    ("setBlendColor", ore_pass_set_blend_color),
    ("draw", ore_pass_draw),
    ("drawIndexed", ore_pass_draw_indexed),
    ("finish", ore_pass_finish),
];

pub(super) fn install_tag(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    install_method_table_tag(
        vm,
        userdata_tags::ORE_PASS,
        ORE_PASS_METHODS,
        &[("__namecall", ore_pass_namecall)],
    )
}

fn check_pass(ctx: &mut HostCtx<'_>) -> std::result::Result<Rc<RefCell<Pass>>, HostError> {
    check_tagged_userdata::<Pass>(ctx, 1, userdata_tags::ORE_PASS, "GPURenderPass")
}

fn ore_pass_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    userdata_tags::dispatch_namecall(ctx, "GPURenderPass", ORE_PASS_METHODS)
}

#[inline(never)]
fn borrow_valid_pass_mut<'a>(
    cell: &'a RefCell<Pass>,
) -> std::result::Result<Option<std::cell::RefMut<'a, Pass>>, HostError> {
    let this = borrow_tagged_mut(cell, "GPURenderPass")?;
    if !this.validate().map_err(Error::into_host)? {
        return Ok(None);
    }
    Ok(Some(this))
}

fn ore_pass_set_pipeline(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let Some(mut this) = borrow_valid_pass_mut(&cell)? else {
        return Ok(0);
    };
    let this = &mut *this;
    let pipeline_cell =
        check_tagged_userdata::<Pipeline>(ctx, 2, userdata_tags::ORE_PIPELINE, "GPUPipeline")?;
    let pipeline = borrow_tagged(&pipeline_cell, "GPUPipeline")?;
    if pipeline.sample_count != this.sample_count {
        return Err(Error::runtime(format!(
            "pipeline sampleCount ({}) does not match render pass sampleCount ({}) — recreate the pipeline with matching sampleCount",
            pipeline.sample_count, this.sample_count
        ))
        .into_host());
    }
    let context = context_vm(ctx)?;
    crate::SafeRefCell::safe_borrow(&*context)
        .map_err(Error::into_host)?
        .clearLastError();
    if let Some(pass) = this.pass() {
        pass.setPipeline(Some(&pipeline.resource));
    }
    if let Some(groups) = this.deferred_bind_groups.as_mut()
        && let Some(pass) = this.pass.as_deref_mut()
    {
        groups.flush(pass);
    }
    let error = crate::SafeRefCell::safe_borrow(&*context)
        .map_err(Error::into_host)?
        .lastError();
    if !error.is_empty() {
        return Err(Error::runtime(format!("setPipeline: {error}")).into_host());
    }
    this.draw_bindings.setPipeline(Some(&pipeline.resource));
    this.pipeline_set = true;
    Ok(0)
}

fn ore_pass_set_vertex_buffer(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let Some(mut this) = borrow_valid_pass_mut(&cell)? else {
        return Ok(0);
    };
    let slot = get_arg::<u32>(ctx, 2)?;
    if slot >= kMaxVertexBufferSlots {
        return Err(Error::runtime(vertex_slot_range_message(
            kMaxVertexBufferSlots - 1,
            slot,
        ))
        .into_host());
    }
    let buffer_cell =
        check_tagged_userdata::<Buffer>(ctx, 3, userdata_tags::ORE_BUFFER, "GPUBuffer")?;
    let buffer = borrow_tagged(&buffer_cell, "GPUBuffer")?;
    if let Some(pass) = this.pass() {
        pass.setVertexBuffer(slot, Some(&buffer.resource), 0);
    }
    this.hold(&buffer.charge);
    Ok(0)
}

fn ore_pass_set_index_buffer(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let Some(mut this) = borrow_valid_pass_mut(&cell)? else {
        return Ok(0);
    };
    let buffer_cell =
        check_tagged_userdata::<Buffer>(ctx, 2, userdata_tags::ORE_BUFFER, "GPUBuffer")?;
    let buffer = borrow_tagged(&buffer_cell, "GPUBuffer")?;
    let is_u32 = match ctx.value(3)? {
        vm::Value::String(s) => s.with_bytes(ctx, |b| {
            let prefix = b.split(|&c| c == 0).next().unwrap_or_default();
            std::str::from_utf8(prefix)
                .map(|text| text == "uint32")
                .map_err(|error| HostError::new(error.to_string()))
        })??,
        _ => false,
    };
    if let Some(pass) = this.pass() {
        pass.setIndexBuffer(
            Some(&buffer.resource),
            if is_u32 {
                IndexFormat::uint32
            } else {
                IndexFormat::uint16
            },
            0,
        );
    }
    this.hold(&buffer.charge);
    Ok(0)
}

fn ore_pass_set_bind_group(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let Some(mut this) = borrow_valid_pass_mut(&cell)? else {
        return Ok(0);
    };
    let group = get_arg::<u32>(ctx, 2)?;
    let bg_cell =
        check_tagged_userdata::<BindGroup>(ctx, 3, userdata_tags::ORE_BIND_GROUP, "GPUBindGroup")?;
    if borrow_tagged(&bg_cell, "GPUBindGroup")?.has_remake() {
        with_lent_lua_result(ctx, |lua| BindGroup::follow_cell(lua, &bg_cell))?;
    }
    let bg = borrow_tagged(&bg_cell, "GPUBindGroup")?;
    let mut values = Vec::new();
    if let vm::Value::Table(offsets) = ctx.value(4)? {
        let len = offsets.raw_len(ctx)?;
        if len > kMaxDynamicOffsets as usize {
            return Err(Error::runtime(format!(
                "setBindGroup: dynamicOffsets count {len} exceeds maximum of {kMaxDynamicOffsets}",
            ))
            .into_host());
        }
        for index in 1..=len {
            let val: vm::Value = offsets.raw_get(ctx, index as i64)?;
            let offset = ctx.coerce_number(&val)?.unwrap_or(0.0) as u32;
            values.push(offset);
        }
    }
    let context = optional_context_vm(ctx)?;
    let borrowed_context = context
        .as_ref()
        .map(|ctx| crate::SafeRefCell::safe_borrow(&**ctx))
        .transpose()
        .map_err(Error::into_host)?;
    let alignment = scriptDynamicOffsetAlignment(borrowed_context.as_deref());
    drop(borrowed_context);
    let mut message = String::new();
    if !validateSetBindGroup(
        group,
        bg.resource.bindGroupBase(),
        Some(&values),
        values.len() as u32,
        alignment,
        Some(&mut message),
    ) {
        // C++ copies this shared guard message into a 256-byte buffer.
        message.truncate(message.len().min(255));
        if !message.is_empty() {
            return Err(Error::runtime(message).into_host());
        }
    }
    if !this.pipeline_set {
        this.deferred_bind_groups
            .get_or_insert_with(DeferredBindGroups::default)
            .defer(
                group,
                Some(&bg.resource),
                Some(&values),
                values.len() as u32,
            );
        this.draw_bindings.setBindGroup(group, Some(&bg.resource));
        this.hold_group(&bg);
        return Ok(0);
    }
    if let Some(context) = context.as_ref() {
        crate::SafeRefCell::safe_borrow(&**context)
            .map_err(Error::into_host)?
            .clearLastError();
    }
    if let Some(pass) = this.pass() {
        pass.setBindGroup(
            group,
            Some(&bg.resource),
            if values.is_empty() {
                None
            } else {
                Some(&values)
            },
            values.len() as u32,
        );
    }
    if let Some(context) = context.as_ref() {
        let error = crate::SafeRefCell::safe_borrow(&**context)
            .map_err(Error::into_host)?
            .lastError();
        if !error.is_empty() {
            return Err(Error::runtime(format!("setBindGroup: {error}")).into_host());
        }
    }
    this.draw_bindings.setBindGroup(group, Some(&bg.resource));
    this.hold_group(&bg);
    Ok(0)
}

fn ore_pass_set_viewport(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let Some(mut this) = borrow_valid_pass_mut(&cell)? else {
        return Ok(0);
    };
    let x = get_arg::<f32>(ctx, 2)?;
    let y = get_arg::<f32>(ctx, 3)?;
    let w = get_arg::<f32>(ctx, 4)?;
    let h = get_arg::<f32>(ctx, 5)?;
    if let Some(pass) = this.pass() {
        pass.setViewport(x, y, w, h, 0.0, 1.0);
    }
    Ok(0)
}

fn ore_pass_set_scissor_rect(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let Some(mut this) = borrow_valid_pass_mut(&cell)? else {
        return Ok(0);
    };
    let x = get_arg::<u32>(ctx, 2)?;
    let y = get_arg::<u32>(ctx, 3)?;
    let w = get_arg::<u32>(ctx, 4)?;
    let h = get_arg::<u32>(ctx, 5)?;
    if let Some(pass) = this.pass() {
        pass.setScissorRect(x, y, w, h);
    }
    Ok(0)
}

fn ore_pass_set_stencil_reference(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let Some(mut this) = borrow_valid_pass_mut(&cell)? else {
        return Ok(0);
    };
    let value = get_arg::<u32>(ctx, 2)?;
    if let Some(pass) = this.pass() {
        pass.setStencilReference(value);
    }
    Ok(0)
}

fn ore_pass_set_blend_color(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let Some(mut this) = borrow_valid_pass_mut(&cell)? else {
        return Ok(0);
    };
    let r = get_arg::<f32>(ctx, 2)?;
    let g = get_arg::<f32>(ctx, 3)?;
    let b = get_arg::<f32>(ctx, 4)?;
    let a = get_arg::<f32>(ctx, 5)?;
    if let Some(pass) = this.pass() {
        pass.setBlendColor(r, g, b, a);
    }
    Ok(0)
}

fn ore_pass_draw(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let Some(mut this) = borrow_valid_pass_mut(&cell)? else {
        return Ok(0);
    };
    this.require_pipeline().map_err(Error::into_host)?;
    let count = get_arg::<u32>(ctx, 2)?;
    let instances = userdata_tags::coerce_num_default_ctx(ctx, 3, 1.0)? as u32;
    let first = userdata_tags::coerce_num_default_ctx(ctx, 4, 0.0)? as u32;
    let first_instance = userdata_tags::coerce_num_default_ctx(ctx, 5, 0.0)? as u32;
    let context = context_vm(ctx)?;
    let ctx_ref = crate::SafeRefCell::safe_borrow(&*context).map_err(Error::into_host)?;
    if first_instance > 0 && ctx_ref.featuresKnown() && !ctx_ref.features().drawBaseInstance {
        return Err(Error::runtime(first_instance_message("draw", first_instance)).into_host());
    }
    drop(ctx_ref);
    if let Some(pass) = this.pass() {
        pass.draw(count, instances, first, first_instance);
    }
    this.draw_call_count = this.draw_call_count.wrapping_add(1);
    Ok(0)
}

fn ore_pass_draw_indexed(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let Some(mut this) = borrow_valid_pass_mut(&cell)? else {
        return Ok(0);
    };
    this.require_pipeline().map_err(Error::into_host)?;
    let count = get_arg::<u32>(ctx, 2)?;
    let instances = userdata_tags::coerce_num_default_ctx(ctx, 3, 1.0)? as u32;
    let first = userdata_tags::coerce_num_default_ctx(ctx, 4, 0.0)? as u32;
    let base = userdata_tags::coerce_num_default_ctx(ctx, 5, 0.0)? as i32;
    let first_instance = userdata_tags::coerce_num_default_ctx(ctx, 6, 0.0)? as u32;
    let context = context_vm(ctx)?;
    let ctx_ref = crate::SafeRefCell::safe_borrow(&*context).map_err(Error::into_host)?;
    if ctx_ref.featuresKnown() && !ctx_ref.features().drawBaseInstance {
        if base != 0 {
            return Err(Error::runtime(base_vertex_message("drawIndexed", base)).into_host());
        }
        if first_instance > 0 {
            return Err(Error::runtime(first_instance_message(
                "drawIndexed",
                first_instance,
            ))
            .into_host());
        }
    }
    drop(ctx_ref);
    if let Some(pass) = this.pass() {
        pass.drawIndexed(count, instances, first, base, first_instance);
    }
    this.draw_call_count = this.draw_call_count.wrapping_add(1);
    Ok(0)
}

fn ore_pass_finish(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_pass(ctx)?;
    let mut this = borrow_tagged_mut(&cell, "GPURenderPass")?;
    if this.validate().map_err(Error::into_host)?
        && let Some(pass) = this.pass()
    {
        with_lent_vm_result(ctx, || {
            pass.finish();
            Ok(())
        })?;
    }
    this.finished = true;
    this.draw_bindings = DrawBindings::default();
    Ok(0)
}
